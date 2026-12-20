use crate::{
    Kline, OpenInterest, Price, Qty, Ticker, TickerInfo, TickerStats, Timeframe, UnixMs,
    serde_util,
    unit::qty::{QtyNormalization, SizeUnit, volume_size_unit},
};

use super::{
    HttpHub, MarketKind, OkexLimiter, REST_API_BASE, exchange_from_market_type,
    raw_qty_unit_from_market_type, timeframe_to_okx_bar,
};
use crate::adapter::Venue;
use crate::adapter::http::{gather_items, gather_metadata, merge_metadata_scopes, ok_scopes};
use crate::adapter::hub::AdapterError;
use crate::adapter::{KlinePage, OpenInterestHistory, kline_page_end};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct DataEnvelope<T> {
    code: String,
    msg: Option<String>,
    data: Option<Vec<T>>,
}

impl<T> DataEnvelope<T> {
    fn into_data(self) -> Result<Vec<T>, AdapterError> {
        if self.code != "0" {
            return Err(AdapterError::ParseError(format!(
                "OKX request failed: {} ({})",
                self.msg.as_deref().unwrap_or(""),
                self.code
            )));
        }
        self.data
            .ok_or_else(|| AdapterError::ParseError("OKX response missing data array".into()))
    }
}

const MAX_KLINE_BARS: u64 = 300;

pub(super) async fn fetch_ticker_metadata(
    hub: &mut HttpHub<OkexLimiter>,
    markets: &[MarketKind],
) -> Result<super::super::TickerMetadata, AdapterError> {
    let include_spot = markets.contains(&MarketKind::Spot);
    let include_perps = markets
        .iter()
        .any(|m| matches!(m, MarketKind::LinearPerps | MarketKind::InversePerps));

    let mut results = Vec::new();
    if include_spot {
        results.push(("spot", fetch_spot_metadata(hub).await));
    }
    if include_perps {
        results.push(("swap", fetch_swap_metadata(hub, markets).await));
    }

    merge_metadata_scopes(Venue::Okex, results)
}

async fn fetch_spot_metadata(
    hub: &mut HttpHub<OkexLimiter>,
) -> Result<super::super::TickerMetadata, AdapterError> {
    let url = format!("{REST_API_BASE}/public/instruments?instType=SPOT");
    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;
    let exchange = crate::Exchange::OkexSpot;

    gather_metadata(
        Venue::Okex,
        "ticker_metadata (spot)",
        list,
        |item| -> Result<_, String> {
            let symbol = item["instId"].as_str().ok_or("Missing instId")?;

            if !instrument_is_live(&item)? {
                return Ok(None);
            }
            if !matches!(
                instrument_field(&item, "quoteCcy")?,
                "USDT" | "USDC" | "USD"
            ) {
                return Ok(None);
            }
            if !exchange.is_symbol_supported(symbol, true) {
                return Ok(None);
            }

            let min_ticksize = serde_util::value_as_f32(&item["tickSz"])
                .ok_or_else(|| format!("Tick size not found for {symbol}"))?;
            let min_qty = serde_util::value_as_f32(&item["lotSz"])
                .ok_or_else(|| format!("Lot size not found for {symbol}"))?;

            let ticker = Ticker::new(symbol, exchange);
            Ok(Some((
                ticker,
                Some(TickerInfo::new(ticker, min_ticksize, min_qty, None)),
            )))
        },
    )
}

async fn fetch_swap_metadata(
    hub: &mut HttpHub<OkexLimiter>,
    markets: &[MarketKind],
) -> Result<super::super::TickerMetadata, AdapterError> {
    let url = format!("{REST_API_BASE}/public/instruments?instType=SWAP");
    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;

    gather_metadata(
        Venue::Okex,
        "ticker_metadata (swap)",
        list,
        |item| -> Result<_, String> {
            let symbol = item["instId"].as_str().ok_or("Missing instId")?;

            if !instrument_is_live(&item)? {
                return Ok(None);
            }

            let market_kind = match instrument_field(&item, "ctType")? {
                "linear" => {
                    if instrument_field(&item, "settleCcy")? != "USDT" {
                        return Ok(None);
                    }
                    MarketKind::LinearPerps
                }
                "inverse" => MarketKind::InversePerps,
                kind => return Err(format!("Invalid contract type: {kind}")),
            };

            if !markets.contains(&market_kind) {
                return Ok(None);
            }

            let exchange = exchange_from_market_type(market_kind);
            if !exchange.is_symbol_supported(symbol, true) {
                return Ok(None);
            }

            let min_ticksize = serde_util::value_as_f32(&item["tickSz"])
                .ok_or_else(|| format!("Tick size not found for {symbol}"))?;
            let min_qty = serde_util::value_as_f32(&item["lotSz"])
                .ok_or_else(|| format!("Lot size not found for {symbol}"))?;
            let contract_size = serde_util::value_as_f32(&item["ctVal"]);

            let ticker = Ticker::new(symbol, exchange);
            Ok(Some((
                ticker,
                Some(TickerInfo::new(
                    ticker,
                    min_ticksize,
                    min_qty,
                    contract_size,
                )),
            )))
        },
    )
}

fn instrument_field<'a>(item: &'a Value, field: &str) -> Result<&'a str, String> {
    item[field]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("Missing or invalid {field}"))
}

fn instrument_is_live(item: &Value) -> Result<bool, String> {
    match instrument_field(item, "state")? {
        "live" => Ok(true),
        "suspend" | "expired" | "rebase" | "post_only" | "preopen" | "test" | "settling" => {
            Ok(false)
        }
        state => Err(format!("Invalid instrument state: {state}")),
    }
}

fn parse_ticker_stats(
    symbol: &str,
    item: &Value,
    scale_volume_by_price: bool,
) -> Result<TickerStats, String> {
    let last_price = serde_util::value_as_f64(&item["last"])
        .ok_or_else(|| format!("Missing last for {symbol}"))?;
    let previous_daily_open = serde_util::value_as_f64(&item["open24h"])
        .ok_or_else(|| format!("Missing open24h for {symbol}"))?;
    let vol24h = serde_util::value_as_f64(&item["volCcy24h"])
        .ok_or_else(|| format!("Missing volCcy24h for {symbol}"))?;

    let daily_price_chg = if previous_daily_open > 0.0 {
        ((last_price - previous_daily_open) / previous_daily_open * 100.0) as f32
    } else {
        0.0
    };
    let volume_in_usd = if scale_volume_by_price {
        vol24h * last_price
    } else {
        vol24h
    };

    Ok(TickerStats {
        mark_price: Price::from_f64(last_price),
        daily_price_chg,
        daily_volume: Qty::from_f64(volume_in_usd),
    })
}

pub(super) async fn fetch_ticker_stats(
    hub: &mut HttpHub<OkexLimiter>,
    markets: &[MarketKind],
) -> Result<super::super::TickerStatsMap, AdapterError> {
    let include_spot = markets.contains(&MarketKind::Spot);
    let include_perps =
        markets.contains(&MarketKind::LinearPerps) || markets.contains(&MarketKind::InversePerps);

    let mut results = Vec::new();
    if include_spot {
        results.push(("spot", fetch_spot_stats(hub).await));
    }
    if include_perps {
        results.push(("swap", fetch_swap_stats(hub, markets).await));
    }

    Ok(ok_scopes(Venue::Okex, "ticker_stats", results)?
        .into_iter()
        .flatten()
        .collect())
}

async fn fetch_spot_stats(
    hub: &mut HttpHub<OkexLimiter>,
) -> Result<super::super::TickerStatsMap, AdapterError> {
    let url = format!("{REST_API_BASE}/market/tickers?instType=SPOT");
    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;
    let exchange = crate::Exchange::OkexSpot;

    gather_items(
        Venue::Okex,
        "ticker_stats (spot)",
        list,
        |item| -> Result<_, String> {
            let symbol = item["instId"].as_str().ok_or("Missing instId")?;

            if !exchange.is_symbol_supported(symbol, false) {
                return Ok(None);
            }

            let stats = parse_ticker_stats(symbol, &item, false)?;
            Ok(Some((Ticker::new(symbol, exchange), stats)))
        },
    )
}

async fn fetch_swap_stats(
    hub: &mut HttpHub<OkexLimiter>,
    markets: &[MarketKind],
) -> Result<super::super::TickerStatsMap, AdapterError> {
    let url = format!("{REST_API_BASE}/market/tickers?instType=SWAP");
    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;

    gather_items(
        Venue::Okex,
        "ticker_stats (swap)",
        list,
        |item| -> Result<_, String> {
            let symbol = item["instId"].as_str().ok_or("Missing instId")?;

            let perps_market = if symbol.ends_with("-USDT-SWAP") {
                MarketKind::LinearPerps
            } else if symbol.ends_with("-USD-SWAP") {
                MarketKind::InversePerps
            } else {
                return Ok(None);
            };

            if !markets.contains(&perps_market) {
                return Ok(None);
            }

            let exchange = exchange_from_market_type(perps_market);
            if !exchange.is_symbol_supported(symbol, false) {
                return Ok(None);
            }

            let stats = parse_ticker_stats(symbol, &item, true)?;
            Ok(Some((Ticker::new(symbol, exchange), stats)))
        },
    )
}

pub(super) async fn fetch_klines(
    hub: &mut HttpHub<OkexLimiter>,
    ticker_info: TickerInfo,
    timeframe: Timeframe,
    from: UnixMs,
    to: UnixMs,
) -> Result<KlinePage, AdapterError> {
    let page_to = kline_page_end(from, to, timeframe, MAX_KLINE_BARS)?;
    let ticker = ticker_info.ticker;

    let (symbol_str, _) = ticker.to_full_symbol_and_type();

    let bar = timeframe_to_okx_bar(timeframe).ok_or_else(|| {
        AdapterError::InvalidRequest(format!("Unsupported timeframe: {timeframe}"))
    })?;

    let limit = (page_to.as_u64() - from.as_u64())
        .div_ceil(timeframe.to_milliseconds())
        .clamp(1, MAX_KLINE_BARS);

    let url = format!(
        "{REST_API_BASE}/market/history-candles?instId={}&bar={}&limit={}&before={}&after={}",
        symbol_str,
        bar,
        limit,
        from.as_u64().saturating_sub(1),
        page_to.as_u64()
    );

    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;
    Ok(KlinePage::new(
        parse_klines(&list, ticker_info),
        from,
        page_to,
    ))
}

fn parse_klines(list: &[Value], ticker_info: TickerInfo) -> Vec<Kline> {
    let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;
    let qty_norm = QtyNormalization::with_raw_qty_unit(
        size_in_quote_ccy,
        ticker_info,
        raw_qty_unit_from_market_type(ticker_info.market_type()),
    );

    let mut klines: Vec<Kline> = Vec::with_capacity(list.len());

    for row in list.iter().filter_map(Value::as_array) {
        let time = row.first().and_then(serde_util::value_as_u64);
        let open = row.get(1).and_then(serde_util::value_as_f64);
        let high = row.get(2).and_then(serde_util::value_as_f64);
        let low = row.get(3).and_then(serde_util::value_as_f64);
        let close = row.get(4).and_then(serde_util::value_as_f64);
        let volume = row.get(5).and_then(serde_util::value_as_f64);

        let (ts, open, high, low, close) = match (time, open, high, low, close) {
            (Some(ts), Some(o), Some(h), Some(l), Some(c)) => (ts, o, h, l, c),
            _ => continue,
        };
        let volume_in_display = if let Some(vq) = volume {
            qty_norm.normalize_qty(vq, close)
        } else {
            qty_norm.normalize_qty(0.0, close)
        };

        let kline = Kline::new(
            ts,
            open,
            high,
            low,
            close,
            crate::Volume::TotalOnly(volume_in_display),
            ticker_info.min_ticksize,
        );

        klines.push(kline);
    }

    klines
}

pub(super) async fn fetch_historical_oi(
    hub: &mut HttpHub<OkexLimiter>,
    ticker_info: TickerInfo,
    range: Option<(UnixMs, UnixMs)>,
    period: Timeframe,
) -> Result<OpenInterestHistory, AdapterError> {
    let (ticker_str, _market) = ticker_info.ticker.to_full_symbol_and_type();

    let bar = timeframe_to_okx_bar(period)
        .ok_or_else(|| AdapterError::InvalidRequest(format!("Unsupported timeframe: {period}")))?;

    let mut url = format!(
        "{REST_API_BASE}/rubik/stat/contracts/open-interest-history?instId={ticker_str}&period={bar}"
    );

    if let Some((start, end)) = range {
        url.push_str(&format!("&begin={}&end={}", start.as_u64(), end.as_u64()));
    }

    let list = hub
        .get_json::<DataEnvelope<Value>>(&url, 1)
        .await?
        .into_data()?;
    parse_open_interest(&list)
}

fn parse_open_interest(list: &[Value]) -> Result<OpenInterestHistory, AdapterError> {
    let samples: Vec<_> = list
        .iter()
        .filter_map(|row| {
            let row = row.as_array()?;
            let time = serde_util::value_as_u64(row.first()?)?.into();
            let value = serde_util::value_as_f64(row.get(2)?)?;
            value.is_finite().then_some(OpenInterest { time, value })
        })
        .collect();
    let skipped = list.len() - samples.len();
    if skipped > 0 {
        if samples.is_empty() {
            return Err(AdapterError::ParseError(
                "OKX open interest response contained no usable rows".into(),
            ));
        }
        log::warn!("OKX skipped {skipped} malformed open interest rows");
    }
    Ok(OpenInterestHistory {
        samples,
        complete: skipped == 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Exchange;

    #[test]
    fn http_success_with_okx_error_code_does_not_return_an_empty_scope() {
        let failure: DataEnvelope<Value> = serde_json::from_value(serde_json::json!({
            "code": "50011", "msg": "Rate limit reached", "data": [],
        }))
        .unwrap();
        assert!(
            failure
                .into_data()
                .unwrap_err()
                .to_string()
                .contains("50011")
        );

        let success: DataEnvelope<Value> = serde_json::from_value(serde_json::json!({
            "code": "0", "msg": "", "data": [],
        }))
        .unwrap();
        assert!(success.into_data().unwrap().is_empty());
    }

    #[test]
    fn missing_required_instrument_fields_are_errors() {
        let live = serde_json::json!({"state": "live", "quoteCcy": "USDT"});
        let halted = serde_json::json!({"state": "suspend"});
        let malformed = serde_json::json!({"quoteCcy": null, "state": 1, "ctType": ""});

        assert!(instrument_is_live(&live).unwrap());
        assert!(!instrument_is_live(&halted).unwrap());
        assert!(instrument_is_live(&malformed).is_err());
        assert!(instrument_is_live(&serde_json::json!({"state": "unknown"})).is_err());
        assert!(instrument_field(&malformed, "quoteCcy").is_err());
        assert!(instrument_field(&malformed, "ctType").is_err());
        assert!(instrument_field(&malformed, "settleCcy").is_err());
    }

    #[test]
    fn open_interest_preserves_valid_rows_without_claiming_full_coverage() {
        let valid = serde_json::json!(["1000", "0", "1.25"]);
        let malformed = serde_json::json!(["2000", "0", "NaN"]);
        let partial = parse_open_interest(&[valid.clone(), malformed, Value::Null]).unwrap();
        assert_eq!(partial.samples.len(), 1);
        assert_eq!(partial.samples[0].time, UnixMs::new(1000));
        assert_eq!(partial.samples[0].value, 1.25);
        assert!(!partial.complete);

        assert!(parse_open_interest(&[valid]).unwrap().complete);
        assert!(parse_open_interest(&[Value::Null]).is_err());
        assert!(parse_open_interest(&[]).unwrap().complete);
    }

    #[test]
    fn malformed_okx_candle_does_not_discard_valid_rows() {
        let ticker = TickerInfo::new(Ticker::new("BTC-USDT", Exchange::OkexSpot), 0.1, 0.01, None);
        let rows = [
            serde_json::json!(["1000", "100", "102", "99", "101", "1"]),
            serde_json::json!(["2000", "bad price"]),
            Value::Null,
            serde_json::json!(["3000", "101", "103", "100", "102", "2"]),
        ];

        let candles = parse_klines(&rows, ticker);
        assert_eq!(
            candles.iter().map(|bar| bar.time).collect::<Vec<_>>(),
            [UnixMs::new(1000), UnixMs::new(3000)]
        );
    }
}
