pub mod x;
pub mod y;

use crate::{chart::TEXT_SIZE, style::AZERET_MONO};

use super::{Basis, Interaction, Message};
use data::chart::ticks::x::TimeTickTier;
use iced::{
    Alignment, Color, Point, Rectangle, Size,
    theme::Palette,
    widget::canvas::{self, Frame},
};

const X_LABEL_CHAR_W: f32 = TEXT_SIZE * 0.65;

/// Guard area on the edges of the axis
/// to prevent conflicts with pane state interactions
///
/// (e.g. pane split dragging when trying to interact with labels)
const AXIS_DRAG_EDGE_GUARD: f32 = 4.0;
/// Keep X labels fully inside the axis so timestamps never render sliced at
/// the left or right edge.
const X_AXIS_LABEL_EDGE_MARGIN: f32 = 2.0;

#[derive(Debug, Clone)]
pub enum AxisLabel {
    X {
        bounds: Rectangle,
        axis_width: f32,
        label: LabelContent,
    },
    Y {
        bounds: Rectangle,
        value_label: LabelContent,
        timer_label: Option<LabelContent>,
    },
}

impl AxisLabel {
    pub fn new_x(
        center_x_position: f32,
        text_content: String,
        axis_bounds: Rectangle,
        tier: TimeTickTier,
        is_crosshair: bool,
        palette: &Palette,
    ) -> Self {
        let content_width = text_content.len() as f32
            * if is_crosshair {
                TEXT_SIZE / 2.6
            } else {
                X_LABEL_CHAR_W
            };

        let mut rect = Rectangle {
            x: center_x_position - content_width,
            y: 4.0,
            width: 2.0 * content_width,
            height: axis_bounds.height - 8.0,
        };

        if is_crosshair {
            let min_x = X_AXIS_LABEL_EDGE_MARGIN;
            let max_x = axis_bounds.width - X_AXIS_LABEL_EDGE_MARGIN;
            if max_x > min_x {
                rect.width = rect.width.min(max_x - min_x);
                rect.x = rect.x.clamp(min_x, (max_x - rect.width).max(min_x));
            }
        }

        let (background_color, text_color) = if is_crosshair {
            let background_color = palette.secondary.base.color;
            (
                Some(background_color),
                crate::style::readable_text_on(background_color, palette.secondary.base.text, 4.5),
            )
        } else {
            (None, x_label_text_color(palette, tier, false))
        };

        let label = LabelContent {
            content: text_content,
            background_color,
            text_color,
            text_size: TEXT_SIZE,
        };

        AxisLabel::X {
            bounds: rect,
            axis_width: axis_bounds.width,
            label,
        }
    }

    fn intersects(&self, other: &AxisLabel) -> bool {
        match (self, other) {
            (
                AxisLabel::Y {
                    bounds: self_rect, ..
                },
                AxisLabel::Y {
                    bounds: other_rect, ..
                },
            )
            | (
                AxisLabel::X {
                    bounds: self_rect, ..
                },
                AxisLabel::X {
                    bounds: other_rect, ..
                },
            ) => self_rect.intersects(other_rect),
            _ => false,
        }
    }

    pub fn filter(labels: &[AxisLabel]) -> Vec<&AxisLabel> {
        let mut drawn: Vec<&AxisLabel> = Vec::with_capacity(labels.len());
        let mut kept: Vec<&AxisLabel> = Vec::with_capacity(labels.len());
        for label in labels.iter().rev() {
            if let AxisLabel::X {
                bounds,
                axis_width,
                label: content,
            } = label
            {
                let is_crosshair = content.background_color.is_some();
                let clipped = bounds.x < X_AXIS_LABEL_EDGE_MARGIN
                    || bounds.x + bounds.width > axis_width - X_AXIS_LABEL_EDGE_MARGIN;
                if !is_crosshair && clipped {
                    continue;
                }
            }
            if drawn.iter().all(|existing| !existing.intersects(label)) {
                drawn.push(label);
                kept.push(label);
            }
        }
        kept
    }

    pub fn filter_and_draw(labels: &[AxisLabel], frame: &mut Frame) {
        for label in Self::filter(labels) {
            label.draw(frame);
        }
    }

    fn draw(&self, frame: &mut Frame) {
        match self {
            AxisLabel::X { bounds, label, .. } => {
                let frame_bounds = frame.size();
                if bounds.x + bounds.width < 0.0 || bounds.x > frame_bounds.width {
                    return;
                }

                if let Some(background_color) = label.background_color {
                    // `bounds` is already the snug crosshair box, so the pill
                    // is drawn straight from it.
                    frame.fill_rectangle(
                        Point::new(bounds.x, bounds.y),
                        Size::new(bounds.width, bounds.height),
                        background_color,
                    );
                }

                let label = canvas::Text {
                    content: label.content.clone(),
                    position: bounds.center(),
                    size: label.text_size.into(),
                    color: label.text_color,
                    align_y: Alignment::Center.into(),
                    align_x: Alignment::Center.into(),
                    font: AZERET_MONO,
                    ..canvas::Text::default()
                };

                frame.fill_text(label);
            }
            AxisLabel::Y {
                bounds,
                value_label,
                timer_label,
            } => {
                if let Some(background_color) = value_label.background_color {
                    frame.fill_rectangle(
                        Point::new(bounds.x, bounds.y),
                        Size::new(bounds.width, bounds.height),
                        background_color,
                    );
                }

                if let Some(timer_label) = timer_label {
                    let value_label = canvas::Text {
                        content: value_label.content.clone(),
                        position: Point::new(bounds.x + 4.0, bounds.y + 2.0),
                        color: value_label.text_color,
                        size: value_label.text_size.into(),
                        font: AZERET_MONO,
                        ..canvas::Text::default()
                    };

                    frame.fill_text(value_label);

                    let timer_label = canvas::Text {
                        content: timer_label.content.clone(),
                        position: Point::new(bounds.x + 4.0, bounds.y + 15.0),
                        color: timer_label.text_color,
                        size: timer_label.text_size.into(),
                        font: AZERET_MONO,
                        ..canvas::Text::default()
                    };

                    frame.fill_text(timer_label);
                } else {
                    let value_label = canvas::Text {
                        content: value_label.content.clone(),
                        position: Point::new(bounds.x + 4.0, bounds.y + 4.0),
                        color: value_label.text_color,
                        size: value_label.text_size.into(),
                        font: AZERET_MONO,
                        ..canvas::Text::default()
                    };

                    frame.fill_text(value_label);
                }
            }
        }
    }
}

/// calculates `Rectangle` from given content, clamps it within bounds if needed
pub fn calc_label_rect(
    y_pos: f32,
    content_amt: i16,
    text_size: f32,
    bounds: Rectangle,
) -> Rectangle {
    let content_amt = content_amt.max(1);
    let label_height = text_size + (f32::from(content_amt) * (text_size / 2.0) + 4.0);

    let rect = Rectangle {
        x: 1.0,
        y: y_pos - label_height / 2.0,
        width: bounds.width - 1.0,
        height: label_height,
    };

    // clamp when label is partially visible within bounds
    if rect.y < bounds.height && rect.y + label_height > 0.0 {
        Rectangle {
            y: rect.y.clamp(0.0, (bounds.height - label_height).max(0.0)),
            ..rect
        }
    } else {
        rect
    }
}

#[derive(Debug, Clone)]
pub struct LabelContent {
    pub content: String,
    pub background_color: Option<Color>,
    pub text_color: Color,
    pub text_size: f32,
}

/// A label supplied by a chart overlay and rendered in the real chart axis.
#[derive(Debug, Clone)]
pub struct AxisOverlayLabel {
    /// Position in the plot coordinate system, matching the associated axis.
    pub position: f32,
    pub content: String,
    pub color: Color,
}

/// Text color for an X-axis tick label.
///
/// `Main` labels use the standard readable text color; `Secondary` (coarse
/// calendar boundaries) use the strongest text color so they stand out and
/// stay readable on the chart background.
fn x_label_text_color(palette: &Palette, tier: TimeTickTier, is_crosshair: bool) -> Color {
    if is_crosshair {
        palette.secondary.base.text
    } else {
        match tier {
            TimeTickTier::Secondary => palette.background.strongest.text,
            TimeTickTier::Main => palette
                .background
                .base
                .text
                .scale_alpha(if palette.is_dark { 0.88 } else { 0.92 }),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::style::readable_text_on;
    use data::config::theme::contrast_ratio;
    use iced::Color;

    #[test]
    fn axis_pill_text_keeps_high_contrast() {
        let dark = Color::from_rgb(0.08, 0.09, 0.11);
        let light = Color::from_rgb(0.92, 0.93, 0.95);

        let on_dark = readable_text_on(dark, Color::from_rgb(0.1, 0.1, 0.1), 4.5);
        let on_light = readable_text_on(light, Color::from_rgb(0.95, 0.95, 0.95), 4.5);

        assert!(contrast_ratio(on_dark, dark) >= 4.5);
        assert!(contrast_ratio(on_light, light) >= 4.5);
    }

    #[test]
    fn x_axis_labels_are_clipped_inside_axis_bounds() {
        use super::{AxisLabel, TimeTickTier};
        use iced::{Rectangle, Theme};

        let palette = Theme::Dark.palette();
        let axis_bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 24.0,
        };
        let label = |center_x: f32, crosshair: bool| {
            AxisLabel::new_x(
                center_x,
                if crosshair {
                    "12:34:56.789".to_string()
                } else {
                    "12:00".to_string()
                },
                axis_bounds,
                TimeTickTier::Main,
                crosshair,
                palette,
            )
        };

        let labels = [label(200.0, false), label(4.0, false), label(396.0, false)];
        let kept = AxisLabel::filter(&labels);
        assert_eq!(kept.len(), 1);
        assert!(matches!(
            kept[0],
            AxisLabel::X { bounds, .. }
                if bounds.x >= 2.0 && bounds.x + bounds.width <= axis_bounds.width - 2.0
        ));

        for center_x in [2.0, 398.0] {
            let AxisLabel::X { bounds, .. } = label(center_x, true) else {
                panic!("expected an x-axis label");
            };
            assert!(bounds.x >= 2.0);
            assert!(bounds.x + bounds.width <= axis_bounds.width - 2.0);
        }
    }
}
