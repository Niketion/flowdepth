mod client;
mod depth_sync;
mod http;
mod hub;
mod limiter;
pub mod proxy;
mod timeframe_parse;
mod ws;

use super::Timeframe;
pub use super::error::{AdapterError, FetchError};
use crate::{
    Kline, OpenInterest, Price, PushFrequency, TickMultiplier, Ticker, TickerInfo, Trade, UnixMs,
    depth::Depth, unit::Qty,
};

use enum_map::{Enum, EnumMap};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::{str::FromStr, sync::Arc};

pub use client::{AdapterHandles, MAX_KLINE_STREAMS_PER_STREAM, MAX_TRADE_TICKERS_PER_STREAM};
pub use http::TickerMetadata;
pub use proxy::Proxy;

pub fn allowed_multipliers_for_min_tick(min_ticksize: crate::unit::MinTicksize) -> &'static [u16] {
    hub::hyperliquid::allowed_multipliers_for_min_tick(min_ticksize)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum MarketKind {
    Spot,
    LinearPerps,
    InversePerps,
}

impl MarketKind {
    pub const ALL: [MarketKind; 3] = [
        MarketKind::Spot,
        MarketKind::LinearPerps,
        MarketKind::InversePerps,
    ];

    pub fn qty_in_quote_value(&self, qty: Qty, price: Price, size_in_quote_ccy: bool) -> f64 {
        let qty = qty.to_f64();

        match self {
            MarketKind::InversePerps => qty,
            _ => {
                if size_in_quote_ccy {
                    qty
                } else {
                    price.to_f64() * qty
                }
            }
        }
    }
}

impl std::fmt::Display for MarketKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                MarketKind::Spot => "Spot",
                MarketKind::LinearPerps => "Linear",
                MarketKind::InversePerps => "Inverse",
            }
        )
    }
}

impl FromStr for MarketKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("spot") {
            Ok(Self::Spot)
        } else if s.eq_ignore_ascii_case("linear") {
            Ok(Self::LinearPerps)
        } else if s.eq_ignore_ascii_case("inverse") {
            Ok(Self::InversePerps)
        } else {
            Err(format!("Invalid market kind: {}", s))
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum StreamKind {
    Kline {
        ticker_info: TickerInfo,
        timeframe: Timeframe,
    },
    Depth {
        ticker_info: TickerInfo,
        #[serde(default = "default_depth_aggr")]
        depth_aggr: StreamTicksize,
        push_freq: PushFrequency,
    },
    Trades {
        ticker_info: TickerInfo,
    },
}

impl StreamKind {
    pub fn ticker_info(&self) -> TickerInfo {
        match self {
            StreamKind::Kline { ticker_info, .. }
            | StreamKind::Depth { ticker_info, .. }
            | StreamKind::Trades { ticker_info, .. } => *ticker_info,
        }
    }

    pub fn as_depth_stream(&self) -> Option<(TickerInfo, StreamTicksize, PushFrequency)> {
        match self {
            StreamKind::Depth {
                ticker_info,
                depth_aggr,
                push_freq,
            } => Some((*ticker_info, *depth_aggr, *push_freq)),
            _ => None,
        }
    }

    pub fn as_trade_stream(&self) -> Option<TickerInfo> {
        match self {
            StreamKind::Trades { ticker_info } => Some(*ticker_info),
            _ => None,
        }
    }

    pub fn as_kline_stream(&self) -> Option<(TickerInfo, Timeframe)> {
        match self {
            StreamKind::Kline {
                ticker_info,
                timeframe,
            } => Some((*ticker_info, *timeframe)),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct UniqueStreams {
    streams: EnumMap<Exchange, Option<FxHashMap<TickerInfo, FxHashSet<StreamKind>>>>,
    specs: EnumMap<Exchange, Option<StreamSpecs>>,
}

impl UniqueStreams {
    pub fn from<'a>(streams: impl Iterator<Item = &'a StreamKind>) -> Self {
        let mut unique_streams = UniqueStreams::default();
        for stream in streams {
            unique_streams.add(*stream);
        }
        unique_streams
    }

    pub fn add(&mut self, stream: StreamKind) {
        let (exchange, ticker_info) = match stream {
            StreamKind::Kline { ticker_info, .. }
            | StreamKind::Depth { ticker_info, .. }
            | StreamKind::Trades { ticker_info, .. } => (ticker_info.exchange(), ticker_info),
        };

        self.streams[exchange]
            .get_or_insert_with(FxHashMap::default)
            .entry(ticker_info)
            .or_default()
            .insert(stream);

        self.update_specs_for_exchange(exchange);
    }

    pub fn extend<'a>(&mut self, streams: impl IntoIterator<Item = &'a StreamKind>) {
        for stream in streams {
            self.add(*stream);
        }
    }

    fn update_specs_for_exchange(&mut self, exchange: Exchange) {
        let depth_streams = self.depth_streams(Some(exchange));
        let trade_streams = self.streams(Some(exchange), |_, stream| stream.as_trade_stream());
        let kline_streams = self.kline_streams(Some(exchange));

        self.specs[exchange] = Some(StreamSpecs {
            depth: depth_streams,
            trade: trade_streams,
            kline: kline_streams,
        });
    }

    /// Collects stream specs in a stable total order.
    ///
    /// `Subscription::run_with` hashes the chunked `StreamConfig` to identify a
    /// stream, so the order must depend only on the set of streams.
    fn streams<T, F>(&self, exchange_filter: Option<Exchange>, stream_extractor: F) -> Vec<T>
    where
        F: Fn(Exchange, &StreamKind) -> Option<T>,
        T: Ord,
    {
        let f = &stream_extractor;

        let per_exchange = |exchange| {
            self.streams[exchange]
                .as_ref()
                .into_iter()
                .flat_map(|ticker_map| ticker_map.values().flatten())
                .filter_map(move |stream| f(exchange, stream))
        };

        let mut specs: Vec<T> = match exchange_filter {
            Some(exchange) => per_exchange(exchange).collect(),
            None => Exchange::ALL.into_iter().flat_map(per_exchange).collect(),
        };

        // Specs are unique, so the unstable sort is deterministic.
        specs.sort_unstable();
        specs
    }

    pub fn depth_streams(
        &self,
        exchange_filter: Option<Exchange>,
    ) -> Vec<(TickerInfo, StreamTicksize, PushFrequency)> {
        self.streams(exchange_filter, |_, stream| stream.as_depth_stream())
    }

    pub fn kline_streams(&self, exchange_filter: Option<Exchange>) -> Vec<(TickerInfo, Timeframe)> {
        self.streams(exchange_filter, |_, stream| stream.as_kline_stream())
    }

    pub fn trade_streams(
        &self,
        exchange_filter: Option<Exchange>,
        metadata: impl Fn(&Ticker) -> Option<TickerInfo>,
    ) -> Vec<TickerInfo> {
        let mut streams = self
            .combined_used()
            .filter(|(exchange, _)| exchange_filter.is_none_or(|filter| *exchange == filter))
            .flat_map(|(_, specs)| specs.trade_tickers(&metadata))
            .collect::<Vec<_>>();
        streams.sort_unstable();
        streams
    }

    pub fn combined_used(&self) -> impl Iterator<Item = (Exchange, &StreamSpecs)> {
        self.specs
            .iter()
            .filter_map(|(exchange, specs)| specs.as_ref().map(|stream| (exchange, stream)))
    }

    pub fn combined(&self) -> &EnumMap<Exchange, Option<StreamSpecs>> {
        &self.specs
    }
}

#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, PartialOrd, Ord,
)]
pub enum StreamTicksize {
    ServerSide(TickMultiplier),
    #[default]
    Client,
}

fn default_depth_aggr() -> StreamTicksize {
    StreamTicksize::Client
}

#[cfg(test)]
mod stream_order_tests {
    use super::*;

    #[test]
    fn ticker_metadata_does_not_duplicate_trade_subscriptions() {
        let ticker = crate::Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let original = TickerInfo::new(ticker, 0.01, 0.001, None);
        let updated = TickerInfo::new(ticker, 0.1, 0.001, None);
        let streams = [original, updated].map(|ticker_info| StreamKind::Trades { ticker_info });
        for unique in [
            UniqueStreams::from(streams.iter()),
            UniqueStreams::from(streams.iter().rev()),
        ] {
            assert_eq!(unique.trade_streams(None, |_| None), [original]);
        }
    }

    #[test]
    fn trade_subscription_uses_current_contract_size_in_either_insertion_order() {
        let ticker = Ticker::new("BTCUSD_PERP", Exchange::BinanceInverse);
        let stale = TickerInfo::new(ticker, 0.1, 1.0, Some(10.0));
        let current = TickerInfo::new(ticker, 0.1, 1.0, Some(100.0));
        let streams = [stale, current].map(|ticker_info| StreamKind::Trades { ticker_info });
        for unique in [
            UniqueStreams::from(streams.iter()),
            UniqueStreams::from(streams.iter().rev()),
        ] {
            assert!(unique.trade_streams(None, |_| None).is_empty());
            assert_eq!(
                unique.trade_streams(None, |requested| (*requested == ticker).then_some(current)),
                [current]
            );
        }
        let stale_only = UniqueStreams::from(streams[..1].iter());
        assert_eq!(stale_only.trade_streams(None, |_| Some(current)), [current]);
    }

    #[test]
    fn subscription_specs_are_stable_across_pane_order_and_duplicates() {
        let streams: Vec<_> = [Exchange::BinanceLinear, Exchange::BybitLinear]
            .into_iter()
            .flat_map(|exchange| {
                (0..32).flat_map(move |index| {
                    let ticker_info = TickerInfo::new(
                        crate::Ticker::new(&format!("TEST{index}USDT"), exchange),
                        0.1,
                        0.001,
                        None,
                    );
                    [
                        StreamKind::Depth {
                            ticker_info,
                            depth_aggr: StreamTicksize::Client,
                            push_freq: PushFrequency::ServerDefault,
                        },
                        StreamKind::Trades { ticker_info },
                        StreamKind::Kline {
                            ticker_info,
                            timeframe: Timeframe::M1,
                        },
                    ]
                })
            })
            .collect();
        let original = UniqueStreams::from(streams.iter());
        let reordered = UniqueStreams::from(streams.iter().rev().chain(streams.iter()));
        for filter in [
            None,
            Some(Exchange::BinanceLinear),
            Some(Exchange::BybitLinear),
        ] {
            assert_eq!(
                original.depth_streams(filter),
                reordered.depth_streams(filter)
            );
            assert_eq!(
                original.trade_streams(filter, |_| None),
                reordered.trade_streams(filter, |_| None)
            );
            assert_eq!(
                original.kline_streams(filter),
                reordered.kline_streams(filter)
            );
            assert!(original.depth_streams(filter).is_sorted());
            assert!(original.trade_streams(filter, |_| None).is_sorted());
            assert!(original.kline_streams(filter).is_sorted());
        }
        for (exchange, specs) in original.combined_used() {
            let other = reordered.combined()[exchange].as_ref().unwrap();
            assert_eq!(specs.depth, other.depth);
            assert_eq!(specs.trade, other.trade);
            assert_eq!(specs.kline, other.kline);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StreamSpecs {
    pub depth: Vec<(TickerInfo, StreamTicksize, PushFrequency)>,
    trade: Vec<TickerInfo>,
    pub kline: Vec<(TickerInfo, Timeframe)>,
}

impl StreamSpecs {
    pub fn trade_tickers(
        &self,
        metadata: impl Fn(&Ticker) -> Option<TickerInfo>,
    ) -> impl Iterator<Item = TickerInfo> {
        self.trade
            .chunk_by(|left, right| left.ticker == right.ticker)
            .filter_map(move |snapshots| {
                let first = snapshots.first()?;
                metadata(&first.ticker).or_else(|| {
                    // Without current metadata, conflicting contract sizes cannot
                    // safely be used to normalize quantities for this market.
                    snapshots
                        .iter()
                        .all(|info| info.contract_size == first.contract_size)
                        .then_some(*first)
                })
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum Venue {
    Bybit,
    Binance,
    Hyperliquid,
    Okex,
    Mexc,
}

impl Venue {
    pub const ALL: [Venue; 5] = [
        Venue::Bybit,
        Venue::Binance,
        Venue::Hyperliquid,
        Venue::Okex,
        Venue::Mexc,
    ];
}

impl std::fmt::Display for Venue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Venue::Bybit => "Bybit",
                Venue::Binance => "Binance",
                Venue::Hyperliquid => "Hyperliquid",
                Venue::Okex => "OKX",
                Venue::Mexc => "MEXC",
            }
        )
    }
}

impl FromStr for Venue {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("bybit") {
            Ok(Self::Bybit)
        } else if s.eq_ignore_ascii_case("binance") {
            Ok(Self::Binance)
        } else if s.eq_ignore_ascii_case("hyperliquid") {
            Ok(Self::Hyperliquid)
        } else if s.eq_ignore_ascii_case("okx") || s.eq_ignore_ascii_case("okex") {
            Ok(Self::Okex)
        } else if s.eq_ignore_ascii_case("mexc") {
            Ok(Self::Mexc)
        } else {
            Err(format!("Invalid venue: {}", s))
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, Enum, Ord, PartialOrd,
)]
pub enum Exchange {
    BinanceLinear,
    BinanceInverse,
    BinanceSpot,
    BybitLinear,
    BybitInverse,
    BybitSpot,
    HyperliquidLinear,
    HyperliquidSpot,
    OkexLinear,
    OkexInverse,
    OkexSpot,
    MexcLinear,
    MexcInverse,
    MexcSpot,
}

impl std::fmt::Display for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.venue(), self.market_type())
    }
}

impl FromStr for Exchange {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut parts = s.split_whitespace();
        let Some(venue_part) = parts.next() else {
            return Err(format!("Invalid exchange: {}", s));
        };
        let Some(market_part) = parts.next() else {
            return Err(format!("Invalid exchange: {}", s));
        };

        if parts.next().is_some() {
            return Err(format!("Invalid exchange: {}", s));
        }

        let venue = Venue::from_str(venue_part).map_err(|_| format!("Invalid exchange: {}", s))?;
        let market =
            MarketKind::from_str(market_part).map_err(|_| format!("Invalid exchange: {}", s))?;

        Self::from_venue_and_market(venue, market).ok_or_else(|| format!("Invalid exchange: {}", s))
    }
}

impl Exchange {
    pub const ALL: [Exchange; 14] = [
        Exchange::BinanceLinear,
        Exchange::BinanceInverse,
        Exchange::BinanceSpot,
        Exchange::BybitLinear,
        Exchange::BybitInverse,
        Exchange::BybitSpot,
        Exchange::HyperliquidLinear,
        Exchange::HyperliquidSpot,
        Exchange::OkexLinear,
        Exchange::OkexInverse,
        Exchange::OkexSpot,
        Exchange::MexcLinear,
        Exchange::MexcInverse,
        Exchange::MexcSpot,
    ];

    pub fn from_venue_and_market(venue: Venue, market: MarketKind) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|exchange| exchange.venue() == venue && exchange.market_type() == market)
    }

    pub fn market_type(&self) -> MarketKind {
        match self {
            Exchange::BinanceLinear
            | Exchange::BybitLinear
            | Exchange::HyperliquidLinear
            | Exchange::OkexLinear
            | Exchange::MexcLinear => MarketKind::LinearPerps,
            Exchange::BinanceInverse
            | Exchange::BybitInverse
            | Exchange::OkexInverse
            | Exchange::MexcInverse => MarketKind::InversePerps,
            Exchange::BinanceSpot
            | Exchange::BybitSpot
            | Exchange::HyperliquidSpot
            | Exchange::OkexSpot
            | Exchange::MexcSpot => MarketKind::Spot,
        }
    }

    pub fn venue(&self) -> Venue {
        match self {
            Exchange::BybitLinear | Exchange::BybitInverse | Exchange::BybitSpot => Venue::Bybit,
            Exchange::BinanceLinear | Exchange::BinanceInverse | Exchange::BinanceSpot => {
                Venue::Binance
            }
            Exchange::HyperliquidLinear | Exchange::HyperliquidSpot => Venue::Hyperliquid,
            Exchange::OkexLinear | Exchange::OkexInverse | Exchange::OkexSpot => Venue::Okex,
            Exchange::MexcLinear | Exchange::MexcInverse | Exchange::MexcSpot => Venue::Mexc,
        }
    }

    pub fn is_depth_client_aggr(&self) -> bool {
        !matches!(
            self,
            Exchange::HyperliquidLinear | Exchange::HyperliquidSpot
        )
    }

    pub fn is_custom_push_freq(&self) -> bool {
        matches!(
            self,
            Exchange::BybitLinear | Exchange::BybitInverse | Exchange::BybitSpot
        )
    }

    pub fn supports_heatmap_timeframe(&self, tf: Timeframe) -> bool {
        match self {
            Exchange::BybitSpot
            | Exchange::MexcSpot
            | Exchange::MexcInverse
            | Exchange::MexcLinear => {
                tf != Timeframe::MS100 && tf != Timeframe::MS300 && tf != Timeframe::MS500
            }
            Exchange::BybitLinear | Exchange::BybitInverse => tf != Timeframe::MS200,
            Exchange::HyperliquidLinear | Exchange::HyperliquidSpot => {
                tf != Timeframe::MS100 && tf != Timeframe::MS200 && tf != Timeframe::MS300
            }
            _ => true,
        }
    }

    pub fn supports_kline_timeframe(&self, tf: Timeframe) -> bool {
        match self.venue() {
            Venue::Binance | Venue::Bybit | Venue::Hyperliquid | Venue::Okex => {
                Timeframe::KLINE.contains(&tf)
            }
            Venue::Mexc => {
                Timeframe::KLINE.contains(&tf)
                    && !matches!(tf, Timeframe::M3 | Timeframe::H2 | Timeframe::H12)
            }
        }
    }

    pub fn is_perps(&self) -> bool {
        matches!(
            self,
            Exchange::BinanceLinear
                | Exchange::BinanceInverse
                | Exchange::BybitLinear
                | Exchange::BybitInverse
                | Exchange::HyperliquidLinear
                | Exchange::OkexLinear
                | Exchange::OkexInverse
                | Exchange::MexcLinear
                | Exchange::MexcInverse
        )
    }

    pub fn stream_ticksize(
        &self,
        multiplier: Option<TickMultiplier>,
        server_fallback: TickMultiplier,
    ) -> StreamTicksize {
        if self.is_depth_client_aggr() {
            StreamTicksize::Client
        } else {
            StreamTicksize::ServerSide(multiplier.unwrap_or(server_fallback))
        }
    }

    pub fn allowed_tick_multipliers(
        &self,
        min_ticksize: Option<super::unit::MinTicksize>,
    ) -> Vec<TickMultiplier> {
        if self.is_depth_client_aggr() {
            return TickMultiplier::ALL.to_vec();
        }

        let Some(min_tick) = min_ticksize else {
            return vec![];
        };

        let allowed = match self.venue() {
            Venue::Hyperliquid => hub::hyperliquid::allowed_multipliers_for_min_tick(min_tick),
            _ => return TickMultiplier::ALL.to_vec(),
        };

        TickMultiplier::ALL
            .iter()
            .copied()
            .filter(|tm| allowed.contains(&tm.0))
            .collect()
    }

    pub fn is_symbol_supported(&self, symbol: &str, log: bool) -> bool {
        let valid_symbol = symbol
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');

        if valid_symbol {
            return true;
        } else if log {
            log::warn!("Unsupported ticker: '{}': {:?}", self, symbol,);
        }
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthDiscontinuityReason {
    Coalesced,
    Resynced,
}

#[derive(Debug, Clone)]
pub enum Event {
    Connected(Arc<[StreamKind]>),
    Disconnected(Arc<[StreamKind]>, String),
    DepthReceived(StreamKind, UnixMs, Arc<Depth>),
    DepthDiscontinuous {
        stream: StreamKind,
        time: UnixMs,
        depth: Arc<Depth>,
        reason: DepthDiscontinuityReason,
    },
    TradesReceived(StreamKind, UnixMs, Box<[Trade]>),
    KlineReceived(StreamKind, Kline),
    /// Normalized non-trade events used by order-flow consumers. These do not replace the
    /// legacy depth/trade events.
    OrderFlow(crate::orderflow::OrderFlowEvent),
    /// Raw trades retain their individual exchange/receive timestamps, but are transported in
    /// short batches so high-volume symbols cannot flood the application event channel.
    OrderFlowTrades(Box<[crate::orderflow::NormalizedTradeEvent]>),
}

#[derive(Debug, Clone, Hash)]
pub struct StreamConfig<I> {
    pub id: I,
    pub exchange: Exchange,
    pub tick_mltp: Option<TickMultiplier>,
    pub push_freq: PushFrequency,
}

impl<I> StreamConfig<I> {
    pub fn new(
        id: I,
        exchange: Exchange,
        tick_mltp: Option<TickMultiplier>,
        push_freq: PushFrequency,
    ) -> Self {
        Self {
            id,
            exchange,
            tick_mltp,
            push_freq,
        }
    }
}

#[derive(Debug)]
pub struct OpenInterestHistory {
    pub samples: Vec<OpenInterest>,
    /// False when malformed samples were skipped.
    pub complete: bool,
}

impl OpenInterestHistory {
    pub(crate) fn complete(samples: Vec<OpenInterest>) -> Self {
        Self {
            samples,
            complete: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct KlinePage {
    pub data: Vec<Kline>,
    pub next_from: UnixMs,
}

impl KlinePage {
    pub(crate) fn new(mut data: Vec<Kline>, from: UnixMs, next_from: UnixMs) -> Self {
        data.retain(|kline| kline.time >= from && kline.time < next_from);
        data.sort_unstable_by_key(|kline| kline.time);
        data.dedup_by_key(|kline| kline.time);
        Self { data, next_from }
    }
}

fn kline_page_end(
    from: UnixMs,
    to: UnixMs,
    timeframe: Timeframe,
    max_bars: u64,
) -> Result<UnixMs, AdapterError> {
    if from >= to || max_bars == 0 {
        return Err(AdapterError::InvalidRequest(
            "Invalid kline page range".to_string(),
        ));
    }

    Ok(from
        .saturating_add(timeframe.to_milliseconds().max(1).saturating_mul(max_bars))
        .min(to))
}

/// Number of open-interest intervals to request for a range, bounded by the venue's page limit.
fn oi_request_limit(start: u64, end: u64, interval_ms: u64, maximum: u64) -> u64 {
    end.saturating_sub(start)
        .div_ceil(interval_ms)
        .clamp(1, maximum)
}

#[cfg(test)]
mod kline_page_tests {
    use super::*;
    fn bar(time: u64) -> Kline {
        Kline::new(
            time,
            100.0,
            101.0,
            99.0,
            100.0,
            crate::Volume::TotalOnly(Qty::from_f64(1.0)),
            crate::unit::MinTicksize::from(0.01),
        )
    }
    #[test]
    fn pages_are_half_open_sorted_and_deduplicated() {
        let page = KlinePage::new(
            vec![bar(200), bar(300), bar(100), bar(200), bar(99)],
            UnixMs(100),
            UnixMs(300),
        );
        assert_eq!(
            page.data.iter().map(|bar| bar.time).collect::<Vec<_>>(),
            vec![UnixMs(100), UnixMs(200)]
        );
        assert_eq!(page.next_from, UnixMs(300));
    }
    #[test]
    fn page_boundaries_obey_limits_and_reject_invalid_ranges() {
        assert_eq!(
            kline_page_end(UnixMs(0), UnixMs(120_001), Timeframe::M1, 2).unwrap(),
            UnixMs(120_000)
        );
        assert_eq!(
            kline_page_end(UnixMs(120_000), UnixMs(120_001), Timeframe::M1, 2).unwrap(),
            UnixMs(120_001)
        );
        assert!(kline_page_end(UnixMs(10), UnixMs(10), Timeframe::M1, 2).is_err());
        assert!(kline_page_end(UnixMs(0), UnixMs(100), Timeframe::M1, 0).is_err());
    }
}
