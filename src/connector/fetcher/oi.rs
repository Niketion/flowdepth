use std::time::Instant;

use exchange::adapter::{AdapterError, AdapterHandles, StreamKind};
use exchange::{OpenInterest, TickerInfo, Timeframe, UnixMs};
use iced::Task;
use uuid::Uuid;

use crate::connector::persistent_cache::{
    current_cache_epoch, estimate_records_bytes, run_market_cache_blocking, run_market_cache_write,
};

use super::format::{
    format_duration_ms, format_req_id, format_symbol, format_time_range, format_time_short,
    format_venue, short_id,
};
use super::{FetchRange, FetchTaskStatus, FetchUpdate, FetchedData, InfoKind};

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
