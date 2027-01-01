use std::collections::BTreeMap;

use super::draw_cluster_text;
use crate::style;
use data::chart::kline::{
    ClusterKind, FootprintStudy, FootprintSummary, KlineTrades, NPoc, PointOfControl,
};
use data::config::theme::{composite_color, mix_color};
use data::util::abbr_large_numbers;
use exchange::Kline;
use exchange::unit::{Price, PriceStep, Qty};
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Point, Rectangle, Size};

const FULL_MIN_SCREEN_WIDTH: f32 = 62.0;
const AUTO_FULL_MIN_SCREEN_HEIGHT: f32 = 11.0;
const COMPACT_MIN_SCREEN_WIDTH: f32 = 46.0;
const AUTO_COMPACT_TARGET_BAND_HEIGHT: f32 = 13.0;
const STATIC_MIN_TEXT_SCREEN_HEIGHT: f32 = 8.0;
const AUTO_AGGREGATE_MIN_BAND_HEIGHT: f32 = 3.0;
const COMPACT_QTY_MAX_SCREEN_WIDTH: f32 = 68.0;
const SUMMARY_MIN_SCREEN_WIDTH: f32 = 48.0;
const MAX_GROUP_STEPS: f32 = 4096.0;
const TEXT_CONTRAST_MINIMUM: f32 = 4.5;
const HAIRLINE_PIXELS: f32 = 1.0;
const POC_OUTLINE_PIXELS: f32 = 1.5;

/// Display-only level of detail for footprint cluster rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FootprintDetailTier {
    Full,
    Compact,
    CompactGrouped,
    Aggregate,
}

impl FootprintDetailTier {
    fn from_screen(screen_w: f32, screen_h: f32, auto_grouping: bool) -> Self {
        if auto_grouping {
            if screen_w >= FULL_MIN_SCREEN_WIDTH && screen_h >= AUTO_FULL_MIN_SCREEN_HEIGHT {
                Self::Full
            } else if screen_w >= COMPACT_MIN_SCREEN_WIDTH {
                Self::CompactGrouped
            } else {
                Self::Aggregate
            }
        } else if screen_w >= FULL_MIN_SCREEN_WIDTH && screen_h >= STATIC_MIN_TEXT_SCREEN_HEIGHT {
            Self::Full
        } else if screen_w >= COMPACT_MIN_SCREEN_WIDTH && screen_h >= STATIC_MIN_TEXT_SCREEN_HEIGHT
        {
            Self::Compact
        } else {
            Self::Aggregate
        }
    }
}

pub(super) fn imbalance_study(studies: &[FootprintStudy]) -> Option<(usize, Option<usize>, bool)> {
    studies.iter().find_map(|study| {
        if let FootprintStudy::Imbalance {
            threshold,
            color_scale,
            ignore_zeros,
        } = study
        {
            Some((*threshold, *color_scale, *ignore_zeros))
        } else {
            None
        }
    })
}

fn draw_footprint_kline(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    candle_width: f32,
    kline: &Kline,
    palette: &Palette,
) {
    let y_open = price_to_y(kline.open);
    let y_high = price_to_y(kline.high);
    let y_low = price_to_y(kline.low);
    let y_close = price_to_y(kline.close);

    let body_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    frame.fill_rectangle(
        Point::new(x_position - (candle_width / 8.0), y_open.min(y_close)),
        Size::new(candle_width / 4.0, (y_open - y_close).abs()),
        body_color,
    );

    let wick_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    let marker_line = Stroke::with_color(
        Stroke {
            width: 1.0,
            ..Default::default()
        },
        wick_color.scale_alpha(0.6),
    );
    frame.stroke(
        &Path::line(
            Point::new(x_position, y_high),
            Point::new(x_position, y_low),
        ),
        marker_line,
    );
}

/// Horizontal bounds of the drawable content inside one footprint cell.
#[derive(Clone, Copy)]
struct CellContentArea {
    x_position: f32,
    left: f32,
    right: f32,
}

impl CellContentArea {
    fn new(x_position: f32, layout: &FootprintCellLayout<'_>) -> Self {
        let bar_width_factor: f32 = 0.9;
        let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

        let cell_left = x_position - (layout.cell_w / 2.0);
        Self {
            x_position,
            left: cell_left + inset,
            right: x_position + (layout.cell_w / 2.0) - inset,
        }
    }
}

/// One display row. When rows are grouped to stay readable on screen, this
/// holds the summed volume of one price-aligned visual band without changing
/// the underlying footprint trades.
struct VisualRow {
    price: Price,
    height: f32,
    buy_qty: Qty,
    sell_qty: Qty,
    is_poc: bool,
    buy_imbalance: Option<f32>,
    sell_imbalance: Option<f32>,
}

#[derive(Clone, Copy)]
struct FootprintRenderPlan {
    group_steps: i64,
    row_height: f32,
    text_size: f32,
    show_text: bool,
    compact_qty: bool,
}

impl FootprintRenderPlan {
    fn new(
        layout: &FootprintCellLayout<'_>,
        scaling: f32,
        x_position: f32,
        has_imbalance: bool,
        auto_grouping: bool,
    ) -> Self {
        let scale = scaling.max(f32::EPSILON);
        let (screen_w, screen_h) = layout.screen_dims(scaling);
        let tier = layout.tier(scaling, auto_grouping);
        let group_steps = layout.group_steps(scaling, auto_grouping);
        let half_table_screen_w =
            layout.half_table_screen_width(x_position, scaling, has_imbalance);
        let (row_height, text_px) = if auto_grouping {
            let row_height = group_steps as f32 * layout.cell_h;
            let row_screen_h = row_height * scale;
            (
                row_height,
                (row_screen_h * 0.58)
                    .clamp(8.5, 11.0)
                    .min((half_table_screen_w * 0.30).clamp(8.0, 11.0)),
            )
        } else {
            (
                layout.cell_h,
                (screen_h * 0.62)
                    .clamp(7.5, 11.0)
                    .min((half_table_screen_w * 0.30).clamp(7.5, 11.0)),
            )
        };
        let show_text = !matches!(tier, FootprintDetailTier::Aggregate);
        let compact_qty = screen_w < COMPACT_QTY_MAX_SCREEN_WIDTH;
        let text_size = if show_text { text_px / scale } else { 0.0 };

        Self {
            group_steps,
            row_height,
            text_size,
            show_text,
            compact_qty,
        }
    }
}

#[derive(Default)]
struct VisualBandAccumulator {
    buy_qty: Qty,
    sell_qty: Qty,
    buy_imbalance: Option<f32>,
    sell_imbalance: Option<f32>,
}

fn merge_imbalance_alpha(target: &mut Option<f32>, alpha: Option<f32>) {
    if let Some(alpha) = alpha {
        *target = Some(target.map_or(alpha, |current| current.max(alpha)));
    }
}

/// Maps raw footprint price levels into display rows. A single-step group
/// preserves every raw level one to one, so the static tick multiplier never
/// merges prices. Larger groups build deterministic, price-aligned, and volume
/// conserving bands centered on their geometric midpoint.
fn build_visual_rows(
    footprint: &KlineTrades,
    step: PriceStep,
    group_steps: i64,
    cell_height: f32,
    imbalance: Option<(usize, Option<usize>, bool)>,
) -> Vec<VisualRow> {
    let group_steps = group_steps.max(1);
    if group_steps == 1 {
        let poc_price = footprint.poc.as_ref().map(|poc| poc.price);
        let mut rows: Vec<VisualRow> = footprint
            .trades
            .iter()
            .map(|(price, group)| {
                let (buy_imbalance, sell_imbalance) = match imbalance {
                    Some((threshold, color_scale, ignore_zeros)) => (
                        ImbalanceSide::Buy.color_alpha(
                            footprint,
                            *price,
                            group.buy_qty.to_f64(),
                            step,
                            threshold,
                            color_scale,
                            ignore_zeros,
                        ),
                        ImbalanceSide::Sell.color_alpha(
                            footprint,
                            *price,
                            group.sell_qty.to_f64(),
                            step,
                            threshold,
                            color_scale,
                            ignore_zeros,
                        ),
                    ),
                    None => (None, None),
                };

                VisualRow {
                    price: *price,
                    height: cell_height,
                    buy_qty: group.buy_qty,
                    sell_qty: group.sell_qty,
                    is_poc: poc_price == Some(*price),
                    buy_imbalance,
                    sell_imbalance,
                }
            })
            .collect();
        rows.sort_by_key(|row| row.price.units);
        return rows;
    }

    let step_units = step.units.max(1);
    let group_units = step_units.saturating_mul(group_steps).max(1);
    let mut bands: BTreeMap<i64, VisualBandAccumulator> = BTreeMap::new();
    for (price, group) in &footprint.trades {
        let key = price.units.div_euclid(group_units);
        let band = bands.entry(key).or_default();
        band.buy_qty += group.buy_qty;
        band.sell_qty += group.sell_qty;
        if let Some((threshold, color_scale, ignore_zeros)) = imbalance {
            let buy_alpha = ImbalanceSide::Buy.color_alpha(
                footprint,
                *price,
                group.buy_qty.to_f64(),
                step,
                threshold,
                color_scale,
                ignore_zeros,
            );
            let sell_alpha = ImbalanceSide::Sell.color_alpha(
                footprint,
                *price,
                group.sell_qty.to_f64(),
                step,
                threshold,
                color_scale,
                ignore_zeros,
            );
            merge_imbalance_alpha(&mut band.buy_imbalance, buy_alpha);
            merge_imbalance_alpha(&mut band.sell_imbalance, sell_alpha);
        }
    }

    let poc_key = footprint
        .poc
        .as_ref()
        .map(|poc| poc.price.units.div_euclid(group_units));
    let height = group_steps as f32 * cell_height;
    let band_center_offset = group_units.saturating_sub(step_units) / 2;

    bands
        .into_iter()
        .map(|(key, band)| {
            let bucket_start_units = key.saturating_mul(group_units);
            VisualRow {
                price: Price::from_units(bucket_start_units.saturating_add(band_center_offset)),
                height,
                buy_qty: band.buy_qty,
                sell_qty: band.sell_qty,
                is_poc: poc_key == Some(key),
                buy_imbalance: band.buy_imbalance,
                sell_imbalance: band.sell_imbalance,
            }
        })
        .collect()
}

/// Largest cluster quantity after grouping. Grouped rows sum multiple ticks,
/// so the ungrouped maximum can be too small and must scale up to the largest
/// grouped row value to keep fills and bars inside their cells.
fn effective_max_cluster_qty(
    base_max: f64,
    rows: &[VisualRow],
    cluster: ClusterKind,
    group_steps: i64,
) -> f64 {
    if group_steps <= 1 {
        return base_max;
    }

    let grouped_max = rows
        .iter()
        .map(|row| {
            let buy = row.buy_qty.to_f64();
            let sell = row.sell_qty.to_f64();
            match cluster {
                ClusterKind::Table | ClusterKind::BidAsk => buy.max(sell),
                ClusterKind::VolumeProfile => buy + sell,
                ClusterKind::DeltaProfile => (buy - sell).abs(),
            }
        })
        .fold(0.0_f64, f64::max);

    base_max.max(grouped_max)
}

/// Shared style and geometry for one footprint cluster cell.
struct ClusterCellContext<'a, 'pal, 'y, Y: Fn(Price) -> f32> {
    price_to_y: &'y Y,
    layout: &'a FootprintCellLayout<'pal>,
    rows: &'a [VisualRow],
    row_height: f32,
    scaling: f32,
    max_cluster_qty: f64,
    text_size: f32,
    show_text: bool,
    compact_qty: bool,
    imbalance_enabled: bool,
    text_color: Color,
    area: CellContentArea,
}

impl<Y: Fn(Price) -> f32> ClusterCellContext<'_, '_, '_, Y> {
    fn draw_profile(&self, frame: &mut canvas::Frame, kline: &Kline) {
        let layout = self.layout;
        let area = ProfileArea::new(
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
            self.imbalance_enabled,
        );
        let bar_alpha = footprint_bar_alpha(self.show_text);
        let base_bg = layout.pal.background.base.color;
        let marker_height = (self.row_height / 2.0).max(1.0 / self.scaling.max(f32::EPSILON));

        for row in self.rows {
            let buy_qty = row.buy_qty.to_f64();
            let sell_qty = row.sell_qty.to_f64();
            let y = (self.price_to_y)(row.price);
            let row_top = y - (self.row_height / 2.0);

            match layout.cluster {
                ClusterKind::VolumeProfile => {
                    crate::chart::draw_volume_bar(
                        frame,
                        area.bars_left,
                        y,
                        buy_qty,
                        sell_qty,
                        self.max_cluster_qty,
                        area.bars_width,
                        self.row_height,
                        layout.pal.success.base.color,
                        layout.pal.danger.base.color,
                        bar_alpha,
                        true,
                    );

                    if self.show_text {
                        let fill = if sell_qty > 0.0 {
                            layout.pal.danger.base.color
                        } else {
                            layout.pal.success.base.color
                        };
                        let cell_bg = composite_color(fill.scale_alpha(bar_alpha), base_bg);
                        let color = crate::style::readable_text_on(
                            cell_bg,
                            self.text_color,
                            TEXT_CONTRAST_MINIMUM,
                        );
                        draw_cluster_text(
                            frame,
                            &format_footprint_qty(buy_qty + sell_qty, self.compact_qty),
                            Point::new(area.bars_left, y),
                            self.text_size,
                            color,
                            Alignment::Start,
                            Alignment::Center,
                        );
                    }
                }
                ClusterKind::DeltaProfile => {
                    let delta = buy_qty - sell_qty;
                    let bar_width = (delta.abs() / self.max_cluster_qty).clamp(0.0, 1.0) as f32
                        * area.bars_width;
                    if bar_width > 0.0 {
                        let color = if delta >= 0.0 {
                            layout.pal.success.base.color.scale_alpha(bar_alpha)
                        } else {
                            layout.pal.danger.base.color.scale_alpha(bar_alpha)
                        };
                        frame.fill_rectangle(
                            Point::new(area.bars_left, row_top),
                            Size::new(bar_width, self.row_height),
                            color,
                        );
                    }

                    if self.show_text {
                        let fill = if delta >= 0.0 {
                            layout.pal.success.base.color
                        } else {
                            layout.pal.danger.base.color
                        };
                        let cell_bg = composite_color(fill.scale_alpha(bar_alpha), base_bg);
                        let color = crate::style::readable_text_on(
                            cell_bg,
                            self.text_color,
                            TEXT_CONTRAST_MINIMUM,
                        );
                        draw_cluster_text(
                            frame,
                            &format_footprint_qty(delta, self.compact_qty),
                            Point::new(area.bars_left, y),
                            self.text_size,
                            color,
                            Alignment::Start,
                            Alignment::Center,
                        );
                    }
                }
                _ => {}
            }

            if self.imbalance_enabled {
                let rect_w = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);
                let buyside_x = area.imb_marker_left + area.imb_marker_width - rect_w;
                let sellside_x =
                    area.imb_marker_left + area.imb_marker_width - (2.0 * rect_w) - 1.0;

                if let Some(alpha) = row.sell_imbalance {
                    frame.fill_rectangle(
                        Point::new(sellside_x, y - (marker_height / 2.0)),
                        Size::new(rect_w, marker_height),
                        ImbalanceSide::Sell.marker_bg_color(layout.pal, alpha),
                    );
                }
                if let Some(alpha) = row.buy_imbalance {
                    frame.fill_rectangle(
                        Point::new(buyside_x, y - (marker_height / 2.0)),
                        Size::new(rect_w, marker_height),
                        ImbalanceSide::Buy.marker_bg_color(layout.pal, alpha),
                    );
                }
            }

            if row.is_poc {
                draw_poc_outline(
                    frame,
                    self.area.left,
                    self.area.right,
                    row_top,
                    self.row_height,
                    self.scaling,
                    layout.pal,
                );
            }
        }

        draw_footprint_kline(
            frame,
            self.price_to_y,
            area.candle_center_x,
            layout.candle_w,
            kline,
            layout.pal,
        );
    }

    fn draw_table(&self, frame: &mut canvas::Frame, kline: &Kline) -> TableLayout {
        let layout = self.layout;
        let tl = TableLayout::new(
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
            self.imbalance_enabled,
        );
        let area = TableArea::new(
            frame,
            self.price_to_y,
            &tl,
            layout.candle_w,
            kline,
            layout.pal,
        );
        let table_width = area.width();
        let half_width = table_width / 2.0;
        let scale = self.scaling.max(f32::EPSILON);
        let border = (HAIRLINE_PIXELS / scale).max(f32::EPSILON);
        let grid_color = Color::BLACK.scale_alpha(if layout.pal.is_dark { 0.65 } else { 0.30 });
        let divider_color = Color::BLACK.scale_alpha(if layout.pal.is_dark { 0.85 } else { 0.45 });
        let text_inset = 3.0 / scale;

        for (index, row) in self.rows.iter().enumerate() {
            let buy_qty = row.buy_qty.to_f64();
            let sell_qty = row.sell_qty.to_f64();
            let y = (self.price_to_y)(row.price);
            let row_top = y - (self.row_height / 2.0);

            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(half_width, self.row_height),
                ImbalanceSide::Sell.volume_bg_color(sell_qty, self.max_cluster_qty, layout.pal),
            );
            frame.fill_rectangle(
                Point::new(area.table_left + half_width, row_top),
                Size::new(half_width, self.row_height),
                ImbalanceSide::Buy.volume_bg_color(buy_qty, self.max_cluster_qty, layout.pal),
            );
            let sell_text_color = ImbalanceSide::Sell.volume_text_color(
                sell_qty,
                self.max_cluster_qty,
                self.text_color,
                layout.pal,
            );
            let buy_text_color = ImbalanceSide::Buy.volume_text_color(
                buy_qty,
                self.max_cluster_qty,
                self.text_color,
                layout.pal,
            );

            if self.imbalance_enabled {
                if let Some(alpha) = row.sell_imbalance {
                    ImbalanceSide::Sell.draw_table_marker(
                        frame,
                        layout.pal,
                        alpha,
                        sell_qty,
                        self.max_cluster_qty,
                        Rectangle::new(
                            Point::new(area.table_left, row_top),
                            Size::new(half_width, self.row_height),
                        ),
                    );
                }
                if let Some(alpha) = row.buy_imbalance {
                    ImbalanceSide::Buy.draw_table_marker(
                        frame,
                        layout.pal,
                        alpha,
                        buy_qty,
                        self.max_cluster_qty,
                        Rectangle::new(
                            Point::new(area.table_left + half_width, row_top),
                            Size::new(half_width, self.row_height),
                        ),
                    );
                }
            }

            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(table_width, border),
                grid_color,
            );
            if index == 0 {
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top + self.row_height - border),
                    Size::new(table_width, border),
                    grid_color,
                );
            }
            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(border, self.row_height),
                grid_color,
            );
            frame.fill_rectangle(
                Point::new(area.table_left + half_width, row_top),
                Size::new(border, self.row_height),
                divider_color,
            );
            frame.fill_rectangle(
                Point::new(area.table_right - border, row_top),
                Size::new(border, self.row_height),
                grid_color,
            );

            if row.is_poc {
                draw_poc_outline(
                    frame,
                    area.table_left,
                    area.table_right,
                    row_top,
                    self.row_height,
                    self.scaling,
                    layout.pal,
                );
            }

            if self.show_text {
                draw_cluster_text(
                    frame,
                    &format_footprint_qty(sell_qty, self.compact_qty),
                    Point::new(area.table_left + half_width - text_inset, y),
                    self.text_size,
                    sell_text_color,
                    Alignment::End,
                    Alignment::Center,
                );
                draw_cluster_text(
                    frame,
                    &format_footprint_qty(buy_qty, self.compact_qty),
                    Point::new(area.table_left + half_width + text_inset, y),
                    self.text_size,
                    buy_text_color,
                    Alignment::Start,
                    Alignment::Center,
                );
            }
        }
        tl
    }

    fn draw_bid_ask(&self, frame: &mut canvas::Frame, kline: &Kline) {
        let layout = self.layout;
        let area = BidAskArea::new(
            self.area.x_position,
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
        );

        let bar_alpha = footprint_bar_alpha(self.show_text);
        let scale = self.scaling.max(f32::EPSILON);
        let base_bg = layout.pal.background.base.color;
        let marker_height = (self.row_height / 2.0).max(1.0 / scale);

        let imb_marker_reserve = if self.imbalance_enabled {
            ((area.imb_marker_width - 1.0) / 2.0).max(1.0)
        } else {
            0.0
        };

        let right_max_x =
            area.bid_area_right - imb_marker_reserve - (2.0 * layout.gaps.marker_to_bars);
        let right_area_width = (right_max_x - area.bid_area_left).max(0.0);

        let left_min_x =
            area.ask_area_left + imb_marker_reserve + (2.0 * layout.gaps.marker_to_bars);
        let left_area_width = (area.ask_area_right - left_min_x).max(0.0);

        let buy_text_color = crate::style::readable_text_on(
            composite_color(
                layout.pal.success.base.color.scale_alpha(bar_alpha),
                base_bg,
            ),
            self.text_color,
            TEXT_CONTRAST_MINIMUM,
        );
        let sell_text_color = crate::style::readable_text_on(
            composite_color(layout.pal.danger.base.color.scale_alpha(bar_alpha), base_bg),
            self.text_color,
            TEXT_CONTRAST_MINIMUM,
        );

        for row in self.rows {
            let buy_qty = row.buy_qty.to_f64();
            let sell_qty = row.sell_qty.to_f64();
            let y = (self.price_to_y)(row.price);
            let row_top = y - (self.row_height / 2.0);

            if buy_qty > 0.0 && right_area_width > 0.0 {
                let bar_width =
                    (buy_qty / self.max_cluster_qty).clamp(0.0, 1.0) as f32 * right_area_width;
                if bar_width > 0.0 {
                    frame.fill_rectangle(
                        Point::new(area.bid_area_left, row_top),
                        Size::new(bar_width, self.row_height),
                        layout.pal.success.base.color.scale_alpha(bar_alpha),
                    );
                }
                if self.show_text {
                    draw_cluster_text(
                        frame,
                        &format_footprint_qty(buy_qty, self.compact_qty),
                        Point::new(area.bid_area_left, y),
                        self.text_size,
                        buy_text_color,
                        Alignment::Start,
                        Alignment::Center,
                    );
                }
            }
            if sell_qty > 0.0 && left_area_width > 0.0 {
                let bar_width =
                    (sell_qty / self.max_cluster_qty).clamp(0.0, 1.0) as f32 * left_area_width;
                if bar_width > 0.0 {
                    frame.fill_rectangle(
                        Point::new(area.ask_area_right, row_top),
                        Size::new(-bar_width, self.row_height),
                        layout.pal.danger.base.color.scale_alpha(bar_alpha),
                    );
                }
                if self.show_text {
                    draw_cluster_text(
                        frame,
                        &format_footprint_qty(sell_qty, self.compact_qty),
                        Point::new(area.ask_area_right, y),
                        self.text_size,
                        sell_text_color,
                        Alignment::End,
                        Alignment::Center,
                    );
                }
            }

            if self.imbalance_enabled && area.imb_marker_width > 0.0 {
                let rect_width = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);
                let buyside_x = area.bid_area_right - rect_width - layout.gaps.marker_to_bars;
                let sellside_x = area.ask_area_left + layout.gaps.marker_to_bars;

                if let Some(alpha) = row.sell_imbalance {
                    frame.fill_rectangle(
                        Point::new(sellside_x, y - (marker_height / 2.0)),
                        Size::new(rect_width, marker_height),
                        ImbalanceSide::Sell.marker_bg_color(layout.pal, alpha),
                    );
                }
                if let Some(alpha) = row.buy_imbalance {
                    frame.fill_rectangle(
                        Point::new(buyside_x, y - (marker_height / 2.0)),
                        Size::new(rect_width, marker_height),
                        ImbalanceSide::Buy.marker_bg_color(layout.pal, alpha),
                    );
                }
            }

            if row.is_poc {
                draw_poc_outline(
                    frame,
                    self.area.left,
                    self.area.right,
                    row_top,
                    self.row_height,
                    self.scaling,
                    layout.pal,
                );
            }
        }

        draw_footprint_kline(
            frame,
            self.price_to_y,
            area.candle_center_x,
            layout.candle_w,
            kline,
            layout.pal,
        );
    }
}

pub(super) fn draw_clusters(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    layout: &FootprintCellLayout<'_>,
    scaling: f32,
    max_cluster_qty: f64,
    step: PriceStep,
    show_summary: bool,
    imbalance: Option<(usize, Option<usize>, bool)>,
    kline: &Kline,
    footprint: &KlineTrades,
    region: Rectangle,
    auto_grouping: bool,
) {
    let plan = FootprintRenderPlan::new(
        layout,
        scaling,
        x_position,
        imbalance.is_some(),
        auto_grouping,
    );
    let rows = build_visual_rows(footprint, step, plan.group_steps, layout.cell_h, imbalance);
    let max_cluster_qty =
        effective_max_cluster_qty(max_cluster_qty, &rows, layout.cluster, plan.group_steps);
    let text_color = layout.pal.background.weakest.text;
    let area = CellContentArea::new(x_position, layout);
    let cell = ClusterCellContext {
        price_to_y: &price_to_y,
        layout,
        rows: &rows,
        row_height: plan.row_height,
        scaling,
        max_cluster_qty,
        text_size: plan.text_size,
        show_text: plan.show_text,
        compact_qty: plan.compact_qty,
        imbalance_enabled: imbalance.is_some(),
        text_color,
        area,
    };

    let table_layout = match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
            cell.draw_profile(frame, kline);
            None
        }
        ClusterKind::Table => Some(cell.draw_table(frame, kline)),
        ClusterKind::BidAsk => {
            cell.draw_bid_ask(frame, kline);
            None
        }
    };

    if show_summary {
        draw_footprint_summary(
            frame,
            &price_to_y,
            layout,
            scaling,
            x_position,
            kline,
            footprint,
            &rows,
            imbalance.is_some(),
            table_layout.as_ref(),
            region,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_footprint_summary(
    frame: &mut canvas::Frame,
    price_to_y: &impl Fn(Price) -> f32,
    layout: &FootprintCellLayout<'_>,
    scaling: f32,
    x_position: f32,
    kline: &Kline,
    footprint: &KlineTrades,
    rows: &[VisualRow],
    has_imbalance: bool,
    table_layout: Option<&TableLayout>,
    region: Rectangle,
) {
    let Some(summary) = FootprintSummary::from_trades(footprint) else {
        return;
    };

    let scale = scaling.max(f32::EPSILON);
    let summary_layout = FootprintSummaryLayout::new(layout.cell_h, scaling);

    let lowest_bottom = rows
        .iter()
        .map(|row| price_to_y(row.price) + (row.height / 2.0))
        .fold(None, |acc: Option<f32>, value| {
            Some(acc.map_or(value, |current| current.max(value)))
        })
        .unwrap_or_else(|| price_to_y(kline.low) + (layout.cell_h / 2.0));
    let summary_y = lowest_bottom + summary_layout.gap;
    let summary_bottom = summary_y + summary_layout.block_height();
    let screen_cell_w = layout.cell_w * scale;

    if !should_draw_summary(screen_cell_w, summary_bottom, region.y + region.height) {
        return;
    }

    let summary_x = match layout.cluster {
        ClusterKind::Table => {
            let tl = table_layout.expect("TableLayout must be set for Table cluster");
            (tl.table_left + tl.table_right) / 2.0
        }
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
            let content = CellContentArea::new(x_position, layout);
            let area = ProfileArea::new(
                content.left,
                content.right,
                layout.candle_w,
                layout.gaps,
                has_imbalance,
            );
            area.bars_left + area.bars_width / 2.0
        }
        ClusterKind::BidAsk => x_position,
    };

    let cell_bg = layout.pal.background.base.color;
    let text_color = crate::style::readable_text_on(
        cell_bg,
        layout.pal.background.weakest.text,
        TEXT_CONTRAST_MINIMUM,
    );

    draw_cluster_text(
        frame,
        &format!("V: {}", abbr_large_numbers(summary.total.to_f64())),
        Point::new(summary_x, summary_y),
        summary_layout.text_size,
        text_color,
        Alignment::Center,
        Alignment::Start,
    );

    let delta_preferred = if summary.delta >= Qty::ZERO {
        layout.pal.success.base.color
    } else {
        layout.pal.danger.base.color
    };
    let delta_color =
        crate::style::readable_text_on(cell_bg, delta_preferred, TEXT_CONTRAST_MINIMUM);

    draw_cluster_text(
        frame,
        &format_footprint_delta(summary.delta.to_f64()),
        Point::new(
            summary_x,
            summary_y + summary_layout.text_size + summary_layout.line_gap,
        ),
        summary_layout.text_size,
        delta_color,
        Alignment::Center,
        Alignment::Start,
    );
}

fn should_draw_summary(screen_cell_w: f32, summary_bottom: f32, region_bottom: f32) -> bool {
    screen_cell_w >= SUMMARY_MIN_SCREEN_WIDTH && summary_bottom <= region_bottom
}

fn draw_poc_outline(
    frame: &mut canvas::Frame,
    left: f32,
    right: f32,
    row_top: f32,
    row_height: f32,
    scaling: f32,
    palette: &Palette,
) {
    let width = right - left;
    if width <= 0.0 || row_height <= 0.0 {
        return;
    }

    let scale = scaling.max(f32::EPSILON);
    let outline = POC_OUTLINE_PIXELS / scale;
    let mark_height = row_height.max(outline);
    let mark_top = row_top - (mark_height - row_height) / 2.0;
    let color = palette.warning.base.color.scale_alpha(0.85);
    if outline * 2.0 >= mark_height {
        frame.fill_rectangle(
            Point::new(left, mark_top),
            Size::new(width, mark_height),
            color,
        );
    } else {
        frame.fill_rectangle(Point::new(left, mark_top), Size::new(width, outline), color);
        frame.fill_rectangle(
            Point::new(left, mark_top + mark_height - outline),
            Size::new(width, outline),
            color,
        );
    }
}

pub(super) fn draw_all_npocs(
    data_source: &super::PlotData<data::chart::kline::KlineDataPoint>,
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    interval_to_x: impl Fn(u64) -> f32,
    layout: &FootprintCellLayout<'_>,
    studies: &[FootprintStudy],
    visible_earliest: u64,
    visible_latest: u64,
    imb_study_on: bool,
) {
    let Some(lookback) = studies.iter().find_map(|study| {
        if let FootprintStudy::NPoC { lookback } = study {
            Some(*lookback)
        } else {
            None
        }
    }) else {
        return;
    };

    let (filled_color, naked_color) = (
        layout
            .pal
            .warning
            .base
            .color
            .scale_alpha(if layout.pal.is_dark { 0.42 } else { 0.58 }),
        layout.pal.warning.strong.color,
    );

    let line_height = layout.cell_h.min(1.0);

    let bar_width_factor: f32 = 0.9;
    let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

    let candle_lane_factor: f32 = match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => 0.25,
        ClusterKind::BidAsk | ClusterKind::Table => 1.0,
    };

    let start_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => cell_center_x + (layout.cell_w / 2.0) - inset,
            ClusterKind::BidAsk => {
                cell_center_x + (layout.candle_w / 2.0) + layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left
                    + layout.candle_w * candle_lane_factor
                    + layout.gaps.candle_to_cluster
            }
        }
    };

    let wick_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::BidAsk | ClusterKind::Table => cell_center_x,
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left + (layout.candle_w * candle_lane_factor) / 2.0
                    - (layout.gaps.candle_to_cluster * 0.5)
            }
        }
    };

    let end_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => {
                let content_left = cell_center_x - (layout.cell_w / 2.0) + inset;
                let content_right = cell_center_x + (layout.cell_w / 2.0) - inset;
                let table_layout = TableLayout::new(
                    content_left,
                    content_right,
                    layout.candle_w,
                    layout.gaps,
                    imb_study_on,
                );
                table_layout.table_left
            }
            ClusterKind::BidAsk => {
                cell_center_x - (layout.candle_w / 2.0) - layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => wick_x_for(cell_center_x),
        }
    };

    let rightmost_cell_center_x = {
        let earliest_x = interval_to_x(visible_earliest);
        let latest_x = interval_to_x(visible_latest);
        if earliest_x > latest_x {
            earliest_x
        } else {
            latest_x
        }
    };

    let mut draw_the_line = |interval: u64, poc: &PointOfControl| {
        let start_x = start_x_for(interval_to_x(interval));

        let (line_width, color) = match poc.status {
            NPoc::Naked => {
                let end_x = end_x_for(rightmost_cell_center_x);
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, naked_color)
            }
            NPoc::Filled { at } => {
                let end_x = end_x_for(interval_to_x(at));
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, filled_color)
            }
            _ => return,
        };

        frame.fill_rectangle(
            Point::new(start_x, price_to_y(poc.price) - line_height / 2.0),
            Size::new(line_width, line_height),
            color,
        );
    };

    match data_source {
        super::PlotData::TickBased(tick_aggr) => {
            tick_aggr
                .datapoints
                .iter()
                .rev()
                .enumerate()
                .take(lookback)
                .filter_map(|(index, dp)| dp.footprint.poc.as_ref().map(|poc| (index as u64, poc)))
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
        super::PlotData::TimeBased(timeseries) => {
            timeseries
                .datapoints
                .iter()
                .rev()
                .take(lookback)
                .filter_map(|(timestamp, dp)| {
                    dp.footprint
                        .poc
                        .as_ref()
                        .map(|poc| (timestamp.as_u64(), poc))
                })
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ContentGaps {
    /// Space between imb. markers candle body
    pub(super) marker_to_candle: f32,
    /// Space between candle body and clusters
    pub(super) candle_to_cluster: f32,
    /// Inner space reserved between imb. markers and clusters (used for BidAsk)
    pub(super) marker_to_bars: f32,
}

impl ContentGaps {
    pub(super) fn from_view(candle_width: f32, scaling: f32) -> Self {
        let px = |p: f32| p / scaling;
        let base = (candle_width * 0.2).max(px(2.0));
        Self {
            marker_to_candle: base,
            candle_to_cluster: base,
            marker_to_bars: px(2.0),
        }
    }
}

/// Layout and style parameters shared across footprint cell draw functions.
pub(super) struct FootprintCellLayout<'a> {
    pub(super) cell_w: f32,
    pub(super) cell_h: f32,
    pub(super) candle_w: f32,
    pub(super) pal: &'a Palette,
    pub(super) cluster: ClusterKind,
    pub(super) gaps: ContentGaps,
}

impl FootprintCellLayout<'_> {
    fn screen_dims(&self, scaling: f32) -> (f32, f32) {
        let scale = scaling.max(f32::EPSILON);
        (self.cell_w * scale, self.cell_h * scale)
    }

    fn tier(&self, scaling: f32, auto_grouping: bool) -> FootprintDetailTier {
        let (screen_w, screen_h) = self.screen_dims(scaling);
        FootprintDetailTier::from_screen(screen_w, screen_h, auto_grouping)
    }

    fn group_steps(&self, scaling: f32, auto_grouping: bool) -> i64 {
        if !auto_grouping {
            return 1;
        }
        let (_, screen_h) = self.screen_dims(scaling);
        let screen_h = screen_h.max(f32::EPSILON);
        let steps = match self.tier(scaling, true) {
            FootprintDetailTier::Full => 1.0,
            FootprintDetailTier::CompactGrouped => {
                if screen_h < AUTO_FULL_MIN_SCREEN_HEIGHT {
                    (AUTO_COMPACT_TARGET_BAND_HEIGHT / screen_h).ceil().max(1.0)
                } else {
                    1.0
                }
            }
            FootprintDetailTier::Compact => 1.0,
            FootprintDetailTier::Aggregate => {
                (AUTO_AGGREGATE_MIN_BAND_HEIGHT / screen_h).ceil().max(1.0)
            }
        };
        steps.min(MAX_GROUP_STEPS) as i64
    }

    fn half_table_screen_width(&self, x_position: f32, scaling: f32, has_imbalance: bool) -> f32 {
        let content = CellContentArea::new(x_position, self);
        let scale = scaling.max(f32::EPSILON);
        match self.cluster {
            ClusterKind::Table => {
                let tl = TableLayout::new(
                    content.left,
                    content.right,
                    self.candle_w,
                    self.gaps,
                    has_imbalance,
                );
                ((tl.table_right - tl.table_left).max(0.0) / 2.0) * scale
            }
            ClusterKind::BidAsk => {
                let area = BidAskArea::new(
                    x_position,
                    content.left,
                    content.right,
                    self.candle_w,
                    self.gaps,
                );
                let bid_w = (area.bid_area_right - area.bid_area_left).max(0.0);
                let ask_w = (area.ask_area_right - area.ask_area_left).max(0.0);
                bid_w.min(ask_w) * scale
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let area = ProfileArea::new(
                    content.left,
                    content.right,
                    self.candle_w,
                    self.gaps,
                    has_imbalance,
                );
                area.bars_width.max(0.0) * scale
            }
        }
    }
}

struct ProfileArea {
    imb_marker_left: f32,
    imb_marker_width: f32,
    bars_left: f32,
    bars_width: f32,
    candle_center_x: f32,
}

impl ProfileArea {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        gaps: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let candle_lane_left = if has_imbalance {
            content_left + candle_width + gaps.marker_to_candle
        } else {
            content_left
        };
        let candle_lane_width = candle_width * 0.25;

        let bars_left = candle_lane_left + candle_lane_width + gaps.candle_to_cluster;
        let bars_width = (content_right - bars_left).max(0.0);

        let candle_center_x = candle_lane_left + (candle_lane_width / 2.0);

        Self {
            imb_marker_left: content_left,
            imb_marker_width: if has_imbalance { candle_width } else { 0.0 },
            bars_left,
            bars_width,
            candle_center_x,
        }
    }
}

struct BidAskArea {
    bid_area_left: f32,
    bid_area_right: f32,
    ask_area_left: f32,
    ask_area_right: f32,
    candle_center_x: f32,
    imb_marker_width: f32,
}

impl BidAskArea {
    fn new(
        x_position: f32,
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
    ) -> Self {
        let candle_body_width = candle_width * 0.25;

        let candle_left = x_position - (candle_body_width / 2.0);
        let candle_right = x_position + (candle_body_width / 2.0);

        let ask_area_right = candle_left - spacing.candle_to_cluster;
        let bid_area_left = candle_right + spacing.candle_to_cluster;

        Self {
            bid_area_left,
            bid_area_right: content_right,
            ask_area_left: content_left,
            ask_area_right,
            candle_center_x: x_position,
            imb_marker_width: candle_width,
        }
    }
}

struct TableLayout {
    table_left: f32,
    table_right: f32,
    candle_center_x: f32,
}

impl TableLayout {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let (candle_center_x, table_left) = if has_imbalance {
            let ccx = content_left + candle_width / 2.0;
            let tl = (content_left + candle_width + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        } else {
            let thin_candle = candle_width * 0.25;
            let ccx = content_left + thin_candle / 2.0;
            let tl = (content_left + thin_candle + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        };

        Self {
            table_left,
            table_right: content_right,
            candle_center_x,
        }
    }
}

struct TableArea {
    table_left: f32,
    table_right: f32,
}

impl TableArea {
    fn new(
        frame: &mut canvas::Frame,
        price_to_y: &impl Fn(Price) -> f32,
        table_layout: &TableLayout,
        candle_width: f32,
        kline: &Kline,
        palette: &Palette,
    ) -> Self {
        draw_footprint_kline(
            frame,
            price_to_y,
            table_layout.candle_center_x,
            candle_width,
            kline,
            palette,
        );

        Self {
            table_left: table_layout.table_left,
            table_right: table_layout.table_right,
        }
    }

    fn width(&self) -> f32 {
        (self.table_right - self.table_left).max(0.0)
    }
}

pub(crate) struct FootprintSummaryLayout {
    text_size: f32,
    gap: f32,
    line_gap: f32,
}

impl FootprintSummaryLayout {
    /// Computes the text size, gap, and line gap for footprint summary text.
    /// Keeps the on-screen font readable at every zoom level.
    fn new(cell_height: f32, scaling: f32) -> FootprintSummaryLayout {
        const MIN_TEXT_SIZE_PX: f32 = 8.5;
        const MAX_TEXT_SIZE_PX: f32 = 10.5;
        const SUMMARY_GAP_PX: f32 = 8.0;
        const SUMMARY_LINE_GAP_PX: f32 = 2.0;

        let scale = scaling.max(f32::EPSILON);
        let screen_cell_h = cell_height * scale;
        let preferred_px = (screen_cell_h * 0.45).clamp(MIN_TEXT_SIZE_PX, MAX_TEXT_SIZE_PX);
        let text_size = preferred_px / scale;

        FootprintSummaryLayout {
            text_size,
            gap: SUMMARY_GAP_PX / scale,
            line_gap: SUMMARY_LINE_GAP_PX / scale,
        }
    }

    fn block_height(&self) -> f32 {
        self.text_size * 2.0 + self.line_gap
    }

    pub(crate) fn padding(cell_height: f32, scaling: f32, tick_size: f32) -> f32 {
        if cell_height <= f32::EPSILON {
            return 0.0;
        }

        let layout = Self::new(cell_height, scaling);

        let first_line_bottom = layout.gap + layout.text_size;
        let second_line_bottom = first_line_bottom + layout.line_gap + layout.text_size;

        let summary_ticks = second_line_bottom / cell_height;
        summary_ticks * tick_size
    }
}

#[inline]
pub(crate) fn price_padding_from_pixels(cell_height: f32, tick_size: f32) -> f32 {
    const OUTER_BOUND_PADDING_PX: f32 = 4.0;

    if cell_height <= f32::EPSILON {
        return 0.0;
    }

    (OUTER_BOUND_PADDING_PX / cell_height) * tick_size
}

fn format_footprint_delta(delta: f64) -> String {
    let sign = if delta < 0.0 { "-" } else { "+" };
    format!("Δ: {sign}{}", abbr_large_numbers(delta.abs()))
}

fn trim_decimal(text: String) -> String {
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn compact_qty_string(value: f64) -> String {
    let abs = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };

    if abs >= 1_000_000_000.0 {
        let scaled = abs / 1_000_000_000.0;
        let text = if scaled >= 10.0 {
            format!("{scaled:.0}")
        } else {
            trim_decimal(format!("{scaled:.1}"))
        };
        format!("{sign}{text}b")
    } else if abs >= 1_000_000.0 {
        let scaled = abs / 1_000_000.0;
        let text = if scaled >= 10.0 {
            format!("{scaled:.0}")
        } else {
            trim_decimal(format!("{scaled:.1}"))
        };
        format!("{sign}{text}m")
    } else if abs >= 1_000.0 {
        let scaled = abs / 1_000.0;
        let text = if scaled >= 10.0 {
            format!("{scaled:.0}")
        } else {
            trim_decimal(format!("{scaled:.1}"))
        };
        format!("{sign}{text}k")
    } else if abs >= 100.0 {
        format!("{sign}{abs:.0}")
    } else if abs >= 1.0 {
        format!("{sign}{}", trim_decimal(format!("{abs:.1}")))
    } else if abs == 0.0 {
        "0".to_string()
    } else if abs >= 0.01 {
        format!("{sign}{}", trim_decimal(format!("{abs:.2}")))
    } else {
        abbr_large_numbers(value)
    }
}

fn format_footprint_qty(qty: f64, compact: bool) -> String {
    if compact {
        compact_qty_string(qty)
    } else {
        abbr_large_numbers(qty)
    }
}

const FOOTPRINT_CELL_MIN_ALPHA: f32 = 0.03;
const FOOTPRINT_CELL_MAX_ALPHA: f32 = 0.52;
const FOOTPRINT_CELL_CURVE: f32 = 1.35;

fn footprint_cell_alpha(intensity: f32) -> f32 {
    let intensity = intensity.clamp(0.0, 1.0);
    FOOTPRINT_CELL_MIN_ALPHA
        + intensity.powf(FOOTPRINT_CELL_CURVE)
            * (FOOTPRINT_CELL_MAX_ALPHA - FOOTPRINT_CELL_MIN_ALPHA)
}

fn footprint_bar_alpha(show_text: bool) -> f32 {
    if show_text { 0.20 } else { 0.55 }
}

#[derive(Clone, Copy)]
enum ImbalanceSide {
    Buy,
    Sell,
}

impl ImbalanceSide {
    fn volume_bg_color(self, qty: f64, max_qty: f64, palette: &Palette) -> Color {
        let intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let alpha = footprint_cell_alpha(intensity);

        match self {
            ImbalanceSide::Buy => palette.success.base.color.scale_alpha(alpha),
            ImbalanceSide::Sell => palette.danger.base.color.scale_alpha(alpha),
        }
    }

    fn volume_text_color(
        self,
        qty: f64,
        max_qty: f64,
        preferred: Color,
        palette: &Palette,
    ) -> Color {
        let cell_color = self.volume_bg_color(qty, max_qty, palette);
        let cell_bg = composite_color(cell_color, palette.background.base.color);
        style::readable_text_on(cell_bg, preferred, TEXT_CONTRAST_MINIMUM)
    }

    fn marker_bg_color(self, palette: &Palette, alpha: f32) -> Color {
        let accent = match self {
            ImbalanceSide::Buy => palette.success.strong.color,
            ImbalanceSide::Sell => palette.danger.strong.color,
        };
        let alpha = alpha.clamp(0.0, 1.0);

        if palette.is_dark {
            let tint = 0.28 + (alpha * 0.32);
            mix_color(accent, palette.background.strongest.color, tint)
        } else {
            let tint = 0.18 + (alpha * 0.24);
            mix_color(accent, palette.background.weak.color, tint)
        }
    }

    fn color_alpha(
        self,
        footprint: &KlineTrades,
        price: Price,
        qty: f64,
        step: PriceStep,
        threshold: usize,
        color_scale: Option<usize>,
        ignore_zeros: bool,
    ) -> Option<f32> {
        let diagonal_price = match self {
            ImbalanceSide::Buy => price.add_steps(-1, step),
            ImbalanceSide::Sell => price.add_steps(1, step),
        };
        let diagonal_qty = footprint
            .trades
            .get(&diagonal_price)
            .map(|group| match self {
                ImbalanceSide::Buy => group.sell_qty.to_f64(),
                ImbalanceSide::Sell => group.buy_qty.to_f64(),
            })
            .unwrap_or_default();

        if ignore_zeros && (qty <= 0.0 || diagonal_qty <= 0.0) {
            return None;
        }

        let required_qty = diagonal_qty * (100 + threshold) as f64 / 100.0;

        if required_qty <= 0.0 {
            return (qty > 0.0).then_some(1.0);
        }

        if qty <= required_qty {
            return None;
        }

        let ratio = qty / required_qty;
        Some(if let Some(scale) = color_scale {
            let divisor = (scale as f64 / 10.0) - 1.0;
            (0.2 + 0.8 * ((ratio - 1.0) / divisor).min(1.0)).min(1.0) as f32
        } else {
            1.0
        })
    }

    fn draw_table_marker(
        self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        alpha: f32,
        qty: f64,
        max_qty: f64,
        cell: Rectangle,
    ) {
        if cell.height <= 0.0 {
            return;
        }

        let bar_width = 2.0;
        let inset = 1.0;

        let volume_intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let imbalance_strength = alpha.clamp(0.0, 1.0);
        let marker_alpha = 0.38 + (volume_intensity * 0.24) + (imbalance_strength * 0.38);
        let marker_alpha = marker_alpha.clamp(0.38, 1.0);

        let color = palette.warning.strong.color.scale_alpha(marker_alpha);

        let x = match self {
            ImbalanceSide::Sell => cell.x + inset,
            ImbalanceSide::Buy => cell.x + cell.width - inset - bar_width,
        };
        let max_height = (cell.height - inset * 2.0).max(1.0);

        frame.fill_rectangle(
            Point::new(x, cell.y + inset),
            Size::new(bar_width, max_height),
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FOOTPRINT_CELL_MAX_ALPHA, FOOTPRINT_CELL_MIN_ALPHA, FootprintCellLayout,
        FootprintDetailTier, FootprintRenderPlan, FootprintSummaryLayout, ImbalanceSide, VisualRow,
        build_visual_rows, effective_max_cluster_qty, footprint_bar_alpha, footprint_cell_alpha,
        format_footprint_delta, format_footprint_qty, should_draw_summary,
    };
    use crate::chart::kline::render::ContentGaps;
    use data::chart::kline::{ClusterKind, GroupedTrades, KlineTrades, NPoc, PointOfControl};
    use data::config::theme::{composite_color, contrast_ratio};
    use exchange::unit::{Price, PriceStep, Qty};
    use iced::Theme;
    use iced::theme::Palette;

    fn test_layout<'a>(
        palette: &'a Palette,
        cell_w: f32,
        cell_h: f32,
        cluster: ClusterKind,
        scaling: f32,
    ) -> FootprintCellLayout<'a> {
        let candle_w = cell_w * 0.1;
        FootprintCellLayout {
            cell_w,
            cell_h,
            candle_w,
            pal: palette,
            cluster,
            gaps: ContentGaps::from_view(candle_w, scaling),
        }
    }

    fn grouped_trades(buy: f64, sell: f64) -> GroupedTrades {
        GroupedTrades {
            buy_qty: Qty::from_f64(buy),
            sell_qty: Qty::from_f64(sell),
            ..GroupedTrades::default()
        }
    }

    #[test]
    fn auto_tier_transitions_group_rows_across_zoom_and_width() {
        let palette = Theme::Dark.palette();
        let plan_at = |cell_w: f32, cell_h: f32, scaling: f32| {
            let layout = test_layout(palette, cell_w, cell_h, ClusterKind::Table, scaling);
            let tier = layout.tier(scaling, true);
            (
                tier,
                FootprintRenderPlan::new(&layout, scaling, 0.0, true, true),
            )
        };

        // Full tier needs enough on-screen width and height.
        let (tier, plan) = plan_at(80.0, 24.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        assert_eq!(plan.group_steps, 1);
        assert_eq!(plan.row_height, 24.0);
        let text_px = plan.text_size * 1.0;
        assert!((8.0..=11.0).contains(&text_px));

        let (tier, _) = plan_at(62.0, 11.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        let (tier, _) = plan_at(61.9, 11.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        let (tier, _) = plan_at(62.0, 10.9, 1.0);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        let (tier, _) = plan_at(46.0, 10.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        let (tier, _) = plan_at(45.9, 10.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Aggregate);

        // Zooming out crosses tier boundaries based on screen pixels.
        let (tier, plan) = plan_at(80.0, 24.0, 0.8);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        let (tier, plan) = plan_at(80.0, 24.0, 0.75);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        assert!(plan.show_text);
        assert!(plan.compact_qty);
        assert_eq!(plan.group_steps, 1);
        let (tier, plan) = plan_at(80.0, 24.0, 0.5);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);
        assert!(plan.row_height * 0.5 >= 3.0);

        // Short cells group rows to a readable band height.
        let (tier, plan) = plan_at(80.0, 5.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        assert!(plan.show_text);
        assert_eq!(plan.group_steps, 3);
        assert!(plan.row_height * 1.0 >= 13.0);
        assert!(plan.text_size * 1.0 >= 8.0);
        assert!(plan.text_size * 1.0 <= 11.0);

        let (tier, plan) = plan_at(80.0, 5.0, 2.0);
        assert_eq!(tier, FootprintDetailTier::CompactGrouped);
        assert_eq!(plan.group_steps, 2);
        assert_eq!(plan.row_height, 10.0);
        assert!(plan.text_size * 2.0 >= 8.0);
        assert!(plan.text_size * 2.0 <= 11.0);

        // Aggregate bands stay at least three screen pixels tall.
        let (tier, plan) = plan_at(80.0, 1.0, 0.5);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);
        assert!(plan.row_height * 0.5 >= 3.0);

        // Text stays legible in every compact configuration.
        for cell_w in [80.0_f32, 100.0, 160.0] {
            for cell_h in [2.0_f32, 5.0, 10.0] {
                for scaling in [0.5_f32, 0.8, 1.0, 2.0] {
                    let (tier, plan) = plan_at(cell_w, cell_h, scaling);
                    if plan.show_text {
                        let screen_text = plan.text_size * scaling;
                        assert!(screen_text >= 8.0 - f32::EPSILON);
                        assert!(screen_text <= 11.0 + f32::EPSILON);
                    }
                    if tier == FootprintDetailTier::Aggregate {
                        assert!(!plan.show_text);
                    }
                    assert_eq!(plan.row_height, plan.group_steps as f32 * cell_h);
                }
            }
        }
    }

    #[test]
    fn static_tier_transitions_never_group_rows() {
        let palette = Theme::Dark.palette();
        let plan_at = |cell_w: f32, cell_h: f32, scaling: f32| {
            let layout = test_layout(palette, cell_w, cell_h, ClusterKind::Table, scaling);
            let tier = layout.tier(scaling, false);
            (
                tier,
                FootprintRenderPlan::new(&layout, scaling, 0.0, true, false),
            )
        };

        let (tier, plan) = plan_at(80.0, 24.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        assert_eq!(plan.group_steps, 1);
        assert_eq!(plan.row_height, 24.0);
        let text_px = plan.text_size * 1.0;
        assert!((7.5..=11.0).contains(&text_px));

        let (tier, plan) = plan_at(62.0, 8.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        let (tier, plan) = plan_at(61.9, 8.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Compact);
        assert!(plan.show_text);
        assert!(plan.compact_qty);
        let (tier, plan) = plan_at(62.0, 7.9, 1.0);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);
        let (tier, plan) = plan_at(46.0, 8.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Compact);
        assert!(plan.show_text);
        assert!(plan.compact_qty);
        let (tier, plan) = plan_at(45.9, 8.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);

        // Full-width numbers stay uncompacted only past the wide threshold.
        let (tier, plan) = plan_at(68.0, 24.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(!plan.compact_qty);
        let (_, plan) = plan_at(67.9, 24.0, 1.0);
        assert!(plan.compact_qty);

        // Zooming out crosses tier boundaries based on screen pixels.
        let (tier, plan) = plan_at(80.0, 24.0, 0.8);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        let (tier, plan) = plan_at(80.0, 24.0, 0.75);
        assert_eq!(tier, FootprintDetailTier::Compact);
        assert!(plan.show_text);
        assert!(plan.compact_qty);
        let (tier, plan) = plan_at(80.0, 24.0, 0.5);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);

        // Short cells never merge rows and hide text below eight pixels.
        let (tier, plan) = plan_at(80.0, 5.0, 1.0);
        assert_eq!(tier, FootprintDetailTier::Aggregate);
        assert!(!plan.show_text);
        assert_eq!(plan.group_steps, 1);
        assert_eq!(plan.row_height, 5.0);
        let (tier, plan) = plan_at(80.0, 5.0, 2.0);
        assert_eq!(tier, FootprintDetailTier::Full);
        assert!(plan.show_text);
        assert_eq!(plan.group_steps, 1);
        assert_eq!(plan.row_height, 5.0);
        let screen_text = plan.text_size * 2.0;
        assert!((7.5..=11.0).contains(&screen_text));

        // Static rows stay one to one and legible at every zoom.
        for cell_w in [46.0_f32, 62.0, 80.0, 100.0, 160.0] {
            for cell_h in [2.0_f32, 4.0, 8.0, 24.0] {
                for scaling in [0.5_f32, 0.8, 1.0, 2.0] {
                    let (tier, plan) = plan_at(cell_w, cell_h, scaling);
                    assert_eq!(plan.group_steps, 1);
                    assert_eq!(plan.row_height, cell_h);
                    if plan.show_text {
                        assert_ne!(tier, FootprintDetailTier::Aggregate);
                        let screen_text = plan.text_size * scaling;
                        assert!(screen_text >= 7.5 - f32::EPSILON);
                        assert!(screen_text <= 11.0 + f32::EPSILON);
                    } else {
                        assert_eq!(tier, FootprintDetailTier::Aggregate);
                    }
                }
            }
        }
    }

    fn sample_trades() -> (PriceStep, KlineTrades) {
        let step = PriceStep { units: 100 };
        let mut trades = KlineTrades::new();
        let raw = [
            (900, 0.0, 1.0),
            (1000, 10.0, 0.0),
            (1200, 2.0, 1.0),
            (1300, 3.0, 10.0),
            (1400, 1.0, 2.0),
            (1500, 4.0, 0.0),
        ];
        for (units, buy, sell) in raw {
            trades
                .trades
                .insert(Price::from_units(units), grouped_trades(buy, sell));
        }
        trades.poc = Some(PointOfControl {
            price: Price::from_units(1300),
            volume: Qty::from_f64(13.0),
            status: NPoc::None,
        });
        (step, trades)
    }

    #[test]
    fn auto_grouping_conserves_volume_centers_midpoint_and_preserves_poc() {
        let (step, trades) = sample_trades();
        let raw_buy = trades
            .trades
            .values()
            .fold(Qty::ZERO, |acc, group| acc + group.buy_qty);
        let raw_sell = trades
            .trades
            .values()
            .fold(Qty::ZERO, |acc, group| acc + group.sell_qty);

        let rows = build_visual_rows(&trades, step, 3, 4.0, Some((20, None, false)));
        assert_eq!(rows.len(), 3);
        // Midpoint of each three-step band: bucket start plus (group - step) / 2.
        assert_eq!(rows[0].price, Price::from_units(1000));
        assert_eq!(rows[1].price, Price::from_units(1300));
        assert_eq!(rows[2].price, Price::from_units(1600));
        assert!(rows.iter().all(|row| row.height == 12.0));

        let grouped_buy = rows.iter().fold(Qty::ZERO, |acc, row| acc + row.buy_qty);
        let grouped_sell = rows.iter().fold(Qty::ZERO, |acc, row| acc + row.sell_qty);
        assert_eq!(grouped_buy, raw_buy);
        assert_eq!(grouped_sell, raw_sell);
        assert_eq!(rows[1].buy_qty, Qty::from_f64(6.0));
        assert_eq!(rows[1].sell_qty, Qty::from_f64(13.0));

        assert_eq!(rows.iter().filter(|row| row.is_poc).count(), 1);
        assert!(rows[1].is_poc);
        assert!(rows[0].buy_imbalance.is_some());
        assert!(rows[1].sell_imbalance.is_some());

        // A single-step group preserves exact raw prices and row heights.
        let ungrouped = build_visual_rows(&trades, step, 1, 4.0, None);
        assert_eq!(ungrouped.len(), 6);
        assert!(ungrouped.iter().all(|row| row.height == 4.0));
        assert!(
            ungrouped
                .iter()
                .any(|row| row.is_poc && row.price == Price::from_units(1300))
        );
        assert_eq!(ungrouped.iter().filter(|row| row.is_poc).count(), 1);
        let ungrouped_buy = ungrouped
            .iter()
            .fold(Qty::ZERO, |acc, row| acc + row.buy_qty);
        let ungrouped_sell = ungrouped
            .iter()
            .fold(Qty::ZERO, |acc, row| acc + row.sell_qty);
        assert_eq!(ungrouped_buy, raw_buy);
        assert_eq!(ungrouped_sell, raw_sell);
    }

    #[test]
    fn static_mode_keeps_raw_price_levels_unmerged_at_every_zoom() {
        let (step, trades) = sample_trades();
        let palette = Theme::Dark.palette();
        for scaling in [0.25_f32, 0.5, 0.9, 1.0, 1.5, 2.5] {
            for (cell_w, cell_h) in [(40.0_f32, 3.0_f32), (60.0, 6.0), (80.0, 24.0), (80.0, 5.0)] {
                let layout = test_layout(palette, cell_w, cell_h, ClusterKind::Table, scaling);
                let plan = FootprintRenderPlan::new(&layout, scaling, 0.0, true, false);
                assert_eq!(plan.group_steps, 1);
                let rows = build_visual_rows(
                    &trades,
                    step,
                    plan.group_steps,
                    layout.cell_h,
                    Some((20, None, false)),
                );
                assert_eq!(rows.len(), 6);
                assert!(rows.iter().all(|row| row.height == cell_h));

                for (price, group) in &trades.trades {
                    let row = rows
                        .iter()
                        .find(|row| row.price == *price)
                        .expect("raw price level must be rendered");
                    assert_eq!(row.buy_qty, group.buy_qty);
                    assert_eq!(row.sell_qty, group.sell_qty);
                    assert_eq!(row.is_poc, *price == Price::from_units(1300));
                }
                assert_eq!(rows.iter().filter(|row| row.is_poc).count(), 1);

                let total_buy = rows.iter().fold(Qty::ZERO, |acc, row| acc + row.buy_qty);
                let total_sell = rows.iter().fold(Qty::ZERO, |acc, row| acc + row.sell_qty);
                assert_eq!(total_buy, Qty::from_f64(20.0));
                assert_eq!(total_sell, Qty::from_f64(14.0));
            }
        }

        // Imbalance flags stay attached to the exact raw level.
        let rows = build_visual_rows(&trades, step, 1, 4.0, Some((20, None, false)));
        let row_at = |units: i64| {
            rows.iter()
                .find(|row| row.price == Price::from_units(units))
                .expect("raw price level must be rendered")
        };
        assert!(row_at(1000).buy_imbalance.is_some());
        assert!(row_at(1300).sell_imbalance.is_some());
        assert!(row_at(1400).buy_imbalance.is_none());
    }

    #[test]
    fn grouped_rows_scale_effective_max_cluster_qty() {
        let rows = vec![
            VisualRow {
                price: Price::from_units(1000),
                height: 12.0,
                buy_qty: Qty::from_f64(60.0),
                sell_qty: Qty::from_f64(20.0),
                is_poc: false,
                buy_imbalance: None,
                sell_imbalance: None,
            },
            VisualRow {
                price: Price::from_units(1300),
                height: 12.0,
                buy_qty: Qty::from_f64(10.0),
                sell_qty: Qty::from_f64(30.0),
                is_poc: false,
                buy_imbalance: None,
                sell_imbalance: None,
            },
        ];
        let base_max = 25.0;

        for cluster in [
            ClusterKind::Table,
            ClusterKind::BidAsk,
            ClusterKind::VolumeProfile,
            ClusterKind::DeltaProfile,
        ] {
            assert_eq!(
                effective_max_cluster_qty(base_max, &rows, cluster, 1),
                base_max
            );
        }

        assert_eq!(
            effective_max_cluster_qty(base_max, &rows, ClusterKind::Table, 3),
            60.0
        );
        assert_eq!(
            effective_max_cluster_qty(base_max, &rows, ClusterKind::BidAsk, 3),
            60.0
        );
        assert_eq!(
            effective_max_cluster_qty(base_max, &rows, ClusterKind::VolumeProfile, 3),
            80.0
        );
        assert_eq!(
            effective_max_cluster_qty(base_max, &rows, ClusterKind::DeltaProfile, 3),
            40.0
        );

        for cluster in [
            ClusterKind::Table,
            ClusterKind::BidAsk,
            ClusterKind::VolumeProfile,
            ClusterKind::DeltaProfile,
        ] {
            let effective = effective_max_cluster_qty(base_max, &rows, cluster, 3);
            assert!(effective > base_max);
            for row in &rows {
                let intensity = match cluster {
                    ClusterKind::Table | ClusterKind::BidAsk => {
                        row.buy_qty.to_f64().max(row.sell_qty.to_f64())
                    }
                    ClusterKind::VolumeProfile => row.buy_qty.to_f64() + row.sell_qty.to_f64(),
                    ClusterKind::DeltaProfile => {
                        (row.buy_qty.to_f64() - row.sell_qty.to_f64()).abs()
                    }
                };
                assert!((intensity / effective) <= 1.0);
            }
        }
    }

    #[test]
    fn compact_footprint_qty_formatting_is_concise() {
        assert_eq!(format_footprint_qty(1_500.0, false), "1.50k");
        assert_eq!(format_footprint_qty(1_500.0, true), "1.5k");
        assert_eq!(format_footprint_qty(-1_500.0, true), "-1.5k");
        assert_eq!(format_footprint_qty(12_345.0, true), "12k");
        assert_eq!(format_footprint_qty(999.0, true), "999");
        assert_eq!(format_footprint_qty(0.0, true), "0");
        assert_eq!(format_footprint_qty(2_500_000.0, false), "2.50m");
        assert_eq!(format_footprint_qty(2_500_000.0, true), "2.5m");
        assert_eq!(format_footprint_qty(2_500_000_000.0, true), "2.5b");
        assert!(
            format_footprint_qty(123_456.0, true).len()
                < format_footprint_qty(123_456.0, false).len()
        );
    }

    #[test]
    fn summary_layout_stays_readable_and_hides_at_narrow_widths() {
        let compact = FootprintSummaryLayout::new(1.0, 1.0);
        assert!((8.5..=10.5).contains(&compact.text_size));

        let zoomed = FootprintSummaryLayout::new(1.0, 2.0);
        let zoomed_screen_px = zoomed.text_size * 2.0;
        assert!((8.5..=10.5).contains(&zoomed_screen_px));

        let full = FootprintSummaryLayout::new(24.0, 1.0);
        assert!((8.5..=10.5).contains(&full.text_size));

        let tick_size = 0.5;
        let cell_height = 4.0;
        let layout = FootprintSummaryLayout::new(cell_height, 1.0);
        let padding = FootprintSummaryLayout::padding(cell_height, 1.0, tick_size);
        let reserved_world = padding / tick_size * cell_height;
        assert!(
            reserved_world
                >= layout.gap + layout.text_size + layout.line_gap + layout.text_size - 0.001
        );

        assert!(!should_draw_summary(47.9, 0.0, 100.0));
        assert!(should_draw_summary(48.0, 100.0, 100.0));
        assert!(!should_draw_summary(60.0, 100.1, 100.0));
    }

    #[test]
    fn footprint_cell_alpha_softens_mid_tones_and_bounds_fill() {
        let min = footprint_cell_alpha(0.0);
        let mid = footprint_cell_alpha(0.5);
        let high = footprint_cell_alpha(1.0);

        assert_eq!(min, FOOTPRINT_CELL_MIN_ALPHA);
        assert_eq!(high, FOOTPRINT_CELL_MAX_ALPHA);
        assert!(min < mid && mid < high);
        const { assert!(FOOTPRINT_CELL_MAX_ALPHA <= 0.55) };
        assert!(mid < high * 0.6);
        assert!(footprint_bar_alpha(true) < footprint_bar_alpha(false));
        assert!(footprint_bar_alpha(false) < 1.0);
    }

    #[test]
    fn footprint_cell_text_color_uses_readable_contrast() {
        let palette = Theme::Dark.palette();
        let default_color = palette.background.weakest.text;
        let fill = palette
            .success
            .base
            .color
            .scale_alpha(footprint_cell_alpha(1.0));
        let background = composite_color(fill, palette.background.base.color);
        let chosen = ImbalanceSide::Buy.volume_text_color(100.0, 100.0, default_color, palette);

        assert_eq!(
            chosen,
            crate::style::readable_text_on(background, default_color, 4.5)
        );
        assert!(contrast_ratio(chosen, background) >= 4.5);
    }

    #[test]
    fn footprint_delta_string_includes_explicit_sign() {
        assert_eq!(format_footprint_delta(1500.0), "Δ: +1.50k");
        assert_eq!(format_footprint_delta(-1500.0), "Δ: -1.50k");
        assert_eq!(format_footprint_delta(0.0), "Δ: +0");
    }
}
