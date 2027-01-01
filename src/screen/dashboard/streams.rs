use crate::connector::gex::GexConsumer;
use exchange::{
    PushFrequency, TickerInfo, Timeframe,
    adapter::{
        AdapterHandles, Exchange, MAX_KLINE_STREAMS_PER_STREAM, MAX_TRADE_TICKERS_PER_STREAM,
        StreamConfig, StreamKind, StreamTicksize, UniqueStreams,
    },
};
use iced::Subscription;

pub(super) fn all_unique_streams(
    streams: &UniqueStreams,
    metadata: impl Fn(&exchange::Ticker) -> Option<TickerInfo>,
) -> Vec<StreamKind> {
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
            .trade_streams(None, metadata)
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

pub(super) fn market_subscriptions(
    cache: &mut StreamCache,
    streams: &UniqueStreams,
    pane_count: usize,
    handles: &AdapterHandles,
    metadata: impl Fn(&exchange::Ticker) -> Option<TickerInfo>,
) -> Subscription<exchange::Event> {
    let plan =
        cache.subscription_plan(|| CachedSubscriptionPlan::build(streams, pane_count, &metadata));
    plan.to_subscription(handles)
}

#[derive(Debug, Default)]
struct ExchangeSubscriptionPlan {
    depth_configs: Vec<StreamConfig<TickerInfo>>,
    trade_chunks: Vec<StreamConfig<Vec<TickerInfo>>>,
    kline_chunks: Vec<StreamConfig<Vec<(TickerInfo, Timeframe)>>>,
}

#[derive(Debug, Default)]
pub(super) struct CachedSubscriptionPlan {
    exchanges: Vec<ExchangeSubscriptionPlan>,
}

impl CachedSubscriptionPlan {
    fn build(
        streams: &UniqueStreams,
        pane_count: usize,
        metadata: &impl Fn(&exchange::Ticker) -> Option<TickerInfo>,
    ) -> Self {
        log::debug!("STREAM RebuildSubscriptions | panes={pane_count}");
        let mut plan = Self::default();
        let mut has_any = false;
        for (exchange, specs) in streams.combined_used() {
            has_any = true;
            // Each socket sends one subscription request. Bybit Spot caps it at ten topics.
            let (trade_limit, kline_limit) = match exchange {
                Exchange::BybitSpot => (10, 10),
                _ => (MAX_TRADE_TICKERS_PER_STREAM, MAX_KLINE_STREAMS_PER_STREAM),
            };
            let trade_tickers = specs.trade_tickers(metadata).collect::<Vec<_>>();
            log::debug!(
                "STREAM SubscriptionGroup | exchange={exchange:?} depth={} trade={} kline={}",
                specs.depth.len(),
                trade_tickers.len(),
                specs.kline.len()
            );

            let depth_configs = specs
                .depth
                .iter()
                .map(|(ticker, aggr, push_freq)| {
                    let tick_mltp = match aggr {
                        StreamTicksize::Client => None,
                        StreamTicksize::ServerSide(tick_mltp) => Some(*tick_mltp),
                    };
                    StreamConfig::new(*ticker, ticker.exchange(), tick_mltp, *push_freq)
                })
                .collect::<Vec<_>>();

            let trade_chunks = trade_tickers
                .chunks(trade_limit)
                .enumerate()
                .map(|(idx, tickers)| {
                    log::debug!(
                        "STREAM TradeChunk | exchange={exchange:?} idx={idx} size={}",
                        tickers.len()
                    );
                    StreamConfig::new(
                        tickers.to_vec(),
                        exchange,
                        None,
                        PushFrequency::ServerDefault,
                    )
                })
                .collect::<Vec<_>>();

            let kline_chunks = specs
                .kline
                .chunks(kline_limit)
                .enumerate()
                .map(|(idx, streams)| {
                    log::debug!(
                        "STREAM KlineChunk | exchange={exchange:?} idx={idx} size={}",
                        streams.len()
                    );
                    StreamConfig::new(
                        streams.to_vec(),
                        exchange,
                        None,
                        PushFrequency::ServerDefault,
                    )
                })
                .collect::<Vec<_>>();

            plan.exchanges.push(ExchangeSubscriptionPlan {
                depth_configs,
                trade_chunks,
                kline_chunks,
            });
        }
        if !has_any && pane_count > 0 {
            log::debug!("STREAM EmptySubscriptions | panes={pane_count} reason=no_unique_streams");
        }
        plan
    }

    fn to_subscription(&self, handles: &AdapterHandles) -> Subscription<exchange::Event> {
        let batches = self
            .exchanges
            .iter()
            .map(|specs| {
                let mut subs = Vec::new();
                if !specs.depth_configs.is_empty() {
                    let depth_subs = specs
                        .depth_configs
                        .iter()
                        .map(|config| {
                            let data = (handles.clone(), config.clone());
                            Subscription::run_with(data, |data| data.0.depth_stream(&data.1))
                        })
                        .collect::<Vec<_>>();
                    subs.push(Subscription::batch(depth_subs));
                }
                if !specs.trade_chunks.is_empty() {
                    let trade_subs = specs
                        .trade_chunks
                        .iter()
                        .map(|config| {
                            let data = (handles.clone(), config.clone());
                            Subscription::run_with(data, |data| data.0.trade_stream(&data.1))
                        })
                        .collect::<Vec<_>>();
                    subs.push(Subscription::batch(trade_subs));
                }
                if !specs.kline_chunks.is_empty() {
                    let kline_subs = specs
                        .kline_chunks
                        .iter()
                        .map(|config| {
                            let data = (handles.clone(), config.clone());
                            Subscription::run_with(data, |data| data.0.kline_stream(&data.1))
                        })
                        .collect::<Vec<_>>();
                    subs.push(Subscription::batch(kline_subs));
                }
                Subscription::batch(subs)
            })
            .collect::<Vec<Subscription<exchange::Event>>>();
        Subscription::batch(batches)
    }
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

    fn get_or_compute_cloned(&mut self, compute: impl FnOnce() -> T) -> T
    where
        T: Clone,
    {
        self.get_or_compute(compute).clone()
    }
}

#[derive(Debug, Default)]
pub(super) struct StreamCache {
    market_streams: Cached<Vec<StreamKind>>,
    gex_consumers: Cached<Vec<GexConsumer>>,
    market_policy: Cached<crate::connector::market::MarketPolicy>,
    subscription_plan: Cached<CachedSubscriptionPlan>,
}

impl StreamCache {
    pub(super) fn invalidate_all(&mut self) {
        self.market_streams.invalidate();
        self.gex_consumers.invalidate();
        self.market_policy.invalidate();
        self.subscription_plan.invalidate();
    }

    pub(super) fn invalidate_gex_consumers(&mut self) {
        self.gex_consumers.invalidate();
    }

    pub(super) fn invalidate_policy(&mut self) {
        self.market_policy.invalidate();
    }

    #[cfg(test)]
    pub(super) fn dirty_flags(&self) -> (bool, bool, bool) {
        (
            self.market_streams.dirty,
            self.gex_consumers.dirty,
            self.market_policy.dirty,
        )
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

    pub(super) fn market_policy(
        &mut self,
        compute: impl FnOnce() -> crate::connector::market::MarketPolicy,
    ) -> crate::connector::market::MarketPolicy {
        self.market_policy.get_or_compute_cloned(compute)
    }

    pub(super) fn subscription_plan(
        &mut self,
        compute: impl FnOnce() -> CachedSubscriptionPlan,
    ) -> &CachedSubscriptionPlan {
        self.subscription_plan.get_or_compute(compute)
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

    #[test]
    fn subscription_plan_recomputes_only_after_invalidate_all() {
        let mut cache = StreamCache::default();
        let streams = UniqueStreams::from([trades_stream()].iter());
        let metadata = |_: &exchange::Ticker| -> Option<TickerInfo> { None };
        let mut calls = 0;

        {
            let plan = cache.subscription_plan(|| {
                calls += 1;
                CachedSubscriptionPlan::build(&streams, 1, &metadata)
            });
            assert_eq!(plan.exchanges.len(), 1);
            assert_eq!(plan.exchanges[0].trade_chunks.len(), 1);
        }
        assert_eq!(calls, 1);

        {
            let plan = cache.subscription_plan(|| {
                calls += 1;
                CachedSubscriptionPlan::default()
            });
            assert_eq!(plan.exchanges.len(), 1);
            assert_eq!(plan.exchanges[0].trade_chunks.len(), 1);
        }
        assert_eq!(calls, 1);

        cache.invalidate_all();
        {
            let plan = cache.subscription_plan(|| {
                calls += 1;
                CachedSubscriptionPlan::default()
            });
            assert!(plan.exchanges.is_empty());
        }
        assert_eq!(calls, 2);
    }
}
