use std::time::Instant;

use crate::{
    chart::{comparison::ComparisonChart, gex::GexChart, heatmap::HeatmapChart, kline::KlineChart},
    screen::dashboard::panel::{ladder::Ladder, timeandsales::TimeAndSales},
    widget::{chart::heatmap::HeatmapShader, column_drag},
};
use data::{
    chart::{
        Basis, ViewConfig,
        indicator::{HeatmapIndicator, Indicator, KlineIndicator, UiIndicator},
    },
    layout::pane::{ContentKind, Settings, VisualConfig},
};
use exchange::{TickerInfo, Timeframe};
use rustc_hash::FxHashMap;

use super::gex::GexLiquidityReferenceSource;

#[derive(Default)]
pub enum Content {
    #[default]
    Starter,
    Heatmap {
        chart: Option<Box<HeatmapChart>>,
        indicators: Vec<HeatmapIndicator>,
        layout: data::chart::ViewConfig,
        studies: Vec<data::chart::heatmap::HeatmapStudy>,
    },
    ShaderHeatmap {
        chart: Option<Box<HeatmapShader>>,
        indicators: Vec<HeatmapIndicator>,
        studies: Vec<data::chart::heatmap::HeatmapStudy>,
    },
    Kline {
        chart: Option<Box<KlineChart>>,
        indicators: Vec<KlineIndicator>,
        layout: data::chart::ViewConfig,
        kind: data::chart::KlineChartKind,
        drawings: Vec<data::chart::kline::drawing::Drawing>,
        drawings_by_ticker: FxHashMap<exchange::Ticker, Vec<data::chart::kline::drawing::Drawing>>,
    },
    TimeAndSales(Option<TimeAndSales>),
    Ladder(Option<Ladder>),
    Comparison(Option<ComparisonChart>),
    News(crate::chart::news::NewsTracker),
    Gex {
        chart: Option<GexChart>,
        underlying: exchange::options::OptionsUnderlying,
        liquidity_reference: Option<TickerInfo>,
        liquidity_reference_source: Option<GexLiquidityReferenceSource>,
        unsupported: bool,
    },
}

impl Content {
    pub(super) fn new_heatmap(
        current_content: &Content,
        ticker_info: TickerInfo,
        settings: &Settings,
        price_step: exchange::unit::PriceStep,
    ) -> Self {
        let (enabled_indicators, layout, prev_studies) = if let Content::Heatmap {
            chart,
            indicators,
            studies,
            layout,
        } = current_content
        {
            (
                indicators.clone(),
                chart
                    .as_ref()
                    .map(|c| c.chart_layout())
                    .unwrap_or(layout.clone()),
                chart
                    .as_ref()
                    .map_or(studies.clone(), |c| c.studies.clone()),
            )
        } else {
            (
                vec![HeatmapIndicator::Volume],
                ViewConfig {
                    splits: vec![],
                    autoscale: Some(data::chart::Autoscale::CenterLatest),
                },
                vec![],
            )
        };

        let basis = settings
            .selected_basis
            .unwrap_or_else(|| Basis::default_heatmap_time(Some(ticker_info)));
        let config = settings.visual_config.clone().and_then(|cfg| cfg.heatmap());

        let chart = HeatmapChart::new(
            layout.clone(),
            basis,
            price_step,
            &enabled_indicators,
            ticker_info,
            config,
            prev_studies.clone(),
        );

        Content::Heatmap {
            chart: Some(Box::new(chart)),
            indicators: enabled_indicators,
            layout,
            studies: prev_studies,
        }
    }

    pub(super) fn new_kline(
        content_kind: ContentKind,
        current_content: &Content,
        ticker_info: TickerInfo,
        settings: &Settings,
        step: exchange::unit::PriceStep,
    ) -> Self {
        let (prev_indis, prev_layout, prev_kind_opt, target_drawings, drawings_by_ticker) =
            if let Content::Kline {
                chart,
                indicators,
                kind,
                layout,
                drawings,
                drawings_by_ticker,
            } = current_content
            {
                let mut stored = drawings_by_ticker.clone();
                let active_drawings = match chart.as_ref() {
                    Some(chart) if matches!(chart.kind(), data::chart::KlineChartKind::Candles) => {
                        chart.drawings()
                    }
                    _ => drawings.clone(),
                };
                let target_drawings = match chart.as_ref().map(|chart| chart.ticker_info().ticker) {
                    Some(previous_ticker) if previous_ticker == ticker_info.ticker => {
                        stored.remove(&ticker_info.ticker);
                        active_drawings
                    }
                    Some(previous_ticker) => {
                        stored.insert(previous_ticker, active_drawings);
                        stored.remove(&ticker_info.ticker).unwrap_or_default()
                    }
                    None => {
                        stored.remove(&ticker_info.ticker);
                        active_drawings
                    }
                };
                (
                    Some(indicators.clone()),
                    Some(chart.as_ref().map_or(layout.clone(), |c| c.chart_layout())),
                    Some(chart.as_ref().map_or(kind.clone(), |c| c.kind().clone())),
                    target_drawings,
                    stored,
                )
            } else {
                (None, None, None, vec![], FxHashMap::default())
            };

        let (default_tf, determined_chart_kind) = match content_kind {
            ContentKind::FootprintChart => (
                Timeframe::M5,
                prev_kind_opt
                    .filter(|k| matches!(k, data::chart::KlineChartKind::Footprint { .. }))
                    .unwrap_or_else(|| data::chart::KlineChartKind::Footprint {
                        clusters: data::chart::kline::ClusterKind::default(),
                        scaling: data::chart::kline::ClusterScaling::default(),
                        studies: vec![],
                    }),
            ),
            ContentKind::CandlestickChart => (Timeframe::M15, data::chart::KlineChartKind::Candles),
            _ => unreachable!("invalid content kind for kline chart"),
        };

        let basis = settings.selected_basis.unwrap_or(Basis::Time(default_tf));

        let enabled_indicators = {
            let available = KlineIndicator::for_market(ticker_info.market_type());
            prev_indis.map_or_else(
                || vec![KlineIndicator::Volume],
                |indis| {
                    indis
                        .into_iter()
                        .filter(|i| {
                            available.contains(i) && determined_chart_kind.allows_indicator(*i)
                        })
                        .collect()
                },
            )
        };

        let splits = {
            let main_chart_split: f32 = 0.8;
            let mut splits_vec = vec![main_chart_split];

            let num_indicators = enabled_indicators
                .iter()
                .filter(|indicator| !indicator.is_overlay())
                .count();
            if num_indicators > 0 {
                let indicator_total_height_ratio = 1.0 - main_chart_split;
                let height_per_indicator_pane =
                    indicator_total_height_ratio / num_indicators as f32;

                let mut current_split_pos = main_chart_split;
                for _ in 0..(num_indicators - 1) {
                    current_split_pos += height_per_indicator_pane;
                    splits_vec.push(current_split_pos);
                }
            }
            splits_vec
        };

        let layout = prev_layout
            .filter(|l| l.splits.len() == splits.len())
            .unwrap_or(ViewConfig {
                splits,
                autoscale: Some(data::chart::Autoscale::FitToVisible),
            });
        let visual_config = settings.visual_config.as_ref().and_then(|cfg| cfg.kline());

        let mut chart = KlineChart::new(
            layout.clone(),
            basis,
            step,
            &[],
            vec![],
            &enabled_indicators,
            ticker_info,
            &determined_chart_kind,
            visual_config,
        );
        if matches!(determined_chart_kind, data::chart::KlineChartKind::Candles) {
            chart.set_drawings(target_drawings.clone());
        }

        Content::Kline {
            chart: Some(Box::new(chart)),
            indicators: enabled_indicators,
            layout,
            kind: determined_chart_kind,
            drawings: target_drawings,
            drawings_by_ticker,
        }
    }

    pub(super) fn placeholder(kind: ContentKind) -> Self {
        match kind {
            ContentKind::NewsTracker => Content::News(crate::chart::news::NewsTracker::new(
                data::news::Config::default(),
            )),
            ContentKind::Starter => Content::Starter,
            ContentKind::CandlestickChart => Content::Kline {
                chart: None,
                indicators: vec![KlineIndicator::Volume],
                kind: data::chart::KlineChartKind::Candles,
                layout: ViewConfig {
                    splits: vec![],
                    autoscale: Some(data::chart::Autoscale::FitToVisible),
                },
                drawings: vec![],
                drawings_by_ticker: FxHashMap::default(),
            },
            ContentKind::FootprintChart => Content::Kline {
                chart: None,
                indicators: vec![KlineIndicator::Volume],
                kind: data::chart::KlineChartKind::Footprint {
                    clusters: data::chart::kline::ClusterKind::default(),
                    scaling: data::chart::kline::ClusterScaling::default(),
                    studies: vec![],
                },
                layout: ViewConfig {
                    splits: vec![],
                    autoscale: Some(data::chart::Autoscale::FitToVisible),
                },
                drawings: vec![],
                drawings_by_ticker: FxHashMap::default(),
            },
            ContentKind::ShaderHeatmap => Content::ShaderHeatmap {
                chart: None,
                indicators: vec![HeatmapIndicator::Volume],
                studies: vec![data::chart::heatmap::HeatmapStudy::VolumeProfile(
                    data::chart::heatmap::ProfileKind::default(),
                )],
            },
            ContentKind::HeatmapChart => Content::Heatmap {
                chart: None,
                indicators: vec![HeatmapIndicator::Volume],
                studies: vec![],
                layout: ViewConfig {
                    splits: vec![],
                    autoscale: Some(data::chart::Autoscale::CenterLatest),
                },
            },
            ContentKind::ComparisonChart => Content::Comparison(None),
            ContentKind::GexChart => Content::Gex {
                chart: None,
                underlying: exchange::options::OptionsUnderlying::Btc,
                liquidity_reference: None,
                liquidity_reference_source: None,
                unsupported: false,
            },
            ContentKind::TimeAndSales => Content::TimeAndSales(None),
            ContentKind::Ladder => Content::Ladder(None),
        }
    }

    pub fn last_tick(&self) -> Option<Instant> {
        match self {
            Content::Heatmap { chart, .. } => Some(chart.as_ref()?.last_update()),
            Content::Kline { chart, .. } => Some(chart.as_ref()?.last_update()),
            Content::TimeAndSales(panel) => Some(panel.as_ref()?.last_update()),
            Content::Ladder(panel) => Some(panel.as_ref()?.last_update()),
            Content::Comparison(chart) => Some(chart.as_ref()?.last_update()),
            Content::Gex { chart, .. } => Some(chart.as_ref()?.last_tick()),
            Content::Starter | Content::News(_) => None,
            Content::ShaderHeatmap { chart, .. } => Some(chart.as_ref()?.last_tick?),
        }
    }

    pub fn chart_kind(&self) -> Option<data::chart::KlineChartKind> {
        match self {
            Content::Kline { chart, .. } => Some(chart.as_ref()?.kind().clone()),
            _ => None,
        }
    }

    pub fn toggle_indicator(&mut self, indicator: UiIndicator) {
        match (self, indicator) {
            (
                Content::Heatmap {
                    chart, indicators, ..
                },
                UiIndicator::Heatmap(ind),
            ) => {
                let Some(chart) = chart else {
                    return;
                };

                if indicators.contains(&ind) {
                    indicators.retain(|i| i != &ind);
                } else {
                    indicators.push(ind);
                }
                chart.toggle_indicator(ind);
            }
            (
                Content::Kline {
                    chart,
                    indicators,
                    kind,
                    ..
                },
                UiIndicator::Kline(ind),
            ) => {
                let Some(chart) = chart else {
                    return;
                };
                if !kind.allows_indicator(ind) {
                    return;
                }

                if indicators.contains(&ind) {
                    indicators.retain(|i| i != &ind);
                } else {
                    indicators.push(ind);
                }
                chart.toggle_indicator(ind);
            }
            (
                Content::ShaderHeatmap {
                    chart, indicators, ..
                },
                UiIndicator::Heatmap(ind),
            ) => {
                let Some(chart) = chart else {
                    return;
                };

                if indicators.contains(&ind) {
                    indicators.retain(|i| i != &ind);
                } else {
                    indicators.push(ind);
                }
                chart.toggle_indicator(ind);
            }
            _ => panic!("indicator toggle on {indicator:?} pane",),
        }
    }

    pub fn indicator_enabled(&self, indicator: UiIndicator) -> bool {
        match (self, indicator) {
            (Content::Kline { indicators, .. }, UiIndicator::Kline(indicator)) => {
                indicators.contains(&indicator)
            }
            (
                Content::Heatmap { indicators, .. } | Content::ShaderHeatmap { indicators, .. },
                UiIndicator::Heatmap(indicator),
            ) => indicators.contains(&indicator),
            _ => false,
        }
    }
    pub fn reorder_indicators(&mut self, event: &column_drag::DragEvent) {
        if let Content::Kline { indicators, .. } = self {
            crate::indicators::reorder_panels(indicators, event);
        }
    }

    pub fn change_visual_config(&mut self, config: VisualConfig) -> bool {
        match (self, config) {
            (Content::Kline { chart: Some(c), .. }, VisualConfig::Kline(cfg)) => {
                c.set_visual_config(*cfg);
                false
            }
            (Content::Heatmap { chart: Some(c), .. }, VisualConfig::Heatmap(cfg)) => {
                c.set_visual_config(cfg);
                false
            }
            (Content::ShaderHeatmap { chart: Some(c), .. }, VisualConfig::Heatmap(cfg)) => {
                c.set_visual_config(cfg);
                false
            }
            (Content::Comparison(Some(chart)), VisualConfig::Comparison(cfg)) => {
                chart.config = cfg;
                false
            }
            (
                Content::Gex {
                    chart: Some(chart), ..
                },
                VisualConfig::Gex(cfg),
            ) => {
                let refresh_streams =
                    chart.config().show_gamma_liquidity_panel != cfg.show_gamma_liquidity_panel;
                chart.set_config(cfg);
                refresh_streams
            }
            (Content::TimeAndSales(Some(panel)), VisualConfig::TimeAndSales(cfg)) => {
                panel.set_config(cfg);
                false
            }
            (Content::Ladder(Some(panel)), VisualConfig::Ladder(cfg)) => {
                panel.config = cfg;
                false
            }
            _ => false,
        }
    }

    pub fn studies(&self) -> Option<data::chart::Study> {
        match &self {
            Content::Heatmap { studies, .. } => Some(data::chart::Study::Heatmap(studies.clone())),
            Content::ShaderHeatmap { studies, .. } => {
                Some(data::chart::Study::Heatmap(studies.clone()))
            }
            Content::Kline { kind, .. } => {
                if let data::chart::KlineChartKind::Footprint { studies, .. } = kind {
                    Some(data::chart::Study::Footprint(studies.clone()))
                } else {
                    None
                }
            }
            Content::TimeAndSales(_)
            | Content::Ladder(_)
            | Content::Starter
            | Content::Comparison(_) => None,
            Content::Gex { .. } | Content::News(_) => None,
        }
    }

    pub fn clusters(&self) -> Option<data::chart::kline::ClusterKind> {
        match self {
            Content::Kline {
                kind: data::chart::KlineChartKind::Footprint { clusters, .. },
                ..
            } => Some(*clusters),
            _ => None,
        }
    }

    pub fn update_studies(&mut self, studies: data::chart::Study) {
        match (self, studies) {
            (
                Content::Heatmap {
                    chart,
                    studies: previous,
                    ..
                },
                data::chart::Study::Heatmap(studies),
            ) => {
                chart
                    .as_mut()
                    .expect("heatmap chart not initialized")
                    .studies = studies.clone();
                *previous = studies;
            }
            (
                Content::ShaderHeatmap {
                    chart,
                    studies: previous,
                    ..
                },
                data::chart::Study::Heatmap(studies),
            ) => {
                chart
                    .as_mut()
                    .expect("shader heatmap chart not initialized")
                    .studies = studies.clone();
                *previous = studies;
            }
            (Content::Kline { chart, kind, .. }, data::chart::Study::Footprint(studies)) => {
                let chart = chart.as_mut().expect("kline chart not initialized");
                chart.set_studies(studies.clone());
                if let data::chart::KlineChartKind::Footprint {
                    studies: k_studies, ..
                } = kind
                {
                    *k_studies = chart.studies().unwrap_or_default();
                }
            }
            _ => {}
        }
    }

    pub fn kind(&self) -> ContentKind {
        match self {
            Content::Heatmap { .. } => ContentKind::HeatmapChart,
            Content::Kline { kind, .. } => match kind {
                data::chart::KlineChartKind::Footprint { .. } => ContentKind::FootprintChart,
                data::chart::KlineChartKind::Candles => ContentKind::CandlestickChart,
            },
            Content::TimeAndSales(_) => ContentKind::TimeAndSales,
            Content::Ladder(_) => ContentKind::Ladder,
            Content::Comparison(_) => ContentKind::ComparisonChart,
            Content::Gex { .. } => ContentKind::GexChart,
            Content::News(_) => ContentKind::NewsTracker,
            Content::Starter => ContentKind::Starter,
            Content::ShaderHeatmap { .. } => ContentKind::ShaderHeatmap,
        }
    }

    pub fn update_theme(&mut self, theme: &iced_core::Theme) {
        if let Content::ShaderHeatmap { chart: Some(c), .. } = self {
            c.update_theme(theme);
        }
    }

    pub(in crate::screen::dashboard) fn initialized(&self) -> bool {
        match self {
            Content::Heatmap { chart, .. } => chart.is_some(),
            Content::ShaderHeatmap { chart, .. } => chart.is_some(),
            Content::Kline { chart, .. } => chart.is_some(),
            Content::TimeAndSales(panel) => panel.is_some(),
            Content::Ladder(panel) => panel.is_some(),
            Content::Comparison(chart) => chart.is_some(),
            Content::Gex {
                chart, unsupported, ..
            } => chart.is_some() || *unsupported,
            Content::Starter | Content::News(_) => true,
        }
    }

    pub fn allows_indicator(&self, indicator: UiIndicator) -> bool {
        match (self, indicator) {
            (Content::Kline { kind, .. }, UiIndicator::Kline(indicator)) => {
                kind.allows_indicator(indicator)
            }
            (Content::Heatmap { .. } | Content::ShaderHeatmap { .. }, UiIndicator::Heatmap(_)) => {
                true
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.kind())
    }
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Content::Starter, Content::Starter)
                | (Content::Heatmap { .. }, Content::Heatmap { .. })
                | (Content::Kline { .. }, Content::Kline { .. })
                | (Content::TimeAndSales(_), Content::TimeAndSales(_))
                | (Content::Ladder(_), Content::Ladder(_))
                | (Content::Gex { .. }, Content::Gex { .. })
                | (Content::News(_), Content::News(_))
        )
    }
}
