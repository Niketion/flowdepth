use crate::{
    layout::presets::WorkspacePreset,
    style::{self, UiTokens},
};
use data::layout::pane::{Axis, ContentKind};
use iced::{
    Element, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{canvas, pane_grid},
};

/// A pure structural description of a workspace layout.
///
/// Preview nodes are projected directly from persisted panes, presets, or a
/// live pane grid. They never own charts, streams, or subscriptions.
#[derive(Debug, Clone)]
pub enum PreviewNode {
    Split {
        axis: Axis,
        ratio: f32,
        a: Box<PreviewNode>,
        b: Box<PreviewNode>,
    },
    Leaf(ContentKind),
}

impl PreviewNode {
    /// Projects a persisted or template pane tree into a preview node.
    pub fn from_pane(pane: &data::Pane) -> Self {
        match pane {
            data::Pane::Split { axis, ratio, a, b } => Self::Split {
                axis: *axis,
                ratio: *ratio,
                a: Box::new(Self::from_pane(a)),
                b: Box::new(Self::from_pane(b)),
            },
            leaf => Self::Leaf(pane_kind(leaf)),
        }
    }

    /// Projects a live pane grid into a preview node without cloning charts.
    pub fn from_pane_grid(panes: &pane_grid::State<crate::screen::dashboard::pane::State>) -> Self {
        use pane_grid::Node;

        fn project(
            panes: &pane_grid::State<crate::screen::dashboard::pane::State>,
            node: Node,
        ) -> PreviewNode {
            match node {
                Node::Split {
                    axis, ratio, a, b, ..
                } => PreviewNode::Split {
                    axis: match axis {
                        pane_grid::Axis::Horizontal => Axis::Horizontal,
                        pane_grid::Axis::Vertical => Axis::Vertical,
                    },
                    ratio,
                    a: Box::new(project(panes, *a)),
                    b: Box::new(project(panes, *b)),
                },
                Node::Pane(pane) => panes.get(pane).map_or_else(PreviewNode::blank, |state| {
                    PreviewNode::Leaf(state.content.kind())
                }),
            }
        }

        project(panes, panes.layout().clone())
    }

    /// Projects the main pane grid of a live dashboard.
    pub fn from_dashboard(dashboard: &crate::screen::dashboard::Dashboard) -> Self {
        Self::from_pane_grid(&dashboard.panes)
    }

    /// Builds a preview from the real layout tree of a workspace preset.
    pub fn from_preset(preset: WorkspacePreset) -> Self {
        Self::from_pane(&preset.build_dashboard(None).pane)
    }

    /// A single empty starter pane.
    pub fn blank() -> Self {
        Self::Leaf(ContentKind::Starter)
    }

    /// Number of leaf panes in the layout tree.
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Split { a, b, .. } => a.pane_count() + b.pane_count(),
            Self::Leaf(_) => 1,
        }
    }
}

fn pane_kind(pane: &data::Pane) -> ContentKind {
    match pane {
        data::Pane::HeatmapChart { .. } => ContentKind::HeatmapChart,
        data::Pane::ShaderHeatmap { .. } => ContentKind::ShaderHeatmap,
        data::Pane::KlineChart { kind, .. } => match kind {
            data::chart::KlineChartKind::Footprint { .. } => ContentKind::FootprintChart,
            data::chart::KlineChartKind::Candles => ContentKind::CandlestickChart,
        },
        data::Pane::GexChart { .. } => ContentKind::GexChart,
        data::Pane::NewsTracker { .. } => ContentKind::NewsTracker,
        data::Pane::ComparisonChart { .. } => ContentKind::ComparisonChart,
        data::Pane::TimeAndSales { .. } => ContentKind::TimeAndSales,
        data::Pane::Ladder { .. } => ContentKind::Ladder,
        data::Pane::Starter { .. } | data::Pane::Split { .. } => ContentKind::Starter,
    }
}

/// A deterministic rectangle for one miniature pane cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub kind: ContentKind,
}

const MIN_RATIO: f32 = 0.08;
const MAX_RATIO: f32 = 0.92;
const MAX_GAP_FRACTION: f32 = 0.1;
const MAX_PADDING_FRACTION: f32 = 0.25;

fn sanitize_extent(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn sanitize_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(MIN_RATIO, MAX_RATIO)
    } else {
        0.5
    }
}

/// Computes deterministic pane rectangles inside `size`.
///
/// `Axis::Horizontal` places `a` on top and `b` below it; `Axis::Vertical`
/// places `a` on the left and `b` on the right, matching `pane_grid` semantics.
/// Padding and gaps shrink on small bounds so every emitted rectangle stays
/// positive, finite, in bounds, and disjoint from its siblings.
pub fn compute_preview_rects(
    node: &PreviewNode,
    size: iced::Size,
    padding: f32,
    gap: f32,
) -> Vec<PreviewRect> {
    let width = sanitize_extent(size.width);
    let height = sanitize_extent(size.height);
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let padding = sanitize_extent(padding).min(width.min(height) * MAX_PADDING_FRACTION);
    let gap = sanitize_extent(gap);
    let inner = PreviewRect {
        x: padding,
        y: padding,
        width: width - 2.0 * padding,
        height: height - 2.0 * padding,
        kind: ContentKind::Starter,
    };
    let mut rects = Vec::new();
    collect_rects(node, inner, gap, &mut rects);
    rects
}

fn collect_rects(node: &PreviewNode, rect: PreviewRect, gap: f32, out: &mut Vec<PreviewRect>) {
    if !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return;
    }
    match node {
        PreviewNode::Leaf(kind) => out.push(PreviewRect {
            kind: *kind,
            ..rect
        }),
        PreviewNode::Split { axis, ratio, a, b } => {
            let ratio = sanitize_ratio(*ratio);
            match axis {
                Axis::Vertical => {
                    let effective_gap = gap.min(rect.width * MAX_GAP_FRACTION);
                    let available = rect.width - effective_gap;
                    if available <= 0.0 {
                        return;
                    }
                    let a_width = available * ratio;
                    let b_width = available - a_width;
                    collect_rects(
                        a,
                        PreviewRect {
                            width: a_width,
                            kind: ContentKind::Starter,
                            ..rect
                        },
                        gap,
                        out,
                    );
                    collect_rects(
                        b,
                        PreviewRect {
                            x: rect.x + a_width + effective_gap,
                            width: b_width,
                            kind: ContentKind::Starter,
                            ..rect
                        },
                        gap,
                        out,
                    );
                }
                Axis::Horizontal => {
                    let effective_gap = gap.min(rect.height * MAX_GAP_FRACTION);
                    let available = rect.height - effective_gap;
                    if available <= 0.0 {
                        return;
                    }
                    let a_height = available * ratio;
                    let b_height = available - a_height;
                    collect_rects(
                        a,
                        PreviewRect {
                            height: a_height,
                            kind: ContentKind::Starter,
                            ..rect
                        },
                        gap,
                        out,
                    );
                    collect_rects(
                        b,
                        PreviewRect {
                            y: rect.y + a_height + effective_gap,
                            height: b_height,
                            kind: ContentKind::Starter,
                            ..rect
                        },
                        gap,
                        out,
                    );
                }
            }
        }
    }
}

/// Renders a layout preview with the native Iced canvas.
pub fn view<'a, Message: 'a>(
    node: PreviewNode,
    width: f32,
    height: f32,
    active: bool,
) -> Element<'a, Message> {
    let width = sanitize_extent(width);
    let height = sanitize_extent(height);
    canvas(PreviewCanvas { node, active })
        .width(width)
        .height(height)
        .into()
}

struct PreviewCanvas {
    node: PreviewNode,
    active: bool,
}

impl<Message> canvas::Program<Message> for PreviewCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let tokens = UiTokens::from_theme(theme);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let width = sanitize_extent(bounds.width);
        let height = sanitize_extent(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return vec![frame.into_geometry()];
        }
        let min_extent = width.min(height);
        let padding = (min_extent * 0.06).clamp(2.0, 4.0);
        let gap = (min_extent * 0.045).clamp(1.5, 3.0);
        draw_frame(&mut frame, &tokens, width, height, self.active);
        for rect in compute_preview_rects(&self.node, bounds.size(), padding, gap) {
            draw_cell(&mut frame, &tokens, rect);
        }
        vec![frame.into_geometry()]
    }
}

fn draw_frame(frame: &mut canvas::Frame, tokens: &UiTokens, width: f32, height: f32, active: bool) {
    let inset = if width > 2.0 && height > 2.0 {
        0.5
    } else {
        0.0
    };
    let frame_width = width - inset * 2.0;
    let frame_height = height - inset * 2.0;
    if frame_width <= 0.0 || frame_height <= 0.0 {
        return;
    }
    let radius = style::radius::MD
        .min(frame_width * 0.5)
        .min(frame_height * 0.5);
    let path = canvas::Path::rounded_rectangle(
        Point::new(inset, inset),
        Size::new(frame_width, frame_height),
        radius.into(),
    );
    frame.fill(&path, tokens.elevated_bg);
    let (border_color, border_width) = if active {
        (tokens.accent, 1.5)
    } else {
        (tokens.border_default, 1.0)
    };
    frame.stroke(
        &path,
        canvas::Stroke::default()
            .with_color(border_color)
            .with_width(border_width),
    );
}

fn draw_cell(frame: &mut canvas::Frame, tokens: &UiTokens, rect: PreviewRect) {
    let radius = style::radius::XS
        .min(rect.width * 0.25)
        .min(rect.height * 0.25);
    let fill_path = canvas::Path::rounded_rectangle(
        Point::new(rect.x, rect.y),
        Size::new(rect.width, rect.height),
        radius.into(),
    );
    frame.fill(&fill_path, tokens.panel_bg);
    if rect.width > 2.0 && rect.height > 2.0 {
        let stroke_width = rect.width - 1.0;
        let stroke_height = rect.height - 1.0;
        let stroke_radius = style::radius::XS
            .min(stroke_width * 0.25)
            .min(stroke_height * 0.25);
        let stroke_path = canvas::Path::rounded_rectangle(
            Point::new(rect.x + 0.5, rect.y + 0.5),
            Size::new(stroke_width, stroke_height),
            stroke_radius.into(),
        );
        frame.stroke(
            &stroke_path,
            canvas::Stroke::default()
                .with_color(tokens.border_subtle)
                .with_width(1.0),
        );
    }

    let header_height = (rect.height * 0.16).clamp(1.0, 4.0).min(rect.height * 0.3);
    if rect.width > 2.0 && rect.height > header_height + 2.0 {
        frame.fill_rectangle(
            Point::new(rect.x + 1.0, rect.y + 0.5),
            Size::new((rect.width - 2.0).max(0.0), header_height),
            tokens.control_bg,
        );
        if rect.width >= 14.0 && header_height >= 1.5 {
            frame.fill_rectangle(
                Point::new(rect.x + 2.0, rect.y + 0.5 + (header_height - 1.0) * 0.5),
                Size::new(2.0, 1.0),
                tokens.accent.scale_alpha(0.85),
            );
        }
    }

    let content_x = rect.x + 2.0;
    let content_y = rect.y + header_height + 1.0;
    let content_width = rect.width - 4.0;
    let content_height = rect.height - header_height - 2.0;
    if content_width < 6.0 || content_height < 4.0 {
        return;
    }
    match rect.kind {
        ContentKind::CandlestickChart => draw_candles(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::FootprintChart => draw_footprint(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::HeatmapChart => draw_heatmap_bands(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
            false,
        ),
        ContentKind::ShaderHeatmap => draw_heatmap_bands(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
            true,
        ),
        ContentKind::Ladder => draw_ladder(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::TimeAndSales => draw_tape_rows(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::NewsTracker => draw_news_rows(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::GexChart => draw_gex_bars(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::ComparisonChart => draw_comparison_curves(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
        ContentKind::Starter => draw_starter_placeholder(
            frame,
            tokens,
            content_x,
            content_y,
            content_width,
            content_height,
        ),
    }
}

fn draw_candles(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let count = ((w / 7.0).floor() as usize).clamp(2, 5);
    let step = w / count as f32;
    let body_width = (step * 0.5).clamp(1.0, 3.0);
    let wick_width = (body_width * 0.3).clamp(0.6, 1.0);
    let bodies = [
        (0.22_f32, 0.58_f32),
        (0.16, 0.46),
        (0.34, 0.72),
        (0.12, 0.44),
        (0.3, 0.66),
    ];
    for (index, &(top, bottom)) in bodies.iter().take(count).enumerate() {
        let center_x = x + step * (index as f32 + 0.5);
        let color = if index % 2 == 0 {
            tokens.positive
        } else {
            tokens.negative
        };
        let wick_top = y + (top - 0.1).max(0.0) * h;
        let wick_bottom = y + (bottom + 0.12).min(1.0) * h;
        frame.stroke(
            &canvas::Path::line(
                Point::new(center_x, wick_top),
                Point::new(center_x, wick_bottom),
            ),
            canvas::Stroke::default()
                .with_color(color.scale_alpha(0.7))
                .with_width(wick_width),
        );
        frame.fill_rectangle(
            Point::new(center_x - body_width * 0.5, y + top * h),
            Size::new(body_width, ((bottom - top) * h).max(1.0)),
            color,
        );
    }
}

fn draw_footprint(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let cols = ((w / 9.0).floor() as usize).clamp(2, 4);
    let rows = ((h / 4.0).floor() as usize).clamp(2, 3);
    let cell_width = w / cols as f32;
    let cell_height = h / rows as f32;
    let gap_x = (cell_width * 0.16).clamp(0.5, 1.5);
    let gap_y = (cell_height * 0.2).clamp(0.5, 1.2);
    for col in 0..cols {
        for row in 0..rows {
            let color = if (col + row) % 2 == 0 {
                tokens.positive
            } else {
                tokens.negative
            };
            let alpha = if (col * 3 + row) % 4 == 0 { 0.78 } else { 0.46 };
            frame.fill_rectangle(
                Point::new(
                    x + col as f32 * cell_width + gap_x * 0.5,
                    y + row as f32 * cell_height + gap_y * 0.5,
                ),
                Size::new(
                    (cell_width - gap_x).max(1.0),
                    (cell_height - gap_y).max(1.0),
                ),
                color.scale_alpha(alpha),
            );
        }
    }
}

fn draw_heatmap_bands(
    frame: &mut canvas::Frame,
    tokens: &UiTokens,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shader: bool,
) {
    let rows = ((h / 4.5).floor() as usize).clamp(3, 5);
    let row_height = h / rows as f32;
    let band_height = (row_height * 0.68).max(1.0);
    let palette = [
        tokens.accent_subtle,
        tokens.highlight_subtle,
        tokens.positive_subtle,
        tokens.negative_subtle,
        tokens.selection_bg,
    ];
    let widths = [0.72_f32, 0.9, 0.64, 0.84, 0.76];
    let offset = usize::from(shader);
    for (row, (&color, &fraction)) in palette
        .iter()
        .cycle()
        .skip(offset)
        .zip(widths.iter().cycle())
        .take(rows)
        .enumerate()
    {
        let band_width = if shader { (w * fraction).max(1.0) } else { w };
        let band_y = y + row as f32 * row_height + (row_height - band_height) * 0.5;
        frame.fill_rectangle(
            Point::new(x, band_y),
            Size::new(band_width, band_height),
            color,
        );
        if shader {
            let core_width = (band_width * 0.42).max(1.0);
            frame.fill_rectangle(
                Point::new(
                    x + (band_width - core_width) * 0.5,
                    band_y + (band_height * 0.3).clamp(0.75, 1.5),
                ),
                Size::new(core_width, (band_height * 0.35).clamp(0.75, 1.5)),
                tokens.accent.scale_alpha(0.55),
            );
        }
    }
}

fn draw_ladder(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let rows = ((h / 3.5).floor() as usize).clamp(3, 5);
    let row_height = h / rows as f32;
    let bar_height = (row_height * 0.52).max(1.0);
    let mid_x = x + w * 0.5;
    let half = (w * 0.5 - 1.0).max(1.0);
    let bids = [0.68_f32, 0.42, 0.55, 0.3, 0.48];
    let asks = [0.36_f32, 0.62, 0.44, 0.7, 0.52];
    frame.fill_rectangle(
        Point::new(mid_x - 0.5, y),
        Size::new(1.0, h),
        tokens.border_strong,
    );
    for (row, (&bid, &ask)) in bids.iter().zip(asks.iter()).take(rows).enumerate() {
        let row_y = y + row as f32 * row_height + (row_height - bar_height) * 0.5;
        let bid_width = (half * bid).max(1.0);
        let ask_width = (half * ask).max(1.0);
        frame.fill_rectangle(
            Point::new(mid_x - 1.0 - bid_width, row_y),
            Size::new(bid_width, bar_height),
            tokens.positive.scale_alpha(0.58),
        );
        frame.fill_rectangle(
            Point::new(mid_x + 1.0, row_y),
            Size::new(ask_width, bar_height),
            tokens.negative.scale_alpha(0.58),
        );
    }
}

fn draw_tape_rows(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let rows = ((h / 3.5).floor() as usize).clamp(3, 5);
    let row_height = h / rows as f32;
    let line_height = (row_height * 0.42).clamp(1.0, 2.0);
    let widths = [0.86_f32, 0.58, 0.74, 0.46, 0.66];
    for (row, &fraction) in widths.iter().take(rows).enumerate() {
        let row_y = y + row as f32 * row_height + (row_height - line_height) * 0.5;
        let buy = row % 2 == 0;
        let color = if buy {
            tokens.positive
        } else {
            tokens.negative
        };
        let line_width = (w * fraction).max(1.0);
        let line_x = if buy { x + w - line_width } else { x };
        frame.fill_rectangle(
            Point::new(line_x, row_y),
            Size::new(line_width, line_height),
            color.scale_alpha(0.62),
        );
    }
}

fn draw_news_rows(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let rows = ((h / 3.5).floor() as usize).clamp(3, 5);
    let row_height = h / rows as f32;
    let line_height = (row_height * 0.38).clamp(1.0, 1.8);
    let widths = [0.78_f32, 0.56, 0.68, 0.4, 0.6];
    let dot_radius = (row_height * 0.16).clamp(0.6, 1.3);
    for (row, &fraction) in widths.iter().take(rows).enumerate() {
        let row_y = y + row as f32 * row_height + (row_height - line_height) * 0.5;
        let dot_x = x + dot_radius + 0.5;
        frame.fill(
            &canvas::Path::circle(Point::new(dot_x, row_y + line_height * 0.5), dot_radius),
            tokens.accent.scale_alpha(0.85),
        );
        let line_x = dot_x + dot_radius + 1.5;
        let line_width = ((x + w - line_x) * fraction).max(1.0);
        frame.fill_rectangle(
            Point::new(line_x, row_y),
            Size::new(line_width, line_height),
            tokens.text_muted.scale_alpha(0.6),
        );
    }
}

fn draw_gex_bars(frame: &mut canvas::Frame, tokens: &UiTokens, x: f32, y: f32, w: f32, h: f32) {
    let rows = ((h / 3.5).floor() as usize).clamp(3, 5);
    let row_height = h / rows as f32;
    let bar_height = (row_height * 0.5).max(1.0);
    let mid_x = x + w * 0.5;
    let half = (w * 0.5 - 1.0).max(1.0);
    let gammas = [0.78_f32, -0.56, 0.44, -0.7, 0.52];
    frame.fill_rectangle(
        Point::new(mid_x - 0.5, y),
        Size::new(1.0, h),
        tokens.border_strong,
    );
    for (row, &gamma) in gammas.iter().take(rows).enumerate() {
        let row_y = y + row as f32 * row_height + (row_height - bar_height) * 0.5;
        let bar_width = (half * gamma.abs()).max(1.0);
        if gamma >= 0.0 {
            frame.fill_rectangle(
                Point::new(mid_x + 1.0, row_y),
                Size::new(bar_width, bar_height),
                tokens.positive.scale_alpha(0.62),
            );
        } else {
            frame.fill_rectangle(
                Point::new(mid_x - 1.0 - bar_width, row_y),
                Size::new(bar_width, bar_height),
                tokens.negative.scale_alpha(0.62),
            );
        }
    }
}

fn draw_comparison_curves(
    frame: &mut canvas::Frame,
    tokens: &UiTokens,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let curves = [
        (tokens.accent, [0.72_f32, 0.44, 0.58, 0.26, 0.38]),
        (tokens.highlight, [0.36_f32, 0.62, 0.32, 0.52, 0.22]),
    ];
    let stroke_width = (h * 0.09).clamp(1.0, 1.8);
    for (color, values) in curves {
        let segments = values.len() - 1;
        for index in 0..segments {
            let start = Point::new(
                x + w * (index as f32 / segments as f32),
                y + h * values[index],
            );
            let end = Point::new(
                x + w * ((index + 1) as f32 / segments as f32),
                y + h * values[index + 1],
            );
            frame.stroke(
                &canvas::Path::line(start, end),
                canvas::Stroke::default()
                    .with_color(color.scale_alpha(0.85))
                    .with_width(stroke_width),
            );
        }
    }
}

fn draw_starter_placeholder(
    frame: &mut canvas::Frame,
    tokens: &UiTokens,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let box_width = (w * 0.34).clamp(4.0, 14.0);
    let box_height = (h * 0.4).clamp(3.0, 9.0);
    let left = x + (w - box_width) * 0.5;
    let top = y + (h - box_height) * 0.5;
    let radius = style::radius::XS
        .min(box_width * 0.25)
        .min(box_height * 0.25);
    let path = canvas::Path::rounded_rectangle(
        Point::new(left, top),
        Size::new(box_width, box_height),
        radius.into(),
    );
    frame.stroke(
        &path,
        canvas::Stroke::default()
            .with_color(tokens.border_strong.scale_alpha(0.8))
            .with_width(1.0),
    );
    let center_x = left + box_width * 0.5;
    let center_y = top + box_height * 0.5;
    let arm = (box_width.min(box_height) * 0.22).clamp(1.0, 2.5);
    let plus_color = tokens.text_muted.scale_alpha(0.7);
    frame.stroke(
        &canvas::Path::line(
            Point::new(center_x - arm, center_y),
            Point::new(center_x + arm, center_y),
        ),
        canvas::Stroke::default()
            .with_color(plus_color)
            .with_width(1.0),
    );
    frame.stroke(
        &canvas::Path::line(
            Point::new(center_x, center_y - arm),
            Point::new(center_x, center_y + arm),
        ),
        canvas::Stroke::default()
            .with_color(plus_color)
            .with_width(1.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::configuration;
    use crate::layout::presets::WorkspacePreset;
    use crate::screen::dashboard::Dashboard;

    fn assert_valid_and_disjoint(rects: &[PreviewRect], size: Size) {
        for (index, rect) in rects.iter().enumerate() {
            assert!(
                rect.x.is_finite()
                    && rect.y.is_finite()
                    && rect.width.is_finite()
                    && rect.height.is_finite(),
                "rect {index} must be finite: {rect:?}"
            );
            assert!(
                rect.x >= 0.0 && rect.y >= 0.0,
                "rect {index} must start inside bounds: {rect:?}"
            );
            assert!(
                rect.width > 0.0 && rect.height > 0.0,
                "rect {index} must have positive size: {rect:?}"
            );
            assert!(
                rect.x + rect.width <= size.width + 1e-3,
                "rect {index} exceeds width {}: {rect:?}",
                size.width
            );
            assert!(
                rect.y + rect.height <= size.height + 1e-3,
                "rect {index} exceeds height {}: {rect:?}",
                size.height
            );
        }
        for (index, a) in rects.iter().enumerate() {
            for b in rects.iter().skip(index + 1) {
                let overlap_x = a.x < b.x + b.width - 1e-4 && b.x < a.x + a.width - 1e-4;
                let overlap_y = a.y < b.y + b.height - 1e-4 && b.y < a.y + a.height - 1e-4;
                assert!(
                    !(overlap_x && overlap_y),
                    "rects must not overlap: {a:?} and {b:?}"
                );
            }
        }
    }

    fn assert_near(actual: f32, expected: f32, label: &str) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "{label}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn blank_preview_is_one_starter_pane_filling_the_inner_rect() {
        let node = PreviewNode::blank();
        assert_eq!(node.pane_count(), 1);
        let size = Size::new(180.0, 105.0);
        let rects = compute_preview_rects(&node, size, 4.0, 3.0);
        assert_eq!(
            rects,
            vec![PreviewRect {
                x: 4.0,
                y: 4.0,
                width: 172.0,
                height: 97.0,
                kind: ContentKind::Starter,
            }]
        );
        assert_valid_and_disjoint(&rects, size);
    }

    #[test]
    fn single_pane_keeps_its_content_kind() {
        let node = PreviewNode::Leaf(ContentKind::CandlestickChart);
        assert_eq!(node.pane_count(), 1);
        let size = Size::new(64.0, 42.0);
        let rects = compute_preview_rects(&node, size, 3.0, 2.0);
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].kind, ContentKind::CandlestickChart);
        assert_eq!(
            rects[0],
            PreviewRect {
                x: 3.0,
                y: 3.0,
                width: 58.0,
                height: 36.0,
                kind: ContentKind::CandlestickChart,
            }
        );
        assert_valid_and_disjoint(&rects, size);
    }

    #[test]
    fn horizontal_split_places_a_on_top_and_b_below_with_exact_ratio_and_gap() {
        let node = PreviewNode::Split {
            axis: Axis::Horizontal,
            ratio: 0.25,
            a: Box::new(PreviewNode::Leaf(ContentKind::CandlestickChart)),
            b: Box::new(PreviewNode::Leaf(ContentKind::Ladder)),
        };
        let size = Size::new(200.0, 100.0);
        let rects = compute_preview_rects(&node, size, 10.0, 4.0);
        assert_eq!(rects.len(), 2);
        assert_eq!(
            rects[0],
            PreviewRect {
                x: 10.0,
                y: 10.0,
                width: 180.0,
                height: 19.0,
                kind: ContentKind::CandlestickChart,
            }
        );
        assert_eq!(
            rects[1],
            PreviewRect {
                x: 10.0,
                y: 33.0,
                width: 180.0,
                height: 57.0,
                kind: ContentKind::Ladder,
            }
        );
        assert_valid_and_disjoint(&rects, size);
    }

    #[test]
    fn vertical_split_places_a_left_and_b_right_with_exact_ratio_and_gap() {
        let node = PreviewNode::Split {
            axis: Axis::Vertical,
            ratio: 0.4,
            a: Box::new(PreviewNode::Leaf(ContentKind::ShaderHeatmap)),
            b: Box::new(PreviewNode::Leaf(ContentKind::TimeAndSales)),
        };
        let size = Size::new(200.0, 100.0);
        let rects = compute_preview_rects(&node, size, 10.0, 4.0);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].kind, ContentKind::ShaderHeatmap);
        assert_eq!(rects[1].kind, ContentKind::TimeAndSales);
        assert_near(rects[0].x, 10.0, "a.x");
        assert_near(rects[0].y, 10.0, "a.y");
        assert_near(rects[0].width, 70.4, "a.width");
        assert_near(rects[0].height, 80.0, "a.height");
        assert_near(rects[1].x, 84.4, "b.x");
        assert_near(rects[1].y, 10.0, "b.y");
        assert_near(rects[1].width, 105.6, "b.width");
        assert_near(rects[1].height, 80.0, "b.height");
        assert_valid_and_disjoint(&rects, size);
    }

    #[test]
    fn workspace_presets_have_exact_counts_valid_geometry_and_distinct_shapes() {
        let size = Size::new(180.0, 105.0);
        let expected = [
            (WorkspacePreset::ScalpingOrderFlow, 5usize),
            (WorkspacePreset::MarketStructure, 4),
            (WorkspacePreset::OptionsIntelligence, 4),
            (WorkspacePreset::FullWorkspace, 8),
        ];
        let mut geometries = Vec::new();
        for (preset, count) in expected {
            let node = PreviewNode::from_preset(preset);
            assert_eq!(node.pane_count(), count, "{} pane count", preset.name());
            let saved = preset.build_dashboard(None);
            let projected = PreviewNode::from_pane(&saved.pane);
            assert_eq!(projected.pane_count(), count);
            let rects = compute_preview_rects(&node, size, 4.0, 3.0);
            assert_eq!(rects.len(), count, "{} rect count", preset.name());
            assert_eq!(
                rects,
                compute_preview_rects(&projected, size, 4.0, 3.0),
                "{} from_preset must match from_pane",
                preset.name()
            );
            assert_valid_and_disjoint(&rects, size);
            geometries.push((preset, rects));
        }
        for (index, (preset_a, rects_a)) in geometries.iter().enumerate() {
            for (preset_b, rects_b) in geometries.iter().skip(index + 1) {
                assert_ne!(
                    rects_a,
                    rects_b,
                    "{} and {} must have distinct geometry",
                    preset_a.name(),
                    preset_b.name()
                );
            }
        }
    }

    #[test]
    fn every_content_kind_projects_to_a_single_valid_rect() {
        let size = Size::new(64.0, 42.0);
        for kind in ContentKind::ALL {
            let node = PreviewNode::Leaf(kind);
            let rects = compute_preview_rects(&node, size, 3.0, 2.0);
            assert_eq!(rects.len(), 1);
            assert_eq!(rects[0].kind, kind);
            assert_valid_and_disjoint(&rects, size);
        }
    }

    #[test]
    fn deeply_nested_tiny_and_asymmetric_layouts_stay_valid() {
        let kinds = ContentKind::ALL;
        let ratios = [0.5_f32, 0.13, 0.87, 0.08, 0.92, 0.37, 0.64];
        let mut node = PreviewNode::Leaf(kinds[0]);
        for (level, &ratio) in ratios.iter().enumerate() {
            let axis = if level % 2 == 0 {
                Axis::Vertical
            } else {
                Axis::Horizontal
            };
            node = PreviewNode::Split {
                axis,
                ratio,
                a: Box::new(PreviewNode::Leaf(kinds[(level + 1) % kinds.len()])),
                b: Box::new(node),
            };
        }
        assert_eq!(node.pane_count(), ratios.len() + 1);
        for size in [
            Size::new(180.0, 105.0),
            Size::new(64.0, 42.0),
            Size::new(32.0, 20.0),
        ] {
            for (padding, gap) in [(4.0, 3.0), (100.0, 100.0), (0.0, 0.0)] {
                let rects = compute_preview_rects(&node, size, padding, gap);
                assert_eq!(rects.len(), ratios.len() + 1);
                assert_valid_and_disjoint(&rects, size);
            }
        }
    }

    #[test]
    fn invalid_and_out_of_range_ratios_are_sanitized() {
        let size = Size::new(100.0, 100.0);
        for (ratio, expected_a_width) in [
            (0.0_f32, 8.0_f32),
            (1.0, 92.0),
            (-1.5, 8.0),
            (2.5, 92.0),
            (f32::NAN, 50.0),
            (f32::INFINITY, 50.0),
            (f32::NEG_INFINITY, 50.0),
        ] {
            let node = PreviewNode::Split {
                axis: Axis::Vertical,
                ratio,
                a: Box::new(PreviewNode::Leaf(ContentKind::CandlestickChart)),
                b: Box::new(PreviewNode::Leaf(ContentKind::TimeAndSales)),
            };
            let rects = compute_preview_rects(&node, size, 0.0, 0.0);
            assert_eq!(rects.len(), 2, "ratio {ratio}");
            assert_valid_and_disjoint(&rects, size);
            assert_near(rects[0].width, expected_a_width, "a.width");
            assert_near(rects[1].x, expected_a_width, "b.x");
            assert_near(rects[1].width, 100.0 - expected_a_width, "b.width");
        }
    }

    #[test]
    fn zero_size_bounds_emit_no_rectangles() {
        let node = PreviewNode::from_preset(WorkspacePreset::FullWorkspace);
        assert!(compute_preview_rects(&node, Size::new(0.0, 42.0), 4.0, 3.0).is_empty());
        assert!(compute_preview_rects(&node, Size::new(64.0, 0.0), 4.0, 3.0).is_empty());
        assert!(compute_preview_rects(&node, Size::new(f32::NAN, 42.0), 4.0, 3.0).is_empty());
    }

    #[test]
    fn live_dashboard_preview_matches_saved_layout_projection_and_keeps_streams() {
        let saved_dashboard = WorkspacePreset::FullWorkspace.build_dashboard(None);
        let live = Dashboard::from_config(
            configuration(saved_dashboard.pane.clone()),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        let streams_before = live.pane_streams();
        let panes_before = live
            .panes
            .iter()
            .map(|(handle, state)| (*handle, state.unique_id()))
            .collect::<Vec<_>>();

        let from_dashboard = PreviewNode::from_dashboard(&live);
        let from_saved = PreviewNode::from_pane(&data::Dashboard::from(&live).pane);
        let size = Size::new(180.0, 105.0);
        assert_eq!(
            compute_preview_rects(&from_dashboard, size, 4.0, 3.0),
            compute_preview_rects(&from_saved, size, 4.0, 3.0)
        );
        assert_eq!(from_dashboard.pane_count(), 8);

        assert_eq!(live.pane_streams(), streams_before);
        assert_eq!(
            live.panes
                .iter()
                .map(|(handle, state)| (*handle, state.unique_id()))
                .collect::<Vec<_>>(),
            panes_before
        );
    }

    #[test]
    fn view_builds_for_thumbnail_and_card_sizes() {
        let _: Element<'_, ()> = view(
            PreviewNode::from_preset(WorkspacePreset::FullWorkspace),
            64.0,
            42.0,
            false,
        );
        let _: Element<'_, ()> = view(PreviewNode::blank(), 180.0, 105.0, true);
    }
}
