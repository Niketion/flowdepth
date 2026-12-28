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
    panic::AssertUnwindSafe,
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
pub(crate) const PERSISTENT_SAVE_DEBOUNCE_MS: u64 = 1_000;
pub(super) const GEX_WRITER_QUEUE_CAPACITY: usize = 64;
const GEX_WRITER_CONTROL_WAITERS: usize = 8;
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static NEXT_PERSISTENCE_OWNER: AtomicU64 = AtomicU64::new(1);
static NEXT_PERSISTENCE_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_persistence_owner() -> u64 {
    NEXT_PERSISTENCE_OWNER.fetch_add(1, Ordering::AcqRel)
}

pub(super) fn next_persistence_epoch() -> u64 {
    NEXT_PERSISTENCE_EPOCH.fetch_add(1, Ordering::AcqRel)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct DerivedGexSeriesKey {
    pub(crate) chain: OptionsChainKey,
    pub(crate) model: GexSignModel,
    pub(crate) expiry: GexExpiryFilter,
    pub(crate) min_oi_bits: u64,
    pub(crate) min_gex_bits: u64,
    pub(crate) gamma_source: GexGammaSource,
    pub(crate) scenario_resolution: GexScenarioResolution,
}

pub(crate) fn series_cache_key(key: DerivedGexSeriesKey) -> String {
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
    owner_id: u64,
    epoch: u64,
    revision: u64,
    path: PathBuf,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
}

impl PendingGexSave {
    pub(super) fn new(
        owner_id: u64,
        epoch: u64,
        revision: u64,
        path: PathBuf,
        snapshots: Vec<Arc<RawOptionChainSnapshot>>,
    ) -> Self {
        Self {
            owner_id,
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
            self.owner_id,
            self.epoch,
            self.revision,
            self.path.clone(),
            self.snapshots.clone(),
        )
    }

    pub async fn write(self) -> std::io::Result<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let command = GexWriterCommand::Save {
            owner_id: self.owner_id,
            epoch: self.epoch,
            revision: self.revision,
            path: self.path,
            snapshots: self.snapshots,
            reply: CommandReply::Async(tx),
        };
        match gex_writer()?.sender.try_send(command) {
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

#[derive(Debug, Clone)]
pub struct PendingGexInvalidation {
    owner_id: u64,
    epoch: u64,
    path: PathBuf,
}

impl PendingGexInvalidation {
    pub(super) fn new(owner_id: u64, epoch: u64, path: PathBuf) -> Self {
        Self {
            owner_id,
            epoch,
            path,
        }
    }

    #[cfg(test)]
    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg(test)]
    pub(super) fn write_inner(&self) -> std::io::Result<()> {
        submit_invalidate_sync(self.owner_id, self.epoch, self.path.clone())
    }

    pub async fn write(self) -> std::io::Result<()> {
        gex_writer()?
            .invalidate(self.owner_id, self.epoch, self.path)
            .await
    }
}

enum CommandReply {
    Async(tokio::sync::oneshot::Sender<Result<(), String>>),
    Sync(mpsc::SyncSender<Result<(), String>>),
}

impl CommandReply {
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
        owner_id: u64,
        epoch: u64,
        revision: u64,
        path: PathBuf,
        snapshots: Vec<Arc<RawOptionChainSnapshot>>,
        reply: CommandReply,
    },
    Invalidate {
        owner_id: u64,
        epoch: u64,
        path: PathBuf,
        reply: CommandReply,
    },
    Drain {
        reply: CommandReply,
    },
}

#[derive(Default)]
struct PathWriterState {
    owner_id: u64,
    epoch: u64,
    written_revision: Option<u64>,
}

type PathStates = HashMap<PathBuf, PathWriterState>;

struct GexWriterShared {
    /// Wakes control submissions waiting for a queue slot when the writer pops or finishes a job.
    queue_space: tokio::sync::Notify,
    /// Bounds the number of control submissions that wait for queue space at once.
    control_waiters: tokio::sync::Semaphore,
}

struct GexWriterHandle {
    sender: mpsc::SyncSender<GexWriterCommand>,
    shared: Arc<GexWriterShared>,
}

impl GexWriterHandle {
    async fn invalidate(&self, owner_id: u64, epoch: u64, path: PathBuf) -> std::io::Result<()> {
        let _waiter = self
            .shared
            .control_waiters
            .acquire()
            .await
            .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
        loop {
            let notified = self.shared.queue_space.notified();
            tokio::pin!(notified);
            let _ = notified.as_mut().enable();
            let (tx, rx) = tokio::sync::oneshot::channel();
            let command = GexWriterCommand::Invalidate {
                owner_id,
                epoch,
                path: path.clone(),
                reply: CommandReply::Async(tx),
            };
            match self.sender.try_send(command) {
                Ok(()) => {
                    return match rx.await {
                        Ok(result) => result.map_err(std::io::Error::other),
                        Err(_) => Err(std::io::Error::other("GEX persistence worker failed")),
                    };
                }
                Err(mpsc::TrySendError::Full(_)) => {
                    log::debug!(
                        "GEX WriterQueueWaiting | operation=invalidate capacity={GEX_WRITER_QUEUE_CAPACITY} action=wait"
                    );
                    notified.await;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(std::io::Error::other(
                        "GEX persistence worker is unavailable",
                    ));
                }
            }
        }
    }
}

static GEX_WRITER: OnceLock<Result<GexWriterHandle, String>> = OnceLock::new();

fn gex_writer() -> std::io::Result<&'static GexWriterHandle> {
    GEX_WRITER
        .get_or_init(|| {
            let (sender, receiver) =
                mpsc::sync_channel::<GexWriterCommand>(GEX_WRITER_QUEUE_CAPACITY);
            let shared = Arc::new(GexWriterShared {
                queue_space: tokio::sync::Notify::new(),
                control_waiters: tokio::sync::Semaphore::new(GEX_WRITER_CONTROL_WAITERS),
            });
            let worker_shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("flowsurface-gex-persistence".to_string())
                .spawn(move || writer_loop(receiver, worker_shared))
                .map(|_| GexWriterHandle { sender, shared })
                .map_err(|error| {
                    log::error!("GEX WriterSpawnFailed | error={error}");
                    error.to_string()
                })
        })
        .as_ref()
        .map_err(|error| std::io::Error::other(error.clone()))
}

fn writer_loop(receiver: mpsc::Receiver<GexWriterCommand>, shared: Arc<GexWriterShared>) {
    let mut states = PathStates::new();
    while let Ok(command) = receiver.recv() {
        shared.queue_space.notify_waiters();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            handle_writer_command(&mut states, command);
        }));
        if result.is_err() {
            log::error!("GEX WriterPanicked | action=isolate");
        }
        shared.queue_space.notify_waiters();
    }
    shared.queue_space.notify_waiters();
}

fn handle_writer_command(states: &mut PathStates, command: GexWriterCommand) {
    match command {
        GexWriterCommand::Save {
            owner_id,
            epoch,
            revision,
            path,
            snapshots,
            reply,
        } => {
            wait_on_writer_gate_for_test(&path);
            maybe_panic_writer_for_test(&path);
            reply.send(write_save(
                states, owner_id, epoch, revision, &path, &snapshots,
            ));
        }
        GexWriterCommand::Invalidate {
            owner_id,
            epoch,
            path,
            reply,
        } => {
            reply.send(invalidate_path(states, owner_id, epoch, &path));
        }
        GexWriterCommand::Drain { reply } => reply.send(Ok(())),
    }
}

fn submit_save_sync(
    owner_id: u64,
    epoch: u64,
    revision: u64,
    path: PathBuf,
    snapshots: Vec<Arc<RawOptionChainSnapshot>>,
) -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    gex_writer()?
        .sender
        .send(GexWriterCommand::Save {
            owner_id,
            epoch,
            revision,
            path,
            snapshots,
            reply: CommandReply::Sync(tx),
        })
        .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
        .map_err(std::io::Error::other)
}

#[cfg(test)]
fn submit_invalidate_sync(owner_id: u64, epoch: u64, path: PathBuf) -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    gex_writer()?
        .sender
        .send(GexWriterCommand::Invalidate {
            owner_id,
            epoch,
            path,
            reply: CommandReply::Sync(tx),
        })
        .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
        .map_err(std::io::Error::other)
}

pub(super) fn drain_gex_writer() -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    gex_writer()?
        .sender
        .send(GexWriterCommand::Drain {
            reply: CommandReply::Sync(tx),
        })
        .map_err(|_| std::io::Error::other("GEX persistence worker is unavailable"))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("GEX persistence worker failed"))?
        .map_err(std::io::Error::other)
}

fn write_save(
    states: &mut PathStates,
    owner_id: u64,
    epoch: u64,
    revision: u64,
    path: &Path,
    snapshots: &[Arc<RawOptionChainSnapshot>],
) -> Result<(), String> {
    let state = states.entry(path.to_path_buf()).or_default();
    if (owner_id, epoch) < (state.owner_id, state.epoch) {
        log::info!(
            "GEX SaveSkipped | reason=stale_generation path={} owner={owner_id} epoch={epoch} current_owner={} current_epoch={} revision={revision}",
            path.display(),
            state.owner_id,
            state.epoch
        );
        return Ok(());
    }
    if (owner_id, epoch) > (state.owner_id, state.epoch) {
        state.owner_id = owner_id;
        state.epoch = epoch;
        state.written_revision = None;
    }
    if let Some(written) = state
        .written_revision
        .filter(|written| revision <= *written)
    {
        log::info!(
            "GEX SaveSkipped | reason=stale_revision path={} owner={owner_id} epoch={epoch} revision={revision} written={written}",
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

fn invalidate_path(
    states: &mut PathStates,
    owner_id: u64,
    epoch: u64,
    path: &Path,
) -> Result<(), String> {
    let state = states.entry(path.to_path_buf()).or_default();
    if (owner_id, epoch) < (state.owner_id, state.epoch) {
        log::info!(
            "GEX InvalidateSkipped | reason=stale_generation path={} owner={owner_id} epoch={epoch} current_owner={} current_epoch={}",
            path.display(),
            state.owner_id,
            state.epoch
        );
        return Ok(());
    }
    state.owner_id = owner_id;
    state.epoch = epoch;
    state.written_revision = None;
    remove_file_if_exists(path).map_err(|error| error.to_string())?;
    remove_temp_files(path);
    log::info!(
        "GEX PersistentInvalidated | path={} owner={} epoch={}",
        path.display(),
        state.owner_id,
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
        replace_file(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn replace_file(temporary: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if take_atomic_replace_failure_for_test(path) {
        return Err(std::io::Error::other("injected atomic replace failure"));
    }
    // On Windows, `std::fs::rename` uses MoveFileExW with MOVEFILE_REPLACE_EXISTING,
    // which replaces the existing target atomically without a pre-delete window.
    std::fs::rename(temporary, path)?;
    #[cfg(unix)]
    sync_parent_directory(path);
    Ok(())
}

#[cfg(unix)]
fn sync_parent_directory(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let directory = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let label = directory.display().to_string();
    match std::fs::File::open(directory) {
        Ok(directory) => {
            if let Err(error) = directory.sync_all() {
                log::warn!("GEX DirSyncFailed | path={label} error={error}");
            }
        }
        Err(error) => log::warn!("GEX DirSyncFailed | path={label} error={error}"),
    }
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

#[cfg(test)]
pub(super) static GEX_WRITER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[derive(Clone)]
pub(super) struct WriterTestGate {
    started: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    release: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

#[cfg(test)]
impl WriterTestGate {
    pub(super) fn wait_started(&self) {
        let (lock, condvar) = &*self.started;
        let mut started = lock.lock().unwrap();
        while !*started {
            started = condvar.wait(started).unwrap();
        }
    }

    pub(super) fn release(&self) {
        let (lock, condvar) = &*self.release;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
}

#[cfg(test)]
fn writer_test_gates() -> &'static std::sync::Mutex<HashMap<PathBuf, WriterTestGate>> {
    static GATES: OnceLock<std::sync::Mutex<HashMap<PathBuf, WriterTestGate>>> = OnceLock::new();
    GATES.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

#[cfg(test)]
pub(super) fn arm_writer_gate_for_test(path: &Path) -> WriterTestGate {
    let gate = WriterTestGate {
        started: Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new())),
        release: Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new())),
    };
    writer_test_gates()
        .lock()
        .unwrap()
        .insert(path.to_path_buf(), gate.clone());
    gate
}

fn wait_on_writer_gate_for_test(path: &Path) {
    #[cfg(test)]
    {
        let gate = writer_test_gates().lock().unwrap().remove(path);
        if let Some(gate) = gate {
            {
                let (lock, condvar) = &*gate.started;
                *lock.lock().unwrap() = true;
                condvar.notify_all();
            }
            let (lock, condvar) = &*gate.release;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = condvar.wait(released).unwrap();
            }
        }
    }
    #[cfg(not(test))]
    let _ = path;
}

#[cfg(test)]
fn writer_panic_paths() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static PATHS: OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    PATHS.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

#[cfg(test)]
pub(super) fn arm_writer_panic_for_test(path: &Path) {
    writer_panic_paths()
        .lock()
        .unwrap()
        .insert(path.to_path_buf());
}

fn maybe_panic_writer_for_test(path: &Path) {
    #[cfg(test)]
    {
        if writer_panic_paths().lock().unwrap().remove(path) {
            panic!("injected GEX writer panic");
        }
    }
    #[cfg(not(test))]
    let _ = path;
}

#[cfg(test)]
fn atomic_replace_failure_paths() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static PATHS: OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    PATHS.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

#[cfg(test)]
pub(super) fn arm_atomic_replace_failure_for_test(path: &Path) {
    atomic_replace_failure_paths()
        .lock()
        .unwrap()
        .insert(path.to_path_buf());
}

#[cfg(test)]
fn take_atomic_replace_failure_for_test(path: &Path) -> bool {
    atomic_replace_failure_paths().lock().unwrap().remove(path)
}
