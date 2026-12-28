use std::path::{Path, PathBuf};
use std::time::Instant;

use exchange::adapter::{AdapterError, AdapterHandles};
use exchange::{TickerInfo, Trade, UnixMs};
use iced::task::{Straw, sipper};
use uuid::Uuid;

use crate::connector::client::ServerClient;
use crate::connector::persistent_cache::{
    current_cache_epoch, estimate_records_bytes, run_market_cache_blocking, run_market_cache_write,
};

use super::format::{
    format_duration_ms, format_optional_time, format_symbol, format_time_range, format_time_short,
    format_venue, short_id,
};
use super::policy::{
    TRADE_GAP_COALESCE_BRIDGE_MS, coalesce_trade_fetch_gaps, filter_new_fetched_trades,
    interrupted_trade_fetch, trade_time_is_in_gaps,
};
use super::types::TradeFetchOutcome;
use super::{
    ARROW_LIMIT, NO_PROGRESS_REMAINING_EPSILON_MS, TRADE_NO_PROGRESS_MAX_CONSECUTIVE,
    TRADE_REST_REQUEST_TIMEOUT, TRADE_WORKER_TIMEOUT,
};

enum TradeBatchError {
    TimedOut,
    Fetch(AdapterError),
}

enum NoProgressTail {
    RetryFrom(UnixMs),
    AdvanceTo(UnixMs),
}

enum TradeBatchOutcome {
    Continue {
        batch: Vec<Trade>,
        gap_complete: bool,
    },
    StopGap,
    Finished {
        batch: Vec<Trade>,
        outcome: TradeFetchOutcome,
    },
    Failed(AdapterError),
}

struct TradeWorkerState {
    total_trades: usize,
    request_count: usize,
    last_progress_log: Instant,
    final_latest: UnixMs,
}

struct TradeGapState {
    gap_to_exclusive: UnixMs,
    target_to: UnixMs,
    latest_trade_t: UnixMs,
    consecutive_no_progress: usize,
    prev_request_from: Option<UnixMs>,
    prev_request_to: Option<UnixMs>,
    last_trade_id: Option<u64>,
}

impl TradeGapState {
    fn new(gap_from: UnixMs, gap_to_exclusive: UnixMs) -> Self {
        Self {
            gap_to_exclusive,
            target_to: gap_to_exclusive.saturating_sub(1),
            latest_trade_t: gap_from,
            consecutive_no_progress: 0,
            prev_request_from: None,
            prev_request_to: None,
            last_trade_id: None,
        }
    }
}

struct TradeFetchStep<'a> {
    server: Option<&'a ServerClient>,
    handles: &'a AdapterHandles,
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_time: UnixMs,
    data_path: &'a PathBuf,
    req_id: Uuid,
    venue: &'a str,
    symbol: &'a str,
    cache_epoch: u64,
    gaps: &'a [(UnixMs, UnixMs)],
    started: Instant,
}

async fn read_cached_trades(
    ticker_info: TickerInfo,
    from_time: UnixMs,
    to_exclusive: UnixMs,
) -> (Vec<Trade>, Vec<(UnixMs, UnixMs)>) {
    match run_market_cache_blocking("read_trades", move |cache| {
        cache.read_trades(ticker_info, from_time, to_exclusive)
    })
    .await
    {
        Some(cached) => (cached.records, cached.gaps),
        None => (Vec::new(), vec![(from_time, to_exclusive)]),
    }
}

async fn fetch_arrow_trade_batch(
    client: &ServerClient,
    ticker_info: TickerInfo,
    request_from: UnixMs,
    target_to: UnixMs,
) -> Result<Vec<Trade>, AdapterError> {
    client
        .fetch_trades_arrow(ticker_info, request_from, target_to, ARROW_LIMIT)
        .await
        .map(|parsed| parsed.trades)
}

async fn fetch_exchange_trade_batch(
    handles: &AdapterHandles,
    ticker_info: TickerInfo,
    request_from: UnixMs,
    data_path: &Path,
) -> Result<Vec<Trade>, AdapterError> {
    handles
        .fetch_trades(ticker_info, request_from, Some(data_path.to_path_buf()))
        .await
}

async fn request_trade_batch(
    server: Option<&ServerClient>,
    handles: &AdapterHandles,
    ticker_info: TickerInfo,
    request_from: UnixMs,
    target_to: UnixMs,
    data_path: &Path,
) -> Result<Vec<Trade>, TradeBatchError> {
    let fetch_result = tokio::time::timeout(TRADE_REST_REQUEST_TIMEOUT, async {
        if let Some(client) = server {
            fetch_arrow_trade_batch(client, ticker_info, request_from, target_to).await
        } else {
            fetch_exchange_trade_batch(handles, ticker_info, request_from, data_path).await
        }
    })
    .await;

    match fetch_result {
        Ok(Ok(raw_batch)) => Ok(raw_batch),
        Ok(Err(err)) => Err(TradeBatchError::Fetch(err)),
        Err(_) => Err(TradeBatchError::TimedOut),
    }
}

fn no_progress_tail(
    latest_trade_t: UnixMs,
    target_to: UnixMs,
    consecutive_no_progress: usize,
) -> NoProgressTail {
    let remaining_ms = target_to.saturating_diff(latest_trade_t);
    if remaining_ms <= NO_PROGRESS_REMAINING_EPSILON_MS
        || consecutive_no_progress >= TRADE_NO_PROGRESS_MAX_CONSECUTIVE
    {
        return NoProgressTail::RetryFrom(latest_trade_t.saturating_add(1));
    }
    let advanced = latest_trade_t.saturating_add(1);
    if advanced >= target_to {
        return NoProgressTail::RetryFrom(advanced);
    }
    NoProgressTail::AdvanceTo(advanced)
}

impl<'a> TradeFetchStep<'a> {
    async fn fetch_next_batch(
        &self,
        worker: &mut TradeWorkerState,
        gap: &mut TradeGapState,
    ) -> TradeBatchOutcome {
        worker.request_count += 1;
        if gap.prev_request_from == Some(gap.latest_trade_t)
            && gap.prev_request_to == Some(gap.target_to)
        {
            log::warn!(
                "TRADE Stop | venue={} symbol={} reason=duplicate_request_bounds from={} target_to={} requests={} trades={} duration={}",
                self.venue,
                self.symbol,
                format_time_short(gap.latest_trade_t),
                format_time_short(gap.target_to),
                worker.request_count,
                worker.total_trades,
                format_duration_ms(self.started.elapsed().as_millis() as u64)
            );
            return TradeBatchOutcome::StopGap;
        }
        gap.prev_request_from = Some(gap.latest_trade_t);
        gap.prev_request_to = Some(gap.target_to);

        let request_from = gap.latest_trade_t;
        let request_started = Instant::now();
        log::debug!(
            "TRADE Request | venue={} symbol={} req={} request_idx={} from={} target_to={}",
            self.venue,
            self.symbol,
            short_id(self.req_id),
            worker.request_count,
            format_time_short(request_from),
            format_time_short(gap.target_to)
        );

        let raw_batch = match request_trade_batch(
            self.server,
            self.handles,
            self.ticker_info,
            request_from,
            gap.target_to,
            self.data_path,
        )
        .await
        {
            Ok(raw_batch) => raw_batch,
            Err(TradeBatchError::TimedOut) => {
                let elapsed = request_started.elapsed().as_millis() as u64;
                log::error!(
                    "TRADE TimedOut | venue={} symbol={} req={} request_idx={} from={} target_to={} timeout={} duration={}",
                    self.venue,
                    self.symbol,
                    short_id(self.req_id),
                    worker.request_count,
                    format_time_short(request_from),
                    format_time_short(gap.target_to),
                    format_duration_ms(TRADE_REST_REQUEST_TIMEOUT.as_millis() as u64),
                    format_duration_ms(elapsed)
                );
                return match interrupted_trade_fetch(
                    self.from_time,
                    self.to_time,
                    request_from,
                    format!(
                        "REST trade fetch exceeded {}",
                        format_duration_ms(TRADE_REST_REQUEST_TIMEOUT.as_millis() as u64)
                    ),
                ) {
                    Ok(outcome) => TradeBatchOutcome::Finished {
                        batch: Vec::new(),
                        outcome,
                    },
                    Err(err) => TradeBatchOutcome::Failed(err),
                };
            }
            Err(TradeBatchError::Fetch(err)) => {
                log::error!(
                    "TRADE Error | venue={} symbol={} req={} request_idx={} from={} duration={} error={err}",
                    self.venue,
                    self.symbol,
                    short_id(self.req_id),
                    worker.request_count,
                    format_time_short(gap.latest_trade_t),
                    format_duration_ms(request_started.elapsed().as_millis() as u64)
                );
                return TradeBatchOutcome::Failed(err);
            }
        };

        let elapsed = request_started.elapsed().as_millis() as u64;
        let prev_latest_trade_t = gap.latest_trade_t;
        log::debug!(
            "TRADE Response | venue={} symbol={} req={} request_idx={} trades={} first={} last={} duration={}",
            self.venue,
            self.symbol,
            short_id(self.req_id),
            worker.request_count,
            raw_batch.len(),
            format_optional_time(raw_batch.first().map(|trade| trade.time)),
            format_optional_time(raw_batch.last().map(|trade| trade.time)),
            format_duration_ms(elapsed)
        );

        if raw_batch.is_empty() {
            log::warn!(
                "TRADE Stop | venue={} symbol={} reason=empty_batch_before_target latest={} target_to={} remaining_ms={} requests={} trades={} total_duration={}",
                self.venue,
                self.symbol,
                format_time_short(gap.latest_trade_t),
                format_time_short(gap.target_to),
                gap.target_to.saturating_diff(gap.latest_trade_t),
                worker.request_count,
                worker.total_trades,
                format_duration_ms(self.started.elapsed().as_millis() as u64)
            );
            return TradeBatchOutcome::Finished {
                batch: Vec::new(),
                outcome: TradeFetchOutcome::empty(request_from, self.to_time),
            };
        }

        gap.latest_trade_t = raw_batch
            .last()
            .map_or(gap.latest_trade_t, |trade| trade.time);
        worker.final_latest = worker
            .final_latest
            .max(gap.latest_trade_t.min(gap.target_to));
        let covered_to_exclusive = gap.latest_trade_t.min(gap.target_to).saturating_add(1);
        let (cache_batch, discarded) = filter_new_fetched_trades(
            raw_batch,
            request_from,
            gap.gap_to_exclusive,
            &mut gap.last_trade_id,
        );
        let mut batch = cache_batch.clone();
        batch.retain(|trade| trade_time_is_in_gaps(trade.time, self.gaps));
        if discarded > 0 {
            log::debug!(
                "TRADE Dedup | venue={} symbol={} request_idx={} discarded={discarded} retained={}",
                self.venue,
                self.symbol,
                worker.request_count,
                cache_batch.len()
            );
        }
        if request_from < covered_to_exclusive {
            let cache_batch = cache_batch.clone();
            let payload_bytes = estimate_records_bytes::<Trade>(cache_batch.len());
            let ticker_info = self.ticker_info;
            run_market_cache_write(
                "store_trades",
                self.cache_epoch,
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

        if gap.latest_trade_t <= prev_latest_trade_t {
            gap.consecutive_no_progress += 1;
            let remaining_ms = gap.target_to.saturating_diff(gap.latest_trade_t);
            log::warn!(
                "TRADE NoProgress | venue={} symbol={} request_idx={} prev_latest={} new_latest={} target_to={} remaining_ms={remaining_ms} consecutive={} reason=batch_last_not_after_latest",
                self.venue,
                self.symbol,
                worker.request_count,
                format_time_short(prev_latest_trade_t),
                format_time_short(gap.latest_trade_t),
                format_time_short(gap.target_to),
                gap.consecutive_no_progress
            );

            match no_progress_tail(
                gap.latest_trade_t,
                gap.target_to,
                gap.consecutive_no_progress,
            ) {
                NoProgressTail::RetryFrom(tail_from) => {
                    return TradeBatchOutcome::Finished {
                        batch,
                        outcome: TradeFetchOutcome::retryable(tail_from, self.to_time),
                    };
                }
                NoProgressTail::AdvanceTo(advanced) => {
                    gap.latest_trade_t = advanced;
                    gap.prev_request_from = None;
                }
            }
        } else {
            gap.consecutive_no_progress = 0;
        }

        worker.total_trades = worker.total_trades.saturating_add(batch.len());
        if worker.last_progress_log.elapsed().as_secs() >= 5
            || worker.request_count.is_multiple_of(10)
        {
            log::info!(
                "TRADE Progress | venue={} symbol={} request_idx={} trades={} latest={} target_to={} remaining_ms={} elapsed={}",
                self.venue,
                self.symbol,
                worker.request_count,
                worker.total_trades,
                format_time_short(gap.latest_trade_t),
                format_time_short(gap.target_to),
                gap.target_to.saturating_diff(gap.latest_trade_t),
                format_duration_ms(self.started.elapsed().as_millis() as u64)
            );
            worker.last_progress_log = Instant::now();
        }
        TradeBatchOutcome::Continue {
            batch,
            gap_complete: gap.latest_trade_t >= gap.target_to,
        }
    }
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
        let to_exclusive = to_time.saturating_add(1);
        let (cached_trades, gaps) = read_cached_trades(ticker_info, from_time, to_exclusive).await;

        log::info!(
            "TRADE Worker | {venue} {symbol} req={} range={} path={} cached={} gaps={}",
            short_id(req_id),
            format_time_range(from_time, to_time),
            data_path.display(),
            cached_trades.len(),
            gaps.len()
        );

        let mut worker = TradeWorkerState {
            total_trades: 0,
            request_count: 0,
            last_progress_log: Instant::now(),
            final_latest: cached_trades
                .last()
                .map_or(from_time, |trade| trade.time.min(to_time)),
        };
        for chunk in cached_trades.chunks(10_000) {
            worker.total_trades = worker.total_trades.saturating_add(chunk.len());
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
        let step = TradeFetchStep {
            server: server.as_ref(),
            handles: &handles,
            ticker_info,
            from_time,
            to_time,
            data_path: &data_path,
            req_id,
            venue: &venue,
            symbol: &symbol,
            cache_epoch,
            gaps: &gaps,
            started,
        };
        for (gap_from, gap_to_exclusive) in network_gaps {
            if gap_from >= gap_to_exclusive {
                continue;
            }
            let mut gap = TradeGapState::new(gap_from, gap_to_exclusive);

            loop {
                if gap.latest_trade_t > gap.target_to {
                    break;
                }
                // Overall worker timeout covers all network gaps, but cached
                // batches are emitted immediately and do not consume it.
                if network_started.elapsed() >= TRADE_WORKER_TIMEOUT {
                    log::warn!(
                        "TRADE Worker Yield | venue={venue} symbol={symbol} req={} range={} elapsed={} requests={} trades={} retry_from={} target_to={}",
                        short_id(req_id),
                        format_time_range(from_time, to_time),
                        format_duration_ms(started.elapsed().as_millis() as u64),
                        worker.request_count,
                        worker.total_trades,
                        format_time_short(gap.latest_trade_t),
                        format_time_short(to_time)
                    );
                    return interrupted_trade_fetch(
                        from_time,
                        to_time,
                        gap.latest_trade_t,
                        format!(
                            "worker exceeded {}",
                            format_duration_ms(TRADE_WORKER_TIMEOUT.as_millis() as u64)
                        ),
                    );
                }

                match step.fetch_next_batch(&mut worker, &mut gap).await {
                    TradeBatchOutcome::Continue {
                        batch,
                        gap_complete,
                    } => {
                        if !batch.is_empty() {
                            let () = progress.send(batch).await;
                        }
                        if gap_complete {
                            break;
                        }
                    }
                    TradeBatchOutcome::StopGap => break,
                    TradeBatchOutcome::Finished { batch, outcome } => {
                        if !batch.is_empty() {
                            let () = progress.send(batch).await;
                        }
                        return Ok(outcome);
                    }
                    TradeBatchOutcome::Failed(err) => return Err(err),
                }
            }
        }

        log::info!(
            "TRADE Worker Done | venue={venue} symbol={symbol} req={} range={} requests={} returned_trades={} cached={} final_latest={} duration={}",
            short_id(req_id),
            format_time_range(from_time, to_time),
            worker.request_count,
            worker.total_trades,
            cached_trades.len(),
            format_time_short(worker.final_latest),
            format_duration_ms(started.elapsed().as_millis() as u64)
        );

        Ok(TradeFetchOutcome::default())
    })
}
