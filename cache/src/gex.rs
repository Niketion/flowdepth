//! GEX and Derive dataset storage on top of the persistent cache database.

use super::CacheStorageError;
use super::codec::{
    CACHE_SCHEMA, HOURLY_BUCKET_MS, LegacyGexSnapshotV1, StoredBucket, decode_checked,
    encode_checked, gex_bucket_from_legacy, merge_gex_bucket_records,
    normalize_derive_maker_trades, normalize_gex_proxy_history, validate_record_identity,
};
use super::coverage::{DERIVE_MAKER_TRADES_TABLE, GEX_HISTORY_TABLE, GEX_PROXY_HISTORY_TABLE};
use super::database::MarketDataCache;
use super::error::CacheRecord;
use data::chart::gex::GexSnapshot;
use exchange::{
    UnixMs,
    options::{derive::DeriveMakerTrade, gex_monitor::GexProxyHistoryPoint},
};
use redb::{ReadableDatabase, ReadableTable, TableError};

#[derive(Debug, Clone, Default)]
pub struct GexHistoryCacheRead {
    pub snapshots: Vec<GexSnapshot>,
    pub buckets_requested: usize,
    pub buckets_found: usize,
    pub decoded: usize,
    pub valid: usize,
    pub discarded: usize,
    pub deduplicated: usize,
    pub corrupt_buckets: usize,
}

impl MarketDataCache {
    #[cfg(test)]
    pub(super) fn read_gex_history(
        &self,
        dataset_key: &str,
        from: UnixMs,
        to: UnixMs,
    ) -> Vec<GexSnapshot> {
        self.read_gex_history_detailed(dataset_key, from, to)
            .expect("read gex history")
            .snapshots
    }

    pub fn read_gex_history_detailed(
        &self,
        dataset_key: &str,
        from: UnixMs,
        to: UnixMs,
    ) -> Result<GexHistoryCacheRead, CacheStorageError> {
        let mut report = GexHistoryCacheRead {
            buckets_requested: ((to.saturating_diff(from) / HOURLY_BUCKET_MS) + 1) as usize,
            ..GexHistoryCacheRead::default()
        };
        let read = self.db.begin_read().map_err(|error| {
            CacheStorageError::new("read_gex_history_detailed/begin_read", error.to_string())
        })?;
        let table = match read.open_table(GEX_HISTORY_TABLE) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(report),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_gex_history_detailed/open_table",
                    error.to_string(),
                ));
            }
        };
        let prefix = format!("{dataset_key}|");
        let iter = table.iter().map_err(|error| {
            CacheStorageError::new("read_gex_history_detailed/iter", error.to_string())
        })?;
        for entry in iter {
            let entry = entry.map_err(|error| {
                CacheStorageError::new("read_gex_history_detailed/entry", error.to_string())
            })?;
            let key = entry.0.value();
            if !key.starts_with(&prefix) {
                continue;
            }
            let Some(key_bucket_start) = key
                .rsplit('|')
                .next()
                .and_then(|value| value.parse::<u64>().ok())
            else {
                continue;
            };
            if key_bucket_start > to.as_u64()
                || key_bucket_start.saturating_add(HOURLY_BUCKET_MS) < from.as_u64()
            {
                continue;
            }
            report.buckets_found += 1;
            let bucket = match decode_checked::<StoredBucket<GexSnapshot>>(entry.1.value()) {
                Ok(bucket) => bucket,
                Err(_) => {
                    match decode_checked::<StoredBucket<LegacyGexSnapshotV1>>(entry.1.value()) {
                        Ok(legacy) => gex_bucket_from_legacy(legacy),
                        Err(_) => {
                            report.corrupt_buckets += 1;
                            log::debug!(
                                "CACHE GexBucketIgnored | key={key} reason=decode_or_checksum"
                            );
                            continue;
                        }
                    }
                }
            };
            if bucket.schema != CACHE_SCHEMA
                || bucket.dataset_key != dataset_key
                || bucket.bucket_start != key_bucket_start
            {
                report.discarded += bucket.records.len();
                continue;
            }
            report.decoded += bucket.records.len();
            for snapshot in bucket.records {
                if snapshot.observed_at >= from
                    && snapshot.observed_at <= to
                    && snapshot.is_semantically_valid()
                {
                    report.snapshots.push(snapshot);
                    report.valid += 1;
                } else {
                    report.discarded += 1;
                }
            }
        }
        report
            .snapshots
            .sort_by_key(|snapshot| snapshot.observed_at);
        let before = report.snapshots.len();
        report
            .snapshots
            .dedup_by_key(|snapshot| snapshot.observed_at);
        report.deduplicated = before.saturating_sub(report.snapshots.len());
        Ok(report)
    }

    pub fn store_gex_snapshot(
        &self,
        dataset_key: &str,
        snapshot: &GexSnapshot,
    ) -> Result<(), CacheStorageError> {
        if !snapshot.is_semantically_valid() {
            return Ok(());
        }
        let bucket_start = snapshot.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
        let key = format!("{dataset_key}|{bucket_start:020}");
        let existing = self.read_value(GEX_HISTORY_TABLE, &key);
        let records = merge_gex_bucket_records(dataset_key, bucket_start, existing, snapshot)?;
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_gex_snapshot/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_gex_snapshot/begin_write", error.to_string())
        })?;
        {
            let mut table = write.open_table(GEX_HISTORY_TABLE).map_err(|error| {
                CacheStorageError::new("store_gex_snapshot/open_table", error.to_string())
            })?;
            table
                .insert(key.as_str(), encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_gex_snapshot/insert", error.to_string())
                })?;
            let cutoff = snapshot
                .observed_at
                .as_u64()
                .saturating_sub(24 * 60 * 60 * 1_000);
            let prefix = format!("{dataset_key}|");
            table
                .retain(|stored_key, _| {
                    if !stored_key.starts_with(&prefix) {
                        return true;
                    }
                    stored_key
                        .rsplit('|')
                        .next()
                        .and_then(|value| value.parse::<u64>().ok())
                        .is_none_or(|start| start + HOURLY_BUCKET_MS >= cutoff)
                })
                .map_err(|error| {
                    CacheStorageError::new("store_gex_snapshot/retain", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_gex_snapshot/commit", error.to_string())
        })?;
        Ok(())
    }

    pub fn read_gex_proxy_history(
        &self,
        dataset_key: &str,
    ) -> Result<CacheRecord<Vec<GexProxyHistoryPoint>>, CacheStorageError> {
        let Some(blob) = self.read_value(GEX_PROXY_HISTORY_TABLE, dataset_key)? else {
            return Ok(CacheRecord::Missing);
        };
        let bucket = match decode_checked::<StoredBucket<GexProxyHistoryPoint>>(&blob) {
            Ok(bucket) => bucket,
            Err(error) => {
                return Ok(CacheRecord::Invalid {
                    kind: error.invalid_kind(),
                });
            }
        };
        if let Err(kind) = validate_record_identity(
            bucket.schema,
            &bucket.dataset_key,
            dataset_key,
            bucket.bucket_start,
            0,
        ) {
            return Ok(CacheRecord::Invalid { kind });
        }
        Ok(CacheRecord::Found(normalize_gex_proxy_history(
            bucket.records,
            i64::try_from(UnixMs::now().as_u64()).unwrap_or(i64::MAX),
        )))
    }

    pub fn store_gex_proxy_history(
        &self,
        dataset_key: &str,
        records: &[GexProxyHistoryPoint],
        now_ms: i64,
    ) -> Result<(), CacheStorageError> {
        let records = normalize_gex_proxy_history(records.to_vec(), now_ms);
        if records.is_empty() {
            return Ok(());
        }
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start: 0,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_gex_proxy_history/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_gex_proxy_history/begin_write", error.to_string())
        })?;
        {
            let mut table = write.open_table(GEX_PROXY_HISTORY_TABLE).map_err(|error| {
                CacheStorageError::new("store_gex_proxy_history/open_table", error.to_string())
            })?;
            table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_gex_proxy_history/insert", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_gex_proxy_history/commit", error.to_string())
        })?;
        Ok(())
    }

    pub fn read_derive_maker_trades(
        &self,
        dataset_key: &str,
    ) -> Result<CacheRecord<Vec<DeriveMakerTrade>>, CacheStorageError> {
        let Some(blob) = self.read_value(DERIVE_MAKER_TRADES_TABLE, dataset_key)? else {
            return Ok(CacheRecord::Missing);
        };
        let bucket = match decode_checked::<StoredBucket<DeriveMakerTrade>>(&blob) {
            Ok(bucket) => bucket,
            Err(error) => {
                return Ok(CacheRecord::Invalid {
                    kind: error.invalid_kind(),
                });
            }
        };
        if let Err(kind) = validate_record_identity(
            bucket.schema,
            &bucket.dataset_key,
            dataset_key,
            bucket.bucket_start,
            0,
        ) {
            return Ok(CacheRecord::Invalid { kind });
        }
        Ok(CacheRecord::Found(normalize_derive_maker_trades(
            bucket.records,
            UnixMs::now(),
        )))
    }

    pub fn store_derive_maker_trades(
        &self,
        dataset_key: &str,
        records: &[DeriveMakerTrade],
        now: UnixMs,
    ) -> Result<(), CacheStorageError> {
        let records = normalize_derive_maker_trades(records.to_vec(), now);
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start: 0,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_derive_maker_trades/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_derive_maker_trades/begin_write", error.to_string())
        })?;
        {
            let mut table = write
                .open_table(DERIVE_MAKER_TRADES_TABLE)
                .map_err(|error| {
                    CacheStorageError::new(
                        "store_derive_maker_trades/open_table",
                        error.to_string(),
                    )
                })?;
            table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_derive_maker_trades/insert", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_derive_maker_trades/commit", error.to_string())
        })?;
        Ok(())
    }
}
