use std::path::PathBuf;
use std::time::Instant;

use data::chart::kline::{BubbleVolumeSummary, VolumeBubbleConfig};
use exchange::adapter::{AdapterError, AdapterHandles, StreamKind, Venue};
use exchange::unit::PriceStep;
use exchange::{TickerInfo, Timeframe, Trade, UnixMs};
use iced::Task;
use iced::task::Handle;
use rustc_hash::FxHashMap;
use uuid::Uuid;

use crate::connector::client::{DataSources, ServerClient};
use crate::connector::persistent_cache::{
    current_cache_epoch, estimate_bubble_summaries_bytes, estimate_records_bytes,
    merge_bubble_summaries, run_market_cache_blocking, run_market_cache_write,
};

use super::format::{
    format_duration_ms, format_fetch_range, format_optional_time, format_stream, format_streams,
    format_symbol, format_time_range, format_time_short, format_venue, short_id,
};
use super::policy::{
    bubble_summaries_from_buckets, exchange_trade_data_path, filter_new_fetched_trades,
    supports_exchange_trade_fetch,
};
use super::{
    FetchRange, FetchSuppressionReason, FetchTaskStatus, FetchUpdate, FetchedData, InfoKind,
    TradeFetchMode, fetch_trades_batched, kline_fetch_task, oi_fetch_task, trade_fetch_mode,
};

pub fn request_fetch(
    sources: &DataSources,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    req_id: Uuid,
    fetch: FetchRange,
    stream: Option<StreamKind>,
    on_trade_handle: &mut impl FnMut(Handle),
    chart_generation: u64,
) -> Task<FetchUpdate> {
    let handles = sources.exchange.clone();
    let server = sources.server.clone();
    log::info!(
        "FETCH Owner | req={} pane={} chart_generation={} {}",
        short_id(req_id),
        short_id(pane_id),
        chart_generation,
        format_fetch_range(&fetch)
    );
    log::debug!(
        "FETCH Dispatch | {} req={} pane={} layout={} ready_streams={} override_stream={}",
        format_fetch_range(&fetch),
        short_id(req_id),
        short_id(pane_id),
        short_id(layout_id),
        ready_streams.len(),
        stream.as_ref().map_or("-".to_string(), format_stream)
    );
    trace_ready_streams("FETCH DispatchStreams", ready_streams);

    match fetch {
        FetchRange::Kline(from, to) => {
            if let Some(task) = admit_kline_fetch(
                &handles,
                pane_id,
                ready_streams,
                layout_id,
                req_id,
                from,
                to,
                stream,
            ) {
                return task;
            }
        }
        FetchRange::OpenInterest {
            from,
            to,
            timeframe,
        } => {
            if let Some(task) = admit_oi_fetch(
                &handles,
                pane_id,
                ready_streams,
                layout_id,
                req_id,
                from,
                to,
                timeframe,
                stream,
            ) {
                return task;
            }
        }
        FetchRange::Trades(from_time, to_time) => {
            if let Some(task) = admit_trade_fetch(
                server,
                &handles,
                pane_id,
                ready_streams,
                layout_id,
                req_id,
                from_time,
                to_time,
                on_trade_handle,
            ) {
                return task;
            }
        }
        FetchRange::BubbleSummary {
            from,
            to,
            timeframe_ms,
            price_step,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
        } => {
            if let Some(task) = admit_bubble_summary_fetch(
                &handles,
                pane_id,
                ready_streams,
                layout_id,
                req_id,
                from,
                to,
                timeframe_ms,
                price_step,
                max_candidates_per_candle,
                cluster_window_ms,
                cluster_price_ticks,
                stream,
            ) {
                return task;
            }
        }
    }

    log::warn!(
        "FETCH Suppressed | reason={} req={} pane={} {}",
        FetchSuppressionReason::NoStream,
        short_id(req_id),
        short_id(pane_id),
        format_fetch_range(&fetch)
    );
    Task::done(FetchUpdate::Error {
        pane_id,
        error: "No compatible stream available for fetch".to_string(),
        req_id: Some(req_id),
        fetch: Some(fetch),
    })
}

fn admit_kline_fetch(
    handles: &AdapterHandles,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    req_id: Uuid,
    from: UnixMs,
    to: UnixMs,
    stream: Option<StreamKind>,
) -> Option<Task<FetchUpdate>> {
    let kline_stream = if let Some(s) = stream {
        Some((s, pane_id))
    } else {
        ready_streams.iter().find_map(|stream| {
            if let StreamKind::Kline { .. } = stream {
                Some((*stream, pane_id))
            } else {
                None
            }
        })
    };

    let Some((stream, pane_uid)) = kline_stream else {
        log::warn!(
            "KLINE Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
            short_id(pane_id),
            short_id(req_id),
            format_streams(ready_streams)
        );
        return None;
    };

    log::info!(
        "KLINE Start | pane={} req={} stream={} range={}",
        short_id(pane_uid),
        short_id(req_id),
        format_stream(&stream),
        format_time_range(from, to)
    );
    Some(kline_fetch_task(
        handles.clone(),
        layout_id,
        pane_uid,
        stream,
        Some(req_id),
        Some((from, to)),
    ))
}

#[allow(clippy::too_many_arguments)]
fn admit_oi_fetch(
    handles: &AdapterHandles,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    req_id: Uuid,
    from: UnixMs,
    to: UnixMs,
    timeframe: Timeframe,
    stream: Option<StreamKind>,
) -> Option<Task<FetchUpdate>> {
    let kline_stream = if let Some(s) = stream {
        match s {
            StreamKind::Kline { ticker_info, .. } => Some((
                StreamKind::Kline {
                    ticker_info,
                    timeframe,
                },
                pane_id,
            )),
            _ => None,
        }
    } else {
        ready_streams.iter().find_map(|stream| {
            if let StreamKind::Kline { ticker_info, .. } = stream {
                Some((
                    StreamKind::Kline {
                        ticker_info: *ticker_info,
                        timeframe,
                    },
                    pane_id,
                ))
            } else {
                None
            }
        })
    };

    let Some((stream, pane_uid)) = kline_stream else {
        log::warn!(
            "OI Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
            short_id(pane_id),
            short_id(req_id),
            format_streams(ready_streams)
        );
        return None;
    };

    log::info!(
        "OI Start | pane={} req={} stream={} range={}",
        short_id(pane_uid),
        short_id(req_id),
        format_stream(&stream),
        format_time_range(from, to)
    );
    Some(oi_fetch_task(
        handles.clone(),
        layout_id,
        pane_uid,
        stream,
        Some(req_id),
        Some((from, to)),
    ))
}

#[allow(clippy::too_many_arguments)]
fn admit_trade_fetch(
    server: Option<ServerClient>,
    handles: &AdapterHandles,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    req_id: Uuid,
    from_time: UnixMs,
    to_time: UnixMs,
    on_trade_handle: &mut impl FnMut(Handle),
) -> Option<Task<FetchUpdate>> {
    let trade_info = ready_streams.iter().find_map(|stream| {
        if let StreamKind::Trades { ticker_info } = stream {
            Some((*ticker_info, pane_id, *stream))
        } else {
            None
        }
    });

    let Some((ticker_info, pane_id, stream)) = trade_info else {
        log::warn!(
            "TRADE Skip | pane={} req={} reason=no_trade_stream ready_streams={}",
            short_id(pane_id),
            short_id(req_id),
            format_streams(ready_streams)
        );
        return None;
    };

    let exchange = ticker_info.exchange();
    let supports_exchange_fetch = supports_exchange_trade_fetch(exchange);
    let mode = trade_fetch_mode();

    if mode == TradeFetchMode::Server && server.is_none() && exchange.venue() != Venue::Binance {
        return Some(Task::done(FetchUpdate::Error {
            pane_id,
            error: "Server mode selected but the server URL is invalid.".to_string(),
            req_id: Some(req_id),
            fetch: Some(FetchRange::Trades(from_time, to_time)),
        }));
    }

    if mode == TradeFetchMode::Exchange && !supports_exchange_fetch {
        return Some(Task::done(FetchUpdate::Error {
            pane_id,
            error: format!(
                "Trade fetch via exchange API is not supported for {}",
                ticker_info.exchange()
            ),
            req_id: Some(req_id),
            fetch: Some(FetchRange::Trades(from_time, to_time)),
        }));
    }

    if server.is_none() && !supports_exchange_fetch {
        log::warn!(
            "TRADE Skip | venue={} symbol={} req={} reason=unsupported_exchange range={}",
            format_venue(&ticker_info),
            format_symbol(&ticker_info),
            short_id(req_id),
            format_time_range(from_time, to_time)
        );
        return None;
    }

    let data_path = exchange_trade_data_path(ticker_info.exchange());
    log::info!(
        "TRADE Start | venue={} symbol={} range={} req={} pane={} stream={} path={}",
        format_venue(&ticker_info),
        format_symbol(&ticker_info),
        format_time_range(from_time, to_time),
        short_id(req_id),
        short_id(pane_id),
        format_stream(&stream),
        data_path.display()
    );

    let (task, handle) = Task::sip(
        fetch_trades_batched(
            server,
            handles.clone(),
            ticker_info,
            from_time,
            to_time,
            data_path,
            req_id,
        ),
        move |batch| {
            log::debug!(
                "TRADE Batch | venue={} symbol={} trades={} req={}",
                format_venue(&ticker_info),
                format_symbol(&ticker_info),
                batch.len(),
                short_id(req_id)
            );
            let data = FetchedData::Trades {
                batch,
                until_time: to_time,
                req_id: Some(req_id),
            };

            FetchUpdate::Data {
                layout_id,
                pane_id,
                data,
                stream,
            }
        },
        move |result| match result {
            Ok(trade_outcome) => {
                log::info!(
                    "TRADE Done | venue={} symbol={} req={} range={} tail={}",
                    format_venue(&ticker_info),
                    format_symbol(&ticker_info),
                    short_id(req_id),
                    format_time_range(from_time, to_time),
                    trade_outcome
                        .unfilled_tail
                        .map(|(f, t)| format_time_range(f, t))
                        .unwrap_or_else(|| "-".to_string())
                );
                FetchUpdate::Status {
                    pane_id,
                    status: FetchTaskStatus::Completed {
                        req_id: Some(req_id),
                        fetch: Some(FetchRange::Trades(from_time, to_time)),
                        trade_outcome: Some(trade_outcome),
                    },
                }
            }
            Err(err) => {
                let terminal = match &err {
                    AdapterError::InvalidRequest(message) if message.starts_with("TimedOut:") => {
                        "TimedOut"
                    }
                    _ => "Failed",
                };
                log::error!(
                    "TRADE {terminal} | venue={} symbol={} req={} range={} error={err}",
                    format_venue(&ticker_info),
                    format_symbol(&ticker_info),
                    short_id(req_id),
                    format_time_range(from_time, to_time)
                );
                FetchUpdate::Error {
                    pane_id,
                    error: err.ui_message(),
                    req_id: Some(req_id),
                    fetch: Some(FetchRange::Trades(from_time, to_time)),
                }
            }
        },
    )
    .abortable();

    on_trade_handle(handle.abort_on_drop());

    Some(task)
}

#[allow(clippy::too_many_arguments)]
fn admit_bubble_summary_fetch(
    handles: &AdapterHandles,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    req_id: Uuid,
    from: UnixMs,
    to: UnixMs,
    timeframe_ms: u64,
    price_step: PriceStep,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
    stream: Option<StreamKind>,
) -> Option<Task<FetchUpdate>> {
    let kline_info = if let Some(
        kline_stream @ StreamKind::Kline {
            ticker_info,
            timeframe,
        },
    ) = stream
    {
        Some((ticker_info, timeframe, pane_id, kline_stream))
    } else {
        ready_streams.iter().find_map(|stream| {
            if let StreamKind::Kline {
                ticker_info,
                timeframe,
            } = stream
            {
                Some((*ticker_info, *timeframe, pane_id, *stream))
            } else {
                None
            }
        })
    };

    let Some((ticker_info, timeframe, pane_id, stream)) = kline_info else {
        log::warn!(
            "BUBBLE Summary Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
            short_id(pane_id),
            short_id(req_id),
            format_streams(ready_streams)
        );
        return None;
    };

    if supports_exchange_trade_fetch(ticker_info.exchange()) {
        let data_path = exchange_trade_data_path(ticker_info.exchange());
        log::info!(
            "BUBBLE Summary Request | venue={} symbol={} range={} tf={timeframe:?} timeframe_ms={} max_candidates={} req={} pane={}",
            format_venue(&ticker_info),
            format_symbol(&ticker_info),
            format_time_range(from, to),
            timeframe_ms,
            max_candidates_per_candle,
            short_id(req_id),
            short_id(pane_id)
        );

        return Some(bubble_summary_fetch_task(
            handles.clone(),
            layout_id,
            pane_id,
            stream,
            req_id,
            ticker_info,
            from,
            to,
            timeframe_ms,
            price_step,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
            data_path,
        ));
    }

    log::warn!(
        "BUBBLE Summary Skip | venue={} symbol={} req={} reason=unsupported_exchange range={}",
        format_venue(&ticker_info),
        format_symbol(&ticker_info),
        short_id(req_id),
        format_time_range(from, to)
    );
    None
}

#[allow(clippy::too_many_arguments)]
fn bubble_summary_fetch_task(
    handles: AdapterHandles,
    layout_id: Uuid,
    pane_id: Uuid,
    stream: StreamKind,
    req_id: Uuid,
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_time: UnixMs,
    timeframe_ms: u64,
    price_step: PriceStep,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
    data_path: PathBuf,
) -> Task<FetchUpdate> {
    let update_status = Task::done(FetchUpdate::Status {
        pane_id,
        status: FetchTaskStatus::Loading(InfoKind::FetchingBubbleSummaries),
    });

    let fetch = async move {
        fetch_bubble_summaries_cached(
            handles,
            ticker_info,
            from_time,
            to_time,
            timeframe_ms,
            price_step,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
            data_path,
        )
        .await
        .map_err(|err| err.ui_message())
    };

    update_status.chain(Task::perform(fetch, move |result| match result {
        Ok((data, trades_seen, raw_discarded)) => FetchUpdate::Data {
            layout_id,
            pane_id,
            stream,
            data: FetchedData::BubbleSummary {
                data,
                range: (from_time, to_time),
                trades_seen,
                raw_discarded,
                req_id: Some(req_id),
            },
        },
        Err(error) => FetchUpdate::Error {
            pane_id,
            error,
            req_id: Some(req_id),
            fetch: Some(FetchRange::BubbleSummary {
                from: from_time,
                to: to_time,
                timeframe_ms,
                price_step,
                max_candidates_per_candle,
                cluster_window_ms,
                cluster_price_ticks,
            }),
        },
    }))
}

fn trace_ready_streams(prefix: &str, ready_streams: &[StreamKind]) {
    for (idx, stream) in ready_streams.iter().enumerate() {
        log::trace!("{prefix} | idx={idx} stream={}", format_stream(stream));
    }
}

pub fn request_fetch_many(
    sources: &DataSources,
    pane_id: Uuid,
    ready_streams: &[StreamKind],
    layout_id: Uuid,
    reqs: impl IntoIterator<Item = (Uuid, FetchRange, Option<StreamKind>)>,
    mut on_trade_handle: impl FnMut(Handle),
    chart_generation: u64,
) -> Task<FetchUpdate> {
    let mut tasks = Vec::new();
    let reqs = reqs.into_iter().collect::<Vec<_>>();

    log::debug!(
        "FETCH Many | pane={} layout={} requests={} ready_streams={} chart_generation={}",
        short_id(pane_id),
        short_id(layout_id),
        reqs.len(),
        ready_streams.len(),
        chart_generation
    );
    for (idx, (req_id, fetch, stream)) in reqs.iter().enumerate() {
        log::debug!(
            "FETCH Spec | idx={idx} req={} {} override_stream={}",
            short_id(*req_id),
            format_fetch_range(fetch),
            stream.as_ref().map_or("-".to_string(), format_stream)
        );
    }

    for (req_id, fetch, stream) in reqs {
        tasks.push(request_fetch(
            sources,
            pane_id,
            ready_streams,
            layout_id,
            req_id,
            fetch,
            stream,
            &mut on_trade_handle,
            chart_generation,
        ));
    }

    Task::batch(tasks)
}

async fn fetch_bubble_summaries_cached(
    handles: AdapterHandles,
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_time: UnixMs,
    timeframe_ms: u64,
    price_step: PriceStep,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
    data_path: PathBuf,
) -> Result<(Vec<BubbleVolumeSummary>, usize, usize), AdapterError> {
    let cache_epoch = current_cache_epoch();
    let to_exclusive = to_time.saturating_add(1);
    let cached = run_market_cache_blocking("read_bubble_summaries", move |cache| {
        cache.read_bubble_summaries(
            ticker_info,
            timeframe_ms,
            price_step.units,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
            from_time,
            to_exclusive,
        )
    })
    .await;
    let Some(cached) = cached else {
        let (summaries, trades_seen, raw_discarded, _) = fetch_bubble_summaries(
            handles,
            ticker_info,
            from_time,
            to_time,
            timeframe_ms,
            price_step,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
            data_path,
        )
        .await?;
        return Ok((summaries, trades_seen, raw_discarded));
    };
    let cache_complete = cached.is_complete();
    let mut summaries = cached.records;
    let mut trades_seen = summaries
        .iter()
        .flat_map(|summary| &summary.candidates)
        .map(|candidate| candidate.trade_count)
        .sum::<usize>();
    let mut raw_discarded = 0usize;
    let mut verified_ranges = Vec::new();

    for (gap_from, gap_to_exclusive) in cached.gaps {
        let gap_to = gap_to_exclusive.saturating_sub(1);
        let (fetched, gap_trades_seen, gap_raw_discarded, verified_to_exclusive) =
            fetch_bubble_summaries(
                handles.clone(),
                ticker_info,
                gap_from,
                gap_to,
                timeframe_ms,
                price_step,
                max_candidates_per_candle,
                cluster_window_ms,
                cluster_price_ticks,
                data_path.clone(),
            )
            .await?;
        if gap_from < verified_to_exclusive {
            verified_ranges.push((gap_from, verified_to_exclusive.min(gap_to_exclusive)));
        }
        trades_seen = trades_seen.saturating_add(gap_trades_seen);
        raw_discarded = raw_discarded.saturating_add(gap_raw_discarded);
        summaries.extend(fetched);
    }

    let summaries = merge_bubble_summaries(summaries, max_candidates_per_candle);
    for (verified_from, verified_to_exclusive) in verified_ranges {
        let verified_summaries = summaries
            .iter()
            .filter(|summary| {
                summary.candle_time < verified_to_exclusive
                    && summary.candle_time.saturating_add(timeframe_ms) > verified_from
            })
            .cloned()
            .collect::<Vec<_>>();
        let payload_bytes = estimate_bubble_summaries_bytes(&verified_summaries);
        run_market_cache_write(
            "store_bubble_summaries",
            cache_epoch,
            payload_bytes,
            move |cache| {
                cache.store_bubble_summaries(
                    ticker_info,
                    timeframe_ms,
                    price_step.units,
                    max_candidates_per_candle,
                    cluster_window_ms,
                    cluster_price_ticks,
                    verified_from,
                    verified_to_exclusive,
                    &verified_summaries,
                );
            },
        )
        .await;
    }
    if cache_complete {
        log::debug!(
            "BUBBLE Network Skipped | venue={} symbol={} range={} timeframe_ms={timeframe_ms}",
            format_venue(&ticker_info),
            format_symbol(&ticker_info),
            format_time_range(from_time, to_time)
        );
    }
    Ok((summaries, trades_seen, raw_discarded))
}

#[allow(clippy::too_many_arguments)]
async fn fetch_bubble_summaries(
    handles: AdapterHandles,
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_time: UnixMs,
    timeframe_ms: u64,
    price_step: PriceStep,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
    data_path: PathBuf,
) -> Result<(Vec<BubbleVolumeSummary>, usize, usize, UnixMs), AdapterError> {
    let venue = format_venue(&ticker_info);
    let symbol = format_symbol(&ticker_info);
    let cache_epoch = current_cache_epoch();
    let started = Instant::now();
    let mut latest_trade_t = from_time;
    let mut request_count = 0usize;
    let mut trades_seen = 0usize;
    let mut raw_discarded = 0usize;
    let mut last_trade_id = None;
    let mut buckets: FxHashMap<UnixMs, Vec<Trade>> = FxHashMap::default();

    log::info!(
        "CHART Bubbles | action=fetch_summary venue={venue} symbol={symbol} range={} timeframe_ms={} max_candidates={max_candidates_per_candle}",
        format_time_range(from_time, to_time),
        timeframe_ms
    );

    while latest_trade_t < to_time {
        request_count += 1;
        let batch_started = Instant::now();
        let request_from = latest_trade_t;
        let raw_batch = handles
            .fetch_trades(ticker_info, latest_trade_t, Some(data_path.clone()))
            .await?;

        if raw_batch.is_empty() {
            log::warn!(
                "BUBBLE Summary Batch | trades_seen={trades_seen} buckets={} retained_candidates={} reason=empty_batch",
                buckets.len(),
                buckets.values().map(Vec::len).sum::<usize>()
            );
            break;
        }

        let prev_latest_trade_t = latest_trade_t;
        latest_trade_t = raw_batch.last().map_or(latest_trade_t, |trade| trade.time);
        let (batch, discarded) = filter_new_fetched_trades(
            raw_batch,
            request_from,
            to_time.saturating_add(1),
            &mut last_trade_id,
        );
        raw_discarded = raw_discarded.saturating_add(discarded);
        for trade in &batch {
            let candle_time =
                UnixMs::new(trade.time.as_u64() - (trade.time.as_u64() % timeframe_ms));
            buckets.entry(candle_time).or_default().push(*trade);
        }

        trades_seen += batch.len();
        let cache_to_exclusive = latest_trade_t.min(to_time).saturating_add(1);
        let cache_batch = batch
            .iter()
            .copied()
            .filter(|trade| trade.time >= request_from && trade.time < cache_to_exclusive)
            .collect::<Vec<_>>();
        let payload_bytes = estimate_records_bytes::<Trade>(cache_batch.len());
        run_market_cache_write(
            "store_bubble_trades",
            cache_epoch,
            payload_bytes,
            move |cache| {
                cache.store_trades(ticker_info, request_from, cache_to_exclusive, &cache_batch);
            },
        )
        .await;
        log::debug!(
            "BUBBLE Summary Batch | trades_seen={trades_seen} buckets={} retained_candidates={} request_idx={request_count} first={} last={} duration={}",
            buckets.len(),
            buckets.values().map(Vec::len).sum::<usize>(),
            format_optional_time(batch.first().map(|trade| trade.time)),
            format_optional_time(batch.last().map(|trade| trade.time)),
            format_duration_ms(batch_started.elapsed().as_millis() as u64)
        );

        if latest_trade_t <= prev_latest_trade_t {
            log::warn!(
                "BUBBLE Summary Stop | reason=no_progress latest={} target_to={} requests={request_count}",
                format_time_short(latest_trade_t),
                format_time_short(to_time)
            );
            break;
        }
    }

    let mut bubble_config = VolumeBubbleConfig {
        cluster_window_ms,
        cluster_price_ticks,
        ..VolumeBubbleConfig::default()
    };
    bubble_config.max_candidates_per_candle = max_candidates_per_candle;
    let summaries = bubble_summaries_from_buckets(
        buckets,
        timeframe_ms,
        price_step,
        max_candidates_per_candle,
        &bubble_config,
    );
    let candidate_count = summaries
        .iter()
        .map(|summary| summary.candidates.len())
        .sum::<usize>();

    log::info!(
        "BUBBLE Summary Done | range={} candles={} candidates={} raw_discarded={} trades_seen={} requests={request_count} duration={}",
        format_time_range(from_time, to_time),
        summaries.len(),
        candidate_count,
        raw_discarded,
        trades_seen,
        format_duration_ms(started.elapsed().as_millis() as u64)
    );

    let verified_to_exclusive = if latest_trade_t > from_time {
        latest_trade_t.min(to_time).saturating_add(1)
    } else {
        from_time
    };

    Ok((summaries, trades_seen, raw_discarded, verified_to_exclusive))
}
