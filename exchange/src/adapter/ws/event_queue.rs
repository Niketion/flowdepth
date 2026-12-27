//! Bounded and unbounded WebSocket event channels.
//!
//! The default build uses a bounded, event-aware queue with coalescing,
//! eviction, and order-flow batching. With `feature = "unbounded-channel"`,
//! the channel is an unbounded FIFO pass-through.

use crate::adapter::Event;
#[cfg(not(feature = "unbounded-channel"))]
use crate::adapter::{DepthDiscontinuityReason, StreamKind};
#[cfg(not(feature = "unbounded-channel"))]
use crate::depth::Depth;
#[cfg(not(feature = "unbounded-channel"))]
use crate::orderflow::{NormalizedTradeEvent, OrderFlowDataQuality, OrderFlowEvent};
#[cfg(not(feature = "unbounded-channel"))]
use crate::{TickerInfo, UnixMs};

#[cfg(feature = "unbounded-channel")]
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
#[cfg(not(feature = "unbounded-channel"))]
use std::sync::Arc;
#[cfg(not(feature = "unbounded-channel"))]
use std::time::Duration;

/// Bounded event queue slot capacity when the `unbounded-channel` feature is off.
#[cfg(not(feature = "unbounded-channel"))]
pub(super) const EVENT_QUEUE_CAPACITY: usize = 512;
/// Maximum total number of legacy trades held in queued `TradesReceived` events.
#[cfg(not(feature = "unbounded-channel"))]
pub(super) const MAX_QUEUED_TRADES: usize = 16_384;
/// Maximum total number of normalized trades held in queued order-flow events.
#[cfg(not(feature = "unbounded-channel"))]
pub(super) const MAX_QUEUED_ORDERFLOW_TRADES: usize = 16_384;
/// Maximum total number of book delta levels held in queued `BookDelta` events.
#[cfg(not(feature = "unbounded-channel"))]
pub(super) const MAX_QUEUED_BOOK_DELTA_LEVELS: usize = 65_536;
/// Maximum number of characters retained in a queued `Disconnected` reason.
#[cfg(not(feature = "unbounded-channel"))]
pub(super) const MAX_DISCONNECT_REASON_CHARS: usize = 512;
/// Disconnect reason used when the bounded event queue cannot accept an event.
pub(super) const EVENT_QUEUE_OVERFLOW_REASON: &str =
    "WebSocket event queue overflow (backpressure)";

#[cfg(not(feature = "unbounded-channel"))]
const DROP_LOG_INTERVAL: Duration = Duration::from_secs(5);

#[cfg(not(feature = "unbounded-channel"))]
pub(super) fn lock_unpoisoned<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Structured backpressure telemetry for the bounded event queue.
#[cfg(any(not(feature = "unbounded-channel"), test))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct EventQueueStats {
    pub(super) coalesced_depth: u64,
    pub(super) coalesced_kline: u64,
    pub(super) coalesced_trade_batches: u64,
    pub(super) orderflow_gaps: u64,
    pub(super) overflow_resyncs: u64,
    pub(super) high_water_mark: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "unbounded-channel", allow(dead_code))]
pub(super) enum SendOutcome {
    Delivered,
    Coalesced,
    Overflow,
    Closed,
}

pub(super) fn is_critical_event(event: &Event) -> bool {
    matches!(
        event,
        Event::Connected(_)
            | Event::Disconnected(_, _)
            | Event::OrderFlow(crate::orderflow::OrderFlowEvent::Quality { .. })
            | Event::OrderFlow(crate::orderflow::OrderFlowEvent::Reconnect { .. })
    )
}

#[cfg(not(feature = "unbounded-channel"))]
pub(super) enum CriticalSendOutcome {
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
pub(super) struct EventSender {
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

    pub(super) fn try_send_critical(&mut self, event: Event) -> CriticalSendOutcome {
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

    pub(super) fn send(&mut self, event: Event) -> SendOutcome {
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

    pub(super) async fn send_critical_async(&mut self, event: Event) -> SendOutcome {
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

    pub(super) async fn wait_for_capacity(&mut self) -> bool {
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
    pub(super) fn stats(&self) -> EventQueueStats {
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
pub(super) struct EventReceiver {
    shared: Arc<std::sync::Mutex<EventQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
impl EventReceiver {
    fn new(shared: Arc<std::sync::Mutex<EventQueueState>>) -> Self {
        Self { shared }
    }

    #[cfg(test)]
    pub(super) fn try_recv(&mut self) -> Option<Event> {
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
pub(super) struct EventSender {
    inner: UnboundedSender<Event>,
}

#[cfg(feature = "unbounded-channel")]
impl EventSender {
    fn new(inner: UnboundedSender<Event>) -> Self {
        Self { inner }
    }

    pub(super) fn send(&mut self, event: Event) -> SendOutcome {
        match self.inner.unbounded_send(event) {
            Ok(()) => SendOutcome::Delivered,
            Err(_) => SendOutcome::Closed,
        }
    }

    pub(super) async fn send_critical_async(&mut self, event: Event) -> SendOutcome {
        self.send(event)
    }

    pub(super) async fn wait_for_capacity(&mut self) -> bool {
        true
    }

    #[cfg(test)]
    pub(super) fn stats(&self) -> EventQueueStats {
        EventQueueStats::default()
    }
}

#[cfg(feature = "unbounded-channel")]
pub(super) struct EventReceiver {
    inner: UnboundedReceiver<Event>,
}

#[cfg(feature = "unbounded-channel")]
impl EventReceiver {
    fn new(inner: UnboundedReceiver<Event>) -> Self {
        Self { inner }
    }

    #[cfg(test)]
    pub(super) fn try_recv(&mut self) -> Option<Event> {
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

pub(super) fn event_channel() -> (EventSender, EventReceiver) {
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
pub(super) fn event_channel_with_capacity(capacity: usize) -> (EventSender, EventReceiver) {
    let shared = Arc::new(std::sync::Mutex::new(EventQueueState::new(capacity)));
    (
        EventSender::new(Arc::clone(&shared)),
        EventReceiver::new(shared),
    )
}
