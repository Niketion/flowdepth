use super::super::draw_cluster_text;
use super::{ChartMapping, align_session_start};
use crate::chart::PlotData;
use data::chart::kline::{KlineDataPoint, VwapConfig};
use exchange::UnixMs;
use exchange::unit::Price;
use iced::theme::Palette;
use iced::widget::canvas::{self, Stroke};
use iced::{Alignment, Color, Point};

#[derive(Debug, Clone, Copy)]
struct VwapPoint {
    time: u64,
    value: Price,
    upper: Price,
    lower: Price,
}

fn build_vwap_sessions(
    data_source: &PlotData<KlineDataPoint>,
    earliest: u64,
    latest: u64,
    config: &VwapConfig,
) -> Vec<Vec<VwapPoint>> {
    let PlotData::TimeBased(timeseries) = data_source else {
        return Vec::new();
    };
    let anchor_ms = config.anchor.milliseconds();
    let from = align_session_start(earliest, anchor_ms);
    let mut sessions = Vec::<Vec<VwapPoint>>::new();
    let mut active_session = None;
    let mut sum_volume = 0.0;
    let mut sum_price_volume = 0.0;
    let mut sum_price_squared_volume = 0.0;

    for (_, dp) in timeseries
        .datapoints
        .range(UnixMs::new(from)..=UnixMs::new(latest))
    {
        let session = align_session_start(dp.kline.time.as_u64(), anchor_ms);
        if active_session != Some(session) {
            active_session = Some(session);
            sum_volume = 0.0;
            sum_price_volume = 0.0;
            sum_price_squared_volume = 0.0;
            sessions.push(Vec::new());
        }
        for (price, trades) in &dp.footprint.trades {
            let volume = trades.total_qty().to_f64();
            let price = price.to_f64();
            sum_volume += volume;
            sum_price_volume += price * volume;
            sum_price_squared_volume += price * price * volume;
        }
        if sum_volume <= 0.0 {
            continue;
        }
        let vwap = sum_price_volume / sum_volume;
        let variance = (sum_price_squared_volume / sum_volume - vwap * vwap).max(0.0);
        let band = variance.sqrt() * f64::from(config.band_multiplier.max(0.0));
        if let Some(points) = sessions.last_mut() {
            points.push(VwapPoint {
                time: dp.kline.time.as_u64(),
                value: Price::from_f64(vwap),
                upper: Price::from_f64(vwap + band),
                lower: Price::from_f64(vwap - band),
            });
        }
    }
    sessions.retain(|points| !points.is_empty());
    sessions
}

pub(crate) fn draw_vwap_overlay<X, Y>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    earliest: u64,
    latest: u64,
    mapping: &ChartMapping<X, Y>,
    config: &VwapConfig,
    palette: &Palette,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let sessions = build_vwap_sessions(data_source, earliest, latest, config);
    let vwap_color = palette.warning.strong.color.scale_alpha(0.96);
    let band_color = palette.secondary.strong.color.scale_alpha(0.62);
    for points in sessions {
        let draw_series = |frame: &mut canvas::Frame,
                           select: fn(&VwapPoint) -> Price,
                           color: Color,
                           width: f32| {
            let mut builder = canvas::path::Builder::new();
            if let Some(first) = points.first() {
                builder.move_to(Point::new(mapping.x(first.time), mapping.y(select(first))));
                for point in points.iter().skip(1) {
                    builder.line_to(Point::new(mapping.x(point.time), mapping.y(select(point))));
                }
                frame.stroke(
                    &builder.build(),
                    Stroke::default().with_color(color).with_width(width),
                );
            }
        };
        draw_series(
            frame,
            |point| point.value,
            vwap_color,
            config.line_width.clamp(0.5, 5.0),
        );
        if config.show_bands {
            draw_series(frame, |point| point.upper, band_color, 0.8);
            draw_series(frame, |point| point.lower, band_color, 0.8);
        }
        if config.show_labels
            && let Some(last) = points.last()
        {
            let x = mapping.x(last.time) + 2.0;
            draw_cluster_text(
                frame,
                "VWAP",
                Point::new(x, mapping.y(last.value)),
                7.0,
                vwap_color,
                Alignment::Start,
                Alignment::Center,
            );
            if config.show_bands {
                draw_cluster_text(
                    frame,
                    "+σ",
                    Point::new(x, mapping.y(last.upper)),
                    7.0,
                    band_color,
                    Alignment::Start,
                    Alignment::Center,
                );
                draw_cluster_text(
                    frame,
                    "-σ",
                    Point::new(x, mapping.y(last.lower)),
                    7.0,
                    band_color,
                    Alignment::Start,
                    Alignment::Center,
                );
            }
        }
    }
}

pub(crate) fn vwap_required_from(
    target_to: UnixMs,
    visible_earliest: UnixMs,
    anchor_ms: u64,
) -> UnixMs {
    let last_real_ms = target_to.saturating_sub(1).as_u64();
    let current_session = align_session_start(last_real_ms, anchor_ms);
    let visible_session =
        align_session_start(visible_earliest.as_u64().min(last_real_ms), anchor_ms);
    UnixMs::new(current_session.min(visible_session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vwap_daily_always_starts_at_current_session_open() {
        let day = 86_400_000;
        let target_to = UnixMs::new(2 * day + 12 * 60 * 60_000);
        assert_eq!(
            vwap_required_from(target_to, UnixMs::new(2 * day + 10 * 60 * 60_000), day),
            UnixMs::new(2 * day)
        );
    }

    #[test]
    fn vwap_covers_visible_previous_session_from_its_open() {
        let day = 86_400_000;
        assert_eq!(
            vwap_required_from(
                UnixMs::new(2 * day + 12 * 60 * 60_000),
                UnixMs::new(day + 18 * 60 * 60_000),
                day,
            ),
            UnixMs::new(day)
        );
    }
}
