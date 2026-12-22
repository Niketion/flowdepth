use exchange::options::{OptionRight, RawOptionContractSnapshot};
use exchange::{TickerInfo, UnixMs};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use super::calc::{black_scholes_vega, contract_gex, iv_percent_to_decimal, years_to_expiry};
use super::config::MIN_DENOMINATOR;

pub const INTRINSIC_STRESS_MILD_RATIO: f64 = 0.02;
pub const INTRINSIC_STRESS_ELEVATED_RATIO: f64 = 0.05;
pub const INTRINSIC_STRESS_HIGH_RATIO: f64 = 0.10;
pub const GAMMA_VEGA_BALANCED_LOW: f64 = 0.80;
pub const GAMMA_VEGA_BALANCED_HIGH: f64 = 1.25;
pub const GAMMA_LIQUIDITY_MODERATE_RATIO: f64 = 0.25;
pub const GAMMA_LIQUIDITY_ELEVATED_RATIO: f64 = 0.75;
pub const GAMMA_LIQUIDITY_HIGH_RATIO: f64 = 1.50;
pub const GEX_PROXY_BALANCED_SHARE: f64 = 0.05;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum IntrinsicStressLevel {
    Low,
    #[default]
    Mild,
    Elevated,
    High,
}

impl std::fmt::Display for IntrinsicStressLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Low => "Low",
            Self::Mild => "Mild",
            Self::Elevated => "Elevated",
            Self::High => "High",
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum GammaVegaRegime {
    VegaDominant,
    #[default]
    Balanced,
    GammaDominant,
    Unavailable,
}

impl std::fmt::Display for GammaVegaRegime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::VegaDominant => "Vega dominant",
            Self::Balanced => "Balanced",
            Self::GammaDominant => "Gamma dominant",
            Self::Unavailable => "Unavailable",
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
pub struct IntrinsicStressMetrics {
    pub gross_intrinsic_usd: f64,
    pub total_oi_notional_usd: f64,
    pub intrinsic_ratio: f64,
    pub itm_contracts: usize,
    pub total_contracts: usize,
    pub level: IntrinsicStressLevel,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
pub struct GammaVegaMetrics {
    pub gamma_shock_1pct_usd: f64,
    pub vega_shock_1vol_usd: f64,
    pub gamma_vega_ratio: Option<f64>,
    pub regime: GammaVegaRegime,
    pub top_gamma_expiry: Option<UnixMs>,
    pub top_vega_expiry: Option<UnixMs>,
    pub valid_contracts: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GammaLiquidityRegime {
    LowImpact,
    Moderate,
    Elevated,
    HighImpact,
    #[default]
    Unavailable,
}

impl std::fmt::Display for GammaLiquidityRegime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LowImpact => "Low impact",
            Self::Moderate => "Moderate",
            Self::Elevated => "Elevated",
            Self::HighImpact => "High impact",
            Self::Unavailable => "Unavailable",
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GexProxyDirection {
    Positive,
    Negative,
    Balanced,
    #[default]
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GexLiquidityMetrics {
    pub reference_ticker: TickerInfo,
    pub observed_at: UnixMs,
    pub mid_price: f64,
    pub spread_bps: f64,
    pub bid_depth_usd: f64,
    pub ask_depth_usd: f64,
    pub effective_liquidity_usd: f64,
    pub gamma_exposure_usd: f64,
    pub impact_ratio: f64,
    pub regime: GammaLiquidityRegime,
    pub proxy_direction: GexProxyDirection,
    pub depth_range_bps: f64,
}

/// Classifies the gamma-to-liquidity impact ratio into a regime.
///
/// # Examples
///
/// ```
/// use flowsurface_data::chart::gex::{GammaLiquidityRegime, gamma_liquidity_regime};
///
/// assert_eq!(gamma_liquidity_regime(f64::NAN), GammaLiquidityRegime::Unavailable);
/// assert_eq!(gamma_liquidity_regime(0.10), GammaLiquidityRegime::LowImpact);
/// assert_eq!(gamma_liquidity_regime(0.50), GammaLiquidityRegime::Moderate);
/// assert_eq!(gamma_liquidity_regime(1.00), GammaLiquidityRegime::Elevated);
/// assert_eq!(gamma_liquidity_regime(2.00), GammaLiquidityRegime::HighImpact);
/// ```
pub fn gamma_liquidity_regime(ratio: f64) -> GammaLiquidityRegime {
    if !ratio.is_finite() || ratio < 0.0 {
        GammaLiquidityRegime::Unavailable
    } else if ratio < GAMMA_LIQUIDITY_MODERATE_RATIO {
        GammaLiquidityRegime::LowImpact
    } else if ratio < GAMMA_LIQUIDITY_ELEVATED_RATIO {
        GammaLiquidityRegime::Moderate
    } else if ratio < GAMMA_LIQUIDITY_HIGH_RATIO {
        GammaLiquidityRegime::Elevated
    } else {
        GammaLiquidityRegime::HighImpact
    }
}

pub fn intrinsic_stress_level(ratio: f64) -> IntrinsicStressLevel {
    if !ratio.is_finite() || ratio < INTRINSIC_STRESS_MILD_RATIO {
        IntrinsicStressLevel::Low
    } else if ratio < INTRINSIC_STRESS_ELEVATED_RATIO {
        IntrinsicStressLevel::Mild
    } else if ratio < INTRINSIC_STRESS_HIGH_RATIO {
        IntrinsicStressLevel::Elevated
    } else {
        IntrinsicStressLevel::High
    }
}

pub(super) fn calculate_intrinsic_stress(
    contracts: &[&RawOptionContractSnapshot],
    spot: f64,
) -> IntrinsicStressMetrics {
    if !spot.is_finite() || spot <= 0.0 {
        return IntrinsicStressMetrics {
            level: IntrinsicStressLevel::Low,
            ..IntrinsicStressMetrics::default()
        };
    }
    let mut gross_intrinsic_usd = 0.0;
    let mut total_oi_notional_usd = 0.0;
    let mut itm_contracts = 0;
    for contract in contracts {
        let oi = contract.market.open_interest_underlying;
        let intrinsic_per_unit = match contract.instrument.right {
            OptionRight::Call => (spot - contract.instrument.strike).max(0.0),
            OptionRight::Put => (contract.instrument.strike - spot).max(0.0),
        };
        if intrinsic_per_unit > 0.0 {
            itm_contracts += 1;
        }
        gross_intrinsic_usd += intrinsic_per_unit * oi;
        total_oi_notional_usd += oi * spot;
    }
    let gross_intrinsic_usd = finite_non_negative(gross_intrinsic_usd);
    let total_oi_notional_usd = finite_non_negative(total_oi_notional_usd);
    let intrinsic_ratio = if total_oi_notional_usd > MIN_DENOMINATOR {
        finite_non_negative(gross_intrinsic_usd / total_oi_notional_usd)
    } else {
        0.0
    };
    IntrinsicStressMetrics {
        gross_intrinsic_usd,
        total_oi_notional_usd,
        intrinsic_ratio,
        itm_contracts,
        total_contracts: contracts.len(),
        level: intrinsic_stress_level(intrinsic_ratio),
    }
}

pub fn gamma_vega_regime(ratio: Option<f64>) -> GammaVegaRegime {
    match ratio.filter(|value| value.is_finite() && *value >= 0.0) {
        Some(value) if value < GAMMA_VEGA_BALANCED_LOW => GammaVegaRegime::VegaDominant,
        Some(value) if value <= GAMMA_VEGA_BALANCED_HIGH => GammaVegaRegime::Balanced,
        Some(_) => GammaVegaRegime::GammaDominant,
        None => GammaVegaRegime::Unavailable,
    }
}

pub(super) fn calculate_gamma_vega(
    contracts: &[&RawOptionContractSnapshot],
    spot: f64,
    now: UnixMs,
    gamma_shock_1pct_usd: f64,
) -> GammaVegaMetrics {
    let mut gamma_by_expiry: FxHashMap<UnixMs, f64> = FxHashMap::default();
    let mut vega_by_expiry: FxHashMap<UnixMs, f64> = FxHashMap::default();
    let mut vega_shock_1vol_usd = 0.0;
    let mut valid_contracts = 0;
    for contract in contracts {
        let Some(years) = years_to_expiry(contract.instrument.expiration_timestamp, now) else {
            continue;
        };
        let Some(volatility) = iv_percent_to_decimal(contract.market.mark_iv_percent) else {
            continue;
        };
        let Some(vega) = black_scholes_vega(
            spot,
            contract.instrument.strike,
            years,
            contract.market.interest_rate,
            volatility,
        ) else {
            continue;
        };
        let Some(gamma) = contract_gex(contract, spot, now) else {
            continue;
        };
        let vega_shock = vega * contract.market.open_interest_underlying * 0.01;
        if !vega_shock.is_finite() || vega_shock < 0.0 {
            continue;
        }
        let expiry = contract.instrument.expiration_timestamp;
        *gamma_by_expiry.entry(expiry).or_default() += gamma;
        *vega_by_expiry.entry(expiry).or_default() += vega_shock;
        vega_shock_1vol_usd += vega_shock;
        valid_contracts += 1;
    }
    let gamma_shock_1pct_usd = finite_non_negative(gamma_shock_1pct_usd);
    let vega_shock_1vol_usd = finite_non_negative(vega_shock_1vol_usd);
    let gamma_vega_ratio = (vega_shock_1vol_usd > MIN_DENOMINATOR)
        .then(|| gamma_shock_1pct_usd / vega_shock_1vol_usd)
        .filter(|value| value.is_finite() && *value >= 0.0);
    GammaVegaMetrics {
        gamma_shock_1pct_usd,
        vega_shock_1vol_usd,
        gamma_vega_ratio,
        regime: gamma_vega_regime(gamma_vega_ratio),
        top_gamma_expiry: largest_expiry_bucket(&gamma_by_expiry),
        top_vega_expiry: largest_expiry_bucket(&vega_by_expiry),
        valid_contracts,
    }
}

fn largest_expiry_bucket(values: &FxHashMap<UnixMs, f64>) -> Option<UnixMs> {
    values
        .iter()
        .filter(|(_, value)| value.is_finite())
        .max_by(|(expiry_a, value_a), (expiry_b, value_b)| {
            value_a
                .total_cmp(value_b)
                .then_with(|| expiry_b.cmp(expiry_a))
        })
        .map(|(expiry, _)| *expiry)
}

fn finite_non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}
