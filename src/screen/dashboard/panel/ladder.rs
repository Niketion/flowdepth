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
const HEADER_HEIGHT: f32 = 32.0;
const HEADER_MIN_BOUNDS_HEIGHT: f32 = 96.0;
const HEADER_TEXT_SIZE: f32 = 9.0;
const HEADER_SUMMARY_Y: f32 = 8.5;
const HEADER_DIVIDER_Y: f32 = 16.5;
const HEADER_COLUMN_LABEL_Y: f32 = 24.5;
const NARROW_COLUMN_OVERLAP_WIDTH: f32 = 275.0;
const DEPTH_BAR_ALPHA: f32 = 0.24;
const TRADE_BAR_ALPHA: f32 = 0.26;

// Total width ratios must sum to 1.0
/// Uses half of the width for each side of the order quantity columns
const ORDER_QTY_COLS_WIDTH: f32 = 0.60;
/// Uses half of the width for each side of the trade quantity columns
const TRADE_QTY_COLS_WIDTH: f32 = 0.20;

const COL_PADDING: f32 = 4.0;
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

    fn trade_qty_at(&self, price: Price) -> (Qty, Qty) {
        self.trades.trade_qty_at(price)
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
            let layout = self.price_layout_for(bounds.width, &grid);
            let cols = self.column_ranges(bounds.width, layout.price_px);
            let (visible_rows, maxima) = self.visible_rows(bounds, &grid);
            let imbalance = Self::visible_imbalance(&visible_rows);
            let spread_label = format_spread(self.raw_price_spread, self.ticker_info.min_ticksize);
            let best_ask_price = self.grouped_asks().first_key_value().map(|(p, _)| *p);
            let best_bid_price = self.grouped_bids().last_key_value().map(|(p, _)| *p);

            let mut spread_row: Option<(f32, f32)> = None;
            let mut best_bid_y: Option<f32> = None;
            let mut best_ask_y: Option<f32> = None;
            let body = Rectangle {
                x: 0.0,
                y: header_height,
                width: bounds.width,
                height: (bounds.height - header_height).max(0.0),
            };

            if body.height > 0.0 {
                frame.with_clip(body, |frame| {
                    for visible_row in visible_rows.iter() {
                        let row_top = visible_row.y;
                        match visible_row.row {
                            DomRow::Ask { price, qty } => {
                                if Some(price) == best_ask_price {
                                    best_ask_y = Some(row_top);
                                    frame.fill_rectangle(
                                        Point::new(0.0, row_top),
                                        Size::new(bounds.width, ROW_HEIGHT),
                                        tokens.negative.scale_alpha(0.10),
                                    );
                                }
                                self.draw_row(
                                    frame,
                                    row_top,
                                    price,
                                    qty,
                                    false,
                                    tokens.negative,
                                    tokens.text_primary,
                                    maxima.vis_max_order_qty,
                                    visible_row.buy_t,
                                    visible_row.sell_t,
                                    maxima.vis_max_trade_qty,
                                    tokens.positive,
                                    tokens.negative,
                                    &cols,
                                );
                            }
                            DomRow::Bid { price, qty } => {
                                if Some(price) == best_bid_price {
                                    best_bid_y = Some(row_top);
                                    frame.fill_rectangle(
                                        Point::new(0.0, row_top),
                                        Size::new(bounds.width, ROW_HEIGHT),
                                        tokens.positive.scale_alpha(0.10),
                                    );
                                }
                                self.draw_row(
                                    frame,
                                    row_top,
                                    price,
                                    qty,
                                    true,
                                    tokens.positive,
                                    tokens.text_primary,
                                    maxima.vis_max_order_qty,
                                    visible_row.buy_t,
                                    visible_row.sell_t,
                                    maxima.vis_max_trade_qty,
                                    tokens.positive,
                                    tokens.negative,
                                    &cols,
                                );
                            }
                            DomRow::Spread => {
                                if let Some(label) = spread_label.as_deref() {
                                    spread_row = Some((row_top, row_top + ROW_HEIGHT));
                                    frame.fill_rectangle(
                                        Point::new(0.0, row_top),
                                        Size::new(bounds.width, ROW_HEIGHT),
                                        tokens.highlight.scale_alpha(0.08),
                                    );
                                    let text_clip = (cols.sell.1, cols.buy.0);
                                    if text_clip.1 > text_clip.0 {
                                        frame.with_clip(
                                            Rectangle {
                                                x: text_clip.0,
                                                y: header_height,
                                                width: text_clip.1 - text_clip.0,
                                                height: body.height,
                                            },
                                            |frame| {
                                                frame.fill_text(Text {
                                                    content: label.to_string(),
                                                    position: Point::new(
                                                        (cols.price.0 + cols.price.1) * 0.5,
                                                        row_top + ROW_HEIGHT / 2.0,
                                                    ),
                                                    color: tokens.highlight,
                                                    size: style::text_size::TINY.into(),
                                                    font: style::AZERET_MONO,
                                                    align_x: Alignment::Center.into(),
                                                    align_y: Alignment::Center.into(),
                                                    ..Default::default()
                                                });
                                            },
                                        );
                                    }
                                }
                            }
                            DomRow::CenterDivider => {
                                let y_mid = row_top + ROW_HEIGHT / 2.0 - 0.5;
                                frame.fill_rectangle(
                                    Point::new(0.0, y_mid),
                                    Size::new(bounds.width, 1.0),
                                    tokens.border_subtle,
                                );
                            }
                        }
                    }

                    if self.config.show_chase_tracker {
                        let left_gap_mid_x =
                            cols.sell.1 + (layout.inside_pad_px + COL_PADDING) * 0.5;
                        let right_gap_mid_x =
                            cols.buy.0 - (layout.inside_pad_px + COL_PADDING) * 0.5;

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
                    let mut draw_vsplit = |x: f32, gap: Option<(f32, f32)>| {
                        let x = x.floor() + 0.5;
                        let top_limit = header_height;
                        let bottom_limit = bounds.height;
                        match gap {
                            Some((raw_top, raw_bottom)) => {
                                let gap_top = raw_top.clamp(top_limit, bottom_limit);
                                let gap_bottom = raw_bottom.clamp(top_limit, bottom_limit);
                                if gap_top > top_limit {
                                    frame.fill_rectangle(
                                        Point::new(x, top_limit),
                                        Size::new(1.0, gap_top - top_limit),
                                        tokens.border_subtle,
                                    );
                                }
                                if gap_bottom < bottom_limit {
                                    frame.fill_rectangle(
                                        Point::new(x, gap_bottom),
                                        Size::new(1.0, bottom_limit - gap_bottom),
                                        tokens.border_subtle,
                                    );
                                }
                            }
                            None => {
                                frame.fill_rectangle(
                                    Point::new(x, top_limit),
                                    Size::new(1.0, bottom_limit - top_limit),
                                    tokens.border_subtle,
                                );
                            }
                        }
                    };
                    draw_vsplit(cols.sell.1, spread_row);
                    draw_vsplit(cols.buy.0, spread_row);

                    if let Some((top, bottom)) = spread_row {
                        let y_top: f32 = top.floor() + 0.5;
                        let y_bot = bottom.floor() + 0.5;
                        let border = tokens.highlight.scale_alpha(0.55);
                        frame.fill_rectangle(
                            Point::new(0.0, y_top),
                            Size::new(cols.sell.1, 1.0),
                            border,
                        );
                        frame.fill_rectangle(
                            Point::new(0.0, y_bot),
                            Size::new(cols.sell.1, 1.0),
                            border,
                        );
                        frame.fill_rectangle(
                            Point::new(cols.buy.0, y_top),
                            Size::new(bounds.width - cols.buy.0, 1.0),
                            border,
                        );
                        frame.fill_rectangle(
                            Point::new(cols.buy.0, y_bot),
                            Size::new(bounds.width - cols.buy.0, 1.0),
                            border,
                        );
                    }
                });
            }

            if header_height > 0.0 {
                self.draw_header(
                    frame,
                    &tokens,
                    bounds.width,
                    header_height,
                    &cols,
                    imbalance,
                    spread_label.as_deref(),
                );
            }
        });

        vec![orderbook_visual]
    }
}

#[derive(Default)]
struct Maxima {
    vis_max_order_qty: f32,
    vis_max_trade_qty: f32,
}

struct VisibleRow {
    row: DomRow,
    y: f32,
    buy_t: Qty,
    sell_t: Qty,
}

struct ColumnRanges {
    bid_order: (f32, f32),
    sell: (f32, f32),
    price: (f32, f32),
    buy: (f32, f32),
    ask_order: (f32, f32),
}

struct PriceLayout {
    price_px: f32,
    inside_pad_px: f32,
}

impl Ladder {
    // [BidOrderQty][SellQty][ Price ][BuyQty][AskOrderQty]
    const NUMBER_OF_COLUMN_GAPS: f32 = 4.0;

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

        PriceLayout {
            price_px,
            inside_pad_px,
        }
    }

    fn column_ranges(&self, width: f32, price_px: f32) -> ColumnRanges {
        let total_gutter_width = COL_PADDING * Self::NUMBER_OF_COLUMN_GAPS;
        let usable_width = (width - total_gutter_width).max(0.0);

        let price_width = price_px.min(usable_width);

        let rest = (usable_width - price_width).max(0.0);

        if width < NARROW_COLUMN_OVERLAP_WIDTH {
            let side_width = rest * 0.5;
            let bid_order = (0.0, side_width);
            let sell_x = bid_order.1 + COL_PADDING;
            let price = (sell_x + COL_PADDING, sell_x + COL_PADDING + price_width);
            let buy_x = price.1 + COL_PADDING;
            let ask_order = (buy_x + COL_PADDING, buy_x + COL_PADDING + side_width);
            return ColumnRanges {
                bid_order,
                sell: (sell_x, sell_x),
                price,
                buy: (buy_x, buy_x),
                ask_order,
            };
        }

        let rest_ratio = ORDER_QTY_COLS_WIDTH + TRADE_QTY_COLS_WIDTH; // 0.80

        let order_share = if rest_ratio > 0.0 {
            (ORDER_QTY_COLS_WIDTH / rest_ratio) * rest
        } else {
            0.0
        };
        let trade_share = if rest_ratio > 0.0 {
            (TRADE_QTY_COLS_WIDTH / rest_ratio) * rest
        } else {
            0.0
        };

        let bid_order_width = order_share * 0.5;
        let sell_trades_width = trade_share * 0.5;
        let buy_trades_width = trade_share * 0.5;
        let ask_order_width = order_share * 0.5;

        let mut cursor_x = 0.0;

        let bid_order_end = cursor_x + bid_order_width;
        let bid_order_range = (cursor_x, bid_order_end);
        cursor_x = bid_order_end + COL_PADDING;

        let sell_trades_end = cursor_x + sell_trades_width;
        let sell_trades_range = (cursor_x, sell_trades_end);
        cursor_x = sell_trades_end + COL_PADDING;

        let price_end = cursor_x + price_width;
        let price_range = (cursor_x, price_end);
        cursor_x = price_end + COL_PADDING;

        let buy_trades_end = cursor_x + buy_trades_width;
        let buy_trades_range = (cursor_x, buy_trades_end);
        cursor_x = buy_trades_end + COL_PADDING;

        let ask_order_end = cursor_x + ask_order_width;
        let ask_order_range = (cursor_x, ask_order_end);

        ColumnRanges {
            bid_order: bid_order_range,
            sell: sell_trades_range,
            price: price_range,
            buy: buy_trades_range,
            ask_order: ask_order_range,
        }
    }

    fn header_height(bounds_height: f32) -> f32 {
        if bounds_height >= HEADER_MIN_BOUNDS_HEIGHT {
            HEADER_HEIGHT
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
        imbalance: Option<DepthImbalance>,
        spread: Option<&str>,
    ) {
        frame.fill_rectangle(
            Point::new(0.0, 0.0),
            Size::new(width, header_height),
            tokens.header_bg,
        );
        frame.fill_rectangle(
            Point::new(0.0, 0.0),
            Size::new(2.0, header_height),
            tokens.accent,
        );
        frame.fill_rectangle(
            Point::new(0.0, HEADER_DIVIDER_Y - 0.5),
            Size::new(width, 1.0),
            tokens.border_subtle,
        );
        frame.fill_rectangle(
            Point::new(0.0, header_height - 1.0),
            Size::new(width, 1.0),
            tokens.border_subtle,
        );
        let summary_y = HEADER_SUMMARY_Y;
        let label_y = HEADER_COLUMN_LABEL_Y;
        let half = width * 0.5;
        if let Some(imbalance) = imbalance
            && half > 0.0
        {
            let content = imbalance.summary();
            frame.with_clip(
                Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: half,
                    height: header_height,
                },
                |frame| {
                    frame.fill_text(Text {
                        content,
                        position: Point::new(8.0, summary_y),
                        color: tokens.text_secondary,
                        size: HEADER_TEXT_SIZE.into(),
                        font: style::AZERET_MONO,
                        align_x: Alignment::Start.into(),
                        align_y: Alignment::Center.into(),
                        ..Default::default()
                    });
                },
            );
        }
        if let Some(spread) = spread
            && width > half
        {
            frame.with_clip(
                Rectangle {
                    x: half,
                    y: 0.0,
                    width: width - half,
                    height: header_height,
                },
                |frame| {
                    frame.fill_text(Text {
                        content: spread.to_string(),
                        position: Point::new(width - 8.0, summary_y),
                        color: tokens.highlight,
                        size: HEADER_TEXT_SIZE.into(),
                        font: style::AZERET_MONO,
                        align_x: Alignment::End.into(),
                        align_y: Alignment::Center.into(),
                        ..Default::default()
                    });
                },
            );
        }
        let column_label = |frame: &mut iced::widget::canvas::Frame,
                            content: &str,
                            x: f32,
                            align: Alignment,
                            range: (f32, f32)| {
            if range.1 <= range.0 {
                return;
            }
            frame.with_clip(
                Rectangle {
                    x: range.0,
                    y: 0.0,
                    width: range.1 - range.0,
                    height: header_height,
                },
                |frame| {
                    frame.fill_text(Text {
                        content: content.to_string(),
                        position: Point::new(x, label_y),
                        color: tokens.text_muted,
                        size: HEADER_TEXT_SIZE.into(),
                        font: style::AZERET_MONO,
                        align_x: align.into(),
                        align_y: Alignment::Center.into(),
                        ..Default::default()
                    });
                },
            );
        };
        column_label(
            frame,
            "BID",
            cols.bid_order.0 + 6.0,
            Alignment::Start,
            cols.bid_order,
        );
        column_label(
            frame,
            "PRICE",
            (cols.price.0 + cols.price.1) * 0.5,
            Alignment::Center,
            cols.price,
        );
        column_label(
            frame,
            "ASK",
            cols.ask_order.1 - 6.0,
            Alignment::End,
            cols.ask_order,
        );
    }

    fn draw_row(
        &self,
        frame: &mut iced::widget::canvas::Frame,
        y: f32,
        price: Price,
        order_qty: Qty,
        is_bid: bool,
        side_color: iced::Color,
        text_color: iced::Color,
        max_order_qty: f32,
        trade_buy_qty: Qty,
        trade_sell_qty: Qty,
        max_trade_qty: f32,
        trade_buy_color: iced::Color,
        trade_sell_color: iced::Color,
        cols: &ColumnRanges,
    ) {
        let order_qty_f32 = order_qty.to_f32_lossy();
        let trade_buy_qty_f32 = trade_buy_qty.to_f32_lossy();
        let trade_sell_qty_f32 = trade_sell_qty.to_f32_lossy();

        if is_bid {
            Self::fill_bar(
                frame,
                cols.bid_order,
                y,
                ROW_HEIGHT,
                order_qty_f32,
                max_order_qty,
                side_color,
                true,
                DEPTH_BAR_ALPHA,
            );
            let qty_txt = self.format_quantity(order_qty);
            let x_text = cols.bid_order.0 + 6.0;
            Self::draw_cell_text(frame, &qty_txt, x_text, y, text_color, Alignment::Start);
        } else {
            Self::fill_bar(
                frame,
                cols.ask_order,
                y,
                ROW_HEIGHT,
                order_qty_f32,
                max_order_qty,
                side_color,
                false,
                DEPTH_BAR_ALPHA,
            );
            let qty_txt = self.format_quantity(order_qty);
            let x_text = cols.ask_order.1 - 6.0;
            Self::draw_cell_text(frame, &qty_txt, x_text, y, text_color, Alignment::End);
        }

        if cols.sell.1 > cols.sell.0 {
            // Sell trades (right-to-left)
            Self::fill_bar(
                frame,
                cols.sell,
                y,
                ROW_HEIGHT,
                trade_sell_qty_f32,
                max_trade_qty,
                trade_sell_color,
                false,
                TRADE_BAR_ALPHA,
            );
            let sell_txt = if trade_sell_qty_f32 > 0.0 {
                self.format_quantity(trade_sell_qty)
            } else {
                "".into()
            };
            Self::draw_cell_text(
                frame,
                &sell_txt,
                cols.sell.1 - 6.0,
                y,
                text_color,
                Alignment::End,
            );
        }

        if cols.buy.1 > cols.buy.0 {
            // Buy trades (left-to-right)
            Self::fill_bar(
                frame,
                cols.buy,
                y,
                ROW_HEIGHT,
                trade_buy_qty_f32,
                max_trade_qty,
                trade_buy_color,
                true,
                TRADE_BAR_ALPHA,
            );
            let buy_txt = if trade_buy_qty_f32 > 0.0 {
                self.format_quantity(trade_buy_qty)
            } else {
                "".into()
            };
            Self::draw_cell_text(
                frame,
                &buy_txt,
                cols.buy.0 + 6.0,
                y,
                text_color,
                Alignment::Start,
            );
        }

        // Price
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

    fn fill_bar(
        frame: &mut iced::widget::canvas::Frame,
        (x_start, x_end): (f32, f32),
        y: f32,
        height: f32,
        value: f32,
        scale_value_max: f32,
        color: iced::Color,
        from_left: bool,
        alpha: f32,
    ) {
        if scale_value_max <= 0.0 || value <= 0.0 {
            return;
        }
        let col_width = x_end - x_start;

        let mut bar_width = (value / scale_value_max) * col_width.max(1.0);
        bar_width = bar_width.min(col_width);
        let bar_x = if from_left {
            x_start
        } else {
            x_end - bar_width
        };

        frame.fill_rectangle(
            Point::new(bar_x, y),
            Size::new(bar_width, height),
            iced::Color { a: alpha, ..color },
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

        let header_height = Self::header_height(bounds.height);
        let plot_height = (bounds.height - header_height).max(0.0);
        let mid_screen_y = header_height + plot_height * 0.5;
        let scroll = self.scroll_px;

        let y0 = mid_screen_y + PriceGrid::top_y(0) - scroll;
        let idx_top = ((header_height - y0) / ROW_HEIGHT).floor() as i32;

        let rows_needed = (plot_height / ROW_HEIGHT).ceil() as i32 + 1;
        let idx_bottom = idx_top + rows_needed;

        for idx in idx_top..=idx_bottom {
            if idx == 0 {
                let top_y_screen = mid_screen_y + PriceGrid::top_y(0) - scroll;
                if top_y_screen < bounds.height && top_y_screen + ROW_HEIGHT > header_height {
                    let row = if self.config.show_spread
                        && self.ticker_info.exchange().is_depth_client_aggr()
                    {
                        DomRow::Spread
                    } else {
                        DomRow::CenterDivider
                    };

                    visible.push(VisibleRow {
                        row,
                        y: top_y_screen,
                        buy_t: Qty::default(),
                        sell_t: Qty::default(),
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
            if top_y_screen >= bounds.height || top_y_screen + ROW_HEIGHT <= header_height {
                continue;
            }

            maxima.vis_max_order_qty = maxima.vis_max_order_qty.max(order_qty.to_f32_lossy());
            let (buy_t, sell_t) = self.trade_qty_at(price);
            maxima.vis_max_trade_qty = maxima
                .vis_max_trade_qty
                .max(buy_t.to_f32_lossy().max(sell_t.to_f32_lossy()));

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
                buy_t,
                sell_t,
            });
        }

        visible.sort_by(|a, b| a.y.total_cmp(&b.y));
        (visible, maxima)
    }

    fn price_to_screen_y(&self, price: Price, grid: &PriceGrid, bounds_height: f32) -> Option<f32> {
        let header_height = Self::header_height(bounds_height);
        let mid_screen_y = header_height + (bounds_height - header_height).max(0.0) * 0.5;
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
    fn summary(self) -> String {
        format!("Bid {}% / Ask {}%", self.bid_percent, self.ask_percent)
    }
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

fn format_spread(raw_spread: Option<Price>, min_tick: MinTicksize) -> Option<String> {
    let spread = raw_spread?.round_to_min_tick(min_tick);
    Some(format!("Spread: {}", spread.to_string(min_tick)))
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
        assert_eq!(balanced.summary(), "Bid 50% / Ask 50%");

        let bid_heavy = visible_depth_imbalance(58.0, 42.0).expect("bid-heavy depth");
        assert_eq!((bid_heavy.bid_percent, bid_heavy.ask_percent), (58, 42));
        assert_eq!(bid_heavy.bid_percent + bid_heavy.ask_percent, 100);

        let ask_heavy = visible_depth_imbalance(0.42, 0.58).expect("ask-heavy depth");
        assert_eq!((ask_heavy.bid_percent, ask_heavy.ask_percent), (42, 58));
        assert_eq!(ask_heavy.summary(), "Bid 42% / Ask 58%");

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
        assert_eq!(format_spread(None, min_tick), None);
        assert_eq!(
            format_spread(Some(Price::from_f64(0.50)), min_tick),
            Some("Spread: 0.50".to_string())
        );
        assert_eq!(
            format_spread(Some(Price::from_f64(1.25)), min_tick),
            Some("Spread: 1.25".to_string())
        );
    }
}
