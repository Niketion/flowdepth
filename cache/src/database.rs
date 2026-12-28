//! Persistent redb database storage for market-data cache datasets.

use super::CacheSlice;
use super::CacheStorageError;
use super::bump_cache_epoch;
use super::codec::{
    CACHE_SCHEMA, CacheableRecord, MAX_RECORDS_PER_BUCKET, StoredBucket, StoredCoverage,
    bubble_dataset_key, bucket_key, dataset_key, decode_checked, encode_checked,
    open_interest_dataset_key,
};
use super::coverage::{
    BUBBLE_TABLE, COVERAGE_TABLE, CacheKind, DERIVE_MAKER_TRADES_TABLE, GEX_HISTORY_TABLE,
    GEX_PROXY_HISTORY_TABLE, KLINE_TABLE, META_TABLE, OI_TABLE, TRADE_TABLE, add_bucket_starts,
    add_empty_buckets, bucket_for, coverage_gaps, coverage_intersections, merge_intervals,
    valid_intervals,
};
use data::chart::kline::BubbleVolumeSummary;
use exchange::{Kline, OpenInterest, TickerInfo, Timeframe, Trade, UnixMs};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, TableError};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const SCHEMA_KEY: &str = "market-data-cache-schema";

pub struct MarketDataCache {
    pub(super) db: Database,
    pub(super) path: PathBuf,
}

impl MarketDataCache {
    pub(super) fn open() -> Result<Self, String> {
        let path = data::data_path(Some("market_data/cache/market.redb"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "cannot create cache directory {}: {error}",
                    parent.display()
                )
            })?;
        }

        match open_initialized_database(&path) {
            Ok(db) => Ok(Self { db, path }),
            Err(first_error) => {
                if path.exists() {
                    quarantine_database(&path, &first_error)?;
                }
                let db = open_initialized_database(&path).map_err(|second_error| {
                    format!(
                        "cache recreation failed after {first_error}; second error: {second_error}"
                    )
                })?;
                Ok(Self { db, path })
            }
        }
    }

    pub fn read_klines(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<Kline> {
        let key = dataset_key(
            ticker_info,
            &format!("kline|timeframe_ms={}", timeframe.to_milliseconds()),
        );
        let timeframe_ms = timeframe.to_milliseconds();
        let record_from = from.saturating_sub(timeframe_ms.saturating_sub(1));
        let mut slice: CacheSlice<Kline> =
            self.read_records(CacheKind::Kline, &key, from, to_exclusive, record_from);

        // Coverage is not sufficient proof of a continuous candle series. A
        // partial/truncated response may have persisted coverage around a
        // missing candle. Turn every internal discontinuity back into a network
        // gap so the fetcher can repair it.
        let mut gaps = slice
            .gaps
            .iter()
            .map(|(gap_from, gap_to)| (gap_from.as_u64(), gap_to.as_u64()))
            .collect::<Vec<_>>();
        let gaps_before = gaps.len();
        if timeframe_ms > 0 {
            for pair in slice.records.windows(2) {
                let expected = pair[0].time.saturating_add(timeframe_ms);
                let next = pair[1].time;
                if next > expected {
                    let gap_from = expected.max(from);
                    let gap_to = next.min(to_exclusive);
                    if gap_from < gap_to {
                        gaps.push((gap_from.as_u64(), gap_to.as_u64()));
                    }
                }
            }
        }
        gaps = merge_intervals(gaps);
        if gaps.len() > gaps_before {
            log::warn!(
                "CACHE KlineIntegrityGap | key={} records={} detected_gaps={} range={}..{}",
                key,
                slice.records.len(),
                gaps.len().saturating_sub(gaps_before),
                from.as_u64(),
                to_exclusive.as_u64()
            );
        }
        slice.gaps = gaps
            .into_iter()
            .map(|(gap_from, gap_to)| (UnixMs::new(gap_from), UnixMs::new(gap_to)))
            .collect();
        slice
    }

    pub fn store_klines(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[Kline],
    ) {
        let key = dataset_key(
            ticker_info,
            &format!("kline|timeframe_ms={}", timeframe.to_milliseconds()),
        );
        self.store_records(CacheKind::Kline, &key, from, to_exclusive, records);
    }

    pub fn read_trades(
        &self,
        ticker_info: TickerInfo,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<Trade> {
        let key = dataset_key(ticker_info, "trade");
        self.read_records(CacheKind::Trade, &key, from, to_exclusive, from)
    }

    pub fn store_trades(
        &self,
        ticker_info: TickerInfo,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[Trade],
    ) {
        let key = dataset_key(ticker_info, "trade");
        self.store_records(CacheKind::Trade, &key, from, to_exclusive, records);
    }

    pub fn read_open_interest(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<OpenInterest> {
        let key = open_interest_dataset_key(ticker_info, timeframe);
        self.read_records(CacheKind::OpenInterest, &key, from, to_exclusive, from)
    }

    pub fn store_open_interest(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[OpenInterest],
    ) {
        let key = open_interest_dataset_key(ticker_info, timeframe);
        self.store_records(CacheKind::OpenInterest, &key, from, to_exclusive, records);
    }

    pub fn read_bubble_summaries(
        &self,
        ticker_info: TickerInfo,
        timeframe_ms: u64,
        price_step_units: i64,
        max_candidates_per_candle: usize,
        cluster_window_ms: u32,
        cluster_price_ticks: u32,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<BubbleVolumeSummary> {
        let key = bubble_dataset_key(
            ticker_info,
            timeframe_ms,
            price_step_units,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
        );
        let record_from = from.saturating_sub(timeframe_ms.saturating_sub(1));
        self.read_records(
            CacheKind::BubbleSummary,
            &key,
            from,
            to_exclusive,
            record_from,
        )
    }

    pub fn store_bubble_summaries(
        &self,
        ticker_info: TickerInfo,
        timeframe_ms: u64,
        price_step_units: i64,
        max_candidates_per_candle: usize,
        cluster_window_ms: u32,
        cluster_price_ticks: u32,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[BubbleVolumeSummary],
    ) {
        let key = bubble_dataset_key(
            ticker_info,
            timeframe_ms,
            price_step_units,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
        );
        self.store_records(CacheKind::BubbleSummary, &key, from, to_exclusive, records);
    }

    /// Removes every persisted market-data record while keeping the database
    /// open and its schema metadata intact.
    pub(super) fn clear_all(&self) -> Result<(), String> {
        let result = self.clear_all_inner();
        if result.is_ok() {
            bump_cache_epoch();
        }
        result
    }

    fn clear_all_inner(&self) -> Result<(), String> {
        let write = self.db.begin_write().map_err(|error| error.to_string())?;

        for definition in [
            COVERAGE_TABLE,
            KLINE_TABLE,
            TRADE_TABLE,
            OI_TABLE,
            BUBBLE_TABLE,
            GEX_HISTORY_TABLE,
            GEX_PROXY_HISTORY_TABLE,
            DERIVE_MAKER_TRADES_TABLE,
        ] {
            let mut table = write
                .open_table(definition)
                .map_err(|error| error.to_string())?;
            table
                .retain(|_, _| false)
                .map_err(|error| error.to_string())?;
        }

        write.commit().map_err(|error| error.to_string())?;
        log::warn!("CACHE Cleared | path={}", self.path.display());
        Ok(())
    }

    fn read_records<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: UnixMs,
        to_exclusive: UnixMs,
        record_from: UnixMs,
    ) -> CacheSlice<T> {
        if from >= to_exclusive {
            return CacheSlice::miss(from, to_exclusive);
        }

        let coverage_blob = match self.read_value(COVERAGE_TABLE, dataset_key) {
            Ok(Some(blob)) => blob,
            Ok(None) => return CacheSlice::miss(from, to_exclusive),
            Err(error) => {
                log::error!(
                    "CACHE Read Error | dataset={} key={} error={error}",
                    kind.label(),
                    dataset_key
                );
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let coverage = match decode_checked::<StoredCoverage>(&coverage_blob) {
            Ok(coverage)
                if coverage.schema == CACHE_SCHEMA
                    && coverage.dataset_key == dataset_key
                    && valid_intervals(&coverage.intervals) =>
            {
                coverage
            }
            Ok(_) | Err(_) => {
                self.invalidate(kind, dataset_key, None, "invalid coverage record");
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let from_u64 = from.as_u64();
        let to_u64 = to_exclusive.as_u64();
        let intersections = coverage_intersections(&coverage.intervals, from_u64, to_u64);
        let gaps_u64 = coverage_gaps(&coverage.intervals, from_u64, to_u64);
        if intersections.is_empty() {
            return CacheSlice::miss(from, to_exclusive);
        }

        let mut required_buckets = BTreeSet::new();
        for (covered_from, covered_to) in &intersections {
            add_bucket_starts(kind, &mut required_buckets, *covered_from, *covered_to);
        }
        let mut optional_buckets = BTreeSet::new();
        if record_from < from {
            add_bucket_starts(
                kind,
                &mut optional_buckets,
                record_from.as_u64(),
                from.as_u64(),
            );
            optional_buckets.retain(|bucket| !required_buckets.contains(bucket));
        }

        let bucket_specs = required_buckets
            .iter()
            .map(|bucket| (*bucket, true))
            .chain(optional_buckets.iter().map(|bucket| (*bucket, false)))
            .collect::<Vec<_>>();
        let bucket_keys = bucket_specs
            .iter()
            .map(|(bucket, _)| bucket_key(dataset_key, *bucket))
            .collect::<Vec<_>>();
        let bucket_blobs = match self.read_values(kind.table(), &bucket_keys) {
            Ok(blobs) => blobs,
            Err(error) => {
                log::error!(
                    "CACHE Read Error | dataset={} key={} error={error}",
                    kind.label(),
                    dataset_key
                );
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let mut records = Vec::new();
        for (((bucket_start, required), key), blob) in
            bucket_specs.into_iter().zip(bucket_keys).zip(bucket_blobs)
        {
            let blob = match blob {
                Some(blob) => blob,
                None if !required => continue,
                None => {
                    self.invalidate(kind, dataset_key, Some(&key), "missing covered bucket");
                    return CacheSlice::miss(from, to_exclusive);
                }
            };

            let bucket = match decode_checked::<StoredBucket<T>>(&blob) {
                Ok(bucket)
                    if bucket.schema == CACHE_SCHEMA
                        && bucket.dataset_key == dataset_key
                        && bucket.bucket_start == bucket_start
                        && bucket.records.len() <= MAX_RECORDS_PER_BUCKET
                        && bucket.records.iter().all(|record| {
                            record.is_semantically_valid()
                                && bucket_for(kind, record.timestamp().as_u64()) == bucket_start
                        }) =>
                {
                    bucket
                }
                Ok(_) | Err(_) => {
                    self.invalidate(kind, dataset_key, Some(&key), "invalid data bucket");
                    return CacheSlice::miss(from, to_exclusive);
                }
            };
            records.extend(bucket.records);
        }

        records.retain(|record| {
            let time = record.timestamp();
            time >= record_from && time < to_exclusive
        });
        records = T::normalize(records);
        let gaps = gaps_u64
            .into_iter()
            .map(|(gap_from, gap_to)| (UnixMs::new(gap_from), UnixMs::new(gap_to)))
            .collect::<Vec<_>>();

        log::info!(
            "CACHE {} | dataset={} key={} records={} gaps={}",
            if gaps.is_empty() { "Hit" } else { "Partial" },
            kind.label(),
            dataset_key,
            records.len(),
            gaps.len()
        );

        CacheSlice { records, gaps }
    }

    fn store_records<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[T],
    ) {
        if from >= to_exclusive {
            return;
        }
        // An empty response is not durable evidence that a range is genuinely
        // empty: it can mean a future request, a reconnect race, exchange lag or
        // a partial API failure. Keep negative coverage short-lived in memory
        // instead of poisoning the persistent cache across restarts.
        if records.is_empty() {
            log::debug!(
                "CACHE Write Skipped | dataset={} key={} range={}..{} reason=empty_unverified",
                kind.label(),
                dataset_key,
                from.as_u64(),
                to_exclusive.as_u64()
            );
            return;
        }
        if records.iter().any(|record| !record.is_semantically_valid()) {
            log::warn!(
                "CACHE Write Rejected | dataset={} key={} reason=invalid_source_record",
                kind.label(),
                dataset_key
            );
            return;
        }

        if let Err(error) = self.store_records_inner(
            kind,
            dataset_key,
            from.as_u64(),
            to_exclusive.as_u64(),
            records,
        ) {
            log::error!(
                "CACHE Write Error | dataset={} key={} records={} error={error}",
                kind.label(),
                dataset_key,
                records.len()
            );
        }
    }

    fn store_records_inner<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: u64,
        to_exclusive: u64,
        records: &[T],
    ) -> Result<(), String> {
        let mut records_by_bucket: BTreeMap<u64, Vec<T>> = BTreeMap::new();
        add_empty_buckets(kind, &mut records_by_bucket, from, to_exclusive);
        for record in records {
            records_by_bucket
                .entry(bucket_for(kind, record.timestamp().as_u64()))
                .or_default()
                .push(record.clone());
        }

        let write = self.db.begin_write().map_err(|error| error.to_string())?;
        {
            let mut table = write
                .open_table(kind.table())
                .map_err(|error| error.to_string())?;
            for (bucket_start, new_records) in records_by_bucket {
                let key = bucket_key(dataset_key, bucket_start);
                let existing_blob = {
                    table
                        .get(key.as_str())
                        .map_err(|error| error.to_string())?
                        .map(|value| value.value().to_vec())
                };
                let mut merged = existing_blob
                    .and_then(|blob| decode_checked::<StoredBucket<T>>(&blob).ok())
                    .filter(|bucket| {
                        bucket.schema == CACHE_SCHEMA
                            && bucket.dataset_key == dataset_key
                            && bucket.bucket_start == bucket_start
                            && bucket.records.len() <= MAX_RECORDS_PER_BUCKET
                            && bucket.records.iter().all(|record| {
                                record.is_semantically_valid()
                                    && bucket_for(kind, record.timestamp().as_u64()) == bucket_start
                            })
                    })
                    .map_or_else(Vec::new, |bucket| bucket.records);
                merged.extend(new_records);
                merged = T::normalize(merged);
                if merged.len() > MAX_RECORDS_PER_BUCKET {
                    return Err(format!(
                        "bucket {bucket_start} exceeds {MAX_RECORDS_PER_BUCKET} records"
                    ));
                }
                let encoded = encode_checked(&StoredBucket {
                    schema: CACHE_SCHEMA,
                    dataset_key: dataset_key.to_string(),
                    bucket_start,
                    records: merged,
                })?;
                table
                    .insert(key.as_str(), encoded.as_slice())
                    .map_err(|error| error.to_string())?;
            }
        }

        {
            let mut coverage_table = write
                .open_table(COVERAGE_TABLE)
                .map_err(|error| error.to_string())?;
            let existing_blob = {
                coverage_table
                    .get(dataset_key)
                    .map_err(|error| error.to_string())?
                    .map(|value| value.value().to_vec())
            };
            let mut intervals = existing_blob
                .and_then(|blob| decode_checked::<StoredCoverage>(&blob).ok())
                .filter(|coverage| {
                    coverage.schema == CACHE_SCHEMA
                        && coverage.dataset_key == dataset_key
                        && valid_intervals(&coverage.intervals)
                })
                .map_or_else(Vec::new, |coverage| coverage.intervals);
            intervals.push((from, to_exclusive));
            intervals = merge_intervals(intervals);
            let encoded = encode_checked(&StoredCoverage {
                schema: CACHE_SCHEMA,
                dataset_key: dataset_key.to_string(),
                intervals,
            })?;
            coverage_table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| error.to_string())?;
        }

        write.commit().map_err(|error| error.to_string())?;
        log::debug!(
            "CACHE Stored | dataset={} key={} range={}..{} records={}",
            kind.label(),
            dataset_key,
            from,
            to_exclusive,
            records.len()
        );
        Ok(())
    }

    pub(super) fn read_value(
        &self,
        definition: TableDefinition<'static, &'static str, &'static [u8]>,
        key: &str,
    ) -> Result<Option<Vec<u8>>, CacheStorageError> {
        let read = self
            .db
            .begin_read()
            .map_err(|error| CacheStorageError::new("read_value/begin_read", error.to_string()))?;
        let table = match read.open_table(definition) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(None),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_value/open_table",
                    error.to_string(),
                ));
            }
        };
        let value = table
            .get(key)
            .map_err(|error| CacheStorageError::new("read_value/get", error.to_string()))?;
        Ok(value.map(|guard| guard.value().to_vec()))
    }

    fn read_values(
        &self,
        definition: TableDefinition<'static, &'static str, &'static [u8]>,
        keys: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>, CacheStorageError> {
        let read = self
            .db
            .begin_read()
            .map_err(|error| CacheStorageError::new("read_values/begin_read", error.to_string()))?;
        let table = match read.open_table(definition) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(vec![None; keys.len()]),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_values/open_table",
                    error.to_string(),
                ));
            }
        };
        let mut values = Vec::with_capacity(keys.len());
        for key in keys {
            let value = table
                .get(key.as_str())
                .map_err(|error| CacheStorageError::new("read_values/get", error.to_string()))?;
            values.push(value.map(|guard| guard.value().to_vec()));
        }
        Ok(values)
    }

    fn invalidate(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        bucket_key: Option<&str>,
        reason: &str,
    ) {
        let result = (|| -> Result<(), String> {
            let write = self.db.begin_write().map_err(|error| error.to_string())?;
            if let Some(bucket_key) = bucket_key {
                let mut table = write
                    .open_table(kind.table())
                    .map_err(|error| error.to_string())?;
                let removed = table
                    .remove(bucket_key)
                    .map_err(|error| error.to_string())?;
                drop(removed);
            }
            {
                let mut coverage = write
                    .open_table(COVERAGE_TABLE)
                    .map_err(|error| error.to_string())?;
                let removed = coverage
                    .remove(dataset_key)
                    .map_err(|error| error.to_string())?;
                drop(removed);
            }
            write.commit().map_err(|error| error.to_string())
        })();

        match result {
            Ok(()) => log::warn!(
                "CACHE Invalidated | dataset={} key={} reason={reason}",
                kind.label(),
                dataset_key
            ),
            Err(error) => log::error!(
                "CACHE Invalidation Error | dataset={} key={} reason={reason} error={error}",
                kind.label(),
                dataset_key
            ),
        }
    }
}

pub(super) fn open_initialized_database(path: &Path) -> Result<Database, String> {
    let db = Database::create(path).map_err(|error| error.to_string())?;
    let write = db.begin_write().map_err(|error| error.to_string())?;
    {
        let mut meta = write
            .open_table(META_TABLE)
            .map_err(|error| error.to_string())?;
        let existing_schema = {
            meta.get(SCHEMA_KEY)
                .map_err(|error| error.to_string())?
                .map(|value| value.value())
        };
        if let Some(existing_schema) = existing_schema {
            if existing_schema != CACHE_SCHEMA {
                return Err(format!(
                    "unsupported cache schema {existing_schema}, expected {CACHE_SCHEMA}"
                ));
            }
        } else {
            meta.insert(SCHEMA_KEY, &CACHE_SCHEMA)
                .map_err(|error| error.to_string())?;
        }
    }
    // Opening all tables here validates their persisted definitions before the
    // cache is considered usable.
    {
        let _ = write
            .open_table(COVERAGE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(KLINE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(TRADE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(OI_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(BUBBLE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(GEX_HISTORY_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(GEX_PROXY_HISTORY_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(DERIVE_MAKER_TRADES_TABLE)
            .map_err(|error| error.to_string())?;
    }
    write.commit().map_err(|error| error.to_string())?;
    Ok(db)
}

fn quarantine_database(path: &Path, cause: &str) -> Result<(), String> {
    let timestamp = UnixMs::now().as_u64();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("market.redb");
    let quarantine = path.with_file_name(format!("{file_name}.corrupt-{timestamp}"));
    match std::fs::rename(path, &quarantine) {
        Ok(()) => {
            log::warn!(
                "CACHE Database Quarantined | path={} quarantine={} cause={cause}",
                path.display(),
                quarantine.display()
            );
            Ok(())
        }
        Err(rename_error) => {
            std::fs::remove_file(path).map_err(|remove_error| {
                format!(
                    "cannot quarantine invalid cache ({rename_error}) or remove it ({remove_error})"
                )
            })?;
            log::warn!(
                "CACHE Database Removed | path={} cause={cause} rename_error={rename_error}",
                path.display()
            );
            Ok(())
        }
    }
}
