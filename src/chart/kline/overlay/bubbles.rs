use super::super::draw_cluster_text;
use super::{ChartMapping, OverlayViewport};
use crate::chart::PlotData;
use crate::style;
use chrono::{Datelike, TimeZone, Timelike};
use data::chart::kline::{
    BubbleColorMode, BubbleLabelMode, BubblePriceResponse, KlineDataPoint,
    StabilizedBubbleThreshold, VolumeBubbleCluster, VolumeBubbleConfig, VolumeBubbleSession,
    adaptive_bubble_threshold_baselines, apply_volume_bubble_budget, bubble_age_factor,
    classify_bubble_price_response, cluster_volume_bubble_trades, percentile,
};
use data::config::theme::mix_color;
use data::util::abbr_large_numbers;
use exchange::unit::{Price, PriceStep};
use exchange::{TickerInfo, UnixMs};
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Point, Size, Vector};
use std::cell::RefCell;

/// Rendering context shared by the volume-bubble build and draw passes.
pub(crate) struct VolumeBubbleRenderContext<'a, X, Y> {
    pub mapping: ChartMapping<X, Y>,
    pub viewport: OverlayViewport,
    pub palette: &'a Palette,
    pub config: &'a VolumeBubbleConfig,
    pub price_step: PriceStep,
    pub candle_width: f32,
    pub stabilized_threshold: &'a RefCell<StabilizedBubbleThreshold>,
    pub now: UnixMs,
}

/// Screen-space context for volume-bubble hit-testing, hover highlight, and tooltip.
pub(crate) struct VolumeBubbleHoverContext<'a> {
    pub viewport: OverlayViewport,
    pub translation: Vector,
    pub palette: &'a Palette,
    pub ticker_info: &'a TickerInfo,
    pub config: &'a VolumeBubbleConfig,
    pub cursor: Point,
    pub bounds: Size,
}

#[derive(Debug, Clone)]
pub struct RenderedVolumeBubble {
    pub cluster: VolumeBubbleCluster,
    pub center: Point,
    pub original_center: Point,
    pub radius_px: f32,
    pub fill_color: Color,
    pub border_color: Color,
    pub fill_alpha: f32,
    pub border_alpha: f32,
    pub label: Option<String>,
    pub age_factor: f32,
    pub price_response: BubblePriceResponse,
}

fn volume_bubble_color(
    bubble: &VolumeBubbleCluster,
    color_mode: BubbleColorMode,
    palette: &Palette,
) -> Color {
    let total_qty = bubble.total_qty.to_f64().max(f64::EPSILON);
    let delta = bubble.delta_qty.to_f64();
    let dominance = (delta.abs() / total_qty).clamp(0.0, 1.0) as f32;

    if dominance < 0.10 {
        return palette.background.strong.text;
    }

    match color_mode {
        BubbleColorMode::Delta => {
            let base = if delta > 0.0 {
                palette.success.strong.color
            } else {
                palette.danger.strong.color
            };
            mix_color(
                base,
                palette.background.base.color,
                0.55 + (dominance * 0.35),
            )
        }
        BubbleColorMode::DominantSide => {
            let base = if bubble.buy_qty >= bubble.sell_qty {
                palette.success.strong.color
            } else {
                palette.danger.strong.color
            };
            mix_color(base, palette.background.base.color, 0.55 + dominance * 0.35)
        }
    }
}

pub(crate) fn build_rendered_volume_bubbles<X, Y>(
    data_source: &PlotData<KlineDataPoint>,
    earliest: u64,
    latest: u64,
    ctx: &VolumeBubbleRenderContext<'_, X, Y>,
) -> Vec<RenderedVolumeBubble>
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let config = ctx.config;
    let scaling = ctx.viewport.scaling;
    let now = ctx.now;
    if scaling <= f32::EPSILON || config.max_bubbles_per_bar == 0 || latest < earliest {
        return Vec::new();
    }
    let mut clusters = Vec::new();
    match data_source {
        PlotData::TimeBased(timeseries) => {
            let timeframe_ms = timeseries.interval.to_milliseconds();
            let baseline_from =
                latest.saturating_sub(config.adaptive_window_minutes.max(1).saturating_mul(60_000));
            for (&candle_time, dp) in timeseries
                .datapoints
                .range(UnixMs::new(earliest.min(baseline_from))..=UnixMs::new(latest))
            {
                if config.use_raw_trades_when_available
                    && dp.trade_coverage == data::chart::kline::TradeCoverage::Complete
                    && !dp.trade_sequence.is_empty()
                {
                    clusters.extend(cluster_volume_bubble_trades(
                        &dp.trade_sequence,
                        candle_time,
                        timeframe_ms,
                        ctx.price_step,
                        config,
                    ));
                } else if dp.bubble_summary.algorithm_version
                    == data::chart::kline::BUBBLE_SUMMARY_ALGORITHM_VERSION
                {
                    clusters.extend(dp.bubble_summary.candidates.iter().copied());
                }
            }
        }
        PlotData::TickBased(_) => return Vec::new(),
    }
    let distribution = clusters
        .iter()
        .filter(|cluster| {
            cluster.last_time.as_u64()
                >= latest
                    .saturating_sub(config.adaptive_window_minutes.max(1).saturating_mul(60_000))
        })
        .map(|cluster| cluster.total_qty.to_f64())
        .collect::<Vec<_>>();
    let baseline_clusters = clusters
        .iter()
        .copied()
        .filter(|cluster| {
            cluster.last_time.as_u64()
                >= latest
                    .saturating_sub(config.adaptive_window_minutes.max(1).saturating_mul(60_000))
        })
        .collect::<Vec<_>>();
    let baselines = adaptive_bubble_threshold_baselines(&baseline_clusters, config, 20);
    let threshold = ctx
        .stabilized_threshold
        .borrow_mut()
        .update(baselines.combined.effective, now);
    let scale = threshold / baselines.combined.effective.max(f64::EPSILON);
    let buy_threshold = baselines.buy_dominant.effective * scale;
    let sell_threshold = baselines.sell_dominant.effective * scale;
    clusters.retain(|cluster| {
        cluster.candle_time.as_u64() >= earliest
            && cluster.candle_time.as_u64() <= latest
            && cluster.total_qty.to_f64()
                >= if cluster.buy_qty >= cluster.sell_qty {
                    buy_threshold
                } else {
                    sell_threshold
                }
    });
    let reference_p99 = percentile(&distribution, 99.0).unwrap_or(threshold.max(1.0));
    let mut clusters = apply_volume_bubble_budget(
        clusters,
        config,
        buy_threshold.min(sell_threshold).min(threshold),
    );
    clusters.sort_by_key(|cluster| (cluster.candle_time, cluster.weighted_time, cluster.id));
    let response_for = |cluster: &VolumeBubbleCluster| {
        let target = cluster
            .last_time
            .saturating_add(u64::from(config.price_response_horizon_seconds).saturating_mul(1_000));
        let horizon_elapsed = now >= target;
        let future_price = if horizon_elapsed {
            match data_source {
                PlotData::TimeBased(timeseries) => timeseries
                    .datapoints
                    .range(target..)
                    .next()
                    .map(|(_, point)| point.kline.close),
                PlotData::TickBased(_) => None,
            }
        } else {
            None
        };
        classify_bubble_price_response(cluster, future_price, horizon_elapsed, config)
    };

    let mut rendered = clusters
        .into_iter()
        .map(|cluster| {
            let radius_px = data::chart::kline::volume_bubble_radius(
                cluster.total_qty.to_f64(),
                threshold,
                reference_p99,
                config.min_radius_px,
                config.max_radius_px,
            );
            let original_center = Point::new(
                ctx.mapping.x(cluster.weighted_time.as_u64()),
                ctx.mapping.y(cluster.vwap_price),
            );
            let color = volume_bubble_color(&cluster, config.color_mode, ctx.palette);
            let age_factor = bubble_age_factor(
                now.as_u64().saturating_sub(cluster.last_time.as_u64()),
                config.age_fading,
            );
            let importance = (cluster.percentile_rank / 100.0).clamp(0.0, 1.0);
            let fill_alpha = if config.fill_enabled {
                (0.08 + 0.12 * importance) * config.fill_intensity * age_factor
            } else {
                0.0
            };
            let border_alpha = config.border_opacity * age_factor;
            let price_response = response_for(&cluster);
            let label = match config.label_mode {
                BubbleLabelMode::None => None,
                BubbleLabelMode::ExtremeOnly
                    if cluster.percentile_rank < config.label_percentile =>
                {
                    None
                }
                BubbleLabelMode::ExtremeOnly | BubbleLabelMode::All if radius_px >= 9.0 => {
                    Some(abbr_large_numbers(cluster.total_qty.to_f64()))
                }
                BubbleLabelMode::ExtremeOnly | BubbleLabelMode::All => None,
            };
            RenderedVolumeBubble {
                cluster,
                center: original_center,
                original_center,
                radius_px,
                fill_color: color,
                border_color: color,
                fill_alpha: fill_alpha.clamp(0.0, 1.0),
                border_alpha: border_alpha.clamp(0.0, 1.0),
                label,
                age_factor,
                price_response,
            }
        })
        .collect::<Vec<_>>();
    collision_layout(&mut rendered, ctx.candle_width, scaling, config);
    apply_label_budget(&mut rendered, config.max_labels_in_view);
    rendered
}

fn collision_layout(
    bubbles: &mut Vec<RenderedVolumeBubble>,
    candle_width: f32,
    scaling: f32,
    config: &VolumeBubbleConfig,
) {
    bubbles.sort_by(|left, right| {
        right
            .cluster
            .importance_score
            .total_cmp(&left.cluster.importance_score)
            .then_with(|| left.cluster.id.cmp(&right.cluster.id))
    });
    let max_offset = (8.0 / scaling).min(candle_width * 0.45);
    let offsets = [0.0, -0.5, 0.5, -1.0, 1.0];
    let mut accepted: Vec<RenderedVolumeBubble> = Vec::with_capacity(bubbles.len());
    for mut bubble in bubbles.drain(..) {
        let side_sign = if bubble.cluster.buy_qty >= bubble.cluster.sell_qty {
            1.0
        } else {
            -1.0
        };
        let position = offsets
            .into_iter()
            .map(|factor| factor * max_offset * side_sign)
            .find(|offset| {
                let center =
                    Point::new(bubble.original_center.x + offset, bubble.original_center.y);
                accepted.iter().all(|other| {
                    let dx = (center.x - other.center.x) * scaling;
                    let dy = (center.y - other.center.y) * scaling;
                    let required = config
                        .min_center_distance_px
                        .max((bubble.radius_px + other.radius_px) * 0.65);
                    dx.mul_add(dx, dy * dy).sqrt() >= required
                })
            });
        if let Some(offset) = position {
            bubble.center.x += offset;
            accepted.push(bubble);
        }
    }
    accepted.sort_by_key(|bubble| {
        (
            bubble.cluster.candle_time,
            bubble.cluster.weighted_time,
            bubble.cluster.id,
        )
    });
    *bubbles = accepted;
}

fn apply_label_budget(bubbles: &mut [RenderedVolumeBubble], budget: usize) {
    let mut indices = bubbles
        .iter()
        .enumerate()
        .filter(|(_, bubble)| bubble.label.is_some())
        .map(|(index, bubble)| (index, bubble.cluster.importance_score))
        .collect::<Vec<_>>();
    indices.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    for (index, _) in indices.into_iter().skip(budget) {
        bubbles[index].label = None;
    }
}

pub(crate) fn draw_rendered_volume_bubbles<X, Y>(
    frame: &mut canvas::Frame,
    bubbles: &[RenderedVolumeBubble],
    ctx: &VolumeBubbleRenderContext<'_, X, Y>,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let scaling = ctx.viewport.scaling;
    let palette = ctx.palette;
    let config = ctx.config;
    for bubble in bubbles {
        let radius = bubble.radius_px / scaling;
        if (bubble.center.x - bubble.original_center.x).abs() * scaling > 4.0 {
            frame.stroke(
                &Path::line(bubble.original_center, bubble.center),
                Stroke::default()
                    .with_color(bubble.border_color.scale_alpha(bubble.border_alpha * 0.45))
                    .with_width(0.7 / scaling),
            );
        }
        let circle = Path::circle(bubble.center, radius);
        if bubble.price_response == BubblePriceResponse::FollowThrough {
            frame.stroke(
                &Path::circle(bubble.center, radius + 2.5 / scaling),
                Stroke::default()
                    .with_color(bubble.border_color.scale_alpha(bubble.border_alpha * 0.28))
                    .with_width(1.0 / scaling),
            );
        }
        if config.three_dimensional {
            draw_three_dimensional_bubble(frame, bubble, radius, scaling);
        } else {
            frame.fill(&circle, bubble.fill_color.scale_alpha(bubble.fill_alpha));
        }
        frame.stroke(
            &circle,
            Stroke::default()
                .with_color(bubble.border_color.scale_alpha(bubble.border_alpha))
                .with_width(1.6 / scaling),
        );
        if bubble.price_response == BubblePriceResponse::Reversed {
            frame.fill(
                &Path::circle(
                    Point::new(
                        bubble.center.x + radius * 0.75,
                        bubble.center.y - radius * 0.75,
                    ),
                    1.8 / scaling,
                ),
                palette
                    .warning
                    .strong
                    .color
                    .scale_alpha(bubble.border_alpha),
            );
        }
        if let Some(label) = &bubble.label {
            draw_cluster_text(
                frame,
                label,
                bubble.center,
                (bubble.radius_px * 0.72).clamp(7.0, 10.0) / scaling,
                palette.background.base.text,
                Alignment::Center,
                Alignment::Center,
            );
        }
    }
}

fn draw_three_dimensional_bubble(
    frame: &mut canvas::Frame,
    bubble: &RenderedVolumeBubble,
    radius: f32,
    scaling: f32,
) {
    let shadow_offset = 2.5 / scaling;
    frame.fill(
        &Path::circle(
            Point::new(
                bubble.center.x + shadow_offset,
                bubble.center.y + shadow_offset * 1.25,
            ),
            radius * 1.02,
        ),
        Color::BLACK.scale_alpha(0.24 * bubble.age_factor),
    );

    let base_alpha = (bubble.fill_alpha * 2.4)
        .max(0.34 * bubble.age_factor)
        .clamp(0.0, 0.88);
    frame.fill(
        &Path::circle(bubble.center, radius),
        bubble.fill_color.scale_alpha(base_alpha),
    );

    // Layered highlights approximate a radial gradient while keeping the
    // bubbles in the existing canvas renderer.
    for (radius_factor, offset_factor, alpha) in
        [(0.72, 0.10, 0.16), (0.48, 0.22, 0.19), (0.22, 0.38, 0.28)]
    {
        let highlight_center = Point::new(
            bubble.center.x - radius * offset_factor,
            bubble.center.y - radius * offset_factor,
        );
        frame.fill(
            &Path::circle(highlight_center, radius * radius_factor),
            Color::WHITE.scale_alpha(alpha * bubble.age_factor),
        );
    }

    frame.stroke(
        &Path::circle(
            Point::new(
                bubble.center.x + radius * 0.08,
                bubble.center.y + radius * 0.10,
            ),
            radius * 0.84,
        ),
        Stroke::default()
            .with_color(Color::BLACK.scale_alpha(0.16 * bubble.age_factor))
            .with_width(0.8 / scaling),
    );
}

fn bubble_screen_center(
    bubble: &RenderedVolumeBubble,
    ctx: &VolumeBubbleHoverContext<'_>,
) -> Point {
    let center_x = ctx.viewport.region.width / 2.0;
    let center_y = ctx.viewport.region.height / 2.0;
    Point::new(
        center_x + (ctx.translation.x + bubble.center.x) * ctx.viewport.scaling,
        center_y + (ctx.translation.y + bubble.center.y) * ctx.viewport.scaling,
    )
}

pub(crate) fn hit_test_volume_bubbles<'a>(
    bubbles: &'a [RenderedVolumeBubble],
    ctx: &VolumeBubbleHoverContext<'_>,
) -> Option<&'a RenderedVolumeBubble> {
    bubbles
        .iter()
        .filter(|bubble| {
            let center = bubble_screen_center(bubble, ctx);
            let dx = ctx.cursor.x - center.x;
            let dy = ctx.cursor.y - center.y;
            dx.mul_add(dx, dy * dy) <= bubble.radius_px * bubble.radius_px
        })
        .max_by(|left, right| {
            left.cluster
                .importance_score
                .total_cmp(&right.cluster.importance_score)
                .then_with(|| right.cluster.id.cmp(&left.cluster.id))
        })
}

pub(crate) fn draw_hovered_volume_bubble(
    frame: &mut canvas::Frame,
    bubble: &RenderedVolumeBubble,
    ctx: &VolumeBubbleHoverContext<'_>,
) {
    let center = bubble_screen_center(bubble, ctx);
    let circle = Path::circle(center, bubble.radius_px + 2.0);
    frame.fill(
        &circle,
        bubble.fill_color.scale_alpha(
            (ctx.config.hover_opacity + (1.0 - bubble.age_factor) * 0.02).clamp(0.0, 1.0),
        ),
    );
    frame.stroke(
        &circle,
        Stroke::default()
            .with_color(bubble.border_color.scale_alpha(0.98))
            .with_width(2.0),
    );
}

fn bubble_tooltip_lines(
    bubble: &RenderedVolumeBubble,
    unit: &str,
    threshold_mode: data::chart::kline::BubbleThresholdMode,
) -> Vec<String> {
    let cluster = &bubble.cluster;
    let total = cluster.total_qty.to_f64();
    let dominance = cluster.buy_qty.abs_diff(cluster.sell_qty).to_f64() / total.max(f64::EPSILON);
    let heading = if dominance < 0.10 {
        "Mixed flow"
    } else if cluster.buy_qty > cluster.sell_qty {
        "Aggressive buys"
    } else {
        "Aggressive sells"
    };
    let duration = cluster
        .last_time
        .as_u64()
        .saturating_sub(cluster.first_time.as_u64());
    let timestamp = cluster
        .weighted_time
        .format_utc("%Y-%m-%d %H:%M:%S%.3f UTC")
        .unwrap_or_else(|| cluster.weighted_time.as_u64().to_string());
    let buy_share = cluster.buy_qty.to_f64() / total.max(f64::EPSILON) * 100.0;
    let sell_share = cluster.sell_qty.to_f64() / total.max(f64::EPSILON) * 100.0;
    vec![
        heading.to_string(),
        timestamp,
        format!("Total volume      {:.4} {unit}", total),
        format!("Buy volume        {:.4} {unit}", cluster.buy_qty.to_f64()),
        format!("Sell volume       {:.4} {unit}", cluster.sell_qty.to_f64()),
        format!("Flow split        {buy_share:.1}% buy / {sell_share:.1}% sell"),
        format!("Delta            {:+.4} {unit}", cluster.delta_qty.to_f64()),
        format!("Trades            {}", cluster.trade_count),
        format!(
            "Largest trade     {:.4} {unit}",
            cluster.largest_trade_qty.to_f64()
        ),
        format!("VWAP              {:.4}", cluster.vwap_price.to_f64()),
        format!("Duration          {duration} ms"),
        format!(
            "Relative size     {:.1} percentile",
            cluster.percentile_rank
        ),
        format!("Threshold mode    {threshold_mode}"),
        format!("Price response    {:?}", bubble.price_response),
    ]
}

pub(crate) fn draw_volume_bubble_tooltip(
    frame: &mut canvas::Frame,
    bubble: &RenderedVolumeBubble,
    ctx: &VolumeBubbleHoverContext<'_>,
) {
    let symbol = ctx.ticker_info.ticker.display_symbol().unwrap_or("units");
    let unit = ["USDT", "USDC", "USD", "BTC", "ETH"]
        .into_iter()
        .find_map(|quote| symbol.strip_suffix(quote))
        .filter(|base| !base.is_empty())
        .unwrap_or("units");
    let lines = bubble_tooltip_lines(bubble, unit, ctx.config.threshold_mode);
    let width = 330.0;
    let line_height = 17.0;
    let height = line_height * lines.len() as f32 + 12.0;
    let x = if ctx.cursor.x + width + 14.0 <= ctx.bounds.width {
        ctx.cursor.x + 14.0
    } else {
        ctx.cursor.x - width - 14.0
    }
    .clamp(8.0, (ctx.bounds.width - width - 8.0).max(8.0));
    let y = (ctx.cursor.y - height * 0.5).clamp(8.0, (ctx.bounds.height - height - 8.0).max(8.0));
    frame.fill_rectangle(
        Point::new(x, y),
        Size::new(width, height),
        ctx.palette.background.weakest.color.scale_alpha(0.96),
    );
    for (index, line) in lines.into_iter().enumerate() {
        frame.fill_text(canvas::Text {
            content: line,
            position: Point::new(x + 8.0, y + 6.0 + index as f32 * line_height),
            size: iced::Pixels(if index == 0 { 13.0 } else { 12.0 }),
            color: if index == 0 {
                bubble.border_color
            } else {
                ctx.palette.background.base.text
            },
            font: style::AZERET_MONO,
            ..canvas::Text::default()
        });
    }
}

fn current_volume_bubble_session_start_ms(
    now: chrono::DateTime<chrono::Utc>,
    session: VolumeBubbleSession,
) -> UnixMs {
    let rome_now = now.with_timezone(&chrono_tz::Europe::Rome);
    let active_session = match session {
        VolumeBubbleSession::Auto => {
            let minutes_since_midnight = rome_now.hour() * 60 + rome_now.minute();
            match minutes_since_midnight {
                0..540 => VolumeBubbleSession::Asian,
                540..930 => VolumeBubbleSession::London,
                _ => VolumeBubbleSession::NewYork,
            }
        }
        selected => selected,
    };

    let (hour, minute) = match active_session {
        VolumeBubbleSession::Auto => unreachable!("auto session is resolved above"),
        VolumeBubbleSession::Asian => (0, 0),
        VolumeBubbleSession::London => (9, 0),
        VolumeBubbleSession::NewYork => (15, 30),
    };

    let session_start = chrono_tz::Europe::Rome
        .with_ymd_and_hms(
            rome_now.year(),
            rome_now.month(),
            rome_now.day(),
            hour,
            minute,
            0,
        )
        .earliest()
        .unwrap_or(rome_now)
        .with_timezone(&chrono::Utc);

    UnixMs::new(session_start.timestamp_millis().max(0) as u64)
}

pub(crate) fn volume_bubble_effective_range(
    kline_latest: UnixMs,
    timeframe_ms: u64,
    now: UnixMs,
    config: &VolumeBubbleConfig,
) -> Option<(UnixMs, UnixMs)> {
    let window_to = kline_latest.saturating_add(timeframe_ms).min(now);
    let window_from =
        window_to.saturating_sub(config.history_window_minutes.max(1).saturating_mul(60_000));
    let at_window_end =
        chrono::DateTime::from_timestamp_millis(window_to.saturating_sub(1).as_u64() as i64)?;
    let session_start = current_volume_bubble_session_start_ms(at_window_end, config.session);
    let effective_from = window_from.max(session_start);
    (effective_from < window_to).then_some((effective_from, window_to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::unit::Qty;
    use iced::Rectangle;

    fn test_palette() -> Palette {
        *iced::Theme::Dark.palette()
    }

    fn rendered_test_bubble(id: u64, x: f32, y: f32, importance: f32) -> RenderedVolumeBubble {
        let qty = Qty::from_f64(10.0 + f64::from(importance));
        RenderedVolumeBubble {
            cluster: VolumeBubbleCluster {
                id,
                candle_time: UnixMs::new(60_000),
                first_time: UnixMs::new(61_000 + id),
                last_time: UnixMs::new(61_100 + id),
                weighted_time: UnixMs::new(61_050 + id),
                vwap_price: Price::from_f64(100.0),
                total_qty: qty,
                buy_qty: qty,
                sell_qty: Qty::ZERO,
                delta_qty: qty,
                trade_count: 2,
                largest_trade_qty: Qty::from_f64(7.0),
                percentile_rank: 98.7,
                importance_score: importance,
            },
            center: Point::new(x, y),
            original_center: Point::new(x, y),
            radius_px: 8.0,
            fill_color: Color::from_rgb(0.2, 0.8, 0.3),
            border_color: Color::from_rgb(0.2, 0.8, 0.3),
            fill_alpha: 0.12,
            border_alpha: 0.9,
            label: Some("10".into()),
            age_factor: 1.0,
            price_response: BubblePriceResponse::Neutral,
        }
    }

    fn cluster_with_flow(buy: f64, sell: f64, delta: f64) -> VolumeBubbleCluster {
        VolumeBubbleCluster {
            id: 1,
            candle_time: UnixMs::new(60_000),
            first_time: UnixMs::new(61_000),
            last_time: UnixMs::new(62_000),
            weighted_time: UnixMs::new(61_500),
            vwap_price: Price::from_f64(100.0),
            total_qty: Qty::from_f64(buy + sell),
            buy_qty: Qty::from_f64(buy),
            sell_qty: Qty::from_f64(sell),
            delta_qty: Qty::from_f64(delta),
            trade_count: 2,
            largest_trade_qty: Qty::from_f64(buy.max(sell)),
            percentile_rank: 95.0,
            importance_score: 1.0,
        }
    }

    fn hover_context<'a>(
        palette: &'a Palette,
        config: &'a VolumeBubbleConfig,
        ticker_info: &'a TickerInfo,
        cursor: Point,
        bounds: Size,
    ) -> VolumeBubbleHoverContext<'a> {
        VolumeBubbleHoverContext {
            viewport: OverlayViewport::new(Rectangle::new(Point::ORIGIN, bounds), 1.0),
            translation: Vector::new(0.0, 0.0),
            palette,
            ticker_info,
            config,
            cursor,
            bounds,
        }
    }

    #[test]
    fn bubble_window_uses_latest_candle_end_and_fixed_history() {
        let now = chrono::Utc
            .with_ymd_and_hms(2026, 1, 15, 12, 0, 0)
            .single()
            .unwrap();
        let now = UnixMs::new(now.timestamp_millis() as u64);
        let config = VolumeBubbleConfig::default();
        let range = volume_bubble_effective_range(now.saturating_sub(30_000), 60_000, now, &config)
            .unwrap();
        assert_eq!(range.1, now);
        assert_eq!(range.0, now.saturating_sub(30 * 60_000));
    }

    #[test]
    fn bubble_color_marks_mixed_flow_and_respects_delta_vs_dominant_side_modes() {
        let palette = test_palette();

        let mixed = cluster_with_flow(50.0, 50.0, 0.0);
        assert_eq!(
            volume_bubble_color(&mixed, BubbleColorMode::Delta, &palette),
            palette.background.strong.text
        );

        let buy_dominant = cluster_with_flow(90.0, 10.0, 80.0);
        let dominance = (80.0_f64 / 100.0) as f32;
        let expected_buy_delta = mix_color(
            palette.success.strong.color,
            palette.background.base.color,
            0.55 + dominance * 0.35,
        );
        assert_eq!(
            volume_bubble_color(&buy_dominant, BubbleColorMode::Delta, &palette),
            expected_buy_delta
        );
        assert_eq!(
            volume_bubble_color(&buy_dominant, BubbleColorMode::DominantSide, &palette),
            expected_buy_delta
        );

        let sell_dominant = cluster_with_flow(10.0, 90.0, -80.0);
        let expected_sell_delta = mix_color(
            palette.danger.strong.color,
            palette.background.base.color,
            0.55 + dominance * 0.35,
        );
        assert_eq!(
            volume_bubble_color(&sell_dominant, BubbleColorMode::Delta, &palette),
            expected_sell_delta
        );

        // Delta mode follows the signed delta; dominant-side mode follows buy/sell quantities.
        let split_flow = cluster_with_flow(60.0, 40.0, -20.0);
        let split_dominance = (20.0_f64 / 100.0) as f32;
        let expected_split_delta = mix_color(
            palette.danger.strong.color,
            palette.background.base.color,
            0.55 + split_dominance * 0.35,
        );
        let expected_split_dominant = mix_color(
            palette.success.strong.color,
            palette.background.base.color,
            0.55 + split_dominance * 0.35,
        );
        assert_eq!(
            volume_bubble_color(&split_flow, BubbleColorMode::Delta, &palette),
            expected_split_delta
        );
        assert_eq!(
            volume_bubble_color(&split_flow, BubbleColorMode::DominantSide, &palette),
            expected_split_dominant
        );
    }

    #[test]
    fn collision_layout_is_horizontal_bounded_and_deterministic() {
        let config = VolumeBubbleConfig::default();
        let original = vec![
            rendered_test_bubble(1, 10.0, 20.0, 2.0),
            rendered_test_bubble(2, 10.0, 20.0, 1.0),
        ];
        let mut first = original.clone();
        let mut second = original;
        collision_layout(&mut first, 30.0, 1.0, &config);
        collision_layout(&mut second, 30.0, 1.0, &config);
        assert_eq!(first.len(), second.len());
        assert_eq!(
            first
                .iter()
                .map(|b| (b.cluster.id, b.center.x, b.center.y))
                .collect::<Vec<_>>(),
            second
                .iter()
                .map(|b| (b.cluster.id, b.center.x, b.center.y))
                .collect::<Vec<_>>()
        );
        assert!(
            first
                .iter()
                .all(|bubble| bubble.center.y == bubble.original_center.y)
        );
        assert!(
            first
                .iter()
                .all(|bubble| (bubble.center.x - bubble.original_center.x).abs() <= 8.0)
        );
    }

    #[test]
    fn collision_excludes_less_important_when_no_space() {
        let config = VolumeBubbleConfig {
            min_center_distance_px: 100.0,
            ..VolumeBubbleConfig::default()
        };
        let mut bubbles = vec![
            rendered_test_bubble(1, 10.0, 20.0, 2.0),
            rendered_test_bubble(2, 10.0, 20.0, 1.0),
        ];
        collision_layout(&mut bubbles, 2.0, 1.0, &config);
        assert_eq!(bubbles.len(), 1);
        assert_eq!(bubbles[0].cluster.id, 1);
    }

    #[test]
    fn hit_test_prefers_visually_dominant_bubble_and_tooltip_has_core_values() {
        let palette = test_palette();
        let config = VolumeBubbleConfig::default();
        let ticker_info = TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let bubbles = vec![
            rendered_test_bubble(1, 0.0, 0.0, 1.0),
            rendered_test_bubble(2, 0.0, 0.0, 2.0),
        ];
        let hover = hover_context(
            &palette,
            &config,
            &ticker_info,
            Point::new(50.0, 50.0),
            Size::new(100.0, 100.0),
        );
        let hit = hit_test_volume_bubbles(&bubbles, &hover).unwrap();
        assert_eq!(hit.cluster.id, 2);
        let lines =
            bubble_tooltip_lines(hit, "BTC", data::chart::kline::BubbleThresholdMode::Hybrid);
        let text = lines.join("\n");
        assert!(text.contains("Total volume"));
        assert!(text.contains("Delta"));
        assert!(text.contains("Trades"));
        assert!(text.contains("98.7 percentile"));

        let miss = hover_context(
            &palette,
            &config,
            &ticker_info,
            Point::new(90.0, 90.0),
            Size::new(100.0, 100.0),
        );
        assert!(hit_test_volume_bubbles(&bubbles, &miss).is_none());
    }

    #[test]
    fn label_budget_keeps_only_most_important() {
        let mut bubbles = vec![
            rendered_test_bubble(1, 0.0, 0.0, 1.0),
            rendered_test_bubble(2, 20.0, 0.0, 3.0),
            rendered_test_bubble(3, 40.0, 0.0, 2.0),
        ];
        apply_label_budget(&mut bubbles, 1);
        assert_eq!(
            bubbles
                .iter()
                .filter(|bubble| bubble.label.is_some())
                .count(),
            1
        );
        assert!(
            bubbles
                .iter()
                .find(|bubble| bubble.cluster.id == 2)
                .unwrap()
                .label
                .is_some()
        );
    }
}
