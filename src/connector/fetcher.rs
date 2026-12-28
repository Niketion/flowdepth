use std::sync::RwLock;
use std::time::Duration;

use exchange::adapter::Exchange;

mod format;
mod handler;
mod kline;
mod oi;
mod policy;
mod request;
mod trades;
mod types;

pub use data::TradeFetchMode;
pub use format::*;
pub use handler::RequestHandler;
pub use kline::kline_fetch_task;
pub use oi::oi_fetch_task;
pub use policy::supports_exchange_trade_fetch;
use policy::trade_fetch_enabled_for_mode;
pub use request::{request_fetch, request_fetch_many};
pub use trades::fetch_trades_batched;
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
