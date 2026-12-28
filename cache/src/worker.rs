//! Bounded cache worker thread, queue admission, and byte reservations.

use super::current_cache_epoch;
use super::error::CacheEnqueueError;
use std::collections::BTreeMap;
use std::sync::{
    Arc, Condvar, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

const CACHE_WORKER_QUEUE_CAPACITY: usize = 256;
const CACHE_WORKER_MAX_BYTES: usize = 64 * 1024 * 1024;
const CACHE_CONTROL_WAITERS: usize = 8;
const CACHE_WARN_INTERVAL: Duration = Duration::from_secs(1);
/// Bounded time budget for draining pending cache work at exit or restart.
pub const CACHE_WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) type CacheTask = Box<dyn FnOnce() + Send + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheShutdownOutcome {
    NotStarted,
    Drained,
    AlreadyShutdown,
    TimedOut,
    WorkerFailed,
    WorkerUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheFlushOutcome {
    NotStarted,
    Flushed,
    Closed,
    TimedOut,
    WorkerFailed,
    WorkerUnavailable,
}

pub(super) enum JobCancellation {
    /// Reply jobs skip execution when the caller future is dropped before the job starts.
    Cancellable(Arc<AtomicBool>),
    /// Admitted writes execute even if the caller stops waiting; epoch checks still apply.
    Write,
}

struct ByteReservation {
    shared: Arc<WorkerShared>,
    bytes: usize,
}

impl Drop for ByteReservation {
    fn drop(&mut self) {
        self.shared
            .reserved_bytes
            .fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

pub(super) struct WorkerShared {
    reserved_bytes: AtomicUsize,
    #[cfg(any(test, feature = "test-support"))]
    peak_reserved_bytes: AtomicUsize,
    max_bytes: usize,
    queue_capacity: usize,
    last_warnings: Mutex<BTreeMap<&'static str, Instant>>,
    /// Wakes control submissions waiting for a queue slot when the worker pops or finishes a job.
    queue_space: tokio::sync::Notify,
    /// Bounds the number of control submissions that wait for queue space at once.
    control_waiters: tokio::sync::Semaphore,
    /// Set when the worker loop exits, including during unwinding.
    exited: (Mutex<bool>, Condvar),
}

impl WorkerShared {
    fn reserve(self: &Arc<Self>, bytes: usize) -> Option<ByteReservation> {
        loop {
            let current = self.reserved_bytes.load(Ordering::Acquire);
            let next = current.checked_add(bytes)?;
            if next > self.max_bytes {
                return None;
            }
            if self
                .reserved_bytes
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                #[cfg(any(test, feature = "test-support"))]
                self.peak_reserved_bytes.fetch_max(next, Ordering::AcqRel);
                return Some(ByteReservation {
                    shared: Arc::clone(self),
                    bytes,
                });
            }
        }
    }

    fn warn_limited(&self, event: &'static str, message: impl FnOnce() -> String) {
        let now = Instant::now();
        let mut warnings = self
            .last_warnings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allowed = warnings
            .get(event)
            .is_none_or(|last| now.saturating_duration_since(*last) >= CACHE_WARN_INTERVAL);
        if allowed {
            warnings.insert(event, now);
            drop(warnings);
            log::warn!("{}", message());
        }
    }
}

struct CacheJob {
    operation: &'static str,
    epoch: Option<u64>,
    cancellation: JobCancellation,
    task: CacheTask,
    reservation: ByteReservation,
}

pub(super) struct CacheWorker {
    sender: Mutex<Option<mpsc::SyncSender<CacheJob>>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    pub(super) shared: Arc<WorkerShared>,
    closed: AtomicBool,
}

impl CacheWorker {
    #[cfg(test)]
    pub(super) fn spawn(queue_capacity: usize, thread_name: &'static str) -> Result<Self, String> {
        Self::spawn_with_limits(queue_capacity, CACHE_WORKER_MAX_BYTES, thread_name)
    }

    pub(super) fn spawn_with_limits(
        queue_capacity: usize,
        max_bytes: usize,
        thread_name: &'static str,
    ) -> Result<Self, String> {
        let capacity = queue_capacity.max(1);
        let (sender, receiver) = mpsc::sync_channel::<CacheJob>(capacity);
        let shared = Arc::new(WorkerShared {
            reserved_bytes: AtomicUsize::new(0),
            #[cfg(any(test, feature = "test-support"))]
            peak_reserved_bytes: AtomicUsize::new(0),
            max_bytes,
            queue_capacity: capacity,
            last_warnings: Mutex::new(BTreeMap::new()),
            queue_space: tokio::sync::Notify::new(),
            control_waiters: tokio::sync::Semaphore::new(CACHE_CONTROL_WAITERS),
            exited: (Mutex::new(false), Condvar::new()),
        });
        let worker_shared = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name(thread_name.to_string())
            .spawn(move || worker_loop(receiver, worker_shared))
            .map_err(|error| {
                log::error!("CACHE WorkerSpawnFailed | error={error}");
                error.to_string()
            })?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            join: Mutex::new(Some(join)),
            shared,
            closed: AtomicBool::new(false),
        })
    }

    pub(super) fn try_enqueue_job(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        epoch: Option<u64>,
        cancellation: JobCancellation,
        task: CacheTask,
    ) -> Result<(), CacheEnqueueError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CacheEnqueueError::Closed);
        }
        if let Some(epoch) = epoch
            && epoch != current_cache_epoch()
        {
            log::debug!(
                "CACHE WriteRejected | operation={operation} epoch={epoch} current_epoch={} reason=stale_epoch",
                current_cache_epoch()
            );
            return Err(CacheEnqueueError::StaleEpoch);
        }
        let Some(reservation) = self.shared.reserve(payload_bytes) else {
            self.shared.warn_limited("budget_full", || {
                format!(
                    "CACHE WorkerBudgetFull | operation={operation} payload_bytes={payload_bytes} max_bytes={} action=shed",
                    self.shared.max_bytes
                )
            });
            return Err(CacheEnqueueError::BudgetFull);
        };
        let job = CacheJob {
            operation,
            epoch,
            cancellation,
            task,
            reservation,
        };
        let send_result = {
            let sender = self
                .sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(sender) = sender.as_ref() else {
                return Err(CacheEnqueueError::Closed);
            };
            sender.try_send(job)
        };
        match send_result {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(job)) => {
                self.shared.warn_limited("queue_full", || {
                    format!(
                        "CACHE WorkerQueueFull | operation={operation} capacity={} action=shed",
                        self.shared.queue_capacity
                    )
                });
                drop(job);
                Err(CacheEnqueueError::Full)
            }
            Err(mpsc::TrySendError::Disconnected(job)) => {
                self.closed.store(true, Ordering::Release);
                drop(job);
                Err(CacheEnqueueError::Closed)
            }
        }
    }

    #[cfg(test)]
    pub(super) fn try_enqueue(&self, task: CacheTask) -> Result<(), CacheEnqueueError> {
        self.try_enqueue_job("test", 0, None, JobCancellation::Write, task)
    }

    /// Submits a control operation, waiting for queue space without shedding.
    pub(super) async fn enqueue_control_job(
        &self,
        operation: &'static str,
        epoch: Option<u64>,
        task: CacheTask,
    ) -> Result<(), CacheEnqueueError> {
        let _waiter = self
            .shared
            .control_waiters
            .acquire()
            .await
            .map_err(|_| CacheEnqueueError::Closed)?;
        let mut task = Some(task);
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(CacheEnqueueError::Closed);
            }
            if let Some(epoch) = epoch
                && epoch != current_cache_epoch()
            {
                return Err(CacheEnqueueError::StaleEpoch);
            }
            let notified = self.shared.queue_space.notified();
            tokio::pin!(notified);
            let _ = notified.as_mut().enable();
            let job_task = task.take().expect("control task retained until accepted");
            let job = CacheJob {
                operation,
                epoch,
                cancellation: JobCancellation::Write,
                task: job_task,
                reservation: ByteReservation {
                    shared: Arc::clone(&self.shared),
                    bytes: 0,
                },
            };
            let send_result = {
                let sender = self
                    .sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match sender.as_ref() {
                    Some(sender) => sender.try_send(job),
                    None => return Err(CacheEnqueueError::Closed),
                }
            };
            match send_result {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Full(job)) => {
                    let CacheJob { task: job_task, .. } = job;
                    task = Some(job_task);
                    self.shared.warn_limited("control_queue_full", || {
                        format!(
                            "CACHE ControlQueueWaiting | operation={operation} capacity={} action=wait",
                            self.shared.queue_capacity
                        )
                    });
                    notified.await;
                }
                Err(mpsc::TrySendError::Disconnected(_job)) => {
                    self.closed.store(true, Ordering::Release);
                    return Err(CacheEnqueueError::Closed);
                }
            }
        }
    }

    /// Closes submissions, waits up to `timeout` for queued work to drain, and
    /// joins the worker thread when it exits in time.
    pub(super) fn shutdown_with_timeout(&self, timeout: Duration) -> CacheShutdownOutcome {
        self.closed.store(true, Ordering::Release);
        self.shared.control_waiters.close();
        self.shared.queue_space.notify_waiters();
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(sender);

        let (exited_lock, exited_condvar) = &self.shared.exited;
        let exited = exited_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (exited, _) = exited_condvar
            .wait_timeout_while(exited, timeout, |exited| !*exited)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let exited_done = *exited;
        drop(exited);
        if !exited_done {
            log::warn!(
                "CACHE WorkerShutdownTimeout | timeout_ms={}",
                timeout.as_millis()
            );
            return CacheShutdownOutcome::TimedOut;
        }

        let join = self
            .join
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(join) = join else {
            return CacheShutdownOutcome::AlreadyShutdown;
        };
        match join.join() {
            Ok(()) => CacheShutdownOutcome::Drained,
            Err(_) => {
                log::error!("CACHE WorkerFailed | operation=shutdown");
                CacheShutdownOutcome::WorkerFailed
            }
        }
    }

    /// Drains pending jobs without closing the worker, so an in-process restart
    /// can continue to use the same cache worker.
    pub(super) fn flush_with_timeout(&self, timeout: Duration) -> CacheFlushOutcome {
        self.flush_with_barrier(timeout, Box::new(|| {}))
    }

    fn flush_with_barrier(&self, timeout: Duration, barrier: CacheTask) -> CacheFlushOutcome {
        let deadline = Instant::now() + timeout;
        let (reply_tx, reply_rx) = mpsc::sync_channel::<()>(1);
        let task: CacheTask = Box::new(move || {
            barrier();
            let _ = reply_tx.send(());
        });
        let mut job = Some(CacheJob {
            operation: "flush",
            epoch: None,
            cancellation: JobCancellation::Write,
            task,
            reservation: ByteReservation {
                shared: Arc::clone(&self.shared),
                bytes: 0,
            },
        });
        loop {
            if self.closed.load(Ordering::Acquire) {
                return CacheFlushOutcome::Closed;
            }
            let send_result = {
                let sender = self
                    .sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match sender.as_ref() {
                    Some(sender) => sender.try_send(job.take().expect("flush job retained")),
                    None => return CacheFlushOutcome::Closed,
                }
            };
            match send_result {
                Ok(()) => break,
                Err(mpsc::TrySendError::Full(rejected)) => {
                    job = Some(rejected);
                    let now = Instant::now();
                    if now >= deadline {
                        log::warn!(
                            "CACHE WorkerFlushTimedOut | timeout_ms={} stage=queue",
                            timeout.as_millis()
                        );
                        return CacheFlushOutcome::TimedOut;
                    }
                    std::thread::sleep((deadline - now).min(Duration::from_millis(1)));
                }
                Err(mpsc::TrySendError::Disconnected(_rejected)) => {
                    self.closed.store(true, Ordering::Release);
                    return CacheFlushOutcome::Closed;
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match reply_rx.recv_timeout(remaining) {
            Ok(()) => CacheFlushOutcome::Flushed,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                log::warn!(
                    "CACHE WorkerFlushTimedOut | timeout_ms={} stage=reply",
                    timeout.as_millis()
                );
                CacheFlushOutcome::TimedOut
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                log::error!("CACHE WorkerFailed | operation=flush");
                CacheFlushOutcome::WorkerFailed
            }
        }
    }
}

impl Drop for CacheWorker {
    fn drop(&mut self) {
        let _ = self.shutdown_with_timeout(CACHE_WORKER_SHUTDOWN_TIMEOUT);
    }
}

#[cfg(test)]
impl CacheWorker {
    pub(super) fn flush_with_barrier_for_test<F>(
        &self,
        timeout: Duration,
        barrier: F,
    ) -> CacheFlushOutcome
    where
        F: FnOnce() + Send + 'static,
    {
        self.flush_with_barrier(timeout, Box::new(barrier))
    }

    pub(super) async fn enqueue_reply_job_result_for_test<T, F>(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        task_body: F,
    ) -> Result<T, super::error::CacheReadError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        super::enqueue_reply_job_result(self, operation, payload_bytes, None, task_body).await
    }
}

#[cfg(any(test, feature = "test-support"))]
impl WorkerShared {
    pub(super) fn reserved_bytes_for_test(&self) -> usize {
        self.reserved_bytes.load(Ordering::Acquire)
    }
}

#[cfg(any(test, feature = "test-support"))]
fn cache_enqueue_error_label(error: CacheEnqueueError) -> &'static str {
    match error {
        CacheEnqueueError::Full => "Full",
        CacheEnqueueError::BudgetFull => "BudgetFull",
        CacheEnqueueError::Closed => "Closed",
        CacheEnqueueError::StaleEpoch => "StaleEpoch",
    }
}

/// Test-only handle around the real production `CacheWorker` for the M9C
/// application replay benchmark. It exposes bounded enqueue, control enqueue
/// and reservation telemetry without changing production visibility.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct CacheWorkerBenchHandle {
    worker: CacheWorker,
}

#[cfg(any(test, feature = "test-support"))]
impl CacheWorkerBenchHandle {
    #[doc(hidden)]
    pub fn spawn(
        queue_capacity: usize,
        max_bytes: usize,
        thread_name: &'static str,
    ) -> Result<Self, String> {
        CacheWorker::spawn_with_limits(queue_capacity, max_bytes, thread_name)
            .map(|worker| Self { worker })
    }

    #[doc(hidden)]
    pub fn queue_capacity(&self) -> usize {
        self.worker.shared.queue_capacity
    }

    #[doc(hidden)]
    pub fn reserved_bytes(&self) -> usize {
        self.worker.shared.reserved_bytes_for_test()
    }

    #[doc(hidden)]
    pub fn peak_reserved_bytes(&self) -> usize {
        self.worker
            .shared
            .peak_reserved_bytes
            .load(Ordering::Acquire)
    }

    #[doc(hidden)]
    pub fn try_enqueue_write(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        epoch: Option<u64>,
        task: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), &'static str> {
        self.worker
            .try_enqueue_job(
                operation,
                payload_bytes,
                epoch,
                JobCancellation::Write,
                task,
            )
            .map_err(cache_enqueue_error_label)
    }

    #[doc(hidden)]
    pub async fn enqueue_control(
        &self,
        operation: &'static str,
        epoch: Option<u64>,
        task: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), &'static str> {
        self.worker
            .enqueue_control_job(operation, epoch, task)
            .await
            .map_err(cache_enqueue_error_label)
    }
}

struct WorkerExitGuard(Arc<WorkerShared>);

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        let mut exited = self
            .0
            .exited
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *exited = true;
        drop(exited);
        self.0.exited.1.notify_all();
        self.0.queue_space.notify_waiters();
    }
}

fn worker_loop(receiver: mpsc::Receiver<CacheJob>, shared: Arc<WorkerShared>) {
    let _exit_guard = WorkerExitGuard(Arc::clone(&shared));
    while let Ok(job) = receiver.recv() {
        shared.queue_space.notify_waiters();
        run_cache_job(job);
        shared.queue_space.notify_waiters();
    }
    shared.queue_space.notify_waiters();
}

fn run_cache_job(job: CacheJob) {
    let CacheJob {
        operation,
        epoch,
        cancellation,
        task,
        reservation,
    } = job;
    if let Some(epoch) = epoch
        && epoch != current_cache_epoch()
    {
        log::info!(
            "CACHE WriteSkipped | operation={operation} epoch={epoch} current_epoch={} reason=stale_epoch",
            current_cache_epoch()
        );
        drop(task);
        drop(reservation);
        return;
    }
    if let JobCancellation::Cancellable(cancelled) = cancellation
        && cancelled.load(Ordering::Acquire)
    {
        log::debug!("CACHE JobSkipped | operation={operation} reason=caller_cancelled");
        drop(task);
        drop(reservation);
        return;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
    if result.is_err() {
        log::error!("CACHE JobPanicked | operation={operation} action=isolate");
    }
    drop(reservation);
}

pub(super) static CACHE_WORKER: OnceLock<Result<CacheWorker, String>> = OnceLock::new();

pub(super) fn cache_worker() -> Result<&'static CacheWorker, &'static str> {
    CACHE_WORKER
        .get_or_init(|| {
            CacheWorker::spawn_with_limits(
                CACHE_WORKER_QUEUE_CAPACITY,
                CACHE_WORKER_MAX_BYTES,
                "flowsurface-cache-worker",
            )
        })
        .as_ref()
        .map_err(String::as_str)
}
