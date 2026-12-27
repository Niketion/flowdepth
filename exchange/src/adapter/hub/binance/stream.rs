use crate::orderflow::{
    AggressorSide, BookContinuity, BookDeltaEvent, BookLevelDelta, NormalizedTradeEvent,
    OrderFlowDataQuality, OrderFlowEvent,
};
use crate::{
    Event, Kline, Price, PushFrequency, Ticker, TickerInfo, Trade, UnixMs, Volume,
    adapter::{
        DepthDiscontinuityReason, MarketKind, StreamKind, StreamTicksize,
        depth_sync::{DepthDiffOutcome, DepthSyncMachine, DepthSyncPolicy, SnapshotPoll},
        hub::{HeartbeatPolicy, TradeBuffer, WsAdapter, WsSession, WsTransport},
    },
    depth::{DeOrder, DepthPayload, DepthUpdate, LocalDepthCache},
    serde_util::de_string_to_number,
    unit::qty::{QtyNormalization, SizeUnit, volume_size_unit},
};

use super::{BinanceHandle, exchange_from_market_type, raw_qty_unit_from_market_type};
use crate::adapter::hub::AdapterError;
use futures::Stream;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use sonic_rs::{JsonValueTrait, to_object_iter_unchecked};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::oneshot;

fn binance_heartbeat_policy(market: MarketKind) -> HeartbeatPolicy {
    let silence_timeout = match market {
        MarketKind::Spot => Duration::from_secs(45),
        MarketKind::LinearPerps | MarketKind::InversePerps => Duration::from_secs(240),
    };

    HeartbeatPolicy::server_driven(silence_timeout)
}

fn ws_domain_from_market_type(market: MarketKind) -> &'static str {
    match market {
        MarketKind::Spot => "stream.binance.com",
        MarketKind::LinearPerps => "fstream.binance.com",
        MarketKind::InversePerps => "dstream.binance.com",
    }
}

#[derive(Clone, Copy)]
enum WsTrafficKind {
    Public,
    Market,
}

fn ws_stream_path(market: MarketKind, traffic_kind: WsTrafficKind) -> &'static str {
    match market {
        MarketKind::Spot => "stream",
        MarketKind::LinearPerps | MarketKind::InversePerps => match traffic_kind {
            WsTrafficKind::Public => "public/stream",
            WsTrafficKind::Market => "market/stream",
        },
    }
}

async fn connect_stream_socket(
    market: MarketKind,
    traffic_kind: WsTrafficKind,
    stream: &str,
    proxy_cfg: Option<&crate::proxy::Proxy>,
) -> Result<WsTransport, String> {
    let domain = ws_domain_from_market_type(market);
    let stream_path = ws_stream_path(market, traffic_kind);
    let url = format!("wss://{domain}/{stream_path}?streams={stream}");

    WsTransport::establish(domain, &url, proxy_cfg)
        .await
        .map_err(|e| format!("Failed to connect to websocket: {e}"))
}

#[derive(Deserialize, Debug, Clone)]
struct SonicKline {
    #[serde(rename = "t")]
    time: u64,
    #[serde(rename = "o", deserialize_with = "de_string_to_number")]
    open: f64,
    #[serde(rename = "h", deserialize_with = "de_string_to_number")]
    high: f64,
    #[serde(rename = "l", deserialize_with = "de_string_to_number")]
    low: f64,
    #[serde(rename = "c", deserialize_with = "de_string_to_number")]
    close: f64,
    #[serde(rename = "v", deserialize_with = "de_string_to_number")]
    volume: f64,
    #[serde(rename = "V", deserialize_with = "de_string_to_number")]
    taker_buy_base_asset_volume: f64,
    #[serde(rename = "i")]
    interval: String,
}

#[derive(Deserialize, Debug, Clone)]
struct SonicKlineWrap {
    #[serde(rename = "s")]
    symbol: String,
    #[serde(rename = "k")]
    kline: SonicKline,
}

#[derive(Deserialize, Debug)]
struct SonicTrade {
    #[serde(rename = "t")]
    raw_id: Option<u64>,
    #[serde(rename = "a")]
    aggregate_id: Option<u64>,
    #[serde(rename = "E")]
    event_time: u64,
    #[serde(rename = "T")]
    time: u64,
    #[serde(rename = "p", deserialize_with = "de_string_to_number")]
    price: f64,
    #[serde(rename = "q", deserialize_with = "de_string_to_number")]
    qty: f64,
    #[serde(rename = "m")]
    is_sell: bool,
    /// Undocumented fields observed on Binance USDⓈ-M `@trade` non-execution markers.
    #[serde(rename = "X")]
    execution_type: Option<String>,
    #[serde(rename = "st")]
    stream_status: Option<u8>,
}

impl SonicTrade {
    fn stream_id(&self, kind: TradeStreamKind) -> Option<u64> {
        match kind {
            TradeStreamKind::Raw => self.raw_id,
            TradeStreamKind::Aggregate => self.aggregate_id,
        }
    }
}

enum SonicDepth {
    Spot(SpotDepth),
    Perp(PerpDepth),
}

impl SonicDepth {
    fn apply_depth_diff(
        &self,
        orderbook: &mut LocalDepthCache,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        prev_id: &mut u64,
        receive_time: crate::UnixMs,
    ) -> ApplyDepthResult {
        let last_update_id = orderbook.last_update_id;

        match self {
            SonicDepth::Perp(de_depth) => {
                if last_update_id == 0 || de_depth.final_id <= last_update_id {
                    return ApplyDepthResult::Skipped;
                }

                let next_expected = last_update_id.saturating_add(1);
                if *prev_id == 0 {
                    if (de_depth.first_id > next_expected) || (next_expected > de_depth.final_id) {
                        return ApplyDepthResult::NeedsResync(format!(
                            "Perp first event out of sync. first_id={}, final_id={}, snapshot_last_id={}",
                            de_depth.first_id, de_depth.final_id, last_update_id
                        ));
                    }
                } else if *prev_id != de_depth.prev_final_id {
                    return ApplyDepthResult::NeedsResync(format!(
                        "Perp out of sync. expected prev_final_id={}, got={}",
                        *prev_id, de_depth.prev_final_id
                    ));
                }

                let delta = normalized_delta_event(
                    self,
                    orderbook,
                    ticker_info,
                    qty_norm,
                    receive_time,
                    BookContinuity::Continuous,
                );
                orderbook.update_with_qty_norm(
                    DepthUpdate::Diff(self.into()),
                    ticker_info.min_ticksize,
                    Some(qty_norm),
                );

                *prev_id = de_depth.final_id;
                ApplyDepthResult::Applied(de_depth.time, delta)
            }
            SonicDepth::Spot(de_depth) => {
                if last_update_id == 0 || de_depth.final_id <= last_update_id {
                    return ApplyDepthResult::Skipped;
                }

                let next_expected = last_update_id.saturating_add(1);
                if *prev_id == 0 {
                    if (de_depth.first_id > next_expected) || (next_expected > de_depth.final_id) {
                        return ApplyDepthResult::NeedsResync(format!(
                            "Spot first event out of sync. first_id={}, final_id={}, snapshot_last_id={}",
                            de_depth.first_id, de_depth.final_id, last_update_id
                        ));
                    }
                } else {
                    let expected_prev = de_depth.first_id.saturating_sub(1);
                    if *prev_id != expected_prev {
                        return ApplyDepthResult::NeedsResync(format!(
                            "Spot out of sync. expected prev_id={}, got={}",
                            *prev_id, expected_prev
                        ));
                    }
                }

                let delta = normalized_delta_event(
                    self,
                    orderbook,
                    ticker_info,
                    qty_norm,
                    receive_time,
                    BookContinuity::Continuous,
                );
                orderbook.update_with_qty_norm(
                    DepthUpdate::Diff(self.into()),
                    ticker_info.min_ticksize,
                    Some(qty_norm),
                );

                *prev_id = de_depth.final_id;
                ApplyDepthResult::Applied(de_depth.time, delta)
            }
        }
    }
}

impl From<&SonicDepth> for DepthPayload {
    fn from(value: &SonicDepth) -> Self {
        let (time, final_id, bids, asks) = match value {
            SonicDepth::Spot(de) => (de.time, de.final_id, &de.bids, &de.asks),
            SonicDepth::Perp(de) => (de.time, de.final_id, &de.bids, &de.asks),
        };

        DepthPayload {
            last_update_id: final_id,
            time: time.into(),
            bids: bids
                .iter()
                .map(|x| DeOrder {
                    price: x.price,
                    qty: x.qty,
                })
                .collect(),
            asks: asks
                .iter()
                .map(|x| DeOrder {
                    price: x.price,
                    qty: x.qty,
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
struct SpotDepth {
    #[serde(rename = "E")]
    time: u64,
    #[serde(rename = "U")]
    first_id: u64,
    #[serde(rename = "u")]
    final_id: u64,
    #[serde(rename = "b")]
    bids: Vec<DeOrder>,
    #[serde(rename = "a")]
    asks: Vec<DeOrder>,
}

#[derive(Deserialize)]
struct PerpDepth {
    #[serde(rename = "E")]
    event_time: u64,
    #[serde(rename = "T")]
    time: u64,
    #[serde(rename = "U")]
    first_id: u64,
    #[serde(rename = "u")]
    final_id: u64,
    #[serde(rename = "pu")]
    prev_final_id: u64,
    #[serde(rename = "b")]
    bids: Vec<DeOrder>,
    #[serde(rename = "a")]
    asks: Vec<DeOrder>,
}

fn normalized_delta_event(
    depth: &SonicDepth,
    orderbook: &LocalDepthCache,
    ticker_info: TickerInfo,
    qty_norm: QtyNormalization,
    receive_time: crate::UnixMs,
    continuity: BookContinuity,
) -> BookDeltaEvent {
    let make_levels = |orders: &[DeOrder], is_bid: bool| {
        orders
            .iter()
            .map(|order| {
                let price =
                    Price::from_f64(order.price).round_to_min_tick(ticker_info.min_ticksize);
                let previous_qty = if is_bid {
                    orderbook.depth.bids.get(&price)
                } else {
                    orderbook.depth.asks.get(&price)
                }
                .copied()
                .unwrap_or(crate::unit::Qty::ZERO);
                BookLevelDelta {
                    price,
                    previous_qty,
                    current_qty: crate::unit::Qty::from_f64(
                        qty_norm.normalize(order.qty, order.price),
                    ),
                }
            })
            .collect::<Vec<_>>()
            .into_boxed_slice()
    };

    match depth {
        SonicDepth::Spot(value) => BookDeltaEvent {
            ticker_info,
            exchange_time: value.time.into(),
            transaction_time: None,
            receive_time,
            first_update_id: value.first_id,
            final_update_id: value.final_id,
            previous_final_update_id: None,
            bids: make_levels(&value.bids, true),
            asks: make_levels(&value.asks, false),
            continuity,
        },
        SonicDepth::Perp(value) => BookDeltaEvent {
            ticker_info,
            exchange_time: value.event_time.into(),
            transaction_time: Some(value.time.into()),
            receive_time,
            first_update_id: value.first_id,
            final_update_id: value.final_id,
            previous_final_update_id: Some(value.prev_final_id),
            bids: make_levels(&value.bids, true),
            asks: make_levels(&value.asks, false),
            continuity,
        },
    }
}

enum StreamData {
    Trade(Ticker, SonicTrade, TradeStreamKind),
    Depth(SonicDepth),
    Kline(Ticker, SonicKline),
}

enum StreamWrapper {
    Trade(TradeStreamKind),
    Depth,
    Kline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TradeStreamKind {
    Raw,
    Aggregate,
}

impl StreamWrapper {
    fn from_stream_type(stream_type: &str) -> Option<Self> {
        stream_type
            .split('@')
            .nth(1)
            .and_then(|after_at| match after_at {
                s if s.starts_with("de") => Some(StreamWrapper::Depth),
                "trade" => Some(StreamWrapper::Trade(TradeStreamKind::Raw)),
                "aggTrade" => Some(StreamWrapper::Trade(TradeStreamKind::Aggregate)),
                s if s.starts_with("kl") => Some(StreamWrapper::Kline),
                _ => None,
            })
    }
}

fn feed_de(slice: &[u8], market: MarketKind) -> Result<StreamData, AdapterError> {
    let exchange = exchange_from_market_type(market);

    let mut stream_type: Option<StreamWrapper> = None;
    let mut topic_ticker: Option<Ticker> = None;
    let iter: sonic_rs::ObjectJsonIter = unsafe { to_object_iter_unchecked(slice) };

    for elem in iter {
        let (k, v) = elem.map_err(|e| AdapterError::ParseError(e.to_string()))?;

        if k == "stream" {
            let Some(stream_name) = v.as_str() else {
                continue;
            };

            if let Some(s) = StreamWrapper::from_stream_type(stream_name) {
                stream_type = Some(s);
            }

            if let Some(symbol) = stream_name.split('@').next() {
                topic_ticker = Some(Ticker::new(&symbol.to_uppercase(), exchange));
            }
        } else if k == "data" {
            match stream_type {
                Some(StreamWrapper::Trade(kind)) => {
                    let trade: SonicTrade = sonic_rs::from_str(&v.as_raw_faststr())
                        .map_err(|e| AdapterError::ParseError(e.to_string()))?;

                    if let Some(t) = topic_ticker {
                        return Ok(StreamData::Trade(t, trade, kind));
                    }

                    return Err(AdapterError::ParseError(
                        "Missing ticker for trade data".to_string(),
                    ));
                }
                Some(StreamWrapper::Depth) => match market {
                    MarketKind::Spot => {
                        let depth: SpotDepth = sonic_rs::from_str(&v.as_raw_faststr())
                            .map_err(|e| AdapterError::ParseError(e.to_string()))?;

                        return Ok(StreamData::Depth(SonicDepth::Spot(depth)));
                    }
                    MarketKind::LinearPerps | MarketKind::InversePerps => {
                        let depth: PerpDepth = sonic_rs::from_str(&v.as_raw_faststr())
                            .map_err(|e| AdapterError::ParseError(e.to_string()))?;

                        return Ok(StreamData::Depth(SonicDepth::Perp(depth)));
                    }
                },
                Some(StreamWrapper::Kline) => {
                    let kline_wrap: SonicKlineWrap = sonic_rs::from_str(&v.as_raw_faststr())
                        .map_err(|e| AdapterError::ParseError(e.to_string()))?;

                    return Ok(StreamData::Kline(
                        Ticker::new(&kline_wrap.symbol, exchange),
                        kline_wrap.kline,
                    ));
                }
                _ => {
                    log::error!("Unknown stream type");
                }
            }
        } else {
            log::error!("Unknown data: {:?}", k);
        }
    }

    Err(AdapterError::ParseError(
        "Failed to parse ws data".to_string(),
    ))
}

struct TradeAdapter {
    market: MarketKind,
    buffer: TradeBuffer,
    orderflow_trades: FxHashMap<TickerInfo, Vec<NormalizedTradeEvent>>,
    orderflow_gaps: FxHashMap<TickerInfo, UnixMs>,
    orderflow_order: Vec<TickerInfo>,
    pending_orderflow_trades: usize,
    logged_first_raw_batch: bool,
    stream: String,
    proxy_cfg: Option<crate::proxy::Proxy>,
}

const MAX_PENDING_ORDERFLOW_TRADES: usize = 16_384;

impl TradeAdapter {
    fn record_orderflow_ticker(&mut self, ticker_info: TickerInfo) {
        if !self.orderflow_order.contains(&ticker_info) {
            self.orderflow_order.push(ticker_info);
        }
    }

    fn shed_orderflow_trades(&mut self, ticker_info: TickerInfo) {
        if let Some(shed) = self.orderflow_trades.remove(&ticker_info) {
            self.pending_orderflow_trades =
                self.pending_orderflow_trades.saturating_sub(shed.len());
        }
    }

    fn flush_trade_events(&mut self) -> Vec<Event> {
        // Compatibility consumers (bubbles, footprint, CVD) deliberately go first. If the
        // bounded application channel is under pressure, their established batch must not be
        // displaced by detector-only traffic.
        let mut events = self.buffer.flush();
        let legacy_batches = events.len();
        if self.market == MarketKind::LinearPerps && !self.orderflow_order.is_empty() {
            let order = std::mem::take(&mut self.orderflow_order);
            for ticker_info in &order {
                if let Some(at) = self.orderflow_gaps.remove(ticker_info) {
                    events.push(Event::OrderFlow(OrderFlowEvent::Quality {
                        ticker_info: *ticker_info,
                        at,
                        quality: OrderFlowDataQuality::Gap,
                    }));
                }
            }
            let mut flushed_trades = 0usize;
            for ticker_info in &order {
                if let Some(trades) = self.orderflow_trades.remove(ticker_info)
                    && !trades.is_empty()
                {
                    flushed_trades += trades.len();
                    events.push(Event::OrderFlowTrades(trades.into_boxed_slice()));
                }
            }
            debug_assert!(self.orderflow_gaps.is_empty());
            debug_assert!(self.orderflow_trades.is_empty());
            self.pending_orderflow_trades = 0;
            if flushed_trades > 0 && !self.logged_first_raw_batch {
                log::info!(
                    "BinanceRawTradeStreamActive | batch_len={} legacy_batches={} orderflow_tickers={}",
                    flushed_trades,
                    legacy_batches,
                    order.len()
                );
                self.logged_first_raw_batch = true;
            }
        }
        events
    }
}

impl WsAdapter for TradeAdapter {
    fn heartbeat_policy(&self) -> HeartbeatPolicy {
        binance_heartbeat_policy(self.market)
    }

    async fn connect(&mut self) -> Result<WsTransport, String> {
        let traffic_kind = if self.market == MarketKind::LinearPerps {
            WsTrafficKind::Public
        } else {
            WsTrafficKind::Market
        };
        connect_stream_socket(
            self.market,
            // Binance's USDⓈ-M raw `@trade` feed is served by the public stream endpoint.
            // The market endpoint accepts the WebSocket handshake but does not publish this
            // stream, which looks healthy while silently starving all trade consumers.
            traffic_kind,
            &self.stream,
            self.proxy_cfg.as_ref(),
        )
        .await
    }

    async fn on_connected(&mut self) -> Vec<Event> {
        self.flush_trade_events()
    }

    async fn on_text(&mut self, payload: &[u8]) -> Result<Vec<Event>, String> {
        let receive_time = crate::UnixMs::now();
        if let Ok(StreamData::Trade(ticker, de_trade, stream_kind)) = feed_de(payload, self.market)
        {
            if let Some((ticker_info, qty_norm)) = self.buffer.ticker_info(&ticker) {
                let ticker_info = *ticker_info;
                let Some(trade_id) = de_trade.stream_id(stream_kind) else {
                    return Err(format!("Missing {stream_kind:?} trade ID"));
                };
                let price =
                    Price::from_f64(de_trade.price).round_to_min_tick(ticker_info.min_ticksize);
                let quantity = qty_norm.normalize_qty(de_trade.qty, de_trade.price);

                if !de_trade.price.is_finite()
                    || de_trade.price <= 0.0
                    || !de_trade.qty.is_finite()
                    || de_trade.qty <= 0.0
                    || price.units <= 0
                    || quantity.is_zero()
                {
                    let is_non_execution_marker = de_trade.price == 0.0
                        && de_trade.qty == 0.0
                        && de_trade.execution_type.as_deref() == Some("NA")
                        && de_trade.stream_status == Some(1);
                    let reason = if !de_trade.price.is_finite() || !de_trade.qty.is_finite() {
                        "non_finite_raw_value"
                    } else if de_trade.price <= 0.0 || de_trade.qty <= 0.0 {
                        "non_positive_raw_value"
                    } else if price.units <= 0 {
                        "non_positive_normalized_price"
                    } else {
                        "zero_normalized_quantity"
                    };
                    let public_payload = String::from_utf8_lossy(payload);
                    if is_non_execution_marker {
                        log::debug!(
                            "BINANCE NonExecutionMarkerIgnored | stream={stream_kind:?} market={:?} ticker={} trade_id={trade_id} event_time_ms={} trade_time_ms={} execution_type=NA stream_status=1 action=discarded_before_trade_buffer",
                            self.market,
                            ticker,
                            de_trade.event_time,
                            de_trade.time,
                        );
                    } else {
                        log::warn!(
                            "BINANCE InvalidTradeDiscarded | stream={stream_kind:?} market={:?} ticker={} trade_id={trade_id} event_time_ms={} trade_time_ms={} side={} raw_price={} raw_qty={} normalized_price={} normalized_price_units={} normalized_qty={} min_tick={:?} execution_type={:?} stream_status={:?} reason={reason} action=discarded_before_trade_buffer payload={public_payload:?}",
                            self.market,
                            ticker,
                            de_trade.event_time,
                            de_trade.time,
                            if de_trade.is_sell { "sell" } else { "buy" },
                            de_trade.price,
                            de_trade.qty,
                            price.to_f64(),
                            price.units,
                            quantity.to_f64(),
                            ticker_info.min_ticksize,
                            de_trade.execution_type,
                            de_trade.stream_status,
                        );
                    }
                    return Ok(Vec::new());
                }

                let trade = Trade {
                    id: Some(trade_id),
                    time: de_trade.time.into(),
                    is_sell: de_trade.is_sell,
                    price,
                    qty: quantity,
                };

                if stream_kind == TradeStreamKind::Raw && self.market == MarketKind::LinearPerps {
                    if let Some(gap_at) = self.orderflow_gaps.get_mut(&ticker_info) {
                        // Post-gap trades update the gap marker instead of being
                        // buffered ahead of it; they are flushed as a new batch.
                        *gap_at = receive_time;
                    } else if self.pending_orderflow_trades >= MAX_PENDING_ORDERFLOW_TRADES {
                        // Never drop silently: shed only this market's pending
                        // trades so other markets keep their buffers intact.
                        self.shed_orderflow_trades(ticker_info);
                        self.record_orderflow_ticker(ticker_info);
                        self.orderflow_gaps.insert(ticker_info, receive_time);
                    } else {
                        self.record_orderflow_ticker(ticker_info);
                        self.pending_orderflow_trades =
                            self.pending_orderflow_trades.saturating_add(1);
                        self.orderflow_trades.entry(ticker_info).or_default().push(
                            NormalizedTradeEvent {
                                ticker_info,
                                event_time: de_trade.event_time.into(),
                                trade_time: de_trade.time.into(),
                                receive_time,
                                trade_id,
                                price,
                                quantity: trade.qty,
                                aggressor: if de_trade.is_sell {
                                    AggressorSide::Sell
                                } else {
                                    AggressorSide::Buy
                                },
                            },
                        );
                    }
                }
                // A single raw stream feeds the established live consumers too. Historical
                // aggTrades use a different ID namespace; chart ingestion reconciles overlap by
                // time bucket rather than pretending those IDs are comparable.
                if (self.market == MarketKind::LinearPerps && stream_kind == TradeStreamKind::Raw)
                    || (self.market != MarketKind::LinearPerps
                        && stream_kind == TradeStreamKind::Aggregate)
                {
                    self.buffer.push(ticker, trade);
                }
            } else {
                log::error!("Ticker info not found for ticker: {ticker}");
                return Err("Received trade for unknown ticker".to_string());
            }
        }

        Ok(Vec::new())
    }

    async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
        let mut events = self.flush_trade_events();
        if self.market == MarketKind::LinearPerps {
            let at = UnixMs::now();
            let mut ticker_infos: Vec<_> = self.buffer.ticker_infos().collect();
            ticker_infos.sort_unstable();
            events.extend(ticker_infos.into_iter().map(|ticker_info| {
                Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
            }));
        }
        events
    }

    async fn on_tick(&mut self) -> Vec<Event> {
        self.flush_trade_events()
    }
}

pub fn connect_trade_stream(
    tickers: Vec<TickerInfo>,
    market: MarketKind,
    proxy_cfg: Option<crate::proxy::Proxy>,
) -> impl Stream<Item = Event> {
    let stream_scope: Arc<[StreamKind]> = Arc::from(
        tickers
            .iter()
            .map(|ticker_info| StreamKind::Trades {
                ticker_info: *ticker_info,
            })
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );

    let stream = tickers
        .iter()
        .map(|ticker_info| {
            let symbol = ticker_info
                .ticker
                .to_full_symbol_and_type()
                .0
                .to_lowercase();
            if market == MarketKind::LinearPerps {
                format!("{symbol}@trade")
            } else {
                format!("{symbol}@aggTrade")
            }
        })
        .collect::<Vec<_>>()
        .join("/");

    let ticker_info_map = tickers
        .iter()
        .map(|ticker_info| {
            (
                ticker_info.ticker,
                (
                    *ticker_info,
                    QtyNormalization::with_raw_qty_unit(
                        volume_size_unit() == SizeUnit::Quote,
                        *ticker_info,
                        raw_qty_unit_from_market_type(market),
                    ),
                ),
            )
        })
        .collect();

    let adapter = TradeAdapter {
        market,
        buffer: TradeBuffer::new(ticker_info_map),
        orderflow_trades: FxHashMap::default(),
        orderflow_gaps: FxHashMap::default(),
        orderflow_order: Vec::new(),
        pending_orderflow_trades: 0,
        logged_first_raw_batch: false,
        stream: stream.clone(),
        proxy_cfg: proxy_cfg.clone(),
    };

    WsSession::new(stream_scope).run(adapter)
}

struct DepthAdapter {
    handle: BinanceHandle,
    market: MarketKind,
    ticker_info: TickerInfo,
    qty_norm: QtyNormalization,
    stream: StreamKind,
    ws_stream: String,
    proxy_cfg: Option<crate::proxy::Proxy>,
    sync_machine: DepthSyncMachine<BinanceDepthPolicy>,
}

impl DepthAdapter {
    fn poll_snapshot_events(&mut self, receive_time: crate::UnixMs) -> Result<Vec<Event>, String> {
        match self.sync_machine.poll_snapshot_if_ready(
            self.ticker_info,
            self.qty_norm,
            receive_time,
        )? {
            SnapshotPoll::Installed { .. } => {
                let boundary = BookDeltaEvent {
                    ticker_info: self.ticker_info,
                    exchange_time: self.sync_machine.current.time,
                    transaction_time: None,
                    receive_time,
                    first_update_id: self.sync_machine.current.last_update_id,
                    final_update_id: self.sync_machine.current.last_update_id,
                    previous_final_update_id: None,
                    bids: self
                        .sync_machine
                        .current
                        .depth
                        .bids
                        .iter()
                        .map(|(price, qty)| BookLevelDelta {
                            price: *price,
                            previous_qty: crate::unit::Qty::ZERO,
                            current_qty: *qty,
                        })
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                    asks: self
                        .sync_machine
                        .current
                        .depth
                        .asks
                        .iter()
                        .map(|(price, qty)| BookLevelDelta {
                            price: *price,
                            previous_qty: crate::unit::Qty::ZERO,
                            current_qty: *qty,
                        })
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                    continuity: BookContinuity::SnapshotBoundary,
                };
                Ok(vec![
                    Event::OrderFlow(OrderFlowEvent::BookDelta(boundary)),
                    Event::OrderFlow(OrderFlowEvent::Quality {
                        ticker_info: self.ticker_info,
                        at: receive_time,
                        quality: OrderFlowDataQuality::Healthy,
                    }),
                ])
            }
            SnapshotPoll::Pending | SnapshotPoll::Resync => Ok(Vec::new()),
        }
    }
}

impl WsAdapter for DepthAdapter {
    fn heartbeat_policy(&self) -> HeartbeatPolicy {
        binance_heartbeat_policy(self.market)
    }

    async fn connect(&mut self) -> Result<WsTransport, String> {
        let websocket = connect_stream_socket(
            self.market,
            WsTrafficKind::Public,
            &self.ws_stream,
            self.proxy_cfg.as_ref(),
        )
        .await?;

        self.sync_machine = DepthSyncMachine::new(BinanceDepthPolicy::new(
            self.handle.clone(),
            self.ticker_info.ticker,
        ));
        Ok(websocket)
    }

    async fn on_connected(&mut self) -> Vec<Event> {
        self.sync_machine.begin_resync();
        if self.market == MarketKind::LinearPerps {
            vec![Event::OrderFlow(OrderFlowEvent::Quality {
                ticker_info: self.ticker_info,
                at: crate::UnixMs::now(),
                quality: OrderFlowDataQuality::Synchronizing,
            })]
        } else {
            Vec::new()
        }
    }

    async fn on_text(&mut self, payload: &[u8]) -> Result<Vec<Event>, String> {
        let receive_time = crate::UnixMs::now();
        let mut events = self.poll_snapshot_events(receive_time)?;

        if let Ok(StreamData::Depth(depth_type)) = feed_de(payload, self.market) {
            if let Some((time, delta)) = self.sync_machine.handle_depth_update(
                depth_type,
                self.ticker_info,
                self.qty_norm,
                receive_time,
            )? {
                if self.market == MarketKind::LinearPerps {
                    events.push(Event::OrderFlow(OrderFlowEvent::BookDelta(delta)));
                }
                let depth = self.sync_machine.current.depth.clone();
                let time: UnixMs = time.into();
                if self.sync_machine.take_resynced() {
                    events.push(Event::DepthDiscontinuous {
                        stream: self.stream,
                        time,
                        depth,
                        reason: DepthDiscontinuityReason::Resynced,
                    });
                } else {
                    events.push(Event::DepthReceived(self.stream, time, depth));
                }
            }
            if self.market == MarketKind::LinearPerps && self.sync_machine.take_gap() {
                events.push(Event::OrderFlow(OrderFlowEvent::Quality {
                    ticker_info: self.ticker_info,
                    at: receive_time,
                    quality: OrderFlowDataQuality::Gap,
                }));
            }
        }

        Ok(events)
    }

    async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
        if self.market == MarketKind::LinearPerps {
            vec![Event::OrderFlow(OrderFlowEvent::Reconnect {
                ticker_info: self.ticker_info,
                at: crate::UnixMs::now(),
            })]
        } else {
            Vec::new()
        }
    }
}

enum ApplyDepthResult {
    Applied(u64, BookDeltaEvent),
    Skipped,
    NeedsResync(String),
}

struct BinanceDepthPolicy {
    handle: BinanceHandle,
    ticker: Ticker,
    prev_id: u64,
    #[cfg(test)]
    next_snapshot: Option<oneshot::Receiver<Result<DepthPayload, AdapterError>>>,
}

impl BinanceDepthPolicy {
    fn new(handle: BinanceHandle, ticker: Ticker) -> Self {
        Self {
            handle,
            ticker,
            prev_id: 0,
            #[cfg(test)]
            next_snapshot: None,
        }
    }
}

impl DepthSyncPolicy for BinanceDepthPolicy {
    type Diff = SonicDepth;
    type Applied = (u64, BookDeltaEvent);

    fn fetch_snapshot(&mut self) -> oneshot::Receiver<Result<DepthPayload, AdapterError>> {
        #[cfg(test)]
        if let Some(receiver) = self.next_snapshot.take() {
            return receiver;
        }
        let handle = self.handle.clone();
        let ticker = self.ticker;
        let (tx, rx) = oneshot::channel();

        tokio::spawn(async move {
            let result = handle.fetch_depth_snapshot(ticker).await;
            let _ = tx.send(result);
        });

        rx
    }

    fn on_resync(&mut self) {
        self.prev_id = 0;
    }

    fn on_snapshot(&mut self, _snapshot_last_update_id: u64) {
        self.prev_id = 0;
    }

    fn apply_diff(
        &mut self,
        diff: SonicDepth,
        cache: &mut LocalDepthCache,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        receive_time: crate::UnixMs,
    ) -> DepthDiffOutcome<(u64, BookDeltaEvent), SonicDepth> {
        match diff.apply_depth_diff(
            cache,
            ticker_info,
            qty_norm,
            &mut self.prev_id,
            receive_time,
        ) {
            ApplyDepthResult::Applied(time, delta) => DepthDiffOutcome::Applied((time, delta)),
            ApplyDepthResult::Skipped => DepthDiffOutcome::Skipped,
            ApplyDepthResult::NeedsResync(reason) => DepthDiffOutcome::NeedsResync { reason, diff },
        }
    }
}

pub fn connect_depth_stream(
    handle: BinanceHandle,
    ticker_info: TickerInfo,
    depth_aggr: StreamTicksize,
    push_freq: PushFrequency,
    proxy_cfg: Option<crate::proxy::Proxy>,
) -> impl Stream<Item = Event> {
    let stream = StreamKind::Depth {
        ticker_info,
        depth_aggr,
        push_freq,
    };
    let stream_scope: Arc<[StreamKind]> = Arc::from(vec![stream].into_boxed_slice());
    let ticker = ticker_info.ticker;
    let (symbol_str, market) = ticker.to_full_symbol_and_type();

    let qty_norm = QtyNormalization::with_raw_qty_unit(
        volume_size_unit() == SizeUnit::Quote,
        ticker_info,
        raw_qty_unit_from_market_type(market),
    );

    let ws_stream = format!("{}@depth@100ms", symbol_str.to_lowercase());

    let adapter = DepthAdapter {
        handle: handle.clone(),
        market,
        ticker_info,
        qty_norm,
        stream,
        ws_stream: ws_stream.clone(),
        proxy_cfg,
        sync_machine: DepthSyncMachine::new(BinanceDepthPolicy::new(handle, ticker)),
    };

    WsSession::new(stream_scope.clone()).run(adapter)
}

struct KlineAdapter {
    market: MarketKind,
    ticker_info_map: HashMap<Ticker, (TickerInfo, QtyNormalization)>,
    timeframe_by_interval: HashMap<String, crate::Timeframe>,
    stream_str: String,
    proxy_cfg: Option<crate::proxy::Proxy>,
}

impl WsAdapter for KlineAdapter {
    fn heartbeat_policy(&self) -> HeartbeatPolicy {
        binance_heartbeat_policy(self.market)
    }

    async fn connect(&mut self) -> Result<WsTransport, String> {
        connect_stream_socket(
            self.market,
            WsTrafficKind::Market,
            &self.stream_str,
            self.proxy_cfg.as_ref(),
        )
        .await
    }

    async fn on_connected(&mut self) -> Vec<Event> {
        Vec::new()
    }

    async fn on_text(&mut self, payload: &[u8]) -> Result<Vec<Event>, String> {
        if let Ok(StreamData::Kline(ticker, de_kline)) = feed_de(payload, self.market) {
            let Some(timeframe) = self.timeframe_by_interval.get(&de_kline.interval) else {
                return Ok(Vec::new());
            };

            if let Some((ticker_info, qty_norm)) = self.ticker_info_map.get(&ticker) {
                let ticker_info = *ticker_info;

                let buy_volume_raw = de_kline.taker_buy_base_asset_volume;
                let sell_volume_raw = de_kline.volume - buy_volume_raw;

                let buy_volume = qty_norm.normalize_qty(buy_volume_raw, de_kline.close);
                let sell_volume = qty_norm.normalize_qty(sell_volume_raw, de_kline.close);

                let kline = Kline::new(
                    de_kline.time,
                    de_kline.open,
                    de_kline.high,
                    de_kline.low,
                    de_kline.close,
                    Volume::BuySell(buy_volume, sell_volume),
                    ticker_info.min_ticksize,
                );

                return Ok(vec![Event::KlineReceived(
                    StreamKind::Kline {
                        ticker_info,
                        timeframe: *timeframe,
                    },
                    kline,
                )]);
            } else {
                log::error!("Ticker info not found for ticker: {ticker}");
                return Err("Received kline for unknown ticker".to_string());
            }
        }

        Ok(Vec::new())
    }

    async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
        Vec::new()
    }
}

pub fn connect_kline_stream(
    streams: Vec<(TickerInfo, crate::Timeframe)>,
    market: MarketKind,
    proxy_cfg: Option<crate::proxy::Proxy>,
) -> impl Stream<Item = Event> {
    let stream_scope: Arc<[StreamKind]> = Arc::from(
        streams
            .iter()
            .map(|(ticker_info, timeframe)| StreamKind::Kline {
                ticker_info: *ticker_info,
                timeframe: *timeframe,
            })
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );

    let stream_str = streams
        .iter()
        .map(|(ticker_info, timeframe)| {
            let ticker = ticker_info.ticker;
            format!(
                "{}@kline_{}",
                ticker.to_full_symbol_and_type().0.to_lowercase(),
                timeframe
            )
        })
        .collect::<Vec<String>>()
        .join("/");

    let ticker_info_map = streams
        .iter()
        .map(|(ticker_info, _)| {
            (
                ticker_info.ticker,
                (
                    *ticker_info,
                    QtyNormalization::with_raw_qty_unit(
                        volume_size_unit() == SizeUnit::Quote,
                        *ticker_info,
                        raw_qty_unit_from_market_type(market),
                    ),
                ),
            )
        })
        .collect();

    let timeframe_by_interval = streams
        .iter()
        .map(|(_, timeframe)| (timeframe.to_string(), *timeframe))
        .collect();

    let adapter = KlineAdapter {
        market,
        ticker_info_map,
        timeframe_by_interval,
        stream_str: stream_str.clone(),
        proxy_cfg: proxy_cfg.clone(),
    };

    WsSession::new(stream_scope).run(adapter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticker_info_for(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, crate::adapter::Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        )
    }

    fn ticker_info() -> TickerInfo {
        ticker_info_for("BTCUSDT")
    }

    fn trade_adapter_for(ticker_infos: &[TickerInfo]) -> TradeAdapter {
        let ticker_info_map = ticker_infos
            .iter()
            .map(|ticker_info| {
                (
                    ticker_info.ticker,
                    (
                        *ticker_info,
                        QtyNormalization::with_raw_qty_unit(
                            false,
                            *ticker_info,
                            raw_qty_unit_from_market_type(MarketKind::LinearPerps),
                        ),
                    ),
                )
            })
            .collect();
        TradeAdapter {
            market: MarketKind::LinearPerps,
            buffer: TradeBuffer::new(ticker_info_map),
            orderflow_trades: FxHashMap::default(),
            orderflow_gaps: FxHashMap::default(),
            orderflow_order: Vec::new(),
            pending_orderflow_trades: 0,
            logged_first_raw_batch: false,
            stream: ticker_infos
                .iter()
                .map(|ticker_info| {
                    format!(
                        "{}@trade",
                        ticker_info
                            .ticker
                            .to_full_symbol_and_type()
                            .0
                            .to_lowercase()
                    )
                })
                .collect::<Vec<_>>()
                .join("/"),
            proxy_cfg: None,
        }
    }

    fn trade_adapter(ticker_info: TickerInfo) -> TradeAdapter {
        trade_adapter_for(&[ticker_info])
    }

    fn raw_trade_payload(
        symbol: &str,
        trade_id: u64,
        time_ms: u64,
        price: &str,
        qty: &str,
    ) -> Vec<u8> {
        format!(
            r#"{{"stream":"{}@trade","data":{{"E":{},"t":{},"T":{},"p":"{}","q":"{}","m":false}}}}"#,
            symbol.to_lowercase(),
            time_ms,
            trade_id,
            time_ms,
            price,
            qty
        )
        .into_bytes()
    }

    #[test]
    fn parses_raw_trade_id_times_and_maker_semantics() {
        let payload = include_bytes!("../../../../tests/fixtures/binance_raw_trade.json");
        let StreamData::Trade(_, trade, kind) = feed_de(payload, MarketKind::LinearPerps).unwrap()
        else {
            panic!("expected trade");
        };
        assert_eq!(kind, TradeStreamKind::Raw);
        assert_eq!(trade.stream_id(kind), Some(987_654_321));
        assert_eq!(trade.event_time, 1_720_000_000_001);
        assert_eq!(trade.time, 1_720_000_000_000);
        assert!(trade.is_sell, "m=true means seller aggressor");
        assert_eq!(trade.price, 65_000.10);
        assert_eq!(trade.qty, 0.125);

        let buyer = br#"{"stream":"btcusdt@trade","data":{"E":1720000000002,"t":987654322,"T":1720000000001,"p":"65000.20","q":"0.010","m":false}}"#;
        let StreamData::Trade(_, buyer, kind) = feed_de(buyer, MarketKind::LinearPerps).unwrap()
        else {
            panic!("expected buyer trade");
        };
        assert_eq!(kind, TradeStreamKind::Raw);
        assert!(!buyer.is_sell, "m=false means buyer aggressor");
    }

    #[tokio::test]
    async fn raw_trade_feeds_legacy_and_detector_batches() {
        let ticker_info = ticker_info();
        let mut adapter = trade_adapter(ticker_info);
        let raw = include_bytes!("../../../../tests/fixtures/binance_raw_trade.json");
        let StreamData::Trade(raw_ticker, _, raw_kind) =
            feed_de(raw, MarketKind::LinearPerps).unwrap()
        else {
            panic!("expected raw trade");
        };
        assert_eq!(raw_ticker, ticker_info.ticker);
        assert_eq!(raw_kind, TradeStreamKind::Raw);
        assert!(adapter.on_text(raw).await.unwrap().is_empty());
        assert_eq!(adapter.pending_orderflow_trades, 1);
        assert_eq!(
            adapter
                .orderflow_trades
                .get(&ticker_info)
                .map(|trades| trades.len()),
            Some(1)
        );
        let batches = adapter.on_tick().await;
        let [
            Event::TradesReceived(_, _, trades),
            Event::OrderFlowTrades(raw_trades),
        ] = batches.as_slice()
        else {
            panic!("legacy trades must be delivered before the detector batch: {batches:?}");
        };
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].id, Some(987_654_321));
        assert_eq!(raw_trades.len(), 1);
        assert_eq!(raw_trades[0].trade_id, 987_654_321);
    }

    #[tokio::test]
    async fn non_execution_marker_is_rejected_before_all_consumers() {
        let mut adapter = trade_adapter(ticker_info());
        let marker = br#"{"stream":"btcusdt@trade","data":{"E":1720000000002,"t":987654322,"T":1720000000001,"p":"0","q":"0","X":"NA","m":false,"st":1}}"#;

        assert!(adapter.on_text(marker).await.unwrap().is_empty());
        assert_eq!(adapter.pending_orderflow_trades, 0);
        assert!(adapter.orderflow_trades.is_empty());
        assert!(adapter.orderflow_gaps.is_empty());
        assert!(adapter.orderflow_order.is_empty());
        assert!(adapter.on_tick().await.is_empty());
    }

    #[tokio::test]
    async fn multi_market_raw_trades_flush_homogeneous_per_ticker_batches_in_order() {
        let btc = ticker_info_for("BTCUSDT");
        let eth = ticker_info_for("ETHUSDT");
        let mut adapter = trade_adapter_for(&[btc, eth]);

        for payload in [
            raw_trade_payload("BTCUSDT", 1, 1000, "65000.10", "0.100"),
            raw_trade_payload("ETHUSDT", 10, 1001, "3200.50", "1.000"),
            raw_trade_payload("BTCUSDT", 2, 1002, "65000.20", "0.200"),
            raw_trade_payload("ETHUSDT", 11, 1003, "3200.60", "2.000"),
        ] {
            assert!(adapter.on_text(&payload).await.unwrap().is_empty());
        }
        assert_eq!(adapter.pending_orderflow_trades, 4);
        assert_eq!(adapter.orderflow_trades.len(), 2);
        assert_eq!(adapter.orderflow_order, vec![btc, eth]);

        let events = adapter.on_tick().await;
        assert_eq!(adapter.pending_orderflow_trades, 0);
        assert!(adapter.orderflow_trades.is_empty());
        assert!(adapter.orderflow_gaps.is_empty());
        assert!(adapter.orderflow_order.is_empty());

        let legacy_count = events
            .iter()
            .take_while(|event| matches!(event, Event::TradesReceived(..)))
            .count();
        assert_eq!(legacy_count, 2, "legacy batches must come first");
        let orderflow: Vec<_> = events[legacy_count..]
            .iter()
            .map(|event| match event {
                Event::OrderFlowTrades(trades) => trades,
                other => panic!("expected homogeneous orderflow trades, got {other:?}"),
            })
            .collect();
        assert_eq!(orderflow.len(), 2);
        let tickers: Vec<_> = orderflow
            .iter()
            .map(|trades| {
                let ticker = trades[0].ticker_info;
                assert!(
                    trades.iter().all(|trade| trade.ticker_info == ticker),
                    "OrderFlowTrades batch must be strictly homogeneous"
                );
                ticker
            })
            .collect();
        assert_eq!(tickers, vec![btc, eth]);
        let btc_ids: Vec<_> = orderflow[0].iter().map(|trade| trade.trade_id).collect();
        assert_eq!(btc_ids, vec![1, 2]);
        let eth_ids: Vec<_> = orderflow[1].iter().map(|trade| trade.trade_id).collect();
        assert_eq!(eth_ids, vec![10, 11]);
    }

    #[tokio::test]
    async fn multi_market_raw_trade_overflow_sheds_only_affected_market_and_emits_gap() {
        let btc = ticker_info_for("BTCUSDT");
        let eth = ticker_info_for("ETHUSDT");
        let mut adapter = trade_adapter_for(&[btc, eth]);
        let half = MAX_PENDING_ORDERFLOW_TRADES / 2;

        for id in 0..half as u64 {
            let payload = raw_trade_payload("BTCUSDT", id + 1, 1_000 + id, "65000.10", "0.100");
            assert!(adapter.on_text(&payload).await.unwrap().is_empty());
        }
        for id in 0..half as u64 {
            let payload = raw_trade_payload("ETHUSDT", id + 1, 2_000 + id, "3200.50", "1.000");
            assert!(adapter.on_text(&payload).await.unwrap().is_empty());
        }
        assert_eq!(
            adapter.pending_orderflow_trades,
            MAX_PENDING_ORDERFLOW_TRADES
        );
        assert!(adapter.orderflow_gaps.is_empty());

        let first_overflow = raw_trade_payload("ETHUSDT", 900_001, 3_000, "3200.60", "1.500");
        assert!(adapter.on_text(&first_overflow).await.unwrap().is_empty());
        assert_eq!(
            adapter.pending_orderflow_trades, half,
            "overflow must shed only the affected market's buffered trades"
        );
        assert!(adapter.orderflow_trades.contains_key(&btc));
        assert!(!adapter.orderflow_trades.contains_key(&eth));
        let first_gap_at = *adapter
            .orderflow_gaps
            .get(&eth)
            .expect("ETH gap must be recorded");
        assert!(!adapter.orderflow_gaps.contains_key(&btc));

        tokio::time::sleep(Duration::from_millis(2)).await;
        let second_overflow = raw_trade_payload("ETHUSDT", 900_002, 3_010, "3200.70", "1.600");
        assert!(adapter.on_text(&second_overflow).await.unwrap().is_empty());
        assert_eq!(adapter.pending_orderflow_trades, half);
        assert_eq!(
            adapter
                .orderflow_trades
                .get(&eth)
                .map(|trades| trades.len()),
            None,
            "post-gap trades must not be buffered before the gap flushes"
        );
        let second_gap_at = *adapter
            .orderflow_gaps
            .get(&eth)
            .expect("ETH gap must stay recorded");
        assert!(second_gap_at > first_gap_at);
        assert!(adapter.pending_orderflow_trades <= MAX_PENDING_ORDERFLOW_TRADES);

        let events = adapter.on_tick().await;
        let mut gaps = Vec::new();
        let mut batches = Vec::new();
        for event in events {
            match event {
                Event::OrderFlow(OrderFlowEvent::Quality {
                    ticker_info,
                    at,
                    quality: OrderFlowDataQuality::Gap,
                }) => gaps.push((ticker_info, at)),
                Event::OrderFlowTrades(trades) => batches.push(trades),
                _ => {}
            }
        }
        assert_eq!(gaps, vec![(eth, second_gap_at)]);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].len(), half);
        assert!(batches[0].iter().all(|trade| trade.ticker_info == btc));
        let btc_ids: Vec<_> = batches[0].iter().map(|trade| trade.trade_id).collect();
        assert_eq!(btc_ids.first().copied(), Some(1));
        assert_eq!(btc_ids.last().copied(), Some(half as u64));
        assert!(btc_ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(adapter.pending_orderflow_trades, 0);
    }

    #[tokio::test]
    async fn multi_market_on_disconnected_flushes_and_reconnects_every_subscribed_ticker() {
        let btc = ticker_info_for("BTCUSDT");
        let eth = ticker_info_for("ETHUSDT");
        let sol = ticker_info_for("SOLUSDT");
        let mut adapter = trade_adapter_for(&[btc, eth, sol]);

        for payload in [
            raw_trade_payload("BTCUSDT", 7, 1000, "65000.10", "0.100"),
            raw_trade_payload("ETHUSDT", 8, 1001, "3200.50", "1.000"),
            raw_trade_payload("BTCUSDT", 9, 1002, "65000.20", "0.200"),
        ] {
            assert!(adapter.on_text(&payload).await.unwrap().is_empty());
        }

        let events = adapter.on_disconnected("test").await;
        let reconnects: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at }) => {
                    Some((*ticker_info, *at))
                }
                _ => None,
            })
            .collect();
        assert_eq!(reconnects.len(), 3);
        let reconnect_tickers: Vec<_> = reconnects.iter().map(|(ti, _)| *ti).collect();
        assert_eq!(reconnect_tickers, vec![btc, eth, sol]);
        assert!(reconnects.iter().all(|(_, at)| *at == reconnects[0].1));

        let last_data_index = events
            .iter()
            .rposition(|event| !matches!(event, Event::OrderFlow(OrderFlowEvent::Reconnect { .. })))
            .expect("flushed data events");
        let first_reconnect_index = events
            .iter()
            .position(|event| matches!(event, Event::OrderFlow(OrderFlowEvent::Reconnect { .. })))
            .expect("reconnect events");
        assert!(last_data_index < first_reconnect_index);

        let batches: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::OrderFlowTrades(trades) => Some(trades),
                _ => None,
            })
            .collect();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0][0].ticker_info, btc);
        assert_eq!(batches[0].len(), 2);
        assert_eq!(batches[1][0].ticker_info, eth);
        assert_eq!(batches[1].len(), 1);
        assert_eq!(adapter.pending_orderflow_trades, 0);
    }

    #[test]
    fn parses_perp_depth_sequence_times_and_zero_quantity() {
        let payload = include_bytes!("../../../../tests/fixtures/binance_diff_depth.json");
        let StreamData::Depth(SonicDepth::Perp(depth)) =
            feed_de(payload, MarketKind::LinearPerps).unwrap()
        else {
            panic!("expected perpetual depth");
        };
        assert_eq!(
            (depth.first_id, depth.final_id, depth.prev_final_id),
            (102, 104, 101)
        );
        assert_eq!(
            (depth.event_time, depth.time),
            (1_720_000_000_100, 1_720_000_000_098)
        );
        assert!(depth.bids[1].qty == 0.0);
        assert_eq!(depth.asks[0].price, 65_000.1);
    }

    #[test]
    fn applies_snapshot_boundary_then_detects_pu_gap() {
        let ticker_info = ticker_info();
        let qty_norm = QtyNormalization::with_raw_qty_unit(
            false,
            ticker_info,
            raw_qty_unit_from_market_type(MarketKind::LinearPerps),
        );
        let mut book = LocalDepthCache::default();
        book.update_with_qty_norm(
            DepthUpdate::Snapshot(DepthPayload {
                last_update_id: 101,
                time: 1_720_000_000_000u64.into(),
                bids: vec![DeOrder {
                    price: 65_000.0,
                    qty: 1.0,
                }],
                asks: vec![DeOrder {
                    price: 65_000.1,
                    qty: 1.1,
                }],
            }),
            ticker_info.min_ticksize,
            Some(qty_norm),
        );
        let payload = include_bytes!("../../../../tests/fixtures/binance_diff_depth.json");
        let StreamData::Depth(first) = feed_de(payload, MarketKind::LinearPerps).unwrap() else {
            panic!("expected depth");
        };
        let mut previous = 0;
        let ApplyDepthResult::Applied(_, delta) = first.apply_depth_diff(
            &mut book,
            ticker_info,
            qty_norm,
            &mut previous,
            1_720_000_000_101u64.into(),
        ) else {
            panic!("expected first boundary update");
        };
        assert_eq!(previous, 104);
        assert_eq!(delta.bids[0].previous_qty, crate::unit::Qty::from_f64(1.0));
        assert_eq!(delta.bids[0].current_qty, crate::unit::Qty::from_f64(1.25));

        let gap_payload = include_bytes!("../../../../tests/fixtures/binance_depth_gap.json");
        let StreamData::Depth(gap) = feed_de(gap_payload, MarketKind::LinearPerps).unwrap() else {
            panic!("expected gap depth");
        };
        assert!(matches!(
            gap.apply_depth_diff(
                &mut book,
                ticker_info,
                qty_norm,
                &mut previous,
                1_720_000_000_201u64.into(),
            ),
            ApplyDepthResult::NeedsResync(_)
        ));
    }

    fn ready_snapshot(
        last_update_id: u64,
        time_ms: u64,
    ) -> oneshot::Receiver<Result<DepthPayload, AdapterError>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(DepthPayload {
            last_update_id,
            time: time_ms.into(),
            bids: vec![DeOrder {
                price: 65_000.0,
                qty: 1.0,
            }],
            asks: vec![DeOrder {
                price: 65_000.1,
                qty: 1.0,
            }],
        }));
        rx
    }

    #[tokio::test]
    async fn mid_session_gap_resync_emits_depth_discontinuous_reason_resynced() {
        let ticker_info = ticker_info();
        let qty_norm = QtyNormalization::with_raw_qty_unit(
            false,
            ticker_info,
            raw_qty_unit_from_market_type(MarketKind::LinearPerps),
        );
        let stream = StreamKind::Depth {
            ticker_info,
            depth_aggr: StreamTicksize::Client,
            push_freq: PushFrequency::ServerDefault,
        };
        let handle = BinanceHandle::new(reqwest::Client::new(), None).expect("binance handle");
        let mut adapter = DepthAdapter {
            handle: handle.clone(),
            market: MarketKind::LinearPerps,
            ticker_info,
            qty_norm,
            stream,
            ws_stream: "btcusdt@depth@100ms".to_string(),
            proxy_cfg: None,
            sync_machine: DepthSyncMachine::new(BinanceDepthPolicy::new(
                handle,
                ticker_info.ticker,
            )),
        };

        adapter.sync_machine.policy_mut().next_snapshot =
            Some(ready_snapshot(101, 1_720_000_000_000));
        let _ = adapter.on_connected().await;
        adapter
            .poll_snapshot_events(UnixMs::new(1_720_000_000_050))
            .expect("initial snapshot installed");

        let continuous = include_bytes!("../../../../tests/fixtures/binance_diff_depth.json");
        let events = adapter.on_text(continuous).await.expect("continuous diff");
        assert!(events.iter().any(|event| matches!(
            event,
            Event::DepthReceived(event_stream, time, _)
                if *event_stream == stream && *time == UnixMs::new(1_720_000_000_098)
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::DepthDiscontinuous { .. }))
        );

        adapter.sync_machine.policy_mut().next_snapshot =
            Some(ready_snapshot(200, 1_720_000_000_300));
        let gap_payload = include_bytes!("../../../../tests/fixtures/binance_depth_gap.json");
        let gap_events = adapter.on_text(gap_payload).await.expect("gap diff");
        assert!(!gap_events.iter().any(|event| matches!(
            event,
            Event::DepthReceived(..) | Event::DepthDiscontinuous { .. }
        )));
        assert!(gap_events.iter().any(|event| matches!(
            event,
            Event::OrderFlow(OrderFlowEvent::Quality {
                quality: OrderFlowDataQuality::Gap,
                ..
            })
        )));

        let resync_payload = br#"{"stream":"btcusdt@depth@100ms","data":{"e":"depthUpdate","E":1720000000500,"T":1720000000498,"s":"BTCUSDT","U":201,"u":201,"pu":200,"b":[["65000.0","1.500"]],"a":[]}}"#;
        let events = adapter
            .on_text(resync_payload)
            .await
            .expect("post-resync diff");
        let discontinuous = events
            .iter()
            .find_map(|event| match event {
                Event::DepthDiscontinuous {
                    stream: event_stream,
                    time,
                    reason,
                    ..
                } => Some((*event_stream, *time, *reason)),
                _ => None,
            })
            .expect("first post-resync depth snapshot must be discontinuous");
        assert_eq!(discontinuous.0, stream);
        assert_eq!(discontinuous.1, UnixMs::new(1_720_000_000_498));
        assert_eq!(discontinuous.2, DepthDiscontinuityReason::Resynced);
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::DepthReceived(..)))
        );

        let next_payload = br#"{"stream":"btcusdt@depth@100ms","data":{"e":"depthUpdate","E":1720000000600,"T":1720000000598,"s":"BTCUSDT","U":202,"u":202,"pu":201,"b":[["65000.0","1.600"]],"a":[]}}"#;
        let events = adapter.on_text(next_payload).await.expect("next diff");
        assert!(events.iter().any(|event| matches!(
            event,
            Event::DepthReceived(event_stream, time, _)
                if *event_stream == stream && *time == UnixMs::new(1_720_000_000_598)
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::DepthDiscontinuous { .. }))
        );
    }
}
