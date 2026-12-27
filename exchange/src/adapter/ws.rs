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
mod heartbeat;
mod raw_queue;
mod session;
#[cfg(test)]
mod tests;
mod transport;

pub(super) use heartbeat::HeartbeatPolicy;
#[allow(unused_imports)]
pub(crate) use heartbeat::PingPayload;
#[allow(unused_imports)]
pub(super) use session::ChannelStream;
pub(super) use session::{WsAdapter, WsSession};
pub(super) use transport::{TCP_CONNECT_TIMEOUT, TLS_CONNECTOR, WsTransport};

use crate::adapter::{Event, StreamKind};
use crate::unit::qty::QtyNormalization;
use crate::{Ticker, TickerInfo, Trade, UnixMs};
use rustc_hash::FxHashMap;
use session::ADAPTER_TICK_INTERVAL;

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
