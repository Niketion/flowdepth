//! WebSocket transport: connection upgrades, frame I/O, heartbeats, and delivery.

use super::heartbeat::{
    HEARTBEAT_PONG_FAILED_REASON, HEARTBEAT_SEND_FAILED_REASON, HEARTBEAT_TIMEOUT_REASON,
    HeartbeatAction, HeartbeatPolicy, PingPayload, WsHeartbeat,
};
use super::raw_queue::{
    RAW_FRAME_BACKPRESSURE_ERROR, RAW_FRAME_BACKPRESSURE_TIMEOUT, RawFrame, RawFrameSender,
    RawTrySend, raw_frame_len,
};
use crate::adapter::AdapterError;
use crate::proxy::{Proxy, ProxyStream};

use bytes::Bytes;
use fastwebsockets::{
    FragmentCollectorRead, Frame, OpCode, Payload, WebSocket, WebSocketError, WebSocketWrite,
};
use http_body_util::Empty;
use hyper::{
    Request,
    header::{CONNECTION, UPGRADE},
    upgrade::Upgraded,
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, pki_types::ServerName},
};
use url::Url;

use std::sync::{Arc, LazyLock};
use std::time::Duration;

const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

pub(in crate::adapter) const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(in crate::adapter) static TLS_CONNECTOR: LazyLock<TlsConnector> = LazyLock::new(|| {
    let root_store = tokio_rustls::rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );

    let config = ClientConfig::builder()
        .with_root_certificates(root_store)
        .with_no_client_auth();

    TlsConnector::from(Arc::new(config))
});

pub(super) struct WsConnection<R, W> {
    reader: FragmentCollectorRead<R>,
    writer: WebSocketWrite<W>,
    heartbeat: WsHeartbeat,
    frame_tx: RawFrameSender,
    backpressure_timeout: Duration,
}

enum FrameDelivery {
    Sent,
    Closed,
    Overflow,
    HeartbeatFailed(&'static str),
}

impl<R, W> WsConnection<R, W>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    fn new(
        reader: FragmentCollectorRead<R>,
        writer: WebSocketWrite<W>,
        heartbeat_policy: HeartbeatPolicy,
        frame_tx: RawFrameSender,
    ) -> Self {
        Self::new_with_backpressure_timeout(
            reader,
            writer,
            heartbeat_policy,
            frame_tx,
            RAW_FRAME_BACKPRESSURE_TIMEOUT,
        )
    }

    pub(super) fn new_with_backpressure_timeout(
        reader: FragmentCollectorRead<R>,
        writer: WebSocketWrite<W>,
        heartbeat_policy: HeartbeatPolicy,
        frame_tx: RawFrameSender,
        backpressure_timeout: Duration,
    ) -> Self {
        Self {
            reader,
            writer,
            heartbeat: WsHeartbeat::new(heartbeat_policy, Instant::now()),
            frame_tx,
            backpressure_timeout,
        }
    }

    pub(super) async fn run(self) {
        let Self {
            mut reader,
            mut writer,
            mut heartbeat,
            mut frame_tx,
            backpressure_timeout,
        } = self;

        loop {
            let mut no_control_send =
                |_frame: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
            let mut read_future = Box::pin(reader.read_frame(&mut no_control_send));

            let outcome = loop {
                let deadline = heartbeat.next_deadline();

                tokio::select! {
                    biased;
                    result = &mut read_future => break Ok(result),
                    _ = tokio::time::sleep_until(deadline) => {
                        if let Err(reason) = apply_heartbeat_action(&mut heartbeat, &mut writer).await {
                            break Err(reason);
                        }
                    }
                }
            };

            drop(read_future);

            let message = match outcome {
                Ok(Ok(message)) => message,
                Ok(Err(error)) => {
                    frame_tx.emit_error(format!("Error reading frame: {error}"));
                    break;
                }
                Err(reason) => {
                    frame_tx.emit_error(reason.to_string());
                    break;
                }
            };

            heartbeat.mark_activity(Instant::now());

            let keep_connection = match message.opcode {
                OpCode::Text => {
                    let payload = Vec::from(&message.payload[..]);
                    match deliver_raw_frame(
                        &mut frame_tx,
                        &mut heartbeat,
                        &mut writer,
                        Ok(payload),
                        backpressure_timeout,
                    )
                    .await
                    {
                        FrameDelivery::Sent => true,
                        FrameDelivery::Closed => false,
                        FrameDelivery::Overflow => {
                            frame_tx.force_fail(RAW_FRAME_BACKPRESSURE_ERROR.to_string());
                            false
                        }
                        FrameDelivery::HeartbeatFailed(reason) => {
                            frame_tx.emit_error(reason.to_string());
                            false
                        }
                    }
                }
                OpCode::Ping => {
                    let payload = Vec::from(message.payload);
                    if writer
                        .write_frame(Frame::pong(Payload::Owned(payload)))
                        .await
                        .is_err()
                    {
                        frame_tx.emit_error(HEARTBEAT_PONG_FAILED_REASON.into());
                        false
                    } else {
                        match frame_tx.try_send(Ok(Vec::new())) {
                            RawTrySend::Sent | RawTrySend::Full(_) => true,
                            RawTrySend::Closed => false,
                        }
                    }
                }
                OpCode::Close => {
                    let payload = Vec::from(message.payload);
                    let close_reason = format_close_frame_reason(&payload);
                    let _ = writer
                        .write_frame(Frame::close_raw(Payload::Owned(payload)))
                        .await;
                    frame_tx.emit_error(close_reason);
                    false
                }
                _ => true,
            };

            if !keep_connection {
                break;
            }

            if let Err(reason) = apply_heartbeat_action(&mut heartbeat, &mut writer).await {
                frame_tx.emit_error(reason.to_string());
                break;
            }
        }
    }
}

async fn deliver_raw_frame<W>(
    frame_tx: &mut RawFrameSender,
    heartbeat: &mut WsHeartbeat,
    writer: &mut WebSocketWrite<W>,
    mut frame: RawFrame,
    backpressure_timeout: Duration,
) -> FrameDelivery
where
    W: AsyncWrite + Unpin,
{
    let mut overflow_deadline: Option<Instant> = None;
    loop {
        match frame_tx.try_send(frame) {
            RawTrySend::Sent => return FrameDelivery::Sent,
            RawTrySend::Closed => return FrameDelivery::Closed,
            RawTrySend::Full(returned) => {
                frame = returned;
                let now = Instant::now();
                if now >= heartbeat.next_deadline() {
                    if let Err(reason) = apply_heartbeat_action(heartbeat, writer).await {
                        return FrameDelivery::HeartbeatFailed(reason);
                    }
                    continue;
                }
                let deadline = *overflow_deadline.get_or_insert_with(|| now + backpressure_timeout);
                if now >= deadline {
                    return FrameDelivery::Overflow;
                }
                let wait_until = heartbeat.next_deadline().min(deadline);
                let frame_len = raw_frame_len(&frame);
                tokio::select! {
                    biased;
                    ready = frame_tx.wait_ready(frame_len) => {
                        if ready.is_err() {
                            return FrameDelivery::Closed;
                        }
                    }
                    _ = tokio::time::sleep_until(wait_until) => {}
                }
            }
        }
    }
}

async fn apply_heartbeat_action<W>(
    heartbeat: &mut WsHeartbeat,
    writer: &mut WebSocketWrite<W>,
) -> Result<(), &'static str>
where
    W: AsyncWrite + Unpin,
{
    match heartbeat.deadline_action(Instant::now()) {
        HeartbeatAction::SendPing(ping) => {
            write_heartbeat_ping(writer, ping)
                .await
                .map_err(|_| HEARTBEAT_SEND_FAILED_REASON)?;
            heartbeat.record_ping_sent(Instant::now());
            Ok(())
        }
        HeartbeatAction::Timeout => Err(HEARTBEAT_TIMEOUT_REASON),
        HeartbeatAction::Wait => Ok(()),
    }
}

async fn write_heartbeat_ping<W>(
    writer: &mut WebSocketWrite<W>,
    ping_payload: PingPayload,
) -> Result<(), WebSocketError>
where
    W: AsyncWrite + Unpin,
{
    let PingPayload::Text(payload) = ping_payload;
    let frame = Frame::text(Payload::Borrowed(payload));

    writer.write_frame(frame).await
}

fn format_close_frame_reason(payload: &[u8]) -> String {
    const MAX_CLOSE_REASON_CHARS: usize = 512;
    match payload {
        [] => "Connection closed by peer: no status code or reason".to_string(),
        [_] => "Connection closed by peer: invalid close payload (one byte)".to_string(),
        [code_high, code_low, reason @ ..] => {
            let code = u16::from_be_bytes([*code_high, *code_low]);
            let close_code = fastwebsockets::CloseCode::from(code);
            let reason = match std::str::from_utf8(reason) {
                Ok("") => "no reason".to_string(),
                Ok(reason) => {
                    let mut chars = reason.chars();
                    let preview: String = chars.by_ref().take(MAX_CLOSE_REASON_CHARS).collect();
                    let suffix = if chars.next().is_some() {
                        " (truncated)"
                    } else {
                        ""
                    };
                    format!("reason={preview:?}{suffix}")
                }
                Err(_) => format!("reason=<invalid UTF-8, {} bytes>", reason.len()),
            };

            format!("Connection closed by peer: code={code} ({close_code:?}), {reason}")
        }
    }
}

pub(in crate::adapter) enum WsTransport {
    Network(WebSocket<TokioIo<Upgraded>>),
    #[cfg(test)]
    Test(WebSocket<tokio::io::DuplexStream>),
}

async fn run_ws_connection<S>(
    websocket: WebSocket<S>,
    heartbeat_policy: HeartbeatPolicy,
    frame_tx: RawFrameSender,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut reader, writer) = websocket.split(tokio::io::split);
    reader.set_auto_pong(false);
    reader.set_auto_close(false);

    let reader = FragmentCollectorRead::new(reader);
    WsConnection::new(reader, writer, heartbeat_policy, frame_tx)
        .run()
        .await;
}

impl WsTransport {
    #[cfg(test)]
    pub(in crate::adapter) fn from_duplex(stream: tokio::io::DuplexStream) -> Self {
        Self::Test(WebSocket::after_handshake(
            stream,
            fastwebsockets::Role::Client,
        ))
    }

    /// Reads frames, handles heartbeat and Ping/Pong at transport level,
    /// forwards text frames to the processor task.
    pub(super) async fn read_frame(
        self,
        heartbeat_policy: HeartbeatPolicy,
        frame_tx: RawFrameSender,
    ) {
        match self {
            WsTransport::Network(websocket) => {
                run_ws_connection(websocket, heartbeat_policy, frame_tx).await;
            }
            #[cfg(test)]
            WsTransport::Test(websocket) => {
                run_ws_connection(websocket, heartbeat_policy, frame_tx).await;
            }
        }
    }

    pub(in crate::adapter) async fn write_frame(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<(), WebSocketError> {
        match self {
            WsTransport::Network(websocket) => websocket.write_frame(frame).await,
            #[cfg(test)]
            WsTransport::Test(websocket) => websocket.write_frame(frame).await,
        }
    }

    pub(in crate::adapter) async fn establish(
        domain: &str,
        url: &str,
        proxy_cfg: Option<&Proxy>,
    ) -> Result<Self, AdapterError> {
        let parsed = Url::parse(url).map_err(|e| AdapterError::InvalidRequest(e.to_string()))?;

        let url_host = parsed.host_str().ok_or_else(|| {
            AdapterError::InvalidRequest("Missing host in websocket URL".to_string())
        })?;

        if !url_host.eq_ignore_ascii_case(domain) {
            return Err(AdapterError::InvalidRequest(format!(
                "WebSocket URL host mismatch: url_host={url_host}, domain_arg={domain}"
            )));
        }

        let target_port = parsed.port_or_known_default().ok_or_else(|| {
            AdapterError::InvalidRequest("Missing port for websocket URL".to_string())
        })?;

        let tcp_stream = ProxyStream::connect_tcp(domain, target_port, proxy_cfg).await?;

        match parsed.scheme() {
            "wss" => {
                let tls_stream = tokio::time::timeout(
                    TLS_HANDSHAKE_TIMEOUT,
                    Self::upgrade_to_tls(tcp_stream, domain),
                )
                .await
                .map_err(|_| {
                    AdapterError::WebsocketError("TLS handshake to target timed out".to_string())
                })??;

                tokio::time::timeout(
                    WS_HANDSHAKE_TIMEOUT,
                    Self::handshake_tls(tls_stream, domain, &parsed),
                )
                .await
                .map_err(|_| {
                    AdapterError::WebsocketError("WebSocket handshake timed out".to_string())
                })?
            }
            "ws" => tokio::time::timeout(
                WS_HANDSHAKE_TIMEOUT,
                Self::handshake_tcp(tcp_stream, domain, &parsed),
            )
            .await
            .map_err(|_| {
                AdapterError::WebsocketError("WebSocket handshake timed out".to_string())
            })?,
            _ => Err(AdapterError::InvalidRequest(
                "Invalid scheme for websocket URL".to_string(),
            )),
        }
    }

    async fn upgrade_to_tls(
        stream: ProxyStream,
        domain: &str,
    ) -> Result<Box<tokio_rustls::client::TlsStream<ProxyStream>>, AdapterError> {
        let server_name = ServerName::try_from(domain.to_owned())
            .map_err(|_| AdapterError::ParseError("invalid dnsname".to_string()))?;

        let tls_stream = TLS_CONNECTOR
            .connect(server_name, stream)
            .await
            .map_err(|e| AdapterError::WebsocketError(e.to_string()))?;

        Ok(Box::new(tls_stream))
    }

    async fn handshake_tcp(
        stream: ProxyStream,
        domain: &str,
        parsed: &Url,
    ) -> Result<Self, AdapterError> {
        let req = Self::build_ws_request(domain, parsed)?;
        let exec = TokioExecutor::new();
        let (ws, _http_resp) = fastwebsockets::handshake::client(&exec, req, stream)
            .await
            .map_err(|e| AdapterError::WebsocketError(e.to_string()))?;
        Ok(Self::Network(ws))
    }

    async fn handshake_tls(
        tls: Box<tokio_rustls::client::TlsStream<ProxyStream>>,
        domain: &str,
        parsed: &Url,
    ) -> Result<Self, AdapterError> {
        let req = Self::build_ws_request(domain, parsed)?;
        let exec = TokioExecutor::new();
        let (ws, _http_resp) = fastwebsockets::handshake::client(&exec, req, tls)
            .await
            .map_err(|e| AdapterError::WebsocketError(e.to_string()))?;
        Ok(Self::Network(ws))
    }

    fn build_ws_request(domain: &str, parsed: &Url) -> Result<Request<Empty<Bytes>>, AdapterError> {
        let mut path_and_query = parsed.path().to_string();
        if let Some(q) = parsed.query() {
            path_and_query.push('?');
            path_and_query.push_str(q);
        }
        if path_and_query.is_empty() {
            path_and_query.push('/');
        }

        let host_header = match parsed.port() {
            Some(explicit_port) => {
                let default_port = parsed.port_or_known_default().unwrap_or(explicit_port);
                if explicit_port != default_port {
                    format!("{domain}:{explicit_port}")
                } else {
                    domain.to_string()
                }
            }
            None => domain.to_string(),
        };

        Request::builder()
            .method("GET")
            .uri(path_and_query)
            .header("Host", host_header)
            .header(UPGRADE, "websocket")
            .header(CONNECTION, "upgrade")
            .header(
                "Sec-WebSocket-Key",
                fastwebsockets::handshake::generate_key(),
            )
            .header("Sec-WebSocket-Version", "13")
            .body(Empty::<Bytes>::new())
            .map_err(|e| AdapterError::WebsocketError(e.to_string()))
    }
}
