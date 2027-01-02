# Market data

FlowDepth connects to public market endpoints. Venue and instrument capabilities vary.

| Source | Purpose |
| --- | --- |
| Binance, Bybit, Hyperliquid, OKX, MEXC | Live order book, market trades and applicable candlestick streams. REST supplies ticker metadata, statistics, historical klines and supported open-interest data. |
| Deribit | Options data for GEX. |
| Derive | Observed maker flow, displayed independently alongside compatible options data. |

Market availability and timeframe restrictions come from [the exchange adapter](../../exchange/src/adapter.rs). [Options analytics](../features/options-analytics.md) describes the scope of its series.

## Historical trades

Use **Settings > Market Data & Connections** to choose `Off`, `Exchange` or `Server`.

- **Off** uses live trades for newly observed activity.
- **Exchange** uses Binance public REST and [daily archives](https://data.binance.vision/) when supported. MEXC perpetuals can seed from recent deals. Older MEXC data and trade history for other adapters require a suitable server.
- **Server** queries a compatible HTTP service, such as [flowsurface-server](https://github.com/flowsurface-rs/server). History depends on what that server collected.

[`ServerClient`](../../src/connector/client.rs) requests `GET /trades.arrow` with `venue`, `market`, `symbol`, inclusive `from` and `to`, and `limit`. The Arrow IPC stream uses `ts` (int64), `price` and `qty` (float64), and `is_sell` (boolean). Keep any configured bearer token private.

Live chart coverage starts with data received for the active market. Reconnect backfill can fill supported historical ranges. Missing exchange data or incomplete server coverage can leave visible gaps.
