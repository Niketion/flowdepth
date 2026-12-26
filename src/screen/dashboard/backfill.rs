use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use exchange::{UnixMs, adapter::StreamKind};

use crate::connector::fetcher;

use super::stream_index::StreamRouteKey;

/// Minimum gap (ms) to bother backfilling; avoids tiny useless fetches.
pub(super) const MIN_BACKFILL_GAP_MS: u64 = 1_000;
/// Routine reconnect repairs stay silent. Only a meaningful period
/// without live data gets a visible recovery indicator.
pub(super) const RECONNECT_ACTIVITY_THRESHOLD_MS: u64 = 5_000;
/// Keeps each trade worker comfortably below its global timeout. Chunks
/// for the same pane/range are chained and therefore run sequentially.
pub(super) const TRADE_BACKFILL_CHUNK_MS: u64 = 15 * 60 * 1_000;
/// Pending backfill entries older than this are pruned to allow re-fetching.
pub(super) const PENDING_EXPIRY: Duration = Duration::from_secs(30 * 60);

/// Tracks WS disconnect state for deferred backfill computation.
/// Backfill is not decided at disconnect time because the gap is tiny
/// (last_seen → disconnect ≈ 87ms). Instead, we wait for reconnect and
/// compute the real offline gap (last_seen → reconnect_time).
pub(super) struct PendingDisconnect {
    pub(super) disconnected_at: UnixMs,
    /// Per-route last live timestamp at the time of disconnect, with a
    /// representative stream for backfill dispatch.
    pub(super) stream_last_seen: HashMap<StreamRouteKey, (StreamKind, UnixMs)>,
}

impl PendingDisconnect {
    /// Streams and last-seen watermarks to backfill once WS reconnects.
    pub(super) fn reconnect_gap_streams(&self) -> (Vec<StreamKind>, HashMap<StreamKind, UnixMs>) {
        let streams = self
            .stream_last_seen
            .values()
            .map(|(stream, _)| *stream)
            .collect();
        let last_seen = self
            .stream_last_seen
            .values()
            .map(|(stream, last_t)| (*stream, *last_t))
            .collect();
        (streams, last_seen)
    }
}

/// Cohesive reconnect-backfill state and policy.
#[derive(Default)]
pub(super) struct BackfillTracker {
    /// Last live timestamp received per canonical route (trades & klines only).
    /// Used for historical gap backfill after WS disconnects.
    last_live_t: HashMap<StreamRouteKey, UnixMs>,
    /// Tracks recently-queued backfill ranges to prevent duplicate fetches
    /// on repeated disconnects. Key is `(route, from_ms, to_ms)`, value is
    /// the `Instant` when the entry was inserted so stale entries can expire.
    pending_backfills: HashMap<(StreamRouteKey, u64, u64), Instant>,
    /// Abort handles for active backfill trade tasks. Stored to prevent
    /// the tasks from being aborted when the handle is dropped prematurely.
    backfill_handles: Vec<iced::task::Handle>,
    /// Pending WS disconnect awaiting reconnect to compute real backfill gap.
    pending_disconnect: Option<PendingDisconnect>,
}

impl BackfillTracker {
    /// Record a live timestamp for `stream`'s canonical route, keeping the
    /// watermark monotonic. Returns `(previous, current)`.
    pub(super) fn record_live_timestamp(
        &mut self,
        stream: &StreamKind,
        timestamp: UnixMs,
    ) -> (Option<UnixMs>, UnixMs) {
        let route = StreamRouteKey::from_stream(stream);
        match self.last_live_t.get(&route).copied() {
            Some(previous) if previous >= timestamp => (Some(previous), previous),
            previous => {
                self.last_live_t.insert(route, timestamp);
                (previous, timestamp)
            }
        }
    }

    pub(super) fn watermark_count(&self) -> usize {
        self.last_live_t.len()
    }

    #[cfg(test)]
    pub(super) fn watermark(&self, route: StreamRouteKey) -> Option<UnixMs> {
        self.last_live_t.get(&route).copied()
    }

    pub(super) fn has_watermark(&self, route: StreamRouteKey) -> bool {
        self.last_live_t.contains_key(&route)
    }

    pub(super) fn pending_count(&self) -> usize {
        self.pending_backfills.len()
    }

    #[cfg(test)]
    pub(super) fn has_pending_disconnect(&self) -> bool {
        self.pending_disconnect.is_some()
    }

    #[cfg(test)]
    pub(super) fn pending_disconnect(&self) -> Option<&PendingDisconnect> {
        self.pending_disconnect.as_ref()
    }

    /// Records disconnected streams, preserving the earliest `disconnected_at`
    /// and the earliest `last_seen` per canonical route. Depth streams are
    /// stateful snapshots and are skipped.
    pub(super) fn record_pending_disconnect(
        &mut self,
        streams: &[StreamKind],
        disconnected_at: UnixMs,
    ) {
        let mut newly_disconnected = Vec::new();
        for stream in streams {
            if matches!(stream, StreamKind::Depth { .. }) {
                log::info!(
                    "BACKFILL PendingGap | stream={} reason=depth_not_supported",
                    fetcher::format_stream(stream),
                );
                continue;
            }
            let route = StreamRouteKey::from_stream(stream);
            match self.last_live_t.get(&route) {
                Some(&last_t) => {
                    log::info!(
                        "BACKFILL PendingGap | stream={} last_seen={} disconnected_at={}",
                        fetcher::format_stream(stream),
                        fetcher::format_time_short(last_t),
                        fetcher::format_time_short(disconnected_at),
                    );
                    newly_disconnected.push((*stream, route, last_t));
                }
                None => {
                    log::info!(
                        "BACKFILL PendingGap | stream={} last_seen=- disconnected_at={} reason=no_last_seen",
                        fetcher::format_stream(stream),
                        fetcher::format_time_short(disconnected_at),
                    );
                }
            }
        }

        let pending = self
            .pending_disconnect
            .get_or_insert_with(|| PendingDisconnect {
                disconnected_at,
                stream_last_seen: HashMap::new(),
            });
        pending.disconnected_at = pending.disconnected_at.min(disconnected_at);
        for (stream, route, last_t) in newly_disconnected {
            pending
                .stream_last_seen
                .entry(route)
                .and_modify(|(_, existing)| *existing = (*existing).min(last_t))
                .or_insert((stream, last_t));
        }
    }

    pub(super) fn take_pending_disconnect(&mut self) -> Option<PendingDisconnect> {
        self.pending_disconnect.take()
    }

    /// Prune pending entries older than [`PENDING_EXPIRY`]. Returns the
    /// number of removed entries.
    pub(super) fn prune_expired(&mut self, now: Instant) -> usize {
        let Some(cutoff) = now.checked_sub(PENDING_EXPIRY) else {
            return 0;
        };
        let before = self.pending_backfills.len();
        self.pending_backfills
            .retain(|_, inserted_at| *inserted_at > cutoff);
        before.saturating_sub(self.pending_backfills.len())
    }

    /// Find a pending entry for `route` overlapping `[from, to]`.
    pub(super) fn has_pending_overlap(
        &self,
        route: StreamRouteKey,
        from: UnixMs,
        to: UnixMs,
    ) -> Option<(u64, u64)> {
        self.pending_backfills
            .keys()
            .find(|(s, ef, et)| *s == route && *ef <= to.as_u64() && *et >= from.as_u64())
            .map(|(_, ef, et)| (*ef, *et))
    }

    /// Mark a backfill range as pending until it completes or expires.
    pub(super) fn mark_pending(
        &mut self,
        route: StreamRouteKey,
        from: UnixMs,
        to: UnixMs,
        now: Instant,
    ) {
        self.pending_backfills
            .insert((route, from.as_u64(), to.as_u64()), now);
    }

    /// Remove a pending backfill range. Returns true when it was present.
    pub(super) fn clear_pending(
        &mut self,
        route: StreamRouteKey,
        from: UnixMs,
        to: UnixMs,
    ) -> bool {
        self.pending_backfills
            .remove(&(route, from.as_u64(), to.as_u64()))
            .is_some()
    }

    /// Clear every pending entry and abort handle (e.g. cache invalidation).
    pub(super) fn clear_pending_and_handles(&mut self) {
        self.backfill_handles.clear();
        self.pending_backfills.clear();
    }

    /// Clear pending entries, handles, and pending disconnect state.
    #[cfg(test)]
    pub(super) fn reset_pending_state(&mut self) {
        self.pending_backfills.clear();
        self.backfill_handles.clear();
        self.pending_disconnect = None;
    }

    /// Drop stored backfill handles once no backfill is pending.
    /// Returns the number of cleared handles.
    pub(super) fn clear_handles_if_idle(&mut self) -> Option<usize> {
        if self.pending_backfills.is_empty() && !self.backfill_handles.is_empty() {
            let cleared = self.backfill_handles.len();
            self.backfill_handles.clear();
            Some(cleared)
        } else {
            None
        }
    }

    /// Store abort handles for active backfill tasks.
    pub(super) fn extend_handles(&mut self, handles: impl IntoIterator<Item = iced::task::Handle>) {
        self.backfill_handles.extend(handles);
    }
}

/// Canonicalize disconnect watermarks so lookups survive trade metadata
/// updates in the pane or event streams.
pub(super) fn canonical_disconnect_watermarks(
    disconnect_last_seen: &HashMap<StreamKind, UnixMs>,
) -> HashMap<StreamRouteKey, UnixMs> {
    let mut by_route: HashMap<StreamRouteKey, UnixMs> = HashMap::new();
    for (stream, &last_t) in disconnect_last_seen {
        by_route
            .entry(StreamRouteKey::from_stream(stream))
            .and_modify(|existing| *existing = (*existing).min(last_t))
            .or_insert(last_t);
    }
    by_route
}

/// Chunk span for historical backfill of a stream.
pub(super) fn chunk_span_ms(stream: &StreamKind) -> u64 {
    match stream {
        StreamKind::Trades { .. } => TRADE_BACKFILL_CHUNK_MS,
        // Stay below the common 1,000-candle REST response limit
        // and leave headroom for venue boundary differences.
        StreamKind::Kline { timeframe, .. } => {
            timeframe.to_milliseconds().saturating_mul(900).max(1)
        }
        _ => 1,
    }
}

/// Split a missing range into sequential chunks of at most `chunk_span_ms`.
pub(super) fn plan_chunks(from: UnixMs, to: UnixMs, chunk_span_ms: u64) -> Vec<(UnixMs, UnixMs)> {
    let mut chunks = Vec::new();
    let mut chunk_from = from;
    while chunk_from <= to {
        let chunk_to = UnixMs::new(
            chunk_from
                .as_u64()
                .saturating_add(chunk_span_ms.saturating_sub(1))
                .min(to.as_u64()),
        );
        chunks.push((chunk_from, chunk_to));
        if chunk_to == to {
            break;
        }
        chunk_from = chunk_to.saturating_add(1);
    }
    chunks
}

/// Split a trade backfill range into 15-minute sequential chunks.
pub(super) fn plan_trade_chunks(from: UnixMs, to: UnixMs) -> Vec<(UnixMs, UnixMs)> {
    plan_chunks(from, to, TRADE_BACKFILL_CHUNK_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{
        Ticker, TickerInfo, Timeframe,
        adapter::{Exchange, StreamTicksize},
    };

    fn ticker_info(symbol: &str, min_ticksize: f32) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            min_ticksize,
            0.001,
            None,
        )
    }

    fn trades(symbol: &str, min_ticksize: f32) -> StreamKind {
        StreamKind::Trades {
            ticker_info: ticker_info(symbol, min_ticksize),
        }
    }

    fn kline(symbol: &str, timeframe: Timeframe) -> StreamKind {
        StreamKind::Kline {
            ticker_info: ticker_info(symbol, 0.01),
            timeframe,
        }
    }

    fn depth(symbol: &str) -> StreamKind {
        StreamKind::Depth {
            ticker_info: ticker_info(symbol, 0.01),
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        }
    }

    #[test]
    fn live_watermark_is_monotonic_across_trade_metadata_updates() {
        let mut tracker = BackfillTracker::default();
        let old = trades("BTCUSDT", 0.01);
        let updated = trades("BTCUSDT", 0.1);

        assert_eq!(
            tracker.record_live_timestamp(&old, UnixMs::new(1_000)),
            (None, UnixMs::new(1_000))
        );
        assert_eq!(
            tracker.record_live_timestamp(&updated, UnixMs::new(2_000)),
            (Some(UnixMs::new(1_000)), UnixMs::new(2_000))
        );
        assert_eq!(
            tracker.record_live_timestamp(&old, UnixMs::new(1_500)),
            (Some(UnixMs::new(2_000)), UnixMs::new(2_000)),
            "older timestamps must not lower the watermark"
        );

        let route = StreamRouteKey::from_stream(&old);
        assert_eq!(tracker.watermark_count(), 1);
        assert_eq!(tracker.watermark(route), Some(UnixMs::new(2_000)));
        assert!(tracker.has_watermark(route));
    }

    #[test]
    fn pending_disconnect_keeps_earliest_disconnect_and_last_seen() {
        let mut tracker = BackfillTracker::default();
        let old = trades("BTCUSDT", 0.01);
        let updated = trades("BTCUSDT", 0.1);
        let eth = trades("ETHUSDT", 0.01);
        tracker.record_live_timestamp(&old, UnixMs::new(1_000));
        tracker.record_live_timestamp(&eth, UnixMs::new(3_000));

        tracker.record_pending_disconnect(&[old], UnixMs::new(10_000));
        // A partial reconnect group emits live data, then another group disconnects.
        tracker.record_live_timestamp(&updated, UnixMs::new(1_500));
        tracker.record_pending_disconnect(&[updated, eth], UnixMs::new(11_000));

        let pending = tracker.pending_disconnect().expect("pending disconnect");
        assert_eq!(pending.disconnected_at, UnixMs::new(10_000));
        assert_eq!(pending.stream_last_seen.len(), 2);
        let route = StreamRouteKey::from_stream(&old);
        assert_eq!(
            pending.stream_last_seen.get(&route),
            Some(&(old, UnixMs::new(1_000))),
            "canonical route keeps the earliest last_seen"
        );
        let eth_route = StreamRouteKey::from_stream(&eth);
        assert_eq!(
            pending.stream_last_seen.get(&eth_route),
            Some(&(eth, UnixMs::new(3_000)))
        );

        assert!(tracker.has_pending_disconnect());
        let taken = tracker.take_pending_disconnect().expect("taken");
        assert_eq!(taken.disconnected_at, UnixMs::new(10_000));
        assert!(!tracker.has_pending_disconnect());
        assert!(tracker.take_pending_disconnect().is_none());
    }

    #[test]
    fn depth_streams_are_skipped_for_historical_backfill() {
        let mut tracker = BackfillTracker::default();
        let depth = depth("BTCUSDT");
        let trades = trades("BTCUSDT", 0.01);
        tracker.record_live_timestamp(&depth, UnixMs::new(1_000));
        tracker.record_live_timestamp(&trades, UnixMs::new(2_000));

        tracker.record_pending_disconnect(&[depth], UnixMs::new(10_000));
        let pending = tracker.pending_disconnect().expect("pending disconnect");
        assert!(pending.stream_last_seen.is_empty());

        tracker.record_pending_disconnect(&[depth, trades], UnixMs::new(11_000));
        let pending = tracker.pending_disconnect().expect("pending disconnect");
        assert_eq!(pending.stream_last_seen.len(), 1);
        assert!(
            pending
                .stream_last_seen
                .contains_key(&StreamRouteKey::from_stream(&trades))
        );
        assert_eq!(pending.disconnected_at, UnixMs::new(10_000));
    }

    #[test]
    fn trade_chunks_split_every_fifteen_minutes_and_deduplicate_overlaps() {
        let fifteen_min_ms = 15 * 60 * 1_000;
        let end = UnixMs::new(2 * fifteen_min_ms - 1);
        let chunks = plan_trade_chunks(UnixMs::ZERO, end);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0], (UnixMs::new(0), UnixMs::new(fifteen_min_ms - 1)));
        assert_eq!(
            chunks[1],
            (
                UnixMs::new(fifteen_min_ms),
                UnixMs::new(2 * fifteen_min_ms - 1)
            )
        );
        assert_eq!(
            plan_trade_chunks(UnixMs::new(2_000), UnixMs::new(5_000)),
            vec![(UnixMs::new(2_000), UnixMs::new(5_000))]
        );

        let route = StreamRouteKey::from_stream(&trades("BTCUSDT", 0.01));
        let mut tracker = BackfillTracker::default();
        assert_eq!(
            tracker.has_pending_overlap(route, chunks[0].0, chunks[0].1),
            None
        );
        tracker.mark_pending(route, chunks[0].0, chunks[0].1, Instant::now());
        assert_eq!(
            tracker.has_pending_overlap(route, chunks[0].0, chunks[0].1),
            Some((0, fifteen_min_ms - 1))
        );
        assert_eq!(
            tracker.has_pending_overlap(route, UnixMs::new(0), UnixMs::new(10)),
            Some((0, fifteen_min_ms - 1)),
            "overlapping sub-ranges are deduplicated"
        );
        assert_eq!(
            tracker.has_pending_overlap(route, chunks[1].0, chunks[1].1),
            None
        );
        assert_eq!(
            tracker.has_pending_overlap(
                StreamRouteKey::from_stream(&trades("ETHUSDT", 0.01)),
                chunks[0].0,
                chunks[0].1
            ),
            None
        );
        assert!(tracker.clear_pending(route, chunks[0].0, chunks[0].1));
        assert!(!tracker.clear_pending(route, chunks[0].0, chunks[0].1));
        assert_eq!(
            tracker.has_pending_overlap(route, chunks[0].0, chunks[0].1),
            None
        );
    }

    #[test]
    fn kline_chunk_span_stays_below_candle_response_limit() {
        let m1 = kline("BTCUSDT", Timeframe::M1);
        let span = 60_000 * 900;
        assert_eq!(chunk_span_ms(&m1), span);
        let chunks = plan_chunks(UnixMs::ZERO, UnixMs::new(span), chunk_span_ms(&m1));
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0], (UnixMs::ZERO, UnixMs::new(span - 1)));
        assert_eq!(chunks[1], (UnixMs::new(span), UnixMs::new(span)));
    }

    #[test]
    fn pending_entries_expire_after_thirty_minutes() {
        let route = StreamRouteKey::from_stream(&trades("BTCUSDT", 0.01));
        let mut tracker = BackfillTracker::default();
        let base = Instant::now();
        tracker.mark_pending(route, UnixMs::new(0), UnixMs::new(999), base);
        tracker.mark_pending(
            route,
            UnixMs::new(1_000),
            UnixMs::new(2_000),
            base + Duration::from_secs(29 * 60),
        );
        assert_eq!(tracker.pending_count(), 2);

        let before_expiry = base + Duration::from_secs(30 * 60) - Duration::from_millis(1);
        assert_eq!(tracker.prune_expired(before_expiry), 0);
        assert_eq!(tracker.pending_count(), 2);

        assert_eq!(
            tracker.prune_expired(base + Duration::from_secs(30 * 60)),
            1
        );
        assert_eq!(tracker.pending_count(), 1);
        assert_eq!(
            tracker.has_pending_overlap(route, UnixMs::new(0), UnixMs::new(999)),
            None
        );
        assert!(
            tracker
                .has_pending_overlap(route, UnixMs::new(1_000), UnixMs::new(2_000))
                .is_some()
        );

        assert_eq!(
            tracker.prune_expired(base + Duration::from_secs(60 * 60)),
            1
        );
        assert_eq!(tracker.pending_count(), 0);
    }
}
