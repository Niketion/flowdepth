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
    pub favorite_drawing_tools: Vec<data::chart::kline::drawing::DrawingTool>,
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
            favorite_drawing_tools: Vec::new(),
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

/// Retarget a copied layout without carrying market data or price drawings from
/// the source market. Returns whether any GEX pane needed the BTC fallback.
pub fn retarget_dashboard(
    dashboard: &mut data::Dashboard,
    market: exchange::TickerInfo,
    btc_reference: Option<exchange::TickerInfo>,
) -> bool {
    fn retarget_pane(
        pane: &mut data::Pane,
        market: exchange::TickerInfo,
        btc_reference: Option<exchange::TickerInfo>,
    ) -> bool {
        use data::layout::pane::{ContentKind, PaneSetup, VisualConfig};
        use exchange::options::{OptionsUnderlying, resolve_gex_source};

        let content_kind = match pane {
            data::Pane::HeatmapChart { .. } => ContentKind::HeatmapChart,
            data::Pane::ShaderHeatmap { .. } => ContentKind::ShaderHeatmap,
            data::Pane::KlineChart {
                kind: data::chart::KlineChartKind::Footprint { .. },
                ..
            } => ContentKind::FootprintChart,
            data::Pane::KlineChart { .. } => ContentKind::CandlestickChart,
            data::Pane::ComparisonChart { .. } => ContentKind::ComparisonChart,
            data::Pane::TimeAndSales { .. } => ContentKind::TimeAndSales,
            data::Pane::Ladder { .. } => ContentKind::Ladder,
            _ => ContentKind::Starter,
        };
        let (streams, settings) = match pane {
            data::Pane::Split { a, b, .. } => {
                let a_fallback = retarget_pane(a, market, btc_reference);
                let b_fallback = retarget_pane(b, market, btc_reference);
                return a_fallback || b_fallback;
            }
            data::Pane::Starter { .. } | data::Pane::NewsTracker { .. } => return false,
            data::Pane::GexChart {
                underlying,
                liquidity_reference,
                ..
            } => {
                if let Some(source) = resolve_gex_source(market.ticker) {
                    *underlying = source.source_underlying();
                    *liquidity_reference = Some(market);
                    return false;
                }
                *underlying = OptionsUnderlying::Btc;
                *liquidity_reference = liquidity_reference
                    .filter(|reference| {
                        resolve_gex_source(reference.ticker).is_some_and(|source| {
                            source.source_underlying() == OptionsUnderlying::Btc
                        })
                    })
                    .or(btc_reference);
                return true;
            }
            data::Pane::KlineChart {
                stream_type,
                drawings,
                settings,
                ..
            } => {
                if stream_type
                    .iter()
                    .any(|stream| stream_ticker(stream) != market.ticker)
                {
                    drawings.retain(|drawing| matches!(
                        drawing.geometry,
                        data::chart::kline::drawing::DrawingGeometry::VerticalLine { .. }
                            | data::chart::kline::drawing::DrawingGeometry::FixedRangeVolumeProfile { .. }
                    ));
                }
                (stream_type, settings)
            }
            data::Pane::ComparisonChart {
                stream_type,
                settings,
                ..
            } => {
                if let Some(VisualConfig::Comparison(config)) = &mut settings.visual_config {
                    // Keep the series color, but let the new symbol supply its name.
                    config.colors = config
                        .colors
                        .first()
                        .map(|(_, color)| {
                            vec![(exchange::SerTicker::from_parts(market.ticker), *color)]
                        })
                        .unwrap_or_default();
                    config.names.clear();
                }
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

    let mut used_fallback = retarget_pane(&mut dashboard.pane, market, btc_reference);
    for (pane, _) in &mut dashboard.popout {
        used_fallback |= retarget_pane(pane, market, btc_reference);
    }
    used_fallback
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
            name: layout.id.name.clone(),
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
    Ok(file.layout)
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
                ..
            } => data::Pane::KlineChart {
                layout: chart.as_ref().map_or(layout.clone(), |c| c.chart_layout()),
                kind: kind.clone(),
                drawings: chart.as_ref().map_or(drawings.clone(), |c| c.drawings()),
                stream_type: streams,
                settings: pane.settings.clone(),
                indicators: indicators.clone(),
                link_group: None,
            },
            pane::Content::Gex {
                chart,
                underlying,
                liquidity_reference,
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
            stream_type,
            settings,
            indicators,
            link_group: _,
        } => {
            let content = pane::Content::Kline {
                chart: None,
                indicators: indicators.clone(),
                layout,
                kind,
                drawings,
            };

            Configuration::Pane(pane::State::from_config(content, stream_type, settings))
        }
        data::Pane::GexChart {
            underlying,
            liquidity_reference,
            settings,
            link_group: _,
        } => {
            let config = settings
                .visual_config
                .as_ref()
                .and_then(data::layout::pane::VisualConfig::gex);
            let content = pane::Content::Gex {
                chart: Some(crate::chart::gex::GexChart::new(
                    underlying,
                    config,
                    liquidity_reference,
                )),
                underlying,
                liquidity_reference,
                liquidity_reference_source: liquidity_reference
                    .map(|_| pane::GexLiquidityReferenceSource::Persisted),
                unsupported: false,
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

fn saved_state_from_config(state: data::State) -> SavedState {
    let mut de_layouts = vec![];

    for layout in &state.layout_manager.layouts {
        let mut popout_windows = Vec::new();

        for (pane, window_spec) in &layout.dashboard.popout {
            let configuration = configuration(pane.clone());
            popout_windows.push((configuration, *window_spec));
        }

        let layout_id = Uuid::new_v4();

        let dashboard = Dashboard::from_config(
            configuration(layout.dashboard.pane.clone()),
            popout_windows,
            layout_id,
        );

        de_layouts.push((layout.name.clone(), layout_id, dashboard));
    }

    let layout_manager = {
        let mut layouts = Vec::with_capacity(de_layouts.len());

        for (name, layout_id, dashboard) in de_layouts {
            let id = LayoutId {
                unique: layout_id,
                name,
            };
            layouts.push(Layout { id, dashboard });
        }

        if layouts.is_empty() {
            log::error!("Saved state contained no layouts. Starting with a default layout.");
            LayoutManager::new()
        } else {
            let active_layout =
                state
                    .layout_manager
                    .active_layout
                    .as_ref()
                    .and_then(|target_name| {
                        layouts
                            .iter()
                            .find(|layout| layout.id.name == *target_name)
                            .map(|layout| layout.id.clone())
                    });

            LayoutManager::from_config(layouts, active_layout)
        }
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
        favorite_drawing_tools: state.favorite_drawing_tools,
    }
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
            dashboard: Dashboard::empty(id),
        };

        let encoded = export_template(&layout).expect("export template");
        let imported = import_template(&encoded).expect("import template");

        assert_eq!(imported.name, "Scalping");
        assert!(matches!(
            imported.dashboard.pane,
            data::Pane::Starter { .. }
        ));
    }

    #[test]
    fn corrupt_template_pane_is_rejected_instead_of_defaulted() {
        let id = Uuid::new_v4();
        let layout = Layout {
            id: LayoutId {
                unique: id,
                name: "Broken".to_string(),
            },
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
    use data::layout::pane::{LinkGroup, Settings, VisualConfig};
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
            settings: Settings::default(),
            link_group: Some(LinkGroup::A),
        }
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
        assert!(!retarget_dashboard(&mut copied, sol, Some(btc)));
        let actual = serde_json::to_value(&copied).unwrap();
        let mut expected = original.clone();
        fn replace(value: &mut serde_json::Value, ticker: &serde_json::Value) {
            match value {
                serde_json::Value::Object(object) => {
                    for (key, value) in object {
                        if key == "ticker" {
                            *value = ticker.clone();
                        } else if key == "drawings" {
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
            settings,
            link_group,
        } = gex
        else {
            panic!("expected gex pane");
        };
        assert_eq!(*underlying, OptionsUnderlying::Sol);
        assert_eq!(liquidity_reference, &Some(sol));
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
    fn market_layout_updates_supported_gex_and_resets_unsupported_gex_to_btc() {
        for (symbol, expected) in [
            ("BTCUSDT", OptionsUnderlying::Btc),
            ("ETHUSDT", OptionsUnderlying::Eth),
            ("XAUTUSDT", OptionsUnderlying::Gld),
            ("SOLUSDT", OptionsUnderlying::Sol),
            ("XRPUSDT", OptionsUnderlying::Btc),
        ] {
            let target = market(symbol);
            let btc = market("BTCUSDT");
            let mut copied = data::Dashboard {
                pane: gex(OptionsUnderlying::Eth, Some(market("ETHUSDT"))),
                ..data::Dashboard::default()
            };
            assert_eq!(
                retarget_dashboard(&mut copied, target, Some(btc)),
                symbol == "XRPUSDT"
            );
            let data::Pane::GexChart {
                underlying,
                liquidity_reference,
                link_group,
                ..
            } = copied.pane
            else {
                panic!("GEX pane lost")
            };
            assert_eq!(underlying, expected);
            assert_eq!(
                liquidity_reference,
                Some(if symbol == "XRPUSDT" { btc } else { target })
            );
            assert_eq!(link_group, Some(LinkGroup::A));
        }
        let mut copied = data::Dashboard {
            pane: gex(OptionsUnderlying::Eth, Some(market("ETHUSDT"))),
            ..Default::default()
        };
        assert!(retarget_dashboard(&mut copied, market("XRPUSDT"), None));
        assert!(matches!(
            copied.pane,
            data::Pane::GexChart {
                underlying: OptionsUnderlying::Btc,
                liquidity_reference: None,
                ..
            }
        ));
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
        assert!(!retarget_dashboard(&mut copied, sol, None));
        let data::Pane::ComparisonChart {
            stream_type,
            settings,
            ..
        } = copied.pane
        else {
            panic!("Comparison pane lost")
        };
        assert_eq!(stream_type, streams(sol.ticker));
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
        retarget_dashboard(&mut copied, sol, None);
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
    fn market_layout_preserves_volume_profile_ranges_but_drops_old_price_levels() {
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
        let mut copied = data::Dashboard {
            pane: data::Pane::KlineChart {
                layout: ViewConfig::default(),
                kind: data::chart::KlineChartKind::Candles,
                drawings: vec![profile.clone(), price_line],
                stream_type: streams(market("BTCUSDT").ticker),
                settings: Settings::default(),
                indicators: vec![],
                link_group: None,
            },
            ..Default::default()
        };
        retarget_dashboard(&mut copied, market("SOLUSDT"), None);
        let data::Pane::KlineChart { drawings, .. } = copied.pane else {
            panic!("Kline pane lost")
        };
        assert_eq!(drawings, vec![profile]);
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
