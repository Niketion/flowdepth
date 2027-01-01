use data::{
    Dashboard, Pane,
    chart::{
        Autoscale, Basis, ViewConfig,
        gex::{GexLevelsConfig, GexVisualizationMode},
        heatmap::{HeatmapStudy, ProfileKind},
        indicator::{HeatmapIndicator, KlineIndicator},
        kline::{ClusterKind, ClusterScaling, Config as KlineConfig, KlineChartKind},
    },
    layout::{
        WorkspaceTemplateId,
        pane::{Axis, ContentKind, MarketSource, PaneSetup, Settings, VisualConfig},
    },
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

    pub fn template_id(&self) -> WorkspaceTemplateId {
        match self {
            Self::ScalpingOrderFlow => WorkspaceTemplateId::ScalpingOrderFlow,
            Self::MarketStructure => WorkspaceTemplateId::MarketStructure,
            Self::OptionsIntelligence => WorkspaceTemplateId::OptionsIntelligence,
            Self::FullWorkspace => WorkspaceTemplateId::FullWorkspace,
        }
    }

    pub fn from_template_id(template: WorkspaceTemplateId) -> Option<Self> {
        match template {
            WorkspaceTemplateId::ScalpingOrderFlow => Some(Self::ScalpingOrderFlow),
            WorkspaceTemplateId::MarketStructure => Some(Self::MarketStructure),
            WorkspaceTemplateId::OptionsIntelligence => Some(Self::OptionsIntelligence),
            WorkspaceTemplateId::FullWorkspace => Some(Self::FullWorkspace),
            WorkspaceTemplateId::Blank => None,
        }
    }

    pub fn summary(&self) -> &'static str {
        match self {
            Self::ScalpingOrderFlow => {
                "Candlestick, footprint, heatmap, DOM and tape on one market."
            }
            Self::MarketStructure => "Price structure, liquidity heatmap, comparison and news.",
            Self::OptionsIntelligence => "GEX overlay, standalone GEX chart, DOM and news.",
            Self::FullWorkspace => "All eight view types in one starter workspace.",
        }
    }

    pub fn build_dashboard(&self, ticker: Option<TickerInfo>) -> Dashboard {
        let ticker = ticker.unwrap_or_else(default_ticker);
        let pane = match self {
            Self::ScalpingOrderFlow => split(
                Axis::Horizontal,
                0.62,
                split(
                    Axis::Vertical,
                    0.55,
                    candlestick(ticker, false, false),
                    footprint(ticker),
                ),
                split(
                    Axis::Vertical,
                    0.58,
                    shader_heatmap(ticker),
                    split(
                        Axis::Horizontal,
                        0.5,
                        ladder(ticker),
                        time_and_sales(ticker),
                    ),
                ),
            ),
            Self::MarketStructure => split(
                Axis::Horizontal,
                0.68,
                split(
                    Axis::Vertical,
                    0.6,
                    candlestick(ticker, false, false),
                    shader_heatmap(ticker),
                ),
                split(Axis::Vertical, 0.5, comparison(ticker), news(ticker)),
            ),
            Self::OptionsIntelligence => split(
                Axis::Horizontal,
                0.64,
                split(
                    Axis::Vertical,
                    0.58,
                    candlestick(ticker, true, false),
                    ladder(ticker),
                ),
                split(Axis::Vertical, 0.55, gex(ticker), news(ticker)),
            ),
            Self::FullWorkspace => {
                let left_column = split(
                    Axis::Horizontal,
                    0.72,
                    shader_heatmap_with_basis(ticker, Some(Basis::Time(Timeframe::MS500))),
                    time_and_sales(ticker),
                );
                let center_column = split(
                    Axis::Horizontal,
                    0.42,
                    candlestick(ticker, false, true),
                    split(
                        Axis::Horizontal,
                        0.60,
                        footprint(ticker),
                        comparison(ticker),
                    ),
                );
                let right_column = split(Axis::Horizontal, 0.52, gex(ticker), news(ticker));
                split(
                    Axis::Vertical,
                    0.27,
                    left_column,
                    split(
                        Axis::Vertical,
                        0.384,
                        center_column,
                        split(Axis::Vertical, 0.378, ladder(ticker), right_column),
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

pub fn default_ticker() -> TickerInfo {
    TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    )
}

fn split_comparison_symbol(symbol: &str) -> Option<(String, &'static str)> {
    let upper = symbol.to_ascii_uppercase();
    let stripped = upper
        .strip_suffix("-SWAP")
        .or_else(|| upper.strip_suffix("-PERP"))
        .unwrap_or(&upper);
    let (base, quote) = if let Some((base, quote)) = stripped.rsplit_once('-') {
        (base, quote)
    } else {
        let quote = ["USDT", "USDC", "USD"]
            .into_iter()
            .find(|quote| stripped.ends_with(quote))?;
        (&stripped[..stripped.len() - quote.len()], quote)
    };
    let quote = match quote {
        "USDT" => "USDT",
        "USDC" => "USDC",
        "USD" => "USD",
        _ => return None,
    };
    if base.is_empty() {
        return None;
    }
    Some((base.to_owned(), quote))
}

/// Picks a compatible secondary comparison series on the same exchange for
/// newly instantiated workspace templates. Saved user panes are untouched.
pub fn comparison_secondary_ticker(primary: Ticker) -> Option<Ticker> {
    let exchange = primary.exchange;
    if matches!(exchange, Exchange::HyperliquidLinear) {
        let display = primary.display_as_str().to_ascii_uppercase();
        let base = ["USDT", "USDC", "USD"]
            .into_iter()
            .find_map(|quote| display.strip_suffix(quote))
            .unwrap_or(display.as_str())
            .trim_end_matches('-');
        if base.is_empty() {
            return None;
        }
        let target_base = if base.starts_with("BTC") {
            "ETH"
        } else {
            "BTC"
        };
        return Some(Ticker::new(target_base, exchange));
    }

    let raw = primary.to_full_symbol_and_type().0;
    let (base, quote) = split_comparison_symbol(&raw)?;
    let target_base = if base.starts_with("BTC") {
        "ETH"
    } else {
        "BTC"
    };
    let symbol = match exchange {
        Exchange::BinanceLinear
        | Exchange::BinanceSpot
        | Exchange::BybitLinear
        | Exchange::BybitSpot => format!("{target_base}{quote}"),
        Exchange::OkexLinear => format!("{target_base}-{quote}-SWAP"),
        Exchange::OkexSpot => format!("{target_base}-{quote}"),
        // Hyperliquid spot markets use opaque @index market ids, so a
        // compatible secondary series cannot be derived from the symbol.
        Exchange::HyperliquidSpot => return None,
        _ => return None,
    };
    Some(Ticker::new(&symbol, exchange))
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
    pane_setup_with_basis(kind, ticker, None)
}

fn pane_setup_with_basis(kind: ContentKind, ticker: TickerInfo, basis: Option<Basis>) -> PaneSetup {
    PaneSetup::new(kind, ticker, None, basis, None)
}

fn settings_for(setup: &PaneSetup) -> Settings {
    Settings {
        selected_basis: setup.basis,
        tick_multiply: setup.tick_multiplier,
        visual_config: None,
        market_source: MarketSource::Workspace,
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
        ContentKind::ComparisonChart => {
            let mut streams = vec![kline(timeframe(Timeframe::M15))];
            if let Some(secondary) = comparison_secondary_ticker(ticker) {
                streams.push(PersistStreamKind::Kline {
                    ticker: secondary,
                    timeframe: timeframe(Timeframe::M15),
                });
            }
            streams
        }
        ContentKind::GexChart | ContentKind::NewsTracker | ContentKind::Starter => Vec::new(),
    }
}

fn kline_layout() -> ViewConfig {
    ViewConfig {
        splits: vec![0.8],
        autoscale: Some(Autoscale::FitToVisible),
    }
}

fn candlestick(ticker: TickerInfo, gex_overlay: bool, vwap: bool) -> Pane {
    let kind = ContentKind::CandlestickChart;
    let setup = pane_setup(kind, ticker);
    let mut indicators = vec![KlineIndicator::Volume];
    if vwap {
        indicators.push(KlineIndicator::Vwap);
    }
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
        drawings_by_ticker: Vec::new(),
        stream_type: streams_for(&setup, kind),
        settings,
        indicators,
        link_group: None,
    }
}

fn footprint(ticker: TickerInfo) -> Pane {
    let kind = ContentKind::FootprintChart;
    let setup = pane_setup(kind, ticker);
    let mut settings = settings_for(&setup);
    settings.visual_config = Some(VisualConfig::Kline(Box::new(KlineConfig {
        show_footprint_summary: true,
        ..KlineConfig::default()
    })));

    Pane::KlineChart {
        layout: kline_layout(),
        kind: KlineChartKind::Footprint {
            clusters: ClusterKind::Table,
            scaling: ClusterScaling::default(),
            studies: Vec::new(),
        },
        drawings: Vec::new(),
        drawings_by_ticker: Vec::new(),
        stream_type: streams_for(&setup, kind),
        settings,
        indicators: vec![KlineIndicator::Volume],
        link_group: None,
    }
}

fn shader_heatmap(ticker: TickerInfo) -> Pane {
    shader_heatmap_with_basis(ticker, None)
}

fn shader_heatmap_with_basis(ticker: TickerInfo, basis: Option<Basis>) -> Pane {
    let kind = ContentKind::ShaderHeatmap;
    let setup = pane_setup_with_basis(kind, ticker, basis);

    Pane::ShaderHeatmap {
        studies: vec![HeatmapStudy::VolumeProfile(ProfileKind::default())],
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        indicators: vec![HeatmapIndicator::Volume],
        link_group: None,
    }
}

fn ladder(ticker: TickerInfo) -> Pane {
    let kind = ContentKind::Ladder;
    let setup = pane_setup(kind, ticker);
    let mut settings = settings_for(&setup);
    settings.visual_config = Some(VisualConfig::Ladder(data::panel::ladder::Config {
        show_spread: true,
        ..Default::default()
    }));

    Pane::Ladder {
        stream_type: streams_for(&setup, kind),
        settings,
        link_group: None,
    }
}

fn time_and_sales(ticker: TickerInfo) -> Pane {
    let kind = ContentKind::TimeAndSales;
    let setup = pane_setup(kind, ticker);

    Pane::TimeAndSales {
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        link_group: None,
    }
}

fn comparison(ticker: TickerInfo) -> Pane {
    let kind = ContentKind::ComparisonChart;
    let setup = pane_setup(kind, ticker);

    Pane::ComparisonChart {
        stream_type: streams_for(&setup, kind),
        settings: settings_for(&setup),
        link_group: None,
    }
}

fn gex(ticker: TickerInfo) -> Pane {
    let kind = ContentKind::GexChart;
    let setup = pane_setup(kind, ticker);
    let (underlying, liquidity_reference, unsupported) =
        match exchange::options::resolve_gex_source(setup.ticker_info.ticker) {
            Some(source) => (source.source_underlying(), Some(setup.ticker_info), false),
            None => (OptionsUnderlying::Btc, None, true),
        };

    Pane::GexChart {
        underlying,
        liquidity_reference,
        unsupported,
        settings: settings_for(&setup),
        link_group: None,
    }
}

fn news(ticker: TickerInfo) -> Pane {
    let (symbol, _) = ticker.ticker.display_symbol_and_type();
    Pane::NewsTracker {
        config: news::Config {
            market_source: MarketSource::Workspace,
            workspace_asset: Some(news::normalize_asset(&symbol)),
            ..news::Config::default()
        },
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
    fn workspace_panes_have_streams_basis_and_multiplier() {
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
                        assert!(link_group.is_none());
                    }
                    Pane::KlineChart {
                        stream_type,
                        settings,
                        link_group,
                        ..
                    } => {
                        assert!(!stream_type.is_empty());
                        assert!(settings.selected_basis.is_some());
                        assert!(link_group.is_none());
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
                        assert!(link_group.is_none());
                    }
                    Pane::Ladder {
                        stream_type,
                        settings,
                        link_group,
                    } => {
                        assert_eq!(stream_type.len(), 2);
                        assert!(settings.selected_basis.is_some());
                        assert!(settings.tick_multiply.is_some());
                        assert!(link_group.is_none());
                    }
                    Pane::TimeAndSales {
                        stream_type,
                        link_group,
                        ..
                    } => {
                        assert!(!stream_type.is_empty());
                        assert!(link_group.is_none());
                    }
                    Pane::ComparisonChart {
                        stream_type,
                        settings,
                        link_group,
                    } => {
                        assert!(!stream_type.is_empty());
                        assert!(settings.selected_basis.is_some());
                        assert!(link_group.is_none());
                    }
                    Pane::GexChart {
                        underlying,
                        link_group,
                        ..
                    } => {
                        assert_eq!(*underlying, OptionsUnderlying::Eth);
                        assert!(link_group.is_none());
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
    fn full_workspace_uses_four_column_workstation_layout() {
        fn approx(actual: f32, expected: f32) -> bool {
            (actual - expected).abs() < 1e-6
        }

        let dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
        let Pane::Split {
            axis,
            ratio,
            a: left_column,
            b: rest,
        } = &dashboard.pane
        else {
            panic!("full workspace must split into columns");
        };
        assert!(matches!(*axis, Axis::Vertical));
        assert!(approx(*ratio, 0.27));

        let Pane::Split {
            axis,
            ratio,
            a: heatmap_pane,
            b: time_and_sales_pane,
        } = left_column.as_ref()
        else {
            panic!("left column must split vertically");
        };
        assert!(matches!(*axis, Axis::Horizontal));
        assert!(approx(*ratio, 0.72));
        assert_eq!(kind(heatmap_pane), ContentKind::ShaderHeatmap);
        assert_eq!(kind(time_and_sales_pane), ContentKind::TimeAndSales);
        match heatmap_pane.as_ref() {
            Pane::ShaderHeatmap { settings, .. } => {
                assert_eq!(settings.selected_basis, Some(Basis::Time(Timeframe::MS500)))
            }
            _ => unreachable!("left column top must be the shader heatmap"),
        }

        let Pane::Split {
            axis,
            ratio,
            a: center_column,
            b: dom_and_right,
        } = rest.as_ref()
        else {
            panic!("remaining workspace must split into center and right");
        };
        assert!(matches!(*axis, Axis::Vertical));
        assert!(approx(*ratio, 0.384));

        let Pane::Split {
            axis,
            ratio,
            a: candlestick_pane,
            b: foot_and_comparison,
        } = center_column.as_ref()
        else {
            panic!("center column must split vertically");
        };
        assert!(matches!(*axis, Axis::Horizontal));
        assert!(approx(*ratio, 0.42));
        assert_eq!(kind(candlestick_pane), ContentKind::CandlestickChart);
        match candlestick_pane.as_ref() {
            Pane::KlineChart { indicators, .. } => {
                assert!(indicators.contains(&KlineIndicator::Volume));
                assert!(indicators.contains(&KlineIndicator::Vwap));
            }
            _ => unreachable!("center top must be the candlestick chart"),
        }

        let Pane::Split {
            axis,
            ratio,
            a: footprint_pane,
            b: comparison_pane,
        } = foot_and_comparison.as_ref()
        else {
            panic!("center column lower split must exist");
        };
        assert!(matches!(*axis, Axis::Horizontal));
        assert!(approx(*ratio, 0.60));
        assert_eq!(kind(footprint_pane), ContentKind::FootprintChart);
        assert_eq!(kind(comparison_pane), ContentKind::ComparisonChart);

        let Pane::Split {
            axis,
            ratio,
            a: ladder_pane,
            b: right_column,
        } = dom_and_right.as_ref()
        else {
            panic!("DOM column must split from the right column");
        };
        assert!(matches!(*axis, Axis::Vertical));
        assert!(approx(*ratio, 0.378));
        assert_eq!(kind(ladder_pane), ContentKind::Ladder);

        let Pane::Split {
            axis,
            ratio,
            a: gex_pane,
            b: news_pane,
        } = right_column.as_ref()
        else {
            panic!("right column must split vertically");
        };
        assert!(matches!(*axis, Axis::Horizontal));
        assert!(approx(*ratio, 0.52));
        assert_eq!(kind(gex_pane), ContentKind::GexChart);
        assert_eq!(kind(news_pane), ContentKind::NewsTracker);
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
    fn presets_build_for_btc_eth_sol_and_unsupported_doge() {
        for (symbol, expected_underlying, expected_unsupported) in [
            ("BTCUSDT", OptionsUnderlying::Btc, false),
            ("ETHUSDT", OptionsUnderlying::Eth, false),
            ("SOLUSDT", OptionsUnderlying::Sol, false),
            ("DOGEUSDT", OptionsUnderlying::Btc, true),
        ] {
            let ticker = market(symbol);
            for preset in WorkspacePreset::ALL {
                let dashboard = preset.build_dashboard(Some(ticker));
                for pane in leaves(&dashboard) {
                    match pane {
                        Pane::KlineChart {
                            settings,
                            drawings_by_ticker,
                            ..
                        } => {
                            assert_eq!(settings.market_source, MarketSource::Workspace);
                            assert!(drawings_by_ticker.is_empty());
                        }
                        Pane::GexChart {
                            underlying,
                            liquidity_reference,
                            unsupported,
                            settings,
                            ..
                        } => {
                            assert_eq!(*underlying, expected_underlying);
                            assert_eq!(*unsupported, expected_unsupported);
                            assert_eq!(
                                *liquidity_reference,
                                (!expected_unsupported).then_some(ticker)
                            );
                            assert_eq!(settings.market_source, MarketSource::Workspace);
                        }
                        Pane::NewsTracker { config } => {
                            let (base, _) = ticker.ticker.display_symbol_and_type();
                            assert_eq!(config.market_source, MarketSource::Workspace);
                            assert_eq!(
                                config.workspace_asset.as_deref(),
                                Some(news::normalize_asset(&base).as_str())
                            );
                            assert!(config.assets.is_empty());
                        }
                        Pane::ComparisonChart {
                            stream_type,
                            settings,
                            ..
                        } => {
                            assert_eq!(settings.market_source, MarketSource::Workspace);
                            let secondary = comparison_secondary_ticker(ticker.ticker);
                            let stream_tickers: Vec<Ticker> =
                                stream_type.iter().map(PersistStreamKind::ticker).collect();
                            assert_eq!(stream_tickers.first().copied(), Some(ticker.ticker));
                            assert_eq!(stream_tickers.get(1).copied(), secondary);
                            assert!(stream_tickers.len() <= 2);
                            assert!(stream_type.iter().all(|stream| match stream {
                                PersistStreamKind::Kline {
                                    ticker: stream_ticker,
                                    ..
                                } => {
                                    *stream_ticker == ticker.ticker
                                        || Some(*stream_ticker) == secondary
                                }
                                PersistStreamKind::Trades { ticker: t } => *t == ticker.ticker,
                                PersistStreamKind::Depth(depth)
                                | PersistStreamKind::DepthAndTrades(depth) => {
                                    depth.ticker == ticker.ticker
                                }
                            }));
                        }
                        Pane::HeatmapChart { settings, .. }
                        | Pane::ShaderHeatmap { settings, .. }
                        | Pane::TimeAndSales { settings, .. }
                        | Pane::Ladder { settings, .. } => {
                            assert_eq!(settings.market_source, MarketSource::Workspace);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn comparison_secondary_ticker_pairs_btc_and_eth_on_supported_exchanges() {
        let btc = Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        assert_eq!(
            comparison_secondary_ticker(btc),
            Some(Ticker::new("ETHUSDT", Exchange::BinanceLinear))
        );
        let eth = Ticker::new("ETHUSDT", Exchange::BinanceLinear);
        assert_eq!(
            comparison_secondary_ticker(eth),
            Some(Ticker::new("BTCUSDT", Exchange::BinanceLinear))
        );
        let sol = Ticker::new("SOLUSDC", Exchange::BinanceSpot);
        assert_eq!(
            comparison_secondary_ticker(sol),
            Some(Ticker::new("BTCUSDC", Exchange::BinanceSpot))
        );
        let btc_usdc = Ticker::new("BTCUSDC", Exchange::BybitSpot);
        assert_eq!(
            comparison_secondary_ticker(btc_usdc),
            Some(Ticker::new("ETHUSDC", Exchange::BybitSpot))
        );
        let okx_spot = Ticker::new("BTC-USDT", Exchange::OkexSpot);
        assert_eq!(
            comparison_secondary_ticker(okx_spot),
            Some(Ticker::new("ETH-USDT", Exchange::OkexSpot))
        );
        let okx_swap = Ticker::new("BTC-USDT-SWAP", Exchange::OkexLinear);
        assert_eq!(
            comparison_secondary_ticker(okx_swap),
            Some(Ticker::new("ETH-USDT-SWAP", Exchange::OkexLinear))
        );
        let hl_perp = Ticker::new("BTC", Exchange::HyperliquidLinear);
        assert_eq!(
            comparison_secondary_ticker(hl_perp),
            Some(Ticker::new("ETH", Exchange::HyperliquidLinear))
        );
        let doge = Ticker::new("DOGEUSDT", Exchange::BinanceLinear);
        assert_eq!(
            comparison_secondary_ticker(doge),
            Some(Ticker::new("BTCUSDT", Exchange::BinanceLinear))
        );
        assert_eq!(
            comparison_secondary_ticker(Ticker::new("BTCUSDT", Exchange::MexcLinear)),
            None
        );
        assert_eq!(
            comparison_secondary_ticker(Ticker::new("BTCEUR", Exchange::BinanceSpot)),
            None
        );
    }

    #[test]
    fn preset_comparison_panes_initialize_primary_and_secondary_series() {
        let dashboard = WorkspacePreset::MarketStructure.build_dashboard(Some(market("BTCUSDT")));
        let panes = leaves(&dashboard);
        let Some(Pane::ComparisonChart { stream_type, .. }) = panes
            .iter()
            .find(|pane| matches!(pane, Pane::ComparisonChart { .. }))
        else {
            panic!("preset comparison pane missing");
        };
        let tickers: Vec<Ticker> = stream_type.iter().map(PersistStreamKind::ticker).collect();
        assert_eq!(
            tickers,
            vec![
                Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                Ticker::new("ETHUSDT", Exchange::BinanceLinear),
            ]
        );
    }

    #[test]
    fn preset_template_ids_round_trip() {
        for preset in WorkspacePreset::ALL {
            assert_eq!(
                WorkspacePreset::from_template_id(preset.template_id()),
                Some(preset)
            );
        }
        assert_eq!(
            WorkspacePreset::from_template_id(WorkspaceTemplateId::Blank),
            None
        );
    }

    #[test]
    fn presets_retarget_to_another_market() {
        let sol = market("SOLUSDT");
        for preset in WorkspacePreset::ALL {
            let mut dashboard = preset.build_dashboard(None);
            let _ = crate::layout::retarget_dashboard(&mut dashboard, sol);
            let decoded: Dashboard =
                serde_json::from_value(serde_json::to_value(&dashboard).unwrap()).unwrap();
            let instantiated = crate::layout::dashboard_from_data(decoded, Uuid::new_v4());
            assert_eq!(instantiated.panes.len(), leaves(&dashboard).len());
        }
    }
}
