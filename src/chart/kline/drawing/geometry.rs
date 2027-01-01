use super::{KlineChart, render::color};
use crate::chart::{Chart, ticks::AxisOverlayLabel};
use data::chart::{Basis, kline::drawing::*};
use exchange::{UnixMs, unit::Price};
use iced::{Point, Rectangle, Size, Vector};

/// Drawing coordinates are local to the canvas frame. `Rectangle::center` also
/// includes the widget's position in its parent, so using it here makes a
/// timestamp depend on where the chart is laid out and causes it to drift when
/// the scale changes.
pub(super) fn drawing_canvas_center(bounds: Rectangle) -> Point {
    Point::new(bounds.width / 2.0, bounds.height / 2.0)
}

impl KlineChart {
    pub(in crate::chart::kline) fn drawing_anchor(
        &self,
        point: Point,
        bounds: Rectangle,
    ) -> DrawingAnchor {
        let chart = self.state();
        let center = drawing_canvas_center(bounds);
        let world = (point - center) * (1.0 / chart.scaling) - chart.translation;
        let x = match chart.basis {
            Basis::Time(_) => DrawingX::Time(UnixMs::new(chart.x_to_interval(world.x))),
            Basis::Tick(_) => DrawingX::Tick(chart.x_to_interval(world.x)),
        };
        DrawingAnchor {
            x,
            price: chart.y_to_price(world.y),
        }
    }

    pub(super) fn drawing_screen_point(&self, anchor: DrawingAnchor, bounds: Rectangle) -> Point {
        let chart = self.state();
        let x = match anchor.x {
            DrawingX::Time(value) => chart.interval_to_x(value.as_u64()),
            DrawingX::Tick(value) => chart.interval_to_x(value),
        };
        drawing_canvas_center(bounds)
            + (Vector::new(x, chart.price_to_y(anchor.price)) + chart.translation) * chart.scaling
    }

    pub(super) fn volume_profile_screen_x(&self, time: UnixMs, bounds: Rectangle) -> f32 {
        let chart = self.state();
        drawing_canvas_center(bounds).x
            + (chart.interval_to_x(time.as_u64()) + chart.translation.x) * chart.scaling
    }

    pub(super) fn snap_volume_profile_time(&self, x: DrawingX) -> Option<UnixMs> {
        let DrawingX::Time(requested) = x else {
            return None;
        };
        let data::chart::PlotData::TimeBased(timeseries) = &self.data_source else {
            return None;
        };
        let keys = timeseries.datapoints.keys().copied().collect::<Vec<_>>();
        snap_timestamp_to_candle(&keys, requested)
    }

    pub(super) fn normalized_fixed_range(
        &self,
        first: UnixMs,
        second: UnixMs,
    ) -> Option<(UnixMs, UnixMs)> {
        let data::chart::PlotData::TimeBased(timeseries) = &self.data_source else {
            return None;
        };
        let keys = timeseries.datapoints.keys().copied().collect::<Vec<_>>();
        normalize_fixed_range(&keys, first, second)
    }

    pub(super) fn normalize_fixed_range_drawings(&mut self) {
        let data::chart::PlotData::TimeBased(timeseries) = &self.data_source else {
            return;
        };
        let keys = timeseries.datapoints.keys().copied().collect::<Vec<_>>();
        for drawing in &mut self.drawings.drawings {
            if let DrawingGeometry::FixedRangeVolumeProfile { first, second } =
                &mut drawing.geometry
                && let Some((normalized_first, normalized_second)) =
                    normalize_fixed_range(&keys, *first, *second)
            {
                *first = normalized_first;
                *second = normalized_second;
            }
        }
    }

    pub(in crate::chart::kline) fn drawing_hit_test(
        &self,
        point: Point,
        bounds: Rectangle,
    ) -> Option<u64> {
        self.drawings
            .drawings
            .iter()
            .rev()
            .filter(|drawing| drawing.visible)
            .find(|drawing| hit_test(self, drawing, point, bounds))
            .map(|drawing| drawing.id)
    }

    pub(super) fn drawing_handle_hit(
        &self,
        id: u64,
        point: Point,
        bounds: Rectangle,
    ) -> Option<u8> {
        let drawing = self
            .drawings
            .drawings
            .iter()
            .find(|drawing| drawing.id == id)?;
        if let DrawingGeometry::FixedRangeVolumeProfile { first, second } = drawing.geometry {
            let first_x = self.volume_profile_screen_x(first, bounds);
            let second_x = self.volume_profile_screen_x(second, bounds);
            if (point.x - first_x).abs() <= 8.0 && point.y >= 0.0 && point.y <= bounds.height {
                return Some(0);
            }
            if (point.x - second_x).abs() <= 8.0 && point.y >= 0.0 && point.y <= bounds.height {
                return Some(1);
            }
        }
        drawing_handles(self, drawing, bounds)
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                !matches!(drawing.geometry, DrawingGeometry::Text { .. }) || *index == 1
            })
            .find(|(_, handle)| (point.x - handle.x).hypot(point.y - handle.y) <= 8.0)
            .map(|(index, _)| index as u8)
    }

    pub(in crate::chart::kline) fn axis_drawing_labels(
        &self,
    ) -> (Vec<AxisOverlayLabel>, Vec<AxisOverlayLabel>) {
        if !self.drawings.visible {
            return (Vec::new(), Vec::new());
        }

        let bounds = self.chart.bounds;
        let mut x_labels = Vec::new();
        let mut y_labels = Vec::new();
        for drawing in &self.drawings.drawings {
            if !drawing.visible {
                continue;
            }
            match &drawing.geometry {
                DrawingGeometry::HorizontalLine { price } => {
                    let y = self
                        .drawing_screen_point(
                            DrawingAnchor {
                                x: DrawingX::Tick(0),
                                price: *price,
                            },
                            bounds,
                        )
                        .y;
                    y_labels.push(AxisOverlayLabel {
                        position: y,
                        content: price_label(*price, self.tick_size().decimal_places()),
                        color: color(drawing.style.color, drawing.style.opacity),
                    });
                }
                DrawingGeometry::VerticalLine { x } => {
                    let x_position = self
                        .drawing_screen_point(
                            DrawingAnchor {
                                x: *x,
                                price: Price::from_units(0),
                            },
                            bounds,
                        )
                        .x;
                    x_labels.push(AxisOverlayLabel {
                        position: x_position,
                        content: x_label(*x),
                        color: color(drawing.style.color, drawing.style.opacity),
                    });
                }
                _ => {}
            }
        }
        (x_labels, y_labels)
    }
}

fn snap_timestamp_to_candle(keys: &[UnixMs], requested: UnixMs) -> Option<UnixMs> {
    let first = *keys.first()?;
    let last = *keys.last()?;
    if requested <= first {
        return Some(first);
    }
    if requested >= last {
        return Some(last);
    }
    let index = keys.partition_point(|value| *value < requested);
    let after = keys.get(index).copied().unwrap_or(last);
    let before = keys.get(index.saturating_sub(1)).copied().unwrap_or(first);
    (requested.as_u64().saturating_sub(before.as_u64())
        <= after.as_u64().saturating_sub(requested.as_u64()))
    .then_some(before)
    .or(Some(after))
}

fn normalize_fixed_range(
    keys: &[UnixMs],
    first: UnixMs,
    second: UnixMs,
) -> Option<(UnixMs, UnixMs)> {
    let first = snap_timestamp_to_candle(keys, first)?;
    let mut second = snap_timestamp_to_candle(keys, second)?;
    let first_index = keys.binary_search(&first).ok()?;
    let second_index = keys.binary_search(&second).ok()?;
    let max_index_distance = KlineChart::MAX_FIXED_VOLUME_PROFILE_CANDLES.saturating_sub(1);
    second = if second >= first {
        let latest_time = UnixMs::new(
            first
                .as_u64()
                .saturating_add(KlineChart::MAX_FIXED_VOLUME_PROFILE_RANGE_MS),
        );
        let latest_time_index = keys.partition_point(|value| *value <= latest_time);
        let max_index = (first_index + max_index_distance)
            .min(latest_time_index.saturating_sub(1))
            .min(keys.len().saturating_sub(1));
        keys[second_index.min(max_index)]
    } else {
        let earliest_time = UnixMs::new(
            first
                .as_u64()
                .saturating_sub(KlineChart::MAX_FIXED_VOLUME_PROFILE_RANGE_MS),
        );
        let earliest_time_index = keys.partition_point(|value| *value < earliest_time);
        let min_index = first_index
            .saturating_sub(max_index_distance)
            .max(earliest_time_index);
        keys[second_index.max(min_index)]
    };
    Some((first, second))
}

pub(super) fn sanitize_volume_profile_config(
    mut config: FixedRangeVolumeProfileConfig,
) -> FixedRangeVolumeProfileConfig {
    config.width_percent = if config.width_percent.is_finite() {
        config.width_percent.clamp(10.0, 90.0)
    } else {
        FixedRangeVolumeProfileConfig::default().width_percent
    };
    config.value_area_percent = if config.value_area_percent.is_finite() {
        config.value_area_percent.clamp(50.0, 95.0)
    } else {
        FixedRangeVolumeProfileConfig::default().value_area_percent
    };
    config.row_size_ticks = config.row_size_ticks.clamp(1, 50);
    config
}

pub(super) fn price_label(price: Price, decimals: usize) -> String {
    let sign = if price.units < 0 { "-" } else { "" };
    let absolute = price.units.unsigned_abs();
    let scale = 100_000_000_000_u64;
    let integer = absolute / scale;
    if decimals == 0 {
        return format!("{sign}{integer}");
    }
    let fraction = absolute % scale;
    let divisor = 10_u64.pow((11_usize.saturating_sub(decimals)) as u32);
    format!(
        "{sign}{integer}.{:0width$}",
        fraction / divisor,
        width = decimals
    )
}

pub(super) fn x_label(x: DrawingX) -> String {
    match x {
        DrawingX::Time(value) => value
            .format_utc("%H:%M:%S")
            .unwrap_or_else(|| value.as_u64().to_string()),
        DrawingX::Tick(value) => value.to_string(),
    }
}

pub(super) fn drawing_handles(
    chart: &KlineChart,
    drawing: &Drawing,
    bounds: Rectangle,
) -> Vec<Point> {
    match &drawing.geometry {
        DrawingGeometry::Rectangle { first, second } => {
            let top_right = DrawingAnchor {
                x: second.x,
                price: first.price,
            };
            let bottom_left = DrawingAnchor {
                x: first.x,
                price: second.price,
            };
            [*first, top_right, bottom_left, *second]
                .into_iter()
                .map(|anchor| chart.drawing_screen_point(anchor, bounds))
                .collect()
        }
        DrawingGeometry::Fibonacci { first, second }
        | DrawingGeometry::TrendLine { first, second } => {
            vec![
                chart.drawing_screen_point(*first, bounds),
                chart.drawing_screen_point(*second, bounds),
            ]
        }
        DrawingGeometry::Text { anchor, content } => {
            let point = chart.drawing_screen_point(*anchor, bounds);
            vec![
                point,
                Point::new(
                    point.x
                        + content.len() as f32
                            * drawing.style.text_size
                            * drawing.style.text_scale
                            * 0.65,
                    point.y + drawing.style.text_size * drawing.style.text_scale * 1.4,
                ),
            ]
        }
        DrawingGeometry::Freehand { points } => points
            .first()
            .copied()
            .into_iter()
            .chain(points.last().copied())
            .map(|anchor| chart.drawing_screen_point(anchor, bounds))
            .collect(),
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => vec![
            Point::new(chart.volume_profile_screen_x(*first, bounds), 8.0),
            Point::new(chart.volume_profile_screen_x(*second, bounds), 8.0),
        ],
        _ => vec![],
    }
}

fn hit_test(chart: &KlineChart, drawing: &Drawing, point: Point, bounds: Rectangle) -> bool {
    const T: f32 = 8.0;
    match &drawing.geometry {
        DrawingGeometry::HorizontalLine { price } => {
            (point.y
                - chart
                    .drawing_screen_point(
                        DrawingAnchor {
                            x: DrawingX::Tick(0),
                            price: *price,
                        },
                        bounds,
                    )
                    .y)
                .abs()
                <= T
        }
        DrawingGeometry::VerticalLine { x } => {
            (point.x
                - chart
                    .drawing_screen_point(
                        DrawingAnchor {
                            x: *x,
                            price: Price::from_units(0),
                        },
                        bounds,
                    )
                    .x)
                .abs()
                <= T
        }
        DrawingGeometry::Text { anchor, content } => {
            let p = chart.drawing_screen_point(*anchor, bounds);
            Rectangle::new(
                p,
                Size::new(
                    content.len() as f32
                        * drawing.style.text_size
                        * drawing.style.text_scale
                        * 0.65,
                    drawing.style.text_size * drawing.style.text_scale * 1.4,
                ),
            )
            .contains(point)
        }
        DrawingGeometry::Rectangle { first, second } => {
            let a = chart.drawing_screen_point(*first, bounds);
            let b = chart.drawing_screen_point(*second, bounds);
            Rectangle::new(
                Point::new(a.x.min(b.x) - T, a.y.min(b.y) - T),
                Size::new((a.x - b.x).abs() + 2.0 * T, (a.y - b.y).abs() + 2.0 * T),
            )
            .contains(point)
        }
        DrawingGeometry::Fibonacci { first, second } => {
            let a = chart.drawing_screen_point(*first, bounds);
            let b = chart.drawing_screen_point(*second, bounds);
            point.x >= a.x.min(b.x) - T
                && point.x <= a.x.max(b.x) + T
                && drawing
                    .style
                    .fibonacci_levels
                    .iter()
                    .filter(|level| level.visible)
                    .any(|level| (point.y - (a.y + (b.y - a.y) * level.value)).abs() <= T)
        }
        DrawingGeometry::TrendLine { first, second } => {
            point_segment_distance(
                point,
                chart.drawing_screen_point(*first, bounds),
                chart.drawing_screen_point(*second, bounds),
            ) <= T
        }
        DrawingGeometry::Freehand { points } => points.windows(2).any(|pair| {
            point_segment_distance(
                point,
                chart.drawing_screen_point(pair[0], bounds),
                chart.drawing_screen_point(pair[1], bounds),
            ) <= T
        }),
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => {
            let first_x = chart.volume_profile_screen_x(*first, bounds);
            let second_x = chart.volume_profile_screen_x(*second, bounds);
            // The dashed range boundaries are the handles. They must be
            // interactive for their full height, not just at the top bar.
            (point.x - first_x).abs() <= T
                || (point.x - second_x).abs() <= T
                || (point.y <= 24.0
                    && point.x >= first_x.min(second_x) - T
                    && point.x <= first_x.max(second_x) + T)
        }
    }
}

fn point_segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let ab = b - a;
    let denom = ab.x * ab.x + ab.y * ab.y;
    if denom <= f32::EPSILON {
        let d = p - a;
        return d.x.hypot(d.y);
    }
    let t = (((p - a).x * ab.x + (p - a).y * ab.y) / denom).clamp(0.0, 1.0);
    let d = p - (a + ab * t);
    d.x.hypot(d.y)
}

fn translate_anchor(
    anchor: DrawingAnchor,
    start: DrawingAnchor,
    end: DrawingAnchor,
) -> DrawingAnchor {
    let x = match (anchor.x, start.x, end.x) {
        (DrawingX::Time(value), DrawingX::Time(from), DrawingX::Time(to)) => {
            DrawingX::Time(UnixMs::new(
                value
                    .as_u64()
                    .saturating_add_signed(to.as_u64() as i64 - from.as_u64() as i64),
            ))
        }
        (DrawingX::Tick(value), DrawingX::Tick(from), DrawingX::Tick(to)) => {
            DrawingX::Tick(value.saturating_add_signed(to as i64 - from as i64))
        }
        (x, _, _) => x,
    };
    DrawingAnchor {
        x,
        price: Price::from_units(
            anchor
                .price
                .units
                .saturating_add(end.price.units - start.price.units),
        ),
    }
}
pub(super) fn translate_geometry(
    geometry: &DrawingGeometry,
    start: DrawingAnchor,
    end: DrawingAnchor,
) -> DrawingGeometry {
    match geometry {
        DrawingGeometry::Freehand { points } => DrawingGeometry::Freehand {
            points: points
                .iter()
                .map(|p| translate_anchor(*p, start, end))
                .collect(),
        },
        DrawingGeometry::HorizontalLine { price } => DrawingGeometry::HorizontalLine {
            price: Price::from_units(
                price
                    .units
                    .saturating_add(end.price.units - start.price.units),
            ),
        },
        DrawingGeometry::VerticalLine { x } => DrawingGeometry::VerticalLine {
            x: translate_anchor(
                DrawingAnchor {
                    x: *x,
                    price: start.price,
                },
                start,
                end,
            )
            .x,
        },
        DrawingGeometry::Rectangle { first, second } => DrawingGeometry::Rectangle {
            first: translate_anchor(*first, start, end),
            second: translate_anchor(*second, start, end),
        },
        DrawingGeometry::Fibonacci { first, second } => DrawingGeometry::Fibonacci {
            first: translate_anchor(*first, start, end),
            second: translate_anchor(*second, start, end),
        },
        DrawingGeometry::TrendLine { first, second } => DrawingGeometry::TrendLine {
            first: translate_anchor(*first, start, end),
            second: translate_anchor(*second, start, end),
        },
        DrawingGeometry::Text { anchor, content } => DrawingGeometry::Text {
            anchor: translate_anchor(*anchor, start, end),
            content: content.clone(),
        },
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => {
            let delta = match (start.x, end.x) {
                (DrawingX::Time(from), DrawingX::Time(to)) => {
                    to.as_u64() as i64 - from.as_u64() as i64
                }
                _ => 0,
            };
            DrawingGeometry::FixedRangeVolumeProfile {
                first: UnixMs::new(first.as_u64().saturating_add_signed(delta)),
                second: UnixMs::new(second.as_u64().saturating_add_signed(delta)),
            }
        }
    }
}

pub(super) fn resize_geometry(
    geometry: &DrawingGeometry,
    anchor: DrawingAnchor,
    handle: u8,
) -> DrawingGeometry {
    match geometry {
        DrawingGeometry::Rectangle { first, second } => {
            let mut first = *first;
            let mut second = *second;
            match handle {
                0 => first = anchor,
                1 => {
                    first.price = anchor.price;
                    second.x = anchor.x;
                }
                2 => {
                    first.x = anchor.x;
                    second.price = anchor.price;
                }
                _ => second = anchor,
            }
            DrawingGeometry::Rectangle { first, second }
        }
        DrawingGeometry::Fibonacci { first, second } => DrawingGeometry::Fibonacci {
            first: if handle == 0 { anchor } else { *first },
            second: if handle == 0 { *second } else { anchor },
        },
        DrawingGeometry::TrendLine { first, second } => DrawingGeometry::TrendLine {
            first: if handle == 0 { anchor } else { *first },
            second: if handle == 0 { *second } else { anchor },
        },
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => {
            let DrawingX::Time(time) = anchor.x else {
                return geometry.clone();
            };
            DrawingGeometry::FixedRangeVolumeProfile {
                first: if handle == 0 { time } else { *first },
                second: if handle == 0 { *second } else { time },
            }
        }
        DrawingGeometry::Text { .. } | DrawingGeometry::Freehand { .. } => geometry.clone(),
        DrawingGeometry::HorizontalLine { .. } | DrawingGeometry::VerticalLine { .. } => {
            geometry.clone()
        }
    }
}
