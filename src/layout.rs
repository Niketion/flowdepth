use crate::modal::layout_manager::LayoutManager;
use crate::screen::dashboard::{Dashboard, pane};
use data::{
    UserTimezone,
    layout::{WindowSpec, pane::Axis},
};

use iced::widget::pane_grid::{self, Configuration};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::vec;
use uuid::Uuid;

pub mod presets;

pub struct Layout {
    pub id: LayoutId,
    pub market: Option<exchange::Ticker>,
    pub template_source: Option<data::layout::WorkspaceTemplateId>,
    pub dashboard: Dashboard,
}

#[derive(Debug, Clone)]
pub struct LayoutId {
    pub unique: Uuid,
    pub name: String,
}

const TEMPLATE_FORMAT: &str = "flowsurface-dashboard-template";
const TEMPLATE_VERSION: u32 = 1;
const MAX_TEMPLATE_BYTES: usize = 5 * 1024 * 1024;
const MAX_TEMPLATE_PANES: usize = 128;
const MAX_TEMPLATE_DEPTH: usize = 32;

#[derive(Serialize, Deserialize)]
struct TemplateFile {
    format: String,
    version: u32,
    layout: data::Layout,
}

pub struct SavedState {
    pub layout_manager: LayoutManager,
    pub main_window: Option<WindowSpec>,
    pub scale_factor: data::ScaleFactor,
    pub timezone: data::UserTimezone,
    pub sidebar: data::Sidebar,
    pub theme: data::Theme,
    pub audio_cfg: data::AudioStream,
    pub volume_size_unit: exchange::SizeUnit,
    pub network: data::Network,
    pub debug_terminal_enabled: bool,
    pub cache_market_metadata: bool,
    pub automatic_update_checks: bool,
    pub dismissed_update_version: Option<String>,
    pub auto_save_workspaces: bool,
    pub restore_last_workspace: bool,
    pub favorite_drawing_tools: Vec<data::chart::kline::drawing::DrawingTool>,
    pub motion_preference: Option<data::MotionPreference>,
}

pub enum SavedStateLoadOutcome {
    Loaded(SavedState),
    Migrated {
        state: SavedState,
        from_version: u32,
        to_version: u32,
        backup_path: Option<PathBuf>,
    },
    Recovered {
        state: SavedState,
        warnings: Vec<String>,
        backup_path: Option<PathBuf>,
    },
    Corrupt {
        error: String,
        original_path: PathBuf,
        backup_path: Option<PathBuf>,
    },
    MissingDefault(SavedState),
}

impl SavedState {
    pub fn window(&self) -> (iced::window::Position, iced::Size) {
        let position = self.main_window.map(|w| w.position()).map_or(
            iced::window::Position::Centered,
            iced::window::Position::Specific,
        );
        let size = self
            .main_window
            .map_or_else(crate::window::default_size, |w| w.size());

        (position, size)
    }
}

impl Default for SavedState {
    fn default() -> Self {
        SavedState {
            layout_manager: LayoutManager::new(),
            main_window: None,
            scale_factor: data::ScaleFactor::default(),
            timezone: UserTimezone::default(),
            sidebar: data::Sidebar::default(),
            theme: data::Theme::default(),
            audio_cfg: data::AudioStream::default(),
            volume_size_unit: exchange::SizeUnit::default(),
            network: data::Network::default(),
            debug_terminal_enabled: false,
            cache_market_metadata: false,
            automatic_update_checks: true,
            dismissed_update_version: None,
            auto_save_workspaces: true,
            restore_last_workspace: true,
            favorite_drawing_tools: Vec::new(),
            motion_preference: None,
        }
    }
}

pub fn dashboard_from_data(dashboard: data::Dashboard, layout_id: Uuid) -> Dashboard {
    let popout_windows = dashboard
        .popout
        .into_iter()
        .map(|(pane, spec)| (configuration(pane), spec))
        .collect();
    Dashboard::from_config(configuration(dashboard.pane), popout_windows, layout_id)
}

/// Retarget workspace-following panes to `market` without carrying market data
/// or drawings from the source market. Independent panes stay untouched.
/// Returns whether any workspace-following GEX pane is unsupported for `market`.
#[cfg(test)]
pub fn retarget_dashboard(dashboard: &mut data::Dashboard, market: exchange::TickerInfo) -> bool {
    use data::layout::pane::{ContentKind, MarketSource, PaneSetup};
    use exchange::options::{OptionsUnderlying, resolve_gex_source};

    fn retarget_pane(pane: &mut data::Pane, market: exchange::TickerInfo) -> bool {
        if let data::Pane::Split { a, b, .. } = pane {
            let a_unsupported = retarget_pane(a, market);
            let b_unsupported = retarget_pane(b, market);
            return a_unsupported || b_unsupported;
        }

        let follows_workspace = match pane {
            data::Pane::HeatmapChart { settings, .. }
            | data::Pane::ShaderHeatmap { settings, .. }
            | data::Pane::KlineChart { settings, .. }
            | data::Pane::GexChart { settings, .. }
            | data::Pane::ComparisonChart { settings, .. }
            | data::Pane::TimeAndSales { settings, .. }
            | data::Pane::Ladder { settings, .. } => {
                settings.market_source == MarketSource::Workspace
            }
            data::Pane::NewsTracker { config } => config.market_source == MarketSource::Workspace,
            data::Pane::Starter { .. } | data::Pane::Split { .. } => false,
        };
        if !follows_workspace {
            return false;
        }

        match pane {
            data::Pane::Starter { .. } | data::Pane::Split { .. } => return false,
            data::Pane::NewsTracker { config } => {
                let (symbol, _) = market.ticker.display_symbol_and_type();
                config.workspace_asset = Some(data::news::normalize_asset(&symbol));
                return false;
            }
            data::Pane::GexChart {
                underlying,
                liquidity_reference,
                unsupported,
                ..
            } => {
                if let Some(source) = resolve_gex_source(market.ticker) {
                    *underlying = source.source_underlying();
                    *liquidity_reference = Some(market);
                    *unsupported = false;
                    return false;
                }
                *underlying = OptionsUnderlying::Btc;
                *liquidity_reference = None;
                *unsupported = true;
                return true;
            }
            data::Pane::ComparisonChart {
                stream_type,
                settings,
                ..
            } => {
                retarget_comparison(stream_type, settings, market);
                return false;
            }
            _ => {}
        }

        let content_kind = match pane {
            data::Pane::HeatmapChart { .. } => ContentKind::HeatmapChart,
            data::Pane::ShaderHeatmap { .. } => ContentKind::ShaderHeatmap,
            data::Pane::KlineChart {
                kind: data::chart::KlineChartKind::Footprint { .. },
                ..
            } => ContentKind::FootprintChart,
            data::Pane::KlineChart { .. } => ContentKind::CandlestickChart,
            data::Pane::TimeAndSales { .. } => ContentKind::TimeAndSales,
            data::Pane::Ladder { .. } => ContentKind::Ladder,
            _ => return false,
        };
        let (streams, settings) = match pane {
            data::Pane::KlineChart {
                stream_type,
                drawings,
                drawings_by_ticker,
                settings,
                ..
            } => {
                drawings.clear();
                drawings_by_ticker.clear();
                (stream_type, settings)
            }
            data::Pane::HeatmapChart {
                stream_type,
                settings,
                ..
            }
            | data::Pane::ShaderHeatmap {
                stream_type,
                settings,
                ..
            }
            | data::Pane::TimeAndSales {
                stream_type,
                settings,
                ..
            }
            | data::Pane::Ladder {
                stream_type,
                settings,
                ..
            } => (stream_type, settings),
            _ => return false,
        };
        let previous_exchange = streams.first().map(|stream| stream_ticker(stream).exchange);
        let tick_multiplier = if previous_exchange
            .is_some_and(|exchange| exchange.is_depth_client_aggr())
            && !market.exchange().is_depth_client_aggr()
            && matches!(
                content_kind,
                ContentKind::HeatmapChart | ContentKind::ShaderHeatmap | ContentKind::Ladder
            ) {
            Some(exchange::TickMultiplier(10))
        } else {
            settings.tick_multiply
        };
        let setup = PaneSetup::new(
            content_kind,
            market,
            None,
            settings.selected_basis,
            tick_multiplier,
        );
        if previous_exchange.is_some_and(|exchange| exchange != market.exchange()) {
            settings.selected_basis = setup.basis;
            settings.tick_multiply = setup.tick_multiplier;
        }
        let mut retargeted = Vec::with_capacity(streams.len());
        for mut stream in std::mem::take(streams) {
            match &mut stream {
                data::stream::PersistStreamKind::Kline { ticker, timeframe } => {
                    *ticker = market.ticker;
                    if !market.exchange().supports_kline_timeframe(*timeframe) {
                        let basis = setup.basis.unwrap_or_else(|| {
                            data::chart::Basis::default_kline_time(Some(market), *timeframe)
                        });
                        if let data::chart::Basis::Time(supported) = basis {
                            *timeframe = supported;
                        }
                    }
                }
                data::stream::PersistStreamKind::Trades { ticker } => *ticker = market.ticker,
                data::stream::PersistStreamKind::Depth(depth)
                | data::stream::PersistStreamKind::DepthAndTrades(depth) => {
                    if depth.ticker.exchange != market.exchange() {
                        depth.depth_aggr = setup.depth_aggr;
                        depth.push_freq = setup.push_freq;
                    }
                    depth.ticker = market.ticker;
                }
            }
            if !retargeted.contains(&stream) {
                retargeted.push(stream);
            }
        }
        *streams = retargeted;
        false
    }

    let mut unsupported_gex = retarget_pane(&mut dashboard.pane, market);
    for (pane, _) in &mut dashboard.popout {
        unsupported_gex |= retarget_pane(pane, market);
    }
    unsupported_gex
}

#[cfg(test)]
fn retarget_comparison(
    stream_type: &mut Vec<data::stream::PersistStreamKind>,
    settings: &mut data::layout::pane::Settings,
    market: exchange::TickerInfo,
) {
    use data::layout::pane::{ContentKind, PaneSetup, VisualConfig};

    let Some(old_primary) = stream_type.first().map(stream_ticker) else {
        return;
    };
    let target = market.ticker;
    if old_primary == target {
        return;
    }

    let target_is_secondary = stream_type
        .iter()
        .any(|stream| stream_ticker(stream) == target);
    let previous_exchange = old_primary.exchange;

    for stream in stream_type.iter_mut() {
        match stream {
            data::stream::PersistStreamKind::Kline { ticker, timeframe } => {
                if *ticker == old_primary {
                    *ticker = target;
                } else if target_is_secondary && *ticker == target {
                    *ticker = old_primary;
                }
                if *ticker == target && !market.exchange().supports_kline_timeframe(*timeframe) {
                    let basis = data::chart::Basis::default_kline_time(Some(market), *timeframe);
                    if let data::chart::Basis::Time(supported) = basis {
                        *timeframe = supported;
                    }
                }
            }
            data::stream::PersistStreamKind::Trades { ticker } => {
                if *ticker == old_primary {
                    *ticker = target;
                } else if target_is_secondary && *ticker == target {
                    *ticker = old_primary;
                }
            }
            data::stream::PersistStreamKind::Depth(depth)
            | data::stream::PersistStreamKind::DepthAndTrades(depth) => {
                if depth.ticker == old_primary {
                    depth.ticker = target;
                } else if target_is_secondary && depth.ticker == target {
                    depth.ticker = old_primary;
                }
            }
        }
    }
    let mut retargeted = Vec::with_capacity(stream_type.len());
    for stream in std::mem::take(stream_type) {
        if !retargeted.contains(&stream) {
            retargeted.push(stream);
        }
    }
    *stream_type = retargeted;

    let setup = PaneSetup::new(
        ContentKind::ComparisonChart,
        market,
        None,
        settings.selected_basis,
        settings.tick_multiply,
    );
    if previous_exchange != market.exchange() {
        settings.selected_basis = setup.basis;
        settings.tick_multiply = setup.tick_multiplier;
    }

    if let Some(VisualConfig::Comparison(config)) = &mut settings.visual_config {
        let old_ser = exchange::SerTicker::from_parts(old_primary);
        let target_ser = exchange::SerTicker::from_parts(target);
        for (key, _) in &mut config.colors {
            if *key == old_ser {
                *key = target_ser.clone();
            } else if target_is_secondary && *key == target_ser {
                *key = old_ser.clone();
            }
        }
        config
            .names
            .retain(|(key, _)| *key != old_ser && !(target_is_secondary && *key == target_ser));

        let mut seen_colors = Vec::new();
        config.colors.retain(|(key, _)| {
            if seen_colors.contains(key) {
                false
            } else {
                seen_colors.push(key.clone());
                true
            }
        });
        let mut seen_names = Vec::new();
        config.names.retain(|(key, _)| {
            if seen_names.contains(key) {
                false
            } else {
                seen_names.push(key.clone());
                true
            }
        });
    }
}

fn stream_ticker(stream: &data::stream::PersistStreamKind) -> exchange::Ticker {
    match stream {
        data::stream::PersistStreamKind::Kline { ticker, .. }
        | data::stream::PersistStreamKind::Trades { ticker } => *ticker,
        data::stream::PersistStreamKind::Depth(depth)
        | data::stream::PersistStreamKind::DepthAndTrades(depth) => depth.ticker,
    }
}

pub fn export_template(layout: &Layout) -> Result<Vec<u8>, String> {
    let file = TemplateFile {
        format: TEMPLATE_FORMAT.to_string(),
        version: TEMPLATE_VERSION,
        layout: data::Layout {
            id: None,
            name: layout.id.name.clone(),
            market: layout.market.map(exchange::SerTicker::from_parts),
            template_source: layout.template_source,
            dashboard: data::Dashboard::from(&layout.dashboard),
        },
    };
    serde_json::to_vec_pretty(&file).map_err(|error| format!("Could not encode template: {error}"))
}

pub fn import_template(bytes: &[u8]) -> Result<data::Layout, String> {
    if bytes.is_empty() {
        return Err("Template file is empty".to_string());
    }
    if bytes.len() > MAX_TEMPLATE_BYTES {
        return Err("Template file is too large".to_string());
    }

    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("Template is corrupt or not valid JSON: {error}"))?;
    validate_raw_template(&value)?;
    let file: TemplateFile =
        serde_json::from_value(value).map_err(|error| format!("Template is corrupt: {error}"))?;
    if file.format != TEMPLATE_FORMAT {
        return Err("File is not a Flowdepth dashboard template".to_string());
    }
    if file.version != TEMPLATE_VERSION {
        return Err(format!(
            "Unsupported template version {} (expected {})",
            file.version, TEMPLATE_VERSION
        ));
    }
    validate_template_layout(&file.layout)?;
    let mut layout = file.layout;
    data::migrate_legacy_workspace_market_context(&mut layout);
    Ok(layout)
}

fn validate_raw_template(value: &serde_json::Value) -> Result<(), String> {
    let layout = value
        .get("layout")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "Template is missing its layout".to_string())?;
    if !layout.get("name").is_some_and(serde_json::Value::is_string) {
        return Err("Template has an invalid name".to_string());
    }
    let dashboard = layout
        .get("dashboard")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "Template is missing its dashboard".to_string())?;
    let pane = dashboard
        .get("pane")
        .ok_or_else(|| "Template is missing its pane tree".to_string())?;
    serde_json::from_value::<data::Pane>(pane.clone())
        .map_err(|error| format!("Template pane data is corrupt: {error}"))?;

    let popouts = dashboard
        .get("popout")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Template has an invalid popout list".to_string())?;
    for entry in popouts {
        let pair = entry
            .as_array()
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| "Template contains a corrupt popout entry".to_string())?;
        serde_json::from_value::<data::Pane>(pair[0].clone())
            .map_err(|error| format!("Template popout pane is corrupt: {error}"))?;
        serde_json::from_value::<WindowSpec>(pair[1].clone())
            .map_err(|error| format!("Template popout window is corrupt: {error}"))?;
    }
    Ok(())
}

fn validate_template_layout(layout: &data::Layout) -> Result<(), String> {
    if layout.name.trim().is_empty() {
        return Err("Template name is empty".to_string());
    }
    let mut panes = 0;
    validate_template_pane(&layout.dashboard.pane, 0, &mut panes)?;
    for (pane, spec) in &layout.dashboard.popout {
        if !spec.width.is_finite()
            || !spec.height.is_finite()
            || !spec.pos_x.is_finite()
            || !spec.pos_y.is_finite()
            || spec.width <= 0.0
            || spec.height <= 0.0
        {
            return Err("Template contains an invalid popout window".to_string());
        }
        validate_template_pane(pane, 0, &mut panes)?;
    }
    Ok(())
}

fn validate_template_pane(
    pane: &data::Pane,
    depth: usize,
    panes: &mut usize,
) -> Result<(), String> {
    if depth > MAX_TEMPLATE_DEPTH {
        return Err("Template pane tree is too deeply nested".to_string());
    }
    *panes += 1;
    if *panes > MAX_TEMPLATE_PANES {
        return Err("Template contains too many panes".to_string());
    }
    if let data::Pane::Split { ratio, a, b, .. } = pane {
        if !ratio.is_finite() || !(0.05..=0.95).contains(ratio) {
            return Err("Template contains an invalid pane split ratio".to_string());
        }
        validate_template_pane(a, depth + 1, panes)?;
        validate_template_pane(b, depth + 1, panes)?;
    }
    Ok(())
}

impl From<&pane::State> for data::Pane {
    fn from(pane: &pane::State) -> Self {
        let streams = pane.streams.clone().into_waiting();

        match &pane.content {
            pane::Content::News(news) => data::Pane::NewsTracker {
                config: news.config.clone(),
            },
            pane::Content::Starter => data::Pane::Starter { link_group: None },
            pane::Content::Heatmap {
                chart,
                indicators,
                studies,
                layout,
                ..
            } => {
                let mut settings = pane.settings.clone();
                if let Some(data::layout::pane::VisualConfig::Heatmap(config)) =
                    &mut settings.visual_config
                {
                    config.iceberg_detector.enabled = indicators
                        .contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection);
                }
                data::Pane::HeatmapChart {
                    layout: chart.as_ref().map_or(layout.clone(), |c| c.chart_layout()),
                    stream_type: streams,
                    settings,
                    indicators: indicators.clone(),
                    studies: chart
                        .as_ref()
                        .map_or(studies.clone(), |c| c.studies.clone()),
                    link_group: None,
                }
            }
            pane::Content::ShaderHeatmap {
                indicators,
                studies,
                ..
            } => {
                let mut settings = pane.settings.clone();
                if let Some(data::layout::pane::VisualConfig::Heatmap(config)) =
                    &mut settings.visual_config
                {
                    config.iceberg_detector.enabled = indicators
                        .contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection);
                }
                data::Pane::ShaderHeatmap {
                    stream_type: streams,
                    studies: studies.clone(),
                    indicators: indicators.clone(),
                    settings,
                    link_group: None,
                }
            }
            pane::Content::Kline {
                chart,
                indicators,
                kind,
                layout,
                drawings,
                drawings_by_ticker,
            } => {
                let active_drawings = match chart.as_ref() {
                    Some(chart) if matches!(chart.kind(), data::chart::KlineChartKind::Candles) => {
                        chart.drawings()
                    }
                    _ => drawings.clone(),
                };
                let active_ticker = chart
                    .as_ref()
                    .map(|chart| chart.ticker_info().ticker)
                    .or_else(|| streams.first().map(stream_ticker));
                let mut drawings_by_ticker: Vec<_> = drawings_by_ticker
                    .iter()
                    .filter(|(ticker, _)| Some(**ticker) != active_ticker)
                    .map(|(ticker, drawings)| {
                        (exchange::SerTicker::from_parts(*ticker), drawings.clone())
                    })
                    .collect();
                drawings_by_ticker.sort_by_key(|(ticker, _)| ticker.to_string());
                data::Pane::KlineChart {
                    layout: chart.as_ref().map_or(layout.clone(), |c| c.chart_layout()),
                    kind: kind.clone(),
                    drawings: active_drawings,
                    drawings_by_ticker,
                    stream_type: streams,
                    settings: pane.settings.clone(),
                    indicators: indicators.clone(),
                    link_group: None,
                }
            }
            pane::Content::Gex {
                chart,
                underlying,
                liquidity_reference,
                unsupported,
                ..
            } => {
                let settings = data::layout::pane::Settings {
                    visual_config: chart
                        .as_ref()
                        .map(|chart| data::layout::pane::VisualConfig::Gex(*chart.config())),
                    ..pane.settings.clone()
                };
                data::Pane::GexChart {
                    underlying: *underlying,
                    liquidity_reference: chart
                        .as_ref()
                        .and_then(crate::chart::gex::GexChart::liquidity_reference)
                        .or(*liquidity_reference),
                    unsupported: *unsupported,
                    settings,
                    link_group: None,
                }
            }
            pane::Content::TimeAndSales(_) => data::Pane::TimeAndSales {
                stream_type: streams,
                settings: pane.settings.clone(),
                link_group: None,
            },
            pane::Content::Ladder(_) => data::Pane::Ladder {
                stream_type: streams,
                settings: pane.settings.clone(),
                link_group: None,
            },
            pane::Content::Comparison(chart) => {
                let settings = data::layout::pane::Settings {
                    visual_config: chart.as_ref().map(|c| {
                        data::layout::pane::VisualConfig::Comparison(c.serializable_config())
                    }),
                    ..pane.settings.clone()
                };

                data::Pane::ComparisonChart {
                    stream_type: streams,
                    settings,
                    link_group: None,
                }
            }
        }
    }
}

pub fn configuration(pane: data::Pane) -> Configuration<pane::State> {
    match pane {
        data::Pane::Split { axis, ratio, a, b } => Configuration::Split {
            axis: match axis {
                Axis::Horizontal => pane_grid::Axis::Horizontal,
                Axis::Vertical => pane_grid::Axis::Vertical,
            },
            ratio,
            a: Box::new(configuration(*a)),
            b: Box::new(configuration(*b)),
        },
        data::Pane::NewsTracker { config } => Configuration::Pane(pane::State::from_config(
            pane::Content::News(crate::chart::news::NewsTracker::new(config)),
            vec![],
            data::layout::pane::Settings::default(),
        )),
        data::Pane::Starter { .. } => Configuration::Pane(pane::State::from_config(
            pane::Content::Starter,
            vec![],
            data::layout::pane::Settings::default(),
        )),
        data::Pane::ShaderHeatmap {
            stream_type,
            settings,
            mut indicators,
            studies,
            link_group: _,
        } => {
            if let Some(data::layout::pane::VisualConfig::Heatmap(config)) = &settings.visual_config
                && config.iceberg_detector.enabled
                && !indicators.contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection)
            {
                indicators.push(data::chart::indicator::HeatmapIndicator::IcebergDetection);
            }
            let content = pane::Content::ShaderHeatmap {
                chart: None,
                indicators: indicators.clone(),
                studies,
            };

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::HeatmapChart {
            layout,
            studies,
            stream_type,
            settings,
            mut indicators,
            link_group: _,
        } => {
            if let Some(data::layout::pane::VisualConfig::Heatmap(config)) = &settings.visual_config
                && config.iceberg_detector.enabled
                && !indicators.contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection)
            {
                indicators.push(data::chart::indicator::HeatmapIndicator::IcebergDetection);
            }
            let content = pane::Content::Heatmap {
                chart: None,
                indicators: indicators.clone(),
                layout,
                studies,
            };

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::KlineChart {
            layout,
            kind,
            drawings,
            drawings_by_ticker,
            stream_type,
            settings,
            indicators,
            link_group: _,
        } => {
            let drawings_by_ticker: rustc_hash::FxHashMap<_, _> = drawings_by_ticker
                .into_iter()
                .map(|(ticker, drawings)| (ticker.ticker, drawings))
                .collect();
            let content = pane::Content::Kline {
                chart: None,
                indicators: indicators.clone(),
                layout,
                kind,
                drawings,
                drawings_by_ticker,
            };

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::GexChart {
            underlying,
            liquidity_reference,
            unsupported,
            settings,
            link_group: _,
        } => {
            let config = settings
                .visual_config
                .as_ref()
                .and_then(data::layout::pane::VisualConfig::gex);
            let content = pane::Content::Gex {
                chart: (!unsupported).then(|| {
                    crate::chart::gex::GexChart::new(underlying, config, liquidity_reference)
                }),
                underlying,
                liquidity_reference,
                liquidity_reference_source: liquidity_reference
                    .map(|_| pane::GexLiquidityReferenceSource::Persisted),
                unsupported,
            };
            Configuration::Pane(pane::State::from_config(content, vec![], settings))
        }
        data::Pane::ComparisonChart {
            stream_type,
            settings,
            link_group: _,
        } => {
            let content = pane::Content::Comparison(None);

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::TimeAndSales {
            stream_type,
            settings,
            link_group: _,
        } => {
            let content = pane::Content::TimeAndSales(None);

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::Ladder {
            stream_type,
            settings,
            link_group: _,
        } => {
            let content = pane::Content::Ladder(None);

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
    }
}

pub fn load_saved_state() -> SavedStateLoadOutcome {
    match data::load_saved_state_file() {
        data::StateLoadOutcome::Loaded(state) => {
            SavedStateLoadOutcome::Loaded(saved_state_from_config(state))
        }
        data::StateLoadOutcome::Migrated {
            state,
            from_version,
            to_version,
            backup_path,
        } => SavedStateLoadOutcome::Migrated {
            state: saved_state_from_config(state),
            from_version,
            to_version,
            backup_path,
        },
        data::StateLoadOutcome::Recovered {
            state,
            warnings,
            backup_path,
        } => SavedStateLoadOutcome::Recovered {
            state: saved_state_from_config(state),
            warnings,
            backup_path,
        },
        data::StateLoadOutcome::Corrupt {
            error,
            original_path,
            backup_path,
        } => {
            log::error!("SAVED_STATE Corrupt | action=await_user_confirmation error={error}");
            SavedStateLoadOutcome::Corrupt {
                error,
                original_path,
                backup_path,
            }
        }
        data::StateLoadOutcome::MissingDefault(state) => {
            SavedStateLoadOutcome::MissingDefault(saved_state_from_config(state))
        }
    }
}

pub(crate) fn saved_state_from_config(state: data::State) -> SavedState {
    let restore_last_workspace = state.restore_last_workspace;
    let mut layouts = Vec::with_capacity(state.layout_manager.layouts.len());

    for layout in &state.layout_manager.layouts {
        let popout_windows = layout
            .dashboard
            .popout
            .iter()
            .map(|(pane, window_spec)| (configuration(pane.clone()), *window_spec))
            .collect();
        let layout_id = layout
            .id
            .as_deref()
            .and_then(|id| Uuid::parse_str(id).ok())
            .unwrap_or_else(Uuid::new_v4);
        let dashboard = Dashboard::from_config(
            configuration(layout.dashboard.pane.clone()),
            popout_windows,
            layout_id,
        );
        layouts.push(Layout {
            id: LayoutId {
                unique: layout_id,
                name: layout.name.clone(),
            },
            market: layout.market.as_ref().map(|ticker| ticker.ticker),
            template_source: layout.template_source,
            dashboard,
        });
    }

    let layout_manager = if layouts.is_empty() {
        log::error!("Saved state contained no layouts. Starting with a default layout.");
        LayoutManager::new()
    } else {
        let active_layout = if restore_last_workspace {
            state
                .layout_manager
                .active_layout
                .as_ref()
                .and_then(|target_name| {
                    layouts
                        .iter()
                        .find(|layout| layout.id.name == *target_name)
                        .map(|layout| layout.id.clone())
                })
        } else {
            None
        };
        LayoutManager::from_config(layouts, active_layout)
    };

    let mut network = state.network.clone();
    if network.server_auth_token.is_none()
        && let Some(ref url) = network.server_url
    {
        network.server_auth_token = data::config::auth::load_server_token(url);
    }
    if network.quantwheel_session_cookie.is_none() {
        network.quantwheel_session_cookie = data::config::auth::load_quantwheel_session();
    }

    crate::connector::fetcher::set_trade_fetch_mode(network.trade_fetch_mode.clone());
    exchange::unit::qty::set_preferred_currency(state.size_in_quote_ccy);

    if let Some(proxy) = network.proxy.as_mut()
        && proxy.auth().is_none()
        && let Some(auth) = data::config::auth::load_proxy_auth(proxy)
    {
        proxy.set_auth(Some(auth));
    }

    SavedState {
        theme: state.selected_theme,

        layout_manager,
        main_window: state.main_window,
        timezone: state.timezone,
        sidebar: state.sidebar,
        scale_factor: state.scale_factor,
        audio_cfg: state.audio_cfg,
        volume_size_unit: state.size_in_quote_ccy,
        network,
        debug_terminal_enabled: state.debug_terminal_enabled,
        cache_market_metadata: state.cache_market_metadata,
        automatic_update_checks: state.automatic_update_checks,
        dismissed_update_version: state.dismissed_update_version,
        auto_save_workspaces: state.auto_save_workspaces,
        restore_last_workspace: state.restore_last_workspace,
        favorite_drawing_tools: state.favorite_drawing_tools,
        motion_preference: state.motion_preference,
    }
}

/// Resolves the workspace selected at startup from the persisted active workspace
/// and the restore preference. When restore is off, the first saved workspace wins.
pub(crate) fn resolve_startup_active_layout(
    layout_manager: &LayoutManager,
    restore_last_workspace: bool,
) -> Option<LayoutId> {
    layout_manager
        .active_layout_id()
        .filter(|_| restore_last_workspace)
        .or_else(|| layout_manager.layouts.first().map(|layout| &layout.id))
        .cloned()
}

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    fn template_round_trip_preserves_name_and_dashboard() {
        let id = Uuid::new_v4();
        let layout = Layout {
            id: LayoutId {
                unique: id,
                name: "Scalping".to_string(),
            },
            market: None,
            template_source: None,
            dashboard: Dashboard::empty(id),
        };

        let encoded = export_template(&layout).expect("export template");
        let imported = import_template(&encoded).expect("import template");

        assert_eq!(imported.name, "Scalping");
        assert!(imported.id.is_none());
        assert!(imported.market.is_none());
        assert!(imported.template_source.is_none());
        assert!(matches!(
            imported.dashboard.pane,
            data::Pane::Starter { .. }
        ));
    }

    #[test]
    fn template_round_trip_preserves_market_context_and_source() {
        let id = Uuid::new_v4();
        let btc = exchange::TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let layout = Layout {
            id: LayoutId {
                unique: id,
                name: "Options".to_string(),
            },
            market: Some(btc.ticker),
            template_source: Some(data::layout::WorkspaceTemplateId::OptionsIntelligence),
            dashboard: Dashboard::empty(id),
        };

        let encoded = export_template(&layout).expect("export template");
        let imported = import_template(&encoded).expect("import template");

        assert_eq!(
            imported.market,
            Some(exchange::SerTicker::from_parts(btc.ticker))
        );
        assert_eq!(
            imported.template_source,
            Some(data::layout::WorkspaceTemplateId::OptionsIntelligence)
        );
        assert!(imported.id.is_none());
    }

    #[test]
    fn legacy_template_without_market_context_imports_with_defaults() {
        let legacy = br#"{
            "format": "flowsurface-dashboard-template",
            "version": 1,
            "layout": {
                "name": "Legacy",
                "dashboard": { "pane": { "Starter": { "layout": { "splits": [], "autoscale": null } } }, "popout": [] }
            }
        }"#;
        let imported = import_template(legacy).expect("import legacy template");
        assert_eq!(imported.name, "Legacy");
        assert!(imported.id.is_none());
        assert!(imported.market.is_none());
        assert!(imported.template_source.is_none());
    }

    #[test]
    fn corrupt_template_pane_is_rejected_instead_of_defaulted() {
        let id = Uuid::new_v4();
        let layout = Layout {
            id: LayoutId {
                unique: id,
                name: "Broken".to_string(),
            },
            market: None,
            template_source: None,
            dashboard: Dashboard::empty(id),
        };
        let encoded = export_template(&layout).expect("export template");
        let mut value: serde_json::Value =
            serde_json::from_slice(&encoded).expect("decode exported template");
        value["layout"]["dashboard"]["pane"] = serde_json::json!({ "UnknownPane": {} });

        let corrupt = serde_json::to_vec(&value).expect("encode corrupt fixture");
        assert!(import_template(&corrupt).is_err());
    }

    #[test]
    fn unrelated_json_is_not_accepted_as_a_template() {
        assert!(import_template(br#"{"name":"not a template"}"#).is_err());
    }
}

#[cfg(test)]
mod market_layout_tests {
    use super::*;
    use data::chart::{
        Basis, ViewConfig,
        kline::drawing::{Drawing, DrawingGeometry},
    };
    use data::layout::pane::{LinkGroup, MarketSource, Settings, VisualConfig};
    use data::stream::{PersistDepth, PersistStreamKind};
    use exchange::options::OptionsUnderlying;
    use exchange::{Ticker, TickerInfo, Timeframe, adapter::Exchange};

    fn market(symbol: &str) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    fn streams(ticker: Ticker) -> Vec<PersistStreamKind> {
        vec![
            PersistStreamKind::Kline {
                ticker,
                timeframe: Timeframe::M5,
            },
            PersistStreamKind::Trades { ticker },
            PersistStreamKind::Depth(PersistDepth {
                ticker,
                depth_aggr: exchange::adapter::StreamTicksize::Client,
                push_freq: exchange::PushFrequency::ServerDefault,
            }),
        ]
    }

    fn split(a: data::Pane, b: data::Pane) -> data::Pane {
        data::Pane::Split {
            axis: Axis::Vertical,
            ratio: 0.35,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    fn gex(underlying: OptionsUnderlying, reference: Option<TickerInfo>) -> data::Pane {
        data::Pane::GexChart {
            underlying,
            liquidity_reference: reference,
            unsupported: false,
            settings: Settings::default(),
            link_group: Some(LinkGroup::A),
        }
    }

    fn independent(mut settings: Settings) -> Settings {
        settings.market_source = MarketSource::Independent;
        settings
    }

    #[test]
    fn market_layout_retargets_all_streams_and_preserves_layout_and_settings() {
        let btc = market("BTCUSDT");
        let sol = market("SOLUSDT");
        let settings = Settings {
            selected_basis: Some(Basis::Time(Timeframe::M5)),
            tick_multiply: Some(exchange::TickMultiplier(10)),
            ..Settings::default()
        };
        let kline = data::Pane::KlineChart {
            layout: ViewConfig {
                splits: vec![0.7],
                ..ViewConfig::default()
            },
            kind: data::chart::KlineChartKind::Candles,
            drawings: vec![Drawing {
                id: 1,
                geometry: DrawingGeometry::HorizontalLine {
                    price: exchange::unit::Price::from_f64(60_000.0),
                },
                style: Default::default(),
                visible: true,
            }],
            drawings_by_ticker: vec![(
                exchange::SerTicker::from_parts(btc.ticker),
                vec![Drawing {
                    id: 2,
                    geometry: DrawingGeometry::VerticalLine {
                        x: data::chart::kline::drawing::DrawingX::Time(exchange::UnixMs::new(
                            1_000,
                        )),
                    },
                    style: Default::default(),
                    visible: true,
                }],
            )],
            stream_type: streams(btc.ticker),
            settings: settings.clone(),
            indicators: vec![data::chart::indicator::KlineIndicator::Volume],
            link_group: Some(LinkGroup::A),
        };
        let source = data::Dashboard {
            pane: split(
                kline,
                split(
                    data::Pane::ShaderHeatmap {
                        studies: vec![],
                        stream_type: streams(btc.ticker),
                        settings: settings.clone(),
                        indicators: vec![],
                        link_group: Some(LinkGroup::A),
                    },
                    split(
                        data::Pane::Ladder {
                            stream_type: streams(btc.ticker),
                            settings: settings.clone(),
                            link_group: None,
                        },
                        split(
                            data::Pane::TimeAndSales {
                                stream_type: streams(btc.ticker),
                                settings: settings.clone(),
                                link_group: None,
                            },
                            gex(OptionsUnderlying::Btc, Some(btc)),
                        ),
                    ),
                ),
            ),
            popout: vec![(
                data::Pane::HeatmapChart {
                    layout: ViewConfig::default(),
                    studies: vec![],
                    stream_type: streams(btc.ticker),
                    settings,
                    indicators: vec![],
                    link_group: Some(LinkGroup::B),
                },
                WindowSpec {
                    width: 900.0,
                    ..WindowSpec::default()
                },
            )],
        };
        let original = serde_json::to_value(&source).unwrap();
        let mut copied = source.clone();
        assert!(!retarget_dashboard(&mut copied, sol));
        let actual = serde_json::to_value(&copied).unwrap();
        let mut expected = original.clone();
        fn replace(value: &mut serde_json::Value, ticker: &serde_json::Value) {
            match value {
                serde_json::Value::Object(object) => {
                    for (key, value) in object {
                        if key == "ticker" {
                            *value = ticker.clone();
                        } else if key == "drawings" || key == "drawings_by_ticker" {
                            *value = serde_json::json!([]);
                        } else if key == "GexChart" {
                            value["underlying"] = serde_json::json!("Sol");
                            value["liquidity_reference"] =
                                serde_json::to_value(market("SOLUSDT")).unwrap();
                        } else if key != "liquidity_reference" {
                            replace(value, ticker);
                        }
                    }
                }
                serde_json::Value::Array(values) => {
                    for value in values {
                        replace(value, ticker);
                    }
                }
                _ => {}
            }
        }
        replace(&mut expected, &serde_json::to_value(sol.ticker).unwrap());
        fn strip_empty_drawings_by_ticker(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::Object(object) => {
                    if object
                        .get("drawings_by_ticker")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(Vec::is_empty)
                    {
                        object.remove("drawings_by_ticker");
                    }
                    for value in object.values_mut() {
                        strip_empty_drawings_by_ticker(value);
                    }
                }
                serde_json::Value::Array(values) => {
                    for value in values {
                        strip_empty_drawings_by_ticker(value);
                    }
                }
                _ => {}
            }
        }
        strip_empty_drawings_by_ticker(&mut expected);
        assert_eq!(actual, expected);
        assert_eq!(serde_json::to_value(&source).unwrap(), original);
        let data::Pane::Split { a, .. } = &copied.pane else {
            panic!("expected split layout");
        };
        let data::Pane::KlineChart { link_group, .. } = &**a else {
            panic!("expected kline pane");
        };
        assert_eq!(*link_group, Some(LinkGroup::A));
        let data::Pane::HeatmapChart { link_group, .. } = &copied.popout[0].0 else {
            panic!("expected popout heatmap pane");
        };
        assert_eq!(*link_group, Some(LinkGroup::B));

        let restored = dashboard_from_data(copied.clone(), Uuid::new_v4());
        let reserialized = data::Dashboard::from(&restored);
        assert_eq!(reserialized.popout.len(), 1);
        assert_eq!(reserialized.popout[0].1.width, 900.0);

        fn assert_no_link_group(value: &serde_json::Value) {
            match value {
                serde_json::Value::Object(object) => {
                    for (key, value) in object {
                        if key == "link_group" {
                            assert!(value.is_null(), "legacy link group must be cleared");
                        } else {
                            assert_no_link_group(value);
                        }
                    }
                }
                serde_json::Value::Array(values) => {
                    for value in values {
                        assert_no_link_group(value);
                    }
                }
                _ => {}
            }
        }
        assert_no_link_group(&serde_json::to_value(&reserialized).unwrap());

        fn assert_split(pane: &data::Pane) -> (&data::Pane, &data::Pane) {
            let data::Pane::Split { axis, ratio, a, b } = pane else {
                panic!("expected split layout");
            };
            assert!(matches!(axis, Axis::Vertical));
            assert_eq!(*ratio, 0.35);
            (&**a, &**b)
        }

        let expected_streams = streams(sol.ticker);
        let expected_basis = Some(Basis::Time(Timeframe::M5));
        let expected_tick_multiply = Some(exchange::TickMultiplier(10));

        let (kline, rest) = assert_split(&reserialized.pane);
        let data::Pane::KlineChart {
            layout,
            kind,
            drawings,
            drawings_by_ticker,
            stream_type,
            settings,
            indicators,
            link_group,
        } = kline
        else {
            panic!("expected kline pane");
        };
        assert_eq!(layout.splits, vec![0.7]);
        assert_eq!(*kind, data::chart::KlineChartKind::Candles);
        assert!(drawings.is_empty());
        assert!(drawings_by_ticker.is_empty());
        assert_eq!(stream_type, &expected_streams);
        assert_eq!(settings.selected_basis, expected_basis);
        assert_eq!(settings.tick_multiply, expected_tick_multiply);
        assert_eq!(
            indicators,
            &vec![data::chart::indicator::KlineIndicator::Volume]
        );
        assert_eq!(*link_group, None);

        let (shader, rest) = assert_split(rest);
        let data::Pane::ShaderHeatmap {
            studies,
            stream_type,
            settings,
            indicators,
            link_group,
        } = shader
        else {
            panic!("expected shader heatmap pane");
        };
        assert!(studies.is_empty());
        assert_eq!(stream_type, &expected_streams);
        assert_eq!(settings.selected_basis, expected_basis);
        assert_eq!(settings.tick_multiply, expected_tick_multiply);
        assert!(indicators.is_empty());
        assert_eq!(*link_group, None);

        let (ladder, rest) = assert_split(rest);
        let data::Pane::Ladder {
            stream_type,
            settings,
            link_group,
        } = ladder
        else {
            panic!("expected ladder pane");
        };
        assert_eq!(stream_type, &expected_streams);
        assert_eq!(settings.selected_basis, expected_basis);
        assert_eq!(settings.tick_multiply, expected_tick_multiply);
        assert_eq!(*link_group, None);

        let (time_and_sales, gex) = assert_split(rest);
        let data::Pane::TimeAndSales {
            stream_type,
            settings,
            link_group,
        } = time_and_sales
        else {
            panic!("expected time and sales pane");
        };
        assert_eq!(stream_type, &expected_streams);
        assert_eq!(settings.selected_basis, expected_basis);
        assert_eq!(settings.tick_multiply, expected_tick_multiply);
        assert_eq!(*link_group, None);

        let data::Pane::GexChart {
            underlying,
            liquidity_reference,
            unsupported,
            settings,
            link_group,
        } = gex
        else {
            panic!("expected gex pane");
        };
        assert_eq!(*underlying, OptionsUnderlying::Sol);
        assert_eq!(liquidity_reference, &Some(sol));
        assert!(!unsupported);
        assert_eq!(settings.selected_basis, None);
        assert_eq!(settings.tick_multiply, None);
        assert_eq!(*link_group, None);

        let data::Pane::HeatmapChart {
            layout,
            studies,
            stream_type,
            settings,
            indicators,
            link_group,
        } = &reserialized.popout[0].0
        else {
            panic!("expected popout heatmap pane");
        };
        assert!(layout.splits.is_empty());
        assert!(layout.autoscale.is_none());
        assert!(studies.is_empty());
        assert_eq!(stream_type, &expected_streams);
        assert_eq!(settings.selected_basis, expected_basis);
        assert_eq!(settings.tick_multiply, expected_tick_multiply);
        assert!(indicators.is_empty());
        assert_eq!(*link_group, None);
    }

    #[test]
    fn market_layout_updates_supported_gex_and_marks_unsupported_gex() {
        for (symbol, expected) in [
            ("BTCUSDT", OptionsUnderlying::Btc),
            ("ETHUSDT", OptionsUnderlying::Eth),
            ("XAUTUSDT", OptionsUnderlying::Gld),
            ("SOLUSDT", OptionsUnderlying::Sol),
        ] {
            let target = market(symbol);
            let mut copied = data::Dashboard {
                pane: gex(OptionsUnderlying::Eth, Some(market("ETHUSDT"))),
                ..data::Dashboard::default()
            };
            assert!(!retarget_dashboard(&mut copied, target));
            let data::Pane::GexChart {
                underlying,
                liquidity_reference,
                unsupported,
                link_group,
                ..
            } = copied.pane
            else {
                panic!("GEX pane lost")
            };
            assert_eq!(underlying, expected);
            assert_eq!(liquidity_reference, Some(target));
            assert!(!unsupported);
            assert_eq!(link_group, Some(LinkGroup::A));
        }

        let mut copied = data::Dashboard {
            pane: gex(OptionsUnderlying::Eth, Some(market("ETHUSDT"))),
            ..Default::default()
        };
        assert!(retarget_dashboard(&mut copied, market("XRPUSDT")));
        let data::Pane::GexChart {
            underlying,
            liquidity_reference,
            unsupported,
            ..
        } = copied.pane
        else {
            panic!("GEX pane lost")
        };
        assert_eq!(underlying, OptionsUnderlying::Btc);
        assert_eq!(liquidity_reference, None);
        assert!(unsupported);
    }

    #[test]
    fn market_layout_collapses_duplicate_comparison_streams_and_updates_series() {
        let btc = market("BTCUSDT");
        let eth = market("ETHUSDT");
        let sol = market("SOLUSDT");
        let color = iced::Color::from_rgb(0.1, 0.2, 0.3);
        let mut copied = data::Dashboard {
            pane: data::Pane::ComparisonChart {
                stream_type: [streams(btc.ticker), streams(eth.ticker)].concat(),
                settings: Settings {
                    visual_config: Some(VisualConfig::Comparison(
                        data::chart::comparison::Config {
                            colors: vec![(exchange::SerTicker::from_parts(btc.ticker), color)],
                            names: vec![(
                                exchange::SerTicker::from_parts(btc.ticker),
                                "BTC".into(),
                            )],
                        },
                    )),
                    ..Default::default()
                },
                link_group: None,
            },
            ..Default::default()
        };
        assert!(!retarget_dashboard(&mut copied, sol));
        let data::Pane::ComparisonChart {
            stream_type,
            settings,
            ..
        } = copied.pane
        else {
            panic!("Comparison pane lost")
        };
        assert_eq!(
            stream_type,
            [streams(sol.ticker), streams(eth.ticker)].concat()
        );
        let Some(VisualConfig::Comparison(config)) = settings.visual_config else {
            panic!("Comparison settings lost")
        };
        assert!(config.names.is_empty());
        assert_eq!(
            config.colors,
            vec![(exchange::SerTicker::from_parts(sol.ticker), color)]
        );
    }

    #[test]
    fn market_layout_swaps_comparison_secondary_without_duplicates() {
        let btc = market("BTCUSDT");
        let eth = market("ETHUSDT");
        let sol = market("SOLUSDT");
        let red = iced::Color::from_rgb(1.0, 0.0, 0.0);
        let blue = iced::Color::from_rgb(0.0, 0.0, 1.0);
        let green = iced::Color::from_rgb(0.0, 1.0, 0.0);
        let ser = exchange::SerTicker::from_parts;
        let mut copied = data::Dashboard {
            pane: data::Pane::ComparisonChart {
                stream_type: [
                    streams(btc.ticker),
                    streams(eth.ticker),
                    streams(sol.ticker),
                ]
                .concat(),
                settings: Settings {
                    visual_config: Some(VisualConfig::Comparison(
                        data::chart::comparison::Config {
                            colors: vec![
                                (ser(btc.ticker), red),
                                (ser(eth.ticker), blue),
                                (ser(sol.ticker), green),
                            ],
                            names: vec![
                                (ser(btc.ticker), "BTC".into()),
                                (ser(eth.ticker), "ETH".into()),
                                (ser(sol.ticker), "SOL".into()),
                            ],
                        },
                    )),
                    ..Default::default()
                },
                link_group: None,
            },
            ..Default::default()
        };
        assert!(!retarget_dashboard(&mut copied, eth));
        let data::Pane::ComparisonChart {
            stream_type,
            settings,
            ..
        } = copied.pane
        else {
            panic!("Comparison pane lost")
        };
        assert_eq!(stream_type.len(), 9);
        for ticker in [eth.ticker, btc.ticker, sol.ticker] {
            assert_eq!(
                stream_type
                    .iter()
                    .filter(|stream| stream_ticker(stream) == ticker)
                    .count(),
                3
            );
        }
        assert_eq!(
            stream_type,
            [
                streams(eth.ticker),
                streams(btc.ticker),
                streams(sol.ticker),
            ]
            .concat()
        );
        let Some(VisualConfig::Comparison(config)) = settings.visual_config else {
            panic!("Comparison settings lost")
        };
        assert_eq!(
            config.colors,
            vec![
                (ser(eth.ticker), red),
                (ser(btc.ticker), blue),
                (ser(sol.ticker), green),
            ]
        );
        assert_eq!(config.names, vec![(ser(sol.ticker), "SOL".into())]);
    }

    #[test]
    fn market_layout_adapts_streams_when_changing_exchange() {
        let btc = market("BTCUSDT");
        let sol = TickerInfo::new(
            Ticker::new("SOLUSDT", Exchange::MexcLinear),
            0.01,
            0.001,
            None,
        );
        let mut copied = data::Dashboard {
            pane: data::Pane::KlineChart {
                layout: ViewConfig::default(),
                kind: data::chart::KlineChartKind::Candles,
                drawings: vec![],
                drawings_by_ticker: vec![],
                stream_type: vec![PersistStreamKind::Kline {
                    ticker: btc.ticker,
                    timeframe: Timeframe::M3,
                }],
                settings: Settings {
                    selected_basis: Some(Basis::Time(Timeframe::M3)),
                    ..Default::default()
                },
                indicators: vec![],
                link_group: None,
            },
            popout: vec![(
                data::Pane::ShaderHeatmap {
                    studies: vec![],
                    stream_type: vec![PersistStreamKind::DepthAndTrades(PersistDepth {
                        ticker: btc.ticker,
                        depth_aggr: exchange::adapter::StreamTicksize::Client,
                        push_freq: exchange::PushFrequency::Custom(Timeframe::MS100),
                    })],
                    settings: Settings {
                        selected_basis: Some(Basis::Time(Timeframe::MS100)),
                        ..Default::default()
                    },
                    indicators: vec![],
                    link_group: None,
                },
                WindowSpec::default(),
            )],
        };
        retarget_dashboard(&mut copied, sol);
        let data::Pane::KlineChart {
            stream_type,
            settings,
            ..
        } = copied.pane
        else {
            panic!("Kline pane lost")
        };
        let PersistStreamKind::Kline { timeframe, ticker } = stream_type[0] else {
            panic!("Kline stream lost")
        };
        assert_eq!(ticker, sol.ticker);
        assert!(sol.exchange().supports_kline_timeframe(timeframe));
        assert_eq!(settings.selected_basis, Some(Basis::Time(timeframe)));
        let data::Pane::ShaderHeatmap {
            stream_type,
            settings,
            ..
        } = &copied.popout[0].0
        else {
            panic!("Heatmap pane lost")
        };
        let PersistStreamKind::DepthAndTrades(depth) = &stream_type[0] else {
            panic!("Legacy stream lost")
        };
        assert_eq!(depth.ticker, sol.ticker);
        assert_eq!(depth.push_freq, exchange::PushFrequency::ServerDefault);
        assert_eq!(
            depth.depth_aggr,
            sol.exchange()
                .stream_ticksize(settings.tick_multiply, exchange::TickMultiplier(50))
        );
        let Some(Basis::Time(timeframe)) = settings.selected_basis else {
            panic!("Heatmap basis lost")
        };
        assert!(sol.exchange().supports_heatmap_timeframe(timeframe));
    }

    #[test]
    fn market_layout_clears_drawings_including_cached_tickers() {
        let profile = Drawing {
            id: 1,
            geometry: DrawingGeometry::FixedRangeVolumeProfile {
                first: exchange::UnixMs::new(1_000),
                second: exchange::UnixMs::new(2_000),
            },
            style: Default::default(),
            visible: true,
        };
        let price_line = Drawing {
            id: 2,
            geometry: DrawingGeometry::HorizontalLine {
                price: exchange::unit::Price::from_f64(60_000.0),
            },
            style: Default::default(),
            visible: true,
        };
        let eth = market("ETHUSDT");
        let mut copied = data::Dashboard {
            pane: data::Pane::KlineChart {
                layout: ViewConfig::default(),
                kind: data::chart::KlineChartKind::Candles,
                drawings: vec![profile.clone(), price_line.clone()],
                drawings_by_ticker: vec![(
                    exchange::SerTicker::from_parts(eth.ticker),
                    vec![price_line],
                )],
                stream_type: streams(market("BTCUSDT").ticker),
                settings: Settings::default(),
                indicators: vec![],
                link_group: None,
            },
            ..Default::default()
        };
        retarget_dashboard(&mut copied, market("SOLUSDT"));
        let data::Pane::KlineChart {
            drawings,
            drawings_by_ticker,
            ..
        } = copied.pane
        else {
            panic!("Kline pane lost")
        };
        assert!(drawings.is_empty());
        assert!(drawings_by_ticker.is_empty());
    }

    #[test]
    fn market_layout_preserves_independent_panes() {
        let btc = market("BTCUSDT");
        let eth = market("ETHUSDT");
        let sol = market("SOLUSDT");
        let independent = independent(Settings::default());
        let mut copied = data::Dashboard {
            pane: split(
                data::Pane::KlineChart {
                    layout: ViewConfig::default(),
                    kind: data::chart::KlineChartKind::Candles,
                    drawings: vec![Drawing {
                        id: 1,
                        geometry: DrawingGeometry::HorizontalLine {
                            price: exchange::unit::Price::from_f64(60_000.0),
                        },
                        style: Default::default(),
                        visible: true,
                    }],
                    drawings_by_ticker: vec![],
                    stream_type: streams(btc.ticker),
                    settings: independent.clone(),
                    indicators: vec![],
                    link_group: None,
                },
                split(
                    data::Pane::GexChart {
                        underlying: OptionsUnderlying::Eth,
                        liquidity_reference: Some(eth),
                        unsupported: false,
                        settings: independent.clone(),
                        link_group: None,
                    },
                    split(
                        data::Pane::NewsTracker {
                            config: data::news::Config {
                                assets: "DOGE".to_string(),
                                market_source: MarketSource::Independent,
                                workspace_asset: Some("BTC".to_string()),
                                ..data::news::Config::default()
                            },
                        },
                        data::Pane::ComparisonChart {
                            stream_type: [streams(btc.ticker), streams(eth.ticker)].concat(),
                            settings: independent,
                            link_group: None,
                        },
                    ),
                ),
            ),
            ..Default::default()
        };
        let before = serde_json::to_value(&copied).unwrap();
        assert!(!retarget_dashboard(&mut copied, sol));
        assert_eq!(serde_json::to_value(&copied).unwrap(), before);
    }

    #[test]
    fn market_layout_updates_news_workspace_asset_and_preserves_explicit_assets() {
        let sol = market("SOLUSDT");
        let mut copied = data::Dashboard {
            pane: split(
                data::Pane::NewsTracker {
                    config: data::news::Config {
                        workspace_asset: Some("BTC".to_string()),
                        ..data::news::Config::default()
                    },
                },
                data::Pane::NewsTracker {
                    config: data::news::Config {
                        assets: "DOGE,ETH".to_string(),
                        workspace_asset: Some("BTC".to_string()),
                        ..data::news::Config::default()
                    },
                },
            ),
            ..Default::default()
        };
        assert!(!retarget_dashboard(&mut copied, sol));
        let data::Pane::Split { a, b, .. } = copied.pane else {
            panic!("expected split")
        };
        let data::Pane::NewsTracker { config: a } = *a else {
            panic!("expected news pane")
        };
        assert_eq!(a.workspace_asset.as_deref(), Some("SOL"));
        assert!(a.assets.is_empty());
        let data::Pane::NewsTracker { config: b } = *b else {
            panic!("expected news pane")
        };
        assert_eq!(b.workspace_asset.as_deref(), Some("SOL"));
        assert_eq!(b.assets, "DOGE,ETH");
        assert_eq!(
            data::news::effective_assets(&b),
            vec!["DOGE".to_string(), "ETH".to_string()]
        );
    }
}

#[cfg(test)]
mod news_tests {
    use super::*;
    use data::layout::pane::ContentKind;

    #[test]
    fn news_tracker_round_trips_without_market_streams() {
        let mut state = pane::State::new();
        assert!(matches!(
            state.update(pane::Event::ContentSelected(ContentKind::NewsTracker)),
            Some(pane::Effect::RefreshStreams)
        ));
        state.update(pane::Event::NewsInteraction(
            crate::chart::news::Message::Assets("BTC,ETH".into()),
        ));
        state.update(pane::Event::NewsInteraction(
            crate::chart::news::Message::Minimum(75),
        ));
        assert!(state.stream_pair().is_none());
        assert!(state.tick(std::time::Instant::now()).is_none());
        let saved = serde_json::to_string(&data::Pane::from(&state)).unwrap();
        let restored: data::Pane = serde_json::from_str(&saved).unwrap();
        let Configuration::Pane(mut restored) = configuration(restored) else {
            panic!("expected pane")
        };
        let pane::Content::News(news) = &restored.content else {
            panic!("expected News Tracker")
        };
        assert_eq!(news.config.assets, "BTC,ETH");
        assert_eq!(news.config.min_impact, 75);
        assert!(restored.stream_pair().is_none());
        assert!(restored.tick(std::time::Instant::now()).is_none());
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    fn data_layout(name: &str, id: Uuid) -> data::Layout {
        data::Layout {
            id: Some(id.to_string()),
            name: name.to_string(),
            market: None,
            template_source: None,
            dashboard: data::Dashboard::default(),
        }
    }

    fn state_with_preferences(
        first: Uuid,
        second: Uuid,
        third: Uuid,
        restore_last_workspace: bool,
    ) -> data::State {
        data::State::from_parts(
            data::Layouts {
                layouts: vec![
                    data_layout("First", first),
                    data_layout("Second", second),
                    data_layout("Third", third),
                ],
                active_layout: Some("Second".to_string()),
            },
            data::Theme::default(),
            None,
            data::UserTimezone::default(),
            data::Sidebar::default(),
            data::ScaleFactor::default(),
            data::AudioStream::default(),
            data::Network::default(),
            exchange::SizeUnit::Base,
            false,
            false,
        )
        .with_workspace_preferences(true, restore_last_workspace)
    }

    #[test]
    fn restore_last_workspace_startup_resolution_respects_preference() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let third = Uuid::new_v4();

        let restored = saved_state_from_config(state_with_preferences(first, second, third, true));
        assert!(restored.restore_last_workspace);
        assert_eq!(
            restored
                .layout_manager
                .active_layout_id()
                .map(|id| id.unique),
            Some(second)
        );
        assert_eq!(
            resolve_startup_active_layout(
                &restored.layout_manager,
                restored.restore_last_workspace
            )
            .map(|id| id.unique),
            Some(second)
        );

        let fresh = saved_state_from_config(state_with_preferences(first, second, third, false));
        assert!(!fresh.restore_last_workspace);
        assert!(fresh.layout_manager.active_layout_id().is_none());
        assert_eq!(
            resolve_startup_active_layout(&fresh.layout_manager, fresh.restore_last_workspace)
                .map(|id| id.unique),
            Some(first)
        );

        let layout = |name: &str, unique: Uuid| Layout {
            id: LayoutId {
                unique,
                name: name.to_string(),
            },
            market: None,
            template_source: None,
            dashboard: Dashboard::empty(unique),
        };
        let manager = LayoutManager::from_config(
            vec![
                layout("First", first),
                layout("Second", second),
                layout("Third", third),
            ],
            Some(LayoutId {
                unique: second,
                name: "Second".to_string(),
            }),
        );
        assert_eq!(
            resolve_startup_active_layout(&manager, true).map(|id| id.unique),
            Some(second)
        );
        assert_eq!(
            resolve_startup_active_layout(&manager, false).map(|id| id.unique),
            Some(first)
        );
    }
}
