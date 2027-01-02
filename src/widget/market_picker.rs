use crate::screen::dashboard::tickers_table::{IndexedMarketEntry, TickersTable};
use crate::screen::shell::{format_mark_price, format_price_change};
use crate::style::{self, UiTokens};
use crate::widget::mascot::{self, NeriState};
use exchange::{Ticker, TickerInfo, adapter::Venue, options::OptionsUnderlying};
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{Id, Space, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Theme, padding};
use rustc_hash::FxHashSet;
use std::cell::{Ref, RefCell};
use std::rc::Rc;

pub const ROW_HEIGHT: f32 = 52.0;
pub const ROW_GAP: f32 = 4.0;
pub const ROW_STRIDE: f32 = ROW_HEIGHT + ROW_GAP;
pub const ROW_CONTENT_HEIGHT: f32 = 48.0;
pub const OVERSCAN: usize = 4;
pub const MIN_LIST_HEIGHT: f32 = 96.0;

const ROW_GAP_BEFORE_STAR: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarketFilter {
    #[default]
    All,
    Favorites,
    Perpetuals,
    Spot,
}

impl MarketFilter {
    pub const ALL: [MarketFilter; 4] = [
        MarketFilter::All,
        MarketFilter::Favorites,
        MarketFilter::Perpetuals,
        MarketFilter::Spot,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MarketFilter::All => "All",
            MarketFilter::Favorites => "Favorites",
            MarketFilter::Perpetuals => "Perpetuals",
            MarketFilter::Spot => "Spot",
        }
    }

    fn matches(self, entry: &IndexedMarketEntry) -> bool {
        match self {
            MarketFilter::All => true,
            MarketFilter::Favorites => entry.is_favorited,
            MarketFilter::Perpetuals => !entry.is_spot,
            MarketFilter::Spot => entry.is_spot,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FilterKey {
    catalog_revision: u64,
    query_lower: String,
    filter: MarketFilter,
    venue_filter: Option<Venue>,
    underlying_filter: Option<OptionsUnderlying>,
    supported_options_only: bool,
}

#[derive(Debug, Default)]
struct FilterCache {
    key: Option<FilterKey>,
    indices: Vec<usize>,
    cache_rebuilds: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VirtualWindow {
    pub first: usize,
    pub last: usize,
    pub top_space: f32,
    pub bottom_space: f32,
}

#[cfg(test)]
impl VirtualWindow {
    pub fn visible_count(self) -> usize {
        self.last.saturating_sub(self.first)
    }

    pub fn visible_height(self) -> f32 {
        self.visible_count() as f32 * ROW_STRIDE
    }

    pub fn rendered_height(self) -> f32 {
        self.top_space + self.visible_height() + self.bottom_space
    }
}

#[cfg(test)]
pub fn total_virtual_height(total_count: usize) -> f32 {
    total_count as f32 * ROW_STRIDE
}

pub fn virtual_window(scroll_y: f32, viewport_height: f32, total_count: usize) -> VirtualWindow {
    if total_count == 0 {
        return VirtualWindow::default();
    }

    let scroll_y = if scroll_y.is_finite() {
        scroll_y.max(0.0)
    } else {
        0.0
    };
    let viewport_height = if viewport_height.is_finite() {
        viewport_height.max(0.0)
    } else {
        0.0
    };

    let first_visible = (scroll_y / ROW_STRIDE).floor() as usize;
    let last_visible_exclusive = ((scroll_y + viewport_height) / ROW_STRIDE).ceil() as usize;
    let first = first_visible.saturating_sub(OVERSCAN).min(total_count);
    let last = last_visible_exclusive
        .saturating_add(OVERSCAN)
        .min(total_count)
        .max(first);

    VirtualWindow {
        first,
        last,
        top_space: first as f32 * ROW_STRIDE,
        bottom_space: (total_count - last) as f32 * ROW_STRIDE,
    }
}

pub type PickerCallback<'a, T, M> = Rc<dyn Fn(T) -> M + 'a>;

pub struct MarketPickerCallbacks<'a, M> {
    pub on_search: PickerCallback<'a, String, M>,
    pub on_clear_search: M,
    pub on_clear_filters: M,
    pub on_set_filter: PickerCallback<'a, MarketFilter, M>,
    pub on_set_venue: PickerCallback<'a, Option<Venue>, M>,
    pub on_scroll: PickerCallback<'a, scrollable::Viewport, M>,
    pub on_toggle_favorite: PickerCallback<'a, Ticker, M>,
    pub on_select: PickerCallback<'a, TickerInfo, M>,
    pub on_add: Option<PickerCallback<'a, TickerInfo, M>>,
    pub on_remove: Option<PickerCallback<'a, TickerInfo, M>>,
}

pub struct MarketPickerContext {
    pub active_market: Option<TickerInfo>,
    pub selected_tickers: Option<Vec<TickerInfo>>,
    pub base_ticker: Option<TickerInfo>,
    pub mascot_phase: Option<f32>,
    pub highlighted: Option<usize>,
    pub max_list_height: f32,
    pub fill_height: bool,
}

#[derive(Debug)]
pub struct MarketPicker {
    search_query: String,
    query_lower: String,
    filter: MarketFilter,
    venue_filter: Option<Venue>,
    scroll_offset: AbsoluteOffset,
    search_box_id: Id,
    underlying_filter: Option<OptionsUnderlying>,
    supported_options_only: bool,
    cache: RefCell<FilterCache>,
}

impl Default for MarketPicker {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for MarketPicker {
    fn clone(&self) -> Self {
        Self {
            search_query: self.search_query.clone(),
            query_lower: self.query_lower.clone(),
            filter: self.filter,
            venue_filter: self.venue_filter,
            scroll_offset: self.scroll_offset,
            search_box_id: self.search_box_id.clone(),
            underlying_filter: self.underlying_filter,
            supported_options_only: self.supported_options_only,
            cache: RefCell::new(FilterCache::default()),
        }
    }
}

impl PartialEq for MarketPicker {
    fn eq(&self, other: &Self) -> bool {
        self.search_query == other.search_query
            && self.query_lower == other.query_lower
            && self.filter == other.filter
            && self.venue_filter == other.venue_filter
            && self.scroll_offset == other.scroll_offset
            && self.search_box_id == other.search_box_id
            && self.underlying_filter == other.underlying_filter
            && self.supported_options_only == other.supported_options_only
    }
}

impl MarketPicker {
    pub fn new() -> Self {
        Self {
            search_query: String::new(),
            query_lower: String::new(),
            filter: MarketFilter::All,
            venue_filter: None,
            scroll_offset: AbsoluteOffset::default(),
            search_box_id: Id::unique(),
            underlying_filter: None,
            supported_options_only: false,
            cache: RefCell::new(FilterCache::default()),
        }
    }

    pub fn for_supported_options() -> Self {
        let mut picker = Self::new();
        picker.supported_options_only = true;
        picker
    }

    pub fn for_options_underlying(underlying: OptionsUnderlying) -> Self {
        let mut picker = Self::new();
        picker.underlying_filter = Some(underlying);
        picker
    }

    pub fn with_search_id(mut self, id: Id) -> Self {
        self.search_box_id = id;
        self
    }

    pub fn search_box_id(&self) -> Id {
        self.search_box_id.clone()
    }

    #[cfg(test)]
    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    #[cfg(test)]
    pub fn scroll_offset(&self) -> AbsoluteOffset {
        self.scroll_offset
    }

    pub fn set_search_query(&mut self, query: String) {
        if self.search_query != query {
            self.search_query = query;
            self.query_lower = self.search_query.trim().to_ascii_lowercase();
            self.scroll_offset = AbsoluteOffset::default();
        }
    }

    pub fn clear_search(&mut self) {
        if !self.search_query.is_empty() || !self.query_lower.is_empty() {
            self.search_query.clear();
            self.query_lower.clear();
            self.scroll_offset = AbsoluteOffset::default();
        }
    }

    pub fn clear_filters(&mut self) {
        self.search_query.clear();
        self.query_lower.clear();
        self.filter = MarketFilter::All;
        self.venue_filter = None;
        self.scroll_offset = AbsoluteOffset::default();
    }

    pub fn set_filter(&mut self, filter: MarketFilter) {
        if self.filter != filter {
            self.filter = filter;
            self.scroll_offset = AbsoluteOffset::default();
        }
    }

    pub fn set_venue(&mut self, venue: Option<Venue>) {
        if self.venue_filter != venue {
            self.venue_filter = venue;
            self.scroll_offset = AbsoluteOffset::default();
        }
    }

    pub fn handle_scroll(&mut self, viewport: scrollable::Viewport) {
        self.scroll_offset = viewport.absolute_offset();
    }

    #[cfg(test)]
    pub fn set_scroll_offset_y(&mut self, y: f32) {
        self.scroll_offset.y = y;
    }

    #[cfg(test)]
    pub fn cache_rebuilds(&self) -> usize {
        self.cache.borrow().cache_rebuilds
    }

    #[cfg(test)]
    pub fn filtered_indices_snapshot(&self, tickers: &TickersTable) -> Vec<usize> {
        self.filtered_cache(tickers).indices.clone()
    }

    pub fn filtered_len(&self, tickers: &TickersTable) -> usize {
        self.filtered_cache(tickers).indices.len()
    }

    pub fn filtered_ticker_info(
        &self,
        tickers: &TickersTable,
        filtered_index: usize,
    ) -> Option<TickerInfo> {
        let catalog_index = *self.filtered_cache(tickers).indices.get(filtered_index)?;
        tickers
            .indexed_catalog()
            .get(catalog_index)
            .map(|entry| entry.ticker_info)
    }

    fn filtered_cache<'a>(&'a self, tickers: &'a TickersTable) -> Ref<'a, FilterCache> {
        let revision = tickers.catalog_revision();
        let key_matches = {
            let cache = self.cache.borrow();
            cache.key.as_ref().is_some_and(|key| {
                key.catalog_revision == revision
                    && key.query_lower == self.query_lower
                    && key.filter == self.filter
                    && key.venue_filter == self.venue_filter
                    && key.underlying_filter == self.underlying_filter
                    && key.supported_options_only == self.supported_options_only
            })
        };

        if !key_matches {
            let key = FilterKey {
                catalog_revision: revision,
                query_lower: self.query_lower.clone(),
                filter: self.filter,
                venue_filter: self.venue_filter,
                underlying_filter: self.underlying_filter,
                supported_options_only: self.supported_options_only,
            };
            let mut cache = self.cache.borrow_mut();
            rebuild_cache(tickers.indexed_catalog(), &mut cache, key);
        }

        self.cache.borrow()
    }

    pub fn view<'a, M>(
        &'a self,
        tickers: &'a TickersTable,
        callbacks: MarketPickerCallbacks<'a, M>,
        context: MarketPickerContext,
    ) -> Element<'a, M>
    where
        M: Clone + 'a,
    {
        let entries = tickers.indexed_catalog();
        let cache = self.filtered_cache(tickers);
        let total_count = cache.indices.len();

        let on_search = Rc::clone(&callbacks.on_search);
        let search_input = text_input("Search symbol, asset, or exchange...", &self.search_query)
            .id(self.search_box_id.clone())
            .on_input(move |value| (on_search)(value))
            .padding(padding::top(6).bottom(6).left(10).right(10))
            .style(style::controls::text_input)
            .width(Length::Fill);
        let mut search_row = row![search_input].spacing(4).align_y(Alignment::Center);
        if !self.search_query.is_empty() {
            search_row = search_row.push(
                button(style::icon_text(style::Icon::Close, style::sizing::ICON_XS))
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(|theme, status| style::controls::icon_button(theme, status, false))
                    .on_press(callbacks.on_clear_search.clone()),
            );
        }

        let mut tabs = row![].spacing(4).align_y(Alignment::Center);
        for filter in MarketFilter::ALL {
            let selected = self.filter == filter;
            let message = (callbacks.on_set_filter)(filter);
            tabs = tabs.push(
                button(
                    text(filter.label())
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL),
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(move |theme, status| style::controls::chip_button(theme, status, selected))
                .on_press(message),
            );
        }

        let mut venue_row_one = row![].spacing(4).align_y(Alignment::Center);
        let all_message = (callbacks.on_set_venue)(None);
        venue_row_one =
            venue_row_one.push(venue_chip(None, all_message, self.venue_filter.is_none()));
        for venue in [Venue::Binance, Venue::Bybit, Venue::Okex] {
            let selected = self.venue_filter == Some(venue);
            let message = (callbacks.on_set_venue)(Some(venue));
            venue_row_one = venue_row_one.push(venue_chip(Some(venue), message, selected));
        }
        let mut venue_row_two = row![].spacing(4).align_y(Alignment::Center);
        for venue in [Venue::Hyperliquid, Venue::Mexc] {
            let selected = self.venue_filter == Some(venue);
            let message = (callbacks.on_set_venue)(Some(venue));
            venue_row_two = venue_row_two.push(venue_chip(Some(venue), message, selected));
        }
        let venues = column![venue_row_one, venue_row_two].spacing(4);

        let fill_height = context.fill_height;
        let body: Element<'a, M> = if total_count == 0 {
            self.empty_state(
                tickers,
                callbacks.on_clear_filters.clone(),
                context.mascot_phase,
                fill_height,
            )
        } else {
            let max_list_height = context.max_list_height.max(ROW_HEIGHT);
            let total_height = total_count as f32 * ROW_STRIDE;
            let (viewport_height, scroll_height) = if fill_height {
                (max_list_height, Length::Fill)
            } else {
                let list_height = total_height.min(max_list_height).max(ROW_HEIGHT);
                (list_height, Length::Fixed(list_height))
            };
            let window = virtual_window(self.scroll_offset.y, viewport_height, total_count);
            let multi_select = context.selected_tickers.is_some();
            let mut selected_set: FxHashSet<Ticker> = FxHashSet::default();
            if let Some(selected) = context.selected_tickers.as_deref() {
                for info in selected {
                    selected_set.insert(info.ticker);
                }
            }
            if let Some(base) = context.base_ticker {
                selected_set.insert(base.ticker);
            }
            let single_active = if multi_select {
                None
            } else {
                context.active_market.or(context.base_ticker)
            };

            let mut list = column![
                Space::new()
                    .width(Length::Shrink)
                    .height(Length::Fixed(window.top_space))
            ]
            .spacing(0)
            .width(Length::Fill);
            for position in window.first..window.last {
                let Some(&catalog_index) = cache.indices.get(position) else {
                    continue;
                };
                let Some(entry) = entries.get(catalog_index) else {
                    continue;
                };
                list = list.push(market_row(
                    entry,
                    &callbacks,
                    context.highlighted == Some(position),
                    single_active,
                    multi_select,
                    context.base_ticker,
                    &selected_set,
                ));
            }
            list = list.push(
                Space::new()
                    .width(Length::Shrink)
                    .height(Length::Fixed(window.bottom_space)),
            );

            let on_scroll = Rc::clone(&callbacks.on_scroll);
            scrollable::Scrollable::with_direction(
                list,
                scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(6).scroller_width(4),
                ),
            )
            .on_scroll(move |viewport| (on_scroll)(viewport))
            .height(scroll_height)
            .style(style::scroll_bar)
            .into()
        };

        let mut picker = column![search_row, tabs, venues, body]
            .spacing(8)
            .width(Length::Fill);
        if fill_height {
            picker = picker.height(Length::Fill);
        }
        picker.into()
    }

    fn empty_state<'a, M: Clone + 'a>(
        &self,
        tickers: &'a TickersTable,
        clear_message: M,
        mascot_phase: Option<f32>,
        fill_height: bool,
    ) -> Element<'a, M> {
        let catalog = tickers.indexed_catalog();
        let has_any_favorites = catalog.iter().any(|entry| entry.is_favorited);
        let loading = catalog.is_empty() && tickers.is_metadata_loading();
        let no_favorites = matches!(self.filter, MarketFilter::Favorites)
            && self.query_lower.is_empty()
            && !has_any_favorites;

        let (label, show_clear, state) = if loading {
            ("Loading markets...", false, NeriState::Connecting)
        } else if no_favorites {
            ("No favorite markets yet", false, NeriState::Searching)
        } else {
            ("No matching markets", true, NeriState::Searching)
        };

        let phase = if loading { mascot_phase } else { None };
        let mut content = column![
            mascot::neri_animated::<M>(state, 72.0, phase),
            text(label)
                .font(style::UI_FONT_MEDIUM)
                .size(style::text_size::BODY)
                .style(style::secondary_text)
        ]
        .spacing(style::spacing::SM)
        .align_x(Alignment::Center);

        if show_clear {
            content = content.push(
                button(
                    text("Clear filters")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL),
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(style::controls::standard_button)
                .on_press(clear_message),
            );
        }

        container(content)
            .width(Length::Fill)
            .height(if fill_height {
                Length::Fill
            } else {
                Length::Fixed(144.0)
            })
            .padding([style::spacing::LG, style::spacing::MD])
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }
}

fn venue_chip<'a, M: Clone + 'a>(
    venue: Option<Venue>,
    message: M,
    selected: bool,
) -> Element<'a, M> {
    let label = match venue {
        Some(venue) => data::tickers_table::venue_label(venue),
        None => "All",
    };
    let mut content = row![].spacing(4).align_y(Alignment::Center);
    if let Some(venue) = venue {
        content = content.push(style::icon_text(
            style::venue_icon(venue),
            style::sizing::ICON_XS,
        ));
    }
    content = content.push(
        text(label)
            .font(style::UI_FONT_MEDIUM)
            .size(style::text_size::META),
    );
    button(content)
        .padding(padding::top(3).bottom(3).left(6).right(6))
        .style(move |theme, status| style::controls::chip_button(theme, status, selected))
        .on_press(message)
        .into()
}

fn market_row<'a, M: Clone + 'a>(
    entry: &'a IndexedMarketEntry,
    callbacks: &MarketPickerCallbacks<'a, M>,
    is_highlighted: bool,
    single_active: Option<TickerInfo>,
    multi_select: bool,
    base_ticker: Option<TickerInfo>,
    selected_set: &FxHashSet<Ticker>,
) -> Element<'a, M> {
    let info = entry.ticker_info;
    let ticker = info.ticker;
    let is_base = base_ticker.is_some_and(|base| base.ticker == ticker);
    let is_selected = selected_set.contains(&ticker);
    let is_active = if multi_select {
        is_selected
    } else {
        single_active.is_some_and(|active| active.ticker == ticker)
    };
    let is_favorited = entry.is_favorited;
    let market_tag = if entry.is_spot { "SPOT" } else { "PERP" };

    let mut title_row = row![
        text(entry.display_symbol.as_str())
            .font(style::UI_FONT_MEDIUM)
            .size(style::text_size::BODY)
            .style(style::title_text)
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if let Some(asset_name) = entry.asset_name {
        title_row = title_row.push(
            text(asset_name)
                .font(style::UI_FONT)
                .size(style::text_size::SMALL)
                .style(style::secondary_text),
        );
    }
    title_row = title_row.push(
        container(
            text(market_tag)
                .font(style::UI_FONT_SEMIBOLD)
                .size(style::text_size::META)
                .style(style::secondary_text),
        )
        .padding(padding::top(1).bottom(1).left(4).right(4))
        .style(|theme| style::controls::badge(theme, style::controls::BadgeTone::Neutral)),
    );

    let mut detail_row = row![
        style::icon_text(style::venue_icon(entry.venue), style::sizing::ICON_XS)
            .style(style::secondary_text),
        text(entry.venue_label)
            .font(style::UI_FONT_MEDIUM)
            .size(style::text_size::SMALL)
            .style(style::secondary_text),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if let Some(stats) = entry.stats {
        detail_row = detail_row
            .push(
                text(format_mark_price(stats.mark_price, info.min_ticksize))
                    .font(style::AZERET_MONO)
                    .size(style::text_size::SMALL)
                    .style(style::title_text),
            )
            .push(
                text(format_price_change(stats.daily_price_chg))
                    .font(style::AZERET_MONO)
                    .size(style::text_size::SMALL)
                    .style(price_change_text_style(stats.daily_price_chg)),
            );
    }

    let meta = column![title_row, detail_row]
        .spacing(3)
        .width(Length::Fill)
        .align_x(Alignment::Start);

    let mut main_content = row![meta]
        .spacing(8)
        .align_y(Alignment::Center)
        .padding(padding::top(4).bottom(4).left(10).right(4));
    let mut row_press: Option<M> = None;

    if multi_select {
        let (label, tone, press_action) = if is_base {
            ("Selected", style::controls::BadgeTone::Accent, None)
        } else if is_selected {
            (
                "Remove",
                style::controls::BadgeTone::Accent,
                callbacks.on_remove.as_ref().map(|callback| callback(info)),
            )
        } else {
            (
                "Add",
                style::controls::BadgeTone::Neutral,
                callbacks.on_add.as_ref().map(|callback| callback(info)),
            )
        };
        main_content = main_content.push(
            container(
                text(label)
                    .font(style::UI_FONT_SEMIBOLD)
                    .size(style::text_size::META)
                    .style(style::secondary_text),
            )
            .padding(padding::top(2).bottom(2).left(5).right(5))
            .style(move |theme| style::controls::badge(theme, tone)),
        );
        row_press = press_action;
    } else if is_active {
        main_content = main_content.push(
            container(
                style::icon_text(style::Icon::Checkmark, style::sizing::ICON_SM).style(|theme| {
                    iced::widget::text::Style {
                        color: Some(UiTokens::from_theme(theme).accent),
                    }
                }),
            )
            .width(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        );
    } else {
        row_press = Some((callbacks.on_select)(info));
    }

    let mut main_button = button(main_content)
        .width(Length::Fill)
        .height(Length::Fixed(ROW_CONTENT_HEIGHT))
        .padding(0)
        .style(move |theme, status| row_main_button_style(theme, status, is_active));
    if let Some(message) = row_press {
        main_button = main_button.on_press(message);
    }

    let star_icon = if is_favorited {
        style::Icon::StarFilled
    } else {
        style::Icon::Star
    };
    let star_message = (callbacks.on_toggle_favorite)(ticker);
    let star_button = button(
        container(
            style::icon_text(star_icon, style::sizing::ICON_SM).style(move |theme| {
                let tokens = UiTokens::from_theme(theme);
                iced::widget::text::Style {
                    color: Some(if is_favorited {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }),
                }
            }),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(30.0))
    .height(Length::Fixed(30.0))
    .padding(0)
    .style(move |theme, status| style::controls::icon_button(theme, status, is_favorited))
    .on_press(star_message);

    container(
        container(
            row![
                main_button,
                container(star_button)
                    .padding(padding::right(ROW_GAP_BEFORE_STAR))
                    .align_y(Alignment::Center),
            ]
            .height(Length::Fill)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(ROW_HEIGHT))
        .style(move |theme| row_surface_style(theme, is_active, is_highlighted)),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ROW_STRIDE))
    .align_y(Alignment::Start)
    .into()
}

type Rank = (u8, u16, u16);

fn matches_entry_options(
    entry: &IndexedMarketEntry,
    underlying_filter: Option<OptionsUnderlying>,
    supported_options_only: bool,
) -> bool {
    match underlying_filter {
        Some(underlying) => entry.gex_underlying == Some(underlying),
        None => !supported_options_only || entry.gex_underlying.is_some(),
    }
}

fn rebuild_cache(entries: &[IndexedMarketEntry], cache: &mut FilterCache, key: FilterKey) {
    let query_lower = key.query_lower.as_str();
    let query_upper = if query_lower.is_empty() {
        String::new()
    } else {
        query_lower.to_ascii_uppercase()
    };
    let mut ranked: Vec<(usize, Rank)> = Vec::new();

    for (index, entry) in entries.iter().enumerate() {
        if !key.filter.matches(entry) {
            continue;
        }
        if let Some(venue) = key.venue_filter
            && entry.venue != venue
        {
            continue;
        }
        if !matches_entry_options(entry, key.underlying_filter, key.supported_options_only) {
            continue;
        }
        let rank = if query_lower.is_empty() {
            (0, 0, 0)
        } else {
            match indexed_search_rank(entry, query_lower, &query_upper) {
                Some(rank) => rank,
                None => continue,
            }
        };
        ranked.push((index, rank));
    }

    let favorite_first = matches!(key.filter, MarketFilter::All);
    ranked.sort_unstable_by(|&(a_index, a_rank), &(b_index, b_rank)| {
        let a = &entries[a_index];
        let b = &entries[b_index];
        let fav_a = favorite_first && a.is_favorited;
        let fav_b = favorite_first && b.is_favorited;
        fav_b
            .cmp(&fav_a)
            .then_with(|| a_rank.cmp(&b_rank))
            .then_with(|| a.display_symbol.cmp(&b.display_symbol))
            .then_with(|| a.venue_label.cmp(b.venue_label))
            .then_with(|| a.exchange_order.cmp(&b.exchange_order))
    });

    cache.indices.clear();
    cache
        .indices
        .extend(ranked.into_iter().map(|(index, _)| index));
    cache.key = Some(key);
    cache.cache_rebuilds = cache.cache_rebuilds.saturating_add(1);
}

fn indexed_search_rank(
    entry: &IndexedMarketEntry,
    query_lower: &str,
    query_upper: &str,
) -> Option<Rank> {
    if query_lower.is_empty() {
        return Some((0, 0, 0));
    }

    let mut best: Option<Rank> = None;
    let mut consider = |candidate: Option<Rank>| {
        if let Some(candidate) = candidate
            && best.is_none_or(|current| candidate < current)
        {
            best = Some(candidate);
        }
    };

    let is_perp = !entry.is_spot;
    consider(rank_candidate_str(
        &entry.symbol_upper,
        query_upper,
        entry.is_spot,
    ));
    consider(rank_candidate_str(
        &entry.raw_upper,
        query_upper,
        entry.is_spot,
    ));
    if is_perp {
        consider(rank_candidate_suffixed_upper(
            &entry.symbol_upper,
            "P",
            query_upper,
        ));
        consider(rank_candidate_suffixed_upper(
            &entry.raw_upper,
            "P",
            query_upper,
        ));
    }
    if !entry.asset_lower.is_empty() {
        consider(rank_candidate_str(entry.asset_lower, query_lower, true));
    }
    consider(
        rank_candidate_str(entry.venue_lower, query_lower, true)
            .map(|(bucket, pos, len)| (bucket.saturating_add(4), pos, len)),
    );
    consider(
        rank_candidate_str(&entry.exchange_lower, query_lower, true)
            .map(|(bucket, pos, len)| (bucket.saturating_add(4), pos, len)),
    );

    best
}

fn rank_candidate_str(candidate: &str, query: &str, allow_exact: bool) -> Option<Rank> {
    if candidate.is_empty() || query.is_empty() {
        return None;
    }
    let len = candidate.len().min(u16::MAX as usize) as u16;
    if allow_exact && candidate == query {
        Some((0, 0, len))
    } else if candidate.starts_with(query) {
        Some((1, 0, len))
    } else if candidate.ends_with(query) {
        Some((2, 0, len))
    } else {
        candidate
            .find(query)
            .map(|pos| (3, pos.min(u16::MAX as usize) as u16, len))
    }
}

fn rank_candidate_suffixed_upper(base: &str, suffix: &str, query_upper: &str) -> Option<Rank> {
    if base.is_empty() || query_upper.is_empty() {
        return None;
    }
    let total = base.len() + suffix.len();
    let len = total.min(u16::MAX as usize) as u16;
    let base_bytes = base.as_bytes();
    let suffix_bytes = suffix.as_bytes();
    let query_bytes = query_upper.as_bytes();

    if query_bytes.len() == total
        && query_bytes[..base_bytes.len()] == *base_bytes
        && query_bytes[base_bytes.len()..] == *suffix_bytes
    {
        return Some((0, 0, len));
    }
    let starts = if query_bytes.len() <= base_bytes.len() {
        base_bytes.starts_with(query_bytes)
    } else {
        query_bytes.starts_with(base_bytes)
            && suffix_bytes.starts_with(&query_bytes[base_bytes.len()..])
    };
    if starts {
        return Some((1, 0, len));
    }
    let ends = if query_bytes.len() <= suffix_bytes.len() {
        suffix_bytes.ends_with(query_bytes)
    } else {
        let base_part_len = query_bytes.len() - suffix_bytes.len();
        base_part_len <= base_bytes.len()
            && base_bytes.ends_with(&query_bytes[..base_part_len])
            && suffix_bytes == &query_bytes[base_part_len..]
    };
    if ends {
        return Some((2, 0, len));
    }
    find_in_suffixed(base, suffix, query_upper)
        .map(|pos| (3, pos.min(u16::MAX as usize) as u16, len))
}

fn find_in_suffixed(base: &str, suffix: &str, query: &str) -> Option<usize> {
    if let Some(pos) = base.find(query) {
        return Some(pos);
    }
    let base_bytes = base.as_bytes();
    let suffix_bytes = suffix.as_bytes();
    let query_bytes = query.as_bytes();
    if base_bytes.is_empty() || query_bytes.is_empty() {
        return None;
    }
    let min_start = base_bytes
        .len()
        .saturating_sub(query_bytes.len().saturating_sub(1));
    let max_start = base_bytes.len() - 1;
    for start in min_start..=max_start {
        let mut matched = true;
        for (offset, expected) in query_bytes.iter().enumerate() {
            let index = start + offset;
            let byte = if index < base_bytes.len() {
                base_bytes[index]
            } else {
                match suffix_bytes.get(index - base_bytes.len()) {
                    Some(&byte) => byte,
                    None => {
                        matched = false;
                        break;
                    }
                }
            };
            if byte != *expected {
                matched = false;
                break;
            }
        }
        if matched {
            return Some(start);
        }
    }
    None
}

fn price_change_text_style(change: f32) -> impl Fn(&Theme) -> iced::widget::text::Style {
    move |theme| {
        let tokens = UiTokens::from_theme(theme);
        let rounded = (change * 100.0).round() / 100.0;
        let color = if rounded > 0.0 {
            tokens.positive
        } else if rounded < 0.0 {
            tokens.negative
        } else {
            tokens.text_secondary
        };
        iced::widget::text::Style { color: Some(color) }
    }
}

fn row_surface_style(theme: &Theme, is_active: bool, is_highlighted: bool) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    let (background, border_color) = if is_active {
        (
            Some(iced::Background::Color(tokens.accent_subtle)),
            tokens.accent.scale_alpha(0.7),
        )
    } else if is_highlighted {
        (
            Some(iced::Background::Color(tokens.hover_surface)),
            tokens.border_strong,
        )
    } else {
        (None, Color::TRANSPARENT)
    };

    container::Style {
        text_color: Some(tokens.text_primary),
        background,
        border: Border {
            width: 1.0,
            radius: style::radius::MD.into(),
            color: border_color,
        },
        ..Default::default()
    }
}

fn row_main_button_style(theme: &Theme, status: button::Status, is_active: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);
    let background: Option<iced::Background> = if is_active {
        None
    } else {
        match status {
            button::Status::Hovered => Some(iced::Background::Color(tokens.hover_surface)),
            button::Status::Pressed => Some(iced::Background::Color(tokens.control_active_bg)),
            _ => None,
        }
    };

    button::Style {
        text_color: tokens.text_primary,
        background,
        border: Border {
            radius: style::radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}
