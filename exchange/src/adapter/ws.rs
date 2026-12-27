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

#[cfg(not(feature = "unbounded-channel"))]
use crate::adapter::DepthDiscontinuityReason;
use crate::adapter::{AdapterError, Event, StreamKind};
#[cfg(not(feature = "unbounded-channel"))]
use crate::depth::Depth;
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

#[cfg(not(feature = "unbounded-channel"))]
use crate::orderflow::{NormalizedTradeEvent, OrderFlowDataQuality, OrderFlowEvent};
use futures::StreamExt;
#[cfg(feature = "unbounded-channel")]
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const HEARTBEAT_SEND_FAILED_REASON: &str = "Failed to send heartbeat ping";
const HEARTBEAT_PONG_FAILED_REASON: &str = "Failed to reply pong";
const HEARTBEAT_TIMEOUT_REASON: &str = "Heartbeat timeout (no websocket activity)";

const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const MAX_DRAIN_PER_TICK: usize = 256;

/// Maximum number of raw WebSocket frames buffered between the transport I/O
/// task and the adapter session when the `unbounded-channel` feature is off.
const RAW_FRAME_QUEUE_CAPACITY: usize = 512;
/// Optional byte cap for the bounded raw frame queue; prevents a few very large
/// frames from using excessive memory even when the slot count is below the cap.
const RAW_FRAME_QUEUE_BYTE_CAPACITY: usize = 8 * 1024 * 1024;
/// Maximum time the transport waits for raw-frame queue space while it keeps
/// servicing heartbeats. Sustained backpressure ends the connection with an
/// explicit error so the session reconnects and backfills.
const RAW_FRAME_BACKPRESSURE_TIMEOUT: Duration = Duration::from_secs(2);
const RAW_FRAME_BACKPRESSURE_ERROR: &str = "WebSocket raw frame queue overflow (backpressure)";

/// Bounded event queue slot capacity when the `unbounded-channel` feature is off.
#[cfg(not(feature = "unbounded-channel"))]
const EVENT_QUEUE_CAPACITY: usize = 512;
/// Maximum total number of legacy trades held in queued `TradesReceived` events.
#[cfg(not(feature = "unbounded-channel"))]
const MAX_QUEUED_TRADES: usize = 16_384;
/// Maximum total number of normalized trades held in queued order-flow events.
#[cfg(not(feature = "unbounded-channel"))]
const MAX_QUEUED_ORDERFLOW_TRADES: usize = 16_384;
/// Maximum total number of book delta levels held in queued `BookDelta` events.
#[cfg(not(feature = "unbounded-channel"))]
const MAX_QUEUED_BOOK_DELTA_LEVELS: usize = 65_536;
/// Maximum number of characters retained in a queued `Disconnected` reason.
#[cfg(not(feature = "unbounded-channel"))]
const MAX_DISCONNECT_REASON_CHARS: usize = 512;
/// Disconnect reason used when the bounded event queue cannot accept an event.
const EVENT_QUEUE_OVERFLOW_REASON: &str = "WebSocket event queue overflow (backpressure)";

pub(super) static TLS_CONNECTOR: LazyLock<TlsConnector> = LazyLock::new(|| {
    let root_store = tokio_rustls::rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );

    let config = ClientConfig::builder()
        .with_root_certificates(root_store)
        .with_no_client_auth();

    TlsConnector::from(Arc::new(config))
});

#[cfg(not(feature = "unbounded-channel"))]
const DROP_LOG_INTERVAL: Duration = Duration::from_secs(5);

#[cfg(not(feature = "unbounded-channel"))]
fn lock_unpoisoned<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Structured backpressure telemetry for the bounded event queue.
#[cfg(any(not(feature = "unbounded-channel"), test))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct EventQueueStats {
    coalesced_depth: u64,
    coalesced_kline: u64,
    coalesced_trade_batches: u64,
    orderflow_gaps: u64,
    overflow_resyncs: u64,
    high_water_mark: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "unbounded-channel", allow(dead_code))]
enum SendOutcome {
    Delivered,
    Coalesced,
    Overflow,
    Closed,
}

fn is_critical_event(event: &Event) -> bool {
    matches!(
        event,
        Event::Connected(_)
            | Event::Disconnected(_, _)
            | Event::OrderFlow(crate::orderflow::OrderFlowEvent::Quality { .. })
            | Event::OrderFlow(crate::orderflow::OrderFlowEvent::Reconnect { .. })
    )
}

#[cfg(not(feature = "unbounded-channel"))]
enum CriticalSendOutcome {
    Done(SendOutcome),
    Full(Event),
}

#[cfg(not(feature = "unbounded-channel"))]
struct EventQueueState {
    queue: std::collections::VecDeque<Event>,
    /// Index of the first event after the latest `Connected`/`Disconnected`.
    segment_start: usize,
    queued_trades: usize,
    queued_orderflow_trades: usize,
    queued_book_delta_levels: usize,
    slot_capacity: usize,
    closed: bool,
    waker: Option<std::task::Waker>,
    capacity_waker: Option<std::task::Waker>,
    stats: EventQueueStats,
}

#[cfg(not(feature = "unbounded-channel"))]
fn truncate_disconnect_reason(reason: String) -> String {
    if let Some((byte_idx, _)) = reason.char_indices().nth(MAX_DISCONNECT_REASON_CHARS) {
        let mut truncated = reason[..byte_idx].to_string();
        truncated.push_str(" (truncated)");
        truncated
    } else {
        reason
    }
}

#[cfg(not(feature = "unbounded-channel"))]
fn streams_equal(left: &Arc<[StreamKind]>, right: &Arc<[StreamKind]>) -> bool {
    left.as_ref() == right.as_ref()
}

#[cfg(not(feature = "unbounded-channel"))]
fn book_delta_level_count(delta: &crate::orderflow::BookDeltaEvent) -> usize {
    delta.bids.len().saturating_add(delta.asks.len())
}

#[cfg(not(feature = "unbounded-channel"))]
fn is_homogeneous_orderflow_batch(batch: &[NormalizedTradeEvent]) -> bool {
    batch.first().is_none_or(|first| {
        batch
            .iter()
            .all(|trade| trade.ticker_info == first.ticker_info)
    })
}

#[cfg(not(feature = "unbounded-channel"))]
fn orderflow_batch_ticker(batch: &[NormalizedTradeEvent]) -> Option<TickerInfo> {
    debug_assert!(
        is_homogeneous_orderflow_batch(batch),
        "OrderFlowTrades batch must contain a single ticker"
    );
    batch.first().map(|trade| trade.ticker_info)
}

#[cfg(not(feature = "unbounded-channel"))]
fn debug_assert_homogeneous_orderflow_batch(event: &Event) {
    if let Event::OrderFlowTrades(batch) = event {
        debug_assert!(
            is_homogeneous_orderflow_batch(batch),
            "OrderFlowTrades batch must contain a single ticker"
        );
    }
}

#[cfg(not(feature = "unbounded-channel"))]
fn event_metric_counts(event: &Event) -> (usize, usize, usize) {
    match event {
        Event::TradesReceived(_, _, trades) => (trades.len(), 0, 0),
        Event::OrderFlow(OrderFlowEvent::Trade(_)) => (0, 1, 0),
        Event::OrderFlowTrades(batch) => (0, batch.len(), 0),
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) => (0, 0, book_delta_level_count(delta)),
        _ => (0, 0, 0),
    }
}

#[cfg(not(feature = "unbounded-channel"))]
fn is_replaceable_data_event(event: &Event) -> bool {
    matches!(
        event,
        Event::DepthReceived(_, _, _)
            | Event::DepthDiscontinuous { .. }
            | Event::KlineReceived(_, _)
            | Event::TradesReceived(_, _, _)
            | Event::OrderFlowTrades(_)
            | Event::OrderFlow(OrderFlowEvent::BookDelta(_) | OrderFlowEvent::Trade(_))
    )
}

#[cfg(not(feature = "unbounded-channel"))]
fn event_affects_ticker(event: &Event, ticker_info: TickerInfo) -> bool {
    match event {
        Event::Connected(streams) | Event::Disconnected(streams, _) => streams
            .iter()
            .any(|stream| stream.ticker_info() == ticker_info),
        Event::DepthReceived(stream, _, _)
        | Event::DepthDiscontinuous { stream, .. }
        | Event::KlineReceived(stream, _)
        | Event::TradesReceived(stream, _, _) => stream.ticker_info() == ticker_info,
        Event::OrderFlow(orderflow) => orderflow.ticker_info() == ticker_info,
        Event::OrderFlowTrades(batch) => batch.iter().any(|trade| trade.ticker_info == ticker_info),
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl EventQueueState {
    fn new(slot_capacity: usize) -> Self {
        Self {
            queue: std::collections::VecDeque::new(),
            segment_start: 0,
            queued_trades: 0,
            queued_orderflow_trades: 0,
            queued_book_delta_levels: 0,
            slot_capacity: slot_capacity.max(1),
            closed: false,
            waker: None,
            capacity_waker: None,
            stats: EventQueueStats::default(),
        }
    }

    fn is_full(&self) -> bool {
        self.queue.len() >= self.slot_capacity
    }

    fn update_high_water(&mut self) {
        self.stats.high_water_mark = self.stats.high_water_mark.max(self.queue.len());
    }

    fn record_overflow(&mut self) {
        self.stats.overflow_resyncs = self.stats.overflow_resyncs.saturating_add(1);
    }

    fn find_in_segment(&self, mut predicate: impl FnMut(&Event) -> bool) -> Option<usize> {
        (self.segment_start..self.queue.len()).find(|&idx| predicate(&self.queue[idx]))
    }

    fn add_event_metrics(&mut self, event: &Event) {
        let (trades, orderflow_trades, book_delta_levels) = event_metric_counts(event);
        self.queued_trades = self.queued_trades.saturating_add(trades);
        self.queued_orderflow_trades = self
            .queued_orderflow_trades
            .saturating_add(orderflow_trades);
        self.queued_book_delta_levels = self
            .queued_book_delta_levels
            .saturating_add(book_delta_levels);
    }

    fn subtract_event_metrics(&mut self, event: &Event) {
        let (trades, orderflow_trades, book_delta_levels) = event_metric_counts(event);
        self.queued_trades = self.queued_trades.saturating_sub(trades);
        self.queued_orderflow_trades = self
            .queued_orderflow_trades
            .saturating_sub(orderflow_trades);
        self.queued_book_delta_levels = self
            .queued_book_delta_levels
            .saturating_sub(book_delta_levels);
    }

    fn push_back_counted(&mut self, event: Event) {
        debug_assert!(self.queue.len() < self.slot_capacity);
        debug_assert_homogeneous_orderflow_batch(&event);
        self.add_event_metrics(&event);
        self.queue.push_back(event);
        self.update_high_water();
    }

    fn replace_at(&mut self, idx: usize, event: Event) {
        debug_assert_homogeneous_orderflow_batch(&event);
        let old = std::mem::replace(&mut self.queue[idx], event);
        self.subtract_event_metrics(&old);
        let (trades, orderflow_trades, book_delta_levels) = event_metric_counts(&self.queue[idx]);
        self.queued_trades = self.queued_trades.saturating_add(trades);
        self.queued_orderflow_trades = self
            .queued_orderflow_trades
            .saturating_add(orderflow_trades);
        self.queued_book_delta_levels = self
            .queued_book_delta_levels
            .saturating_add(book_delta_levels);
    }

    fn remove_at(&mut self, idx: usize) -> Option<Event> {
        if idx >= self.queue.len() {
            return None;
        }
        let event = self.queue.remove(idx)?;
        if idx < self.segment_start {
            self.segment_start = self.segment_start.saturating_sub(1);
        }
        self.subtract_event_metrics(&event);
        Some(event)
    }

    fn evict_closed_segment_data(&mut self) -> bool {
        let Some(last_disconnected) = self
            .queue
            .iter()
            .rposition(|event| matches!(event, Event::Disconnected(_, _)))
        else {
            return false;
        };
        let Some(idx) =
            (0..last_disconnected).find(|&idx| is_replaceable_data_event(&self.queue[idx]))
        else {
            return false;
        };
        self.remove_at(idx).is_some()
    }

    fn evict_disconnecting_session_data(&mut self) -> bool {
        let Some(idx) = (self.segment_start..self.queue.len())
            .find(|&idx| is_replaceable_data_event(&self.queue[idx]))
        else {
            return false;
        };
        self.remove_at(idx).is_some()
    }

    fn enqueue_gap(&mut self, ticker_info: TickerInfo, at: UnixMs) {
        let mut idx = self.queue.len();
        while idx > 0 {
            idx -= 1;
            let existing = &self.queue[idx];
            if !event_affects_ticker(existing, ticker_info) {
                continue;
            }
            let trailing_gap = matches!(
                existing,
                Event::OrderFlow(OrderFlowEvent::Quality {
                    ticker_info: existing_ticker,
                    quality: OrderFlowDataQuality::Gap,
                    ..
                }) if *existing_ticker == ticker_info
            );
            if trailing_gap {
                self.replace_at(
                    idx,
                    Event::OrderFlow(OrderFlowEvent::Quality {
                        ticker_info,
                        at,
                        quality: OrderFlowDataQuality::Gap,
                    }),
                );
                self.stats.orderflow_gaps = self.stats.orderflow_gaps.saturating_add(1);
                return;
            }
            break;
        }
        if self.is_full() {
            while self.is_full() && self.evict_closed_segment_data() {}
        }
        if self.is_full() {
            return;
        }
        self.push_back_counted(Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }));
        self.stats.orderflow_gaps = self.stats.orderflow_gaps.saturating_add(1);
    }

    fn shed_book_deltas(&mut self, ticker_info: TickerInfo) {
        let mut idx = self.queue.len();
        while idx > self.segment_start {
            idx -= 1;
            let remove = matches!(
                &self.queue[idx],
                Event::OrderFlow(OrderFlowEvent::BookDelta(delta))
                    if delta.ticker_info == ticker_info
            );
            if remove {
                self.remove_at(idx);
            }
        }
    }

    fn shed_orderflow_trades(&mut self, ticker_info: TickerInfo) {
        let mut idx = self.queue.len();
        while idx > self.segment_start {
            idx -= 1;
            let remove = match &self.queue[idx] {
                Event::OrderFlow(OrderFlowEvent::Trade(trade))
                    if trade.ticker_info == ticker_info =>
                {
                    true
                }
                Event::OrderFlowTrades(batch)
                    if orderflow_batch_ticker(batch) == Some(ticker_info) =>
                {
                    true
                }
                _ => false,
            };
            if remove {
                self.remove_at(idx);
            }
        }
    }

    fn find_orderflow_trade_slot(&self, ticker_info: TickerInfo) -> Option<usize> {
        let mut idx = self.queue.len();
        while idx > self.segment_start {
            idx -= 1;
            match &self.queue[idx] {
                Event::OrderFlowTrades(batch)
                    if orderflow_batch_ticker(batch) == Some(ticker_info) =>
                {
                    return Some(idx);
                }
                Event::OrderFlow(OrderFlowEvent::Trade(trade))
                    if trade.ticker_info == ticker_info =>
                {
                    return Some(idx);
                }
                Event::OrderFlow(OrderFlowEvent::BookDelta(delta))
                    if delta.ticker_info == ticker_info =>
                {
                    return None;
                }
                Event::OrderFlow(OrderFlowEvent::Quality {
                    ticker_info: event_ticker,
                    ..
                }) if *event_ticker == ticker_info => return None,
                Event::OrderFlow(OrderFlowEvent::Reconnect {
                    ticker_info: event_ticker,
                    ..
                }) if *event_ticker == ticker_info => return None,
                _ => {}
            }
        }
        None
    }

    fn push_orderflow_trades(&mut self, batch: Box<[NormalizedTradeEvent]>) -> SendOutcome {
        let Some(first) = batch.first() else {
            if self.is_full() {
                self.record_overflow();
                return SendOutcome::Overflow;
            }
            self.push_back_counted(Event::OrderFlowTrades(batch));
            return SendOutcome::Delivered;
        };
        let ticker_info = first.ticker_info;
        if batch.iter().all(|trade| trade.ticker_info == ticker_info) {
            return self.push_orderflow_trade_input(ticker_info, OrderFlowTradeInput::Batch(batch));
        }

        // Mixed batches arrive from legacy producers. Partition them by ticker
        // in first-seen order while preserving each market's FIFO order, then
        // route every market independently so shedding, coalescing and Gap
        // emission stay isolated per ticker.
        let mut groups: Vec<(TickerInfo, Vec<NormalizedTradeEvent>)> = Vec::new();
        for trade in batch.iter() {
            if let Some((_, trades)) = groups
                .iter_mut()
                .find(|(group_ticker, _)| *group_ticker == trade.ticker_info)
            {
                trades.push(*trade);
            } else {
                groups.push((trade.ticker_info, vec![*trade]));
            }
        }
        let mut any_overflow = false;
        let mut any_coalesced = false;
        for (group_ticker, trades) in groups {
            match self.push_orderflow_trade_input(
                group_ticker,
                OrderFlowTradeInput::Batch(trades.into_boxed_slice()),
            ) {
                SendOutcome::Overflow => any_overflow = true,
                SendOutcome::Coalesced => any_coalesced = true,
                SendOutcome::Delivered | SendOutcome::Closed => {}
            }
        }
        if any_overflow {
            SendOutcome::Overflow
        } else if any_coalesced {
            SendOutcome::Coalesced
        } else {
            SendOutcome::Delivered
        }
    }

    fn push_orderflow_single_trade(&mut self, trade: NormalizedTradeEvent) -> SendOutcome {
        let ticker_info = trade.ticker_info;
        self.push_orderflow_trade_input(ticker_info, OrderFlowTradeInput::Single(trade))
    }

    fn push_orderflow_trade_input(
        &mut self,
        ticker_info: TickerInfo,
        input: OrderFlowTradeInput,
    ) -> SendOutcome {
        let new_count = input.len();
        let gap_at = input.gap_at();
        if self.queued_orderflow_trades.saturating_add(new_count) > MAX_QUEUED_ORDERFLOW_TRADES {
            self.shed_orderflow_trades(ticker_info);
            self.record_overflow();
            self.enqueue_gap(ticker_info, gap_at);
            return SendOutcome::Overflow;
        }
        if let Some(pos) = self.find_orderflow_trade_slot(ticker_info) {
            let new_event = match &self.queue[pos] {
                Event::OrderFlowTrades(existing) => {
                    let mut combined = Vec::with_capacity(existing.len() + new_count);
                    combined.extend_from_slice(existing);
                    input.append_into(&mut combined);
                    Event::OrderFlowTrades(combined.into_boxed_slice())
                }
                Event::OrderFlow(OrderFlowEvent::Trade(old)) => {
                    let mut combined = Vec::with_capacity(1 + new_count);
                    combined.push(*old);
                    input.append_into(&mut combined);
                    Event::OrderFlowTrades(combined.into_boxed_slice())
                }
                _ => unreachable!("trade merge slot must hold a trade event"),
            };
            self.replace_at(pos, new_event);
            return SendOutcome::Coalesced;
        }
        if self.is_full() {
            self.shed_orderflow_trades(ticker_info);
            self.record_overflow();
            self.enqueue_gap(ticker_info, gap_at);
            return SendOutcome::Overflow;
        }
        let event = match input {
            OrderFlowTradeInput::Single(trade) => Event::OrderFlow(OrderFlowEvent::Trade(trade)),
            OrderFlowTradeInput::Batch(batch) => Event::OrderFlowTrades(batch),
        };
        self.push_back_counted(event);
        SendOutcome::Delivered
    }

    fn compact_connected_flap(&mut self, streams: &Arc<[StreamKind]>) -> bool {
        let len = self.queue.len();
        if len < 2 {
            return false;
        }
        let empty_flap = matches!(
            (&self.queue[len - 2], &self.queue[len - 1]),
            (Event::Connected(prev_connected), Event::Disconnected(prev_disconnected, _))
                if streams_equal(prev_connected, streams)
                    && streams_equal(prev_disconnected, streams)
        );
        if !empty_flap {
            return false;
        }
        self.remove_at(len - 2);
        self.push_back_counted(Event::Connected(Arc::clone(streams)));
        self.segment_start = self.queue.len();
        true
    }

    fn push_connected(&mut self, streams: Arc<[StreamKind]>) -> CriticalSendOutcome {
        if self.compact_connected_flap(&streams) {
            return CriticalSendOutcome::Done(SendOutcome::Delivered);
        }
        if self.is_full() {
            while self.is_full() && self.evict_closed_segment_data() {}
            if self.compact_connected_flap(&streams) {
                return CriticalSendOutcome::Done(SendOutcome::Delivered);
            }
        }
        let event = Event::Connected(streams);
        if self.is_full() {
            return CriticalSendOutcome::Full(event);
        }
        self.push_back_counted(event);
        self.segment_start = self.queue.len();
        CriticalSendOutcome::Done(SendOutcome::Delivered)
    }

    fn compact_disconnected_flap(
        &mut self,
        streams: &Arc<[StreamKind]>,
        reason: &mut String,
    ) -> bool {
        let len = self.queue.len();
        if len < 2 {
            return false;
        }
        let empty_flap = matches!(
            (&self.queue[len - 2], &self.queue[len - 1]),
            (Event::Disconnected(prev_disconnected, _), Event::Connected(prev_connected))
                if streams_equal(prev_disconnected, streams)
                    && streams_equal(prev_connected, streams)
        );
        if !empty_flap {
            return false;
        }
        self.remove_at(len - 1);
        if let Some(Event::Disconnected(_, existing_reason)) = self.queue.back_mut() {
            *existing_reason = std::mem::take(reason);
        }
        self.segment_start = self.queue.len();
        true
    }

    fn push_disconnected(
        &mut self,
        streams: Arc<[StreamKind]>,
        reason: String,
    ) -> CriticalSendOutcome {
        let mut reason = truncate_disconnect_reason(reason);
        if let Some(Event::Disconnected(existing_streams, existing_reason)) = self.queue.back_mut()
            && streams_equal(existing_streams, &streams)
        {
            *existing_reason = std::mem::take(&mut reason);
            self.segment_start = self.queue.len();
            return CriticalSendOutcome::Done(SendOutcome::Delivered);
        }
        if self.compact_disconnected_flap(&streams, &mut reason) {
            return CriticalSendOutcome::Done(SendOutcome::Delivered);
        }
        if self.is_full() {
            while self.is_full() && self.evict_closed_segment_data() {}
            if self.compact_disconnected_flap(&streams, &mut reason) {
                return CriticalSendOutcome::Done(SendOutcome::Delivered);
            }
            while self.is_full() && self.evict_disconnecting_session_data() {}
        }
        let event = Event::Disconnected(streams, reason);
        if self.is_full() {
            return CriticalSendOutcome::Full(event);
        }
        self.push_back_counted(event);
        self.segment_start = self.queue.len();
        CriticalSendOutcome::Done(SendOutcome::Delivered)
    }

    fn push_orderflow_critical(&mut self, orderflow: OrderFlowEvent) -> CriticalSendOutcome {
        let ticker_info = orderflow.ticker_info();
        let is_reconnect = matches!(&orderflow, OrderFlowEvent::Reconnect { .. });
        let mut idx = self.queue.len();
        while idx > 0 {
            idx -= 1;
            let existing = &self.queue[idx];
            if !event_affects_ticker(existing, ticker_info) {
                continue;
            }
            let replacement = match (existing, &orderflow) {
                (
                    Event::OrderFlow(OrderFlowEvent::Quality {
                        quality: existing_quality,
                        ..
                    }),
                    OrderFlowEvent::Quality {
                        at,
                        quality: new_quality,
                        ..
                    },
                ) if existing_quality == new_quality => {
                    Some(Event::OrderFlow(OrderFlowEvent::Quality {
                        ticker_info,
                        at: *at,
                        quality: *new_quality,
                    }))
                }
                (
                    Event::OrderFlow(OrderFlowEvent::Reconnect { .. }),
                    OrderFlowEvent::Reconnect { at, .. },
                ) => Some(Event::OrderFlow(OrderFlowEvent::Reconnect {
                    ticker_info,
                    at: *at,
                })),
                _ => None,
            };
            if let Some(replacement) = replacement {
                self.replace_at(idx, replacement);
                return CriticalSendOutcome::Done(SendOutcome::Delivered);
            }
            break;
        }
        let event = Event::OrderFlow(orderflow);
        if self.is_full() {
            while self.is_full() && self.evict_closed_segment_data() {}
            if self.is_full() && is_reconnect {
                self.shed_book_deltas(ticker_info);
                self.shed_orderflow_trades(ticker_info);
            }
        }
        if self.is_full() {
            return CriticalSendOutcome::Full(event);
        }
        self.push_back_counted(event);
        CriticalSendOutcome::Done(SendOutcome::Delivered)
    }

    fn try_push_critical(&mut self, event: Event) -> CriticalSendOutcome {
        match event {
            Event::Connected(streams) => self.push_connected(streams),
            Event::Disconnected(streams, reason) => self.push_disconnected(streams, reason),
            Event::OrderFlow(
                orderflow @ (OrderFlowEvent::Quality { .. } | OrderFlowEvent::Reconnect { .. }),
            ) => self.push_orderflow_critical(orderflow),
            other => CriticalSendOutcome::Done(self.push_data(other)),
        }
    }

    fn push_orderflow(&mut self, event: OrderFlowEvent) -> SendOutcome {
        match event {
            OrderFlowEvent::Quality { .. } | OrderFlowEvent::Reconnect { .. } => {
                match self.push_orderflow_critical(event) {
                    CriticalSendOutcome::Done(outcome) => outcome,
                    CriticalSendOutcome::Full(_) => {
                        self.record_overflow();
                        SendOutcome::Overflow
                    }
                }
            }
            OrderFlowEvent::BookDelta(delta) => {
                let ticker_info = delta.ticker_info;
                let at = delta.receive_time;
                let levels = book_delta_level_count(&delta);
                let exceeds_level_cap = !self.queue.is_empty()
                    && self.queued_book_delta_levels.saturating_add(levels)
                        > MAX_QUEUED_BOOK_DELTA_LEVELS;
                let event = Event::OrderFlow(OrderFlowEvent::BookDelta(delta));
                if self.is_full() || exceeds_level_cap {
                    self.shed_book_deltas(ticker_info);
                    self.record_overflow();
                    self.enqueue_gap(ticker_info, at);
                    SendOutcome::Overflow
                } else {
                    self.push_back_counted(event);
                    SendOutcome::Delivered
                }
            }
            OrderFlowEvent::Trade(trade) => self.push_orderflow_single_trade(trade),
        }
    }

    fn push_data(&mut self, event: Event) -> SendOutcome {
        match event {
            Event::DepthReceived(stream, update_t, depth) => {
                self.push_depth_event(stream, update_t, depth, None)
            }
            Event::DepthDiscontinuous {
                stream,
                time,
                depth,
                reason,
            } => self.push_depth_event(stream, time, depth, Some(reason)),
            Event::KlineReceived(stream, kline) => {
                let kline_time = kline.time;
                let event = Event::KlineReceived(stream, kline);
                if let Some(pos) = self.find_in_segment(|existing| {
                    matches!(existing, Event::KlineReceived(s, k) if *s == stream && k.time == kline_time)
                }) {
                    self.replace_at(pos, event);
                    self.stats.coalesced_kline = self.stats.coalesced_kline.saturating_add(1);
                    SendOutcome::Coalesced
                } else if self.is_full() {
                    self.record_overflow();
                    SendOutcome::Overflow
                } else {
                    self.push_back_counted(event);
                    SendOutcome::Delivered
                }
            }
            Event::TradesReceived(stream, update_t, trades) => {
                let new_len = trades.len();
                let existing_pos = self.find_in_segment(
                    |existing| matches!(existing, Event::TradesReceived(s, _, _) if *s == stream),
                );
                if self.queued_trades.saturating_add(new_len) > MAX_QUEUED_TRADES {
                    self.record_overflow();
                    SendOutcome::Overflow
                } else if let Some(pos) = existing_pos {
                    let combined = {
                        let existing_trades = match &self.queue[pos] {
                            Event::TradesReceived(_, _, existing_trades) => existing_trades,
                            _ => unreachable!("trade merge slot must hold a trade event"),
                        };
                        let mut combined = Vec::with_capacity(existing_trades.len() + new_len);
                        combined.extend_from_slice(existing_trades);
                        combined.extend_from_slice(&trades);
                        combined
                    };
                    self.replace_at(
                        pos,
                        Event::TradesReceived(stream, update_t, combined.into_boxed_slice()),
                    );
                    self.stats.coalesced_trade_batches =
                        self.stats.coalesced_trade_batches.saturating_add(1);
                    SendOutcome::Coalesced
                } else if self.is_full() {
                    self.record_overflow();
                    SendOutcome::Overflow
                } else {
                    self.push_back_counted(Event::TradesReceived(stream, update_t, trades));
                    SendOutcome::Delivered
                }
            }
            Event::OrderFlow(orderflow) => self.push_orderflow(orderflow),
            Event::OrderFlowTrades(batch) => self.push_orderflow_trades(batch),
            _ => unreachable!("critical event must use try_push_critical"),
        }
    }

    fn push_depth_event(
        &mut self,
        stream: StreamKind,
        time: UnixMs,
        depth: Arc<Depth>,
        incoming_reason: Option<DepthDiscontinuityReason>,
    ) -> SendOutcome {
        if let Some(pos) = self.find_in_segment(|existing| match existing {
            Event::DepthReceived(s, _, _) | Event::DepthDiscontinuous { stream: s, .. } => {
                *s == stream
            }
            _ => false,
        }) {
            let existing_resynced = matches!(
                &self.queue[pos],
                Event::DepthDiscontinuous {
                    reason: DepthDiscontinuityReason::Resynced,
                    ..
                }
            );
            let incoming_resynced =
                matches!(incoming_reason, Some(DepthDiscontinuityReason::Resynced));
            let reason = if existing_resynced || incoming_resynced {
                DepthDiscontinuityReason::Resynced
            } else {
                DepthDiscontinuityReason::Coalesced
            };
            self.replace_at(
                pos,
                Event::DepthDiscontinuous {
                    stream,
                    time,
                    depth,
                    reason,
                },
            );
            self.stats.coalesced_depth = self.stats.coalesced_depth.saturating_add(1);
            SendOutcome::Coalesced
        } else if self.is_full() {
            self.record_overflow();
            SendOutcome::Overflow
        } else {
            let event = match incoming_reason {
                Some(reason) => Event::DepthDiscontinuous {
                    stream,
                    time,
                    depth,
                    reason,
                },
                None => Event::DepthReceived(stream, time, depth),
            };
            self.push_back_counted(event);
            SendOutcome::Delivered
        }
    }

    fn pop_front(&mut self) -> (Option<Event>, Option<std::task::Waker>) {
        let Some(event) = self.queue.pop_front() else {
            return (None, None);
        };
        self.segment_start = self.segment_start.saturating_sub(1);
        self.subtract_event_metrics(&event);
        (Some(event), self.capacity_waker.take())
    }
}

#[cfg(not(feature = "unbounded-channel"))]
enum OrderFlowTradeInput {
    Single(NormalizedTradeEvent),
    Batch(Box<[NormalizedTradeEvent]>),
}

#[cfg(not(feature = "unbounded-channel"))]
impl OrderFlowTradeInput {
    fn len(&self) -> usize {
        match self {
            Self::Single(_) => 1,
            Self::Batch(batch) => batch.len(),
        }
    }

    fn gap_at(&self) -> UnixMs {
        match self {
            Self::Single(trade) => trade.receive_time,
            Self::Batch(batch) => batch.last().map_or(UnixMs::ZERO, |t| t.receive_time),
        }
    }

    fn append_into(self, target: &mut Vec<NormalizedTradeEvent>) {
        match self {
            Self::Single(trade) => target.push(trade),
            Self::Batch(batch) => target.extend_from_slice(&batch),
        }
    }
}

/// Bounded, event-aware event sender. The default build coalesces or merges
/// safe events, always delivers critical control/quality events, and reports
/// explicit overflow so the session reconnects instead of silently losing data.
#[cfg(not(feature = "unbounded-channel"))]
struct EventSender {
    shared: Arc<std::sync::Mutex<EventQueueState>>,
    last_pressure_log: Option<std::time::Instant>,
}

#[cfg(not(feature = "unbounded-channel"))]
impl EventSender {
    fn new(shared: Arc<std::sync::Mutex<EventQueueState>>) -> Self {
        Self {
            shared,
            last_pressure_log: None,
        }
    }

    fn maybe_log_pressure(&mut self, outcome: SendOutcome, stats: EventQueueStats) {
        if !matches!(outcome, SendOutcome::Coalesced | SendOutcome::Overflow) {
            return;
        }
        let now = std::time::Instant::now();
        let should_log = self
            .last_pressure_log
            .is_none_or(|last| now.duration_since(last) >= DROP_LOG_INTERVAL);
        if should_log {
            log::warn!(
                "WS EventQueuePressure | coalesced_depth={} coalesced_kline={} coalesced_trade_batches={} orderflow_gaps={} overflow_resyncs={} high_water_mark={} interval_secs={}",
                stats.coalesced_depth,
                stats.coalesced_kline,
                stats.coalesced_trade_batches,
                stats.orderflow_gaps,
                stats.overflow_resyncs,
                stats.high_water_mark,
                DROP_LOG_INTERVAL.as_secs()
            );
            self.last_pressure_log = Some(now);
        }
    }

    fn try_send_critical(&mut self, event: Event) -> CriticalSendOutcome {
        let (result, receiver_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if state.closed {
                return CriticalSendOutcome::Done(SendOutcome::Closed);
            }
            match state.try_push_critical(event) {
                outcome @ CriticalSendOutcome::Done(_) => (outcome, state.waker.take()),
                outcome @ CriticalSendOutcome::Full(_) => (outcome, None),
            }
        };
        if let Some(waker) = receiver_waker {
            waker.wake();
        }
        result
    }

    fn send(&mut self, event: Event) -> SendOutcome {
        if is_critical_event(&event) {
            return match self.try_send_critical(event) {
                CriticalSendOutcome::Done(outcome) => outcome,
                CriticalSendOutcome::Full(_) => {
                    let stats = {
                        let mut state = lock_unpoisoned(&self.shared);
                        state.record_overflow();
                        state.stats
                    };
                    self.maybe_log_pressure(SendOutcome::Overflow, stats);
                    SendOutcome::Overflow
                }
            };
        }
        let (outcome, waker, stats) = {
            let mut state = lock_unpoisoned(&self.shared);
            if state.closed {
                return SendOutcome::Closed;
            }
            let outcome = state.push_data(event);
            (outcome, state.waker.take(), state.stats)
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        self.maybe_log_pressure(outcome, stats);
        outcome
    }

    async fn send_critical_async(&mut self, event: Event) -> SendOutcome {
        let shared = Arc::clone(&self.shared);
        let mut pending = Some(event);
        std::future::poll_fn(move |cx| {
            let Some(event) = pending.take() else {
                return std::task::Poll::Ready(SendOutcome::Closed);
            };
            let (ready, receiver_waker) = {
                let mut state = lock_unpoisoned(&shared);
                if state.closed {
                    (Some(SendOutcome::Closed), None)
                } else {
                    match state.try_push_critical(event) {
                        CriticalSendOutcome::Done(outcome) => (Some(outcome), state.waker.take()),
                        CriticalSendOutcome::Full(event) => {
                            pending = Some(event);
                            state.capacity_waker = Some(cx.waker().clone());
                            (None, None)
                        }
                    }
                }
            };
            if let Some(waker) = receiver_waker {
                waker.wake();
            }
            match ready {
                Some(outcome) => std::task::Poll::Ready(outcome),
                None => std::task::Poll::Pending,
            }
        })
        .await
    }

    async fn wait_for_capacity(&mut self) -> bool {
        let shared = Arc::clone(&self.shared);
        std::future::poll_fn(move |cx| {
            let mut state = lock_unpoisoned(&shared);
            if state.closed {
                return std::task::Poll::Ready(false);
            }
            if !state.is_full() {
                return std::task::Poll::Ready(true);
            }
            state.capacity_waker = Some(cx.waker().clone());
            std::task::Poll::Pending
        })
        .await
    }

    #[cfg(test)]
    fn stats(&self) -> EventQueueStats {
        lock_unpoisoned(&self.shared).stats
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for EventSender {
    fn drop(&mut self) {
        let (waker, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            state.closed = true;
            (state.waker.take(), state.capacity_waker.take())
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
    }
}

#[cfg(not(feature = "unbounded-channel"))]
struct EventReceiver {
    shared: Arc<std::sync::Mutex<EventQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
impl EventReceiver {
    fn new(shared: Arc<std::sync::Mutex<EventQueueState>>) -> Self {
        Self { shared }
    }

    #[cfg(test)]
    fn try_recv(&mut self) -> Option<Event> {
        let (event, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            state.pop_front()
        };
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
        event
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl futures::Stream for EventReceiver {
    type Item = Event;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let mut state = lock_unpoisoned(&self.shared);
        let (event, capacity_waker) = state.pop_front();
        if let Some(event) = event {
            drop(state);
            if let Some(waker) = capacity_waker {
                waker.wake();
            }
            return std::task::Poll::Ready(Some(event));
        }
        if state.closed {
            return std::task::Poll::Ready(None);
        }
        state.waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for EventReceiver {
    fn drop(&mut self) {
        let (waker, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            state.closed = true;
            (state.waker.take(), state.capacity_waker.take())
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
    }
}

/// Unbounded pass-through event sender (`feature = "unbounded-channel"`).
/// No coalescing, dropping, or overflow is possible; delivery is FIFO forever.
#[cfg(feature = "unbounded-channel")]
struct EventSender {
    inner: UnboundedSender<Event>,
}

#[cfg(feature = "unbounded-channel")]
impl EventSender {
    fn new(inner: UnboundedSender<Event>) -> Self {
        Self { inner }
    }

    fn send(&mut self, event: Event) -> SendOutcome {
        match self.inner.unbounded_send(event) {
            Ok(()) => SendOutcome::Delivered,
            Err(_) => SendOutcome::Closed,
        }
    }

    async fn send_critical_async(&mut self, event: Event) -> SendOutcome {
        self.send(event)
    }

    async fn wait_for_capacity(&mut self) -> bool {
        true
    }

    #[cfg(test)]
    fn stats(&self) -> EventQueueStats {
        EventQueueStats::default()
    }
}

#[cfg(feature = "unbounded-channel")]
struct EventReceiver {
    inner: UnboundedReceiver<Event>,
}

#[cfg(feature = "unbounded-channel")]
impl EventReceiver {
    fn new(inner: UnboundedReceiver<Event>) -> Self {
        Self { inner }
    }

    #[cfg(test)]
    fn try_recv(&mut self) -> Option<Event> {
        self.inner.try_recv().ok()
    }
}

#[cfg(feature = "unbounded-channel")]
impl futures::Stream for EventReceiver {
    type Item = Event;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_next(cx)
    }
}

fn event_channel() -> (EventSender, EventReceiver) {
    #[cfg(not(feature = "unbounded-channel"))]
    {
        let shared = Arc::new(std::sync::Mutex::new(EventQueueState::new(
            EVENT_QUEUE_CAPACITY,
        )));
        (
            EventSender::new(Arc::clone(&shared)),
            EventReceiver::new(shared),
        )
    }
    #[cfg(feature = "unbounded-channel")]
    {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        (EventSender::new(tx), EventReceiver::new(rx))
    }
}

#[cfg(all(test, not(feature = "unbounded-channel")))]
fn event_channel_with_capacity(capacity: usize) -> (EventSender, EventReceiver) {
    let shared = Arc::new(std::sync::Mutex::new(EventQueueState::new(capacity)));
    (
        EventSender::new(Arc::clone(&shared)),
        EventReceiver::new(shared),
    )
}

type RawFrame = Result<Vec<u8>, String>;

#[derive(Debug)]
#[cfg_attr(feature = "unbounded-channel", allow(dead_code))]
enum RawTrySend {
    Sent,
    Full(RawFrame),
    Closed,
}

fn raw_frame_len(frame: &RawFrame) -> usize {
    match frame {
        Ok(bytes) => bytes.len(),
        Err(reason) => reason.len(),
    }
}

#[cfg(not(feature = "unbounded-channel"))]
struct RawFrameQueueState {
    queue: std::collections::VecDeque<RawFrame>,
    queued_bytes: usize,
    slot_capacity: usize,
    byte_capacity: usize,
    sender_closed: bool,
    receiver_closed: bool,
    failed: bool,
    fatal_error: Option<String>,
    receiver_waker: Option<std::task::Waker>,
    capacity_waker: Option<std::task::Waker>,
}

#[cfg(not(feature = "unbounded-channel"))]
struct RawFrameSender {
    shared: Arc<std::sync::Mutex<RawFrameQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
struct RawFrameReceiver {
    shared: Arc<std::sync::Mutex<RawFrameQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
impl RawFrameSender {
    fn try_send(&mut self, frame: RawFrame) -> RawTrySend {
        let mut state = lock_unpoisoned(&self.shared);
        if state.failed || state.receiver_closed {
            return RawTrySend::Closed;
        }
        let bytes = raw_frame_len(&frame);
        if state.queue.len() >= state.slot_capacity
            || (!state.queue.is_empty()
                && state.queued_bytes.saturating_add(bytes) > state.byte_capacity)
        {
            return RawTrySend::Full(frame);
        }
        state.queue.push_back(frame);
        state.queued_bytes = state.queued_bytes.saturating_add(bytes);
        let waker = state.receiver_waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
        RawTrySend::Sent
    }

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
        frame_len: usize,
    ) -> std::task::Poll<Result<(), ()>> {
        let mut state = lock_unpoisoned(&self.shared);
        if state.failed || state.receiver_closed {
            return std::task::Poll::Ready(Err(()));
        }
        if state.queue.len() < state.slot_capacity
            && (state.queue.is_empty()
                || state.queued_bytes.saturating_add(frame_len) <= state.byte_capacity)
        {
            return std::task::Poll::Ready(Ok(()));
        }
        state.capacity_waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }

    fn wait_ready(
        &mut self,
        frame_len: usize,
    ) -> impl std::future::Future<Output = Result<(), ()>> + '_ {
        std::future::poll_fn(move |cx| self.poll_ready(cx, frame_len))
    }

    fn force_fail(&mut self, reason: String) {
        let (receiver_waker, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if state.failed || state.receiver_closed {
                return;
            }
            state.queue.clear();
            state.queued_bytes = 0;
            state.failed = true;
            state.fatal_error = Some(reason);
            (state.receiver_waker.take(), state.capacity_waker.take())
        };
        if let Some(waker) = receiver_waker {
            waker.wake();
        }
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
    }

    fn emit_error(&mut self, reason: String) {
        match self.try_send(Err(reason)) {
            RawTrySend::Sent | RawTrySend::Closed => {}
            RawTrySend::Full(Err(reason)) => self.force_fail(reason),
            RawTrySend::Full(Ok(_)) => {}
        }
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for RawFrameSender {
    fn drop(&mut self) {
        let waker = {
            let mut state = lock_unpoisoned(&self.shared);
            state.sender_closed = true;
            state.receiver_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl RawFrameReceiver {
    fn try_recv(&mut self) -> Option<RawFrame> {
        let (item, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if let Some(reason) = state.fatal_error.take() {
                return Some(Err(reason));
            }
            let item = state.queue.pop_front().inspect(|frame| {
                let bytes = raw_frame_len(frame);
                state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
            });
            let capacity_waker = if item.is_some() {
                state.capacity_waker.take()
            } else {
                None
            };
            (item, capacity_waker)
        };
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
        item
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl futures::Stream for RawFrameReceiver {
    type Item = RawFrame;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let (item, capacity_waker, register_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if let Some(reason) = state.fatal_error.take() {
                return std::task::Poll::Ready(Some(Err(reason)));
            }
            let item = state.queue.pop_front().inspect(|frame| {
                let bytes = raw_frame_len(frame);
                state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
            });
            if item.is_some() {
                (item, state.capacity_waker.take(), false)
            } else if state.failed || state.sender_closed {
                (None, None, false)
            } else {
                (None, None, true)
            }
        };
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
        if register_waker {
            let mut state = lock_unpoisoned(&self.shared);
            if state.fatal_error.is_some()
                || !state.queue.is_empty()
                || state.failed
                || state.sender_closed
            {
                drop(state);
                return self.poll_next(cx);
            }
            state.receiver_waker = Some(cx.waker().clone());
            return std::task::Poll::Pending;
        }
        std::task::Poll::Ready(item)
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for RawFrameReceiver {
    fn drop(&mut self) {
        let waker = {
            let mut state = lock_unpoisoned(&self.shared);
            state.receiver_closed = true;
            state.capacity_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(feature = "unbounded-channel")]
struct RawFrameSender {
    inner: UnboundedSender<RawFrame>,
}

#[cfg(feature = "unbounded-channel")]
struct RawFrameReceiver {
    inner: UnboundedReceiver<RawFrame>,
}

#[cfg(feature = "unbounded-channel")]
impl RawFrameSender {
    fn try_send(&mut self, frame: RawFrame) -> RawTrySend {
        match self.inner.unbounded_send(frame) {
            Ok(()) => RawTrySend::Sent,
            Err(_) => RawTrySend::Closed,
        }
    }

    fn wait_ready(
        &mut self,
        _frame_len: usize,
    ) -> impl std::future::Future<Output = Result<(), ()>> + '_ {
        std::future::ready(Ok(()))
    }

    fn force_fail(&mut self, reason: String) {
        let _ = self.inner.unbounded_send(Err(reason));
    }

    fn emit_error(&mut self, reason: String) {
        let _ = self.inner.unbounded_send(Err(reason));
    }
}

#[cfg(feature = "unbounded-channel")]
impl RawFrameReceiver {
    fn try_recv(&mut self) -> Option<RawFrame> {
        self.inner.try_recv().ok()
    }
}

#[cfg(feature = "unbounded-channel")]
impl futures::Stream for RawFrameReceiver {
    type Item = RawFrame;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_next(cx)
    }
}

fn raw_frame_channel(
    _capacity: usize,
    _byte_capacity: usize,
) -> (RawFrameSender, RawFrameReceiver) {
    #[cfg(not(feature = "unbounded-channel"))]
    {
        let shared = Arc::new(std::sync::Mutex::new(RawFrameQueueState {
            queue: std::collections::VecDeque::new(),
            queued_bytes: 0,
            slot_capacity: _capacity,
            byte_capacity: _byte_capacity,
            sender_closed: false,
            receiver_closed: false,
            failed: false,
            fatal_error: None,
            receiver_waker: None,
            capacity_waker: None,
        }));
        (
            RawFrameSender {
                shared: Arc::clone(&shared),
            },
            RawFrameReceiver { shared },
        )
    }
    #[cfg(feature = "unbounded-channel")]
    {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        (RawFrameSender { inner: tx }, RawFrameReceiver { inner: rx })
    }
}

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

#[cfg(test)]
mod test_support {
    use super::*;
    use crate::Kline;
    use crate::adapter::{Exchange, PushFrequency, StreamTicksize};
    use crate::depth::Depth;
    use crate::orderflow::{
        AggressorSide, BookContinuity, BookDeltaEvent, NormalizedTradeEvent, OrderFlowDataQuality,
        OrderFlowEvent,
    };
    use crate::unit::{MinTicksize, Price, Qty};
    use crate::{Timeframe, Volume};
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) fn ticker_info(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        )
    }

    pub(super) fn depth_stream(ticker_info: TickerInfo) -> StreamKind {
        StreamKind::Depth {
            ticker_info,
            depth_aggr: StreamTicksize::Client,
            push_freq: PushFrequency::ServerDefault,
        }
    }

    pub(super) fn kline_stream(ticker_info: TickerInfo) -> StreamKind {
        StreamKind::Kline {
            ticker_info,
            timeframe: Timeframe::M1,
        }
    }

    pub(super) fn trades_stream(ticker_info: TickerInfo) -> StreamKind {
        StreamKind::Trades { ticker_info }
    }

    pub(super) fn depth_with_bid(price: f64) -> Arc<Depth> {
        let mut depth = Depth::default();
        depth
            .bids
            .insert(Price::from_f64(price), Qty::from_f64(1.0));
        Arc::new(depth)
    }

    #[cfg(not(feature = "unbounded-channel"))]
    pub(super) fn depth_price(depth: &Depth) -> f64 {
        depth
            .bids
            .keys()
            .next()
            .map_or(f64::NAN, |price| price.to_f64())
    }

    pub(super) fn trade(id: u64, time_ms: u64) -> Trade {
        Trade {
            id: Some(id),
            time: UnixMs::new(time_ms),
            is_sell: false,
            price: Price::from_f64(100.0),
            qty: Qty::from_f64(1.0),
        }
    }

    pub(super) fn kline(time_ms: u64, close: f64) -> Kline {
        Kline::new(
            time_ms,
            close,
            close + 1.0,
            close - 1.0,
            close,
            Volume::TotalOnly(Qty::from_f64(1.0)),
            MinTicksize::from(0.01),
        )
    }

    pub(super) fn normalized_trade(
        ticker_info: TickerInfo,
        trade_id: u64,
        time_ms: u64,
    ) -> NormalizedTradeEvent {
        NormalizedTradeEvent {
            ticker_info,
            event_time: UnixMs::new(time_ms),
            trade_time: UnixMs::new(time_ms),
            receive_time: UnixMs::new(time_ms),
            trade_id,
            price: Price::from_f64(100.0),
            quantity: Qty::from_f64(1.0),
            aggressor: AggressorSide::Buy,
        }
    }

    pub(super) fn book_delta(
        ticker_info: TickerInfo,
        update_id: u64,
        receive_ms: u64,
    ) -> BookDeltaEvent {
        BookDeltaEvent {
            ticker_info,
            exchange_time: UnixMs::new(receive_ms),
            transaction_time: None,
            receive_time: UnixMs::new(receive_ms),
            first_update_id: update_id,
            final_update_id: update_id,
            previous_final_update_id: None,
            bids: Box::new([]),
            asks: Box::new([]),
            continuity: BookContinuity::Continuous,
        }
    }

    pub(super) fn quality_event(
        ticker_info: TickerInfo,
        at_ms: u64,
        quality: OrderFlowDataQuality,
    ) -> Event {
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at: UnixMs::new(at_ms),
            quality,
        })
    }

    pub(super) fn reconnect_event(ticker_info: TickerInfo, at_ms: u64) -> Event {
        Event::OrderFlow(OrderFlowEvent::Reconnect {
            ticker_info,
            at: UnixMs::new(at_ms),
        })
    }

    pub(super) fn drain_events(receiver: &mut EventReceiver) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(event) = receiver.try_recv() {
            events.push(event);
        }
        events
    }

    pub(super) struct DropSignal(pub(super) Arc<AtomicBool>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    pub(super) struct MockAdapter {
        transport: Option<WsTransport>,
        _drop_signal: DropSignal,
    }

    impl MockAdapter {
        pub(super) fn new(transport: WsTransport, drop_signal: Arc<AtomicBool>) -> Self {
            Self {
                transport: Some(transport),
                _drop_signal: DropSignal(drop_signal),
            }
        }
    }

    impl WsAdapter for MockAdapter {
        fn heartbeat_policy(&self) -> HeartbeatPolicy {
            HeartbeatPolicy::server_driven(Duration::from_secs(30))
        }

        async fn connect(&mut self) -> Result<WsTransport, String> {
            self.transport
                .take()
                .ok_or_else(|| "mock transport already used".to_string())
        }

        async fn on_connected(&mut self) -> Vec<Event> {
            Vec::new()
        }

        async fn on_text(&mut self, _payload: &[u8]) -> Result<Vec<Event>, String> {
            Ok(Vec::new())
        }

        async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
            Vec::new()
        }
    }
}

#[cfg(all(test, not(feature = "unbounded-channel")))]
mod bounded_tests {
    use super::test_support::*;
    use super::*;
    use crate::depth::Depth;
    use crate::orderflow::{
        BookLevelDelta, NormalizedTradeEvent, OrderFlowDataQuality, OrderFlowEvent,
    };
    use crate::unit::{Price, Qty};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::AsyncReadExt;

    fn depth_event(stream: StreamKind, time_ms: u64, depth: &Arc<Depth>) -> Event {
        Event::DepthReceived(stream, UnixMs::new(time_ms), Arc::clone(depth))
    }

    fn trades_event(stream: StreamKind, update_ms: u64, trades: Vec<Trade>) -> Event {
        Event::TradesReceived(stream, UnixMs::new(update_ms), trades.into_boxed_slice())
    }

    fn orderflow_trade_ids(trades: &[NormalizedTradeEvent]) -> Vec<u64> {
        trades.iter().map(|trade| trade.trade_id).collect()
    }

    #[test]
    fn control_events_are_never_dropped_and_preserve_session_boundaries() {
        let capacity = 9;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let ti_a = ticker_info("AAAUSDT");
        let ti_b = ticker_info("BBBUSDT");
        let stream_a = depth_stream(ti_a);
        let stream_b = depth_stream(ti_b);
        let pre = depth_with_bid(100.0);
        assert_eq!(
            tx.send(depth_event(stream_a, 1, &pre)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::Connected(Arc::from(vec![stream_a]))),
            SendOutcome::Delivered
        );
        let post = depth_with_bid(101.0);
        assert_eq!(
            tx.send(depth_event(stream_a, 2, &post)),
            SendOutcome::Delivered
        );
        for i in 0..3 {
            let ti = ticker_info(&format!("FILL{i}USDT"));
            let stream = depth_stream(ti);
            let fill = depth_with_bid(50.0);
            assert_eq!(
                tx.send(depth_event(stream, 3, &fill)),
                SendOutcome::Delivered
            );
        }
        assert_eq!(
            tx.send(Event::Disconnected(
                Arc::from(vec![stream_a]),
                "boundary".to_string(),
            )),
            SendOutcome::Delivered
        );
        assert!(tx.stats().high_water_mark <= capacity);

        // The queue fills while alternating control events compact repeated
        // empty flaps instead of growing past the slot capacity.
        let stream_b_scope: Arc<[StreamKind]> = Arc::from(vec![stream_b]);
        for i in 0..20 {
            let outcome = if i % 2 == 0 {
                tx.send(Event::Connected(Arc::clone(&stream_b_scope)))
            } else {
                tx.send(Event::Disconnected(
                    Arc::clone(&stream_b_scope),
                    format!("burst-{i}"),
                ))
            };
            assert_eq!(outcome, SendOutcome::Delivered);
            assert!(tx.stats().high_water_mark <= capacity);
        }
        assert_eq!(tx.stats().high_water_mark, capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), capacity - 1);
        assert!(matches!(
            &events[0],
            Event::DepthReceived(stream, time, depth)
                if *stream == stream_a
                    && *time == UnixMs::new(1)
                    && depth_price(depth) == 100.0
        ));
        assert!(matches!(
            &events[1],
            Event::Connected(streams) if streams.len() == 1 && streams[0] == stream_a
        ));
        assert!(matches!(
            &events[2],
            Event::DepthReceived(stream, time, depth)
                if *stream == stream_a
                    && *time == UnixMs::new(2)
                    && depth_price(depth) == 101.0
        ));
        for event in &events[3..6] {
            assert!(matches!(
                event,
                Event::DepthReceived(_, time, _) if *time == UnixMs::new(3)
            ));
        }
        assert!(matches!(
            &events[6],
            Event::Disconnected(streams, reason)
                if streams.len() == 1 && streams[0] == stream_a && reason == "boundary"
        ));
        assert!(matches!(
            &events[7],
            Event::Disconnected(streams, reason)
                if streams.len() == 1 && streams[0] == stream_b && reason == "burst-19"
        ));
    }

    #[test]
    fn depth_received_coalesces_per_stream_within_segment_only() {
        let (mut tx, mut rx) = event_channel_with_capacity(8);
        let stream_a = depth_stream(ticker_info("AAAUSDT"));
        let stream_b = depth_stream(ticker_info("BBBUSDT"));
        let a1 = depth_with_bid(100.0);
        let a2 = depth_with_bid(101.0);
        let a3 = depth_with_bid(102.0);
        let a4 = depth_with_bid(103.0);
        let b1 = depth_with_bid(200.0);

        assert_eq!(
            tx.send(depth_event(stream_a, 1, &a1)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(depth_event(stream_b, 1, &b1)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(depth_event(stream_a, 2, &a2)),
            SendOutcome::Coalesced
        );
        assert_eq!(tx.stats().coalesced_depth, 1);
        assert_eq!(
            tx.send(Event::Connected(Arc::from(vec![stream_a]))),
            SendOutcome::Delivered
        );
        // A new depth snapshot after a session boundary must not replace the old one.
        assert_eq!(
            tx.send(depth_event(stream_a, 3, &a3)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(depth_event(stream_a, 4, &a4)),
            SendOutcome::Coalesced
        );
        assert_eq!(tx.stats().coalesced_depth, 2);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 4);
        match &events[0] {
            Event::DepthDiscontinuous {
                stream,
                time,
                depth,
                reason,
            } => {
                assert_eq!(*stream, stream_a);
                assert_eq!(*time, UnixMs::new(2));
                assert!(Arc::ptr_eq(depth, &a2));
                assert_eq!(*reason, DepthDiscontinuityReason::Coalesced);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::DepthReceived(stream, time, depth) => {
                assert_eq!(*stream, stream_b);
                assert_eq!(*time, UnixMs::new(1));
                assert!(Arc::ptr_eq(depth, &b1));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(matches!(&events[2], Event::Connected(_)));
        match &events[3] {
            Event::DepthDiscontinuous {
                stream,
                time,
                depth,
                reason,
            } => {
                assert_eq!(*stream, stream_a);
                assert_eq!(*time, UnixMs::new(4));
                assert!(Arc::ptr_eq(depth, &a4));
                assert_eq!(*reason, DepthDiscontinuityReason::Coalesced);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn depth_discontinuity_coalescing_preserves_resynced_and_bounds_slots() {
        let capacity = 2;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let stream_a = depth_stream(ticker_info("AAAUSDT"));
        let stream_b = depth_stream(ticker_info("BBBUSDT"));
        let a1 = depth_with_bid(100.0);
        let a2 = depth_with_bid(101.0);
        let a3 = depth_with_bid(102.0);
        let b1 = depth_with_bid(200.0);
        let b2 = depth_with_bid(201.0);

        assert_eq!(
            tx.send(depth_event(stream_a, 1, &a1)),
            SendOutcome::Delivered
        );
        // A resynced discontinuity coalesced onto a plain depth event keeps Resynced.
        assert_eq!(
            tx.send(Event::DepthDiscontinuous {
                stream: stream_a,
                time: UnixMs::new(2),
                depth: Arc::clone(&a2),
                reason: DepthDiscontinuityReason::Resynced,
            }),
            SendOutcome::Coalesced
        );
        // A non-coalesced discontinuity is delivered verbatim with its reason.
        assert_eq!(
            tx.send(Event::DepthDiscontinuous {
                stream: stream_b,
                time: UnixMs::new(1),
                depth: Arc::clone(&b1),
                reason: DepthDiscontinuityReason::Resynced,
            }),
            SendOutcome::Delivered
        );
        // A plain depth event coalesced onto a resynced discontinuity keeps Resynced.
        assert_eq!(
            tx.send(depth_event(stream_b, 2, &b2)),
            SendOutcome::Coalesced
        );
        // Further coalescing keeps Resynced and uses no extra slots.
        assert_eq!(
            tx.send(depth_event(stream_a, 3, &a3)),
            SendOutcome::Coalesced
        );
        assert!(tx.stats().high_water_mark <= capacity);
        assert_eq!(tx.stats().coalesced_depth, 3);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 2);
        match &events[0] {
            Event::DepthDiscontinuous {
                stream,
                time,
                depth,
                reason,
            } => {
                assert_eq!(*stream, stream_a);
                assert_eq!(*time, UnixMs::new(3));
                assert!(Arc::ptr_eq(depth, &a3));
                assert_eq!(*reason, DepthDiscontinuityReason::Resynced);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::DepthDiscontinuous {
                stream,
                time,
                depth,
                reason,
            } => {
                assert_eq!(*stream, stream_b);
                assert_eq!(*time, UnixMs::new(2));
                assert!(Arc::ptr_eq(depth, &b2));
                assert_eq!(*reason, DepthDiscontinuityReason::Resynced);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn kline_received_coalesces_same_timestamp_only_and_overflows_when_exhausted() {
        let (mut tx, mut rx) = event_channel_with_capacity(3);
        let stream_a = kline_stream(ticker_info("AAAUSDT"));
        let stream_b = kline_stream(ticker_info("BBBUSDT"));

        assert_eq!(
            tx.send(Event::KlineReceived(stream_a, kline(100, 1.0))),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::KlineReceived(stream_a, kline(100, 1.5))),
            SendOutcome::Coalesced
        );
        assert_eq!(
            tx.send(Event::KlineReceived(stream_a, kline(200, 2.0))),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::KlineReceived(stream_b, kline(100, 9.0))),
            SendOutcome::Delivered
        );
        assert_eq!(tx.stats().coalesced_kline, 1);

        // Same (stream, time) still coalesces even when the slot cap is full.
        assert_eq!(
            tx.send(Event::KlineReceived(stream_a, kline(100, 1.6))),
            SendOutcome::Coalesced
        );
        assert_eq!(tx.stats().coalesced_kline, 2);
        // A distinct candle timestamp needs a new slot; the queue is full.
        assert_eq!(
            tx.send(Event::KlineReceived(stream_a, kline(300, 3.0))),
            SendOutcome::Overflow
        );
        assert_eq!(tx.stats().overflow_resyncs, 1);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 3);
        match &events[0] {
            Event::KlineReceived(stream, candle) => {
                assert_eq!(*stream, stream_a);
                assert_eq!(candle.time, UnixMs::new(100));
                assert!((candle.close.to_f64() - 1.6).abs() < 1e-9);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::KlineReceived(stream, candle) => {
                assert_eq!(*stream, stream_a);
                assert_eq!(candle.time, UnixMs::new(200));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[2] {
            Event::KlineReceived(stream, candle) => {
                assert_eq!(*stream, stream_b);
                assert_eq!(candle.time, UnixMs::new(100));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn trades_received_merges_in_order_and_overflows_rather_than_dropping() {
        let (mut tx, mut rx) = event_channel_with_capacity(4);
        let stream_a = trades_stream(ticker_info("AAAUSDT"));
        let stream_b = trades_stream(ticker_info("BBBUSDT"));

        assert_eq!(
            tx.send(trades_event(
                stream_a,
                1000,
                vec![trade(1, 1000), trade(2, 1001)]
            )),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(trades_event(stream_b, 1000, vec![trade(10, 900)])),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(trades_event(
                stream_a,
                2000,
                vec![trade(3, 1002), trade(4, 1003)]
            )),
            SendOutcome::Coalesced
        );
        assert_eq!(tx.stats().coalesced_trade_batches, 1);
        assert_eq!(
            tx.send(Event::Connected(Arc::from(vec![stream_a]))),
            SendOutcome::Delivered
        );
        // After a session boundary, trades for the same stream must start a new entry.
        assert_eq!(
            tx.send(trades_event(stream_a, 3000, vec![trade(5, 2000)])),
            SendOutcome::Delivered
        );

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 4);
        match &events[0] {
            Event::TradesReceived(stream, update_t, trades) => {
                assert_eq!(*stream, stream_a);
                assert_eq!(*update_t, UnixMs::new(2000));
                let ids: Vec<_> = trades.iter().map(|trade| trade.id).collect();
                assert_eq!(ids, vec![Some(1), Some(2), Some(3), Some(4)]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::TradesReceived(stream, _, trades) => {
                assert_eq!(*stream, stream_b);
                assert_eq!(trades.len(), 1);
                assert_eq!(trades[0].id, Some(10));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(matches!(&events[2], Event::Connected(_)));
        match &events[3] {
            Event::TradesReceived(stream, update_t, trades) => {
                assert_eq!(*stream, stream_a);
                assert_eq!(*update_t, UnixMs::new(3000));
                assert_eq!(trades.len(), 1);
                assert_eq!(trades[0].id, Some(5));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn trades_received_cap_merges_up_to_limit_then_returns_overflow() {
        let (mut tx, mut rx) = event_channel_with_capacity(4);
        let stream = trades_stream(ticker_info("AAAUSDT"));
        let half = MAX_QUEUED_TRADES / 2;
        let first = (0..half as u64).map(|id| trade(id, id)).collect::<Vec<_>>();
        let second = (half as u64..MAX_QUEUED_TRADES as u64)
            .map(|id| trade(id, id))
            .collect::<Vec<_>>();
        assert_eq!(
            tx.send(trades_event(stream, 1, first)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(trades_event(stream, 2, second)),
            SendOutcome::Coalesced
        );
        let overflow = trades_event(stream, 3, vec![trade(MAX_QUEUED_TRADES as u64, 1)]);
        assert_eq!(tx.send(overflow), SendOutcome::Overflow);
        assert_eq!(tx.stats().overflow_resyncs, 1);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::TradesReceived(_, update_t, trades) => {
                assert_eq!(*update_t, UnixMs::new(2));
                assert_eq!(trades.len(), MAX_QUEUED_TRADES);
                assert_eq!(trades.first().and_then(|t| t.id), Some(0));
                assert_eq!(
                    trades.last().and_then(|t| t.id),
                    Some(MAX_QUEUED_TRADES as u64 - 1)
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // An oversized first batch must also overflow explicitly, never truncate.
        let (mut tx, mut rx) = event_channel_with_capacity(4);
        let oversized = (0..=MAX_QUEUED_TRADES as u64)
            .map(|id| trade(id, id))
            .collect::<Vec<_>>();
        assert_eq!(
            tx.send(trades_event(stream, 1, oversized)),
            SendOutcome::Overflow
        );
        assert!(drain_events(&mut rx).is_empty());
    }

    #[test]
    fn orderflow_book_delta_overflow_sheds_only_that_ticker_and_emits_gap() {
        let (mut tx, mut rx) = event_channel_with_capacity(3);
        let ti = ticker_info("AAAUSDT");
        let other_ti = ticker_info("BBBUSDT");
        let delta1 = book_delta(ti, 1, 100);
        let delta2 = book_delta(ti, 2, 101);
        let other = book_delta(other_ti, 1, 100);

        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(delta1))),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(delta2))),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(other))),
            SendOutcome::Delivered
        );
        let overflow = book_delta(ti, 3, 250);
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(overflow))),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.orderflow_gaps, 1);
        assert_eq!(stats.overflow_resyncs, 1);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 2);
        match &events[0] {
            Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) => {
                assert_eq!(delta.ticker_info, other_ti);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality,
            }) => {
                assert_eq!(*ticker_info, ti);
                assert_eq!(*at, UnixMs::new(250));
                assert_eq!(*quality, OrderFlowDataQuality::Gap);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn orderflow_trades_merge_up_to_cap_and_overflow_emits_gap() {
        let (mut tx, mut rx) = event_channel_with_capacity(4);
        let ti = ticker_info("AAAUSDT");
        let half = MAX_QUEUED_ORDERFLOW_TRADES / 2;
        let first: Box<[NormalizedTradeEvent]> = (0..half as u64)
            .map(|id| normalized_trade(ti, id, id))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let second: Box<[NormalizedTradeEvent]> = (half as u64..MAX_QUEUED_ORDERFLOW_TRADES as u64)
            .map(|id| normalized_trade(ti, id, id))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(first)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::OrderFlowTrades(second)),
            SendOutcome::Coalesced
        );
        // The queue still holds one merged batch with the full cap.
        assert_eq!(tx.stats().coalesced_trade_batches, 0);
        let overflow = vec![normalized_trade(
            ti,
            MAX_QUEUED_ORDERFLOW_TRADES as u64,
            7777,
        )]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(overflow)),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.orderflow_gaps, 1);
        assert_eq!(stats.overflow_resyncs, 1);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality,
            }) => {
                assert_eq!(*ticker_info, ti);
                assert_eq!(*at, UnixMs::new(7777));
                assert_eq!(*quality, OrderFlowDataQuality::Gap);
            }
            other => panic!("overflow must emit explicit Gap, got {other:?}"),
        }
    }

    #[test]
    fn orderflow_single_trades_merge_with_batches_preserving_order() {
        let (mut tx, mut rx) = event_channel_with_capacity(4);
        let ti = ticker_info("AAAUSDT");
        assert_eq!(
            tx.send(Event::OrderFlowTrades(
                vec![normalized_trade(ti, 1, 10)].into_boxed_slice()
            )),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
                ti, 2, 11
            )))),
            SendOutcome::Coalesced
        );
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
                ti, 3, 12
            )))),
            SendOutcome::Coalesced
        );
        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::OrderFlowTrades(trades) => {
                let ids: Vec<_> = trades.iter().map(|trade| trade.trade_id).collect();
                assert_eq!(ids, vec![1, 2, 3]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn mixed_ticker_orderflow_trades_partition_and_isolate_per_market() {
        let ti_a = ticker_info("AAAUSDT");
        let ti_b = ticker_info("BBBUSDT");
        let capacity = 4;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);

        // Mixed input is partitioned preserving first-seen ticker order and
        // exact per-ticker FIFO order.
        let mixed = vec![
            normalized_trade(ti_b, 1, 10),
            normalized_trade(ti_a, 10, 11),
            normalized_trade(ti_b, 2, 12),
            normalized_trade(ti_a, 20, 13),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(mixed)),
            SendOutcome::Delivered
        );
        assert_eq!(tx.stats().high_water_mark, 2);

        // Further mixed input coalesces strictly per market without reordering.
        let follow_up = vec![
            normalized_trade(ti_a, 30, 14),
            normalized_trade(ti_b, 3, 15),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(follow_up)),
            SendOutcome::Coalesced
        );
        assert_eq!(tx.stats().high_water_mark, 2);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 2);
        match &events[0] {
            Event::OrderFlowTrades(trades) => {
                assert!(trades.iter().all(|trade| trade.ticker_info == ti_b));
                assert_eq!(orderflow_trade_ids(trades), vec![1, 2, 3]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::OrderFlowTrades(trades) => {
                assert!(trades.iter().all(|trade| trade.ticker_info == ti_a));
                assert_eq!(orderflow_trade_ids(trades), vec![10, 20, 30]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Overflowing market A sheds only its own trades and emits its Gap;
        // market B keeps its slot and coalesces without reordering.
        let capacity = 3;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let initial = vec![
            normalized_trade(ti_a, 100, 100),
            normalized_trade(ti_b, 200, 101),
            normalized_trade(ti_a, 101, 102),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(initial)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                ti_a, 1, 103
            )))),
            SendOutcome::Delivered
        );
        let mixed_overflow = vec![
            normalized_trade(ti_a, 102, 250),
            normalized_trade(ti_b, 201, 251),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(mixed_overflow)),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.overflow_resyncs, 1);
        assert_eq!(stats.orderflow_gaps, 1);
        assert!(stats.high_water_mark <= capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 3);
        match &events[0] {
            Event::OrderFlowTrades(trades) => {
                assert!(trades.iter().all(|trade| trade.ticker_info == ti_b));
                assert_eq!(orderflow_trade_ids(trades), vec![200, 201]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[1] {
            Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) => {
                assert_eq!(delta.ticker_info, ti_a);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &events[2] {
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality,
            }) => {
                assert_eq!(*ticker_info, ti_a);
                assert_eq!(*at, UnixMs::new(250));
                assert_eq!(*quality, OrderFlowDataQuality::Gap);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn mixed_ticker_orderflow_overflow_emits_gap_for_each_affected_market() {
        let ti_a = ticker_info("AAAUSDT");
        let ti_b = ticker_info("BBBUSDT");
        let ti_c = ticker_info("CCCUSDT");

        // Slot cap: each overflowed market sheds its own buffered slot so its
        // Gap can be recorded without crossing the capacity bound.
        let capacity = 4;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let initial = vec![
            normalized_trade(ti_a, 1, 100),
            normalized_trade(ti_b, 2, 101),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(initial)),
            SendOutcome::Delivered
        );
        for (ticker_info, update_id) in [(ti_a, 1), (ti_b, 2)] {
            assert_eq!(
                tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                    ticker_info,
                    update_id,
                    102
                )))),
                SendOutcome::Delivered
            );
        }
        let overflow = vec![
            normalized_trade(ti_a, 11, 250),
            normalized_trade(ti_b, 12, 251),
        ]
        .into_boxed_slice();
        assert_eq!(
            tx.send(Event::OrderFlowTrades(overflow)),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.overflow_resyncs, 2);
        assert_eq!(stats.orderflow_gaps, 2);
        assert!(stats.high_water_mark <= capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 4);
        assert!(
            events
                .iter()
                .all(|event| !matches!(event, Event::OrderFlowTrades(_)))
        );
        assert!(matches!(
            &events[0],
            Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) if delta.ticker_info == ti_a
        ));
        assert!(matches!(
            &events[1],
            Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) if delta.ticker_info == ti_b
        ));
        assert!(matches!(
            &events[2],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti_a && *at == UnixMs::new(250)
        ));
        assert!(matches!(
            &events[3],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti_b && *at == UnixMs::new(251)
        ));

        // Global trade cap: every oversized market gets a Gap while an
        // unaffected market is still delivered within the slot bound.
        let max = MAX_QUEUED_ORDERFLOW_TRADES;
        let capacity = 4;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let mut mixed = Vec::with_capacity(max * 2 + 1);
        for id in 0..=max as u64 {
            mixed.push(normalized_trade(ti_a, id, 5_000));
        }
        for id in 0..=max as u64 {
            mixed.push(normalized_trade(ti_b, id, 6_000));
        }
        mixed.push(normalized_trade(ti_c, 1, 7_000));
        assert_eq!(
            tx.send(Event::OrderFlowTrades(mixed.into_boxed_slice())),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.overflow_resyncs, 2);
        assert_eq!(stats.orderflow_gaps, 2);
        assert!(stats.high_water_mark <= capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 3);
        assert!(matches!(
            &events[0],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti_a && *at == UnixMs::new(5_000)
        ));
        assert!(matches!(
            &events[1],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti_b && *at == UnixMs::new(6_000)
        ));
        match &events[2] {
            Event::OrderFlowTrades(trades) => {
                assert!(trades.iter().all(|trade| trade.ticker_info == ti_c));
                assert_eq!(orderflow_trade_ids(trades), vec![1]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn orderflow_quality_and_reconnect_are_sticky_and_never_coalesced() {
        let capacity = 4;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let ti = ticker_info("AAAUSDT");
        assert_eq!(
            tx.send(quality_event(ti, 10, OrderFlowDataQuality::Gap)),
            SendOutcome::Delivered
        );
        assert_eq!(tx.send(reconnect_event(ti, 20)), SendOutcome::Delivered);
        assert_eq!(
            tx.send(quality_event(ti, 30, OrderFlowDataQuality::Healthy)),
            SendOutcome::Delivered
        );
        assert_eq!(
            tx.send(quality_event(ti, 31, OrderFlowDataQuality::Synchronizing)),
            SendOutcome::Delivered
        );
        assert_eq!(tx.stats().high_water_mark, capacity);

        // The queue is full of critical transitions; trade overflow must not
        // exceed the capacity or erase the undelivered Gap/Reconnect.
        assert_eq!(
            tx.send(Event::OrderFlowTrades(
                vec![normalized_trade(ti, 1, 40)].into_boxed_slice()
            )),
            SendOutcome::Overflow
        );
        assert_eq!(tx.stats().orderflow_gaps, 0);
        assert!(tx.stats().high_water_mark <= capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), capacity);
        assert!(matches!(
            &events[0],
            Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Gap, at, .. })
                if *at == UnixMs::new(10)
        ));
        assert!(matches!(
            &events[1],
            Event::OrderFlow(OrderFlowEvent::Reconnect { at, .. })
                if *at == UnixMs::new(20)
        ));
        assert!(matches!(
            &events[2],
            Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Healthy, at, .. })
                if *at == UnixMs::new(30)
        ));
        assert!(matches!(
            &events[3],
            Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Synchronizing, at, .. })
                if *at == UnixMs::new(31)
        ));
    }

    #[test]
    fn closed_receiver_returns_closed_without_counting_overflow() {
        let (mut tx, rx) = event_channel_with_capacity(2);
        drop(rx);
        let ti = ticker_info("AAAUSDT");
        assert_eq!(
            tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
            SendOutcome::Closed
        );
        assert_eq!(tx.stats().overflow_resyncs, 0);
    }

    #[test]
    fn raw_frame_queue_enforces_slot_and_byte_caps() {
        let (mut tx, mut rx) = raw_frame_channel(4, 8);
        assert!(matches!(
            tx.try_send(Ok(vec![1, 2, 3, 4, 5])),
            RawTrySend::Sent
        ));
        assert!(matches!(
            tx.try_send(Ok(vec![1, 2, 3, 4, 5])),
            RawTrySend::Full(_)
        ));
        assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1, 2, 3, 4, 5]);

        let (mut tx, mut rx) = raw_frame_channel(1, 1024);
        assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Sent));
        assert!(matches!(tx.try_send(Ok(vec![2])), RawTrySend::Full(_)));
        assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1]);
        assert!(matches!(tx.try_send(Ok(vec![2])), RawTrySend::Sent));
    }

    #[test]
    fn raw_frame_queue_admits_oversized_frame_into_empty_queue_then_blocks_next() {
        let (mut tx, mut rx) = raw_frame_channel(4, 8);

        assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Sent));
        assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Full(_)));
        assert_eq!(rx.try_recv().unwrap().unwrap().len(), 32);

        assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Sent));
        assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Full(_)));
        assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1]);

        assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Sent));
        assert_eq!(rx.try_recv().unwrap().unwrap().len(), 32);
    }

    struct DuplexPeer {
        reader: FragmentCollectorRead<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        writer: WebSocketWrite<tokio::io::WriteHalf<tokio::io::DuplexStream>>,
    }

    impl DuplexPeer {
        async fn send_text(&mut self, payload: &'static [u8]) {
            self.writer
                .write_frame(Frame::text(Payload::Borrowed(payload)))
                .await
                .unwrap();
        }

        async fn next_ping(&mut self) {
            loop {
                let mut noop = |_frame: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
                let frame = self.reader.read_frame(&mut noop).await.unwrap();
                if frame.opcode == OpCode::Text && frame.payload[..] == b"PING"[..] {
                    return;
                }
            }
        }
    }

    fn spawn_duplex_connection(
        heartbeat_policy: HeartbeatPolicy,
        frame_tx: RawFrameSender,
        backpressure_timeout: Duration,
    ) -> (tokio::task::JoinHandle<()>, DuplexPeer) {
        let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
        let (client_read, client_write) = tokio::io::split(client_stream);
        let (mut ws_read, ws_write) = fastwebsockets::after_handshake_split(
            client_read,
            client_write,
            fastwebsockets::Role::Client,
        );
        ws_read.set_auto_pong(false);
        ws_read.set_auto_close(false);
        let reader = FragmentCollectorRead::new(ws_read);
        let connection = WsConnection::new_with_backpressure_timeout(
            reader,
            ws_write,
            heartbeat_policy,
            frame_tx,
            backpressure_timeout,
        );
        let handle = tokio::spawn(connection.run());

        let (server_read, server_write) = tokio::io::split(server_stream);
        let (mut server_ws_read, server_ws_write) = fastwebsockets::after_handshake_split(
            server_read,
            server_write,
            fastwebsockets::Role::Server,
        );
        server_ws_read.set_auto_pong(false);
        server_ws_read.set_auto_close(false);
        let peer = DuplexPeer {
            reader: FragmentCollectorRead::new(server_ws_read),
            writer: server_ws_write,
        };
        (handle, peer)
    }

    #[tokio::test]
    async fn bounded_raw_frame_queue_services_heartbeat_and_recovers_after_transient_pressure() {
        let heartbeat = HeartbeatPolicy::periodic_text(
            b"PING",
            Duration::from_millis(25),
            Duration::from_secs(5),
        );
        let (frame_tx, mut frame_rx) = raw_frame_channel(1, 1024);
        let (handle, mut peer) =
            spawn_duplex_connection(heartbeat, frame_tx, Duration::from_millis(400));

        peer.send_text(b"one").await;
        peer.send_text(b"two").await;

        tokio::time::timeout(Duration::from_millis(300), peer.next_ping())
            .await
            .expect("heartbeat must keep firing while the raw frame queue is full");

        let first = tokio::time::timeout(Duration::from_millis(200), frame_rx.next())
            .await
            .expect("queued frame timeout")
            .expect("frame item");
        assert_eq!(first.unwrap(), b"one".to_vec());
        let second = tokio::time::timeout(Duration::from_millis(300), frame_rx.next())
            .await
            .expect("blocked frame timeout")
            .expect("frame item");
        assert_eq!(second.unwrap(), b"two".to_vec());
        assert!(
            !handle.is_finished(),
            "transient backpressure must not disconnect"
        );
        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn bounded_raw_frame_queue_heartbeats_then_fails_with_explicit_backpressure_error() {
        let heartbeat = HeartbeatPolicy::periodic_text(
            b"PING",
            Duration::from_millis(20),
            Duration::from_secs(5),
        );
        let (frame_tx, mut frame_rx) = raw_frame_channel(2, 1024);
        let (handle, mut peer) =
            spawn_duplex_connection(heartbeat, frame_tx, Duration::from_millis(250));

        peer.send_text(b"f1").await;
        peer.send_text(b"f2").await;
        peer.send_text(b"f3").await;

        tokio::time::timeout(Duration::from_millis(250), peer.next_ping())
            .await
            .expect("heartbeat must fire while the raw frame queue is full");
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("connection task must end after sustained backpressure")
            .unwrap();
        let item = tokio::time::timeout(Duration::from_secs(1), frame_rx.next())
            .await
            .expect("backpressure error timeout");
        match item {
            Some(Err(reason)) => assert_eq!(reason, RAW_FRAME_BACKPRESSURE_ERROR),
            other => panic!("expected explicit backpressure error, got {other:?}"),
        }
        assert!(frame_rx.next().await.is_none());
    }

    #[tokio::test]
    async fn channel_stream_drop_aborts_session_task_and_io_handle() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let drop_signal = Arc::new(AtomicBool::new(false));
        let adapter = MockAdapter::new(WsTransport::from_duplex(client), Arc::clone(&drop_signal));
        let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ticker_info("AAAUSDT"))]);
        let mut stream = WsSession::new(streams).run(adapter);
        let connected = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("connected event timeout");
        assert!(matches!(connected, Some(Event::Connected(_))));

        drop(stream);
        let wait_drop = async {
            while !drop_signal.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), wait_drop)
            .await
            .expect("session task must abort when ChannelStream is dropped");

        let mut buf = [0u8; 16];
        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match server.read(&mut buf).await {
                    Ok(0) | Err(_) => break true,
                    Ok(_) => continue,
                }
            }
        })
        .await
        .expect("io task must close the transport");
        assert!(closed);
    }

    struct DropSignalGuard(Arc<AtomicBool>);

    impl Drop for DropSignalGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    struct SessionTestAdapter {
        transport: Option<WsTransport>,
        events: Vec<Event>,
        heartbeat_policy: HeartbeatPolicy,
        _drop_signal: DropSignalGuard,
    }

    impl WsAdapter for SessionTestAdapter {
        fn heartbeat_policy(&self) -> HeartbeatPolicy {
            self.heartbeat_policy
        }

        async fn connect(&mut self) -> Result<WsTransport, String> {
            self.transport
                .take()
                .ok_or_else(|| "mock transport already used".to_string())
        }

        async fn on_connected(&mut self) -> Vec<Event> {
            std::mem::take(&mut self.events)
        }

        async fn on_text(&mut self, _payload: &[u8]) -> Result<Vec<Event>, String> {
            Ok(Vec::new())
        }

        async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
            Vec::new()
        }
    }

    struct OverflowDisconnectAdapter {
        transport: Option<WsTransport>,
        on_text_events: Option<Vec<Event>>,
        reconnect_tickers: Vec<TickerInfo>,
        _drop_signal: DropSignalGuard,
    }

    impl WsAdapter for OverflowDisconnectAdapter {
        fn heartbeat_policy(&self) -> HeartbeatPolicy {
            HeartbeatPolicy::server_driven(Duration::from_secs(30))
        }

        async fn connect(&mut self) -> Result<WsTransport, String> {
            self.transport
                .take()
                .ok_or_else(|| "mock transport already used".to_string())
        }

        async fn on_connected(&mut self) -> Vec<Event> {
            Vec::new()
        }

        async fn on_text(&mut self, _payload: &[u8]) -> Result<Vec<Event>, String> {
            Ok(self.on_text_events.take().unwrap_or_default())
        }

        async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
            let mut events = Vec::new();
            for (index, ticker_info) in self.reconnect_tickers.iter().enumerate() {
                events.push(Event::OrderFlowTrades(
                    vec![normalized_trade(
                        *ticker_info,
                        1 + index as u64,
                        100 + index as u64,
                    )]
                    .into_boxed_slice(),
                ));
            }
            events.extend(
                self.reconnect_tickers
                    .iter()
                    .map(|ticker_info| reconnect_event(*ticker_info, 9_999)),
            );
            events
        }
    }

    fn saturated_critical_events(ticker_info: TickerInfo, count: usize) -> Vec<Event> {
        (0..count)
            .map(|idx| {
                let at = (idx as u64) * 2;
                if idx % 2 == 0 {
                    quality_event(ticker_info, at, OrderFlowDataQuality::Gap)
                } else {
                    reconnect_event(ticker_info, at + 1)
                }
            })
            .collect()
    }

    fn session_duplex_transport() -> (WsTransport, DuplexPeer) {
        let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
        let transport = WsTransport::from_duplex(client_stream);
        let (server_read, server_write) = tokio::io::split(server_stream);
        let (mut server_ws_read, server_ws_write) = fastwebsockets::after_handshake_split(
            server_read,
            server_write,
            fastwebsockets::Role::Server,
        );
        server_ws_read.set_auto_pong(false);
        server_ws_read.set_auto_close(false);
        let peer = DuplexPeer {
            reader: FragmentCollectorRead::new(server_ws_read),
            writer: server_ws_write,
        };
        (transport, peer)
    }

    fn book_delta_with_levels(
        ticker_info: TickerInfo,
        update_id: u64,
        receive_ms: u64,
        levels: usize,
    ) -> Event {
        let mut delta = book_delta(ticker_info, update_id, receive_ms);
        delta.bids = (0..levels)
            .map(|idx| BookLevelDelta {
                price: Price::from_f64(100.0 + idx as f64),
                previous_qty: Qty::from_f64(0.0),
                current_qty: Qty::from_f64(1.0),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta))
    }

    #[test]
    fn stalled_consumer_repeated_reconnects_stay_bounded_and_preserve_boundaries() {
        let capacity = 6;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let ti = ticker_info("AAAUSDT");
        let stream = depth_stream(ti);
        let streams: Arc<[StreamKind]> = Arc::from(vec![stream]);
        let depth = depth_with_bid(100.0);

        for cycle in 0..64u64 {
            assert_eq!(
                tx.send(Event::Connected(Arc::clone(&streams))),
                SendOutcome::Delivered
            );
            let _ = tx.send(depth_event(stream, cycle + 1, &depth));
            assert_eq!(
                tx.send(Event::Disconnected(
                    Arc::clone(&streams),
                    format!("cycle-{cycle}"),
                )),
                SendOutcome::Delivered
            );
            assert!(tx.stats().high_water_mark <= capacity);
        }
        assert_eq!(tx.stats().high_water_mark, capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 5);
        assert!(matches!(
            &events[0],
            Event::Connected(streams) if streams.len() == 1 && streams[0] == stream
        ));
        assert!(matches!(
            &events[1],
            Event::Disconnected(streams, reason)
                if streams.len() == 1 && streams[0] == stream && reason == "cycle-0"
        ));
        assert!(matches!(
            &events[2],
            Event::Connected(streams) if streams.len() == 1 && streams[0] == stream
        ));
        assert!(matches!(
            &events[3],
            Event::DepthReceived(event_stream, time, _)
                if *event_stream == stream && *time == UnixMs::new(2)
        ));
        assert!(matches!(
            &events[4],
            Event::Disconnected(streams, reason)
                if streams.len() == 1 && streams[0] == stream && reason == "cycle-63"
        ));
    }

    #[tokio::test]
    async fn critical_queue_saturation_waits_and_recovers_without_dropping() {
        let capacity = 3;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let ti = ticker_info("AAAUSDT");
        assert_eq!(
            tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
            SendOutcome::Delivered
        );
        assert_eq!(tx.send(reconnect_event(ti, 2)), SendOutcome::Delivered);
        assert_eq!(
            tx.send(quality_event(ti, 3, OrderFlowDataQuality::Healthy)),
            SendOutcome::Delivered
        );
        assert_eq!(tx.stats().high_water_mark, capacity);

        match tx.try_send_critical(reconnect_event(ti, 4)) {
            CriticalSendOutcome::Full(Event::OrderFlow(OrderFlowEvent::Reconnect {
                ticker_info,
                at,
            })) => {
                assert_eq!(ticker_info, ti);
                assert_eq!(at, UnixMs::new(4));
            }
            CriticalSendOutcome::Full(_) => panic!("returned a different critical event"),
            CriticalSendOutcome::Done(_) => panic!("saturated critical queue must return Full"),
        }

        let mut pending = Box::pin(async {
            let mut outcomes = Vec::new();
            for event in [
                reconnect_event(ti, 4),
                quality_event(ti, 5, OrderFlowDataQuality::Synchronizing),
                reconnect_event(ti, 6),
            ] {
                outcomes.push(tx.send_critical_async(event).await);
            }
            outcomes
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(25), &mut pending)
                .await
                .is_err(),
            "critical send must wait while the queue is saturated"
        );

        let initial = drain_events(&mut rx);
        assert_eq!(initial.len(), capacity);
        let outcomes = tokio::time::timeout(Duration::from_secs(1), &mut pending)
            .await
            .expect("blocked critical sends must resume after drain");
        assert!(
            outcomes
                .iter()
                .all(|outcome| *outcome == SendOutcome::Delivered)
        );
        drop(pending);
        assert!(tx.stats().high_water_mark <= capacity);

        let mut events = initial;
        events.extend(drain_events(&mut rx));
        assert_eq!(events.len(), 6);
        assert!(matches!(
            &events[0],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti && *at == UnixMs::new(1)
        ));
        assert!(matches!(
            &events[1],
            Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
                if *ticker_info == ti && *at == UnixMs::new(2)
        ));
        assert!(matches!(
            &events[2],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Healthy,
            }) if *ticker_info == ti && *at == UnixMs::new(3)
        ));
        assert!(matches!(
            &events[3],
            Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
                if *ticker_info == ti && *at == UnixMs::new(4)
        ));
        assert!(matches!(
            &events[4],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Synchronizing,
            }) if *ticker_info == ti && *at == UnixMs::new(5)
        ));
        assert!(matches!(
            &events[5],
            Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
                if *ticker_info == ti && *at == UnixMs::new(6)
        ));
    }

    #[tokio::test]
    async fn cancellation_while_blocked_on_critical_backpressure_exits_cleanly() {
        let ti = ticker_info("AAAUSDT");
        let (mut tx, rx) = event_channel_with_capacity(1);
        assert_eq!(
            tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
            SendOutcome::Delivered
        );
        let mut send_fut = Box::pin(tx.send_critical_async(reconnect_event(ti, 2)));
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut send_fut)
                .await
                .is_err()
        );
        drop(rx);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), &mut send_fut)
                .await
                .expect("blocked critical send must be cancelled"),
            SendOutcome::Closed
        );
        drop(send_fut);

        let (mut tx, rx) = event_channel_with_capacity(1);
        assert_eq!(
            tx.send(quality_event(ti, 3, OrderFlowDataQuality::Gap)),
            SendOutcome::Delivered
        );
        let mut wait_fut = Box::pin(tx.wait_for_capacity());
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut wait_fut)
                .await
                .is_err()
        );
        drop(rx);
        assert!(
            !tokio::time::timeout(Duration::from_secs(1), &mut wait_fut)
                .await
                .expect("blocked capacity wait must be cancelled")
        );
        drop(wait_fut);

        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let drop_signal = Arc::new(AtomicBool::new(false));
        let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
        let adapter = SessionTestAdapter {
            transport: Some(WsTransport::from_duplex(client)),
            events: saturated_critical_events(ti, EVENT_QUEUE_CAPACITY),
            heartbeat_policy: HeartbeatPolicy::server_driven(Duration::from_secs(30)),
            _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
        };
        let stream = WsSession::new(streams).run(adapter);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!drop_signal.load(Ordering::SeqCst));

        drop(stream);
        let wait_drop = async {
            while !drop_signal.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), wait_drop)
            .await
            .expect("session task must exit when ChannelStream is dropped");

        let mut buf = [0u8; 16];
        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match server.read(&mut buf).await {
                    Ok(0) | Err(_) => break true,
                    Ok(_) => continue,
                }
            }
        })
        .await
        .expect("io task must close the transport");
        assert!(closed);
    }

    #[test]
    fn payload_memory_bounds_enforce_book_delta_levels_and_truncate_disconnect_reasons() {
        let capacity = 4;
        let (mut tx, mut rx) = event_channel_with_capacity(capacity);
        let ti = ticker_info("AAAUSDT");
        let oversized =
            book_delta_with_levels(ti, 1, 100, MAX_QUEUED_BOOK_DELTA_LEVELS.saturating_add(1));
        assert_eq!(tx.send(oversized), SendOutcome::Delivered);
        assert_eq!(tx.stats().high_water_mark, 1);

        assert_eq!(
            tx.send(book_delta_with_levels(ti, 2, 250, 1)),
            SendOutcome::Overflow
        );
        let stats = tx.stats();
        assert_eq!(stats.overflow_resyncs, 1);
        assert_eq!(stats.orderflow_gaps, 1);
        assert!(stats.high_water_mark <= capacity);

        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(
            &events[0],
            Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info,
                at,
                quality: OrderFlowDataQuality::Gap,
            }) if *ticker_info == ti && *at == UnixMs::new(250)
        ));

        let (mut tx, mut rx) = event_channel_with_capacity(2);
        let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
        let long_reason = "é".repeat(MAX_DISCONNECT_REASON_CHARS + 50);
        assert_eq!(
            tx.send(Event::Disconnected(Arc::clone(&streams), long_reason)),
            SendOutcome::Delivered
        );
        let events = drain_events(&mut rx);
        assert_eq!(events.len(), 1);
        let expected_reason = format!("{} (truncated)", "é".repeat(MAX_DISCONNECT_REASON_CHARS));
        match &events[0] {
            Event::Disconnected(actual_streams, reason) => {
                assert_eq!(actual_streams.as_ref(), streams.as_ref());
                assert_eq!(reason, &expected_reason);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn stalled_event_consumer_does_not_block_heartbeats_indefinitely() {
        let ti = ticker_info("AAAUSDT");
        let (transport, mut peer) = session_duplex_transport();
        let drop_signal = Arc::new(AtomicBool::new(false));
        let capacity = 4;
        let critical_send_timeout = Duration::from_millis(150);
        let adapter = SessionTestAdapter {
            transport: Some(transport),
            events: saturated_critical_events(ti, capacity),
            heartbeat_policy: HeartbeatPolicy::periodic_text(
                b"PING",
                Duration::from_millis(20),
                Duration::from_secs(5),
            ),
            _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
        };
        let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
        let mut stream =
            WsSession::new(streams).run_with_test_limits(adapter, capacity, critical_send_timeout);

        tokio::time::timeout(Duration::from_millis(500), peer.next_ping())
            .await
            .expect("heartbeat must be sent while the consumer is stalled");

        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            let mut noop = |_frame: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
            loop {
                if peer.reader.read_frame(&mut noop).await.is_err() {
                    break;
                }
            }
        })
        .await;
        assert!(
            closed.is_ok(),
            "connection must disconnect after the bounded critical send timeout"
        );

        let mut drained = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            let event = tokio::time::timeout(Duration::from_secs(1), stream.next())
                .await
                .expect("queued critical event timeout")
                .expect("session stream closed before queued events drained");
            drained.push(event);
        }
        assert_eq!(drained.len(), capacity);
        let trailing = tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .expect("trailing disconnect event timeout");
        match trailing {
            Some(Event::Disconnected(_, reason)) => {
                assert_eq!(reason, EVENT_QUEUE_OVERFLOW_REASON);
            }
            other => panic!("expected overflow disconnect, got {other:?}"),
        }

        drop(stream);
        let wait_drop = async {
            while !drop_signal.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), wait_drop)
            .await
            .expect("session task must exit after ChannelStream drop");
    }

    #[tokio::test]
    async fn session_disconnect_after_overflow_delivers_reconnect_for_all_markets() {
        let ti_a = ticker_info("AAAUSDT");
        let ti_b = ticker_info("BBBUSDT");
        let streams: Arc<[StreamKind]> = Arc::from(vec![trades_stream(ti_a), trades_stream(ti_b)]);
        let (transport, mut peer) = session_duplex_transport();
        let drop_signal = Arc::new(AtomicBool::new(false));
        let adapter = OverflowDisconnectAdapter {
            transport: Some(transport),
            on_text_events: Some(vec![Event::OrderFlowTrades(
                vec![normalized_trade(ti_a, 50, 300)].into_boxed_slice(),
            )]),
            reconnect_tickers: vec![ti_a, ti_b],
            _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
        };
        let mut stream =
            WsSession::new(streams).run_with_test_limits(adapter, 1, Duration::from_secs(30));

        // The queue holds the initial Connected event (capacity 1). The next
        // outbound batch overflows it and forces a disconnect; on_disconnected
        // flushes overflowing trade batches before the Reconnect markers.
        peer.send_text(b"trigger").await;

        let mut reconnects = Vec::new();
        let collect = async {
            while reconnects.len() < 2 {
                let Some(event) = stream.next().await else {
                    break;
                };
                if let Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, .. }) = event {
                    reconnects.push(ticker_info);
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(2), collect)
            .await
            .expect("overflow must not suppress reconnect events");
        assert_eq!(reconnects, vec![ti_a, ti_b]);

        drop(stream);
        let wait_drop = async {
            while !drop_signal.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), wait_drop)
            .await
            .expect("session task must exit after ChannelStream drop");
    }

    const WS_BENCH_MARKETS: [&str; 8] = [
        "BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "ADAUSDT", "AVAXUSDT", "DOGEUSDT",
    ];
    const WS_BENCH_FILL_ROUNDS: usize = 53;
    const WS_BENCH_REFILL_SLOTS: usize = 3;
    const WS_BENCH_RAW_FRAME_BYTES: usize = 256;
    const WS_BENCH_RAW_SMALL_OVERFLOW: usize = 16;
    const WS_BENCH_RAW_LARGE_DIVISOR: usize = 64;
    const WS_BENCH_RAW_LARGE_OVERFLOW: usize = 4;

    #[derive(Clone, Copy)]
    struct WsBenchCycleStats {
        event_sends: usize,
        drained_events: usize,
        event_stats: EventQueueStats,
        raw_slot_sent: usize,
        raw_slot_full: usize,
        raw_slot_peak: usize,
        raw_byte_sent: usize,
        raw_byte_full: usize,
        raw_byte_peak: usize,
    }

    fn run_ws_backpressure_cycle() -> WsBenchCycleStats {
        let infos: Vec<TickerInfo> = WS_BENCH_MARKETS
            .iter()
            .map(|symbol| ticker_info(symbol))
            .collect();
        let depth_streams: Vec<StreamKind> = infos.iter().map(|info| depth_stream(*info)).collect();
        let kline_streams: Vec<StreamKind> = infos.iter().map(|info| kline_stream(*info)).collect();
        let trade_streams: Vec<StreamKind> =
            infos.iter().map(|info| trades_stream(*info)).collect();

        let (mut tx, mut rx) = event_channel();
        let mut event_sends = 0usize;

        // Depth burst: 8 markets x 4 snapshots (1 delivered + 3 coalesced each).
        for (market_index, stream) in depth_streams.iter().enumerate() {
            for update in 0..4u64 {
                let depth = depth_with_bid(100.0 + market_index as f64 + update as f64);
                let _ = tx.send(depth_event(*stream, 100 + update, &depth));
                event_sends += 1;
            }
        }

        // Kline burst: 8 markets x 4 buckets x 2 updates (same bucket coalesces).
        for stream in &kline_streams {
            for bucket in 0..4u64 {
                for _ in 0..2 {
                    let _ = tx.send(Event::KlineReceived(
                        *stream,
                        kline(100 + bucket, 1.0 + bucket as f64),
                    ));
                    event_sends += 1;
                }
            }
        }

        // Trade burst: 8 markets x 4 batches of 4 trades (first delivered, rest merge).
        for stream in &trade_streams {
            for batch in 0..4u64 {
                let trades = (0..4u64)
                    .map(|offset| trade(batch * 4 + offset + 1, 1_000 + batch * 10 + offset))
                    .collect::<Vec<_>>();
                let _ = tx.send(trades_event(*stream, 2_000 + batch, trades));
                event_sends += 1;
            }
        }

        // Orderflow burst: book deltas plus single normalized trades per ticker.
        for (market_index, info) in infos.iter().enumerate() {
            for delta in 0..4u64 {
                let _ = tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                    *info,
                    1 + delta,
                    3_000 + market_index as u64 * 10 + delta,
                ))));
                event_sends += 1;
            }
            for trade_index in 0..3u64 {
                let _ = tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
                    *info,
                    trade_index + 1,
                    4_000 + market_index as u64 * 10 + trade_index,
                ))));
                event_sends += 1;
            }
        }

        // Fill the event queue to capacity with distinct kline timestamps; each
        // timestamp is updated twice so the second update coalesces.
        for round in 0..WS_BENCH_FILL_ROUNDS as u64 {
            for stream in &kline_streams {
                for _ in 0..2 {
                    let _ = tx.send(Event::KlineReceived(*stream, kline(1_000 + round, 2.0)));
                    event_sends += 1;
                }
            }
        }

        // Saturated orderflow recovery: with the queue full, each new book
        // delta sheds that ticker's queued deltas and emits an explicit Gap.
        for (market_index, info) in infos.iter().enumerate() {
            if market_index > 0 {
                for slot in 0..WS_BENCH_REFILL_SLOTS as u64 {
                    let _ = tx.send(Event::KlineReceived(
                        kline_streams[0],
                        kline(5_000 + market_index as u64 * 10 + slot, 3.0),
                    ));
                    event_sends += 1;
                }
            }
            let outcome = tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                *info,
                100 + market_index as u64,
                9_000 + market_index as u64,
            ))));
            assert_eq!(outcome, SendOutcome::Overflow);
            event_sends += 1;
        }

        let event_stats = tx.stats();
        let drained = drain_events(&mut rx);
        let drained_events = drained.len();
        std::hint::black_box(drained_events);

        let (mut raw_tx, mut raw_rx) =
            raw_frame_channel(RAW_FRAME_QUEUE_CAPACITY, RAW_FRAME_QUEUE_BYTE_CAPACITY);
        let mut raw_slot_sent = 0usize;
        let mut raw_slot_full = 0usize;
        for index in 0..RAW_FRAME_QUEUE_CAPACITY + WS_BENCH_RAW_SMALL_OVERFLOW {
            let mut payload = vec![0u8; WS_BENCH_RAW_FRAME_BYTES];
            payload[0] = index as u8;
            match raw_tx.try_send(Ok(payload)) {
                RawTrySend::Sent => raw_slot_sent += 1,
                RawTrySend::Full(_) => raw_slot_full += 1,
                RawTrySend::Closed => panic!("raw frame queue closed unexpectedly"),
            }
        }
        let raw_slot_peak = raw_slot_sent.min(RAW_FRAME_QUEUE_CAPACITY);
        let mut drained_raw_bytes = 0usize;
        while let Some(frame) = raw_rx.try_recv() {
            drained_raw_bytes += frame.expect("raw frame").len();
        }
        std::hint::black_box(drained_raw_bytes);

        let large_frame_bytes = RAW_FRAME_QUEUE_BYTE_CAPACITY / WS_BENCH_RAW_LARGE_DIVISOR;
        let large_frames_fit = RAW_FRAME_QUEUE_BYTE_CAPACITY / large_frame_bytes;
        let mut raw_byte_sent = 0usize;
        let mut raw_byte_full = 0usize;
        for _ in 0..large_frames_fit + WS_BENCH_RAW_LARGE_OVERFLOW {
            match raw_tx.try_send(Ok(vec![0u8; large_frame_bytes])) {
                RawTrySend::Sent => raw_byte_sent += 1,
                RawTrySend::Full(_) => raw_byte_full += 1,
                RawTrySend::Closed => panic!("raw frame queue closed unexpectedly"),
            }
        }
        let raw_byte_peak = raw_byte_sent * large_frame_bytes;
        while let Some(frame) = raw_rx.try_recv() {
            std::hint::black_box(frame.expect("raw frame").len());
        }

        WsBenchCycleStats {
            event_sends,
            drained_events,
            event_stats,
            raw_slot_sent,
            raw_slot_full,
            raw_slot_peak,
            raw_byte_sent,
            raw_byte_full,
            raw_byte_peak,
        }
    }

    fn ws_bench_percentile(sorted: &[f64], fraction: f64) -> f64 {
        if sorted.is_empty() {
            return 0.0;
        }
        let last = sorted.len() - 1;
        let index = ((last as f64) * fraction).round() as usize;
        sorted[index.min(last)]
    }

    fn ws_bench_format_latency(ns: f64) -> String {
        if ns >= 1_000_000.0 {
            format!("{:.2} ms", ns / 1_000_000.0)
        } else if ns >= 1_000.0 {
            format!("{:.2} us", ns / 1_000.0)
        } else {
            format!("{ns:.1} ns")
        }
    }

    fn ws_bench_format_rate(rate: f64) -> String {
        if rate >= 1e9 {
            format!("{:.2} G/s", rate / 1e9)
        } else if rate >= 1e6 {
            format!("{:.2} M/s", rate / 1e6)
        } else if rate >= 1e3 {
            format!("{:.2} K/s", rate / 1e3)
        } else {
            format!("{rate:.0} /s")
        }
    }

    #[test]
    #[ignore = "release replay benchmark; run with --ignored --nocapture"]
    fn ws_backpressure_replay_benchmark() {
        let first = run_ws_backpressure_cycle();
        assert_eq!(first.event_stats.coalesced_depth, 24);
        assert_eq!(first.event_stats.coalesced_kline, 32 + 424);
        assert_eq!(first.event_stats.coalesced_trade_batches, 24);
        assert_eq!(first.event_stats.orderflow_gaps, 8);
        assert_eq!(first.event_stats.overflow_resyncs, 8);
        assert_eq!(first.event_stats.high_water_mark, EVENT_QUEUE_CAPACITY);
        assert_eq!(first.drained_events, 509);
        assert_eq!(first.raw_slot_sent, RAW_FRAME_QUEUE_CAPACITY);
        assert_eq!(first.raw_slot_full, WS_BENCH_RAW_SMALL_OVERFLOW);
        assert_eq!(first.raw_slot_peak, RAW_FRAME_QUEUE_CAPACITY);
        assert_eq!(first.raw_byte_sent, 64);
        assert_eq!(first.raw_byte_full, WS_BENCH_RAW_LARGE_OVERFLOW);
        assert_eq!(first.raw_byte_peak, RAW_FRAME_QUEUE_BYTE_CAPACITY);

        let warmup_start = std::time::Instant::now();
        let mut warmup_ops = 0usize;
        while warmup_start.elapsed() < std::time::Duration::from_millis(20) && warmup_ops < 500 {
            std::hint::black_box(run_ws_backpressure_cycle());
            warmup_ops += 1;
        }

        let mut probe_iters = 1usize;
        let per_op_ns = loop {
            let start = std::time::Instant::now();
            for _ in 0..probe_iters {
                std::hint::black_box(run_ws_backpressure_cycle());
            }
            let elapsed = start.elapsed().as_nanos() as f64;
            if elapsed >= 1_000_000.0 || probe_iters >= 1 << 12 {
                break (elapsed / probe_iters as f64).max(1.0);
            }
            probe_iters = (probe_iters * 2).min(1 << 12);
        };
        let samples = if per_op_ns > 25_000_000.0 { 15 } else { 21 };
        let iters_per_sample = ((8_000_000.0 / per_op_ns).ceil() as usize).clamp(1, 1 << 12);
        let mut latencies = Vec::with_capacity(samples);
        for _ in 0..samples {
            let start = std::time::Instant::now();
            for _ in 0..iters_per_sample {
                std::hint::black_box(run_ws_backpressure_cycle());
            }
            let elapsed = start.elapsed().as_nanos() as f64;
            latencies.push(elapsed / iters_per_sample as f64);
        }
        latencies.sort_by(|left, right| left.total_cmp(right));
        let median = ws_bench_percentile(&latencies, 0.5);
        let p95 = ws_bench_percentile(&latencies, 0.95);
        let p99 = ws_bench_percentile(&latencies, 0.99);
        let total_items = first.event_sends
            + first.raw_slot_sent
            + first.raw_slot_full
            + first.raw_byte_sent
            + first.raw_byte_full;
        let throughput = total_items as f64 * 1e9 / median;

        println!("ws_backpressure_replay_benchmark");
        println!(
            "latency is per full replay cycle; throughput counts event-queue sends plus raw-frame send attempts"
        );
        println!(
            "{:<32} {:>10} {:>10} {:>10} {:>12} {:>10} {:>12} {:>9} {:>9}",
            "case",
            "median",
            "p95",
            "p99",
            "throughput",
            "queue_hwm",
            "co_d/k/t",
            "of_gaps",
            "overflow"
        );
        println!(
            "{:<32} {:>10} {:>10} {:>10} {:>12} {:>10} {:>12} {:>9} {:>9}",
            "depth+kline+trade+orderflow",
            ws_bench_format_latency(median),
            ws_bench_format_latency(p95),
            ws_bench_format_latency(p99),
            ws_bench_format_rate(throughput),
            first.event_stats.high_water_mark,
            format!(
                "{}/{}/{}",
                first.event_stats.coalesced_depth,
                first.event_stats.coalesced_kline,
                first.event_stats.coalesced_trade_batches
            ),
            first.event_stats.orderflow_gaps,
            first.event_stats.overflow_resyncs,
        );
        println!(
            "  event_queue sends={} drained_events={} coalesced_depth={} coalesced_kline={} coalesced_trade_batches={} orderflow_gaps={} overflow_resyncs={} high_water_mark={}",
            first.event_sends,
            first.drained_events,
            first.event_stats.coalesced_depth,
            first.event_stats.coalesced_kline,
            first.event_stats.coalesced_trade_batches,
            first.event_stats.orderflow_gaps,
            first.event_stats.overflow_resyncs,
            first.event_stats.high_water_mark,
        );
        println!(
            "  raw_frame_queue slot_capacity={} byte_capacity={} slot_sent={} slot_full={} slot_hwm={} byte_sent={} byte_full={} byte_hwm={} raw_peak_bytes={}",
            RAW_FRAME_QUEUE_CAPACITY,
            RAW_FRAME_QUEUE_BYTE_CAPACITY,
            first.raw_slot_sent,
            first.raw_slot_full,
            first.raw_slot_peak,
            first.raw_byte_sent,
            first.raw_byte_full,
            first.raw_byte_peak,
            first.raw_byte_peak,
        );
    }
}

#[cfg(all(test, feature = "unbounded-channel"))]
mod unbounded_tests {
    use super::test_support::*;
    use super::*;
    use crate::orderflow::{OrderFlowDataQuality, OrderFlowEvent};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::AsyncReadExt;

    #[test]
    fn unbounded_channel_delivers_every_event_without_coalescing_or_overflow() {
        let (mut tx, mut rx) = event_channel();
        let ti = ticker_info("AAAUSDT");
        let stream_d = depth_stream(ti);
        let stream_k = kline_stream(ti);
        let stream_t = trades_stream(ti);
        let mut expected = Vec::new();

        for i in 0..100 {
            let event =
                Event::DepthReceived(stream_d, UnixMs::new(i), depth_with_bid(100.0 + i as f64));
            assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
            expected.push(event);
        }
        for i in 0..20 {
            let event = Event::KlineReceived(stream_k, kline(100, 1.0 + i as f64));
            assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
            expected.push(event);
        }
        for i in 0..10 {
            let event = Event::TradesReceived(
                stream_t,
                UnixMs::new(i),
                vec![trade(i, i)].into_boxed_slice(),
            );
            assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
            expected.push(event);
        }
        for i in 0..10 {
            let event = Event::OrderFlowTrades(vec![normalized_trade(ti, i, i)].into_boxed_slice());
            assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
            expected.push(event);
        }
        for i in 0..10 {
            let event = Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(ti, i, i)));
            assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
            expected.push(event);
        }
        let gap = quality_event(ti, 50, OrderFlowDataQuality::Gap);
        assert_eq!(tx.send(gap.clone()), SendOutcome::Delivered);
        expected.push(gap);
        let healthy = quality_event(ti, 51, OrderFlowDataQuality::Healthy);
        assert_eq!(tx.send(healthy.clone()), SendOutcome::Delivered);
        expected.push(healthy);
        let reconnect = reconnect_event(ti, 52);
        assert_eq!(tx.send(reconnect.clone()), SendOutcome::Delivered);
        expected.push(reconnect);
        let discontinuous = Event::DepthDiscontinuous {
            stream: stream_d,
            time: UnixMs::new(101),
            depth: depth_with_bid(99.0),
            reason: crate::adapter::DepthDiscontinuityReason::Resynced,
        };
        assert_eq!(tx.send(discontinuous.clone()), SendOutcome::Delivered);
        expected.push(discontinuous);
        let connected = Event::Connected(Arc::from(vec![stream_d]));
        assert_eq!(tx.send(connected.clone()), SendOutcome::Delivered);
        expected.push(connected);

        assert_eq!(tx.stats(), EventQueueStats::default());
        let events = drain_events(&mut rx);
        assert_eq!(events.len(), expected.len());
        for (got, want) in events.iter().zip(expected.iter()) {
            assert_eq!(format!("{got:?}"), format!("{want:?}"));
        }
    }

    #[test]
    fn unbounded_send_to_closed_channel_returns_closed() {
        let (mut tx, rx) = event_channel();
        drop(rx);
        let ti = ticker_info("AAAUSDT");
        assert_eq!(
            tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
            SendOutcome::Closed
        );
        assert_eq!(tx.stats(), EventQueueStats::default());
    }

    #[tokio::test]
    async fn unbounded_channel_stream_drop_aborts_session_task_and_io_handle() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let drop_signal = Arc::new(AtomicBool::new(false));
        let adapter = MockAdapter::new(WsTransport::from_duplex(client), Arc::clone(&drop_signal));
        let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ticker_info("AAAUSDT"))]);
        let mut stream = WsSession::new(streams).run(adapter);
        let connected = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("connected event timeout");
        assert!(matches!(connected, Some(Event::Connected(_))));

        drop(stream);
        let wait_drop = async {
            while !drop_signal.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), wait_drop)
            .await
            .expect("session task must abort when ChannelStream is dropped");

        let mut buf = [0u8; 16];
        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match server.read(&mut buf).await {
                    Ok(0) | Err(_) => break true,
                    Ok(_) => continue,
                }
            }
        })
        .await
        .expect("io task must close the transport");
        assert!(closed);
    }
}
