#[test]
fn news_tracker_filters_survive_saved_state_sanitization() {
    let mut pane = serde_json::json!({"NewsTracker": {"config": {"assets": "BTC,ETH", "min_impact": 75, "sort_by_impact": true}}});
    let mut warnings = Vec::new();
    sanitize_pane(&mut pane, &mut warnings);
    assert!(warnings.is_empty());
    let crate::Pane::NewsTracker { config } = serde_json::from_value(pane).unwrap() else {
        panic!("expected News Tracker")
    };
    assert_eq!(config.assets, "BTC,ETH");
    assert_eq!(config.min_impact, 75);
    assert!(config.sort_by_impact);
    let mut malformed = serde_json::json!({"NewsTracker":{"config":{"min_impact":"bad"}}});
    sanitize_pane(&mut malformed, &mut warnings);
    assert!(serde_json::from_value::<crate::Pane>(malformed).is_ok());
    assert_eq!(warnings.len(), 1);
}

use super::migration::sanitize_pane;
use super::state_io::SAVED_STATE_BACKUP_PATH;
use super::*;
use crate::config::state::CURRENT_SAVED_STATE_VERSION;
use crate::layout;
use crate::{Layout, State};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_state_path(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "flowsurface-saved-state-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create test data dir");
    dir.join(name)
}

fn valid_state() -> State {
    let mut state = State::default();
    state.layout_manager.layouts.push(Layout::default());
    state.layout_manager.active_layout = Some("Default".to_string());
    state
}

#[test]
fn missing_saved_state_returns_default() {
    let path = temp_state_path("missing.json");

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::MissingDefault(state) => {
            assert_eq!(state.saved_state_version, CURRENT_SAVED_STATE_VERSION);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn valid_current_saved_state_loads_cleanly() {
    let path = temp_state_path("saved-state.json");
    let state = valid_state();
    std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(loaded) => {
            assert_eq!(loaded.saved_state_version, CURRENT_SAVED_STATE_VERSION);
            assert_eq!(loaded.layout_manager.layouts.len(), 1);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn legacy_saved_state_without_version_is_migrated() {
    let path = temp_state_path("saved-state.json");
    let mut value = serde_json::to_value(valid_state()).unwrap();
    value.as_object_mut().unwrap().remove("saved_state_version");
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Migrated {
            state,
            from_version,
            to_version,
            backup_path,
        } => {
            assert_eq!(from_version, 0);
            assert_eq!(to_version, CURRENT_SAVED_STATE_VERSION);
            assert_eq!(state.saved_state_version, CURRENT_SAVED_STATE_VERSION);
            assert!(backup_path.is_some_and(|path| path.exists()));
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn missing_current_fields_use_defaults() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": { "Starter": {} }
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert_eq!(state.layout_manager.layouts.len(), 1);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn unknown_pane_enum_recovers_without_panic() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": { "RemovedPaneType": { "old": true } },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered {
            state, warnings, ..
        } => {
            assert_eq!(state.layout_manager.layouts.len(), 1);
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("unknown pane"))
            );
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn unknown_indicator_is_dropped_without_panic() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [],
                            "settings": {},
                            "indicators": ["Volume", "RemovedIndicator"],
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered { warnings, .. } => {
            assert!(warnings.iter().any(|warning| warning.contains("indicator")));
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn unsupported_exchange_data_is_dropped_without_losing_valid_layout_configuration() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [
                {
                    "name": "BTCUSDT",
                    "dashboard": {
                        "pane": {
                            "KlineChart": {
                                "layout": { "splits": [0.8], "autoscale": "FitToVisible" },
                                "kind": "Candles",
                                "drawings": [],
                                "stream_type": [{
                                    "Kline": {
                                        "ticker": "BinanceLinear:BTCUSDT",
                                        "timeframe": "M5"
                                    }
                                }],
                                "settings": {
                                    "visual_config": {
                                        "Kline": { "data_labels_always_visible": true }
                                    },
                                    "selected_basis": { "Time": "M5" }
                                },
                                "indicators": ["VolumeBubbles", "GexLevels"],
                                "link_group": null
                            }
                        },
                        "popout": []
                    }
                },
                {
                    "name": "Unsupported futures",
                    "dashboard": {
                        "pane": {
                            "KlineChart": {
                                "layout": { "splits": [], "autoscale": null },
                                "kind": "Candles",
                                "drawings": [],
                                "stream_type": [
                                    {
                                        "Kline": {
                                            "ticker": "RithmicFutures:CME-Delayed/NQU6",
                                            "timeframe": "M15"
                                        }
                                    },
                                    {
                                        "Trades": {
                                            "ticker": "RithmicFutures:CME-Delayed/NQU6"
                                        }
                                    }
                                ],
                                "settings": {},
                                "indicators": ["Volume"],
                                "link_group": null
                            }
                        },
                        "popout": []
                    }
                }
            ],
            "active_layout": "BTCUSDT"
        },
        "sidebar": {
            "position": "Left",
            "tickers_table": {
                "favorited_tickers": [
                    "BinanceLinear:BTCUSDT",
                    "RithmicFutures:CME-Delayed/NQU6"
                ],
                "show_favorites": false,
                "selected_sort_option": "VolumeDesc",
                "selected_exchanges": ["Binance", "Rithmic"],
                "selected_markets": ["LinearPerps", "Futures"]
            }
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered {
            state, warnings, ..
        } => {
            assert_eq!(state.layout_manager.layouts.len(), 2);
            assert!(warnings.iter().any(|warning| warning.contains("exchange")));
            assert!(warnings.iter().any(|warning| warning.contains("stream")));

            let crate::Pane::KlineChart {
                settings,
                indicators,
                stream_type,
                ..
            } = &state.layout_manager.layouts[0].dashboard.pane
            else {
                panic!("expected valid KlineChart pane");
            };
            assert_eq!(stream_type.len(), 1);
            assert!(settings.visual_config.is_some());
            assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::VolumeBubbles));
            assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::GexLevels));

            let crate::Pane::KlineChart { stream_type, .. } =
                &state.layout_manager.layouts[1].dashboard.pane
            else {
                panic!("expected unsupported KlineChart shell to be preserved");
            };
            assert!(stream_type.is_empty());

            let ticker_settings = state
                .sidebar
                .tickers_table
                .expect("ticker settings should be preserved");
            assert_eq!(
                ticker_settings.selected_exchanges,
                vec![exchange::adapter::Venue::Binance]
            );
            assert_eq!(ticker_settings.favorited_tickers.len(), 1);
        }
        _ => panic!("expected recovered state"),
    }
}

#[test]
fn removing_smc_and_legacy_cvd_controls_preserves_other_chart_settings() {
    use crate::chart::{indicator::KlineIndicator, kline::Config};
    let mut pane = serde_json::json!({"KlineChart":{
        "layout":{"splits":[0.75],"autoscale":"FitToVisible"},"kind":"Candles","drawings":[],
        "stream_type":[{"Kline":{"ticker":"BinanceLinear:BTCUSDT","timeframe":"M5"}}],
        "settings":{"selected_basis":{"Time":"M5"},"visual_config":{"Kline":{
            "data_labels_always_visible":true,"smc":{"swing_length":40},
            "cvd":{"render_style":"Candlesticks","reset":"DailyUtc","show_wicks":true,"line_width":2.0},
            "scripted":{"rsi_period":9}
        }}},"indicators":["Volume","SmartMoney","CumulativeDelta","Rsi"],"link_group":null
    }});
    let mut warnings = Vec::new();
    sanitize_pane(&mut pane, &mut warnings);
    assert_eq!(warnings, vec!["dropped unknown kline indicator"]);
    let crate::Pane::KlineChart {
        indicators,
        settings,
        stream_type,
        layout,
        ..
    } = serde_json::from_value(pane).unwrap()
    else {
        panic!("chart lost")
    };
    assert_eq!(
        indicators,
        vec![
            KlineIndicator::Volume,
            KlineIndicator::CumulativeDelta,
            KlineIndicator::Rsi
        ]
    );
    assert_eq!(layout.splits, vec![0.75]);
    assert_eq!(stream_type.len(), 1);
    let Some(crate::layout::pane::VisualConfig::Kline(config)) = settings.visual_config else {
        panic!("chart configuration lost")
    };
    assert!(config.data_labels_always_visible);
    assert_eq!(config.scripted.rsi_period, 9);
    assert!(!config.cvd.show_change_bars);
    let saved = serde_json::to_value(&config).unwrap();
    assert!(saved.get("smc").is_none());
    assert!(saved["cvd"].get("reset").is_none());
    assert_eq!(serde_json::from_value::<Config>(saved).unwrap(), *config);
}

#[test]
fn all_supported_kline_indicators_survive_recovery() {
    use crate::chart::indicator::{Indicator, KlineIndicator};
    let supported = KlineIndicator::for_market(exchange::adapter::MarketKind::LinearPerps);
    let mut indicators = serde_json::to_value(supported).unwrap();
    indicators
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!("FutureIndicator"));
    let mut pane = serde_json::json!({"KlineChart": {
        "layout": {"splits": [], "autoscale": null},
        "kind": "Candles", "drawings": [], "stream_type": [],
        "settings": {}, "indicators": indicators, "link_group": null
    }});
    let mut warnings = Vec::new();
    sanitize_pane(&mut pane, &mut warnings);
    assert_eq!(warnings, vec!["dropped unknown kline indicator"]);
    let crate::Pane::KlineChart { indicators, .. } = serde_json::from_value(pane).unwrap() else {
        panic!("supported chart must survive recovery");
    };
    assert_eq!(indicators, supported);
}

#[test]
fn overlay_indicators_are_preserved_through_sanitize() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [],
                            "settings": {},
                            "indicators": ["Volume", "VolumeBubbles", "SessionVolumeProfile", "Vwap", "GexLevels", "CumulativeDelta"],
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            let pane = &state.layout_manager.layouts[0].dashboard.pane;
            if let crate::Pane::KlineChart { indicators, .. } = pane {
                assert_eq!(
                    indicators.len(),
                    6,
                    "all overlay indicators should be preserved"
                );
                assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::Volume));
                assert!(
                    indicators.contains(&crate::chart::indicator::KlineIndicator::VolumeBubbles)
                );
                assert!(
                    indicators
                        .contains(&crate::chart::indicator::KlineIndicator::SessionVolumeProfile)
                );
                assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::Vwap));
                assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::GexLevels));
                assert!(
                    indicators.contains(&crate::chart::indicator::KlineIndicator::CumulativeDelta)
                );
            } else {
                panic!("expected KlineChart pane");
            }
        }
        _ => panic!("expected Loaded outcome"),
    }
}

#[test]
fn gex_pane_and_visual_config_are_preserved_through_sanitize() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "GexChart": {
                            "underlying": "Btc",
                            "settings": {
                                "visual_config": {
                                    "Gex": {
                                        "expiry_filter": "SevenDays",
                                        "price_range_percent": 20.0
                                    }
                                }
                            },
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            let pane = &state.layout_manager.layouts[0].dashboard.pane;
            let crate::Pane::GexChart { settings, .. } = pane else {
                panic!("expected GexChart pane");
            };
            let config = settings
                .visual_config
                .as_ref()
                .and_then(crate::layout::pane::VisualConfig::gex)
                .expect("GEX visual config");
            assert_eq!(config.price_range_percent, 20.0);
            assert_eq!(config.max_visible_strikes, 40);
        }
        _ => panic!("expected Loaded outcome"),
    }
}

#[test]
fn legacy_kline_gex_levels_are_migrated_to_indicator_config() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [],
                            "settings": {
                                "visual_config": {
                                    "Kline": {
                                        "gex_levels": {
                                            "expiry_filter": "ThirtyDays",
                                            "max_clusters": 7,
                                            "basis_mode": "ShiftToChartPrice"
                                        }
                                    }
                                }
                            },
                            "indicators": ["GexLevels"],
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered {
            state, warnings, ..
        } => {
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("gex_levels"))
            );
            let crate::Pane::KlineChart { settings, .. } =
                &state.layout_manager.layouts[0].dashboard.pane
            else {
                panic!("expected KlineChart pane");
            };
            let config = settings
                .visual_config
                .as_ref()
                .and_then(crate::layout::pane::VisualConfig::kline)
                .expect("Kline visual config");
            let levels = config.gex_levels();
            assert_eq!(
                levels.expiry_filter,
                crate::chart::gex::GexExpiryFilter::ThirtyDays
            );
            assert_eq!(levels.current_profile_width_percent, 5.0);

            let serialized = serde_json::to_value(config).unwrap();
            assert!(serialized.get("gex_levels").is_none());
            assert!(
                serialized["indicator_configs"]["gex_levels"]
                    .get("max_clusters")
                    .is_none()
            );
        }
        _ => panic!("expected recovered state with migration warning"),
    }
}

#[test]
fn null_visual_config_loads_cleanly() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "Ladder": {
                            "stream_type": [],
                            "settings": {
                                "tick_multiply": 200,
                                "visual_config": null,
                                "selected_basis": null
                            },
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert_eq!(state.layout_manager.layouts.len(), 1);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn recovered_saved_state_is_persisted() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [],
                            "settings": {
                                "visual_config": { "RemovedConfig": {} }
                            },
                            "indicators": [],
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered { warnings, .. } => {
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("visual config"))
            );
        }
        _ => panic!("unexpected outcome"),
    }

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert_eq!(state.layout_manager.layouts.len(), 1);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn offscreen_main_window_position_recovers_to_centered_startup() {
    let path = temp_state_path("saved-state.json");
    let mut state = valid_state();
    state.main_window = Some(layout::Window {
        width: 800.0,
        height: 600.0,
        pos_x: -25_600.0,
        pos_y: -25_600.0,
    });
    std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered {
            state, warnings, ..
        } => {
            assert!(state.main_window.is_none());
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("off-screen"))
            );
        }
        _ => panic!("unexpected outcome"),
    }

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert!(state.main_window.is_none());
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn nearby_negative_main_window_position_is_preserved() {
    let path = temp_state_path("saved-state.json");
    let mut state = valid_state();
    state.main_window = Some(layout::Window {
        width: 800.0,
        height: 600.0,
        pos_x: 1912.0,
        pos_y: -8.0,
    });
    std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            let window = state.main_window.expect("main window should be preserved");
            assert_eq!(window.pos_x, 1912.0);
            assert_eq!(window.pos_y, -8.0);
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn legacy_heatmap_iceberg_detector_migrates_indicator_and_preserves_settings() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Default",
                "dashboard": {
                    "pane": {
                        "HeatmapChart": {
                            "layout": { "splits": [], "autoscale": null },
                            "studies": [],
                            "stream_type": [],
                            "settings": {
                                "visual_config": {
                                    "Heatmap": {
                                        "iceberg_detector": {
                                            "enabled": true,
                                            "minimum_score": 88,
                                            "minimum_refill_count": 7,
                                            "reorder_window_ms": 320,
                                            "minimum_refill_ratio": 0.85,
                                            "retention_seconds": 450
                                        }
                                    }
                                }
                            },
                            "indicators": ["Volume"],
                            "link_group": null
                        }
                    },
                    "popout": [[
                        {
                            "ShaderHeatmap": {
                                "studies": [],
                                "stream_type": [],
                                "settings": {
                                    "visual_config": {
                                        "Heatmap": {
                                            "iceberg_detector": {
                                                "enabled": true,
                                                "minimum_score": 91,
                                                "minimum_refill_count": 5
                                            }
                                        }
                                    }
                                },
                                "indicators": ["Volume"],
                                "link_group": null
                            }
                        },
                        { "width": 800.0, "height": 600.0, "pos_x": 0.0, "pos_y": 0.0 }
                    ]]
                }
            }],
            "active_layout": "Default"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    let StateLoadOutcome::Loaded(state) = load_saved_state_from_path(&path) else {
        panic!("expected loaded state");
    };
    let dashboard = &state.layout_manager.layouts[0].dashboard;
    let crate::Pane::HeatmapChart {
        indicators,
        settings,
        ..
    } = &dashboard.pane
    else {
        panic!("expected HeatmapChart pane");
    };
    assert_eq!(
        indicators,
        &vec![
            crate::chart::indicator::HeatmapIndicator::Volume,
            crate::chart::indicator::HeatmapIndicator::IcebergDetection
        ]
    );
    let config = settings
        .visual_config
        .as_ref()
        .and_then(crate::layout::pane::VisualConfig::heatmap)
        .expect("heatmap config preserved");
    assert!(config.iceberg_detector.enabled);
    assert_eq!(config.iceberg_detector.minimum_score, 88);
    assert_eq!(config.iceberg_detector.minimum_refill_count, 7);
    assert_eq!(config.iceberg_detector.reorder_window_ms, 320);
    assert_eq!(config.iceberg_detector.minimum_refill_ratio, 0.85);
    assert_eq!(config.iceberg_detector.retention_seconds, 450);

    let crate::Pane::ShaderHeatmap {
        indicators,
        settings,
        ..
    } = &dashboard.popout[0].0
    else {
        panic!("expected ShaderHeatmap popout pane");
    };
    assert!(
        indicators.contains(&crate::chart::indicator::HeatmapIndicator::IcebergDetection),
        "popout pane must also migrate"
    );
    let config = settings
        .visual_config
        .as_ref()
        .and_then(crate::layout::pane::VisualConfig::heatmap)
        .expect("popout heatmap config preserved");
    assert!(config.iceberg_detector.enabled);
    assert_eq!(config.iceberg_detector.minimum_score, 91);
    assert_eq!(config.iceberg_detector.minimum_refill_count, 5);
}

#[test]
fn invalid_json_is_corrupt_and_backed_up_without_overwrite() {
    let path = temp_state_path("saved-state.json");
    std::fs::write(&path, "{ not json").unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Corrupt {
            backup_path,
            original_path,
            ..
        } => {
            assert_eq!(original_path, path);
            assert_eq!(
                std::fs::read_to_string(&original_path).unwrap(),
                "{ not json"
            );
            assert!(backup_path.is_some_and(|path| path.exists()));
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn legacy_link_group_values_deserialize_and_sanitize_to_none() {
    let groups = ["A", "B", "C", "D", "E", "F", "G", "H", "I"];
    for group in groups {
        let pane: crate::Pane = serde_json::from_value(serde_json::json!({
            "Starter": { "link_group": group }
        }))
        .unwrap_or_else(|err| panic!("legacy link_group {group} must deserialize: {err}"));
        let crate::Pane::Starter {
            link_group: Some(parsed),
        } = pane
        else {
            panic!("legacy link_group {group} must deserialize into a LinkGroup");
        };
        assert_eq!(
            serde_json::to_value(parsed).unwrap(),
            serde_json::json!(group)
        );
    }

    let symbols = [
        "BTCUSDT", "ETHUSDT", "SOLUSDT", "XRPUSDT", "BNBUSDT", "DOGEUSDT", "AVAXUSDT", "LINKUSDT",
        "ADAUSDT",
    ];
    let popout = groups
        .iter()
        .copied()
        .zip(symbols)
        .map(|(group, symbol)| {
            serde_json::json!([
                {
                    "KlineChart": {
                        "layout": { "splits": [], "autoscale": null },
                        "kind": "Candles",
                        "drawings": [],
                        "stream_type": [
                            { "Kline": { "ticker": format!("BinanceLinear:{symbol}"), "timeframe": "M15" } }
                        ],
                        "settings": { "selected_basis": { "Time": "M15" } },
                        "indicators": ["Volume"],
                        "link_group": group
                    }
                },
                { "width": 800.0, "height": 600.0, "pos_x": 0.0, "pos_y": 0.0 }
            ])
        })
        .collect::<Vec<_>>();
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Legacy Link Groups",
                "dashboard": {
                    "pane": { "Starter": {} },
                    "popout": popout
                }
            }],
            "active_layout": "Legacy Link Groups"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    let StateLoadOutcome::Loaded(state) = load_saved_state_from_path(&path) else {
        panic!("legacy link_group saved state must load cleanly");
    };
    let dashboard = &state.layout_manager.layouts[0].dashboard;
    assert_eq!(dashboard.popout.len(), groups.len());
    for (index, (pane, window)) in dashboard.popout.iter().enumerate() {
        assert_eq!(window.width, 800.0);
        let crate::Pane::KlineChart {
            stream_type,
            settings,
            indicators,
            link_group,
            ..
        } = pane
        else {
            panic!("legacy pane {} must be preserved", groups[index]);
        };
        assert!(
            link_group.is_none(),
            "legacy link_group {} must be cleared",
            groups[index]
        );
        assert!(settings.selected_basis.is_some());
        assert_eq!(indicators.len(), 1);
        assert!(indicators.contains(&crate::chart::indicator::KlineIndicator::Volume));
        let crate::stream::PersistStreamKind::Kline { ticker, timeframe } = &stream_type[0] else {
            panic!("legacy kline stream must be preserved");
        };
        assert_eq!(ticker.to_string(), symbols[index]);
        assert_eq!(*timeframe, exchange::Timeframe::M15);
    }
}

#[test]
fn atomic_save_creates_final_file_and_rolling_backup() {
    let path = temp_state_path("saved-state.json");
    std::fs::write(&path, "previous").unwrap();
    let json = serde_json::to_string(&valid_state()).unwrap();

    write_json_to_file_atomic_at(&json, &path).unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
    assert_eq!(
        std::fs::read_to_string(path.parent().unwrap().join(SAVED_STATE_BACKUP_PATH)).unwrap(),
        "previous"
    );
    assert!(!path.with_extension("json.tmp").exists());
}

#[test]
fn legacy_saved_state_without_favorite_drawing_tools_loads_empty_favorites() {
    let path = temp_state_path("saved-state.json");
    let mut value = serde_json::to_value(valid_state()).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("favorite_drawing_tools");
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert!(state.favorite_drawing_tools.is_empty());
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn update_preferences_default_for_legacy_state_and_round_trip() {
    let path = temp_state_path("saved-state.json");
    let mut value = serde_json::to_value(valid_state()).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("automatic_update_checks");
    object.remove("dismissed_update_version");
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(state) => {
            assert!(state.automatic_update_checks);
            assert_eq!(state.dismissed_update_version, None);
        }
        _ => panic!("unexpected outcome"),
    }

    let state = valid_state().with_update_preferences(false, Some("v0.9.0".to_string()));
    std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(loaded) => {
            assert!(!loaded.automatic_update_checks);
            assert_eq!(loaded.dismissed_update_version.as_deref(), Some("v0.9.0"));
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn favorite_drawing_tools_round_trip_and_sanitize() {
    use crate::chart::kline::drawing::DrawingTool;

    let path = temp_state_path("saved-state.json");
    let state = valid_state().with_favorite_drawing_tools(vec![
        DrawingTool::TrendLine,
        DrawingTool::Rectangle,
        DrawingTool::TrendLine,
        DrawingTool::Select,
    ]);
    assert_eq!(
        state.favorite_drawing_tools,
        vec![DrawingTool::TrendLine, DrawingTool::Rectangle]
    );

    write_json_to_file_atomic_at(&serde_json::to_string(&state).unwrap(), &path).unwrap();
    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Loaded(loaded) => {
            assert_eq!(
                loaded.favorite_drawing_tools,
                vec![DrawingTool::TrendLine, DrawingTool::Rectangle]
            );
        }
        _ => panic!("unexpected outcome"),
    }

    let mut value = serde_json::to_value(valid_state()).unwrap();
    value["favorite_drawing_tools"] =
        serde_json::json!(["Pen", "Pen", "Select", "RemovedTool", "Fibonacci"]);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    match load_saved_state_from_path(&path) {
        StateLoadOutcome::Recovered {
            state, warnings, ..
        } => {
            assert_eq!(
                state.favorite_drawing_tools,
                vec![DrawingTool::Pen, DrawingTool::Fibonacci]
            );
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("favorite drawing tool"))
            );
        }
        _ => panic!("unexpected outcome"),
    }
}

#[test]
fn legacy_saved_state_v1_missing_market_context_and_preferences_use_defaults() {
    use crate::layout::pane::MarketSource;

    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": 1,
        "layout_manager": {
            "layouts": [{
                "name": "Legacy BTC",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [0.7], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [{
                                "Kline": {
                                    "ticker": "BinanceLinear:BTCUSDT",
                                    "timeframe": "M15"
                                }
                            }],
                            "settings": {},
                            "indicators": ["Volume"],
                            "link_group": null
                        }
                    },
                    "popout": []
                }
            }],
            "active_layout": "Legacy BTC"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    let StateLoadOutcome::Loaded(state) = load_saved_state_from_path(&path) else {
        panic!("legacy v1 saved state must load without recovery");
    };
    let layout = &state.layout_manager.layouts[0];
    assert!(layout.id.is_none());
    assert!(layout.template_source.is_none());
    assert_eq!(
        layout.market_ticker(),
        Some(exchange::Ticker::new(
            "BTCUSDT",
            exchange::adapter::Exchange::BinanceLinear
        ))
    );
    let crate::Pane::KlineChart {
        drawings_by_ticker,
        settings,
        ..
    } = &layout.dashboard.pane
    else {
        panic!("expected KlineChart pane");
    };
    assert!(drawings_by_ticker.is_empty());
    assert_eq!(settings.market_source, MarketSource::Workspace);
    assert!(state.auto_save_workspaces);
    assert!(state.restore_last_workspace);
}

#[test]
fn legacy_mixed_market_workspace_migrates_market_and_pane_sources() {
    use crate::layout::pane::MarketSource;

    fn pane_market_source(pane: &crate::Pane) -> MarketSource {
        match pane {
            crate::Pane::HeatmapChart { settings, .. }
            | crate::Pane::ShaderHeatmap { settings, .. }
            | crate::Pane::KlineChart { settings, .. }
            | crate::Pane::GexChart { settings, .. }
            | crate::Pane::ComparisonChart { settings, .. }
            | crate::Pane::TimeAndSales { settings, .. }
            | crate::Pane::Ladder { settings, .. } => settings.market_source,
            crate::Pane::NewsTracker { config } => config.market_source,
            crate::Pane::Starter { .. } | crate::Pane::Split { .. } => {
                panic!("pane has no market source")
            }
        }
    }

    let window = serde_json::json!({
        "width": 800.0,
        "height": 600.0,
        "pos_x": 0.0,
        "pos_y": 0.0
    });
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Mixed Markets",
                "dashboard": {
                    "pane": {
                        "KlineChart": {
                            "layout": { "splits": [0.7], "autoscale": null },
                            "kind": "Candles",
                            "stream_type": [{
                                "Kline": {
                                    "ticker": "BinanceLinear:BTCUSDT",
                                    "timeframe": "M15"
                                }
                            }],
                            "settings": {},
                            "indicators": ["Volume"],
                            "link_group": null
                        }
                    },
                    "popout": [
                        [
                            {
                                "ShaderHeatmap": {
                                    "studies": [],
                                    "stream_type": [{
                                        "Kline": {
                                            "ticker": "BinanceLinear:BTCUSDT",
                                            "timeframe": "M15"
                                        }
                                    }],
                                    "settings": {},
                                    "indicators": [],
                                    "link_group": null
                                }
                            },
                            window
                        ],
                        [
                            {
                                "Ladder": {
                                    "stream_type": [{
                                        "Kline": {
                                            "ticker": "BinanceLinear:ETHUSDT",
                                            "timeframe": "M15"
                                        }
                                    }],
                                    "settings": {},
                                    "link_group": null
                                }
                            },
                            window
                        ],
                        [
                            {
                                "TimeAndSales": {
                                    "stream_type": [{
                                        "Kline": {
                                            "ticker": "BinanceSpot:BTCUSDT",
                                            "timeframe": "M15"
                                        }
                                    }],
                                    "settings": {},
                                    "link_group": null
                                }
                            },
                            window
                        ],
                        [
                            {
                                "HeatmapChart": {
                                    "layout": { "splits": [], "autoscale": null },
                                    "studies": [],
                                    "stream_type": [],
                                    "settings": {},
                                    "indicators": [],
                                    "link_group": null
                                }
                            },
                            window
                        ],
                        [
                            {
                                "NewsTracker": {
                                    "config": { "assets": "ETH" }
                                }
                            },
                            window
                        ],
                        [
                            {
                                "NewsTracker": {
                                    "config": { "assets": "" }
                                }
                            },
                            window
                        ]
                    ]
                }
            }],
            "active_layout": "Mixed Markets"
        }
    });
    let path = temp_state_path("saved-state.json");
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    let StateLoadOutcome::Loaded(state) = load_saved_state_from_path(&path) else {
        panic!("mixed-market legacy workspace must load without recovery");
    };
    let layout = &state.layout_manager.layouts[0];
    assert_eq!(
        layout.market_ticker(),
        Some(exchange::Ticker::new(
            "BTCUSDT",
            exchange::adapter::Exchange::BinanceLinear
        ))
    );
    let crate::Pane::KlineChart { settings, .. } = &layout.dashboard.pane else {
        panic!("expected KlineChart pane");
    };
    assert_eq!(settings.market_source, MarketSource::Workspace);

    let popout = &layout.dashboard.popout;
    assert_eq!(popout.len(), 6);
    assert_eq!(pane_market_source(&popout[0].0), MarketSource::Workspace);
    assert_eq!(pane_market_source(&popout[1].0), MarketSource::Independent);
    assert_eq!(pane_market_source(&popout[2].0), MarketSource::Independent);
    assert_eq!(pane_market_source(&popout[3].0), MarketSource::Workspace);

    let crate::Pane::NewsTracker { config } = &popout[4].0 else {
        panic!("expected explicit-filter News Tracker");
    };
    assert_eq!(config.assets, "ETH");
    assert_eq!(config.market_source, MarketSource::Independent);
    let crate::Pane::NewsTracker { config } = &popout[5].0 else {
        panic!("expected empty-filter News Tracker");
    };
    assert!(config.assets.is_empty());
    assert_eq!(config.market_source, MarketSource::Workspace);
    assert_eq!(config.workspace_asset.as_deref(), Some("BTC"));
}

#[test]
fn legacy_starter_only_workspace_keeps_no_market() {
    let path = temp_state_path("saved-state.json");
    let value = serde_json::json!({
        "saved_state_version": CURRENT_SAVED_STATE_VERSION,
        "layout_manager": {
            "layouts": [{
                "name": "Starter",
                "dashboard": {
                    "pane": { "Starter": {} },
                    "popout": []
                }
            }],
            "active_layout": "Starter"
        }
    });
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    let StateLoadOutcome::Loaded(state) = load_saved_state_from_path(&path) else {
        panic!("starter-only legacy workspace must load without recovery");
    };
    assert!(state.layout_manager.layouts[0].market.is_none());
}
