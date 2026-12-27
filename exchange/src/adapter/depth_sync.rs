//! Shared snapshot/diff synchronization state machine for venue depth streams.
//!
//! The skeleton is venue-independent: a live stream applies diffs directly, a
//! resync request spawns a snapshot fetch and buffers incoming diffs, and the
//! snapshot installation replays the buffered diffs before going live again.
//! Venue rules that differ (wire diff type, sequence cursor, replay ordering,
//! gap detection) live behind [`DepthSyncPolicy`].

use super::AdapterError;
use crate::depth::{DepthPayload, DepthUpdate, LocalDepthCache};
use crate::unit::qty::QtyNormalization;
use crate::{TickerInfo, UnixMs};

use std::collections::VecDeque;
use tokio::sync::oneshot::{self, error::TryRecvError};

/// Maximum number of diffs buffered while waiting for a snapshot.
pub(crate) const MAX_PENDING_DEPTH_EVENTS: usize = 512;

/// Result of applying one depth diff with venue sequencing rules.
pub(crate) enum DepthDiffOutcome<A, D> {
    /// The diff was applied and produced a caller-defined value.
    Applied(A),
    /// The diff was stale or duplicate and was discarded.
    Skipped,
    /// The venue sequence rules detected a gap. The retained diff is re-queued
    /// for the next snapshot replay.
    NeedsResync { reason: String, diff: D },
}

/// Result of polling a pending snapshot fetch.
#[derive(Debug)]
pub(crate) enum SnapshotPoll<A> {
    /// No snapshot is pending yet (still fetching, or the machine is live).
    Pending,
    /// The snapshot was installed and all buffered diffs were replayed.
    Installed {
        snapshot_time: UnixMs,
        /// Value produced by the last replayed diff, if any.
        last_applied: Option<A>,
    },
    /// Replaying a buffered diff hit a sequence gap; a new resync is in progress.
    Resync,
}

/// Venue-specific sequencing rules used by [`DepthSyncMachine`].
pub(crate) trait DepthSyncPolicy: Send {
    /// Venue wire diff type kept in the pending buffer.
    type Diff: Send;
    /// Value returned to the caller when a diff is applied.
    type Applied;

    /// Starts a snapshot fetch and returns the channel that will deliver it.
    fn fetch_snapshot(&mut self) -> oneshot::Receiver<Result<DepthPayload, AdapterError>>;

    /// Resets venue sequence state when a resync starts.
    fn on_resync(&mut self) {}

    /// Updates venue sequence state after a snapshot is installed.
    fn on_snapshot(&mut self, _snapshot_last_update_id: u64) {}

    /// Reorders buffered diffs before replay. The default keeps arrival order.
    fn prepare_pending(&mut self, _pending: &mut Vec<Self::Diff>) {}

    /// Applies one diff to the cache using the venue sequencing rules.
    fn apply_diff(
        &mut self,
        diff: Self::Diff,
        cache: &mut LocalDepthCache,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        receive_time: UnixMs,
    ) -> DepthDiffOutcome<Self::Applied, Self::Diff>;
}

enum DepthSyncState {
    /// Fetching a snapshot; incoming diffs are buffered until it is installed.
    WaitingSnapshot(oneshot::Receiver<Result<DepthPayload, AdapterError>>),
    /// Synced and applying live diffs.
    Live,
}

pub(crate) struct DepthSyncMachine<P: DepthSyncPolicy> {
    policy: P,
    state: DepthSyncState,
    pending: VecDeque<P::Diff>,
    pub(crate) current: LocalDepthCache,
    gap_detected: bool,
    resynced: bool,
}

impl<P: DepthSyncPolicy> DepthSyncMachine<P> {
    pub(crate) fn new(policy: P) -> Self {
        Self {
            policy,
            state: DepthSyncState::Live,
            pending: VecDeque::new(),
            current: LocalDepthCache::default(),
            gap_detected: false,
            resynced: false,
        }
    }

    /// Starts a new snapshot fetch and resets venue sequence state.
    pub(crate) fn begin_resync(&mut self) {
        let fetch_snapshot = self.policy.fetch_snapshot();
        self.policy.on_resync();
        self.state = DepthSyncState::WaitingSnapshot(fetch_snapshot);
    }

    /// Returns and clears the gap flag set since the last call.
    pub(crate) fn take_gap(&mut self) -> bool {
        std::mem::take(&mut self.gap_detected)
    }

    /// Returns and clears whether a mid-session sequence gap triggered a resync
    /// that has not yet been reported to downstream depth consumers.
    pub(crate) fn take_resynced(&mut self) -> bool {
        std::mem::take(&mut self.resynced)
    }

    #[cfg(test)]
    pub(crate) fn policy_mut(&mut self) -> &mut P {
        &mut self.policy
    }

    /// Applies a live diff, or buffers it while a snapshot is pending.
    pub(crate) fn handle_depth_update(
        &mut self,
        diff: P::Diff,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        receive_time: UnixMs,
    ) -> Result<Option<P::Applied>, String> {
        if matches!(self.state, DepthSyncState::WaitingSnapshot(_)) {
            self.queue_pending_diff(diff);
            return Ok(None);
        }

        match self
            .policy
            .apply_diff(diff, &mut self.current, ticker_info, qty_norm, receive_time)
        {
            DepthDiffOutcome::Applied(value) => Ok(Some(value)),
            DepthDiffOutcome::Skipped => Ok(None),
            DepthDiffOutcome::NeedsResync { reason, diff } => {
                log::warn!("{reason}");
                self.gap_detected = true;
                self.resynced = true;
                self.pending.clear();
                self.pending.push_back(diff);
                self.begin_resync();
                Ok(None)
            }
        }
    }

    /// Checks whether a pending snapshot fetch has completed. When it has, the
    /// snapshot is installed and all buffered diffs are replayed.
    pub(crate) fn poll_snapshot_if_ready(
        &mut self,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        receive_time: UnixMs,
    ) -> Result<SnapshotPoll<P::Applied>, String> {
        let snapshot_result = {
            let DepthSyncState::WaitingSnapshot(snapshot_rx) = &mut self.state else {
                return Ok(SnapshotPoll::Pending);
            };

            match snapshot_rx.try_recv() {
                Ok(snapshot_result) => Some(snapshot_result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Closed) => {
                    return Err("Depth fetch channel closed".to_string());
                }
            }
        };

        let Some(snapshot_result) = snapshot_result else {
            return Ok(SnapshotPoll::Pending);
        };
        let snapshot = match snapshot_result {
            Ok(snapshot) => snapshot,
            Err(error) => return Err(format!("Depth fetch failed: {error}")),
        };

        let snapshot_time = snapshot.time;
        let snapshot_last_update_id = snapshot.last_update_id;
        self.current.update_with_qty_norm(
            DepthUpdate::Snapshot(snapshot),
            ticker_info.min_ticksize,
            Some(qty_norm),
        );
        self.policy.on_snapshot(snapshot_last_update_id);

        let mut pending: Vec<P::Diff> = self.pending.drain(..).collect();
        self.policy.prepare_pending(&mut pending);

        let mut last_applied = None;
        let mut pending_iter = pending.into_iter();
        while let Some(diff) = pending_iter.next() {
            match self.policy.apply_diff(
                diff,
                &mut self.current,
                ticker_info,
                qty_norm,
                receive_time,
            ) {
                DepthDiffOutcome::Applied(value) => last_applied = Some(value),
                DepthDiffOutcome::Skipped => {}
                DepthDiffOutcome::NeedsResync { reason, .. } => {
                    log::warn!("{reason}");
                    self.gap_detected = true;
                    self.resynced = true;
                    self.pending = pending_iter.collect();
                    self.begin_resync();
                    return Ok(SnapshotPoll::Resync);
                }
            }
        }

        self.state = DepthSyncState::Live;
        Ok(SnapshotPoll::Installed {
            snapshot_time,
            last_applied,
        })
    }

    fn queue_pending_diff(&mut self, diff: P::Diff) {
        if self.pending.len() == MAX_PENDING_DEPTH_EVENTS {
            self.pending.pop_front();
        }
        self.pending.push_back(diff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Exchange;
    use crate::unit::qty::RawQtyUnit;
    use crate::{Ticker, TickerInfo};

    struct TestDiff {
        version: u64,
    }

    /// Test policy: versions must increase by exactly one; older versions are
    /// stale/duplicate and skipped, newer-than-next versions are gaps.
    struct TestPolicy {
        cursor: u64,
        snapshot_senders: Vec<oneshot::Sender<Result<DepthPayload, AdapterError>>>,
        applied: Vec<u64>,
        sort_pending: bool,
    }

    impl TestPolicy {
        fn new(sort_pending: bool) -> Self {
            Self {
                cursor: 0,
                snapshot_senders: Vec::new(),
                applied: Vec::new(),
                sort_pending,
            }
        }

        fn send_snapshot(&mut self, last_update_id: u64) {
            let sender = self
                .snapshot_senders
                .pop()
                .expect("a snapshot fetch must be pending");
            let sent = sender.send(Ok(DepthPayload {
                last_update_id,
                time: UnixMs::new(5_000 + last_update_id),
                bids: vec![],
                asks: vec![],
            }));
            assert!(sent.is_ok(), "snapshot receiver must be open");
        }
    }

    impl DepthSyncPolicy for TestPolicy {
        type Diff = TestDiff;
        type Applied = u64;

        fn fetch_snapshot(&mut self) -> oneshot::Receiver<Result<DepthPayload, AdapterError>> {
            let (sender, receiver) = oneshot::channel();
            self.snapshot_senders.push(sender);
            receiver
        }

        fn on_resync(&mut self) {
            self.cursor = 0;
        }

        fn on_snapshot(&mut self, snapshot_last_update_id: u64) {
            self.cursor = snapshot_last_update_id;
        }

        fn prepare_pending(&mut self, pending: &mut Vec<Self::Diff>) {
            if self.sort_pending {
                pending.sort_unstable_by_key(|diff| diff.version);
            }
        }

        fn apply_diff(
            &mut self,
            diff: TestDiff,
            cache: &mut LocalDepthCache,
            ticker_info: TickerInfo,
            qty_norm: QtyNormalization,
            receive_time: UnixMs,
        ) -> DepthDiffOutcome<u64, TestDiff> {
            if diff.version <= self.cursor {
                return DepthDiffOutcome::Skipped;
            }
            if diff.version != self.cursor + 1 {
                return DepthDiffOutcome::NeedsResync {
                    reason: format!("gap: expected {}, got {}", self.cursor + 1, diff.version),
                    diff,
                };
            }

            cache.update_with_qty_norm(
                DepthUpdate::Diff(DepthPayload {
                    last_update_id: diff.version,
                    time: receive_time,
                    bids: vec![],
                    asks: vec![],
                }),
                ticker_info.min_ticksize,
                Some(qty_norm),
            );
            self.cursor = diff.version;
            self.applied.push(diff.version);
            DepthDiffOutcome::Applied(diff.version)
        }
    }

    fn ticker_info() -> TickerInfo {
        TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        )
    }

    fn qty_norm(ticker_info: TickerInfo) -> QtyNormalization {
        QtyNormalization::with_raw_qty_unit(false, ticker_info, RawQtyUnit::Base)
    }

    fn setup(sort_pending: bool) -> (DepthSyncMachine<TestPolicy>, TickerInfo, QtyNormalization) {
        let ticker_info = ticker_info();
        let qty_norm = qty_norm(ticker_info);
        (
            DepthSyncMachine::new(TestPolicy::new(sort_pending)),
            ticker_info,
            qty_norm,
        )
    }

    fn sync_to(
        machine: &mut DepthSyncMachine<TestPolicy>,
        ticker_info: TickerInfo,
        qty_norm: QtyNormalization,
        snapshot_last_update_id: u64,
    ) {
        machine.begin_resync();
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        assert!(matches!(poll, SnapshotPoll::Pending));
        machine.policy.send_snapshot(snapshot_last_update_id);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        assert!(matches!(poll, SnapshotPoll::Installed { .. }));
    }

    #[test]
    fn diffs_are_buffered_and_replayed_after_snapshot() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        machine.begin_resync();

        for version in 11..=13 {
            let outcome = machine
                .handle_depth_update(
                    TestDiff { version },
                    ticker_info,
                    qty_norm,
                    UnixMs::new(1_000),
                )
                .unwrap();
            assert_eq!(
                outcome, None,
                "diffs are buffered while waiting for a snapshot"
            );
        }
        assert!(machine.policy.applied.is_empty());
        assert_eq!(machine.current.last_update_id, 0);

        assert!(matches!(
            machine
                .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
                .unwrap(),
            SnapshotPoll::Pending
        ));
        assert!(machine.policy.snapshot_senders.len() == 1);

        machine.policy.send_snapshot(10);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        match poll {
            SnapshotPoll::Installed {
                snapshot_time,
                last_applied,
            } => {
                assert_eq!(snapshot_time, UnixMs::new(5_010));
                assert_eq!(last_applied, Some(13));
            }
            _ => panic!("snapshot should be installed"),
        }
        assert_eq!(machine.policy.applied, vec![11, 12, 13]);
        assert_eq!(machine.current.last_update_id, 13);
        assert_eq!(machine.current.time, UnixMs::new(1_000));
        assert!(!machine.take_gap());
    }

    #[test]
    fn pending_buffer_is_capped_and_drops_oldest_entries() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        machine.begin_resync();

        for version in 1..=(MAX_PENDING_DEPTH_EVENTS as u64 + 8) {
            machine
                .handle_depth_update(
                    TestDiff { version },
                    ticker_info,
                    qty_norm,
                    UnixMs::new(1_000),
                )
                .unwrap();
        }
        assert_eq!(machine.pending.len(), MAX_PENDING_DEPTH_EVENTS);
        assert_eq!(machine.pending.front().map(|diff| diff.version), Some(9));

        // Snapshot at version 8 lets the retained buffer replay without gaps.
        machine.policy.send_snapshot(8);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        assert!(matches!(
            poll,
            SnapshotPoll::Installed {
                last_applied: Some(520),
                ..
            }
        ));
        assert_eq!(machine.policy.applied.len(), MAX_PENDING_DEPTH_EVENTS);
        assert_eq!(machine.policy.applied.first(), Some(&9));
    }

    #[test]
    fn duplicate_and_stale_diffs_are_discarded() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        sync_to(&mut machine, ticker_info, qty_norm, 100);

        for version in [99, 100] {
            let outcome = machine
                .handle_depth_update(
                    TestDiff { version },
                    ticker_info,
                    qty_norm,
                    UnixMs::new(1_200),
                )
                .unwrap();
            assert_eq!(outcome, None);
        }
        assert!(machine.policy.applied.is_empty());
        assert_eq!(machine.current.last_update_id, 100);
        assert!(!machine.take_gap());

        let outcome = machine
            .handle_depth_update(
                TestDiff { version: 101 },
                ticker_info,
                qty_norm,
                UnixMs::new(1_300),
            )
            .unwrap();
        assert_eq!(outcome, Some(101));
        assert_eq!(machine.current.last_update_id, 101);
        assert_eq!(machine.policy.applied, vec![101]);
    }

    #[test]
    fn live_gap_triggers_resync_and_requeues_the_gap_diff() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        sync_to(&mut machine, ticker_info, qty_norm, 100);

        let outcome = machine
            .handle_depth_update(
                TestDiff { version: 101 },
                ticker_info,
                qty_norm,
                UnixMs::new(1_100),
            )
            .unwrap();
        assert_eq!(outcome, Some(101));
        assert!(!machine.take_gap());

        // Version 105 is a gap: notify, start a new fetch, keep 105 buffered.
        let outcome = machine
            .handle_depth_update(
                TestDiff { version: 105 },
                ticker_info,
                qty_norm,
                UnixMs::new(1_200),
            )
            .unwrap();
        assert_eq!(outcome, None);
        assert!(machine.take_gap());
        assert_eq!(machine.pending.len(), 1);
        assert_eq!(machine.policy.snapshot_senders.len(), 1);
        assert!(matches!(
            machine
                .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_200))
                .unwrap(),
            SnapshotPoll::Pending
        ));

        // Version 106 arrives while resyncing and is buffered after 105.
        machine
            .handle_depth_update(
                TestDiff { version: 106 },
                ticker_info,
                qty_norm,
                UnixMs::new(1_300),
            )
            .unwrap();
        assert_eq!(machine.pending.len(), 2);

        machine.policy.send_snapshot(104);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_400))
            .unwrap();
        assert!(matches!(
            poll,
            SnapshotPoll::Installed {
                last_applied: Some(106),
                ..
            }
        ));
        assert_eq!(machine.policy.applied, vec![101, 105, 106]);
        assert_eq!(machine.current.last_update_id, 106);
        assert!(!machine.take_gap());
    }

    #[test]
    fn gap_during_snapshot_replay_restarts_resync_and_keeps_remaining_diffs() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        machine.begin_resync();

        for version in [101, 103, 104] {
            machine
                .handle_depth_update(
                    TestDiff { version },
                    ticker_info,
                    qty_norm,
                    UnixMs::new(1_000),
                )
                .unwrap();
        }
        machine.policy.send_snapshot(100);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        assert!(matches!(poll, SnapshotPoll::Resync));
        assert!(machine.take_gap());
        assert_eq!(machine.policy.applied, vec![101]);
        // The failing diff (103) is dropped; the remaining diff (104) stays buffered.
        assert_eq!(machine.pending.len(), 1);
        assert_eq!(machine.pending.front().map(|diff| diff.version), Some(104));
        assert_eq!(machine.policy.snapshot_senders.len(), 1);

        machine.policy.send_snapshot(103);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_100))
            .unwrap();
        assert!(matches!(
            poll,
            SnapshotPoll::Installed {
                last_applied: Some(104),
                ..
            }
        ));
        assert_eq!(machine.policy.applied, vec![101, 104]);
    }

    #[test]
    fn pending_diffs_are_sorted_before_replay_when_policy_requests_it() {
        let (mut machine, ticker_info, qty_norm) = setup(true);
        machine.begin_resync();

        for version in [103, 101, 102] {
            machine
                .handle_depth_update(
                    TestDiff { version },
                    ticker_info,
                    qty_norm,
                    UnixMs::new(1_000),
                )
                .unwrap();
        }
        machine.policy.send_snapshot(100);
        let poll = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap();
        assert!(matches!(
            poll,
            SnapshotPoll::Installed {
                last_applied: Some(103),
                ..
            }
        ));
        assert_eq!(machine.policy.applied, vec![101, 102, 103]);
    }

    #[test]
    fn failed_snapshot_fetch_returns_an_error_and_keeps_buffered_diffs() {
        let (mut machine, ticker_info, qty_norm) = setup(false);
        machine.begin_resync();
        machine
            .handle_depth_update(
                TestDiff { version: 7 },
                ticker_info,
                qty_norm,
                UnixMs::new(1_000),
            )
            .unwrap();

        let sender = machine.policy.snapshot_senders.pop().unwrap();
        let sent = sender.send(Err(AdapterError::InvalidRequest("boom".to_string())));
        assert!(sent.is_ok(), "snapshot receiver must be open");
        let error = machine
            .poll_snapshot_if_ready(ticker_info, qty_norm, UnixMs::new(1_000))
            .unwrap_err();
        assert!(
            error.contains("Depth fetch failed"),
            "unexpected error: {error}"
        );
        assert_eq!(machine.pending.len(), 1);
    }
}
