use exchange::UnixMs;
use exchange::options::{OptionRight, RawOptionChainSnapshot, RawOptionContractSnapshot};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Ordering;
use std::f64::consts::PI;

use super::config::{
    Config, DEFAULT_FLIP_RANGE_PERCENT, FLIP_BISECTION_STEPS, FLIP_SCAN_STEPS, GexExpiryFilter,
    GexGammaProvenance, GexGammaSource, GexSignModel, MAX_VOLATILITY, MILLIS_PER_DAY,
    MILLIS_PER_YEAR, MIN_DENOMINATOR, NATIVE_GAMMA_MAX_AGE_MS,
};
use super::metrics::{calculate_gamma_vega, calculate_intrinsic_stress};
use super::types::{GexExpiryStrike, GexScenarioPoint, GexSnapshot, GexStrike};
use super::zones::gex_percentile_95;

#[derive(Default)]
struct StrikeAccumulator {
    strike: f64,
    call_gex: f64,
    put_gex_abs: f64,
    absolute: f64,
    call_oi: f64,
    put_oi: f64,
    expirations: FxHashSet<UnixMs>,
    native_gamma_count: usize,
    derived_gamma_count: usize,
}

pub fn normal_pdf(value: f64) -> Option<f64> {
    value
        .is_finite()
        .then(|| (-0.5 * value * value).exp() / (2.0 * PI).sqrt())
        .filter(|result| result.is_finite())
}

pub fn black_scholes_gamma(
    spot: f64,
    strike: f64,
    years_to_expiry: f64,
    interest_rate: f64,
    volatility: f64,
) -> Option<f64> {
    if ![spot, strike, years_to_expiry, interest_rate, volatility]
        .iter()
        .all(|value| value.is_finite())
        || spot <= 0.0
        || strike <= 0.0
        || years_to_expiry <= 0.0
        || volatility <= 0.0
        || volatility > MAX_VOLATILITY
    {
        return None;
    }
    let sqrt_time = years_to_expiry.sqrt();
    let denominator = volatility * sqrt_time;
    if denominator <= MIN_DENOMINATOR {
        return None;
    }
    let d1 = ((spot / strike).ln()
        + (interest_rate + 0.5 * volatility * volatility) * years_to_expiry)
        / denominator;
    let gamma_denominator = spot * denominator;
    if gamma_denominator <= MIN_DENOMINATOR {
        return None;
    }
    let gamma = normal_pdf(d1)? / gamma_denominator;
    (gamma.is_finite() && gamma >= 0.0).then_some(gamma)
}

pub fn black_scholes_vega(
    spot: f64,
    strike: f64,
    years_to_expiry: f64,
    interest_rate: f64,
    volatility: f64,
) -> Option<f64> {
    if ![spot, strike, years_to_expiry, interest_rate, volatility]
        .iter()
        .all(|value| value.is_finite())
        || spot <= 0.0
        || strike <= 0.0
        || years_to_expiry <= 0.0
        || volatility <= 0.0
        || volatility > MAX_VOLATILITY
    {
        return None;
    }
    let sqrt_time = years_to_expiry.sqrt();
    let denominator = volatility * sqrt_time;
    if denominator <= MIN_DENOMINATOR {
        return None;
    }
    let d1 = ((spot / strike).ln()
        + (interest_rate + 0.5 * volatility * volatility) * years_to_expiry)
        / denominator;
    let vega = spot * normal_pdf(d1)? * sqrt_time;
    (vega.is_finite() && vega >= 0.0).then_some(vega)
}

pub fn years_to_expiry(expiration: UnixMs, now: UnixMs) -> Option<f64> {
    expiration
        .as_u64()
        .checked_sub(now.as_u64())
        .map(|millis| millis as f64 / MILLIS_PER_YEAR)
        .filter(|years| years.is_finite() && *years > 0.0)
}

pub fn iv_percent_to_decimal(iv_percent: f64) -> Option<f64> {
    let volatility = iv_percent / 100.0;
    (iv_percent.is_finite() && volatility > 0.0 && volatility <= MAX_VOLATILITY)
        .then_some(volatility)
}

pub fn calculate_gex(chain: &RawOptionChainSnapshot, config: &Config) -> GexSnapshot {
    calculate_gex_at(chain, config, UnixMs::now())
}

pub fn calculate_gex_at(
    chain: &RawOptionChainSnapshot,
    config: &Config,
    calculated_at: UnixMs,
) -> GexSnapshot {
    let selected = select_contracts(
        chain,
        config.expiry_filter,
        config.min_open_interest,
        calculated_at,
    );
    let mut by_strike: FxHashMap<u64, StrikeAccumulator> = FxHashMap::default();
    let mut by_expiry_strike: FxHashMap<(UnixMs, u64), StrikeAccumulator> = FxHashMap::default();

    for contract in selected.iter().copied() {
        let oi = contract.market.open_interest_underlying;
        let Some((gex, provenance)) = current_contract_gex(
            contract,
            chain.source_spot,
            calculated_at,
            config.gamma_source,
        ) else {
            continue;
        };
        if gex < config.min_absolute_gex {
            continue;
        }
        let entry = by_strike
            .entry(contract.instrument.strike.to_bits())
            .or_insert_with(|| StrikeAccumulator {
                strike: contract.instrument.strike,
                ..StrikeAccumulator::default()
            });
        entry.absolute += gex;
        match provenance {
            GexGammaProvenance::Native => entry.native_gamma_count += 1,
            GexGammaProvenance::Derived => entry.derived_gamma_count += 1,
            GexGammaProvenance::Mixed => {}
        }
        entry
            .expirations
            .insert(contract.instrument.expiration_timestamp);
        match contract.instrument.right {
            OptionRight::Call => {
                entry.call_gex += gex;
                entry.call_oi += oi;
            }
            OptionRight::Put => {
                entry.put_gex_abs += gex;
                entry.put_oi += oi;
            }
        }
        let expiry_entry = by_expiry_strike
            .entry((
                contract.instrument.expiration_timestamp,
                contract.instrument.strike.to_bits(),
            ))
            .or_insert_with(|| StrikeAccumulator {
                strike: contract.instrument.strike,
                ..StrikeAccumulator::default()
            });
        expiry_entry.absolute += gex;
        match provenance {
            GexGammaProvenance::Native => expiry_entry.native_gamma_count += 1,
            GexGammaProvenance::Derived => expiry_entry.derived_gamma_count += 1,
            GexGammaProvenance::Mixed => {}
        }
        match contract.instrument.right {
            OptionRight::Call => {
                expiry_entry.call_gex += gex;
                expiry_entry.call_oi += oi;
            }
            OptionRight::Put => {
                expiry_entry.put_gex_abs += gex;
                expiry_entry.put_oi += oi;
            }
        }
    }

    let mut strikes = by_strike
        .into_values()
        .map(|entry| {
            let net = entry.call_gex - entry.put_gex_abs;
            GexStrike {
                strike: entry.strike,
                call_gex_1pct: entry.call_gex,
                put_gex_1pct: -entry.put_gex_abs,
                net_gex_1pct: net,
                absolute_gamma_1pct: entry.absolute,
                call_open_interest: entry.call_oi,
                put_open_interest: entry.put_oi,
                expiration_count: entry.expirations.len(),
                gamma_provenance: gamma_provenance(
                    entry.native_gamma_count,
                    entry.derived_gamma_count,
                ),
            }
        })
        .collect::<Vec<_>>();
    strikes.sort_by(|a, b| a.strike.partial_cmp(&b.strike).unwrap_or(Ordering::Equal));
    let mut expiry_strikes = by_expiry_strike
        .into_iter()
        .map(|((expiration, _), entry)| GexExpiryStrike {
            expiration,
            strike: entry.strike,
            call_gex_1pct: entry.call_gex,
            put_gex_1pct: -entry.put_gex_abs,
            net_gex_1pct: entry.call_gex - entry.put_gex_abs,
            absolute_gamma_1pct: entry.absolute,
            call_open_interest: entry.call_oi,
            put_open_interest: entry.put_oi,
            gamma_provenance: gamma_provenance(entry.native_gamma_count, entry.derived_gamma_count),
        })
        .collect::<Vec<_>>();
    expiry_strikes.sort_by(|a, b| {
        a.strike
            .total_cmp(&b.strike)
            .then_with(|| a.expiration.cmp(&b.expiration))
    });

    let absolute_gex_1pct = strikes
        .iter()
        .map(|strike| strike.absolute_gamma_1pct)
        .sum();
    let proxy_net = strikes.iter().map(|strike| strike.net_gex_1pct).sum();
    let call_wall = strikes
        .iter()
        .max_by(|a, b| {
            a.call_gex_1pct
                .partial_cmp(&b.call_gex_1pct)
                .unwrap_or(Ordering::Equal)
        })
        .filter(|strike| strike.call_gex_1pct > 0.0)
        .map(|strike| strike.strike);
    let put_wall = strikes
        .iter()
        .max_by(|a, b| {
            a.put_gex_1pct
                .abs()
                .partial_cmp(&b.put_gex_1pct.abs())
                .unwrap_or(Ordering::Equal)
        })
        .filter(|strike| strike.put_gex_1pct < 0.0)
        .map(|strike| strike.strike);
    let compute_flip = config.sign_model == GexSignModel::CallPutOiProxy;
    let (scenario_curve, proxy_flip) = build_scenario_curve(
        &selected,
        chain.source_spot,
        calculated_at,
        config.price_range_percent,
        config.scenario_resolution.samples(),
        compute_flip,
    );
    let gamma_flip = (config.sign_model == GexSignModel::CallPutOiProxy)
        .then_some(proxy_flip)
        .flatten();
    let native_count = strikes
        .iter()
        .filter(|strike| strike.gamma_provenance == GexGammaProvenance::Native)
        .count();
    let derived_count = strikes
        .iter()
        .filter(|strike| strike.gamma_provenance == GexGammaProvenance::Derived)
        .count();
    let mixed_count = strikes.len().saturating_sub(native_count + derived_count);
    let scale_p95 = gex_percentile_95(strikes.iter().map(|strike| {
        if config.sign_model == GexSignModel::AbsoluteGamma {
            strike.absolute_gamma_1pct
        } else {
            strike.net_gex_1pct
        }
    }))
    .unwrap_or(0.0);
    let intrinsic_stress = calculate_intrinsic_stress(&selected, chain.source_spot);
    let gamma_vega = calculate_gamma_vega(
        &selected,
        chain.source_spot,
        calculated_at,
        absolute_gex_1pct,
    );

    GexSnapshot {
        provider: chain.provider,
        underlying: chain.underlying,
        model: config.sign_model,
        expiry_filter: config.expiry_filter,
        gamma_source: config.gamma_source,
        gamma_provenance: if mixed_count > 0 || (native_count > 0 && derived_count > 0) {
            GexGammaProvenance::Mixed
        } else {
            gamma_provenance(native_count, derived_count)
        },
        source_spot: chain.source_spot,
        observed_at: chain.observed_at,
        calculated_at,
        net_gex_1pct: (config.sign_model == GexSignModel::CallPutOiProxy).then_some(proxy_net),
        absolute_gex_1pct,
        call_wall,
        put_wall,
        gamma_flip,
        intrinsic_stress,
        gamma_vega,
        strikes: strikes.into(),
        expiry_strikes: expiry_strikes.into(),
        scenario_curve: scenario_curve.into(),
        scale_p95,
        proxy: None,
    }
}

pub(super) fn select_contracts(
    chain: &RawOptionChainSnapshot,
    filter: GexExpiryFilter,
    min_open_interest: f64,
    now: UnixMs,
) -> Vec<&RawOptionContractSnapshot> {
    let next_expiry = chain
        .contracts
        .iter()
        .filter(|contract| contract.instrument.expiration_timestamp > now)
        .map(|contract| contract.instrument.expiration_timestamp)
        .min();
    let max_expiry = match filter {
        GexExpiryFilter::OneDay => Some(now.saturating_add(MILLIS_PER_DAY)),
        GexExpiryFilter::TwoDays => Some(now.saturating_add(2 * MILLIS_PER_DAY)),
        GexExpiryFilter::ThreeDays => Some(now.saturating_add(3 * MILLIS_PER_DAY)),
        GexExpiryFilter::SevenDays => Some(now.saturating_add(7 * MILLIS_PER_DAY)),
        GexExpiryFilter::ThirtyDays => Some(now.saturating_add(30 * MILLIS_PER_DAY)),
        GexExpiryFilter::NextExpiry | GexExpiryFilter::All => None,
    };
    chain
        .contracts
        .iter()
        .filter(|contract| {
            let expiration = contract.instrument.expiration_timestamp;
            let oi = contract.market.open_interest_underlying;
            if expiration <= now
                || !contract.instrument.strike.is_finite()
                || contract.instrument.strike <= 0.0
                || !oi.is_finite()
                || oi < 0.0
                || oi < min_open_interest.max(0.0)
            {
                return false;
            }
            match filter {
                GexExpiryFilter::NextExpiry => Some(expiration) == next_expiry,
                GexExpiryFilter::All => true,
                _ => max_expiry.is_some_and(|limit| expiration <= limit),
            }
        })
        .collect()
}

pub(super) fn contract_gex(
    contract: &RawOptionContractSnapshot,
    spot: f64,
    calculated_at: UnixMs,
) -> Option<f64> {
    let years = years_to_expiry(contract.instrument.expiration_timestamp, calculated_at)?;
    let volatility = iv_percent_to_decimal(contract.market.mark_iv_percent)?;
    let gamma = black_scholes_gamma(
        spot,
        contract.instrument.strike,
        years,
        contract.market.interest_rate,
        volatility,
    )?;
    // Keep contract metadata explicit in the exposure formula. This also makes
    // the calculation valid for providers whose OI unit is not one underlying.
    let gex = gamma
        * contract.market.open_interest_underlying
        * contract.instrument.contract_size
        * spot
        * spot
        * 0.01;
    (gex.is_finite() && gex >= 0.0).then_some(gex)
}

pub(super) fn current_contract_gex(
    contract: &RawOptionContractSnapshot,
    spot: f64,
    calculated_at: UnixMs,
    source: GexGammaSource,
) -> Option<(f64, GexGammaProvenance)> {
    if source == GexGammaSource::ProviderNativePreferred
        && let (Some(gamma), Some(observed_at)) = (
            contract.market.native_gamma,
            contract.market.native_gamma_observed_at,
        )
        && gamma.is_finite()
        && gamma >= 0.0
        && calculated_at.saturating_diff(observed_at) <= NATIVE_GAMMA_MAX_AGE_MS
    {
        let gex = gamma
            * contract.market.open_interest_underlying
            * contract.instrument.contract_size
            * spot
            * spot
            * 0.01;
        if gex.is_finite() && gex >= 0.0 {
            return Some((gex, GexGammaProvenance::Native));
        }
    }
    contract_gex(contract, spot, calculated_at).map(|gex| (gex, GexGammaProvenance::Derived))
}

/// Absolute gamma exposure of one contract for a one-percent spot move.
///
/// # Examples
///
/// ```
/// use flowsurface_data::chart::gex::absolute_gamma_per_contract_1pct;
///
/// let gex = absolute_gamma_per_contract_1pct(0.01, 1.0, 100.0).unwrap();
/// assert!((gex - 1.0).abs() < 1e-12);
/// assert_eq!(absolute_gamma_per_contract_1pct(0.01, 0.0, 100.0), None);
/// ```
pub fn absolute_gamma_per_contract_1pct(gamma: f64, contract_size: f64, spot: f64) -> Option<f64> {
    if ![gamma, contract_size, spot]
        .iter()
        .all(|value| value.is_finite())
        || contract_size <= 0.0
        || spot <= 0.0
    {
        return None;
    }
    let value = gamma.abs() * contract_size * spot * spot * 0.01;
    (value.is_finite() && value >= 0.0).then_some(value)
}

/// Computes contract GEX and vega from a single Black-Scholes pass.
///
/// Returns `None` when either value is invalid, matching the separate
/// `contract_gex`/`black_scholes_vega` validation rules.
pub(super) fn contract_gamma_and_vega(
    contract: &RawOptionContractSnapshot,
    spot: f64,
    calculated_at: UnixMs,
) -> Option<(f64, f64)> {
    let years = years_to_expiry(contract.instrument.expiration_timestamp, calculated_at)?;
    let volatility = iv_percent_to_decimal(contract.market.mark_iv_percent)?;
    let strike = contract.instrument.strike;
    let rate = contract.market.interest_rate;
    if ![spot, strike, years, rate, volatility]
        .iter()
        .all(|value| value.is_finite())
        || spot <= 0.0
        || strike <= 0.0
        || years <= 0.0
        || volatility <= 0.0
        || volatility > MAX_VOLATILITY
    {
        return None;
    }
    let sqrt_time = years.sqrt();
    let denominator = volatility * sqrt_time;
    if denominator <= MIN_DENOMINATOR {
        return None;
    }
    let d1 = ((spot / strike).ln() + (rate + 0.5 * volatility * volatility) * years) / denominator;
    let pdf = normal_pdf(d1)?;
    let vega = spot * pdf * sqrt_time;
    if !vega.is_finite() || vega < 0.0 {
        return None;
    }
    let gamma_denominator = spot * denominator;
    if gamma_denominator <= MIN_DENOMINATOR {
        return None;
    }
    let gamma = pdf / gamma_denominator;
    if !gamma.is_finite() || gamma < 0.0 {
        return None;
    }
    let gex = gamma
        * contract.market.open_interest_underlying
        * contract.instrument.contract_size
        * spot
        * spot
        * 0.01;
    (gex.is_finite() && gex >= 0.0).then_some((gex, vega))
}

pub(super) fn current_contract_gamma(
    contract: &RawOptionContractSnapshot,
    spot: f64,
    observed_at: UnixMs,
    source: GexGammaSource,
) -> Option<f64> {
    if source == GexGammaSource::ProviderNativePreferred
        && let (Some(gamma), Some(gamma_at)) = (
            contract.market.native_gamma,
            contract.market.native_gamma_observed_at,
        )
        && gamma.is_finite()
        && observed_at.saturating_diff(gamma_at) <= NATIVE_GAMMA_MAX_AGE_MS
    {
        return Some(gamma.abs());
    }
    let years = years_to_expiry(contract.instrument.expiration_timestamp, observed_at)?;
    let volatility = iv_percent_to_decimal(contract.market.mark_iv_percent)?;
    black_scholes_gamma(
        spot,
        contract.instrument.strike,
        years,
        contract.market.interest_rate,
        volatility,
    )
}

pub(super) fn gamma_provenance(native: usize, derived: usize) -> GexGammaProvenance {
    match (native > 0, derived > 0) {
        (true, false) => GexGammaProvenance::Native,
        (false, true) | (false, false) => GexGammaProvenance::Derived,
        (true, true) => GexGammaProvenance::Mixed,
    }
}

#[cfg(test)]
pub(super) fn proxy_total_at_price(
    contracts: &[&RawOptionContractSnapshot],
    price: f64,
    now: UnixMs,
) -> Option<f64> {
    if !price.is_finite() || price <= 0.0 {
        return None;
    }
    let prepared = prepare_scenario_contracts(contracts, now);
    let ln_price = price.ln();
    if !ln_price.is_finite() {
        return None;
    }
    scenario_totals_at_price(&prepared, price, ln_price).map(|(net, _)| net)
}

struct ScenarioContract {
    ln_strike: f64,
    right: OptionRight,
    open_interest: f64,
    contract_size: f64,
    denominator: f64,
    drift: f64,
}

fn prepare_scenario_contracts(
    contracts: &[&RawOptionContractSnapshot],
    now: UnixMs,
) -> Vec<ScenarioContract> {
    contracts
        .iter()
        .filter_map(|contract| {
            let strike = contract.instrument.strike;
            let years = years_to_expiry(contract.instrument.expiration_timestamp, now)?;
            let volatility = iv_percent_to_decimal(contract.market.mark_iv_percent)?;
            let rate = contract.market.interest_rate;
            if !strike.is_finite() || strike <= 0.0 || !rate.is_finite() {
                return None;
            }
            let sqrt_time = years.sqrt();
            let denominator = volatility * sqrt_time;
            if denominator <= MIN_DENOMINATOR {
                return None;
            }
            let drift = (rate + 0.5 * volatility * volatility) * years;
            let ln_strike = strike.ln();
            if !drift.is_finite() || !ln_strike.is_finite() {
                return None;
            }
            Some(ScenarioContract {
                ln_strike,
                right: contract.instrument.right,
                open_interest: contract.market.open_interest_underlying,
                contract_size: contract.instrument.contract_size,
                denominator,
                drift,
            })
        })
        .collect()
}

fn scenario_totals_at_price(
    contracts: &[ScenarioContract],
    price: f64,
    ln_price: f64,
) -> Option<(f64, f64)> {
    if !price.is_finite() || price <= 0.0 || !ln_price.is_finite() {
        return None;
    }
    let mut net = 0.0;
    let mut absolute = 0.0;
    let mut valid = 0usize;
    let sqrt_two_pi = (2.0 * PI).sqrt();
    for contract in contracts {
        let gamma_denominator = price * contract.denominator;
        if gamma_denominator <= MIN_DENOMINATOR {
            continue;
        }
        let d1 = (ln_price - contract.ln_strike + contract.drift) / contract.denominator;
        if !d1.is_finite() {
            continue;
        }
        let pdf = (-0.5 * d1 * d1).exp() / sqrt_two_pi;
        if !pdf.is_finite() {
            continue;
        }
        let gamma = pdf / gamma_denominator;
        if !gamma.is_finite() || gamma < 0.0 {
            continue;
        }
        let gex = gamma * contract.open_interest * contract.contract_size * price * price * 0.01;
        if !gex.is_finite() || gex < 0.0 {
            continue;
        }
        net += match contract.right {
            OptionRight::Call => gex,
            OptionRight::Put => -gex,
        };
        absolute += gex;
        valid += 1;
    }
    (valid > 0 && net.is_finite() && absolute.is_finite()).then_some((net, absolute))
}

fn build_scenario_curve(
    contracts: &[&RawOptionContractSnapshot],
    spot: f64,
    now: UnixMs,
    range_percent: f64,
    point_count: usize,
    compute_flip: bool,
) -> (Vec<GexScenarioPoint>, Option<f64>) {
    if contracts.is_empty() || !spot.is_finite() || spot <= 0.0 || point_count < 2 {
        return (Vec::new(), None);
    }
    let prepared = prepare_scenario_contracts(contracts, now);
    if prepared.is_empty() {
        return (Vec::new(), None);
    }
    let fraction = (range_percent.max(DEFAULT_FLIP_RANGE_PERCENT) / 100.0).min(0.95);
    let low = spot * (1.0 - fraction);
    let high = spot * (1.0 + fraction);
    let step = (high - low) / (point_count - 1) as f64;
    let curve = (0..point_count)
        .filter_map(|index| {
            let price = low + step * index as f64;
            let ln_price = price.ln();
            let (net_gex_1pct, absolute_gex_1pct) =
                scenario_totals_at_price(&prepared, price, ln_price)?;
            Some(GexScenarioPoint {
                price,
                net_gex_1pct,
                absolute_gex_1pct,
            })
        })
        .collect::<Vec<_>>();
    let gamma_flip = compute_flip
        .then(|| gamma_flip_from_curve(&curve, &prepared, spot))
        .flatten();
    (curve, gamma_flip)
}

fn gamma_flip_from_curve(
    curve: &[GexScenarioPoint],
    contracts: &[ScenarioContract],
    spot: f64,
) -> Option<f64> {
    let mut crossings = Vec::new();
    for pair in curve.windows(2) {
        let left = &pair[0];
        let right = &pair[1];
        if left.net_gex_1pct == 0.0 {
            crossings.push(left.price);
        } else if left.net_gex_1pct.signum() != right.net_gex_1pct.signum() {
            let (mut a, mut b, mut fa) = (left.price, right.price, left.net_gex_1pct);
            for _ in 0..FLIP_BISECTION_STEPS {
                let midpoint = (a + b) * 0.5;
                let Some(fm) = scenario_totals_at_price(contracts, midpoint, midpoint.ln())
                    .map(|(net, _)| net)
                else {
                    break;
                };
                if fm.abs() <= 1.0e-9 {
                    a = midpoint;
                    b = midpoint;
                    break;
                }
                if fa.signum() == fm.signum() {
                    a = midpoint;
                    fa = fm;
                } else {
                    b = midpoint;
                }
            }
            crossings.push((a + b) * 0.5);
        }
    }
    crossings
        .into_iter()
        .min_by(|a, b| (a - spot).abs().total_cmp(&(b - spot).abs()))
}

pub fn find_gamma_flip(
    contracts: &[&RawOptionContractSnapshot],
    spot: f64,
    now: UnixMs,
    range_percent: f64,
) -> Option<f64> {
    build_scenario_curve(
        contracts,
        spot,
        now,
        range_percent,
        FLIP_SCAN_STEPS + 1,
        true,
    )
    .1
}
