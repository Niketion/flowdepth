use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    Message,
    backfill::{
        BackfillTracker, MIN_BACKFILL_GAP_MS, RECONNECT_ACTIVITY_THRESHOLD_MS,
        canonical_disconnect_watermarks, chunk_span_ms, plan_chunks, plan_trade_chunks,
    },
    pane,
    stream_index::{PaneKey, StreamIndex, StreamRouteKey, ready_streams},
    streams::{self, StreamCache},
};
use crate::{
    connector::{
        client::DataSources,
        fetcher::{self, FetchRange, FetchedData, InfoKind},
        market::MarketData,
    },
    screen::DashboardError,
    widget::toast::Toast,
    window,
};
use data::{layout::WindowSpec, store::LiveTradeCursor};
use exchange::{
    Kline, TickerInfo, Trade, UnixMs,
    adapter::{StreamKind, UniqueStreams},
    depth::Depth,
};
use iced::{Task, widget::pane_grid};

pub(super) struct PendingTradeFetch {
    ticker: TickerInfo,
    from: UnixMs,
    rows: Vec<Trade>,
    dispatched: LiveTradeCursor,
    started: Instant,
    /// None for reconnect backfill, which intentionally bypasses generation checks.
    generation: Option<u64>,
}

/// Owns pending trade-fetch lifecycle (start, append, finish, cancel, purge).
#[derive(Default)]
pub(super) struct TradeFetchTracker {
    pending: HashMap<(uuid::Uuid, uuid::Uuid), PendingTradeFetch>,
}

impl TradeFetchTracker {
    pub(super) fn start(
        &mut self,
        pane_id: uuid::Uuid,
        req_id: uuid::Uuid,
        fetch: FetchRange,
        stream: Option<StreamKind>,
        ready_streams: &[StreamKind],
        dispatched: LiveTradeCursor,
        generation: Option<u64>,
    ) {
        if let Some((key, pending)) = trade_fetch_entry(
            pane_id,
            req_id,
            fetch,
            stream,
            ready_streams,
            dispatched,
            generation,
        ) {
            self.pending.insert(key, pending);
        }
    }

    pub(super) fn extend(
        &mut self,
        entries: impl IntoIterator<Item = ((uuid::Uuid, uuid::Uuid), PendingTradeFetch)>,
    ) {
        self.pending.extend(entries);
    }

    pub(super) fn append_trades(&mut self, pane_id: uuid::Uuid, data: &FetchedData) {
        let FetchedData::Trades {
            batch,
            until_time,
            req_id,
        } = data
        else {
            return;
        };
        let Some(req_id) = *req_id else {
            return;
        };
        if let Some(pending) = self.pending.get_mut(&(pane_id, req_id)) {
            pending.rows.extend(
                batch
                    .iter()
                    .filter(|trade| trade.time <= *until_time)
                    .copied(),
            );
        }
    }

    /// Complete a pending trade fetch. Returns `None` when the request is not
    /// pending or its kline generation is stale or the pane is missing.
    pub(super) fn finish(
        &mut self,
        pane_id: uuid::Uuid,
        req_id: uuid::Uuid,
        is_valid: impl FnOnce(u64) -> bool,
    ) -> Option<PendingTradeFetch> {
        let pending = self.pending.remove(&(pane_id, req_id))?;
        if let Some(generation) = pending.generation
            && !is_valid(generation)
        {
            log::info!(
                "TRADE HistorySkip | pane={} req={} reason=stale_or_missing_pane",
                fetcher::short_id(pane_id),
                fetcher::short_id(req_id)
            );
            return None;
        }
        Some(pending)
    }

    pub(super) fn cancel(&mut self, pane_id: uuid::Uuid, req_id: Option<uuid::Uuid>) {
        if let Some(req_id) = req_id {
            self.pending.remove(&(pane_id, req_id));
        }
    }

    pub(super) fn cancel_pane(&mut self, pane_id: uuid::Uuid) {
        self.pending.retain(|(id, _), _| *id != pane_id);
    }

    pub(super) fn purge_stale(&mut self, now: Instant) {
        self.pending.retain(|_, pending| {
            now.saturating_duration_since(pending.started) < Duration::from_secs(600)
        });
    }

    #[cfg(test)]
    pub(super) fn pending(
        &self,
        pane_id: uuid::Uuid,
        req_id: uuid::Uuid,
    ) -> Option<&PendingTradeFetch> {
        self.pending.get(&(pane_id, req_id))
    }
}

pub(super) fn sync_stream_index_from_panes(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
) {
    stream_index.reconcile_panes(
        panes
            .iter()
            .map(|(pane, state)| (PaneKey::main(*pane), ready_streams(&state.streams)))
            .chain(popout.iter().flat_map(|(window, (panes, _))| {
                let window = *window;
                panes.iter().map(move |(pane, state)| {
                    (
                        PaneKey::popout(window, *pane),
                        ready_streams(&state.streams),
                    )
                })
            })),
    );
}

pub(super) fn rebuild_streams_from_index(
    stream_index: &StreamIndex,
    unique_streams: &mut UniqueStreams,
) -> Vec<StreamKind> {
    let new_streams = stream_index.iter_streams().copied().collect::<Vec<_>>();
    *unique_streams = UniqueStreams::from(new_streams.iter());
    new_streams
}

pub(super) fn refresh_streams(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
    unique_streams: &mut UniqueStreams,
    stream_cache: &mut StreamCache,
) {
    let old_streams = streams::all_unique_streams(unique_streams, |_| None);
    stream_cache.invalidate_all();
    sync_stream_index_from_panes(panes, popout, stream_index);
    let new_streams = rebuild_streams_from_index(stream_index, unique_streams);
    let added = new_streams
        .iter()
        .filter(|stream| !old_streams.contains(stream))
        .copied()
        .collect::<Vec<_>>();
    let removed = old_streams
        .iter()
        .filter(|stream| !new_streams.contains(stream))
        .copied()
        .collect::<Vec<_>>();

    log::debug!(
        "STREAM Refresh | old_count={} new_count={} added={} removed={}",
        old_streams.len(),
        new_streams.len(),
        added.len(),
        removed.len()
    );
    for stream in &added {
        log::debug!("STREAM Added | stream={}", fetcher::format_stream(stream));
    }
    for stream in &removed {
        log::debug!("STREAM Removed | stream={}", fetcher::format_stream(stream));
    }
}

fn iter_all_panes<'a>(
    panes: &'a pane_grid::State<pane::State>,
    popout: &'a HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
) -> impl Iterator<Item = &'a pane::State> {
    panes.iter().map(|(_, state)| state).chain(
        popout
            .values()
            .flat_map(|(panes, _)| panes.iter().map(|(_, state)| state)),
    )
}

fn iter_all_panes_mut<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
) -> impl Iterator<Item = &'a mut pane::State> {
    panes.iter_mut().map(|(_, state)| state).chain(
        popout
            .values_mut()
            .flat_map(|(panes, _)| panes.iter_mut().map(|(_, state)| state)),
    )
}

fn pane_state_by_uuid<'a>(
    panes: &'a pane_grid::State<pane::State>,
    popout: &'a HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: uuid::Uuid,
) -> Option<&'a pane::State> {
    iter_all_panes(panes, popout).find(|state| state.unique_id() == pane_id)
}

fn pane_state_mut_by_uuid<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: uuid::Uuid,
) -> Option<&'a mut pane::State> {
    iter_all_panes_mut(panes, popout).find(|state| state.unique_id() == pane_id)
}

fn pane_state_mut_for_key<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    key: PaneKey,
) -> Option<&'a mut pane::State> {
    match key.window() {
        None => panes.get_mut(key.pane()),
        Some(window) => popout
            .get_mut(&window)
            .and_then(|(panes, _)| panes.get_mut(key.pane())),
    }
}

pub(super) fn queue_pane_fetch(
    state: &mut pane::State,
    reqs: Vec<fetcher::FetchSpec>,
    data_sources: &DataSources,
    layout_id: uuid::Uuid,
    dispatch_cursor: LiveTradeCursor,
    pending_trade_fetches: &mut Vec<((uuid::Uuid, uuid::Uuid), PendingTradeFetch)>,
) -> Task<Message> {
    let pane_id = state.unique_id();
    let ready_streams = state
        .streams
        .ready_iter()
        .map(|iter| iter.copied().collect::<Vec<_>>())
        .unwrap_or_default();

    let pending_generation = if let pane::Content::Kline { chart: Some(c), .. } = &state.content {
        Some(c.current_generation())
    } else {
        None
    };
    for req in &reqs {
        if let Some(entry) = trade_fetch_entry(
            pane_id,
            req.req_id,
            req.fetch,
            req.stream,
            &ready_streams,
            dispatch_cursor,
            pending_generation,
        ) {
            pending_trade_fetches.push(entry);
        }
    }

    // Get chart generation for stale detection
    let chart_generation = pending_generation.unwrap_or(0);

    fetcher::request_fetch_many(
        data_sources,
        pane_id,
        &ready_streams,
        layout_id,
        reqs.into_iter().map(|r| (r.req_id, r.fetch, r.stream)),
        |handle| {
            if let pane::Content::Kline { chart, .. } = &mut state.content
                && let Some(c) = chart
            {
                c.set_handle(handle);
            }
        },
        chart_generation,
    )
    .map(Message::from)
}

fn trade_ticker(stream: Option<StreamKind>, ready_streams: &[StreamKind]) -> Option<TickerInfo> {
    stream
        .and_then(|stream| match stream {
            StreamKind::Trades { ticker_info } => Some(ticker_info),
            _ => None,
        })
        .or_else(|| {
            ready_streams.iter().find_map(|stream| match stream {
                StreamKind::Trades { ticker_info } => Some(*ticker_info),
                _ => None,
            })
        })
}

fn trade_fetch_entry(
    pane_id: uuid::Uuid,
    req_id: uuid::Uuid,
    fetch: FetchRange,
    stream: Option<StreamKind>,
    ready_streams: &[StreamKind],
    dispatched: LiveTradeCursor,
    generation: Option<u64>,
) -> Option<((uuid::Uuid, uuid::Uuid), PendingTradeFetch)> {
    let FetchRange::Trades(from, _) = fetch else {
        return None;
    };
    let ticker = trade_ticker(stream, ready_streams)?;
    Some((
        (pane_id, req_id),
        PendingTradeFetch {
            ticker,
            from,
            rows: Vec::new(),
            dispatched,
            started: Instant::now(),
            generation,
        },
    ))
}

pub(super) fn update_latest_klines(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
    backfill: &mut BackfillTracker,
    market: &mut MarketData,
    unique_streams: &mut UniqueStreams,
    stream_cache: &mut StreamCache,
    stream: &StreamKind,
    kline: &Kline,
    received_at: UnixMs,
) -> Task<Message> {
    market.insert_kline(stream, *kline);
    // Track last live timestamp for backfill on disconnect.
    let (previous_last_live_t, new_last_live_t) =
        backfill.record_live_timestamp(stream, kline.time);

    let mut found_match = false;
    let mut matched_panes = 0usize;

    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if pane_state.matches_stream(stream) {
            matched_panes += 1;
            if let pane::Content::Comparison(Some(c)) = &mut pane_state.content {
                c.update_latest_kline(&stream.ticker_info(), kline);
            }
            found_match = true;
        }
    }

    sync_klines_from_store(panes, popout, stream_index, market, stream, received_at);

    log::trace!(
        "KLINE LiveRoute | stream={} kline_t={} prev_last_live_t={} new_last_live_t={} matched_panes={matched_panes}",
        fetcher::format_stream(stream),
        fetcher::format_time_short(kline.time),
        fetcher::format_optional_time(previous_last_live_t),
        fetcher::format_optional_time(Some(new_last_live_t))
    );

    if !found_match {
        log::warn!(
            "KLINE NoMatch | stream={} kline_t={} reason=refresh_streams",
            fetcher::format_stream(stream),
            fetcher::format_time_short(kline.time)
        );
        refresh_streams(panes, popout, stream_index, unique_streams, stream_cache);
    }
    Task::none()
}

/// Pane content kinds that legitimately subscribe to a depth stream.
fn is_expected_depth_consumer(content: &pane::Content) -> bool {
    matches!(
        content,
        pane::Content::Heatmap { .. }
            | pane::Content::ShaderHeatmap { .. }
            | pane::Content::Ladder(_)
            | pane::Content::Gex { .. }
    )
}

/// Pane content kinds that legitimately subscribe to a trades stream.
fn is_expected_trade_consumer(content: &pane::Content) -> bool {
    matches!(
        content,
        pane::Content::Heatmap { .. }
            | pane::Content::ShaderHeatmap { .. }
            | pane::Content::Kline { .. }
            | pane::Content::TimeAndSales(_)
            | pane::Content::Ladder(_)
    )
}

pub(super) fn ingest_depth(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
    market: &mut MarketData,
    unique_streams: &mut UniqueStreams,
    stream_cache: &mut StreamCache,
    stream: &StreamKind,
    update_t: UnixMs,
    depth: &Arc<Depth>,
) -> Task<Message> {
    market.insert_depth(stream, update_t, Arc::clone(depth));
    let mut found_match = false;
    let mut matched_panes = 0usize;

    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if pane_state.matches_stream(stream) {
            matched_panes += 1;
            let pane_id = pane_state.unique_id();
            let content_kind = pane_state.content.kind();
            let expected_consumer = is_expected_depth_consumer(&pane_state.content);
            match &mut pane_state.content {
                pane::Content::Heatmap { chart, .. } => {
                    if let Some(c) = chart {
                        c.insert_depth(Arc::clone(depth), update_t);
                    }
                }
                pane::Content::ShaderHeatmap { chart, .. } => {
                    if let Some(c) = chart {
                        c.insert_depth(depth.as_ref(), update_t);
                    }
                }
                pane::Content::Gex {
                    chart: Some(chart), ..
                } => {
                    chart.insert_depth(depth.as_ref(), update_t);
                }
                // Ladder depth is pulled from MarketData in sync_ladders_depth below.
                pane::Content::Ladder(_) => {}
                pane::Content::Gex { chart: None, .. } | pane::Content::Starter => {}
                _ => {
                    debug_assert!(
                        !expected_consumer,
                        "expected depth consumer reached unexpected-chart path"
                    );
                    log::warn!(
                        "No chart found for the stream: {stream:?} pane={} content={:?}",
                        fetcher::short_id(pane_id),
                        content_kind
                    );
                }
            }
            found_match = true;
        }
    }

    sync_ladders_depth(panes, popout, stream_index, market, stream);

    log::trace!(
        "DATA DepthRoute | stream={} update_t={} matched_panes={matched_panes}",
        fetcher::format_stream(stream),
        fetcher::format_time_short(update_t)
    );

    if !found_match {
        log::warn!(
            "DATA DepthNoMatch | stream={} update_t={} reason=refresh_streams",
            fetcher::format_stream(stream),
            fetcher::format_time_short(update_t)
        );
        refresh_streams(panes, popout, stream_index, unique_streams, stream_cache);
    }
    Task::none()
}

pub(super) fn ingest_depth_discontinuous(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
    market: &mut MarketData,
    unique_streams: &mut UniqueStreams,
    stream_cache: &mut StreamCache,
    stream: &StreamKind,
    update_t: UnixMs,
    depth: &Arc<Depth>,
    reason: exchange::DepthDiscontinuityReason,
) -> Task<Message> {
    log::trace!(
        "DATA DepthDiscontinuous | stream={} update_t={} reason={reason:?}",
        fetcher::format_stream(stream),
        fetcher::format_time_short(update_t)
    );
    match reason {
        exchange::DepthDiscontinuityReason::Coalesced => {
            log::trace!(
                "DATA DepthCoalesced | stream={} update_t={} action=ingest_without_gap",
                fetcher::format_stream(stream),
                fetcher::format_time_short(update_t)
            );
        }
        exchange::DepthDiscontinuityReason::Resynced => {
            market.mark_depth_discontinuity(stream);
            for key in stream_index.subscribers(stream) {
                let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
                    continue;
                };
                if !pane_state.matches_stream(stream) {
                    continue;
                }
                match &mut pane_state.content {
                    pane::Content::Heatmap {
                        chart: Some(chart), ..
                    } => chart.mark_depth_discontinuity(),
                    pane::Content::ShaderHeatmap {
                        chart: Some(chart), ..
                    } => chart.mark_depth_discontinuity(),
                    _ => {}
                }
            }
        }
    }
    ingest_depth(
        panes,
        popout,
        stream_index,
        market,
        unique_streams,
        stream_cache,
        stream,
        update_t,
        depth,
    )
}

pub(super) fn ingest_iceberg_events(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    events: &[data::orderflow::iceberg::IcebergEvent],
) {
    if events.is_empty() {
        return;
    }
    for pane_state in iter_all_panes_mut(panes, popout) {
        if let pane::Content::Heatmap {
            chart: Some(chart), ..
        } = &mut pane_state.content
        {
            for event in events {
                chart.insert_iceberg_event(event.clone());
            }
        } else if let pane::Content::ShaderHeatmap {
            chart: Some(chart), ..
        } = &mut pane_state.content
        {
            for event in events {
                chart.insert_iceberg_event(event.clone());
            }
        }
    }
}

pub(super) fn ingest_trades(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &mut StreamIndex,
    backfill: &mut BackfillTracker,
    market: &mut MarketData,
    unique_streams: &mut UniqueStreams,
    stream_cache: &mut StreamCache,
    stream: &StreamKind,
    buffer: Box<[Trade]>,
    update_t: UnixMs,
) -> Task<Message> {
    // Track last live timestamp for backfill on disconnect.
    let last_trade_t = buffer.last().map_or(update_t, |t| t.time);
    let (previous_last_live_t, new_last_live_t) =
        backfill.record_live_timestamp(stream, last_trade_t);

    let live_trade_floor = market.store().live_trade_cursor();
    let mut found_match = false;
    let mut matched_panes = 0usize;
    let mut content_updates = Vec::new();

    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if pane_state.matches_stream(stream) {
            matched_panes += 1;
            match &pane_state.content {
                pane::Content::Heatmap { chart: Some(_), .. } => {
                    content_updates.push("Heatmap");
                }
                pane::Content::ShaderHeatmap { chart: Some(_), .. } => {
                    content_updates.push("ShaderHeatmap");
                }
                pane::Content::Kline { chart: Some(_), .. } => {
                    content_updates.push("Kline");
                }
                pane::Content::TimeAndSales(_) => {
                    // Live trades are pulled from the shared store after ingestion.
                }
                pane::Content::Ladder(Some(_)) => content_updates.push("Ladder"),
                pane::Content::Heatmap { chart: None, .. }
                | pane::Content::ShaderHeatmap { chart: None, .. }
                | pane::Content::Kline { chart: None, .. }
                | pane::Content::Ladder(None)
                | pane::Content::Gex { chart: None, .. }
                | pane::Content::Starter => {}
                _ => {
                    debug_assert!(
                        !is_expected_trade_consumer(&pane_state.content),
                        "expected trade consumer reached unexpected-chart path"
                    );
                    log::warn!(
                        "No chart found for the stream: {stream:?} pane={} content={:?}",
                        fetcher::short_id(pane_state.unique_id()),
                        pane_state.content.kind()
                    );
                }
            }
            found_match = true;
        }
    }

    log::trace!(
        "TRADE LiveRoute | stream={} buffer_len={} first_trade_t={} last_trade_t={} update_t={} prev_last_live_t={} new_last_live_t={} matched_panes={} content_updates={}",
        fetcher::format_stream(stream),
        buffer.len(),
        fetcher::format_optional_time(buffer.first().map(|trade| trade.time)),
        fetcher::format_optional_time(buffer.last().map(|trade| trade.time)),
        fetcher::format_time_short(update_t),
        fetcher::format_optional_time(previous_last_live_t),
        fetcher::format_optional_time(Some(new_last_live_t)),
        matched_panes,
        content_updates.join(",")
    );

    if !found_match {
        log::warn!(
            "TRADE NoMatch | stream={} buffer_len={} update_t={} reason=refresh_streams",
            fetcher::format_stream(stream),
            buffer.len(),
            fetcher::format_time_short(update_t)
        );
        refresh_streams(panes, popout, stream_index, unique_streams, stream_cache);
    }
    market.push_trades(stream.ticker_info(), buffer);
    sync_panes_after_trades(
        panes,
        popout,
        stream_index,
        market,
        stream,
        update_t,
        live_trade_floor,
    );
    Task::none()
}

fn sync_klines_from_store(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &StreamIndex,
    market: &MarketData,
    stream: &StreamKind,
    received_at: UnixMs,
) {
    let store = market.store();
    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if !pane_state.matches_stream(stream) {
            continue;
        }
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane_state.content
        {
            chart.sync_live_kline(store, received_at);
        }
    }
}

fn sync_ladders_depth(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &StreamIndex,
    market: &MarketData,
    stream: &StreamKind,
) {
    let Some(subscription) = data::store::DepthSubscription::from_stream(stream) else {
        return;
    };
    let store = market.store();
    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if !pane_state.matches_stream(stream) {
            continue;
        }
        if let pane::Content::Ladder(Some(panel)) = &mut pane_state.content {
            panel.sync_depth(store, subscription);
        }
    }
}

fn sync_panes_after_trades(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &StreamIndex,
    market: &MarketData,
    stream: &StreamKind,
    update_t: UnixMs,
    floor: LiveTradeCursor,
) {
    let store = market.store();
    let ticker_info = stream.ticker_info();
    for key in stream_index.subscribers(stream) {
        let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
            continue;
        };
        if !pane_state.matches_stream(stream) {
            continue;
        }
        match &mut pane_state.content {
            pane::Content::Kline {
                chart: Some(chart), ..
            } => chart.sync_live_trades(store, ticker_info, floor),
            pane::Content::Heatmap {
                chart: Some(chart), ..
            } => chart.sync_live_trades(store, ticker_info, update_t, floor),
            pane::Content::ShaderHeatmap {
                chart: Some(chart), ..
            } => chart.sync_live_trades(store, ticker_info, update_t, floor),
            pane::Content::Ladder(Some(panel)) => panel.sync_live_trades(store, ticker_info, floor),
            pane::Content::TimeAndSales(Some(panel)) => panel.sync_live_for(store, ticker_info),
            _ => {}
        }
    }
}

pub(super) fn market_streams_connected(
    market: &mut MarketData,
    streams: &[StreamKind],
    now: UnixMs,
) {
    for stream in streams {
        market.stream_connected(stream, now);
    }
}

pub(super) fn market_streams_disconnected(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream_index: &StreamIndex,
    market: &mut MarketData,
    streams: &[StreamKind],
) {
    for stream in streams {
        market.stream_disconnected(stream);
        if !matches!(stream, StreamKind::Depth { .. }) {
            continue;
        }
        for key in stream_index.subscribers(stream) {
            let Some(pane_state) = pane_state_mut_for_key(panes, popout, *key) else {
                continue;
            };
            if !pane_state.matches_stream(stream) {
                continue;
            }
            match &mut pane_state.content {
                pane::Content::Heatmap {
                    chart: Some(chart), ..
                } => chart.mark_depth_discontinuity(),
                pane::Content::ShaderHeatmap {
                    chart: Some(chart), ..
                } => chart.mark_depth_discontinuity(),
                _ => {}
            }
        }
    }
}

pub(super) fn distribute_fetched_data(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    trade_fetches: &mut TradeFetchTracker,
    pane_id: uuid::Uuid,
    data: FetchedData,
    stream_type: StreamKind,
    skip_stale_check: bool,
) -> Task<Message> {
    if let Some(pane_state) = pane_state_by_uuid(panes, popout, pane_id)
        && pane_state.streams.ready_iter().is_some()
        && !pane_state.matches_stream(&stream_type)
    {
        log::debug!(
            "FETCH StreamMismatch | pane={} stream={} action=discard",
            fetcher::short_id(pane_id),
            fetcher::format_stream(&stream_type)
        );
        return Task::none();
    }

    // Check for stale generation before applying any data
    if !skip_stale_check {
        if discard_stale_fetch(panes, popout, trade_fetches, pane_id, &data) {
            return Task::none();
        }
        trade_fetches.append_trades(pane_id, &data);
    }

    match data {
        FetchedData::Trades {
            batch,
            until_time,
            req_id,
        } => {
            let _ = distribute_trades(
                panes,
                popout,
                pane_id,
                &batch,
                until_time,
                req_id,
                &stream_type,
            );
        }
        FetchedData::BubbleSummary {
            data,
            range,
            trades_seen,
            raw_discarded,
            req_id,
        } => {
            log::debug!(
                "BUBBLE Summary Distribute | pane={} req={} stream={} range={} candles={} trades_seen={} raw_discarded={}",
                fetcher::short_id(pane_id),
                fetcher::format_req_id(req_id),
                fetcher::format_stream(&stream_type),
                fetcher::format_time_range(range.0, range.1),
                data.len(),
                trades_seen,
                raw_discarded
            );
            if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
                pane_state.status = pane::Status::Ready;
                if let pane::Content::Kline { chart: Some(c), .. } = &mut pane_state.content {
                    c.insert_bubble_summaries(
                        data,
                        range.0,
                        range.1,
                        trades_seen,
                        raw_discarded,
                        req_id,
                    );
                }
            }
        }
        FetchedData::Klines { data, req_id } => {
            log::debug!(
                "DATA Klines Distribute | pane={} req={} stream={} count={} first={} last={}",
                fetcher::short_id(pane_id),
                fetcher::format_req_id(req_id),
                fetcher::format_stream(&stream_type),
                data.len(),
                fetcher::format_optional_time(data.first().map(|kline| kline.time)),
                fetcher::format_optional_time(data.last().map(|kline| kline.time))
            );
            if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
                pane_state.status = pane::Status::Ready;

                if let StreamKind::Kline {
                    timeframe,
                    ticker_info,
                } = stream_type
                {
                    pane_state.insert_hist_klines(req_id, timeframe, ticker_info, &data);
                }
            }
        }
        FetchedData::OI { data, req_id } => {
            log::debug!(
                "DATA OI Distribute | pane={} req={} stream={} count={}",
                fetcher::short_id(pane_id),
                fetcher::format_req_id(req_id),
                fetcher::format_stream(&stream_type),
                data.len()
            );
            if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
                pane_state.status = pane::Status::Ready;

                if let StreamKind::Kline { .. } = stream_type {
                    pane_state.insert_hist_oi(req_id, &data);
                }
            }
        }
    }

    Task::none()
}

fn distribute_trades(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: uuid::Uuid,
    batch: &[Trade],
    until_time: UnixMs,
    req_id: Option<uuid::Uuid>,
    stream_type: &StreamKind,
) -> Task<Message> {
    let last_trade_time = batch.last().map_or(UnixMs::ZERO, |trade| trade.time);
    let received = batch.len();
    let first_received = batch.first().map(|trade| trade.time);
    let last_received = batch.last().map(|trade| trade.time);

    if last_trade_time < until_time {
        log::debug!(
            "DATA Trades Distribute | pane={} req={} stream={} received={} inserted={} dropped_after_until=0 until_time={} first_received={} last_received={}",
            fetcher::short_id(pane_id),
            fetcher::format_req_id(req_id),
            fetcher::format_stream(stream_type),
            received,
            received,
            fetcher::format_time_short(until_time),
            fetcher::format_optional_time(first_received),
            fetcher::format_optional_time(last_received)
        );
        if let Err(reason) = insert_fetched_trades(panes, popout, pane_id, batch, false, req_id) {
            return handle_error(panes, popout, Some(pane_id), &reason);
        }
    } else {
        let filtered_batch = batch
            .iter()
            .filter(|trade| trade.time <= until_time)
            .copied()
            .collect::<Vec<_>>();
        let dropped_after_until = received.saturating_sub(filtered_batch.len());

        log::debug!(
            "DATA Trades Distribute | pane={} req={} stream={} received={received} inserted={} dropped_after_until={dropped_after_until} until_time={} first_received={} last_received={}",
            fetcher::short_id(pane_id),
            fetcher::format_req_id(req_id),
            fetcher::format_stream(stream_type),
            filtered_batch.len(),
            fetcher::format_time_short(until_time),
            fetcher::format_optional_time(first_received),
            fetcher::format_optional_time(last_received)
        );

        if let Err(reason) =
            insert_fetched_trades(panes, popout, pane_id, &filtered_batch, true, req_id)
        {
            return handle_error(panes, popout, Some(pane_id), &reason);
        }
    }
    Task::none()
}

fn discard_stale_fetch(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    trade_fetches: &mut TradeFetchTracker,
    pane_id: uuid::Uuid,
    data: &FetchedData,
) -> bool {
    let req_id = match data {
        FetchedData::Trades { req_id, .. }
        | FetchedData::BubbleSummary { req_id, .. }
        | FetchedData::Klines { req_id, .. }
        | FetchedData::OI { req_id, .. } => *req_id,
    };
    let Some(req_id) = req_id else {
        return false;
    };
    let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) else {
        return false;
    };
    let pane::Content::Kline { chart: Some(c), .. } = &mut pane_state.content else {
        return false;
    };
    if !c.is_fetch_stale(req_id) {
        return false;
    }
    let request_gen = c.request_generation(req_id);
    let current_gen = c.current_generation();
    log::info!(
        "FETCH StaleResult | req={} request_generation={} current_generation={} action=discard",
        fetcher::short_id(req_id),
        request_gen.map_or("-".to_string(), |g| g.to_string()),
        current_gen
    );
    // Mark the request as completed to clean up pending state
    c.mark_trade_request_completed(req_id);
    trade_fetches.cancel(pane_id, Some(req_id));
    true
}

fn insert_fetched_trades(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: uuid::Uuid,
    trades: &[Trade],
    is_batches_done: bool,
    _req_id: Option<uuid::Uuid>,
) -> Result<(), DashboardError> {
    let pane_state = pane_state_mut_by_uuid(panes, popout, pane_id).ok_or_else(|| {
        DashboardError::Unknown("No matching pane state found for fetched trades".to_string())
    })?;

    match &mut pane_state.content {
        pane::Content::Kline { chart, .. } => {
            if let Some(c) = chart {
                // Update loading status
                match &mut pane_state.status {
                    pane::Status::Loading {
                        info: InfoKind::FetchingTrades(count),
                        ..
                    } => {
                        *count += trades.len();
                    }
                    _ => {
                        pane_state.status = pane::Status::Loading {
                            info: InfoKind::FetchingTrades(trades.len()),
                            source: pane::LoadingSource::Historical,
                        };
                    }
                }

                c.insert_raw_trades(trades.to_owned(), is_batches_done);

                if is_batches_done {
                    // NOTE: Do NOT mark request completed here.
                    // complete_fetch() -> complete_trade_fetch() handles that,
                    // avoiding the double PendingRemove + StaleResult log.
                    pane_state.status = pane::Status::Ready;
                }
                Ok(())
            } else {
                log::debug!(
                    "FETCH TradesSkip | pane={} content=Kline(no_chart) reason=no_chart",
                    fetcher::short_id(pane_id)
                );
                Ok(())
            }
        }
        // Non-Kline panes cannot consume fetched trades.
        // This is an internal routing mismatch, not a user error.
        _ => {
            log::debug!(
                "FETCH TradesSkip | pane={} content={} reason=unsupported_content_type",
                fetcher::short_id(pane_id),
                pane_state.content
            );
            Ok(())
        }
    }
}

fn handle_error(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: Option<uuid::Uuid>,
    err: &DashboardError,
) -> Task<Message> {
    match pane_id {
        Some(id) => {
            if let Some(state) = pane_state_mut_by_uuid(panes, popout, id) {
                state.status = pane::Status::Ready;
                state.notifications.push(Toast::error(err.to_string()));
            }
            Task::none()
        }
        _ => Task::done(Message::Notification(Toast::error(err.to_string()))),
    }
}

pub(super) fn complete_fetch(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane_id: uuid::Uuid,
    req_id: Option<uuid::Uuid>,
    fetch: Option<fetcher::FetchRange>,
    trade_outcome: Option<fetcher::TradeFetchOutcome>,
) {
    let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) else {
        log::warn!(
            "FETCH Complete | pane={} req={} fetch={} found=false reason=no_pane",
            fetcher::short_id(pane_id),
            fetcher::format_req_id(req_id),
            fetcher::format_fetch_range_compact(fetch)
        );
        return;
    };

    let mut chart_found = false;
    if let Some(fetcher::FetchRange::Trades(from, to)) = fetch
        && let pane::Content::Kline { chart: Some(c), .. } = &mut pane_state.content
    {
        chart_found = true;
        c.complete_trade_fetch(
            req_id,
            Some(fetcher::FetchRange::Trades(from, to)),
            trade_outcome.unwrap_or_default(),
        );
    }

    log::debug!(
        "FETCH Complete | pane={} req={} fetch={} found=true chart_found={chart_found}",
        fetcher::short_id(pane_id),
        fetcher::format_req_id(req_id),
        fetcher::format_fetch_range_compact(fetch)
    );
    pane_state.status = pane::Status::Ready;
}

pub(super) fn apply_backfill_update(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    market: &mut MarketData,
    trade_fetches: &mut TradeFetchTracker,
    pane_ids: Vec<uuid::Uuid>,
    stream: StreamKind,
    show_activity: bool,
    update: fetcher::FetchUpdate,
) {
    match update {
        fetcher::FetchUpdate::Status { pane_id, status } => apply_backfill_status(
            panes,
            popout,
            backfill,
            market,
            trade_fetches,
            pane_ids,
            stream,
            show_activity,
            pane_id,
            status,
        ),
        fetcher::FetchUpdate::Data { pane_id, data, .. } => apply_backfill_data(
            panes,
            popout,
            trade_fetches,
            pane_ids,
            stream,
            show_activity,
            pane_id,
            data,
        ),
        fetcher::FetchUpdate::Error {
            pane_id,
            error,
            req_id,
            fetch,
        } => apply_backfill_error(
            panes,
            popout,
            backfill,
            trade_fetches,
            pane_ids,
            stream,
            pane_id,
            error,
            req_id,
            fetch,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_backfill_status(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    market: &mut MarketData,
    trade_fetches: &mut TradeFetchTracker,
    pane_ids: Vec<uuid::Uuid>,
    stream: StreamKind,
    show_activity: bool,
    pane_id: uuid::Uuid,
    status: fetcher::FetchTaskStatus,
) {
    match status {
        fetcher::FetchTaskStatus::Loading(info) => {
            log::debug!(
                "BACKFILL Update | kind=Loading stream={} pane_ids={} info={info:?}",
                fetcher::format_stream(&stream),
                pane_ids.len()
            );
            if show_activity {
                for pane_id in pane_ids {
                    if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
                        pane_state.status = pane::Status::Loading {
                            info,
                            source: pane::LoadingSource::Reconnect,
                        };
                    }
                }
            }
        }
        fetcher::FetchTaskStatus::Completed {
            req_id,
            fetch,
            trade_outcome,
        } => {
            finish_trade_fetch(
                panes,
                popout,
                market,
                trade_fetches,
                pane_id,
                req_id,
                fetch,
                trade_outcome,
            );
            log::info!(
                "BACKFILL Completed | stream={} pane_ids={} req={} fetch={} tail={}",
                fetcher::format_stream(&stream),
                pane_ids.len(),
                fetcher::format_req_id(req_id),
                fetcher::format_fetch_range_compact(fetch),
                trade_outcome
                    .and_then(|outcome| outcome.unfilled_tail)
                    .map(|(f, t)| fetcher::format_time_range(f, t))
                    .unwrap_or_else(|| "-".to_string())
            );
            if let Some(fetch) = fetch {
                clear_pending_backfill(backfill, stream, fetch);
                log::info!(
                    "BACKFILL PendingRemove | stream={} fetch={} reason=completed",
                    fetcher::format_stream(&stream),
                    fetcher::format_fetch_range(&fetch)
                );
            }

            // Backfill completion: mark covered ranges on each pane
            // without going through per-pane RequestHandler.
            // Only mark panes that support the fetched data type.
            for pane_id in pane_ids {
                if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
                    let supports = fetch
                        .map(|f| pane_state.supports_fetch_range(&f))
                        .unwrap_or(true);

                    if supports {
                        pane_state
                            .mark_backfill_completed(fetch, trade_outcome.unwrap_or_default());
                        pane_state.status = pane::Status::Ready;
                    } else {
                        log::debug!(
                            "BACKFILL CompletionSkip | pane={} content={} reason=unsupported_fetch_range",
                            fetcher::short_id(pane_id),
                            pane_state.content
                        );
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_backfill_data(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    trade_fetches: &mut TradeFetchTracker,
    pane_ids: Vec<uuid::Uuid>,
    stream: StreamKind,
    show_activity: bool,
    pane_id: uuid::Uuid,
    data: FetchedData,
) {
    trade_fetches.append_trades(pane_id, &data);
    let data_summary = fetched_data_summary(&data);
    log::debug!(
        "BACKFILL Update | kind=Data stream={} pane_ids={} data={}",
        fetcher::format_stream(&stream),
        pane_ids.len(),
        data_summary
    );
    for pane_id in pane_ids {
        // Check if this pane supports the fetched data type
        let supports = pane_state_by_uuid(panes, popout, pane_id)
            .map(|s| s.supports_fetched_data(&data))
            .unwrap_or(false);

        if !supports {
            log::debug!(
                "BACKFILL DataSkip | pane={} stream={} data={} reason=unsupported_fetched_data",
                fetcher::short_id(pane_id),
                fetcher::format_stream(&stream),
                data_summary_type(&data)
            );
            continue;
        }

        let _ = distribute_fetched_data(
            panes,
            popout,
            trade_fetches,
            pane_id,
            data.clone(),
            stream,
            true, // backfill: skip stale generation check
        );

        // Backfill data insertion normally toggles the pane's
        // historical loading state. Restore the reconnect context,
        // or keep short routine repairs entirely silent.
        if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
            if show_activity {
                let received = match &pane_state.status {
                    pane::Status::Loading {
                        info: InfoKind::FetchingTrades(count),
                        ..
                    } => *count,
                    _ => match &data {
                        FetchedData::Trades { batch, .. } => batch.len(),
                        _ => 0,
                    },
                };
                pane_state.status = pane::Status::Loading {
                    info: match stream {
                        StreamKind::Trades { .. } => InfoKind::FetchingTrades(received),
                        StreamKind::Kline { .. } => InfoKind::FetchingKlines,
                        StreamKind::Depth { .. } => continue,
                    },
                    source: pane::LoadingSource::Reconnect,
                };
            } else {
                pane_state.status = pane::Status::Ready;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_backfill_error(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    trade_fetches: &mut TradeFetchTracker,
    pane_ids: Vec<uuid::Uuid>,
    stream: StreamKind,
    pane_id: uuid::Uuid,
    error: String,
    req_id: Option<uuid::Uuid>,
    fetch: Option<fetcher::FetchRange>,
) {
    trade_fetches.cancel(pane_id, req_id);
    // For backfill, skip stale generation check since requests
    // are tracked globally (pending_backfills), not per-pane.
    let is_timeout = error.contains("TimedOut") || error.contains("timed out");
    if is_timeout {
        log::error!(
            "BACKFILL Timeout | stream={} pane_ids={} source_pane={} req={} fetch={} error={}",
            fetcher::format_stream(&stream),
            pane_ids.len(),
            fetcher::short_id(pane_id),
            fetcher::format_req_id(req_id),
            fetcher::format_fetch_range_compact(fetch),
            error
        );
    } else {
        log::warn!(
            "BACKFILL Failed | stream={} pane_ids={} source_pane={} req={} fetch={} error={}",
            fetcher::format_stream(&stream),
            pane_ids.len(),
            fetcher::short_id(pane_id),
            fetcher::format_req_id(req_id),
            fetcher::format_fetch_range_compact(fetch),
            error
        );
    }
    if let Some(fetch) = fetch {
        clear_pending_backfill(backfill, stream, fetch);
        log::info!(
            "BACKFILL PendingRemove | stream={} fetch={} reason={}",
            fetcher::format_stream(&stream),
            fetcher::format_fetch_range(&fetch),
            if is_timeout { "timeout" } else { "failed" }
        );
    }

    // Set all affected panes to Ready (don't call mark_fetch_failed
    // since backfill requests aren't in per-pane RequestHandler).
    for target_pane_id in &pane_ids {
        if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, *target_pane_id) {
            pane_state.status = pane::Status::Ready;
        }
    }

    if let Some(pane_state) = pane_state_mut_by_uuid(panes, popout, pane_id) {
        pane_state.status = pane::Status::Ready;
        pane_state.notifications.push(Toast::error(
            DashboardError::Fetch(error, req_id).to_string(),
        ));
    }
}

fn fetched_data_summary(data: &FetchedData) -> String {
    match data {
        FetchedData::Trades { batch, req_id, .. } => {
            format!(
                "Trades:req={}:count={}",
                fetcher::format_req_id(*req_id),
                batch.len()
            )
        }
        FetchedData::BubbleSummary { data, req_id, .. } => {
            format!(
                "BubbleSummary:req={}:candles={}:candidates={}",
                fetcher::format_req_id(*req_id),
                data.len(),
                data.iter()
                    .map(|summary| summary.candidates.len())
                    .sum::<usize>()
            )
        }
        FetchedData::Klines { data, req_id } => {
            format!(
                "Klines:req={}:count={}",
                fetcher::format_req_id(*req_id),
                data.len()
            )
        }
        FetchedData::OI { data, req_id } => {
            format!(
                "OI:req={}:count={}",
                fetcher::format_req_id(*req_id),
                data.len()
            )
        }
    }
}

/// Returns a short type label for fetched data (for logging).
fn data_summary_type(data: &FetchedData) -> &'static str {
    match data {
        FetchedData::Trades { .. } => "Trades",
        FetchedData::BubbleSummary { .. } => "BubbleSummary",
        FetchedData::Klines { .. } => "Klines",
        FetchedData::OI { .. } => "OI",
    }
}

fn clear_pending_backfill(
    backfill: &mut BackfillTracker,
    stream: StreamKind,
    fetch: fetcher::FetchRange,
) {
    let (from, to) = match fetch {
        fetcher::FetchRange::Kline(from, to) | fetcher::FetchRange::Trades(from, to) => (from, to),
        fetcher::FetchRange::OpenInterest { from, to, .. } => (from, to),
        fetcher::FetchRange::BubbleSummary { from, to, .. } => (from, to),
    };

    let removed = backfill.clear_pending(StreamRouteKey::from_stream(&stream), from, to);
    log::debug!(
        "BACKFILL ClearPending | stream={} range={} removed={removed}",
        fetcher::format_stream(&stream),
        fetcher::format_time_range(from, to)
    );
}

pub(super) fn finish_trade_fetch(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    market: &mut MarketData,
    trade_fetches: &mut TradeFetchTracker,
    pane_id: uuid::Uuid,
    req_id: Option<uuid::Uuid>,
    fetch: Option<FetchRange>,
    trade_outcome: Option<fetcher::TradeFetchOutcome>,
) {
    let (Some(req_id), Some(FetchRange::Trades(_, to))) = (req_id, fetch) else {
        return;
    };
    let valid = |generation: u64| {
        pane_state_by_uuid(panes, popout, pane_id).is_some_and(|pane_state| {
            match &pane_state.content {
                pane::Content::Kline {
                    chart: Some(chart), ..
                } => chart.current_generation() == generation && !chart.is_fetch_stale(req_id),
                _ => false,
            }
        })
    };
    let Some(pending) = trade_fetches.finish(pane_id, req_id, valid) else {
        return;
    };
    let covered_to = trade_outcome
        .and_then(|outcome| outcome.unfilled_tail)
        .map_or(to, |(tail_from, _)| tail_from.min(to));
    if covered_to > pending.from {
        market.insert_trade_history(
            pending.ticker,
            pending.from,
            covered_to,
            pending.rows,
            pending.dispatched,
        );
    }
}

struct BackfillWindow {
    last_t: UnixMs,
    from: UnixMs,
    to: UnixMs,
    gap_ms: u64,
    show_activity: bool,
}

fn resolve_backfill_window(
    backfill: &BackfillTracker,
    stream: &StreamKind,
    route: StreamRouteKey,
    disconnect_last_seen_by_route: &HashMap<StreamRouteKey, UnixMs>,
    now: UnixMs,
) -> Option<BackfillWindow> {
    // Depth streams are stateful snapshots; no historical gap to fill.
    if matches!(stream, StreamKind::Depth { .. }) {
        log::info!(
            "BACKFILL Decision | stream={} has_last_seen={} last_seen=- full_from=- full_to={} gap_ms=0 capped=false grouped_panes=0 registered_panes=0 reason=depth_not_supported",
            fetcher::format_stream(stream),
            backfill.has_watermark(route),
            fetcher::format_time_short(now)
        );
        return None;
    }

    if let StreamKind::Trades { ticker_info } = stream
        && !fetcher::is_trade_fetch_enabled_for(ticker_info.exchange())
    {
        log::info!(
            "BACKFILL Decision | stream={} has_last_seen={} last_seen=- full_from=- full_to={} gap_ms=0 capped=false grouped_panes=0 registered_panes=0 reason=trade_fetch_disabled",
            fetcher::format_stream(stream),
            backfill.has_watermark(route),
            fetcher::format_time_short(now)
        );
        return None;
    }

    // Always use the timestamp captured at disconnect. A subset of WS
    // groups may reconnect and emit live events before the aggregate
    // connection is complete; using the current last_live_t here would
    // skip that stream's actual offline interval.
    let last_t = match disconnect_last_seen_by_route.get(&route) {
        Some(&t) => t,
        None => {
            log::info!(
                "BACKFILL Decision | stream={} has_last_seen=false last_seen=- full_from=- full_to={} gap_ms=0 capped=false grouped_panes=0 registered_panes=0 reason=no_last_seen",
                fetcher::format_stream(stream),
                fetcher::format_time_short(now)
            );
            return None;
        }
    };

    let full_from = last_t.saturating_add(1);
    let full_to = now;
    let gap_ms = full_to.saturating_diff(full_from);
    let show_activity = gap_ms >= RECONNECT_ACTIVITY_THRESHOLD_MS;

    if gap_ms < MIN_BACKFILL_GAP_MS {
        log::info!(
            "BACKFILL Decision | stream={} has_last_seen=true last_seen={} full_from={} full_to={} gap_ms={gap_ms} capped=false grouped_panes=0 registered_panes=0 reason=gap_too_small",
            fetcher::format_stream(stream),
            fetcher::format_time_short(last_t),
            fetcher::format_time_short(full_from),
            fetcher::format_time_short(full_to)
        );
        return None;
    }

    Some(BackfillWindow {
        last_t,
        from: full_from,
        to: full_to,
        gap_ms,
        show_activity,
    })
}

fn collect_backfill_pane_groups(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    stream: &StreamKind,
    from: UnixMs,
    to: UnixMs,
) -> HashMap<(UnixMs, UnixMs), Vec<uuid::Uuid>> {
    let mut grouped_panes: HashMap<(UnixMs, UnixMs), Vec<uuid::Uuid>> = HashMap::new();

    for pane_state in iter_all_panes(panes, popout) {
        if !pane_state.matches_stream(stream) {
            continue;
        }

        // Check if this pane supports fetched data for this stream type
        let fetch_range = match stream {
            StreamKind::Trades { .. } => FetchRange::Trades(from, to),
            StreamKind::Kline { .. } => FetchRange::Kline(from, to),
            _ => continue,
        };

        if !pane_state.supports_fetch_range(&fetch_range) {
            log::debug!(
                "BACKFILL PaneSkip | stream={} pane={} content={} reason=unsupported_fetch_range",
                fetcher::format_stream(stream),
                fetcher::short_id(pane_state.unique_id()),
                pane_state.content
            );
            continue;
        }

        let pane_id = pane_state.unique_id();
        let Some((missing_from, missing_to)) = (match stream {
            StreamKind::Trades { .. } => pane_state.missing_trade_range(from, to),
            StreamKind::Kline { .. } => Some((from, to)),
            _ => None,
        }) else {
            log::debug!(
                "BACKFILL PaneCovered | stream={} pane={} requested_range={} reason=no_missing_range",
                fetcher::format_stream(stream),
                fetcher::short_id(pane_id),
                fetcher::format_time_range(from, to)
            );
            continue;
        };

        log::debug!(
            "BACKFILL PaneMissing | stream={} pane={} missing_range={}",
            fetcher::format_stream(stream),
            fetcher::short_id(pane_id),
            fetcher::format_time_range(missing_from, missing_to)
        );
        grouped_panes
            .entry((missing_from, missing_to))
            .or_default()
            .push(pane_id);
    }

    grouped_panes
}

#[allow(clippy::too_many_arguments)]
fn plan_group_backfill(
    backfill: &mut BackfillTracker,
    data_sources: &DataSources,
    layout_id: uuid::Uuid,
    stream: &StreamKind,
    route: StreamRouteKey,
    window: &BackfillWindow,
    missing_from: UnixMs,
    missing_to: UnixMs,
    pane_ids: Vec<uuid::Uuid>,
    reason: &str,
    new_backfill_handles: &mut Vec<iced::task::Handle>,
) -> Option<Task<Message>> {
    let chunk_ranges = match stream {
        StreamKind::Trades { .. } => plan_trade_chunks(missing_from, missing_to),
        _ => plan_chunks(missing_from, missing_to, chunk_span_ms(stream)),
    };

    log::info!(
        "BACKFILL Plan | stream={} missing_range={} chunks={} execution=sequential panes={}",
        fetcher::format_stream(stream),
        fetcher::format_time_range(missing_from, missing_to),
        chunk_ranges.len(),
        pane_ids.len()
    );

    let mut sequential_task: Task<Message> = Task::none();
    let mut queued_chunks = 0usize;
    let show_activity = window.show_activity;

    for (chunk_from, chunk_to) in chunk_ranges {
        if let Some((ef, et)) = backfill.has_pending_overlap(route, chunk_from, chunk_to) {
            log::info!(
                "BACKFILL Decision | stream={} has_last_seen=true last_seen={} full_from={} full_to={} gap_ms={} capped=false grouped_panes={} missing_range={} pending_overlap={} registered_panes=0 reason=already_pending",
                fetcher::format_stream(stream),
                fetcher::format_time_short(window.last_t),
                fetcher::format_time_short(window.from),
                fetcher::format_time_short(window.to),
                window.gap_ms,
                pane_ids.len(),
                fetcher::format_time_range(chunk_from, chunk_to),
                fetcher::format_time_range(UnixMs::new(ef), UnixMs::new(et))
            );
            continue;
        }

        backfill.mark_pending(route, chunk_from, chunk_to, Instant::now());

        let req_id = uuid::Uuid::new_v4();
        let fetch = match stream {
            StreamKind::Trades { .. } => FetchRange::Trades(chunk_from, chunk_to),
            StreamKind::Kline { .. } => FetchRange::Kline(chunk_from, chunk_to),
            _ => continue,
        };

        // Backfill uses global pending_backfills for dedup; do NOT
        // register the request in per-pane RequestHandlers. Register
        // pending trade data only when this chained chunk starts.
        let pane_id = pane_ids[0];
        let target_panes = pane_ids.clone();

        log::info!(
            "BACKFILL Queued | stream={} has_last_seen=true last_seen={} full_from={} full_to={} gap_ms={} capped=false grouped_panes={} req={} fetch_range={} reason={reason}",
            fetcher::format_stream(stream),
            fetcher::format_time_short(window.last_t),
            fetcher::format_time_short(window.from),
            fetcher::format_time_short(window.to),
            window.gap_ms,
            target_panes.len(),
            fetcher::short_id(req_id),
            fetcher::format_time_range(chunk_from, chunk_to),
        );

        let ready_streams = vec![*stream];
        let stream_kind = *stream;
        let start_message = Message::BackfillChunkStarted {
            pane_id,
            req_id,
            stream: stream_kind,
            fetch,
        };
        let task = fetcher::request_fetch(
            data_sources,
            pane_id,
            &ready_streams,
            layout_id,
            req_id,
            fetch,
            Some(*stream),
            &mut |handle| {
                // Store the abort handle to prevent the backfill
                // task from being aborted while it is queued.
                new_backfill_handles.push(handle);
            },
            0,
        );

        log::info!(
            "BACKFILL FetchStart | req={} stream={} range={} target_panes={} execution=sequential",
            fetcher::short_id(req_id),
            fetcher::format_stream(&stream_kind),
            fetcher::format_time_range(chunk_from, chunk_to),
            target_panes.len()
        );

        sequential_task = sequential_task
            .chain(Task::done(start_message))
            .chain(task.map(move |update| Message::BackfillFetchUpdate {
                pane_ids: target_panes.clone(),
                stream: stream_kind,
                show_activity,
                update,
            }));
        queued_chunks += 1;
    }

    (queued_chunks > 0).then_some(sequential_task)
}

fn plan_stream_backfill(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    data_sources: &DataSources,
    layout_id: uuid::Uuid,
    stream: &StreamKind,
    route: StreamRouteKey,
    window: &BackfillWindow,
    reason: &str,
    new_backfill_handles: &mut Vec<iced::task::Handle>,
) -> Vec<Task<Message>> {
    let grouped_panes = collect_backfill_pane_groups(panes, popout, stream, window.from, window.to);

    if grouped_panes.is_empty() {
        log::info!(
            "BACKFILL Decision | stream={} has_last_seen=true last_seen={} full_from={} full_to={} gap_ms={} capped=false grouped_panes=0 registered_panes=0 range={} reason=no_matching_pane_or_covered",
            fetcher::format_stream(stream),
            fetcher::format_time_short(window.last_t),
            fetcher::format_time_short(window.from),
            fetcher::format_time_short(window.to),
            window.gap_ms,
            fetcher::format_time_range(window.from, window.to),
        );
        return Vec::new();
    }

    let mut tasks = Vec::new();
    for ((missing_from, missing_to), pane_ids) in grouped_panes {
        if let Some(task) = plan_group_backfill(
            backfill,
            data_sources,
            layout_id,
            stream,
            route,
            window,
            missing_from,
            missing_to,
            pane_ids,
            reason,
            new_backfill_handles,
        ) {
            tasks.push(task);
        }
    }
    tasks
}

/// Historical gap backfill after WS disconnect.
///
/// For each disconnected trade/kline stream, finds all panes that use it and
/// requests a historical fetch from `last_seen + 1ms` to `now`. Skips depth
/// streams (stateful snapshot, no gap fill needed).
///
/// Long trade and candle gaps are split into sequential chunks. This
/// recovers the complete offline interval without launching a burst of
/// concurrent REST calls or silently dropping older data.
#[allow(clippy::too_many_arguments)]
pub(super) fn backfill_disconnected_streams(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    data_sources: &DataSources,
    layout_id: uuid::Uuid,
    streams: &[StreamKind],
    disconnect_last_seen: &HashMap<StreamKind, UnixMs>,
    now: UnixMs,
    reason: &str,
) -> Task<Message> {
    log::info!(
        "BACKFILL Entry | disconnected_streams={} last_live_t={} pending_backfills={} now={}",
        streams.len(),
        backfill.watermark_count(),
        backfill.pending_count(),
        fetcher::format_time_short(now)
    );

    // Prune stale pending entries.
    let pending_before = backfill.pending_count();
    let pruned = backfill.prune_expired(Instant::now());
    if pruned > 0 {
        log::debug!(
            "BACKFILL Pruned | before={pending_before} after={} pruned={pruned}",
            backfill.pending_count()
        );
    }

    let mut fetch_tasks: Vec<Task<Message>> = Vec::new();
    let mut new_backfill_handles: Vec<iced::task::Handle> = Vec::new();

    // Canonicalize disconnect watermarks so lookups survive trade metadata
    // updates in the pane or event streams.
    let disconnect_last_seen_by_route = canonical_disconnect_watermarks(disconnect_last_seen);

    for stream in streams {
        let route = StreamRouteKey::from_stream(stream);
        let Some(window) =
            resolve_backfill_window(backfill, stream, route, &disconnect_last_seen_by_route, now)
        else {
            continue;
        };
        fetch_tasks.extend(plan_stream_backfill(
            panes,
            popout,
            backfill,
            data_sources,
            layout_id,
            stream,
            route,
            &window,
            reason,
            &mut new_backfill_handles,
        ));
    }

    // Store backfill handles to keep tasks alive.
    backfill.extend_handles(new_backfill_handles);

    Task::batch(fetch_tasks)
}

/// Records that a WS disconnect happened, deferring backfill until reconnect.
/// At disconnect time the gap is tiny (last_seen → disconnect ≈ 87ms),
/// so we wait for reconnect to compute the real offline duration.
pub(super) fn record_pending_disconnect_gaps(
    backfill: &mut BackfillTracker,
    streams: &[StreamKind],
    disconnected_at: UnixMs,
) {
    backfill.record_pending_disconnect(streams, disconnected_at);
}

/// Computes real offline gap from stored disconnect state and enqueues backfill.
/// Called when WS reconnects: the gap is now `last_seen → reconnect_time`
/// which accurately reflects the offline duration.
pub(super) fn execute_reconnect_backfill(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    backfill: &mut BackfillTracker,
    data_sources: &DataSources,
    layout_id: uuid::Uuid,
    reconnect_time: UnixMs,
) -> Task<Message> {
    let Some(pending) = backfill.take_pending_disconnect() else {
        return Task::none();
    };

    let offline_ms = reconnect_time.saturating_diff(pending.disconnected_at);
    log::info!(
        "BACKFILL ReconnectGap | disconnected_at={} reconnect_time={} offline_ms={offline_ms}",
        fetcher::format_time_short(pending.disconnected_at),
        fetcher::format_time_short(reconnect_time),
    );

    let (streams, last_seen) = pending.reconnect_gap_streams();
    if streams.is_empty() {
        return Task::none();
    }

    // Delegate to existing backfill logic with reconnect_time as "now".
    // This computes gap = reconnect_time - last_seen for each stream,
    // which reflects the real offline duration.
    backfill_disconnected_streams(
        panes,
        popout,
        backfill,
        data_sources,
        layout_id,
        &streams,
        &last_seen,
        reconnect_time,
        "reconnect_gap",
    )
}

#[cfg(test)]
mod backfill_trade_tests {
    use super::*;
    use crate::{
        chart::kline::KlineChart,
        screen::dashboard::{Dashboard, pane},
    };
    use data::chart::{Basis, KlineChartKind, ViewConfig};
    use exchange::{
        Timeframe,
        adapter::Exchange,
        unit::{Price, Qty},
    };
    use iced::widget::pane_grid::Configuration;

    fn kline_pane(ticker_info: TickerInfo) -> pane::State {
        let chart = KlineChart::new(
            ViewConfig::default(),
            Basis::Time(Timeframe::M5),
            exchange::unit::PriceStep::from(ticker_info.min_ticksize),
            &[],
            Vec::new(),
            &[],
            ticker_info,
            &KlineChartKind::Candles,
            None,
        );
        pane::State::from_config(
            pane::Content::Kline {
                chart: Some(Box::new(chart)),
                indicators: Vec::new(),
                layout: ViewConfig::default(),
                kind: KlineChartKind::Candles,
                drawings: Vec::new(),
                drawings_by_ticker: Default::default(),
            },
            Vec::new(),
            data::layout::pane::Settings::default(),
        )
    }

    #[test]
    fn backfill_records_source_pane_trade_rows_once() {
        let ticker_info = TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let state = kline_pane(ticker_info);
        let pane_id = state.unique_id();
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(state), Vec::new(), uuid::Uuid::new_v4());
        let req_id = uuid::Uuid::new_v4();
        let from = UnixMs::new(1_000);
        let to = UnixMs::new(2_000);
        let trade = Trade {
            id: Some(1),
            time: UnixMs::new(1_500),
            is_sell: false,
            price: Price::from_f64(100.0),
            qty: Qty::from_f64(1.0),
        };
        dashboard.trade_fetches.start(
            pane_id,
            req_id,
            FetchRange::Trades(from, to),
            Some(StreamKind::Trades { ticker_info }),
            &[],
            LiveTradeCursor::default(),
            None,
        );
        let stream = StreamKind::Trades { ticker_info };
        let data = FetchedData::Trades {
            batch: vec![trade],
            until_time: to,
            req_id: Some(req_id),
        };
        apply_backfill_update(
            &mut dashboard.panes,
            &mut dashboard.popout,
            &mut dashboard.backfill,
            &mut dashboard.market,
            &mut dashboard.trade_fetches,
            vec![pane_id],
            stream,
            false,
            fetcher::FetchUpdate::Data {
                layout_id: uuid::Uuid::new_v4(),
                pane_id,
                stream,
                data,
            },
        );

        let pending = dashboard
            .trade_fetches
            .pending(pane_id, req_id)
            .expect("pending trade fetch");
        assert_eq!(pending.rows.len(), 1);
    }
}

#[cfg(test)]
mod stream_routing_tests {
    use super::*;
    use crate::{
        chart::{gex::GexChart, heatmap::HeatmapChart, news::NewsTracker},
        connector::ResolvedStream,
        screen::dashboard::{
            Dashboard,
            panel::{Panel, ladder::Ladder},
        },
        widget::chart::heatmap::HeatmapShader,
    };
    use data::chart::{Basis, KlineChartKind, ViewConfig, indicator::HeatmapIndicator};
    use exchange::{
        Timeframe,
        adapter::{Exchange, StreamTicksize},
        unit::{Price, PriceStep, Qty},
    };
    use iced::widget::pane_grid::Configuration;

    fn ticker() -> TickerInfo {
        TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    fn depth_stream(info: TickerInfo) -> StreamKind {
        StreamKind::Depth {
            ticker_info: info,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        }
    }

    fn depth(bid: f64, ask: f64) -> Arc<Depth> {
        let mut bids = std::collections::BTreeMap::new();
        bids.insert(Price::from_f64(bid), Qty::from_f64(1.0));
        let mut asks = std::collections::BTreeMap::new();
        asks.insert(Price::from_f64(ask), Qty::from_f64(2.0));
        Arc::new(Depth { bids, asks })
    }

    fn pane_with_content(content: pane::Content, stream: StreamKind) -> pane::State {
        let mut state =
            pane::State::from_config(content, Vec::new(), data::layout::pane::Settings::default());
        state.streams = ResolvedStream::Ready(vec![stream]);
        state
    }

    fn ladder_content(info: TickerInfo) -> pane::Content {
        pane::Content::Ladder(Some(Ladder::new(
            None,
            info,
            PriceStep::from(info.min_ticksize),
        )))
    }

    fn heatmap_content(info: TickerInfo) -> pane::Content {
        let indicator = HeatmapIndicator::Volume;
        let chart = HeatmapChart::new(
            ViewConfig::default(),
            Basis::Time(Timeframe::M1),
            PriceStep::from(info.min_ticksize),
            &[indicator],
            info,
            None,
            Vec::new(),
        );
        pane::Content::Heatmap {
            chart: Some(Box::new(chart)),
            indicators: vec![indicator],
            layout: ViewConfig::default(),
            studies: Vec::new(),
        }
    }

    fn shader_heatmap_content(info: TickerInfo) -> pane::Content {
        let chart = HeatmapShader::new(
            Basis::Time(Timeframe::M1),
            PriceStep::from(info.min_ticksize),
            info,
            Vec::new(),
            Vec::new(),
            None,
        );
        pane::Content::ShaderHeatmap {
            chart: Some(Box::new(chart)),
            indicators: Vec::new(),
            studies: Vec::new(),
        }
    }

    fn gex_content(info: TickerInfo, initialized: bool) -> pane::Content {
        pane::Content::Gex {
            chart: initialized.then(|| {
                GexChart::new(exchange::options::OptionsUnderlying::Btc, None, Some(info))
            }),
            underlying: exchange::options::OptionsUnderlying::Btc,
            liquidity_reference: Some(info),
            liquidity_reference_source: Some(pane::GexLiquidityReferenceSource::Persisted),
            unsupported: false,
        }
    }

    fn news_content() -> pane::Content {
        pane::Content::News(NewsTracker::new(Default::default()))
    }

    #[test]
    fn ladder_pane_ingests_depth_and_updates_book() {
        let info = ticker();
        let stream = depth_stream(info);
        let update_t = UnixMs::new(1_800_000_000_000);
        let mut dashboard = Dashboard::from_config(
            Configuration::Pane(pane_with_content(ladder_content(info), stream)),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        {
            let state = dashboard.panes.iter().next().expect("main pane").1;
            let pane::Content::Ladder(Some(panel)) = &state.content else {
                panic!("expected initialized ladder pane");
            };
            assert!(panel.is_empty(), "fresh ladder book must be empty");
        }

        let _ = dashboard.ingest_depth(
            &stream,
            update_t,
            &depth(100.0, 100.5),
            window::Id::unique(),
        );

        let state = dashboard.panes.iter().next().expect("main pane").1;
        let pane::Content::Ladder(Some(panel)) = &state.content else {
            panic!("expected initialized ladder pane");
        };
        assert!(
            !panel.is_empty(),
            "ladder book must update from ingested depth"
        );
        assert!(
            dashboard
                .market
                .store()
                .depth(
                    data::store::DepthSubscription::from_stream(&stream)
                        .expect("depth subscription")
                )
                .is_some(),
            "depth update must be stored in the shared market store"
        );
    }

    #[test]
    fn depth_ingestion_accepts_ladder_heatmap_shader_and_gex_panes() {
        let info = ticker();
        let stream = depth_stream(info);
        let subscription =
            data::store::DepthSubscription::from_stream(&stream).expect("depth subscription");
        let update_t = UnixMs::new(1_800_000_000_000);
        let cases = [
            ("ladder", ladder_content(info)),
            ("ladder_uninitialized", pane::Content::Ladder(None)),
            ("heatmap", heatmap_content(info)),
            (
                "heatmap_uninitialized",
                pane::Content::Heatmap {
                    chart: None,
                    indicators: Vec::new(),
                    layout: ViewConfig::default(),
                    studies: Vec::new(),
                },
            ),
            ("shader_heatmap", shader_heatmap_content(info)),
            (
                "shader_heatmap_uninitialized",
                pane::Content::ShaderHeatmap {
                    chart: None,
                    indicators: Vec::new(),
                    studies: Vec::new(),
                },
            ),
            ("gex", gex_content(info, true)),
            ("gex_uninitialized", gex_content(info, false)),
        ];

        for (label, content) in cases {
            assert!(
                is_expected_depth_consumer(&content),
                "{label} must be an expected depth consumer"
            );
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(pane_with_content(content, stream)),
                Vec::new(),
                uuid::Uuid::new_v4(),
            );
            let _ = dashboard.ingest_depth(
                &stream,
                update_t,
                &depth(100.0, 100.5),
                window::Id::unique(),
            );
            assert!(
                dashboard.market.store().depth(subscription).is_some(),
                "{label} must ingest depth into the market store"
            );
        }
    }

    #[test]
    fn unexpected_and_uninitialized_consumers_route_correctly() {
        let info = ticker();
        for (label, content) in [
            ("starter", pane::Content::Starter),
            ("news", news_content()),
            ("comparison", pane::Content::Comparison(None)),
        ] {
            assert!(
                !is_expected_depth_consumer(&content),
                "{label} must not be a depth consumer"
            );
            assert!(
                !is_expected_trade_consumer(&content),
                "{label} must not be a trade consumer"
            );
        }

        for (label, content) in [
            (
                "heatmap_uninitialized",
                pane::Content::Heatmap {
                    chart: None,
                    indicators: Vec::new(),
                    layout: ViewConfig::default(),
                    studies: Vec::new(),
                },
            ),
            (
                "shader_heatmap_uninitialized",
                pane::Content::ShaderHeatmap {
                    chart: None,
                    indicators: Vec::new(),
                    studies: Vec::new(),
                },
            ),
            (
                "kline_uninitialized",
                pane::Content::Kline {
                    chart: None,
                    indicators: Vec::new(),
                    layout: ViewConfig::default(),
                    kind: KlineChartKind::Candles,
                    drawings: Vec::new(),
                    drawings_by_ticker: Default::default(),
                },
            ),
            ("ladder_uninitialized", pane::Content::Ladder(None)),
            ("time_and_sales", pane::Content::TimeAndSales(None)),
        ] {
            assert!(
                is_expected_trade_consumer(&content),
                "{label} must be an expected trade consumer"
            );
        }
        assert!(
            !is_expected_depth_consumer(&pane::Content::TimeAndSales(None)),
            "time and sales must not be a depth consumer"
        );

        let kline = pane::Content::Kline {
            chart: None,
            indicators: Vec::new(),
            layout: ViewConfig::default(),
            kind: KlineChartKind::Candles,
            drawings: Vec::new(),
            drawings_by_ticker: Default::default(),
        };
        assert!(
            !is_expected_depth_consumer(&kline),
            "kline must not be a depth consumer"
        );
        assert!(
            !is_expected_trade_consumer(&gex_content(info, true)),
            "gex must not be a trade consumer"
        );
    }
}
