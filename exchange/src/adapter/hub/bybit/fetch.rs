use crate::{
    Kline, OpenInterest, Price, Qty, Ticker, TickerInfo, TickerStats, Timeframe, UnixMs,
    adapter::hub::TickerMetadata,
    serde_util,
    unit::qty::{QtyNormalization, SizeUnit, volume_size_unit},
};

use super::{
    BybitLimiter, FETCH_DOMAIN, HttpHub, MarketKind, exchange_from_market_type,
    raw_qty_unit_from_market_type,
};
use crate::adapter::Venue;
use crate::adapter::http::{gather_items, gather_metadata};
use crate::adapter::hub::AdapterError;
use crate::adapter::{KlinePage, kline_page_end};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
struct ListEnvelope<T> {
    result: ListResult<T>,
}

#[derive(Deserialize, Debug)]
struct ListResult<T> {
    list: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstrumentPage {
    ret_code: u32,
    ret_msg: String,
    result: Option<InstrumentList>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstrumentList {
    list: Vec<Value>,
    #[serde(default)]
    next_page_cursor: Option<String>,
}

async fn fetch_instrument_rows<C>(
    context: &mut C,
    url: url::Url,
    paginated: bool,
    mut fetch_page: impl for<'a> FnMut(
        &'a mut C,
        url::Url,
    ) -> BoxFuture<'a, Result<InstrumentPage, AdapterError>>,
) -> Result<(Vec<Value>, bool), AdapterError> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let mut page_url = url.clone();
    loop {
        let page = fetch_page(context, page_url).await.and_then(|page| {
            if page.ret_code != 0 {
                return Err(AdapterError::ParseError(format!(
                    "Bybit instruments request failed: {} ({})",
                    page.ret_msg, page.ret_code
                )));
            }
            page.result.ok_or_else(|| {
                AdapterError::ParseError("Bybit instruments response missing result".into())
            })
        });
        let page = match page {
            Ok(page) => page,
            Err(error) if !seen.is_empty() => {
                log::warn!("Bybit instrument pagination interrupted: {error}");
                return Ok((rows, false));
            }
            Err(error) => return Err(error),
        };
        rows.extend(page.list);

        let Some(cursor) = page.next_page_cursor.filter(|cursor| !cursor.is_empty()) else {
            return Ok((rows, true));
        };
        if !paginated {
            return Ok((rows, true));
        }
        if !seen.insert(cursor.clone()) {
            log::warn!("Bybit instrument pagination returned a repeated cursor");
            return Ok((rows, false));
        }
        page_url = url.clone();
        page_url.query_pairs_mut().append_pair("cursor", &cursor);
    }
}

const MAX_KLINE_BARS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeOpenInterest {
    #[serde(
        rename = "openInterest",
        deserialize_with = "serde_util::de_string_to_number"
    )]
    pub value: f64,
    #[serde(deserialize_with = "serde_util::de_string_to_number")]
    pub timestamp: u64,
}

#[derive(Deserialize, Debug)]
struct ApiResponse {
    #[serde(rename = "retCode")]
    ret_code: u32,
    #[serde(rename = "retMsg")]
    ret_msg: String,
    result: ListResult<Vec<Value>>,
}

fn parse_kline_field<T: std::str::FromStr>(field: Option<&str>) -> Result<T, AdapterError> {
    field
        .ok_or_else(|| AdapterError::ParseError("Failed to parse kline".to_string()))
        .and_then(|s| {
            s.parse::<T>()
                .map_err(|_| AdapterError::ParseError("Failed to parse kline".to_string()))
        })
}

pub(super) async fn fetch_ticker_metadata(
    hub: &mut HttpHub<BybitLimiter>,
    market_type: MarketKind,
) -> Result<TickerMetadata, AdapterError> {
    let exchange = exchange_from_market_type(market_type);

    let market = match market_type {
        MarketKind::Spot => "spot",
        MarketKind::LinearPerps => "linear",
        MarketKind::InversePerps => "inverse",
    };

    let mut url = url::Url::parse(&format!("{FETCH_DOMAIN}/v5/market/instruments-info"))
        .map_err(|error| AdapterError::InvalidRequest(error.to_string()))?;
    url.query_pairs_mut().append_pair("category", market);
    let paginated = market_type != MarketKind::Spot;
    if paginated {
        url.query_pairs_mut().append_pair("limit", "1000");
    }
    let (rows, complete) = fetch_instrument_rows(hub, url, paginated, |hub, page_url| {
        Box::pin(async move { hub.get_json(page_url.as_str(), 1).await })
    })
    .await?;

    let mut metadata = gather_metadata(
        Venue::Bybit,
        "ticker_metadata",
        &rows,
        |item| -> Result<_, String> {
            let symbol = item["symbol"].as_str().ok_or("Symbol not found")?;

            if !exchange.is_symbol_supported(symbol, true) {
                return Ok(None);
            }
            if let Some(status) = item["status"].as_str()
                && status != "Trading"
            {
                return Ok(None);
            }
            if let Some(contract_type) = item["contractType"].as_str()
                && contract_type != "LinearPerpetual"
                && contract_type != "InversePerpetual"
            {
                return Ok(None);
            }
            if let Some(quote_asset) = item["quoteCoin"].as_str()
                && quote_asset != "USDT"
                && quote_asset != "USDC"
                && quote_asset != "USD"
            {
                return Ok(None);
            }

            let lot_size_filter = item["lotSizeFilter"]
                .as_object()
                .ok_or_else(|| format!("Lot size filter not found for {symbol}"))?;
            let min_qty = serde_util::value_as_f32(&lot_size_filter["minOrderQty"])
                .ok_or_else(|| format!("Min order qty not found for {symbol}"))?;

            let price_filter = item["priceFilter"]
                .as_object()
                .ok_or_else(|| format!("Price filter not found for {symbol}"))?;
            let min_ticksize = serde_util::value_as_f32(&price_filter["tickSize"])
                .ok_or_else(|| format!("Tick size not found for {symbol}"))?;

            let ticker = Ticker::new(symbol, exchange);
            Ok(Some((
                ticker,
                Some(TickerInfo::new(ticker, min_ticksize, min_qty, None)),
            )))
        },
    )?;
    metadata.complete &= complete;
    Ok(metadata)
}

pub(super) async fn fetch_ticker_stats(
    hub: &mut HttpHub<BybitLimiter>,
    market_type: MarketKind,
) -> Result<super::super::TickerStatsMap, AdapterError> {
    let exchange = exchange_from_market_type(market_type);

    let market = match market_type {
        MarketKind::Spot => "spot",
        MarketKind::LinearPerps => "linear",
        MarketKind::InversePerps => "inverse",
    };

    let url = format!("{FETCH_DOMAIN}/v5/market/tickers?category={market}");
    let parsed_response: ListEnvelope<Value> = hub.get_json(&url, 1).await?;

    gather_items(
        Venue::Bybit,
        "ticker_stats",
        &parsed_response.result.list,
        |item| -> Result<_, String> {
            let symbol = item["symbol"].as_str().ok_or("Symbol not found")?;

            if !exchange.is_symbol_supported(symbol, false) {
                return Ok(None);
            }

            let mark_price = serde_util::value_as_f64(&item["lastPrice"])
                .ok_or_else(|| format!("Mark price not found for {symbol}"))?;
            let daily_price_chg = serde_util::value_as_f32(&item["price24hPcnt"])
                .ok_or_else(|| format!("Daily price change not found for {symbol}"))?;
            let daily_volume = serde_util::value_as_f64(&item["volume24h"])
                .ok_or_else(|| format!("Daily volume not found for {symbol}"))?;

            let volume_in_usd = if market_type == MarketKind::InversePerps {
                daily_volume
            } else {
                daily_volume * mark_price
            };

            Ok(Some((
                Ticker::new(symbol, exchange),
                TickerStats {
                    mark_price: Price::from_f64(mark_price),
                    daily_price_chg: daily_price_chg * 100.0,
                    daily_volume: Qty::from_f64(volume_in_usd),
                },
            )))
        },
    )
}

pub(super) async fn fetch_klines(
    hub: &mut HttpHub<BybitLimiter>,
    ticker_info: TickerInfo,
    timeframe: Timeframe,
    from: UnixMs,
    to: UnixMs,
) -> Result<KlinePage, AdapterError> {
    let page_to = kline_page_end(from, to, timeframe, MAX_KLINE_BARS)?;
    let ticker = ticker_info.ticker;

    let (symbol_str, market_type) = &ticker.to_full_symbol_and_type();
    let timeframe_str = {
        if Timeframe::D1 == timeframe {
            "D".to_string()
        } else {
            timeframe.to_minutes().to_string()
        }
    };

    let market = match market_type {
        MarketKind::Spot => "spot",
        MarketKind::LinearPerps => "linear",
        MarketKind::InversePerps => "inverse",
    };

    let mut url = format!(
        "{FETCH_DOMAIN}/v5/market/kline?category={}&symbol={}&interval={}",
        market,
        symbol_str.to_uppercase(),
        timeframe_str
    );

    let start = from.as_u64();
    let end = page_to.saturating_sub(1).as_u64();
    let interval_ms = timeframe.to_milliseconds();
    let num_intervals = ((end - start) / interval_ms + 1).min(MAX_KLINE_BARS);

    url.push_str(&format!("&start={start}&end={end}&limit={num_intervals}"));

    let response: ApiResponse = hub.get_json(&url, 1).await?;

    if response.ret_code != 0 {
        return Err(AdapterError::ParseError(format!(
            "Bybit kline request failed: {} ({})",
            response.ret_msg, response.ret_code
        )));
    }

    let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;
    let qty_norm = QtyNormalization::with_raw_qty_unit(
        size_in_quote_ccy,
        ticker_info,
        raw_qty_unit_from_market_type(*market_type),
    );

    let klines: Vec<Kline> = response
        .result
        .list
        .iter()
        .map(|kline| {
            if kline.len() < 6 {
                return Err(AdapterError::ParseError(
                    "Bybit kline row has fewer than six fields".to_string(),
                ));
            }

            let time = parse_kline_field::<u64>(kline[0].as_str())?;

            let open = parse_kline_field::<f64>(kline[1].as_str())?;
            let high = parse_kline_field::<f64>(kline[2].as_str())?;
            let low = parse_kline_field::<f64>(kline[3].as_str())?;
            let close = parse_kline_field::<f64>(kline[4].as_str())?;

            let volume = parse_kline_field::<f64>(kline[5].as_str())?;
            let volume = qty_norm.normalize_qty(volume, close);

            let kline = Kline::new(
                time,
                open,
                high,
                low,
                close,
                crate::Volume::TotalOnly(volume),
                ticker_info.min_ticksize,
            );

            Ok(kline)
        })
        .collect::<Result<Vec<Kline>, AdapterError>>()?;

    Ok(KlinePage::new(klines, from, page_to))
}

pub(super) async fn fetch_historical_oi(
    hub: &mut HttpHub<BybitLimiter>,
    ticker_info: TickerInfo,
    range: Option<(UnixMs, UnixMs)>,
    period: Timeframe,
) -> Result<Vec<OpenInterest>, AdapterError> {
    let ticker_str = ticker_info
        .ticker
        .to_full_symbol_and_type()
        .0
        .to_uppercase();
    let period_str = match period {
        Timeframe::M5 => "5min",
        Timeframe::M15 => "15min",
        Timeframe::M30 => "30min",
        Timeframe::H1 => "1h",
        Timeframe::H4 => "4h",
        Timeframe::D1 => "1d",
        _ => {
            return Err(AdapterError::InvalidRequest(format!(
                "Unsupported timeframe for open interest: {period}"
            )));
        }
    };

    let mut url = format!(
        "{FETCH_DOMAIN}/v5/market/open-interest?category=linear&symbol={ticker_str}&intervalTime={period_str}",
    );

    if let Some((start, end)) = range {
        let start = start.as_u64();
        let end = end.as_u64();
        let interval_ms = period.to_milliseconds();
        let num_intervals = oi_request_limit(start, end, interval_ms, 200);

        url.push_str(&format!(
            "&startTime={start}&endTime={end}&limit={num_intervals}"
        ));
    } else {
        url.push_str("&limit=200");
    }

    let response: ListEnvelope<DeOpenInterest> = hub.get_json(&url, 1).await?;

    let open_interest: Vec<OpenInterest> = response
        .result
        .list
        .into_iter()
        .map(|x| OpenInterest {
            time: x.timestamp.into(),
            value: x.value,
        })
        .collect();

    if open_interest.is_empty() {
        log::warn!(
            "No open interest data found for {}, from url: {}",
            ticker_str,
            url
        );
    }

    Ok(open_interest)
}

fn oi_request_limit(start: u64, end: u64, interval_ms: u64, maximum: u64) -> u64 {
    end.saturating_sub(start)
        .div_ceil(interval_ms)
        .clamp(1, maximum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use serde_json::json;
    use std::collections::VecDeque;

    fn fetch_test_pages(
        paginated: bool,
        scenarios: impl IntoIterator<Item = (Option<&'static str>, Value)>,
    ) -> (Vec<Value>, bool) {
        let url = url::Url::parse("https://example.invalid/instruments-info").unwrap();
        let mut pages: VecDeque<_> = scenarios.into_iter().collect();
        let result = block_on(fetch_instrument_rows(
            &mut pages,
            url,
            paginated,
            |pages, url| {
                let (cursor, response) = pages.pop_front().unwrap();
                let actual = url.query_pairs().find(|(key, _)| key == "cursor");
                assert_eq!(actual.as_ref().map(|(_, value)| value.as_ref()), cursor);
                Box::pin(async move { Ok(serde_json::from_value(response).unwrap()) })
            },
        ))
        .unwrap();
        assert!(pages.is_empty());
        result
    }

    #[test]
    fn instrument_metadata_walks_pages_and_does_not_paginate_spot() {
        let cursor = "first%3D0GUSDT%26last%3D1000000BABYDOGEUSDT";
        let first =
            json!({"retCode":0,"retMsg":"OK","result":{"list":[1],"nextPageCursor":cursor}});
        let last = json!({"retCode":0,"retMsg":"OK","result":{"list":[2],"nextPageCursor":""}});
        assert_eq!(
            fetch_test_pages(true, [(None, first.clone()), (Some(cursor), last)]),
            (vec![json!(1), json!(2)], true),
        );
        assert_eq!(
            fetch_test_pages(false, [(None, first)]),
            (vec![json!(1)], true)
        );
    }

    #[test]
    fn instrument_metadata_marks_repeated_cursor_or_failed_second_page_incomplete() {
        let first =
            json!({"retCode":0,"retMsg":"OK","result":{"list":[1],"nextPageCursor":"repeat"}});
        let repeat =
            json!({"retCode":0,"retMsg":"OK","result":{"list":[2],"nextPageCursor":"repeat"}});
        let error = json!({"retCode":10000,"retMsg":"Server timeout","result":null});
        assert_eq!(
            fetch_test_pages(true, [(None, first.clone()), (Some("repeat"), repeat)]),
            (vec![json!(1), json!(2)], false),
        );
        assert_eq!(
            fetch_test_pages(true, [(None, first), (Some("repeat"), error)]),
            (vec![json!(1)], false),
        );
    }

    #[test]
    fn open_interest_short_range_never_uses_zero_limit() {
        assert_eq!(oi_request_limit(1_000, 1_001, 300_000, 200), 1);
        assert_eq!(oi_request_limit(1_000, 301_000, 300_000, 200), 1);
    }
}
