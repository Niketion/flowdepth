use std::collections::HashMap;

use super::pane;
use crate::{connector::gex::GexConsumer, window};
use data::layout::WindowSpec;
use exchange::{
    PushFrequency,
    adapter::{
        AdapterHandles, MAX_KLINE_STREAMS_PER_STREAM, MAX_TRADE_TICKERS_PER_STREAM, StreamConfig,
        StreamKind, StreamTicksize, UniqueStreams,
    },
};
use iced::{Subscription, widget::pane_grid};

pub(super) fn all_unique_streams(streams: &UniqueStreams) -> Vec<StreamKind> {
    let mut all = Vec::new();
    all.extend(streams.depth_streams(None).into_iter().map(
        |(ticker_info, depth_aggr, push_freq)| StreamKind::Depth {
            ticker_info,
            depth_aggr,
            push_freq,
        },
    ));
    all.extend(
        streams
            .trade_streams(None)
            .into_iter()
            .map(|ticker_info| StreamKind::Trades { ticker_info }),
    );
    all.extend(
        streams
            .kline_streams(None)
            .into_iter()
            .map(|(ticker_info, timeframe)| StreamKind::Kline {
                ticker_info,
                timeframe,
            }),
    );
    all
}

pub(super) fn collect_gex_consumers(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
) -> Vec<GexConsumer> {
    panes
        .iter()
        .map(|(_, state)| state)
        .chain(
            popout
                .values()
                .flat_map(|(panes, _)| panes.iter().map(|(_, state)| state)),
        )
        .filter_map(|state| match &state.content {
            pane::Content::Gex {
                underlying,
                chart: Some(chart),
                unsupported: false,
                ..
            } => Some(GexConsumer {
                source: exchange::options::GexSource::for_chart_underlying(*underlying),
                expiry_filter: chart.config().expiry_filter,
            }),
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } if indicators.contains(&data::chart::indicator::KlineIndicator::GexLevels) => {
                let source = state
                    .stream_pair()
                    .and_then(|ticker| exchange::options::resolve_gex_source(ticker.ticker))?;
                Some(GexConsumer {
                    source,
                    expiry_filter: chart.visual_config().gex_levels().expiry_filter,
                })
            }
            _ => None,
        })
        .collect()
}

pub(super) fn market_subscriptions(
    streams: &UniqueStreams,
    pane_count: usize,
    handles: &AdapterHandles,
) -> Subscription<exchange::Event> {
    log::debug!("STREAM RebuildSubscriptions | panes={pane_count}");
    let unique_streams = streams
        .combined_used()
        .flat_map(|(exchange, specs)| {
            let mut subs = vec![];
            log::debug!(
                "STREAM SubscriptionGroup | exchange={exchange:?} depth={} trade={} kline={}",
                specs.depth.len(),
                specs.trade.len(),
                specs.kline.len()
            );

            if !specs.depth.is_empty() {
                let depth_subs = specs
                    .depth
                    .iter()
                    .map(|(ticker, aggr, push_freq)| {
                        let tick_mltp = match aggr {
                            StreamTicksize::Client => None,
                            StreamTicksize::ServerSide(tick_mltp) => Some(*tick_mltp),
                        };

                        let config =
                            StreamConfig::new(*ticker, ticker.exchange(), tick_mltp, *push_freq);

                        let data = (handles.clone(), config);
                        Subscription::run_with(data, |data| data.0.depth_stream(&data.1))
                    })
                    .collect::<Vec<_>>();

                if !depth_subs.is_empty() {
                    subs.push(Subscription::batch(depth_subs));
                }
            }

            if !specs.trade.is_empty() {
                let trade_subs = specs
                    .trade
                    .chunks(MAX_TRADE_TICKERS_PER_STREAM)
                    .enumerate()
                    .map(|(idx, tickers)| {
                        log::debug!(
                            "STREAM TradeChunk | exchange={exchange:?} idx={idx} size={}",
                            tickers.len()
                        );
                        let config = StreamConfig::new(
                            tickers.to_vec(),
                            exchange,
                            None,
                            PushFrequency::ServerDefault,
                        );

                        let data = (handles.clone(), config);
                        Subscription::run_with(data, |data| data.0.trade_stream(&data.1))
                    })
                    .collect::<Vec<_>>();

                if !trade_subs.is_empty() {
                    subs.push(Subscription::batch(trade_subs));
                }
            }

            if !specs.kline.is_empty() {
                let kline_subs = specs
                    .kline
                    .chunks(MAX_KLINE_STREAMS_PER_STREAM)
                    .enumerate()
                    .map(|(idx, streams)| {
                        log::debug!(
                            "STREAM KlineChunk | exchange={exchange:?} idx={idx} size={}",
                            streams.len()
                        );
                        let config = StreamConfig::new(
                            streams.to_vec(),
                            exchange,
                            None,
                            PushFrequency::ServerDefault,
                        );

                        let data = (handles.clone(), config);
                        Subscription::run_with(data, |data| data.0.kline_stream(&data.1))
                    })
                    .collect::<Vec<_>>();

                if !kline_subs.is_empty() {
                    subs.push(Subscription::batch(kline_subs));
                }
            }

            subs
        })
        .collect::<Vec<Subscription<exchange::Event>>>();

    if unique_streams.is_empty() && pane_count > 0 {
        // Log at debug level to avoid spamming every frame.
        // This is a normal transient state during startup / stream resolution.
        log::debug!("STREAM EmptySubscriptions | panes={pane_count} reason=no_unique_streams");
    }

    Subscription::batch(unique_streams)
}

#[derive(Debug)]
struct Cached<T: Default> {
    dirty: bool,
    value: T,
}

impl<T: Default> Default for Cached<T> {
    fn default() -> Self {
        Self {
            dirty: true,
            value: T::default(),
        }
    }
}

impl<T: Default> Cached<T> {
    fn invalidate(&mut self) {
        self.dirty = true;
    }

    fn get_or_compute(&mut self, compute: impl FnOnce() -> T) -> &T {
        if self.dirty {
            self.value = compute();
            self.dirty = false;
        }
        &self.value
    }
}

#[derive(Debug, Default)]
pub(super) struct StreamCache {
    market_streams: Cached<Vec<StreamKind>>,
    gex_consumers: Cached<Vec<GexConsumer>>,
}

impl StreamCache {
    pub(super) fn invalidate_all(&mut self) {
        self.market_streams.invalidate();
        self.gex_consumers.invalidate();
    }

    pub(super) fn invalidate_gex_consumers(&mut self) {
        self.gex_consumers.invalidate();
    }

    pub(super) fn market_streams(
        &mut self,
        compute: impl FnOnce() -> Vec<StreamKind>,
    ) -> &[StreamKind] {
        self.market_streams.get_or_compute(compute).as_slice()
    }

    pub(super) fn gex_consumers(
        &mut self,
        compute: impl FnOnce() -> Vec<GexConsumer>,
    ) -> &[GexConsumer] {
        self.gex_consumers.get_or_compute(compute).as_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{Ticker, TickerInfo, adapter::Exchange};

    fn trades_stream() -> StreamKind {
        StreamKind::Trades {
            ticker_info: TickerInfo::new(
                Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                0.01,
                0.001,
                None,
            ),
        }
    }

    #[test]
    fn market_streams_recompute_only_after_invalidation() {
        let mut cache = StreamCache::default();
        let mut calls = 0;

        {
            let streams = cache.market_streams(|| {
                calls += 1;
                vec![trades_stream()]
            });
            assert_eq!(streams.len(), 1);
        }
        assert_eq!(calls, 1);

        {
            let streams = cache.market_streams(|| {
                calls += 1;
                Vec::new()
            });
            assert_eq!(streams.len(), 1);
        }
        assert_eq!(calls, 1);

        cache.invalidate_all();
        let streams = cache.market_streams(|| {
            calls += 1;
            Vec::new()
        });
        assert!(streams.is_empty());
        assert_eq!(calls, 2);
    }

    #[test]
    fn dirty_flags_are_invalidated_independently() {
        let mut cache = StreamCache::default();
        let mut market_calls = 0;
        let mut gex_calls = 0;

        {
            let _ = cache.market_streams(|| {
                market_calls += 1;
                vec![trades_stream()]
            });
            let _ = cache.gex_consumers(|| {
                gex_calls += 1;
                Vec::new()
            });
        }
        assert_eq!((market_calls, gex_calls), (1, 1));

        cache.invalidate_gex_consumers();
        {
            let _ = cache.market_streams(|| {
                market_calls += 1;
                Vec::new()
            });
            let _ = cache.gex_consumers(|| {
                gex_calls += 1;
                Vec::new()
            });
        }
        assert_eq!((market_calls, gex_calls), (1, 2));

        cache.invalidate_all();
        {
            let _ = cache.market_streams(|| {
                market_calls += 1;
                Vec::new()
            });
            let _ = cache.gex_consumers(|| {
                gex_calls += 1;
                Vec::new()
            });
        }
        assert_eq!((market_calls, gex_calls), (2, 3));
    }
}
