use super::state_io::MigrationReport;
use crate::config::state::{CURRENT_SAVED_STATE_VERSION, State};
use crate::layout::Layout;

pub(super) fn migrate_saved_state_value(value: &mut serde_json::Value) -> MigrationReport {
    let from_version = value
        .get("saved_state_version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(0);
    let mut report = MigrationReport::new(from_version);

    if !value.is_object() {
        report
            .warnings
            .push("saved state root was not an object; using defaults".to_string());
        *value = serde_json::json!({});
    }

    let root = value
        .as_object_mut()
        .expect("root object after normalization");
    root.insert(
        "saved_state_version".to_string(),
        serde_json::json!(CURRENT_SAVED_STATE_VERSION),
    );

    if let Some(layout_manager) = root.get_mut("layout_manager") {
        sanitize_layout_manager(layout_manager, &mut report.warnings);
    }

    if let Some(sidebar) = root.get_mut("sidebar") {
        sanitize_sidebar_value(sidebar, &mut report.warnings);
    }

    if let Some(favorites) = root.get_mut("favorite_drawing_tools") {
        sanitize_favorite_drawing_tools_value(favorites, &mut report.warnings);
    }

    report
}

pub(super) fn sanitize_state(state: &mut State, warnings: &mut Vec<String>) {
    if state.layout_manager.layouts.is_empty() {
        warnings.push("saved state contained no layouts; added default layout".to_string());
        state.layout_manager.layouts.push(Layout::default());
        state.layout_manager.active_layout = Some("Default".to_string());
    }

    if let Some(active) = &state.layout_manager.active_layout
        && !state
            .layout_manager
            .layouts
            .iter()
            .any(|layout| layout.name == *active)
    {
        warnings.push(format!(
            "active layout '{active}' was missing; selected first available layout"
        ));
        state.layout_manager.active_layout = state
            .layout_manager
            .layouts
            .first()
            .map(|layout| layout.name.clone());
    }

    for layout in &mut state.layout_manager.layouts {
        migrate_legacy_heatmap_iceberg_indicator(&mut layout.dashboard.pane);
        clear_legacy_link_group(&mut layout.dashboard.pane);
        for (pane, _) in &mut layout.dashboard.popout {
            migrate_legacy_heatmap_iceberg_indicator(pane);
            clear_legacy_link_group(pane);
        }
        migrate_legacy_workspace_market_context(layout);
    }

    state.favorite_drawing_tools = crate::chart::kline::drawing::sanitize_favorite_drawing_tools(
        std::mem::take(&mut state.favorite_drawing_tools),
    );

    sanitize_main_window(state, warnings);
}

pub fn migrate_legacy_heatmap_iceberg_indicator(pane: &mut crate::layout::pane::Pane) {
    use crate::chart::indicator::HeatmapIndicator;
    use crate::layout::pane::{Pane, VisualConfig};

    match pane {
        Pane::Split { a, b, .. } => {
            migrate_legacy_heatmap_iceberg_indicator(a);
            migrate_legacy_heatmap_iceberg_indicator(b);
        }
        Pane::HeatmapChart {
            indicators,
            settings,
            ..
        }
        | Pane::ShaderHeatmap {
            indicators,
            settings,
            ..
        } => {
            if let Some(VisualConfig::Heatmap(config)) = &settings.visual_config
                && config.iceberg_detector.enabled
                && !indicators.contains(&HeatmapIndicator::IcebergDetection)
            {
                indicators.push(HeatmapIndicator::IcebergDetection);
            }
        }
        _ => {}
    }
}

pub fn migrate_legacy_workspace_market_context(layout: &mut Layout) {
    if layout.market.is_some() {
        return;
    }

    let mut tickers = Vec::new();
    collect_market_pane_tickers(&layout.dashboard.pane, &mut tickers);
    for (pane, _) in &layout.dashboard.popout {
        collect_market_pane_tickers(pane, &mut tickers);
    }

    let mut counts: Vec<(exchange::Ticker, usize)> = Vec::new();
    for ticker in tickers {
        if let Some((_, count)) = counts
            .iter_mut()
            .find(|(candidate, _)| *candidate == ticker)
        {
            *count += 1;
        } else {
            counts.push((ticker, 1));
        }
    }

    let mut primary = None;
    let mut best_count = 0;
    for (ticker, count) in counts {
        if primary.is_none() || count > best_count {
            primary = Some(ticker);
            best_count = count;
        }
    }
    let Some(primary) = primary else {
        return;
    };

    layout.market = Some(exchange::SerTicker::from_parts(primary));
    migrate_pane_market_sources(&mut layout.dashboard.pane, primary);
    for (pane, _) in &mut layout.dashboard.popout {
        migrate_pane_market_sources(pane, primary);
    }
}

fn collect_market_pane_tickers(pane: &crate::layout::pane::Pane, out: &mut Vec<exchange::Ticker>) {
    use crate::layout::pane::Pane;

    match pane {
        Pane::Split { a, b, .. } => {
            collect_market_pane_tickers(a, out);
            collect_market_pane_tickers(b, out);
        }
        Pane::HeatmapChart { stream_type, .. }
        | Pane::ShaderHeatmap { stream_type, .. }
        | Pane::KlineChart { stream_type, .. }
        | Pane::ComparisonChart { stream_type, .. }
        | Pane::TimeAndSales { stream_type, .. }
        | Pane::Ladder { stream_type, .. } => {
            if let Some(ticker) = stream_type.first().map(persisted_stream_ticker) {
                out.push(ticker);
            }
        }
        Pane::Starter { .. } | Pane::GexChart { .. } | Pane::NewsTracker { .. } => {}
    }
}

fn persisted_stream_ticker(stream: &crate::stream::PersistStreamKind) -> exchange::Ticker {
    match stream {
        crate::stream::PersistStreamKind::Kline { ticker, .. }
        | crate::stream::PersistStreamKind::Trades { ticker } => *ticker,
        crate::stream::PersistStreamKind::Depth(depth)
        | crate::stream::PersistStreamKind::DepthAndTrades(depth) => depth.ticker,
    }
}

fn migrate_pane_market_sources(pane: &mut crate::layout::pane::Pane, primary: exchange::Ticker) {
    use crate::layout::pane::{MarketSource, Pane};
    use exchange::options::resolve_gex_source;

    match pane {
        Pane::Split { a, b, .. } => {
            migrate_pane_market_sources(a, primary);
            migrate_pane_market_sources(b, primary);
        }
        Pane::HeatmapChart {
            stream_type,
            settings,
            ..
        }
        | Pane::ShaderHeatmap {
            stream_type,
            settings,
            ..
        }
        | Pane::KlineChart {
            stream_type,
            settings,
            ..
        }
        | Pane::ComparisonChart {
            stream_type,
            settings,
            ..
        }
        | Pane::TimeAndSales {
            stream_type,
            settings,
            ..
        }
        | Pane::Ladder {
            stream_type,
            settings,
            ..
        } => {
            let pane_ticker = stream_type.first().map(persisted_stream_ticker);
            settings.market_source = match pane_ticker {
                Some(ticker) if ticker != primary => MarketSource::Independent,
                Some(_) | None => MarketSource::Workspace,
            };
        }
        Pane::GexChart {
            underlying,
            liquidity_reference,
            settings,
            ..
        } => {
            let matching_underlying = resolve_gex_source(primary)
                .is_some_and(|source| source.source_underlying() == *underlying);
            let matching_reference =
                liquidity_reference.is_none_or(|reference| reference.ticker == primary);
            settings.market_source = if matching_underlying && matching_reference {
                MarketSource::Workspace
            } else {
                MarketSource::Independent
            };
        }
        Pane::NewsTracker { config } => {
            if config.assets.trim().is_empty() {
                let (symbol, _) = primary.display_symbol_and_type();
                config.market_source = MarketSource::Workspace;
                config.workspace_asset = Some(crate::news::normalize_asset(&symbol));
            } else {
                config.market_source = MarketSource::Independent;
            }
        }
        Pane::Starter { .. } => {}
    }
}

fn clear_legacy_link_group(pane: &mut crate::layout::pane::Pane) {
    use crate::layout::pane::Pane;

    match pane {
        Pane::Split { a, b, .. } => {
            clear_legacy_link_group(a);
            clear_legacy_link_group(b);
        }
        Pane::Starter { link_group }
        | Pane::HeatmapChart { link_group, .. }
        | Pane::ShaderHeatmap { link_group, .. }
        | Pane::KlineChart { link_group, .. }
        | Pane::GexChart { link_group, .. }
        | Pane::ComparisonChart { link_group, .. }
        | Pane::TimeAndSales { link_group, .. }
        | Pane::Ladder { link_group, .. } => *link_group = None,
        Pane::NewsTracker { .. } => {}
    }
}

fn sanitize_main_window(state: &mut State, warnings: &mut Vec<String>) {
    const MAX_REASONABLE_WINDOW_COORD: f32 = 20_000.0;

    let Some(window) = state.main_window else {
        return;
    };

    let invalid_size = !window.width.is_finite()
        || !window.height.is_finite()
        || window.width <= 0.0
        || window.height <= 0.0;
    let invalid_position = !window.pos_x.is_finite()
        || !window.pos_y.is_finite()
        || window.pos_x.abs() > MAX_REASONABLE_WINDOW_COORD
        || window.pos_y.abs() > MAX_REASONABLE_WINDOW_COORD;

    if invalid_size || invalid_position {
        state.main_window = None;
        warnings
            .push("main window position was invalid or off-screen; opening centered".to_string());
    }
}

fn sanitize_layout_manager(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(layout_manager) = value.as_object_mut() else {
        warnings.push("layout manager was invalid; using default layout".to_string());
        *value =
            serde_json::json!({ "layouts": [default_layout_value()], "active_layout": "Default" });
        return;
    };

    match layout_manager
        .get_mut("layouts")
        .and_then(serde_json::Value::as_array_mut)
    {
        Some(layouts) => {
            for layout in layouts {
                sanitize_layout(layout, warnings);
            }
        }
        None => {
            warnings.push("layouts list was missing; added default layout".to_string());
            layout_manager.insert(
                "layouts".to_string(),
                serde_json::json!([default_layout_value()]),
            );
        }
    }
}

fn sanitize_layout(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(layout) = value.as_object_mut() else {
        warnings.push("layout entry was invalid; replaced with default layout".to_string());
        *value = default_layout_value();
        return;
    };

    if !layout.get("name").is_some_and(serde_json::Value::is_string) {
        layout.insert("name".to_string(), serde_json::json!("Recovered"));
    }

    let dashboard = layout
        .entry("dashboard")
        .or_insert_with(|| serde_json::json!({}));
    sanitize_dashboard(dashboard, warnings);
}

fn sanitize_dashboard(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(dashboard) = value.as_object_mut() else {
        warnings.push("dashboard was invalid; replaced with starter pane".to_string());
        *value = serde_json::json!({ "pane": default_pane_value(), "popout": [] });
        return;
    };

    sanitize_pane(
        dashboard.entry("pane").or_insert_with(default_pane_value),
        warnings,
    );

    match dashboard
        .get_mut("popout")
        .and_then(serde_json::Value::as_array_mut)
    {
        Some(popouts) => {
            popouts.retain_mut(|entry| {
                let Some(pair) = entry.as_array_mut() else {
                    warnings.push("dropped invalid popout entry".to_string());
                    return false;
                };
                if pair.len() != 2 {
                    warnings.push("dropped invalid popout tuple".to_string());
                    return false;
                }
                sanitize_pane(&mut pair[0], warnings);
                true
            });
        }
        None => {
            dashboard.insert("popout".to_string(), serde_json::json!([]));
        }
    }
}

pub(super) fn sanitize_pane(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(object) = value.as_object_mut() else {
        warnings.push("pane was invalid; replaced with starter pane".to_string());
        *value = default_pane_value();
        return;
    };

    if object.len() != 1 {
        warnings.push("pane had invalid tagged form; replaced with starter pane".to_string());
        *value = default_pane_value();
        return;
    }

    let tag = object.keys().next().cloned().unwrap_or_default();
    if tag != "Split"
        && let Some(pane) = object
            .get_mut(&tag)
            .and_then(serde_json::Value::as_object_mut)
    {
        pane.insert("link_group".to_string(), serde_json::Value::Null);
    }
    match tag.as_str() {
        "Split" => {
            let Some(split) = object
                .get_mut("Split")
                .and_then(serde_json::Value::as_object_mut)
            else {
                warnings.push("split pane was invalid; replaced with starter pane".to_string());
                *value = default_pane_value();
                return;
            };
            if !matches!(
                split.get("axis").and_then(serde_json::Value::as_str),
                Some("Horizontal" | "Vertical")
            ) {
                split.insert("axis".to_string(), serde_json::json!("Horizontal"));
                warnings.push("split pane axis was invalid; defaulted to horizontal".to_string());
            }
            let ratio = split
                .get("ratio")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.5)
                .clamp(0.05, 0.95);
            split.insert("ratio".to_string(), serde_json::json!(ratio));
            sanitize_pane(
                split.entry("a").or_insert_with(default_pane_value),
                warnings,
            );
            sanitize_pane(
                split.entry("b").or_insert_with(default_pane_value),
                warnings,
            );
        }
        "Starter" => {}
        "NewsTracker" => {
            if let Some(pane) = object
                .get_mut("NewsTracker")
                .and_then(serde_json::Value::as_object_mut)
            {
                let config = pane
                    .entry("config")
                    .or_insert_with(|| serde_json::json!({}));
                if serde_json::from_value::<crate::news::Config>(config.clone()).is_err() {
                    *config = serde_json::json!({});
                    warnings.push("invalid News Tracker filters; reset to defaults".into());
                }
            }
        }
        "HeatmapChart" | "ShaderHeatmap" => {
            if let Some(pane) = object
                .get_mut(&tag)
                .and_then(serde_json::Value::as_object_mut)
            {
                sanitize_vec_tagged_enum(
                    pane.get_mut("indicators"),
                    &["Volume", "IcebergDetection"],
                    warnings,
                    "heatmap indicator",
                );
                sanitize_streams(pane.get_mut("stream_type"), warnings);
                let legacy_iceberg_enabled = pane
                    .get("settings")
                    .and_then(|settings| settings.get("visual_config"))
                    .and_then(|config| config.get("Heatmap"))
                    .and_then(|heatmap| heatmap.get("iceberg_detector"))
                    .and_then(|detector| detector.get("enabled"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if legacy_iceberg_enabled
                    && let Some(indicators) = pane
                        .get_mut("indicators")
                        .and_then(serde_json::Value::as_array_mut)
                    && !indicators
                        .iter()
                        .any(|entry| entry.as_str() == Some("IcebergDetection"))
                {
                    indicators.push(serde_json::json!("IcebergDetection"));
                }
                sanitize_settings(
                    pane.entry("settings")
                        .or_insert_with(|| serde_json::json!({})),
                    warnings,
                );
            }
        }
        "KlineChart" => {
            if let Some(pane) = object
                .get_mut("KlineChart")
                .and_then(serde_json::Value::as_object_mut)
            {
                sanitize_deserializable_vec::<crate::chart::indicator::KlineIndicator>(
                    pane.get_mut("indicators"),
                    warnings,
                    "unknown kline indicator",
                );
                sanitize_streams(pane.get_mut("stream_type"), warnings);
                sanitize_kline_kind(
                    pane.entry("kind")
                        .or_insert_with(|| serde_json::json!("Candles")),
                    warnings,
                );
                sanitize_settings(
                    pane.entry("settings")
                        .or_insert_with(|| serde_json::json!({})),
                    warnings,
                );
            }
        }
        "GexChart" => {
            if let Some(pane) = object
                .get_mut("GexChart")
                .and_then(serde_json::Value::as_object_mut)
            {
                if let Some(reference) = pane.get_mut("liquidity_reference")
                    && !reference.is_null()
                    && serde_json::from_value::<exchange::TickerInfo>(reference.clone()).is_err()
                {
                    *reference = serde_json::Value::Null;
                    warnings.push("dropped unsupported GEX liquidity reference".to_string());
                }
                sanitize_settings(
                    pane.entry("settings")
                        .or_insert_with(|| serde_json::json!({})),
                    warnings,
                );
            }
        }
        "ComparisonChart" | "TimeAndSales" | "Ladder" => {
            if let Some(pane) = object
                .get_mut(&tag)
                .and_then(serde_json::Value::as_object_mut)
            {
                sanitize_streams(pane.get_mut("stream_type"), warnings);
                sanitize_settings(
                    pane.entry("settings")
                        .or_insert_with(|| serde_json::json!({})),
                    warnings,
                );
            }
        }
        _ => {
            warnings.push(format!(
                "unknown pane type '{tag}' replaced with starter pane"
            ));
            *value = default_pane_value();
        }
    }
}

fn sanitize_settings(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(settings) = value.as_object_mut() else {
        warnings.push("pane settings were invalid; reset to defaults".to_string());
        *value = serde_json::json!({});
        return;
    };

    if let Some(visual_config) = settings.get_mut("visual_config")
        && !visual_config.is_null()
        && !is_known_tagged_enum(
            visual_config,
            &[
                "Heatmap",
                "TimeAndSales",
                "Kline",
                "Ladder",
                "Comparison",
                "Gex",
            ],
        )
    {
        settings.remove("visual_config");
        warnings.push("unknown visual config dropped".to_string());
    }

    if let Some(kline) = settings
        .get_mut("visual_config")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|config| config.get_mut("Kline"))
        .and_then(serde_json::Value::as_object_mut)
        && let Some(legacy) = kline.remove("gex_levels")
    {
        let indicator_configs = kline
            .entry("indicator_configs")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(indicator_configs) = indicator_configs.as_object_mut() {
            indicator_configs.entry("gex_levels").or_insert(legacy);
            warnings
                .push("legacy Kline gex_levels settings migrated to indicator_configs".to_string());
        }
    }
}

fn sanitize_kline_kind(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    if value.as_str() == Some("Candles") || is_known_tagged_enum(value, &["Footprint"]) {
        return;
    }

    *value = serde_json::json!("Candles");
    warnings.push("unknown kline chart kind defaulted to Candles".to_string());
}

fn sanitize_sidebar_value(value: &mut serde_json::Value, warnings: &mut Vec<String>) {
    let Some(sidebar) = value.as_object_mut() else {
        *value = serde_json::to_value(crate::Sidebar::default())
            .expect("default sidebar should serialize");
        warnings.push("sidebar was invalid; reset to defaults".to_string());
        return;
    };

    if !matches!(
        sidebar.get("position").and_then(serde_json::Value::as_str),
        Some("Left" | "Right")
    ) {
        sidebar.insert("position".to_string(), serde_json::json!("Left"));
        warnings.push("unknown sidebar position defaulted to left".to_string());
    }

    let Some(table_value) = sidebar.get_mut("tickers_table") else {
        return;
    };
    if table_value.is_null() {
        return;
    }

    let Some(table) = table_value.as_object_mut() else {
        *table_value = serde_json::Value::Null;
        warnings.push("ticker table settings were invalid; reset to defaults".to_string());
        return;
    };

    let defaults = serde_json::to_value(crate::tickers_table::Settings::default())
        .expect("default ticker table settings should serialize");
    for (key, default) in defaults
        .as_object()
        .expect("ticker table settings should serialize as an object")
    {
        table.entry(key.clone()).or_insert_with(|| default.clone());
    }

    sanitize_deserializable_vec::<exchange::Ticker>(
        table.get_mut("favorited_tickers"),
        warnings,
        "unsupported favorite ticker",
    );
    sanitize_deserializable_vec::<exchange::adapter::Venue>(
        table.get_mut("selected_exchanges"),
        warnings,
        "unsupported exchange",
    );
    sanitize_deserializable_vec::<exchange::adapter::MarketKind>(
        table.get_mut("selected_markets"),
        warnings,
        "unsupported market kind",
    );

    if serde_json::from_value::<crate::tickers_table::Settings>(table_value.clone()).is_err() {
        *table_value = serde_json::to_value(crate::tickers_table::Settings::default())
            .expect("default ticker table settings should serialize");
        warnings.push("ticker table settings were incompatible; reset to defaults".to_string());
    }
}

fn sanitize_favorite_drawing_tools_value(
    value: &mut serde_json::Value,
    warnings: &mut Vec<String>,
) {
    use crate::chart::kline::drawing::{DrawingTool, sanitize_favorite_drawing_tools};

    let Some(entries) = value.as_array() else {
        *value = serde_json::json!([]);
        warnings.push("favorite drawing tool list was invalid; reset to empty".to_string());
        return;
    };

    let mut tools = Vec::with_capacity(entries.len());
    let mut dropped_unknown = false;
    for entry in entries {
        match serde_json::from_value::<DrawingTool>(entry.clone()) {
            Ok(tool) => tools.push(tool),
            Err(_) => dropped_unknown = true,
        }
    }
    if dropped_unknown {
        warnings.push("dropped unknown favorite drawing tool".to_string());
    }

    let sanitized = sanitize_favorite_drawing_tools(tools);
    if sanitized.len() < entries.len() && !dropped_unknown {
        warnings.push("removed pinned or duplicate favorite drawing tools".to_string());
    }
    *value = serde_json::json!(sanitized);
}

fn sanitize_streams(value: Option<&mut serde_json::Value>, warnings: &mut Vec<String>) {
    let Some(value) = value else {
        return;
    };
    let Some(streams) = value.as_array_mut() else {
        *value = serde_json::json!([]);
        warnings.push("stream list was invalid; reset to empty".to_string());
        return;
    };

    streams.retain(|entry| {
        let known_tag =
            is_known_tagged_enum(entry, &["Kline", "Depth", "Trades", "DepthAndTrades"]);
        let supported = known_tag
            && serde_json::from_value::<crate::stream::PersistStreamKind>(entry.clone()).is_ok();
        if !supported {
            warnings.push("dropped unsupported stream".to_string());
        }
        supported
    });
}

fn sanitize_deserializable_vec<T>(
    value: Option<&mut serde_json::Value>,
    warnings: &mut Vec<String>,
    warning: &str,
) where
    T: serde::de::DeserializeOwned,
{
    let Some(value) = value else {
        return;
    };
    let Some(entries) = value.as_array_mut() else {
        *value = serde_json::json!([]);
        warnings.push(format!("{warning} list was invalid; reset to empty"));
        return;
    };

    entries.retain(|entry| {
        let supported = serde_json::from_value::<T>(entry.clone()).is_ok();
        if !supported {
            warnings.push(format!("dropped {warning}"));
        }
        supported
    });
}

fn sanitize_vec_tagged_enum(
    value: Option<&mut serde_json::Value>,
    allowed: &[&str],
    warnings: &mut Vec<String>,
    label: &str,
) {
    let Some(value) = value else {
        return;
    };
    let Some(values) = value.as_array_mut() else {
        *value = serde_json::json!([]);
        warnings.push(format!("{label} list was invalid; reset to empty"));
        return;
    };

    values.retain(|entry| {
        let keep = entry.as_str().is_some_and(|tag| allowed.contains(&tag))
            || is_known_tagged_enum(entry, allowed);
        if !keep {
            warnings.push(format!("dropped unknown {label}"));
        }
        keep
    });
}

fn is_known_tagged_enum(value: &serde_json::Value, allowed: &[&str]) -> bool {
    if let Some(tag) = value.as_str() {
        return allowed.contains(&tag);
    }

    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() == 1
        && object
            .keys()
            .next()
            .is_some_and(|tag| allowed.contains(&tag.as_str()))
}

fn default_layout_value() -> serde_json::Value {
    serde_json::json!({
        "name": "Default",
        "dashboard": {
            "pane": default_pane_value(),
            "popout": []
        }
    })
}

fn default_pane_value() -> serde_json::Value {
    serde_json::json!({ "Starter": { "link_group": null } })
}
