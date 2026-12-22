use exchange::UnixMs;
use exchange::options::gex_monitor::GexProxyHistoryPoint;
use exchange::options::quantwheel::QuantWheelGexSnapshot;
use rustc_hash::FxHashSet;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::config::{GexExpiryFilter, GexGammaProvenance, GexGammaSource, GexSignModel};
use super::metrics::{GammaVegaMetrics, IntrinsicStressMetrics};
use super::types::{
    GexProxyMetadata, GexProxyStrikeMapping, GexProxyZone, GexProxyZoneFrame, GexProxyZoneRole,
    GexSnapshot, GexStrike,
};
use super::zones::{gex_bucket_start, gex_percentile_95};

pub fn map_proxy_price(source_price: f64, source_spot: f64, target_spot: f64) -> Option<f64> {
    if !source_price.is_finite()
        || !source_spot.is_finite()
        || source_spot <= 0.0
        || !target_spot.is_finite()
        || target_spot <= 0.0
    {
        return None;
    }
    let mapped = source_price * (target_spot / source_spot);
    (mapped.is_finite() && mapped > 0.0).then_some(mapped)
}

pub fn map_proxy_snapshot(
    source: &GexSnapshot,
    source_symbol: &str,
    target_symbol: &str,
    target_spot: f64,
) -> Option<GexSnapshot> {
    let source_spot = source.source_spot;
    let map = |price| map_proxy_price(price, source_spot, target_spot);
    let mut mapped = source.clone();
    mapped.source_spot = target_spot;
    mapped.call_wall = match source.call_wall {
        Some(price) => Some(map(price)?),
        None => None,
    };
    mapped.put_wall = match source.put_wall {
        Some(price) => Some(map(price)?),
        None => None,
    };
    mapped.gamma_flip = match source.gamma_flip {
        Some(price) => Some(map(price)?),
        None => None,
    };
    mapped.strikes = source
        .strikes
        .iter()
        .cloned()
        .map(|mut strike| {
            strike.strike = map(strike.strike)?;
            Some(strike)
        })
        .collect::<Option<Vec<_>>>()?
        .into();
    mapped.expiry_strikes = source
        .expiry_strikes
        .iter()
        .cloned()
        .map(|mut strike| {
            strike.strike = map(strike.strike)?;
            Some(strike)
        })
        .collect::<Option<Vec<_>>>()?
        .into();
    mapped.scenario_curve = source
        .scenario_curve
        .iter()
        .cloned()
        .map(|mut point| {
            point.price = map(point.price)?;
            Some(point)
        })
        .collect::<Option<Vec<_>>>()?
        .into();
    mapped.proxy = Some(GexProxyMetadata {
        source_symbol: source_symbol.to_owned(),
        target_symbol: target_symbol.to_owned(),
        source_spot,
        target_spot,
        target_observed_at: None,
        resolved_expirations: Arc::from([]),
        strike_mappings: source
            .strikes
            .iter()
            .zip(mapped.strikes.iter())
            .map(|(source, mapped)| GexProxyStrikeMapping {
                source_strike: source.strike,
                mapped_strike: mapped.strike,
            })
            .collect::<Vec<_>>()
            .into(),
    });
    Some(mapped)
}

pub fn quantwheel_snapshot(
    source: QuantWheelGexSnapshot,
    expiry_filter: GexExpiryFilter,
    expiration_count: usize,
    calculated_at: UnixMs,
) -> GexSnapshot {
    let strikes = source
        .levels
        .iter()
        .map(|level| GexStrike {
            strike: level.strike,
            call_gex_1pct: level.call_gex,
            put_gex_1pct: -level.put_gex.abs(),
            net_gex_1pct: level.net_gex,
            absolute_gamma_1pct: level.call_gex.abs() + level.put_gex.abs(),
            call_open_interest: level.call_open_interest,
            put_open_interest: level.put_open_interest,
            expiration_count,
            gamma_provenance: GexGammaProvenance::Native,
        })
        .collect::<Vec<_>>();
    let absolute_gex_1pct = strikes
        .iter()
        .map(|strike| strike.absolute_gamma_1pct)
        .sum();
    let scale_p95 =
        gex_percentile_95(strikes.iter().map(|strike| strike.net_gex_1pct.abs())).unwrap_or(0.0);
    GexSnapshot {
        provider: source.provider,
        underlying: source.underlying,
        model: GexSignModel::CallPutOiProxy,
        expiry_filter,
        gamma_source: GexGammaSource::ProviderNativePreferred,
        gamma_provenance: GexGammaProvenance::Native,
        source_spot: source.stock_price,
        observed_at: source.observed_at,
        calculated_at,
        net_gex_1pct: Some(source.total_gex),
        absolute_gex_1pct,
        call_wall: source.call_wall.map(|wall| wall.strike),
        put_wall: source.put_wall.map(|wall| wall.strike),
        gamma_flip: source.gamma_inflection,
        intrinsic_stress: IntrinsicStressMetrics::default(),
        gamma_vega: GammaVegaMetrics::default(),
        strikes: strikes.into(),
        expiry_strikes: Arc::default(),
        scenario_curve: Arc::default(),
        scale_p95,
        proxy: None,
    }
}

#[cfg(test)]
mod proxy_mapping_tests {
    use super::super::types::{GexExpiryStrike, GexScenarioPoint};
    use super::*;
    use exchange::options::{OptionsProvider, OptionsUnderlying};

    fn snapshot() -> GexSnapshot {
        GexSnapshot {
            provider: OptionsProvider::QuantWheel,
            underlying: OptionsUnderlying::Gld,
            model: GexSignModel::CallPutOiProxy,
            expiry_filter: GexExpiryFilter::All,
            gamma_source: GexGammaSource::ProviderNativePreferred,
            gamma_provenance: GexGammaProvenance::Native,
            source_spot: 400.0,
            observed_at: UnixMs::new(1),
            calculated_at: UnixMs::new(1),
            net_gex_1pct: Some(9_689.0),
            absolute_gex_1pct: 10_000.0,
            call_wall: Some(410.0),
            put_wall: Some(390.0),
            gamma_flip: Some(402.0),
            intrinsic_stress: Default::default(),
            gamma_vega: Default::default(),
            strikes: Arc::from([GexStrike {
                strike: 405.0,
                call_gex_1pct: 11_413.0,
                put_gex_1pct: -1_724.0,
                net_gex_1pct: 9_689.0,
                absolute_gamma_1pct: 13_137.0,
                call_open_interest: 2_075.0,
                put_open_interest: 254.0,
                expiration_count: 1,
                gamma_provenance: GexGammaProvenance::Native,
            }]),
            expiry_strikes: Arc::from([GexExpiryStrike {
                expiration: UnixMs::new(2),
                strike: 405.0,
                call_gex_1pct: 10.0,
                put_gex_1pct: -2.0,
                net_gex_1pct: 8.0,
                absolute_gamma_1pct: 12.0,
                call_open_interest: 20.0,
                put_open_interest: 4.0,
                gamma_provenance: GexGammaProvenance::Native,
            }]),
            scenario_curve: Arc::from([GexScenarioPoint {
                price: 405.0,
                net_gex_1pct: 8.0,
                absolute_gex_1pct: 12.0,
            }]),
            scale_p95: 9_689.0,
            proxy: None,
        }
    }

    #[test]
    fn maps_gld_price_coordinates_and_preserves_gex_magnitudes() {
        assert_eq!(map_proxy_price(405.0, 400.0, 4_000.0), Some(4_050.0));
        let mapped =
            map_proxy_snapshot(&snapshot(), "GLD", "XAUTUSDT", 4_000.0).expect("valid mapping");
        assert_eq!(mapped.strikes[0].strike, 4_050.0);
        assert_eq!(mapped.proxy.as_ref().unwrap().strike_mappings.len(), 1);
        assert_eq!(
            mapped.proxy.as_ref().unwrap().strike_mappings[0].source_strike,
            405.0
        );
        assert_eq!(
            mapped.proxy.as_ref().unwrap().strike_mappings[0].mapped_strike,
            4_050.0
        );
        assert_eq!(mapped.call_wall, Some(4_100.0));
        assert_eq!(mapped.put_wall, Some(3_900.0));
        assert_eq!(mapped.gamma_flip, Some(4_020.0));
        assert_eq!(mapped.expiry_strikes[0].strike, 4_050.0);
        assert_eq!(mapped.scenario_curve[0].price, 4_050.0);
        assert_eq!(mapped.strikes[0].net_gex_1pct, 9_689.0);
        assert_eq!(mapped.net_gex_1pct, Some(9_689.0));
        assert_eq!(mapped.proxy.as_ref().unwrap().source_spot, 400.0);
    }

    #[test]
    fn rejects_zero_or_invalid_source_spot() {
        assert_eq!(map_proxy_price(405.0, 0.0, 4_000.0), None);
        assert_eq!(map_proxy_price(405.0, f64::NAN, 4_000.0), None);
        let mut invalid = snapshot();
        invalid.source_spot = 0.0;
        assert!(map_proxy_snapshot(&invalid, "GLD", "XAUTUSDT", 4_000.0).is_none());
    }
}

pub(super) fn gex_proxy_zones_for_point(
    point: &GexProxyHistoryPoint,
    p95: f64,
) -> Arc<[GexProxyZone]> {
    if !point.source_spot.is_finite() || point.source_spot <= 0.0 {
        return Arc::from([]);
    }
    let levels = GexProxyZoneRole::ALL
        .into_iter()
        .filter_map(|role| role.level(point).map(|level| (role, level)))
        .collect::<Vec<_>>();
    let normalized = if p95.is_finite() && p95 > f64::EPSILON {
        ((point.total_gex.abs() / p95).asinh() / 1.0_f64.asinh()).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    levels
        .iter()
        .enumerate()
        .map(|(index, (role, level))| {
            let nearest = levels
                .iter()
                .enumerate()
                .filter_map(|(candidate_index, (_, candidate))| {
                    (candidate_index != index).then_some((candidate - level).abs())
                })
                .min_by(f64::total_cmp);
            let half_width = nearest.map_or(point.source_spot * 0.001, |distance| {
                (distance * 0.12).clamp(point.source_spot * 0.0005, point.source_spot * 0.0025)
            });
            let wall_confirmed = match role {
                GexProxyZoneRole::PositivePrimary => point
                    .call_wall
                    .is_some_and(|wall| wall.is_finite() && (wall - level).abs() <= half_width),
                GexProxyZoneRole::NegativePrimary => point
                    .put_wall
                    .is_some_and(|wall| wall.is_finite() && (wall - level).abs() <= half_width),
                GexProxyZoneRole::PositiveSecondary | GexProxyZoneRole::NegativeSecondary => false,
            };
            let strength = (normalized * role.weight() + if wall_confirmed { 0.12 } else { 0.0 })
                .clamp(0.0, 1.0);
            GexProxyZone {
                role: *role,
                center_price: *level,
                lower_price: level - half_width,
                upper_price: level + half_width,
                strength,
                wall_confirmed,
            }
        })
        .collect::<Vec<_>>()
        .into()
}

pub fn build_gex_proxy_zone_frames(
    history: &[Arc<GexProxyHistoryPoint>],
    deribit_history: &[Arc<GexSnapshot>],
    chart_interval_ms: u64,
    latest_candle_time: UnixMs,
) -> Vec<GexProxyZoneFrame> {
    const SOURCE_INTERVAL_MS: u64 = 5 * 60 * 1_000;
    let chart_interval_ms = chart_interval_ms.max(1);
    let chart_end = latest_candle_time.saturating_add(chart_interval_ms);
    let covered_buckets = deribit_history
        .iter()
        .map(|snapshot| gex_bucket_start(snapshot.observed_at, chart_interval_ms))
        .collect::<FxHashSet<_>>();
    let p95 = gex_percentile_95(history.iter().map(|point| point.total_gex)).unwrap_or(0.0);
    let mut points = history
        .iter()
        .filter_map(|point| {
            let observed_at = u64::try_from(point.observed_at).ok()?;
            (observed_at < chart_end.as_u64()).then_some((UnixMs::new(observed_at), point.clone()))
        })
        .collect::<Vec<_>>();
    points.sort_by_key(|(observed_at, _)| *observed_at);
    points.dedup_by_key(|(observed_at, _)| *observed_at);

    if chart_interval_ms >= SOURCE_INTERVAL_MS {
        let mut grouped = BTreeMap::<UnixMs, Arc<GexProxyHistoryPoint>>::new();
        for (observed_at, point) in points {
            grouped.insert(gex_bucket_start(observed_at, chart_interval_ms), point);
        }
        return grouped
            .into_iter()
            .filter(|(bucket_start, _)| !covered_buckets.contains(bucket_start))
            .filter_map(|(bucket_start, point)| {
                let bucket_end = bucket_start
                    .saturating_add(chart_interval_ms)
                    .min(chart_end);
                let zones = gex_proxy_zones_for_point(&point, p95);
                let flip_level = point
                    .flip_level
                    .filter(|level| level.is_finite() && *level > 0.0);
                (bucket_end > bucket_start && (!zones.is_empty() || flip_level.is_some())).then(
                    || GexProxyZoneFrame {
                        bucket_start,
                        bucket_end,
                        observed_at: UnixMs::new(point.observed_at as u64),
                        source_spot: point.source_spot,
                        total_gex: point.total_gex,
                        flip_level,
                        zones,
                    },
                )
            })
            .collect();
    }

    let mut frames = Vec::new();
    for (index, (observed_at, point)) in points.iter().enumerate() {
        let source_end = observed_at
            .saturating_add(SOURCE_INTERVAL_MS)
            .min(points.get(index + 1).map_or(chart_end, |(next, _)| *next))
            .min(chart_end);
        let zones = gex_proxy_zones_for_point(point, p95);
        let flip_level = point
            .flip_level
            .filter(|level| level.is_finite() && *level > 0.0);
        if zones.is_empty() && flip_level.is_none() {
            continue;
        }
        let mut bucket = gex_bucket_start(*observed_at, chart_interval_ms);
        while bucket < source_end {
            let bucket_end = bucket.saturating_add(chart_interval_ms);
            let frame_start = (*observed_at).max(bucket);
            let frame_end = source_end.min(bucket_end);
            if frame_end > frame_start && !covered_buckets.contains(&bucket) {
                frames.push(GexProxyZoneFrame {
                    bucket_start: frame_start,
                    bucket_end: frame_end,
                    observed_at: *observed_at,
                    source_spot: point.source_spot,
                    total_gex: point.total_gex,
                    flip_level,
                    zones: zones.clone(),
                });
            }
            bucket = bucket_end;
        }
    }
    frames
}
