//! Pure encoding, decoding, and normalization helpers for the persistent cache.

use super::error::{CacheInvalidKind, CacheStorageError};
use data::chart::{
    gex::{
        GammaVegaMetrics, GexExpiryFilter, GexExpiryStrike, GexGammaProvenance, GexGammaSource,
        GexScenarioPoint, GexSignModel, GexSnapshot, GexStrike, IntrinsicStressMetrics,
    },
    kline::{BubbleCandidate, BubbleVolumeSummary},
};
use exchange::{
    Kline, OpenInterest, TickerInfo, Timeframe, Trade, UnixMs, Volume,
    options::{
        OptionsProvider, OptionsUnderlying, derive::DeriveMakerTrade,
        gex_monitor::GexProxyHistoryPoint,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

// v3 invalidates v2 coverage records that could mark future/empty trade ranges
// and discontinuous kline ranges as complete. Those records can suppress the
// footprint and reconnect backfill even though the underlying data is missing.
pub(super) const CACHE_SCHEMA: u64 = 3;
pub(super) const CACHE_MAGIC: &[u8; 8] = b"FSCACHE1";
pub(super) const HEADER_LEN: usize = 8 + 8 + 8 + 4;
pub(super) const HOURLY_BUCKET_MS: u64 = 60 * 60 * 1_000;
pub(super) const TRADE_BUCKET_MS: u64 = 60 * 1_000;
pub(super) const MAX_BLOB_BYTES: usize = 512 * 1024 * 1024;
pub(super) const MAX_RECORDS_PER_BUCKET: usize = 5_000_000;

#[derive(Debug, Serialize, serde::Deserialize)]
pub(super) struct StoredBucket<T> {
    pub(super) schema: u64,
    pub(super) dataset_key: String,
    pub(super) bucket_start: u64,
    pub(super) records: Vec<T>,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub(super) struct LegacyGexStrikeV1 {
    pub(super) strike: f64,
    pub(super) call_gex_1pct: f64,
    pub(super) put_gex_1pct: f64,
    pub(super) net_gex_1pct: f64,
    pub(super) absolute_gamma_1pct: f64,
    pub(super) call_open_interest: f64,
    pub(super) put_open_interest: f64,
    pub(super) expiration_count: usize,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub(super) struct LegacyGexExpiryStrikeV1 {
    pub(super) expiration: UnixMs,
    pub(super) strike: f64,
    pub(super) call_gex_1pct: f64,
    pub(super) put_gex_1pct: f64,
    pub(super) net_gex_1pct: f64,
    pub(super) absolute_gamma_1pct: f64,
    pub(super) call_open_interest: f64,
    pub(super) put_open_interest: f64,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub(super) struct LegacyGexSnapshotV1 {
    pub(super) provider: OptionsProvider,
    pub(super) underlying: OptionsUnderlying,
    pub(super) model: GexSignModel,
    pub(super) expiry_filter: GexExpiryFilter,
    pub(super) source_spot: f64,
    pub(super) observed_at: UnixMs,
    pub(super) calculated_at: UnixMs,
    pub(super) net_gex_1pct: Option<f64>,
    pub(super) absolute_gex_1pct: f64,
    pub(super) call_wall: Option<f64>,
    pub(super) put_wall: Option<f64>,
    pub(super) gamma_flip: Option<f64>,
    pub(super) intrinsic_stress: IntrinsicStressMetrics,
    pub(super) gamma_vega: GammaVegaMetrics,
    pub(super) strikes: std::sync::Arc<[LegacyGexStrikeV1]>,
    pub(super) expiry_strikes: std::sync::Arc<[LegacyGexExpiryStrikeV1]>,
    pub(super) scenario_curve: std::sync::Arc<[GexScenarioPoint]>,
    pub(super) scale_p95: f64,
}

impl From<LegacyGexSnapshotV1> for GexSnapshot {
    fn from(value: LegacyGexSnapshotV1) -> Self {
        Self {
            provider: value.provider,
            underlying: value.underlying,
            model: value.model,
            expiry_filter: value.expiry_filter,
            gamma_source: GexGammaSource::BlackScholesDerived,
            gamma_provenance: GexGammaProvenance::Derived,
            source_spot: value.source_spot,
            observed_at: value.observed_at,
            calculated_at: value.calculated_at,
            net_gex_1pct: value.net_gex_1pct,
            absolute_gex_1pct: value.absolute_gex_1pct,
            call_wall: value.call_wall,
            put_wall: value.put_wall,
            gamma_flip: value.gamma_flip,
            intrinsic_stress: value.intrinsic_stress,
            gamma_vega: value.gamma_vega,
            strikes: value
                .strikes
                .iter()
                .map(|strike| GexStrike {
                    strike: strike.strike,
                    call_gex_1pct: strike.call_gex_1pct,
                    put_gex_1pct: strike.put_gex_1pct,
                    net_gex_1pct: strike.net_gex_1pct,
                    absolute_gamma_1pct: strike.absolute_gamma_1pct,
                    call_open_interest: strike.call_open_interest,
                    put_open_interest: strike.put_open_interest,
                    expiration_count: strike.expiration_count,
                    gamma_provenance: GexGammaProvenance::Derived,
                })
                .collect::<Vec<_>>()
                .into(),
            expiry_strikes: value
                .expiry_strikes
                .iter()
                .map(|strike| GexExpiryStrike {
                    expiration: strike.expiration,
                    strike: strike.strike,
                    call_gex_1pct: strike.call_gex_1pct,
                    put_gex_1pct: strike.put_gex_1pct,
                    net_gex_1pct: strike.net_gex_1pct,
                    absolute_gamma_1pct: strike.absolute_gamma_1pct,
                    call_open_interest: strike.call_open_interest,
                    put_open_interest: strike.put_open_interest,
                    gamma_provenance: GexGammaProvenance::Derived,
                })
                .collect::<Vec<_>>()
                .into(),
            scenario_curve: value.scenario_curve,
            scale_p95: value.scale_p95,
            proxy: None,
        }
    }
}

#[derive(Debug, Default, Serialize, serde::Deserialize)]
pub(super) struct StoredCoverage {
    pub(super) schema: u64,
    pub(super) dataset_key: String,
    /// Sorted, merged, half-open intervals `[from, to)`.
    pub(super) intervals: Vec<(u64, u64)>,
}

pub(super) trait CacheableRecord: Clone + Serialize + DeserializeOwned {
    fn timestamp(&self) -> UnixMs;
    fn is_semantically_valid(&self) -> bool;
    fn normalize(records: Vec<Self>) -> Vec<Self>;
}

impl CacheableRecord for Kline {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        let prices_are_valid = self.open.units > 0
            && self.high.units > 0
            && self.low.units > 0
            && self.close.units > 0
            && self.high >= self.low
            && self.high >= self.open
            && self.high >= self.close
            && self.low <= self.open
            && self.low <= self.close;
        let volume_is_valid = match self.volume {
            Volume::TotalOnly(total) => total.units >= 0,
            Volume::BuySell(buy, sell) => buy.units >= 0 && sell.units >= 0,
        };
        prices_are_valid && volume_is_valid
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            by_time.insert(record.time, record);
        }
        by_time.into_values().collect()
    }
}

impl CacheableRecord for Trade {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        self.price.units > 0 && self.qty.units >= 0
    }

    fn normalize(mut records: Vec<Self>) -> Vec<Self> {
        records.sort_by_key(|trade| (trade.time, trade.id));
        let mut seen_ids = BTreeSet::new();
        records.retain(|trade| {
            // Never collapse id-less trades by value: two real executions can
            // legitimately have identical millisecond/side/price/quantity.
            trade.id.is_none_or(|id| seen_ids.insert(id))
        });
        records
    }
}

impl CacheableRecord for OpenInterest {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        self.value.is_finite() && self.value >= 0.0
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            by_time.insert(record.time, record);
        }
        by_time.into_values().collect()
    }
}

impl CacheableRecord for BubbleVolumeSummary {
    fn timestamp(&self) -> UnixMs {
        self.candle_time
    }

    fn is_semantically_valid(&self) -> bool {
        if self.candidates.len() > MAX_RECORDS_PER_BUCKET {
            return false;
        }
        if self.algorithm_version != data::chart::kline::BUBBLE_SUMMARY_ALGORITHM_VERSION {
            return false;
        }
        self.candidates.iter().all(|candidate| {
            candidate.candle_time == self.candle_time
                && candidate.vwap_price.units > 0
                && candidate.total_qty.units >= 0
                && candidate.buy_qty.units >= 0
                && candidate.sell_qty.units >= 0
                && candidate.total_qty == candidate.buy_qty + candidate.sell_qty
                && candidate.delta_qty == candidate.buy_qty - candidate.sell_qty
                && candidate.percentile_rank.is_finite()
                && candidate.importance_score.is_finite()
                && candidate.first_time <= candidate.last_time
        })
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            // The newest calculation replaces a previous calculation of the
            // same candle. Callers merge partial Bubble ranges before storing.
            by_time.insert(record.candle_time, record);
        }
        by_time.into_values().collect()
    }
}

pub(super) fn normalize_gex_proxy_history(
    records: Vec<GexProxyHistoryPoint>,
    now_ms: i64,
) -> Vec<GexProxyHistoryPoint> {
    const RETENTION_WITH_MARGIN_MS: i64 = 24 * 60 * 60 * 1_000 + 10 * 60 * 1_000;
    const MAX_PROXY_RECORDS: usize = 320;
    let cutoff = now_ms.saturating_sub(RETENTION_WITH_MARGIN_MS);
    let mut by_time = BTreeMap::new();
    for record in records {
        if record.is_semantically_valid() && record.observed_at >= cutoff {
            by_time.insert(record.observed_at, record);
        }
    }
    let mut normalized = by_time.into_values().collect::<Vec<_>>();
    if normalized.len() > MAX_PROXY_RECORDS {
        normalized.drain(..normalized.len() - MAX_PROXY_RECORDS);
    }
    normalized
}

pub(super) fn normalize_derive_maker_trades(
    records: Vec<DeriveMakerTrade>,
    now: UnixMs,
) -> Vec<DeriveMakerTrade> {
    const RETENTION_WITH_MARGIN_MS: u64 = 24 * 60 * 60 * 1_000 + 10 * 60 * 1_000;
    const MAX_TRADES_PER_UNDERLYING: usize = 50_000;
    let cutoff = now.saturating_sub(RETENTION_WITH_MARGIN_MS);
    let mut by_id = BTreeMap::new();
    for record in records {
        if record.is_semantically_valid() && record.timestamp >= cutoff && record.timestamp <= now {
            by_id.insert(record.trade_id.clone(), record);
        }
    }
    let mut normalized = by_id.into_values().collect::<Vec<_>>();
    normalized.sort_by_key(|trade| trade.timestamp);
    if normalized.len() > MAX_TRADES_PER_UNDERLYING {
        normalized.drain(..normalized.len() - MAX_TRADES_PER_UNDERLYING);
    }
    normalized
}

pub(super) fn gex_bucket_from_legacy(
    legacy: StoredBucket<LegacyGexSnapshotV1>,
) -> StoredBucket<GexSnapshot> {
    StoredBucket {
        schema: legacy.schema,
        dataset_key: legacy.dataset_key,
        bucket_start: legacy.bucket_start,
        records: legacy.records.into_iter().map(GexSnapshot::from).collect(),
    }
}

pub(super) fn validate_record_identity(
    schema: u64,
    stored_key: &str,
    expected_key: &str,
    bucket_start: u64,
    expected_bucket_start: u64,
) -> Result<(), CacheInvalidKind> {
    if schema != CACHE_SCHEMA {
        return Err(CacheInvalidKind::SchemaMismatch {
            found: schema,
            expected: CACHE_SCHEMA,
        });
    }
    if stored_key != expected_key {
        return Err(CacheInvalidKind::KeyMismatch);
    }
    if bucket_start != expected_bucket_start {
        return Err(CacheInvalidKind::BucketMismatch {
            found: bucket_start,
            expected: expected_bucket_start,
        });
    }
    Ok(())
}

pub(super) fn compatible_gex_bucket_records(
    bucket: StoredBucket<GexSnapshot>,
    dataset_key: &str,
    bucket_start: u64,
) -> Vec<GexSnapshot> {
    match validate_record_identity(
        bucket.schema,
        &bucket.dataset_key,
        dataset_key,
        bucket.bucket_start,
        bucket_start,
    ) {
        Ok(()) => bucket.records,
        Err(kind) => {
            log::warn!(
                "CACHE GexBucketReset | dataset={dataset_key} bucket={bucket_start} reason={}",
                kind.label()
            );
            Vec::new()
        }
    }
}

/// Merges one snapshot into an existing hourly bucket. A storage failure is
/// returned to the caller before any write so an existing bucket is never
/// overwritten because its read failed.
pub(super) fn merge_gex_bucket_records(
    dataset_key: &str,
    bucket_start: u64,
    existing: Result<Option<Vec<u8>>, CacheStorageError>,
    snapshot: &GexSnapshot,
) -> Result<Vec<GexSnapshot>, CacheStorageError> {
    let mut records = match existing? {
        None => Vec::new(),
        Some(blob) => match decode_checked::<StoredBucket<GexSnapshot>>(&blob) {
            Ok(bucket) => compatible_gex_bucket_records(bucket, dataset_key, bucket_start),
            Err(current_error) => {
                match decode_checked::<StoredBucket<LegacyGexSnapshotV1>>(&blob) {
                    Ok(legacy) => compatible_gex_bucket_records(
                        gex_bucket_from_legacy(legacy),
                        dataset_key,
                        bucket_start,
                    ),
                    Err(_) => {
                        log::warn!(
                            "CACHE GexBucketReset | dataset={dataset_key} bucket={bucket_start} reason=corrupt error={current_error}"
                        );
                        Vec::new()
                    }
                }
            }
        },
    };
    records.push(snapshot.clone());
    records.retain(GexSnapshot::is_semantically_valid);
    records.sort_by_key(|value| value.observed_at);
    records.dedup_by_key(|value| value.observed_at);
    Ok(records)
}

pub(super) fn dataset_key(ticker_info: TickerInfo, suffix: &str) -> String {
    format!(
        "v{CACHE_SCHEMA}|{}|{suffix}",
        ticker_info.ticker.symbol_and_exchange_string()
    )
}

pub(super) fn open_interest_dataset_key(ticker_info: TickerInfo, timeframe: Timeframe) -> String {
    dataset_key(
        ticker_info,
        &format!("open_interest|timeframe_ms={}", timeframe.to_milliseconds()),
    )
}

pub(super) fn bubble_dataset_key(
    ticker_info: TickerInfo,
    timeframe_ms: u64,
    price_step_units: i64,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
) -> String {
    dataset_key(
        ticker_info,
        &format!(
            "bubble_summary|algorithm=v2|timeframe_ms={timeframe_ms}|price_step_units={price_step_units}|max_candidates={max_candidates_per_candle}|cluster_ms={cluster_window_ms}|cluster_ticks={cluster_price_ticks}"
        ),
    )
}

pub(super) fn bucket_key(dataset_key: &str, bucket_start: u64) -> String {
    format!("{dataset_key}|bucket={bucket_start:020}")
}

pub(super) fn encode_checked<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = bincode::serde::encode_to_vec(value, bincode::config::standard())
        .map_err(|error| error.to_string())?;
    if payload.len() > MAX_BLOB_BYTES {
        return Err(format!("cache blob is too large: {} bytes", payload.len()));
    }
    let payload_len = u64::try_from(payload.len()).map_err(|error| error.to_string())?;
    let mut encoded = Vec::with_capacity(HEADER_LEN + payload.len());
    encoded.extend_from_slice(CACHE_MAGIC);
    encoded.extend_from_slice(&CACHE_SCHEMA.to_le_bytes());
    encoded.extend_from_slice(&payload_len.to_le_bytes());
    encoded.extend_from_slice(&crc32(&payload).to_le_bytes());
    encoded.extend_from_slice(&payload);
    Ok(encoded)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CacheDecodeError {
    Corrupt,
    SchemaMismatch { found: u64 },
}

impl CacheDecodeError {
    pub(super) fn invalid_kind(self) -> CacheInvalidKind {
        match self {
            Self::SchemaMismatch { found } => CacheInvalidKind::SchemaMismatch {
                found,
                expected: CACHE_SCHEMA,
            },
            Self::Corrupt => CacheInvalidKind::Corrupt,
        }
    }
}

impl std::fmt::Display for CacheDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Corrupt => formatter.write_str("corrupt cache blob"),
            Self::SchemaMismatch { found } => {
                write!(formatter, "unsupported cache blob schema {found}")
            }
        }
    }
}

pub(super) fn decode_checked<T: DeserializeOwned>(encoded: &[u8]) -> Result<T, CacheDecodeError> {
    if encoded.len() < HEADER_LEN || &encoded[..8] != CACHE_MAGIC {
        return Err(CacheDecodeError::Corrupt);
    }
    let schema = u64::from_le_bytes(
        encoded[8..16]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    if schema != CACHE_SCHEMA {
        return Err(CacheDecodeError::SchemaMismatch { found: schema });
    }
    let payload_len = u64::from_le_bytes(
        encoded[16..24]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    let payload_len = usize::try_from(payload_len).map_err(|_| CacheDecodeError::Corrupt)?;
    if payload_len > MAX_BLOB_BYTES || encoded.len() != HEADER_LEN + payload_len {
        return Err(CacheDecodeError::Corrupt);
    }
    let expected_crc = u32::from_le_bytes(
        encoded[24..28]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    let payload = &encoded[HEADER_LEN..];
    if crc32(payload) != expected_crc {
        return Err(CacheDecodeError::Corrupt);
    }
    let (value, consumed) =
        bincode::serde::decode_from_slice::<T, _>(payload, bincode::config::standard())
            .map_err(|_| CacheDecodeError::Corrupt)?;
    if consumed != payload.len() {
        return Err(CacheDecodeError::Corrupt);
    }
    Ok(value)
}

pub(super) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Merge V2 smart-cluster summaries by stable cluster id. Overlapping fetches keep the most
/// complete cluster and are never summed, preventing duplicate volume.
pub fn merge_bubble_summaries(
    summaries: impl IntoIterator<Item = BubbleVolumeSummary>,
    max_candidates_per_candle: usize,
) -> Vec<BubbleVolumeSummary> {
    let mut grouped: BTreeMap<UnixMs, BTreeMap<u64, BubbleCandidate>> = BTreeMap::new();
    for summary in summaries {
        if summary.algorithm_version != data::chart::kline::BUBBLE_SUMMARY_ALGORITHM_VERSION {
            continue;
        }
        for candidate in summary.candidates {
            grouped
                .entry(summary.candle_time)
                .or_default()
                .entry(candidate.id)
                .and_modify(|existing| {
                    if candidate.trade_count > existing.trade_count
                        || (candidate.trade_count == existing.trade_count
                            && candidate.last_time > existing.last_time)
                    {
                        *existing = candidate;
                    }
                })
                .or_insert(candidate);
        }
    }

    grouped
        .into_iter()
        .map(|(candle_time, candidates)| {
            let mut candidates = candidates.into_values().collect::<Vec<_>>();
            candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.total_qty));
            candidates.truncate(max_candidates_per_candle);
            BubbleVolumeSummary::new(candle_time, candidates)
        })
        .collect()
}

pub(crate) fn estimate_records_bytes<T>(count: usize) -> usize {
    count.saturating_mul(std::mem::size_of::<T>())
}

pub(crate) fn estimate_bubble_summaries_bytes(records: &[BubbleVolumeSummary]) -> usize {
    records
        .iter()
        .map(|summary| {
            std::mem::size_of::<BubbleVolumeSummary>().saturating_add(estimate_records_bytes::<
                BubbleCandidate,
            >(
                summary.candidates.len()
            ))
        })
        .fold(0usize, usize::saturating_add)
}

pub(crate) fn estimate_proxy_points_bytes(points: &[GexProxyHistoryPoint]) -> usize {
    estimate_records_bytes::<GexProxyHistoryPoint>(points.len())
}

pub(crate) fn estimate_derive_trades_bytes(trades: &[DeriveMakerTrade]) -> usize {
    trades
        .iter()
        .map(|trade| std::mem::size_of::<DeriveMakerTrade>().saturating_add(trade.trade_id.len()))
        .fold(0usize, usize::saturating_add)
}

pub(crate) fn estimate_gex_snapshot_bytes(snapshot: &GexSnapshot) -> usize {
    std::mem::size_of::<GexSnapshot>()
        .saturating_add(estimate_records_bytes::<GexStrike>(snapshot.strikes.len()))
        .saturating_add(estimate_records_bytes::<GexExpiryStrike>(
            snapshot.expiry_strikes.len(),
        ))
        .saturating_add(estimate_records_bytes::<GexScenarioPoint>(
            snapshot.scenario_curve.len(),
        ))
}
