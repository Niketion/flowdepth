use exchange::{TickerInfo, UnixMs, adapter::StreamKind};
use uuid::Uuid;

use super::FetchRange;

/// Format a ticker symbol for display (e.g., "BTCUSDT")
pub fn format_symbol(ticker_info: &TickerInfo) -> String {
    ticker_info
        .ticker
        .display_symbol()
        .unwrap_or(&ticker_info.ticker.to_string())
        .to_string()
}

/// Format an exchange venue for display (e.g., "BinanceLinear")
pub fn format_venue(ticker_info: &TickerInfo) -> String {
    format!("{:?}", ticker_info.exchange())
}

/// Format a ticker with venue and symbol for structured diagnostics.
pub fn format_ticker(ticker_info: &TickerInfo) -> String {
    format!(
        "{}/{}",
        format_venue(ticker_info),
        format_symbol(ticker_info)
    )
}

/// Format a stream kind compactly while preserving the important route keys.
pub fn format_stream(stream: &StreamKind) -> String {
    match stream {
        StreamKind::Kline {
            ticker_info,
            timeframe,
        } => format!("Kline:{}:{timeframe:?}", format_ticker(ticker_info)),
        StreamKind::Depth {
            ticker_info,
            depth_aggr,
            push_freq,
        } => format!(
            "Depth:{}:aggr={depth_aggr:?}:freq={push_freq:?}",
            format_ticker(ticker_info)
        ),
        StreamKind::Trades { ticker_info } => {
            format!("Trades:{}", format_ticker(ticker_info))
        }
    }
}

/// Format a stream slice for bounded single-line diagnostics.
pub fn format_streams(streams: &[StreamKind]) -> String {
    streams
        .iter()
        .map(format_stream)
        .collect::<Vec<_>>()
        .join(",")
}

/// Format an optional request id.
pub fn format_req_id(req_id: Option<Uuid>) -> String {
    req_id.map_or("-".to_string(), short_id)
}

/// Format an optional timestamp.
pub fn format_optional_time(ms: Option<UnixMs>) -> String {
    ms.map_or("-".to_string(), format_time_short)
}

/// Format a UnixMs timestamp as HH:MM:SS.mmm
pub fn format_time_short(ms: UnixMs) -> String {
    let dt = chrono::DateTime::from_timestamp_millis(ms.as_u64() as i64)
        .unwrap_or_default()
        .with_timezone(&chrono::Local);
    dt.format("%H:%M:%S%.3f").to_string()
}

/// Format a time range as HH:MM:SS.mmm → HH:MM:SS.mmm
pub fn format_time_range(from: UnixMs, to: UnixMs) -> String {
    format!("{} → {}", format_time_short(from), format_time_short(to))
}

/// Format a duration in milliseconds as human-readable (e.g., "3.7s" or "625ms")
pub fn format_duration_ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

/// Shorten a UUID to first 8 characters
pub fn short_id(id: Uuid) -> String {
    let s = id.to_string();
    s[..8.min(s.len())].to_string()
}

/// Format a FetchRange as a human-readable string
pub fn format_fetch_range(fetch: &FetchRange) -> String {
    match fetch {
        FetchRange::Kline(from, to) => {
            format!("Kline {}", format_time_range(*from, *to))
        }
        FetchRange::OpenInterest {
            from,
            to,
            timeframe,
        } => {
            format!("OI {} source={timeframe}", format_time_range(*from, *to))
        }
        FetchRange::Trades(from, to) => {
            format!("Trades {}", format_time_range(*from, *to))
        }
        FetchRange::BubbleSummary {
            from,
            to,
            timeframe_ms,
            ..
        } => {
            format!(
                "BubbleSummary {} tf_ms={timeframe_ms}",
                format_time_range(*from, *to)
            )
        }
    }
}

pub fn format_fetch_range_compact(fetch: Option<FetchRange>) -> String {
    fetch.map_or("-".to_string(), |fetch| format_fetch_range(&fetch))
}
