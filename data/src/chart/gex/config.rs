use serde::{Deserialize, Serialize};

pub(super) const MILLIS_PER_DAY: u64 = 86_400_000;
pub(super) const MILLIS_PER_YEAR: f64 = 365.25 * MILLIS_PER_DAY as f64;
pub(super) const MAX_VOLATILITY: f64 = 10.0;
pub(super) const MIN_DENOMINATOR: f64 = 1.0e-12;
pub(super) const DEFAULT_FLIP_RANGE_PERCENT: f64 = 30.0;
pub(super) const FLIP_SCAN_STEPS: usize = 240;
pub(super) const FLIP_BISECTION_STEPS: usize = 60;
pub const DEFAULT_SCENARIO_POINTS: usize = 512;
pub const NATIVE_GAMMA_MAX_AGE_MS: u64 = 90_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexScenarioResolution {
    Samples128,
    Samples256,
    #[default]
    #[serde(alias = "Auto")]
    Samples512,
}
impl GexScenarioResolution {
    pub const fn samples(self) -> usize {
        match self {
            Self::Samples128 => 128,
            Self::Samples256 => 256,
            Self::Samples512 => 512,
        }
    }
}
display_enum!(GexScenarioResolution, Samples128 => "128 samples", Samples256 => "256 samples", Samples512 => "512 samples");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexGammaSource {
    BlackScholesDerived,
    #[default]
    ProviderNativePreferred,
}
impl GexGammaSource {
    pub const ALL: [Self; 2] = [Self::ProviderNativePreferred, Self::BlackScholesDerived];
}
display_enum!(GexGammaSource, BlackScholesDerived => "Black-Scholes derived", ProviderNativePreferred => "Provider native preferred");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexGammaProvenance {
    Native,
    #[default]
    Derived,
    Mixed,
}
display_enum!(GexGammaProvenance, Native => "Provider native", Derived => "Black-Scholes derived", Mixed => "Mixed native / derived");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexSignModel {
    AbsoluteGamma,
    #[default]
    CallPutOiProxy,
}

impl std::fmt::Display for GexSignModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AbsoluteGamma => f.write_str("Absolute Gamma"),
            Self::CallPutOiProxy => f.write_str("GEX OI Proxy"),
        }
    }
}

impl GexSignModel {
    pub const ALL: [Self; 2] = [Self::CallPutOiProxy, Self::AbsoluteGamma];
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexExpiryFilter {
    NextExpiry,
    OneDay,
    TwoDays,
    ThreeDays,
    #[default]
    SevenDays,
    ThirtyDays,
    All,
}

impl GexExpiryFilter {
    pub const ALL: [Self; 7] = [
        Self::NextExpiry,
        Self::OneDay,
        Self::TwoDays,
        Self::ThreeDays,
        Self::SevenDays,
        Self::ThirtyDays,
        Self::All,
    ];
}

impl std::fmt::Display for GexExpiryFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NextExpiry => f.write_str("Next expiry"),
            Self::OneDay => f.write_str("Next 1 day"),
            Self::TwoDays => f.write_str("Next 2 days"),
            Self::ThreeDays => f.write_str("Next 3 days"),
            Self::SevenDays => f.write_str("Next 7 days"),
            Self::ThirtyDays => f.write_str("Next 30 days"),
            Self::All => f.write_str("All expiries"),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexLevelColor {
    Cyan,
    Magenta,
    Primary,
    Success,
    Danger,
    #[default]
    Warning,
    Secondary,
}

impl GexLevelColor {
    pub const ALL: [Self; 7] = [
        Self::Cyan,
        Self::Magenta,
        Self::Primary,
        Self::Success,
        Self::Danger,
        Self::Warning,
        Self::Secondary,
    ];
}

impl std::fmt::Display for GexLevelColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cyan => "Cyan",
            Self::Magenta => "Red / magenta",
            Self::Primary => "Primary",
            Self::Success => "Success",
            Self::Danger => "Danger",
            Self::Warning => "Warning",
            Self::Secondary => "Secondary",
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexVisualizationMode {
    #[default]
    Classic,
    Zones,
    ExposureHeatmap,
}

impl GexVisualizationMode {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Zones, Self::ExposureHeatmap];
}

display_enum!(GexVisualizationMode, Classic => "Classic", Zones => "Zones", ExposureHeatmap => "Exposure Heatmap");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum GexHeatmapPalette {
    #[default]
    Signed,
    ThermalIntensity,
}

impl GexHeatmapPalette {
    pub const ALL: [Self; 2] = [Self::Signed, Self::ThermalIntensity];
}

display_enum!(GexHeatmapPalette, Signed => "Signed (Positive / Negative)", ThermalIntensity => "Thermal Intensity");

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct GexLevelsConfig {
    pub expiry_filter: GexExpiryFilter,
    pub gamma_source: GexGammaSource,
    pub minimum_open_interest: f64,
    pub minimum_absolute_gex: f64,
    pub positive_color: GexLevelColor,
    pub negative_color: GexLevelColor,
    pub minimum_zone_strength: f32,
    /// Maximum relative price distance used only when rendering consecutive levels.
    pub level_match_tolerance_percent: f32,
    pub max_positive_zones: u8,
    pub max_negative_zones: u8,
    pub history_minutes: u16,
    pub persistent_lookback_minutes: u16,
    pub fade_buckets: u8,
    pub show_historical_zones: bool,
    pub show_active_projection: bool,
    pub show_current_profile: bool,
    pub current_profile_width_percent: f32,
    pub show_gamma_flip_marker: bool,
    pub show_call_wall_marker: bool,
    pub show_put_wall_marker: bool,
    pub show_hover_tooltip: bool,
    pub visualization_mode: GexVisualizationMode,
    pub heatmap_palette: GexHeatmapPalette,
    pub heatmap_opacity: f32,
    pub heatmap_intensity: f32,
    pub show_heatmap_legend: bool,
}

impl Default for GexLevelsConfig {
    fn default() -> Self {
        Self {
            expiry_filter: GexExpiryFilter::SevenDays,
            gamma_source: GexGammaSource::ProviderNativePreferred,
            minimum_open_interest: 0.0,
            minimum_absolute_gex: 0.0,
            positive_color: GexLevelColor::Cyan,
            negative_color: GexLevelColor::Magenta,
            minimum_zone_strength: 0.12,
            level_match_tolerance_percent: 0.10,
            max_positive_zones: 6,
            max_negative_zones: 6,
            history_minutes: 1440,
            persistent_lookback_minutes: 15,
            fade_buckets: 3,
            show_historical_zones: true,
            show_active_projection: true,
            show_current_profile: true,
            current_profile_width_percent: 5.0,
            show_gamma_flip_marker: true,
            show_call_wall_marker: true,
            show_put_wall_marker: true,
            show_hover_tooltip: true,
            visualization_mode: GexVisualizationMode::Classic,
            heatmap_palette: GexHeatmapPalette::Signed,
            heatmap_opacity: 0.78,
            heatmap_intensity: 1.0,
            show_heatmap_legend: true,
        }
    }
}

impl GexLevelsConfig {
    pub fn migrate_legacy_defaults(&mut self) {
        if self.history_minutes == 240 {
            self.history_minutes = 1440;
        }
        self.minimum_zone_strength = self.minimum_zone_strength.clamp(0.01, 1.0);
        self.level_match_tolerance_percent = self.level_match_tolerance_percent.clamp(0.0, 1.0);
        self.max_positive_zones = self.max_positive_zones.clamp(1, 6);
        self.max_negative_zones = self.max_negative_zones.clamp(1, 6);
        self.fade_buckets = self.fade_buckets.clamp(1, 3);
        self.current_profile_width_percent = self.current_profile_width_percent.clamp(4.0, 7.0);
        self.heatmap_opacity = if self.heatmap_opacity.is_finite() {
            self.heatmap_opacity.clamp(0.15, 1.0)
        } else {
            0.78
        };
        self.heatmap_intensity = if self.heatmap_intensity.is_finite() {
            self.heatmap_intensity.clamp(0.4, 2.0)
        } else {
            1.0
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub sign_model: GexSignModel,
    pub expiry_filter: GexExpiryFilter,
    pub gamma_source: GexGammaSource,
    pub scenario_resolution: GexScenarioResolution,
    pub max_native_gamma_instruments: usize,
    pub min_open_interest: f64,
    pub min_absolute_gex: f64,
    pub max_visible_strikes: usize,
    pub price_range_percent: f64,
    pub show_call_gex: bool,
    pub show_put_gex: bool,
    pub show_net_gex: bool,
    pub show_absolute_gamma: bool,
    pub show_current_price: bool,
    pub show_call_wall: bool,
    pub show_put_wall: bool,
    pub show_gamma_flip: bool,
    pub show_summary: bool,
    pub show_header_net_gex: bool,
    pub show_header_absolute_gex: bool,
    pub show_header_gamma_flip: bool,
    pub show_header_call_wall: bool,
    pub show_header_put_wall: bool,
    pub show_header_expiry: bool,
    pub show_header_freshness: bool,
    pub show_header_snapshot: bool,
    pub show_header_model: bool,
    pub show_header_derive_flow: bool,
    pub show_intrinsic_stress_panel: bool,
    pub show_gamma_vega_panel: bool,
    pub show_gamma_liquidity_panel: bool,
    pub liquidity_depth_bps: f32,
    // Legacy compatibility field kept for saved-layout deserialization; ignored at runtime after linked-pane removal.
    #[serde(default)]
    pub liquidity_reference_follow_link_group: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sign_model: GexSignModel::CallPutOiProxy,
            expiry_filter: GexExpiryFilter::SevenDays,
            gamma_source: GexGammaSource::ProviderNativePreferred,
            scenario_resolution: GexScenarioResolution::Samples512,
            max_native_gamma_instruments: 128,
            min_open_interest: 0.0,
            min_absolute_gex: 0.0,
            max_visible_strikes: 40,
            price_range_percent: 15.0,
            show_call_gex: true,
            show_put_gex: true,
            show_net_gex: true,
            show_absolute_gamma: false,
            show_current_price: true,
            show_call_wall: true,
            show_put_wall: true,
            show_gamma_flip: true,
            show_summary: true,
            show_header_net_gex: true,
            show_header_absolute_gex: false,
            show_header_gamma_flip: true,
            show_header_call_wall: false,
            show_header_put_wall: false,
            show_header_expiry: true,
            show_header_freshness: true,
            show_header_snapshot: false,
            show_header_model: true,
            show_header_derive_flow: false,
            show_intrinsic_stress_panel: true,
            show_gamma_vega_panel: true,
            show_gamma_liquidity_panel: true,
            liquidity_depth_bps: 25.0,
            liquidity_reference_follow_link_group: false,
        }
    }
}
