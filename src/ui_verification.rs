//! Deterministic UI/UX integration checks: legacy saved-state compatibility,
//! linked market isolation, and cross-resolution view construction.

use crate::{
    connector::{
        ResolvedStream,
        fetcher::InfoKind,
    },
    layout::presets::WorkspacePreset,
    market_service::ConnectivityPhase,
    modal::command_palette::{CommandPalette, PaletteContext},
    screen::{
        dashboard::{self, Dashboard, pane},
        shell,
    },
    style::UiTokens,
    window::{self, Window},
};
use data::{
    StateLoadOutcome,
    chart::{
        Autoscale, Basis, KlineChartKind, ViewConfig,
        gex::{GexHeatmapPalette, GexLevelsConfig, GexVisualizationMode},
        heatmap::{Config as HeatmapConfig, HeatmapColorScheme},
        indicator::KlineIndicator,
        kline::Config as KlineConfig,
    },
    config::theme::{contrast_ratio, default_theme, legacy_flowsurface_theme},
    layout::pane::{Axis, ContentKind, LinkGroup, Settings, VisualConfig},
    stream::PersistStreamKind,
};
use exchange::{
    Ticker, TickerInfo, TickerStats, Timeframe,
    adapter::{AdapterHandles, Exchange, Venue},
    unit::{Price, Qty},
};
use iced::{
    Element, Length, Theme,
    advanced::widget::Tree,
    widget::{container, pane_grid},
};
use rustc_hash::FxHashMap;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "flowdepth-ui-verification-{label}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).expect("create verification temp directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn obsidian_theme() -> Theme {
    Theme::Custom(default_theme().into())
}

fn classic_theme() -> Theme {
    Theme::Custom(legacy_flowsurface_theme().into())
}

fn custom_theme() -> Theme {
    let mut seed = Theme::Dark.seed();
    seed.background = iced::Color::from_rgb8(20, 32, 48);
    seed.text = iced::Color::from_rgb8(230, 236, 244);
    seed.primary = iced::Color::from_rgb8(92, 170, 255);
    seed.success = iced::Color::from_rgb8(64, 200, 140);
    seed.danger = iced::Color::from_rgb8(225, 85, 95);
    seed.warning = iced::Color::from_rgb8(230, 190, 80);
    Theme::custom("Custom Test".to_string(), seed)
}

fn assert_tokens_contrast(theme: &Theme, label: &str) {
    let tokens = UiTokens::from_theme(theme);
    assert_eq!(
        UiTokens::from_theme(theme),
        tokens,
        "{label}: token derivation must be deterministic"
    );

    for (name, color) in [
        ("text_primary", tokens.text_primary),
        ("text_secondary", tokens.text_secondary),
        ("text_muted", tokens.text_muted),
        ("accent", tokens.accent),
        ("positive", tokens.positive),
        ("negative", tokens.negative),
        ("highlight", tokens.highlight),
        ("warning", tokens.warning),
        ("danger", tokens.danger),
    ] {
        let ratio = contrast_ratio(color, tokens.panel_bg);
        assert!(
            ratio >= 4.5,
            "{label}: {name} contrast {ratio:.2} on panel_bg must be >= 4.5"
        );
    }

    assert!(
        contrast_ratio(tokens.text_on_accent, tokens.accent) >= 4.5,
        "{label}: text_on_accent must contrast with accent"
    );
    assert!(
        contrast_ratio(tokens.border_focus, tokens.panel_bg) >= 3.0,
        "{label}: focus border must contrast with panel_bg"
    );
}

fn market_info(symbol: &str) -> TickerInfo {
    TickerInfo::new(
        Ticker::new(symbol, Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    )
}

fn split_value(axis: &str, ratio: f32, a: Value, b: Value) -> Value {
    json!({ "Split": { "axis": axis, "ratio": ratio, "a": a, "b": b } })
}

fn legacy_gex_levels_config() -> Value {
    json!({
        "expiry_filter": "ThirtyDays",
        "gamma_source": "ProviderNativePreferred",
        "minimum_open_interest": 5.0,
        "minimum_absolute_gex": 1000.0,
        "positive_color": "Cyan",
        "negative_color": "Magenta",
        "minimum_zone_strength": 0.12,
        "level_match_tolerance_percent": 0.10,
        "max_positive_zones": 4,
        "max_negative_zones": 4,
        "history_minutes": 1440,
        "persistent_lookback_minutes": 15,
        "fade_buckets": 3,
        "show_historical_zones": true,
        "show_active_projection": true,
        "show_current_profile": true,
        "current_profile_width_percent": 5.0,
        "show_gamma_flip_marker": true,
        "show_call_wall_marker": true,
        "show_put_wall_marker": true,
        "show_hover_tooltip": true
    })
}

fn legacy_heatmap_config() -> Value {
    json!({
        "trade_size_filter": 0.0,
        "order_size_filter": 0.0,
        "trade_size_scale": 100,
        "trade_bubbles_3d": false,
        "coalescing": { "Average": 0.15 }
    })
}

fn legacy_kline_pane() -> Value {
    json!({
        "KlineChart": {
            "layout": { "splits": [0.8], "autoscale": "FitToVisible" },
            "kind": "Candles",
            "drawings": [],
            "stream_type": [
                { "Kline": { "ticker": "BinanceLinear:BTCUSDT", "timeframe": "M15" } }
            ],
            "settings": {
                "selected_basis": { "Time": "M15" },
                "tick_multiply": null,
                "visual_config": {
                    "Kline": {
                        "data_labels_always_visible": true,
                        "indicator_configs": { "gex_levels": legacy_gex_levels_config() }
                    }
                }
            },
            "indicators": ["Volume", "GexLevels"],
            "link_group": "A"
        }
    })
}

fn legacy_shader_heatmap_pane() -> Value {
    json!({
        "ShaderHeatmap": {
            "studies": [],
            "stream_type": [
                { "Depth": { "ticker": "BinanceLinear:BTCUSDT" } },
                { "Trades": { "ticker": "BinanceLinear:BTCUSDT" } }
            ],
            "settings": {
                "selected_basis": { "Time": "M5" },
                "tick_multiply": 10,
                "visual_config": { "Heatmap": legacy_heatmap_config() }
            },
            "indicators": ["Volume"],
            "link_group": "B"
        }
    })
}

fn legacy_heatmap_chart_pane() -> Value {
    json!({
        "HeatmapChart": {
            "layout": { "splits": [], "autoscale": null },
            "studies": [],
            "stream_type": [
                { "Depth": { "ticker": "BinanceLinear:BTCUSDT" } },
                { "Trades": { "ticker": "BinanceLinear:BTCUSDT" } }
            ],
            "settings": {
                "visual_config": { "Heatmap": legacy_heatmap_config() }
            },
            "indicators": ["Volume"],
            "link_group": "C"
        }
    })
}

fn legacy_gex_pane() -> Value {
    json!({
        "GexChart": {
            "underlying": "Btc",
            "settings": {},
            "link_group": "D"
        }
    })
}

fn legacy_news_pane() -> Value {
    json!({
        "NewsTracker": {
            "config": {
                "assets": "BTC,ETH",
                "min_impact": 60,
                "sort_by_impact": true
            }
        }
    })
}

fn legacy_comparison_pane() -> Value {
    json!({
        "ComparisonChart": {
            "stream_type": [
                { "Kline": { "ticker": "BinanceLinear:ETHUSDT", "timeframe": "M15" } }
            ],
            "settings": {},
            "link_group": "I"
        }
    })
}

fn legacy_ladder_pane() -> Value {
    json!({
        "Ladder": {
            "stream_type": [
                { "Depth": { "ticker": "BinanceLinear:SOLUSDT" } },
                { "Trades": { "ticker": "BinanceLinear:SOLUSDT" } }
            ],
            "settings": {},
            "link_group": "F"
        }
    })
}

fn legacy_time_and_sales_pane() -> Value {
    json!({
        "TimeAndSales": {
            "stream_type": [
                { "Trades": { "ticker": "BinanceLinear:SOLUSDT" } }
            ],
            "settings": {},
            "link_group": null
        }
    })
}

fn legacy_saved_state_payload(selected_theme: Value, custom_theme: Option<Value>) -> Value {
    let pane = split_value(
        "Horizontal",
        0.5,
        split_value(
            "Vertical",
            0.55,
            legacy_kline_pane(),
            legacy_shader_heatmap_pane(),
        ),
        split_value(
            "Vertical",
            0.5,
            legacy_heatmap_chart_pane(),
            split_value(
                "Vertical",
                0.5,
                legacy_gex_pane(),
                split_value(
                    "Vertical",
                    0.5,
                    legacy_news_pane(),
                    split_value(
                        "Vertical",
                        0.5,
                        split_value(
                            "Horizontal",
                            0.5,
                            legacy_comparison_pane(),
                            legacy_ladder_pane(),
                        ),
                        legacy_time_and_sales_pane(),
                    ),
                ),
            ),
        ),
    );

    let mut payload = json!({
        "saved_state_version": 1,
        "layout_manager": {
            "layouts": [
                {
                    "name": "Legacy M14",
                    "dashboard": { "pane": pane, "popout": [] }
                }
            ],
            "active_layout": "Legacy M14"
        },
        "selected_theme": selected_theme,
        "main_window": {
            "width": 1920.0,
            "height": 1080.0,
            "pos_x": 120.0,
            "pos_y": 80.0
        },
        "sidebar": { "position": "Left" }
    });
    if let Some(custom_theme) = custom_theme {
        payload["custom_theme"] = custom_theme;
    }
    payload
}

fn load_payload(payload: &Value, label: &str) -> data::State {
    let dir = TempDir::new(label);
    let path = dir.path().join("saved-state.json");
    std::fs::write(&path, serde_json::to_vec(payload).expect("encode payload"))
        .expect("write saved-state.json");
    match data::load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => state,
        StateLoadOutcome::Migrated {
            from_version,
            to_version,
            ..
        } => panic!("unexpected migration from v{from_version} to v{to_version}"),
        StateLoadOutcome::Recovered { warnings, .. } => {
            panic!("unexpected recovery warnings: {warnings:?}")
        }
        StateLoadOutcome::Corrupt { error, .. } => panic!("unexpected corrupt state: {error}"),
        StateLoadOutcome::MissingDefault(_) => panic!("saved-state.json was unexpectedly missing"),
    }
}

fn leaf_panes(pane: &data::Pane) -> Vec<&data::Pane> {
    match pane {
        data::Pane::Split { a, b, .. } => {
            let mut out = leaf_panes(a);
            out.extend(leaf_panes(b));
            out
        }
        other => vec![other],
    }
}

fn pane_kind(pane: &data::Pane) -> &'static str {
    match pane {
        data::Pane::Split { .. } => "Split",
        data::Pane::Starter { .. } => "Starter",
        data::Pane::HeatmapChart { .. } => "HeatmapChart",
        data::Pane::ShaderHeatmap { .. } => "ShaderHeatmap",
        data::Pane::KlineChart { .. } => "KlineChart",
        data::Pane::GexChart { .. } => "GexChart",
        data::Pane::NewsTracker { .. } => "NewsTracker",
        data::Pane::ComparisonChart { .. } => "ComparisonChart",
        data::Pane::TimeAndSales { .. } => "TimeAndSales",
        data::Pane::Ladder { .. } => "Ladder",
    }
}

fn pane_link_group(pane: &data::Pane) -> Option<LinkGroup> {
    match pane {
        data::Pane::Starter { link_group }
        | data::Pane::HeatmapChart { link_group, .. }
        | data::Pane::ShaderHeatmap { link_group, .. }
        | data::Pane::KlineChart { link_group, .. }
        | data::Pane::GexChart { link_group, .. }
        | data::Pane::ComparisonChart { link_group, .. }
        | data::Pane::TimeAndSales { link_group, .. }
        | data::Pane::Ladder { link_group, .. } => *link_group,
        data::Pane::Split { .. } | data::Pane::NewsTracker { .. } => None,
    }
}

#[test]
fn legacy_saved_state_v1_preserves_themes_classic_gex_and_heatmap_defaults() {
    let custom_iced = custom_theme();
    let custom_data = data::Theme(custom_iced);
    let custom_json = serde_json::to_value(&custom_data).expect("custom theme serializes");
    assert_eq!(custom_json["name"], "custom");

    for (label, value, expected) in [
        (
            "legacy string",
            json!("flowsurface"),
            "FlowDepth Obsidian",
        ),
        (
            "legacy object",
            json!({ "name": "flowsurface" }),
            "FlowDepth Obsidian",
        ),
    ] {
        let theme: data::Theme = serde_json::from_value(value).expect(label);
        assert_eq!(theme.0.to_string(), expected, "{label}");
    }
    let restored_custom: data::Theme =
        serde_json::from_value(custom_json.clone()).expect("custom theme deserializes");
    assert_eq!(restored_custom.0.to_string(), "Custom");
    assert_eq!(
        serde_json::to_value(&restored_custom).expect("restored custom theme serializes"),
        custom_json
    );

    let payload = legacy_saved_state_payload(json!("flowsurface"), Some(custom_json.clone()));
    let state = load_payload(&payload, "legacy-v1");
    assert_eq!(
        state.saved_state_version,
        data::CURRENT_SAVED_STATE_VERSION
    );
    assert_eq!(state.selected_theme.0.to_string(), "FlowDepth Obsidian");
    let preserved_custom = state
        .custom_theme
        .as_ref()
        .expect("legacy custom theme must be preserved");
    assert_eq!(preserved_custom.0.to_string(), "Custom");

    let object_theme_state = load_payload(
        &legacy_saved_state_payload(
            json!({ "name": "flowsurface" }),
            Some(custom_json.clone()),
        ),
        "legacy-v1-theme-object",
    );
    assert_eq!(
        object_theme_state.selected_theme.0.to_string(),
        "FlowDepth Obsidian"
    );

    let custom_theme_state = load_payload(
        &legacy_saved_state_payload(custom_json.clone(), Some(custom_json.clone())),
        "legacy-v1-theme-custom",
    );
    assert_eq!(custom_theme_state.selected_theme.0.to_string(), "Custom");

    let builtin_theme_state = load_payload(
        &legacy_saved_state_payload(json!("light"), None),
        "legacy-v1-theme-builtin",
    );
    assert!(matches!(builtin_theme_state.selected_theme.0, Theme::Light));

    let layout = &state.layout_manager.layouts[0];
    assert_eq!(layout.name, "Legacy M14");
    let leaves = leaf_panes(&layout.dashboard.pane);
    let mut kinds: Vec<&str> = leaves.iter().map(|pane| pane_kind(pane)).collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        [
            "ComparisonChart",
            "GexChart",
            "HeatmapChart",
            "KlineChart",
            "Ladder",
            "NewsTracker",
            "ShaderHeatmap",
            "TimeAndSales"
        ]
    );

    for (kind, expected_group) in [
        ("KlineChart", Some(LinkGroup::A)),
        ("ShaderHeatmap", Some(LinkGroup::B)),
        ("HeatmapChart", Some(LinkGroup::C)),
        ("GexChart", Some(LinkGroup::D)),
        ("ComparisonChart", Some(LinkGroup::I)),
        ("Ladder", Some(LinkGroup::F)),
        ("TimeAndSales", None),
        ("NewsTracker", None),
    ] {
        let pane = leaves
            .iter()
            .find(|pane| pane_kind(pane) == kind)
            .expect("legacy pane kind must survive load");
        assert_eq!(pane_link_group(pane), expected_group, "{kind} link group");
    }

    let data::Pane::KlineChart {
        indicators,
        settings,
        ..
    } = leaves
        .iter()
        .find(|pane| pane_kind(pane) == "KlineChart")
        .copied()
        .expect("kline pane")
    else {
        panic!("expected KlineChart pane");
    };
    assert!(indicators.contains(&KlineIndicator::GexLevels));
    let kline_config = settings
        .visual_config
        .as_ref()
        .and_then(VisualConfig::kline)
        .expect("legacy kline config must survive load");
    assert!(kline_config.data_labels_always_visible);
    let levels = kline_config.gex_levels();
    assert_eq!(levels.visualization_mode, GexVisualizationMode::Classic);
    assert_eq!(levels.heatmap_palette, GexHeatmapPalette::Signed);
    assert_eq!(levels.heatmap_opacity, 0.78);
    assert_eq!(levels.heatmap_intensity, 1.0);
    assert!(levels.show_heatmap_legend);

    for (kind, expected_group) in [
        ("ShaderHeatmap", Some(LinkGroup::B)),
        ("HeatmapChart", Some(LinkGroup::C)),
    ] {
        let (settings, link_group) = leaves
            .iter()
            .find_map(|pane| match pane {
                data::Pane::ShaderHeatmap {
                    settings,
                    link_group,
                    ..
                } if kind == "ShaderHeatmap" => Some((settings, link_group)),
                data::Pane::HeatmapChart {
                    settings,
                    link_group,
                    ..
                } if kind == "HeatmapChart" => Some((settings, link_group)),
                _ => None,
            })
            .expect("legacy heatmap pane");
        assert_eq!(*link_group, expected_group);
        let heatmap = settings
            .visual_config
            .as_ref()
            .and_then(VisualConfig::heatmap)
            .expect("legacy heatmap config must survive load");
        assert_eq!(heatmap.color_scheme, HeatmapColorScheme::ThemeSemantic);
    }

    let dir = TempDir::new("legacy-v1-roundtrip");
    let roundtrip_path = dir.path().join("saved-state.json");
    let serialized = serde_json::to_string(&state).expect("normalized state serializes");
    data::write_json_to_file_atomic_at(&serialized, &roundtrip_path)
        .expect("write round-trip saved-state.json");
    let roundtrip = match data::load_saved_state_from_path(&roundtrip_path) {
        StateLoadOutcome::Loaded(state) => state,
        StateLoadOutcome::Recovered { warnings, .. } => {
            panic!("unexpected round-trip recovery warnings: {warnings:?}")
        }
        _ => panic!("round-trip saved state did not load cleanly"),
    };
    assert_eq!(
        serde_json::to_value(&roundtrip).expect("round-trip state serializes"),
        serde_json::to_value(&state).expect("state serializes"),
        "round-trip save/load must preserve themes, panes, link groups and defaults"
    );
    let roundtrip_leaves = leaf_panes(&roundtrip.layout_manager.layouts[0].dashboard.pane);
    assert_eq!(roundtrip_leaves.len(), leaves.len());
    for (kind, expected_group) in [
        ("KlineChart", Some(LinkGroup::A)),
        ("ShaderHeatmap", Some(LinkGroup::B)),
        ("HeatmapChart", Some(LinkGroup::C)),
        ("GexChart", Some(LinkGroup::D)),
        ("ComparisonChart", Some(LinkGroup::I)),
        ("Ladder", Some(LinkGroup::F)),
        ("TimeAndSales", None),
        ("NewsTracker", None),
    ] {
        let pane = roundtrip_leaves
            .iter()
            .find(|pane| pane_kind(pane) == kind)
            .expect("round-trip pane kind preserved");
        assert_eq!(
            pane_link_group(pane),
            expected_group,
            "{kind} link group after round trip"
        );
    }
}

fn kline_pane(ticker: Ticker, link_group: Option<LinkGroup>) -> data::Pane {
    data::Pane::KlineChart {
        layout: ViewConfig {
            splits: vec![0.8],
            autoscale: Some(Autoscale::FitToVisible),
        },
        kind: KlineChartKind::Candles,
        drawings: vec![],
        stream_type: vec![PersistStreamKind::Kline {
            ticker,
            timeframe: Timeframe::M15,
        }],
        settings: Settings {
            selected_basis: Some(Basis::Time(Timeframe::M15)),
            tick_multiply: None,
            visual_config: None,
        },
        indicators: vec![KlineIndicator::Volume],
        link_group,
    }
}

fn split(axis: Axis, ratio: f32, a: data::Pane, b: data::Pane) -> data::Pane {
    data::Pane::Split {
        axis,
        ratio,
        a: Box::new(a),
        b: Box::new(b),
    }
}

fn pane_ticker(state: &pane::State) -> Option<Ticker> {
    match &state.streams {
        ResolvedStream::Ready(streams)
        | ResolvedStream::PartiallyReady {
            ready: streams, ..
        } => streams.first().map(|stream| stream.ticker_info().ticker),
        ResolvedStream::Waiting { streams, .. } | ResolvedStream::Blocked { streams, .. } => {
            streams.first().map(PersistStreamKind::ticker)
        }
    }
}

fn find_pane(dashboard: &Dashboard, group: Option<LinkGroup>, ticker: Ticker) -> pane_grid::Pane {
    dashboard
        .panes
        .iter()
        .find_map(|(pane_id, state)| {
            (state.link_group == group && pane_ticker(state) == Some(ticker)).then_some(*pane_id)
        })
        .expect("pane with expected link group and ticker")
}

fn tickers_in_group(dashboard: &Dashboard, group: Option<LinkGroup>) -> Vec<Ticker> {
    dashboard
        .panes
        .iter()
        .filter_map(|(_, state)| {
            (state.link_group == group)
                .then(|| pane_ticker(state))
                .flatten()
        })
        .collect()
}

#[test]
fn linked_market_switch_never_modifies_independent_or_other_group_panes() {
    let btc = market_info("BTCUSDT");
    let eth = market_info("ETHUSDT");
    let sol = market_info("SOLUSDT");
    let avax = market_info("AVAXUSDT");
    let doge = market_info("DOGEUSDT");

    let data_dashboard = data::Dashboard {
        pane: split(
            Axis::Horizontal,
            0.5,
            split(
                Axis::Vertical,
                0.5,
                kline_pane(btc.ticker, Some(LinkGroup::A)),
                kline_pane(btc.ticker, Some(LinkGroup::A)),
            ),
            split(
                Axis::Vertical,
                0.5,
                kline_pane(eth.ticker, None),
                kline_pane(sol.ticker, Some(LinkGroup::B)),
            ),
        ),
        popout: vec![],
    };
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    assert_eq!(dashboard.panes.len(), 4);

    let main_window = window::Id::unique();
    let handles = AdapterHandles::spawn_venues(
        &reqwest::Client::new(),
        std::iter::empty::<Venue>(),
        None,
    );

    let pane_a = find_pane(&dashboard, Some(LinkGroup::A), btc.ticker);
    let pane_b = dashboard
        .panes
        .iter()
        .find_map(|(pane_id, state)| {
            (state.link_group == Some(LinkGroup::A) && *pane_id != pane_a).then_some(*pane_id)
        })
        .expect("second link group A pane");
    let pane_c = find_pane(&dashboard, None, eth.ticker);
    let pane_d = find_pane(&dashboard, Some(LinkGroup::B), sol.ticker);
    assert_eq!(pane_ticker(dashboard.panes.get(pane_b).unwrap()), Some(btc.ticker));
    assert_eq!(pane_ticker(dashboard.panes.get(pane_c).unwrap()), Some(eth.ticker));
    assert_eq!(pane_ticker(dashboard.panes.get(pane_d).unwrap()), Some(sol.ticker));

    dashboard.focus = Some((main_window, pane_a));
    let _ = dashboard.switch_tickers_in_group(&handles, main_window, avax);
    assert_eq!(
        tickers_in_group(&dashboard, Some(LinkGroup::A)),
        vec![avax.ticker, avax.ticker]
    );
    assert_eq!(
        dashboard.panes.get(pane_a).unwrap().content.kind(),
        ContentKind::CandlestickChart
    );
    assert_eq!(pane_ticker(dashboard.panes.get(pane_b).unwrap()), Some(avax.ticker));
    assert_eq!(
        tickers_in_group(&dashboard, None),
        vec![eth.ticker],
        "independent pane must not follow link group A"
    );
    assert_eq!(
        tickers_in_group(&dashboard, Some(LinkGroup::B)),
        vec![sol.ticker],
        "link group B must not follow link group A"
    );

    dashboard.focus = Some((main_window, pane_c));
    let _ = dashboard.switch_tickers_in_group(&handles, main_window, doge);
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_c).unwrap()),
        Some(doge.ticker)
    );
    assert_eq!(
        tickers_in_group(&dashboard, None),
        vec![doge.ticker],
        "independent switch must only update the focused pane"
    );
    assert_eq!(
        tickers_in_group(&dashboard, Some(LinkGroup::A)),
        vec![avax.ticker, avax.ticker],
        "independent switch must not touch link group A"
    );
    assert_eq!(
        tickers_in_group(&dashboard, Some(LinkGroup::B)),
        vec![sol.ticker],
        "independent switch must not touch link group B"
    );
    assert_eq!(pane_ticker(dashboard.panes.get(pane_d).unwrap()), Some(sol.ticker));
}

#[derive(Clone, Copy)]
enum PaneScenario {
    Ready,
    LoadingHistorical,
    LoadingReconnect,
    Stale,
    Blocked,
}

fn scenario_state(scenario: PaneScenario, ticker: TickerInfo) -> pane::State {
    if matches!(scenario, PaneScenario::Blocked) {
        let mut state = pane::State::default();
        state.content = pane::Content::Kline {
            chart: None,
            indicators: vec![KlineIndicator::Volume],
            layout: ViewConfig {
                splits: vec![0.8],
                autoscale: Some(Autoscale::FitToVisible),
            },
            kind: KlineChartKind::Candles,
            drawings: vec![],
        };
        state.streams = ResolvedStream::Blocked {
            streams: vec![PersistStreamKind::Kline {
                ticker: ticker.ticker,
                timeframe: Timeframe::M15,
            }],
            reason: "Feed blocked by venue".to_string(),
            last_attempt: None,
        };
        state.status = pane::Status::Ready;
        return state;
    }

    let mut state = pane::State::default();
    let _ = state.set_content_and_streams(vec![ticker], ContentKind::CandlestickChart);
    state.status = match scenario {
        PaneScenario::Ready => pane::Status::Ready,
        PaneScenario::LoadingHistorical => pane::Status::Loading {
            info: InfoKind::FetchingKlines,
            source: pane::LoadingSource::Historical,
        },
        PaneScenario::LoadingReconnect => pane::Status::Loading {
            info: InfoKind::FetchingKlines,
            source: pane::LoadingSource::Reconnect,
        },
        PaneScenario::Stale => pane::Status::Stale("Feed stale".to_string()),
        PaneScenario::Blocked => unreachable!("blocked scenario is handled above"),
    };
    state
}

#[test]
fn views_construct_cleanly_across_resolutions_dpi_themes_and_data_states() {
    let themes = [
        ("FlowDepth Obsidian", obsidian_theme()),
        ("Flowsurface Classic", classic_theme()),
        ("Light", Theme::Light),
        ("TokyoNight", Theme::TokyoNight),
    ];
    for (label, theme) in &themes {
        assert_tokens_contrast(theme, label);
    }

    let handles = AdapterHandles::spawn_venues(
        &reqwest::Client::new(),
        std::iter::empty::<Venue>(),
        None,
    );
    let (tickers_table, _) =
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default());
    let main_window = Window::new(window::Id::unique());
    let btc = market_info("BTCUSDT");
    let stats = TickerStats {
        mark_price: Price::from_f64(64_321.5),
        daily_price_chg: 2.35,
        daily_volume: Qty::from_f64(1_250_000.0),
    };
    let layouts: Vec<crate::layout::Layout> = Vec::new();
    let tickers: FxHashMap<Ticker, Option<TickerInfo>> = FxHashMap::default();
    let palette = CommandPalette::default();

    for (width, height) in [(1920u32, 1080u32), (2560, 1440), (3840, 2160)] {
        for scale in [1.0f32, 1.25, 1.5] {
            let logical_width = width as f32 / scale;
            let logical_height = height as f32 / scale;
            assert!(
                logical_width.is_finite() && logical_height.is_finite() && logical_width > 0.0,
                "logical viewport {width}x{height} at {scale}x must be positive"
            );
            assert!(
                logical_width >= 1280.0 && logical_height >= 720.0,
                "minimum logical viewport at {width}x{height} / {scale} is {logical_width}x{logical_height}"
            );

            for preset in WorkspacePreset::ALL {
                let dashboard = crate::layout::dashboard_from_data(
                    preset.build_dashboard(None),
                    Uuid::new_v4(),
                );
                for phase in [
                    ConnectivityPhase::Online,
                    ConnectivityPhase::Connecting,
                    ConnectivityPhase::Offline,
                ] {
                    for ticker_stats in [None, Some(stats)] {
                        let health = dashboard.health_summary(main_window.id);
                        assert!(health.pane_count > 0, "preset must expose pane health");
                        let header = shell::header_view(shell::HeaderContext {
                            layout_name: preset.name(),
                            active_market: Some((btc, Some(LinkGroup::A))),
                            ticker_stats,
                            connectivity_phase: phase,
                            connected_streams: if phase == ConnectivityPhase::Offline {
                                0
                            } else {
                                2
                            },
                            expected_streams: 4,
                        });
                        let status_bar = shell::status_bar_view(shell::StatusBarContext {
                            health: health.clone(),
                            connectivity_phase: phase,
                            connected_streams: if phase == ConnectivityPhase::Offline {
                                0
                            } else {
                                2
                            },
                            expected_streams: 4,
                            offline_reason: (phase == ConnectivityPhase::Offline)
                                .then_some("websocket closed"),
                            timezone: data::UserTimezone::Utc,
                            debug_terminal_enabled: false,
                        });
                        let palette_view = palette.view(&PaletteContext {
                            layouts: &layouts,
                            active_layout: None,
                            tickers: &tickers,
                            can_toggle_maximize: true,
                            focused_is_maximized: false,
                            can_open_indicators: true,
                            debug_terminal_enabled: false,
                        });
                        let dashboard_view = dashboard.view(
                            &main_window,
                            &tickers_table,
                            data::UserTimezone::Utc,
                            true,
                        );
                        let frame: Element<'_, dashboard::Message> = container(dashboard_view)
                            .width(Length::Fixed(logical_width))
                            .height(Length::Fixed(logical_height))
                            .into();
                        let _ = (header, status_bar, palette_view, frame);
                    }
                }
            }
        }
    }

    for scenario in [
        PaneScenario::Ready,
        PaneScenario::LoadingHistorical,
        PaneScenario::LoadingReconnect,
        PaneScenario::Stale,
        PaneScenario::Blocked,
    ] {
        for width in [360.0f32, 1400.0f32] {
            for maximized in [false, true] {
                let state = scenario_state(scenario, btc);
                let (grid, pane_id) = pane_grid::State::new(state);
                let pane_state = grid.get(pane_id).expect("pane state");
                let _content = pane_state.view(
                    pane_id,
                    2,
                    true,
                    maximized,
                    main_window.id,
                    &main_window,
                    data::UserTimezone::Utc,
                    &tickers_table,
                    true,
                );
                let grid_view: Element<'_, pane::Message> =
                    pane_grid::PaneGrid::new(&grid, |id, state, _| {
                        state.view(
                            id,
                            2,
                            true,
                            maximized,
                            main_window.id,
                            &main_window,
                            data::UserTimezone::Utc,
                            &tickers_table,
                            true,
                        )
                    })
                    .into();
                let bounded: Element<'_, pane::Message> = container(grid_view)
                    .width(Length::Fixed(width))
                    .height(Length::Fixed(480.0))
                    .into();
                let _tree = Tree::new(bounded.as_widget());
            }
        }
    }
}

fn find_kline_gex_config(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => {
            if let Some(kline) = map.get("KlineChart").and_then(Value::as_object) {
                let has_gex = kline
                    .get("indicators")
                    .and_then(Value::as_array)
                    .is_some_and(|indicators| {
                        indicators
                            .iter()
                            .any(|indicator| indicator.as_str() == Some("GexLevels"))
                    });
                if has_gex {
                    return kline
                        .get("settings")
                        .and_then(|settings| settings.get("visual_config"))
                        .and_then(|visual| visual.get("Kline"));
                }
            }
            map.values().find_map(find_kline_gex_config)
        }
        Value::Array(items) => items.iter().find_map(find_kline_gex_config),
        _ => None,
    }
}

#[test]
fn gex_modes_and_presets_preserve_classic_default_and_heatmap_opt_in() {
    let default_levels = KlineConfig::default().gex_levels();
    assert_eq!(
        default_levels.visualization_mode,
        GexVisualizationMode::Classic
    );
    assert_eq!(default_levels.heatmap_palette, GexHeatmapPalette::Signed);
    assert_eq!(default_levels.heatmap_opacity, 0.78);
    assert_eq!(default_levels.heatmap_intensity, 1.0);
    assert!(default_levels.show_heatmap_legend);

    let dashboard_data = WorkspacePreset::OptionsIntelligence.build_dashboard(None);
    let leaves = leaf_panes(&dashboard_data.pane);
    let gex_overlays: Vec<_> = leaves
        .iter()
        .filter_map(|pane| match pane {
            data::Pane::KlineChart {
                indicators,
                settings,
                ..
            } if indicators.contains(&KlineIndicator::GexLevels) => Some(
                settings
                    .visual_config
                    .as_ref()
                    .and_then(VisualConfig::kline)
                    .map(|config| config.gex_levels())
                    .unwrap_or_default(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(gex_overlays.len(), 1);
    let levels = gex_overlays[0];
    assert_eq!(
        levels.visualization_mode,
        GexVisualizationMode::ExposureHeatmap
    );
    assert_eq!(levels.heatmap_palette, GexHeatmapPalette::Signed);
    assert_eq!(levels.heatmap_opacity, 0.78);
    assert_eq!(levels.heatmap_intensity, 1.0);
    assert!(levels.show_heatmap_legend);

    let encoded = serde_json::to_value(&dashboard_data).expect("preset dashboard serializes");
    let kline_json = find_kline_gex_config(&encoded).expect("serialized kline GEX config");
    assert!(
        kline_json.get("gex_levels").is_none(),
        "saved state v1 must not write the legacy top-level gex_levels key"
    );
    assert_eq!(
        kline_json["indicator_configs"]["gex_levels"]["visualization_mode"],
        "ExposureHeatmap"
    );
    let decoded: data::Dashboard =
        serde_json::from_value(encoded.clone()).expect("preset dashboard deserializes");
    assert_eq!(
        serde_json::to_value(&decoded).expect("decoded dashboard serializes"),
        encoded
    );
    let instantiated = crate::layout::dashboard_from_data(decoded, Uuid::new_v4());
    assert_eq!(instantiated.panes.len(), leaves.len());

    let legacy_levels: GexLevelsConfig =
        serde_json::from_value(legacy_gex_levels_config()).expect("legacy GEX levels config");
    assert_eq!(
        legacy_levels.visualization_mode,
        GexVisualizationMode::Classic
    );
    assert_eq!(legacy_levels.heatmap_palette, GexHeatmapPalette::Signed);
    assert_eq!(legacy_levels.heatmap_opacity, 0.78);
    assert_eq!(legacy_levels.heatmap_intensity, 1.0);
    assert!(legacy_levels.show_heatmap_legend);

    let legacy_heatmap: HeatmapConfig =
        serde_json::from_value(legacy_heatmap_config()).expect("legacy heatmap config");
    assert_eq!(
        legacy_heatmap.color_scheme,
        HeatmapColorScheme::ThemeSemantic
    );

    let legacy_theme: data::Theme =
        serde_json::from_value(json!("flowsurface")).expect("legacy theme");
    assert_eq!(legacy_theme.0.to_string(), "FlowDepth Obsidian");
}
