use exchange::UnixMs;
use rustc_hash::FxHashMap;
use std::{hash::Hash, sync::Arc};

pub(super) const FAILURE_BACKOFF_BASE_MS: u64 = 5_000;
pub(super) const FAILURE_BACKOFF_MAX_MS: u64 = 2 * 60 * 1_000;

#[derive(Debug, Clone)]
pub(super) struct FailureState {
    pub(super) attempts: u32,
    pub(super) retry_after: UnixMs,
    pub(super) last_error: Arc<str>,
}

impl FailureState {
    pub(super) fn retry_due(&self, now: UnixMs) -> bool {
        now >= self.retry_after
    }

    pub(super) fn last_error(&self) -> &str {
        self.last_error.as_ref()
    }
}

pub(super) fn backoff_delay_ms(attempts: u32, max_exponent: u32) -> u64 {
    FAILURE_BACKOFF_BASE_MS
        .saturating_mul(1u64 << attempts.saturating_sub(1).min(max_exponent))
        .min(FAILURE_BACKOFF_MAX_MS)
}

pub(super) fn next_attempts<K>(failures: &FxHashMap<K, FailureState>, key: &K) -> u32
where
    K: Eq + Hash,
{
    failures
        .get(key)
        .map_or(1, |failure| failure.attempts.saturating_add(1))
}

pub(super) fn record_failure<K>(
    failures: &mut FxHashMap<K, FailureState>,
    key: K,
    error: Arc<str>,
    now: UnixMs,
    max_exponent: u32,
) -> (u32, u64)
where
    K: Eq + Hash,
{
    let attempts = next_attempts(failures, &key);
    let delay = backoff_delay_ms(attempts, max_exponent);
    failures.insert(
        key,
        FailureState {
            attempts,
            retry_after: now.saturating_add(delay),
            last_error: error,
        },
    );
    (attempts, delay)
}

pub(super) fn clear_failure<K>(failures: &mut FxHashMap<K, FailureState>, key: &K)
where
    K: Eq + Hash,
{
    failures.remove(key);
}

pub(super) fn retry_due<K>(failures: &FxHashMap<K, FailureState>, key: &K, now: UnixMs) -> bool
where
    K: Eq + Hash,
{
    failures
        .get(key)
        .is_none_or(|failure| failure.retry_due(now))
}

pub(super) fn last_error<'a, K>(
    failures: &'a FxHashMap<K, FailureState>,
    key: &K,
) -> Option<&'a str>
where
    K: Eq + Hash,
{
    failures.get(key).map(FailureState::last_error)
}
