use data::{
    Dashboard, Pane,
    chart::{
        Autoscale, Basis, ViewConfig,
        gex::{GexLevelsConfig, GexVisualizationMode},
        heatmap::{HeatmapStudy, ProfileKind},
        indicator::{HeatmapIndicator, KlineIndicator},
        kline::{ClusterKind, ClusterScaling, Config as KlineConfig, KlineChartKind},
    },
    layout::pane::{Axis, ContentKind, LinkGroup, PaneSetup, Settings, VisualConfig},
    news,
    stream::{PersistDepth, PersistStreamKind},
};
use exchange::{Ticker, TickerInfo, Timeframe, adapter::Exchange, options::OptionsUnderlying};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspacePreset {
    ScalpingOrderFlow,
    MarketStructure,
    OptionsIntelligence,
    FullWorkspace,
}

impl WorkspacePreset {
    pub const ALL: [Self; 4] = [
        Self::ScalpingOrderFlow,
        Self::MarketStructure,
        Self::OptionsIntelligence,
        Self::FullWorkspace,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::ScalpingOrderFlow => "Scalping / Order Flow",
            Self::MarketStructure => "Market Structure",
            Self::OptionsIntelligence => "Options Intelligence",
            Self::FullWorkspace => "Full Workspace",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            Self::ScalpingOrderFlow => "Scalping Flow",
            Self::MarketStructure => "Market Structure",
            Self::OptionsIntelligence => "Options Intelligence",
            Self::FullWorkspace => "Full Workspace",
        }
    }

    pub fn summary(&self) -> &'static str {
        match self {
            Self::ScalpingOrderFlow => {
                "Candlestick, footprint, heatmap, DOM and tape on one linked market."
            }
            Self::MarketStructure => "Price structure, liquidity heatmap, comparison and news.",
            Self::OptionsIntelligence => "GEX overlay, standalone GEX chart, DOM and news.",
            Self::FullWorkspace => "All eight view types in one starter workspace.",
        }
    }

    pub fn build_dashboard(&self, ticker: Option<TickerInfo>) -> Dashboard {
        let ticker = ticker.unwrap_or_else(default_ticker);
        let pane = match self {
            Self::ScalpingOrderFlow => {
                let link_group = Some(LinkGroup::A);
                split(
                    Axis::Horizontal,
                    0.62,
                    split(
                        Axis::Vertical,
                        0.55,
                        candlestick(ticker, false, link_group),
                        footprint(ticker, link_group),
                    ),
                    split(
                        Axis::Vertical,
                        0.58,
                        shader_heatmap(ticker, link_group),
                        split(
                            Axis::Horizontal,
                            0.5,
                            ladder(ticker, link_group),
                            time_and_sales(ticker, link_group),
                        ),
                    ),
                )
            }
            Self::MarketStructure => {
                let link_group = Some(LinkGroup::A);
                split(
                    Axis::Horizontal,
                    0.68,
                    split(
                        Axis::Vertical,
                        0.6,
                        candlestick(ticker, false, link_group),
                        shader_heatmap(ticker, link_group),
                    ),
                    split(Axis::Vertical, 0.5, comparison(ticker, link_group), news()),
                )
            }
            Self::OptionsIntelligence => {
                let link_group = Some(LinkGroup::A);
                split(
                    Axis::Horizontal,
                    0.64,
                    split(
                        Axis::Vertical,
                        0.58,
                        candlestick(ticker, true, link_group),
                        ladder(ticker, link_group),
                    ),
                    split(Axis::Vertical, 0.55, gex(ticker, link_group), news()),
                )
            }
            Self::FullWorkspace => {
                let link_group = Some(LinkGroup::A);
                split(
                    Axis::Horizontal,
                    0.5,
                    split(
                        Axis::Vertical,
                        0.5,
                        split(
                            Axis::Horizontal,
                            0.5,
                            candlestick(ticker, false, link_group),
                            footprint(ticker, link_group),
                        ),
                        split(
                            Axis::Horizontal,
                            0.5,
                            shader_heatmap(ticker, link_group),
                            ladder(ticker, link_group),
                        ),
                    ),
                    split(
                        Axis::Vertical,
                        0.5,
                        split(
                            Axis::Horizontal,
                            0.5,
                            time_and_sales(ticker, link_group),
                            gex(ticker, link_group),
                        ),
                        split(
                            Axis::Horizontal,
                            0.5,
                            comparison(ticker, link_group),
                            news(),
                        ),
                    ),
                )
            }
        };

        Dashboard {
            pane,
            popout: Vec::new(),
        }
    }
}

fn default_ticker() -> TickerInfo {
    TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    )
}

fn split(axis: Axis, ratio: f32, a: Pane, b: Pane) -> Pane {
    Pane::Split {
        axis,
        ratio,
        a: Box::new(a),
        b: Box::new(b),
    }
}

fn pane_setup(kind: ContentKind, ticker: TickerInfo) -> PaneSetup {
    PaneSetup::new(kind, ticker, None, None, None)
}

fn settings_for(setup: &PaneSetup) -> Settings {
    Settings {
        selected_basis: setup.basis,
        tick_multiply: setup.tick_multiplier,
        visual_config: None,
    }
}

fn streams_for(setup: &PaneSetup, kind: ContentKind) -> Vec<PersistStreamKind> {
    let ticker = setup.ticker_info.ticker;
    let depth = || {
        PersistStreamKind::Depth(PersistDepth {
            ticker,
            depth_aggr: setup.depth_aggr,
            push_freq: setup.push_freq,
        })
    };
    let trades = || PersistStreamKind::Trades { ticker };
    let kline = |timeframe| PersistStreamKind::Kline { ticker, timeframe };
    let timeframe = |fallback: Timeframe| match setup.basis {
        Some(Basis::Time(value)) => value,
        _ => fallback,
    };

    match kind {
        ContentKind::CandlestickChart => match setup.basis {
            Some(Basis::Tick(_)) => vec![trades()],
            _ => vec![kline(timeframe(Timeframe::M15))],
        },
        ContentKind::FootprintChart => match setup.basis {
            Some(Basis::Tick(_)) => vec![trades()],
            _ => vec![trades(), kline(timeframe(Timeframe::M5))],
        },
        ContentKind::ShaderHeatmap | ContentKind::Ladder | ContentKind::HeatmapChart => {
            vec![depth(), trades()]
        }
        ContentKind::TimeAndSales => vec![trades()],
        ContentKind::ComparisonChart => vec![kline(timeframe(Timeframe::M15))],
        ContentKind::GexChart | ContentKind::NewsTracker | ContentKind::Starter => Vec::new(),
    }
}

fn kline_layout() -> ViewConfig {
    ViewConfig {
        splits: vec![0.8],
        autoscale: Some(Autoscale::FitToVisible),
    }
}

fn candlestick(ticker: TickerInfo, gex_overlay: bool, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::CandlestickChart;
    let setup = pane_setup(kind, ticker);
    let mut indicators = vec![KlineIndicator::Volume];
    let mut settings = settings_for(&setup);
    if gex_overlay {
        indicators.push(KlineIndicator::GexLevels);
        settings.visual_config = Some(VisualConfig::Kline(Box::new(
            KlineConfig::default().with_gex_levels(GexLevelsConfig {
                visualization_mode: GexVisualizationMode::ExposureHeatmap,
                ..GexLevelsConfig::default()
            }),
        )));
    }

    Pane::KlineChart {
        layout: kline_layout(),
        kind: KlineChartKind::Candles,
        drawings: Vec::new(),
        stream_type: streams_for(&setup, kind),
        settings,
        indicators,
        link_group,
    }
}

fn footprint(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::FootprintChart;
    let setup = pane_setup(kind, ticker);

    Pane::KlineChart {
        layout: kline_layout(),
        kind: KlineChartKind::Footprint {
            clusters: ClusterKind::default(),
            scaling: ClusterScaling::default(),
            studies: Vec::new(),
        },
        drawings: Vec::new(),
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        indicators: vec![KlineIndicator::Volume],
        link_group,
    }
}

fn shader_heatmap(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::ShaderHeatmap;
    let setup = pane_setup(kind, ticker);

    Pane::ShaderHeatmap {
        studies: vec![HeatmapStudy::VolumeProfile(ProfileKind::default())],
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        indicators: vec![HeatmapIndicator::Volume],
        link_group,
    }
}

fn ladder(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::Ladder;
    let setup = pane_setup(kind, ticker);

    Pane::Ladder {
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        link_group,
    }
}

fn time_and_sales(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::TimeAndSales;
    let setup = pane_setup(kind, ticker);

    Pane::TimeAndSales {
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        link_group,
    }
}

fn comparison(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::ComparisonChart;
    let setup = pane_setup(kind, ticker);

    Pane::ComparisonChart {
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        link_group,
    }
}

fn gex(ticker: TickerInfo, link_group: Option<LinkGroup>) -> Pane {
    let kind = ContentKind::GexChart;
    let setup = pane_setup(kind, ticker);
    let underlying = OptionsUnderlying::Btc;
    let liquidity_reference = exchange::options::resolve_gex_source(setup.ticker_info.ticker)
        .filter(|source| source.source_underlying() == underlying)
        .map(|_| setup.ticker_info);

    Pane::GexChart {
        underlying,
        liquidity_reference,
        settings: settings_for(&setup),
        link_group,
    }
}

fn news() -> Pane {
    Pane::NewsTracker {
        config: news::Config::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn leaves(dashboard: &Dashboard) -> Vec<&Pane> {
        fn collect<'a>(pane: &'a Pane, out: &mut Vec<&'a Pane>) {
            match pane {
                Pane::Split { a, b, .. } => {
                    collect(a, out);
                    collect(b, out);
                }
                pane => out.push(pane),
            }
        }

        let mut out = Vec::new();
        collect(&dashboard.pane, &mut out);
        for (pane, _) in &dashboard.popout {
            collect(pane, &mut out);
        }
        out
    }

    fn kind(pane: &Pane) -> ContentKind {
        match pane {
            Pane::KlineChart {
                kind: KlineChartKind::Footprint { .. },
                ..
            } => ContentKind::FootprintChart,
            Pane::KlineChart { .. } => ContentKind::CandlestickChart,
            Pane::HeatmapChart { .. } => ContentKind::HeatmapChart,
            Pane::ShaderHeatmap { .. } => ContentKind::ShaderHeatmap,
            Pane::Ladder { .. } => ContentKind::Ladder,
            Pane::TimeAndSales { .. } => ContentKind::TimeAndSales,
            Pane::GexChart { .. } => ContentKind::GexChart,
            Pane::ComparisonChart { .. } => ContentKind::ComparisonChart,
            Pane::NewsTracker { .. } => ContentKind::NewsTracker,
            Pane::Starter { .. } => ContentKind::Starter,
            Pane::Split { .. } => unreachable!("split panes are flattened before matching"),
        }
    }

    fn market(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    #[test]
    fn preset_catalog_metadata_is_stable() {
        assert_eq!(
            WorkspacePreset::ALL.map(|preset| preset.name()),
            [
                "Scalping / Order Flow",
                "Market Structure",
                "Options Intelligence",
                "Full Workspace",
            ]
        );
        for preset in WorkspacePreset::ALL {
            assert!(!preset.summary().is_empty());
            assert!(preset.short_name().chars().count() <= 20);
        }
    }

    #[test]
    fn presets_round_trip_and_instantiate() {
        let sol = market("SOLUSDT");
        for preset in WorkspacePreset::ALL {
            for ticker in [None, Some(sol)] {
                let dashboard = preset.build_dashboard(ticker);
                let encoded = serde_json::to_string(&dashboard).expect("preset serializes");
                let decoded: Dashboard =
                    serde_json::from_str(&encoded).expect("preset deserializes");
                assert_eq!(
                    serde_json::to_value(&dashboard).expect("original value"),
                    serde_json::to_value(&decoded).expect("decoded value")
                );

                let panes = leaves(&dashboard);
                assert!(!panes.is_empty());
                for pane in &panes {
                    let pane_encoded = serde_json::to_string(pane).expect("pane serializes");
                    let pane_decoded: Pane =
                        serde_json::from_str(&pane_encoded).expect("pane deserializes");
                    assert_eq!(
                        serde_json::to_value(pane).expect("original pane value"),
                        serde_json::to_value(&pane_decoded).expect("decoded pane value")
                    );
                }

                let instantiated = crate::layout::dashboard_from_data(decoded, Uuid::new_v4());
                assert_eq!(instantiated.panes.len(), panes.len());
                assert!(instantiated.popout.is_empty());
            }
        }
    }

    #[test]
    fn workspace_panes_have_streams_basis_multiplier_and_link_group() {
        let ticker = market("ETHUSDT");
        for preset in [
            WorkspacePreset::ScalpingOrderFlow,
            WorkspacePreset::MarketStructure,
            WorkspacePreset::OptionsIntelligence,
            WorkspacePreset::FullWorkspace,
        ] {
            let dashboard = preset.build_dashboard(Some(ticker));
            for pane in leaves(&dashboard) {
                match pane {
                    Pane::KlineChart {
                        kind: KlineChartKind::Footprint { .. },
                        stream_type,
                        settings,
                        link_group,
                        ..
                    } => {
                        assert_eq!(stream_type.len(), 2);
                        assert!(settings.selected_basis.is_some());
                        assert!(settings.tick_multiply.is_some());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::KlineChart {
                        stream_type,
                        settings,
                        link_group,
                        ..
                    } => {
                        assert!(!stream_type.is_empty());
                        assert!(settings.selected_basis.is_some());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::ShaderHeatmap {
                        stream_type,
                        settings,
                        link_group,
                        ..
                    } => {
                        assert_eq!(stream_type.len(), 2);
                        assert!(settings.selected_basis.is_some());
                        assert!(settings.tick_multiply.is_some());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::Ladder {
                        stream_type,
                        settings,
                        link_group,
                    } => {
                        assert_eq!(stream_type.len(), 2);
                        assert!(settings.selected_basis.is_some());
                        assert!(settings.tick_multiply.is_some());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::TimeAndSales {
                        stream_type,
                        link_group,
                        ..
                    } => {
                        assert!(!stream_type.is_empty());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::ComparisonChart {
                        stream_type,
                        settings,
                        link_group,
                    } => {
                        assert!(!stream_type.is_empty());
                        assert!(settings.selected_basis.is_some());
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::GexChart {
                        underlying,
                        link_group,
                        ..
                    } => {
                        assert_eq!(*underlying, OptionsUnderlying::Btc);
                        assert_eq!(*link_group, Some(LinkGroup::A));
                    }
                    Pane::NewsTracker { .. } => {}
                    Pane::HeatmapChart { .. } | Pane::Starter { .. } | Pane::Split { .. } => {
                        panic!("unexpected pane in preset: {:?}", kind(pane));
                    }
                }
            }
        }
    }

    #[test]
    fn full_workspace_contains_all_addable_views() {
        let dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
        let panes = leaves(&dashboard);
        let kinds: Vec<ContentKind> = panes.iter().map(|pane| kind(pane)).collect();
        assert_eq!(kinds.len(), ContentKind::ADDABLE.len());
        for addable in ContentKind::ADDABLE {
            assert!(kinds.contains(&addable), "missing {addable:?}");
        }
    }

    #[test]
    fn options_intelligence_has_gex_overlay_and_standalone_btc_chart() {
        let dashboard = WorkspacePreset::OptionsIntelligence.build_dashboard(None);
        let panes = leaves(&dashboard);
        let has_gex_levels = panes.iter().any(|pane| {
            matches!(
                pane,
                Pane::KlineChart {
                    kind: KlineChartKind::Candles,
                    indicators,
                    ..
                } if indicators.contains(&KlineIndicator::GexLevels)
            )
        });
        let has_standalone_gex = panes.iter().any(|pane| {
            matches!(
                pane,
                Pane::GexChart {
                    underlying: OptionsUnderlying::Btc,
                    ..
                }
            )
        });
        assert!(has_gex_levels);
        assert!(has_standalone_gex);
        assert_eq!(
            KlineConfig::default().gex_levels().visualization_mode,
            GexVisualizationMode::Classic
        );
        let has_exposure_heatmap = panes.iter().any(|pane| {
            matches!(
                pane,
                Pane::KlineChart {
                    kind: KlineChartKind::Candles,
                    indicators,
                    settings,
                    ..
                } if indicators.contains(&KlineIndicator::GexLevels)
                    && settings
                        .visual_config
                        .as_ref()
                        .and_then(VisualConfig::kline)
                        .is_some_and(|config| {
                            config.gex_levels().visualization_mode
                                == GexVisualizationMode::ExposureHeatmap
                        })
            )
        });
        assert!(has_exposure_heatmap);
        assert!(panes.iter().any(|pane| matches!(pane, Pane::Ladder { .. })));
        assert!(
            panes
                .iter()
                .any(|pane| matches!(pane, Pane::NewsTracker { .. }))
        );
    }

    #[test]
    fn presets_retarget_to_another_market() {
        let sol = market("SOLUSDT");
        let btc = default_ticker();
        for preset in WorkspacePreset::ALL {
            let mut dashboard = preset.build_dashboard(None);
            let _ = crate::layout::retarget_dashboard(&mut dashboard, sol, Some(btc));
            let decoded: Dashboard =
                serde_json::from_value(serde_json::to_value(&dashboard).unwrap()).unwrap();
            let instantiated = crate::layout::dashboard_from_data(decoded, Uuid::new_v4());
            assert_eq!(instantiated.panes.len(), leaves(&dashboard).len());
        }
    }
}
