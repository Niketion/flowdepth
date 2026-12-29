use exchange::UnixMs;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::config::{GexGammaProvenance, GexLevelsConfig};
use super::types::{
    GexExpiryStrike, GexHeatmapCellRun, GexSnapshot, GexStrike, GexZone, GexZoneBand, GexZoneFrame,
    GexZoneSign, GexZoneState,
};

#[derive(Clone, Copy)]
struct ZoneStrike<'a> {
    index: usize,
    strike: &'a GexStrike,
    source_strike: Option<f64>,
    sign: GexZoneSign,
    strength: f32,
    local_gap: f64,
}

pub fn extract_gex_zones(
    snapshot: &GexSnapshot,
    minimum_strength: f32,
    max_positive: u8,
    max_negative: u8,
) -> Vec<GexZone> {
    let source_strikes = snapshot
        .proxy
        .as_ref()
        .map(|proxy| {
            proxy
                .strike_mappings
                .iter()
                .map(|mapping| (mapping.mapped_strike.to_bits(), mapping.source_strike))
                .collect::<FxHashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut strikes = snapshot.strikes.iter().collect::<Vec<_>>();
    strikes.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    if strikes.is_empty() {
        return Vec::new();
    }
    let positive_scale = gex_percentile_95(
        strikes
            .iter()
            .map(|strike| strike.net_gex_1pct)
            .filter(|value| *value > 0.0),
    );
    let negative_scale = gex_percentile_95(
        strikes
            .iter()
            .map(|strike| strike.net_gex_1pct)
            .filter(|value| *value < 0.0),
    );
    let gaps = strikes
        .windows(2)
        .map(|pair| pair[1].strike - pair[0].strike)
        .filter(|gap| gap.is_finite() && *gap > 0.0)
        .collect::<Vec<_>>();
    let fallback_gap = median(&gaps).unwrap_or(snapshot.source_spot * 0.001);
    let threshold = minimum_strength.clamp(0.01, 1.0);
    let mut clusters: Vec<Vec<ZoneStrike<'_>>> = Vec::new();
    let mut current: Vec<ZoneStrike<'_>> = Vec::new();

    for (index, strike) in strikes.iter().enumerate() {
        let (sign, scale) = if strike.net_gex_1pct > 0.0 {
            (GexZoneSign::Positive, positive_scale)
        } else if strike.net_gex_1pct < 0.0 {
            (GexZoneSign::Negative, negative_scale)
        } else {
            if !current.is_empty() {
                clusters.push(std::mem::take(&mut current));
            }
            continue;
        };
        let Some(scale) = scale else {
            continue;
        };
        let strength =
            ((strike.net_gex_1pct.abs() / scale).asinh() / 1.0f64.asinh()).clamp(0.0, 1.0) as f32;
        if strength < threshold {
            if !current.is_empty() {
                clusters.push(std::mem::take(&mut current));
            }
            continue;
        }
        let local_gap = local_median_gap(&gaps, index, fallback_gap);
        let candidate = ZoneStrike {
            index,
            strike,
            source_strike: source_strikes.get(&strike.strike.to_bits()).copied(),
            sign,
            strength,
            local_gap,
        };
        let joins = current.last().is_some_and(|previous| {
            previous.sign == sign
                && index == previous.index + 1
                && strike.strike - previous.strike.strike
                    <= 1.5 * ((previous.local_gap + local_gap) * 0.5)
        });
        if !joins && !current.is_empty() {
            clusters.push(std::mem::take(&mut current));
        }
        current.push(candidate);
    }
    if !current.is_empty() {
        clusters.push(current);
    }

    let mut zones = clusters
        .into_iter()
        .map(|cluster| zone_from_cluster(snapshot, &cluster, fallback_gap))
        .collect::<Vec<_>>();
    let retain_best = |sign: GexZoneSign, limit: u8, zones: &mut Vec<GexZone>| {
        let mut indices = zones
            .iter()
            .enumerate()
            .filter(|(_, zone)| zone.sign == sign)
            .map(|(index, zone)| (index, zone.normalized_strength, zone.absolute_gex_1pct))
            .collect::<Vec<_>>();
        indices.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        let keep = indices
            .into_iter()
            .take(usize::from(limit.clamp(1, 6)))
            .map(|value| value.0)
            .collect::<FxHashSet<_>>();
        for (index, zone) in zones.iter_mut().enumerate() {
            if zone.sign == sign && !keep.contains(&index) {
                zone.normalized_strength = -1.0;
            }
        }
    };
    retain_best(GexZoneSign::Positive, max_positive, &mut zones);
    retain_best(GexZoneSign::Negative, max_negative, &mut zones);
    zones.retain(|zone| zone.normalized_strength >= 0.0);
    zones.sort_by(|a, b| {
        a.peak_price
            .total_cmp(&b.peak_price)
            .then_with(|| a.sign.cmp(&b.sign))
    });
    zones
}

fn zone_from_cluster(
    snapshot: &GexSnapshot,
    cluster: &[ZoneStrike<'_>],
    fallback_gap: f64,
) -> GexZone {
    let peak = cluster
        .iter()
        .max_by(|a, b| {
            a.strength
                .total_cmp(&b.strength)
                .then_with(|| {
                    a.strike
                        .net_gex_1pct
                        .abs()
                        .total_cmp(&b.strike.net_gex_1pct.abs())
                })
                .then_with(|| b.strike.strike.total_cmp(&a.strike.strike))
        })
        .expect("non-empty GEX cluster");
    let bands = cluster
        .iter()
        .map(|value| {
            let local_gap = if value.local_gap.is_finite() && value.local_gap > 0.0 {
                value.local_gap
            } else {
                fallback_gap
            };
            let half_width = (0.18 * local_gap).clamp(
                snapshot.source_spot * 0.00025,
                snapshot.source_spot * 0.0015,
            );
            GexZoneBand {
                source_strike: value.source_strike,
                strike: value.strike.strike,
                lower_price: value.strike.strike - half_width,
                upper_price: value.strike.strike + half_width,
                normalized_strength: value.strength,
                net_gex_1pct: value.strike.net_gex_1pct,
            }
        })
        .collect::<Vec<_>>();
    let lower_price = bands
        .iter()
        .map(|band| band.lower_price)
        .min_by(f64::total_cmp)
        .expect("non-empty GEX cluster bands");
    let upper_price = bands
        .iter()
        .map(|band| band.upper_price)
        .max_by(f64::total_cmp)
        .expect("non-empty GEX cluster bands");
    let net_gex_1pct = cluster.iter().map(|value| value.strike.net_gex_1pct).sum();
    let absolute_gex_1pct = cluster
        .iter()
        .map(|value| value.strike.absolute_gamma_1pct)
        .sum();
    let cluster_prices = cluster
        .iter()
        .map(|value| value.strike.strike.to_bits())
        .collect::<FxHashSet<_>>();
    let mut expiry_contributions: FxHashMap<UnixMs, f64> = FxHashMap::default();
    for value in snapshot
        .expiry_strikes
        .iter()
        .filter(|value| cluster_prices.contains(&value.strike.to_bits()))
    {
        *expiry_contributions.entry(value.expiration).or_default() += value.net_gex_1pct.abs();
    }
    let dominant_expiry = expiry_contributions
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|value| value.0);
    let native = cluster
        .iter()
        .any(|value| value.strike.gamma_provenance == GexGammaProvenance::Native);
    let derived = cluster
        .iter()
        .any(|value| value.strike.gamma_provenance == GexGammaProvenance::Derived);
    let mixed = cluster
        .iter()
        .any(|value| value.strike.gamma_provenance == GexGammaProvenance::Mixed);
    let gamma_provenance = if mixed || (native && derived) {
        GexGammaProvenance::Mixed
    } else if native {
        GexGammaProvenance::Native
    } else {
        GexGammaProvenance::Derived
    };
    GexZone {
        id: 0,
        observed_at: snapshot.observed_at,
        lower_price,
        upper_price,
        peak_price: peak.strike.strike,
        net_gex_1pct,
        absolute_gex_1pct,
        normalized_strength: peak.strength,
        persistence_score: peak.strength * 0.5,
        sign: peak.sign,
        dominant_expiry,
        gamma_provenance,
        state: GexZoneState::Active,
        missing_buckets: 0,
        bands: bands.into(),
    }
}

fn median(values: &[f64]) -> Option<f64> {
    let mut values = values
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect::<Vec<_>>();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 0 {
        (values[middle - 1] + values[middle]) * 0.5
    } else {
        values[middle]
    })
}

fn local_median_gap(gaps: &[f64], strike_index: usize, fallback: f64) -> f64 {
    let from = strike_index.saturating_sub(2).min(gaps.len());
    let to = (strike_index + 2).min(gaps.len());
    median(&gaps[from..to]).unwrap_or(fallback)
}

pub fn zone_overlap_ratio(a: &GexZone, b: &GexZone) -> f64 {
    let overlap = (a.upper_price.min(b.upper_price) - a.lower_price.max(b.lower_price)).max(0.0);
    let minimum_width = (a.upper_price - a.lower_price)
        .min(b.upper_price - b.lower_price)
        .max(f64::EPSILON);
    overlap / minimum_width
}

fn zone_matches(previous: &GexZone, current: &GexZone, spot: f64) -> bool {
    if previous.sign != current.sign {
        return false;
    }
    let overlap = zone_overlap_ratio(previous, current);
    let combined_half_width = ((previous.upper_price - previous.lower_price)
        + (current.upper_price - current.lower_price))
        * 0.25;
    overlap >= 0.30
        || (previous.peak_price - current.peak_price).abs()
            <= (spot * 0.002).max(combined_half_width)
}

#[derive(Debug)]
struct ZoneSourceIdentity {
    /// Canonical exact source-strike bits. Proxy mapping preserves the original
    /// `f64` values, so matching does not need fuzzy reverse mapping.
    members: Vec<u64>,
    representative: u64,
}

fn zone_source_identity(zone: &GexZone) -> Option<ZoneSourceIdentity> {
    let mut members = zone
        .bands
        .iter()
        .map(|band| band.source_strike.map(f64::to_bits))
        .collect::<Option<Vec<_>>>()?;
    if members.is_empty() {
        return None;
    }
    members.sort_unstable();
    members.dedup();
    let representative = zone
        .bands
        .iter()
        .find(|band| band.strike.to_bits() == zone.peak_price.to_bits())
        .and_then(|band| band.source_strike)
        .map(f64::to_bits)?;
    Some(ZoneSourceIdentity {
        members,
        representative,
    })
}

#[derive(Debug)]
struct QuantWheelMatchCandidate {
    current_index: usize,
    previous_index: usize,
    /// 3 exact membership, 2 strong Jaccard overlap, 1 representative match,
    /// 0 legacy spatial fallback when either side lacks source identity.
    source_tier: u8,
    source_similarity: f64,
    intersection_count: usize,
    representative_match: bool,
    spatial_overlap: f64,
    peak_distance: f64,
    current_strength: f64,
    previous_id: u64,
}

fn quantwheel_match_candidate(
    current_index: usize,
    current: &GexZone,
    current_source: Option<&ZoneSourceIdentity>,
    previous_index: usize,
    previous: &GexZone,
    previous_source: Option<&ZoneSourceIdentity>,
    spot: f64,
) -> Option<QuantWheelMatchCandidate> {
    if previous.sign != current.sign {
        return None;
    }
    let (source_tier, source_similarity, intersection_count, representative_match) =
        match (previous_source, current_source) {
            (Some(previous), Some(current)) => {
                if previous.members == current.members {
                    (3, 1.0, previous.members.len(), true)
                } else {
                    let intersection_count = previous
                        .members
                        .iter()
                        .filter(|member| current.members.binary_search(member).is_ok())
                        .count();
                    let union_count =
                        previous.members.len() + current.members.len() - intersection_count;
                    let jaccard = intersection_count as f64 / union_count.max(1) as f64;
                    let representative_match = previous.representative == current.representative;
                    if jaccard >= 0.50 {
                        (2, jaccard, intersection_count, representative_match)
                    } else if representative_match {
                        (1, jaccard, intersection_count, true)
                    } else {
                        // Explicit but unrelated source clusters must never match
                        // merely because their mapped target regions overlap.
                        return None;
                    }
                }
            }
            _ if zone_matches(previous, current, spot) => (0, 0.0, 0, false),
            _ => return None,
        };
    Some(QuantWheelMatchCandidate {
        current_index,
        previous_index,
        source_tier,
        source_similarity,
        intersection_count,
        representative_match,
        spatial_overlap: zone_overlap_ratio(previous, current),
        peak_distance: (previous.peak_price - current.peak_price).abs(),
        current_strength: current.absolute_gex_1pct,
        previous_id: previous.id,
    })
}

fn assign_quantwheel_zone_ids(
    current: &mut [GexZone],
    previous: &[GexZone],
    spot: f64,
) -> FxHashSet<usize> {
    let current_sources = current.iter().map(zone_source_identity).collect::<Vec<_>>();
    let previous_sources = previous
        .iter()
        .map(zone_source_identity)
        .collect::<Vec<_>>();
    let mut candidates = Vec::new();
    for (current_index, zone) in current.iter().enumerate() {
        for (previous_index, old) in previous.iter().enumerate() {
            if let Some(candidate) = quantwheel_match_candidate(
                current_index,
                zone,
                current_sources[current_index].as_ref(),
                previous_index,
                old,
                previous_sources[previous_index].as_ref(),
                spot,
            ) {
                candidates.push(candidate);
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.source_tier
            .cmp(&a.source_tier)
            .then_with(|| b.source_similarity.total_cmp(&a.source_similarity))
            .then_with(|| b.intersection_count.cmp(&a.intersection_count))
            .then_with(|| b.representative_match.cmp(&a.representative_match))
            .then_with(|| b.spatial_overlap.total_cmp(&a.spatial_overlap))
            .then_with(|| a.peak_distance.total_cmp(&b.peak_distance))
            .then_with(|| b.current_strength.total_cmp(&a.current_strength))
            .then_with(|| a.previous_id.cmp(&b.previous_id))
            .then_with(|| a.current_index.cmp(&b.current_index))
    });
    let mut used_current = FxHashSet::default();
    let mut used_previous = FxHashSet::default();
    for candidate in candidates {
        if used_current.insert(candidate.current_index)
            && used_previous.insert(candidate.previous_index)
        {
            current[candidate.current_index].id = previous[candidate.previous_index].id;
        }
    }
    used_previous
}

fn same_quantwheel_series(previous: &GexSnapshot, current: &GexSnapshot) -> bool {
    previous.provider == current.provider
        && previous.underlying == current.underlying
        && previous.expiry_filter == current.expiry_filter
        && previous.gamma_source == current.gamma_source
        && match (&previous.proxy, &current.proxy) {
            (Some(previous), Some(current)) => {
                previous.source_symbol == current.source_symbol
                    && previous.target_symbol == current.target_symbol
            }
            (None, None) => true,
            _ => false,
        }
}

pub fn build_gex_zone_frames(
    history: &[Arc<GexSnapshot>],
    bucket_ms: u64,
    config: &GexLevelsConfig,
) -> Vec<GexZoneFrame> {
    let bucket_ms = bucket_ms.max(1);
    let mut snapshots = BTreeMap::new();
    for snapshot in history {
        snapshots.insert(
            gex_bucket_start(snapshot.observed_at, bucket_ms),
            snapshot.as_ref(),
        );
    }
    let mut frames = Vec::with_capacity(snapshots.len());
    let mut previous: Vec<GexZone> = Vec::new();
    let mut previous_bucket = None;
    let mut track_history: FxHashMap<u64, Vec<(UnixMs, f32)>> = FxHashMap::default();

    for (bucket_start, snapshot) in snapshots {
        let consecutive = previous_bucket
            .is_some_and(|value: UnixMs| bucket_start.saturating_diff(value) == bucket_ms);
        if !consecutive {
            previous.clear();
        }
        let mut current = extract_gex_zones(
            snapshot,
            config.minimum_zone_strength,
            config.max_positive_zones,
            config.max_negative_zones,
        );
        let mut candidates = Vec::new();
        if consecutive {
            for (current_index, zone) in current.iter().enumerate() {
                for (previous_index, old) in previous.iter().enumerate() {
                    if zone_matches(old, zone, snapshot.source_spot) {
                        candidates.push((
                            current_index,
                            previous_index,
                            zone_overlap_ratio(old, zone),
                            (old.peak_price - zone.peak_price).abs(),
                            zone.absolute_gex_1pct,
                            old.id,
                        ));
                    }
                }
            }
        }
        candidates.sort_by(|a, b| {
            b.2.total_cmp(&a.2)
                .then_with(|| a.3.total_cmp(&b.3))
                .then_with(|| b.4.total_cmp(&a.4))
                .then_with(|| a.5.cmp(&b.5))
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut used_current = FxHashSet::default();
        let mut used_previous = FxHashSet::default();
        for (current_index, previous_index, ..) in candidates {
            if used_current.insert(current_index) && used_previous.insert(previous_index) {
                current[current_index].id = previous[previous_index].id;
            }
        }
        for (ordinal, zone) in current.iter_mut().enumerate() {
            if zone.id == 0 {
                zone.id = deterministic_zone_id(bucket_start, zone, ordinal);
            }
            let lookback_ms = u64::from(config.persistent_lookback_minutes.clamp(1, 60)) * 60_000;
            let cutoff = bucket_start.saturating_sub(lookback_ms);
            let entries = track_history.entry(zone.id).or_default();
            entries.retain(|(time, _)| *time >= cutoff);
            let expected = (lookback_ms / bucket_ms).max(1) as f32;
            let presence_ratio = (entries.len() as f32 / expected).clamp(0.0, 1.0);
            let average_strength = if entries.is_empty() {
                0.0
            } else {
                entries.iter().map(|(_, strength)| *strength).sum::<f32>() / entries.len() as f32
            };
            zone.persistence_score =
                (0.50 * zone.normalized_strength + 0.30 * presence_ratio + 0.20 * average_strength)
                    .clamp(0.0, 1.0);
            entries.push((bucket_start, zone.normalized_strength));
        }
        if consecutive {
            for (index, zone) in previous.iter().enumerate() {
                if used_previous.contains(&index) {
                    continue;
                }
                let missing = zone.missing_buckets.saturating_add(1);
                if missing < config.fade_buckets.clamp(1, 3) {
                    let mut fading = zone.clone();
                    fading.state = GexZoneState::Fading;
                    fading.missing_buckets = missing;
                    current.push(fading);
                }
            }
        }
        current.retain(|zone| {
            zone.normalized_strength >= config.minimum_zone_strength
                || zone.persistence_score >= 0.25
                || zone.state == GexZoneState::Fading
        });
        limit_tracked_zones(
            &mut current,
            GexZoneSign::Positive,
            config.max_positive_zones,
        );
        limit_tracked_zones(
            &mut current,
            GexZoneSign::Negative,
            config.max_negative_zones,
        );
        current.sort_by_key(|zone| zone.id);
        frames.push(GexZoneFrame {
            bucket_start,
            interval_end: Some(bucket_start.saturating_add(bucket_ms)),
            source_spot: snapshot.source_spot,
            zones: current.clone().into(),
        });
        previous = current;
        previous_bucket = Some(bucket_start);
    }
    frames
}

/// Builds knowledge-time intervals for QuantWheel observations.
///
/// Unlike [`build_gex_zone_frames`], this function never rounds, buckets, or
/// deduplicates observations. Each accepted observation starts at its exact
/// local response-completion timestamp and ends at the next observation. The
/// final interval is deliberately open-ended.
pub fn build_quantwheel_gex_intervals(
    history: &[Arc<GexSnapshot>],
    config: &GexLevelsConfig,
) -> Vec<GexZoneFrame> {
    let mut snapshots = history.iter().enumerate().collect::<Vec<_>>();
    snapshots.sort_by(|(left_index, left), (right_index, right)| {
        left.observed_at
            .cmp(&right.observed_at)
            .then_with(|| left_index.cmp(right_index))
    });
    let mut frames = Vec::with_capacity(snapshots.len());
    let mut previous: Vec<GexZone> = Vec::new();
    let mut track_history: FxHashMap<u64, Vec<(UnixMs, f32)>> = FxHashMap::default();

    for (index, (_, snapshot)) in snapshots.iter().enumerate() {
        let start = snapshot.observed_at;
        let end = snapshots.get(index + 1).map(|(_, next)| next.observed_at);
        if index > 0 && !same_quantwheel_series(snapshots[index - 1].1, snapshot) {
            previous.clear();
        }
        let mut current = extract_gex_zones(
            snapshot,
            config.minimum_zone_strength,
            config.max_positive_zones,
            config.max_negative_zones,
        );
        let used_previous =
            assign_quantwheel_zone_ids(&mut current, &previous, snapshot.source_spot);
        let lookback_ms = u64::from(config.persistent_lookback_minutes.clamp(1, 60)) * 60_000;
        let cutoff = start.saturating_sub(lookback_ms);
        let expected_observations = snapshots[..=index]
            .iter()
            .filter(|(_, value)| value.observed_at >= cutoff)
            .count()
            .max(1) as f32;
        for (ordinal, zone) in current.iter_mut().enumerate() {
            if zone.id == 0 {
                zone.id = deterministic_zone_id(start, zone, ordinal);
            }
            let entries = track_history.entry(zone.id).or_default();
            entries.retain(|(time, _)| *time >= cutoff);
            let presence_ratio = (entries.len() as f32 / expected_observations).clamp(0.0, 1.0);
            let average_strength = if entries.is_empty() {
                0.0
            } else {
                entries.iter().map(|(_, strength)| *strength).sum::<f32>() / entries.len() as f32
            };
            zone.persistence_score =
                (0.50 * zone.normalized_strength + 0.30 * presence_ratio + 0.20 * average_strength)
                    .clamp(0.0, 1.0);
            entries.push((start, zone.normalized_strength));
        }
        for (previous_index, zone) in previous.iter().enumerate() {
            if used_previous.contains(&previous_index) {
                continue;
            }
            let missing = zone.missing_buckets.saturating_add(1);
            if missing < config.fade_buckets.clamp(1, 3) {
                let mut fading = zone.clone();
                fading.state = GexZoneState::Fading;
                fading.missing_buckets = missing;
                current.push(fading);
            }
        }
        current.retain(|zone| {
            zone.normalized_strength >= config.minimum_zone_strength
                || zone.persistence_score >= 0.25
                || zone.state == GexZoneState::Fading
        });
        limit_tracked_zones(
            &mut current,
            GexZoneSign::Positive,
            config.max_positive_zones,
        );
        limit_tracked_zones(
            &mut current,
            GexZoneSign::Negative,
            config.max_negative_zones,
        );
        current.sort_by_key(|zone| zone.id);
        frames.push(GexZoneFrame {
            bucket_start: start,
            interval_end: end,
            source_spot: snapshot.source_spot,
            zones: current.clone().into(),
        });
        previous = current;
    }
    frames
}

/// Builds temporal exposure-heatmap runs from zone frames.
///
/// Every band gets symmetric, non-overlapping vertical bounds derived from
/// adjacent strike spacing and the frame's median spacing. Runs merge only when
/// the previous run ends exactly at the next frame's `bucket_start` and the
/// band attributes remain equivalent. Open intervals (`end: None`) never merge.
pub fn build_gex_heatmap_runs(
    frames: &[GexZoneFrame],
    tolerance_percent: f32,
) -> Vec<GexHeatmapCellRun> {
    let tolerance = if tolerance_percent.is_finite() {
        f64::from(tolerance_percent.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let mut ordered_frames = frames.iter().collect::<Vec<_>>();
    ordered_frames.sort_by(|a, b| {
        a.bucket_start
            .cmp(&b.bucket_start)
            .then_with(|| a.interval_end.cmp(&b.interval_end))
    });

    let mut runs: Vec<GexHeatmapCellRun> = Vec::new();

    for frame in ordered_frames {
        let mut entries = frame
            .zones
            .iter()
            .flat_map(|zone| zone.bands.iter().map(move |band| (zone, band)))
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| {
            a.1.strike
                .total_cmp(&b.1.strike)
                .then_with(|| a.0.sign.cmp(&b.0.sign))
        });
        if entries.is_empty() {
            continue;
        }

        let gaps = entries
            .windows(2)
            .map(|pair| pair[1].1.strike - pair[0].1.strike)
            .filter(|gap| gap.is_finite() && *gap > 0.0)
            .collect::<Vec<_>>();
        // Duplicate strikes are filtered out of interval neighbors below so
        // every band keeps a positive symmetric half-width.
        let widths = entries
            .iter()
            .map(|(_, band)| band.upper_price - band.lower_price)
            .filter(|width| width.is_finite() && *width > 0.0)
            .collect::<Vec<_>>();
        let median_gap = median(&gaps)
            .or_else(|| median(&widths))
            .unwrap_or_else(|| {
                if frame.source_spot.is_finite() && frame.source_spot > 0.0 {
                    frame.source_spot * 0.002
                } else {
                    0.0
                }
            });
        let max_half_width = (median_gap * 0.5).max(0.0);
        let count = entries.len();

        for (index, (zone, band)) in entries.iter().enumerate() {
            let strike = band.strike;
            let left_gap = (index > 0).then(|| strike - entries[index - 1].1.strike);
            let right_gap = (index + 1 < count).then(|| entries[index + 1].1.strike - strike);
            let neighbor_half = |gap: Option<f64>| {
                gap.filter(|value| value.is_finite() && *value > 0.0)
                    .map(|value| value * 0.5)
            };
            let half_width = match (neighbor_half(left_gap), neighbor_half(right_gap)) {
                (Some(left), Some(right)) => left.min(right),
                (Some(half), None) | (None, Some(half)) => half,
                (None, None) => {
                    let band_half = (band.upper_price - band.lower_price) * 0.5;
                    if band_half.is_finite() && band_half > 0.0 {
                        band_half
                    } else {
                        max_half_width
                    }
                }
            }
            .min(max_half_width)
            .max(0.0);
            let lower_price = (strike - half_width).max(f64::MIN_POSITIVE);
            let upper_price = (strike + half_width).max(strike);
            let is_peak = zone.peak_price.to_bits() == band.strike.to_bits();

            let matched = runs.iter_mut().rev().find(|run| {
                run.end == Some(frame.bucket_start)
                    && heatmap_runs_equivalent(run, zone, band, is_peak, tolerance)
            });
            if let Some(run) = matched {
                run.end = frame.interval_end;
                run.persistence_score = run.persistence_score.max(zone.persistence_score);
                run.observed_at = zone.observed_at;
                continue;
            }

            runs.push(GexHeatmapCellRun {
                start: frame.bucket_start,
                end: frame.interval_end,
                observed_at: zone.observed_at,
                strike,
                lower_price,
                upper_price,
                net_gex_1pct: band.net_gex_1pct,
                normalized_strength: band.normalized_strength,
                persistence_score: zone.persistence_score,
                sign: zone.sign,
                state: zone.state,
                missing_buckets: zone.missing_buckets,
                is_peak,
                dominant_expiry: zone.dominant_expiry,
                gamma_provenance: zone.gamma_provenance,
                source_strike: band.source_strike,
            });
        }
    }

    runs.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.strike.total_cmp(&b.strike))
            .then_with(|| a.lower_price.total_cmp(&b.lower_price))
            .then_with(|| {
                a.source_strike
                    .map(f64::to_bits)
                    .cmp(&b.source_strike.map(f64::to_bits))
            })
    });
    runs
}

fn heatmap_runs_equivalent(
    run: &GexHeatmapCellRun,
    zone: &GexZone,
    band: &GexZoneBand,
    is_peak: bool,
    tolerance: f64,
) -> bool {
    if run.sign != zone.sign
        || run.state != zone.state
        || run.missing_buckets != zone.missing_buckets
        || run.is_peak != is_peak
    {
        return false;
    }
    let strength_delta = (run.normalized_strength - band.normalized_strength).abs();
    if !strength_delta.is_finite() || strength_delta > 0.04 {
        return false;
    }
    match (run.source_strike, band.source_strike) {
        (Some(previous), Some(current)) => previous.to_bits() == current.to_bits(),
        _ => {
            let scale = run.strike.abs().max(band.strike.abs()).max(f64::EPSILON);
            (run.strike - band.strike).abs() / scale <= tolerance
        }
    }
}

fn limit_tracked_zones(zones: &mut Vec<GexZone>, sign: GexZoneSign, limit: u8) {
    let mut ranked = zones
        .iter()
        .enumerate()
        .filter(|(_, zone)| zone.sign == sign)
        .map(|(index, zone)| {
            (
                index,
                zone.persistence_score,
                zone.normalized_strength,
                zone.absolute_gex_1pct,
                zone.id,
            )
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.total_cmp(&a.2))
            .then_with(|| b.3.total_cmp(&a.3))
            .then_with(|| a.4.cmp(&b.4))
    });
    let keep = ranked
        .into_iter()
        .take(usize::from(limit.clamp(1, 6)))
        .map(|value| value.0)
        .collect::<FxHashSet<_>>();
    let mut index = 0usize;
    zones.retain(|zone| {
        let retain = zone.sign != sign || keep.contains(&index);
        index += 1;
        retain
    });
}

fn deterministic_zone_id(bucket: UnixMs, zone: &GexZone, ordinal: usize) -> u64 {
    let sign = match zone.sign {
        GexZoneSign::Positive => 0x9e37_79b9_7f4a_7c15,
        GexZoneSign::Negative => 0xc2b2_ae3d_27d4_eb4f,
    };
    let mut value = bucket.as_u64() ^ zone.peak_price.to_bits().rotate_left(17) ^ sign;
    value ^= (ordinal as u64).wrapping_mul(0x1000_0000_01b3);
    value = value.wrapping_mul(0xff51_afd7_ed55_8ccd);
    value ^ (value >> 33)
}

pub fn gex_percentile_95(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    let mut values = values
        .into_iter()
        .map(f64::abs)
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect::<Vec<_>>();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let index = ((values.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(values.len() - 1);
    values.get(index).copied()
}

pub fn gex_bucket_start(timestamp: UnixMs, bucket_ms: u64) -> UnixMs {
    let bucket_ms = bucket_ms.max(1);
    UnixMs::new(timestamp.as_u64() / bucket_ms * bucket_ms)
}

pub fn dominant_expiry(values: &[GexExpiryStrike], strike: f64) -> Option<(UnixMs, f64)> {
    let matching = values
        .iter()
        .filter(|value| value.strike.to_bits() == strike.to_bits());
    let total = matching
        .clone()
        .map(|value| value.absolute_gamma_1pct)
        .sum::<f64>();
    let dominant = matching.max_by(|a, b| {
        a.absolute_gamma_1pct
            .total_cmp(&b.absolute_gamma_1pct)
            .then_with(|| b.expiration.cmp(&a.expiration))
    })?;
    let share = if total > 0.0 {
        (dominant.absolute_gamma_1pct / total).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some((dominant.expiration, share))
}
