use std::cell::Cell;
use std::time::{Duration, Instant};

use exchange::{TickerInfo, UnixMs};
use rustc_hash::FxHashMap;
use uuid::Uuid;

use super::format::{
    format_duration_ms, format_fetch_range, format_symbol, format_time_range, format_venue,
    short_id,
};
use super::policy::trades_contained;
use super::types::{
    EmptyTradeFetchKey, FetchRange, FetchRequest, FetchSuppressionReason, ReqError, RequestStatus,
};

/// How long to remember that a trade range returned empty.
const EMPTY_TRADE_FETCH_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct RequestHandler {
    requests: FxHashMap<Uuid, FetchRequest>,
    last_suppression: Cell<Option<FetchSuppressionReason>>,
    generation_id: u64,
    /// Cache of recently empty trade fetch ranges to avoid re-fetching.
    /// Keyed by full stream identity + time range to avoid cross-symbol suppression.
    empty_trade_fetches: FxHashMap<EmptyTradeFetchKey, Instant>,
}

struct RangeOverlap<'a> {
    existing_id: Uuid,
    existing_req: &'a FetchRequest,
    existing_from: UnixMs,
    existing_to: UnixMs,
    exact: bool,
    contained: bool,
}

impl RequestHandler {
    const COMPLETED_RETENTION_MS: u64 = 30_000;
    const FAILED_RETENTION_MS: u64 = 5 * 60_000;
    pub(super) const PENDING_TIMEOUT_MS: u64 = 90_000;
    const SUPERSEDED_RETENTION_MS: u64 = 10_000;

    /// Get the current generation ID.
    pub fn generation_id(&self) -> u64 {
        self.generation_id
    }

    pub fn add_request(&mut self, fetch: FetchRange) -> Result<Option<Uuid>, ReqError> {
        self.add_request_with_id(Uuid::new_v4(), fetch, None)
    }

    /// Add a request with optional ticker_info for empty trade range checking.
    pub fn add_request_with_ticker(
        &mut self,
        fetch: FetchRange,
        ticker_info: Option<&TickerInfo>,
    ) -> Result<Option<Uuid>, ReqError> {
        self.add_request_with_id(Uuid::new_v4(), fetch, ticker_info)
    }

    pub fn last_suppression_reason(&self) -> Option<FetchSuppressionReason> {
        self.last_suppression.get()
    }

    pub fn cleanup_stale(&mut self) {
        let now = chrono::Utc::now().timestamp_millis() as u64;
        self.cleanup_stale_at(now);
        self.cleanup_empty_trade_fetches();
    }

    pub fn has_pending_trade_requests(&self) -> bool {
        self.requests.values().any(|request| {
            matches!(request.fetch_type, FetchRange::Trades(_, _))
                && matches!(request.status, RequestStatus::Pending)
        })
    }

    pub fn is_trade_request(&self, id: Uuid) -> bool {
        self.requests
            .get(&id)
            .is_some_and(|request| matches!(request.fetch_type, FetchRange::Trades(_, _)))
    }

    fn cleanup_empty_trade_fetches(&mut self) {
        let now = Instant::now();
        self.empty_trade_fetches
            .retain(|_, marked_at| now.duration_since(*marked_at) < EMPTY_TRADE_FETCH_TTL);
    }

    /// Mark a trade range as empty (no trades in the tail).
    pub fn mark_empty_trade_range(&mut self, ticker_info: &TickerInfo, from: UnixMs, to: UnixMs) {
        let key = EmptyTradeFetchKey::from_ticker_info(ticker_info, from, to);
        log::info!(
            "FETCH EmptyCoveredInsert | stream={} range={} reason=no_progress_near_target ttl={:?}",
            key.stream_display(),
            format_time_range(from, to),
            EMPTY_TRADE_FETCH_TTL
        );
        self.empty_trade_fetches.insert(key, Instant::now());
    }

    /// Check if a trade range was recently marked as empty.
    pub fn is_empty_trade_range(&self, ticker_info: &TickerInfo, from: UnixMs, to: UnixMs) -> bool {
        let key = EmptyTradeFetchKey::from_ticker_info(ticker_info, from, to);
        self.empty_trade_fetches
            .get(&key)
            .is_some_and(|marked_at| marked_at.elapsed() < EMPTY_TRADE_FETCH_TTL)
    }

    fn retry_delay_ms(attempts: u32) -> u64 {
        let exp = attempts.saturating_sub(1).min(5);
        2_500u64.saturating_mul(1u64 << exp)
    }

    fn set_suppressed(
        &self,
        reason: FetchSuppressionReason,
        id: Uuid,
        fetch: &FetchRange,
        existing_range: Option<String>,
    ) {
        self.last_suppression.set(Some(reason));
        log::info!(
            "FETCH Suppressed | reason={} req={} {} existing_range={}",
            reason,
            short_id(id),
            format_fetch_range(fetch),
            existing_range.unwrap_or_else(|| "-".to_string())
        );
    }

    fn reject_invalid_range(&self, id: Uuid, fetch: &FetchRange) -> bool {
        if fetch.is_valid() {
            return false;
        }
        self.set_suppressed(FetchSuppressionReason::InvalidRange, id, fetch, None);
        true
    }

    fn reject_recent_empty_trade_range(
        &self,
        id: Uuid,
        fetch: &FetchRange,
        ticker_info: Option<&TickerInfo>,
    ) -> bool {
        let FetchRange::Trades(from, to) = *fetch else {
            return false;
        };
        let Some(ticker_info) = ticker_info else {
            return false;
        };
        if !self.is_empty_trade_range(ticker_info, from, to) {
            return false;
        }

        log::info!(
            "FETCH Skip | reason=recent_empty_result stream={}/{}/{:?} range={} req={}",
            format_venue(ticker_info),
            format_symbol(ticker_info),
            ticker_info.exchange(),
            format_time_range(from, to),
            short_id(id)
        );
        self.last_suppression
            .set(Some(FetchSuppressionReason::Throttled));
        true
    }

    pub(super) fn cleanup_stale_at(&mut self, now: u64) {
        let mut remove_ids = Vec::new();
        for (id, request) in &mut self.requests {
            match &request.status {
                RequestStatus::Pending
                    if now.saturating_sub(request.updated_at) >= Self::PENDING_TIMEOUT_MS =>
                {
                    let error = format!(
                        "request timed out after {}",
                        format_duration_ms(now.saturating_sub(request.updated_at))
                    );
                    request.attempts = request.attempts.saturating_add(1);
                    let retry_delay = Self::retry_delay_ms(request.attempts);
                    request.status = RequestStatus::Failed {
                        error,
                        failed_at: now,
                        retry_at: now.saturating_add(retry_delay),
                    };
                    request.updated_at = now;
                    log::warn!(
                        "FETCH Timeout | req={} {} age={} retry_after={}",
                        short_id(*id),
                        format_fetch_range(&request.fetch_type),
                        format_duration_ms(now.saturating_sub(request.created_at)),
                        format_duration_ms(retry_delay)
                    );
                    log::info!(
                        "FETCH PendingRemove | req={} {} reason=timeout",
                        short_id(*id),
                        format_fetch_range(&request.fetch_type)
                    );
                }
                RequestStatus::Completed(ts)
                    if now.saturating_sub(*ts) > Self::COMPLETED_RETENTION_MS =>
                {
                    remove_ids.push(*id);
                }
                RequestStatus::Failed { failed_at, .. }
                    if now.saturating_sub(*failed_at) > Self::FAILED_RETENTION_MS =>
                {
                    remove_ids.push(*id);
                }
                RequestStatus::Superseded { superseded_at, .. }
                    if now.saturating_sub(*superseded_at) > Self::SUPERSEDED_RETENTION_MS =>
                {
                    remove_ids.push(*id);
                }
                _ => {}
            }
        }

        for id in remove_ids {
            if let Some(request) = self.requests.remove(&id) {
                log::debug!(
                    "FETCH Cleanup | req={} {} reason=stale_terminal",
                    short_id(id),
                    format_fetch_range(&request.fetch_type)
                );
            }
        }
    }

    /// Supersede all pending requests. Increments generation ID.
    /// Returns the list of superseded request IDs for emitting terminal events.
    pub fn supersede_all_pending(&mut self, reason: &'static str) -> Vec<Uuid> {
        self.generation_id = self.generation_id.wrapping_add(1);
        let now = chrono::Utc::now().timestamp_millis() as u64;
        let mut superseded_ids = Vec::new();

        for (id, request) in &mut self.requests {
            if request.status == RequestStatus::Pending {
                request.status = RequestStatus::Superseded {
                    reason,
                    superseded_at: now,
                };
                request.updated_at = now;
                superseded_ids.push(*id);
                log::info!(
                    "FETCH Superseded | req={} {} reason={} generation={}",
                    short_id(*id),
                    format_fetch_range(&request.fetch_type),
                    reason,
                    self.generation_id
                );
                log::info!(
                    "FETCH PendingRemove | req={} {} reason=superseded",
                    short_id(*id),
                    format_fetch_range(&request.fetch_type)
                );
            }
        }

        superseded_ids
    }

    /// Check if a request belongs to a stale generation AND is still active.
    /// Returns false for already-terminal requests (Completed, Failed) since
    /// their results have already been applied.
    pub fn is_stale_generation(&self, req_id: Uuid) -> bool {
        if let Some(request) = self.requests.get(&req_id) {
            // Already-terminal requests are not considered stale
            // (their result was already applied before the reset)
            match request.status {
                RequestStatus::Completed(_) | RequestStatus::Failed { .. } => false,
                _ => request.generation != self.generation_id,
            }
        } else {
            // Request not found - treat as stale
            true
        }
    }

    /// Get the generation ID of a specific request.
    pub fn request_generation(&self, req_id: Uuid) -> Option<u64> {
        self.requests.get(&req_id).map(|r| r.generation)
    }

    fn status_counts(&self) -> (usize, usize, usize, usize) {
        self.requests.values().fold(
            (0, 0, 0, 0),
            |(pending, completed, failed, superseded), request| match &request.status {
                RequestStatus::Pending => (pending + 1, completed, failed, superseded),
                RequestStatus::Completed(_) => (pending, completed + 1, failed, superseded),
                RequestStatus::Failed { .. } => (pending, completed, failed + 1, superseded),
                RequestStatus::Superseded { .. } => (pending, completed, failed, superseded + 1),
            },
        )
    }

    fn purge_retryable_failed(&mut self, id: Uuid, request: &FetchRequest, now: u64) {
        let retryable_failed = self
            .requests
            .iter()
            .filter_map(|(existing_id, existing_req)| match &existing_req.status {
                RequestStatus::Failed {
                    error, retry_at, ..
                } if existing_req.same_with(request) && now >= *retry_at => {
                    Some((*existing_id, error.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for (existing_id, error) in retryable_failed {
            if let Some(existing_req) = self.requests.remove(&existing_id) {
                log::info!(
                    "FETCH RetryAllowed | req={} previous_req={} {} previous_error={}",
                    short_id(id),
                    short_id(existing_id),
                    format_fetch_range(&existing_req.fetch_type),
                    error
                );
            }
        }
    }

    fn check_range_conflict(
        &self,
        id: Uuid,
        fetch: &FetchRange,
        now: u64,
        overlap: RangeOverlap<'_>,
    ) -> Option<Result<Option<Uuid>, ReqError>> {
        let RangeOverlap {
            existing_id,
            existing_req,
            existing_from,
            existing_to,
            exact,
            contained,
        } = overlap;
        match &existing_req.status {
            RequestStatus::Pending if exact || contained => {
                let reason = if exact {
                    FetchSuppressionReason::AlreadyPending
                } else {
                    FetchSuppressionReason::CoveredByInflight
                };
                self.set_suppressed(
                    reason,
                    id,
                    fetch,
                    Some(format!(
                        "req={} {}",
                        short_id(existing_id),
                        format_time_range(existing_from, existing_to)
                    )),
                );
                Some(Ok(None))
            }
            RequestStatus::Completed(ts)
                if (exact || contained)
                    && now.saturating_sub(*ts) <= Self::COMPLETED_RETENTION_MS =>
            {
                log::debug!(
                    "FETCH Skipped | reason=completed_cooldown {} existing_req={} existing_range={} age_ms={}",
                    format_fetch_range(fetch),
                    short_id(existing_id),
                    format_time_range(existing_from, existing_to),
                    now.saturating_sub(*ts)
                );
                self.last_suppression
                    .set(Some(FetchSuppressionReason::Throttled));
                Some(Ok(None))
            }
            RequestStatus::Failed {
                error, retry_at, ..
            } if exact => {
                if now >= *retry_at {
                    log::info!(
                        "FETCH RetryAllowed | req={} previous_req={} {} previous_error={}",
                        short_id(id),
                        short_id(existing_id),
                        format_fetch_range(fetch),
                        error
                    );
                    None
                } else {
                    self.set_suppressed(
                        FetchSuppressionReason::RecentFailed,
                        id,
                        fetch,
                        Some(format!(
                            "req={} retry_in={}",
                            short_id(existing_id),
                            format_duration_ms(retry_at.saturating_sub(now))
                        )),
                    );
                    Some(Err(ReqError::Failed(error.clone())))
                }
            }
            _ => None,
        }
    }

    fn check_trade_conflicts(
        &self,
        id: Uuid,
        fetch: &FetchRange,
        now: u64,
    ) -> Option<Result<Option<Uuid>, ReqError>> {
        let FetchRange::Trades(new_from, new_to) = *fetch else {
            return None;
        };
        for (existing_id, existing_req) in &self.requests {
            let FetchRange::Trades(exist_from, exist_to) = existing_req.fetch_type else {
                continue;
            };
            let exact = new_from == exist_from && new_to == exist_to;
            let contained = trades_contained(new_from, new_to, exist_from, exist_to);
            if let Some(outcome) = self.check_range_conflict(
                id,
                fetch,
                now,
                RangeOverlap {
                    existing_id: *existing_id,
                    existing_req,
                    existing_from: exist_from,
                    existing_to: exist_to,
                    exact,
                    contained,
                },
            ) {
                return Some(outcome);
            }
        }
        None
    }

    fn check_bubble_summary_conflicts(
        &self,
        id: Uuid,
        fetch: &FetchRange,
        now: u64,
    ) -> Option<Result<Option<Uuid>, ReqError>> {
        let FetchRange::BubbleSummary {
            from: new_from,
            to: new_to,
            timeframe_ms: new_timeframe,
            ..
        } = *fetch
        else {
            return None;
        };
        for (existing_id, existing_req) in &self.requests {
            let FetchRange::BubbleSummary {
                from: exist_from,
                to: exist_to,
                timeframe_ms: exist_timeframe,
                ..
            } = existing_req.fetch_type
            else {
                continue;
            };
            let exact =
                new_from == exist_from && new_to == exist_to && new_timeframe == exist_timeframe;
            let contained = new_timeframe == exist_timeframe
                && trades_contained(new_from, new_to, exist_from, exist_to);
            if let Some(outcome) = self.check_range_conflict(
                id,
                fetch,
                now,
                RangeOverlap {
                    existing_id: *existing_id,
                    existing_req,
                    existing_from: exist_from,
                    existing_to: exist_to,
                    exact,
                    contained,
                },
            ) {
                return Some(outcome);
            }
        }
        None
    }

    fn resolve_same_request(
        &mut self,
        id: Uuid,
        fetch: &FetchRange,
        request: &FetchRequest,
        now: u64,
    ) -> Option<Result<Option<Uuid>, ReqError>> {
        let (existing_id, existing_req) = self.requests.iter().find_map(|(k, v)| {
            if v.same_with(request) {
                Some((*k, v))
            } else {
                None
            }
        })?;

        Some(match &existing_req.status {
            RequestStatus::Failed {
                error, retry_at, ..
            } => {
                if now >= *retry_at {
                    log::info!(
                        "FETCH RetryAllowed | req={} previous_req={} {} previous_error={}",
                        short_id(id),
                        short_id(existing_id),
                        format_fetch_range(fetch),
                        error
                    );
                    Ok(Some(existing_id))
                } else {
                    self.set_suppressed(
                        FetchSuppressionReason::RecentFailed,
                        id,
                        fetch,
                        Some(format!(
                            "req={} retry_in={}",
                            short_id(existing_id),
                            format_duration_ms(retry_at.saturating_sub(now))
                        )),
                    );
                    Err(ReqError::Failed(error.clone()))
                }
            }
            RequestStatus::Completed(ts) => {
                if now.saturating_sub(*ts) > Self::COMPLETED_RETENTION_MS {
                    log::info!(
                        "FETCH Retry | reason=completed_cache_expired {} existing_req={}",
                        format_fetch_range(fetch),
                        short_id(existing_id)
                    );
                    Ok(Some(existing_id))
                } else {
                    log::debug!(
                        "FETCH Skipped | reason=completed_cooldown {} existing_req={} age_ms={}",
                        format_fetch_range(fetch),
                        short_id(existing_id),
                        now.saturating_sub(*ts)
                    );
                    self.last_suppression
                        .set(Some(FetchSuppressionReason::Throttled));
                    Ok(None)
                }
            }
            RequestStatus::Pending => {
                self.set_suppressed(
                    FetchSuppressionReason::AlreadyPending,
                    id,
                    fetch,
                    Some(format!("req={}", short_id(existing_id))),
                );
                Ok(None)
            }
            RequestStatus::Superseded { .. } => {
                // Previous request was superseded, reactivate with new generation
                if let Some(existing_req) = self.requests.get_mut(&existing_id) {
                    log::info!(
                        "FETCH Reactivate | req={} previous_status=Superseded new_generation={} {}",
                        short_id(existing_id),
                        self.generation_id,
                        format_fetch_range(fetch)
                    );
                    existing_req.status = RequestStatus::Pending;
                    existing_req.generation = self.generation_id;
                    existing_req.updated_at = now;
                    existing_req.attempts = 0;
                }
                Ok(Some(existing_id))
            }
        })
    }

    pub fn add_request_with_id(
        &mut self,
        id: Uuid,
        fetch: FetchRange,
        ticker_info: Option<&TickerInfo>,
    ) -> Result<Option<Uuid>, ReqError> {
        let now = chrono::Utc::now().timestamp_millis() as u64;
        self.cleanup_stale_at(now);
        self.last_suppression.set(None);

        if self.reject_invalid_range(id, &fetch) {
            return Ok(None);
        }
        if self.reject_recent_empty_trade_range(id, &fetch, ticker_info) {
            return Ok(None);
        }

        let request = FetchRequest::new(fetch, now, self.generation_id);
        self.purge_retryable_failed(id, &request, now);

        let (pending, completed, failed, superseded) = self.status_counts();
        log::debug!(
            "FETCH AddRequest | req={} {} map_size={} pending={} completed={} failed={} superseded={}",
            short_id(id),
            format_fetch_range(&fetch),
            self.requests.len(),
            pending,
            completed,
            failed,
            superseded
        );

        if let Some(outcome) = self.check_trade_conflicts(id, &fetch, now) {
            return outcome;
        }
        if let Some(outcome) = self.check_bubble_summary_conflicts(id, &fetch, now) {
            return outcome;
        }
        if let Some(outcome) = self.resolve_same_request(id, &fetch, &request, now) {
            return outcome;
        }

        log::info!(
            "FETCH Queued | {} req={} pending_after={} generation={}",
            format_fetch_range(&fetch),
            short_id(id),
            pending + 1,
            self.generation_id
        );
        self.requests.insert(id, request);
        log::info!(
            "FETCH PendingInsert | req={} {} pending_after={} generation={}",
            short_id(id),
            format_fetch_range(&fetch),
            pending + 1,
            self.generation_id
        );
        Ok(Some(id))
    }

    pub fn mark_completed(&mut self, id: Uuid) {
        if let Some(request) = self.requests.get_mut(&id) {
            // Do not overwrite a terminal status (Superseded, Failed, Completed)
            if matches!(request.status, RequestStatus::Superseded { .. }) {
                log::info!(
                    "FETCH StaleResult | req={} action=discard_already_superseded",
                    short_id(id)
                );
                return;
            }
            if matches!(request.status, RequestStatus::Failed { .. }) {
                log::info!(
                    "FETCH StaleResult | req={} action=discard_already_failed",
                    short_id(id)
                );
                return;
            }
            if matches!(request.status, RequestStatus::Completed(_)) {
                log::debug!(
                    "FETCH StaleResult | req={} action=discard_already_completed",
                    short_id(id)
                );
                return;
            }

            let timestamp = chrono::Utc::now().timestamp_millis() as u64;
            request.status = RequestStatus::Completed(timestamp);
            log::debug!(
                "FETCH Completed | req={} {}",
                short_id(id),
                format_fetch_range(&request.fetch_type)
            );
            log::info!(
                "FETCH PendingRemove | req={} {} reason=completed",
                short_id(id),
                format_fetch_range(&request.fetch_type)
            );
        } else {
            log::warn!("FETCH NotFound | req={}", short_id(id));
        }
    }

    /// Mark a range as terminally empty so it is not immediately requested again.
    pub fn mark_no_data(&mut self, id: Uuid) {
        self.mark_completed(id);
    }

    pub fn mark_failed(&mut self, id: Uuid, error: String) {
        if let Some(request) = self.requests.get_mut(&id) {
            // Do not overwrite a terminal status (Superseded, Completed)
            if matches!(request.status, RequestStatus::Superseded { .. }) {
                log::info!(
                    "FETCH StaleResult | req={} action=discard_already_superseded",
                    short_id(id)
                );
                return;
            }
            if matches!(request.status, RequestStatus::Completed(_)) {
                log::info!(
                    "FETCH StaleResult | req={} action=discard_already_completed",
                    short_id(id)
                );
                return;
            }

            let now = chrono::Utc::now().timestamp_millis() as u64;
            request.attempts = request.attempts.saturating_add(1);
            let retry_delay = Self::retry_delay_ms(request.attempts);
            log::warn!(
                "FETCH Failed | req={} {} error={} retry_after={}",
                short_id(id),
                format_fetch_range(&request.fetch_type),
                error,
                format_duration_ms(retry_delay)
            );
            log::info!(
                "FETCH PendingRemove | req={} {} reason=failed",
                short_id(id),
                format_fetch_range(&request.fetch_type)
            );
            request.status = RequestStatus::Failed {
                error,
                failed_at: now,
                retry_at: now.saturating_add(retry_delay),
            };
            request.updated_at = now;
        } else {
            log::warn!("FETCH NotFound | req={}", short_id(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::Timeframe;

    #[test]
    fn request_kind_lookup_does_not_confuse_oi_with_trades() {
        let mut handler = RequestHandler::default();
        let trade_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1_000), UnixMs::new(2_000)))
            .unwrap()
            .unwrap();
        let oi_id = handler
            .add_request(FetchRange::OpenInterest {
                from: UnixMs::new(1_000),
                to: UnixMs::new(2_000),
                timeframe: Timeframe::M5,
            })
            .unwrap()
            .unwrap();

        assert!(handler.is_trade_request(trade_id));
        assert!(!handler.is_trade_request(oi_id));
    }

    #[test]
    fn test_generation_id_increments_on_supersede() {
        let mut handler = RequestHandler::default();
        assert_eq!(handler.generation_id(), 0);

        // Add a pending request
        let req_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();
        assert_eq!(handler.generation_id(), 0);

        // Supersede should increment generation
        let superseded = handler.supersede_all_pending("settings_changed");
        assert_eq!(superseded.len(), 1);
        assert_eq!(superseded[0], req_id);
        assert_eq!(handler.generation_id(), 1);

        // Second supersede increments again
        handler.supersede_all_pending("settings_changed");
        assert_eq!(handler.generation_id(), 2);
    }

    #[test]
    fn test_mark_completed_does_not_overwrite_superseded() {
        let mut handler = RequestHandler::default();

        let req_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // Supersede the request
        handler.supersede_all_pending("settings_changed");

        // Try to mark as completed - should not overwrite Superseded
        handler.mark_completed(req_id);

        // Verify it's still Superseded, not Completed
        assert!(handler.is_stale_generation(req_id));
    }

    #[test]
    fn test_mark_failed_does_not_overwrite_superseded() {
        let mut handler = RequestHandler::default();

        let req_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // Supersede the request
        handler.supersede_all_pending("settings_changed");

        // Try to mark as failed - should not overwrite Superseded
        handler.mark_failed(req_id, "some error".to_string());

        // Verify it's still stale (Superseded)
        assert!(handler.is_stale_generation(req_id));
    }

    #[test]
    fn test_stale_generation_detection() {
        let mut handler = RequestHandler::default();

        // Add request in generation 0
        let req_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // Request is in current generation
        assert!(!handler.is_stale_generation(req_id));
        assert_eq!(handler.request_generation(req_id), Some(0));

        // Supersede increments generation to 1
        handler.supersede_all_pending("settings_changed");
        assert_eq!(handler.generation_id(), 1);

        // Request from generation 0 is now stale
        assert!(handler.is_stale_generation(req_id));
        assert_eq!(handler.request_generation(req_id), Some(0));
    }

    #[test]
    fn test_supersede_only_affects_pending() {
        let mut handler = RequestHandler::default();

        // Add two requests
        let req1 = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();
        let req2 = handler
            .add_request(FetchRange::Trades(UnixMs::new(3000), UnixMs::new(4000)))
            .unwrap()
            .unwrap();

        // Complete one request
        handler.mark_completed(req1);

        // Supersede should only affect pending requests
        let superseded = handler.supersede_all_pending("settings_changed");
        assert_eq!(superseded.len(), 1);
        assert_eq!(superseded[0], req2);

        // req1 should be Completed, not Superseded
        assert!(!handler.is_stale_generation(req1));
        // req2 should be Superseded (stale)
        assert!(handler.is_stale_generation(req2));
    }

    #[test]
    fn test_timeout_watchdog() {
        let mut handler = RequestHandler::default();

        // Add a request
        let _req_id = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // Simulate time passing beyond timeout
        let future_time = chrono::Utc::now().timestamp_millis() as u64
            + RequestHandler::PENDING_TIMEOUT_MS
            + 1000;
        handler.cleanup_stale_at(future_time);

        // Request should now be Failed with timeout
        // Note: cleanup_stale_at doesn't remove immediately, just changes status
        // It will be removed on next cleanup after FAILED_RETENTION_MS
    }

    #[test]
    fn test_new_request_after_supersede() {
        let mut handler = RequestHandler::default();

        // Add request in generation 0
        let req1 = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // Supersede
        handler.supersede_all_pending("settings_changed");
        assert!(handler.is_stale_generation(req1));

        // Add new request with same range - reactivates the old request
        let req2 = handler
            .add_request(FetchRange::Trades(UnixMs::new(1000), UnixMs::new(2000)))
            .unwrap()
            .unwrap();

        // req2 reuses req1 ID and reactivates it with new generation
        assert_eq!(req1, req2);
        assert!(!handler.is_stale_generation(req1));
        assert_eq!(handler.request_generation(req1), Some(1));

        // A different range gets a new ID in generation 1
        let req3 = handler
            .add_request(FetchRange::Trades(UnixMs::new(3000), UnixMs::new(4000)))
            .unwrap()
            .unwrap();
        assert_ne!(req1, req3);
        assert!(!handler.is_stale_generation(req3));
        assert_eq!(handler.request_generation(req3), Some(1));
    }

    #[test]
    fn test_not_found_request_is_stale() {
        let handler = RequestHandler::default();
        let random_id = Uuid::new_v4();

        // Unknown request should be treated as stale
        assert!(handler.is_stale_generation(random_id));
        assert_eq!(handler.request_generation(random_id), None);
    }
}
