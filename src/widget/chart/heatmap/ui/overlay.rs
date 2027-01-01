use crate::style::{self, UiTokens};
use crate::widget::chart::heatmap::Message;
use crate::widget::chart::heatmap::scene::Scene;
use crate::widget::chart::heatmap::scene::depth_grid::{GridRing, HeatmapPalette};
use crate::widget::chart::heatmap::scene::pipeline::circle::CircleInstance;
use crate::widget::chart::heatmap::ui;
use crate::widget::chart::heatmap::view;

use data::chart::heatmap::HeatmapColorScheme;
use data::config::timezone::TimeLabelKind;
use data::orderflow::iceberg::{IcebergEvent, IcebergSide};
use data::util::abbr_large_numbers;
use exchange::unit::Qty;
use exchange::unit::{MinTicksize, Price, PriceStep};

use iced::widget::canvas::Path;
use iced::{Alignment, Point, Rectangle, Renderer, Theme, mouse, widget::canvas};

const TOOLTIP_WIDTH: f32 = 260.0;
const TOOLTIP_HEIGHT: f32 = 136.0;
const TOOLTIP_PADDING: f32 = 12.0;
const TOOLTIP_COL_GAP_PX: f32 = 2.0;

const OVERLAY_LABEL_PAD_PX: f32 = 6.0;
const OVERLAY_SCALE_LABEL_TEXT_SIZE: f32 = style::text_size::TINY;

const TOOLTIP_ROW_OFFSETS: [i64; 7] = [3, 2, 1, 0, -1, -2, -3];
const TOOLTIP_COL_OFFSETS: [i64; 3] = [-2, -1, 0];

const HIGHLIGHT_CROSSHAIR_GAP_PX: f32 = 1.0;
const HIGHLIGHT_BORDER_WIDTH_PX: f32 = 1.0;
const HIGHLIGHT_BORDER_ALPHA: f32 = 0.95;

const PAUSED_CTRL_TEXT: &str = "Paused";
const PAUSED_CTRL_ICON_GAP_PX: f32 = 6.0;
const PAUSED_CTRL_LABEL_TEXT_SIZE: f32 = style::text_size::SMALL;
const PAUSED_CTRL_BG_PAD_X: f32 = 6.0;

const LEGEND_MARGIN_PX: f32 = 8.0;
const LEGEND_PAD_PX: f32 = 6.0;
const LEGEND_SWATCH_PX: f32 = 8.0;
const LEGEND_GAP_PX: f32 = 4.0;
const LEGEND_ROW_H_PX: f32 = 14.0;
const LEGEND_TEXT_SIZE: f32 = style::text_size::TINY;
const LEGEND_CHAR_W_RATIO: f32 = 0.62;

#[derive(Debug, Default)]
pub enum Interaction {
    #[default]
    Hovering,
    Panning {
        last_position: iced::Point,
    },
}

#[derive(Debug, Clone, Copy)]
struct TooltipLayout {
    rect: Rectangle,
    cell_w: f32,
    cell_h: f32,
    col_gap: f32,
}

impl TooltipLayout {
    fn from_cursor(bounds: Rectangle, local_x: f32, local_y: f32) -> Self {
        let should_draw_below = local_y < TOOLTIP_HEIGHT + TOOLTIP_PADDING;
        let should_draw_left = local_x > bounds.width - (TOOLTIP_WIDTH + TOOLTIP_PADDING);

        let x = if should_draw_left {
            local_x - TOOLTIP_WIDTH - TOOLTIP_PADDING
        } else {
            local_x + TOOLTIP_PADDING
        };

        let y = if should_draw_below {
            local_y + TOOLTIP_PADDING
        } else {
            local_y - TOOLTIP_HEIGHT - TOOLTIP_PADDING
        };

        let rect = Rectangle {
            x: x.max(0.0),
            y: y.max(0.0),
            width: TOOLTIP_WIDTH,
            height: TOOLTIP_HEIGHT,
        };

        let col_count = (TOOLTIP_COL_OFFSETS.len() + 1) as f32;
        let col_gap = TOOLTIP_COL_GAP_PX;
        let cell_w = (TOOLTIP_WIDTH - ((col_count - 1.0) * col_gap)) / col_count;
        let cell_h = TOOLTIP_HEIGHT / (TOOLTIP_ROW_OFFSETS.len() as f32);

        Self {
            rect,
            cell_w,
            cell_h,
            col_gap,
        }
    }

    fn cell_center(&self, row_idx: usize, col_idx: usize) -> Point {
        let x = self.rect.x + ((col_idx as f32) * (self.cell_w + self.col_gap)) + self.cell_w / 2.0;
        let y = self.rect.y + ((row_idx as f32) * self.cell_h) + self.cell_h / 2.0;
        Point::new(x, y)
    }

    fn avoid_overlap(mut self, bounds: Rectangle, blocked: Rectangle) -> Self {
        if !Self::rects_overlap(self.rect, blocked) {
            return self;
        }

        let max_x = (bounds.width - self.rect.width).max(0.0);
        let max_y = (bounds.height - self.rect.height).max(0.0);

        let move_left_x = (blocked.x - TOOLTIP_PADDING - self.rect.width).clamp(0.0, max_x);
        let left_rect = Rectangle {
            x: move_left_x,
            ..self.rect
        };
        if !Self::rects_overlap(left_rect, blocked) {
            self.rect = left_rect;
            return self;
        }

        let move_down_y = (blocked.y + blocked.height + TOOLTIP_PADDING).clamp(0.0, max_y);
        let down_rect = Rectangle {
            y: move_down_y,
            ..self.rect
        };
        if !Self::rects_overlap(down_rect, blocked) {
            self.rect = down_rect;
            return self;
        }

        let move_up_y = (blocked.y - TOOLTIP_PADDING - self.rect.height).clamp(0.0, max_y);
        self.rect.y = move_up_y;
        self
    }

    fn rects_overlap(a: Rectangle, b: Rectangle) -> bool {
        let a_right = a.x + a.width;
        let a_bottom = a.y + a.height;
        let b_right = b.x + b.width;
        let b_bottom = b.y + b.height;

        a.x < b_right && a_right > b.x && a.y < b_bottom && a_bottom > b.y
    }
}

pub struct OverlayCanvas<'a> {
    pub tooltip_cache: &'a iced::widget::canvas::Cache,
    pub scale_labels_cache: &'a iced::widget::canvas::Cache,

    pub scene: &'a Scene,
    pub depth_grid: &'a GridRing,
    pub base_price: Option<Price>,
    pub step: PriceStep,
    pub label_precision: MinTicksize,
    pub scroll_ref_bucket: i64,
    pub qty_scale: f32,

    pub geometry: Option<view::OverlayGeometry>,

    /// Max qty used to scale the volume strip bars (display units).
    pub volume_strip_max_qty: Option<Qty>,
    /// Max qty used to scale the latest profile bars (display units).
    pub depth_profile_max_qty: Option<Qty>,
    /// Max qty used to scale the volume profile bars (display units, total=buy+sell).
    pub volume_profile_max_qty: Option<Qty>,

    pub is_paused: bool,
    pub iceberg_events: &'a std::collections::VecDeque<IcebergEvent>,
    pub show_icebergs: bool,
    pub aggr_time_ms: u64,
    pub y_anchor: Option<Price>,
    pub timezone: data::UserTimezone,
    pub color_scheme: HeatmapColorScheme,
}

impl<'a> canvas::Program<Message> for OverlayCanvas<'a> {
    type State = Interaction;

    fn update(
        &self,
        interaction: &mut Interaction,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: iced_core::mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(cursor_in_abs) = cursor.position_over(bounds) {
                    if self.is_paused && self.paused_control_contains(bounds, cursor_in_abs) {
                        return Some(canvas::Action::publish(Message::PauseBtnClicked));
                    }

                    *interaction = Interaction::Panning {
                        last_position: cursor_in_abs,
                    };
                }
                None
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                *interaction = Interaction::Hovering;
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        interaction: &Interaction,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        if bounds.width <= 1.0 || bounds.height <= 1.0 {
            return vec![];
        }

        let scale_labels = self
            .scale_labels_cache
            .draw(renderer, bounds.size(), |frame| {
                let tokens = UiTokens::from_theme(theme);

                if self.show_icebergs {
                    for event in self.iceberg_events {
                        let Some(point) = self.event_screen_position(event, bounds) else {
                            continue;
                        };
                        if !(0.0..=bounds.width).contains(&point.x)
                            || !(0.0..=bounds.height).contains(&point.y)
                        {
                            continue;
                        }
                        let size = (4.0 + f32::from(event.score) / 20.0).min(9.0);
                        let mut color = match event.side {
                            IcebergSide::PossibleBuy => tokens.positive,
                            IcebergSide::PossibleSell => tokens.negative,
                        };
                        color.a *= match event.data_quality {
                            exchange::orderflow::OrderFlowDataQuality::Healthy => 0.95,
                            exchange::orderflow::OrderFlowDataQuality::Degraded => 0.55,
                            exchange::orderflow::OrderFlowDataQuality::Synchronizing
                            | exchange::orderflow::OrderFlowDataQuality::Gap => 0.25,
                        };
                        let direction = if event.side == IcebergSide::PossibleBuy {
                            -1.0
                        } else {
                            1.0
                        };
                        let mut builder = canvas::path::Builder::new();
                        builder.move_to(Point::new(point.x, point.y + direction * size));
                        builder.line_to(Point::new(point.x - size, point.y - direction * size));
                        builder.line_to(Point::new(point.x + size, point.y - direction * size));
                        builder.close();
                        frame.fill(&builder.build(), color);
                    }
                }

                if self.is_paused {
                    self.draw_paused_control(frame, theme, bounds, cursor);
                }

                let strip_h_px = self
                    .geometry
                    .map(|g| (g.volume_strip_height_world * self.scene.camera.scale()).max(0.0))
                    .unwrap_or(0.0)
                    .clamp(0.0, bounds.height);
                let strip_top_y = (bounds.height - strip_h_px).clamp(0.0, bounds.height);

                // Volume strip denom label:
                // HUD-anchored to the overlay bounds (top-right of the whole overlay).
                if let Some(qty) = self.volume_strip_max_qty
                    && strip_h_px >= 16.0
                {
                    let x_pos = (bounds.width - OVERLAY_LABEL_PAD_PX)
                        .max(OVERLAY_LABEL_PAD_PX.min(bounds.width));
                    let label_above_strip = strip_top_y >= OVERLAY_LABEL_PAD_PX * 4.0;
                    let label_y = if label_above_strip {
                        strip_top_y - OVERLAY_LABEL_PAD_PX
                    } else {
                        (strip_top_y + OVERLAY_LABEL_PAD_PX)
                            .min((bounds.height - OVERLAY_LABEL_PAD_PX).max(0.0))
                    };
                    let align_y = if label_above_strip {
                        Alignment::End
                    } else {
                        Alignment::Start
                    };

                    frame.fill_text(canvas::Text {
                        content: abbr_large_numbers(f64::from(qty)),
                        position: Point::new(x_pos, label_y),
                        size: iced::Pixels(OVERLAY_SCALE_LABEL_TEXT_SIZE),
                        color: tokens.text_primary,
                        font: style::AZERET_MONO,
                        align_x: Alignment::End.into(),
                        align_y: align_y.into(),
                        ..canvas::Text::default()
                    });
                }

                // Depth profile denom label:
                // anchored to the *world-space end* of the profile scale (x = profile_max_w_world).
                if let Some(qty) = self.depth_profile_max_qty {
                    let vw_px = bounds.width;

                    let profile_max_w_world = self
                        .geometry
                        .map(|g| g.depth_profile_max_width_world)
                        .unwrap_or(0.0);

                    if profile_max_w_world > 0.0 {
                        // Profile ends at world x = profile_max_w_world (since it starts at x=0)
                        let profile_end_px_x = self
                            .scene
                            .camera
                            .world_to_screen_x(profile_max_w_world, vw_px);

                        // Only draw if visible.
                        if (0.0..=vw_px).contains(&profile_end_px_x) {
                            let tx = profile_end_px_x;
                            let ty = OVERLAY_LABEL_PAD_PX;

                            frame.fill_text(canvas::Text {
                                content: abbr_large_numbers(f64::from(qty)),
                                position: Point::new(tx, ty),
                                size: iced::Pixels(OVERLAY_SCALE_LABEL_TEXT_SIZE),
                                color: tokens.text_primary,
                                font: style::AZERET_MONO,
                                align_x: Alignment::End.into(),
                                align_y: Alignment::Start.into(),
                                ..canvas::Text::default()
                            });
                        }
                    }
                }

                // Trade profile denom label:
                // anchored to the *world-space end* of the volume-profile zone.
                if let Some(qty) = self.volume_profile_max_qty {
                    let vw_px = bounds.width;

                    let left_edge_world = self.geometry.map(|g| g.left_edge_world);
                    let volume_profile_max_w_world =
                        self.geometry.map(|g| g.volume_profile_max_width_world);

                    if let (Some(left_edge_world), Some(volume_profile_max_w_world)) =
                        (left_edge_world, volume_profile_max_w_world)
                        && left_edge_world.is_finite()
                        && volume_profile_max_w_world.is_finite()
                        && volume_profile_max_w_world > 0.0
                    {
                        let volume_profile_end_world_x =
                            left_edge_world + volume_profile_max_w_world;

                        let end_px_x = self
                            .scene
                            .camera
                            .world_to_screen_x(volume_profile_end_world_x, vw_px);

                        if end_px_x.is_finite() && (0.0..=vw_px).contains(&end_px_x) {
                            let tx = (end_px_x - OVERLAY_LABEL_PAD_PX).clamp(0.0, vw_px);
                            let legend = self.intensity_legend_rect(bounds);
                            let ty = volume_profile_label_y(tx, OVERLAY_LABEL_PAD_PX, legend);

                            frame.fill_text(canvas::Text {
                                content: abbr_large_numbers(f64::from(qty)),
                                position: Point::new(tx, ty),
                                size: iced::Pixels(OVERLAY_SCALE_LABEL_TEXT_SIZE),
                                color: tokens.text_primary,
                                font: style::AZERET_MONO,
                                align_x: Alignment::Start.into(),
                                align_y: Alignment::Start.into(),
                                ..canvas::Text::default()
                            });
                        }
                    }
                }

                self.draw_intensity_legend(frame, bounds, theme);
            });

        let Some(pos) = cursor.position_over(bounds) else {
            return vec![scale_labels];
        };

        if self.is_paused && self.paused_control_contains(bounds, pos) {
            return vec![scale_labels];
        }

        let tooltip = self.tooltip_cache.draw(renderer, bounds.size(), |frame| {
            let cursor_local = Point::new(pos.x - bounds.x, pos.y - bounds.y);
            if self.show_icebergs
                && let Some(event) = self.iceberg_events.iter().find(|event| {
                    self.event_screen_position(event, bounds)
                        .is_some_and(|point| point.distance(cursor_local) <= 14.0)
                })
            {
                self.draw_iceberg_tooltip(frame, theme, bounds, cursor_local, event);
                return;
            }
            if let Some(circle) = self.hovered_trade_circle(bounds, cursor_local) {
                self.draw_trade_tooltip(frame, theme, bounds, cursor_local, circle);
                return;
            }
            let cell_width = self.scene.cell.width_world();
            let cell_height = self.scene.cell.height_world();

            let tex_w = self.depth_grid.tex_w() as i64;
            let tex_h = self.depth_grid.tex_h() as i64;

            if tex_w <= 0 || tex_h <= 0 {
                return;
            }

            let origin0 = self.scene.params.origin_x();
            if !origin0.is_finite() || cell_width <= 0.0 || cell_height <= 0.0 {
                return;
            }

            let local_x = pos.x - bounds.x;
            let local_y = pos.y - bounds.y;

            let [world_x, world_y] =
                self.scene
                    .camera
                    .screen_to_world(local_x, local_y, bounds.width, bounds.height);

            let x_bin_rel_f = (world_x / cell_width) + origin0;
            if !x_bin_rel_f.is_finite() {
                return;
            }

            let x_bin_rel = x_bin_rel_f.round();
            let snapped_world_x = (x_bin_rel - origin0) * cell_width;

            let steps_per_y_bin = self.scene.params.steps_per_y_bin();
            let base_rel_y_bin = {
                let steps_at_y = super::step_floor_from_world_y(world_y, cell_height);
                steps_at_y / steps_per_y_bin.max(1)
            };

            let snapped_world_y =
                super::world_y_for_y_bin_center(base_rel_y_bin, steps_per_y_bin, cell_height);

            let snap_px_x = self
                .scene
                .camera
                .world_to_screen_x(snapped_world_x, bounds.width);
            let snap_px_y =
                self.scene
                    .camera
                    .world_to_screen_y(snapped_world_y, bounds.width, bounds.height);

            let x = (snap_px_x.round() + 0.5).clamp(0.0, bounds.width);
            let y = (snap_px_y.round() + 0.5).clamp(0.0, bounds.height);

            if let Interaction::Panning { .. } = interaction {
                self.draw_full_crosshair(frame, theme, bounds, x, y);
                return;
            }

            let base_bucket_abs = self
                .scroll_ref_bucket
                .saturating_add(x_bin_rel_f.round() as i64);

            let y_start_bin = self.scene.params.heatmap_start_bin();

            let any_nonzero = self.tooltip_neighborhood_has_data(
                tex_w,
                tex_h,
                base_rel_y_bin,
                base_bucket_abs,
                y_start_bin,
            );

            if !any_nonzero {
                self.draw_full_crosshair(frame, theme, bounds, x, y);
                return;
            }

            if let Some(neighborhood_rect) = self.tooltip_neighborhood_rect_px(
                bounds,
                origin0,
                cell_width,
                cell_height,
                steps_per_y_bin,
                base_rel_y_bin,
                base_bucket_abs,
            ) {
                self.draw_crosshair_around_rect(frame, theme, bounds, x, y, neighborhood_rect);
                self.draw_neighborhood_outline(frame, theme, neighborhood_rect);
            } else {
                self.draw_full_crosshair(frame, theme, bounds, x, y);
            }

            let tokens = UiTokens::from_theme(theme);
            let bg = tokens.overlay_bg.scale_alpha(0.94);
            let mut layout = TooltipLayout::from_cursor(bounds, local_x, local_y);

            if self.is_paused {
                layout = layout.avoid_overlap(bounds, self.paused_control_local_rect(bounds));
            }

            frame.fill_rectangle(layout.rect.position(), layout.rect.size(), bg);
            draw_card_border(frame, layout.rect, tokens.border_default);

            let denom = self.scene.params.depth_denom().max(1.0);
            let mut high_density_spots = Vec::new();

            for (row_idx, &dy) in TOOLTIP_ROW_OFFSETS.iter().enumerate() {
                let rel_y_bin = base_rel_y_bin.saturating_add(dy);
                let y_tex = rel_y_bin.saturating_sub(y_start_bin);
                if y_tex < 0 || y_tex >= tex_h {
                    continue;
                }

                // Reference bid/ask direction at column offset 0 (current time)
                let ref_bucket = base_bucket_abs.saturating_add(0);
                let ref_x_ring = self.depth_grid.ring_x_for_bucket(ref_bucket) as i64;
                let is_bid_level = if ref_x_ring >= 0 && ref_x_ring < tex_w {
                    let idx = (y_tex as usize) * (tex_w as usize) + (ref_x_ring as usize);
                    if idx < self.depth_grid.bids_len() && idx < self.depth_grid.asks_len() {
                        let bid_u32 = self.depth_grid.get_bid(idx).unwrap_or(0);
                        let ask_u32 = self.depth_grid.get_ask(idx).unwrap_or(0);
                        bid_u32 >= ask_u32
                    } else {
                        rel_y_bin <= 0
                    }
                } else {
                    rel_y_bin <= 0
                };

                let columns = TOOLTIP_COL_OFFSETS
                    .iter()
                    .copied()
                    .map(Some)
                    .chain(std::iter::once(None));
                for (col_idx, time_offset) in columns.enumerate() {
                    let cell_pos = Point::new(
                        layout.rect.x + (col_idx as f32) * (layout.cell_w + layout.col_gap),
                        layout.rect.y + (row_idx as f32) * layout.cell_h,
                    );
                    let cell_size = iced::Size::new(layout.cell_w, layout.cell_h);

                    if let Some(dx) = time_offset {
                        let bucket = base_bucket_abs.saturating_add(dx);
                        let x_ring = self.depth_grid.ring_x_for_bucket(bucket) as i64;
                        if x_ring < 0 || x_ring >= tex_w {
                            continue;
                        }

                        let idx = (y_tex as usize) * (tex_w as usize) + (x_ring as usize);
                        if idx >= self.depth_grid.bids_len() || idx >= self.depth_grid.asks_len() {
                            continue;
                        }

                        let (bid_u32, ask_u32) =
                            match (self.depth_grid.get_bid(idx), self.depth_grid.get_ask(idx)) {
                                (Some(b), Some(a)) => (b, a),
                                _ => continue,
                            };

                        if bid_u32 == 0 && ask_u32 == 0 {
                            continue;
                        }

                        let (_is_bid, qty_u32) = if bid_u32 >= ask_u32 {
                            (true, bid_u32)
                        } else {
                            (false, ask_u32)
                        };

                        let qty: f32 = (qty_u32 as f32) / self.qty_scale;
                        let t = (qty / denom).clamp(0.0, 1.0);

                        if t > 0.70
                            && let Some(base_price) = self.base_price
                        {
                            let steps_per_y_bin = self.scene.params.steps_per_y_bin();
                            let price =
                                base_price.add_steps(rel_y_bin * steps_per_y_bin, self.step);
                            let aggr_time_ms = self.depth_grid.aggr_time_ms();
                            let t_ms = bucket.saturating_mul(aggr_time_ms as i64);
                            let time_str = self
                                .timezone
                                .format_with_kind(
                                    t_ms,
                                    TimeLabelKind::Crosshair { show_millis: true },
                                )
                                .unwrap_or_else(|| "N/A".to_string());
                            high_density_spots.push((price, qty, t, time_str));
                        }

                        let bg_color = viridis_color(t);
                        // Scale the alpha to ensure low values are semi-transparent and dark,
                        // while high values are bright and opaque.
                        let final_bg_color = iced::Color {
                            a: 0.25 + t * 0.75,
                            ..bg_color
                        };

                        frame.fill_rectangle(cell_pos, cell_size, final_bg_color);

                        let text_color =
                            style::readable_text_on(final_bg_color, tokens.text_primary, 4.5);

                        frame.fill_text(canvas::Text {
                            content: abbr_large_numbers(qty as f64),
                            position: layout.cell_center(row_idx, col_idx),
                            size: iced::Pixels(crate::style::text_size::TINY),
                            color: text_color,
                            align_x: Alignment::Center.into(),
                            align_y: Alignment::Center.into(),
                            font: crate::style::AZERET_MONO,
                            ..canvas::Text::default()
                        });
                    } else if let Some(base_price) = self.base_price {
                        let steps_per_y_bin = self.scene.params.steps_per_y_bin();
                        let price = base_price.add_steps(rel_y_bin * steps_per_y_bin, self.step);
                        let price_str = price.to_string(self.label_precision);

                        let text_color = if is_bid_level {
                            tokens.positive
                        } else {
                            tokens.negative
                        };

                        frame.fill_rectangle(
                            cell_pos,
                            cell_size,
                            tokens.overlay_bg.scale_alpha(0.35),
                        );

                        frame.fill_text(canvas::Text {
                            content: price_str,
                            position: layout.cell_center(row_idx, col_idx),
                            size: iced::Pixels(crate::style::text_size::TINY),
                            color: text_color.scale_alpha(0.95),
                            align_x: Alignment::Center.into(),
                            align_y: Alignment::Center.into(),
                            font: crate::style::AZERET_MONO,
                            ..canvas::Text::default()
                        });
                    }
                }
            }

            if !high_density_spots.is_empty() {
                high_density_spots
                    .sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
                high_density_spots.truncate(5);

                let mut lines = Vec::new();
                for (price, qty, t, time_str) in &high_density_spots {
                    let price_str = price.to_string(self.label_precision);
                    let qty_str = abbr_large_numbers(*qty as f64);
                    lines.push(format!(
                        "[{}] Price: {:>10} | Qty: {:>8} | t: {:.2}",
                        time_str, price_str, qty_str, t
                    ));
                }

                let max_len = lines.iter().map(|l| l.len()).max().unwrap_or(0).max(30);
                let border_width = max_len + 4;

                println!("┌{}┐", "─".repeat(border_width));
                let title = "TOP DENSITY SPOTS";
                let padding = (border_width - title.len()) / 2;
                println!(
                    "│{}{}{}│",
                    " ".repeat(padding),
                    title,
                    " ".repeat(border_width - title.len() - padding)
                );
                println!("├{}┤", "─".repeat(border_width));
                for line in lines {
                    let right_pad = border_width - 2 - line.len();
                    println!("│  {}{}│", line, " ".repeat(right_pad));
                }
                println!("└{}┘", "─".repeat(border_width));
            }
        });

        vec![tooltip, scale_labels]
    }

    fn mouse_interaction(
        &self,
        interaction: &Interaction,
        bounds: iced::Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if let Some(pos) = cursor.position_over(bounds) {
            if self.is_paused && self.paused_control_contains(bounds, pos) {
                return mouse::Interaction::Pointer;
            }

            if let Interaction::Panning { .. } = interaction {
                mouse::Interaction::Grabbing
            } else {
                mouse::Interaction::Crosshair
            }
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a> OverlayCanvas<'a> {
    fn trade_circle_screen_position(&self, circle: &CircleInstance, bounds: Rectangle) -> Point {
        let world_x = (circle.x_bin_rel as f32 + circle.x_frac - self.scene.params.origin_x())
            * self.scene.cell.width_world();
        Point::new(
            self.scene.camera.world_to_screen_x(world_x, bounds.width),
            self.scene
                .camera
                .world_to_screen_y(circle.y_world, bounds.width, bounds.height),
        )
    }

    fn hovered_trade_circle(&self, bounds: Rectangle, cursor: Point) -> Option<&CircleInstance> {
        self.scene.circles.iter().rev().find(|circle| {
            let center = self.trade_circle_screen_position(circle, bounds);
            center.distance(cursor) <= circle.radius_px.max(4.0) + 3.0
        })
    }

    fn draw_trade_tooltip(
        &self,
        frame: &mut canvas::Frame,
        theme: &Theme,
        bounds: Rectangle,
        cursor: Point,
        circle: &CircleInstance,
    ) {
        let tokens = UiTokens::from_theme(theme);
        let width = 270.0_f32.min((bounds.width - 16.0).max(160.0));
        let height = 116.0;
        let x = if cursor.x + width + 12.0 <= bounds.width {
            cursor.x + 12.0
        } else {
            cursor.x - width - 12.0
        }
        .clamp(8.0, (bounds.width - width - 8.0).max(8.0));
        let y = (cursor.y - height * 0.5).clamp(8.0, (bounds.height - height - 8.0).max(8.0));
        frame.fill_rectangle(
            Point::new(x, y),
            iced::Size::new(width, height),
            tokens.overlay_bg.scale_alpha(0.96),
        );
        draw_card_border(
            frame,
            Rectangle::new(Point::new(x, y), iced::Size::new(width, height)),
            tokens.border_default,
        );

        let price = Price::from_units(circle.price_units);
        let bucket = self
            .scroll_ref_bucket
            .saturating_add(i64::from(circle.x_bin_rel));
        let timestamp_ms = bucket.saturating_mul(self.aggr_time_ms as i64);
        let timestamp = self
            .timezone
            .format_with_kind(timestamp_ms, TimeLabelKind::Crosshair { show_millis: true })
            .unwrap_or_else(|| timestamp_ms.to_string());
        let side = if circle.is_sell != 0 {
            "Aggressive sell"
        } else {
            "Aggressive buy"
        };
        let side_color = if circle.is_sell != 0 {
            tokens.negative
        } else {
            tokens.positive
        };
        let lines = [
            side.to_string(),
            format!("Time       {timestamp}"),
            format!("Price      {}", price.to_string(self.label_precision)),
            format!("Quantity   {}", abbr_large_numbers(circle.qty as f64)),
            format!(
                "Rendering  {}",
                if circle.style_3d != 0 { "3D" } else { "2D" }
            ),
        ];
        for (index, line) in lines.into_iter().enumerate() {
            frame.fill_text(canvas::Text {
                content: line,
                position: Point::new(x + 10.0, y + 10.0 + index as f32 * 20.0),
                size: iced::Pixels(if index == 0 { 13.0 } else { 11.0 }),
                color: if index == 0 {
                    side_color
                } else {
                    tokens.text_primary
                },
                font: style::AZERET_MONO,
                ..canvas::Text::default()
            });
        }
    }

    fn event_screen_position(&self, event: &IcebergEvent, bounds: Rectangle) -> Option<Point> {
        let base_price = self.base_price?;
        if self.aggr_time_ms == 0 {
            return None;
        }
        let bucket = i64::try_from(event.confirmed_at.as_u64() / self.aggr_time_ms).ok()?;
        let relative_bucket = bucket.saturating_sub(self.scroll_ref_bucket);
        let world_x =
            (relative_bucket as f32 - self.scene.params.origin_x()) * self.scene.cell.width_world();
        let step_units = self.step.units.max(1);
        let steps_per_bin = self.scene.params.steps_per_y_bin().max(1);
        let relative_bin = if let Some(anchor) = self.y_anchor {
            ((event.price.units - anchor.units).div_euclid(step_units) / steps_per_bin)
                - ((base_price.units - anchor.units).div_euclid(step_units) / steps_per_bin)
        } else {
            (event.price.units - base_price.units).div_euclid(step_units) / steps_per_bin
        };
        let world_y = -((relative_bin as f32 + 0.5) * self.scene.cell.height_world());
        Some(Point::new(
            self.scene.camera.world_to_screen_x(world_x, bounds.width),
            self.scene
                .camera
                .world_to_screen_y(world_y, bounds.width, bounds.height),
        ))
    }

    fn draw_iceberg_tooltip(
        &self,
        frame: &mut canvas::Frame,
        theme: &Theme,
        bounds: Rectangle,
        cursor: Point,
        event: &IcebergEvent,
    ) {
        let tokens = UiTokens::from_theme(theme);
        let width = 350.0;
        let height = 218.0;
        let x = if cursor.x + width + 12.0 > bounds.width {
            cursor.x - width - 12.0
        } else {
            cursor.x + 12.0
        }
        .max(4.0);
        let y = (cursor.y - height / 2.0).clamp(4.0, (bounds.height - height - 4.0).max(4.0));
        frame.fill_rectangle(
            Point::new(x, y),
            iced::Size::new(width, height),
            tokens.overlay_bg.scale_alpha(0.96),
        );
        draw_card_border(
            frame,
            Rectangle::new(Point::new(x, y), iced::Size::new(width, height)),
            tokens.border_default,
        );
        let title = match event.side {
            IcebergSide::PossibleBuy => "Possible Buy Iceberg Binance",
            IcebergSide::PossibleSell => "Possible Sell Iceberg Binance",
        };
        let aggressive = match event.side {
            IcebergSide::PossibleBuy => "Aggressive sells",
            IcebergSide::PossibleSell => "Aggressive buys",
        };
        let lines = [
            title.to_string(),
            format!("Price                     {:.8}", event.price.to_f64()),
            format!("Score                     {} / 100", event.score),
            format!(
                "{aggressive:<25}{:.8}",
                event.aggressive_executed_qty.to_f64()
            ),
            format!(
                "Peak displayed            {:.8}",
                event.peak_displayed_qty.to_f64()
            ),
            format!(
                "Executed / displayed      {:.2}×",
                event.executed_to_displayed
            ),
            format!(
                "Replenished               {:.8}",
                event.replenished_qty.to_f64()
            ),
            format!("Refill cycles              {}", event.refill_count),
            format!(
                "Median refill latency     {}",
                event
                    .median_refill_latency_ms
                    .map_or("-".to_string(), |value| format!("{value} ms"))
            ),
            format!(
                "Adverse movement           {} ticks",
                event.maximum_adverse_ticks
            ),
            format!(
                "Hidden lower bound        {:.8}",
                event.hidden_lower_bound_qty.to_f64()
            ),
            format!("Data quality              {:?}", event.data_quality),
        ];
        for (index, line) in lines.into_iter().enumerate() {
            frame.fill_text(canvas::Text {
                content: line,
                position: Point::new(x + 10.0, y + 10.0 + index as f32 * 16.5),
                size: iced::Pixels(if index == 0 { 12.0 } else { 10.5 }),
                color: tokens.text_primary,
                font: style::AZERET_MONO,
                ..canvas::Text::default()
            });
        }
    }

    fn paused_control_contains(&self, bounds: Rectangle, point_abs: Point) -> bool {
        ui::paused_control_rect(bounds).contains(point_abs)
    }

    fn paused_control_local_rect(&self, bounds: Rectangle) -> Rectangle {
        let control_abs = ui::paused_control_rect(bounds);

        Rectangle {
            x: control_abs.x - bounds.x,
            y: control_abs.y - bounds.y,
            width: control_abs.width,
            height: control_abs.height,
        }
    }

    fn draw_paused_control(
        &self,
        frame: &mut canvas::Frame,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        let tokens = UiTokens::from_theme(theme);
        let control_rect = self.paused_control_local_rect(bounds);

        let icon_size = ui::pause_icon_size(bounds);
        let icon_rect = Rectangle {
            x: control_rect.x + control_rect.width - PAUSED_CTRL_BG_PAD_X - icon_size,
            y: control_rect.y + ((control_rect.height - icon_size) * 0.5),
            width: icon_size,
            height: icon_size,
        };

        let hovered = cursor
            .position_over(bounds)
            .map(|p| self.paused_control_contains(bounds, p))
            .unwrap_or(false);

        let bg_alpha = if hovered { 0.95 } else { 0.85 };

        frame.fill_rectangle(
            control_rect.position(),
            control_rect.size(),
            tokens.overlay_bg.scale_alpha(bg_alpha),
        );
        draw_card_border(
            frame,
            control_rect,
            if hovered {
                tokens.accent
            } else {
                tokens.border_default
            },
        );

        let inset = (icon_rect.width * 0.18).max(1.0);
        let left = icon_rect.x + inset;
        let right = icon_rect.x + icon_rect.width - inset;
        let top = icon_rect.y + inset;
        let bottom = icon_rect.y + icon_rect.height - inset;
        let mid_y = (top + bottom) * 0.5;

        let mut b = canvas::path::Builder::new();
        b.move_to(Point::new(left, top));
        b.line_to(Point::new(right, mid_y));
        b.line_to(Point::new(left, bottom));
        b.close();

        frame.fill(&b.build(), tokens.accent);

        frame.fill_text(canvas::Text {
            content: PAUSED_CTRL_TEXT.to_owned(),
            position: Point::new(
                icon_rect.x - PAUSED_CTRL_ICON_GAP_PX,
                control_rect.y + (control_rect.height * 0.5),
            ),
            size: iced::Pixels(PAUSED_CTRL_LABEL_TEXT_SIZE),
            color: style::readable_text_on(tokens.overlay_bg, tokens.text_primary, 4.5),
            font: style::AZERET_MONO,
            align_x: Alignment::End.into(),
            align_y: Alignment::Center.into(),
            ..canvas::Text::default()
        });
    }

    fn intensity_legend_rect(&self, bounds: Rectangle) -> Option<Rectangle> {
        if bounds.width < 180.0 || bounds.height < 56.0 || self.depth_grid.tex_w() == 0 {
            return None;
        }

        let denom = self.scene.params.depth_denom();
        let max_label = if denom.is_finite() && denom > 0.0 {
            Some(format!("Max {}", abbr_large_numbers(f64::from(denom))))
        } else {
            None
        };

        let text_w = |s: &str| s.chars().count() as f32 * LEGEND_TEXT_SIZE * LEGEND_CHAR_W_RATIO;
        let entries = ["Bid", "Ask"];
        let mut content_w = 0.0;
        for (idx, label) in entries.iter().enumerate() {
            if idx > 0 {
                content_w += LEGEND_GAP_PX * 2.0;
            }
            content_w += LEGEND_SWATCH_PX + LEGEND_GAP_PX + text_w(label);
        }
        if let Some(max_label) = max_label.as_deref() {
            content_w += LEGEND_GAP_PX * 2.0 + text_w(max_label);
        }

        let card_w = content_w + LEGEND_PAD_PX * 2.0;
        let card_h = LEGEND_ROW_H_PX + LEGEND_PAD_PX * 2.0;
        if card_w > bounds.width - LEGEND_MARGIN_PX * 2.0
            || card_h > bounds.height - LEGEND_MARGIN_PX * 2.0
        {
            return None;
        }

        Some(Rectangle::new(
            Point::new(LEGEND_MARGIN_PX, LEGEND_MARGIN_PX),
            iced::Size::new(card_w, card_h),
        ))
    }

    fn draw_intensity_legend(&self, frame: &mut canvas::Frame, bounds: Rectangle, theme: &Theme) {
        let Some(card) = self.intensity_legend_rect(bounds) else {
            return;
        };

        let tokens = UiTokens::from_theme(theme);
        let palette = HeatmapPalette::from_theme_and_scheme(theme, self.color_scheme);
        let bid_color = linear_to_srgb_color(palette.bid_rgb);
        let ask_color = linear_to_srgb_color(palette.ask_rgb);

        let denom = self.scene.params.depth_denom();
        let max_label = if denom.is_finite() && denom > 0.0 {
            Some(format!("Max {}", abbr_large_numbers(f64::from(denom))))
        } else {
            None
        };

        let text_w = |s: &str| s.chars().count() as f32 * LEGEND_TEXT_SIZE * LEGEND_CHAR_W_RATIO;
        let entries = [("Bid", bid_color), ("Ask", ask_color)];
        frame.fill_rectangle(
            card.position(),
            card.size(),
            tokens.overlay_bg.scale_alpha(0.90),
        );
        draw_card_border(frame, card, tokens.border_subtle);

        let center_y = card.y + card.height * 0.5;
        let mut x = card.x + LEGEND_PAD_PX;
        for (idx, (label, swatch)) in entries.iter().enumerate() {
            if idx > 0 {
                x += LEGEND_GAP_PX * 2.0;
            }
            let swatch_rect = Rectangle::new(
                Point::new(x, center_y - LEGEND_SWATCH_PX * 0.5),
                iced::Size::new(LEGEND_SWATCH_PX, LEGEND_SWATCH_PX),
            );
            frame.fill_rectangle(swatch_rect.position(), swatch_rect.size(), *swatch);
            frame.stroke(
                &Path::rectangle(swatch_rect.position(), swatch_rect.size()),
                canvas::Stroke {
                    style: canvas::Style::Solid(tokens.border_subtle),
                    width: 1.0,
                    ..canvas::Stroke::default()
                },
            );
            x += LEGEND_SWATCH_PX + LEGEND_GAP_PX;
            frame.fill_text(canvas::Text {
                content: (*label).to_owned(),
                position: Point::new(x, center_y),
                size: iced::Pixels(LEGEND_TEXT_SIZE),
                color: tokens.text_primary,
                font: style::AZERET_MONO,
                align_x: Alignment::Start.into(),
                align_y: Alignment::Center.into(),
                ..canvas::Text::default()
            });
            x += text_w(label);
        }
        if let Some(max_label) = max_label.as_deref() {
            x += LEGEND_GAP_PX * 2.0;
            frame.fill_text(canvas::Text {
                content: max_label.to_owned(),
                position: Point::new(x, center_y),
                size: iced::Pixels(LEGEND_TEXT_SIZE),
                color: tokens.text_secondary,
                font: style::AZERET_MONO,
                align_x: Alignment::Start.into(),
                align_y: Alignment::Center.into(),
                ..canvas::Text::default()
            });
        }
    }

    fn draw_full_crosshair(
        &self,
        frame: &mut canvas::Frame,
        theme: &Theme,
        bounds: Rectangle,
        x: f32,
        y: f32,
    ) {
        frame.stroke(
            &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
            style::dashed_line(theme),
        );
        frame.stroke(
            &Path::line(Point::new(0.0, y), Point::new(bounds.width, y)),
            style::dashed_line(theme),
        );
    }

    fn draw_crosshair_around_rect(
        &self,
        frame: &mut canvas::Frame,
        theme: &Theme,
        bounds: Rectangle,
        x: f32,
        y: f32,
        rect: Rectangle,
    ) {
        let cut_left = (rect.x - HIGHLIGHT_CROSSHAIR_GAP_PX).clamp(0.0, bounds.width);
        let cut_right = (rect.x + rect.width + HIGHLIGHT_CROSSHAIR_GAP_PX).clamp(0.0, bounds.width);
        let cut_top = (rect.y - HIGHLIGHT_CROSSHAIR_GAP_PX).clamp(0.0, bounds.height);
        let cut_bottom =
            (rect.y + rect.height + HIGHLIGHT_CROSSHAIR_GAP_PX).clamp(0.0, bounds.height);

        if (cut_left..=cut_right).contains(&x) {
            if cut_top > 0.0 {
                frame.stroke(
                    &Path::line(Point::new(x, 0.0), Point::new(x, cut_top)),
                    style::dashed_line(theme),
                );
            }
            if cut_bottom < bounds.height {
                frame.stroke(
                    &Path::line(Point::new(x, cut_bottom), Point::new(x, bounds.height)),
                    style::dashed_line(theme),
                );
            }
        } else {
            frame.stroke(
                &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
                style::dashed_line(theme),
            );
        }

        if (cut_top..=cut_bottom).contains(&y) {
            if cut_left > 0.0 {
                frame.stroke(
                    &Path::line(Point::new(0.0, y), Point::new(cut_left, y)),
                    style::dashed_line(theme),
                );
            }
            if cut_right < bounds.width {
                frame.stroke(
                    &Path::line(Point::new(cut_right, y), Point::new(bounds.width, y)),
                    style::dashed_line(theme),
                );
            }
        } else {
            frame.stroke(
                &Path::line(Point::new(0.0, y), Point::new(bounds.width, y)),
                style::dashed_line(theme),
            );
        }
    }

    fn draw_neighborhood_outline(&self, frame: &mut canvas::Frame, theme: &Theme, rect: Rectangle) {
        let mut rect_w = rect.width.max(0.0);
        let mut rect_h = rect.height.max(0.0);

        if rect_w < 1.0 || rect_h < 1.0 {
            return;
        }

        let tokens = UiTokens::from_theme(theme);

        let stroke = canvas::Stroke {
            style: canvas::Style::Solid(tokens.border_strong.scale_alpha(HIGHLIGHT_BORDER_ALPHA)),
            width: HIGHLIGHT_BORDER_WIDTH_PX,
            ..canvas::Stroke::default()
        };

        let x = rect.x.round() + 0.5;
        let y = rect.y.round() + 0.5;
        rect_w = (rect_w.round() - 1.0).max(0.0);
        rect_h = (rect_h.round() - 1.0).max(0.0);

        frame.stroke(
            &Path::rectangle(Point::new(x, y), iced::Size::new(rect_w, rect_h)),
            stroke,
        );
    }

    fn tooltip_neighborhood_has_data(
        &self,
        tex_w: i64,
        tex_h: i64,
        base_rel_y_bin: i64,
        base_bucket_abs: i64,
        y_start_bin: i64,
    ) -> bool {
        for &dy in &TOOLTIP_ROW_OFFSETS {
            let rel_y_bin = base_rel_y_bin.saturating_add(dy);
            let y_tex = rel_y_bin.saturating_sub(y_start_bin);
            if y_tex < 0 || y_tex >= tex_h {
                continue;
            }

            for &dx in &TOOLTIP_COL_OFFSETS {
                let bucket = base_bucket_abs.saturating_add(dx);
                let x_ring = self.depth_grid.ring_x_for_bucket(bucket) as i64;
                if x_ring < 0 || x_ring >= tex_w {
                    continue;
                }

                let idx = (y_tex as usize) * (tex_w as usize) + (x_ring as usize);

                if let Some((bid, ask)) = self.depth_grid.get_pair(idx)
                    && (bid != 0 || ask != 0)
                {
                    return true;
                }
            }
        }

        false
    }

    fn tooltip_neighborhood_rect_px(
        &self,
        bounds: Rectangle,
        origin0: f32,
        cell_width: f32,
        cell_height: f32,
        steps_per_y_bin: i64,
        base_rel_y_bin: i64,
        base_bucket_abs: i64,
    ) -> Option<Rectangle> {
        let min_col = TOOLTIP_COL_OFFSETS.iter().copied().min()?;
        let max_col = TOOLTIP_COL_OFFSETS.iter().copied().max()?;
        let min_row = TOOLTIP_ROW_OFFSETS.iter().copied().min()?;
        let max_row = TOOLTIP_ROW_OFFSETS.iter().copied().max()?;

        let left_bucket = base_bucket_abs.saturating_add(min_col);
        let right_bucket_excl = base_bucket_abs.saturating_add(max_col.saturating_add(1));

        let left_world_x = (((left_bucket - self.scroll_ref_bucket) as f32) - origin0) * cell_width;
        let right_world_x =
            (((right_bucket_excl - self.scroll_ref_bucket) as f32) - origin0) * cell_width;

        let min_rel_y_bin = base_rel_y_bin.saturating_add(min_row);
        let max_rel_y_bin = base_rel_y_bin.saturating_add(max_row);
        let y_bin_h_world = (steps_per_y_bin.max(1) as f32) * cell_height;

        let top_world_y = -((max_rel_y_bin as f32 + 1.0) * y_bin_h_world);
        let bottom_world_y = -((min_rel_y_bin as f32) * y_bin_h_world);

        let [x0_px, y0_px] = self.scene.camera.world_to_screen(
            left_world_x,
            top_world_y,
            bounds.width,
            bounds.height,
        );
        let [x1_px, y1_px] = self.scene.camera.world_to_screen(
            right_world_x,
            bottom_world_y,
            bounds.width,
            bounds.height,
        );

        if !x0_px.is_finite() || !y0_px.is_finite() || !x1_px.is_finite() || !y1_px.is_finite() {
            return None;
        }

        let left_px = x0_px.min(x1_px).clamp(0.0, bounds.width);
        let right_px = x0_px.max(x1_px).clamp(0.0, bounds.width);
        let top_px = y0_px.min(y1_px).clamp(0.0, bounds.height);
        let bottom_px = y0_px.max(y1_px).clamp(0.0, bounds.height);

        let rect_w = (right_px - left_px).max(0.0);
        let rect_h = (bottom_px - top_px).max(0.0);

        if rect_w < 1.0 || rect_h < 1.0 {
            return None;
        }

        Some(Rectangle {
            x: left_px,
            y: top_px,
            width: rect_w,
            height: rect_h,
        })
    }
}

/// Returns the Volume Profile denom label Y position, moved below the
/// intensity legend when their horizontal spans overlap.
fn volume_profile_label_y(tx: f32, base_ty: f32, legend: Option<Rectangle>) -> f32 {
    let Some(legend) = legend else {
        return base_ty;
    };
    let overlaps_horizontally = tx >= legend.x - 4.0 && tx <= legend.x + legend.width + 6.0;
    let overlaps_vertically =
        base_ty < legend.y + legend.height && base_ty + OVERLAY_SCALE_LABEL_TEXT_SIZE > legend.y;
    if overlaps_horizontally && overlaps_vertically {
        legend.y + legend.height + 4.0
    } else {
        base_ty
    }
}

fn draw_card_border(frame: &mut canvas::Frame, rect: Rectangle, color: iced::Color) {
    if rect.width < 2.0 || rect.height < 2.0 {
        return;
    }

    let stroke = canvas::Stroke {
        style: canvas::Style::Solid(color),
        width: 1.0,
        ..canvas::Stroke::default()
    };
    frame.stroke(
        &Path::rectangle(
            Point::new(rect.x + 0.5, rect.y + 0.5),
            iced::Size::new((rect.width - 1.0).max(0.0), (rect.height - 1.0).max(0.0)),
        ),
        stroke,
    );
}

fn linear_to_srgb_color(rgb: [f32; 3]) -> iced::Color {
    let channel = |u: f32| {
        let u = u.clamp(0.0, 1.0);
        if u <= 0.003_130_8 {
            u * 12.92
        } else {
            1.055 * u.powf(1.0 / 2.4) - 0.055
        }
    };
    iced::Color::from_rgb(channel(rgb[0]), channel(rgb[1]), channel(rgb[2]))
}

fn viridis_color(t: f32) -> iced::Color {
    let t = t.clamp(0.0, 1.0);
    let c0: [f32; 3] = [0.277_727_34, 0.005_407_344_5, 0.334_099_8];
    let c1: [f32; 3] = [0.105_093_04, 1.404_613_5, 1.384_590_1];
    let c2: [f32; 3] = [-0.330_861_84, 0.214_847_56, 0.095_095_165];
    let c3: [f32; 3] = [-4.634_230_6, -5.799_101, -19.332_441];
    let c4: [f32; 3] = [6.228_27, 14.179_934, 56.690_55];
    let c5: [f32; 3] = [4.776_385, -13.745_146, -65.353_035];
    let c6: [f32; 3] = [-5.435_456, 4.645_852_6, 26.312_435];

    let mut color = [0.0; 3];
    for i in 0..3 {
        color[i] =
            c0[i] + t * (c1[i] + t * (c2[i] + t * (c3[i] + t * (c4[i] + t * (c5[i] + t * c6[i])))));
        color[i] = color[i].clamp(0.0, 1.0);
    }

    iced::Color::from_rgb(color[0], color[1], color[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_profile_label_shifts_below_intensity_legend_on_overlap() {
        let legend = Rectangle::new(
            Point::new(LEGEND_MARGIN_PX, LEGEND_MARGIN_PX),
            iced::Size::new(120.0, LEGEND_ROW_H_PX + LEGEND_PAD_PX * 2.0),
        );

        let overlap_tx = legend.x + 10.0;
        assert_eq!(
            volume_profile_label_y(overlap_tx, OVERLAY_LABEL_PAD_PX, Some(legend)),
            legend.y + legend.height + 4.0
        );

        let clear_tx = legend.x + legend.width + 40.0;
        assert_eq!(
            volume_profile_label_y(clear_tx, OVERLAY_LABEL_PAD_PX, Some(legend)),
            OVERLAY_LABEL_PAD_PX
        );
        assert_eq!(
            volume_profile_label_y(overlap_tx, OVERLAY_LABEL_PAD_PX, None),
            OVERLAY_LABEL_PAD_PX
        );
    }
}
