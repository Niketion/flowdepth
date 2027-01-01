use super::super::draw_cluster_text;
use super::{ChartMapping, align_session_start};
use crate::chart::PlotData;
use crate::style::{UiTokens, radius};
use data::chart::kline::{KlineDataPoint, VwapConfig};
use exchange::UnixMs;
use exchange::unit::Price;
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Point, Rectangle, Size};

const VWAP_LABEL: &str = "VWAP";
const VWAP_LABEL_SIZE: f32 = 9.0;
const VWAP_LABEL_PAD_X: f32 = 5.0;
const VWAP_LABEL_PAD_Y: f32 = 3.0;
const VWAP_LABEL_LINE_GAP: f32 = 5.0;
const VWAP_LABEL_BOUNDS_INSET: f32 = 2.0;

fn vwap_label_pill(anchor: Point) -> (Point, Size) {
    let text_width = VWAP_LABEL.chars().count() as f32 * VWAP_LABEL_SIZE * 0.66;
    let pill_width = text_width + VWAP_LABEL_PAD_X * 2.0;
    let pill_height = VWAP_LABEL_SIZE + VWAP_LABEL_PAD_Y * 2.0;
    let right = anchor.x - VWAP_LABEL_LINE_GAP;
    let bottom = anchor.y - VWAP_LABEL_LINE_GAP;
    (
        Point::new(right - pill_width, bottom - pill_height),
        Size::new(pill_width, pill_height),
    )
}

/// Keeps the label pill fully inside the visible plot so it never overlaps the
/// right price axis or clips at the top and bottom edges.
fn clamp_vwap_label_pill(
    origin: Point,
    size: Size,
    bounds: Rectangle,
    inset: f32,
) -> (Point, Size) {
    let min_x = bounds.x + inset;
    let max_x = (bounds.x + bounds.width - inset - size.width).max(min_x);
    let min_y = bounds.y + inset;
    let max_y = (bounds.y + bounds.height - inset - size.height).max(min_y);
    (
        Point::new(origin.x.clamp(min_x, max_x), origin.y.clamp(min_y, max_y)),
        size,
    )
}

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
    plot_bounds: Rectangle,
    config: &VwapConfig,
    palette: &Palette,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let sessions = build_vwap_sessions(data_source, earliest, latest, config);
    let tokens = UiTokens::from_palette(palette);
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
            let anchor = Point::new(mapping.x(last.time), mapping.y(last.value));
            let (origin, pill_size) = vwap_label_pill(anchor);
            let (origin, pill_size) =
                clamp_vwap_label_pill(origin, pill_size, plot_bounds, VWAP_LABEL_BOUNDS_INSET);
            let pill_path = Path::rounded_rectangle(origin, pill_size, radius::XS.into());
            frame.fill(&pill_path, tokens.panel_bg.scale_alpha(0.92));
            frame.stroke(
                &pill_path,
                Stroke::default()
                    .with_color(vwap_color.scale_alpha(0.45))
                    .with_width(1.0),
            );
            draw_cluster_text(
                frame,
                VWAP_LABEL,
                Point::new(
                    origin.x + pill_size.width * 0.5,
                    origin.y + pill_size.height * 0.5,
                ),
                VWAP_LABEL_SIZE,
                vwap_color,
                Alignment::Center,
                Alignment::Center,
            );
            if config.show_bands {
                let min_band_x = plot_bounds.x + 16.0;
                let max_band_x = (plot_bounds.x + plot_bounds.width - 2.0).max(min_band_x);
                let band_x = (anchor.x - VWAP_LABEL_LINE_GAP).clamp(min_band_x, max_band_x);
                let min_band_y = plot_bounds.y + VWAP_LABEL_SIZE;
                let max_band_y =
                    (plot_bounds.y + plot_bounds.height - VWAP_LABEL_SIZE).max(min_band_y);
                draw_cluster_text(
                    frame,
                    "+σ",
                    Point::new(band_x, mapping.y(last.upper).clamp(min_band_y, max_band_y)),
                    VWAP_LABEL_SIZE,
                    band_color,
                    Alignment::End,
                    Alignment::Center,
                );
                draw_cluster_text(
                    frame,
                    "-σ",
                    Point::new(band_x, mapping.y(last.lower).clamp(min_band_y, max_band_y)),
                    VWAP_LABEL_SIZE,
                    band_color,
                    Alignment::End,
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

    #[test]
    fn vwap_label_pill_sits_left_of_anchor_and_above_the_line() {
        let anchor = Point::new(120.0, 80.0);
        let (origin, size) = vwap_label_pill(anchor);
        assert!(origin.x + size.width <= anchor.x - VWAP_LABEL_LINE_GAP + f32::EPSILON);
        assert!(origin.y + size.height <= anchor.y - VWAP_LABEL_LINE_GAP + f32::EPSILON);
        assert!(size.width > 0.0 && size.height > 0.0);
    }

    #[test]
    fn vwap_label_pill_stays_inside_plot_bounds() {
        const { assert!(VWAP_LABEL_SIZE >= 9.0) };

        let bounds = Rectangle::new(Point::new(0.0, 0.0), Size::new(200.0, 100.0));
        for anchor in [
            Point::new(4.0, 4.0),
            Point::new(198.0, 2.0),
            Point::new(2.0, 98.0),
            Point::new(100.0, 50.0),
        ] {
            let (origin, size) = vwap_label_pill(anchor);
            let (origin, size) =
                clamp_vwap_label_pill(origin, size, bounds, VWAP_LABEL_BOUNDS_INSET);
            assert!(origin.x >= bounds.x + VWAP_LABEL_BOUNDS_INSET - f32::EPSILON);
            assert!(origin.y >= bounds.y + VWAP_LABEL_BOUNDS_INSET - f32::EPSILON);
            assert!(
                origin.x + size.width <= bounds.x + bounds.width - VWAP_LABEL_BOUNDS_INSET + 0.001
            );
            assert!(
                origin.y + size.height
                    <= bounds.y + bounds.height - VWAP_LABEL_BOUNDS_INSET + 0.001
            );
        }
    }
}
