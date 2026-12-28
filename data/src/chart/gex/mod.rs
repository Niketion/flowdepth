//! Gamma exposure (GEX) analytics, configuration, zone tracking and proxy mapping.
//!
//! The original single-file module is split into cohesive submodules. Every public
//! item is re-exported from this module root so existing import paths stay valid.

macro_rules! display_enum {
    ($name:ident, $($variant:ident => $label:literal),+ $(,)?) => {
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self { $(Self::$variant => $label),+ })
            }
        }
    };
}

mod calc;
mod config;
mod flows;
mod metrics;
mod proxy;
mod types;
mod zones;

pub use calc::{
    absolute_gamma_per_contract_1pct, black_scholes_gamma, black_scholes_vega, calculate_gex,
    calculate_gex_at, find_gamma_flip, iv_percent_to_decimal, normal_pdf, years_to_expiry,
};
pub use config::{
    Config, DEFAULT_SCENARIO_POINTS, GexExpiryFilter, GexGammaProvenance, GexGammaSource,
    GexHeatmapPalette, GexLevelColor, GexLevelsConfig, GexScenarioResolution, GexSignModel,
    GexVisualizationMode, NATIVE_GAMMA_MAX_AGE_MS,
};
pub use flows::calculate_derive_maker_gamma_flow;
pub use metrics::{
    GAMMA_LIQUIDITY_ELEVATED_RATIO, GAMMA_LIQUIDITY_HIGH_RATIO, GAMMA_LIQUIDITY_MODERATE_RATIO,
    GAMMA_VEGA_BALANCED_HIGH, GAMMA_VEGA_BALANCED_LOW, GEX_PROXY_BALANCED_SHARE,
    GammaLiquidityRegime, GammaVegaMetrics, GammaVegaRegime, GexLiquidityMetrics,
    GexProxyDirection, INTRINSIC_STRESS_ELEVATED_RATIO, INTRINSIC_STRESS_HIGH_RATIO,
    INTRINSIC_STRESS_MILD_RATIO, IntrinsicStressLevel, IntrinsicStressMetrics,
    gamma_liquidity_regime, gamma_vega_regime, intrinsic_stress_level,
};
pub use proxy::{
    build_gex_proxy_zone_frames, map_proxy_price, map_proxy_snapshot, quantwheel_snapshot,
};
pub use types::{
    DeriveMakerGammaFlow, FlowQuality, GexExpiryStrike, GexFreshness, GexHeatmapCellRun,
    GexHeatmapSnapshot, GexProxyMetadata, GexProxyStrikeMapping, GexProxyZone, GexProxyZoneFrame,
    GexProxyZoneRole, GexScenarioPoint, GexSnapshot, GexStrike, GexZone, GexZoneBand, GexZoneFrame,
    GexZoneSign, GexZoneState, MakerGammaFlowWindow, ObservedGammaDirection, OiProxyAgreement,
    oi_proxy_agreement,
};
pub use zones::{
    build_gex_heatmap_runs, build_gex_zone_frames, build_quantwheel_gex_intervals, dominant_expiry,
    extract_gex_zones, gex_bucket_start, gex_percentile_95, zone_overlap_ratio,
};

#[cfg(test)]
mod tests;
