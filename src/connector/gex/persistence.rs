use data::chart::gex::{GexExpiryFilter, GexGammaSource, GexScenarioResolution, GexSignModel};
use exchange::{
    UnixMs,
    options::{OptionsUnderlying, RawOptionChainSnapshot, gex_monitor::GexProxyHistoryPoint},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use super::fetch::OptionsChainKey;

const CACHE_SCHEMA: u32 = 1;
pub(super) const CACHE_FILENAME: &str = "gex_option_chain_v1.json";
pub const PERSISTENT_SAVE_DEBOUNCE_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct DerivedGexSeriesKey {
    pub chain: OptionsChainKey,
    pub model: GexSignModel,
    pub expiry: GexExpiryFilter,
    pub min_oi_bits: u64,
    pub min_gex_bits: u64,
    pub gamma_source: GexGammaSource,
    pub scenario_resolution: GexScenarioResolution,
}

pub fn series_cache_key(key: DerivedGexSeriesKey) -> String {
    format!(
        "gex|provider={:?}|underlying={:?}|model={:?}|expiry={:?}|min_oi={:016x}|min_gex={:016x}|gamma_source={:?}|scenario={:?}",
        key.chain.provider,
        key.chain.underlying,
        key.model,
        key.expiry,
        key.min_oi_bits,
        key.min_gex_bits,
        key.gamma_source,
        key.scenario_resolution,
    )
}

pub(super) fn proxy_cache_key(underlying: OptionsUnderlying) -> String {
    format!("source=gexmonitor|underlying={}", underlying.as_str())
}

pub(super) fn derive_cache_key(underlying: OptionsUnderlying) -> String {
    format!("source=derive|underlying={}", underlying.as_str())
}

pub(super) fn normalize_proxy_points(points: &mut Vec<GexProxyHistoryPoint>, now: UnixMs) {
    const RETENTION_WITH_MARGIN_MS: i64 = 24 * 60 * 60 * 1_000 + 10 * 60 * 1_000;
    const MAX_PROXY_RECORDS: usize = 320;
    let cutoff = i64::try_from(now.as_u64())
        .unwrap_or(i64::MAX)
        .saturating_sub(RETENTION_WITH_MARGIN_MS);
    points.retain(|point| point.is_semantically_valid() && point.observed_at >= cutoff);
    points.sort_by_key(|point| point.observed_at);
    points.dedup_by_key(|point| point.observed_at);
    if points.len() > MAX_PROXY_RECORDS {
        points.drain(..points.len() - MAX_PROXY_RECORDS);
    }
}

pub(super) fn legacy_series_cache_key(key: DerivedGexSeriesKey) -> String {
    format!(
        "gex|provider={:?}|underlying={:?}|model={:?}|expiry={:?}|min_oi={:016x}|min_gex={:016x}",
        key.chain.provider,
        key.chain.underlying,
        key.model,
        key.expiry,
        key.min_oi_bits,
        key.min_gex_bits,
    )
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredCache {
    schema: u32,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
}

#[derive(Debug, Clone)]
pub struct PendingGexSave {
    revision: u64,
    path: PathBuf,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
}

impl PendingGexSave {
    pub(super) fn new(
        revision: u64,
        path: PathBuf,
        snapshots: Vec<Arc<RawOptionChainSnapshot>>,
    ) -> Self {
        Self {
            revision,
            path,
            snapshots,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn write_inner(&self) -> std::io::Result<()> {
        save_persistent_snapshots(&self.path, &self.snapshots)
    }

    pub async fn write(self) -> std::io::Result<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(self.write_inner());
        });
        rx.await
            .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(temporary, path)
}

pub(super) fn load_persistent_snapshots(path: &Path) -> Vec<Arc<RawOptionChainSnapshot>> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(stored) = serde_json::from_slice::<StoredCache>(&bytes) else {
        log::warn!("GEX persistent snapshot is corrupt; ignoring it");
        return Vec::new();
    };
    if stored.schema != CACHE_SCHEMA {
        return Vec::new();
    }
    stored.snapshots
}

fn save_persistent_snapshots(
    path: &Path,
    snapshots: &[Arc<RawOptionChainSnapshot>],
) -> std::io::Result<()> {
    let stored = StoredCache {
        schema: CACHE_SCHEMA,
        snapshots: snapshots.to_vec(),
    };
    let bytes = serde_json::to_vec(&stored).map_err(std::io::Error::other)?;
    atomic_write(path, &bytes)
}
