use std::time::Instant;

use exchange::adapter::{AdapterError, AdapterHandles, StreamKind};
use exchange::{Kline, TickerInfo, Timeframe, UnixMs};
use iced::Task;
use uuid::Uuid;

use crate::connector::persistent_cache::{
    current_cache_epoch, estimate_records_bytes, run_market_cache_blocking, run_market_cache_write,
};

use super::format::{
    format_duration_ms, format_req_id, format_symbol, format_time_range, format_time_short,
    format_venue, short_id,
};
use super::policy::{kline_success_updates, recent_kline_range, store_contiguous_klines};
use super::{FetchRange, FetchTaskStatus, FetchUpdate, InfoKind};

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
