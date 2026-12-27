use super::super::event_queue::EventReceiver;
use super::super::*;
use crate::Kline;
use crate::adapter::{Exchange, PushFrequency, StreamTicksize};
use crate::depth::Depth;
use crate::orderflow::{
    AggressorSide, BookContinuity, BookDeltaEvent, NormalizedTradeEvent, OrderFlowDataQuality,
    OrderFlowEvent,
};
use crate::unit::{MinTicksize, Price, Qty};
use crate::{Timeframe, Volume};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
