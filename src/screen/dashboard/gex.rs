use std::{collections::HashMap, sync::Arc};

use super::pane;
use crate::{
    chart::{gex::GexChart, kline::KlineChart},
    connector::gex::{GexConsumer, GexDataCoordinator},
    window,
};
use data::layout::WindowSpec;
use exchange::{TickerInfo, UnixMs, options::GexSource};
use iced::widget::pane_grid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GexReferenceMissingReason {
    NoCompatibleTicker,
    AmbiguousTickers,
}

fn resolve_gex_liquidity_reference(
    underlying: exchange::options::OptionsUnderlying,
    follow_link_group: bool,
    link_group: Option<data::layout::pane::LinkGroup>,
    current: Option<TickerInfo>,
    current_source: Option<pane::GexLiquidityReferenceSource>,
    candidates: &[(Option<data::layout::pane::LinkGroup>, TickerInfo)],
) -> Result<(TickerInfo, pane::GexLiquidityReferenceSource), GexReferenceMissingReason> {
    let compatible = |ticker: TickerInfo| {
        exchange::options::resolve_gex_source(ticker.ticker)
            .is_some_and(|source| source.source_underlying() == underlying)
    };
    let unique = |tickers: Vec<TickerInfo>| {
        let mut compatible_tickers = Vec::new();
        for ticker in tickers.into_iter().filter(|ticker| compatible(*ticker)) {
            if !compatible_tickers.contains(&ticker) {
                compatible_tickers.push(ticker);
            }
        }
        (compatible_tickers.len() == 1).then(|| compatible_tickers[0])
    };

    if follow_link_group
        && let Some(group) = link_group
        && let Some(ticker) = unique(
            candidates
                .iter()
                .filter_map(|(candidate_group, ticker)| {
                    (*candidate_group == Some(group)).then_some(*ticker)
                })
                .collect(),
        )
    {
        return Ok((ticker, pane::GexLiquidityReferenceSource::LinkGroup));
    }
    if let Some(ticker) = current.filter(|ticker| {
        matches!(
            current_source,
            None | Some(pane::GexLiquidityReferenceSource::Persisted)
                | Some(pane::GexLiquidityReferenceSource::Manual)
        ) && compatible(*ticker)
    }) {
        return Ok((
            ticker,
            current_source.unwrap_or(pane::GexLiquidityReferenceSource::Persisted),
        ));
    }
    let all_compatible = candidates
        .iter()
        .map(|(_, ticker)| *ticker)
        .filter(|ticker| compatible(*ticker))
        .collect::<Vec<_>>();
    if let Some(ticker) = unique(all_compatible.clone()) {
        return Ok((ticker, pane::GexLiquidityReferenceSource::SingleCompatible));
    }
    Err(if all_compatible.is_empty() {
        GexReferenceMissingReason::NoCompatibleTicker
    } else {
        GexReferenceMissingReason::AmbiguousTickers
    })
}

fn iter_all_panes<'a>(
    panes: &'a pane_grid::State<pane::State>,
    popout: &'a HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &'a pane::State)> {
    panes
        .iter()
        .map(move |(pane, state)| (main_window, *pane, state))
        .chain(popout.iter().flat_map(|(window_id, (panes, _))| {
            panes
                .iter()
                .map(move |(pane, state)| (*window_id, *pane, state))
        }))
}

fn iter_all_panes_mut<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &'a mut pane::State)> {
    panes
        .iter_mut()
        .map(move |(pane, state)| (main_window, *pane, state))
        .chain(popout.iter_mut().flat_map(|(window_id, (panes, _))| {
            let window_id = *window_id;
            panes
                .iter_mut()
                .map(move |(pane, state)| (window_id, *pane, state))
        }))
}

pub(super) fn reconcile_gex_liquidity_references(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> bool {
    let candidates = iter_all_panes(panes, popout, main_window)
        .filter_map(|(_, _, state)| state.stream_pair().map(|ticker| (state.link_group, ticker)))
        .collect::<Vec<_>>();
    let mut changed = false;

    for (_, _, state) in iter_all_panes_mut(panes, popout, main_window) {
        let Some((underlying, follow_link_group, current, current_source)) =
            state.gex_liquidity_resolution()
        else {
            continue;
        };
        let resolution = resolve_gex_liquidity_reference(
            underlying,
            follow_link_group,
            state.link_group,
            current,
            current_source,
            &candidates,
        );
        let (reference, source) = resolution
            .as_ref()
            .map_or((None, None), |(ticker, source)| {
                (Some(*ticker), Some(*source))
            });

        if state.set_gex_liquidity_reference(reference, source) {
            changed = true;
            if let (Some(ticker), Some(source)) = (reference, source) {
                let (symbol, _) = ticker.ticker.display_symbol_and_type();
                log::info!(
                    "GEX LiquidityReferenceResolved underlying={} ticker={} exchange={} source={}",
                    underlying,
                    symbol,
                    ticker.exchange(),
                    match source {
                        pane::GexLiquidityReferenceSource::Persisted => "persisted",
                        pane::GexLiquidityReferenceSource::LinkGroup => "link_group",
                        pane::GexLiquidityReferenceSource::SingleCompatible => "single_compatible",
                        pane::GexLiquidityReferenceSource::Manual => "manual",
                    }
                );
            }
        }
        if reference.is_none() {
            state.log_gex_liquidity_missing_once(match resolution {
                Err(GexReferenceMissingReason::NoCompatibleTicker) => "no_compatible_ticker",
                Err(GexReferenceMissingReason::AmbiguousTickers) => "ambiguous_tickers",
                Ok(_) => unreachable!(),
            });
        }
    }
    changed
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

fn sync_gex_chart(
    chart: Option<&mut GexChart>,
    underlying: exchange::options::OptionsUnderlying,
    unsupported: bool,
    coordinator: &mut GexDataCoordinator,
    now: UnixMs,
) {
    if unsupported {
        return;
    }
    let Some(chart) = chart else {
        return;
    };
    match exchange::options::GexSource::for_chart_underlying(underlying) {
        exchange::options::GexSource::Native {
            provider: exchange::options::OptionsProvider::Deribit,
            underlying,
        } => {
            let snapshot = coordinator.derived(underlying, chart.config(), now);
            let freshness = coordinator.freshness(underlying, now);
            let error = coordinator.last_error(underlying).map(Arc::from);
            chart.set_snapshot(snapshot, freshness, error);
            chart.set_quantwheel_quota(None);
            let flow = coordinator.derive_flow(underlying, chart.config(), now);
            chart.set_derive_flow(flow);
        }
        exchange::options::GexSource::Proxy {
            provider: exchange::options::OptionsProvider::QuantWheel,
            source_symbol,
            target_symbol: _,
            price_mapping: exchange::options::GexPriceMapping::SpotRatio,
        } if matches!(
            source_symbol,
            exchange::options::OptionsUnderlying::Gld | exchange::options::OptionsUnderlying::Ndx
        ) =>
        {
            let target = chart.liquidity_reference().map(|ticker| ticker.ticker);
            let snapshot = chart.proxy_target_spot().and_then(|target_spot| {
                coordinator.mapped_quantwheel(
                    source_symbol,
                    chart.config().expiry_filter,
                    target?,
                    target_spot,
                )
            });
            chart.set_snapshot(
                snapshot,
                coordinator.quantwheel_freshness(source_symbol, now),
                coordinator.quantwheel_error(source_symbol).map(Arc::from),
            );
            chart.set_quantwheel_quota(coordinator.quantwheel_quota());
            chart.set_derive_flow(None);
        }
        _ => {}
    }
}

fn sync_kline_gex_overlay(
    chart: &mut KlineChart,
    indicators: &[data::chart::indicator::KlineIndicator],
    market: Option<TickerInfo>,
    market_source: Option<GexSource>,
    coordinator: &mut GexDataCoordinator,
    now: UnixMs,
) {
    if !indicators.contains(&data::chart::indicator::KlineIndicator::GexLevels) {
        chart.set_gex_overlay_data(
            None,
            Vec::new(),
            data::chart::gex::GexFreshness::Loading,
            None,
            Vec::new(),
            data::chart::gex::GexFreshness::Loading,
            None,
            None,
            data::chart::gex::GexFreshness::Loading,
        );
        return;
    }
    let Some(source) = market_source else {
        chart.set_gex_overlay_data(
            None,
            Vec::new(),
            data::chart::gex::GexFreshness::Loading,
            None,
            Vec::new(),
            data::chart::gex::GexFreshness::Loading,
            None,
            None,
            data::chart::gex::GexFreshness::Loading,
        );
        return;
    };
    let levels = chart.visual_config().gex_levels();
    let config = data::chart::gex::Config {
        sign_model: data::chart::gex::GexSignModel::CallPutOiProxy,
        expiry_filter: levels.expiry_filter,
        gamma_source: levels.gamma_source,
        scenario_resolution: data::chart::gex::GexScenarioResolution::Samples512,
        min_open_interest: levels.minimum_open_interest,
        min_absolute_gex: levels.minimum_absolute_gex,
        ..data::chart::gex::Config::default()
    };
    let (
        snapshot,
        history,
        freshness,
        error,
        proxy_history,
        proxy_freshness,
        proxy_error,
        derive_flow,
        derive_freshness,
    ) = match source {
        exchange::options::GexSource::Native {
            provider: exchange::options::OptionsProvider::Deribit,
            underlying,
        } => {
            let history = coordinator.history(underlying, &config, levels.history_minutes, now);
            let snapshot = coordinator
                .derived(underlying, &config, now)
                .or_else(|| history.last().cloned());
            (
                snapshot,
                history,
                coordinator.freshness(underlying, now),
                coordinator.last_error(underlying).map(Arc::from),
                coordinator.proxy_history(underlying, now),
                coordinator.proxy_freshness(underlying, now),
                coordinator.proxy_error(underlying).map(Arc::from),
                coordinator.derive_flow(underlying, &config, now),
                coordinator.derive_freshness(underlying, now),
            )
        }
        exchange::options::GexSource::Proxy {
            provider: exchange::options::OptionsProvider::QuantWheel,
            source_symbol,
            target_symbol: _,
            price_mapping: exchange::options::GexPriceMapping::SpotRatio,
        } if matches!(
            source_symbol,
            exchange::options::OptionsUnderlying::Gld | exchange::options::OptionsUnderlying::Ndx
        ) =>
        {
            let Some(target_spot) = chart.current_market_price() else {
                chart.set_gex_overlay_data(
                    None,
                    Vec::new(),
                    data::chart::gex::GexFreshness::Loading,
                    None,
                    Vec::new(),
                    data::chart::gex::GexFreshness::Loading,
                    None,
                    None,
                    data::chart::gex::GexFreshness::Loading,
                );
                return;
            };
            let Some(target) = market.map(|ticker| ticker.ticker) else {
                return;
            };
            let snapshot = coordinator
                .mapped_quantwheel(source_symbol, levels.expiry_filter, target, target_spot)
                .or_else(|| {
                    coordinator
                        .mapped_quantwheel_history(
                            source_symbol,
                            levels.expiry_filter,
                            target,
                            levels.history_minutes,
                            now,
                        )
                        .last()
                        .cloned()
                });
            let history = coordinator.mapped_quantwheel_history(
                source_symbol,
                levels.expiry_filter,
                target,
                levels.history_minutes,
                now,
            );
            (
                snapshot,
                history,
                coordinator.quantwheel_freshness(source_symbol, now),
                coordinator.quantwheel_error(source_symbol).map(Arc::from),
                Vec::new(),
                data::chart::gex::GexFreshness::Loading,
                None,
                None,
                data::chart::gex::GexFreshness::Loading,
            )
        }
        _ => return,
    };
    chart.set_gex_overlay_data(
        snapshot,
        history,
        freshness,
        error,
        proxy_history,
        proxy_freshness,
        proxy_error,
        derive_flow,
        derive_freshness,
    );
}

fn sync_pane_gex(state: &mut pane::State, coordinator: &mut GexDataCoordinator, now: UnixMs) {
    let market = state.stream_pair();
    let market_source =
        market.and_then(|ticker| exchange::options::resolve_gex_source(ticker.ticker));
    match &mut state.content {
        pane::Content::Gex {
            chart,
            underlying,
            unsupported,
            ..
        } => {
            let underlying = *underlying;
            let unsupported = *unsupported;
            sync_gex_chart(chart.as_mut(), underlying, unsupported, coordinator, now);
        }
        pane::Content::Kline {
            chart: Some(chart),
            indicators,
            ..
        } => sync_kline_gex_overlay(
            chart.as_mut(),
            indicators.as_slice(),
            market,
            market_source,
            coordinator,
            now,
        ),
        _ => {}
    }
}

pub(super) fn sync_gex(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    coordinator: &mut GexDataCoordinator,
    now: UnixMs,
) -> bool {
    for (_, state) in panes.iter_mut() {
        sync_pane_gex(state, coordinator, now);
    }
    for (popout_panes, _) in popout.values_mut() {
        for (_, state) in popout_panes.iter_mut() {
            sync_pane_gex(state, coordinator, now);
        }
    }
    // GEX synchronization refreshes chart snapshots and overlays only; it never
    // adds or removes pane streams. Stream topology changes are reported by
    // `reconcile_gex_liquidity_references`.
    false
}

#[cfg(test)]
mod gex_liquidity_reference_tests {
    use super::*;
    use crate::screen::dashboard::pane;
    use data::layout::pane::LinkGroup;
    use exchange::{
        Ticker,
        adapter::{Exchange, StreamKind},
        options::OptionsUnderlying,
    };

    fn ticker(symbol: &str, exchange: Exchange) -> TickerInfo {
        TickerInfo::new(Ticker::new(symbol, exchange), 0.01, 0.001, None)
    }

    #[test]
    fn compatible_persisted_reference_is_conserved() {
        let persisted = ticker("BTCUSDT", Exchange::BinanceLinear);
        let other = ticker("BTCUSDT", Exchange::BybitLinear);
        assert_eq!(
            resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                false,
                None,
                Some(persisted),
                Some(pane::GexLiquidityReferenceSource::Persisted),
                &[(None, other)],
            ),
            Ok((persisted, pane::GexLiquidityReferenceSource::Persisted))
        );
    }

    #[test]
    fn compatible_link_group_ticker_has_priority_and_incompatible_is_ignored() {
        let btc = ticker("BTCUSDT", Exchange::BybitLinear);
        let eth = ticker("ETHUSDT", Exchange::BinanceLinear);
        assert_eq!(
            resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                true,
                Some(LinkGroup::A),
                None,
                None,
                &[(Some(LinkGroup::A), eth), (Some(LinkGroup::A), btc)],
            ),
            Ok((btc, pane::GexLiquidityReferenceSource::LinkGroup))
        );
    }

    #[test]
    fn single_dashboard_candidate_is_inferred_but_multiple_are_ambiguous() {
        let first = ticker("BTCUSDT", Exchange::BinanceLinear);
        let second = ticker("BTCUSDT", Exchange::BybitLinear);
        assert_eq!(
            resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                false,
                None,
                None,
                None,
                &[(None, first)],
            ),
            Ok((first, pane::GexLiquidityReferenceSource::SingleCompatible))
        );
        assert_eq!(
            resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                false,
                None,
                None,
                None,
                &[(None, first), (None, second)],
            ),
            Err(GexReferenceMissingReason::AmbiguousTickers)
        );
    }

    #[test]
    fn incompatible_persisted_reference_is_not_reused() {
        let eth = ticker("ETHUSDT", Exchange::BinanceLinear);
        assert_eq!(
            resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                false,
                None,
                Some(eth),
                Some(pane::GexLiquidityReferenceSource::Persisted),
                &[],
            ),
            Err(GexReferenceMissingReason::NoCompatibleTicker)
        );
    }

    #[test]
    fn linked_ticker_change_updates_reference_and_replaces_stream() {
        let first = ticker("BTCUSDT", Exchange::BinanceLinear);
        let second = ticker("BTCUSDT", Exchange::BybitLinear);
        let mut state = pane::State::from_config(
            pane::Content::Gex {
                chart: Some(crate::chart::gex::GexChart::new(
                    OptionsUnderlying::Btc,
                    None,
                    None,
                )),
                underlying: OptionsUnderlying::Btc,
                liquidity_reference: None,
                liquidity_reference_source: None,
                unsupported: false,
            },
            Vec::new(),
            data::layout::pane::Settings::default(),
            Some(LinkGroup::A),
        );
        for expected in [first, second] {
            let (reference, source) = resolve_gex_liquidity_reference(
                OptionsUnderlying::Btc,
                true,
                Some(LinkGroup::A),
                state
                    .gex_liquidity_resolution()
                    .and_then(|(_, _, reference, _)| reference),
                state
                    .gex_liquidity_resolution()
                    .and_then(|(_, _, _, source)| source),
                &[(Some(LinkGroup::A), expected)],
            )
            .expect("compatible linked ticker");
            state.set_gex_liquidity_reference(Some(reference), Some(source));
            let depth = state
                .streams
                .ready_iter()
                .expect("ready")
                .filter_map(|stream| match stream {
                    StreamKind::Depth { ticker_info, .. } => Some(*ticker_info),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(depth, vec![expected]);
        }
    }
}
