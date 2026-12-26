use std::collections::{HashMap, HashSet};

use crate::{connector::ResolvedStream, window};
use exchange::{
    PushFrequency, Ticker, TickerInfo, Timeframe,
    adapter::{StreamKind, StreamTicksize},
};
use iced::widget::pane_grid;

/// Identifies a pane in either the main grid (`window == None`) or a popout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PaneKey {
    window: Option<window::Id>,
    pane: pane_grid::Pane,
}

impl PaneKey {
    pub(super) fn main(pane: pane_grid::Pane) -> Self {
        Self { window: None, pane }
    }

    pub(super) fn popout(window: window::Id, pane: pane_grid::Pane) -> Self {
        Self {
            window: Some(window),
            pane,
        }
    }

    pub(super) fn from_window(
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> Self {
        if window == main_window {
            Self::main(pane)
        } else {
            Self::popout(window, pane)
        }
    }

    pub(super) fn window(self) -> Option<window::Id> {
        self.window
    }

    pub(super) fn pane(self) -> pane_grid::Pane {
        self.pane
    }
}

/// Canonical routing identity for live market events.
///
/// Trades route by `Ticker` so panes holding older `TickerInfo` metadata keep
/// receiving events after a metadata refresh. Depth and kline routes keep the
/// exact `TickerInfo` plus stream parameters, matching
/// `ResolvedStream::matches_stream` semantics without cross-routing different
/// depth aggregations or kline timeframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum StreamRouteKey {
    Trades(Ticker),
    Depth {
        ticker_info: TickerInfo,
        depth_aggr: StreamTicksize,
        push_freq: PushFrequency,
    },
    Kline {
        ticker_info: TickerInfo,
        timeframe: Timeframe,
    },
}

impl StreamRouteKey {
    pub(super) fn from_stream(stream: &StreamKind) -> Self {
        match *stream {
            StreamKind::Trades { ticker_info } => Self::Trades(ticker_info.ticker),
            StreamKind::Depth {
                ticker_info,
                depth_aggr,
                push_freq,
            } => Self::Depth {
                ticker_info,
                depth_aggr,
                push_freq,
            },
            StreamKind::Kline {
                ticker_info,
                timeframe,
            } => Self::Kline {
                ticker_info,
                timeframe,
            },
        }
    }
}

pub(super) fn ready_streams(resolved: &ResolvedStream) -> Vec<StreamKind> {
    resolved
        .ready_iter()
        .into_iter()
        .flatten()
        .copied()
        .collect()
}

/// Reverse index from market stream to the panes that subscribe to it.
///
/// Maintains both directions so pane updates are incremental and market event
/// routing only visits matching subscribers. Subscriber buckets are keyed by
/// [`StreamRouteKey`] so a pane appears at most once per route even when it
/// holds mixed trade metadata variants. Exact `StreamKind`s are kept for
/// unique stream enumeration.
#[derive(Debug, Default)]
pub(super) struct StreamIndex {
    by_route: HashMap<StreamRouteKey, Vec<PaneKey>>,
    by_stream: HashMap<StreamKind, usize>,
    by_pane: HashMap<PaneKey, Vec<StreamKind>>,
}

impl StreamIndex {
    /// Replace all subscriptions for one pane. Returns true when the pane's
    /// stream set changed.
    pub(super) fn set_pane_streams(
        &mut self,
        pane: PaneKey,
        streams: impl IntoIterator<Item = StreamKind>,
    ) -> bool {
        let mut new_streams = Vec::new();
        for stream in streams {
            if !new_streams.contains(&stream) {
                new_streams.push(stream);
            }
        }

        let old_streams = self.by_pane.get(&pane).cloned().unwrap_or_default();
        if old_streams == new_streams {
            return false;
        }

        for stream in &old_streams {
            if !new_streams.contains(stream) {
                self.remove_stream_count(*stream);
            }
        }
        for stream in &new_streams {
            if !old_streams.contains(stream) {
                *self.by_stream.entry(*stream).or_default() += 1;
            }
        }

        let old_routes = old_streams
            .iter()
            .map(StreamRouteKey::from_stream)
            .collect::<HashSet<_>>();
        let new_routes = new_streams
            .iter()
            .map(StreamRouteKey::from_stream)
            .collect::<HashSet<_>>();

        for route in old_routes.difference(&new_routes) {
            let mut remove_bucket = false;
            if let Some(subscribers) = self.by_route.get_mut(route) {
                subscribers.retain(|key| *key != pane);
                remove_bucket = subscribers.is_empty();
            }
            if remove_bucket {
                self.by_route.remove(route);
            }
        }
        for route in new_routes.difference(&old_routes) {
            self.by_route.entry(*route).or_default().push(pane);
        }

        if new_streams.is_empty() {
            self.by_pane.remove(&pane);
        } else {
            self.by_pane.insert(pane, new_streams);
        }
        true
    }

    fn remove_stream_count(&mut self, stream: StreamKind) {
        if let Some(count) = self.by_stream.get_mut(&stream) {
            *count -= 1;
            if *count == 0 {
                self.by_stream.remove(&stream);
            }
        }
    }

    /// Remove every subscription owned by a pane. Returns true when the pane
    /// had any subscriptions.
    pub(super) fn remove_pane(&mut self, pane: PaneKey) -> bool {
        let Some(old_streams) = self.by_pane.remove(&pane) else {
            return false;
        };
        for stream in &old_streams {
            self.remove_stream_count(*stream);
        }
        let routes = old_streams
            .iter()
            .map(StreamRouteKey::from_stream)
            .collect::<HashSet<_>>();
        for route in routes {
            let mut remove_bucket = false;
            if let Some(subscribers) = self.by_route.get_mut(&route) {
                subscribers.retain(|key| *key != pane);
                remove_bucket = subscribers.is_empty();
            }
            if remove_bucket {
                self.by_route.remove(&route);
            }
        }
        true
    }

    /// Reconcile the index with the complete current pane set. Existing panes
    /// with unchanged streams are not touched.
    pub(super) fn reconcile_panes(
        &mut self,
        panes: impl IntoIterator<Item = (PaneKey, Vec<StreamKind>)>,
    ) {
        let entries = panes.into_iter().collect::<Vec<_>>();
        let incoming = entries
            .iter()
            .map(|(pane, _)| *pane)
            .collect::<HashSet<_>>();
        let stale = self
            .by_pane
            .keys()
            .copied()
            .filter(|pane| !incoming.contains(pane))
            .collect::<Vec<_>>();
        for pane in stale {
            self.remove_pane(pane);
        }
        for (pane, streams) in entries {
            self.set_pane_streams(pane, streams);
        }
    }

    pub(super) fn subscribers(&self, stream: &StreamKind) -> &[PaneKey] {
        self.by_route
            .get(&StreamRouteKey::from_stream(stream))
            .map_or(&[], Vec::as_slice)
    }

    #[cfg(test)]
    pub(super) fn streams_for(&self, pane: PaneKey) -> &[StreamKind] {
        self.by_pane.get(&pane).map_or(&[], Vec::as_slice)
    }

    pub(super) fn iter_streams(&self) -> impl Iterator<Item = &StreamKind> {
        self.by_stream.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{
        Ticker, TickerInfo, Timeframe,
        adapter::{Exchange, StreamTicksize},
    };

    fn ticker_info(symbol: &str, min_ticksize: f32) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            min_ticksize,
            0.001,
            None,
        )
    }

    fn ticker(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            0.01,
            min_ticksize_value(),
            None,
        )
    }

    fn min_ticksize_value() -> f32 {
        0.001
    }

    fn test_panes() -> Vec<pane_grid::Pane> {
        let (mut state, first) = pane_grid::State::new(());
        let mut panes = vec![first];
        for _ in 1..3 {
            let (new_pane, _) = state
                .split(pane_grid::Axis::Vertical, panes[0], ())
                .expect("split pane");
            panes.push(new_pane);
        }
        panes
    }

    fn depth(symbol: &str) -> StreamKind {
        StreamKind::Depth {
            ticker_info: ticker(symbol),
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        }
    }

    fn trades(symbol: &str) -> StreamKind {
        StreamKind::Trades {
            ticker_info: ticker(symbol),
        }
    }

    fn trades_with(symbol: &str, min_ticksize: f32) -> StreamKind {
        StreamKind::Trades {
            ticker_info: ticker_info(symbol, min_ticksize),
        }
    }

    fn kline(symbol: &str) -> StreamKind {
        StreamKind::Kline {
            ticker_info: ticker(symbol),
            timeframe: Timeframe::M1,
        }
    }

    #[test]
    fn registers_multiple_panes_on_same_stream() {
        let panes = test_panes();
        let first = PaneKey::main(panes[0]);
        let second = PaneKey::main(panes[1]);
        let mut index = StreamIndex::default();

        assert!(index.set_pane_streams(first, [depth("BTCUSDT"), trades("BTCUSDT")]));
        assert!(index.set_pane_streams(second, [trades("BTCUSDT")]));

        assert_eq!(index.subscribers(&depth("BTCUSDT")), &[first]);
        assert_eq!(index.subscribers(&trades("BTCUSDT")), &[first, second]);
        assert_eq!(
            index.streams_for(first),
            &[depth("BTCUSDT"), trades("BTCUSDT")]
        );
        assert_eq!(index.streams_for(second), &[trades("BTCUSDT")]);
    }

    #[test]
    fn updates_pane_subscriptions_incrementally() {
        let panes = test_panes();
        let first = PaneKey::main(panes[0]);
        let second = PaneKey::main(panes[1]);
        let mut index = StreamIndex::default();
        index.set_pane_streams(first, [depth("BTCUSDT"), trades("BTCUSDT")]);
        index.set_pane_streams(second, [trades("BTCUSDT")]);

        assert!(index.set_pane_streams(first, [kline("BTCUSDT")]));

        assert!(index.subscribers(&depth("BTCUSDT")).is_empty());
        assert_eq!(index.subscribers(&trades("BTCUSDT")), &[second]);
        assert_eq!(index.subscribers(&kline("BTCUSDT")), &[first]);
        assert!(!index.set_pane_streams(first, [kline("BTCUSDT")]));
    }

    #[test]
    fn removes_pane_subscriptions() {
        let panes = test_panes();
        let first = PaneKey::main(panes[0]);
        let second = PaneKey::main(panes[1]);
        let mut index = StreamIndex::default();
        index.set_pane_streams(first, [trades("BTCUSDT")]);
        index.set_pane_streams(second, [trades("BTCUSDT")]);

        assert!(index.remove_pane(first));

        assert_eq!(index.subscribers(&trades("BTCUSDT")), &[second]);
        assert!(index.streams_for(first).is_empty());
        assert!(!index.remove_pane(first));
    }

    #[test]
    fn non_matching_stream_lookup_is_empty() {
        let panes = test_panes();
        let first = PaneKey::main(panes[0]);
        let mut index = StreamIndex::default();
        index.set_pane_streams(first, [trades("BTCUSDT")]);

        assert!(index.subscribers(&depth("BTCUSDT")).is_empty());
        assert!(index.subscribers(&kline("ETHUSDT")).is_empty());
    }

    #[test]
    fn reconcile_drops_removed_panes_and_deduplicates_streams() {
        let panes = test_panes();
        let first = PaneKey::main(panes[0]);
        let second = PaneKey::popout(window::Id::unique(), panes[1]);
        let mut index = StreamIndex::default();
        index.set_pane_streams(first, [trades("BTCUSDT")]);
        index.set_pane_streams(second, [depth("BTCUSDT")]);

        index.reconcile_panes([(first, vec![trades("BTCUSDT"), trades("BTCUSDT")])]);

        assert_eq!(index.subscribers(&trades("BTCUSDT")), &[first]);
        assert!(index.subscribers(&depth("BTCUSDT")).is_empty());
        assert!(index.streams_for(second).is_empty());
    }

    #[test]
    fn trade_routing_matches_across_ticker_info_metadata() {
        let panes = test_panes();
        let pane = PaneKey::main(panes[0]);
        let ticker = Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let base = TickerInfo::new(ticker, 0.01, 0.001, None);
        let changed_ticksize = TickerInfo::new(ticker, 0.1, 0.001, None);
        let changed_min_qty = TickerInfo::new(ticker, 0.01, 0.01, None);
        let changed_contract_size = TickerInfo::new(ticker, 0.01, 0.001, Some(10.0));
        assert_ne!(base.min_ticksize, changed_ticksize.min_ticksize);
        assert_ne!(base.min_qty, changed_min_qty.min_qty);
        assert_ne!(base.contract_size, changed_contract_size.contract_size);

        let mut index = StreamIndex::default();
        index.set_pane_streams(pane, [StreamKind::Trades { ticker_info: base }]);

        for variant in [changed_ticksize, changed_min_qty, changed_contract_size] {
            assert_eq!(
                index.subscribers(&StreamKind::Trades {
                    ticker_info: variant
                }),
                &[pane],
                "trade routing must ignore metadata differences in {variant:?}"
            );
        }
        assert!(index.subscribers(&trades("ETHUSDT")).is_empty());
        assert_eq!(
            index.iter_streams().copied().collect::<Vec<_>>(),
            vec![StreamKind::Trades { ticker_info: base }],
            "exact stream metadata is preserved for unique stream enumeration"
        );
    }

    #[test]
    fn depth_and_kline_routes_preserve_stream_parameters() {
        let panes = test_panes();
        let pane = PaneKey::main(panes[0]);
        let mut index = StreamIndex::default();
        let client_depth = StreamKind::Depth {
            ticker_info: ticker("BTCUSDT"),
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let custom_depth = StreamKind::Depth {
            ticker_info: ticker("BTCUSDT"),
            depth_aggr: StreamTicksize::ServerSide(exchange::TickMultiplier(100)),
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let faster_depth = StreamKind::Depth {
            ticker_info: ticker("BTCUSDT"),
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::Custom(Timeframe::M1),
        };
        let m1 = StreamKind::Kline {
            ticker_info: ticker("BTCUSDT"),
            timeframe: Timeframe::M1,
        };
        let m5 = StreamKind::Kline {
            ticker_info: ticker("BTCUSDT"),
            timeframe: Timeframe::M5,
        };
        index.set_pane_streams(pane, [client_depth, m1]);

        assert_eq!(index.subscribers(&client_depth), &[pane]);
        assert!(index.subscribers(&custom_depth).is_empty());
        assert!(index.subscribers(&faster_depth).is_empty());
        assert_eq!(index.subscribers(&m1), &[pane]);
        assert!(index.subscribers(&m5).is_empty());
    }

    #[test]
    fn pane_with_mixed_trade_metadata_is_listed_once() {
        let panes = test_panes();
        let pane = PaneKey::main(panes[0]);
        let mut index = StreamIndex::default();

        assert!(index.set_pane_streams(
            pane,
            [trades_with("BTCUSDT", 0.01), trades_with("BTCUSDT", 0.1),]
        ));

        assert_eq!(index.subscribers(&trades_with("BTCUSDT", 0.1)), &[pane]);
        assert_eq!(index.subscribers(&trades_with("BTCUSDT", 0.01)), &[pane]);
        assert_eq!(index.streams_for(pane).len(), 2);

        assert!(index.remove_pane(pane));
        assert!(index.subscribers(&trades("BTCUSDT")).is_empty());
        assert_eq!(index.iter_streams().count(), 0);
    }
}
