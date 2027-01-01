use super::geometry::drawing_handles;
use super::{Draft, KlineChart};
use data::chart::kline::drawing::*;
use exchange::unit::Price;
use iced::widget::canvas::{self, Frame, Geometry, LineDash, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

impl KlineChart {
    pub(in crate::chart::kline) fn draw_drawings(
        &self,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
    ) -> Vec<Geometry> {
        if !self.drawings.visible {
            return Vec::new();
        }
        let committed = self.drawings.cache.draw(renderer, bounds.size(), |frame| {
            for drawing in &self.drawings.drawings {
                if !drawing.visible {
                    continue;
                }
                draw_one(
                    self,
                    frame,
                    drawing,
                    bounds,
                    Some(drawing.id) == self.drawings.selected,
                );
            }
        });
        let Some(draft) = &self.drawings.draft else {
            return vec![committed];
        };
        let mut frame = Frame::new(renderer, bounds.size());
        draw_draft(self, &mut frame, draft, bounds, theme);
        vec![committed, frame.into_geometry()]
    }
}

pub(super) fn color(value: DrawingColor, opacity: f32) -> Color {
    Color {
        a: (value.a * opacity).clamp(0.0, 1.0),
        r: value.r,
        g: value.g,
        b: value.b,
    }
}

fn line(style: &DrawingStyle) -> Stroke<'static> {
    Stroke::with_color(
        Stroke::default().with_width(style.stroke_width),
        color(style.color, style.opacity),
    )
}

fn fixed_range_guide_stroke() -> Stroke<'static> {
    Stroke {
        line_dash: LineDash {
            segments: &[6.0, 4.0],
            offset: 0,
        },
        ..Stroke::default()
            .with_width(1.0)
            .with_color(Color::from_rgb(0.55, 0.57, 0.60))
    }
}

fn draw_fixed_range_volume_profile_guides(
    frame: &mut Frame,
    first_x: f32,
    second_x: f32,
    bounds: Rectangle,
    stroke: Stroke<'_>,
) {
    frame.stroke(
        &Path::line(Point::new(first_x, 0.0), Point::new(first_x, bounds.height)),
        stroke,
    );
    frame.stroke(
        &Path::line(
            Point::new(second_x, 0.0),
            Point::new(second_x, bounds.height),
        ),
        stroke,
    );
    frame.stroke(
        &Path::line(Point::new(first_x, 8.0), Point::new(second_x, 8.0)),
        stroke,
    );
}

fn draw_one(
    chart: &KlineChart,
    frame: &mut Frame,
    drawing: &Drawing,
    bounds: Rectangle,
    selected: bool,
) {
    let style = &drawing.style;
    match &drawing.geometry {
        DrawingGeometry::HorizontalLine { price } => {
            let y = chart
                .drawing_screen_point(
                    DrawingAnchor {
                        x: DrawingX::Tick(0),
                        price: *price,
                    },
                    bounds,
                )
                .y;
            frame.stroke(
                &Path::line(Point::new(0.0, y), Point::new(bounds.width, y)),
                line(style),
            );
        }
        DrawingGeometry::VerticalLine { x } => {
            let x_position = chart
                .drawing_screen_point(
                    DrawingAnchor {
                        x: *x,
                        price: Price::from_units(0),
                    },
                    bounds,
                )
                .x;
            frame.stroke(
                &Path::line(
                    Point::new(x_position, 0.0),
                    Point::new(x_position, bounds.height),
                ),
                line(style),
            );
        }
        DrawingGeometry::TrendLine { first, second } => frame.stroke(
            &Path::line(
                chart.drawing_screen_point(*first, bounds),
                chart.drawing_screen_point(*second, bounds),
            ),
            line(style),
        ),
        DrawingGeometry::Rectangle { first, second } => {
            let a = chart.drawing_screen_point(*first, bounds);
            let b = chart.drawing_screen_point(*second, bounds);
            let rect = Rectangle::new(
                Point::new(a.x.min(b.x), a.y.min(b.y)),
                Size::new((a.x - b.x).abs(), (a.y - b.y).abs()),
            );
            frame.fill_rectangle(
                rect.position(),
                rect.size(),
                color(style.fill_color, style.fill_opacity),
            );
            frame.stroke(&Path::rectangle(rect.position(), rect.size()), line(style));
        }
        DrawingGeometry::Fibonacci { first, second } => {
            draw_fibonacci(chart, frame, *first, *second, style, bounds)
        }
        DrawingGeometry::Freehand { points } => {
            if points.len() > 1 {
                frame.stroke(
                    &Path::new(|builder| {
                        builder.move_to(chart.drawing_screen_point(points[0], bounds));
                        for point in &points[1..] {
                            builder.line_to(chart.drawing_screen_point(*point, bounds));
                        }
                    }),
                    line(style),
                );
            }
        }
        DrawingGeometry::Text { anchor, content } => frame.fill_text(canvas::Text {
            content: content.clone(),
            position: chart.drawing_screen_point(*anchor, bounds),
            color: color(style.color, style.opacity),
            size: iced::Pixels(style.text_size * style.text_scale),
            ..Default::default()
        }),
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => {
            let first_x = chart.volume_profile_screen_x(*first, bounds);
            let second_x = chart.volume_profile_screen_x(*second, bounds);
            if selected {
                draw_fixed_range_volume_profile_guides(
                    frame,
                    first_x,
                    second_x,
                    bounds,
                    fixed_range_guide_stroke(),
                );
            }
            if selected && chart.fixed_volume_profile_loading(*first, *second) {
                frame.fill_text(canvas::Text {
                    content: "Loading VP…".to_string(),
                    position: Point::new(first_x.min(second_x) + 3.0, 20.0),
                    color: Color::from_rgb(0.66, 0.68, 0.71),
                    size: iced::Pixels(10.0),
                    ..Default::default()
                });
            }
        }
    }
    if selected {
        draw_selection(chart, frame, drawing, bounds);
    }
}

fn draw_draft(
    chart: &KlineChart,
    frame: &mut Frame,
    draft: &Draft,
    bounds: Rectangle,
    _theme: &Theme,
) {
    let tool = match draft {
        Draft::TwoPoint { tool, .. } => *tool,
        Draft::Freehand { .. } => DrawingTool::Pen,
        Draft::Text { .. } => DrawingTool::Text,
        Draft::Moving { .. } | Draft::Resizing { .. } => return,
    };
    let mut style = chart.style_for_tool(tool);
    style.opacity *= 0.65;
    match draft {
        Draft::TwoPoint {
            tool,
            first,
            preview,
        } => {
            if *tool == DrawingTool::FixedRangeVolumeProfile {
                let (DrawingX::Time(first), DrawingX::Time(second)) = (first.x, preview.x) else {
                    return;
                };
                draw_fixed_range_volume_profile_guides(
                    frame,
                    chart.volume_profile_screen_x(first, bounds),
                    chart.volume_profile_screen_x(second, bounds),
                    bounds,
                    fixed_range_guide_stroke(),
                );
                return;
            }
            let geometry = match tool {
                DrawingTool::Rectangle => DrawingGeometry::Rectangle {
                    first: *first,
                    second: *preview,
                },
                DrawingTool::Fibonacci => DrawingGeometry::Fibonacci {
                    first: *first,
                    second: *preview,
                },
                _ => DrawingGeometry::TrendLine {
                    first: *first,
                    second: *preview,
                },
            };
            draw_one(
                chart,
                frame,
                &Drawing {
                    id: 0,
                    geometry,
                    style,
                    visible: true,
                },
                bounds,
                false,
            );
        }
        Draft::Freehand { points } => draw_one(
            chart,
            frame,
            &Drawing {
                id: 0,
                geometry: DrawingGeometry::Freehand {
                    points: points.clone(),
                },
                style,
                visible: true,
            },
            bounds,
            false,
        ),
        Draft::Text { anchor, value } => draw_one(
            chart,
            frame,
            &Drawing {
                id: 0,
                geometry: DrawingGeometry::Text {
                    anchor: *anchor,
                    content: value.clone(),
                },
                style,
                visible: true,
            },
            bounds,
            false,
        ),
        Draft::Moving { .. } | Draft::Resizing { .. } => {}
    }
}

fn draw_fibonacci(
    chart: &KlineChart,
    frame: &mut Frame,
    first: DrawingAnchor,
    second: DrawingAnchor,
    style: &DrawingStyle,
    bounds: Rectangle,
) {
    let a = chart.drawing_screen_point(first, bounds);
    let b = chart.drawing_screen_point(second, bounds);
    for level in style.fibonacci_levels.iter().filter(|level| level.visible) {
        let y = a.y + (b.y - a.y) * level.value;
        frame.stroke(
            &Path::line(Point::new(a.x, y), Point::new(b.x, y)),
            line(style),
        );
        if style.show_labels {
            frame.fill_text(canvas::Text {
                content: format!("{:.3}", level.value),
                position: Point::new(b.x + 4.0, y),
                color: color(style.color, style.opacity),
                size: iced::Pixels(style.text_size.min(13.0)),
                ..Default::default()
            });
        }
    }
}

fn draw_selection(chart: &KlineChart, frame: &mut Frame, drawing: &Drawing, bounds: Rectangle) {
    let accent = Color::from_rgb(0.95, 0.78, 0.18);
    for point in drawing_handles(chart, drawing, bounds) {
        frame.fill(&Path::circle(point, 4.0), accent);
    }
}
