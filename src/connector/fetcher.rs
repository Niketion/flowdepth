use super::persistent_cache::{
    current_cache_epoch, estimate_bubble_summaries_bytes, estimate_records_bytes,
    merge_bubble_summaries, run_market_cache_blocking, run_market_cache_write,
};
use data::chart::kline::{BubbleVolumeSummary, VolumeBubbleConfig};
use exchange::adapter::{AdapterError, AdapterHandles, Exchange, StreamKind, Venue};
use exchange::unit::PriceStep;
use exchange::{Kline, OpenInterest, TickerInfo, Timeframe, Trade, UnixMs};
use iced::{
    Task,
    task::{Handle, Straw, sipper},
};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::connector::client::{DataSources, ServerClient};

mod format;
mod handler;
mod policy;
mod types;

pub use data::TradeFetchMode;
pub use format::*;
pub use handler::RequestHandler;
pub use policy::supports_exchange_trade_fetch;
use policy::{
    TRADE_GAP_COALESCE_BRIDGE_MS, bubble_summaries_from_buckets, coalesce_trade_fetch_gaps,
    exchange_trade_data_path, filter_new_fetched_trades, interrupted_trade_fetch,
    kline_success_updates, recent_kline_range, store_contiguous_klines,
    trade_fetch_enabled_for_mode, trade_time_is_in_gaps,
};
pub use types::{
    FetchRange, FetchSpec, FetchSuppressionReason, FetchTaskStatus, FetchUpdate, FetchedData,
    InfoKind, ReqError, TradeFetchOutcome,
};

static TRADE_FETCH_MODE: RwLock<TradeFetchMode> = RwLock::new(TradeFetchMode::Off);
const ARROW_LIMIT: usize = 400_000;

pub fn toggle_trade_fetch(value: bool) {
    set_trade_fetch_mode(if value {
        TradeFetchMode::Exchange
    } else {
        TradeFetchMode::Off
    });
}

pub fn set_trade_fetch_mode(mode: TradeFetchMode) {
    if let Ok(mut guard) = TRADE_FETCH_MODE.write() {
        *guard = mode;
    } else {
        log::error!("Trade fetch mode lock poisoned — resetting to Off");
    }
}

pub fn trade_fetch_mode() -> TradeFetchMode {
    TRADE_FETCH_MODE
        .read()
        .map(|guard| guard.clone())
        .unwrap_or(TradeFetchMode::Off)
}

/// Binance historical trades are fetched automatically. Other exchanges use
/// the user-configured trade fetch mode.
pub fn is_trade_fetch_enabled_for(exchange: Exchange) -> bool {
    trade_fetch_enabled_for_mode(exchange, &trade_fetch_mode())
}

const TRADE_REST_REQUEST_TIMEOUT: Duration = Duration::from_secs(35);

/// Overall wall-clock timeout for the entire trade worker (all REST batches).
/// Prevents the worker from hanging indefinitely if individual requests succeed
/// but cursor advancement is slow.
const TRADE_WORKER_TIMEOUT: Duration = Duration::from_secs(85);

/// Stop raw Trades fetch after this many consecutive no-progress batches.
const TRADE_NO_PROGRESS_MAX_CONSECUTIVE: usize = 3;

/// If the remaining gap to `target_to` is within this epsilon (ms) and trades
/// have already been collected, treat the fetch as complete rather than
/// retrying the same tiny tail indefinitely.
const NO_PROGRESS_REMAINING_EPSILON_MS: u64 = 1000;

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

            if let Some((stream, pane_uid)) = kline_stream {
                log::info!(
                    "KLINE Start | pane={} req={} stream={} range={}",
                    short_id(pane_uid),
                    short_id(req_id),
                    format_stream(&stream),
                    format_time_range(from, to)
                );
                return kline_fetch_task(
                    handles.clone(),
                    layout_id,
                    pane_uid,
                    stream,
                    Some(req_id),
                    Some((from, to)),
                );
            }

            log::warn!(
                "KLINE Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
                short_id(pane_id),
                short_id(req_id),
                format_streams(ready_streams)
            );
        }
        FetchRange::OpenInterest {
            from,
            to,
            timeframe,
        } => {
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

            if let Some((stream, pane_uid)) = kline_stream {
                log::info!(
                    "OI Start | pane={} req={} stream={} range={}",
                    short_id(pane_uid),
                    short_id(req_id),
                    format_stream(&stream),
                    format_time_range(from, to)
                );
                return oi_fetch_task(
                    handles.clone(),
                    layout_id,
                    pane_uid,
                    stream,
                    Some(req_id),
                    Some((from, to)),
                );
            }

            log::warn!(
                "OI Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
                short_id(pane_id),
                short_id(req_id),
                format_streams(ready_streams)
            );
        }
        FetchRange::Trades(from_time, to_time) => {
            let trade_info = ready_streams.iter().find_map(|stream| {
                if let StreamKind::Trades { ticker_info } = stream {
                    Some((*ticker_info, pane_id, *stream))
                } else {
                    None
                }
            });

            if let Some((ticker_info, pane_id, stream)) = trade_info {
                let exchange = ticker_info.exchange();
                let supports_exchange_fetch = supports_exchange_trade_fetch(exchange);
                let mode = trade_fetch_mode();

                if mode == TradeFetchMode::Server
                    && server.is_none()
                    && exchange.venue() != Venue::Binance
                {
                    return Task::done(FetchUpdate::Error {
                        pane_id,
                        error: "Server mode selected but the server URL is invalid.".to_string(),
                        req_id: Some(req_id),
                        fetch: Some(FetchRange::Trades(from_time, to_time)),
                    });
                }

                if mode == TradeFetchMode::Exchange && !supports_exchange_fetch {
                    return Task::done(FetchUpdate::Error {
                        pane_id,
                        error: format!(
                            "Trade fetch via exchange API is not supported for {}",
                            ticker_info.exchange()
                        ),
                        req_id: Some(req_id),
                        fetch: Some(FetchRange::Trades(from_time, to_time)),
                    });
                }

                if server.is_some() || supports_exchange_fetch {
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
                                    trade_outcome.unfilled_tail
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
                                    AdapterError::InvalidRequest(message)
                                        if message.starts_with("TimedOut:") =>
                                    {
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

                    return task;
                } else {
                    log::warn!(
                        "TRADE Skip | venue={} symbol={} req={} reason=unsupported_exchange range={}",
                        format_venue(&ticker_info),
                        format_symbol(&ticker_info),
                        short_id(req_id),
                        format_time_range(from_time, to_time)
                    );
                }
            } else {
                log::warn!(
                    "TRADE Skip | pane={} req={} reason=no_trade_stream ready_streams={}",
                    short_id(pane_id),
                    short_id(req_id),
                    format_streams(ready_streams)
                );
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

            if let Some((ticker_info, timeframe, pane_id, stream)) = kline_info {
                let supports_exchange_fetch = supports_exchange_trade_fetch(ticker_info.exchange());

                if supports_exchange_fetch {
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

                    return bubble_summary_fetch_task(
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
                    );
                }

                log::warn!(
                    "BUBBLE Summary Skip | venue={} symbol={} req={} reason=unsupported_exchange range={}",
                    format_venue(&ticker_info),
                    format_symbol(&ticker_info),
                    short_id(req_id),
                    format_time_range(from, to)
                );
            } else {
                log::warn!(
                    "BUBBLE Summary Skip | pane={} req={} reason=no_kline_stream ready_streams={}",
                    short_id(pane_id),
                    short_id(req_id),
                    format_streams(ready_streams)
                );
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

async fn fetch_klines_cached(
    handles: &AdapterHandles,
    ticker_info: TickerInfo,
    timeframe: Timeframe,
    range: Option<(UnixMs, UnixMs)>,
) -> Result<Vec<Kline>, AdapterError> {
    let Some((from, to)) = range else {
        let (from, to_exclusive) =
            recent_kline_range(ticker_info.exchange(), timeframe, UnixMs::now());
        return fetch_paged_klines(handles, ticker_info, timeframe, from, to_exclusive).await;
    };
    if from > to {
        return Err(AdapterError::InvalidRequest("Invalid kline range".into()));
    }
    let cache_epoch = current_cache_epoch();
    let to_exclusive = to.saturating_add(1);
    let cached = run_market_cache_blocking("read_klines", move |cache| {
        cache.read_klines(ticker_info, timeframe, from, to_exclusive)
    })
    .await;
    let Some(cached) = cached else {
        return fetch_paged_klines(handles, ticker_info, timeframe, from, to_exclusive).await;
    };

    let cache_complete = cached.is_complete();
    let mut combined = cached.records;
    for (gap_from, gap_to_exclusive) in cached.gaps {
        let mut fetched =
            fetch_paged_klines(handles, ticker_info, timeframe, gap_from, gap_to_exclusive).await?;
        fetched.sort_by_key(|kline| kline.time);
        fetched.dedup_by_key(|kline| kline.time);
        let fetched_for_cache = fetched.clone();
        let payload_bytes = estimate_records_bytes::<Kline>(fetched_for_cache.len());
        run_market_cache_write("store_klines", cache_epoch, payload_bytes, move |cache| {
            store_contiguous_klines(
                cache,
                ticker_info,
                timeframe,
                gap_from,
                gap_to_exclusive,
                &fetched_for_cache,
            );
        })
        .await;
        combined.extend(fetched);
    }
    combined.sort_by_key(|kline| kline.time);
    combined.dedup_by_key(|kline| kline.time);
    if cache_complete {
        log::debug!(
            "KLINE Network Skipped | venue={} symbol={} tf={timeframe:?} range={}",
            format_venue(&ticker_info),
            format_symbol(&ticker_info),
            format_time_range(from, to)
        );
    }
    Ok(combined)
}

async fn fetch_paged_klines(
    handles: &AdapterHandles,
    ticker: TickerInfo,
    timeframe: Timeframe,
    from: UnixMs,
    to_exclusive: UnixMs,
) -> Result<Vec<Kline>, AdapterError> {
    // Include the candle containing a non-aligned range start.
    collect_kline_pages(from.floor_to(timeframe), to_exclusive, |start, end| {
        handles.fetch_klines_page(ticker, timeframe, start, end)
    })
    .await
}

async fn collect_kline_pages<F, Fut>(
    mut from: UnixMs,
    to_exclusive: UnixMs,
    mut fetch_page: F,
) -> Result<Vec<Kline>, AdapterError>
where
    F: FnMut(UnixMs, UnixMs) -> Fut,
    Fut: std::future::Future<Output = Result<exchange::adapter::KlinePage, AdapterError>>,
{
    let mut records = Vec::new();
    while from < to_exclusive {
        let page = fetch_page(from, to_exclusive).await?;
        if page.next_from <= from || page.next_from > to_exclusive {
            return Err(AdapterError::InvalidRequest(
                "Kline pagination did not advance within the requested range".into(),
            ));
        }
        records.extend(
            page.data
                .into_iter()
                .filter(|bar| bar.time >= from && bar.time < page.next_from),
        );
        from = page.next_from;
    }
    records.sort_unstable_by_key(|bar| bar.time);
    records.dedup_by_key(|bar| bar.time);
    Ok(records)
}

#[cfg(test)]
mod kline_pagination_tests {
    use super::*;
    use exchange::adapter::KlinePage;
    use iced::futures::{executor::block_on, future::ready};
    fn bar(time: u64) -> Kline {
        Kline::new(
            time,
            100.0,
            101.0,
            99.0,
            100.0,
            exchange::Volume::TotalOnly(exchange::unit::Qty::from_f64(1.0)),
            exchange::unit::MinTicksize::from(0.01),
        )
    }
    #[test]
    fn pagination_continues_through_empty_pages_and_filters_response_boundaries() {
        let mut calls = Vec::new();
        let result = block_on(collect_kline_pages(UnixMs(0), UnixMs(300), |from, end| {
            calls.push((from, end));
            let data = match from.as_u64() {
                0 => vec![bar(0), bar(0), bar(100)],
                100 => Vec::new(),
                200 => vec![bar(200), bar(99), bar(300)],
                _ => panic!("unexpected page"),
            };
            ready(Ok(KlinePage {
                data,
                next_from: from.saturating_add(100),
            }))
        }))
        .unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            result.iter().map(|bar| bar.time).collect::<Vec<_>>(),
            [UnixMs(0), UnixMs(200)]
        );
    }
    #[test]
    fn invalid_page_cursor_fails_without_looping() {
        for next_from in [UnixMs(0), UnixMs(301)] {
            let mut calls = 0;
            let result = block_on(collect_kline_pages(UnixMs(0), UnixMs(300), |_, _| {
                calls += 1;
                ready(Ok(KlinePage {
                    data: Vec::new(),
                    next_from,
                }))
            }));
            assert!(result.is_err());
            assert_eq!(calls, 1);
        }
    }
    #[test]
    fn a_failed_page_never_reports_a_successful_complete_range() {
        let result = block_on(collect_kline_pages(UnixMs(0), UnixMs(300), |from, _| {
            ready(if from == UnixMs(0) {
                Ok(KlinePage {
                    data: vec![bar(0)],
                    next_from: UnixMs(100),
                })
            } else {
                Err(AdapterError::InvalidRequest("rate limited".into()))
            })
        }));
        assert!(result.is_err());
    }
}

async fn fetch_open_interest_cached(
    handles: &AdapterHandles,
    ticker_info: TickerInfo,
    timeframe: Timeframe,
    range: Option<(UnixMs, UnixMs)>,
) -> Result<Vec<OpenInterest>, AdapterError> {
    let Some((from, to)) = range else {
        return handles
            .fetch_open_interest(ticker_info, timeframe, None)
            .await;
    };
    let cache_epoch = current_cache_epoch();
    let to_exclusive = to.saturating_add(1);
    let cached = run_market_cache_blocking("read_open_interest", move |cache| {
        cache.read_open_interest(ticker_info, timeframe, from, to_exclusive)
    })
    .await;
    let Some(cached) = cached else {
        return handles
            .fetch_open_interest(ticker_info, timeframe, Some((from, to)))
            .await;
    };

    let cache_complete = cached.is_complete();
    let mut combined = cached.records;
    for (gap_from, gap_to_exclusive) in cached.gaps {
        let gap_to = gap_to_exclusive.saturating_sub(1);
        let fetched = handles
            .fetch_open_interest_with_coverage(ticker_info, timeframe, Some((gap_from, gap_to)))
            .await?;
        if fetched.complete {
            let fetched_for_cache = fetched.samples.clone();
            let payload_bytes = estimate_records_bytes::<OpenInterest>(fetched_for_cache.len());
            run_market_cache_write(
                "store_open_interest",
                cache_epoch,
                payload_bytes,
                move |cache| {
                    cache.store_open_interest(
                        ticker_info,
                        timeframe,
                        gap_from,
                        gap_to_exclusive,
                        &fetched_for_cache,
                    );
                },
            )
            .await;
        }
        combined.extend(fetched.samples);
    }
    combined.sort_by_key(|oi| oi.time);
    combined.dedup_by_key(|oi| oi.time);
    if cache_complete {
        log::debug!(
            "OI Network Skipped | venue={} symbol={} tf={timeframe:?} range={}",
            format_venue(&ticker_info),
            format_symbol(&ticker_info),
            format_time_range(from, to)
        );
    }
    Ok(combined)
}

pub fn oi_fetch_task(
    handles: AdapterHandles,
    layout_id: Uuid,
    pane_id: Uuid,
    stream: StreamKind,
    req_id: Option<Uuid>,
    range: Option<(UnixMs, UnixMs)>,
) -> Task<FetchUpdate> {
    let update_status = Task::done(FetchUpdate::Status {
        pane_id,
        status: FetchTaskStatus::Loading(InfoKind::FetchingOI),
    });

    let fetch_task = match stream {
        StreamKind::Kline {
            ticker_info,
            timeframe,
        } => {
            let fetch = async move {
                let started = Instant::now();
                log::info!(
                    "OI Request | pane={} req={} venue={} symbol={} tf={timeframe:?} range={}",
                    short_id(pane_id),
                    format_req_id(req_id),
                    format_venue(&ticker_info),
                    format_symbol(&ticker_info),
                    range.map_or("-".to_string(), |(from, to)| format_time_range(from, to))
                );

                let result =
                    fetch_open_interest_cached(&handles, ticker_info, timeframe, range).await;

                match &result {
                    Ok(oi) => {
                        if oi.is_empty() {
                            log::warn!(
                                "OI Empty | pane={} req={} range={} duration={}",
                                short_id(pane_id),
                                format_req_id(req_id),
                                range.map_or("-".to_string(), |(from, to)| format_time_range(
                                    from, to
                                )),
                                format_duration_ms(started.elapsed().as_millis() as u64)
                            );
                        }
                        log::info!(
                            "OI Done | pane={} req={} records={} first={} last={} duration={}",
                            short_id(pane_id),
                            format_req_id(req_id),
                            oi.len(),
                            oi.first()
                                .map_or("-".to_string(), |oi| format_time_short(oi.time)),
                            oi.last()
                                .map_or("-".to_string(), |oi| format_time_short(oi.time)),
                            format_duration_ms(started.elapsed().as_millis() as u64)
                        )
                    }
                    Err(err) => log::error!(
                        "OI Error | pane={} req={} duration={} error={err}",
                        short_id(pane_id),
                        format_req_id(req_id),
                        format_duration_ms(started.elapsed().as_millis() as u64)
                    ),
                }

                result
            };

            Task::perform(
                iced::futures::TryFutureExt::map_err(fetch, |err| err.ui_message()),
                move |result| match result {
                    Ok(oi) => {
                        let data = FetchedData::OI { data: oi, req_id };
                        FetchUpdate::Data {
                            layout_id,
                            pane_id,
                            data,
                            stream,
                        }
                    }
                    Err(err) => FetchUpdate::Error {
                        pane_id,
                        error: err,
                        req_id,
                        fetch: range.map(|(from, to)| FetchRange::OpenInterest {
                            from,
                            to,
                            timeframe,
                        }),
                    },
                },
            )
        }
        _ => {
            log::debug!(
                "Open interest fetch skipped: pane_id={pane_id}, req_id={req_id:?}, stream={stream:?}, reason=not_kline_stream"
            );
            Task::none()
        }
    };

    update_status.chain(fetch_task)
}

pub fn kline_fetch_task(
    handles: AdapterHandles,
    layout_id: Uuid,
    pane_id: Uuid,
    stream: StreamKind,
    req_id: Option<Uuid>,
    range: Option<(UnixMs, UnixMs)>,
) -> Task<FetchUpdate> {
    let update_status = Task::done(FetchUpdate::Status {
        pane_id,
        status: FetchTaskStatus::Loading(InfoKind::FetchingKlines),
    });

    let fetch_task = match stream {
        StreamKind::Kline {
            ticker_info,
            timeframe,
        } => {
            let fetch = async move {
                let started = Instant::now();
                log::info!(
                    "KLINE Request | pane={} req={} venue={} symbol={} tf={timeframe:?} range={}",
                    short_id(pane_id),
                    format_req_id(req_id),
                    format_venue(&ticker_info),
                    format_symbol(&ticker_info),
                    range.map_or("-".to_string(), |(from, to)| format_time_range(from, to))
                );

                let mut result = fetch_klines_cached(&handles, ticker_info, timeframe, range).await;
                let raw_count = result.as_ref().map_or(0, Vec::len);
                if let (Ok(klines), Some((from, to))) = (&mut result, range) {
                    let timeframe_ms = timeframe.to_milliseconds();
                    klines.retain(|kline| {
                        kline.time.saturating_add(timeframe_ms) > from && kline.time <= to
                    });
                }

                match &result {
                    Ok(klines) => {
                        if klines.is_empty() {
                            log::warn!(
                                "KLINE Empty | pane={} req={} range={} raw_records={} duration={}",
                                short_id(pane_id),
                                format_req_id(req_id),
                                range.map_or("-".to_string(), |(from, to)| format_time_range(
                                    from, to
                                )),
                                raw_count,
                                format_duration_ms(started.elapsed().as_millis() as u64)
                            );
                        }
                        log::info!(
                            "KLINE Done | pane={} req={} raw_records={} retained_records={} first={} last={} duration={}",
                            short_id(pane_id),
                            format_req_id(req_id),
                            raw_count,
                            klines.len(),
                            klines
                                .first()
                                .map_or("-".to_string(), |kline| format_time_short(kline.time)),
                            klines
                                .last()
                                .map_or("-".to_string(), |kline| format_time_short(kline.time)),
                            format_duration_ms(started.elapsed().as_millis() as u64)
                        )
                    }
                    Err(err) => log::error!(
                        "KLINE Error | pane={} req={} duration={} error={err}",
                        short_id(pane_id),
                        format_req_id(req_id),
                        format_duration_ms(started.elapsed().as_millis() as u64)
                    ),
                }

                result
            };

            Task::perform(
                iced::futures::TryFutureExt::map_err(fetch, |err| err.ui_message()),
                std::convert::identity,
            )
            .then(move |result| match result {
                Ok(klines) => {
                    let (data, completed) =
                        kline_success_updates(layout_id, pane_id, stream, req_id, range, klines);

                    // Data must reach every target pane before the terminal update
                    // clears reconnect activity and global backfill bookkeeping.
                    Task::done(data).chain(Task::done(completed))
                }
                Err(err) => Task::done(FetchUpdate::Error {
                    pane_id,
                    error: err,
                    req_id,
                    fetch: range.map(|(from, to)| FetchRange::Kline(from, to)),
                }),
            })
        }
        _ => {
            log::debug!(
                "KLINE Skip | pane={} req={:?} reason=not_kline_stream",
                short_id(pane_id),
                req_id.map(short_id)
            );
            Task::none()
        }
    };

    update_status.chain(fetch_task)
}

pub fn fetch_trades_batched(
    server: Option<ServerClient>,
    handles: AdapterHandles,
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_time: UnixMs,
    data_path: PathBuf,
    req_id: Uuid,
) -> impl Straw<TradeFetchOutcome, Vec<Trade>, AdapterError> {
    let venue = format_venue(&ticker_info);
    let symbol = format_symbol(&ticker_info);

    sipper(async move |mut progress| {
        let cache_epoch = current_cache_epoch();
        let started = Instant::now();
        let mut total_trades = 0usize;
        let mut request_count = 0usize;
        let mut last_progress_log = Instant::now();
        let to_exclusive = to_time.saturating_add(1);
        let (cached_trades, gaps) = match run_market_cache_blocking("read_trades", move |cache| {
            cache.read_trades(ticker_info, from_time, to_exclusive)
        })
        .await
        {
            Some(cached) => (cached.records, cached.gaps),
            None => (Vec::new(), vec![(from_time, to_exclusive)]),
        };

        log::info!(
            "TRADE Worker | {venue} {symbol} req={} range={} path={} cached={} gaps={}",
            short_id(req_id),
            format_time_range(from_time, to_time),
            data_path.display(),
            cached_trades.len(),
            gaps.len()
        );

        let mut final_latest = cached_trades
            .last()
            .map_or(from_time, |trade| trade.time.min(to_time));
        for chunk in cached_trades.chunks(10_000) {
            total_trades = total_trades.saturating_add(chunk.len());
            let () = progress.send(chunk.to_vec()).await;
        }

        let network_started = Instant::now();
        let network_gaps = coalesce_trade_fetch_gaps(&gaps, TRADE_GAP_COALESCE_BRIDGE_MS);
        if network_gaps.len() < gaps.len() {
            log::info!(
                "TRADE GapCoalesce | venue={venue} symbol={symbol} req={} original={} coalesced={}",
                short_id(req_id),
                gaps.len(),
                network_gaps.len()
            );
        }
        for (gap_from, gap_to_exclusive) in network_gaps {
            if gap_from >= gap_to_exclusive {
                continue;
            }
            let target_to = gap_to_exclusive.saturating_sub(1);
            let mut latest_trade_t = gap_from;
            let mut consecutive_no_progress = 0usize;
            let mut prev_request_from = None;
            let mut prev_request_to = None;
            let mut last_trade_id = None;

            loop {
                if latest_trade_t > target_to {
                    break;
                }
                // Overall worker timeout covers all network gaps, but cached
                // batches are emitted immediately and do not consume it.
                if network_started.elapsed() >= TRADE_WORKER_TIMEOUT {
                    log::warn!(
                        "TRADE Worker Yield | venue={venue} symbol={symbol} req={} range={} elapsed={} requests={request_count} trades={total_trades} retry_from={} target_to={}",
                        short_id(req_id),
                        format_time_range(from_time, to_time),
                        format_duration_ms(started.elapsed().as_millis() as u64),
                        format_time_short(latest_trade_t),
                        format_time_short(to_time)
                    );
                    return interrupted_trade_fetch(
                        from_time,
                        to_time,
                        latest_trade_t,
                        format!(
                            "worker exceeded {}",
                            format_duration_ms(TRADE_WORKER_TIMEOUT.as_millis() as u64)
                        ),
                    );
                }

                request_count += 1;
                if prev_request_from == Some(latest_trade_t) && prev_request_to == Some(target_to) {
                    log::warn!(
                        "TRADE Stop | venue={venue} symbol={symbol} reason=duplicate_request_bounds from={} target_to={} requests={request_count} trades={total_trades} duration={}",
                        format_time_short(latest_trade_t),
                        format_time_short(target_to),
                        format_duration_ms(started.elapsed().as_millis() as u64)
                    );
                    break;
                }
                prev_request_from = Some(latest_trade_t);
                prev_request_to = Some(target_to);

                let request_from = latest_trade_t;
                let request_started = Instant::now();
                log::debug!(
                    "TRADE Request | venue={venue} symbol={symbol} req={} request_idx={request_count} from={} target_to={}",
                    short_id(req_id),
                    format_time_short(request_from),
                    format_time_short(target_to)
                );

                let fetch_result = tokio::time::timeout(TRADE_REST_REQUEST_TIMEOUT, async {
                    if let Some(client) = server.as_ref() {
                        client
                            .fetch_trades_arrow(ticker_info, request_from, target_to, ARROW_LIMIT)
                            .await
                            .map(|parsed| parsed.trades)
                    } else {
                        handles
                            .fetch_trades(ticker_info, request_from, Some(data_path.clone()))
                            .await
                    }
                })
                .await;

                match fetch_result {
                    Err(_) => {
                        let elapsed = request_started.elapsed().as_millis() as u64;
                        log::error!(
                            "TRADE TimedOut | venue={venue} symbol={symbol} req={} request_idx={request_count} from={} target_to={} timeout={} duration={}",
                            short_id(req_id),
                            format_time_short(request_from),
                            format_time_short(target_to),
                            format_duration_ms(TRADE_REST_REQUEST_TIMEOUT.as_millis() as u64),
                            format_duration_ms(elapsed)
                        );
                        return interrupted_trade_fetch(
                            from_time,
                            to_time,
                            request_from,
                            format!(
                                "REST trade fetch exceeded {}",
                                format_duration_ms(TRADE_REST_REQUEST_TIMEOUT.as_millis() as u64)
                            ),
                        );
                    }
                    Ok(Ok(raw_batch)) => {
                        let elapsed = request_started.elapsed().as_millis() as u64;
                        let prev_latest_trade_t = latest_trade_t;
                        log::debug!(
                            "TRADE Response | venue={venue} symbol={symbol} req={} request_idx={request_count} trades={} first={} last={} duration={}",
                            short_id(req_id),
                            raw_batch.len(),
                            format_optional_time(raw_batch.first().map(|trade| trade.time)),
                            format_optional_time(raw_batch.last().map(|trade| trade.time)),
                            format_duration_ms(elapsed)
                        );

                        if raw_batch.is_empty() {
                            log::warn!(
                                "TRADE Stop | venue={venue} symbol={symbol} reason=empty_batch_before_target latest={} target_to={} remaining_ms={} requests={request_count} trades={total_trades} total_duration={}",
                                format_time_short(latest_trade_t),
                                format_time_short(target_to),
                                target_to.saturating_diff(latest_trade_t),
                                format_duration_ms(started.elapsed().as_millis() as u64)
                            );
                            return Ok(TradeFetchOutcome::empty(request_from, to_time));
                        }

                        latest_trade_t =
                            raw_batch.last().map_or(latest_trade_t, |trade| trade.time);
                        final_latest = final_latest.max(latest_trade_t.min(target_to));
                        let covered_to_exclusive = latest_trade_t.min(target_to).saturating_add(1);
                        let (cache_batch, discarded) = filter_new_fetched_trades(
                            raw_batch,
                            request_from,
                            gap_to_exclusive,
                            &mut last_trade_id,
                        );
                        let mut batch = cache_batch.clone();
                        batch.retain(|trade| trade_time_is_in_gaps(trade.time, &gaps));
                        if discarded > 0 {
                            log::debug!(
                                "TRADE Dedup | venue={venue} symbol={symbol} request_idx={request_count} discarded={discarded} retained={}",
                                cache_batch.len()
                            );
                        }
                        if request_from < covered_to_exclusive {
                            let cache_batch = cache_batch.clone();
                            let payload_bytes = estimate_records_bytes::<Trade>(cache_batch.len());
                            run_market_cache_write(
                                "store_trades",
                                cache_epoch,
                                payload_bytes,
                                move |cache| {
                                    cache.store_trades(
                                        ticker_info,
                                        request_from,
                                        covered_to_exclusive,
                                        &cache_batch,
                                    );
                                },
                            )
                            .await;
                        }

                        if latest_trade_t <= prev_latest_trade_t {
                            consecutive_no_progress += 1;
                            let remaining_ms = target_to.saturating_diff(latest_trade_t);
                            log::warn!(
                                "TRADE NoProgress | venue={venue} symbol={symbol} request_idx={request_count} prev_latest={} new_latest={} target_to={} remaining_ms={remaining_ms} consecutive={consecutive_no_progress} reason=batch_last_not_after_latest",
                                format_time_short(prev_latest_trade_t),
                                format_time_short(latest_trade_t),
                                format_time_short(target_to)
                            );

                            if remaining_ms <= NO_PROGRESS_REMAINING_EPSILON_MS
                                || consecutive_no_progress >= TRADE_NO_PROGRESS_MAX_CONSECUTIVE
                            {
                                let tail_from = latest_trade_t.saturating_add(1);
                                if !batch.is_empty() {
                                    let () = progress.send(batch).await;
                                }
                                return Ok(TradeFetchOutcome::retryable(tail_from, to_time));
                            }

                            let advanced = latest_trade_t.saturating_add(1);
                            if advanced >= target_to {
                                if !batch.is_empty() {
                                    let () = progress.send(batch).await;
                                }
                                return Ok(TradeFetchOutcome::retryable(advanced, to_time));
                            }
                            latest_trade_t = advanced;
                            prev_request_from = None;
                        } else {
                            consecutive_no_progress = 0;
                        }

                        total_trades = total_trades.saturating_add(batch.len());
                        if last_progress_log.elapsed().as_secs() >= 5
                            || request_count.is_multiple_of(10)
                        {
                            log::info!(
                                "TRADE Progress | venue={venue} symbol={symbol} request_idx={request_count} trades={total_trades} latest={} target_to={} remaining_ms={} elapsed={}",
                                format_time_short(latest_trade_t),
                                format_time_short(target_to),
                                target_to.saturating_diff(latest_trade_t),
                                format_duration_ms(started.elapsed().as_millis() as u64)
                            );
                            last_progress_log = Instant::now();
                        }
                        if !batch.is_empty() {
                            let () = progress.send(batch).await;
                        }
                        if latest_trade_t >= target_to {
                            break;
                        }
                    }
                    Ok(Err(err)) => {
                        log::error!(
                            "TRADE Error | venue={venue} symbol={symbol} req={} request_idx={request_count} from={} duration={} error={err}",
                            short_id(req_id),
                            format_time_short(latest_trade_t),
                            format_duration_ms(request_started.elapsed().as_millis() as u64)
                        );
                        return Err(err);
                    }
                }
            }
        }

        log::info!(
            "TRADE Worker Done | venue={venue} symbol={symbol} req={} range={} requests={request_count} returned_trades={total_trades} cached={} final_latest={} duration={}",
            short_id(req_id),
            format_time_range(from_time, to_time),
            cached_trades.len(),
            format_time_short(final_latest),
            format_duration_ms(started.elapsed().as_millis() as u64)
        );

        Ok(TradeFetchOutcome::default())
    })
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

#[cfg(test)]
mod tests {
    use super::*;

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
