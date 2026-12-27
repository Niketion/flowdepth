use std::fmt;

use data::chart::kline::BubbleVolumeSummary;
use exchange::adapter::StreamKind;
use exchange::unit::PriceStep;
use exchange::{Kline, OpenInterest, TickerInfo, Timeframe, Trade, UnixMs};
use uuid::Uuid;

use super::format::{format_symbol, format_venue};

#[derive(Debug, Clone)]
pub enum FetchedData {
    Trades {
        batch: Vec<Trade>,
        until_time: UnixMs,
        req_id: Option<Uuid>,
    },
    BubbleSummary {
        data: Vec<BubbleVolumeSummary>,
        range: (UnixMs, UnixMs),
        trades_seen: usize,
        raw_discarded: usize,
        req_id: Option<Uuid>,
    },
    Klines {
        data: Vec<Kline>,
        req_id: Option<Uuid>,
    },
    OI {
        data: Vec<OpenInterest>,
        req_id: Option<Uuid>,
    },
}

#[derive(thiserror::Error, Debug, Clone)]
pub enum ReqError {
    #[error("Request is already failed: {0}")]
    Failed(String),
}

#[derive(PartialEq, Debug)]
pub(super) enum RequestStatus {
    Pending,
    Completed(u64),
    Failed {
        error: String,
        failed_at: u64,
        retry_at: u64,
    },
    Superseded {
        reason: &'static str,
        superseded_at: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchSuppressionReason {
    AlreadyPending,
    CoveredByInflight,
    RecentFailed,
    NoStream,
    InvalidRange,
    Throttled,
}

impl FetchSuppressionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AlreadyPending => "already_pending",
            Self::CoveredByInflight => "covered_by_inflight",
            Self::RecentFailed => "recent_failed",
            Self::NoStream => "no_stream",
            Self::InvalidRange => "invalid_range",
            Self::Throttled => "throttled",
        }
    }
}

impl fmt::Display for FetchSuppressionReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Full identity for the empty trade fetch cache.
/// Includes venue, symbol, market type, and time range so that
/// an empty result for one stream never suppresses a different stream.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct EmptyTradeFetchKey {
    venue: String,
    symbol: String,
    market_type: String,
    from_ms: u64,
    to_ms: u64,
}

impl EmptyTradeFetchKey {
    pub(super) fn from_ticker_info(ticker_info: &TickerInfo, from: UnixMs, to: UnixMs) -> Self {
        Self {
            venue: format_venue(ticker_info),
            symbol: format_symbol(ticker_info),
            market_type: format!("{:?}", ticker_info.exchange()),
            from_ms: from.as_u64(),
            to_ms: to.as_u64(),
        }
    }

    pub(super) fn stream_display(&self) -> String {
        format!("{}/{}/{}", self.venue, self.symbol, self.market_type)
    }
}

#[derive(PartialEq, Debug, Clone, Copy)]
pub enum FetchRange {
    Kline(UnixMs, UnixMs),
    OpenInterest {
        from: UnixMs,
        to: UnixMs,
        timeframe: Timeframe,
    },
    Trades(UnixMs, UnixMs),
    BubbleSummary {
        from: UnixMs,
        to: UnixMs,
        timeframe_ms: u64,
        price_step: PriceStep,
        max_candidates_per_candle: usize,
        cluster_window_ms: u32,
        cluster_price_ticks: u32,
    },
}

impl FetchRange {
    pub(super) fn is_valid(&self) -> bool {
        match *self {
            FetchRange::Kline(from, to) | FetchRange::Trades(from, to) => from < to,
            FetchRange::OpenInterest { from, to, .. } => from < to,
            FetchRange::BubbleSummary { from, to, .. } => from < to,
        }
    }
}

#[derive(PartialEq, Debug)]
pub(super) struct FetchRequest {
    pub(super) fetch_type: FetchRange,
    pub(super) status: RequestStatus,
    pub(super) created_at: u64,
    pub(super) updated_at: u64,
    pub(super) attempts: u32,
    pub(super) generation: u64,
}

impl FetchRequest {
    pub(super) fn new(fetch_type: FetchRange, now: u64, generation: u64) -> Self {
        FetchRequest {
            fetch_type,
            status: RequestStatus::Pending,
            created_at: now,
            updated_at: now,
            attempts: 0,
            generation,
        }
    }

    pub(super) fn same_with(&self, other: &FetchRequest) -> bool {
        match (&self.fetch_type, &other.fetch_type) {
            (FetchRange::Kline(s1, e1), FetchRange::Kline(s2, e2)) => e1 == e2 && s1 == s2,
            (
                FetchRange::OpenInterest {
                    from: s1,
                    to: e1,
                    timeframe: t1,
                },
                FetchRange::OpenInterest {
                    from: s2,
                    to: e2,
                    timeframe: t2,
                },
            ) => e1 == e2 && s1 == s2 && t1 == t2,
            (FetchRange::Trades(s1, e1), FetchRange::Trades(s2, e2)) => e1 == e2 && s1 == s2,
            (
                FetchRange::BubbleSummary {
                    from: s1,
                    to: e1,
                    timeframe_ms: t1,
                    price_step: p1,
                    max_candidates_per_candle: m1,
                    cluster_window_ms: cw1,
                    cluster_price_ticks: cp1,
                },
                FetchRange::BubbleSummary {
                    from: s2,
                    to: e2,
                    timeframe_ms: t2,
                    price_step: p2,
                    max_candidates_per_candle: m2,
                    cluster_window_ms: cw2,
                    cluster_price_ticks: cp2,
                },
            ) => {
                e1 == e2 && s1 == s2 && t1 == t2 && p1 == p2 && m1 == m2 && cw1 == cw2 && cp1 == cp2
            }
            _ => false,
        }
    }
}

pub struct FetchSpec {
    pub req_id: Uuid,
    pub fetch: FetchRange,
    pub stream: Option<StreamKind>,
}

impl From<(Uuid, FetchRange, Option<StreamKind>)> for FetchSpec {
    fn from(t: (Uuid, FetchRange, Option<StreamKind>)) -> Self {
        FetchSpec {
            req_id: t.0,
            fetch: t.1,
            stream: t.2,
        }
    }
}

impl std::fmt::Debug for FetchSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchSpec")
            .field("req_id", &self.req_id)
            .field("fetch", &self.fetch)
            .field("stream", &self.stream)
            .finish()
    }
}

impl Clone for FetchSpec {
    fn clone(&self) -> Self {
        FetchSpec {
            req_id: self.req_id,
            fetch: self.fetch,
            stream: self.stream,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InfoKind {
    FetchingKlines,
    FetchingTrades(usize),
    FetchingBubbleSummaries,
    FetchingOI,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FetchTaskStatus {
    Loading(InfoKind),
    Completed {
        req_id: Option<Uuid>,
        fetch: Option<FetchRange>,
        trade_outcome: Option<TradeFetchOutcome>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TradeFetchOutcome {
    /// The worker verified every timestamp before this tail. The tail itself
    /// still needs another pass.
    pub unfilled_tail: Option<(UnixMs, UnixMs)>,
    /// A short-lived negative-cache hint. A retryable timeout tail must never
    /// be treated as an empty market-data interval.
    pub empty_tail: Option<(UnixMs, UnixMs)>,
}

impl TradeFetchOutcome {
    pub(super) fn retryable(from: UnixMs, to: UnixMs) -> Self {
        Self {
            unfilled_tail: Some((from, to)),
            empty_tail: None,
        }
    }

    pub(super) fn empty(from: UnixMs, to: UnixMs) -> Self {
        Self {
            unfilled_tail: Some((from, to)),
            empty_tail: Some((from, to)),
        }
    }
}

#[derive(Debug, Clone)]
pub enum FetchUpdate {
    Status {
        pane_id: Uuid,
        status: FetchTaskStatus,
    },
    Data {
        layout_id: Uuid,
        pane_id: Uuid,
        stream: StreamKind,
        data: FetchedData,
    },
    Error {
        pane_id: Uuid,
        error: String,
        req_id: Option<Uuid>,
        fetch: Option<FetchRange>,
    },
}
