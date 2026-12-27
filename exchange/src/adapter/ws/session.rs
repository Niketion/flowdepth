//! WebSocket session lifecycle, reconnection, and adapter driving.

#[cfg(all(test, not(feature = "unbounded-channel")))]
use super::event_queue::event_channel_with_capacity;
use super::event_queue::{
    EVENT_QUEUE_OVERFLOW_REASON, EventReceiver, EventSender, SendOutcome, event_channel,
    is_critical_event,
};
use super::heartbeat::HeartbeatPolicy;
use super::raw_queue::{
    RAW_FRAME_BACKPRESSURE_TIMEOUT, RAW_FRAME_QUEUE_BYTE_CAPACITY, RAW_FRAME_QUEUE_CAPACITY,
    RawFrame, RawFrameReceiver, raw_frame_channel,
};
use super::transport::WsTransport;
use crate::adapter::{Event, StreamKind};
use futures::StreamExt;
use std::sync::Arc;
use std::time::Duration;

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

pub(in crate::adapter) struct ChannelStream {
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

pub(in crate::adapter) struct WsSession {
    streams: Arc<[StreamKind]>,
}

/// How often [`on_tick`](WsAdapter::on_tick) fires. Also serves as the time-bucket
/// granularity for trade aggregation — trades within one interval are collapsed
/// into a single [`Event::TradesReceived`].
pub(super) const ADAPTER_TICK_INTERVAL: Duration = Duration::from_micros(33_333);

pub(in crate::adapter) trait WsAdapter {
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
    /// This is where **trade adapters** flush their [`TradeBuffer`](super::TradeBuffer) — trades are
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
    /// Trade adapters only buffer into [`TradeBuffer`](super::TradeBuffer) here and return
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

const MAX_DRAIN_PER_TICK: usize = 256;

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
#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionFlow {
    Continue,
    Stop,
}

enum PayloadResult {
    Sent { had_events: bool },
    Exit(ConnectionExit),
}

impl WsSession {
    pub(in crate::adapter) fn new(streams: Arc<[StreamKind]>) -> Self {
        Self { streams }
    }

    pub(in crate::adapter) fn run<A: WsAdapter + Send + 'static>(
        self,
        adapter: A,
    ) -> ChannelStream {
        self.run_with_config(adapter, event_channel(), RAW_FRAME_BACKPRESSURE_TIMEOUT)
    }

    #[cfg(all(test, not(feature = "unbounded-channel")))]
    pub(in crate::adapter) fn run_with_test_limits<A: WsAdapter + Send + 'static>(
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
        adapter: A,
        event_queue: (EventSender, EventReceiver),
        critical_send_timeout: Duration,
    ) -> ChannelStream {
        let (event_tx, event_rx) = event_queue;
        let runner = SessionRunner::new(adapter, self.streams, event_tx, critical_send_timeout);

        let task = tokio::spawn(runner.run());

        ChannelStream {
            receiver: event_rx,
            task,
        }
    }
}

struct SessionRunner<A> {
    adapter: A,
    streams: Arc<[StreamKind]>,
    event_tx: EventSender,
    critical_send_timeout: Duration,
    backoff: ReconnectBackoff,
    disconnect_count: u32,
    last_disconnect_instant: Option<std::time::Instant>,
    attempt: u32,
}

impl<A: WsAdapter + Send + 'static> SessionRunner<A> {
    fn new(
        adapter: A,
        streams: Arc<[StreamKind]>,
        event_tx: EventSender,
        critical_send_timeout: Duration,
    ) -> Self {
        Self {
            adapter,
            streams,
            event_tx,
            critical_send_timeout,
            backoff: ReconnectBackoff::new(),
            disconnect_count: 0,
            last_disconnect_instant: None,
            attempt: 0,
        }
    }

    async fn run(mut self) {
        if self.streams.is_empty() {
            let streams = self.streams;
            let _ = self
                .event_tx
                .send_critical_async(Event::Disconnected(
                    streams,
                    "Empty stream payload".to_string(),
                ))
                .await;
            return;
        }

        loop {
            if !self.event_tx.wait_for_capacity().await {
                return;
            }

            self.attempt += 1;
            let attempt = self.attempt;
            log::info!(
                "WS ReconnectAttempt | attempt={attempt} backoff_next={:?}",
                self.backoff.peek_delay()
            );

            let transport = match self.adapter.connect().await {
                Ok(transport) => transport,
                Err(reason) => {
                    if matches!(self.handle_connect_failure(reason).await, SessionFlow::Stop) {
                        return;
                    }
                    continue;
                }
            };

            if matches!(self.run_connection(transport).await, SessionFlow::Stop) {
                return;
            }
        }
    }

    async fn handle_connect_failure(&mut self, reason: String) -> SessionFlow {
        self.disconnect_count += 1;
        let disconnect_count = self.disconnect_count;
        log::warn!(
            "WS ConnectFailed | reason={reason} count={disconnect_count} backoff_next={:?}",
            self.backoff.peek_delay()
        );
        if matches!(
            self.event_tx
                .send_critical_async(Event::Disconnected(Arc::clone(&self.streams), reason))
                .await,
            SendOutcome::Closed
        ) {
            return SessionFlow::Stop;
        }
        let delay = self.backoff.delay();
        self.backoff.record_failure();
        let attempt = self.attempt;
        log::info!("WS ReconnectScheduled | attempt={attempt} delay={delay:?}");
        tokio::time::sleep(delay).await;
        SessionFlow::Continue
    }

    async fn run_connection(&mut self, transport: WsTransport) -> SessionFlow {
        let heartbeat_policy = self.adapter.heartbeat_policy();

        let (frame_tx, mut frame_rx) =
            raw_frame_channel(RAW_FRAME_QUEUE_CAPACITY, RAW_FRAME_QUEUE_BYTE_CAPACITY);
        let mut io_handle = AbortOnDrop::new(tokio::spawn(
            transport.read_frame(heartbeat_policy, frame_tx),
        ));

        let initial_failure = self.send_initial_events().await;

        let tick_interval = self.adapter.tick_interval();
        let (connection_exit, data_received) = self
            .drive_connection(&mut frame_rx, initial_failure, tick_interval)
            .await;

        shutdown_io_task(&mut io_handle).await;

        let reason = match connection_exit {
            ConnectionExit::Closed => return SessionFlow::Stop,
            ConnectionExit::Disconnected(reason) => reason,
        };

        self.handle_disconnect(reason, data_received).await
    }

    async fn send_initial_events(&mut self) -> Option<ConnectionExit> {
        let mut initial_failure: Option<ConnectionExit> = None;
        let events = self.adapter.on_connected().await;
        match send_events_while_connected(&mut self.event_tx, events, self.critical_send_timeout)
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
                &mut self.event_tx,
                Event::Connected(Arc::clone(&self.streams)),
                self.critical_send_timeout,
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
        initial_failure
    }

    async fn drive_connection(
        &mut self,
        frame_rx: &mut RawFrameReceiver,
        initial_failure: Option<ConnectionExit>,
        tick_interval: Duration,
    ) -> (ConnectionExit, bool) {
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
                        self.handle_tick(&mut tick_sleep, tick_interval).await
                    }
                    frame = frame_rx.next() => {
                        self.handle_frame(frame_rx, frame, &mut data_received).await
                    }
                    _ = &mut stability_timer, if !is_stable => {
                        is_stable = true;
                        self.handle_stable(connected_at);
                        None
                    }
                };
                if let Some(exit) = exit {
                    break exit;
                }
            },
        };

        (connection_exit, data_received)
    }

    async fn handle_tick(
        &mut self,
        tick_sleep: &mut std::pin::Pin<&mut tokio::time::Sleep>,
        tick_interval: Duration,
    ) -> Option<ConnectionExit> {
        let events = self.adapter.on_tick().await;
        match send_events_while_connected(&mut self.event_tx, events, self.critical_send_timeout)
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

    async fn handle_frame(
        &mut self,
        frame_rx: &mut RawFrameReceiver,
        frame: Option<RawFrame>,
        data_received: &mut bool,
    ) -> Option<ConnectionExit> {
        match frame {
            Some(Ok(payload)) => {
                if !payload.is_empty() {
                    match self.process_payload(&payload).await {
                        PayloadResult::Sent { had_events } => {
                            if had_events {
                                *data_received = true;
                                self.backoff.record_success();
                            }
                        }
                        PayloadResult::Exit(exit) => return Some(exit),
                    }
                }
                self.drain_frames(frame_rx, data_received).await
            }
            Some(Err(reason)) => Some(ConnectionExit::Disconnected(reason)),
            None => Some(ConnectionExit::Disconnected("I/O task exited".to_string())),
        }
    }

    async fn drain_frames(
        &mut self,
        frame_rx: &mut RawFrameReceiver,
        data_received: &mut bool,
    ) -> Option<ConnectionExit> {
        let mut drained = 0;
        while drained < MAX_DRAIN_PER_TICK {
            let Some(drain) = frame_rx.try_recv() else {
                break;
            };
            drained += 1;
            match drain {
                Ok(payload) => {
                    if payload.is_empty() {
                        continue;
                    }
                    match self.process_payload(&payload).await {
                        PayloadResult::Sent { had_events } => {
                            if had_events {
                                *data_received = true;
                                self.backoff.record_success();
                            }
                        }
                        PayloadResult::Exit(exit) => return Some(exit),
                    }
                }
                Err(reason) => {
                    return Some(ConnectionExit::Disconnected(reason));
                }
            }
        }
        None
    }

    async fn process_payload(&mut self, payload: &[u8]) -> PayloadResult {
        match self.adapter.on_text(payload).await {
            Ok(events) => {
                let had_events = !events.is_empty();
                match send_events_while_connected(
                    &mut self.event_tx,
                    events,
                    self.critical_send_timeout,
                )
                .await
                {
                    EventSendResult::Sent => PayloadResult::Sent { had_events },
                    EventSendResult::Overflow => PayloadResult::Exit(ConnectionExit::Disconnected(
                        EVENT_QUEUE_OVERFLOW_REASON.to_string(),
                    )),
                    EventSendResult::Closed => PayloadResult::Exit(ConnectionExit::Closed),
                }
            }
            Err(reason) => PayloadResult::Exit(ConnectionExit::Disconnected(reason)),
        }
    }

    fn handle_stable(&mut self, connected_at: std::time::Instant) {
        let connected_for = connected_at.elapsed();
        log::info!("WS Stable | connected_for={connected_for:?}");
        if self.backoff.is_inflated() {
            log::info!("WS BackoffReset | reason=connected_stable connected_for={connected_for:?}");
            self.backoff.record_success();
        }
    }

    async fn handle_disconnect(&mut self, reason: String, data_received: bool) -> SessionFlow {
        self.disconnect_count += 1;

        // Only inflate backoff for genuine failures (no data received).
        // Stable connections that received data before dropping should
        // not increase the reconnection delay.
        if !data_received {
            self.backoff.record_failure();
        }

        let since_last_str = match self.last_disconnect_instant {
            Some(t) => format!("{:?}", t.elapsed()),
            None => "none".to_string(),
        };
        self.last_disconnect_instant = Some(std::time::Instant::now());

        let disconnect_count = self.disconnect_count;
        log::warn!(
            "WS ReconnectDiag | reason={reason} count={disconnect_count} since_last={since_last_str} backoff_next={:?}",
            self.backoff.peek_delay()
        );

        let events = self.adapter.on_disconnected(&reason).await;
        for event in events {
            if matches!(
                send_event_after_disconnect(&mut self.event_tx, event).await,
                SendOutcome::Closed
            ) {
                return SessionFlow::Stop;
            }
        }
        if matches!(
            self.event_tx
                .send_critical_async(Event::Disconnected(Arc::clone(&self.streams), reason))
                .await,
            SendOutcome::Closed
        ) {
            return SessionFlow::Stop;
        }

        let delay = self.backoff.delay();
        let attempt = self.attempt;
        log::info!("WS ReconnectScheduled | attempt={attempt} delay={delay:?}");
        tokio::time::sleep(delay).await;
        SessionFlow::Continue
    }
}

async fn shutdown_io_task(io_handle: &mut AbortOnDrop) {
    if io_handle.is_finished() {
        if let Err(e) = io_handle.join().await {
            log::error!("WebSocket I/O task panicked (reconnecting): {e}");
        }
    } else {
        io_handle.abort();
        let _ = io_handle.join().await;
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
