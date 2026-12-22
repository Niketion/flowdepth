//! Characterization tests for `flowsurface-data` persistence and domain calculations.
//!
//! Every file operation uses a unique temporary directory under `std::env::temp_dir()`.
//! No test reads or writes the user's data directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use exchange::options::{
    OptionInstrument, OptionMarketPoint, OptionRight, OptionsProvider, OptionsUnderlying,
    RawOptionChainSnapshot, RawOptionContractSnapshot,
};
use exchange::unit::{MinTicksize, Price, PriceStep, Qty};
use exchange::{Kline, SizeUnit, Timeframe, Trade, UnixMs, Volume};
use flowsurface_data::aggr::TickCount;
use flowsurface_data::aggr::ticks::TickAggr;
use flowsurface_data::aggr::time::TimeSeries;
use flowsurface_data::chart::gex::{
    Config, GammaLiquidityRegime, GexExpiryFilter, GexGammaProvenance, GexScenarioResolution,
    GexSignModel, GexZoneSign, IntrinsicStressLevel, absolute_gamma_per_contract_1pct,
    calculate_gex_at, extract_gex_zones, gamma_liquidity_regime, intrinsic_stress_level,
    zone_overlap_ratio,
};
use flowsurface_data::chart::kline::{ClusterKind, KlineDataPoint, KlineTrades, TradeCoverage};
use flowsurface_data::config::state::{CURRENT_SAVED_STATE_VERSION, Layouts};
use flowsurface_data::{
    Layout, State, StateLoadOutcome, load_saved_state_from_path, write_json_to_file_atomic_at,
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("flowsurface-m1-{tag}-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp directory");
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

fn valid_state() -> State {
    State {
        layout_manager: Layouts {
            layouts: vec![Layout::default()],
            active_layout: Some("Default".to_string()),
        },
        ..State::default()
    }
}

fn write_text(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent directory");
    }
    std::fs::write(path, text).expect("write test file");
}

// ---------------------------------------------------------------------------
// Saved state persistence
// ---------------------------------------------------------------------------

#[test]
fn missing_state_file_returns_default_state() {
    let dir = TempDir::new("missing");
    let path = dir.path().join("saved-state.json");

    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::MissingDefault(state) = outcome else {
        panic!("missing state file must use MissingDefault");
    };
    assert_eq!(state.saved_state_version, CURRENT_SAVED_STATE_VERSION);
    assert!(state.layout_manager.layouts.is_empty());
    assert!(
        !path.exists(),
        "loading a missing state file must not create it"
    );
}

#[test]
fn valid_state_round_trips_through_atomic_write_and_rolling_backup() {
    let dir = TempDir::new("roundtrip");
    let path = dir.path().join("saved-state.json");

    let mut state = valid_state();
    state.size_in_quote_ccy = SizeUnit::Quote;
    state.debug_terminal_enabled = true;
    let first_json = serde_json::to_string(&state).expect("serialize state");
    write_json_to_file_atomic_at(&first_json, &path).expect("write state");

    assert!(!dir.path().join("saved-state.json.tmp").exists());
    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::Loaded(loaded) = outcome else {
        panic!("valid state must load as Loaded");
    };
    assert_eq!(loaded.saved_state_version, CURRENT_SAVED_STATE_VERSION);
    assert_eq!(loaded.layout_manager.layouts.len(), 1);
    assert_eq!(loaded.layout_manager.layouts[0].name, "Default");
    assert_eq!(
        loaded.layout_manager.active_layout.as_deref(),
        Some("Default")
    );
    assert_eq!(loaded.size_in_quote_ccy, SizeUnit::Quote);
    assert!(loaded.debug_terminal_enabled);

    // A second write keeps the previous file as the rolling backup.
    state.size_in_quote_ccy = SizeUnit::Base;
    state.debug_terminal_enabled = false;
    let second_json = serde_json::to_string(&state).expect("serialize state");
    write_json_to_file_atomic_at(&second_json, &path).expect("write state again");

    let rolling = dir.path().join("saved-state.backup.json");
    assert!(
        rolling.exists(),
        "rolling backup must exist after an overwrite"
    );
    assert_eq!(std::fs::read_to_string(&rolling).unwrap(), first_json);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), second_json);

    let StateLoadOutcome::Loaded(loaded) = load_saved_state_from_path(&path) else {
        panic!("second state must load as Loaded");
    };
    assert_eq!(loaded.size_in_quote_ccy, SizeUnit::Base);
    assert!(!loaded.debug_terminal_enabled);
}

#[test]
fn corrupt_state_is_backed_up_without_losing_the_original_file() {
    let dir = TempDir::new("corrupt");
    let path = dir.path().join("saved-state.json");
    let corrupt_text = "{ this is not valid json".to_string();
    write_text(&path, &corrupt_text);

    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::Corrupt {
        error,
        original_path,
        backup_path,
    } = outcome
    else {
        panic!("corrupt json must return Corrupt");
    };

    assert_eq!(original_path, path);
    assert!(!error.is_empty());
    let backup = backup_path.expect("corrupt state must create a backup");
    assert!(backup.exists());
    assert!(
        backup
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("saved-state.corrupt.")),
        "backup uses the corrupt reason prefix"
    );
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), corrupt_text);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        corrupt_text,
        "the original file is copied, not moved"
    );
}

#[test]
fn newer_state_version_is_rejected_with_incompatible_backup() {
    let dir = TempDir::new("incompatible");
    let path = dir.path().join("saved-state.json");
    let future_version = CURRENT_SAVED_STATE_VERSION + 10;
    let future = format!(
        "{{\"saved_state_version\":{future_version},\"layout_manager\":{{\"layouts\":[],\"active_layout\":null}}}}"
    );
    write_text(&path, &future);

    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::Corrupt {
        error, backup_path, ..
    } = outcome
    else {
        panic!("newer state version must return Corrupt");
    };
    assert!(error.contains(&future_version.to_string()));
    let backup = backup_path.expect("incompatible state gives a backup");
    assert!(
        backup
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("saved-state.incompatible."))
    );
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), future);
}

#[test]
fn legacy_state_without_version_is_migrated_and_rewritten() {
    let dir = TempDir::new("migrate");
    let path = dir.path().join("saved-state.json");

    let state = valid_state();
    let mut value = serde_json::to_value(&state).expect("state to json value");
    value
        .as_object_mut()
        .expect("state object")
        .remove("saved_state_version");
    let legacy_json = serde_json::to_string(&value).expect("serialize legacy state");
    write_text(&path, &legacy_json);

    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::Migrated {
        state,
        from_version,
        to_version,
        backup_path,
    } = outcome
    else {
        panic!("legacy state without version must migrate");
    };
    assert_eq!(from_version, 0);
    assert_eq!(to_version, CURRENT_SAVED_STATE_VERSION);
    assert_eq!(state.saved_state_version, CURRENT_SAVED_STATE_VERSION);
    assert_eq!(state.layout_manager.layouts.len(), 1);

    let backup = backup_path.expect("migration creates a backup");
    assert!(backup.exists());
    assert!(
        backup
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("saved-state.v0."))
    );
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), legacy_json);

    let rewritten = std::fs::read_to_string(&path).unwrap();
    let rewritten_value: serde_json::Value = serde_json::from_str(&rewritten).unwrap();
    assert_eq!(
        rewritten_value
            .get("saved_state_version")
            .and_then(|value| value.as_u64()),
        Some(u64::from(CURRENT_SAVED_STATE_VERSION))
    );
}

#[test]
fn state_without_layouts_is_recovered_with_defaults_and_rewritten() {
    let dir = TempDir::new("recover");
    let path = dir.path().join("saved-state.json");
    write_text(
        &path,
        r#"{"saved_state_version":1,"layout_manager":{"layouts":[],"active_layout":"Missing"}}"#,
    );

    let outcome = load_saved_state_from_path(&path);
    let StateLoadOutcome::Recovered {
        state,
        warnings,
        backup_path,
    } = outcome
    else {
        panic!("empty layout list must be recovered with defaults");
    };

    assert!(!warnings.is_empty());
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("no layouts"))
    );
    assert_eq!(state.layout_manager.layouts.len(), 1);
    assert_eq!(state.layout_manager.layouts[0].name, "Default");
    assert_eq!(
        state.layout_manager.active_layout.as_deref(),
        Some("Default")
    );

    let backup = backup_path.expect("recovery creates a backup");
    assert!(
        backup
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("saved-state.recovered.")),
        "recovery backup uses the recovered reason prefix"
    );
    let rewritten: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        rewritten
            .pointer("/layout_manager/layouts")
            .and_then(|layouts| layouts.as_array())
            .map(Vec::len),
        Some(1)
    );
}

// ---------------------------------------------------------------------------
// GEX calculation invariants
// ---------------------------------------------------------------------------

const GEX_NOW_MS: u64 = 1_800_000_000_000;
const GEX_DAY_MS: u64 = 86_400_000;
const GEX_SPOT: f64 = 100_000.0;

fn option_contract(
    strike: f64,
    right: OptionRight,
    open_interest: f64,
    expiration_ms: u64,
) -> RawOptionContractSnapshot {
    let suffix = match right {
        OptionRight::Call => "C",
        OptionRight::Put => "P",
    };
    let name = format!("BTC-{suffix}-{strike}");
    RawOptionContractSnapshot {
        instrument: OptionInstrument {
            instrument_name: name.clone(),
            underlying: OptionsUnderlying::Btc,
            expiration_timestamp: UnixMs::new(expiration_ms),
            strike,
            right,
            contract_size: 1.0,
        },
        market: OptionMarketPoint {
            instrument_name: name,
            open_interest_underlying: open_interest,
            mark_iv_percent: 55.0,
            underlying_price: GEX_SPOT,
            interest_rate: 0.0,
            observed_at: UnixMs::new(GEX_NOW_MS),
            native_gamma: None,
            native_gamma_observed_at: None,
        },
    }
}

fn synthetic_chain(strike_count: usize) -> RawOptionChainSnapshot {
    let step = 1_000.0;
    let center = (strike_count / 2) as i64;
    let expiration = GEX_NOW_MS + 3 * GEX_DAY_MS;
    let mut contracts = Vec::with_capacity(strike_count * 2);
    for index in 0..strike_count {
        let strike = GEX_SPOT + (index as i64 - center) as f64 * step;
        let distance = (index as i64 - center).unsigned_abs();
        let weight = 1_500.0 + 100u64.saturating_sub(distance) as f64 * 10.0;
        let (call_oi, put_oi) = if index > strike_count / 2 {
            (weight, 200.0)
        } else if index < strike_count / 2 {
            (200.0, weight)
        } else {
            (200.0, 200.0)
        };
        contracts.push(option_contract(
            strike,
            OptionRight::Call,
            call_oi,
            expiration,
        ));
        contracts.push(option_contract(
            strike,
            OptionRight::Put,
            put_oi,
            expiration,
        ));
    }
    RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        source_spot: GEX_SPOT,
        contracts: contracts.into(),
        observed_at: UnixMs::new(GEX_NOW_MS),
    }
}

fn approx(left: f64, right: f64) {
    let scale = left.abs().max(right.abs()).max(1.0);
    assert!(
        (left - right).abs() <= scale * 1e-9,
        "expected {right}, got {left}"
    );
}

#[test]
fn gex_snapshot_preserves_strike_level_accounting_invariants() {
    let chain = synthetic_chain(21);
    let snapshot = calculate_gex_at(&chain, &Config::default(), UnixMs::new(GEX_NOW_MS));

    assert_eq!(snapshot.strikes.len(), 21);
    assert_eq!(snapshot.source_spot, GEX_SPOT);
    assert_eq!(snapshot.observed_at, UnixMs::new(GEX_NOW_MS));
    assert_eq!(snapshot.calculated_at, UnixMs::new(GEX_NOW_MS));
    assert_eq!(snapshot.model, GexSignModel::CallPutOiProxy);
    assert_eq!(snapshot.expiry_filter, GexExpiryFilter::SevenDays);
    assert_eq!(snapshot.gamma_provenance, GexGammaProvenance::Derived);
    assert!(
        snapshot
            .strikes
            .windows(2)
            .all(|pair| pair[0].strike < pair[1].strike),
        "strikes are sorted ascending and unique"
    );

    let mut net_sum = 0.0;
    let mut absolute_sum = 0.0;
    for strike in snapshot.strikes.iter() {
        approx(
            strike.net_gex_1pct,
            strike.call_gex_1pct + strike.put_gex_1pct,
        );
        assert!(strike.call_gex_1pct >= 0.0);
        assert!(strike.put_gex_1pct <= 0.0);
        assert!(strike.absolute_gamma_1pct + 1e-9 >= strike.call_gex_1pct.abs());
        assert!(strike.absolute_gamma_1pct + 1e-9 >= strike.put_gex_1pct.abs());
        assert_eq!(strike.expiration_count, 1);
        assert_eq!(strike.gamma_provenance, GexGammaProvenance::Derived);
        assert!(strike.call_open_interest >= 0.0);
        assert!(strike.put_open_interest >= 0.0);
        net_sum += strike.net_gex_1pct;
        absolute_sum += strike.absolute_gamma_1pct;
    }
    approx(snapshot.absolute_gex_1pct, absolute_sum);
    assert!(snapshot.absolute_gex_1pct > 0.0);
    approx(
        snapshot.net_gex_1pct.expect("proxy model exposes net GEX"),
        net_sum,
    );
    assert!(snapshot.scale_p95 > 0.0);

    // Walls are the strikes with the largest call GEX and the largest put GEX.
    let expected_call_wall = snapshot
        .strikes
        .iter()
        .max_by(|a, b| a.call_gex_1pct.total_cmp(&b.call_gex_1pct))
        .map(|strike| strike.strike);
    let expected_put_wall = snapshot
        .strikes
        .iter()
        .max_by(|a, b| a.put_gex_1pct.abs().total_cmp(&b.put_gex_1pct.abs()))
        .map(|strike| strike.strike);
    assert_eq!(snapshot.call_wall, expected_call_wall);
    assert_eq!(snapshot.put_wall, expected_put_wall);
    assert!(snapshot.call_wall.is_some());
    assert!(snapshot.put_wall.is_some());

    // Default scenario resolution produces 512 samples across the configured range.
    assert_eq!(snapshot.scenario_curve.len(), 512);
    assert!(
        snapshot
            .scenario_curve
            .iter()
            .all(|point| point.price > 0.0)
    );
    // price_range_percent = 15, but the scenario scan uses at least 30%.
    let low = GEX_SPOT * (1.0 - 0.30);
    let high = GEX_SPOT * (1.0 + 0.30);
    if let Some(flip) = snapshot.gamma_flip {
        assert!(flip.is_finite());
        assert!(
            (low..=high).contains(&flip),
            "gamma flip {flip} outside scenario range"
        );
    }
    let expiry_absolute_sum: f64 = snapshot
        .expiry_strikes
        .iter()
        .map(|item| item.absolute_gamma_1pct)
        .sum();
    approx(expiry_absolute_sum, absolute_sum);
}

#[test]
fn gex_calculation_is_deterministic_and_sign_model_controls_net_and_flip() {
    let chain = synthetic_chain(15);
    let now = UnixMs::new(GEX_NOW_MS);
    let proxy_config = Config::default();
    let first = calculate_gex_at(&chain, &proxy_config, now);
    let second = calculate_gex_at(&chain, &proxy_config, now);
    assert_eq!(first, second);

    let absolute_config = Config {
        sign_model: GexSignModel::AbsoluteGamma,
        ..Config::default()
    };
    let absolute = calculate_gex_at(&chain, &absolute_config, now);
    assert_eq!(absolute.model, GexSignModel::AbsoluteGamma);
    assert_eq!(
        absolute.net_gex_1pct, None,
        "absolute model has no signed net GEX"
    );
    assert_eq!(
        absolute.gamma_flip, None,
        "absolute model has no gamma flip"
    );
    approx(absolute.absolute_gex_1pct, first.absolute_gex_1pct);
    assert!(absolute.scale_p95 > 0.0);
    assert_eq!(absolute.strikes.len(), first.strikes.len());
}

#[test]
fn gex_selection_filters_expired_and_low_open_interest_contracts() {
    let expiration = GEX_NOW_MS + 2 * GEX_DAY_MS;
    let expired = GEX_NOW_MS - GEX_DAY_MS;
    let contracts = vec![
        option_contract(GEX_SPOT, OptionRight::Call, 1_000.0, expiration),
        option_contract(GEX_SPOT, OptionRight::Put, 1_000.0, expiration),
        option_contract(GEX_SPOT, OptionRight::Call, 5_000.0, expired),
        option_contract(GEX_SPOT + 1_000.0, OptionRight::Call, 0.5, expiration),
    ];
    let chain = RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        source_spot: GEX_SPOT,
        contracts: contracts.into(),
        observed_at: UnixMs::new(GEX_NOW_MS),
    };
    let config = Config {
        min_open_interest: 1.0,
        expiry_filter: GexExpiryFilter::NextExpiry,
        scenario_resolution: GexScenarioResolution::Samples128,
        ..Config::default()
    };
    let snapshot = calculate_gex_at(&chain, &config, UnixMs::new(GEX_NOW_MS));

    assert_eq!(
        snapshot.strikes.len(),
        1,
        "expired and low-OI contracts are excluded"
    );
    let strike = &snapshot.strikes[0];
    assert_eq!(strike.strike, GEX_SPOT);
    assert!(strike.call_open_interest > 0.0);
    assert!(strike.put_open_interest > 0.0);
    assert_eq!(snapshot.scenario_curve.len(), 128);

    let empty_config = Config {
        expiry_filter: GexExpiryFilter::OneDay,
        ..config
    };
    let empty = calculate_gex_at(&chain, &empty_config, UnixMs::new(GEX_NOW_MS));
    assert!(empty.strikes.is_empty());
    assert_eq!(empty.net_gex_1pct, Some(0.0));
    assert_eq!(empty.absolute_gex_1pct, 0.0);
    assert_eq!(empty.call_wall, None);
    assert_eq!(empty.put_wall, None);
    assert!(empty.scenario_curve.is_empty());
    assert_eq!(empty.gamma_flip, None);
}

#[test]
fn gex_zones_cluster_adjacent_strikes_and_respect_signs_and_limits() {
    let snapshot = calculate_gex_at(
        &synthetic_chain(31),
        &Config::default(),
        UnixMs::new(GEX_NOW_MS),
    );
    let zones = extract_gex_zones(&snapshot, 0.05, 3, 3);

    assert!(!zones.is_empty(), "synthetic chain must produce zones");
    assert!(
        zones.len() <= 6,
        "max_positive + max_negative is the hard upper bound"
    );

    let mut positive = 0usize;
    let mut negative = 0usize;
    for zone in &zones {
        match zone.sign {
            GexZoneSign::Positive => {
                positive += 1;
                assert!(zone.net_gex_1pct > 0.0);
            }
            GexZoneSign::Negative => {
                negative += 1;
                assert!(zone.net_gex_1pct < 0.0);
            }
        }
        assert!(zone.lower_price <= zone.peak_price && zone.peak_price <= zone.upper_price);
        assert!((0.0..=1.0).contains(&zone.normalized_strength));
        assert_eq!(zone.persistence_score, zone.normalized_strength * 0.5);
        assert!(!zone.bands.is_empty(), "zones keep per-strike bands");
        let mut band_total = 0.0;
        for band in zone.bands.iter() {
            assert!(band.lower_price < band.upper_price);
            assert!(band.strike >= zone.lower_price && band.strike <= zone.upper_price);
            assert!((0.0..=1.0).contains(&band.normalized_strength));
            match zone.sign {
                GexZoneSign::Positive => assert!(band.net_gex_1pct > 0.0),
                GexZoneSign::Negative => assert!(band.net_gex_1pct < 0.0),
            }
            band_total += band.net_gex_1pct;
        }
        approx(zone.net_gex_1pct, band_total);
    }
    assert!(positive >= 1);
    assert!(negative >= 1);

    // Overlap ratio is reflexive and zero for disjoint zones.
    let first = &zones[0];
    approx(zone_overlap_ratio(first, first), 1.0);
    if let Some(other) = zones.iter().find(|zone| {
        zone.sign != first.sign
            && (zone.upper_price < first.lower_price || zone.lower_price > first.upper_price)
    }) {
        approx(zone_overlap_ratio(first, other), 0.0);
    }

    // An empty snapshot yields no zones.
    let mut empty = snapshot.clone();
    empty.strikes = Vec::new().into();
    assert!(extract_gex_zones(&empty, 0.05, 3, 3).is_empty());
}

#[test]
fn gex_regime_and_intrinsic_stress_thresholds() {
    assert_eq!(
        gamma_liquidity_regime(f64::NAN),
        GammaLiquidityRegime::Unavailable
    );
    assert_eq!(
        gamma_liquidity_regime(-0.1),
        GammaLiquidityRegime::Unavailable
    );
    assert_eq!(gamma_liquidity_regime(0.0), GammaLiquidityRegime::LowImpact);
    assert_eq!(gamma_liquidity_regime(0.25), GammaLiquidityRegime::Moderate);
    assert_eq!(gamma_liquidity_regime(0.75), GammaLiquidityRegime::Elevated);
    assert_eq!(
        gamma_liquidity_regime(1.50),
        GammaLiquidityRegime::HighImpact
    );

    assert_eq!(intrinsic_stress_level(f64::NAN), IntrinsicStressLevel::Low);
    assert_eq!(intrinsic_stress_level(0.02), IntrinsicStressLevel::Mild);
    assert_eq!(intrinsic_stress_level(0.05), IntrinsicStressLevel::Elevated);
    assert_eq!(intrinsic_stress_level(0.10), IntrinsicStressLevel::High);

    let gex = absolute_gamma_per_contract_1pct(0.01, 1.0, 100.0).expect("positive inputs");
    approx(gex, 1.0);
    assert_eq!(absolute_gamma_per_contract_1pct(0.01, 0.0, 100.0), None);
    assert_eq!(absolute_gamma_per_contract_1pct(0.01, 1.0, f64::NAN), None);
}

// ---------------------------------------------------------------------------
// Time / tick aggregation and footprint invariants
// ---------------------------------------------------------------------------

fn step_for_tick(power: i8) -> PriceStep {
    PriceStep {
        units: Price::min_tick_units(MinTicksize::new(power)),
    }
}

fn trade(id: Option<u64>, time_ms: u64, is_sell: bool, price: f64, qty: f64) -> Trade {
    Trade {
        id,
        time: UnixMs::new(time_ms),
        is_sell,
        price: Price::from_f64(price),
        qty: Qty::from_f64(qty),
    }
}

fn kline(time_ms: u64, open: f64, high: f64, low: f64, close: f64, buy: f64, sell: f64) -> Kline {
    Kline::new(
        UnixMs::new(time_ms),
        open,
        high,
        low,
        close,
        Volume::BuySell(Qty::from_f64(buy), Qty::from_f64(sell)),
        MinTicksize::new(-1),
    )
}

fn footprint_totals(trades: &KlineTrades) -> (f64, f64, usize, usize) {
    let mut buy = 0.0;
    let mut sell = 0.0;
    let mut buy_trades = 0;
    let mut sell_trades = 0;
    for group in trades.trades.values() {
        buy += group.buy_qty.to_f64();
        sell += group.sell_qty.to_f64();
        buy_trades += group.buy_count;
        sell_trades += group.sell_count;
    }
    (buy, sell, buy_trades, sell_trades)
}

#[test]
fn time_series_ingests_trades_into_footprint_and_deduplicates_ids() {
    let step = step_for_tick(-1); // 0.1
    let klines = vec![
        kline(60_000, 100.0, 101.0, 99.5, 100.5, 10.0, 5.0),
        kline(120_000, 100.5, 101.0, 100.0, 100.8, 7.0, 3.0),
    ];
    let mut series = TimeSeries::<KlineDataPoint>::new(Timeframe::M1, step, &klines);
    assert_eq!(
        series.timerange(),
        (UnixMs::new(60_000), UnixMs::new(120_000))
    );
    assert_eq!(series.datapoints.len(), 2);

    let trades = vec![
        trade(Some(1), 65_000, false, 100.04, 2.0), // bin 100.0
        trade(Some(2), 66_000, true, 100.06, 1.0),  // bin 100.1
        trade(Some(3), 67_000, false, 100.04, 3.0), // bin 100.0
        trade(Some(1), 68_000, false, 100.04, 9.0), // duplicate id: ignored
        trade(None, 69_000, false, 100.04, 0.5),    // no id: accepted
        trade(Some(4), 70_000, false, 0.0, 5.0),    // zero price: ignored
        trade(Some(5), 70_500, true, 100.06, 4.0),  // bin 100.1
    ];
    series.insert_trades_or_create_bucket(&trades);

    let bucket = series.datapoints.get(&UnixMs::new(60_000)).unwrap();
    assert_eq!(
        bucket.kline, klines[0],
        "exchange kline is not rewritten by trade ingestion"
    );
    assert_eq!(
        bucket.trade_sequence.len(),
        5,
        "duplicate id and zero price are filtered"
    );
    assert_eq!(bucket.trade_ids.len(), 4);
    assert_eq!(bucket.trade_coverage, TradeCoverage::Partial);
    let (buy, sell, buy_trades, sell_trades) = footprint_totals(&bucket.footprint);
    approx(buy, 5.5);
    approx(sell, 5.0);
    assert_eq!(buy_trades, 3);
    assert_eq!(sell_trades, 2);
    assert_eq!(bucket.poc_price(), Some(Price::from_f64(100.0)));
    approx(bucket.volume_delta().to_f64(), 5.0);
    assert_eq!(bucket.first_trade_time(), Some(UnixMs::new(65_000)));
    assert_eq!(bucket.last_trade_time(), Some(UnixMs::new(70_500)));
    assert_eq!(bucket.footprint.trades.len(), 2);

    // Trades in an unknown bucket create a new datapoint for the trade bucket.
    let new_trade = trade(Some(10), 180_000, false, 100.04, 1.0);
    series.insert_trades_or_create_bucket(&[new_trade]);
    assert_eq!(series.datapoints.len(), 3);
    let created = series.datapoints.get(&UnixMs::new(180_000)).unwrap();
    assert_eq!(created.kline.time, UnixMs::new(180_000));
    assert_eq!(created.kline.open, Price::from_f64(100.04));
    assert_eq!(created.kline.high, Price::from_f64(100.04));
    assert_eq!(created.kline.low, Price::from_f64(100.04));
    assert_eq!(created.kline.close, Price::from_f64(100.04));
    assert_eq!(created.kline.volume, Volume::empty_buy_sell());
    assert_eq!(created.trade_sequence.len(), 1);

    // A later trade in the created bucket updates the footprint, not the candle.
    let later = trade(Some(11), 190_000, true, 101.2, 2.0);
    series.insert_trades_or_create_bucket(&[later]);
    let created = series.datapoints.get(&UnixMs::new(180_000)).unwrap();
    assert_eq!(
        created.kline.high,
        Price::from_f64(100.04),
        "a bucket created from trades keeps the first trade price in its kline"
    );
    assert_eq!(created.kline.close, Price::from_f64(100.04));
    assert_eq!(created.trade_sequence.len(), 2);
    let (_, sell, _, _) = footprint_totals(&created.footprint);
    approx(sell, 2.0);

    // insert_trades_existing_buckets ignores unknown buckets entirely.
    let before = series.datapoints.len();
    series.insert_trades_existing_buckets(&[trade(Some(12), 240_000, false, 100.0, 1.0)]);
    assert_eq!(series.datapoints.len(), before);
}

#[test]
fn time_series_latest_helpers_and_integrity_check() {
    let step = step_for_tick(-1);
    let klines = vec![
        kline(60_000, 100.0, 100.5, 99.5, 100.0, 1.0, 1.0),
        kline(120_000, 100.0, 100.5, 99.5, 100.2, 1.0, 1.0),
        kline(180_000, 100.2, 100.9, 100.0, 100.8, 1.0, 1.0),
    ];
    let series = TimeSeries::<KlineDataPoint>::new(Timeframe::M1, step, &klines);

    assert_eq!(series.latest_timestamp(), Some(UnixMs::new(180_000)));
    assert_eq!(series.latest_kline(), Some(&klines[2]));
    assert_eq!(series.base_price(), klines[2].close);
    assert_eq!(
        series.price_scale(3),
        (Price::from_f64(100.9), Price::from_f64(99.5))
    );
    assert_eq!(
        series.min_max_price_in_range_prices(UnixMs::new(60_000), UnixMs::new(180_000)),
        Some((Price::from_f64(99.5), Price::from_f64(100.9)))
    );
    assert!(
        series
            .check_kline_integrity(UnixMs::new(60_000), UnixMs::new(180_000))
            .is_none()
    );

    let mut gapped = TimeSeries::<KlineDataPoint>::new(Timeframe::M1, step, &klines);
    gapped.datapoints.remove(&UnixMs::new(120_000));
    assert_eq!(
        gapped.check_kline_integrity(UnixMs::new(60_000), UnixMs::new(180_000)),
        Some(vec![UnixMs::new(120_000)])
    );

    let volume_data = series.volume_data();
    let total: f64 = volume_data
        .values()
        .map(|volume| volume.total().to_f64())
        .sum();
    approx(total, 6.0);
}

#[test]
fn tick_aggregation_groups_trades_and_updates_kline_ohlcv() {
    let step = step_for_tick(-1); // 0.1
    let trades = vec![
        trade(None, 1_000, false, 100.0, 1.0),
        trade(None, 1_100, true, 99.8, 2.0),
        trade(None, 1_200, false, 100.4, 0.5),
        trade(None, 1_300, true, 99.9, 1.5),
        trade(None, 1_400, false, 100.2, 2.0),
        trade(None, 1_500, false, 100.6, 3.0),
        trade(None, 1_600, true, 100.1, 4.0),
    ];
    let mut aggr = TickAggr::new(TickCount(3), step, &trades);

    assert_eq!(aggr.tick_size, step);
    assert_eq!(aggr.datapoints.len(), 3);
    assert_eq!(
        aggr.datapoints
            .iter()
            .map(|dp| dp.tick_count)
            .collect::<Vec<_>>(),
        vec![3, 3, 1]
    );
    let first = &aggr.datapoints[0];
    assert!(first.is_full(TickCount(3)));
    assert_eq!(first.kline.time, UnixMs::new(1_000));
    assert_eq!(first.kline.open, Price::from_f64(100.0));
    assert_eq!(first.kline.high, Price::from_f64(100.4));
    assert_eq!(first.kline.low, Price::from_f64(99.8));
    assert_eq!(first.kline.close, Price::from_f64(100.4));
    approx(first.kline.volume.total().to_f64(), 3.5);
    approx(first.kline.volume.buy_qty_or_zero().to_f64(), 1.5);
    approx(first.kline.volume.sell_qty_or_zero().to_f64(), 2.0);
    approx(first.volume_delta().to_f64(), -0.5);
    assert!(first.is_directional());
    assert!(!aggr.datapoints[2].is_full(TickCount(3)));

    let (latest, index) = aggr.latest_dp().expect("latest datapoint");
    assert_eq!(index, 2);
    assert_eq!(latest.kline.open, Price::from_f64(100.1));
    assert_eq!(latest.kline.close, Price::from_f64(100.1));
    approx(latest.kline.volume.total().to_f64(), 4.0);
    approx(latest.volume_delta().to_f64(), -4.0);

    let total_trades: f64 = aggr
        .datapoints
        .iter()
        .map(|dp| dp.kline.volume.total().to_f64())
        .sum();
    approx(total_trades, 14.0);

    let volume_by_index: BTreeMap<u64, Volume> = aggr.volume_data();
    assert_eq!(volume_by_index.len(), 3);
    approx(volume_by_index[&0].total().to_f64(), 3.5);

    // Continuing the stream fills the open datapoint, then opens another one.
    aggr.insert_trades(&[
        trade(None, 1_700, false, 100.8, 1.0),
        trade(None, 1_800, true, 100.7, 1.0),
        trade(None, 1_900, false, 100.9, 1.0),
    ]);
    assert_eq!(aggr.datapoints.len(), 4);
    assert_eq!(aggr.datapoints[2].tick_count, 3);
    assert_eq!(aggr.datapoints[2].kline.close, Price::from_f64(100.7));
    assert_eq!(aggr.datapoints[3].tick_count, 1);
    assert_eq!(aggr.datapoints[3].kline.open, Price::from_f64(100.9));

    // Changing the tick size rebuilds every datapoint from the raw trades.
    let mut rebuilt = TickAggr::new(TickCount(3), step, &trades);
    rebuilt.change_tick_size(step_for_tick(-2), &trades);
    assert_eq!(rebuilt.tick_size, step_for_tick(-2));
    assert_eq!(rebuilt.datapoints.len(), 3);
    assert_eq!(rebuilt.datapoints[0].kline.high, Price::from_f64(100.4));
}

#[test]
fn footprint_bins_round_to_nearest_step_and_poc_uses_total_volume() {
    let step = step_for_tick(-1); // 0.1
    let mut trades = KlineTrades::new();
    trades.add_trade_to_nearest_bin(&trade(None, 1_000, false, 100.04, 1.0), step); // -> 100.0
    trades.add_trade_to_nearest_bin(&trade(None, 1_100, true, 100.06, 2.0), step); // -> 100.1
    trades.add_trade_to_nearest_bin(&trade(None, 1_200, false, 100.14, 4.0), step); // -> 100.1
    trades.add_trade_to_nearest_bin(&trade(None, 1_300, true, 99.96, 0.5), step); // -> 100.0

    assert_eq!(trades.trades.len(), 2);
    let bin_low = trades
        .trades
        .get(&Price::from_f64(100.0))
        .expect("100.0 bin");
    approx(bin_low.buy_qty.to_f64(), 1.0);
    approx(bin_low.sell_qty.to_f64(), 0.5);
    assert_eq!(bin_low.buy_count, 1);
    assert_eq!(bin_low.sell_count, 1);
    assert_eq!(bin_low.first_time, UnixMs::new(1_000));
    assert_eq!(bin_low.last_time, UnixMs::new(1_300));
    approx(bin_low.total_qty().to_f64(), 1.5);
    approx(bin_low.delta_qty().to_f64(), 0.5);

    let bin_high = trades
        .trades
        .get(&Price::from_f64(100.1))
        .expect("100.1 bin");
    approx(bin_high.buy_qty.to_f64(), 4.0);
    approx(bin_high.sell_qty.to_f64(), 2.0);
    approx(bin_high.total_qty().to_f64(), 6.0);
    approx(bin_high.delta_qty().to_f64(), 2.0);

    assert_eq!(trades.first_trade_t(), Some(UnixMs::new(1_000)));
    assert_eq!(trades.last_trade_t(), Some(UnixMs::new(1_300)));
    assert_eq!(trades.poc_price(), None, "POC is only set by calculate_poc");

    trades.calculate_poc();
    let poc = trades.poc.expect("POC after calculation");
    assert_eq!(poc.price, Price::from_f64(100.1));
    approx(poc.volume.to_f64(), 6.0);
    assert_eq!(trades.poc_price(), Some(Price::from_f64(100.1)));

    let lowest = Price::from_f64(99.9);
    let highest = Price::from_f64(100.2);
    approx(
        trades
            .max_cluster_qty(ClusterKind::BidAsk, highest, lowest)
            .to_f64(),
        4.0,
    );
    approx(
        trades
            .max_cluster_qty(ClusterKind::DeltaProfile, highest, lowest)
            .to_f64(),
        2.0,
    );
    approx(
        trades
            .max_cluster_qty(ClusterKind::VolumeProfile, highest, lowest)
            .to_f64(),
        6.0,
    );
    approx(
        trades.max_cluster_qty_all(ClusterKind::BidAsk).to_f64(),
        4.0,
    );

    trades.clear();
    assert!(trades.trades.is_empty());
    assert_eq!(trades.poc_price(), None);
}
