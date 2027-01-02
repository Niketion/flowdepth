//! Deterministic UI/UX integration checks: legacy saved-state compatibility,
//! independent-pane market isolation, and cross-resolution view construction.

use crate::{
    connector::{ResolvedStream, fetcher::InfoKind},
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
    layout::pane::{Axis, ContentKind, LinkGroup, MarketSource, Settings, VisualConfig},
    stream::PersistStreamKind,
};
use exchange::{
    Ticker, TickerInfo, TickerStats, Timeframe,
    adapter::{AdapterHandles, Exchange, StreamKind, Venue},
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
    legacy_kline_pane_with_group("A")
}

fn legacy_kline_pane_with_group(link_group: &str) -> Value {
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
            "link_group": link_group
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
            "link_group": "E"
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
            "link_group": "G"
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

    let popout_pane_h = legacy_kline_pane_with_group("H");
    let popout_pane_i = legacy_kline_pane_with_group("I");
    let popout = vec![
        json!([
            popout_pane_h,
            { "width": 800.0, "height": 600.0, "pos_x": 0.0, "pos_y": 0.0 }
        ]),
        json!([
            popout_pane_i,
            { "width": 800.0, "height": 600.0, "pos_x": 0.0, "pos_y": 0.0 }
        ]),
    ];
    let mut payload = json!({
        "saved_state_version": 1,
        "layout_manager": {
            "layouts": [
                {
                    "name": "Legacy M14",
                    "dashboard": { "pane": pane, "popout": popout }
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

fn pane_stream_tickers(pane: &data::Pane) -> Vec<Ticker> {
    let streams = match pane {
        data::Pane::KlineChart { stream_type, .. }
        | data::Pane::ShaderHeatmap { stream_type, .. }
        | data::Pane::HeatmapChart { stream_type, .. }
        | data::Pane::ComparisonChart { stream_type, .. }
        | data::Pane::TimeAndSales { stream_type, .. }
        | data::Pane::Ladder { stream_type, .. } => stream_type,
        _ => return Vec::new(),
    };
    streams.iter().map(PersistStreamKind::ticker).collect()
}

#[test]
fn legacy_saved_state_v1_preserves_themes_classic_gex_and_heatmap_defaults() {
    for group in ["A", "B", "C", "D", "E", "F", "G", "H", "I"] {
        let pane: data::Pane = serde_json::from_value(json!({
            "Starter": { "link_group": group }
        }))
        .unwrap_or_else(|err| panic!("legacy link_group {group} must deserialize: {err}"));
        let data::Pane::Starter {
            link_group: Some(parsed),
        } = pane
        else {
            panic!("legacy link_group {group} must deserialize into a LinkGroup");
        };
        assert_eq!(serde_json::to_value(parsed).unwrap(), json!(group));
    }

    let legacy_palette =
        serde_json::to_value(Theme::Dark.seed()).expect("legacy palette serializes");
    let custom_json = json!({ "name": "custom", "palette": legacy_palette });

    for (label, value, expected) in [
        ("legacy custom string", json!("custom"), obsidian_theme()),
        (
            "legacy custom object without palette",
            json!({ "name": "custom" }),
            obsidian_theme(),
        ),
        (
            "legacy custom object with palette",
            custom_json.clone(),
            obsidian_theme(),
        ),
        (
            "legacy flowsurface string",
            json!("flowsurface"),
            obsidian_theme(),
        ),
        (
            "legacy flowsurface object",
            json!({ "name": "flowsurface" }),
            obsidian_theme(),
        ),
        ("builtin light", json!("light"), Theme::Light),
        (
            "flowsurface_classic",
            json!("flowsurface_classic"),
            classic_theme(),
        ),
        ("tokyo_night", json!("tokyo_night"), Theme::TokyoNight),
    ] {
        let theme: data::Theme = serde_json::from_value(value).expect(label);
        assert_eq!(theme.0, expected, "{label}: theme deserializes");
        let restored: data::Theme =
            serde_json::from_value(serde_json::to_value(&theme).expect("theme serializes"))
                .expect("serialized theme deserializes");
        assert_eq!(restored.0, expected, "{label}: theme round-trips");
    }
    assert_eq!(
        serde_json::to_value(data::Theme(Theme::custom(
            "Custom".to_string(),
            Theme::Dark.seed(),
        )))
        .expect("non-predefined custom theme serializes"),
        json!({ "name": "flowdepth_obsidian" })
    );

    let payload = legacy_saved_state_payload(custom_json.clone(), Some(custom_json.clone()));
    let state = load_payload(&payload, "legacy-v1");
    assert_eq!(state.saved_state_version, data::CURRENT_SAVED_STATE_VERSION);
    assert_eq!(state.selected_theme.0, obsidian_theme());
    assert!(
        serde_json::to_value(&state)
            .expect("loaded state serializes")
            .get("custom_theme")
            .is_none(),
        "legacy custom_theme key must be dropped"
    );
    let window_spec = state
        .main_window
        .expect("legacy window spec must be preserved");
    assert_eq!(window_spec.width, 1920.0);
    assert_eq!(window_spec.height, 1080.0);
    assert_eq!(window_spec.pos_x, 120.0);
    assert_eq!(window_spec.pos_y, 80.0);
    assert_eq!(state.sidebar.position, data::sidebar::Position::Left);
    assert_eq!(state.timezone, data::UserTimezone::Utc);
    assert!(!state.debug_terminal_enabled);
    assert!(!state.cache_market_metadata);

    for (index, (name, value, expected)) in [
        ("light", json!("light"), Theme::Light),
        (
            "flowsurface_classic",
            json!("flowsurface_classic"),
            classic_theme(),
        ),
        ("tokyo_night", json!("tokyo_night"), Theme::TokyoNight),
        ("flowsurface", json!("flowsurface"), obsidian_theme()),
    ]
    .into_iter()
    .enumerate()
    {
        let state = load_payload(
            &legacy_saved_state_payload(value, Some(custom_json.clone())),
            &format!("legacy-v1-supported-{index}-{name}"),
        );
        assert_eq!(
            state.selected_theme.0, expected,
            "{name}: supported predefined theme must be preserved"
        );
    }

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

    for kind in [
        "KlineChart",
        "ShaderHeatmap",
        "HeatmapChart",
        "GexChart",
        "ComparisonChart",
        "Ladder",
        "TimeAndSales",
        "NewsTracker",
    ] {
        let pane = leaves
            .iter()
            .find(|pane| pane_kind(pane) == kind)
            .expect("legacy pane kind must survive load");
        assert!(
            pane_link_group(pane).is_none(),
            "{kind} obsolete link group must be cleared"
        );
    }

    for (kind, expected_ticker) in [
        ("KlineChart", market_info("BTCUSDT").ticker),
        ("ShaderHeatmap", market_info("BTCUSDT").ticker),
        ("HeatmapChart", market_info("BTCUSDT").ticker),
        ("ComparisonChart", market_info("ETHUSDT").ticker),
        ("Ladder", market_info("SOLUSDT").ticker),
        ("TimeAndSales", market_info("SOLUSDT").ticker),
    ] {
        let pane = leaves
            .iter()
            .find(|pane| pane_kind(pane) == kind)
            .expect("legacy pane kind must survive load");
        let markets = pane_stream_tickers(pane);
        assert!(
            !markets.is_empty(),
            "{kind} must preserve its market stream"
        );
        assert!(
            markets.iter().all(|ticker| *ticker == expected_ticker),
            "{kind} market selection must be preserved"
        );
    }
    let data::Pane::GexChart { underlying, .. } = leaves
        .iter()
        .find(|pane| pane_kind(pane) == "GexChart")
        .copied()
        .expect("GexChart pane")
    else {
        panic!("expected GexChart pane");
    };
    assert_eq!(*underlying, exchange::options::OptionsUnderlying::Btc);
    assert_eq!(layout.dashboard.popout.len(), 2);
    for (pane, _) in &layout.dashboard.popout {
        assert_eq!(pane_kind(pane), "KlineChart");
        assert!(
            pane_link_group(pane).is_none(),
            "popout obsolete link group must be cleared"
        );
        assert_eq!(
            pane_stream_tickers(pane),
            vec![market_info("BTCUSDT").ticker]
        );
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

    for kind in ["ShaderHeatmap", "HeatmapChart"] {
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
        assert!(
            link_group.is_none(),
            "{kind} obsolete link group must be cleared"
        );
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
        "round-trip save/load must preserve themes, panes and defaults"
    );
    let roundtrip_leaves = leaf_panes(&roundtrip.layout_manager.layouts[0].dashboard.pane);
    assert_eq!(roundtrip_leaves.len(), leaves.len());
    for kind in [
        "KlineChart",
        "ShaderHeatmap",
        "HeatmapChart",
        "GexChart",
        "ComparisonChart",
        "Ladder",
        "TimeAndSales",
        "NewsTracker",
    ] {
        let pane = roundtrip_leaves
            .iter()
            .find(|pane| pane_kind(pane) == kind)
            .expect("round-trip pane kind preserved");
        assert!(
            pane_link_group(pane).is_none(),
            "{kind} obsolete link group must stay cleared after round trip"
        );
    }
    let roundtrip_popout = &roundtrip.layout_manager.layouts[0].dashboard.popout;
    assert_eq!(roundtrip_popout.len(), 2);
    for (pane, _) in roundtrip_popout {
        assert!(pane_link_group(pane).is_none());
    }

    let persistence_dir = TempDir::new("legacy-v1-theme-persistence");
    let persistence_path = persistence_dir.path().join("saved-state.json");
    let persisted = data::State::from_parts(
        state.layout_manager.clone(),
        data::Theme(Theme::TokyoNight),
        state.main_window,
        state.timezone,
        state.sidebar.clone(),
        state.scale_factor,
        state.audio_cfg.clone(),
        state.network.clone(),
        state.size_in_quote_ccy,
        state.debug_terminal_enabled,
        state.cache_market_metadata,
    );
    let serialized = serde_json::to_string(&persisted).expect("persisted state serializes");
    data::write_json_to_file_atomic_at(&serialized, &persistence_path)
        .expect("write persisted saved-state.json");
    let restored = match data::load_saved_state_from_path(&persistence_path) {
        StateLoadOutcome::Loaded(state) => state,
        StateLoadOutcome::Recovered { warnings, .. } => {
            panic!("unexpected persistence recovery warnings: {warnings:?}")
        }
        _ => panic!("persisted saved state did not load cleanly"),
    };
    assert_eq!(restored.selected_theme.0, Theme::TokyoNight);
}

fn kline_pane(ticker: Ticker, link_group: Option<LinkGroup>) -> data::Pane {
    data::Pane::KlineChart {
        layout: ViewConfig {
            splits: vec![0.8],
            autoscale: Some(Autoscale::FitToVisible),
        },
        kind: KlineChartKind::Candles,
        drawings: vec![],
        drawings_by_ticker: Vec::new(),
        stream_type: vec![PersistStreamKind::Kline {
            ticker,
            timeframe: Timeframe::M15,
        }],
        settings: Settings {
            selected_basis: Some(Basis::Time(Timeframe::M15)),
            tick_multiply: None,
            visual_config: None,
            market_source: Default::default(),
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
        ResolvedStream::Ready(streams) | ResolvedStream::PartiallyReady { ready: streams, .. } => {
            streams.first().map(|stream| stream.ticker_info().ticker)
        }
        ResolvedStream::Waiting { streams, .. } | ResolvedStream::Blocked { streams, .. } => {
            streams.first().map(PersistStreamKind::ticker)
        }
    }
}

fn pane_ids_for_ticker(dashboard: &Dashboard, ticker: Ticker) -> Vec<pane_grid::Pane> {
    dashboard
        .panes
        .iter()
        .filter_map(|(pane_id, state)| (pane_ticker(state) == Some(ticker)).then_some(*pane_id))
        .collect()
}

#[test]
fn independent_pane_market_switch_isolates_other_panes_and_preserves_stream_deduplication() {
    let btc = market_info("BTCUSDT");
    let eth = market_info("ETHUSDT");
    let sol = market_info("SOLUSDT");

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
            kline_pane(eth.ticker, Some(LinkGroup::A)),
        ),
        popout: vec![],
    };
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    assert_eq!(dashboard.panes.len(), 3);

    let main_window = window::Id::unique();
    let handles =
        AdapterHandles::spawn_venues(&reqwest::Client::new(), std::iter::empty::<Venue>(), None);

    let metadata = [btc, eth];
    let resolved = dashboard
        .panes
        .iter()
        .map(|(_, state)| {
            let streams = state
                .streams
                .clone()
                .into_waiting()
                .into_iter()
                .flat_map(|stream| {
                    stream
                        .into_stream_kinds(|ticker| {
                            metadata.iter().copied().find(|info| info.ticker == *ticker)
                        })
                        .expect("legacy stream metadata")
                })
                .collect::<Vec<_>>();
            (state.unique_id(), streams)
        })
        .collect::<Vec<_>>();
    for (pane_id, streams) in resolved {
        let _ = dashboard.resolve_streams(main_window, pane_id, streams);
    }

    let btc_panes = pane_ids_for_ticker(&dashboard, btc.ticker);
    assert_eq!(btc_panes.len(), 2);
    let pane_one = btc_panes[0];
    let pane_two = btc_panes[1];
    let eth_panes = pane_ids_for_ticker(&dashboard, eth.ticker);
    assert_eq!(eth_panes.len(), 1);
    let pane_three = eth_panes[0];

    let btc_kline = StreamKind::Kline {
        ticker_info: btc,
        timeframe: Timeframe::M15,
    };
    let sol_kline = StreamKind::Kline {
        ticker_info: sol,
        timeframe: Timeframe::M15,
    };
    let kline_count = |streams: &[StreamKind], ticker: Ticker| {
        streams
            .iter()
            .filter(|stream| {
                matches!(
                    stream,
                    StreamKind::Kline {
                        ticker_info,
                        timeframe,
                    } if ticker_info.ticker == ticker && *timeframe == Timeframe::M15
                )
            })
            .count()
    };

    let streams = dashboard.pane_streams();
    assert_eq!(
        kline_count(&streams, btc.ticker),
        1,
        "both BTCUSDT panes must share one deduplicated kline stream"
    );
    assert!(streams.contains(&btc_kline));
    assert_eq!(dashboard.subscriber_count_for_bench(&btc_kline), 2);

    dashboard.focus = Some((main_window, pane_one));
    let _ = dashboard.switch_active_pane_ticker(&handles, main_window, sol);
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_one).unwrap()),
        Some(sol.ticker)
    );
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_two).unwrap()),
        Some(btc.ticker),
        "switching one pane must not change another pane from the same legacy link group"
    );
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_three).unwrap()),
        Some(eth.ticker),
        "switching one pane must not change unrelated panes"
    );

    let streams = dashboard.pane_streams();
    assert_eq!(kline_count(&streams, sol.ticker), 1);
    assert_eq!(kline_count(&streams, btc.ticker), 1);
    assert_eq!(kline_count(&streams, eth.ticker), 1);

    dashboard.focus = Some((main_window, pane_two));
    let _ = dashboard.switch_active_pane_ticker(&handles, main_window, sol);
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_two).unwrap()),
        Some(sol.ticker)
    );
    assert_eq!(
        pane_ticker(dashboard.panes.get(pane_three).unwrap()),
        Some(eth.ticker)
    );
    let streams = dashboard.pane_streams();
    assert_eq!(
        kline_count(&streams, sol.ticker),
        1,
        "both SOLUSDT panes must share one deduplicated kline stream"
    );
    assert_eq!(
        kline_count(&streams, btc.ticker),
        0,
        "BTCUSDT stream must be removed after its last pane switched"
    );
    assert_eq!(dashboard.subscriber_count_for_bench(&sol_kline), 2);
    assert_eq!(dashboard.subscriber_count_for_bench(&btc_kline), 0);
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
            drawings_by_ticker: Default::default(),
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

    let handles =
        AdapterHandles::spawn_venues(&reqwest::Client::new(), std::iter::empty::<Venue>(), None);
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
                            brand_mark: crate::style::brand::mark_variant_for_theme(
                                &obsidian_theme(),
                            ),
                            active_market: Some(btc),
                            active_pane_title: Some("Candlestick"),
                            ticker_stats,
                            connectivity_phase: phase,
                            connected_streams: if phase == ConnectivityPhase::Offline {
                                0
                            } else {
                                2
                            },
                            expected_streams: 4,
                            menu_open: false,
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
                            debug_terminal_enabled: false,
                            active_venue: Some(Venue::Binance),
                            now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
                        });
                        let palette_view = palette.view(&PaletteContext {
                            layouts: &layouts,
                            active_layout: None,
                            tickers: &tickers,
                            can_toggle_maximize: true,
                            focused_is_maximized: false,
                            can_open_indicators: true,
                            debug_terminal_enabled: false,
                            available_height: 720.0,
                        });
                        let dashboard_view = dashboard.view(
                            &main_window,
                            &tickers_table,
                            data::UserTimezone::Utc,
                            true,
                            crate::style::motion::MotionContext::new(
                                data::MotionPreference::Standard,
                                true,
                                std::time::Instant::now(),
                            ),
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
                    None,
                    crate::style::motion::MotionContext::new(
                        data::MotionPreference::Standard,
                        true,
                        std::time::Instant::now(),
                    ),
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
                            None,
                            crate::style::motion::MotionContext::new(
                                data::MotionPreference::Standard,
                                true,
                                std::time::Instant::now(),
                            ),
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

fn visual_btc_info() -> TickerInfo {
    TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.1,
        0.001,
        None,
    )
}

fn visual_end_ms() -> u64 {
    // 2025-01-01T00:00:00Z, aligned to 15m, 1h and 90m buckets.
    1_735_689_600_000
}

const VISUAL_GEX_BUCKET_MS: u64 = 15 * 60 * 1_000;
const VISUAL_GEX_BUCKET_COUNT: usize = 64;

fn visual_base_price(symbol: &str) -> f64 {
    let symbol = symbol.to_ascii_uppercase();
    if symbol.starts_with("BTC") {
        50_000.0
    } else if symbol.starts_with("ETH") {
        3_100.0
    } else if symbol.starts_with("SOL") {
        185.0
    } else {
        100.0
    }
}

fn visual_candles(
    info: TickerInfo,
    timeframe: Timeframe,
    end_ms: u64,
    count: usize,
    base: f64,
    amplitude: f64,
) -> Vec<exchange::Kline> {
    let interval = timeframe.to_milliseconds();
    let mut bars = Vec::with_capacity(count);
    let mut previous_close = base;
    for index in 0..count {
        let phase = index as f64 / count.saturating_sub(1).max(1) as f64;
        let wave = (phase * std::f64::consts::TAU * 1.35).sin() * amplitude * 0.92;
        let jitter = ((index * 37 % 11) as f64 - 5.0) * amplitude * 0.012;
        let open = previous_close;
        let close = (base + wave + jitter).clamp(base - amplitude, base + amplitude);
        let wick_top = amplitude * 0.035 + ((index * 7 % 5) as f64) * amplitude * 0.008;
        let wick_bottom = amplitude * 0.035 + ((index * 5 % 4) as f64) * amplitude * 0.008;
        let high = (open.max(close) + wick_top).min(base + amplitude);
        let low = (open.min(close) - wick_bottom).max(base - amplitude);
        let buy = 180.0 + ((index * 13 % 7) as f64) * 37.0 + wave.abs().min(amplitude) * 0.06;
        let sell = 140.0 + ((index * 17 % 6) as f64) * 41.0 + wave.abs().min(amplitude) * 0.05;
        let time = end_ms.saturating_sub(count.saturating_sub(1 + index) as u64 * interval);
        bars.push(exchange::Kline::new(
            time,
            open,
            high,
            low,
            close,
            exchange::Volume::BuySell(Qty::from_f64(buy), Qty::from_f64(sell)),
            info.min_ticksize,
        ));
        previous_close = close;
    }
    bars
}

fn visual_btc_net_gex_for_relative_strike(relative_strike: i32) -> f64 {
    match relative_strike {
        2 => 8_400_000.0,
        3 => 7_200_000.0,
        -1 => 1_300_000.0,
        0 => 2_100_000.0,
        1 => 1_700_000.0,
        -6 => -8_800_000.0,
        -5 => -7_400_000.0,
        -3 => -2_000_000.0,
        // Keep 48,000 below the zone threshold so 48,500 is its own zone and can fade.
        -4 => -260_000.0,
        -2 => 420_000.0,
        4 => 520_000.0,
        5 => 240_000.0,
        6 => 120_000.0,
        -7 => -150_000.0,
        -8 => -280_000.0,
        -9 => 90_000.0,
        -10 => -120_000.0,
        _ => 0.0,
    }
}

fn visual_btc_gex_regime_factor(bucket: usize, relative_strike: i32) -> f64 {
    // Regime plateaus with a small smooth ripple. The ripple stays inside the
    // heatmap run-merge tolerance so each regime forms long horizontal bands;
    // the regime boundaries create the visible temporal transitions.
    let factor = match bucket {
        0..=15 => match relative_strike {
            2 => 1.00,
            3 => 1.12,
            1 => 0.95,
            0 => 0.92,
            -1 => 0.88,
            -2 => 0.80,
            -6 => 0.82,
            -5 => 0.84,
            -3 => 1.00,
            _ => 1.0,
        },
        16..=43 => match relative_strike {
            2 => 0.62,
            3 => 0.44,
            1 => 1.10,
            0 => 1.16,
            -1 => 1.22,
            -2 => 1.10,
            -6 => 1.30,
            -5 => 1.46,
            -3 => 1.02,
            _ => 1.0,
        },
        _ => match relative_strike {
            2 => 1.10,
            3 => 1.18,
            1 => 1.00,
            0 => 0.98,
            -1 => 0.96,
            -2 => 0.82,
            -6 => 0.88,
            -5 => 0.92,
            _ => 1.0,
        },
    };
    let breath = 1.0 + 0.008 * ((bucket as f64 * 0.47) + f64::from(relative_strike) * 0.91).sin();
    factor * breath
}

fn visual_gex_snapshot(
    underlying: exchange::options::OptionsUnderlying,
    observed_at: u64,
    index: usize,
) -> std::sync::Arc<data::chart::gex::GexSnapshot> {
    use data::chart::gex::{
        GammaVegaMetrics, GexExpiryFilter, GexGammaProvenance, GexGammaSource, GexSignModel,
        GexSnapshot, GexStrike, IntrinsicStressMetrics,
    };
    use exchange::options::{OptionsProvider, OptionsUnderlying};
    use std::sync::Arc;

    let (base_spot, step) = match underlying {
        OptionsUnderlying::Btc => (50_000.0, 500.0),
        OptionsUnderlying::Eth => (3_100.0, 50.0),
        OptionsUnderlying::Sol => (185.0, 5.0),
        OptionsUnderlying::Gld => (245.0, 5.0),
        OptionsUnderlying::Ndx => (20_000.0, 250.0),
    };
    let is_btc = underlying == OptionsUnderlying::Btc;
    let source_spot = if is_btc {
        match index {
            0..=15 => 50_650.0 - 8.0 * index as f64,
            16..=35 => 48_200.0 + 6.0 * (index - 16) as f64,
            36..=43 => 48_250.0,
            _ => 51_050.0 + 10.0 * (index - 44) as f64,
        }
    } else {
        base_spot + (index.min(9) as f64 - 4.5) * base_spot * 0.001
    };
    let strike_prices: Vec<f64> = if is_btc {
        (45_000..=53_000).step_by(500).map(f64::from).collect()
    } else {
        (-8..=8)
            .map(|offset| base_spot + f64::from(offset) * step)
            .collect()
    };
    let scale = if is_btc {
        match index {
            0..=15 => 0.98 + 0.002 * index as f64,
            16..=43 => 1.04 + 0.002 * (index - 16) as f64,
            _ => 1.08 + 0.003 * (index - 44) as f64,
        }
    } else {
        0.88 + 0.028 * index.min(9) as f64
    };
    let mut strikes = Vec::with_capacity(strike_prices.len());
    let mut net_sum = 0.0f64;
    let mut abs_sum = 0.0f64;
    let mut max_abs = 0.0f64;
    for strike in strike_prices {
        if is_btc && (strike - 48_500.0).abs() < f64::EPSILON && index > 32 {
            continue;
        }
        let relative = ((strike - base_spot) / step).round() as i32;
        let net = visual_btc_net_gex_for_relative_strike(relative)
            * scale
            * if is_btc {
                visual_btc_gex_regime_factor(index, relative)
            } else {
                1.0
            };
        let call_gex = net.max(0.0);
        let put_gex = net.min(0.0);
        let absolute = net.abs();
        net_sum += net;
        abs_sum += absolute;
        max_abs = max_abs.max(absolute);
        strikes.push(GexStrike {
            strike,
            call_gex_1pct: call_gex,
            put_gex_1pct: put_gex,
            net_gex_1pct: net,
            absolute_gamma_1pct: absolute,
            call_open_interest: 1_200.0 + call_gex / 1_200.0 + (relative.abs() as f64) * 12.0,
            put_open_interest: 1_200.0 + (-put_gex) / 1_200.0 + (relative.abs() as f64) * 10.0,
            expiration_count: if absolute > 1_000_000.0 { 4 } else { 2 },
            gamma_provenance: GexGammaProvenance::Derived,
        });
    }
    let call_wall = base_spot + 2.0 * step;
    let put_wall = base_spot - 6.0 * step;
    Arc::new(GexSnapshot {
        provider: OptionsProvider::Deribit,
        underlying,
        model: GexSignModel::CallPutOiProxy,
        expiry_filter: GexExpiryFilter::SevenDays,
        gamma_source: GexGammaSource::BlackScholesDerived,
        gamma_provenance: GexGammaProvenance::Derived,
        source_spot,
        observed_at: exchange::UnixMs::new(observed_at),
        calculated_at: exchange::UnixMs::new(observed_at),
        net_gex_1pct: Some(net_sum),
        absolute_gex_1pct: abs_sum,
        call_wall: Some(call_wall),
        put_wall: Some(put_wall),
        gamma_flip: Some(base_spot - 2.5 * step),
        intrinsic_stress: IntrinsicStressMetrics::default(),
        gamma_vega: GammaVegaMetrics::default(),
        strikes: strikes.into(),
        expiry_strikes: Arc::from([]),
        scenario_curve: Arc::from([]),
        scale_p95: max_abs.max(1.0),
        proxy: None,
    })
}

fn visual_gex_history() -> Vec<std::sync::Arc<data::chart::gex::GexSnapshot>> {
    let end = visual_end_ms();
    let outage = 36..44;
    // 64 consecutive 15m buckets ending at the last closed bucket before `end`,
    // with buckets 36..44 skipped for a clean two-hour outage gap.
    (0..VISUAL_GEX_BUCKET_COUNT)
        .filter(|bucket| !outage.contains(bucket))
        .map(|bucket| {
            let age_buckets = (VISUAL_GEX_BUCKET_COUNT - bucket) as u64;
            let observed_at = end.saturating_sub(age_buckets * VISUAL_GEX_BUCKET_MS);
            visual_gex_snapshot(
                exchange::options::OptionsUnderlying::Btc,
                observed_at,
                bucket,
            )
        })
        .collect()
}

fn visual_gex_trades(bars: &[exchange::Kline]) -> Vec<exchange::Trade> {
    let mut trades = Vec::with_capacity(bars.len() * 15);
    let mut next_id = 1u64;
    let bubble_window_start = bars.len().saturating_sub(5);
    for (bar_index, bar) in bars.iter().enumerate() {
        let high = bar.high.to_f64();
        let low = bar.low.to_f64();
        let span = (high - low).max(1.0);
        let in_bubble_window = bar_index >= bubble_window_start;
        let skew = ((bar_index as f64 * 0.61).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        for level in 0..5usize {
            let fraction = [0.08, 0.28, 0.50, 0.72, 0.92][level];
            let price = ((low + span * fraction) * 10.0).round() / 10.0;
            let total_qty = if in_bubble_window {
                [54.0, 7.0, 118.0, 5.0, 172.0][level]
                    * (1.0 + 0.08 * ((bar_index * 3 + level) % 4) as f64)
            } else {
                let level_weight = match level {
                    0 | 1 => 0.8 + 1.4 * (1.0 - skew),
                    3 | 4 => 0.8 + 1.4 * skew,
                    _ => 1.0,
                };
                (4.0 + ((bar_index * 7 + level * 3) % 9) as f64) * level_weight
            };
            for (trade_index, portion) in [0.42, 0.33, 0.25].into_iter().enumerate() {
                let is_sell = match level {
                    0 | 2 => trade_index == 2,
                    4 => trade_index != 1,
                    _ => trade_index == 1,
                };
                let time = bar.time.as_u64() + level as u64 * 2_000 + trade_index as u64 * 120;
                trades.push(exchange::Trade {
                    id: Some(next_id),
                    time: exchange::UnixMs::new(time),
                    is_sell,
                    price: Price::from_f64(price),
                    qty: Qty::from_f64((total_qty * portion).max(0.01)),
                });
                next_id += 1;
            }
        }
    }
    trades
}

fn visual_proxy_snapshot(
    last: &std::sync::Arc<data::chart::gex::GexSnapshot>,
) -> std::sync::Arc<data::chart::gex::GexSnapshot> {
    use data::chart::gex::{GexProxyMetadata, GexProxyStrikeMapping};
    use std::sync::Arc;

    let source_symbol = "GLD".to_owned();
    let target_symbol = "BTCUSDT".to_owned();
    let source_spot = 245.0;
    let multiplier = source_spot / last.source_spot;
    let mut snapshot = (**last).clone();
    snapshot.proxy = Some(GexProxyMetadata {
        source_symbol,
        target_symbol,
        source_spot,
        target_spot: last.source_spot,
        target_observed_at: Some(last.observed_at),
        resolved_expirations: vec!["2025-01-03".to_owned()].into(),
        strike_mappings: last
            .strikes
            .iter()
            .map(|strike| GexProxyStrikeMapping {
                source_strike: strike.strike * multiplier,
                mapped_strike: strike.strike,
            })
            .collect::<Vec<_>>()
            .into(),
    });
    Arc::new(snapshot)
}

fn visual_configure_kline_bounds(
    chart: &mut crate::chart::kline::KlineChart,
    bounds: iced::Rectangle,
    bars: usize,
) {
    use crate::chart::Chart as _;

    crate::chart::update(chart, &crate::chart::Message::BoundsChanged(bounds));
    let (target, current) = match chart.kind() {
        KlineChartKind::Candles => (
            ((bounds.width - 90.0).max(60.0) / bars.max(1) as f32).clamp(1.0, 16.0),
            4.0,
        ),
        KlineChartKind::Footprint { .. } => (
            ((bounds.width - 140.0).max(60.0) / 5.5).clamp(80.0, 360.0),
            80.0,
        ),
    };
    if (target - current).abs() > 0.05 {
        let delta = (target / current - 1.0) * 20.0;
        crate::chart::update(chart, &crate::chart::Message::XScaling(delta, 0.0, false));
    }
    let coords = chart.autoscaled_coords();
    crate::chart::update(
        chart,
        &crate::chart::Message::Translated(iced::Vector::new(coords.x, 0.0)),
    );
}

fn visual_tick_aligned_depth(base: f64, step: f64, levels: usize) -> exchange::depth::Depth {
    let mut depth = exchange::depth::Depth::default();
    if !(step.is_finite() && step > 0.0) {
        return depth;
    }
    let anchor = (base / step).round() * step;
    for level in 1..=levels {
        let offset = level as f64 * step;
        let bid_qty = if level == 5 {
            12.0
        } else {
            0.5 + ((level * 7 + 3) % 11) as f64 * 0.72
        };
        let ask_qty = if level == 7 {
            11.5
        } else {
            0.5 + ((level * 5 + 1) % 10) as f64 * 0.78
        };
        depth
            .bids
            .insert(Price::from_f64(anchor - offset), Qty::from_f64(bid_qty));
        depth
            .asks
            .insert(Price::from_f64(anchor + offset), Qty::from_f64(ask_qty));
    }
    depth
}

fn visual_tick_aligned_trades(
    base: f64,
    step: exchange::unit::PriceStep,
    end_ms: u64,
    count: usize,
) -> Vec<exchange::Trade> {
    let anchor = Price::from_f64(base).round_to_step(step);
    (0..count)
        .map(|index| {
            let offset_steps = (index * 7 % 9) as i64 - 4;
            exchange::Trade {
                id: Some(index as u64 + 1),
                time: exchange::UnixMs::new(end_ms.saturating_sub((count - index) as u64 * 1_000)),
                is_sell: index % 2 == 0,
                price: anchor.add_steps(offset_steps, step),
                qty: Qty::from_f64(0.25 + ((index * 3) % 5) as f64 * 0.15),
            }
        })
        .collect()
}

fn visual_synthetic_depth(base: f64) -> exchange::depth::Depth {
    let step = (base * 0.0002).max(0.01);
    let mut depth = exchange::depth::Depth::default();
    for level in 1..=24 {
        let offset = f64::from(level) * step;
        depth.bids.insert(
            Price::from_f64(base - offset),
            Qty::from_f64(2.5 + f64::from((level * 7) % 9) * 0.9),
        );
        depth.asks.insert(
            Price::from_f64(base + offset),
            Qty::from_f64(2.0 + f64::from((level * 5) % 8) * 1.0),
        );
    }
    depth
}

fn visual_comparison_candles(
    info: TickerInfo,
    timeframe: Timeframe,
    end_ms: u64,
    count: usize,
    base: f64,
    end_pct: f64,
    wave_pct: f64,
    wave_cycles: f64,
) -> Vec<exchange::Kline> {
    let interval = timeframe.to_milliseconds();
    let mut bars = Vec::with_capacity(count);
    let mut previous_close = base;
    let wave_end = (std::f64::consts::TAU * wave_cycles).sin();
    for index in 0..count {
        let phase = index as f64 / count.saturating_sub(1).max(1) as f64;
        let trend = end_pct / 100.0 * phase;
        let wave = wave_pct / 100.0
            * ((phase * std::f64::consts::TAU * wave_cycles).sin() - phase * wave_end);
        let envelope = (phase * std::f64::consts::PI).sin();
        let jitter = ((index * 37 % 11) as f64 - 5.0) * 0.0003 * envelope;
        let close = base * (1.0 + trend + wave + jitter);
        let open = previous_close;
        let wick = base * (0.0012 + ((index * 7 % 5) as f64) * 0.0002) * envelope.max(0.35);
        let high = open.max(close) + wick;
        let low = open.min(close) - wick;
        let buy = 180.0 + ((index * 13 % 7) as f64) * 37.0;
        let sell = 140.0 + ((index * 17 % 6) as f64) * 41.0;
        let time = end_ms.saturating_sub(count.saturating_sub(1 + index) as u64 * interval);
        bars.push(exchange::Kline::new(
            time,
            open,
            high,
            low,
            close,
            exchange::Volume::BuySell(Qty::from_f64(buy), Qty::from_f64(sell)),
            info.min_ticksize,
        ));
        previous_close = close;
    }
    bars
}

fn visual_synthetic_trades(base: f64, end_ms: u64, count: usize) -> Vec<exchange::Trade> {
    (0..count)
        .map(|index| {
            let offset = ((index * 7 % 9) as f64 - 4.0) * base * 0.00005;
            exchange::Trade {
                id: Some(index as u64 + 1),
                time: exchange::UnixMs::new(end_ms.saturating_sub((count - index) as u64 * 1_000)),
                is_sell: index % 2 == 0,
                price: Price::from_f64(base + offset),
                qty: Qty::from_f64(0.25 + ((index * 3) % 5) as f64 * 0.15),
            }
        })
        .collect()
}

fn visual_prime_dashboard(dashboard: &mut Dashboard, logical_w: f32, logical_h: f32) {
    use data::chart::gex::GexFreshness;
    use exchange::options::OptionsUnderlying;

    let end = visual_end_ms();
    for (_, pane) in dashboard.panes.iter_mut() {
        let kind = pane.content.kind();
        if kind == ContentKind::GexChart {
            if let pane::Content::Gex {
                chart: Some(chart),
                underlying,
                ..
            } = &mut pane.content
            {
                let base = match underlying {
                    OptionsUnderlying::Btc => 50_000.0,
                    OptionsUnderlying::Eth => 3_100.0,
                    OptionsUnderlying::Sol => 185.0,
                    OptionsUnderlying::Gld => 245.0,
                    OptionsUnderlying::Ndx => 20_000.0,
                };
                chart.set_snapshot(
                    Some(visual_gex_snapshot(
                        *underlying,
                        end,
                        VISUAL_GEX_BUCKET_COUNT - 1,
                    )),
                    GexFreshness::Fresh,
                    None,
                );
                chart.insert_depth(&visual_synthetic_depth(base), exchange::UnixMs::new(end));
            }
            continue;
        }
        if kind == ContentKind::NewsTracker {
            if let pane::Content::News(news) = &mut pane.content {
                news.seed_visual_fixture();
            }
            continue;
        }
        if kind == ContentKind::Starter {
            continue;
        }
        let mut tickers = Vec::new();
        match &pane.streams {
            ResolvedStream::Waiting { streams, .. } | ResolvedStream::Blocked { streams, .. } => {
                tickers.extend(streams.iter().map(PersistStreamKind::ticker));
            }
            ResolvedStream::PartiallyReady { configured, .. } => {
                tickers.extend(configured.iter().map(PersistStreamKind::ticker));
            }
            ResolvedStream::Ready(streams) => {
                tickers.extend(streams.iter().map(|stream| stream.ticker_info().ticker));
            }
        }
        let mut unique_tickers: Vec<Ticker> = Vec::new();
        for ticker in tickers {
            if !unique_tickers.contains(&ticker) {
                unique_tickers.push(ticker);
            }
        }
        if kind != ContentKind::ComparisonChart {
            unique_tickers.truncate(1);
        }
        if unique_tickers.is_empty() {
            continue;
        }
        let infos: Vec<TickerInfo> = unique_tickers
            .iter()
            .map(|ticker| TickerInfo::new(*ticker, 0.01, 0.001, None))
            .collect();
        let info = infos[0];
        let streams = pane.set_content_and_streams(infos, kind);
        pane.streams = ResolvedStream::Ready(streams);
        let symbol = info.ticker.display_symbol().unwrap_or("BTCUSDT").to_owned();
        let base = visual_base_price(&symbol);
        let kline_meta = match &pane.content {
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } => {
                let timeframe = match chart.basis() {
                    Basis::Time(timeframe) => Some(timeframe),
                    Basis::Tick(_) => None,
                };
                timeframe.map(|timeframe| {
                    (
                        timeframe,
                        matches!(chart.kind(), KlineChartKind::Footprint { .. }),
                        indicators.contains(&KlineIndicator::GexLevels),
                    )
                })
            }
            _ => None,
        };
        if let Some((timeframe, is_footprint, has_gex)) = kline_meta {
            let count = if is_footprint { 90 } else { 140 };
            let bars = visual_candles(info, timeframe, end, count, base, base * 0.035);
            pane.insert_hist_klines(None, timeframe, info, &bars);
            if let pane::Content::Kline {
                chart: Some(chart), ..
            } = &mut pane.content
            {
                if has_gex {
                    let history = visual_gex_history();
                    let last = history.last().cloned();
                    chart.set_gex_overlay_data(
                        last,
                        history,
                        GexFreshness::Fresh,
                        None,
                        Vec::new(),
                        GexFreshness::Loading,
                        None,
                        None,
                        GexFreshness::Loading,
                    );
                }
                let (width, height) = if is_footprint {
                    (logical_w * 0.33, logical_h * 0.24)
                } else {
                    (logical_w * 0.33, logical_h * 0.34)
                };
                visual_configure_kline_bounds(
                    chart.as_mut(),
                    iced::Rectangle::with_size(iced::Size::new(
                        width.max(240.0),
                        height.max(160.0),
                    )),
                    bars.len(),
                );
                if is_footprint {
                    let tick = chart.tick_size();
                    let interval = timeframe.to_milliseconds();
                    let recent = &bars[bars.len().saturating_sub(8)..];
                    let trades_per_bar = 32usize;
                    let mut fp_trades = Vec::with_capacity(recent.len() * trades_per_bar);
                    for (bar_offset, bar) in recent.iter().enumerate() {
                        let low = bar.low.to_f64();
                        let high = bar.high.to_f64();
                        let bar_start = bar.time.as_u64();
                        for index in 0..trades_per_bar {
                            let fraction = ((index * 7 + 3) % 11) as f64 / 10.0;
                            let price = low + (high - low) * fraction;
                            let time = bar_start
                                + (index as u64 * interval / trades_per_bar as u64)
                                    .min(interval.saturating_sub(1));
                            fp_trades.push(exchange::Trade {
                                id: Some((bar_offset * trades_per_bar + index) as u64 + 1),
                                time: exchange::UnixMs::new(time),
                                is_sell: (index * 3 + bar_offset) % 5 < 2,
                                price: Price::from_f64(price).round_to_step(tick),
                                qty: Qty::from_f64(
                                    0.08 + ((index * 3 + bar_offset * 2) % 11) as f64 * 0.14,
                                ),
                            });
                        }
                    }
                    chart.insert_trades(&fp_trades);
                }
            }
            continue;
        }
        if matches!(pane.content, pane::Content::Comparison(_)) {
            if let pane::Content::Comparison(Some(chart)) = &mut pane.content {
                let timeframe = chart.timeframe;
                let series_infos = chart.selected_tickers().to_vec();
                for (index, series_info) in series_infos.iter().enumerate() {
                    let symbol = series_info
                        .ticker
                        .display_symbol()
                        .unwrap_or("BTCUSDT")
                        .to_owned();
                    let base = visual_base_price(&symbol);
                    let (end_pct, wave_pct, wave_cycles) = if index == 0 {
                        (1.40, 0.50, 1.25)
                    } else {
                        (-0.80, 0.25, 2.0)
                    };
                    let bars = visual_comparison_candles(
                        *series_info,
                        timeframe,
                        end,
                        100,
                        base,
                        end_pct,
                        wave_pct,
                        wave_cycles,
                    );
                    chart.insert_history(Uuid::new_v4(), *series_info, &bars);
                }
            }
            continue;
        }
        match &mut pane.content {
            pane::Content::ShaderHeatmap {
                chart: Some(shader),
                ..
            } => {
                let step = (base * 0.0001).max(0.05);
                let trades = visual_synthetic_trades(base, end, 24);
                for offset in 0..60u64 {
                    let t = end.saturating_sub((59 - offset) * 500);
                    let depth = visual_tick_aligned_depth(base, step, 32);
                    shader.insert_depth(&depth, exchange::UnixMs::new(t));
                    shader.insert_trades(&trades, exchange::UnixMs::new(t));
                }
            }
            pane::Content::Ladder(Some(ladder)) => {
                let tick = ladder.tick_size();
                let depth = visual_tick_aligned_depth(base, tick.to_f64_lossy(), 28);
                let trades = visual_tick_aligned_trades(base, tick, end, 32);
                ladder.insert_depth(&depth, exchange::UnixMs::new(end));
                ladder.insert_trades(&trades);
            }
            pane::Content::TimeAndSales(Some(tas)) => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(end, |duration| duration.as_millis() as u64);
                let trades = visual_synthetic_trades(base, now_ms, 30);
                dashboard
                    .market
                    .push_trades(info, trades.into_boxed_slice());
                tas.sync_live(dashboard.market.store());
            }
            _ => {}
        }
    }
}

fn render_visual_element<M>(
    renderer: &mut iced::Renderer,
    element: &mut Element<'_, M>,
    theme: &Theme,
    logical: iced::Size,
    physical: iced::Size<u32>,
    scale_factor: f32,
    out_dir: &Path,
    stem: &str,
    cursor: iced::mouse::Cursor,
) {
    render_visual_element_with_scroll(
        renderer,
        element,
        theme,
        logical,
        physical,
        scale_factor,
        out_dir,
        stem,
        cursor,
        None,
    );
}

fn render_visual_element_scrolled<M>(
    renderer: &mut iced::Renderer,
    element: &mut Element<'_, M>,
    theme: &Theme,
    logical: iced::Size,
    physical: iced::Size<u32>,
    scale_factor: f32,
    out_dir: &Path,
    stem: &str,
    cursor: iced::mouse::Cursor,
    scroll_at: iced::Point,
    scroll_steps: usize,
    scroll_step_y: f32,
) {
    render_visual_element_with_scroll(
        renderer,
        element,
        theme,
        logical,
        physical,
        scale_factor,
        out_dir,
        stem,
        cursor,
        Some((scroll_at, scroll_steps, scroll_step_y)),
    );
}

fn render_visual_element_with_scroll<M>(
    renderer: &mut iced::Renderer,
    element: &mut Element<'_, M>,
    theme: &Theme,
    logical: iced::Size,
    physical: iced::Size<u32>,
    scale_factor: f32,
    out_dir: &Path,
    stem: &str,
    cursor: iced::mouse::Cursor,
    scroll: Option<(iced::Point, usize, f32)>,
) {
    use iced::advanced::{
        Layout, layout as widget_layout,
        renderer::{Headless, Renderer as _},
        widget::Tree,
    };

    let bounds = iced::Rectangle::with_size(logical);
    renderer.reset(bounds);
    let mut tree = Tree::new(element.as_widget());
    tree.diff(element.as_widget_mut());
    let node = element.as_widget_mut().layout(
        &mut tree,
        renderer,
        &widget_layout::Limits::new(iced::Size::ZERO, bounds.size()),
    );
    let headless = iced_core::window::Headless;
    if let Some((point, steps, step_y)) = scroll {
        let scroll_cursor = iced::mouse::Cursor::Available(point);
        for _ in 0..steps {
            let mut bus = iced_core::shell::Bus::new();
            let mut shell =
                iced_core::Shell::new(&headless, iced_core::shell::Waker::noop(), &mut bus);
            element.as_widget_mut().update(
                &mut tree,
                &iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
                    delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: step_y },
                }),
                Layout::new(&node),
                scroll_cursor,
                renderer,
                &mut shell,
                &bounds,
            );
        }
    }
    let mut bus = iced_core::shell::Bus::new();
    let mut shell = iced_core::Shell::new(&headless, iced_core::shell::Waker::noop(), &mut bus);
    element.as_widget_mut().update(
        &mut tree,
        &iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )),
        Layout::new(&node),
        cursor,
        renderer,
        &mut shell,
        &bounds,
    );
    element.as_widget().draw(
        &tree,
        renderer,
        theme,
        &iced::advanced::renderer::Style {
            text_color: theme.palette().background.base.text,
        },
        Layout::new(&node),
        cursor,
        &bounds,
    );
    let bytes = Headless::screenshot(
        renderer,
        physical,
        scale_factor,
        theme.palette().background.base.color,
    );
    assert_eq!(
        bytes.len(),
        physical.width as usize * physical.height as usize * 4,
        "unexpected RGBA buffer size for {stem}"
    );
    assert!(
        bytes.chunks_exact(4).any(|pixel| pixel != &bytes[..4]),
        "{stem} must contain visible content"
    );
    let path = out_dir.join(format!(
        "{stem}-{}x{}.rgba",
        physical.width, physical.height
    ));
    std::fs::write(&path, bytes).expect("write visual qualification snapshot");
}

fn visual_render_gex_state(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    levels: GexLevelsConfig,
    freshness: data::chart::gex::GexFreshness,
    proxy: bool,
    cursor: iced::mouse::Cursor,
) {
    use data::chart::gex::GexFreshness;
    use exchange::unit::PriceStep;

    let info = visual_btc_info();
    let timeframe = Timeframe::M15;
    let end = visual_end_ms();
    let bars = visual_candles(info, timeframe, end, 80, 49_150.0, 2_650.0);
    let trades = visual_gex_trades(&bars);
    let indicators = vec![
        KlineIndicator::Vwap,
        KlineIndicator::VolumeBubbles,
        KlineIndicator::GexLevels,
    ];
    let mut visual_config = KlineConfig::default().with_gex_levels(levels);
    visual_config.vwap.line_width = 2.4;
    visual_config.vwap.band_multiplier = 1.35;
    visual_config.vwap.show_bands = true;
    visual_config.vwap.show_labels = true;
    visual_config.volume_bubbles.enabled = true;
    visual_config.volume_bubbles.min_qty = 20.0;
    visual_config.volume_bubbles.history_window_minutes = 16 * 60;
    visual_config.volume_bubbles.max_bubbles_per_bar = 3;
    visual_config.volume_bubbles.max_bubbles_in_view = 40;
    visual_config.volume_bubbles.max_labels_in_view = 6;
    visual_config.volume_bubbles.age_fading = false;
    visual_config.volume_bubbles.three_dimensional = true;
    visual_config.volume_bubbles.fill_intensity = 1.5;
    visual_config.volume_bubbles.min_radius_px = 6.0;
    visual_config.volume_bubbles.max_radius_px = 16.0;
    let mut chart = crate::chart::kline::KlineChart::new(
        ViewConfig {
            splits: vec![],
            autoscale: Some(Autoscale::FitToVisible),
        },
        Basis::Time(timeframe),
        PriceStep::from(info.min_ticksize),
        &bars,
        trades,
        &indicators,
        info,
        &KlineChartKind::Candles,
        Some(visual_config),
    );
    let history = visual_gex_history();
    let last = history.last().expect("GEX history fixture").clone();
    let current = if proxy {
        Some(visual_proxy_snapshot(&last))
    } else {
        Some(last)
    };
    chart.set_gex_overlay_data(
        current,
        history,
        freshness,
        None,
        Vec::new(),
        GexFreshness::Loading,
        None,
        None,
        GexFreshness::Loading,
    );
    visual_configure_kline_bounds(
        &mut chart,
        iced::Rectangle::with_size(iced::Size::new(1525.0, 871.0)),
        bars.len(),
    );
    chart.mark_visible_range_trades_complete();
    let mut element: Element<'_, crate::chart::Message> = container(crate::chart::view(
        &chart,
        &indicators,
        data::UserTimezone::Utc,
    ))
    .width(Length::Fixed(1600.0))
    .height(Length::Fixed(900.0))
    .into();
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(1600.0, 900.0),
        iced::Size::new(1600, 900),
        1.0,
        out_dir,
        stem,
        cursor,
    );
}

fn visual_render_settings_page(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
    category: crate::screen::settings_page::SettingsCategory,
    focused_theme_index: Option<usize>,
) {
    let layout_manager = crate::modal::LayoutManager::new();
    let update_state = crate::update::UpdateState::new(true, None);
    visual_render_settings_page_with(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale_factor,
        category,
        focused_theme_index,
        &layout_manager,
        &update_state,
        0.0,
    );
}

fn visual_render_settings_page_with(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
    category: crate::screen::settings_page::SettingsCategory,
    focused_theme_index: Option<usize>,
    layout_manager: &crate::modal::LayoutManager,
    update_state: &crate::update::UpdateState,
    scroll_pixels: f32,
) {
    let settings_state = crate::screen::settings_page::SettingsPageState {
        open: true,
        category,
        focused_theme_index,
        ..Default::default()
    };
    visual_render_settings_page_state(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale_factor,
        settings_state,
        layout_manager,
        update_state,
        scroll_pixels,
    );
}

fn visual_render_settings_page_state(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
    settings_state: crate::screen::settings_page::SettingsPageState,
    layout_manager: &crate::modal::LayoutManager,
    update_state: &crate::update::UpdateState,
    scroll_pixels: f32,
) {
    let category = settings_state.category;
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    let client = reqwest::Client::new();
    let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let (tickers_table, _task) =
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default());
    let sidebar = dashboard::sidebar::Sidebar {
        state: data::Sidebar::default(),
        tickers_table,
    };
    let main_window = Window::new(window::Id::unique());
    let stats = TickerStats {
        mark_price: Price::from_f64(50_125.0),
        daily_price_chg: 1.85,
        daily_volume: Qty::from_f64(2_450_000_000.0),
    };
    let health = dashboard.health_summary(main_window.id);
    let header = shell::header_view(shell::HeaderContext {
        layout_name: "Full Workspace",
        brand_mark: crate::style::brand::mark_variant_for_theme(theme),
        active_market: Some(market_info("BTCUSDT")),
        active_pane_title: Some("Candlestick"),
        ticker_stats: Some(stats),
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        menu_open: false,
    });
    let status_bar = shell::status_bar_view(shell::StatusBarContext {
        health,
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        offline_reason: None,
        debug_terminal_enabled: false,
        active_venue: Some(Venue::Binance),
        now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
    });
    let sidebar_view = sidebar
        .view(
            None,
            true,
            category == crate::screen::settings_page::SettingsCategory::WorkspacesLayouts,
        )
        .map(crate::Message::Sidebar);
    let network_config = data::Network {
        server_url: Some("http://127.0.0.1:8080".to_string()),
        trade_fetch_mode: data::TradeFetchMode::Server,
        ..data::Network::default()
    };
    let network_editor = crate::modal::network_editor::NetworkEditor::new(&network_config);
    let audio_stream = crate::modal::audio::AudioStream::headless(Some(60.0));
    let active_layout_name = layout_manager
        .active_layout_id()
        .map_or("Workspace", |layout| layout.name.as_str());
    let layout_count = layout_manager.layouts.len();
    let pane_count = dashboard.panes.len();
    let network_restart_pending = matches!(
        category,
        crate::screen::settings_page::SettingsCategory::MarketDataConnections
    );
    let settings_view =
        crate::screen::settings_page::view(crate::screen::settings_page::SettingsPageContext {
            state: &settings_state,
            current_theme: theme,
            network_editor: &network_editor,
            network_config: &network_config,
            audio_stream: &audio_stream,
            layout_manager,
            tickers_table: &sidebar.tickers_table,
            active_workspace_market: dashboard.workspace_market(),
            timezone: data::UserTimezone::Utc,
            ui_scale_factor: data::ScaleFactor::from(1.0_f32),
            sidebar_position: data::sidebar::Position::Left,
            volume_size_unit: exchange::SizeUnit::Base,
            cache_enabled: true,
            metadata_loading: false,
            metadata_last_update: chrono::DateTime::from_timestamp(1_735_689_600, 0),
            debug_terminal_enabled: false,
            connectivity_phase: ConnectivityPhase::Online,
            connected_streams: 12,
            expected_streams: 12,
            offline_reason: None,
            active_layout_name,
            layout_count,
            pane_count,
            auto_save_workspaces: true,
            restore_last_workspace: true,
            motion: crate::style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
            os_reduced_motion: false,
            network_restart_pending,
            active_streams: Vec::new(),
            update_state,
        });
    let workspace_row = iced::widget::row![sidebar_view, settings_view]
        .spacing(crate::style::sizing::PANE_GAP)
        .padding(crate::style::sizing::PANE_GAP);
    let mut element: Element<'_, crate::Message> = iced::widget::column![
        header,
        container(workspace_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true),
        status_bar,
    ]
    .width(Length::Fixed(logical_w))
    .height(Length::Fixed(logical_h))
    .into();
    if scroll_pixels > 0.0 {
        render_visual_element_scrolled(
            renderer,
            &mut element,
            theme,
            iced::Size::new(logical_w, logical_h),
            iced::Size::new(physical_w, physical_h),
            scale_factor,
            out_dir,
            stem,
            iced::mouse::Cursor::Unavailable,
            iced::Point::new(logical_w * 0.68, logical_h * 0.60),
            12,
            -scroll_pixels / 12.0,
        );
    } else {
        render_visual_element(
            renderer,
            &mut element,
            theme,
            iced::Size::new(logical_w, logical_h),
            iced::Size::new(physical_w, physical_h),
            scale_factor,
            out_dir,
            stem,
            iced::mouse::Cursor::Unavailable,
        );
    }
}

fn visual_render_full_workspace(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
) {
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    let client = reqwest::Client::new();
    let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let (tickers_table, _task) =
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default());
    let sidebar = dashboard::sidebar::Sidebar {
        state: data::Sidebar::default(),
        tickers_table,
    };
    let main_window = Window::new(window::Id::unique());
    let stats = TickerStats {
        mark_price: Price::from_f64(50_125.0),
        daily_price_chg: 1.85,
        daily_volume: Qty::from_f64(2_450_000_000.0),
    };
    let health = dashboard.health_summary(main_window.id);
    let header = shell::header_view(shell::HeaderContext {
        layout_name: "Full Workspace",
        brand_mark: crate::style::brand::mark_variant_for_theme(theme),
        active_market: Some(market_info("BTCUSDT")),
        active_pane_title: Some("Candlestick"),
        ticker_stats: Some(stats),
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        menu_open: false,
    });
    let status_bar = shell::status_bar_view(shell::StatusBarContext {
        health,
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        offline_reason: None,
        debug_terminal_enabled: false,
        active_venue: Some(Venue::Binance),
        now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
    });
    let sidebar_view = sidebar
        .view(None, false, false)
        .map(crate::Message::Sidebar);
    let dashboard_view = dashboard
        .view(
            &main_window,
            &sidebar.tickers_table,
            data::UserTimezone::Utc,
            false,
            crate::style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
        )
        .map(|event| crate::Message::Dashboard {
            layout_id: None,
            event,
        });
    let workspace_row = iced::widget::row![sidebar_view, dashboard_view]
        .spacing(6)
        .padding(6);
    let mut element: Element<'_, crate::Message> = iced::widget::column![
        header,
        container(workspace_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true),
        status_bar,
    ]
    .width(Length::Fixed(logical_w))
    .height(Length::Fixed(logical_h))
    .into();
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(logical_w, logical_h),
        iced::Size::new(physical_w, physical_h),
        scale_factor,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
}

#[test]
#[ignore = "requires GPU rendering; set FLOWSURFACE_VISUAL_OUT"]
fn render_m14_1_visual_qualification_snapshots() {
    let out_dir = PathBuf::from(
        std::env::var_os("FLOWSURFACE_VISUAL_OUT")
            .expect("FLOWSURFACE_VISUAL_OUT must point to an output directory"),
    );
    std::fs::create_dir_all(&out_dir).expect("create visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let theme = obsidian_theme();
    let gex_states = [
        (
            "gex_classic",
            GexVisualizationMode::Classic,
            GexHeatmapPalette::Signed,
            data::chart::gex::GexFreshness::Fresh,
            false,
        ),
        (
            "gex_zones",
            GexVisualizationMode::Zones,
            GexHeatmapPalette::Signed,
            data::chart::gex::GexFreshness::Fresh,
            false,
        ),
        (
            "gex_heatmap_signed",
            GexVisualizationMode::ExposureHeatmap,
            GexHeatmapPalette::Signed,
            data::chart::gex::GexFreshness::Fresh,
            false,
        ),
        (
            "gex_heatmap_thermal",
            GexVisualizationMode::ExposureHeatmap,
            GexHeatmapPalette::ThermalIntensity,
            data::chart::gex::GexFreshness::Fresh,
            false,
        ),
        (
            "gex_heatmap_thermal_proxy",
            GexVisualizationMode::ExposureHeatmap,
            GexHeatmapPalette::ThermalIntensity,
            data::chart::gex::GexFreshness::Fresh,
            true,
        ),
        (
            "gex_heatmap_thermal_stale",
            GexVisualizationMode::ExposureHeatmap,
            GexHeatmapPalette::ThermalIntensity,
            data::chart::gex::GexFreshness::Stale,
            false,
        ),
    ];
    for (stem, mode, palette, freshness, proxy) in gex_states {
        let levels = GexLevelsConfig {
            visualization_mode: mode,
            heatmap_palette: palette,
            show_active_projection: true,
            ..GexLevelsConfig::default()
        };
        visual_render_gex_state(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            levels,
            freshness,
            proxy,
            iced::mouse::Cursor::Unavailable,
        );
    }
    let hover_levels = GexLevelsConfig {
        visualization_mode: GexVisualizationMode::ExposureHeatmap,
        heatmap_palette: GexHeatmapPalette::ThermalIntensity,
        show_active_projection: true,
        ..GexLevelsConfig::default()
    };
    visual_render_gex_state(
        &mut renderer,
        &theme,
        &out_dir,
        "gex_heatmap_thermal_hover",
        hover_levels,
        data::chart::gex::GexFreshness::Fresh,
        false,
        iced::mouse::Cursor::Available(iced::Point::new(720.0, 260.0)),
    );

    let full_cases = [
        (
            "full_obsidian_2560x1440",
            2560.0,
            1440.0,
            2560u32,
            1440u32,
            1.0f32,
            obsidian_theme(),
        ),
        (
            "full_obsidian_3840x2160",
            3840.0,
            2160.0,
            3840,
            2160,
            1.0,
            obsidian_theme(),
        ),
        (
            "full_obsidian_1920x1080_dpi125",
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
            obsidian_theme(),
        ),
        (
            "full_obsidian_1920x1080_dpi150",
            1920.0,
            1080.0,
            2880,
            1620,
            1.5,
            obsidian_theme(),
        ),
        (
            "full_classic_1920x1080",
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            classic_theme(),
        ),
        (
            "full_light_1920x1080",
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            Theme::Light,
        ),
    ];
    for (stem, logical_w, logical_h, physical_w, physical_h, scale, theme) in full_cases {
        visual_render_full_workspace(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
        );
    }
}

#[test]
#[ignore = "requires GPU rendering; set FLOWSURFACE_VISUAL_OUT"]
fn render_m14_2_visual_snapshots() {
    let out_dir = PathBuf::from(
        std::env::var_os("FLOWSURFACE_VISUAL_OUT")
            .expect("FLOWSURFACE_VISUAL_OUT must point to an output directory"),
    );
    std::fs::create_dir_all(&out_dir).expect("create visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let full_cases = [
        (
            "m14_2_full_obsidian_1920x1080",
            1920.0,
            1080.0,
            1920u32,
            1080u32,
            1.0f32,
            obsidian_theme(),
        ),
        (
            "m14_2_full_obsidian_1280x720",
            1280.0,
            720.0,
            1280,
            720,
            1.0,
            obsidian_theme(),
        ),
        (
            "m14_2_full_obsidian_2560x1440",
            2560.0,
            1440.0,
            2560,
            1440,
            1.0,
            obsidian_theme(),
        ),
        (
            "m14_2_full_obsidian_1920x1080_dpi125",
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
            obsidian_theme(),
        ),
        (
            "m14_2_full_classic_1920x1080",
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            classic_theme(),
        ),
    ];
    for (stem, logical_w, logical_h, physical_w, physical_h, scale, theme) in full_cases {
        visual_render_full_workspace(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
        );
    }

    let theme = obsidian_theme();
    for (stem, category) in [
        (
            "m14_2_settings_page_1920x1080",
            crate::screen::settings_page::SettingsCategory::General,
        ),
        (
            "m14_2_settings_network_1920x1080",
            crate::screen::settings_page::SettingsCategory::MarketDataConnections,
        ),
    ] {
        visual_render_settings_page(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            category,
            None,
        );
    }

    let appearance_cases = [
        (
            "m14_2_settings_appearance_1920x1080",
            obsidian_theme(),
            1920.0,
            1080.0,
            1920u32,
            1080u32,
            1.0f32,
            Some(2usize),
        ),
        (
            "m14_2_settings_appearance_light_1920x1080",
            Theme::Light,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            None,
        ),
        (
            "m14_2_settings_appearance_tokyonight_1920x1080",
            Theme::TokyoNight,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
            None,
        ),
        (
            "m14_2_settings_appearance_1280x720",
            obsidian_theme(),
            1280.0,
            720.0,
            1280,
            720,
            1.0,
            None,
        ),
        (
            "m14_2_settings_appearance_narrow_960x720",
            obsidian_theme(),
            960.0,
            720.0,
            960,
            720,
            1.0,
            None,
        ),
        (
            "m14_2_settings_appearance_compact_760x720",
            obsidian_theme(),
            760.0,
            720.0,
            760,
            720,
            1.0,
            None,
        ),
        (
            "m14_2_settings_appearance_dpi125",
            obsidian_theme(),
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
            None,
        ),
    ];
    for (stem, theme, logical_w, logical_h, physical_w, physical_h, scale, focused_theme_index) in
        appearance_cases
    {
        visual_render_settings_page(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
            crate::screen::settings_page::SettingsCategory::Appearance,
            focused_theme_index,
        );
    }
    let mut debug_terminal = crate::debug_terminal::State::new(true);
    debug_terminal.seed_sample_logs();
    let mut debug_view = debug_terminal.view();
    render_visual_element(
        &mut renderer,
        &mut debug_view,
        &theme,
        iced::Size::new(1200.0, 720.0),
        iced::Size::new(1200, 720),
        1.0,
        &out_dir,
        "m14_2_secondary_debug_terminal",
        iced::mouse::Cursor::Unavailable,
    );

    let layouts: Vec<crate::layout::Layout> = Vec::new();
    let tickers: FxHashMap<Ticker, Option<TickerInfo>> = FxHashMap::default();
    let mut palette = CommandPalette::default();
    let palette_ctx = PaletteContext {
        layouts: &layouts,
        active_layout: None,
        tickers: &tickers,
        can_toggle_maximize: true,
        focused_is_maximized: false,
        can_open_indicators: true,
        debug_terminal_enabled: false,
        available_height: 720.0,
    };
    let _ = palette.update(crate::modal::command_palette::Message::Toggle, &palette_ctx);
    let mut palette_view: Element<'_, crate::Message> =
        iced::widget::container(palette.view(&palette_ctx))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::Alignment::Center)
            .align_y(iced::Alignment::Center)
            .into();
    render_visual_element(
        &mut renderer,
        &mut palette_view,
        &theme,
        iced::Size::new(1280.0, 720.0),
        iced::Size::new(1280, 720),
        1.0,
        &out_dir,
        "m14_2_secondary_command_palette",
        iced::mouse::Cursor::Unavailable,
    );

    let mut add_view: Element<'_, ()> =
        iced::widget::container(crate::widget::add_view::selector(2, |_| ()))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(24)
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                iced::widget::container::Style {
                    text_color: Some(tokens.text_primary),
                    background: Some(tokens.app_bg.into()),
                    ..Default::default()
                }
            })
            .into();
    render_visual_element(
        &mut renderer,
        &mut add_view,
        &theme,
        iced::Size::new(720.0, 520.0),
        iced::Size::new(720, 520),
        1.0,
        &out_dir,
        "m14_2_secondary_add_view",
        iced::mouse::Cursor::Unavailable,
    );

    let confirm_dialog = crate::screen::ConfirmDialog::new(
        "Delete layout \"Main Layout\"? This cannot be undone.".to_string(),
        Box::new(()),
    )
    .with_confirm_btn_text("Delete layout".to_string());
    let mut confirm_view: Element<'_, ()> =
        iced::widget::container(crate::widget::confirm_dialog_container(confirm_dialog, ()))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::Alignment::Center)
            .align_y(iced::Alignment::Center)
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                iced::widget::container::Style {
                    background: Some(tokens.app_bg.into()),
                    ..Default::default()
                }
            })
            .into();
    render_visual_element(
        &mut renderer,
        &mut confirm_view,
        &theme,
        iced::Size::new(520.0, 260.0),
        iced::Size::new(520, 260),
        1.0,
        &out_dir,
        "m14_2_secondary_confirm_dialog",
        iced::mouse::Cursor::Unavailable,
    );
}

fn visual_m14_3_extract_preset_pane(preset: WorkspacePreset, kind: ContentKind) -> data::Pane {
    fn pane_kind(pane: &data::Pane) -> Option<ContentKind> {
        match pane {
            data::Pane::Split { .. } => None,
            data::Pane::Starter { .. } => Some(ContentKind::Starter),
            data::Pane::HeatmapChart { .. } => Some(ContentKind::HeatmapChart),
            data::Pane::ShaderHeatmap { .. } => Some(ContentKind::ShaderHeatmap),
            data::Pane::KlineChart {
                kind: KlineChartKind::Footprint { .. },
                ..
            } => Some(ContentKind::FootprintChart),
            data::Pane::KlineChart { .. } => Some(ContentKind::CandlestickChart),
            data::Pane::GexChart { .. } => Some(ContentKind::GexChart),
            data::Pane::NewsTracker { .. } => Some(ContentKind::NewsTracker),
            data::Pane::ComparisonChart { .. } => Some(ContentKind::ComparisonChart),
            data::Pane::TimeAndSales { .. } => Some(ContentKind::TimeAndSales),
            data::Pane::Ladder { .. } => Some(ContentKind::Ladder),
        }
    }
    fn find(pane: data::Pane, kind: ContentKind) -> Option<data::Pane> {
        match pane {
            data::Pane::Split { a, b, .. } => find(*a, kind).or_else(|| find(*b, kind)),
            other => (pane_kind(&other) == Some(kind)).then_some(other),
        }
    }
    let data_dashboard = preset.build_dashboard(None);
    find(data_dashboard.pane, kind).expect("workspace preset must contain the requested pane")
}

fn visual_m14_3_prime_single_candlestick(
    dashboard: &mut Dashboard,
    chart_width: f32,
    chart_height: f32,
) {
    use data::chart::gex::GexFreshness;

    let end = visual_end_ms();
    for (_, pane) in dashboard.panes.iter_mut() {
        let persisted = match &pane.streams {
            ResolvedStream::Waiting { streams, .. } | ResolvedStream::Blocked { streams, .. } => {
                streams.clone()
            }
            ResolvedStream::PartiallyReady { configured, .. } => configured.clone(),
            ResolvedStream::Ready(_) => Vec::new(),
        };
        let ticker = persisted.first().map(|stream| match stream {
            PersistStreamKind::Kline { ticker, .. } | PersistStreamKind::Trades { ticker } => {
                *ticker
            }
            PersistStreamKind::Depth(depth) | PersistStreamKind::DepthAndTrades(depth) => {
                depth.ticker
            }
        });
        let Some(ticker) = ticker else {
            continue;
        };
        let info = TickerInfo::new(ticker, 0.01, 0.001, None);
        let streams = pane.set_content_and_streams(vec![info], ContentKind::CandlestickChart);
        pane.streams = ResolvedStream::Ready(streams);
        let symbol = ticker.display_symbol().unwrap_or("BTCUSDT").to_owned();
        let base = visual_base_price(&symbol);
        let (timeframe, has_gex) = match &pane.content {
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } => {
                let timeframe = match chart.basis() {
                    Basis::Time(timeframe) => Some(timeframe),
                    Basis::Tick(_) => None,
                };
                (timeframe, indicators.contains(&KlineIndicator::GexLevels))
            }
            _ => (None, false),
        };
        let Some(timeframe) = timeframe else {
            continue;
        };
        let bars = visual_candles(info, timeframe, end, 140, base, base * 0.035);
        pane.insert_hist_klines(None, timeframe, info, &bars);
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane.content
        {
            if has_gex {
                let history = visual_gex_history();
                let last = history.last().cloned();
                chart.set_gex_overlay_data(
                    last,
                    history,
                    GexFreshness::Fresh,
                    None,
                    Vec::new(),
                    GexFreshness::Loading,
                    None,
                    None,
                    GexFreshness::Loading,
                );
            }
            visual_configure_kline_bounds(
                chart.as_mut(),
                iced::Rectangle::with_size(iced::Size::new(chart_width, chart_height)),
                bars.len(),
            );
            chart.mark_visible_range_trades_complete();
        }
    }
}

fn visual_m14_3_render_dashboard_surface(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
    dashboard: &mut Dashboard,
) {
    let main_window = Window::new(window::Id::unique());
    let first_pane = dashboard.panes.iter().next().map(|(id, _)| *id);
    dashboard.focus = first_pane.map(|id| (main_window.id, id));
    let client = reqwest::Client::new();
    let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let (tickers_table, _task) =
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default());
    let dashboard_view = dashboard
        .view(
            &main_window,
            &tickers_table,
            data::UserTimezone::Utc,
            false,
            crate::style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
        )
        .map(|event| crate::Message::Dashboard {
            layout_id: None,
            event,
        });
    let mut element: Element<'_, crate::Message> = container(
        container(dashboard_view)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(logical_w))
    .height(Length::Fixed(logical_h))
    .clip(true)
    .into();
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(logical_w, logical_h),
        iced::Size::new(physical_w, physical_h),
        scale_factor,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
}

fn visual_m14_3_render_shell(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale_factor: f32,
    dashboard: &Dashboard,
    layout_name: &str,
    active_pane_title: Option<&'static str>,
    banner: Option<&crate::update::AvailableUpdate>,
) {
    let client = reqwest::Client::new();
    let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let (tickers_table, _task) =
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default());
    let sidebar = dashboard::sidebar::Sidebar {
        state: data::Sidebar::default(),
        tickers_table,
    };
    let main_window = Window::new(window::Id::unique());
    let stats = TickerStats {
        mark_price: Price::from_f64(50_125.0),
        daily_price_chg: 1.85,
        daily_volume: Qty::from_f64(2_450_000_000.0),
    };
    let health = dashboard.health_summary(main_window.id);
    let header = shell::header_view(shell::HeaderContext {
        layout_name,
        brand_mark: crate::style::brand::mark_variant_for_theme(theme),
        active_market: Some(market_info("BTCUSDT")),
        active_pane_title,
        ticker_stats: Some(stats),
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        menu_open: false,
    });
    let status_bar = shell::status_bar_view(shell::StatusBarContext {
        health,
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        offline_reason: None,
        debug_terminal_enabled: false,
        active_venue: Some(Venue::Binance),
        now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
    });
    let sidebar_view = sidebar
        .view(None, false, false)
        .map(crate::Message::Sidebar);
    let dashboard_view = dashboard
        .view(
            &main_window,
            &sidebar.tickers_table,
            data::UserTimezone::Utc,
            true,
            crate::style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
        )
        .map(|event| crate::Message::Dashboard {
            layout_id: None,
            event,
        });
    let workspace_row = iced::widget::row![sidebar_view, dashboard_view]
        .spacing(6)
        .padding(6);
    let mut shell_column = iced::widget::column![header];
    if let Some(update) = banner {
        shell_column = shell_column.push(shell::update_banner_view(update));
    }
    shell_column = shell_column
        .push(
            container(workspace_row)
                .width(Length::Fill)
                .height(Length::Fill)
                .clip(true),
        )
        .push(status_bar);
    let mut element: Element<'_, crate::Message> = shell_column
        .width(Length::Fixed(logical_w))
        .height(Length::Fixed(logical_h))
        .into();
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(logical_w, logical_h),
        iced::Size::new(physical_w, physical_h),
        scale_factor,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
}

fn visual_m14_3_available_update(
    availability: crate::update::ReleaseAvailability,
) -> crate::update::AvailableUpdate {
    let downloadable = availability == crate::update::ReleaseAvailability::DownloadableRelease;
    crate::update::AvailableUpdate {
        installed_version: "v0.8.10".to_string(),
        available_version: "v0.9.0".to_string(),
        tag_name: "v0.9.0".to_string(),
        channel: crate::update::ReleaseChannel::Stable,
        release_url: "https://github.com/Niketion/flowdepth/releases/tag/v0.9.0".to_string(),
        download_url: downloadable.then(|| {
            "https://github.com/Niketion/flowdepth/releases/download/v0.9.0/flowdepth-0.9.0-windows-x64.exe"
                .to_string()
        }),
        asset_name: downloadable.then(|| "flowdepth-0.9.0-windows-x64.exe".to_string()),
        availability,
        published_at: Some("2026-12-29T12:00:00Z".to_string()),
    }
}

fn visual_m14_3_render_overflow_menu(renderer: &mut iced::Renderer, theme: &Theme, out_dir: &Path) {
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    visual_prime_dashboard(&mut dashboard, 1280.0, 720.0);
    for (_, pane) in dashboard.panes.iter_mut() {
        if matches!(&pane.content, pane::Content::Ladder(_)) {
            pane.modal = Some(crate::modal::pane::Modal::Controls);
        }
    }
    visual_m14_3_render_shell(
        renderer,
        theme,
        out_dir,
        "m14_3_overflow_menu_open_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &dashboard,
        "Full Workspace",
        Some("DOM / Ladder"),
        None,
    );
}

fn visual_m14_3_render_heatmap_indicator_manager(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    let mut pane_data = visual_m14_3_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        ContentKind::ShaderHeatmap,
    );
    if let data::Pane::ShaderHeatmap { indicators, .. } = &mut pane_data
        && !indicators.contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection)
    {
        indicators.push(data::chart::indicator::HeatmapIndicator::IcebergDetection);
    }
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    );
    visual_prime_dashboard(&mut dashboard, 1280.0, 720.0);
    for (_, pane) in dashboard.panes.iter_mut() {
        if matches!(&pane.content, pane::Content::ShaderHeatmap { .. }) {
            pane.modal = Some(crate::modal::pane::Modal::Indicators);
            pane.indicator_menu.focused = Some(data::chart::indicator::UiIndicator::Heatmap(
                data::chart::indicator::HeatmapIndicator::IcebergDetection,
            ));
        }
    }
    visual_m14_3_render_dashboard_surface(
        renderer,
        theme,
        out_dir,
        "m14_3_heatmap_indicator_manager_iceberg",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &mut dashboard,
    );
}

fn visual_m14_3_render_settings_workspaces(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    let mut layout_manager = crate::modal::LayoutManager::new();
    let active_id = layout_manager.layouts[0].id.unique;
    layout_manager.layouts[0].id.name = "Main Workspace".to_string();
    layout_manager.layouts[0].dashboard = crate::layout::dashboard_from_data(
        WorkspacePreset::FullWorkspace.build_dashboard(None),
        active_id,
    );
    for (name, preset) in [
        ("Scalping Flow", WorkspacePreset::ScalpingOrderFlow),
        ("Options Desk", WorkspacePreset::OptionsIntelligence),
    ] {
        let id = Uuid::new_v4();
        layout_manager.insert_layout(
            crate::layout::LayoutId {
                unique: id,
                name: name.to_string(),
            },
            crate::layout::dashboard_from_data(preset.build_dashboard(None), id),
        );
    }
    let update_state = crate::update::UpdateState::new(true, None);
    visual_render_settings_page_with(
        renderer,
        theme,
        out_dir,
        "m14_3_settings_workspaces_layouts_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        crate::screen::settings_page::SettingsCategory::WorkspacesLayouts,
        None,
        &layout_manager,
        &update_state,
        2400.0,
    );
}

fn visual_m14_3_render_candlestick_categories_and_favorites(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    use data::chart::kline::drawing::{DrawingTool, DrawingToolCategory};

    let mut pane_data = visual_m14_3_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        ContentKind::CandlestickChart,
    );
    if let data::Pane::KlineChart {
        indicators,
        settings,
        ..
    } = &mut pane_data
    {
        if !indicators.contains(&KlineIndicator::GexLevels) {
            indicators.push(KlineIndicator::GexLevels);
        }
        settings.visual_config = Some(VisualConfig::Kline(Box::new(
            KlineConfig::default().with_gex_levels(GexLevelsConfig {
                visualization_mode: GexVisualizationMode::ExposureHeatmap,
                show_active_projection: true,
                ..GexLevelsConfig::default()
            }),
        )));
    }
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    );
    visual_m14_3_prime_single_candlestick(&mut dashboard, 1150.0, 500.0);
    for (_, pane) in dashboard.panes.iter_mut() {
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane.content
        {
            chart.set_favorite_drawing_tools(&[
                DrawingTool::TrendLine,
                DrawingTool::HorizontalLine,
                DrawingTool::Fibonacci,
                DrawingTool::Text,
            ]);
            let _ = chart.handle_drawing(&crate::chart::DrawingMessage::ToggleCategoryMenu(
                DrawingToolCategory::LinesAndLevels,
            ));
        }
    }
    visual_m14_3_render_dashboard_surface(
        renderer,
        theme,
        out_dir,
        "m14_3_candlestick_categories_and_favorites_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &mut dashboard,
    );
}

fn visual_m14_3_render_candlestick_short_pane_favorites(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    use data::chart::kline::drawing::DrawingTool;

    let pane_data = visual_m14_3_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        ContentKind::CandlestickChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    );
    visual_m14_3_prime_single_candlestick(&mut dashboard, 525.0, 185.0);
    for (_, pane) in dashboard.panes.iter_mut() {
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane.content
        {
            chart.set_favorite_drawing_tools(&[
                DrawingTool::Pen,
                DrawingTool::HorizontalLine,
                DrawingTool::VerticalLine,
                DrawingTool::Rectangle,
                DrawingTool::Fibonacci,
                DrawingTool::TrendLine,
                DrawingTool::Text,
                DrawingTool::FixedRangeVolumeProfile,
            ]);
        }
    }
    visual_m14_3_render_dashboard_surface(
        renderer,
        theme,
        out_dir,
        "m14_3_candlestick_short_pane_favorites_640x320",
        640.0,
        320.0,
        640,
        320,
        1.0,
        &mut dashboard,
    );
}

fn visual_m14_3_render_settings_about(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    let layout_manager = crate::modal::LayoutManager::new();
    let mut update_state = crate::update::UpdateState::with_installed(
        crate::update::InstalledBuild {
            app_version: "0.8.10".to_string(),
            git_sha: Some("9f3a1c2".to_string()),
            git_branch: Some("main".to_string()),
            is_release_tag: true,
            is_official_release: true,
        },
        true,
        None,
    );
    update_state.status =
        crate::update::UpdateCheckStatus::Checked(crate::update::UpdateOutcome::UpdateAvailable(
            visual_m14_3_available_update(crate::update::ReleaseAvailability::DownloadableRelease),
        ));
    update_state.last_checked_at = chrono::DateTime::from_timestamp(1_735_689_600, 0);
    visual_render_settings_page_with(
        renderer,
        theme,
        out_dir,
        "m14_3_settings_about_updates_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        crate::screen::settings_page::SettingsCategory::About,
        None,
        &layout_manager,
        &update_state,
        300.0,
    );
}

fn visual_m14_3_render_update_banners(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
) {
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4());
    visual_prime_dashboard(&mut dashboard, 1280.0, 720.0);
    let downloadable =
        visual_m14_3_available_update(crate::update::ReleaseAvailability::DownloadableRelease);
    visual_m14_3_render_shell(
        renderer,
        theme,
        out_dir,
        "m14_3_update_banner_downloadable_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &dashboard,
        "Full Workspace",
        Some("Candlestick"),
        Some(&downloadable),
    );
    let source_tag =
        visual_m14_3_available_update(crate::update::ReleaseAvailability::SourceTagOnly);
    visual_m14_3_render_shell(
        renderer,
        theme,
        out_dir,
        "m14_3_update_banner_source_tag_1280x720",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &dashboard,
        "Full Workspace",
        Some("Candlestick"),
        Some(&source_tag),
    );
}

#[test]
#[ignore = "requires GPU rendering; set FLOWSURFACE_VISUAL_OUT"]
fn render_m14_3_visual_snapshots() {
    let out_dir = PathBuf::from(
        std::env::var_os("FLOWSURFACE_VISUAL_OUT")
            .expect("FLOWSURFACE_VISUAL_OUT must point to an output directory"),
    );
    std::fs::create_dir_all(&out_dir).expect("create visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let theme = obsidian_theme();
    for (stem, logical_w, logical_h, physical_w, physical_h, scale) in [
        (
            "m14_3_full_workspace_1920x1080",
            1920.0,
            1080.0,
            1920u32,
            1080u32,
            1.0f32,
        ),
        (
            "m14_3_full_workspace_1280x720",
            1280.0,
            720.0,
            1280,
            720,
            1.0,
        ),
        (
            "m14_3_full_workspace_dpi125",
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
        ),
    ] {
        visual_render_full_workspace(
            &mut renderer,
            &theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
        );
    }
    visual_m14_3_render_overflow_menu(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_heatmap_indicator_manager(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_settings_workspaces(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_candlestick_categories_and_favorites(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_candlestick_short_pane_favorites(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_settings_about(&mut renderer, &theme, &out_dir);
    visual_m14_3_render_update_banners(&mut renderer, &theme, &out_dir);
}

fn visual_m14_4_extract_preset_pane(
    preset: WorkspacePreset,
    ticker: Option<TickerInfo>,
    kind: ContentKind,
) -> data::Pane {
    fn find(pane: data::Pane, kind: ContentKind) -> Option<data::Pane> {
        match pane {
            data::Pane::Split { a, b, .. } => find(*a, kind).or_else(|| find(*b, kind)),
            other => {
                let matched = matches!(
                    (&other, kind),
                    (data::Pane::Starter { .. }, ContentKind::Starter)
                        | (data::Pane::HeatmapChart { .. }, ContentKind::HeatmapChart)
                        | (data::Pane::ShaderHeatmap { .. }, ContentKind::ShaderHeatmap)
                        | (
                            data::Pane::KlineChart {
                                kind: data::chart::KlineChartKind::Footprint { .. },
                                ..
                            },
                            ContentKind::FootprintChart
                        )
                        | (data::Pane::KlineChart { .. }, ContentKind::CandlestickChart)
                        | (data::Pane::GexChart { .. }, ContentKind::GexChart)
                        | (data::Pane::NewsTracker { .. }, ContentKind::NewsTracker)
                        | (
                            data::Pane::ComparisonChart { .. },
                            ContentKind::ComparisonChart
                        )
                        | (data::Pane::TimeAndSales { .. }, ContentKind::TimeAndSales)
                        | (data::Pane::Ladder { .. }, ContentKind::Ladder)
                );
                matched.then_some(other)
            }
        }
    }
    let data_dashboard = preset.build_dashboard(ticker);
    find(data_dashboard.pane, kind).expect("workspace preset must contain the requested pane")
}

fn visual_m14_4_populated_tickers(
    handles: AdapterHandles,
) -> dashboard::tickers_table::TickersTable {
    use dashboard::tickers_table::{Message as TableMessage, TickersTable};

    let settings = data::tickers_table::Settings {
        favorited_tickers: vec![],
        ..data::tickers_table::Settings::default()
    };
    let (mut table, _task) =
        TickersTable::new_with_settings(&settings, handles, data::MarketMetadata::default());
    let venues = [
        (
            Venue::Binance,
            [Exchange::BinanceSpot, Exchange::BinanceLinear],
        ),
        (Venue::Bybit, [Exchange::BybitSpot, Exchange::BybitLinear]),
        (Venue::Okex, [Exchange::OkexSpot, Exchange::OkexLinear]),
    ];
    for (venue_index, (venue, exchanges)) in venues.into_iter().enumerate() {
        let mut entries = std::collections::HashMap::new();
        let mut stats = std::collections::HashMap::new();
        for (exchange_index, exchange) in exchanges.into_iter().enumerate() {
            for (symbol_index, symbol) in ["BTC", "ETH", "SOL", "DOGE"].into_iter().enumerate() {
                let ticker = Ticker::new(&format!("{symbol}USDT"), exchange);
                entries.insert(ticker, Some(TickerInfo::new(ticker, 0.01, 0.001, None)));
                let spot_factor = if matches!(
                    exchange,
                    Exchange::BinanceSpot | Exchange::BybitSpot | Exchange::OkexSpot
                ) {
                    0.997
                } else {
                    1.0
                };
                let change = match (venue_index + exchange_index + symbol_index) % 5 {
                    0 => 2.35,
                    1 => 1.12,
                    2 => -0.84,
                    3 => 3.61,
                    _ => -1.47,
                };
                stats.insert(
                    ticker,
                    TickerStats {
                        mark_price: Price::from_f64(
                            visual_base_price(symbol)
                                * spot_factor
                                * (1.0 + venue_index as f64 * 0.011),
                        ),
                        daily_price_chg: change,
                        daily_volume: Qty::from_f64(
                            (4.8 - symbol_index as f64 * 0.65 - venue_index as f64 * 0.3)
                                * 1_000_000_000.0,
                        ),
                    },
                );
            }
        }
        table
            .metadata
            .ingest(venue, &entries, data::MetadataSource::Fresh);
        let _ = table.update(TableMessage::UpdateStats(venue, stats));
    }
    for ticker in [
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        Ticker::new("ETHUSDT", Exchange::BybitLinear),
        Ticker::new("SOLUSDT", Exchange::OkexSpot),
    ] {
        let _ = table.update(TableMessage::FavoriteTicker(ticker));
    }
    table
}

fn visual_m14_4_sidebar(
    populated: bool,
    active_menu: Option<data::sidebar::Menu>,
) -> dashboard::sidebar::Sidebar {
    let client = reqwest::Client::new();
    let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let tickers_table = if populated {
        visual_m14_4_populated_tickers(handles)
    } else {
        dashboard::tickers_table::TickersTable::new(handles, data::MarketMetadata::default()).0
    };
    let state = data::Sidebar {
        active_menu,
        ..Default::default()
    };
    dashboard::sidebar::Sidebar {
        state,
        tickers_table,
    }
}

fn visual_m14_4_layout(
    name: &str,
    preset: WorkspacePreset,
    market: Option<TickerInfo>,
    template_source: Option<data::layout::WorkspaceTemplateId>,
) -> crate::layout::Layout {
    let unique = Uuid::new_v4();
    let dashboard = match market {
        Some(info) => {
            crate::layout::dashboard_from_data(preset.build_dashboard(Some(info)), unique)
                .with_workspace_market(Some(info))
        }
        None => Dashboard::empty(unique),
    };
    crate::layout::Layout {
        id: crate::layout::LayoutId {
            unique,
            name: name.to_string(),
        },
        market: market.map(|info| info.ticker),
        template_source,
        dashboard,
    }
}

fn visual_m14_4_workspace_manager() -> crate::modal::LayoutManager {
    use data::layout::WorkspaceTemplateId;

    let btc = market_info("BTCUSDT");
    let eth = market_info("ETHUSDT");
    let sol = market_info("SOLUSDT");
    let layouts = vec![
        visual_m14_4_layout(
            "Full Workspace - BTC",
            WorkspacePreset::FullWorkspace,
            Some(btc),
            Some(WorkspaceTemplateId::FullWorkspace),
        ),
        visual_m14_4_layout(
            "Full Workspace - ETH",
            WorkspacePreset::FullWorkspace,
            Some(eth),
            Some(WorkspaceTemplateId::FullWorkspace),
        ),
        visual_m14_4_layout(
            "Scalping Flow - SOL",
            WorkspacePreset::ScalpingOrderFlow,
            Some(sol),
            Some(WorkspaceTemplateId::ScalpingOrderFlow),
        ),
        visual_m14_4_layout(
            "Market Structure",
            WorkspacePreset::MarketStructure,
            Some(eth),
            Some(WorkspaceTemplateId::MarketStructure),
        ),
        visual_m14_4_layout(
            "Blank Workspace",
            WorkspacePreset::FullWorkspace,
            None,
            None,
        ),
    ];
    let active = layouts[0].id.clone();
    crate::modal::LayoutManager::from_config(layouts, Some(active))
}

fn visual_m14_4_settings_manager() -> crate::modal::LayoutManager {
    use data::layout::WorkspaceTemplateId;

    let btc = market_info("BTCUSDT");
    let eth = market_info("ETHUSDT");
    let sol = market_info("SOLUSDT");
    let layouts = vec![
        visual_m14_4_layout(
            "Full Workspace - BTC",
            WorkspacePreset::FullWorkspace,
            Some(btc),
            Some(WorkspaceTemplateId::FullWorkspace),
        ),
        visual_m14_4_layout(
            "Scalping Flow - SOL",
            WorkspacePreset::ScalpingOrderFlow,
            Some(sol),
            Some(WorkspaceTemplateId::ScalpingOrderFlow),
        ),
        visual_m14_4_layout(
            "Market Structure",
            WorkspacePreset::MarketStructure,
            Some(eth),
            None,
        ),
    ];
    let active = layouts[0].id.clone();
    crate::modal::LayoutManager::from_config(layouts, Some(active))
}

fn visual_m14_4_full_workspace(ticker: TickerInfo, logical_w: f32, logical_h: f32) -> Dashboard {
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(Some(ticker));
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4())
        .with_workspace_market(Some(ticker));
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    dashboard
}

fn visual_m14_4_persist_png(out_dir: &Path, stem: &str, physical_w: u32, physical_h: u32) {
    let rgba_path = out_dir.join(format!("{stem}-{physical_w}x{physical_h}.rgba"));
    let bytes = std::fs::read(&rgba_path).expect("read rendered RGBA snapshot");
    image::save_buffer(
        out_dir.join(format!("{stem}.png")),
        &bytes,
        physical_w,
        physical_h,
        image::ExtendedColorType::Rgba8,
    )
    .expect("write PNG visual qualification snapshot");
    std::fs::remove_file(&rgba_path).expect("remove raw RGBA snapshot");
}

struct VisualM14_4Snapshot<'a> {
    stem: &'a str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
    layout_name: &'a str,
    active_market: Option<TickerInfo>,
    focus_kind: Option<ContentKind>,
    layout_manager: Option<&'a crate::modal::LayoutManager>,
    market_switcher: Option<&'a crate::modal::market_switcher::MarketSwitcher>,
}

fn visual_m14_4_render_workspace_scene(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    spec: VisualM14_4Snapshot<'_>,
    dashboard: &mut Dashboard,
    sidebar: &dashboard::sidebar::Sidebar,
) {
    let main_window = Window::new(window::Id::unique());
    let focus_id = spec
        .focus_kind
        .and_then(|kind| {
            dashboard
                .panes
                .iter()
                .find(|(_, state)| state.content.kind() == kind)
                .map(|(id, _)| *id)
        })
        .or_else(|| dashboard.panes.iter().next().map(|(id, _)| *id));
    dashboard.focus = focus_id.map(|id| (main_window.id, id));
    let stats = spec.active_market.map(|info| {
        let (symbol, _) = info.ticker.display_symbol_and_type();
        TickerStats {
            mark_price: Price::from_f64(visual_base_price(&symbol) * 1.0025),
            daily_price_chg: 1.85,
            daily_volume: Qty::from_f64(2_450_000_000.0),
        }
    });
    let health = dashboard.health_summary(main_window.id);
    let header = shell::header_view(shell::HeaderContext {
        layout_name: spec.layout_name,
        brand_mark: crate::style::brand::mark_variant_for_theme(theme),
        active_market: spec.active_market,
        active_pane_title: Some(match spec.focus_kind {
            Some(ContentKind::FootprintChart) => "Footprint",
            Some(ContentKind::Starter) => "New View",
            _ => "Candlestick",
        }),
        ticker_stats: stats,
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        menu_open: spec.layout_manager.is_some() || spec.market_switcher.is_some(),
    });
    let status_bar = shell::status_bar_view(shell::StatusBarContext {
        health,
        connectivity_phase: ConnectivityPhase::Online,
        connected_streams: 12,
        expected_streams: 12,
        offline_reason: None,
        debug_terminal_enabled: false,
        active_venue: spec.active_market.map(|info| info.ticker.exchange.venue()),
        now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
    });
    let sidebar_view = sidebar
        .view(None, false, false)
        .map(crate::Message::Sidebar);
    let dashboard_view = dashboard
        .view(
            &main_window,
            &sidebar.tickers_table,
            data::UserTimezone::Utc,
            true,
            crate::style::motion::MotionContext::new(
                data::MotionPreference::Standard,
                true,
                std::time::Instant::now(),
            ),
        )
        .map(|event| crate::Message::Dashboard {
            layout_id: None,
            event,
        });
    let workspace_row = iced::widget::row![sidebar_view, dashboard_view]
        .spacing(6)
        .padding(6);
    let mut element: Element<'_, crate::Message> = iced::widget::column![
        header,
        container(workspace_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true),
        status_bar,
    ]
    .width(Length::Fixed(spec.logical_w))
    .height(Length::Fixed(spec.logical_h))
    .into();
    if let Some(manager) = spec.layout_manager {
        let panel = manager
            .view(&sidebar.tickers_table)
            .map(crate::Message::Layouts);
        element = crate::modal::dashboard_modal(
            element,
            panel,
            crate::Message::Layouts(crate::modal::layout_manager::Message::Dismiss),
            iced::padding::left(138.0)
                .right(8.0)
                .top(crate::style::TITLE_PADDING_TOP + crate::style::sizing::HEADER_HEIGHT + 6.0)
                .bottom(8.0),
            iced::Alignment::Start,
            iced::Alignment::Start,
        );
    } else if let Some(switcher) = spec.market_switcher {
        let panel = switcher
            .view(&sidebar.tickers_table, spec.active_market)
            .map(crate::Message::MarketSwitcher);
        let max_left =
            (spec.logical_w - crate::modal::market_switcher::DROPDOWN_WIDTH - 8.0).max(8.0);
        let left = (spec.logical_w * 0.16).clamp(8.0, 240.0).min(max_left);
        element = crate::modal::dashboard_modal(
            element,
            panel,
            crate::Message::MarketSwitcher(crate::modal::market_switcher::Message::Dismiss),
            iced::padding::top(
                crate::style::TITLE_PADDING_TOP + crate::style::sizing::HEADER_HEIGHT + 6.0,
            )
            .bottom(8.0)
            .left(left)
            .right(8.0),
            iced::Alignment::Start,
            iced::Alignment::Start,
        );
    }
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(spec.logical_w, spec.logical_h),
        iced::Size::new(spec.physical_w, spec.physical_h),
        spec.scale,
        out_dir,
        spec.stem,
        iced::mouse::Cursor::Unavailable,
    );
    visual_m14_4_persist_png(out_dir, spec.stem, spec.physical_w, spec.physical_h);
}

fn visual_m14_4_render_workspace_switcher(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
    manager: &crate::modal::LayoutManager,
) {
    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(true, Some(data::sidebar::Menu::Layout));
    let mut dashboard = visual_m14_4_full_workspace(btc, logical_w, logical_h);
    let layout_name = manager
        .active_layout_id()
        .map_or("Full Workspace", |layout| layout.name.as_str());
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        layout_name,
        active_market: Some(btc),
        focus_kind: Some(ContentKind::CandlestickChart),
        layout_manager: Some(manager),
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m14_4_render_market_switcher(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
    filtered: bool,
) {
    use crate::modal::market_switcher::{MarketFilter, MarketSwitcher, Message as SwitcherMessage};

    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(true, None);
    let mut switcher = MarketSwitcher::new();
    let _ = switcher.update(SwitcherMessage::Toggle, &sidebar.tickers_table);
    if filtered {
        let _ = switcher.update(
            SwitcherMessage::SetFilter(MarketFilter::Perpetuals),
            &sidebar.tickers_table,
        );
        let _ = switcher.update(
            SwitcherMessage::SearchChanged("ETH".to_string()),
            &sidebar.tickers_table,
        );
    }
    let mut dashboard = visual_m14_4_full_workspace(btc, logical_w, logical_h);
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        layout_name: "Full Workspace - BTC",
        active_market: Some(btc),
        focus_kind: Some(ContentKind::CandlestickChart),
        layout_manager: None,
        market_switcher: Some(&switcher),
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m14_4_render_template_gallery(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    use crate::screen::settings_page::{SettingsCategory, SettingsPageState, WorkspacesTab};
    use data::layout::WorkspaceTemplateId;

    let mut state = SettingsPageState {
        open: true,
        category: SettingsCategory::WorkspacesLayouts,
        workspaces_tab: WorkspacesTab::Templates,
        ..Default::default()
    };
    state.template_gallery.selected_template = Some(WorkspaceTemplateId::FullWorkspace);
    state.template_gallery.market = Some(market_info("ETHUSDT"));
    state.template_gallery.name = "Full Workspace - ETH".to_string();
    state.template_gallery.name_edited = true;
    let manager = visual_m14_4_workspace_manager();
    let update_state = crate::update::UpdateState::new(true, None);
    visual_render_settings_page_state(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        state,
        &manager,
        &update_state,
        0.0,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m14_4_render_workspace_manager(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    use crate::screen::settings_page::{SettingsCategory, SettingsPageState, WorkspacesTab};

    let state = SettingsPageState {
        open: true,
        category: SettingsCategory::WorkspacesLayouts,
        workspaces_tab: WorkspacesTab::Saved,
        ..Default::default()
    };
    let manager = visual_m14_4_settings_manager();
    let update_state = crate::update::UpdateState::new(true, None);
    visual_render_settings_page_state(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        state,
        &manager,
        &update_state,
        0.0,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m14_4_render_selected_dashboard(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
    ticker: TickerInfo,
    focus_kind: ContentKind,
    layout_name: &str,
) {
    let sidebar = visual_m14_4_sidebar(false, None);
    let mut dashboard = visual_m14_4_full_workspace(ticker, logical_w, logical_h);
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        layout_name,
        active_market: Some(ticker),
        focus_kind: Some(focus_kind),
        layout_manager: None,
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m14_4_render_eth_independent_btc(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    let eth = market_info("ETHUSDT");
    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(false, None);
    let data_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(Some(eth));
    let mut dashboard = crate::layout::dashboard_from_data(data_dashboard, Uuid::new_v4())
        .with_workspace_market(Some(eth));
    for (_, pane_state) in dashboard.panes.iter_mut() {
        if pane_state.content.kind() == ContentKind::CandlestickChart {
            let streams =
                pane_state.set_content_and_streams(vec![btc], ContentKind::CandlestickChart);
            pane_state.streams = ResolvedStream::Ready(streams);
            pane_state.set_market_source(MarketSource::Independent);
        }
    }
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        layout_name: "Full Workspace",
        active_market: Some(eth),
        focus_kind: Some(ContentKind::CandlestickChart),
        layout_manager: None,
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m14_4_render_pane_market_source_settings(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    let eth = market_info("ETHUSDT");
    let pane_data = visual_m14_4_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        Some(eth),
        ContentKind::CandlestickChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(eth));
    visual_m14_3_prime_single_candlestick(&mut dashboard, 1500.0, 750.0);
    for (_, pane_state) in dashboard.panes.iter_mut() {
        if pane_state.content.kind() == ContentKind::CandlestickChart {
            pane_state.modal = Some(crate::modal::pane::Modal::Settings);
        }
    }
    visual_m14_3_render_dashboard_surface(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        &mut dashboard,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m14_4_render_fullscreen_candlestick(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    use data::chart::kline::drawing::DrawingTool;

    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(false, None);
    let mut dashboard = visual_m14_4_full_workspace(btc, logical_w, logical_h);
    let mut candlestick = None;
    for (pane_id, pane_state) in dashboard.panes.iter_mut() {
        if pane_state.content.kind() == ContentKind::CandlestickChart {
            candlestick = Some(*pane_id);
        }
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane_state.content
        {
            chart.set_favorite_drawing_tools(&[
                DrawingTool::TrendLine,
                DrawingTool::HorizontalLine,
                DrawingTool::Fibonacci,
                DrawingTool::Text,
            ]);
        }
    }
    if let Some(pane_id) = candlestick {
        dashboard.panes.maximize(pane_id);
    }
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        layout_name: "Full Workspace",
        active_market: Some(btc),
        focus_kind: Some(ContentKind::CandlestickChart),
        layout_manager: None,
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m14_4_render_drawing_toolbar_menu(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    scale: f32,
) {
    use data::chart::kline::drawing::{DrawingTool, DrawingToolCategory};

    let btc = market_info("BTCUSDT");
    let pane_data = visual_m14_3_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        ContentKind::CandlestickChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(btc));
    visual_m14_3_prime_single_candlestick(&mut dashboard, 1750.0, 820.0);
    for (_, pane_state) in dashboard.panes.iter_mut() {
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane_state.content
        {
            chart.set_favorite_drawing_tools(&[
                DrawingTool::Pen,
                DrawingTool::HorizontalLine,
                DrawingTool::VerticalLine,
                DrawingTool::Rectangle,
                DrawingTool::Fibonacci,
                DrawingTool::TrendLine,
                DrawingTool::Text,
            ]);
            let _ = chart.handle_drawing(&crate::chart::DrawingMessage::ToggleCategoryMenu(
                DrawingToolCategory::ShapesAndRetracements,
            ));
        }
    }
    visual_m14_3_render_dashboard_surface(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        scale,
        &mut dashboard,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m14_5_render_standalone_dashboard(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    dashboard: &mut Dashboard,
) {
    let physical_w = logical_w.round() as u32;
    let physical_h = logical_h.round() as u32;
    visual_m14_3_render_dashboard_surface(
        renderer, theme, out_dir, stem, logical_w, logical_h, physical_w, physical_h, 1.0,
        dashboard,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m14_5_footprint_ticker() -> TickerInfo {
    // The 50x footprint tick multiplier gives a 25.0 chart tick for dense fixture rows.
    TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.5,
        0.001,
        None,
    )
}

fn visual_m14_5_footprint_fixture(
    info: TickerInfo,
    timeframe: Timeframe,
    end_ms: u64,
    count: usize,
    tick: f64,
    spread_ticks: f64,
) -> (Vec<exchange::Kline>, Vec<exchange::Trade>) {
    let interval = timeframe.to_milliseconds();
    let pattern = [0.0_f64, 0.6, 1.0, 0.6, 0.0, -0.6, -1.0, -0.6];
    let amplitude_ticks = ((spread_ticks - 6.0) / 1.6).max(2.0);
    let range_ticks = 3i64;
    let mut bars = Vec::with_capacity(count);
    let mut trades = Vec::with_capacity(count * 28);
    let mut next_id = 1u64;
    for index in 0..count {
        let center = 2_000.0 + pattern[index % pattern.len()] * amplitude_ticks;
        let center_ticks = center.round() as i64;
        let open_ticks = center_ticks - 1;
        let close_ticks = center_ticks + if index % 2 == 0 { 1 } else { -1 };
        let high_ticks = center_ticks + range_ticks;
        let low_ticks = center_ticks - range_ticks;
        let time = end_ms.saturating_sub((count - 1 - index) as u64 * interval);
        let price = |ticks: i64| ticks as f64 * tick;
        let mut buy_total = 0.0;
        let mut sell_total = 0.0;
        for level in low_ticks..=high_ticks {
            let level_offset = (level - low_ticks) as usize;
            let level_qty = 12.0 + ((index * 7 + level_offset * 5) % 9) as f64 * 7.5;
            let poc_boost = if level == center_ticks { 2.4 } else { 1.0 };
            let buy = level_qty * 0.62 * poc_boost + ((index + level_offset) % 3) as f64 * 1.8;
            let sell = level_qty * 0.48 * poc_boost + ((index * 3 + level_offset) % 4) as f64 * 1.4;
            buy_total += buy;
            sell_total += sell;
            for (part, is_sell, share) in [
                (0usize, false, 0.55),
                (1, true, 0.55),
                (2, false, 0.45),
                (3, true, 0.45),
            ] {
                let qty = if is_sell { sell * share } else { buy * share };
                let trade_time = (time
                    + (level_offset as u64 * 4 + part as u64) * (interval / 48).max(1))
                .min(time + interval.saturating_sub(1));
                trades.push(exchange::Trade {
                    id: Some(next_id),
                    time: exchange::UnixMs::new(trade_time),
                    is_sell,
                    price: Price::from_f64(price(level)),
                    qty: Qty::from_f64(qty.max(0.01)),
                });
                next_id += 1;
            }
        }
        bars.push(exchange::Kline::new(
            time,
            price(open_ticks),
            price(high_ticks),
            price(low_ticks),
            price(close_ticks),
            exchange::Volume::BuySell(Qty::from_f64(buy_total), Qty::from_f64(sell_total)),
            info.min_ticksize,
        ));
    }
    (bars, trades)
}

fn visual_m14_5_footprint_dashboard(
    info: TickerInfo,
    logical_w: f32,
    logical_h: f32,
    spread_ticks: f64,
    scale_override: Option<f32>,
) -> Dashboard {
    use crate::chart::Chart as _;

    let pane_data = visual_m14_4_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        Some(info),
        ContentKind::FootprintChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(info));
    let timeframe = Timeframe::M5;
    let (bars, trades) =
        visual_m14_5_footprint_fixture(info, timeframe, visual_end_ms(), 90, 25.0, spread_ticks);
    let bounds = iced::Rectangle::with_size(iced::Size::new(
        (logical_w - 80.0).max(120.0),
        (logical_h - 64.0).max(120.0),
    ));
    for (_, pane) in dashboard.panes.iter_mut() {
        if pane.content.kind() != ContentKind::FootprintChart {
            continue;
        }
        let streams = pane.set_content_and_streams(vec![info], ContentKind::FootprintChart);
        pane.streams = ResolvedStream::Ready(streams);
        pane.insert_hist_klines(None, timeframe, info, &bars);
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut pane.content
        {
            chart.insert_trades(&trades);
            visual_configure_kline_bounds(chart.as_mut(), bounds, bars.len());
            if let Some(scale) = scale_override {
                crate::chart::update(
                    chart.as_mut(),
                    &crate::chart::Message::Scaled(
                        scale,
                        iced::Vector::new(0.0, -bounds.height / 2.0),
                    ),
                );
                let coords = chart.autoscaled_coords();
                crate::chart::update(chart.as_mut(), &crate::chart::Message::Translated(coords));
            }
        }
    }
    dashboard
}

fn visual_m14_5_render_gex_close_markers(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
) {
    use std::sync::Arc;

    let btc = market_info("BTCUSDT");
    let pane_data = visual_m14_4_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        Some(btc),
        ContentKind::GexChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(btc));
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    for (_, pane) in dashboard.panes.iter_mut() {
        if let pane::Content::Gex {
            chart: Some(chart), ..
        } = &mut pane.content
        {
            let Some(current) = chart.snapshot().cloned() else {
                continue;
            };
            let mut snapshot = (*current).clone();
            snapshot.source_spot = 50_120.0;
            snapshot.gamma_flip = Some(50_000.0);
            snapshot.call_wall = Some(50_500.0);
            snapshot.put_wall = Some(49_500.0);
            chart.set_snapshot(
                Some(Arc::new(snapshot)),
                data::chart::gex::GexFreshness::Fresh,
                None,
            );
        }
    }
    visual_m14_5_render_standalone_dashboard(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        &mut dashboard,
    );
}

fn visual_m14_5_render_comparison_close_ends(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
) {
    let btc = market_info("BTCUSDT");
    let eth = market_info("ETHUSDT");
    let pane_data = visual_m14_4_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        Some(btc),
        ContentKind::ComparisonChart,
    );
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: pane_data,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(btc));
    visual_prime_dashboard(&mut dashboard, logical_w, logical_h);
    let timeframe = Timeframe::M15;
    let eth_bars = visual_comparison_candles(
        eth,
        timeframe,
        visual_end_ms(),
        100,
        visual_base_price("ETHUSDT"),
        1.50,
        0.35,
        1.15,
    );
    for (_, pane) in dashboard.panes.iter_mut() {
        if pane.content.kind() == ContentKind::ComparisonChart {
            pane.insert_hist_klines(Some(Uuid::new_v4()), timeframe, eth, &eth_bars);
        }
    }
    visual_m14_5_render_standalone_dashboard(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        &mut dashboard,
    );
}

fn visual_m14_5_render_maximized_pane(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    focus_kind: ContentKind,
) {
    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(false, None);
    let mut dashboard = visual_m14_4_full_workspace(btc, logical_w, logical_h);
    let mut pane_id = None;
    for (id, state) in dashboard.panes.iter() {
        if state.content.kind() == focus_kind {
            pane_id = Some(*id);
        }
    }
    if let Some(pane_id) = pane_id {
        dashboard.panes.maximize(pane_id);
    }
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w,
        logical_h,
        physical_w: logical_w.round() as u32,
        physical_h: logical_h.round() as u32,
        scale: 1.0,
        layout_name: "Full Workspace",
        active_market: Some(btc),
        focus_kind: Some(focus_kind),
        layout_manager: None,
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

#[test]
#[ignore = "requires local GPU; writes M14.4 visual verification screenshots"]
fn render_m14_4_visual_snapshots() {
    let out_dir = std::env::var_os("FLOWSURFACE_M14_4_VISUAL_OUT").map_or_else(
        || PathBuf::from("target/m14_4_visual_snapshots"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out_dir).expect("create M14.4 visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let obsidian = obsidian_theme();
    let manager = visual_m14_4_workspace_manager();
    visual_m14_4_render_workspace_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "01_workspace_switcher_multi_previews",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        &manager,
    );
    let mut manager = visual_m14_4_workspace_manager();
    let second = manager.layouts[1].id.unique;
    let _ = manager.update(crate::modal::layout_manager::Message::ToggleRowMenu(second));
    visual_m14_4_render_workspace_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "02_workspace_switcher_context_menu",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        &manager,
    );
    let mut manager = visual_m14_4_workspace_manager();
    let second = manager.layouts[1].id.unique;
    let _ = manager.update(crate::modal::layout_manager::Message::ToggleMarketPicker(
        second,
    ));
    visual_m14_4_render_workspace_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "03_workspace_switcher_duplicate_market",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        &manager,
    );
    visual_m14_4_render_template_gallery(
        &mut renderer,
        &obsidian,
        &out_dir,
        "04_template_gallery",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    visual_m14_4_render_workspace_manager(
        &mut renderer,
        &obsidian,
        &out_dir,
        "05_workspace_manager",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    visual_m14_4_render_market_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "06_market_switcher_dropdown",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        false,
    );
    visual_m14_4_render_market_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "07_market_switcher_filtered",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        true,
    );
    visual_m14_4_render_selected_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "08_full_workspace_btc_selected_candlestick",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        market_info("BTCUSDT"),
        ContentKind::CandlestickChart,
        "Full Workspace",
    );
    visual_m14_4_render_eth_independent_btc(
        &mut renderer,
        &obsidian,
        &out_dir,
        "09_full_workspace_eth_with_independent_btc",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    visual_m14_4_render_pane_market_source_settings(
        &mut renderer,
        &obsidian,
        &out_dir,
        "10_pane_market_source_settings",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    visual_m14_4_render_selected_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "11_unsupported_gex_market_state",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        market_info("DOGEUSDT"),
        ContentKind::GexChart,
        "Full Workspace",
    );
    visual_m14_4_render_selected_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "12_selected_non_chart_pane_frame",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        market_info("BTCUSDT"),
        ContentKind::Ladder,
        "Full Workspace",
    );
    visual_m14_4_render_fullscreen_candlestick(
        &mut renderer,
        &obsidian,
        &out_dir,
        "13_fullscreen_candlestick_no_outline",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    visual_m14_4_render_drawing_toolbar_menu(
        &mut renderer,
        &obsidian,
        &out_dir,
        "14_drawing_toolbar_category_menu_and_favorites",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    let manager = visual_m14_4_workspace_manager();
    visual_m14_4_render_workspace_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "15_reduced_1280x720_workspace_switcher",
        1280.0,
        720.0,
        1280,
        720,
        1.0,
        &manager,
    );
    visual_m14_4_render_market_switcher(
        &mut renderer,
        &obsidian,
        &out_dir,
        "16_hidpi_125_market_switcher",
        1920.0,
        1080.0,
        2400,
        1350,
        1.25,
        false,
    );
    visual_m14_4_render_template_gallery(
        &mut renderer,
        &obsidian,
        &out_dir,
        "17_hidpi_150_template_gallery",
        1920.0,
        1080.0,
        2880,
        1620,
        1.5,
    );
    visual_m14_4_render_selected_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "18_qhd_2560x1440_full_workspace",
        2560.0,
        1440.0,
        2560,
        1440,
        1.0,
        market_info("BTCUSDT"),
        ContentKind::CandlestickChart,
        "Full Workspace",
    );
    visual_m14_4_render_workspace_manager(
        &mut renderer,
        &Theme::Light,
        &out_dir,
        "19_light_theme_workspace_manager",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
    );
    let manager = visual_m14_4_workspace_manager();
    visual_m14_4_render_workspace_switcher(
        &mut renderer,
        &Theme::TokyoNight,
        &out_dir,
        "20_tokyonight_workspace_switcher",
        1920.0,
        1080.0,
        1920,
        1080,
        1.0,
        &manager,
    );
}

#[test]
#[ignore = "requires local GPU; writes M14.5 visual verification screenshots"]
fn render_m14_5_visual_snapshots() {
    let out_dir = std::env::var_os("FLOWSURFACE_M14_5_VISUAL_OUT").map_or_else(
        || PathBuf::from("target/m14_5_visual_snapshots"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out_dir).expect("create M14.5 visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let obsidian = obsidian_theme();
    let classic = classic_theme();
    let light = Theme::Light;
    let tokyonight = Theme::TokyoNight;
    let btc = market_info("BTCUSDT");
    let full_workspace_cases = [
        (
            "01_full_workspace_1920x1080_100",
            &obsidian,
            1920.0,
            1080.0,
            1920u32,
            1080u32,
            1.0f32,
        ),
        (
            "02_full_workspace_1280x720_100",
            &obsidian,
            1280.0,
            720.0,
            1280,
            720,
            1.0,
        ),
        (
            "03_full_workspace_2560x1440_100",
            &obsidian,
            2560.0,
            1440.0,
            2560,
            1440,
            1.0,
        ),
        (
            "04_full_workspace_1920x1080_125",
            &obsidian,
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
        ),
        (
            "05_full_workspace_1920x1080_150",
            &obsidian,
            1920.0,
            1080.0,
            2880,
            1620,
            1.5,
        ),
        (
            "06_full_workspace_theme_classic",
            &classic,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
        (
            "07_full_workspace_theme_light",
            &light,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
        (
            "08_full_workspace_theme_tokyonight",
            &tokyonight,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
    ];
    for (stem, theme, logical_w, logical_h, physical_w, physical_h, scale) in full_workspace_cases {
        visual_m14_4_render_selected_dashboard(
            &mut renderer,
            theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
            btc,
            ContentKind::CandlestickChart,
            "Full Workspace",
        );
    }

    let footprint_info = visual_m14_5_footprint_ticker();
    let mut footprint_full =
        visual_m14_5_footprint_dashboard(footprint_info, 960.0, 540.0, 24.0, None);
    visual_m14_5_render_standalone_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "09_footprint_full_zoom",
        960.0,
        540.0,
        &mut footprint_full,
    );
    let mut footprint_compact =
        visual_m14_5_footprint_dashboard(footprint_info, 520.0, 280.0, 34.0, None);
    visual_m14_5_render_standalone_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "10_footprint_compact_grouped",
        520.0,
        280.0,
        &mut footprint_compact,
    );
    let mut footprint_aggregate =
        visual_m14_5_footprint_dashboard(footprint_info, 320.0, 240.0, 26.0, Some(0.5));
    visual_m14_5_render_standalone_dashboard(
        &mut renderer,
        &obsidian,
        &out_dir,
        "11_footprint_narrow_aggregate",
        320.0,
        240.0,
        &mut footprint_aggregate,
    );

    visual_m14_5_render_gex_close_markers(
        &mut renderer,
        &obsidian,
        &out_dir,
        "12_gex_kpi_strip_and_marker_collision",
        540.0,
        480.0,
    );
    visual_m14_5_render_comparison_close_ends(
        &mut renderer,
        &obsidian,
        &out_dir,
        "13_comparison_two_series_and_axes",
        540.0,
        240.0,
    );
    visual_m14_5_render_maximized_pane(
        &mut renderer,
        &obsidian,
        &out_dir,
        "14_maximized_footprint_pane",
        1920.0,
        1080.0,
        ContentKind::FootprintChart,
    );
    visual_m14_5_render_maximized_pane(
        &mut renderer,
        &obsidian,
        &out_dir,
        "15_maximized_candlestick_pane",
        1920.0,
        1080.0,
        ContentKind::CandlestickChart,
    );
}

fn visual_m15_starter_dashboard(ticker: TickerInfo) -> Dashboard {
    Dashboard::empty(Uuid::new_v4()).with_workspace_market(Some(ticker))
}

fn visual_m15_render_starter(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
) {
    let btc = market_info("BTCUSDT");
    let sidebar = visual_m14_4_sidebar(false, None);
    let mut dashboard = visual_m15_starter_dashboard(btc);
    let spec = VisualM14_4Snapshot {
        stem,
        logical_w: 1920.0,
        logical_h: 1080.0,
        physical_w: 1920,
        physical_h: 1080,
        scale: 1.0,
        layout_name: "Blank Workspace",
        active_market: Some(btc),
        focus_kind: Some(ContentKind::Starter),
        layout_manager: None,
        market_switcher: None,
    };
    visual_m14_4_render_workspace_scene(renderer, theme, out_dir, spec, &mut dashboard, &sidebar);
}

fn visual_m15_render_settings(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    logical_w: f32,
    logical_h: f32,
    physical_w: u32,
    physical_h: u32,
    category: crate::screen::settings_page::SettingsCategory,
    update_state: &crate::update::UpdateState,
    scroll_pixels: f32,
) {
    let layout_manager = crate::modal::LayoutManager::new();
    visual_render_settings_page_with(
        renderer,
        theme,
        out_dir,
        stem,
        logical_w,
        logical_h,
        physical_w,
        physical_h,
        1.0,
        category,
        None,
        &layout_manager,
        update_state,
        scroll_pixels,
    );
    visual_m14_4_persist_png(out_dir, stem, physical_w, physical_h);
}

fn visual_m15_render_empty_searches(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
) {
    let sidebar = visual_m14_4_sidebar(true, None);
    let layouts: Vec<crate::layout::Layout> = Vec::new();
    let mut palette = CommandPalette::default();
    let palette_ctx = PaletteContext {
        layouts: &layouts,
        active_layout: None,
        tickers: sidebar.tickers_info(),
        can_toggle_maximize: false,
        focused_is_maximized: false,
        can_open_indicators: false,
        debug_terminal_enabled: false,
        available_height: 720.0,
    };
    let _ = palette.update(crate::modal::command_palette::Message::Toggle, &palette_ctx);
    let _ = palette.update(
        crate::modal::command_palette::Message::QueryChanged("zzzz-no-match".into()),
        &palette_ctx,
    );
    let mut switcher = crate::modal::market_switcher::MarketSwitcher::new();
    let _ = switcher.update(
        crate::modal::market_switcher::Message::Toggle,
        &sidebar.tickers_table,
    );
    let _ = switcher.update(
        crate::modal::market_switcher::Message::SearchChanged("zzzz-no-match".into()),
        &sidebar.tickers_table,
    );
    let palette_view = palette.view(&palette_ctx);
    let switcher_view = switcher
        .view(&sidebar.tickers_table, Some(market_info("BTCUSDT")))
        .map(crate::Message::MarketSwitcher);
    let mut element: Element<'_, crate::Message> = container(
        iced::widget::row![palette_view, switcher_view]
            .spacing(32)
            .align_y(iced::Alignment::Start),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(iced::Alignment::Center)
    .align_y(iced::Alignment::Center)
    .padding(48)
    .style(|theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        container::Style {
            text_color: Some(tokens.text_primary),
            background: Some(tokens.app_bg.into()),
            ..Default::default()
        }
    })
    .into();
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(1920.0, 1080.0),
        iced::Size::new(1920, 1080),
        1.0,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
    visual_m14_4_persist_png(out_dir, stem, 1920, 1080);
}

fn visual_m15_render_gex_offline(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
) {
    let btc = market_info("BTCUSDT");
    let gex_pane = data::Pane::GexChart {
        underlying: exchange::options::OptionsUnderlying::Btc,
        liquidity_reference: Some(btc),
        unsupported: true,
        settings: Settings::default(),
        link_group: None,
    };
    let chart_pane = visual_m14_4_extract_preset_pane(
        WorkspacePreset::FullWorkspace,
        Some(btc),
        ContentKind::CandlestickChart,
    );
    let split = data::Pane::Split {
        axis: data::layout::pane::Axis::Vertical,
        ratio: 0.5,
        a: Box::new(gex_pane),
        b: Box::new(chart_pane),
    };
    let mut dashboard = crate::layout::dashboard_from_data(
        data::Dashboard {
            pane: split,
            popout: Vec::new(),
        },
        Uuid::new_v4(),
    )
    .with_workspace_market(Some(btc));
    visual_prime_dashboard(&mut dashboard, 1920.0, 1080.0);
    let main_window = Window::new(window::Id::unique());
    let focus_id = dashboard
        .panes
        .iter()
        .find(|(_, pane)| pane.content.kind() == ContentKind::GexChart)
        .map(|(id, _)| *id);
    dashboard.focus = focus_id.map(|id| (main_window.id, id));
    let sidebar = visual_m14_4_sidebar(false, None);
    let now = std::time::Instant::now();
    let motion =
        crate::style::motion::MotionContext::new(data::MotionPreference::Standard, true, now);
    let stats = TickerStats {
        mark_price: Price::from_f64(50_125.25),
        daily_price_chg: 1.85,
        daily_volume: Qty::from_f64(2_450_000_000.0),
    };
    let health = dashboard.health_summary(main_window.id);
    let header = shell::header_view(shell::HeaderContext {
        layout_name: "GEX Workspace",
        brand_mark: crate::style::brand::mark_variant_for_theme(theme),
        active_market: Some(btc),
        active_pane_title: Some("GEX"),
        ticker_stats: Some(stats),
        connectivity_phase: ConnectivityPhase::Offline,
        connected_streams: 1,
        expected_streams: 3,
        menu_open: false,
    });
    let status_bar = shell::status_bar_view(shell::StatusBarContext {
        health,
        connectivity_phase: ConnectivityPhase::Offline,
        connected_streams: 1,
        expected_streams: 3,
        offline_reason: Some("Market streams interrupted"),
        debug_terminal_enabled: false,
        active_venue: Some(Venue::Binance),
        now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
    });
    let sidebar_view = sidebar
        .view(None, false, false)
        .map(crate::Message::Sidebar);
    let dashboard_view = dashboard
        .view(
            &main_window,
            &sidebar.tickers_table,
            data::UserTimezone::Utc,
            true,
            motion,
        )
        .map(|event| crate::Message::Dashboard {
            layout_id: None,
            event,
        });
    let workspace_row = iced::widget::row![sidebar_view, dashboard_view]
        .spacing(6)
        .padding(6);
    let base: Element<'_, crate::Message> = iced::widget::column![
        header,
        container(workspace_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true),
        status_bar,
    ]
    .width(Length::Fixed(1920.0))
    .height(Length::Fixed(1080.0))
    .into();
    let modal = crate::connection_lost_modal_content(
        1,
        3,
        motion,
        now - std::time::Duration::from_millis(600),
    );
    let mut element =
        crate::modal::main_dialog_modal(base, modal, crate::Message::ConnectionOverlayNoop);
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(1920.0, 1080.0),
        iced::Size::new(1920, 1080),
        1.0,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
    visual_m14_4_persist_png(out_dir, stem, 1920, 1080);
}

fn visual_m15_render_startup(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    out_dir: &Path,
    stem: &str,
    state: crate::widget::startup_splash::StartupViewState,
    visual_progress: f32,
    motion: crate::widget::startup_splash::StartupSplashMotion,
) {
    let variant = crate::style::brand::mark_variant_for_theme(theme);
    let mut element = crate::startup_loading_content(state, visual_progress, motion, variant);
    render_visual_element(
        renderer,
        &mut element,
        theme,
        iced::Size::new(640.0, 400.0),
        iced::Size::new(640, 400),
        1.0,
        out_dir,
        stem,
        iced::mouse::Cursor::Unavailable,
    );
    visual_m14_4_persist_png(out_dir, stem, 640, 400);
}

#[test]
#[ignore = "requires local GPU; writes M15 visual verification screenshots"]
fn render_m15_visual_snapshots() {
    let out_dir = std::env::var_os("FLOWSURFACE_M15_VISUAL_OUT").map_or_else(
        || PathBuf::from("target/m15_visual_snapshots"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out_dir).expect("create M15 visual qualification output directory");
    let runtime = tokio::runtime::Runtime::new().expect("create tokio runtime");
    let _guard = runtime.enter();
    let mut renderer = runtime
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::advanced::renderer::Settings {
                default_text_size: iced::Pixels(12.0),
                default_font: crate::style::UI_FONT,
                ..Default::default()
            },
            Some("wgpu"),
        ))
        .expect("create GPU headless renderer");
    {
        let mut fonts = iced_wgpu::graphics::text::font_system()
            .write()
            .expect("font system");
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_REGULAR_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::INTER_MEDIUM_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(
            crate::style::INTER_SEMIBOLD_BYTES,
        ));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        fonts.load_font(std::borrow::Cow::Borrowed(crate::style::ICONS_BYTES));
    }

    let obsidian = obsidian_theme();
    let classic = classic_theme();
    let light = Theme::Light;
    let tokyonight = Theme::TokyoNight;
    let btc = market_info("BTCUSDT");
    let full_workspace_cases = [
        (
            "01_full_workspace_1920x1080_100",
            &obsidian,
            1920.0,
            1080.0,
            1920u32,
            1080u32,
            1.0f32,
        ),
        (
            "02_full_workspace_1280x720_100",
            &obsidian,
            1280.0,
            720.0,
            1280,
            720,
            1.0,
        ),
        (
            "03_full_workspace_2560x1440_100",
            &obsidian,
            2560.0,
            1440.0,
            2560,
            1440,
            1.0,
        ),
        (
            "04_full_workspace_3840x2160_100",
            &obsidian,
            3840.0,
            2160.0,
            3840,
            2160,
            1.0,
        ),
        (
            "05_full_workspace_1920x1080_125",
            &obsidian,
            1920.0,
            1080.0,
            2400,
            1350,
            1.25,
        ),
        (
            "06_full_workspace_1920x1080_150",
            &obsidian,
            1920.0,
            1080.0,
            2880,
            1620,
            1.5,
        ),
        (
            "07_full_workspace_classic",
            &classic,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
        (
            "08_full_workspace_light",
            &light,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
        (
            "09_full_workspace_tokyonight",
            &tokyonight,
            1920.0,
            1080.0,
            1920,
            1080,
            1.0,
        ),
    ];
    for (stem, theme, logical_w, logical_h, physical_w, physical_h, scale) in full_workspace_cases {
        visual_m14_4_render_selected_dashboard(
            &mut renderer,
            theme,
            &out_dir,
            stem,
            logical_w,
            logical_h,
            physical_w,
            physical_h,
            scale,
            btc,
            ContentKind::CandlestickChart,
            "Full Workspace",
        );
    }

    let settings_update = crate::update::UpdateState::new(true, None);
    visual_m15_render_settings(
        &mut renderer,
        &obsidian,
        &out_dir,
        "10_settings_appearance_obsidian_1920x1080",
        1920.0,
        1080.0,
        1920,
        1080,
        crate::screen::settings_page::SettingsCategory::Appearance,
        &settings_update,
        215.0,
    );
    visual_m15_render_settings(
        &mut renderer,
        &obsidian,
        &out_dir,
        "11_settings_appearance_narrow_760x720",
        760.0,
        720.0,
        760,
        720,
        crate::screen::settings_page::SettingsCategory::Appearance,
        &settings_update,
        5000.0,
    );
    visual_m15_render_settings(
        &mut renderer,
        &light,
        &out_dir,
        "12_settings_appearance_light_1920x1080",
        1920.0,
        1080.0,
        1920,
        1080,
        crate::screen::settings_page::SettingsCategory::Appearance,
        &settings_update,
        215.0,
    );

    let mut about_update = crate::update::UpdateState::with_installed(
        crate::update::InstalledBuild {
            app_version: "0.8.10".to_string(),
            git_sha: Some("9f3a1c2".to_string()),
            git_branch: Some("main".to_string()),
            is_release_tag: true,
            is_official_release: true,
        },
        true,
        None,
    );
    about_update.status =
        crate::update::UpdateCheckStatus::Checked(crate::update::UpdateOutcome::UpdateAvailable(
            visual_m14_3_available_update(crate::update::ReleaseAvailability::DownloadableRelease),
        ));
    about_update.status_changed_at = Some(std::time::Instant::now());
    about_update.last_checked_at = chrono::DateTime::from_timestamp(1_735_689_600, 0);
    visual_m15_render_settings(
        &mut renderer,
        &obsidian,
        &out_dir,
        "13_settings_about_updates_obsidian",
        1920.0,
        1080.0,
        1920,
        1080,
        crate::screen::settings_page::SettingsCategory::About,
        &about_update,
        0.0,
    );

    visual_m15_render_starter(
        &mut renderer,
        &obsidian,
        &out_dir,
        "14_starter_workspace_obsidian",
    );
    visual_m15_render_starter(
        &mut renderer,
        &light,
        &out_dir,
        "15_starter_workspace_light",
    );
    visual_m15_render_empty_searches(
        &mut renderer,
        &obsidian,
        &out_dir,
        "16_empty_search_palette_and_market_picker",
    );
    visual_m15_render_gex_offline(
        &mut renderer,
        &obsidian,
        &out_dir,
        "17_gex_unavailable_and_offline_modal",
    );
    let stage_one = crate::widget::startup_splash::StartupProgressSnapshot {
        metadata_loading: true,
        metadata_loaded: 1,
        metadata_total: 4,
        unresolved_streams: 0,
        initializing_panes: 0,
        loading_panes: 0,
        loading_gex: 0,
        pane_count: 4,
        connectivity_online: false,
        connected_streams: 0,
        expected_streams: 12,
    }
    .view_state();
    let stage_three = crate::widget::startup_splash::StartupProgressSnapshot {
        metadata_loading: false,
        metadata_loaded: 4,
        metadata_total: 4,
        unresolved_streams: 0,
        initializing_panes: 0,
        loading_panes: 0,
        loading_gex: 0,
        pane_count: 4,
        connectivity_online: false,
        connected_streams: 8,
        expected_streams: 12,
    }
    .view_state();
    let standard_early =
        crate::widget::startup_splash::StartupSplashMotion::Animated { elapsed_secs: 0.25 };
    let standard_mid =
        crate::widget::startup_splash::StartupSplashMotion::Animated { elapsed_secs: 1.6 };

    visual_m15_render_startup(
        &mut renderer,
        &obsidian,
        &out_dir,
        "18_startup_brand_reveal",
        stage_one.clone(),
        stage_one.progress,
        standard_early,
    );
    visual_m15_render_startup(
        &mut renderer,
        &obsidian,
        &out_dir,
        "19_startup_standard_mid_obsidian",
        stage_three.clone(),
        stage_three.progress,
        standard_mid,
    );
    visual_m15_render_startup(
        &mut renderer,
        &obsidian,
        &out_dir,
        "20_startup_reduced_obsidian",
        stage_three.clone(),
        stage_three.progress,
        crate::widget::startup_splash::StartupSplashMotion::StaticFramed,
    );
    visual_m15_render_startup(
        &mut renderer,
        &obsidian,
        &out_dir,
        "21_startup_disabled_obsidian",
        stage_three.clone(),
        stage_three.progress,
        crate::widget::startup_splash::StartupSplashMotion::Static,
    );
    visual_m15_render_startup(
        &mut renderer,
        &light,
        &out_dir,
        "22_startup_light_theme",
        stage_three.clone(),
        stage_three.progress,
        standard_mid,
    );
}
