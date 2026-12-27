//! Cache slice/kind definitions, redb table schemas, and coverage interval math.

use super::codec::{HOURLY_BUCKET_MS, TRADE_BUCKET_MS};
use exchange::UnixMs;
use redb::TableDefinition;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const META_TABLE: TableDefinition<&str, u64> = TableDefinition::new("cache_meta_v1");
pub(crate) const COVERAGE_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("cache_coverage_v1");
pub(crate) const KLINE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("klines_v1");
pub(crate) const TRADE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("trades_v1");
pub(crate) const OI_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("open_interest_v1");
// V1 stored candle/price bins. V2 stores temporal/spatial smart clusters and must never decode V1.
pub(crate) const BUBBLE_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("bubble_summaries_v2");
pub(crate) const GEX_HISTORY_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("gex_history_v1");
pub(crate) const GEX_PROXY_HISTORY_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("gex_proxy_history_v1");
pub(crate) const DERIVE_MAKER_TRADES_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("derive_maker_trades_v1");

/// Cached records plus the half-open intervals which still require the network.
#[derive(Debug)]
pub struct CacheSlice<T> {
    pub records: Vec<T>,
    pub gaps: Vec<(UnixMs, UnixMs)>,
}

impl<T> CacheSlice<T> {
    pub(crate) fn miss(from: UnixMs, to_exclusive: UnixMs) -> Self {
        Self {
            records: Vec::new(),
            gaps: if from < to_exclusive {
                vec![(from, to_exclusive)]
            } else {
                Vec::new()
            },
        }
    }

    pub fn is_complete(&self) -> bool {
        self.gaps.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum CacheKind {
    Kline,
    Trade,
    OpenInterest,
    BubbleSummary,
}

impl CacheKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Kline => "kline",
            Self::Trade => "trade",
            Self::OpenInterest => "open_interest",
            Self::BubbleSummary => "bubble_summary",
        }
    }

    pub(crate) fn table(self) -> TableDefinition<'static, &'static str, &'static [u8]> {
        match self {
            Self::Kline => KLINE_TABLE,
            Self::Trade => TRADE_TABLE,
            Self::OpenInterest => OI_TABLE,
            Self::BubbleSummary => BUBBLE_TABLE,
        }
    }

    pub(crate) fn bucket_ms(self) -> u64 {
        match self {
            // Raw trades are much denser than every other dataset. Minute
            // buckets avoid repeatedly rewriting a multi-million-record hour.
            Self::Trade => TRADE_BUCKET_MS,
            Self::Kline | Self::OpenInterest | Self::BubbleSummary => HOURLY_BUCKET_MS,
        }
    }
}

pub(crate) fn bucket_for(kind: CacheKind, timestamp: u64) -> u64 {
    let bucket_ms = kind.bucket_ms();
    (timestamp / bucket_ms) * bucket_ms
}

pub(crate) fn add_bucket_starts(
    kind: CacheKind,
    target: &mut BTreeSet<u64>,
    from: u64,
    to_exclusive: u64,
) {
    if from >= to_exclusive {
        return;
    }
    let bucket_ms = kind.bucket_ms();
    let mut bucket = bucket_for(kind, from);
    let last_bucket = bucket_for(kind, to_exclusive.saturating_sub(1));
    loop {
        target.insert(bucket);
        if bucket >= last_bucket {
            break;
        }
        let next = bucket.saturating_add(bucket_ms);
        if next <= bucket {
            break;
        }
        bucket = next;
    }
}

pub(crate) fn add_empty_buckets<T>(
    kind: CacheKind,
    target: &mut BTreeMap<u64, Vec<T>>,
    from: u64,
    to_exclusive: u64,
) {
    let mut starts = BTreeSet::new();
    add_bucket_starts(kind, &mut starts, from, to_exclusive);
    for start in starts {
        target.entry(start).or_default();
    }
}

pub(crate) fn valid_intervals(intervals: &[(u64, u64)]) -> bool {
    intervals.iter().all(|(from, to)| from < to)
        && intervals.windows(2).all(|window| {
            let (_, previous_to) = window[0];
            let (next_from, _) = window[1];
            previous_to < next_from
        })
}

pub(crate) fn merge_intervals(mut intervals: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    intervals.retain(|(from, to)| from < to);
    intervals.sort_unstable_by_key(|interval| interval.0);
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(intervals.len());
    for (from, to) in intervals {
        if let Some((_, previous_to)) = merged.last_mut()
            && from <= *previous_to
        {
            *previous_to = (*previous_to).max(to);
        } else {
            merged.push((from, to));
        }
    }
    merged
}

pub(crate) fn coverage_intersections(
    intervals: &[(u64, u64)],
    from: u64,
    to_exclusive: u64,
) -> Vec<(u64, u64)> {
    intervals
        .iter()
        .filter_map(|(covered_from, covered_to)| {
            let intersection_from = from.max(*covered_from);
            let intersection_to = to_exclusive.min(*covered_to);
            (intersection_from < intersection_to).then_some((intersection_from, intersection_to))
        })
        .collect()
}

pub(crate) fn find_gaps(intervals: &[(u64, u64)], from: u64, to_exclusive: u64) -> Vec<(u64, u64)> {
    if from >= to_exclusive {
        return Vec::new();
    }
    let mut cursor = from;
    let mut gaps = Vec::new();
    for (covered_from, covered_to) in coverage_intersections(intervals, from, to_exclusive) {
        if cursor < covered_from {
            gaps.push((cursor, covered_from));
        }
        cursor = cursor.max(covered_to);
    }
    if cursor < to_exclusive {
        gaps.push((cursor, to_exclusive));
    }
    gaps
}

pub(crate) fn coverage_gaps(
    intervals: &[(u64, u64)],
    from: u64,
    to_exclusive: u64,
) -> Vec<(u64, u64)> {
    find_gaps(intervals, from, to_exclusive)
}
