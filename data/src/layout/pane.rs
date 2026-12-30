use exchange::{TickMultiplier, TickerInfo, Timeframe};
use serde::{Deserialize, Serialize};

use crate::chart::{comparison, gex, heatmap, kline};
use crate::panel::{ladder, timeandsales};
use crate::stream::PersistStreamKind;
use crate::util::ok_or_default;

use crate::chart::{
    Basis, ViewConfig,
    heatmap::HeatmapStudy,
    indicator::{HeatmapIndicator, KlineIndicator},
    kline::KlineChartKind,
};

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum Pane {
    Split {
        axis: Axis,
        ratio: f32,
        a: Box<Pane>,
        b: Box<Pane>,
    },
    Starter {
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    HeatmapChart {
        layout: ViewConfig,
        #[serde(deserialize_with = "ok_or_default", default)]
        studies: Vec<HeatmapStudy>,
        #[serde(deserialize_with = "ok_or_default", default)]
        stream_type: Vec<PersistStreamKind>,
        #[serde(deserialize_with = "ok_or_default")]
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        indicators: Vec<HeatmapIndicator>,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    ShaderHeatmap {
        #[serde(deserialize_with = "ok_or_default", default)]
        studies: Vec<HeatmapStudy>,
        #[serde(deserialize_with = "ok_or_default", default)]
        stream_type: Vec<PersistStreamKind>,
        #[serde(deserialize_with = "ok_or_default")]
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        indicators: Vec<HeatmapIndicator>,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    KlineChart {
        layout: ViewConfig,
        kind: KlineChartKind,
        #[serde(default)]
        drawings: Vec<crate::chart::kline::drawing::Drawing>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        drawings_by_ticker: Vec<(
            exchange::SerTicker,
            Vec<crate::chart::kline::drawing::Drawing>,
        )>,
        #[serde(deserialize_with = "ok_or_default", default)]
        stream_type: Vec<PersistStreamKind>,
        #[serde(deserialize_with = "ok_or_default")]
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        indicators: Vec<KlineIndicator>,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    GexChart {
        underlying: exchange::options::OptionsUnderlying,
        #[serde(default)]
        liquidity_reference: Option<TickerInfo>,
        #[serde(default)]
        unsupported: bool,
        #[serde(deserialize_with = "ok_or_default")]
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    NewsTracker {
        #[serde(default)]
        config: crate::news::Config,
    },
    ComparisonChart {
        stream_type: Vec<PersistStreamKind>,
        #[serde(deserialize_with = "ok_or_default")]
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    TimeAndSales {
        stream_type: Vec<PersistStreamKind>,
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
    Ladder {
        stream_type: Vec<PersistStreamKind>,
        settings: Settings,
        #[serde(deserialize_with = "ok_or_default", default)]
        link_group: Option<LinkGroup>,
    },
}

impl Default for Pane {
    fn default() -> Self {
        Pane::Starter { link_group: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MarketSource {
    #[default]
    Workspace,
    Independent,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct Settings {
    pub tick_multiply: Option<exchange::TickMultiplier>,
    pub visual_config: Option<VisualConfig>,
    pub selected_basis: Option<Basis>,
    #[serde(default)]
    pub market_source: MarketSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum LinkGroup {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
}

impl LinkGroup {
    pub const ALL: [LinkGroup; 9] = [
        LinkGroup::A,
        LinkGroup::B,
        LinkGroup::C,
        LinkGroup::D,
        LinkGroup::E,
        LinkGroup::F,
        LinkGroup::G,
        LinkGroup::H,
        LinkGroup::I,
    ];
}

impl std::fmt::Display for LinkGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let c = match self {
            LinkGroup::A => "1",
            LinkGroup::B => "2",
            LinkGroup::C => "3",
            LinkGroup::D => "4",
            LinkGroup::E => "5",
            LinkGroup::F => "6",
            LinkGroup::G => "7",
            LinkGroup::H => "8",
            LinkGroup::I => "9",
        };
        write!(f, "{c}")
    }
}

/// Defines the specific configuration for different types of pane settings.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum VisualConfig {
    Heatmap(heatmap::Config),
    TimeAndSales(timeandsales::Config),
    Kline(Box<kline::Config>),
    Ladder(ladder::Config),
    Comparison(comparison::Config),
    Gex(gex::Config),
}

impl VisualConfig {
    pub fn heatmap(&self) -> Option<heatmap::Config> {
        match self {
            Self::Heatmap(cfg) => Some(*cfg),
            _ => None,
        }
    }

    pub fn time_and_sales(&self) -> Option<timeandsales::Config> {
        match self {
            Self::TimeAndSales(cfg) => Some(*cfg),
            _ => None,
        }
    }

    pub fn kline(&self) -> Option<kline::Config> {
        match self {
            Self::Kline(cfg) => Some(**cfg),
            _ => None,
        }
    }

    pub fn ladder(&self) -> Option<ladder::Config> {
        match self {
            Self::Ladder(cfg) => Some(*cfg),
            _ => None,
        }
    }

    pub fn comparison(&self) -> Option<comparison::Config> {
        match self {
            Self::Comparison(cfg) => Some(cfg.clone()),
            _ => None,
        }
    }

    pub fn gex(&self) -> Option<gex::Config> {
        match self {
            Self::Gex(cfg) => Some(*cfg),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentKind {
    Starter,
    HeatmapChart,
    ShaderHeatmap,
    FootprintChart,
    CandlestickChart,
    ComparisonChart,
    NewsTracker,
    GexChart,
    TimeAndSales,
    Ladder,
}

impl ContentKind {
    pub const ALL: [ContentKind; 10] = [
        ContentKind::Starter,
        ContentKind::HeatmapChart,
        ContentKind::ShaderHeatmap,
        ContentKind::FootprintChart,
        ContentKind::CandlestickChart,
        ContentKind::ComparisonChart,
        ContentKind::NewsTracker,
        ContentKind::GexChart,
        ContentKind::TimeAndSales,
        ContentKind::Ladder,
    ];

    pub const ADDABLE: [ContentKind; 8] = [
        ContentKind::CandlestickChart,
        ContentKind::FootprintChart,
        ContentKind::ShaderHeatmap,
        ContentKind::Ladder,
        ContentKind::TimeAndSales,
        ContentKind::GexChart,
        ContentKind::ComparisonChart,
        ContentKind::NewsTracker,
    ];
}

impl std::fmt::Display for ContentKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            ContentKind::Starter => "Starter Pane",
            ContentKind::HeatmapChart => "Heatmap Chart (Legacy)",
            ContentKind::ShaderHeatmap => "Heatmap Chart",
            ContentKind::FootprintChart => "Footprint Chart",
            ContentKind::CandlestickChart => "Candlestick Chart",
            ContentKind::ComparisonChart => "Comparison Chart",
            ContentKind::NewsTracker => "News Tracker",
            ContentKind::GexChart => "GEX Options Chart",
            ContentKind::TimeAndSales => "Time&Sales",
            ContentKind::Ladder => "DOM/Ladder",
        };
        write!(f, "{s}")
    }
}

#[derive(Clone, Copy)]
pub struct PaneSetup {
    pub ticker_info: exchange::TickerInfo,
    pub basis: Option<Basis>,
    pub tick_multiplier: Option<TickMultiplier>,
    pub price_step: exchange::unit::PriceStep,
    pub depth_aggr: exchange::adapter::StreamTicksize,
    pub push_freq: exchange::PushFrequency,
}

impl PaneSetup {
    pub fn new(
        content_kind: ContentKind,
        base_ticker: TickerInfo,
        prev_base_ticker: Option<TickerInfo>,
        current_basis: Option<Basis>,
        current_tick_multiplier: Option<TickMultiplier>,
    ) -> Self {
        let exchange = base_ticker.ticker.exchange;

        let is_client_aggr = exchange.is_depth_client_aggr();
        let prev_is_client_aggr = prev_base_ticker
            .map(|ti| ti.ticker.exchange.is_depth_client_aggr())
            .unwrap_or(is_client_aggr);

        let basis =
            match content_kind {
                ContentKind::HeatmapChart | ContentKind::ShaderHeatmap => {
                    let current = current_basis.and_then(|b| match b {
                        Basis::Time(tf) if exchange.supports_heatmap_timeframe(tf) => Some(b),
                        _ => None,
                    });

                    Some(current.unwrap_or_else(|| Basis::default_heatmap_time(Some(base_ticker))))
                }
                ContentKind::Ladder => Some(
                    current_basis.unwrap_or_else(|| Basis::default_heatmap_time(Some(base_ticker))),
                ),
                ContentKind::FootprintChart => {
                    let current = current_basis.and_then(|b| match b {
                        Basis::Time(tf) if exchange.supports_kline_timeframe(tf) => Some(b),
                        Basis::Tick(_) => Some(b),
                        _ => None,
                    });

                    Some(current.unwrap_or_else(|| {
                        Basis::default_kline_time(Some(base_ticker), Timeframe::M5)
                    }))
                }
                ContentKind::CandlestickChart | ContentKind::ComparisonChart => {
                    let current = current_basis.and_then(|b| match b {
                        Basis::Time(tf) if exchange.supports_kline_timeframe(tf) => Some(b),
                        _ => None,
                    });

                    Some(current.unwrap_or_else(|| {
                        Basis::default_kline_time(Some(base_ticker), Timeframe::M15)
                    }))
                }
                ContentKind::Starter
                | ContentKind::TimeAndSales
                | ContentKind::GexChart
                | ContentKind::NewsTracker => None,
            };

        let tick_multiplier = match content_kind {
            ContentKind::HeatmapChart | ContentKind::Ladder | ContentKind::ShaderHeatmap => {
                let tm = if !is_client_aggr && prev_is_client_aggr {
                    TickMultiplier(10)
                } else if let Some(tm) = current_tick_multiplier {
                    tm
                } else if is_client_aggr {
                    TickMultiplier(5)
                } else {
                    TickMultiplier(10)
                };
                Some(tm)
            }
            ContentKind::FootprintChart => {
                Some(current_tick_multiplier.unwrap_or(TickMultiplier(50)))
            }
            ContentKind::CandlestickChart
            | ContentKind::ComparisonChart
            | ContentKind::GexChart
            | ContentKind::NewsTracker
            | ContentKind::TimeAndSales
            | ContentKind::Starter => current_tick_multiplier,
        };

        let price_step = match tick_multiplier {
            Some(tm) => tm.multiply_with_min_tick_step(base_ticker),
            None => base_ticker.min_ticksize.into(),
        };

        let depth_aggr = exchange.stream_ticksize(tick_multiplier, TickMultiplier(50));

        let push_freq = match content_kind {
            ContentKind::HeatmapChart if exchange.is_custom_push_freq() => match basis {
                Some(Basis::Time(tf)) if exchange.supports_heatmap_timeframe(tf) => {
                    exchange::PushFrequency::Custom(tf)
                }
                _ => exchange::PushFrequency::ServerDefault,
            },
            _ => exchange::PushFrequency::ServerDefault,
        };

        Self {
            ticker_info: base_ticker,
            basis,
            tick_multiplier,
            price_step,
            depth_aggr,
            push_freq,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{Ticker, adapter::Exchange};

    #[test]
    fn legacy_gex_pane_without_liquidity_reference_still_loads() {
        let pane: Pane = serde_json::from_str(
            r#"{"GexChart":{"underlying":"Btc","settings":{},"link_group":null}}"#,
        )
        .expect("legacy GEX pane");
        assert!(matches!(
            pane,
            Pane::GexChart {
                liquidity_reference: None,
                ..
            }
        ));
    }

    #[test]
    fn gex_liquidity_reference_round_trips() {
        let reference = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let encoded = serde_json::to_string(&Pane::GexChart {
            underlying: exchange::options::OptionsUnderlying::Btc,
            liquidity_reference: Some(reference),
            unsupported: false,
            settings: Settings::default(),
            link_group: Some(LinkGroup::A),
        })
        .expect("serialize");
        let decoded: Pane = serde_json::from_str(&encoded).expect("deserialize");
        assert!(matches!(
            decoded,
            Pane::GexChart {
                liquidity_reference: Some(value),
                unsupported: false,
                ..
            } if value == reference
        ));
    }

    #[test]
    fn gex_unsupported_flag_defaults_and_round_trips() {
        let legacy: Pane = serde_json::from_str(
            r#"{"GexChart":{"underlying":"Btc","settings":{},"link_group":null}}"#,
        )
        .expect("legacy GEX pane");
        assert!(matches!(
            legacy,
            Pane::GexChart {
                unsupported: false,
                ..
            }
        ));

        let pane = Pane::GexChart {
            underlying: exchange::options::OptionsUnderlying::Btc,
            liquidity_reference: None,
            unsupported: true,
            settings: Settings::default(),
            link_group: None,
        };
        let encoded = serde_json::to_string(&pane).expect("serialize");
        let decoded: Pane = serde_json::from_str(&encoded).expect("deserialize");
        assert!(matches!(
            decoded,
            Pane::GexChart {
                unsupported: true,
                liquidity_reference: None,
                ..
            }
        ));
    }

    #[test]
    fn settings_market_source_defaults_to_workspace() {
        let legacy: Settings = serde_json::from_str("{}").expect("legacy settings");
        assert_eq!(legacy.market_source, MarketSource::Workspace);

        for (source, encoded) in [
            (MarketSource::Workspace, "\"Workspace\""),
            (MarketSource::Independent, "\"Independent\""),
        ] {
            let json = serde_json::to_string(&Settings {
                market_source: source,
                ..Settings::default()
            })
            .expect("serialize");
            assert!(json.contains(encoded));
            let decoded: Settings = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded.market_source, source);
        }
    }

    #[test]
    fn kline_drawings_by_ticker_round_trip_and_omit_when_empty() {
        let ticker =
            exchange::SerTicker::from_parts(Ticker::new("ETHUSDT", Exchange::BinanceLinear));
        let drawing = crate::chart::kline::drawing::Drawing {
            id: 7,
            geometry: crate::chart::kline::drawing::DrawingGeometry::HorizontalLine {
                price: exchange::unit::Price::from_f64(2_000.0),
            },
            style: Default::default(),
            visible: true,
        };
        let make = |drawings_by_ticker| Pane::KlineChart {
            layout: crate::chart::ViewConfig::default(),
            kind: crate::chart::KlineChartKind::Candles,
            drawings: Vec::new(),
            drawings_by_ticker,
            stream_type: vec![crate::stream::PersistStreamKind::Kline {
                ticker: Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                timeframe: exchange::Timeframe::M5,
            }],
            settings: Settings::default(),
            indicators: Vec::new(),
            link_group: None,
        };
        let empty = serde_json::to_value(make(Vec::new())).expect("serialize");
        assert!(empty["KlineChart"].get("drawings_by_ticker").is_none());

        let pane = make(vec![(ticker.clone(), vec![drawing.clone()])]);
        let decoded: Pane =
            serde_json::from_value(serde_json::to_value(&pane).expect("serialize pane"))
                .expect("deserialize pane");
        assert!(matches!(
            decoded,
            Pane::KlineChart {
                drawings_by_ticker,
                ..
            } if drawings_by_ticker == vec![(ticker, vec![drawing])]
        ));
    }
}
