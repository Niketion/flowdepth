use super::Message;
use crate::style;
use data::config::theme::composite_color;
use data::config::timezone::TimeLabelKind;
pub use data::panel::timeandsales::Config;
use data::panel::timeandsales::{
    HistAgg, HistAggValues, MAX_PAUSED_TRADES, MAX_TRADES, StackedBar, TapeTrade, TickerDisplay,
    TimeFormat, prune_trades,
};
use data::tickers_table::market_suffix;
use exchange::unit::Qty;
use exchange::{TickerInfo, Trade, UnixMs, unit::qty::volume_size_unit};

use iced::widget::canvas::{self, Canvas, Path, Stroke, Text};
use iced::{Alignment, Element, Event, Point, Rectangle, Renderer, Size, Theme, mouse};
use std::cell::Cell;
use std::collections::VecDeque;
use std::time::Instant;

const TEXT_SIZE: iced::Pixels = iced::Pixels(style::text_size::SMALL);
const METRICS_HEIGHT_COMPACT: f32 = 4.0;
const METRICS_HEIGHT_FULL: f32 = 18.0;
const TRADE_ROW_HEIGHT: f32 = 16.0;
const COLUMN_HEADER_HEIGHT: f32 = 22.0;
const COLUMN_HEADER_MIN_BOUNDS_HEIGHT: f32 = 72.0;
const COLUMN_HEADER_TEXT_SIZE: f32 = style::text_size::SMALL;
const COLUMN_PADDING: f32 = 8.0;
const COLUMN_GAP: f32 = 8.0;
const TICKER_LABEL_GAP: f32 = 4.0;
const SIDE_BADGE_WIDTH: f32 = 18.0;
const SIDE_BADGE_HEIGHT: f32 = 14.0;
const SIDE_BADGE_TEXT_SIZE: f32 = 9.5;
const SIDE_HEADER_CHARS: f32 = 4.0;

const CHAR_WIDTH: f32 = TEXT_SIZE.0 * 0.65;
const COLUMN_HEADER_CHAR_WIDTH: f32 = COLUMN_HEADER_TEXT_SIZE * 0.6;
const STACKED_BAR_ALPHA: f32 = 0.24;
const SIZE_BAR_MIN_ALPHA: f32 = 0.08;
const SIZE_BAR_MAX_ALPHA: f32 = 0.14;
const MIN_TEXT_CONTRAST: f32 = 4.5;
const PAUSE_BANNER_TEXT_SIZE: f32 = 10.0;

impl super::Panel for TimeAndSales {
    fn scroll(&mut self, delta: f32) {
        self.scroll_offset -= delta;
        self.clamp_scroll_to_filter();
        self.sync_pause_with_scroll();
        self.invalidate(Some(Instant::now()));
    }

    fn reset_scroll(&mut self) {
        self.scroll_offset = 0.0;
        self.is_paused = false;

        self.resume_buffer();

        self.prune_by_time();

        self.invalidate(Some(Instant::now()));
    }

    fn invalidate(&mut self, now: Option<Instant>) -> Option<super::Action> {
        self.invalidate(now)
    }

    fn is_empty(&self) -> bool {
        self.recent_trades.is_empty() && self.paused_trades_buffer.is_empty()
    }

    fn view<'a>(&'a self, timezone: data::UserTimezone) -> Element<'a, Message> {
        Canvas::new(TimeAndSalesView {
            timezone,
            panel: self,
        })
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .into()
    }
}

pub struct TimeAndSales {
    sources: Vec<TickerInfo>,
    recent_trades: VecDeque<TapeTrade>,
    paused_trades_buffer: VecDeque<TapeTrade>,
    source_cursors: std::collections::HashMap<exchange::Ticker, data::store::LiveTradeCursor>,
    hist_agg: HistAgg,
    is_paused: bool,
    max_filtered_qty: Qty,
    pub config: Config,
    cache: canvas::Cache,
    last_tick: Instant,
    scroll_offset: f32,
    viewport_height: Cell<f32>,
}

impl TimeAndSales {
    fn sync_pause_with_scroll(&mut self) {
        if self.scroll_offset
            > self.stacked_bar_height() + self.current_header_height() + TRADE_ROW_HEIGHT
        {
            self.is_paused = true;
        } else if self.is_paused {
            self.is_paused = false;

            self.resume_buffer();

            self.prune_by_time();
        }
    }

    pub fn new(config: Option<Config>, tickers: &[TickerInfo]) -> Self {
        Self {
            sources: tickers.to_vec(),
            recent_trades: VecDeque::new(),
            paused_trades_buffer: VecDeque::new(),
            source_cursors: std::collections::HashMap::new(),
            hist_agg: HistAgg::default(),
            is_paused: false,
            config: config.unwrap_or_default(),
            max_filtered_qty: Qty::ZERO,
            cache: canvas::Cache::default(),
            last_tick: Instant::now(),
            scroll_offset: 0.0,
            viewport_height: Cell::new(0.0),
        }
    }

    fn multiple_tickers(&self) -> bool {
        self.sources.len() > 1
    }

    /// Pull new live trade batches for every source from the shared store in arrival order.
    pub fn sync_live(&mut self, store: &data::TickerStore) {
        let mut batches = Vec::new();
        for source in self.sources.clone() {
            self.pull_live(store, source, &mut batches);
        }
        batches.sort_unstable_by_key(|&(seq, _, _)| seq);
        for (_, ticker_info, rows) in batches {
            self.insert_buffer(ticker_info, rows);
        }
    }

    /// Pull new batches for an incoming stream using its current subscription metadata.
    pub fn sync_live_for(&mut self, store: &data::TickerStore, ticker_info: TickerInfo) {
        if !self
            .sources
            .iter()
            .any(|source| source.ticker == ticker_info.ticker)
        {
            return;
        }
        let mut batches = Vec::new();
        self.pull_live(store, ticker_info, &mut batches);
        for (_, ticker_info, rows) in batches {
            self.insert_buffer(ticker_info, rows);
        }
    }

    fn pull_live<'a>(
        &mut self,
        store: &'a data::TickerStore,
        ticker_info: TickerInfo,
        batches: &mut Vec<(u64, TickerInfo, &'a [Trade])>,
    ) {
        let cursor = self.source_cursors.entry(ticker_info.ticker).or_default();
        for (seq, rows) in store.live_trades(ticker_info, cursor) {
            batches.push((seq, ticker_info, rows));
        }
    }

    fn insert_buffer(&mut self, ticker_info: TickerInfo, trades_buffer: &[Trade]) {
        let incoming: Vec<_> = trades_buffer
            .iter()
            .map(|trade| TapeTrade::new(ticker_info, *trade, volume_size_unit()))
            .collect();
        if self.is_paused {
            TapeTrade::merge_into(&mut self.paused_trades_buffer, incoming);
            while self.paused_trades_buffer.len() > MAX_PAUSED_TRADES {
                self.paused_trades_buffer.pop_front();
            }
        } else {
            for entry in &incoming {
                let quantity = entry.quantity(self.multiple_tickers());
                self.hist_agg.add(entry.is_sell, quantity);
                if entry.passes_filter(self.config.trade_size_filter) {
                    self.max_filtered_qty = self.max_filtered_qty.max(quantity);
                }
            }
            TapeTrade::merge_into(&mut self.recent_trades, incoming);
            if self.recent_trades.len() > MAX_TRADES {
                let excess = self.recent_trades.len() - MAX_TRADES;
                self.recent_trades.drain(..excess);
                self.rebuild_metrics();
            }
            self.prune_by_time();
        }
        self.prune_paused_by_time();
    }

    fn resume_buffer(&mut self) {
        if self.paused_trades_buffer.is_empty() {
            return;
        }
        let incoming = self.paused_trades_buffer.drain(..).collect();
        TapeTrade::merge_into(&mut self.recent_trades, incoming);
        if self.recent_trades.len() > MAX_TRADES {
            let excess = self.recent_trades.len() - MAX_TRADES;
            self.recent_trades.drain(..excess);
        }
        self.rebuild_metrics();
    }

    fn rebuild_metrics(&mut self) {
        self.hist_agg = HistAgg::default();
        self.max_filtered_qty = Qty::ZERO;
        let mut visible_trades = 0;
        for entry in &self.recent_trades {
            let quantity = entry.quantity(self.multiple_tickers());
            self.hist_agg.add(entry.is_sell, quantity);
            if entry.passes_filter(self.config.trade_size_filter) {
                visible_trades += 1;
                self.max_filtered_qty = self.max_filtered_qty.max(quantity);
            }
        }
        self.clamp_scroll(visible_trades);
        self.cache.clear();
    }

    fn clamp_scroll_to_filter(&mut self) {
        if self.scroll_offset <= 0.0 {
            self.scroll_offset = 0.0;
            return;
        }
        let rows_needed =
            ((self.scroll_offset - self.stacked_bar_height() - self.current_header_height())
                .max(0.0)
                / TRADE_ROW_HEIGHT)
                .ceil() as usize;
        let visible_trades = self
            .recent_trades
            .iter()
            .rev()
            .filter(|entry| entry.passes_filter(self.config.trade_size_filter))
            .take(rows_needed.saturating_add(1))
            .count();
        self.clamp_scroll(visible_trades);
    }

    fn clamp_scroll(&mut self, visible_trades: usize) {
        let height = visible_trades as f32 * TRADE_ROW_HEIGHT
            + self.stacked_bar_height()
            + self.current_header_height();
        self.scroll_offset = self
            .scroll_offset
            .clamp(0.0, (height - TRADE_ROW_HEIGHT).max(0.0));
    }

    pub fn set_sources(&mut self, tickers: &[TickerInfo]) {
        self.sources = tickers.to_vec();
        self.recent_trades.retain(|entry| {
            tickers
                .iter()
                .any(|info| info.ticker == entry.ticker_info().ticker)
        });
        self.paused_trades_buffer.retain(|entry| {
            tickers
                .iter()
                .any(|info| info.ticker == entry.ticker_info().ticker)
        });
        self.rebuild_metrics();
        self.sync_pause_with_scroll();
    }

    pub fn set_config(&mut self, config: Config) {
        let filter_changed = self.config.trade_size_filter != config.trade_size_filter;
        let previous_height = self.stacked_bar_height();
        self.config = config;
        let height_changed = self.stacked_bar_height() != previous_height;
        if filter_changed {
            self.rebuild_metrics();
        } else if height_changed {
            self.clamp_scroll_to_filter();
        }
        if filter_changed || height_changed {
            self.sync_pause_with_scroll();
        }
        self.invalidate(None);
    }

    pub fn last_update(&self) -> Instant {
        self.last_tick
    }

    pub fn invalidate(&mut self, now: Option<Instant>) -> Option<super::Action> {
        if !self.is_paused {
            self.prune_by_time();
        }
        self.prune_paused_by_time();

        self.cache.clear();
        if let Some(now) = now {
            self.last_tick = now;
        }
        None
    }

    fn stacked_bar_height(&self) -> f32 {
        match &self.config.stacked_bar {
            Some(StackedBar::Compact(_)) => METRICS_HEIGHT_COMPACT,
            Some(StackedBar::Full(_)) => METRICS_HEIGHT_FULL,
            None => 0.0,
        }
    }

    fn current_header_height(&self) -> f32 {
        column_header_height(self.viewport_height.get())
    }

    fn pause_overlay_height(&self) -> f32 {
        self.stacked_bar_height().max(METRICS_HEIGHT_COMPACT) + TRADE_ROW_HEIGHT
    }

    fn prune_by_time(&mut self) {
        if prune_trades(
            &mut self.recent_trades,
            self.config.trade_retention,
            UnixMs::now(),
        ) {
            self.rebuild_metrics();
        }
    }

    fn prune_paused_by_time(&mut self) {
        prune_trades(
            &mut self.paused_trades_buffer,
            self.config.trade_retention,
            UnixMs::now(),
        );
    }
}

struct TimeAndSalesView<'a> {
    timezone: data::UserTimezone,
    panel: &'a TimeAndSales,
}

impl canvas::Program<Message> for TimeAndSalesView<'_> {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &iced::Event,
        bounds: iced::Rectangle,
        cursor: iced_core::mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let cursor_position = cursor.position_in(bounds)?;

        match event {
            Event::Mouse(mouse_event) => match mouse_event {
                mouse::Event::ButtonPressed(button) => match button {
                    mouse::Button::Middle => {
                        Some(canvas::Action::publish(Message::ResetScroll).and_capture())
                    }
                    mouse::Button::Left => {
                        let paused_box_height = self.panel.pause_overlay_height();
                        let paused_box = Rectangle {
                            x: 0.0,
                            y: 0.0,
                            width: bounds.width,
                            height: paused_box_height,
                        };

                        if self.panel.is_paused && paused_box.contains(cursor_position) {
                            Some(canvas::Action::publish(Message::ResetScroll).and_capture())
                        } else {
                            None
                        }
                    }
                    _ => None,
                },
                mouse::Event::WheelScrolled { delta } => {
                    let scroll_amount = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => *y * TRADE_ROW_HEIGHT * 3.0,
                        mouse::ScrollDelta::Pixels { y, .. } => *y,
                    };

                    Some(canvas::Action::publish(Message::Scrolled(scroll_amount)).and_capture())
                }
                mouse::Event::CursorMoved { .. } => {
                    if self.panel.is_paused {
                        let now = Some(Instant::now());
                        Some(canvas::Action::publish(Message::Invalidate(now)).and_capture())
                    } else {
                        None
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let tokens = style::UiTokens::from_theme(theme);
        let is_scroll_paused = self.panel.is_paused;
        let stacked_bar_h = self.panel.stacked_bar_height();
        let header_h = column_header_height(bounds.height);
        self.panel.viewport_height.set(bounds.height);
        let quantity_prefix = self.panel.recent_trades.front().map_or("", |entry| {
            entry.quantity_prefix(self.panel.multiple_tickers(), volume_size_unit())
        });

        let content = self.panel.cache.draw(renderer, bounds.size(), |frame| {
            let content_top_y = -self.panel.scroll_offset;
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), tokens.panel_bg);

            if let Some(hist) = &self.panel.config.stacked_bar {
                let ratio_kind = match hist {
                    StackedBar::Compact(r) | StackedBar::Full(r) => *r,
                };

                if let Some(values) = self.panel.hist_agg.values_for(ratio_kind) {
                    let draw_stacked_bar =
                        |frame: &mut canvas::Frame, buy_bar_width: f32, sell_bar_width: f32| {
                            frame.fill_rectangle(
                                Point {
                                    x: 0.0,
                                    y: content_top_y,
                                },
                                Size {
                                    width: buy_bar_width,
                                    height: stacked_bar_h,
                                },
                                tokens.positive.scale_alpha(STACKED_BAR_ALPHA),
                            );

                            frame.fill_rectangle(
                                Point {
                                    x: buy_bar_width,
                                    y: content_top_y,
                                },
                                Size {
                                    width: sell_bar_width,
                                    height: stacked_bar_h,
                                },
                                tokens.negative.scale_alpha(STACKED_BAR_ALPHA),
                            );
                        };

                    let (buy_ratio, buy_text_content, sell_text_content) = match values {
                        HistAggValues::Count { buy, sell } => {
                            let total = buy.saturating_add(sell) as f32;
                            let buy_ratio = if total > 0.0 { buy as f32 / total } else { 0.5 };
                            (buy_ratio, buy.to_string(), sell.to_string())
                        }
                        HistAggValues::Qty { buy, sell } => {
                            let buy_val = buy.to_f32_lossy();
                            let sell_val = sell.to_f32_lossy();
                            let total = buy_val + sell_val;
                            let buy_ratio = if total > 0.0 { buy_val / total } else { 0.5 };

                            let prefix = quantity_prefix;
                            (
                                buy_ratio,
                                format!(
                                    "{prefix}{}",
                                    data::util::abbr_large_numbers(buy_val as f64)
                                ),
                                format!(
                                    "{prefix}{}",
                                    data::util::abbr_large_numbers(sell_val as f64)
                                ),
                            )
                        }
                    };

                    let buy_bar_width = (bounds.width * buy_ratio).round();
                    let sell_bar_width = bounds.width - buy_bar_width;

                    draw_stacked_bar(frame, buy_bar_width, sell_bar_width);

                    frame.fill_rectangle(
                        Point {
                            x: 0.0,
                            y: content_top_y + stacked_bar_h,
                        },
                        Size {
                            width: bounds.width,
                            height: 1.0,
                        },
                        tokens.border_default,
                    );

                    if matches!(hist, StackedBar::Full(_)) {
                        let center_y = content_top_y + (stacked_bar_h / 2.0);
                        let buy_background = composite_color(
                            tokens.positive.scale_alpha(STACKED_BAR_ALPHA),
                            tokens.panel_bg,
                        );
                        let sell_background = composite_color(
                            tokens.negative.scale_alpha(STACKED_BAR_ALPHA),
                            tokens.panel_bg,
                        );
                        let buy_color = style::readable_text_on(
                            buy_background,
                            tokens.text_primary,
                            MIN_TEXT_CONTRAST,
                        );
                        let sell_color = style::readable_text_on(
                            sell_background,
                            tokens.text_primary,
                            MIN_TEXT_CONTRAST,
                        );

                        let buy_text = Text {
                            content: format!("B: {buy_text_content}"),
                            position: Point {
                                x: 8.0,
                                y: center_y,
                            },
                            size: TEXT_SIZE,
                            font: style::AZERET_MONO,
                            color: buy_color,
                            align_x: Alignment::Start.into(),
                            align_y: Alignment::Center.into(),
                            ..Default::default()
                        };
                        frame.fill_text(buy_text);

                        let sell_text = Text {
                            content: format!("S: {sell_text_content}"),
                            position: Point {
                                x: bounds.width - 8.0,
                                y: center_y,
                            },
                            size: TEXT_SIZE,
                            font: style::AZERET_MONO,
                            color: sell_color,
                            align_x: Alignment::End.into(),
                            align_y: Alignment::Center.into(),
                            ..Default::default()
                        };
                        frame.fill_text(sell_text);
                    }
                }
            }

            // Feed
            let row_height = TRADE_ROW_HEIGHT;
            let row_width = bounds.width;
            let source_display = self
                .panel
                .multiple_tickers()
                .then_some(self.panel.config.ticker_display);
            let TradeColumns {
                cells: [time_column, price_column, size_column, side_column],
                source_column,
                time_format,
                text_size,
            } = trade_columns(row_width, source_display, self.panel.config.time_format);
            let show_ticker = source_display == Some(TickerDisplay::IconAndTicker);
            let icon_column = source_column.map(|source_column| {
                (
                    source_column.0,
                    (source_column.0 + TEXT_SIZE.0).min(source_column.1),
                )
            });
            let ticker_column = source_column.map(|source_column| {
                let icon_end = (source_column.0 + TEXT_SIZE.0).min(source_column.1);
                (
                    (icon_end + TICKER_LABEL_GAP).min(source_column.1),
                    source_column.1,
                )
            });
            let draw_cell = |frame: &mut canvas::Frame, value: Text, (left, right): (f32, f32)| {
                if right > left {
                    frame.with_clip(
                        Rectangle {
                            x: left,
                            y: 0.0,
                            width: right - left,
                            height: bounds.height,
                        },
                        |frame| frame.fill_text(value),
                    );
                }
            };

            let header_top = content_top_y + stacked_bar_h;
            if header_h > 0.0 {
                frame.fill_rectangle(
                    Point::new(0.0, header_top),
                    Size::new(bounds.width, header_h),
                    tokens.header_bg,
                );
                frame.fill_rectangle(
                    Point::new(0.0, header_top + header_h - 1.0),
                    Size::new(bounds.width, 1.0),
                    tokens.divider,
                );
                let header_y = header_top + header_h * 0.5;
                let mut draw_header_label =
                    |content: &str, x: f32, align: Alignment, range: (f32, f32)| {
                        if range.1 <= range.0 {
                            return;
                        }
                        frame.with_clip(
                            Rectangle {
                                x: range.0,
                                y: header_top,
                                width: range.1 - range.0,
                                height: header_h,
                            },
                            |frame| {
                                frame.fill_text(Text {
                                    content: content.to_string(),
                                    position: Point::new(x, header_y),
                                    size: COLUMN_HEADER_TEXT_SIZE.into(),
                                    font: style::UI_FONT_MEDIUM,
                                    color: tokens.text_secondary,
                                    align_x: align.into(),
                                    align_y: Alignment::Center.into(),
                                    ..Default::default()
                                });
                            },
                        );
                    };
                draw_header_label("Time", time_column.0, Alignment::Start, time_column);
                draw_header_label("Price", price_column.1, Alignment::End, price_column);
                draw_header_label("Size", size_column.1, Alignment::End, size_column);
                draw_header_label("Side", side_column.1, Alignment::End, side_column);
            }

            let row_scroll_offset = (self.panel.scroll_offset - stacked_bar_h - header_h).max(0.0);
            let start_index = (row_scroll_offset / row_height).floor() as usize;
            let rows_origin_y = content_top_y + stacked_bar_h + header_h;
            let first_row_y = rows_origin_y + start_index as f32 * row_height;
            let visible_rows =
                ((bounds.height - first_row_y).max(0.0) / row_height).ceil() as usize + 2;

            let max_filtered_qty_f32 = self.panel.max_filtered_qty.to_f32_lossy();

            let trades_to_draw = self
                .panel
                .recent_trades
                .iter()
                .filter(|entry| entry.passes_filter(self.panel.config.trade_size_filter))
                .rev()
                .skip(start_index)
                .take(visible_rows + 2);

            let create_text =
                |content: String, position: Point, align_x: Alignment, color: iced::Color| Text {
                    content,
                    position: Point::new(position.x, position.y + row_height / 2.0),
                    size: text_size,
                    font: style::AZERET_MONO,
                    color,
                    align_x: align_x.into(),
                    align_y: Alignment::Center.into(),
                    ..Default::default()
                };

            let badge_font = iced::Font {
                weight: iced::font::Weight::Bold,
                ..style::AZERET_MONO
            };

            for (i, entry) in trades_to_draw.enumerate() {
                let y_position = rows_origin_y + ((start_index + i) as f32 * row_height);

                if y_position + row_height < 0.0 || y_position > bounds.height {
                    continue;
                }

                let side_color = if entry.is_sell {
                    tokens.negative
                } else {
                    tokens.positive
                };
                let quantity = entry.quantity(self.panel.multiple_tickers()).to_f32_lossy();
                let faded = is_scroll_paused
                    && y_position
                        < (stacked_bar_h.max(METRICS_HEIGHT_COMPACT)) + (TRADE_ROW_HEIGHT * 0.8);
                let fade = |color: iced::Color| {
                    if faded { color.scale_alpha(0.1) } else { color }
                };
                let time_color = fade(tokens.text_secondary);
                let price_color = fade(side_color);
                let size_color = fade(tokens.text_primary);

                frame.fill_rectangle(
                    Point::new(0.0, y_position + row_height - 1.0),
                    Size::new(bounds.width, 1.0),
                    fade(tokens.divider.scale_alpha(0.45)),
                );

                if let (Some(icon_column), Some(ticker_column)) = (icon_column, ticker_column) {
                    draw_cell(
                        frame,
                        Text {
                            content: char::from(style::venue_icon(
                                entry.ticker_info().exchange().venue(),
                            ))
                            .to_string(),
                            position: Point {
                                x: (icon_column.0 + icon_column.1) / 2.0,
                                y: y_position + row_height / 2.0,
                            },
                            size: TEXT_SIZE,
                            font: style::ICONS_FONT,
                            color: time_color,
                            align_x: Alignment::Center.into(),
                            align_y: Alignment::Center.into(),
                            ..Default::default()
                        },
                        icon_column,
                    );
                    if show_ticker {
                        let (mut label, market) =
                            entry.ticker_info().ticker.display_symbol_and_type();
                        label.push_str(market_suffix(market));
                        draw_cell(
                            frame,
                            create_text(
                                label,
                                Point {
                                    x: ticker_column.0,
                                    y: y_position,
                                },
                                Alignment::Start,
                                time_color,
                            ),
                            ticker_column,
                        );
                    }
                }

                let size_width = (size_column.1 - size_column.0).max(0.0);
                if quantity > 0.0 && max_filtered_qty_f32 > 0.0 && size_width > 0.0 {
                    let bar_alpha = size_bar_alpha(quantity, max_filtered_qty_f32);
                    let bar_width = ((quantity / max_filtered_qty_f32).clamp(0.0, 1.0)
                        * size_width)
                        .min(size_width);
                    if bar_width > 0.0 {
                        let bar_color = if faded {
                            side_color.scale_alpha(bar_alpha * 0.3)
                        } else {
                            side_color.scale_alpha(bar_alpha)
                        };
                        frame.fill_rectangle(
                            Point::new(size_column.1 - bar_width, y_position + row_height - 3.0),
                            Size::new(bar_width, 2.0),
                            bar_color,
                        );
                    }
                }

                let trade_time = create_text(
                    self.timezone
                        .format_with_kind(
                            entry.time.as_u64() as i64,
                            TimeLabelKind::Custom(time_format.pattern()),
                        )
                        .unwrap_or_default(),
                    Point {
                        x: time_column.0,
                        y: y_position,
                    },
                    Alignment::Start,
                    time_color,
                );
                draw_cell(frame, trade_time, time_column);

                let mut trade_price = create_text(
                    entry.price.to_string(entry.ticker_info().min_ticksize),
                    Point {
                        x: price_column.1,
                        y: y_position,
                    },
                    Alignment::End,
                    price_color,
                );
                fit_number(&mut trade_price, price_column);
                draw_cell(frame, trade_price, price_column);

                let mut trade_qty = create_text(
                    entry.quantity_text(self.panel.multiple_tickers()),
                    Point {
                        x: size_column.1,
                        y: y_position,
                    },
                    Alignment::End,
                    size_color,
                );
                fit_number(&mut trade_qty, size_column);
                draw_cell(frame, trade_qty, size_column);

                let badge_width = SIDE_BADGE_WIDTH.min((side_column.1 - side_column.0).max(0.0));
                if badge_width > 0.0 {
                    let badge_x = side_column.1 - badge_width;
                    let badge_y = y_position + (row_height - SIDE_BADGE_HEIGHT) / 2.0;
                    let (badge_fill, badge_text_color) = if entry.is_sell {
                        (fade(tokens.negative_subtle), fade(tokens.negative))
                    } else {
                        (fade(tokens.positive_subtle), fade(tokens.positive))
                    };
                    let badge_path = Path::rounded_rectangle(
                        Point::new(badge_x, badge_y),
                        Size::new(badge_width, SIDE_BADGE_HEIGHT),
                        3.0.into(),
                    );
                    frame.fill(&badge_path, badge_fill);
                    frame.fill_text(Text {
                        content: side_cue(entry.is_sell).to_string(),
                        position: Point::new(
                            badge_x + badge_width / 2.0,
                            badge_y + SIDE_BADGE_HEIGHT / 2.0,
                        ),
                        size: SIDE_BADGE_TEXT_SIZE.into(),
                        font: badge_font,
                        color: badge_text_color,
                        align_x: Alignment::Center.into(),
                        align_y: Alignment::Center.into(),
                        ..Default::default()
                    });
                }
            }

            if is_scroll_paused {
                let pause_overlay_height = self.panel.pause_overlay_height();
                let pause_overlay_y = 0.0;
                let cursor_position = cursor.position_in(bounds);
                let paused_box = Rectangle {
                    x: 0.0,
                    y: pause_overlay_y,
                    width: frame.width(),
                    height: pause_overlay_height,
                };
                let hovered = cursor_position.is_some_and(|cursor| paused_box.contains(cursor));
                let label = pause_banner_label(self.panel.paused_trades_buffer.len());
                let pill_height = 18.0f32.min(pause_overlay_height);
                let text_width = label.chars().count() as f32 * PAUSE_BANNER_TEXT_SIZE * 0.65;
                let pill_width = (text_width + 20.0).min((frame.width() - 8.0).max(0.0));
                if pill_width > 0.0 {
                    let pill_x = (frame.width() - pill_width) * 0.5;
                    let pill_y = pause_overlay_y + (pause_overlay_height - pill_height) * 0.5;
                    let pill_rect = Rectangle {
                        x: pill_x,
                        y: pill_y,
                        width: pill_width,
                        height: pill_height,
                    };
                    let pill = Path::rectangle(
                        Point::new(pill_x, pill_y),
                        Size::new(pill_width, pill_height),
                    );
                    let fill = if hovered {
                        tokens.overlay_bg
                    } else {
                        tokens.overlay_bg.scale_alpha(0.94)
                    };
                    frame.fill(&pill, fill);
                    frame.stroke(
                        &Path::rectangle(
                            Point::new(pill_x + 0.5, pill_y + 0.5),
                            Size::new((pill_width - 1.0).max(0.0), (pill_height - 1.0).max(0.0)),
                        ),
                        Stroke::default()
                            .with_color(tokens.highlight)
                            .with_width(1.0),
                    );
                    let center_x = pill_x + pill_width * 0.5;
                    let center_y = pill_y + pill_height * 0.5;
                    let text_color = style::readable_text_on(
                        tokens.overlay_bg,
                        tokens.text_primary,
                        MIN_TEXT_CONTRAST,
                    );
                    frame.with_clip(pill_rect, |frame| {
                        frame.fill_text(Text {
                            content: label,
                            position: Point::new(center_x, center_y),
                            size: PAUSE_BANNER_TEXT_SIZE.into(),
                            font: style::AZERET_MONO,
                            color: text_color,
                            align_x: Alignment::Center.into(),
                            align_y: Alignment::Center.into(),
                            ..Default::default()
                        });
                    });
                }
            }
        });

        vec![content]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: iced::Rectangle,
        cursor: iced_core::mouse::Cursor,
    ) -> iced_core::mouse::Interaction {
        if self.panel.is_paused {
            let stacked_bar_h = self.panel.stacked_bar_height();
            let paused_box = Rectangle {
                x: bounds.x,
                y: bounds.y,
                width: bounds.width,
                height: stacked_bar_h.max(METRICS_HEIGHT_COMPACT) + TRADE_ROW_HEIGHT,
            };

            if cursor.is_over(paused_box) {
                return mouse::Interaction::Pointer;
            }
        }

        mouse::Interaction::default()
    }
}

fn fit_number(value: &mut Text, (left, right): (f32, f32)) {
    let width = value.content.chars().count() as f32 * CHAR_WIDTH * (value.size.0 / TEXT_SIZE.0);
    if width > right - left {
        value.size.0 *= (right - left) / width;
    }
}

fn column_header_height(bounds_height: f32) -> f32 {
    if bounds_height >= COLUMN_HEADER_MIN_BOUNDS_HEIGHT {
        COLUMN_HEADER_HEIGHT
    } else {
        0.0
    }
}

fn size_bar_alpha(quantity: f32, max_quantity: f32) -> f32 {
    let ratio = if quantity.is_finite() && max_quantity.is_finite() && max_quantity > 0.0 {
        (quantity / max_quantity).clamp(0.0, 1.0)
    } else {
        0.0
    };
    SIZE_BAR_MIN_ALPHA + (SIZE_BAR_MAX_ALPHA - SIZE_BAR_MIN_ALPHA) * ratio
}

fn side_cue(is_sell: bool) -> &'static str {
    if is_sell { "S" } else { "B" }
}

fn pause_banner_label(queued: usize) -> String {
    if queued > 0 {
        format!("Paused (+{queued} queued)")
    } else {
        "Paused".to_string()
    }
}

struct TradeColumns {
    cells: [(f32, f32); 4],
    source_column: Option<(f32, f32)>,
    time_format: TimeFormat,
    text_size: iced::Pixels,
}

fn trade_columns(
    width: f32,
    source_display: Option<TickerDisplay>,
    time_format: TimeFormat,
) -> TradeColumns {
    let time_chars = |format| match format {
        TimeFormat::MinutesSecondsMillis => 9.0,
        TimeFormat::HoursMinutesSecondsMillis => 12.0,
        TimeFormat::HoursMinutesSeconds => 8.0,
    };

    let has_source = source_display.is_some();
    let ticker_label = source_display == Some(TickerDisplay::IconAndTicker);
    let source_base = if has_source {
        TEXT_SIZE.0 + if ticker_label { TICKER_LABEL_GAP } else { 0.0 }
    } else {
        0.0
    };
    let source_chars = if ticker_label { 6.0 } else { 0.0 };
    let side_width = SIDE_BADGE_WIDTH.max(SIDE_HEADER_CHARS * COLUMN_HEADER_CHAR_WIDTH);
    let left = COLUMN_PADDING.min(width / 2.0);
    let right = (width - COLUMN_PADDING).max(left);
    let column_count = if has_source { 5.0 } else { 4.0 };
    let base_available = (right - left - (column_count - 1.0) * COLUMN_GAP).max(0.0);
    let required = side_width
        + source_base
        + (source_chars + time_chars(time_format) + 12.0 + 9.0) * CHAR_WIDTH;
    let compact = base_available < required;
    let (text_size, time_format) = if compact {
        (iced::Pixels(9.0), TimeFormat::HoursMinutesSeconds)
    } else {
        (TEXT_SIZE, time_format)
    };
    let char_width = CHAR_WIDTH * (text_size.0 / TEXT_SIZE.0);
    let min_gap = if compact { 6.0 } else { COLUMN_GAP };
    let available = (right - left - (column_count - 1.0) * min_gap).max(0.0);

    let side_width = side_width.min(available);
    let price_width = (12.0 * char_width)
        .ceil()
        .min((available - side_width).max(0.0));
    let size_width = (9.0 * char_width)
        .ceil()
        .min((available - side_width - price_width).max(0.0));
    let time_width = (time_chars(time_format) * char_width)
        .ceil()
        .min((available - side_width - price_width - size_width).max(0.0));
    let remaining = (available - side_width - price_width - size_width - time_width).max(0.0);
    let source_width = if has_source {
        let max_source_width = if ticker_label {
            source_base + 16.0 * char_width
        } else {
            source_base
        };
        remaining.min(max_source_width)
    } else {
        0.0
    };

    let total_width = source_width + time_width + price_width + size_width + side_width;
    let gap = ((right - left - total_width) / (column_count - 1.0)).max(min_gap);

    let mut x = left;
    let source_column = if has_source {
        let end = (x + source_width).min(right);
        x = (end + gap).min(right);
        Some((left, end))
    } else {
        None
    };
    let mut columns = [(left, left); 4];
    for (slot, width) in columns
        .iter_mut()
        .zip([time_width, price_width, size_width, side_width])
    {
        let end = (x + width).min(right);
        *slot = (x, end);
        x = (end + gap).min(right);
    }
    TradeColumns {
        cells: columns,
        source_column,
        time_format,
        text_size,
    }
}

#[cfg(test)]
mod column_tests {
    use super::*;

    use data::config::theme::contrast_ratio;
    use exchange::unit::Price;
    use iced::Color;

    fn tape_trade(time: UnixMs, price: f64, qty: f64) -> Trade {
        use exchange::unit::Qty;
        Trade {
            id: None,
            time,
            is_sell: false,
            price: Price::from_f64(price),
            qty: Qty::from_f64(qty),
        }
    }

    #[test]
    fn live_trades_are_pulled_once_from_the_store() {
        use exchange::{Ticker, adapter::Exchange};

        let ticker = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let mut store = data::TickerStore::default();
        let mut panel = TimeAndSales::new(None, &[ticker]);
        let now = UnixMs::now();

        store.push_trades(
            ticker,
            vec![
                tape_trade(now.saturating_sub(2_000), 100.0, 1.0),
                tape_trade(now.saturating_sub(1_000), 101.0, 2.0),
            ]
            .into_boxed_slice(),
        );
        panel.sync_live(&store);
        assert_eq!(panel.recent_trades.len(), 2);
        assert_eq!(
            panel.recent_trades.back().unwrap().price,
            Price::from_f64(101.0)
        );

        panel.sync_live(&store);
        assert_eq!(panel.recent_trades.len(), 2);

        store.push_trades(
            ticker,
            vec![tape_trade(now.saturating_sub(500), 102.0, 3.0)].into_boxed_slice(),
        );
        panel.sync_live(&store);
        assert_eq!(panel.recent_trades.len(), 3);
    }

    #[test]
    fn live_trades_follow_subscription_metadata_key() {
        use exchange::{Ticker, adapter::Exchange};

        let old_ticker = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let current_ticker = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.05,
            0.01,
            None,
        );
        assert_ne!(old_ticker, current_ticker);

        let mut store = data::TickerStore::default();
        let mut panel = TimeAndSales::new(None, &[old_ticker]);
        store.push_trades(
            current_ticker,
            vec![tape_trade(UnixMs::now().saturating_sub(500), 102.0, 3.0)].into_boxed_slice(),
        );
        panel.sync_live_for(&store, current_ticker);

        assert_eq!(panel.recent_trades.len(), 1);
        assert_eq!(
            panel.recent_trades.back().unwrap().ticker_info(),
            current_ticker
        );
    }

    #[test]
    fn narrow_tape_keeps_prices_readable_with_tickers_and_milliseconds_selected() {
        let display = TickerDisplay::IconAndTicker;
        let selected = TimeFormat::HoursMinutesSecondsMillis;
        let narrow = trade_columns(240.0, Some(display), selected);
        let [_, price, size, _] = narrow.cells;
        assert!(price.1 - price.0 >= "105000.00".len() as f32 * CHAR_WIDTH);
        assert!(size.1 - size.0 >= 6.0 * CHAR_WIDTH * (narrow.text_size.0 / TEXT_SIZE.0));
        assert_eq!(narrow.time_format, TimeFormat::HoursMinutesSeconds);
        assert_eq!(
            trade_columns(480.0, Some(display), selected).time_format,
            selected
        );
    }

    #[test]
    fn pause_banner_label_reports_real_buffered_count() {
        assert_eq!(pause_banner_label(0), "Paused");
        assert_eq!(pause_banner_label(1), "Paused (+1 queued)");
        assert_eq!(pause_banner_label(12), "Paused (+12 queued)");
    }

    #[test]
    fn side_cues_are_explicit_and_do_not_depend_on_color() {
        assert_eq!(side_cue(false), "B");
        assert_eq!(side_cue(true), "S");
    }

    #[test]
    fn column_header_reserves_space_only_when_panel_is_tall_enough() {
        assert_eq!(
            column_header_height(COLUMN_HEADER_MIN_BOUNDS_HEIGHT - 0.1),
            0.0
        );
        assert_eq!(
            column_header_height(COLUMN_HEADER_MIN_BOUNDS_HEIGHT),
            COLUMN_HEADER_HEIGHT
        );
        assert_eq!(COLUMN_HEADER_HEIGHT, 22.0);
    }

    #[test]
    fn readable_text_color_maintains_contrast_on_row_backgrounds() {
        let tokens = style::UiTokens::from_theme(&Theme::Dark);
        assert_eq!(
            style::readable_text_on(tokens.panel_bg, tokens.text_primary, 4.5),
            tokens.text_primary
        );
        for background in [
            tokens.panel_bg,
            tokens.positive,
            tokens.negative,
            Color::from_rgb(0.93, 0.94, 0.95),
        ] {
            let chosen = style::readable_text_on(background, tokens.text_primary, 4.5);
            assert!(
                contrast_ratio(chosen, background) >= 4.5,
                "chosen text color must stay readable on the row background"
            );
        }
        assert!((size_bar_alpha(0.0, 10.0) - 0.08).abs() < 1e-6);
        assert!((size_bar_alpha(10.0, 10.0) - 0.14).abs() < 1e-6);
        assert!((size_bar_alpha(5.0, 0.0) - 0.08).abs() < 1e-6);
        for quantity in [0.0, 0.25, 1.0, 4.0, 10.0] {
            let alpha = size_bar_alpha(quantity, 10.0);
            assert!((0.08..=0.14).contains(&alpha));
        }
    }
}
