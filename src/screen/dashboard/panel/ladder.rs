use super::Message;
use crate::style;
use data::panel::ladder::{ChaseTracker, Config, GroupedDepth, Side, TradeStore};
use exchange::Trade;
use exchange::unit::qty::Qty;
use exchange::unit::{MinTicksize, Price, PriceStep};
use exchange::{TickerInfo, UnixMs, depth::Depth};

use iced::widget::canvas::{self, Canvas, Path, Stroke, Text};
use iced::{Alignment, Element, Event, Point, Rectangle, Renderer, Size, Theme, mouse};

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const TEXT_SIZE: f32 = style::text_size::SMALL;
const ROW_HEIGHT: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const HEADER_MIN_BOUNDS_HEIGHT: f32 = 96.0;
const HEADER_COLUMN_TEXT_SIZE: f32 = style::text_size::SMALL;
const SPREAD_ROW_HEIGHT: f32 = 20.0;
const FOOTER_HEIGHT: f32 = 26.0;
const FOOTER_MIN_BOUNDS_HEIGHT: f32 = 120.0;
const DEPTH_BAR_ALPHA: f32 = 0.44;
const BEST_ROW_ALPHA: f32 = 0.20;
const DEPTH_BAR_EDGE_ALPHA: f32 = 0.82;
const FOOTER_TEXT_SIZE: f32 = style::text_size::META;

const COL_PADDING: f32 = 4.0;
/// Clean outer horizontal inset so bid and ask quantities never press
/// against the pane borders.
const OUTER_HORIZONTAL_INSET: f32 = 4.0;
/// Used for calculating layout with texts inside the price column
const MONO_CHAR_ADVANCE: f32 = 0.62;
/// Minimum padding on each side of the price text inside the price column
const PRICE_TEXT_SIDE_PAD_MIN: f32 = 12.0;

const CHASE_CIRCLE_RADIUS: f32 = 4.0;
/// Maximum interval between chase updates to consider them part of the same chase
const CHASE_MIN_INTERVAL: Duration = Duration::from_millis(200);

impl super::Panel for Ladder {
    fn scroll(&mut self, delta: f32) {
        self.scroll_px += delta;
        Ladder::invalidate(self, Some(Instant::now()));
    }

    fn reset_scroll(&mut self) {
        self.scroll_px = 0.0;
        Ladder::invalidate(self, Some(Instant::now()));
    }

    fn invalidate(&mut self, now: Option<Instant>) -> Option<super::Action> {
        Ladder::invalidate(self, now)
    }

    fn is_empty(&self) -> bool {
        if self.pending_tick_size.is_some() {
            return true;
        }
        self.grouped_asks().is_empty() && self.grouped_bids().is_empty() && self.trades.is_empty()
    }

    fn view<'a>(&'a self, _timezone: data::UserTimezone) -> Element<'a, Message> {
        Canvas::new(self)
            .width(iced::Length::Fill)
            .height(iced::Length::Fill)
            .into()
    }
}

pub struct Ladder {
    ticker_info: TickerInfo,
    pub config: Config,
    cache: canvas::Cache,
    last_tick: Instant,
    step: PriceStep,
    scroll_px: f32,
    last_exchange_ts_ms: Option<UnixMs>,
    orderbook: [GroupedDepth; 2],
    trades: TradeStore,
    pending_tick_size: Option<PriceStep>,
    raw_price_spread: Option<Price>,
    depth_cursor: data::store::DepthCursor,
    live_trade_cursor: data::store::LiveTradeCursor,
}

impl Ladder {
    pub fn new(config: Option<Config>, ticker_info: TickerInfo, step: PriceStep) -> Self {
        Self {
            trades: TradeStore::new(),
            config: config.unwrap_or_default(),
            ticker_info,
            cache: canvas::Cache::default(),
            last_tick: Instant::now(),
            step,
            scroll_px: 0.0,
            last_exchange_ts_ms: None,
            orderbook: [GroupedDepth::new(), GroupedDepth::new()],
            raw_price_spread: None,
            pending_tick_size: None,
            depth_cursor: data::store::DepthCursor::default(),
            live_trade_cursor: data::store::LiveTradeCursor::default(),
        }
    }

    pub fn sync_depth(
        &mut self,
        store: &data::TickerStore,
        subscription: data::store::DepthSubscription,
    ) {
        let changed = {
            let Some(view) = store.depth_history(subscription) else {
                return;
            };
            !matches!(
                view.changes(&mut self.depth_cursor),
                data::store::DepthChanges::Unchanged
            )
        };
        if !changed {
            return;
        }
        if let Some((depth, _, time)) = store.depth(subscription) {
            self.insert_depth(depth.as_ref(), time);
        }
    }

    pub fn sync_live_trades(
        &mut self,
        store: &data::TickerStore,
        ticker_info: TickerInfo,
        floor: data::store::LiveTradeCursor,
    ) {
        if self.live_trade_cursor == data::store::LiveTradeCursor::default() {
            self.live_trade_cursor = floor;
        }
        let batches: Vec<&[Trade]> = store
            .live_trades(ticker_info, &mut self.live_trade_cursor)
            .map(|(_, rows)| rows)
            .collect();
        for rows in batches {
            self.insert_trades(rows);
        }
    }

    pub fn insert_trades(&mut self, buffer: &[Trade]) {
        self.trades.insert_trades(buffer, self.step);
    }

    pub fn insert_depth(&mut self, depth: &Depth, update_t: UnixMs) {
        if let Some(next) = self.pending_tick_size.take() {
            self.step = next;
            self.trades.rebuild_grouped(self.step);
        }

        let raw_best_bid = depth.bids.last_key_value().map(|(p, _)| *p);
        let raw_best_ask = depth.asks.first_key_value().map(|(p, _)| *p);
        self.raw_price_spread = match (raw_best_bid, raw_best_ask) {
            (Some(bid), Some(ask)) => Some(ask - bid),
            _ => None,
        };

        if self.config.show_chase_tracker {
            let max_int = CHASE_MIN_INTERVAL;
            self.chase_tracker_mut(Side::Bid)
                .update(raw_best_bid, true, update_t, max_int);
            self.chase_tracker_mut(Side::Ask)
                .update(raw_best_ask, false, update_t, max_int);
        } else {
            self.chase_tracker_mut(Side::Bid).reset();
            self.chase_tracker_mut(Side::Ask).reset();
        }

        if self
            .trades
            .maybe_cleanup(update_t, self.config.trade_retention, self.step)
        {
            self.invalidate(Some(Instant::now()));
        }

        self.regroup_from_depth(depth);
        self.last_exchange_ts_ms = Some(update_t);
    }

    pub fn last_update(&self) -> Instant {
        self.last_tick
    }

    fn grouped_asks(&self) -> &BTreeMap<Price, Qty> {
        &self.orderbook[Side::Ask.idx()].orders
    }

    fn grouped_bids(&self) -> &BTreeMap<Price, Qty> {
        &self.orderbook[Side::Bid.idx()].orders
    }

    fn chase_tracker(&self, side: Side) -> &ChaseTracker {
        &self.orderbook[side.idx()].chase
    }

    fn chase_tracker_mut(&mut self, side: Side) -> &mut ChaseTracker {
        &mut self.orderbook[side.idx()].chase
    }

    fn best_price(&self, side: Side) -> Option<Price> {
        self.orderbook[side.idx()].best_price(side)
    }

    pub fn min_tick_size(&self) -> f32 {
        self.ticker_info.min_ticksize.into()
    }

    pub fn tick_size(&self) -> PriceStep {
        self.pending_tick_size.unwrap_or(self.step)
    }

    pub fn set_tick_size(&mut self, step: PriceStep) {
        self.pending_tick_size = Some(step);
        self.invalidate(Some(Instant::now()));
    }

    pub fn set_show_chase_tracker(&mut self, enabled: bool) {
        if self.config.show_chase_tracker != enabled {
            self.config.show_chase_tracker = enabled;
            if !enabled {
                self.chase_tracker_mut(Side::Bid).reset();
                self.chase_tracker_mut(Side::Ask).reset();
            }

            self.invalidate(Some(Instant::now()));
        }
    }

    fn regroup_from_depth(&mut self, depth: &Depth) {
        let step = self.step;

        self.orderbook[Side::Ask.idx()].regroup_from_raw(&depth.asks, Side::Ask, step);
        self.orderbook[Side::Bid.idx()].regroup_from_raw(&depth.bids, Side::Bid, step);
    }

    pub fn invalidate(&mut self, now: Option<Instant>) -> Option<super::Action> {
        self.cache.clear();
        if let Some(now) = now {
            self.last_tick = now;
        }
        None
    }

    fn format_price(&self, price: Price) -> String {
        let precision = self.ticker_info.min_ticksize;
        price.to_string(precision)
    }

    fn format_quantity(&self, qty: Qty) -> String {
        data::util::abbr_large_numbers(qty.to_f64())
    }
}

impl canvas::Program<Message> for Ladder {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &iced::Event,
        bounds: iced::Rectangle,
        cursor: iced_core::mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let _cursor_position = cursor.position_in(bounds)?;

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Middle | mouse::Button::Left | mouse::Button::Right,
            )) => Some(canvas::Action::publish(Message::ResetScroll).and_capture()),
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let scroll_amount = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => -(*y) * ROW_HEIGHT,
                    mouse::ScrollDelta::Pixels { y, .. } => -*y,
                };

                Some(canvas::Action::publish(Message::Scrolled(scroll_amount)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: iced_core::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry<Renderer>> {
        let tokens = style::UiTokens::from_theme(theme);

        let orderbook_visual = self.cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), tokens.panel_bg);
            let Some(grid) = self.build_price_grid() else {
                return;
            };
            let header_height = Self::header_height(bounds.height);
            let footer_height = Self::footer_height(bounds.height);
            let footer_top = (bounds.height - footer_height).max(header_height);
            let layout = self.price_layout_for(bounds.width, &grid);
            let cols = self.column_ranges(bounds.width, layout.price_px);
            let (visible_rows, maxima) = self.visible_rows(bounds, &grid);
            let imbalance = Self::visible_imbalance(&visible_rows);
            let best_ask_price = self.grouped_asks().first_key_value().map(|(p, _)| *p);
            let best_bid_price = self.grouped_bids().last_key_value().map(|(p, _)| *p);
            let mid_price = match (best_bid_price, best_ask_price) {
                (Some(bid), Some(ask)) => Some((bid.to_f64() + ask.to_f64()) * 0.5),
                _ => None,
            };
            let spread_label = format_spread(
                self.raw_price_spread,
                self.ticker_info.min_ticksize,
                mid_price,
            );

            let mut spread_band: Option<(f32, String)> = None;
            let mut spread_center_y: Option<f32> = None;
            let mut best_bid_y: Option<f32> = None;
            let mut best_ask_y: Option<f32> = None;

            for visible_row in visible_rows.iter() {
                let row_top = visible_row.y;
                match visible_row.row {
                    DomRow::Ask { price, qty } => {
                        if row_top < header_height || row_top + ROW_HEIGHT > footer_top {
                            continue;
                        }
                        let is_best = Some(price) == best_ask_price;
                        if is_best {
                            best_ask_y = Some(row_top);
                        }
                        self.draw_row(
                            frame,
                            row_top,
                            price,
                            qty,
                            false,
                            is_best,
                            tokens.negative,
                            tokens.text_primary,
                            maxima.vis_max_order_qty,
                            bounds.width,
                            &cols,
                        );
                    }
                    DomRow::Bid { price, qty } => {
                        if row_top < header_height || row_top + ROW_HEIGHT > footer_top {
                            continue;
                        }
                        let is_best = Some(price) == best_bid_price;
                        if is_best {
                            best_bid_y = Some(row_top);
                        }
                        self.draw_row(
                            frame,
                            row_top,
                            price,
                            qty,
                            true,
                            is_best,
                            tokens.positive,
                            tokens.text_primary,
                            maxima.vis_max_order_qty,
                            bounds.width,
                            &cols,
                        );
                    }
                    DomRow::Spread => {
                        if let Some(label) = spread_label.as_deref() {
                            let center_y = row_top + ROW_HEIGHT * 0.5;
                            let band_top = center_y - SPREAD_ROW_HEIGHT * 0.5;
                            if band_top >= header_height
                                && band_top + SPREAD_ROW_HEIGHT <= footer_top
                            {
                                spread_band = Some((band_top, label.to_string()));
                            }
                        }
                    }
                    DomRow::CenterDivider => {
                        if row_top < header_height || row_top + ROW_HEIGHT > footer_top {
                            continue;
                        }
                        let y_mid = row_top + ROW_HEIGHT * 0.5;
                        frame.fill_rectangle(
                            Point::new(0.0, y_mid),
                            Size::new(bounds.width, 1.0),
                            tokens.border_subtle,
                        );
                    }
                }
            }

            if let Some((band_top, label)) = spread_band.as_ref() {
                Self::draw_spread_row(frame, &tokens, bounds.width, *band_top, label);
                spread_center_y = Some(*band_top + SPREAD_ROW_HEIGHT * 0.5);
            }

            if self.config.show_chase_tracker {
                let left_gap_mid_x = (cols.bid_order.1 + cols.price.0) * 0.5;
                let right_gap_mid_x = (cols.price.1 + cols.ask_order.0) * 0.5;

                self.draw_chase_trail(
                    frame,
                    &grid,
                    bounds,
                    self.chase_tracker(Side::Bid),
                    right_gap_mid_x,
                    best_ask_y.map(|y| y + ROW_HEIGHT / 2.0),
                    tokens.positive.scale_alpha(0.75),
                    true,
                );
                self.draw_chase_trail(
                    frame,
                    &grid,
                    bounds,
                    self.chase_tracker(Side::Ask),
                    left_gap_mid_x,
                    best_bid_y.map(|y| y + ROW_HEIGHT / 2.0),
                    tokens.negative.scale_alpha(0.75),
                    false,
                );
            }

            // Price column vertical dividers with a gap over the spread row
            let mut draw_vsplit = |x: f32| {
                let x = x.floor() + 0.5;
                let top_limit = header_height;
                let bottom_limit = footer_top;
                if bottom_limit <= top_limit {
                    return;
                }
                match spread_center_y {
                    Some(center_y) => {
                        let gap_top =
                            (center_y - SPREAD_ROW_HEIGHT * 0.5).clamp(top_limit, bottom_limit);
                        let gap_bottom =
                            (center_y + SPREAD_ROW_HEIGHT * 0.5).clamp(top_limit, bottom_limit);
                        if gap_top > top_limit {
                            frame.fill_rectangle(
                                Point::new(x, top_limit),
                                Size::new(1.0, gap_top - top_limit),
                                tokens.divider,
                            );
                        }
                        if gap_bottom < bottom_limit {
                            frame.fill_rectangle(
                                Point::new(x, gap_bottom),
                                Size::new(1.0, bottom_limit - gap_bottom),
                                tokens.divider,
                            );
                        }
                    }
                    None => {
                        frame.fill_rectangle(
                            Point::new(x, top_limit),
                            Size::new(1.0, bottom_limit - top_limit),
                            tokens.divider,
                        );
                    }
                }
            };
            draw_vsplit(cols.price.0);
            draw_vsplit(cols.price.1);

            if header_height > 0.0 {
                self.draw_header(frame, &tokens, bounds.width, header_height, &cols);
            }
            if footer_height > 0.0 {
                self.draw_footer(
                    frame,
                    &tokens,
                    bounds.width,
                    bounds.height,
                    footer_height,
                    imbalance,
                );
            }
        });

        vec![orderbook_visual]
    }
}

#[derive(Default)]
struct Maxima {
    vis_max_order_qty: f32,
}

struct VisibleRow {
    row: DomRow,
    y: f32,
}

struct ColumnRanges {
    bid_order: (f32, f32),
    #[allow(dead_code)]
    sell: (f32, f32),
    price: (f32, f32),
    #[allow(dead_code)]
    buy: (f32, f32),
    ask_order: (f32, f32),
}

struct PriceLayout {
    price_px: f32,
}

impl Ladder {
    fn price_sample_text(&self, grid: &PriceGrid) -> String {
        let a = self.format_price(grid.best_ask);
        let b = self.format_price(grid.best_bid);
        if a.len() >= b.len() { a } else { b }
    }

    fn mono_text_width_px(text_len: usize) -> f32 {
        (text_len as f32) * TEXT_SIZE * MONO_CHAR_ADVANCE
    }

    fn price_layout_for(&self, total_width: f32, grid: &PriceGrid) -> PriceLayout {
        let sample = self.price_sample_text(grid);
        let text_px = Self::mono_text_width_px(sample.len());

        let desired_total_gap = CHASE_CIRCLE_RADIUS * 2.0 + 4.0;
        let inside_pad_px = PRICE_TEXT_SIDE_PAD_MIN
            .max(desired_total_gap - COL_PADDING)
            .max(0.0);

        let price_px = (text_px + 2.0 * inside_pad_px).min(total_width.max(0.0));

        PriceLayout { price_px }
    }

    fn column_ranges(&self, width: f32, price_px: f32) -> ColumnRanges {
        let gap = COL_PADDING;
        let left = OUTER_HORIZONTAL_INSET.min(width * 0.25);
        let right = (width - OUTER_HORIZONTAL_INSET).max(left);
        let inner_width = (right - left).max(0.0);
        let usable_width = (inner_width - gap * 2.0).max(0.0);
        let price_width = (inner_width * 0.32).max(price_px).min(usable_width);
        let side_width = ((usable_width - price_width) * 0.5).max(0.0);

        let bid_end = (left + side_width).min(right);
        let price_start = (bid_end + gap).min(right);
        let price_end = (price_start + price_width).min(right);
        let ask_start = (price_end + gap).min(right);
        let ask_end = (ask_start + side_width).min(right);

        ColumnRanges {
            bid_order: (left, bid_end),
            sell: (bid_end, bid_end),
            price: (price_start, price_end),
            buy: (price_end, price_end),
            ask_order: (ask_start, ask_end),
        }
    }

    fn header_height(bounds_height: f32) -> f32 {
        if bounds_height >= HEADER_MIN_BOUNDS_HEIGHT {
            HEADER_HEIGHT
        } else {
            0.0
        }
    }

    fn footer_height(bounds_height: f32) -> f32 {
        if bounds_height >= FOOTER_MIN_BOUNDS_HEIGHT {
            FOOTER_HEIGHT
        } else {
            0.0
        }
    }

    fn visible_imbalance(visible_rows: &[VisibleRow]) -> Option<DepthImbalance> {
        let mut bid_depth = 0.0f64;
        let mut ask_depth = 0.0f64;
        for visible_row in visible_rows {
            match visible_row.row {
                DomRow::Bid { qty, .. } => bid_depth += qty.to_f64(),
                DomRow::Ask { qty, .. } => ask_depth += qty.to_f64(),
                DomRow::Spread | DomRow::CenterDivider => {}
            }
        }
        visible_depth_imbalance(bid_depth, ask_depth)
    }

    fn draw_header(
        &self,
        frame: &mut iced::widget::canvas::Frame,
        tokens: &style::UiTokens,
        width: f32,
        header_height: f32,
        cols: &ColumnRanges,
    ) {
        frame.fill_rectangle(
            Point::new(0.0, 0.0),
            Size::new(width, header_height),
            tokens.header_bg,
        );
        frame.fill_rectangle(
            Point::new(0.0, header_height - 1.0),
            Size::new(width, 1.0),
            tokens.divider,
        );

        let label_y = header_height * 0.5;
        let mut draw_label = |content: &str, x: f32, align: Alignment, range: (f32, f32)| {
            if range.1 <= range.0 {
                return;
            }
            let estimated =
                content.chars().count() as f32 * HEADER_COLUMN_TEXT_SIZE * MONO_CHAR_ADVANCE;
            if range.1 - range.0 < estimated {
                return;
            }
            frame.fill_text(Text {
                content: content.to_string(),
                position: Point::new(x, label_y),
                color: tokens.text_secondary,
                size: HEADER_COLUMN_TEXT_SIZE.into(),
                font: style::UI_FONT_MEDIUM,
                align_x: align.into(),
                align_y: Alignment::Center.into(),
                ..Default::default()
            });
        };
        draw_label(
            "Bid",
            cols.bid_order.0 + 6.0,
            Alignment::Start,
            cols.bid_order,
        );
        draw_label(
            "Price",
            (cols.price.0 + cols.price.1) * 0.5,
            Alignment::Center,
            cols.price,
        );
        draw_label(
            "Ask",
            cols.ask_order.1 - 6.0,
            Alignment::End,
            cols.ask_order,
        );
    }

    fn draw_spread_row(
        frame: &mut iced::widget::canvas::Frame,
        tokens: &style::UiTokens,
        width: f32,
        band_top: f32,
        label: &str,
    ) {
        frame.fill_rectangle(
            Point::new(0.0, band_top),
            Size::new(width, SPREAD_ROW_HEIGHT),
            tokens.elevated_bg,
        );
        frame.fill_rectangle(
            Point::new(0.0, band_top),
            Size::new(width, 1.0),
            tokens.highlight.scale_alpha(0.45),
        );
        frame.fill_rectangle(
            Point::new(0.0, band_top + SPREAD_ROW_HEIGHT - 1.0),
            Size::new(width, 1.0),
            tokens.highlight.scale_alpha(0.45),
        );
        frame.fill_text(Text {
            content: label.to_string(),
            position: Point::new(width * 0.5, band_top + SPREAD_ROW_HEIGHT * 0.5),
            color: tokens.highlight,
            size: style::text_size::META.into(),
            font: style::AZERET_MONO,
            align_x: Alignment::Center.into(),
            align_y: Alignment::Center.into(),
            ..Default::default()
        });
    }

    fn draw_footer(
        &self,
        frame: &mut iced::widget::canvas::Frame,
        tokens: &style::UiTokens,
        width: f32,
        bounds_height: f32,
        footer_height: f32,
        imbalance: Option<DepthImbalance>,
    ) {
        let top = bounds_height - footer_height;
        frame.fill_rectangle(
            Point::new(0.0, top),
            Size::new(width, footer_height),
            tokens.header_bg,
        );
        frame.fill_rectangle(Point::new(0.0, top), Size::new(width, 1.0), tokens.divider);

        let Some(imbalance) = imbalance else {
            return;
        };
        let diff = imbalance.signed_percent();
        let imb_text = format!("Imb: {:+}%", diff);
        let bid_text = format!("Bid: {}%", imbalance.bid_percent);
        let ask_text = format!("Ask: {}%", imbalance.ask_percent);
        let sep = "|";
        let text_width =
            |content: &str| content.chars().count() as f32 * FOOTER_TEXT_SIZE * MONO_CHAR_ADVANCE;
        let gap = 6.0;
        let total = text_width(&imb_text)
            + text_width(sep)
            + text_width(&bid_text)
            + text_width(sep)
            + text_width(&ask_text)
            + gap * 4.0;
        let mut x = ((width - total) * 0.5).max(8.0);
        let y = top + footer_height * 0.5;
        let mut draw_text = |content: &str, x: f32, color: iced::Color| {
            frame.fill_text(Text {
                content: content.to_string(),
                position: Point::new(x, y),
                color,
                size: FOOTER_TEXT_SIZE.into(),
                font: style::AZERET_MONO,
                align_x: Alignment::Start.into(),
                align_y: Alignment::Center.into(),
                ..Default::default()
            });
        };
        draw_text(
            &imb_text,
            x,
            if diff >= 0 {
                tokens.positive
            } else {
                tokens.negative
            },
        );
        x += text_width(&imb_text) + gap;
        draw_text(sep, x, tokens.text_muted);
        x += text_width(sep) + gap;
        draw_text(&bid_text, x, tokens.positive);
        x += text_width(&bid_text) + gap;
        draw_text(sep, x, tokens.text_muted);
        x += text_width(sep) + gap;
        draw_text(&ask_text, x, tokens.negative);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        frame: &mut iced::widget::canvas::Frame,
        y: f32,
        price: Price,
        order_qty: Qty,
        is_bid: bool,
        is_best: bool,
        side_color: iced::Color,
        text_color: iced::Color,
        max_order_qty: f32,
        width: f32,
        cols: &ColumnRanges,
    ) {
        if is_best {
            frame.fill_rectangle(
                Point::new(0.0, y),
                Size::new(width, ROW_HEIGHT),
                side_color.scale_alpha(BEST_ROW_ALPHA),
            );
            let edge_x = if is_bid { 0.0 } else { width - 1.0 };
            frame.fill_rectangle(
                Point::new(edge_x, y),
                Size::new(1.0, ROW_HEIGHT),
                side_color.scale_alpha(0.9),
            );
            frame.fill_rectangle(
                Point::new(0.0, y),
                Size::new(width, 1.0),
                side_color.scale_alpha(0.28),
            );
            frame.fill_rectangle(
                Point::new(0.0, y + ROW_HEIGHT - 1.0),
                Size::new(width, 1.0),
                side_color.scale_alpha(0.28),
            );
        }

        let order_qty_f32 = order_qty.to_f32_lossy();
        if is_bid {
            Self::fill_depth_bar(
                frame,
                cols.bid_order,
                y,
                order_qty_f32,
                max_order_qty,
                side_color,
                false,
            );
            if order_qty_f32 > 0.0 {
                let qty_txt = self.format_quantity(order_qty);
                let x_text = cols.bid_order.0 + 6.0;
                Self::draw_cell_text(frame, &qty_txt, x_text, y, text_color, Alignment::Start);
            }
        } else {
            Self::fill_depth_bar(
                frame,
                cols.ask_order,
                y,
                order_qty_f32,
                max_order_qty,
                side_color,
                true,
            );
            if order_qty_f32 > 0.0 {
                let qty_txt = self.format_quantity(order_qty);
                let x_text = cols.ask_order.1 - 6.0;
                Self::draw_cell_text(frame, &qty_txt, x_text, y, text_color, Alignment::End);
            }
        }

        let price_text = self.format_price(price);
        let price_x_center = (cols.price.0 + cols.price.1) * 0.5;
        Self::draw_cell_text(
            frame,
            &price_text,
            price_x_center,
            y,
            side_color,
            Alignment::Center,
        );
    }

    fn fill_depth_bar(
        frame: &mut iced::widget::canvas::Frame,
        (x_start, x_end): (f32, f32),
        y: f32,
        value: f32,
        scale_value_max: f32,
        color: iced::Color,
        from_left: bool,
    ) {
        if scale_value_max <= 0.0 || value <= 0.0 {
            return;
        }
        let col_width = (x_end - x_start).max(0.0);
        if col_width <= 0.0 {
            return;
        }
        let bar_width = (value / scale_value_max).clamp(0.0, 1.0) * col_width;
        if bar_width <= 0.0 {
            return;
        }
        let bar_x = if from_left {
            x_start
        } else {
            x_end - bar_width
        };
        let inset_y = y + 1.0;
        let bar_height = (ROW_HEIGHT - 2.0).max(0.0);

        frame.fill_rectangle(
            Point::new(bar_x, inset_y),
            Size::new(bar_width, bar_height),
            color.scale_alpha(DEPTH_BAR_ALPHA),
        );
        let edge_width = 2.0f32.min(bar_width);
        let edge_x = if from_left {
            bar_x + bar_width - edge_width
        } else {
            bar_x
        };
        frame.fill_rectangle(
            Point::new(edge_x, inset_y),
            Size::new(edge_width, bar_height),
            color.scale_alpha(DEPTH_BAR_EDGE_ALPHA),
        );
    }

    fn draw_cell_text(
        frame: &mut iced::widget::canvas::Frame,
        text: &str,
        x_anchor: f32,
        y: f32,
        color: iced::Color,
        align: Alignment,
    ) {
        frame.fill_text(Text {
            content: text.to_string(),
            position: Point::new(x_anchor, y + ROW_HEIGHT / 2.0),
            color,
            size: TEXT_SIZE.into(),
            font: style::AZERET_MONO,
            align_x: align.into(),
            align_y: Alignment::Center.into(),
            ..Default::default()
        });
    }

    fn draw_chase_trail(
        &self,
        frame: &mut iced::widget::canvas::Frame,
        grid: &PriceGrid,
        bounds: Rectangle,
        tracker: &ChaseTracker,
        pos_x: f32,
        best_offer_y: Option<f32>,
        color: iced::Color,
        is_bid: bool,
    ) {
        let radius = CHASE_CIRCLE_RADIUS;
        if let Some((start_p_raw, end_p_raw, alpha)) = tracker.segment() {
            let start_p = start_p_raw.round_to_side_step(is_bid, grid.tick);
            let end_p = end_p_raw.round_to_side_step(is_bid, grid.tick);

            let color = color.scale_alpha(alpha);
            let stroke_w = 2.0;
            let pad_to_circle = radius + stroke_w * 0.5;

            let start_y = self.price_to_screen_y(start_p, grid, bounds.height);
            let end_y = self
                .price_to_screen_y(end_p, grid, bounds.height)
                .or(best_offer_y);

            if let Some(end_y) = end_y {
                if let Some(start_y) = start_y {
                    let dy = end_y - start_y;
                    if dy.abs() > pad_to_circle {
                        let line_end_y = end_y - dy.signum() * pad_to_circle;
                        let line_path =
                            Path::line(Point::new(pos_x, start_y), Point::new(pos_x, line_end_y));
                        frame.stroke(
                            &line_path,
                            Stroke::default().with_color(color).with_width(stroke_w),
                        );
                    }
                }

                let circle = &Path::circle(Point::new(pos_x, end_y), radius);
                frame.fill(circle, color);
            }
        }
    }

    fn build_price_grid(&self) -> Option<PriceGrid> {
        let best_bid = match (self.best_price(Side::Bid), self.best_price(Side::Ask)) {
            (Some(bb), _) => bb,
            (None, Some(ba)) => ba.add_steps(-1, self.step),
            (None, None) => {
                let (min_t, max_t) = self.trades.price_range()?;
                let steps = Price::steps_between_inclusive(min_t, max_t, self.step).unwrap_or(1);
                max_t.add_steps(-(steps as i64 / 2), self.step)
            }
        };
        let best_ask = best_bid.add_steps(1, self.step);

        Some(PriceGrid {
            best_bid,
            best_ask,
            tick: self.step,
        })
    }

    fn visible_rows(&self, bounds: Rectangle, grid: &PriceGrid) -> (Vec<VisibleRow>, Maxima) {
        let asks_grouped = self.grouped_asks();
        let bids_grouped = self.grouped_bids();

        let mut visible: Vec<VisibleRow> = Vec::new();
        let mut maxima = Maxima::default();
        let mut visible_quantities: Vec<f32> = Vec::new();

        let header_height = Self::header_height(bounds.height);
        let footer_height = Self::footer_height(bounds.height);
        let body_bottom = (bounds.height - footer_height).max(header_height);
        let plot_height = (body_bottom - header_height).max(0.0);
        let mid_screen_y = header_height + plot_height * 0.5;
        let scroll = self.scroll_px;

        let y0 = mid_screen_y + PriceGrid::top_y(0) - scroll;
        let idx_top = ((header_height - y0) / ROW_HEIGHT).floor() as i32;

        let rows_needed = (plot_height / ROW_HEIGHT).ceil() as i32 + 1;
        let idx_bottom = idx_top + rows_needed;

        for idx in idx_top..=idx_bottom {
            if idx == 0 {
                let top_y_screen = mid_screen_y + PriceGrid::top_y(0) - scroll;
                if top_y_screen < body_bottom && top_y_screen + ROW_HEIGHT > header_height {
                    let row = if self.config.show_spread && self.raw_price_spread.is_some() {
                        DomRow::Spread
                    } else {
                        DomRow::CenterDivider
                    };

                    visible.push(VisibleRow {
                        row,
                        y: top_y_screen,
                    });
                }
                continue;
            }

            let Some(price) = grid.index_to_price(idx) else {
                continue;
            };

            let is_bid = idx > 0;
            let order_qty = if is_bid {
                bids_grouped.get(&price).copied().unwrap_or_default()
            } else {
                asks_grouped.get(&price).copied().unwrap_or_default()
            };

            let top_y_screen = mid_screen_y + PriceGrid::top_y(idx) - scroll;
            if top_y_screen >= body_bottom || top_y_screen + ROW_HEIGHT <= header_height {
                continue;
            }

            visible_quantities.push(order_qty.to_f32_lossy());

            let row = if is_bid {
                DomRow::Bid {
                    price,
                    qty: order_qty,
                }
            } else {
                DomRow::Ask {
                    price,
                    qty: order_qty,
                }
            };

            visible.push(VisibleRow {
                row,
                y: top_y_screen,
            });
        }

        maxima.vis_max_order_qty = robust_depth_bar_scale(&visible_quantities);
        visible.sort_by(|a, b| a.y.total_cmp(&b.y));
        (visible, maxima)
    }

    fn price_to_screen_y(&self, price: Price, grid: &PriceGrid, bounds_height: f32) -> Option<f32> {
        let header_height = Self::header_height(bounds_height);
        let footer_height = Self::footer_height(bounds_height);
        let plot_height = (bounds_height - header_height - footer_height).max(0.0);
        let mid_screen_y = header_height + plot_height * 0.5;
        let scroll = self.scroll_px;

        let idx = if price >= grid.best_ask {
            let steps = Price::steps_between_inclusive(grid.best_ask, price, grid.tick)?;
            -(steps as i32)
        } else if price <= grid.best_bid {
            let steps = Price::steps_between_inclusive(price, grid.best_bid, grid.tick)?;
            steps as i32
        } else {
            return Some(mid_screen_y - scroll);
        };

        let y = mid_screen_y + PriceGrid::top_y(idx) - scroll + ROW_HEIGHT / 2.0;
        Some(y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DepthImbalance {
    bid_percent: u8,
    ask_percent: u8,
}

impl DepthImbalance {
    fn signed_percent(self) -> i16 {
        i16::from(self.bid_percent) - i16::from(self.ask_percent)
    }
}

/// Robust depth bar scale for visible DOM rows.
///
/// Uses the 90th percentile of finite positive quantities so one outlier wall
/// at the viewport edge cannot collapse the rest of the ladder bars.
fn robust_depth_bar_scale(quantities: &[f32]) -> f32 {
    let mut positive: Vec<f32> = quantities
        .iter()
        .copied()
        .filter(|qty| qty.is_finite() && *qty > 0.0)
        .collect();
    if positive.is_empty() {
        return 0.0;
    }
    positive.sort_by(f32::total_cmp);
    let len = positive.len();
    if len <= 4 {
        return positive[len - 1];
    }
    let mut idx = ((len - 1) * 90) / 100;
    if len >= 6 {
        idx = idx.min(len - 2);
    }
    positive[idx]
}

fn visible_depth_imbalance(bid_depth: f64, ask_depth: f64) -> Option<DepthImbalance> {
    if !bid_depth.is_finite() || !ask_depth.is_finite() {
        return None;
    }
    let bid_depth = bid_depth.max(0.0);
    let ask_depth = ask_depth.max(0.0);
    let total = bid_depth + ask_depth;
    if total <= 0.0 || !total.is_finite() {
        return None;
    }
    let bid_percent = ((bid_depth / total) * 100.0).round().clamp(0.0, 100.0) as u8;
    let ask_percent = 100u8.saturating_sub(bid_percent);
    Some(DepthImbalance {
        bid_percent,
        ask_percent,
    })
}

fn format_spread(
    raw_spread: Option<Price>,
    min_tick: MinTicksize,
    mid_price: Option<f64>,
) -> Option<String> {
    let raw_spread = raw_spread?;
    let spread_text = raw_spread.round_to_min_tick(min_tick).to_string(min_tick);
    match mid_price {
        Some(mid) if mid > 0.0 && mid.is_finite() => {
            let bps = raw_spread.to_f64() / mid * 10_000.0;
            if bps.is_finite() && bps >= 0.0 {
                Some(format!("Spread: {spread_text} ({bps:.2} bps)"))
            } else {
                Some(format!("Spread: {spread_text}"))
            }
        }
        _ => Some(format!("Spread: {spread_text}")),
    }
}

enum DomRow {
    Ask { price: Price, qty: Qty },
    Spread,
    CenterDivider,
    Bid { price: Price, qty: Qty },
}

struct PriceGrid {
    best_bid: Price,
    best_ask: Price,
    tick: PriceStep,
}

impl PriceGrid {
    /// Returns None for index 0 (spread row)
    fn index_to_price(&self, idx: i32) -> Option<Price> {
        if idx == 0 {
            return None;
        }
        if idx > 0 {
            let off = (idx - 1) as i64; // 1 => best_bid, 2 => best_bid - 1 tick
            Some(self.best_bid.add_steps(-off, self.tick))
        } else {
            let off = (-1 - idx) as i64; // -1 => best_ask, -2 => best_ask + 1 tick
            Some(self.best_ask.add_steps(off, self.tick))
        }
    }

    fn top_y(idx: i32) -> f32 {
        (idx as f32) * ROW_HEIGHT - ROW_HEIGHT * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::store::{DepthRetention, DepthSubscription, TickerStore};
    use exchange::PushFrequency;
    use exchange::adapter::{Exchange, StreamTicksize};
    use exchange::{Ticker, Timeframe};
    use rustc_hash::FxHashMap;
    use std::sync::Arc;

    fn ticker() -> TickerInfo {
        TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    fn price_step() -> PriceStep {
        PriceStep {
            units: Price::from_f64(0.01).units,
        }
    }

    fn trade(time: UnixMs, price: f64, qty: f64) -> Trade {
        Trade {
            id: None,
            time,
            is_sell: false,
            price: Price::from_f64(price),
            qty: Qty::from_f64(qty),
        }
    }

    #[test]
    fn sync_depth_pulls_latest_from_store() {
        let ticker = ticker();
        let subscription = DepthSubscription {
            ticker_info: ticker,
            depth_aggr: StreamTicksize::Client,
            push_freq: PushFrequency::ServerDefault,
        };
        let mut store = TickerStore::default();
        let mut active = FxHashMap::default();
        active.insert(subscription, DepthRetention::Live);
        store.set_depth_subscriptions(active);

        let t0 = UnixMs::now().floor_to(Timeframe::MS500);
        let mut depth = Depth::default();
        depth
            .bids
            .insert(Price::from_f64(100.0), Qty::from_f64(1.0));
        depth
            .asks
            .insert(Price::from_f64(100.5), Qty::from_f64(2.0));
        store.insert_depth(subscription, Arc::new(depth.clone()), t0);

        let mut panel = Ladder::new(None, ticker, price_step());
        panel.sync_depth(&store, subscription);
        assert_eq!(panel.last_exchange_ts_ms, Some(t0));

        // No new depth update means no re-apply.
        panel.sync_depth(&store, subscription);
        assert_eq!(panel.last_exchange_ts_ms, Some(t0));

        let t1 = t0.saturating_add(500);
        depth
            .bids
            .insert(Price::from_f64(100.0), Qty::from_f64(3.0));
        store.insert_depth(subscription, Arc::new(depth), t1);
        panel.sync_depth(&store, subscription);
        assert_eq!(panel.last_exchange_ts_ms, Some(t1));
    }

    #[test]
    fn sync_live_trades_starts_at_dispatch_floor() {
        let ticker = ticker();
        let mut store = TickerStore::default();
        let now = UnixMs::now();

        store.push_trades(
            ticker,
            vec![trade(now.saturating_sub(2_000), 99.0, 1.0)].into_boxed_slice(),
        );
        let floor = store.live_trade_cursor();
        store.push_trades(
            ticker,
            vec![trade(now.saturating_sub(1_000), 100.0, 2.0)].into_boxed_slice(),
        );

        let mut panel = Ladder::new(None, ticker, price_step());
        panel.sync_live_trades(&store, ticker, floor);
        assert_eq!(
            panel.trades.price_range(),
            Some((Price::from_f64(100.0), Price::from_f64(100.0)))
        );

        // A second sync without new batches keeps the same trades.
        panel.sync_live_trades(&store, ticker, floor);
        assert_eq!(
            panel.trades.price_range(),
            Some((Price::from_f64(100.0), Price::from_f64(100.0)))
        );
    }

    #[test]
    fn sync_live_trades_reads_subscription_metadata_key() {
        let old_ticker = ticker();
        let current_ticker = TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", old_ticker.exchange()),
            0.05,
            0.01,
            None,
        );
        assert_ne!(old_ticker, current_ticker);

        let mut store = TickerStore::default();
        let now = UnixMs::now();
        let floor = store.live_trade_cursor();
        store.push_trades(
            current_ticker,
            vec![trade(now.saturating_sub(1_000), 100.0, 2.0)].into_boxed_slice(),
        );

        let mut panel = Ladder::new(None, old_ticker, price_step());
        panel.sync_live_trades(&store, current_ticker, floor);
        assert_eq!(
            panel.trades.price_range(),
            Some((Price::from_f64(100.0), Price::from_f64(100.0)))
        );
    }

    #[test]
    fn visible_depth_imbalance_reports_real_bid_and_ask_shares() {
        assert_eq!(visible_depth_imbalance(0.0, 0.0), None);
        assert_eq!(visible_depth_imbalance(f64::NAN, 10.0), None);
        assert_eq!(visible_depth_imbalance(-4.0, 0.0), None);

        let balanced = visible_depth_imbalance(50.0, 50.0).expect("balanced depth");
        assert_eq!((balanced.bid_percent, balanced.ask_percent), (50, 50));
        assert_eq!(balanced.signed_percent(), 0);

        let bid_heavy = visible_depth_imbalance(58.0, 42.0).expect("bid-heavy depth");
        assert_eq!((bid_heavy.bid_percent, bid_heavy.ask_percent), (58, 42));
        assert_eq!(bid_heavy.bid_percent + bid_heavy.ask_percent, 100);
        assert_eq!(bid_heavy.signed_percent(), 16);

        let ask_heavy = visible_depth_imbalance(0.42, 0.58).expect("ask-heavy depth");
        assert_eq!((ask_heavy.bid_percent, ask_heavy.ask_percent), (42, 58));
        assert_eq!(ask_heavy.signed_percent(), -16);

        let rounded = visible_depth_imbalance(1.0, 2.0).expect("rounded depth");
        assert_eq!(rounded.bid_percent + rounded.ask_percent, 100);
        assert_eq!(rounded.bid_percent, 33);
    }

    #[test]
    fn narrow_dom_collapses_trade_columns_without_overlap() {
        let panel = Ladder::new(None, ticker(), price_step());
        let grid = PriceGrid {
            best_bid: Price::from_f64(100.0),
            best_ask: Price::from_f64(100.01),
            tick: price_step(),
        };
        let layout = panel.price_layout_for(260.0, &grid);
        let cols = panel.column_ranges(260.0, layout.price_px);

        assert_eq!(cols.sell.0, cols.sell.1);
        assert_eq!(cols.buy.0, cols.buy.1);
        assert!(cols.bid_order.0 < cols.bid_order.1);
        assert!(cols.bid_order.1 < cols.price.0);
        assert!(cols.price.0 < cols.price.1);
        assert!(cols.price.1 < cols.ask_order.0);
        assert!(cols.ask_order.0 < cols.ask_order.1);
        assert!(cols.ask_order.1 <= 260.0 + 1e-3);
    }

    #[test]
    fn spread_formatting_requires_a_real_price_difference() {
        let min_tick = ticker().min_ticksize;
        assert_eq!(format_spread(None, min_tick, None), None);
        assert_eq!(
            format_spread(Some(Price::from_f64(0.50)), min_tick, None),
            Some("Spread: 0.50".to_string())
        );
        assert_eq!(
            format_spread(Some(Price::from_f64(0.50)), min_tick, Some(100.0)),
            Some("Spread: 0.50 (50.00 bps)".to_string())
        );
        assert_eq!(
            format_spread(Some(Price::from_f64(1.25)), min_tick, Some(0.0)),
            Some("Spread: 1.25".to_string())
        );
    }

    #[test]
    fn robust_depth_bar_scale_keeps_normal_bars_visible_beside_outlier_wall() {
        let normal = [1.0f32, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9];
        let col_width = 80.0f32;
        let base_scale = robust_depth_bar_scale(&normal);
        assert!(base_scale > 0.0);

        let mut with_wall = normal.to_vec();
        with_wall.push(38.0); // 20x the largest normal row
        let scale = robust_depth_bar_scale(&with_wall);
        assert!(scale < 38.0);
        assert!(scale <= base_scale * 1.1);

        for qty in normal {
            let width = (qty / scale).clamp(0.0, 1.0) * col_width;
            assert!(
                width >= col_width * 0.30,
                "normal bar collapsed to {width}px"
            );
        }
        let wall_width = (38.0 / scale).clamp(0.0, 1.0) * col_width;
        assert!((wall_width - col_width).abs() <= f32::EPSILON);
        assert!(wall_width <= col_width);

        assert_eq!(robust_depth_bar_scale(&[]), 0.0);
        assert_eq!(
            robust_depth_bar_scale(&[0.0, -1.0, f32::NAN, f32::INFINITY]),
            0.0
        );
        assert_eq!(robust_depth_bar_scale(&[2.0, 1.0, 3.0]), 3.0);
    }
}
