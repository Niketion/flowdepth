//! WebSocket transport and session backpressure.
//!
//! By default (without the `unbounded-channel` feature), the raw inbound frame
//! queue is bounded by `RAW_FRAME_QUEUE_CAPACITY` slots and
//! `RAW_FRAME_QUEUE_BYTE_CAPACITY` bytes. While the queue is full, the I/O task
//! keeps servicing heartbeats and fails the connection with an explicit
//! backpressure error after `RAW_FRAME_BACKPRESSURE_TIMEOUT`. The event queue is
//! bounded and event-aware: depth snapshots and same-timestamp candles coalesce,
//! trade batches merge in order up to a cap, critical control/quality events are
//! never dropped, and unsafe overflow is reported so the session reconnects.
//!
//! With `feature = "unbounded-channel"`, both queues are unbounded pass-through
//! channels: every event is delivered in FIFO order with no coalescing, drops,
//! or overflow.

mod event_queue;
mod raw_queue;

#[cfg(test)]
mod tests;

use crate::adapter::{AdapterError, Event, StreamKind};
use crate::proxy::{Proxy, ProxyStream};
use crate::unit::qty::QtyNormalization;
use crate::{Ticker, TickerInfo, Trade, UnixMs};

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
use rustc_hash::FxHashMap;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, pki_types::ServerName},
};
use url::Url;

use futures::StreamExt;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

#[cfg(all(test, not(feature = "unbounded-channel")))]
use event_queue::event_channel_with_capacity;
use event_queue::{
    EVENT_QUEUE_OVERFLOW_REASON, EventReceiver, EventSender, SendOutcome, event_channel,
    is_critical_event,
};
use raw_queue::{
    RAW_FRAME_BACKPRESSURE_ERROR, RAW_FRAME_BACKPRESSURE_TIMEOUT, RAW_FRAME_QUEUE_BYTE_CAPACITY,
    RAW_FRAME_QUEUE_CAPACITY, RawFrame, RawFrameSender, RawTrySend, raw_frame_channel,
    raw_frame_len,
};

const HEARTBEAT_SEND_FAILED_REASON: &str = "Failed to send heartbeat ping";
const HEARTBEAT_PONG_FAILED_REASON: &str = "Failed to reply pong";
const HEARTBEAT_TIMEOUT_REASON: &str = "Heartbeat timeout (no websocket activity)";

const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const MAX_DRAIN_PER_TICK: usize = 256;

pub(super) static TLS_CONNECTOR: LazyLock<TlsConnector> = LazyLock::new(|| {
    let root_store = tokio_rustls::rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );

    let config = ClientConfig::builder()
        .with_root_certificates(root_store)
        .with_no_client_auth();

    TlsConnector::from(Arc::new(config))
});

/// Aborts the wrapped task when dropped so cancelled sessions never leak
/// their transport I/O task.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl AbortOnDrop {
    fn new(handle: tokio::task::JoinHandle<()>) -> Self {
        Self(handle)
    }

    fn is_finished(&self) -> bool {
        self.0.is_finished()
    }

    async fn join(&mut self) -> Result<(), tokio::task::JoinError> {
        (&mut self.0).await
    }

    fn abort(&self) {
        self.0.abort();
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) struct ChannelStream {
    receiver: EventReceiver,
    task: tokio::task::JoinHandle<()>,
}

impl futures::Stream for ChannelStream {
    type Item = Event;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.get_mut().receiver).poll_next(cx)
    }
}

impl Drop for ChannelStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone, Debug)]
pub(super) struct WsSession {
    streams: Arc<[StreamKind]>,
}

/// How often [`on_tick`](WsAdapter::on_tick) fires. Also serves as the time-bucket
/// granularity for trade aggregation — trades within one interval are collapsed
/// into a single [`Event::TradesReceived`].
const ADAPTER_TICK_INTERVAL: Duration = Duration::from_micros(33_333);

pub(super) trait WsAdapter {
    /// Selects the transport heartbeat policy for this adapter.
    ///
    /// The session reads this policy after each successful connection. The
    /// policy owns all venue-specific timing and wire-format decisions, while
    /// the shared transport handles frame activity and control replies.
    fn heartbeat_policy(&self) -> HeartbeatPolicy;

    /// Connects to the WebSocket and returns a transport for it.
    /// This will be retried indefinitely until it succeeds, with an exponential backoff
    /// between attempts (base ~500ms, doubling, capped at 30s, with jitter).
    fn connect(&mut self) -> impl std::future::Future<Output = Result<WsTransport, String>> + Send;

    /// Tick interval controlling how often [`on_tick`](WsAdapter::on_tick) is called
    /// and the time-bucket granularity for trade aggregation.
    fn tick_interval(&self) -> Duration {
        ADAPTER_TICK_INTERVAL
    }

    /// Called when a connection is established.
    /// This is called on every successful connection, including after reconnects.
    fn on_connected(&mut self) -> impl std::future::Future<Output = Vec<Event>> + Send;

    /// Called periodically while connected, at the cadence returned by
    /// [`tick_interval`].
    ///
    /// This is where **trade adapters** flush their [`TradeBuffer`] — trades are
    /// batched across one tick interval and emerge as a single
    /// [`Event::TradesReceived`]. Non-trade adapters leave this as the default
    /// no-op because they push events directly in [`on_text`](Self::on_text).
    fn on_tick(&mut self) -> impl std::future::Future<Output = Vec<Event>> + Send {
        async { Vec::new() }
    }

    /// Called when a text message is received.
    ///
    /// Adapters parse incoming data and return resulting `Event`s.
    /// The session loop sends them to the output channel. With the default
    /// bounded, event-aware queue, replaceable depth/kline events coalesce and
    /// trade batches merge in order; unsafe overflow returns
    /// `SendOutcome::Overflow` and makes the session disconnect and resync.
    /// With `feature = "unbounded-channel"`, events pass through unbounded.
    ///
    /// **Flush model**: non-trade adapters return events here directly.
    /// Trade adapters only buffer into [`TradeBuffer`] here and return
    /// events later in [`on_tick`](Self::on_tick).
    fn on_text(
        &mut self,
        payload: &[u8],
    ) -> impl std::future::Future<Output = Result<Vec<Event>, String>> + Send;

    /// Called when the connection is closed or a fatal error occurs.
    fn on_disconnected(
        &mut self,
        reason: &str,
    ) -> impl std::future::Future<Output = Vec<Event>> + Send;
}

enum EventSendResult {
    Sent,
    Overflow,
    Closed,
}

enum ConnectionExit {
    Closed,
    Disconnected(String),
}

async fn send_event_while_connected(
    event_tx: &mut EventSender,
    event: Event,
    critical_send_timeout: Duration,
) -> EventSendResult {
    if is_critical_event(&event) {
        match tokio::time::timeout(critical_send_timeout, event_tx.send_critical_async(event)).await
        {
            Ok(SendOutcome::Closed) => EventSendResult::Closed,
            Ok(SendOutcome::Delivered | SendOutcome::Coalesced) => EventSendResult::Sent,
            Ok(SendOutcome::Overflow) | Err(_) => EventSendResult::Overflow,
        }
    } else {
        match event_tx.send(event) {
            SendOutcome::Delivered | SendOutcome::Coalesced => EventSendResult::Sent,
            SendOutcome::Overflow => EventSendResult::Overflow,
            SendOutcome::Closed => EventSendResult::Closed,
        }
    }
}

async fn send_events_while_connected(
    event_tx: &mut EventSender,
    events: Vec<Event>,
    critical_send_timeout: Duration,
) -> EventSendResult {
    for event in events {
        match send_event_while_connected(event_tx, event, critical_send_timeout).await {
            EventSendResult::Sent => {}
            other => return other,
        }
    }
    EventSendResult::Sent
}

async fn send_event_after_disconnect(event_tx: &mut EventSender, event: Event) -> SendOutcome {
    if is_critical_event(&event) {
        event_tx.send_critical_async(event).await
    } else {
        event_tx.send(event)
    }
}

impl WsSession {
    pub(super) fn new(streams: Arc<[StreamKind]>) -> Self {
        Self { streams }
    }

    pub(super) fn run<A: WsAdapter + Send + 'static>(self, adapter: A) -> ChannelStream {
        self.run_with_config(adapter, event_channel(), RAW_FRAME_BACKPRESSURE_TIMEOUT)
    }

    #[cfg(all(test, not(feature = "unbounded-channel")))]
    pub(super) fn run_with_test_limits<A: WsAdapter + Send + 'static>(
        self,
        adapter: A,
        event_capacity: usize,
        critical_send_timeout: Duration,
    ) -> ChannelStream {
        self.run_with_config(
            adapter,
            event_channel_with_capacity(event_capacity),
            critical_send_timeout,
        )
    }

    fn run_with_config<A: WsAdapter + Send + 'static>(
        self,
        mut adapter: A,
        event_queue: (EventSender, EventReceiver),
        critical_send_timeout: Duration,
    ) -> ChannelStream {
        let (event_tx, event_rx) = event_queue;
        let mut event_tx = event_tx;

        let streams = Arc::clone(&self.streams);

        let task = tokio::spawn(async move {
            if streams.is_empty() {
                let _ = event_tx
                    .send_critical_async(Event::Disconnected(
                        streams,
                        "Empty stream payload".to_string(),
                    ))
                    .await;
                return;
            }

            let mut backoff = ReconnectBackoff::new();
            let mut disconnect_count: u32 = 0;
            let mut last_disconnect_instant: Option<std::time::Instant> = None;
            let mut attempt: u32 = 0;

            loop {
                if !event_tx.wait_for_capacity().await {
                    return;
                }

                attempt += 1;
                log::info!(
                    "WS ReconnectAttempt | attempt={attempt} backoff_next={:?}",
                    backoff.peek_delay()
                );

                let transport = match adapter.connect().await {
                    Ok(t) => t,
                    Err(reason) => {
                        disconnect_count += 1;
                        log::warn!(
                            "WS ConnectFailed | reason={reason} count={disconnect_count} backoff_next={:?}",
                            backoff.peek_delay()
                        );
                        if matches!(
                            event_tx
                                .send_critical_async(Event::Disconnected(
                                    Arc::clone(&streams),
                                    reason,
                                ))
                                .await,
                            SendOutcome::Closed
                        ) {
                            return;
                        }
                        let delay = backoff.delay();
                        backoff.record_failure();
                        log::info!("WS ReconnectScheduled | attempt={attempt} delay={delay:?}");
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                };

                let heartbeat_policy = adapter.heartbeat_policy();

                let (frame_tx, mut frame_rx) =
                    raw_frame_channel(RAW_FRAME_QUEUE_CAPACITY, RAW_FRAME_QUEUE_BYTE_CAPACITY);
                let mut io_handle = AbortOnDrop::new(tokio::spawn(
                    transport.read_frame(heartbeat_policy, frame_tx),
                ));

                let mut initial_failure: Option<ConnectionExit> = None;
                match send_events_while_connected(
                    &mut event_tx,
                    adapter.on_connected().await,
                    critical_send_timeout,
                )
                .await
                {
                    EventSendResult::Sent => {}
                    EventSendResult::Overflow => {
                        initial_failure = Some(ConnectionExit::Disconnected(
                            EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                        ));
                    }
                    EventSendResult::Closed => {
                        initial_failure = Some(ConnectionExit::Closed);
                    }
                }
                if initial_failure.is_none() {
                    match send_event_while_connected(
                        &mut event_tx,
                        Event::Connected(Arc::clone(&streams)),
                        critical_send_timeout,
                    )
                    .await
                    {
                        EventSendResult::Sent => {}
                        EventSendResult::Overflow => {
                            initial_failure = Some(ConnectionExit::Disconnected(
                                EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                            ));
                        }
                        EventSendResult::Closed => {
                            initial_failure = Some(ConnectionExit::Closed);
                        }
                    }
                }

                let tick_interval = adapter.tick_interval();
                let tick_sleep = tokio::time::sleep(tick_interval);
                tokio::pin!(tick_sleep);

                // Track connection stability for backoff reset.
                let connected_at = std::time::Instant::now();
                let stability_timer = tokio::time::sleep(ReconnectBackoff::STABLE_THRESHOLD);
                tokio::pin!(stability_timer);
                let mut is_stable = false;
                let mut data_received = false;

                let connection_exit = match initial_failure {
                    Some(exit) => exit,
                    None => loop {
                        let exit = tokio::select! {
                            biased;
                            // Raw trade streams can remain continuously ready on active symbols.
                            // Service the batching timer first so detector traffic cannot starve
                            // legacy TradesReceived events used by bubbles, footprint and CVD.
                            _ = &mut tick_sleep => {
                                let events = adapter.on_tick().await;
                                match send_events_while_connected(
                                    &mut event_tx,
                                    events,
                                    critical_send_timeout,
                                )
                                .await
                                {
                                    EventSendResult::Sent => {
                                        tick_sleep
                                            .as_mut()
                                            .reset(tokio::time::Instant::now() + tick_interval);
                                        None
                                    }
                                    EventSendResult::Overflow => Some(ConnectionExit::Disconnected(
                                        EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                                    )),
                                    EventSendResult::Closed => Some(ConnectionExit::Closed),
                                }
                            }
                            frame = frame_rx.next() => {
                                let mut exit: Option<ConnectionExit> = None;

                                match frame {
                                    Some(Ok(payload)) => {
                                        if !payload.is_empty() {
                                            match adapter.on_text(&payload).await {
                                                Ok(events) => {
                                                    let had_events = !events.is_empty();
                                                    match send_events_while_connected(
                                                        &mut event_tx,
                                                        events,
                                                        critical_send_timeout,
                                                    )
                                                    .await
                                                    {
                                                        EventSendResult::Sent => {
                                                            if had_events {
                                                                data_received = true;
                                                                backoff.record_success();
                                                            }
                                                        }
                                                        EventSendResult::Overflow => {
                                                            exit = Some(ConnectionExit::Disconnected(
                                                                EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                                                            ));
                                                        }
                                                        EventSendResult::Closed => {
                                                            exit = Some(ConnectionExit::Closed);
                                                        }
                                                    }
                                                }
                                                Err(reason) => {
                                                    exit = Some(ConnectionExit::Disconnected(reason));
                                                }
                                            }
                                        }

                                        if exit.is_none() {
                                            let mut drained = 0;
                                            while drained < MAX_DRAIN_PER_TICK {
                                                let Some(drain) = frame_rx.try_recv() else { break };
                                                drained += 1;
                                                match drain {
                                                    Ok(payload) => {
                                                        if payload.is_empty() {
                                                            continue;
                                                        }
                                                        match adapter.on_text(&payload).await {
                                                            Ok(events) => {
                                                                let had_events = !events.is_empty();
                                                                match send_events_while_connected(
                                                                    &mut event_tx,
                                                                    events,
                                                                    critical_send_timeout,
                                                                )
                                                                .await
                                                                {
                                                                    EventSendResult::Sent => {
                                                                        if had_events {
                                                                            data_received = true;
                                                                            backoff.record_success();
                                                                        }
                                                                    }
                                                                    EventSendResult::Overflow => {
                                                                        exit = Some(ConnectionExit::Disconnected(
                                                                            EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                                                                        ));
                                                                        break;
                                                                    }
                                                                    EventSendResult::Closed => {
                                                                        exit = Some(ConnectionExit::Closed);
                                                                        break;
                                                                    }
                                                                }
                                                            }
                                                            Err(reason) => {
                                                                exit = Some(ConnectionExit::Disconnected(reason));
                                                                break;
                                                            }
                                                        }
                                                    }
                                                    Err(reason) => {
                                                        exit = Some(ConnectionExit::Disconnected(reason));
                                                        break;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Some(Err(reason)) => {
                                        exit = Some(ConnectionExit::Disconnected(reason));
                                    }
                                    None => {
                                        exit = Some(ConnectionExit::Disconnected(
                                            "I/O task exited".to_string(),
                                        ));
                                    }
                                }
                                exit
                            }
                            _ = &mut stability_timer, if !is_stable => {
                                is_stable = true;
                                let connected_for = connected_at.elapsed();
                                log::info!(
                                    "WS Stable | connected_for={connected_for:?}"
                                );
                                if backoff.is_inflated() {
                                    log::info!(
                                        "WS BackoffReset | reason=connected_stable connected_for={connected_for:?}"
                                    );
                                    backoff.record_success();
                                }
                                None
                            }
                        };
                        if let Some(exit) = exit {
                            break exit;
                        }
                    },
                };

                if io_handle.is_finished() {
                    if let Err(e) = io_handle.join().await {
                        log::error!("WebSocket I/O task panicked (reconnecting): {e}");
                    }
                } else {
                    io_handle.abort();
                    let _ = io_handle.join().await;
                }

                let reason = match connection_exit {
                    ConnectionExit::Closed => return,
                    ConnectionExit::Disconnected(reason) => reason,
                };

                disconnect_count += 1;

                // Only inflate backoff for genuine failures (no data received).
                // Stable connections that received data before dropping should
                // not increase the reconnection delay.
                if !data_received {
                    backoff.record_failure();
                }

                let since_last_str = match last_disconnect_instant {
                    Some(t) => format!("{:?}", t.elapsed()),
                    None => "none".to_string(),
                };
                last_disconnect_instant = Some(std::time::Instant::now());

                log::warn!(
                    "WS ReconnectDiag | reason={reason} count={disconnect_count} since_last={since_last_str} backoff_next={:?}",
                    backoff.peek_delay()
                );

                for event in adapter.on_disconnected(&reason).await {
                    if matches!(
                        send_event_after_disconnect(&mut event_tx, event).await,
                        SendOutcome::Closed
                    ) {
                        return;
                    }
                }
                if matches!(
                    event_tx
                        .send_critical_async(Event::Disconnected(Arc::clone(&streams), reason))
                        .await,
                    SendOutcome::Closed
                ) {
                    return;
                }

                let delay = backoff.delay();
                log::info!("WS ReconnectScheduled | attempt={attempt} delay={delay:?}");
                tokio::time::sleep(delay).await;
            }
        });

        ChannelStream {
            receiver: event_rx,
            task,
        }
    }
}

/// Wire representation for an outbound heartbeat payload.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PingPayload {
    /// An application-level text message.
    Text(&'static [u8]),
}

/// Transport-level keepalive strategy for a WebSocket adapter.
///
/// Activity is recorded for every complete inbound frame, including control
/// frames. The policy determines when the connection sends a heartbeat and
/// when a lack of inbound activity is treated as a dead connection.
#[derive(Clone, Copy, Debug)]
pub(super) enum HeartbeatPolicy {
    /// Send an application or control ping at a fixed cadence.
    ///
    /// The next ping is scheduled after the previous write succeeds. The
    /// connection is closed when no complete inbound frame arrives within
    /// `silence_timeout`.
    PeriodicClientPing {
        ping: PingPayload,
        every: Duration,
        silence_timeout: Duration,
    },
    /// Send one application-level ping after inbound traffic has been idle.
    ///
    /// A complete inbound frame returns the policy to idle monitoring. After
    /// a ping is written, the connection waits `response_timeout` for any
    /// complete inbound frame before closing.
    PingAfterIdle {
        ping: PingPayload,
        idle_for: Duration,
        response_timeout: Duration,
    },
    /// Rely on protocol-level pings sent by the server.
    ///
    /// The transport still replies to incoming WebSocket Ping frames, but it
    /// never sends a proactive heartbeat.
    ServerDriven { silence_timeout: Duration },
}

impl HeartbeatPolicy {
    /// Creates a [`PeriodicClientPing`](HeartbeatPolicy::PeriodicClientPing) policy
    /// that sends an application-level text ping.
    pub(super) const fn periodic_text(
        payload: &'static [u8],
        every: Duration,
        silence_timeout: Duration,
    ) -> Self {
        Self::PeriodicClientPing {
            ping: PingPayload::Text(payload),
            every,
            silence_timeout,
        }
    }

    /// Creates a [`PingAfterIdle`](HeartbeatPolicy::PingAfterIdle) policy
    /// that sends an application-level text ping.
    pub(super) const fn ping_after_idle_text(
        payload: &'static [u8],
        idle_for: Duration,
        response_timeout: Duration,
    ) -> Self {
        Self::PingAfterIdle {
            ping: PingPayload::Text(payload),
            idle_for,
            response_timeout,
        }
    }

    /// Creates a [`ServerDriven`](HeartbeatPolicy::ServerDriven) policy
    /// that only observes server-driven activity.
    pub(super) const fn server_driven(silence_timeout: Duration) -> Self {
        Self::ServerDriven { silence_timeout }
    }
}

enum HeartbeatState {
    Periodic { next_ping: Instant },
    IdleMonitoring,
    IdleAwaitingResponse { deadline: Instant },
    ServerDriven,
}

enum HeartbeatAction {
    SendPing(PingPayload),
    Timeout,
    Wait,
}

struct WsHeartbeat {
    policy: HeartbeatPolicy,
    last_activity: Instant,
    state: HeartbeatState,
}

impl WsHeartbeat {
    fn new(policy: HeartbeatPolicy, now: Instant) -> Self {
        let state = match policy {
            HeartbeatPolicy::PeriodicClientPing { every, .. } => HeartbeatState::Periodic {
                next_ping: now + every,
            },
            HeartbeatPolicy::PingAfterIdle { .. } => HeartbeatState::IdleMonitoring,
            HeartbeatPolicy::ServerDriven { .. } => HeartbeatState::ServerDriven,
        };

        Self {
            policy,
            last_activity: now,
            state,
        }
    }

    fn next_deadline(&self) -> Instant {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing {
                    silence_timeout, ..
                },
                HeartbeatState::Periodic { next_ping },
            ) => (self.last_activity + silence_timeout).min(*next_ping),
            (HeartbeatPolicy::PingAfterIdle { idle_for, .. }, HeartbeatState::IdleMonitoring) => {
                self.last_activity + idle_for
            }
            (
                HeartbeatPolicy::PingAfterIdle { .. },
                HeartbeatState::IdleAwaitingResponse { deadline },
            ) => *deadline,
            (HeartbeatPolicy::ServerDriven { silence_timeout }, HeartbeatState::ServerDriven) => {
                self.last_activity + silence_timeout
            }
            (
                HeartbeatPolicy::PeriodicClientPing {
                    silence_timeout, ..
                },
                _,
            ) => self.last_activity + silence_timeout,
            (HeartbeatPolicy::PingAfterIdle { idle_for, .. }, _) => self.last_activity + idle_for,
            (HeartbeatPolicy::ServerDriven { silence_timeout }, _) => {
                self.last_activity + silence_timeout
            }
        }
    }

    fn deadline_action(&self, now: Instant) -> HeartbeatAction {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing {
                    ping,
                    silence_timeout,
                    ..
                },
                HeartbeatState::Periodic { next_ping },
            ) => {
                if now >= self.last_activity + silence_timeout {
                    HeartbeatAction::Timeout
                } else if now >= *next_ping {
                    HeartbeatAction::SendPing(ping)
                } else {
                    HeartbeatAction::Wait
                }
            }
            (
                HeartbeatPolicy::PingAfterIdle { ping, idle_for, .. },
                HeartbeatState::IdleMonitoring,
            ) => {
                if now >= self.last_activity + idle_for {
                    HeartbeatAction::SendPing(ping)
                } else {
                    HeartbeatAction::Wait
                }
            }
            (
                HeartbeatPolicy::PingAfterIdle { .. },
                HeartbeatState::IdleAwaitingResponse { deadline },
            ) => {
                if now >= *deadline {
                    HeartbeatAction::Timeout
                } else {
                    HeartbeatAction::Wait
                }
            }
            (HeartbeatPolicy::ServerDriven { silence_timeout }, HeartbeatState::ServerDriven) => {
                if now >= self.last_activity + silence_timeout {
                    HeartbeatAction::Timeout
                } else {
                    HeartbeatAction::Wait
                }
            }
            _ => HeartbeatAction::Wait,
        }
    }

    fn mark_activity(&mut self, now: Instant) {
        self.last_activity = now;
        if matches!(self.state, HeartbeatState::IdleAwaitingResponse { .. }) {
            self.state = HeartbeatState::IdleMonitoring;
        }
    }

    fn record_ping_sent(&mut self, now: Instant) {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing { every, .. },
                HeartbeatState::Periodic { .. },
            ) => {
                self.state = HeartbeatState::Periodic {
                    next_ping: now + every,
                };
            }
            (
                HeartbeatPolicy::PingAfterIdle {
                    response_timeout, ..
                },
                HeartbeatState::IdleMonitoring,
            ) => {
                self.state = HeartbeatState::IdleAwaitingResponse {
                    deadline: now + response_timeout,
                };
            }
            _ => {}
        }
    }
}

struct WsConnection<R, W> {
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

    fn new_with_backpressure_timeout(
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

    async fn run(self) {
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

pub(super) enum WsTransport {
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
    pub(super) fn from_duplex(stream: tokio::io::DuplexStream) -> Self {
        Self::Test(WebSocket::after_handshake(
            stream,
            fastwebsockets::Role::Client,
        ))
    }

    /// Reads frames, handles heartbeat and Ping/Pong at transport level,
    /// forwards text frames to the processor task.
    async fn read_frame(self, heartbeat_policy: HeartbeatPolicy, frame_tx: RawFrameSender) {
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

    pub(super) async fn write_frame(&mut self, frame: Frame<'_>) -> Result<(), WebSocketError> {
        match self {
            WsTransport::Network(websocket) => websocket.write_frame(frame).await,
            #[cfg(test)]
            WsTransport::Test(websocket) => websocket.write_frame(frame).await,
        }
    }

    pub(super) async fn establish(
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

/// Exponential backoff for WebSocket reconnection attempts.
///
/// Delay doubles on each failure, resets to the initial 500ms on success.
/// Capped at 30s with ±25% multiplicative jitter to spread reconnections
/// across streams when multiple disconnect at once.
struct ReconnectBackoff {
    current: Duration,
}

impl ReconnectBackoff {
    const INITIAL: Duration = Duration::from_millis(500);
    const MAX: Duration = Duration::from_secs(30);
    const JITTER: f32 = 0.25;
    /// How long a connection must remain alive before backoff is reset.
    const STABLE_THRESHOLD: Duration = Duration::from_secs(30);

    fn new() -> Self {
        Self {
            current: Self::INITIAL,
        }
    }

    /// Returns the delay before the next reconnect attempt, with ±jitter applied.
    fn delay(&self) -> Duration {
        let factor = 1.0 + (rand::random::<f32>() * 2.0 - 1.0) * Self::JITTER;
        let secs = self.current.as_secs_f32() * factor;
        Duration::from_secs_f32(secs.max(0.0)).min(Self::MAX)
    }

    /// Doubles the delay (capped) after a failed attempt.
    fn record_failure(&mut self) {
        self.current = (self.current.mul_f32(2.0)).min(Self::MAX);
    }

    /// Resets the delay to the initial value after genuine success
    /// (real market-data events were produced by the connection).
    fn record_success(&mut self) {
        self.current = Self::INITIAL;
    }

    /// Returns the current delay without jitter, for diagnostic logging.
    fn peek_delay(&self) -> Duration {
        self.current.min(Self::MAX)
    }

    /// Returns true if the backoff has been inflated above the initial value.
    fn is_inflated(&self) -> bool {
        self.current > Self::INITIAL
    }
}

pub(super) struct TradeBuffer {
    buffer_map: FxHashMap<Ticker, Vec<Trade>>,
    ticker_info_map: FxHashMap<Ticker, (TickerInfo, QtyNormalization)>,
}

impl TradeBuffer {
    pub(super) fn new(ticker_info_map: FxHashMap<Ticker, (TickerInfo, QtyNormalization)>) -> Self {
        Self {
            buffer_map: FxHashMap::default(),
            ticker_info_map,
        }
    }

    pub(super) fn ticker_info(&self, ticker: &Ticker) -> Option<&(TickerInfo, QtyNormalization)> {
        self.ticker_info_map.get(ticker)
    }

    pub(super) fn push(&mut self, ticker: Ticker, trade: Trade) {
        self.buffer_map.entry(ticker).or_default().push(trade);
    }

    pub(super) fn ticker_infos(&self) -> impl Iterator<Item = TickerInfo> + '_ {
        self.ticker_info_map.values().map(|(info, _)| *info)
    }

    /// Drain all buffered trades, clearing internal buffers.
    ///
    /// Each ticker's trades are collapsed into a single [`Event::TradesReceived`]
    /// keyed by the most recent trade's time rounded down to the nearest
    /// [`ADAPTER_TICK_INTERVAL`] bucket.
    pub(super) fn flush(&mut self) -> Vec<Event> {
        let interval_ms = ADAPTER_TICK_INTERVAL.as_millis() as u64;
        let mut events = Vec::new();

        for (ticker, trades_buffer) in self.buffer_map.iter_mut() {
            if trades_buffer.is_empty() {
                continue;
            }

            let bucket_update_t = trades_buffer
                .iter()
                .map(|t| t.time.as_u64())
                .max()
                .map(|t| UnixMs::new((t / interval_ms) * interval_ms));

            if let Some((ticker_info, _)) = self.ticker_info_map.get(ticker)
                && let Some(update_t) = bucket_update_t
            {
                events.push(Event::TradesReceived(
                    StreamKind::Trades {
                        ticker_info: *ticker_info,
                    },
                    update_t,
                    std::mem::take(trades_buffer).into_boxed_slice(),
                ));
            }
        }

        events
    }
}
