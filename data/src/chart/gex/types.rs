use exchange::UnixMs;
use exchange::options::{OptionsProvider, OptionsUnderlying, gex_monitor::GexProxyHistoryPoint};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::config::{GexExpiryFilter, GexGammaProvenance, GexGammaSource, GexSignModel};
use super::metrics::{GammaVegaMetrics, IntrinsicStressMetrics};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexStrike {
    pub strike: f64,
    pub call_gex_1pct: f64,
    pub put_gex_1pct: f64,
    pub net_gex_1pct: f64,
    pub absolute_gamma_1pct: f64,
    pub call_open_interest: f64,
    pub put_open_interest: f64,
    pub expiration_count: usize,
    #[serde(default)]
    pub gamma_provenance: GexGammaProvenance,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexExpiryStrike {
    pub expiration: UnixMs,
    pub strike: f64,
    pub call_gex_1pct: f64,
    pub put_gex_1pct: f64,
    pub net_gex_1pct: f64,
    pub absolute_gamma_1pct: f64,
    pub call_open_interest: f64,
    pub put_open_interest: f64,
    #[serde(default)]
    pub gamma_provenance: GexGammaProvenance,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexScenarioPoint {
    pub price: f64,
    pub net_gex_1pct: f64,
    pub absolute_gex_1pct: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexProxyStrikeMapping {
    pub source_strike: f64,
    pub mapped_strike: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexProxyMetadata {
    pub source_symbol: String,
    pub target_symbol: String,
    pub source_spot: f64,
    pub target_spot: f64,
    /// Timestamped target anchors are not available from every chart feed yet.
    /// Keeping the field on the immutable mapping records the distinction and
    /// allows those feeds to opt in without remapping historical observations.
    #[serde(default)]
    pub target_observed_at: Option<UnixMs>,
    /// Concrete QuantWheel expirations used for this immutable observation.
    #[serde(default)]
    pub resolved_expirations: Arc<[String]>,
    /// Exact source-to-target strike coordinates for this immutable mapping.
    #[serde(default)]
    pub strike_mappings: Arc<[GexProxyStrikeMapping]>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexSnapshot {
    pub provider: OptionsProvider,
    pub underlying: OptionsUnderlying,
    pub model: GexSignModel,
    #[serde(default)]
    pub expiry_filter: GexExpiryFilter,
    #[serde(default)]
    pub gamma_source: GexGammaSource,
    #[serde(default)]
    pub gamma_provenance: GexGammaProvenance,
    pub source_spot: f64,
    pub observed_at: UnixMs,
    pub calculated_at: UnixMs,
    pub net_gex_1pct: Option<f64>,
    pub absolute_gex_1pct: f64,
    pub call_wall: Option<f64>,
    pub put_wall: Option<f64>,
    pub gamma_flip: Option<f64>,
    #[serde(default)]
    pub intrinsic_stress: IntrinsicStressMetrics,
    #[serde(default)]
    pub gamma_vega: GammaVegaMetrics,
    pub strikes: Arc<[GexStrike]>,
    #[serde(default)]
    pub expiry_strikes: Arc<[GexExpiryStrike]>,
    #[serde(default)]
    pub scenario_curve: Arc<[GexScenarioPoint]>,
    #[serde(default)]
    pub scale_p95: f64,
    #[serde(default)]
    pub proxy: Option<GexProxyMetadata>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum ObservedGammaDirection {
    LongGamma,
    ShortGamma,
    Balanced,
    #[default]
    Unavailable,
}

impl std::fmt::Display for ObservedGammaDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LongGamma => "Long Γ",
            Self::ShortGamma => "Short Γ",
            Self::Balanced => "Balanced",
            Self::Unavailable => "Unavailable",
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum FlowQuality {
    #[default]
    Low,
    Medium,
    High,
}

impl std::fmt::Display for FlowQuality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        })
    }
}

impl std::fmt::Display for OiProxyAgreement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Agree => "Agree",
            Self::Diverge => "Diverge",
            Self::Insufficient => "Insufficient",
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
pub struct MakerGammaFlowWindow {
    pub lookback_minutes: u16,
    pub signed_gamma_flow_1pct: f64,
    pub gross_gamma_flow_1pct: f64,
    pub imbalance: f64,
    pub matched_deribit_gex_share: f64,
    pub trade_count: usize,
    pub direction: ObservedGammaDirection,
    pub quality: FlowQuality,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DeriveMakerGammaFlow {
    pub observed_at: UnixMs,
    pub five_minutes: MakerGammaFlowWindow,
    pub thirty_minutes: MakerGammaFlowWindow,
    pub two_hours: MakerGammaFlowWindow,
    #[serde(default)]
    pub oi_proxy_comparison_30m: MakerGammaFlowWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OiProxyAgreement {
    Agree,
    Diverge,
    Insufficient,
}

pub fn oi_proxy_agreement(
    snapshot: &GexSnapshot,
    flow: Option<&DeriveMakerGammaFlow>,
) -> OiProxyAgreement {
    let Some(flow) = flow else {
        return OiProxyAgreement::Insufficient;
    };
    let window = &flow.oi_proxy_comparison_30m;
    if window.quality == FlowQuality::Low
        || snapshot.absolute_gex_1pct <= 0.0
        || !snapshot.absolute_gex_1pct.is_finite()
    {
        return OiProxyAgreement::Insufficient;
    }
    let Some(net) = snapshot.net_gex_1pct.filter(|value| value.is_finite()) else {
        return OiProxyAgreement::Insufficient;
    };
    if net.abs() / snapshot.absolute_gex_1pct < 0.10
        || matches!(
            window.direction,
            ObservedGammaDirection::Balanced | ObservedGammaDirection::Unavailable
        )
    {
        return OiProxyAgreement::Insufficient;
    }
    let same_sign = matches!(
        (net.is_sign_positive(), window.direction),
        (true, ObservedGammaDirection::LongGamma) | (false, ObservedGammaDirection::ShortGamma)
    );
    if same_sign {
        OiProxyAgreement::Agree
    } else {
        OiProxyAgreement::Diverge
    }
}

pub type GexHeatmapSnapshot = GexSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
pub enum GexZoneSign {
    Positive,
    Negative,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexZoneState {
    #[default]
    Active,
    Fading,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexZoneBand {
    /// Immutable source coordinate inherited from a proxy-mapped strike.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_strike: Option<f64>,
    pub strike: f64,
    pub lower_price: f64,
    pub upper_price: f64,
    pub normalized_strength: f32,
    pub net_gex_1pct: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexZone {
    pub id: u64,
    pub observed_at: UnixMs,
    pub lower_price: f64,
    pub upper_price: f64,
    pub peak_price: f64,
    pub net_gex_1pct: f64,
    pub absolute_gex_1pct: f64,
    pub normalized_strength: f32,
    pub persistence_score: f32,
    pub sign: GexZoneSign,
    pub dominant_expiry: Option<UnixMs>,
    pub gamma_provenance: GexGammaProvenance,
    #[serde(default)]
    pub state: GexZoneState,
    #[serde(default)]
    pub missing_buckets: u8,
    #[serde(default)]
    pub bands: Arc<[GexZoneBand]>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GexZoneFrame {
    pub bucket_start: UnixMs,
    /// QuantWheel frames end at the next exact observation. `None` is the
    /// semantically open final observation. Deribit frames always store their
    /// existing candle-bucket end here.
    #[serde(default)]
    pub interval_end: Option<UnixMs>,
    pub source_spot: f64,
    pub zones: Arc<[GexZone]>,
}

/// A contiguous temporal run for one strike band in the GEX exposure heatmap.
///
/// `start` is the first frame's bucket start and `end` extends only across
/// equivalent, genuinely contiguous frames. `observed_at` is the latest merged
/// observation timestamp, while `start` stays at the run's first interval start.
#[derive(Debug, Clone, PartialEq)]
pub struct GexHeatmapCellRun {
    pub start: UnixMs,
    pub end: Option<UnixMs>,
    pub observed_at: UnixMs,
    pub strike: f64,
    pub lower_price: f64,
    pub upper_price: f64,
    pub net_gex_1pct: f64,
    pub normalized_strength: f32,
    pub persistence_score: f32,
    pub sign: GexZoneSign,
    pub state: GexZoneState,
    pub missing_buckets: u8,
    pub is_peak: bool,
    pub dominant_expiry: Option<UnixMs>,
    pub gamma_provenance: GexGammaProvenance,
    pub source_strike: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GexProxyZoneRole {
    PositivePrimary,
    PositiveSecondary,
    NegativePrimary,
    NegativeSecondary,
}

impl GexProxyZoneRole {
    pub const ALL: [Self; 4] = [
        Self::PositivePrimary,
        Self::PositiveSecondary,
        Self::NegativePrimary,
        Self::NegativeSecondary,
    ];

    pub const fn weight(self) -> f32 {
        match self {
            Self::PositivePrimary | Self::NegativePrimary => 1.0,
            Self::PositiveSecondary | Self::NegativeSecondary => 0.62,
        }
    }

    pub(super) fn level(self, point: &GexProxyHistoryPoint) -> Option<f64> {
        match self {
            Self::PositivePrimary => point.positive_level_1,
            Self::PositiveSecondary => point.positive_level_2,
            Self::NegativePrimary => point.negative_level_1,
            Self::NegativeSecondary => point.negative_level_2,
        }
        .filter(|level| level.is_finite() && *level > 0.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GexProxyZone {
    pub role: GexProxyZoneRole,
    pub center_price: f64,
    pub lower_price: f64,
    pub upper_price: f64,
    pub strength: f32,
    pub wall_confirmed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GexProxyZoneFrame {
    pub bucket_start: UnixMs,
    pub bucket_end: UnixMs,
    pub observed_at: UnixMs,
    pub source_spot: f64,
    pub total_gex: f64,
    pub flip_level: Option<f64>,
    pub zones: Arc<[GexProxyZone]>,
}

impl GexZone {
    pub fn is_semantically_valid(&self) -> bool {
        self.id != 0
            && self.observed_at.as_u64() > 0
            && self.lower_price.is_finite()
            && self.upper_price.is_finite()
            && self.peak_price.is_finite()
            && self.lower_price > 0.0
            && self.lower_price <= self.peak_price
            && self.peak_price <= self.upper_price
            && self.net_gex_1pct.is_finite()
            && self.absolute_gex_1pct.is_finite()
            && self.absolute_gex_1pct >= 0.0
            && self.normalized_strength.is_finite()
            && (0.0..=1.0).contains(&self.normalized_strength)
            && self.persistence_score.is_finite()
            && (0.0..=1.0).contains(&self.persistence_score)
            && self.bands.iter().all(|band| {
                band.source_strike
                    .is_none_or(|strike| strike.is_finite() && strike > 0.0)
                    && band.strike.is_finite()
                    && band.lower_price.is_finite()
                    && band.upper_price.is_finite()
                    && band.lower_price > 0.0
                    && band.lower_price <= band.strike
                    && band.strike <= band.upper_price
                    && band.normalized_strength.is_finite()
                    && (0.0..=1.0).contains(&band.normalized_strength)
                    && band.net_gex_1pct.is_finite()
            })
    }
}

impl GexZoneFrame {
    pub fn is_semantically_valid(&self) -> bool {
        self.bucket_start.as_u64() > 0
            && self.source_spot.is_finite()
            && self.source_spot > 0.0
            && self.zones.iter().all(GexZone::is_semantically_valid)
    }
}

impl GexSnapshot {
    pub fn is_semantically_valid(&self) -> bool {
        self.source_spot.is_finite()
            && self.source_spot > 0.0
            && self.observed_at.as_u64() > 0
            && self.calculated_at.as_u64() > 0
            && self.strikes.iter().all(|strike| {
                strike.strike.is_finite()
                    && strike.strike > 0.0
                    && [
                        strike.call_gex_1pct,
                        strike.put_gex_1pct,
                        strike.net_gex_1pct,
                        strike.absolute_gamma_1pct,
                        strike.call_open_interest,
                        strike.put_open_interest,
                    ]
                    .iter()
                    .all(|value| value.is_finite())
            })
            && self.expiry_strikes.iter().all(|value| {
                value.expiration.as_u64() > 0
                    && value.strike.is_finite()
                    && value.strike > 0.0
                    && [
                        value.call_gex_1pct,
                        value.put_gex_1pct,
                        value.net_gex_1pct,
                        value.absolute_gamma_1pct,
                        value.call_open_interest,
                        value.put_open_interest,
                    ]
                    .iter()
                    .all(|number| number.is_finite())
            })
            && self
                .scenario_curve
                .windows(2)
                .all(|pair| pair[0].price < pair[1].price)
            && self.scenario_curve.iter().all(|point| {
                point.price.is_finite()
                    && point.price > 0.0
                    && point.net_gex_1pct.is_finite()
                    && point.absolute_gex_1pct.is_finite()
            })
            && self.proxy.as_ref().is_none_or(|proxy| {
                !proxy.source_symbol.is_empty()
                    && !proxy.target_symbol.is_empty()
                    && proxy.source_spot.is_finite()
                    && proxy.source_spot > 0.0
                    && proxy.target_spot.is_finite()
                    && proxy.target_spot > 0.0
                    && proxy.strike_mappings.iter().all(|mapping| {
                        mapping.source_strike.is_finite()
                            && mapping.source_strike > 0.0
                            && mapping.mapped_strike.is_finite()
                            && mapping.mapped_strike > 0.0
                    })
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GexFreshness {
    Loading,
    Fresh,
    Stale,
    Expired,
    Error,
}
