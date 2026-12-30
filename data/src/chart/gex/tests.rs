use super::calc::{proxy_total_at_price, select_contracts};
use super::config::MILLIS_PER_DAY;
use super::proxy::gex_proxy_zones_for_point;
use super::*;
use exchange::UnixMs;
use exchange::options::{
    OptionContractMatchKey, OptionInstrument, OptionMarketPoint, OptionRight, OptionsProvider,
    OptionsUnderlying, RawOptionChainSnapshot, RawOptionContractSnapshot,
    derive::{DeriveMakerSide, DeriveMakerTrade},
    gex_monitor::GexProxyHistoryPoint,
};
use rustc_hash::FxHashSet;
use std::sync::Arc;

const NOW: UnixMs = UnixMs::new(1_700_000_000_000);

fn contract(
    strike: f64,
    right: OptionRight,
    days: u64,
    oi: f64,
    contract_size: f64,
) -> RawOptionContractSnapshot {
    let name = format!("{strike:?}-{right:?}-{days}");
    RawOptionContractSnapshot {
        instrument: OptionInstrument {
            instrument_name: name.clone(),
            underlying: OptionsUnderlying::Btc,
            expiration_timestamp: NOW.saturating_add(days * MILLIS_PER_DAY),
            strike,
            right,
            contract_size,
        },
        market: OptionMarketPoint {
            instrument_name: name,
            open_interest_underlying: oi,
            mark_iv_percent: 50.0,
            underlying_price: 100.0,
            interest_rate: 0.01,
            observed_at: NOW,
            native_gamma: None,
            native_gamma_observed_at: None,
        },
    }
}

fn chain(contracts: Vec<RawOptionContractSnapshot>) -> RawOptionChainSnapshot {
    RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        source_spot: 100.0,
        contracts: contracts.into(),
        observed_at: NOW,
    }
}

#[test]
fn normal_distribution_and_known_gamma() {
    assert!((normal_pdf(0.0).expect("pdf") - 0.398_942_280_4).abs() < 1.0e-10);
    let gamma = black_scholes_gamma(100.0, 100.0, 1.0, 0.05, 0.2).expect("gamma");
    assert!((gamma - 0.018_762).abs() < 1.0e-6);
    assert!(black_scholes_gamma(0.0, 100.0, 1.0, 0.0, 0.2).is_none());
    assert!(black_scholes_gamma(100.0, 100.0, 1.0, 0.0, f64::NAN).is_none());
    assert_eq!(iv_percent_to_decimal(55.0), Some(0.55));
}

#[test]
fn known_black_scholes_vega_and_one_vol_point_conversion() {
    let vega = black_scholes_vega(100.0, 100.0, 1.0, 0.05, 0.2).expect("vega");
    assert!((vega - 37.524_034_69).abs() < 1.0e-6);
    assert!((vega * 10.0 * 0.01 - 3.752_403_469).abs() < 1.0e-6);
    assert_eq!(iv_percent_to_decimal(20.0), Some(0.2));
    assert!(black_scholes_vega(100.0, 100.0, 0.0, 0.0, 0.2).is_none());
    assert!(black_scholes_vega(100.0, 0.0, 1.0, 0.0, 0.2).is_none());
}

#[test]
fn intrinsic_stress_covers_itm_otm_calls_and_puts() {
    let source = chain(vec![
        contract(90.0, OptionRight::Call, 7, 2.0, 1.0),
        contract(110.0, OptionRight::Call, 7, 3.0, 1.0),
        contract(110.0, OptionRight::Put, 7, 4.0, 1.0),
        contract(90.0, OptionRight::Put, 7, 5.0, 1.0),
    ]);
    let metrics = calculate_gex_at(&source, &Config::default(), NOW).intrinsic_stress;
    assert_eq!(metrics.gross_intrinsic_usd, 60.0);
    assert_eq!(metrics.total_oi_notional_usd, 1_400.0);
    assert!((metrics.intrinsic_ratio - 60.0 / 1_400.0).abs() < 1.0e-12);
    assert_eq!(metrics.itm_contracts, 2);
    assert_eq!(metrics.total_contracts, 4);
    assert_eq!(metrics.level, IntrinsicStressLevel::Mild);
}

#[test]
fn intrinsic_zero_notional_is_safe_and_min_gex_independent() {
    let source = chain(vec![contract(90.0, OptionRight::Call, 7, 0.0, 1.0)]);
    let base = calculate_gex_at(&source, &Config::default(), NOW);
    let hidden_profile = calculate_gex_at(
        &source,
        &Config {
            min_absolute_gex: f64::MAX,
            ..Config::default()
        },
        NOW,
    );
    assert_eq!(base.intrinsic_stress, hidden_profile.intrinsic_stress);
    assert_eq!(base.intrinsic_stress.intrinsic_ratio, 0.0);
    assert!(base.intrinsic_stress.intrinsic_ratio.is_finite());
}

#[test]
fn intrinsic_and_gamma_vega_classifications_use_named_boundaries() {
    assert_eq!(intrinsic_stress_level(0.019), IntrinsicStressLevel::Low);
    assert_eq!(intrinsic_stress_level(0.02), IntrinsicStressLevel::Mild);
    assert_eq!(intrinsic_stress_level(0.05), IntrinsicStressLevel::Elevated);
    assert_eq!(intrinsic_stress_level(0.10), IntrinsicStressLevel::High);
    assert_eq!(gamma_vega_regime(Some(0.79)), GammaVegaRegime::VegaDominant);
    assert_eq!(gamma_vega_regime(Some(0.80)), GammaVegaRegime::Balanced);
    assert_eq!(gamma_vega_regime(Some(1.25)), GammaVegaRegime::Balanced);
    assert_eq!(
        gamma_vega_regime(Some(1.26)),
        GammaVegaRegime::GammaDominant
    );
    assert_eq!(gamma_vega_regime(None), GammaVegaRegime::Unavailable);
    assert_eq!(
        gamma_liquidity_regime(0.24),
        GammaLiquidityRegime::LowImpact
    );
    assert_eq!(gamma_liquidity_regime(0.25), GammaLiquidityRegime::Moderate);
    assert_eq!(gamma_liquidity_regime(0.75), GammaLiquidityRegime::Elevated);
    assert_eq!(
        gamma_liquidity_regime(1.50),
        GammaLiquidityRegime::HighImpact
    );
}

#[test]
fn gamma_vega_aggregates_calls_puts_and_expiry_leaders() {
    let source = chain(vec![
        contract(100.0, OptionRight::Call, 1, 10.0, 1.0),
        contract(100.0, OptionRight::Put, 1, 10.0, 1.0),
        contract(100.0, OptionRight::Call, 30, 10.0, 1.0),
        contract(100.0, OptionRight::Put, 30, 10.0, 1.0),
    ]);
    let snapshot = calculate_gex_at(
        &source,
        &Config {
            expiry_filter: GexExpiryFilter::All,
            ..Config::default()
        },
        NOW,
    );
    let metrics = snapshot.gamma_vega;
    assert_eq!(metrics.valid_contracts, 4);
    assert!(metrics.vega_shock_1vol_usd > 0.0);
    assert!(metrics.gamma_shock_1pct_usd > 0.0);
    assert!(metrics.gamma_vega_ratio.is_some());
    assert_eq!(
        metrics.top_gamma_expiry,
        Some(NOW.saturating_add(MILLIS_PER_DAY))
    );
    assert_eq!(
        metrics.top_vega_expiry,
        Some(NOW.saturating_add(30 * MILLIS_PER_DAY))
    );
}

#[test]
fn gamma_vega_excludes_invalid_iv_and_expired_contracts() {
    let mut expired = contract(100.0, OptionRight::Call, 1, 5.0, 1.0);
    expired.instrument.expiration_timestamp = NOW;
    let mut invalid = contract(100.0, OptionRight::Put, 7, 5.0, 1.0);
    invalid.market.mark_iv_percent = f64::NAN;
    let metrics =
        calculate_gex_at(&chain(vec![expired, invalid]), &Config::default(), NOW).gamma_vega;
    assert_eq!(metrics.valid_contracts, 0);
    assert_eq!(metrics.vega_shock_1vol_usd, 0.0);
    assert_eq!(metrics.gamma_vega_ratio, None);
    assert_eq!(metrics.regime, GammaVegaRegime::Unavailable);
}

#[test]
fn expiry_filters_use_real_timestamps() {
    let source = chain(vec![
        contract(90.0, OptionRight::Put, 1, 1.0, 1.0),
        contract(95.0, OptionRight::Put, 2, 1.0, 1.0),
        contract(97.0, OptionRight::Put, 3, 1.0, 1.0),
        contract(100.0, OptionRight::Call, 7, 1.0, 1.0),
        contract(110.0, OptionRight::Call, 30, 1.0, 1.0),
    ]);
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::NextExpiry, 0.0, NOW).len(),
        1
    );
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::OneDay, 0.0, NOW).len(),
        1
    );
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::TwoDays, 0.0, NOW).len(),
        2
    );
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::ThreeDays, 0.0, NOW).len(),
        3
    );
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::SevenDays, 0.0, NOW).len(),
        4
    );
    assert_eq!(
        select_contracts(&source, GexExpiryFilter::ThirtyDays, 0.0, NOW).len(),
        5
    );
}

#[test]
fn aggregates_proxy_absolute_walls_and_thresholds() {
    let source = chain(vec![
        contract(90.0, OptionRight::Put, 7, 20.0, 1.0),
        contract(100.0, OptionRight::Call, 7, 30.0, 1.0),
        contract(110.0, OptionRight::Call, 7, 5.0, 1.0),
    ]);
    let snapshot = calculate_gex_at(&source, &Config::default(), NOW);
    assert_eq!(snapshot.strikes.len(), 3);
    assert_eq!(snapshot.call_wall, Some(100.0));
    assert_eq!(snapshot.put_wall, Some(90.0));
    assert!(snapshot.net_gex_1pct.is_some());
    assert!(snapshot.absolute_gex_1pct > 0.0);

    let absolute = calculate_gex_at(
        &source,
        &Config {
            sign_model: GexSignModel::AbsoluteGamma,
            ..Config::default()
        },
        NOW,
    );
    assert!(absolute.net_gex_1pct.is_none());
    assert!(absolute.gamma_flip.is_none());

    let filtered = calculate_gex_at(
        &source,
        &Config {
            min_open_interest: 10.0,
            ..Config::default()
        },
        NOW,
    );
    assert_eq!(filtered.strikes.len(), 2);
    let none = calculate_gex_at(
        &source,
        &Config {
            min_absolute_gex: f64::MAX,
            ..Config::default()
        },
        NOW,
    );
    assert!(none.strikes.is_empty());
}

#[test]
fn exposure_respects_provider_contract_size() {
    let one = chain(vec![contract(100.0, OptionRight::Call, 7, 10.0, 1.0)]);
    let ten = chain(vec![contract(100.0, OptionRight::Call, 7, 10.0, 10.0)]);
    let a = calculate_gex_at(&one, &Config::default(), NOW);
    let b = calculate_gex_at(&ten, &Config::default(), NOW);
    assert!((b.absolute_gex_1pct / a.absolute_gex_1pct - 10.0).abs() < 1.0e-9);
}

#[test]
fn expired_and_non_finite_contracts_are_excluded() {
    let mut expired = contract(100.0, OptionRight::Call, 1, 1.0, 1.0);
    expired.instrument.expiration_timestamp = NOW;
    let mut invalid = contract(110.0, OptionRight::Call, 1, 1.0, 1.0);
    invalid.market.mark_iv_percent = f64::INFINITY;
    let snapshot = calculate_gex_at(&chain(vec![expired, invalid]), &Config::default(), NOW);
    assert!(snapshot.strikes.is_empty());
}

#[test]
fn gamma_flip_is_scanned_and_bisected() {
    let source = chain(vec![
        contract(80.0, OptionRight::Call, 7, 50.0, 1.0),
        contract(120.0, OptionRight::Put, 7, 50.0, 1.0),
    ]);
    let snapshot = calculate_gex_at(&source, &Config::default(), NOW);
    assert!(snapshot.gamma_flip.is_some());

    let no_crossing = chain(vec![contract(100.0, OptionRight::Call, 7, 50.0, 1.0)]);
    assert!(
        calculate_gex_at(&no_crossing, &Config::default(), NOW)
            .gamma_flip
            .is_none()
    );
}

#[test]
fn multiple_gamma_flips_choose_crossing_nearest_spot() {
    let source = chain(vec![
        contract(75.0, OptionRight::Call, 7, 30.0, 1.0),
        contract(90.0, OptionRight::Put, 7, 30.0, 1.0),
        contract(110.0, OptionRight::Call, 7, 30.0, 1.0),
        contract(125.0, OptionRight::Put, 7, 30.0, 1.0),
    ]);
    let selected = select_contracts(&source, GexExpiryFilter::SevenDays, 0.0, NOW);
    let mut crossings = Vec::new();
    let mut previous_price = 70.0;
    let mut previous = proxy_total_at_price(&selected, previous_price, NOW).expect("proxy");
    for price in 71..=130 {
        let price = f64::from(price);
        let value = proxy_total_at_price(&selected, price, NOW).expect("proxy");
        if previous.signum() != value.signum() {
            crossings.push((previous_price, price));
        }
        previous_price = price;
        previous = value;
    }
    assert!(crossings.len() >= 2);
    let flip = find_gamma_flip(&selected, source.source_spot, NOW, 30.0).expect("flip");
    let nearest = crossings
        .iter()
        .map(|(a, b)| (a + b) * 0.5)
        .min_by(|a, b| {
            (a - source.source_spot)
                .abs()
                .total_cmp(&(b - source.source_spot).abs())
        })
        .expect("crossing");
    assert!((flip - nearest).abs() <= 1.0);
}

#[test]
fn incomplete_config_uses_defaults_and_unknown_fields_are_ignored() {
    let cfg: Config = serde_json::from_str(r#"{"price_range_percent":20,"future_field":true}"#)
        .expect("backwards compatible");
    assert_eq!(cfg.price_range_percent, 20.0);
    assert_eq!(cfg.max_visible_strikes, 40);
    assert!(cfg.show_header_net_gex);
    assert!(cfg.show_header_gamma_flip);
    assert!(cfg.show_header_expiry);
    assert!(cfg.show_header_freshness);
    assert!(cfg.show_header_model);
    assert!(!cfg.show_header_derive_flow);
    assert!(!cfg.show_header_absolute_gex);
    assert!(!cfg.show_header_call_wall);
    assert!(!cfg.show_header_put_wall);
    assert!(!cfg.show_header_snapshot);
    assert!(cfg.show_intrinsic_stress_panel);
    assert!(cfg.show_gamma_vega_panel);
    assert!(cfg.show_gamma_liquidity_panel);
    assert_eq!(cfg.liquidity_depth_bps, 25.0);
    assert!(!cfg.liquidity_reference_follow_link_group);
    let _: Config = serde_json::from_str(r#"{"liquidity_reference_follow_link_group":true}"#)
        .expect("legacy field deserializes cleanly");
}

#[test]
fn legacy_overlay_modes_are_ignored() {
    for mode in ["Levels", "NetHeatmap", "AbsoluteHeatmap", "ScenarioHeatmap"] {
        let mut config: GexLevelsConfig = serde_json::from_value(serde_json::json!({
            "overlay_mode": mode,
            "current_profile_width_percent": 15.0
        }))
        .expect("legacy GEX overlay config");
        config.migrate_legacy_defaults();
        assert_eq!(config.current_profile_width_percent, 7.0);
    }
}

#[test]
fn p95_normalization_is_robust_and_sign_agnostic() {
    let mut values = (1..=19).map(f64::from).collect::<Vec<_>>();
    values.push(1_000_000.0);
    assert_eq!(gex_percentile_95(values), Some(19.0));
    assert_eq!(gex_percentile_95([0.0, f64::NAN, f64::INFINITY]), None);
    assert_eq!(gex_percentile_95([-1.0, -2.0, -3.0]), Some(3.0));
}

#[test]
fn expiry_breakdown_and_dominant_expiry_are_preserved() {
    let source = chain(vec![
        contract(100.0, OptionRight::Call, 1, 30.0, 1.0),
        contract(100.0, OptionRight::Put, 7, 5.0, 1.0),
    ]);
    let snapshot = calculate_gex_at(&source, &Config::default(), NOW);
    assert_eq!(snapshot.strikes.len(), 1);
    assert_eq!(snapshot.expiry_strikes.len(), 2);
    let (expiry, contribution) =
        dominant_expiry(&snapshot.expiry_strikes, 100.0).expect("dominant");
    assert_eq!(expiry, NOW.saturating_add(MILLIS_PER_DAY));
    assert!(contribution > 0.5 && contribution <= 1.0);
}

#[test]
fn scenario_curve_is_sorted_finite_and_matches_precise_flip() {
    let source = chain(vec![
        contract(90.0, OptionRight::Put, 7, 30.0, 1.0),
        contract(110.0, OptionRight::Call, 7, 30.0, 1.0),
    ]);
    let selected = select_contracts(&source, GexExpiryFilter::SevenDays, 0.0, NOW);
    let old_flip = find_gamma_flip(&selected, source.source_spot, NOW, 30.0);
    let snapshot = calculate_gex_at(&source, &Config::default(), NOW);
    assert_eq!(snapshot.scenario_curve.len(), DEFAULT_SCENARIO_POINTS);
    assert!(
        snapshot
            .scenario_curve
            .windows(2)
            .all(|pair| pair[0].price < pair[1].price)
    );
    assert!(
        snapshot
            .scenario_curve
            .iter()
            .all(|point| point.price.is_finite()
                && point.net_gex_1pct.is_finite()
                && point.absolute_gex_1pct.is_finite())
    );
    assert!((snapshot.gamma_flip.expect("new flip") - old_flip.expect("old flip")).abs() < 1.0e-6);
}

#[test]
fn new_config_roundtrips_with_zone_defaults() {
    let config = GexLevelsConfig::default();
    assert_eq!(config.current_profile_width_percent, 5.0);
    assert_eq!(config.positive_color, GexLevelColor::Cyan);
    assert_eq!(config.negative_color, GexLevelColor::Magenta);
    assert_eq!(config.history_minutes, 1440);
    let encoded = serde_json::to_string(&config).expect("serialize");
    let decoded: GexLevelsConfig = serde_json::from_str(&encoded).expect("deserialize");
    assert_eq!(decoded, config);
}

#[test]
fn previous_default_history_window_migrates_to_twenty_four_hours() {
    let mut config = GexLevelsConfig {
        history_minutes: 240,
        ..GexLevelsConfig::default()
    };
    config.migrate_legacy_defaults();
    assert_eq!(config.history_minutes, 1440);
}

#[test]
fn legacy_levels_config_defaults_new_heatmap_fields() {
    let config: GexLevelsConfig = serde_json::from_value(serde_json::json!({
        "overlay_mode": "NetHeatmap",
        "current_profile_width_percent": 15.0
    }))
    .expect("legacy GEX levels config");

    assert_eq!(config.visualization_mode, GexVisualizationMode::Classic);
    assert_eq!(config.heatmap_palette, GexHeatmapPalette::Signed);
    assert_eq!(config.heatmap_opacity, 0.78);
    assert_eq!(config.heatmap_intensity, 1.0);
    assert!(config.show_heatmap_legend);
}

#[test]
fn migrate_clamps_heatmap_opacity_and_intensity() {
    let mut low = GexLevelsConfig {
        heatmap_opacity: 0.02,
        heatmap_intensity: 4.0,
        ..GexLevelsConfig::default()
    };
    low.migrate_legacy_defaults();
    assert_eq!(low.heatmap_opacity, 0.15);
    assert_eq!(low.heatmap_intensity, 2.0);

    let mut high = GexLevelsConfig {
        heatmap_opacity: 1.8,
        heatmap_intensity: 0.1,
        ..GexLevelsConfig::default()
    };
    high.migrate_legacy_defaults();
    assert_eq!(high.heatmap_opacity, 1.0);
    assert_eq!(high.heatmap_intensity, 0.4);

    let mut non_finite = GexLevelsConfig {
        heatmap_opacity: f32::NAN,
        heatmap_intensity: f32::INFINITY,
        ..GexLevelsConfig::default()
    };
    non_finite.migrate_legacy_defaults();
    assert_eq!(non_finite.heatmap_opacity, 0.78);
    assert_eq!(non_finite.heatmap_intensity, 1.0);
}

#[test]
fn legacy_auto_resolution_migrates_to_explicit_512_samples() {
    let resolution: GexScenarioResolution =
        serde_json::from_str("\"Auto\"").expect("legacy resolution");
    assert_eq!(resolution, GexScenarioResolution::Samples512);
    assert_eq!(resolution.samples(), 512);
}

#[test]
fn scenario_resolutions_and_range_are_dense_and_bounded() {
    let source = chain(vec![contract(100.0, OptionRight::Call, 7, 10.0, 1.0)]);
    for (resolution, expected) in [
        (GexScenarioResolution::Samples256, 256),
        (GexScenarioResolution::Samples512, 512),
    ] {
        let snapshot = calculate_gex_at(
            &source,
            &Config {
                scenario_resolution: resolution,
                ..Config::default()
            },
            NOW,
        );
        assert_eq!(snapshot.scenario_curve.len(), expected);
        assert!(snapshot.scenario_curve.first().expect("first").price <= 70.0);
        assert!(snapshot.scenario_curve.last().expect("last").price >= 130.0);
        assert!(
            snapshot
                .scenario_curve
                .iter()
                .all(|point| point.absolute_gex_1pct >= 0.0)
        );
    }
}

fn zone_snapshot(observed_at: u64, values: &[(f64, f64)]) -> Arc<GexSnapshot> {
    let strikes = values
        .iter()
        .map(|(strike, net)| GexStrike {
            strike: *strike,
            call_gex_1pct: net.max(0.0),
            put_gex_1pct: net.min(0.0),
            net_gex_1pct: *net,
            absolute_gamma_1pct: net.abs(),
            call_open_interest: net.max(0.0),
            put_open_interest: (-net).max(0.0),
            expiration_count: 1,
            gamma_provenance: GexGammaProvenance::Derived,
        })
        .collect::<Vec<_>>();
    Arc::new(GexSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        model: GexSignModel::CallPutOiProxy,
        expiry_filter: GexExpiryFilter::SevenDays,
        gamma_source: GexGammaSource::BlackScholesDerived,
        gamma_provenance: GexGammaProvenance::Derived,
        source_spot: 100_000.0,
        observed_at: UnixMs::new(observed_at),
        calculated_at: UnixMs::new(observed_at),
        net_gex_1pct: Some(values.iter().map(|(_, value)| value).sum()),
        absolute_gex_1pct: values.iter().map(|(_, value)| value.abs()).sum(),
        call_wall: None,
        put_wall: None,
        gamma_flip: None,
        intrinsic_stress: IntrinsicStressMetrics::default(),
        gamma_vega: GammaVegaMetrics::default(),
        strikes: strikes.into(),
        expiry_strikes: Arc::from([]),
        scenario_curve: Arc::from([]),
        scale_p95: 1.0,
        proxy: None,
    })
}

fn quantwheel_zone_snapshot(observed_at: u64, values: &[(f64, f64)]) -> Arc<GexSnapshot> {
    let mut snapshot = zone_snapshot(observed_at, values);
    {
        let value = Arc::make_mut(&mut snapshot);
        value.provider = OptionsProvider::QuantWheel;
        value.underlying = OptionsUnderlying::Ndx;
        value.gamma_source = GexGammaSource::ProviderNativePreferred;
        Arc::make_mut(&mut value.strikes)
            .iter_mut()
            .for_each(|strike| strike.gamma_provenance = GexGammaProvenance::Native);
        value.gamma_provenance = GexGammaProvenance::Native;
    }
    snapshot
}

fn mapped_quantwheel_zone_snapshot(
    observed_at: u64,
    source_spot: f64,
    target_spot: f64,
    values: &[(f64, f64)],
) -> Arc<GexSnapshot> {
    let mut source = quantwheel_zone_snapshot(observed_at, values);
    Arc::make_mut(&mut source).source_spot = source_spot;
    Arc::new(
        map_proxy_snapshot(&source, "NDX", "NAS100", target_spot)
            .expect("valid QuantWheel proxy mapping"),
    )
}

fn zone_source_members(zone: &GexZone) -> Vec<f64> {
    let mut members = zone
        .bands
        .iter()
        .filter_map(|band| band.source_strike)
        .collect::<Vec<_>>();
    members.sort_by(f64::total_cmp);
    members
}

fn active_zone_with_sources<'a>(frame: &'a GexZoneFrame, expected: &[f64]) -> &'a GexZone {
    frame
        .zones
        .iter()
        .find(|zone| zone.state == GexZoneState::Active && zone_source_members(zone) == expected)
        .expect("active zone with expected source members")
}

fn proxy_point(
    observed_at: i64,
    total_gex: f64,
    levels: [Option<f64>; 4],
) -> Arc<GexProxyHistoryPoint> {
    Arc::new(GexProxyHistoryPoint {
        observed_at,
        source_spot: 100_000.0,
        total_gex,
        flip_level: Some(100_000.0),
        call_wall: Some(101_000.0),
        put_wall: Some(99_000.0),
        positive_level_1: levels[0],
        positive_level_2: levels[1],
        negative_level_1: levels[2],
        negative_level_2: levels[3],
    })
}

#[test]
fn proxy_levels_map_to_four_synthetic_roles_without_invented_density() {
    let point = proxy_point(
        0,
        10.0,
        [
            Some(101_000.0),
            Some(102_000.0),
            Some(99_000.0),
            Some(98_000.0),
        ],
    );
    let frames = build_gex_proxy_zone_frames(&[point], &[], 5 * 60_000, UnixMs::new(0));
    let zones = &frames[0].zones;
    assert_eq!(zones.len(), 4);
    assert_eq!(
        zones.iter().map(|zone| zone.role).collect::<Vec<_>>(),
        GexProxyZoneRole::ALL
    );
    assert!(
        zones.iter().all(
            |zone| zone.lower_price < zone.center_price && zone.center_price < zone.upper_price
        )
    );
}

#[test]
fn proxy_half_width_uses_nearest_level_and_strict_minimum_maximum() {
    let nearest = proxy_point(0, 1.0, [Some(100_000.0), Some(101_000.0), None, None]);
    let nearest_zones = gex_proxy_zones_for_point(&nearest, 1.0);
    assert!((nearest_zones[0].upper_price - nearest_zones[0].center_price - 120.0).abs() < 1e-9);

    let minimum = proxy_point(0, 1.0, [Some(100_000.0), Some(100_100.0), None, None]);
    let minimum_zones = gex_proxy_zones_for_point(&minimum, 1.0);
    assert!((minimum_zones[0].upper_price - minimum_zones[0].center_price - 50.0).abs() < 1e-9);

    let maximum = proxy_point(0, 1.0, [Some(90_000.0), Some(110_000.0), None, None]);
    let maximum_zones = gex_proxy_zones_for_point(&maximum, 1.0);
    assert!((maximum_zones[0].upper_price - maximum_zones[0].center_price - 250.0).abs() < 1e-9);

    let single = proxy_point(0, 1.0, [Some(100_000.0), None, None, None]);
    let single_zone = gex_proxy_zones_for_point(&single, 1.0);
    assert!((single_zone[0].upper_price - single_zone[0].center_price - 100.0).abs() < 1e-9);
}

#[test]
fn proxy_wall_confirmation_and_p95_asinh_strength_are_bounded() {
    let history = (1..=19)
        .map(|value| {
            proxy_point(
                i64::from(value) * 5 * 60_000,
                f64::from(value),
                [Some(101_000.0), Some(102_000.0), Some(99_000.0), None],
            )
        })
        .chain([proxy_point(
            20 * 5 * 60_000,
            1_000_000.0,
            [Some(101_000.0), Some(102_000.0), Some(99_000.0), None],
        )])
        .collect::<Vec<_>>();
    let p95 = gex_percentile_95(history.iter().map(|point| point.total_gex)).unwrap();
    assert_eq!(p95, 19.0);
    let zones = gex_proxy_zones_for_point(&history[18], p95);
    let positive = zones
        .iter()
        .find(|zone| zone.role == GexProxyZoneRole::PositivePrimary)
        .unwrap();
    let secondary = zones
        .iter()
        .find(|zone| zone.role == GexProxyZoneRole::PositiveSecondary)
        .unwrap();
    assert!(positive.wall_confirmed);
    assert_eq!(positive.strength, 1.0);
    assert!((secondary.strength - 0.62).abs() < 1e-6);
    assert!(
        zones
            .iter()
            .all(|zone| (0.0..=1.0).contains(&zone.strength))
    );
}

#[test]
fn proxy_timeframes_cover_source_interval_and_full_large_bucket() {
    let point = proxy_point(0, 1.0, [Some(101_000.0), None, None, None]);
    let one_minute = build_gex_proxy_zone_frames(
        std::slice::from_ref(&point),
        &[],
        60_000,
        UnixMs::new(4 * 60_000),
    );
    assert_eq!(one_minute.len(), 5);
    assert_eq!(one_minute.first().unwrap().bucket_start, UnixMs::new(0));
    assert_eq!(
        one_minute.last().unwrap().bucket_end,
        UnixMs::new(5 * 60_000)
    );
    assert!(
        one_minute
            .windows(2)
            .all(|pair| pair[0].bucket_end == pair[1].bucket_start)
    );

    let point = proxy_point(7 * 60_000, 1.0, [Some(101_000.0), None, None, None]);
    let fifteen = build_gex_proxy_zone_frames(&[point], &[], 15 * 60_000, UnixMs::new(15 * 60_000));
    assert_eq!(fifteen.len(), 1);
    assert_eq!(fifteen[0].bucket_start, UnixMs::new(0));
    assert_eq!(fifteen[0].bucket_end, UnixMs::new(15 * 60_000));
}

#[test]
fn proxy_bucket_precedence_excludes_only_actual_deribit_coverage() {
    let history = vec![
        proxy_point(0, 1.0, [Some(101_000.0), None, None, None]),
        proxy_point(5 * 60_000, 1.0, [Some(101_000.0), None, None, None]),
        proxy_point(10 * 60_000, 1.0, [Some(101_000.0), None, None, None]),
    ];
    let deribit = vec![zone_snapshot(5 * 60_000 + 1, &[])];
    let frames =
        build_gex_proxy_zone_frames(&history, &deribit, 5 * 60_000, UnixMs::new(10 * 60_000));
    assert_eq!(
        frames
            .iter()
            .map(|frame| frame.bucket_start.as_u64())
            .collect::<Vec<_>>(),
        vec![0, 10 * 60_000]
    );
    let covered = deribit
        .iter()
        .map(|snapshot| gex_bucket_start(snapshot.observed_at, 5 * 60_000))
        .collect::<FxHashSet<_>>();
    assert!(
        frames
            .iter()
            .all(|frame| !covered.contains(&frame.bucket_start))
    );
}

#[test]
fn zone_clustering_groups_adjacent_sign_and_splits_sign_or_large_gap() {
    let adjacent = zone_snapshot(
        300_001,
        &[(69_900.0, 8.0), (70_000.0, 10.0), (70_100.0, 7.0)],
    );
    let zones = extract_gex_zones(&adjacent, 0.12, 6, 6);
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].peak_price, 70_000.0);

    let sign_change = zone_snapshot(300_001, &[(69_900.0, 8.0), (70_000.0, -10.0)]);
    assert_eq!(extract_gex_zones(&sign_change, 0.12, 6, 6).len(), 2);

    let large_gap = zone_snapshot(
        300_001,
        &[(69_900.0, 8.0), (70_000.0, 10.0), (72_000.0, 9.0)],
    );
    assert_eq!(extract_gex_zones(&large_gap, 0.12, 6, 6).len(), 2);
}

#[test]
fn isolated_zone_and_padding_are_strictly_bounded() {
    let isolated = zone_snapshot(300_001, &[(70_000.0, 10.0)]);
    let zone = extract_gex_zones(&isolated, 0.12, 6, 6).remove(0);
    let half = (zone.upper_price - zone.lower_price) * 0.5;
    assert!((25.0..=80.0).contains(&half));

    let cluster = zone_snapshot(300_001, &[(69_000.0, 8.0), (70_000.0, 10.0)]);
    let zone = extract_gex_zones(&cluster, 0.12, 6, 6).remove(0);
    assert_eq!(zone.lower_price, zone.bands[0].lower_price);
    assert_eq!(zone.upper_price, zone.bands[1].upper_price);
    assert!(zone.bands[0].upper_price < zone.bands[1].lower_price);
}

#[test]
fn zone_cluster_builds_distinct_strike_weighted_bands() {
    let snapshot = zone_snapshot(
        300_001,
        &[(65_000.0, 3.0), (66_000.0, 6.0), (67_000.0, 10.0)],
    );
    let zone = extract_gex_zones(&snapshot, 0.12, 6, 6).remove(0);

    assert_eq!(zone.bands.len(), 3);
    assert!(
        zone.bands
            .windows(2)
            .all(|pair| pair[0].upper_price < pair[1].lower_price)
    );
    let weak = zone
        .bands
        .iter()
        .find(|band| band.strike == 65_000.0)
        .expect("65k band");
    let expected_weak = ((3.0_f64 / 10.0).asinh() / 1.0_f64.asinh()) as f32;
    assert!((weak.normalized_strength - expected_weak).abs() < 1.0e-6);
    assert!(weak.normalized_strength < zone.normalized_strength);
    assert_eq!(zone.peak_price, 67_000.0);
}

#[test]
fn zone_limits_and_positive_negative_scales_are_independent() {
    let values = (0..20)
        .map(|index| {
            let value = if index % 2 == 0 {
                10.0 + f64::from(index)
            } else {
                -1_000.0 - f64::from(index)
            };
            (60_000.0 + f64::from(index) * 1_000.0, value)
        })
        .collect::<Vec<_>>();
    let snapshot = zone_snapshot(300_001, &values);
    let zones = extract_gex_zones(&snapshot, 0.12, 6, 6);
    assert!(
        zones
            .iter()
            .filter(|zone| zone.sign == GexZoneSign::Positive)
            .count()
            <= 6
    );
    assert!(
        zones
            .iter()
            .filter(|zone| zone.sign == GexZoneSign::Negative)
            .count()
            <= 6
    );
    assert!(zones.iter().any(|zone| zone.sign == GexZoneSign::Positive));
    assert!(zones.iter().any(|zone| zone.sign == GexZoneSign::Negative));
}

#[test]
fn tracking_preserves_id_by_overlap_and_peak_distance() {
    let config = GexLevelsConfig::default();
    let overlap = vec![
        zone_snapshot(300_001, &[(70_000.0, 10.0), (70_100.0, 8.0)]),
        zone_snapshot(600_001, &[(70_050.0, 11.0), (70_150.0, 7.0)]),
    ];
    let frames = build_gex_zone_frames(&overlap, 300_000, &config);
    assert_eq!(frames[0].zones[0].id, frames[1].zones[0].id);

    let nearby = vec![
        zone_snapshot(300_001, &[(70_000.0, 10.0)]),
        zone_snapshot(600_001, &[(70_150.0, 9.0)]),
    ];
    let frames = build_gex_zone_frames(&nearby, 300_000, &config);
    assert_eq!(frames[0].zones[0].id, frames[1].zones[0].id);
}

#[test]
fn frame_uses_latest_snapshot_inside_chart_bucket() {
    let history = vec![
        zone_snapshot(300_001, &[(70_000.0, 8.0)]),
        zone_snapshot(450_001, &[(72_000.0, 12.0)]),
    ];
    let frames = build_gex_zone_frames(&history, 300_000, &GexLevelsConfig::default());
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].zones[0].peak_price, 72_000.0);
}

#[test]
fn quantwheel_intervals_preserve_exact_times_and_same_candle_observations() {
    let history = vec![
        quantwheel_zone_snapshot(81_677_000, &[(29_700.0, 8.0)]),
        quantwheel_zone_snapshot(84_000_000, &[(29_730.0, 12.0)]),
    ];
    let frames = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());

    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].bucket_start, UnixMs::new(81_677_000));
    assert_eq!(frames[0].interval_end, Some(UnixMs::new(84_000_000)));
    assert_eq!(frames[1].bucket_start, UnixMs::new(84_000_000));
    assert_eq!(frames[1].interval_end, None);
    assert_eq!(frames[0].zones[0].peak_price, 29_700.0);
    assert_eq!(frames[1].zones[0].peak_price, 29_730.0);
}

#[test]
fn quantwheel_interval_semantics_are_timeframe_independent_and_keep_equal_times() {
    let history = vec![
        quantwheel_zone_snapshot(81_000_000, &[(29_700.0, 8.0)]),
        quantwheel_zone_snapshot(81_000_000, &[(29_710.0, 9.0)]),
        quantwheel_zone_snapshot(84_000_000, &[(29_730.0, 12.0)]),
    ];
    let expected = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());

    for _chart_timeframe_ms in [60_000, 300_000, 900_000, 3_600_000] {
        let actual = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());
        assert_eq!(actual, expected);
    }
    assert_eq!(expected.len(), 3);
    assert_eq!(expected[0].interval_end, Some(UnixMs::new(81_000_000)));
    assert_eq!(expected[1].interval_end, Some(UnixMs::new(84_000_000)));
}

#[test]
fn quantwheel_source_identity_beats_mapped_spatial_collision_and_survives_zone_cap() {
    let values = &[
        (29_750.0, 10.0),
        (29_760.0, 0.0),
        (29_770.0, 9.0),
        (29_775.0, 8.0),
    ];
    let history = vec![
        mapped_quantwheel_zone_snapshot(1_000, 30_000.0, 30_000.0, values),
        // This anchor places current 29_750 spatially on top of the old
        // 29_770 zone, reproducing the live collision.
        mapped_quantwheel_zone_snapshot(2_000, 30_000.0, 30_021.0, values),
    ];
    let config = GexLevelsConfig {
        max_positive_zones: 2,
        fade_buckets: 2,
        ..GexLevelsConfig::default()
    };
    let frames = build_quantwheel_gex_intervals(&history, &config);
    let previous_29_750 = active_zone_with_sources(&frames[0], &[29_750.0]);
    let previous_29_770 = active_zone_with_sources(&frames[0], &[29_770.0, 29_775.0]);
    let current_29_750 = active_zone_with_sources(&frames[1], &[29_750.0]);
    let current_29_770 = active_zone_with_sources(&frames[1], &[29_770.0, 29_775.0]);

    assert!(
        (current_29_750.peak_price - previous_29_770.peak_price).abs()
            < (current_29_750.peak_price - previous_29_750.peak_price).abs()
    );
    assert_eq!(current_29_750.id, previous_29_750.id);
    assert_eq!(current_29_770.id, previous_29_770.id);
    assert_eq!(frames[1].zones.len(), 2);
    assert!(
        frames[1]
            .zones
            .iter()
            .all(|zone| zone.state == GexZoneState::Active)
    );
}

#[test]
fn quantwheel_source_overlap_tracks_small_cluster_membership_change() {
    let history = vec![
        mapped_quantwheel_zone_snapshot(
            1_000,
            30_000.0,
            30_000.0,
            &[
                (29_870.0, 10.0),
                (29_875.0, 9.0),
                (29_880.0, 8.0),
                (29_890.0, 7.0),
                (29_900.0, 6.0),
            ],
        ),
        mapped_quantwheel_zone_snapshot(
            2_000,
            30_000.0,
            30_030.0,
            &[
                (29_870.0, 10.0),
                (29_875.0, 9.0),
                (29_880.0, 8.0),
                (29_890.0, 7.0),
                // Retain the neighboring strike in raw extraction so the
                // local-gap geometry is unchanged, but drop it below the
                // configured strength threshold in this observation.
                (29_900.0, 0.01),
            ],
        ),
    ];
    let frames = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());
    let previous = active_zone_with_sources(
        &frames[0],
        &[29_870.0, 29_875.0, 29_880.0, 29_890.0, 29_900.0],
    );
    let current = active_zone_with_sources(&frames[1], &[29_870.0, 29_875.0, 29_880.0, 29_890.0]);
    assert_eq!(current.id, previous.id);
}

#[test]
fn quantwheel_disjoint_explicit_sources_do_not_use_spatial_fallback() {
    let history = vec![
        mapped_quantwheel_zone_snapshot(
            1_000,
            30_000.0,
            30_000.0,
            &[(29_770.0, 10.0), (29_775.0, 9.0)],
        ),
        mapped_quantwheel_zone_snapshot(2_000, 30_000.0, 30_021.0, &[(29_750.0, 10.0)]),
    ];
    let frames = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());
    let previous = active_zone_with_sources(&frames[0], &[29_770.0, 29_775.0]);
    let current = active_zone_with_sources(&frames[1], &[29_750.0]);

    assert!((current.peak_price - previous.peak_price).abs() < 2.0);
    assert_ne!(current.id, previous.id);
}

#[test]
fn quantwheel_identity_does_not_cross_expiry_series() {
    let first = mapped_quantwheel_zone_snapshot(1_000, 30_000.0, 30_000.0, &[(29_750.0, 10.0)]);
    let mut second =
        mapped_quantwheel_zone_snapshot(2_000, 30_000.0, 30_000.0, &[(29_750.0, 10.0)]);
    Arc::make_mut(&mut second).expiry_filter = GexExpiryFilter::ThreeDays;
    let frames = build_quantwheel_gex_intervals(&[first, second], &GexLevelsConfig::default());

    assert_ne!(frames[0].zones[0].id, frames[1].zones[0].id);
    assert!(
        frames[1]
            .zones
            .iter()
            .all(|zone| zone.state == GexZoneState::Active)
    );
}

#[test]
fn quantwheel_split_and_merge_have_single_deterministic_inheritance() {
    let split = vec![
        mapped_quantwheel_zone_snapshot(
            1_000,
            30_000.0,
            30_000.0,
            &[(29_770.0, 9.0), (29_775.0, 10.0)],
        ),
        mapped_quantwheel_zone_snapshot(
            2_000,
            30_000.0,
            30_000.0,
            &[(29_770.0, 9.0), (29_772.5, 0.0), (29_775.0, 10.0)],
        ),
    ];
    let split_frames = build_quantwheel_gex_intervals(&split, &GexLevelsConfig::default());
    let parent = active_zone_with_sources(&split_frames[0], &[29_770.0, 29_775.0]);
    assert_eq!(
        active_zone_with_sources(&split_frames[1], &[29_775.0]).id,
        parent.id
    );
    assert_ne!(
        active_zone_with_sources(&split_frames[1], &[29_770.0]).id,
        parent.id
    );

    let merge = vec![
        mapped_quantwheel_zone_snapshot(
            1_000,
            30_000.0,
            30_000.0,
            &[(29_770.0, 9.0), (29_772.5, 0.0), (29_775.0, 10.0)],
        ),
        mapped_quantwheel_zone_snapshot(
            2_000,
            30_000.0,
            30_000.0,
            &[(29_770.0, 9.0), (29_775.0, 10.0)],
        ),
    ];
    let merge_frames = build_quantwheel_gex_intervals(&merge, &GexLevelsConfig::default());
    let dominant_predecessor = active_zone_with_sources(&merge_frames[0], &[29_775.0]);
    let merged = active_zone_with_sources(&merge_frames[1], &[29_770.0, 29_775.0]);
    assert_eq!(merged.id, dominant_predecessor.id);
}

#[test]
fn quantwheel_sign_flip_starts_a_new_active_identity() {
    let history = vec![
        mapped_quantwheel_zone_snapshot(1_000, 30_000.0, 30_000.0, &[(30_000.0, 10.0)]),
        mapped_quantwheel_zone_snapshot(2_000, 30_000.0, 30_000.0, &[(30_000.0, -10.0)]),
    ];
    let frames = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());
    let positive_id = active_zone_with_sources(&frames[0], &[30_000.0]).id;
    let negative = active_zone_with_sources(&frames[1], &[30_000.0]);
    assert_eq!(negative.sign, GexZoneSign::Negative);
    assert_ne!(negative.id, positive_id);
    assert!(
        !frames[1].zones.iter().any(|zone| {
            zone.sign == GexZoneSign::Positive && zone.state == GexZoneState::Active
        })
    );
}

#[test]
fn quantwheel_stable_source_identity_does_not_freeze_mapped_price() {
    let history = [29_737.342, 29_734.347, 29_751.322]
        .into_iter()
        .enumerate()
        .map(|(index, target_spot)| {
            mapped_quantwheel_zone_snapshot(
                1_000 + index as u64 * 1_000,
                29_700.0,
                target_spot,
                &[(29_700.0, 10.0)],
            )
        })
        .collect::<Vec<_>>();
    let frames = build_quantwheel_gex_intervals(&history, &GexLevelsConfig::default());
    let zones = frames
        .iter()
        .map(|frame| active_zone_with_sources(frame, &[29_700.0]))
        .collect::<Vec<_>>();

    assert!(zones.windows(2).all(|pair| pair[0].id == pair[1].id));
    let expected = [29_737.342, 29_734.347, 29_751.322];
    assert!(
        zones
            .iter()
            .zip(expected)
            .all(|(zone, expected)| (zone.peak_price - expected).abs() < 1.0e-9)
    );
}

#[test]
fn deribit_bucket_frames_retain_existing_count_and_boundaries() {
    let history = vec![
        zone_snapshot(300_001, &[(70_000.0, 8.0)]),
        zone_snapshot(450_001, &[(72_000.0, 12.0)]),
        zone_snapshot(600_001, &[(73_000.0, 10.0)]),
    ];
    let frames = build_gex_zone_frames(&history, 300_000, &GexLevelsConfig::default());

    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].bucket_start, UnixMs::new(300_000));
    assert_eq!(frames[0].interval_end, Some(UnixMs::new(600_000)));
    assert_eq!(frames[0].zones[0].peak_price, 72_000.0);
    assert_eq!(frames[1].bucket_start, UnixMs::new(600_000));
    assert_eq!(frames[1].interval_end, Some(UnixMs::new(900_000)));
}

#[test]
fn split_and_merge_choose_one_previous_id_deterministically() {
    let config = GexLevelsConfig::default();
    let split = vec![
        zone_snapshot(
            300_001,
            &[(69_900.0, 9.0), (70_000.0, 10.0), (70_100.0, 8.0)],
        ),
        zone_snapshot(
            600_001,
            &[(69_900.0, 9.0), (70_000.0, 0.0), (70_100.0, 8.0)],
        ),
    ];
    let frames = build_gex_zone_frames(&split, 300_000, &config);
    let old_id = frames[0].zones[0].id;
    assert_eq!(
        frames[1]
            .zones
            .iter()
            .filter(|zone| zone.id == old_id)
            .count(),
        1
    );

    let merge = vec![
        zone_snapshot(
            300_001,
            &[(69_900.0, 9.0), (70_000.0, 0.0), (70_100.0, 8.0)],
        ),
        zone_snapshot(
            600_001,
            &[(69_900.0, 9.0), (70_000.0, 10.0), (70_100.0, 8.0)],
        ),
    ];
    let first = build_gex_zone_frames(&merge, 300_000, &config);
    let second = build_gex_zone_frames(&merge, 300_000, &config);
    assert_eq!(first, second);
    let previous_ids = first[0]
        .zones
        .iter()
        .map(|zone| zone.id)
        .collect::<FxHashSet<_>>();
    assert!(previous_ids.contains(&first[1].zones[0].id));
}

#[test]
fn persistence_fade_expiration_and_real_gap_are_bounded() {
    let config = GexLevelsConfig::default();
    let history = vec![
        zone_snapshot(300_001, &[(70_000.0, 10.0)]),
        zone_snapshot(600_001, &[(70_000.0, 10.0)]),
        zone_snapshot(900_001, &[(70_000.0, 10.0)]),
        zone_snapshot(1_200_001, &[]),
        zone_snapshot(1_500_001, &[]),
        zone_snapshot(1_800_001, &[]),
    ];
    let frames = build_gex_zone_frames(&history, 300_000, &config);
    assert!(frames[2].zones[0].persistence_score >= 0.65);
    assert_eq!(frames[3].zones[0].state, GexZoneState::Fading);
    assert_eq!(frames[3].zones[0].missing_buckets, 1);
    assert_eq!(frames[4].zones[0].missing_buckets, 2);
    assert!(frames[5].zones.is_empty());

    let gap = vec![
        zone_snapshot(300_001, &[(70_000.0, 10.0)]),
        zone_snapshot(1_200_001, &[(70_000.0, 10.0)]),
    ];
    let frames = build_gex_zone_frames(&gap, 300_000, &config);
    assert_ne!(frames[0].zones[0].id, frames[1].zones[0].id);
}

#[test]
fn persistent_zone_remains_visible_when_current_strength_is_below_threshold() {
    let config = GexLevelsConfig {
        minimum_zone_strength: 0.90,
        ..GexLevelsConfig::default()
    };
    let history = vec![
        zone_snapshot(
            300_001,
            &[(70_000.0, 10.0), (70_500.0, 0.0), (71_000.0, 10.0)],
        ),
        zone_snapshot(
            600_001,
            &[(70_000.0, 0.1), (70_500.0, 0.0), (71_000.0, 10.0)],
        ),
    ];
    let frames = build_gex_zone_frames(&history, 300_000, &config);
    let old_id = frames[0]
        .zones
        .iter()
        .find(|zone| zone.peak_price == 70_000.0)
        .expect("initial zone")
        .id;
    let fading = frames[1]
        .zones
        .iter()
        .find(|zone| zone.id == old_id)
        .expect("persistent fading zone");
    assert_eq!(fading.state, GexZoneState::Fading);
    assert!(fading.persistence_score >= 0.25);
}

#[test]
fn deterministic_five_minute_zone_render_fixture_has_gap_and_fade() {
    let history = vec![
        zone_snapshot(
            300_001,
            &[(65_000.0, -12.0), (70_000.0, 15.0), (72_000.0, 11.0)],
        ),
        zone_snapshot(
            600_001,
            &[(65_100.0, -13.0), (70_000.0, 16.0), (72_000.0, 10.0)],
        ),
        zone_snapshot(
            900_001,
            &[
                (65_200.0, -11.0),
                (69_950.0, 14.0),
                (70_050.0, 15.0),
                (72_000.0, 9.0),
            ],
        ),
        // No 1_200_000 bucket: this must remain a real visual gap.
        zone_snapshot(1_500_001, &[(65_300.0, -10.0), (70_000.0, 14.0)]),
        zone_snapshot(1_800_001, &[(65_400.0, -9.0)]),
    ];
    let frames = build_gex_zone_frames(&history, 300_000, &GexLevelsConfig::default());
    assert_eq!(frames.len(), 5);
    assert_eq!(
        frames[3]
            .bucket_start
            .saturating_diff(frames[2].bucket_start),
        600_000
    );
    assert!(
        frames[0]
            .zones
            .iter()
            .any(|zone| zone.sign == GexZoneSign::Positive)
    );
    assert!(
        frames[0]
            .zones
            .iter()
            .any(|zone| zone.sign == GexZoneSign::Negative)
    );
    assert!(
        frames[4]
            .zones
            .iter()
            .any(|zone| zone.state == GexZoneState::Fading)
    );
}

#[test]
fn native_gamma_is_preferred_only_when_valid_and_fresh() {
    let mut native = contract(100.0, OptionRight::Call, 7, 10.0, 1.0);
    native.market.native_gamma = Some(0.25);
    native.market.native_gamma_observed_at = Some(NOW.saturating_sub(1_000));
    let fresh = calculate_gex_at(&chain(vec![native.clone()]), &Config::default(), NOW);
    assert_eq!(fresh.gamma_provenance, GexGammaProvenance::Native);

    native.market.native_gamma_observed_at = Some(NOW.saturating_sub(NATIVE_GAMMA_MAX_AGE_MS + 1));
    let stale = calculate_gex_at(&chain(vec![native.clone()]), &Config::default(), NOW);
    assert_eq!(stale.gamma_provenance, GexGammaProvenance::Derived);

    native.market.native_gamma = Some(f64::NAN);
    let invalid = calculate_gex_at(&chain(vec![native]), &Config::default(), NOW);
    assert_eq!(invalid.gamma_provenance, GexGammaProvenance::Derived);
}

#[test]
fn partial_native_coverage_is_reported_as_mixed() {
    let mut native = contract(90.0, OptionRight::Call, 7, 10.0, 1.0);
    native.market.native_gamma = Some(0.25);
    native.market.native_gamma_observed_at = Some(NOW);
    let derived = contract(110.0, OptionRight::Put, 7, 10.0, 1.0);
    let snapshot = calculate_gex_at(&chain(vec![native, derived]), &Config::default(), NOW);
    assert_eq!(snapshot.gamma_provenance, GexGammaProvenance::Mixed);
    assert!(
        snapshot
            .scenario_curve
            .iter()
            .all(|point| point.absolute_gex_1pct >= 0.0)
    );
}

fn maker_trade(
    id: &str,
    contract: &RawOptionContractSnapshot,
    timestamp: UnixMs,
    side: DeriveMakerSide,
) -> DeriveMakerTrade {
    DeriveMakerTrade {
        trade_id: id.to_owned(),
        key: OptionContractMatchKey::new(
            contract.instrument.underlying,
            contract.instrument.expiration_timestamp,
            contract.instrument.strike,
            contract.instrument.right,
        )
        .expect("match key"),
        expiration_timestamp: contract.instrument.expiration_timestamp,
        timestamp,
        side,
        amount: 1.0,
        mark_price: 1.0,
        index_price: 100.0,
    }
}

#[test]
fn derive_flow_matches_exact_contracts_and_deduplicates_matched_share() {
    let mut call = contract(100.0, OptionRight::Call, 7, 10.0, 1.0);
    call.market.native_gamma = Some(0.01);
    call.market.native_gamma_observed_at = Some(NOW);
    let mut put = contract(100.0, OptionRight::Put, 7, 10.0, 1.0);
    put.market.native_gamma = Some(0.01);
    put.market.native_gamma_observed_at = Some(NOW);
    let source = chain(vec![call.clone(), put.clone()]);
    let trades = (0..5)
        .map(|index| {
            maker_trade(
                &format!("buy-{index}"),
                &call,
                NOW.saturating_sub(60_000 + index * 1_000),
                DeriveMakerSide::Buy,
            )
        })
        .collect::<Vec<_>>();
    let flow = calculate_derive_maker_gamma_flow(&source, &trades, &Config::default(), NOW);
    assert_eq!(flow.five_minutes.trade_count, 5);
    assert_eq!(
        flow.thirty_minutes.direction,
        ObservedGammaDirection::LongGamma
    );
    assert_eq!(flow.thirty_minutes.quality, FlowQuality::High);
    assert!((flow.thirty_minutes.imbalance - 1.0).abs() < f64::EPSILON);
    assert!((flow.thirty_minutes.matched_deribit_gex_share - 0.5).abs() < 1.0e-12);

    let mut nearest = maker_trade(
        "nearest-is-forbidden",
        &call,
        NOW.saturating_sub(1_000),
        DeriveMakerSide::Buy,
    );
    nearest.key.strike_cents += 1;
    let mut beyond_expiry = maker_trade(
        "expiry-too-far",
        &call,
        NOW.saturating_sub(1_000),
        DeriveMakerSide::Buy,
    );
    beyond_expiry.expiration_timestamp = call
        .instrument
        .expiration_timestamp
        .saturating_sub(13 * 60 * 60 * 1_000);
    let unmatched = calculate_derive_maker_gamma_flow(
        &source,
        &[nearest, beyond_expiry],
        &Config::default(),
        NOW,
    );
    assert_eq!(unmatched.thirty_minutes.trade_count, 0);
    assert_eq!(
        unmatched.thirty_minutes.direction,
        ObservedGammaDirection::Unavailable
    );
}

#[test]
fn maker_side_sign_is_identical_for_calls_and_puts_and_windows_are_bounded() {
    let call = contract(100.0, OptionRight::Call, 7, 10.0, 1.0);
    let put = contract(100.0, OptionRight::Put, 7, 10.0, 1.0);
    let source = chain(vec![call.clone(), put.clone()]);
    for contract in [&call, &put] {
        let buy = calculate_derive_maker_gamma_flow(
            &source,
            &[maker_trade(
                "buy",
                contract,
                NOW.saturating_sub(1_000),
                DeriveMakerSide::Buy,
            )],
            &Config::default(),
            NOW,
        );
        assert!(buy.five_minutes.signed_gamma_flow_1pct > 0.0);
        let sell = calculate_derive_maker_gamma_flow(
            &source,
            &[maker_trade(
                "sell",
                contract,
                NOW.saturating_sub(1_000),
                DeriveMakerSide::Sell,
            )],
            &Config::default(),
            NOW,
        );
        assert!(sell.five_minutes.signed_gamma_flow_1pct < 0.0);
    }
    let trades = [
        maker_trade(
            "recent",
            &call,
            NOW.saturating_sub(4 * 60_000),
            DeriveMakerSide::Buy,
        ),
        maker_trade(
            "mid",
            &call,
            NOW.saturating_sub(20 * 60_000),
            DeriveMakerSide::Buy,
        ),
        maker_trade(
            "old",
            &call,
            NOW.saturating_sub(90 * 60_000),
            DeriveMakerSide::Sell,
        ),
    ];
    let flow = calculate_derive_maker_gamma_flow(&source, &trades, &Config::default(), NOW);
    assert_eq!(flow.five_minutes.trade_count, 1);
    assert_eq!(flow.thirty_minutes.trade_count, 2);
    assert_eq!(flow.two_hours.trade_count, 3);

    let classified = [
        maker_trade("m1", &call, NOW.saturating_sub(1_000), DeriveMakerSide::Buy),
        maker_trade("m2", &call, NOW.saturating_sub(2_000), DeriveMakerSide::Buy),
        maker_trade("m3", &call, NOW.saturating_sub(3_000), DeriveMakerSide::Buy),
        maker_trade(
            "m4",
            &call,
            NOW.saturating_sub(4_000),
            DeriveMakerSide::Sell,
        ),
    ];
    let medium = calculate_derive_maker_gamma_flow(&source, &classified, &Config::default(), NOW);
    assert_eq!(
        medium.thirty_minutes.direction,
        ObservedGammaDirection::LongGamma
    );
    assert_eq!(medium.thirty_minutes.quality, FlowQuality::Medium);
    let balanced =
        calculate_derive_maker_gamma_flow(&source, &classified[2..], &Config::default(), NOW);
    assert_eq!(
        balanced.thirty_minutes.direction,
        ObservedGammaDirection::Balanced
    );
    assert_eq!(balanced.thirty_minutes.quality, FlowQuality::Low);
}

#[test]
fn derive_flow_is_independent_from_deribit_visual_filters() {
    let contract = contract(100.0, OptionRight::Call, 14, 10.0, 1.0);
    let source = chain(vec![contract.clone()]);
    let trade = maker_trade(
        "outside-visible-expiry",
        &contract,
        NOW.saturating_sub(1_000),
        DeriveMakerSide::Buy,
    );
    let restrictive = Config {
        expiry_filter: GexExpiryFilter::OneDay,
        min_open_interest: f64::MAX,
        ..Config::default()
    };

    let flow = calculate_derive_maker_gamma_flow(&source, &[trade], &restrictive, NOW);

    assert_eq!(flow.five_minutes.trade_count, 1);
    assert_eq!(
        flow.five_minutes.direction,
        ObservedGammaDirection::LongGamma
    );
    assert_eq!(flow.oi_proxy_comparison_30m.trade_count, 0);
    assert_eq!(
        flow.oi_proxy_comparison_30m.direction,
        ObservedGammaDirection::Unavailable
    );
    let snapshot = calculate_gex_at(&source, &restrictive, NOW);
    assert_eq!(
        oi_proxy_agreement(&snapshot, Some(&flow)),
        OiProxyAgreement::Insufficient
    );
}

#[test]
fn agreement_and_derive_calculation_leave_deribit_structure_unchanged() {
    let call = contract(90.0, OptionRight::Call, 7, 20.0, 1.0);
    let put = contract(110.0, OptionRight::Put, 7, 5.0, 1.0);
    let source = chain(vec![call.clone(), put]);
    let config = Config::default();
    let before = calculate_gex_at(&source, &config, NOW);
    let zones_before = build_gex_zone_frames(
        &[Arc::new(before.clone())],
        300_000,
        &GexLevelsConfig::default(),
    );
    let trades = (0..5)
        .map(|index| {
            maker_trade(
                &format!("agreement-{index}"),
                &call,
                NOW.saturating_sub(index * 1_000),
                DeriveMakerSide::Buy,
            )
        })
        .collect::<Vec<_>>();
    let flow = calculate_derive_maker_gamma_flow(&source, &trades, &config, NOW);
    let after = calculate_gex_at(&source, &config, NOW);
    assert_eq!(before, after);
    assert_eq!(
        zones_before,
        build_gex_zone_frames(
            &[Arc::new(after.clone())],
            300_000,
            &GexLevelsConfig::default(),
        )
    );
    assert_eq!(
        oi_proxy_agreement(&before, Some(&flow)),
        OiProxyAgreement::Agree
    );

    let mut opposite = flow.clone();
    opposite.oi_proxy_comparison_30m.direction = ObservedGammaDirection::ShortGamma;
    assert_eq!(
        oi_proxy_agreement(&before, Some(&opposite)),
        OiProxyAgreement::Diverge
    );
    opposite.oi_proxy_comparison_30m.quality = FlowQuality::Low;
    assert_eq!(
        oi_proxy_agreement(&before, Some(&opposite)),
        OiProxyAgreement::Insufficient
    );
}

fn heatmap_band(strike: f64, strength: f32) -> GexZoneBand {
    GexZoneBand {
        source_strike: None,
        strike,
        lower_price: strike - 1.0,
        upper_price: strike + 1.0,
        normalized_strength: strength,
        net_gex_1pct: f64::from(strength) * 100.0,
    }
}

fn heatmap_zone(
    observed_at: u64,
    strike: f64,
    strength: f32,
    sign: GexZoneSign,
    state: GexZoneState,
    missing_buckets: u8,
) -> GexZone {
    let band = heatmap_band(strike, strength);
    GexZone {
        id: 1,
        observed_at: UnixMs::new(observed_at),
        lower_price: band.lower_price,
        upper_price: band.upper_price,
        peak_price: strike,
        net_gex_1pct: band.net_gex_1pct,
        absolute_gex_1pct: 100.0,
        normalized_strength: strength,
        persistence_score: strength * 0.5,
        sign,
        dominant_expiry: None,
        gamma_provenance: GexGammaProvenance::Derived,
        state,
        missing_buckets,
        bands: vec![band].into(),
    }
}

fn heatmap_frame(
    bucket_start: u64,
    interval_end: Option<u64>,
    _observed_at: u64,
    zones: Vec<GexZone>,
) -> GexZoneFrame {
    GexZoneFrame {
        bucket_start: UnixMs::new(bucket_start),
        interval_end: interval_end.map(UnixMs::new),
        source_spot: 100.0,
        zones: zones.into(),
    }
}

#[test]
fn heatmap_runs_merge_contiguous_equivalent_deribit_frames() {
    let mut first = heatmap_zone(
        1_001,
        100.0,
        0.50,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    first.persistence_score = 0.40;
    let mut second = heatmap_zone(
        2_001,
        100.0,
        0.52,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    second.persistence_score = 0.65;
    let mut third = heatmap_zone(
        3_001,
        100.0,
        0.53,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    third.persistence_score = 0.55;
    let frames = vec![
        heatmap_frame(1_000, Some(2_000), 1_001, vec![first]),
        heatmap_frame(2_000, Some(3_000), 2_001, vec![second]),
        heatmap_frame(3_000, Some(4_000), 3_001, vec![third]),
    ];

    let runs = build_gex_heatmap_runs(&frames, 0.10);

    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.start, UnixMs::new(1_000));
    assert_eq!(run.end, Some(UnixMs::new(4_000)));
    assert_eq!(run.observed_at, UnixMs::new(3_001));
    assert_eq!(run.strike, 100.0);
    assert_eq!(run.normalized_strength, 0.50);
    assert_eq!(run.persistence_score, 0.65);
}

#[test]
fn heatmap_runs_stop_at_temporal_gaps_without_interpolation() {
    let zone = || {
        heatmap_zone(
            1_001,
            100.0,
            0.50,
            GexZoneSign::Positive,
            GexZoneState::Active,
            0,
        )
    };
    let frames = vec![
        heatmap_frame(1_000, Some(2_000), 1_001, vec![zone()]),
        heatmap_frame(3_000, Some(4_000), 3_001, vec![zone()]),
    ];

    let runs = build_gex_heatmap_runs(&frames, 0.10);

    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].start, UnixMs::new(1_000));
    assert_eq!(runs[0].end, Some(UnixMs::new(2_000)));
    assert_eq!(runs[1].start, UnixMs::new(3_000));
    assert_eq!(runs[1].end, Some(UnixMs::new(4_000)));
}

#[test]
fn heatmap_runs_split_on_strength_change_sign_flip_or_fading() {
    let frames = vec![
        heatmap_frame(
            1_000,
            Some(2_000),
            1_001,
            vec![heatmap_zone(
                1_001,
                100.0,
                0.50,
                GexZoneSign::Positive,
                GexZoneState::Active,
                0,
            )],
        ),
        heatmap_frame(
            2_000,
            Some(3_000),
            2_001,
            vec![heatmap_zone(
                2_001,
                100.0,
                0.60,
                GexZoneSign::Positive,
                GexZoneState::Active,
                0,
            )],
        ),
        heatmap_frame(
            3_000,
            Some(4_000),
            3_001,
            vec![heatmap_zone(
                3_001,
                100.0,
                0.60,
                GexZoneSign::Negative,
                GexZoneState::Active,
                0,
            )],
        ),
        heatmap_frame(
            4_000,
            Some(5_000),
            4_001,
            vec![heatmap_zone(
                4_001,
                100.0,
                0.60,
                GexZoneSign::Negative,
                GexZoneState::Fading,
                1,
            )],
        ),
    ];

    let runs = build_gex_heatmap_runs(&frames, 0.10);

    assert_eq!(runs.len(), 4);
    assert_eq!(runs[0].strike, 100.0);
    assert_eq!(runs[1].strike, 100.0);
    assert_eq!(runs[1].normalized_strength, 0.60);
    assert_eq!(runs[2].sign, GexZoneSign::Negative);
    assert_eq!(runs[3].state, GexZoneState::Fading);
    assert_eq!(runs[3].missing_buckets, 1);
}

#[test]
fn heatmap_runs_preserve_open_quantwheel_interval_without_future_end() {
    let first = heatmap_zone(
        1_000,
        100.0,
        0.60,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    let second = heatmap_zone(
        2_000,
        100.0,
        0.62,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    let frames = vec![
        heatmap_frame(1_000, Some(2_000), 1_000, vec![first]),
        heatmap_frame(2_000, None, 2_000, vec![second]),
    ];

    let runs = build_gex_heatmap_runs(&frames, 0.10);

    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].start, UnixMs::new(1_000));
    assert_eq!(runs[0].end, None);
    assert_eq!(runs[0].observed_at, UnixMs::new(2_000));

    let open = heatmap_zone(
        2_000,
        100.0,
        0.60,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    let trailing = heatmap_zone(
        3_000,
        100.0,
        0.60,
        GexZoneSign::Positive,
        GexZoneState::Active,
        0,
    );
    let runs = build_gex_heatmap_runs(
        &[
            heatmap_frame(2_000, None, 2_000, vec![open]),
            heatmap_frame(3_000, Some(4_000), 3_000, vec![trailing]),
        ],
        0.10,
    );
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].end, None);
    assert_eq!(runs[1].start, UnixMs::new(3_000));
}

#[test]
fn heatmap_runs_have_non_overlapping_strike_bounds() {
    let zone = GexZone {
        id: 7,
        observed_at: UnixMs::new(1_001),
        lower_price: 95.0,
        upper_price: 135.0,
        peak_price: 110.0,
        net_gex_1pct: 300.0,
        absolute_gex_1pct: 300.0,
        normalized_strength: 0.5,
        persistence_score: 0.5,
        sign: GexZoneSign::Positive,
        dominant_expiry: None,
        gamma_provenance: GexGammaProvenance::Derived,
        state: GexZoneState::Active,
        missing_buckets: 0,
        bands: vec![
            heatmap_band(100.0, 0.40),
            heatmap_band(110.0, 0.50),
            heatmap_band(135.0, 0.45),
        ]
        .into(),
    };
    let frames = vec![heatmap_frame(1_000, Some(2_000), 1_001, vec![zone])];

    let runs = build_gex_heatmap_runs(&frames, 0.10);

    assert_eq!(runs.len(), 3);
    for run in &runs {
        assert!(run.lower_price.is_finite() && run.upper_price.is_finite());
        assert!(run.lower_price > 0.0);
        assert!(run.lower_price <= run.strike && run.strike <= run.upper_price);
    }
    for pair in runs.windows(2) {
        assert!(
            pair[0].upper_price <= pair[1].lower_price,
            "strike intervals overlap: {} > {}",
            pair[0].upper_price,
            pair[1].lower_price
        );
    }
    assert_eq!(runs[0].strike, 100.0);
    assert_eq!(runs[0].upper_price, 105.0);
    assert_eq!(runs[1].strike, 110.0);
    assert_eq!(runs[1].lower_price, 105.0);
    assert_eq!(runs[2].strike, 135.0);
    assert!(runs[1].is_peak);
    assert!(!runs[0].is_peak);
}
