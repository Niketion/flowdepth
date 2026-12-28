//! Persistent cache unit tests.

use super::codec::*;
use super::coverage::*;
use super::database::*;
use super::error::*;
use super::worker::*;
use super::*;
use data::chart::{
    gex::{
        GammaVegaMetrics, GexExpiryFilter, GexGammaProvenance, GexGammaSource, GexScenarioPoint,
        GexSignModel, GexSnapshot, IntrinsicStressMetrics,
    },
    kline::{BubbleCandidate, BubbleVolumeSummary},
};
use exchange::{
    TickerInfo, Timeframe, UnixMs,
    options::{
        OptionsProvider, OptionsUnderlying, derive::DeriveMakerTrade,
        gex_monitor::GexProxyHistoryPoint,
    },
};
use redb::{Database, TableDefinition};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

fn bubble_candidate(
    qty: f64,
    first_time: u64,
    last_time: u64,
    trade_count: usize,
) -> BubbleCandidate {
    let qty = exchange::unit::Qty::from_f64(qty);
    BubbleCandidate {
        id: first_time,
        candle_time: UnixMs::new(60_000),
        first_time: UnixMs::new(first_time),
        last_time: UnixMs::new(last_time),
        weighted_time: UnixMs::new((first_time + last_time) / 2),
        vwap_price: exchange::unit::Price::from_f64(100.0),
        total_qty: qty,
        buy_qty: qty,
        sell_qty: exchange::unit::Qty::ZERO,
        delta_qty: qty,
        trade_count,
        largest_trade_qty: qty,
        percentile_rank: 0.0,
        importance_score: qty.to_f32_lossy(),
    }
}

fn ticker_info() -> TickerInfo {
    TickerInfo::new(
        exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
        0.1,
        0.001,
        None,
    )
}

#[test]
fn open_interest_cache_is_separated_by_source_timeframe() {
    assert_ne!(
        open_interest_dataset_key(ticker_info(), Timeframe::M1),
        open_interest_dataset_key(ticker_info(), Timeframe::M5)
    );
}

#[test]
fn merges_coverage_and_finds_only_real_gaps() {
    let coverage = merge_intervals(vec![(100, 200), (150, 250), (300, 400)]);
    assert_eq!(coverage, vec![(100, 250), (300, 400)]);
    assert_eq!(
        coverage_gaps(&coverage, 50, 450),
        vec![(50, 100), (250, 300), (400, 450)]
    );
}

#[test]
fn checked_blob_detects_corruption() {
    let coverage = StoredCoverage {
        schema: CACHE_SCHEMA,
        dataset_key: "test".to_string(),
        intervals: vec![(1, 2)],
    };
    let mut encoded = encode_checked(&coverage).unwrap();
    let last = encoded.len() - 1;
    encoded[last] ^= 0xff;
    assert!(decode_checked::<StoredCoverage>(&encoded).is_err());
}

#[test]
fn overlapping_bubble_summaries_are_not_added_twice() {
    let candle_time = UnixMs::new(60_000);
    let duplicate = bubble_candidate(10.0, 61_000, 62_000, 4);
    let merged = merge_bubble_summaries(
        [
            BubbleVolumeSummary::new(candle_time, vec![duplicate]),
            BubbleVolumeSummary::new(candle_time, vec![duplicate]),
        ],
        3,
    );

    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].candidates.len(), 1);
    assert_eq!(merged[0].candidates[0].total_qty.to_f64(), 10.0);
    assert_eq!(merged[0].candidates[0].trade_count, 4);
}

#[test]
fn different_cluster_ids_are_preserved_without_summing() {
    let candle_time = UnixMs::new(60_000);
    let merged = merge_bubble_summaries(
        [
            BubbleVolumeSummary::new(candle_time, vec![bubble_candidate(10.0, 61_000, 62_000, 4)]),
            BubbleVolumeSummary::new(candle_time, vec![bubble_candidate(5.0, 62_001, 63_000, 2)]),
        ],
        3,
    );

    assert_eq!(merged[0].candidates.len(), 2);
    assert_eq!(
        merged[0]
            .candidates
            .iter()
            .map(|c| c.total_qty.to_f64())
            .sum::<f64>(),
        15.0
    );
}

#[test]
fn clear_all_removes_data_and_coverage_but_keeps_database_usable() {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-clear-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let db = open_initialized_database(&path).unwrap();
    let cache = MarketDataCache {
        db,
        path: path.clone(),
    };

    let write = cache.db.begin_write().unwrap();
    {
        let mut data = write.open_table(KLINE_TABLE).unwrap();
        data.insert("test-bucket", b"cached".as_slice()).unwrap();
        let mut coverage = write.open_table(COVERAGE_TABLE).unwrap();
        coverage
            .insert("test-dataset", b"covered".as_slice())
            .unwrap();
    }
    write.commit().unwrap();

    cache.clear_all().unwrap();
    assert!(
        cache
            .read_value(KLINE_TABLE, "test-bucket")
            .unwrap()
            .is_none()
    );
    assert!(
        cache
            .read_value(COVERAGE_TABLE, "test-dataset")
            .unwrap()
            .is_none()
    );

    drop(cache);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn corrupt_gex_bucket_is_ignored_without_blocking_cache() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-corrupt-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let db = open_initialized_database(&path).unwrap();
    let cache = MarketDataCache {
        db,
        path: path.clone(),
    };
    let write = cache.db.begin_write().unwrap();
    {
        let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
        table
            .insert("series|00000000000000000000", b"corrupt".as_slice())
            .unwrap();
    }
    write.commit().unwrap();
    assert!(
        cache
            .read_gex_history("series", UnixMs::new(0), UnixMs::new(u64::MAX))
            .is_empty()
    );
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

fn expect_found<T: std::fmt::Debug>(record: CacheRecord<T>) -> T {
    match record {
        CacheRecord::Found(value) => value,
        other => panic!("expected cache record Found, got {other:?}"),
    }
}

fn write_cache_blob(
    cache: &MarketDataCache,
    table: TableDefinition<'static, &'static str, &'static [u8]>,
    key: &'static str,
    blob: &[u8],
) {
    let write = cache.db.begin_write().unwrap();
    {
        let mut stored = write.open_table(table).unwrap();
        stored.insert(key, blob).unwrap();
    }
    write.commit().unwrap();
}

fn cached_gex_snapshot(observed_at: u64) -> GexSnapshot {
    GexSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        model: GexSignModel::CallPutOiProxy,
        expiry_filter: GexExpiryFilter::SevenDays,
        gamma_source: GexGammaSource::BlackScholesDerived,
        gamma_provenance: GexGammaProvenance::Derived,
        source_spot: 100_000.0,
        observed_at: UnixMs::new(observed_at),
        calculated_at: UnixMs::new(observed_at),
        net_gex_1pct: Some(1.0),
        absolute_gex_1pct: 1.0,
        call_wall: None,
        put_wall: None,
        gamma_flip: None,
        intrinsic_stress: IntrinsicStressMetrics::default(),
        gamma_vega: GammaVegaMetrics::default(),
        strikes: std::sync::Arc::from([]),
        expiry_strikes: std::sync::Arc::from([]),
        scenario_curve: std::sync::Arc::from([GexScenarioPoint {
            price: 100_000.0,
            net_gex_1pct: 1.0,
            absolute_gex_1pct: 1.0,
        }]),
        scale_p95: 1.0,
        proxy: None,
    }
}

#[test]
fn gex_history_roundtrips_across_hourly_buckets_and_commits() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-roundtrip-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let first = cached_gex_snapshot(1_800_000_000_000);
    let second = cached_gex_snapshot(first.observed_at.as_u64() + HOURLY_BUCKET_MS + 15_000);
    cache
        .store_gex_snapshot("canonical-series", &first)
        .unwrap();
    cache
        .store_gex_snapshot("canonical-series", &second)
        .unwrap();
    cache
        .store_gex_snapshot("canonical-series", &second)
        .unwrap();
    let report = cache
        .read_gex_history_detailed(
            "canonical-series",
            first.observed_at.saturating_sub(1),
            second.observed_at.saturating_add(1),
        )
        .unwrap();
    assert_eq!(report.buckets_found, 2);
    assert_eq!(report.snapshots.len(), 2);
    assert_eq!(report.snapshots[0].observed_at, first.observed_at);
    drop(cache);
    let reopened = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    assert_eq!(
        reopened
            .read_gex_history("canonical-series", first.observed_at, second.observed_at)
            .len(),
        2
    );
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

fn proxy_point(observed_at: i64) -> GexProxyHistoryPoint {
    GexProxyHistoryPoint {
        observed_at,
        source_spot: 100_000.0,
        total_gex: observed_at as f64,
        flip_level: Some(99_000.0),
        call_wall: Some(102_000.0),
        put_wall: Some(98_000.0),
        positive_level_1: Some(101_000.0),
        positive_level_2: None,
        negative_level_1: Some(99_000.0),
        negative_level_2: None,
    }
}

#[test]
fn gex_proxy_history_roundtrips_retains_24h_and_caps_records() {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-proxy-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let now = i64::try_from(UnixMs::now().as_u64()).unwrap();
    let mut records = (0..400)
        .map(|index| proxy_point(now - (399 - index) * 60_000))
        .collect::<Vec<_>>();
    records.push(records[300].clone());
    records.push(proxy_point(now - 25 * 60 * 60 * 1_000));
    cache
        .store_gex_proxy_history("source=gexmonitor|underlying=BTC", &records, now)
        .unwrap();
    drop(cache);

    let reopened = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let restored = expect_found(
        reopened
            .read_gex_proxy_history("source=gexmonitor|underlying=BTC")
            .unwrap(),
    );
    assert_eq!(restored.len(), 320);
    assert!(
        restored
            .windows(2)
            .all(|pair| pair[0].observed_at < pair[1].observed_at)
    );
    assert!(
        restored
            .iter()
            .all(|point| point.observed_at >= now - (24 * 60 + 10) * 60_000)
    );
    reopened.clear_all().unwrap();
    assert!(matches!(
        reopened
            .read_gex_proxy_history("source=gexmonitor|underlying=BTC")
            .unwrap(),
        CacheRecord::Missing
    ));
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn corrupt_middle_gex_bucket_does_not_hide_valid_neighbors() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-neighbors-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let first = cached_gex_snapshot(1_800_000_000_000);
    let third = cached_gex_snapshot(first.observed_at.as_u64() + 2 * HOURLY_BUCKET_MS);
    cache.store_gex_snapshot("series", &first).unwrap();
    cache.store_gex_snapshot("series", &third).unwrap();
    let corrupt_start =
        first.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS + HOURLY_BUCKET_MS;
    let write = cache.db.begin_write().unwrap();
    {
        let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
        table
            .insert(
                format!("series|{corrupt_start:020}").as_str(),
                b"corrupt".as_slice(),
            )
            .unwrap();
    }
    write.commit().unwrap();
    let report = cache
        .read_gex_history_detailed("series", first.observed_at, third.observed_at)
        .unwrap();
    assert_eq!(report.snapshots.len(), 2);
    assert_eq!(report.corrupt_buckets, 1);
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn first_heatmap_cache_schema_loads_through_legacy_decoder() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-legacy-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let current = cached_gex_snapshot(1_800_000_000_000);
    let legacy = LegacyGexSnapshotV1 {
        provider: current.provider,
        underlying: current.underlying,
        model: current.model,
        expiry_filter: current.expiry_filter,
        source_spot: current.source_spot,
        observed_at: current.observed_at,
        calculated_at: current.calculated_at,
        net_gex_1pct: current.net_gex_1pct,
        absolute_gex_1pct: current.absolute_gex_1pct,
        call_wall: current.call_wall,
        put_wall: current.put_wall,
        gamma_flip: current.gamma_flip,
        intrinsic_stress: current.intrinsic_stress,
        gamma_vega: current.gamma_vega,
        strikes: std::sync::Arc::from([]),
        expiry_strikes: std::sync::Arc::from([]),
        scenario_curve: current.scenario_curve,
        scale_p95: current.scale_p95,
    };
    let bucket_start = legacy.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
    let encoded = encode_checked(&StoredBucket {
        schema: CACHE_SCHEMA,
        dataset_key: "legacy-series".to_owned(),
        bucket_start,
        records: vec![legacy],
    })
    .unwrap();
    let write = cache.db.begin_write().unwrap();
    {
        let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
        table
            .insert(
                format!("legacy-series|{bucket_start:020}").as_str(),
                encoded.as_slice(),
            )
            .unwrap();
    }
    write.commit().unwrap();
    let loaded = cache.read_gex_history("legacy-series", current.observed_at, current.observed_at);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].gamma_source, GexGammaSource::BlackScholesDerived);
    assert_eq!(loaded[0].gamma_provenance, GexGammaProvenance::Derived);
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

fn cached_derive_trade(id: &str, timestamp: UnixMs) -> DeriveMakerTrade {
    DeriveMakerTrade {
        trade_id: id.to_owned(),
        key: exchange::options::OptionContractMatchKey {
            underlying: OptionsUnderlying::Btc,
            expiry_utc_day: 30_000,
            strike_cents: 10_000_000,
            right: exchange::options::OptionRight::Call,
        },
        expiration_timestamp: timestamp.saturating_add(7 * 24 * 60 * 60 * 1_000),
        timestamp,
        side: exchange::options::derive::DeriveMakerSide::Buy,
        amount: 1.0,
        mark_price: 0.1,
        index_price: 100_000.0,
    }
}

#[test]
fn derive_cache_roundtrips_deduplicates_retains_and_is_cleared() {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-derive-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let now = UnixMs::now();
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let recent = cached_derive_trade("same-id", now.saturating_sub(1_000));
    let duplicate = cached_derive_trade("same-id", now.saturating_sub(500));
    let expired = cached_derive_trade(
        "expired",
        now.saturating_sub(24 * 60 * 60 * 1_000 + 10 * 60 * 1_000 + 1),
    );
    cache
        .store_derive_maker_trades(
            "source=derive|underlying=BTC",
            &[recent, duplicate.clone(), expired],
            now,
        )
        .unwrap();
    drop(cache);
    let reopened = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let restored = expect_found(
        reopened
            .read_derive_maker_trades("source=derive|underlying=BTC")
            .unwrap(),
    );
    assert_eq!(restored, vec![duplicate]);
    reopened.clear_all().unwrap();
    assert!(matches!(
        reopened
            .read_derive_maker_trades("source=derive|underlying=BTC")
            .unwrap(),
        CacheRecord::Missing
    ));
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn missing_table_and_missing_keys_return_missing_or_empty_history() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-missing-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: Database::create(&path).unwrap(),
        path: path.clone(),
    };
    assert!(matches!(
        cache.read_gex_proxy_history("missing").unwrap(),
        CacheRecord::Missing
    ));
    assert!(matches!(
        cache.read_derive_maker_trades("missing").unwrap(),
        CacheRecord::Missing
    ));
    let report = cache
        .read_gex_history_detailed("missing", UnixMs::new(0), UnixMs::new(10))
        .unwrap();
    assert_eq!(report.buckets_found, 0);
    assert_eq!(report.valid, 0);
    assert_eq!(report.corrupt_buckets, 0);
    drop(cache);
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    assert!(matches!(
        cache.read_gex_proxy_history("missing").unwrap(),
        CacheRecord::Missing
    ));
    assert!(matches!(
        cache.read_derive_maker_trades("missing").unwrap(),
        CacheRecord::Missing
    ));
    let report = cache
        .read_gex_history_detailed("missing", UnixMs::new(0), UnixMs::new(10))
        .unwrap();
    assert_eq!(report.valid, 0);
    assert_eq!(report.corrupt_buckets, 0);
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn corrupt_and_mismatched_gex_records_return_invalid_kinds() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-gex-invalid-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    };
    let key = "source=gexmonitor|underlying=BTC";
    write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, b"corrupt");
    assert!(matches!(
        cache.read_gex_proxy_history(key).unwrap(),
        CacheRecord::Invalid {
            kind: CacheInvalidKind::Corrupt
        }
    ));

    let now_ms = i64::try_from(UnixMs::now().as_u64()).unwrap();
    cache
        .store_gex_proxy_history(key, &[proxy_point(now_ms)], now_ms)
        .unwrap();
    let repaired = expect_found(cache.read_gex_proxy_history(key).unwrap());
    assert_eq!(repaired.len(), 1);

    let wrong_key = encode_checked(&StoredBucket {
        schema: CACHE_SCHEMA,
        dataset_key: "other".to_owned(),
        bucket_start: 0,
        records: vec![proxy_point(now_ms)],
    })
    .unwrap();
    write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_key);
    assert!(matches!(
        cache.read_gex_proxy_history(key).unwrap(),
        CacheRecord::Invalid {
            kind: CacheInvalidKind::KeyMismatch
        }
    ));

    let wrong_schema = encode_checked(&StoredBucket {
        schema: CACHE_SCHEMA + 1,
        dataset_key: key.to_owned(),
        bucket_start: 0,
        records: vec![proxy_point(now_ms)],
    })
    .unwrap();
    write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_schema);
    assert!(matches!(
        cache.read_gex_proxy_history(key).unwrap(),
        CacheRecord::Invalid {
            kind: CacheInvalidKind::SchemaMismatch { found, expected }
        } if found == CACHE_SCHEMA + 1 && expected == CACHE_SCHEMA
    ));

    let wrong_bucket = encode_checked(&StoredBucket {
        schema: CACHE_SCHEMA,
        dataset_key: key.to_owned(),
        bucket_start: 5,
        records: vec![proxy_point(now_ms)],
    })
    .unwrap();
    write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_bucket);
    assert!(matches!(
        cache.read_gex_proxy_history(key).unwrap(),
        CacheRecord::Invalid {
            kind: CacheInvalidKind::BucketMismatch {
                found: 5,
                expected: 0
            }
        }
    ));

    let derive_key = "source=derive|underlying=BTC";
    write_cache_blob(&cache, DERIVE_MAKER_TRADES_TABLE, derive_key, b"corrupt");
    assert!(matches!(
        cache.read_derive_maker_trades(derive_key).unwrap(),
        CacheRecord::Invalid {
            kind: CacheInvalidKind::Corrupt
        }
    ));
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn store_gex_snapshot_merge_propagates_read_errors_without_losing_bucket_records() {
    let first = cached_gex_snapshot(1_800_000_000_000);
    let bucket_start = first.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
    let read_error = CacheStorageError::new("read_value/get", "simulated storage failure");
    let error =
        merge_gex_bucket_records("series", bucket_start, Err(read_error), &first).unwrap_err();
    assert_eq!(
        error.to_string(),
        "read_value/get: simulated storage failure"
    );

    let second = cached_gex_snapshot(first.observed_at.as_u64() + 5_000);
    let existing = encode_checked(&StoredBucket {
        schema: CACHE_SCHEMA,
        dataset_key: "series".to_owned(),
        bucket_start,
        records: vec![first.clone()],
    })
    .unwrap();
    let merged =
        merge_gex_bucket_records("series", bucket_start, Ok(Some(existing)), &second).unwrap();
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].observed_at, first.observed_at);
    assert_eq!(merged[1].observed_at, second.observed_at);

    let rebuilt = merge_gex_bucket_records(
        "series",
        bucket_start,
        Ok(Some(b"corrupt".to_vec())),
        &second,
    )
    .unwrap();
    assert_eq!(rebuilt.len(), 1);
    assert_eq!(rebuilt[0].observed_at, second.observed_at);
}

#[test]
fn worker_preserves_write_clear_read_fifo_order() {
    use std::sync::{Arc, Condvar, Mutex};
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();

    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-fifo-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let db = open_initialized_database(&path).unwrap();
    let cache = Arc::new(Mutex::new(MarketDataCache {
        db,
        path: path.clone(),
    }));
    let worker = CacheWorker::spawn(8, "test-cache-worker-fifo").expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue(Box::new(move || {
            let _ = started_tx.send(());
            let (lock, condvar) = &*blocker_gate;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = condvar.wait(released).unwrap();
            }
        }))
        .expect("blocker enqueue");
    started_rx.recv().expect("worker started blocker");

    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let write_cache = Arc::clone(&cache);
    let write_order = Arc::clone(&order);
    worker
        .try_enqueue(Box::new(move || {
            let cache = write_cache.lock().unwrap();
            let write = cache.db.begin_write().unwrap();
            {
                let mut table = write.open_table(KLINE_TABLE).unwrap();
                table.insert("fifo-test", b"cached".as_slice()).unwrap();
            }
            write.commit().unwrap();
            write_order.lock().unwrap().push("write");
        }))
        .expect("write enqueue");

    let clear_cache = Arc::clone(&cache);
    let clear_order = Arc::clone(&order);
    worker
        .try_enqueue(Box::new(move || {
            clear_cache.lock().unwrap().clear_all().unwrap();
            clear_order.lock().unwrap().push("clear");
        }))
        .expect("clear enqueue");

    let (read_tx, read_rx) = mpsc::sync_channel(1);
    let read_cache = Arc::clone(&cache);
    let read_order = Arc::clone(&order);
    worker
        .try_enqueue(Box::new(move || {
            let remaining = read_cache
                .lock()
                .unwrap()
                .read_value(KLINE_TABLE, "fifo-test")
                .unwrap();
            read_order.lock().unwrap().push("read");
            let _ = read_tx.send(remaining.is_some());
        }))
        .expect("read enqueue");

    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    let read_saw_data = read_rx.recv().expect("read result");
    assert_eq!(
        *order.lock().unwrap(),
        vec!["write", "clear", "read"],
        "worker must preserve FIFO operation order"
    );
    assert!(!read_saw_data, "clear must run after write and before read");

    let (done_tx, done_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue(Box::new(move || {
            let _ = done_tx.send(());
        }))
        .expect("done enqueue");
    done_rx.recv().expect("worker drained");
    drop(cache);
    let _ = std::fs::remove_file(path);
}

#[test]
fn worker_queue_is_bounded_and_reports_full() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker =
        CacheWorker::spawn_with_limits(2, 100, "test-cache-worker-bounded").expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let (fill_tx, fill_rx) = mpsc::sync_channel(2);
    for index in 0..2usize {
        let tx = fill_tx.clone();
        worker
            .try_enqueue_job(
                "fill",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = tx.send(index);
                }),
            )
            .expect("queue accepts up to capacity");
    }
    assert_eq!(worker.shared.reserved_bytes_for_test(), 20);
    for _ in 0..32 {
        let rejected = worker.try_enqueue_job(
            "overflow",
            10,
            None,
            JobCancellation::Write,
            Box::new(|| {}),
        );
        assert_eq!(
            rejected,
            Err(CacheEnqueueError::Full),
            "full queue must reject immediately without accumulating waiters"
        );
    }
    assert_eq!(
        worker.shared.reserved_bytes_for_test(),
        20,
        "rejected queue submissions must release their byte reservations"
    );
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    assert_eq!(fill_rx.recv().unwrap(), 0);
    assert_eq!(fill_rx.recv().unwrap(), 1);
    let (drained_tx, drained_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "drained",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = drained_tx.send(());
            }),
        )
        .expect("queue has space after drain");
    drained_rx.recv().expect("worker drained");
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

#[test]
fn worker_byte_budget_rejects_over_capacity_and_releases_on_completion() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker =
        CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-budget").expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            60,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");
    assert_eq!(worker.shared.reserved_bytes_for_test(), 60);

    let rejected = worker.try_enqueue_job(
        "over_budget",
        60,
        None,
        JobCancellation::Write,
        Box::new(|| {}),
    );
    assert_eq!(rejected, Err(CacheEnqueueError::BudgetFull));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 60);

    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "done",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = done_tx.send(());
            }),
        )
        .expect("barrier enqueue");
    done_rx.recv().expect("blocker finished");
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);

    let (accepted_tx, accepted_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "accepted",
            60,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = accepted_tx.send(());
            }),
        )
        .expect("budget released after completion");
    accepted_rx.recv().expect("accepted job ran");
    let (final_tx, final_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "final",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = final_tx.send(());
            }),
        )
        .expect("final barrier enqueue");
    final_rx.recv().expect("final barrier ran");
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

#[test]
fn cancelled_reply_job_releases_reservation_and_skips_execution() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker =
        CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-cancel").expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let executed = Arc::new(AtomicBool::new(false));
    let executed_in_job = Arc::clone(&executed);
    let mut future = Box::pin(enqueue_reply_job(
        &worker,
        "cancelled_read",
        60,
        None,
        move || {
            executed_in_job.store(true, Ordering::SeqCst);
        },
    ));
    {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
    }
    assert_eq!(worker.shared.reserved_bytes_for_test(), 60);
    drop(future);

    let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "barrier",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = barrier_tx.send(());
            }),
        )
        .expect("barrier enqueue");
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    barrier_rx.recv().expect("barrier finished");
    assert!(!executed.load(Ordering::SeqCst));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

fn wait_for_worker_reservation_release(worker: &CacheWorker, expected: usize) {
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "reservation_barrier",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = done_tx.send(());
            }),
        )
        .expect("barrier enqueue");
    done_rx.recv().expect("barrier ran");
    assert_eq!(worker.shared.reserved_bytes_for_test(), expected);
}

#[test]
fn worker_panic_is_contained_and_releases_reservation() {
    let worker =
        CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-panic").expect("cache worker");
    let before = block_on_cache_future(enqueue_reply_job(&worker, "before", 10, None, || 7));
    assert_eq!(before, Some(7));
    wait_for_worker_reservation_release(&worker, 0);
    let panicked = block_on_cache_future(enqueue_reply_job(
        &worker,
        "panic",
        40,
        None,
        || -> usize { panic!("boom") },
    ));
    assert_eq!(panicked, None);
    wait_for_worker_reservation_release(&worker, 0);
    let panicked_result = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
        "panic_result",
        40,
        || -> usize { panic!("boom") },
    ));
    assert_eq!(panicked_result, Err(CacheReadError::WorkerFailed));
    wait_for_worker_reservation_release(&worker, 0);
    let after = block_on_cache_future(enqueue_reply_job(&worker, "after", 10, None, || 9));
    assert_eq!(after, Some(9));
    wait_for_worker_reservation_release(&worker, 0);
}

#[test]
fn reply_read_reports_queue_saturation_and_recovers_after_drain() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker = CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-read-saturation")
        .expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let (fill_tx, fill_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "fill",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = fill_tx.send(());
            }),
        )
        .expect("queue accepts one filler job");

    let saturated = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
        "read_saturated",
        0,
        || 42usize,
    ));
    assert_eq!(saturated, Err(CacheReadError::QueueSaturated));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);

    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    fill_rx.recv().expect("filler drained");
    let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "barrier",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = barrier_tx.send(());
            }),
        )
        .expect("barrier enqueue after drain");
    barrier_rx.recv().expect("barrier ran");

    let recovered = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
        "read_recovered",
        0,
        || 42usize,
    ));
    assert_eq!(recovered, Ok(42));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

#[test]
fn cancelled_reply_read_result_skips_execution_while_queued() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-read-cancel")
        .expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let executed = Arc::new(AtomicBool::new(false));
    let executed_in_job = Arc::clone(&executed);
    let mut future =
        Box::pin(
            worker.enqueue_reply_job_result_for_test("cancelled_read", 0, move || {
                executed_in_job.store(true, Ordering::SeqCst);
                7usize
            }),
        );
    {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
    }
    drop(future);

    let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "barrier",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = barrier_tx.send(());
            }),
        )
        .expect("barrier enqueue");
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    barrier_rx.recv().expect("barrier finished");
    assert!(!executed.load(Ordering::SeqCst));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

#[test]
fn worker_shutdown_drains_queued_work_joins_and_rejects_new_jobs() {
    let worker =
        CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-shutdown").expect("cache worker");
    let (drain_tx, drain_rx) = mpsc::sync_channel(3);
    for index in 0..3 {
        let tx = drain_tx.clone();
        worker
            .try_enqueue_job(
                "queued",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = tx.send(index);
                }),
            )
            .expect("queued before shutdown");
    }
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::Drained
    );
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::AlreadyShutdown,
        "repeated shutdown must be idempotent"
    );
    let drained = (0..3)
        .map(|_| drain_rx.recv().expect("shutdown drained queued job"))
        .collect::<Vec<_>>();
    assert_eq!(drained, vec![0, 1, 2]);
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    assert_eq!(
        worker.flush_with_timeout(Duration::from_millis(50)),
        CacheFlushOutcome::Closed
    );
    assert_eq!(
        worker.try_enqueue(Box::new(|| {})),
        Err(CacheEnqueueError::Closed),
        "shutdown must reject new submissions"
    );
    assert_eq!(
        worker.try_enqueue_job(
            "post_shutdown",
            0,
            None,
            JobCancellation::Write,
            Box::new(|| {}),
        ),
        Err(CacheEnqueueError::Closed)
    );
    let closed_result =
        block_on_cache_future(
            worker.enqueue_reply_job_result_for_test("closed_read", 0, || 1usize),
        );
    assert_eq!(closed_result, Err(CacheReadError::WorkerUnavailable));
}

#[test]
fn concurrent_shutdown_calls_are_idempotent() {
    use std::sync::{Arc, Barrier, Condvar, Mutex};

    let worker = Arc::new(
        CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-shutdown-concurrent")
            .expect("cache worker"),
    );
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let start_barrier = Arc::new(Barrier::new(2));
    let handles = (0..2)
        .map(|_| {
            let worker = Arc::clone(&worker);
            let start_barrier = Arc::clone(&start_barrier);
            std::thread::spawn(move || {
                start_barrier.wait();
                worker.shutdown_with_timeout(Duration::from_secs(2))
            })
        })
        .collect::<Vec<_>>();
    std::thread::sleep(Duration::from_millis(20));
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    let outcomes = handles
        .into_iter()
        .map(|handle| handle.join().expect("shutdown thread"))
        .collect::<Vec<_>>();
    assert!(outcomes.contains(&CacheShutdownOutcome::Drained));
    assert!(outcomes.contains(&CacheShutdownOutcome::AlreadyShutdown));
}

#[test]
fn shutdown_unblocks_waiting_control_submission_with_closed() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker = Arc::new(
        CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-shutdown-control")
            .expect("cache worker"),
    );
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let (fill_tx, fill_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "fill",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = fill_tx.send(());
            }),
        )
        .expect("filler fills the queue");

    let (clear_ran_tx, clear_ran_rx) = mpsc::sync_channel(1);
    let mut clear_future = Box::pin(worker.enqueue_control_job(
        "clear_all",
        None,
        Box::new(move || {
            let _ = clear_ran_tx.send(());
        }),
    ));
    {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        assert!(
            matches!(clear_future.as_mut().poll(&mut cx), Poll::Pending),
            "control submission must wait while the queue is full"
        );
    }

    let shutdown_worker = Arc::clone(&worker);
    let shutdown_thread =
        std::thread::spawn(move || shutdown_worker.shutdown_with_timeout(Duration::from_secs(2)));
    assert_eq!(
        block_on_cache_future(clear_future),
        Err(CacheEnqueueError::Closed),
        "shutdown must unblock the waiting control submission"
    );
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    fill_rx.recv().expect("filler drained");
    assert_eq!(
        shutdown_thread.join().expect("shutdown thread"),
        CacheShutdownOutcome::Drained
    );
    assert!(
        clear_ran_rx.try_recv().is_err(),
        "closed control job must not run"
    );
}

#[test]
fn shutdown_times_out_promptly_when_blocked_and_later_drains() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker = CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-shutdown-timeout")
        .expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let start = Instant::now();
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_millis(50)),
        CacheShutdownOutcome::TimedOut
    );
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "shutdown timeout must return promptly"
    );
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_millis(50)),
        CacheShutdownOutcome::TimedOut,
        "a still blocked worker must time out again"
    );

    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::Drained
    );
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::AlreadyShutdown
    );
}

#[test]
fn panic_is_isolated_subsequent_writes_drain_and_shutdown_succeeds() {
    let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-panic-shutdown")
        .expect("cache worker");
    worker
        .try_enqueue_job(
            "panic",
            10,
            None,
            JobCancellation::Write,
            Box::new(|| panic!("boom")),
        )
        .expect("panicking job enqueue");
    let (write_tx, write_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "after_panic",
            10,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = write_tx.send(77usize);
            }),
        )
        .expect("queued write after panic");
    assert_eq!(write_rx.recv().expect("queued write drained"), 77);
    assert_eq!(
        worker.flush_with_timeout(Duration::from_secs(2)),
        CacheFlushOutcome::Flushed
    );
    assert_eq!(
        worker.shared.reserved_bytes_for_test(),
        0,
        "panicking and subsequent jobs must release their reservations"
    );
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::Drained
    );
    assert_eq!(
        worker.shared.reserved_bytes_for_test(),
        0,
        "panicking and subsequent jobs must release their reservations"
    );
}

#[test]
fn flush_drains_pending_writes_keeps_worker_open_and_times_out_when_blocked() {
    use std::sync::{Arc, Condvar, Mutex};

    let worker =
        CacheWorker::spawn_with_limits(8, 1000, "test-cache-worker-flush").expect("cache worker");
    let (done_tx, done_rx) = mpsc::sync_channel(3);
    for index in 0..3usize {
        let tx = done_tx.clone();
        worker
            .try_enqueue_job(
                "queued_write",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = tx.send(index);
                }),
            )
            .expect("queued write before flush");
    }
    assert_eq!(
        worker.flush_with_timeout(Duration::from_secs(2)),
        CacheFlushOutcome::Flushed
    );
    let drained = (0..3)
        .map(|_| {
            done_rx
                .try_recv()
                .expect("write drained before flush returned")
        })
        .collect::<Vec<_>>();
    assert_eq!(drained, vec![0, 1, 2]);

    let (after_tx, after_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "after_flush",
            10,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = after_tx.send(1usize);
            }),
        )
        .expect("flush must keep the worker open");
    assert_eq!(after_rx.recv().expect("write after flush ran"), 1);

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let start = Instant::now();
    assert_eq!(
        worker.flush_with_timeout(Duration::from_millis(50)),
        CacheFlushOutcome::TimedOut
    );
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "flush timeout must return promptly"
    );
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    assert_eq!(
        worker.flush_with_timeout(Duration::from_secs(2)),
        CacheFlushOutcome::Flushed
    );
    let (post_tx, post_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "post_timeout_flush",
            10,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = post_tx.send(2usize);
            }),
        )
        .expect("worker remains open after timed out flush");
    assert_eq!(post_rx.recv().expect("post-flush write ran"), 2);
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::Drained
    );
}

#[test]
fn flush_reports_worker_failure_when_barrier_reply_drops() {
    let worker = CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-flush-failed")
        .expect("cache worker");
    assert_eq!(
        worker.flush_with_barrier_for_test(Duration::from_secs(2), || panic!("barrier boom")),
        CacheFlushOutcome::WorkerFailed
    );
    assert_eq!(
        worker.flush_with_timeout(Duration::from_secs(2)),
        CacheFlushOutcome::Flushed,
        "worker must remain usable after a panicking barrier"
    );
    assert_eq!(
        worker.shutdown_with_timeout(Duration::from_secs(2)),
        CacheShutdownOutcome::Drained
    );
}

#[test]
fn stale_write_before_clear_all_is_skipped_after_invalidation() {
    use std::sync::{Arc, Condvar, Mutex};

    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-epoch-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = Arc::new(Mutex::new(MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    }));
    let worker =
        CacheWorker::spawn_with_limits(8, 1024, "test-cache-worker-epoch").expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");
    let stale_epoch = current_cache_epoch();

    // Admit a clear and a write captured before the clear while the worker
    // is still blocked. The worker must skip the now-stale write.
    let clear_cache = Arc::clone(&cache);
    let (cleared_tx, cleared_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "clear_all",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                clear_cache.lock().unwrap().clear_all().unwrap();
                let _ = cleared_tx.send(());
            }),
        )
        .expect("clear enqueue");
    let stale_cache = Arc::clone(&cache);
    worker
        .try_enqueue_job(
            "stale_write",
            0,
            Some(stale_epoch),
            JobCancellation::Write,
            Box::new(move || {
                let cache = stale_cache.lock().unwrap();
                let write = cache.db.begin_write().unwrap();
                {
                    let mut table = write.open_table(KLINE_TABLE).unwrap();
                    table.insert("stale", b"stale".as_slice()).unwrap();
                }
                write.commit().unwrap();
            }),
        )
        .expect("stale write enqueue before invalidation");

    let fresh_cache = Arc::clone(&cache);
    let (fresh_tx, fresh_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "fresh_write",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let cache = fresh_cache.lock().unwrap();
                let write = cache.db.begin_write().unwrap();
                {
                    let mut table = write.open_table(KLINE_TABLE).unwrap();
                    table.insert("fresh", b"fresh".as_slice()).unwrap();
                }
                write.commit().unwrap();
                let _ = fresh_tx.send(());
            }),
        )
        .expect("fresh write enqueue");
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    cleared_rx.recv().expect("cache cleared");
    assert!(current_cache_epoch() > stale_epoch);
    fresh_rx.recv().expect("fresh write ran");

    {
        let cache = cache.lock().unwrap();
        assert!(
            cache.read_value(KLINE_TABLE, "stale").unwrap().is_none(),
            "pre-invalidation write must be skipped"
        );
        assert!(
            cache.read_value(KLINE_TABLE, "fresh").unwrap().is_some(),
            "worker must continue executing after skipped write"
        );
    }
    drop(worker);
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn stale_epoch_write_is_rejected_upfront_without_reserving_bytes_or_queue_slots() {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let worker = CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-stale-upfront")
        .expect("cache worker");
    let stale_epoch = current_cache_epoch();
    let current_epoch = bump_cache_epoch();
    assert!(current_epoch > stale_epoch);

    let executed = Arc::new(AtomicBool::new(false));
    let executed_in_job = Arc::clone(&executed);
    let rejected = worker.try_enqueue_job(
        "stale_write",
        80,
        Some(stale_epoch),
        JobCancellation::Write,
        Box::new(move || {
            executed_in_job.store(true, Ordering::SeqCst);
        }),
    );
    assert_eq!(rejected, Err(CacheEnqueueError::StaleEpoch));
    assert_eq!(
        worker.shared.reserved_bytes_for_test(),
        0,
        "stale writes must not reserve payload bytes"
    );

    let (fresh_tx, fresh_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "fresh_write",
            80,
            Some(current_epoch),
            JobCancellation::Write,
            Box::new(move || {
                let _ = fresh_tx.send(());
            }),
        )
        .expect("stale rejection must not consume a queue slot or byte budget");
    fresh_rx.recv().expect("fresh write ran");
    let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
    worker
        .try_enqueue_job(
            "barrier",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = barrier_tx.send(());
            }),
        )
        .expect("barrier enqueue");
    barrier_rx.recv().expect("barrier ran");
    assert!(!executed.load(Ordering::SeqCst));
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
}

#[test]
fn control_clear_is_admitted_after_full_queue_of_stale_writes_drains() {
    use std::sync::{Arc, Condvar, Mutex};

    let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-cache-control-clear-{}-{}.redb",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let cache = Arc::new(Mutex::new(MarketDataCache {
        db: open_initialized_database(&path).unwrap(),
        path: path.clone(),
    }));
    let worker = CacheWorker::spawn_with_limits(2, 1024, "test-cache-worker-control-clear")
        .expect("cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_job(
            "blocker",
            0,
            None,
            JobCancellation::Write,
            Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }),
        )
        .expect("blocker enqueue");
    started_rx.recv().expect("blocker started");

    let stale_epoch = current_cache_epoch();
    let stale_executed = Arc::new(AtomicBool::new(false));
    for _ in 0..2 {
        let stale_executed_in_job = Arc::clone(&stale_executed);
        worker
            .try_enqueue_job(
                "stale_fill",
                10,
                Some(stale_epoch),
                JobCancellation::Write,
                Box::new(move || {
                    stale_executed_in_job.store(true, Ordering::SeqCst);
                }),
            )
            .expect("queue accepts stale write before invalidation");
    }
    assert_eq!(
        worker.try_enqueue_job(
            "overflow",
            10,
            Some(stale_epoch),
            JobCancellation::Write,
            Box::new(|| {}),
        ),
        Err(CacheEnqueueError::Full),
        "queue must be saturated before the clear is submitted"
    );
    assert_eq!(worker.shared.reserved_bytes_for_test(), 20);

    let current_epoch = bump_cache_epoch();
    assert!(current_epoch > stale_epoch);

    let clear_cache = Arc::clone(&cache);
    let (cleared_tx, cleared_rx) = mpsc::sync_channel(1);
    let mut clear_future = Box::pin(worker.enqueue_control_job(
        "clear_all",
        None,
        Box::new(move || {
            clear_cache.lock().unwrap().clear_all().unwrap();
            let _ = cleared_tx.send(());
        }),
    ));
    {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        assert!(
            matches!(clear_future.as_mut().poll(&mut cx), Poll::Pending),
            "clear must wait for queue space without failing"
        );
    }
    {
        let (lock, condvar) = &*gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    assert_eq!(
        block_on_cache_future(clear_future),
        Ok(()),
        "worker wakeup must admit the clear job"
    );
    cleared_rx.recv().expect("clear job ran");
    assert!(
        !stale_executed.load(Ordering::SeqCst),
        "stale queued writes must drain as no-ops"
    );
    assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    drop(worker);
    drop(cache);
    std::fs::remove_file(path).unwrap();
}

fn block_on_cache_future<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        std::thread::yield_now();
    }
}
