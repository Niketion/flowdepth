use data::chart::gex::{GexExpiryFilter, GexGammaSource, GexScenarioResolution, GexSignModel};
use exchange::{
    UnixMs,
    options::{OptionsUnderlying, RawOptionChainSnapshot, gex_monitor::GexProxyHistoryPoint},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

use super::fetch::OptionsChainKey;

const CACHE_SCHEMA: u32 = 1;
pub(super) const CACHE_FILENAME: &str = "gex_option_chain_v1.json";
pub const PERSISTENT_SAVE_DEBOUNCE_MS: u64 = 1_000;
const GEX_WRITER_QUEUE_CAPACITY: usize = 64;
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
    epoch: u64,
    revision: u64,
    path: PathBuf,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
}

impl PendingGexSave {
    pub(super) fn new(
        epoch: u64,
        revision: u64,
        path: PathBuf,
        snapshots: Vec<Arc<RawOptionChainSnapshot>>,
    ) -> Self {
        Self {
            epoch,
            revision,
            path,
            snapshots,
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn write_inner(&self) -> std::io::Result<()> {
        submit_save_sync(
            self.epoch,
            self.revision,
            self.path.clone(),
            self.snapshots.clone(),
        )
    }

    pub async fn write(self) -> std::io::Result<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let command = GexWriterCommand::Save {
            epoch: self.epoch,
            revision: self.revision,
            path: self.path,
            snapshots: self.snapshots,
            reply: SaveReply::Async(tx),
        };
        match gex_writer()?.try_send(command) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(_)) => {
                return Err(std::io::Error::other("GEX persistence queue is full"));
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                return Err(std::io::Error::other(
                    "GEX persistence worker is unavailable",
                ));
            }
        }
        match rx.await {
            Ok(result) => result.map_err(std::io::Error::other),
            Err(_) => Err(std::io::Error::other("GEX persistence worker failed")),
        }
    }
}

enum SaveReply {
    Async(tokio::sync::oneshot::Sender<Result<(), String>>),
    Sync(mpsc::SyncSender<Result<(), String>>),
}

impl SaveReply {
    fn send(self, result: Result<(), String>) {
        match self {
            Self::Async(sender) => {
                let _ = sender.send(result);
            }
            Self::Sync(sender) => {
                let _ = sender.send(result);
            }
        }
    }
}

enum GexWriterCommand {
    Save {
        epoch: u64,
        revision: u64,
        path: PathBuf,
        snapshots: Vec<Arc<RawOptionChainSnapshot>>,
        reply: SaveReply,
    },
    Invalidate {
        epoch: u64,
        path: PathBuf,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
}

#[derive(Default)]
struct PathWriterState {
    epoch: u64,
    written_revision: Option<u64>,
}

type PathStates = HashMap<PathBuf, PathWriterState>;

static GEX_WRITER: OnceLock<Result<mpsc::SyncSender<GexWriterCommand>, String>> = OnceLock::new();

fn gex_writer() -> std::io::Result<&'static mpsc::SyncSender<GexWriterCommand>> {
    GEX_WRITER
        .get_or_init(|| {
            let (sender, receiver) =
                mpsc::sync_channel::<GexWriterCommand>(GEX_WRITER_QUEUE_CAPACITY);
            std::thread::Builder::new()
                .name("flowsurface-gex-persistence".to_string())
                .spawn(move || writer_loop(receiver))
                .map(|_| sender)
                .map_err(|error| {
                    log::error!("GEX WriterSpawnFailed | error={error}");
                    error.to_string()
                })
        })
        .as_ref()
        .map_err(|error| std::io::Error::other(error.clone()))
}

fn writer_loop(receiver: mpsc::Receiver<GexWriterCommand>) {
    let mut states = PathStates::new();
    while let Ok(command) = receiver.recv() {
        match command {
            GexWriterCommand::Save {
                epoch,
                revision,
                path,
                snapshots,
                reply,
            } => {
                reply.send(write_save(&mut states, epoch, revision, &path, &snapshots));
            }
            GexWriterCommand::Invalidate { epoch, path, reply } => {
                let _ = reply.send(invalidate_path(&mut states, epoch, &path));
            }
        }
    }
}

fn submit_save_sync(
    epoch: u64,
    revision: u64,
    path: PathBuf,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
) -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    gex_writer()?
        .send(GexWriterCommand::Save {
            epoch,
            revision,
            path,
            snapshots,
            reply: SaveReply::Sync(tx),
        })
        .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
        .map_err(std::io::Error::other)
}

pub(super) fn invalidate_persistent_cache(epoch: u64, path: &Path) -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    gex_writer()?
        .send(GexWriterCommand::Invalidate {
            epoch,
            path: path.to_path_buf(),
            reply: tx,
        })
        .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
        .map_err(std::io::Error::other)
}

fn write_save(
    states: &mut PathStates,
    epoch: u64,
    revision: u64,
    path: &Path,
    snapshots: &[Arc<RawOptionChainSnapshot>],
) -> Result<(), String> {
    let state = states.entry(path.to_path_buf()).or_default();
    if epoch < state.epoch {
        log::info!(
            "GEX SaveSkipped | reason=stale_epoch path={} epoch={epoch} current_epoch={} revision={revision}",
            path.display(),
            state.epoch
        );
        return Ok(());
    }
    if epoch > state.epoch {
        state.epoch = epoch;
        state.written_revision = None;
    }
    if let Some(written) = state
        .written_revision
        .filter(|written| revision <= *written)
    {
        log::info!(
            "GEX SaveSkipped | reason=stale_revision path={} epoch={epoch} revision={revision} written={written}",
            path.display()
        );
        return Ok(());
    }
    if snapshots.is_empty() {
        remove_file_if_exists(path).map_err(|error| error.to_string())?;
    } else {
        save_persistent_snapshots(path, snapshots).map_err(|error| error.to_string())?;
    }
    state.written_revision = Some(revision);
    Ok(())
}

fn invalidate_path(states: &mut PathStates, epoch: u64, path: &Path) -> Result<(), String> {
    let state = states.entry(path.to_path_buf()).or_default();
    state.epoch = state.epoch.max(epoch);
    state.written_revision = None;
    remove_file_if_exists(path).map_err(|error| error.to_string())?;
    remove_temp_files(path);
    log::info!(
        "GEX PersistentInvalidated | path={} epoch={}",
        path.display(),
        state.epoch
    );
    Ok(())
}

fn remove_file_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_temp_files(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let prefix = format!("{file_name}.");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(&prefix) && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(CACHE_FILENAME);
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary =
        path.with_file_name(format!("{file_name}.{}.{sequence}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        remove_file_if_exists(path)?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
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
