use crate::screen::dashboard::tickers_table::{MarketCatalogEntry, TickersTable};
use crate::screen::shell::{format_mark_price, format_market_tag, format_price_change};
use crate::style::{self, UiTokens};
use exchange::{Ticker, TickerInfo, adapter::MarketKind, adapter::Venue};
use iced::widget::{
    button, column, container, responsive, row, scrollable, space, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Theme, Vector, padding};

pub const DROPDOWN_WIDTH: f32 = 420.0;
const MAX_LIST_HEIGHT: f32 = 420.0;
const MIN_LIST_HEIGHT: f32 = 96.0;
const ROW_HEIGHT: f32 = 52.0;
const ROW_CONTENT_HEIGHT: f32 = 48.0;
const FIXED_CHROME_HEIGHT: f32 = 220.0;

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

    fn matches(self, entry: &MarketCatalogEntry) -> bool {
        match self {
            MarketFilter::All => true,
            MarketFilter::Favorites => entry.is_favorited,
            MarketFilter::Perpetuals => {
                !matches!(entry.ticker_info.market_type(), MarketKind::Spot)
            }
            MarketFilter::Spot => matches!(entry.ticker_info.market_type(), MarketKind::Spot),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    Dismiss,
    SearchChanged(String),
    ClearSearch,
    ClearFilters,
    SetFilter(MarketFilter),
    SetVenue(Option<Venue>),
    MoveHighlight(isize),
    ActivateHighlighted,
    Select(TickerInfo),
    ToggleFavorite(Ticker),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Select(TickerInfo),
    ToggleFavorite(Ticker),
}

#[derive(Debug, Default)]
pub struct MarketSwitcher {
    open: bool,
    search_query: String,
    filter: MarketFilter,
    venue_filter: Option<Venue>,
    highlighted: usize,
}

impl MarketSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn dismiss(&mut self) {
        self.open = false;
        self.search_query.clear();
        self.highlighted = 0;
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.open {
            self.dismiss();
            true
        } else {
            false
        }
    }

    pub fn update(&mut self, message: Message, tickers: &TickersTable) -> Option<Action> {
        match message {
            Message::Toggle => {
                if self.open {
                    self.dismiss();
                } else {
                    self.open = true;
                    self.search_query.clear();
                    self.highlighted = 0;
                }
                None
            }
            Message::Dismiss => {
                self.dismiss();
                None
            }
            Message::SearchChanged(query) => {
                self.search_query = query;
                self.highlighted = 0;
                None
            }
            Message::ClearSearch => {
                self.search_query.clear();
                self.highlighted = 0;
                None
            }
            Message::ClearFilters => {
                self.search_query.clear();
                self.filter = MarketFilter::All;
                self.venue_filter = None;
                self.highlighted = 0;
                None
            }
            Message::SetFilter(filter) => {
                self.filter = filter;
                self.highlighted = 0;
                None
            }
            Message::SetVenue(venue) => {
                self.venue_filter = venue;
                self.highlighted = 0;
                None
            }
            Message::MoveHighlight(delta) => {
                let len = self.filtered_entries(tickers).len();
                if len == 0 {
                    self.highlighted = 0;
                    return None;
                }
                let current = self.highlighted.min(len - 1) as isize;
                let next = (current + delta).rem_euclid(len as isize);
                self.highlighted = next as usize;
                None
            }
            Message::ActivateHighlighted => {
                let entries = self.filtered_entries(tickers);
                if entries.is_empty() {
                    return None;
                }
                let index = self.highlighted.min(entries.len() - 1);
                let ticker_info = entries[index].ticker_info;
                self.dismiss();
                Some(Action::Select(ticker_info))
            }
            Message::Select(ticker_info) => {
                self.dismiss();
                Some(Action::Select(ticker_info))
            }
            Message::ToggleFavorite(ticker) => Some(Action::ToggleFavorite(ticker)),
        }
    }

    fn filtered_entries(&self, tickers: &TickersTable) -> Vec<MarketCatalogEntry> {
        let query = self.search_query.trim().to_lowercase();
        let mut ranked: Vec<(MarketCatalogEntry, (u8, u16, u16))> = tickers
            .market_catalog()
            .into_iter()
            .filter(|entry| self.filter.matches(entry))
            .filter(|entry| match self.venue_filter {
                Some(venue) => entry.ticker_info.ticker.exchange.venue() == venue,
                None => true,
            })
            .filter_map(|entry| market_search_rank(&entry, &query).map(|rank| (entry, rank)))
            .collect();

        ranked.sort_by(|(a, rank_a), (b, rank_b)| {
            let favorite_first = matches!(self.filter, MarketFilter::All);
            let fav_a = favorite_first && a.is_favorited;
            let fav_b = favorite_first && b.is_favorited;

            fav_b
                .cmp(&fav_a)
                .then_with(|| rank_a.cmp(rank_b))
                .then_with(|| display_symbol(a).cmp(&display_symbol(b)))
                .then_with(|| venue_label(a).cmp(&venue_label(b)))
                .then_with(|| exchange_order(a).cmp(&exchange_order(b)))
        });

        ranked.into_iter().map(|(entry, _)| entry).collect()
    }

    pub fn view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
    ) -> Element<'a, Message> {
        responsive(move |available| self.panel_view(tickers, active_market, available)).into()
    }

    fn panel_view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
        available: iced::Size,
    ) -> Element<'a, Message> {
        let width = DROPDOWN_WIDTH.min(available.width.max(240.0));
        let max_list_height =
            (available.height - FIXED_CHROME_HEIGHT).clamp(MIN_LIST_HEIGHT, MAX_LIST_HEIGHT);
        let header = row![
            column![
                text("Workspace market")
                    .font(style::UI_FONT_SEMIBOLD)
                    .size(style::text_size::SECTION)
                    .style(style::title_text),
                text("Applies to workspace-following panes")
                    .font(style::UI_FONT)
                    .size(style::text_size::SMALL)
                    .style(style::secondary_text),
            ]
            .spacing(2),
            space::horizontal(),
            button(style::icon_text(style::Icon::Close, style::sizing::ICON_XS,))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(|theme, status| style::controls::icon_button(theme, status, false))
                .on_press(Message::Dismiss),
        ]
        .align_y(Alignment::Center);

        let search_input = text_input("Search symbol, asset, or exchange...", &self.search_query)
            .on_input(Message::SearchChanged)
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
                    .on_press(Message::ClearSearch),
            );
        }

        let mut tabs = row![].spacing(4).align_y(Alignment::Center);
        for filter in MarketFilter::ALL {
            let selected = self.filter == filter;
            tabs = tabs.push(
                button(
                    text(filter.label())
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL),
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(move |theme, status| style::controls::chip_button(theme, status, selected))
                .on_press(Message::SetFilter(filter)),
            );
        }

        let mut venues = row![].spacing(4).align_y(Alignment::Center);
        let all_selected = self.venue_filter.is_none();
        venues = venues.push(
            button(
                text("All")
                    .font(style::UI_FONT_MEDIUM)
                    .size(style::text_size::META),
            )
            .padding(padding::top(3).bottom(3).left(6).right(6))
            .style(move |theme, status| style::controls::chip_button(theme, status, all_selected))
            .on_press(Message::SetVenue(None)),
        );
        for venue in Venue::ALL {
            let selected = self.venue_filter == Some(venue);
            venues = venues.push(
                button(
                    row![
                        style::icon_text(style::venue_icon(venue), style::sizing::ICON_XS),
                        text(venue.to_string())
                            .font(style::UI_FONT_MEDIUM)
                            .size(style::text_size::META),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding(padding::top(3).bottom(3).left(6).right(6))
                .style(move |theme, status| style::controls::chip_button(theme, status, selected))
                .on_press(Message::SetVenue(Some(venue))),
            );
        }

        let entries = self.filtered_entries(tickers);
        let body: Element<'a, Message> = if entries.is_empty() {
            self.empty_state(tickers)
        } else {
            let highlight = self.highlighted.min(entries.len() - 1);
            let rows: Vec<Element<'a, Message>> = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| self.market_row(entry, active_market, index == highlight))
                .collect();
            let content_height =
                entries.len() as f32 * ROW_HEIGHT + entries.len().saturating_sub(1) as f32 * 4.0;
            let list_height = content_height.min(max_list_height).max(ROW_HEIGHT);
            let list = column(rows).spacing(4);

            scrollable::Scrollable::with_direction(
                list,
                scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(6).scroller_width(4),
                ),
            )
            .height(Length::Fixed(list_height))
            .into()
        };

        container(column![header, search_row, tabs, venues, body].spacing(8))
            .width(Length::Fixed(width))
            .padding(12)
            .style(panel_style)
            .into()
    }

    fn empty_state<'a>(&'a self, tickers: &TickersTable) -> Element<'a, Message> {
        let catalog = tickers.market_catalog();
        let has_any_favorites = catalog.iter().any(|entry| entry.is_favorited);
        let loading = catalog.is_empty() && tickers.is_metadata_loading();
        let no_favorites = matches!(self.filter, MarketFilter::Favorites)
            && self.search_query.trim().is_empty()
            && !has_any_favorites;

        let (label, show_clear) = if loading {
            ("Loading markets...", false)
        } else if no_favorites {
            ("No favorite markets yet", false)
        } else {
            ("No matching markets", true)
        };

        let mut content = column![
            text(label)
                .font(style::UI_FONT_MEDIUM)
                .size(style::text_size::BODY)
                .style(style::secondary_text)
        ]
        .spacing(8)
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
                .on_press(Message::ClearFilters),
            );
        }

        container(content)
            .width(Length::Fill)
            .height(Length::Fixed(96.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }

    fn market_row<'a>(
        &'a self,
        entry: &MarketCatalogEntry,
        active_market: Option<TickerInfo>,
        is_highlighted: bool,
    ) -> Element<'a, Message> {
        let info = entry.ticker_info;
        let ticker = info.ticker;
        let venue = ticker.exchange.venue();
        let (symbol, market_kind) = ticker.display_symbol_and_type();
        let market_tag = format_market_tag(market_kind);
        let is_active = is_active_market(entry, active_market);
        let is_favorited = entry.is_favorited;

        let mut title_row = row![
            text(symbol)
                .font(style::UI_FONT_MEDIUM)
                .size(style::text_size::BODY)
                .style(style::title_text)
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(asset_name) = known_asset_name(&ticker) {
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
            style::icon_text(style::venue_icon(venue), style::sizing::ICON_XS)
                .style(style::secondary_text),
            text(venue.to_string())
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
        if is_active {
            main_content = main_content.push(
                container(style::icons::ui_icon_styled(
                    style::icons::UiIcon::Check,
                    style::sizing::ICON_SM,
                    |theme| UiTokens::from_theme(theme).accent,
                ))
                .width(Length::Fixed(18.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            );
        }

        let mut main_button = button(main_content)
            .width(Length::Fill)
            .height(Length::Fixed(ROW_CONTENT_HEIGHT))
            .padding(0)
            .style(move |theme, status| row_main_button_style(theme, status, is_active));
        if !is_active {
            main_button = main_button.on_press(Message::Select(info));
        }

        let star_icon = if is_favorited {
            style::icons::UiIcon::StarFilled
        } else {
            style::icons::UiIcon::Star
        };
        let star_button = button(
            container(style::icons::ui_icon_styled(
                star_icon,
                style::sizing::ICON_SM,
                move |theme| {
                    let tokens = UiTokens::from_theme(theme);
                    if is_favorited {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }
                },
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(30.0))
        .height(Length::Fixed(30.0))
        .padding(0)
        .style(move |theme, status| style::controls::icon_button(theme, status, is_favorited))
        .on_press(Message::ToggleFavorite(ticker));

        container(
            row![
                main_button,
                container(star_button)
                    .padding(padding::right(6))
                    .align_y(Alignment::Center),
            ]
            .height(Length::Fill)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(ROW_HEIGHT))
        .style(move |theme| row_surface_style(theme, is_active, is_highlighted))
        .into()
    }
}

fn is_active_market(entry: &MarketCatalogEntry, active_market: Option<TickerInfo>) -> bool {
    active_market.is_some_and(|active| active.ticker == entry.ticker_info.ticker)
}

fn display_symbol(entry: &MarketCatalogEntry) -> String {
    entry.ticker_info.ticker.display_symbol_and_type().0
}

fn venue_label(entry: &MarketCatalogEntry) -> String {
    entry.ticker_info.ticker.exchange.venue().to_string()
}

fn exchange_order(entry: &MarketCatalogEntry) -> usize {
    exchange::adapter::Exchange::ALL
        .iter()
        .position(|exchange| *exchange == entry.ticker_info.ticker.exchange)
        .unwrap_or(usize::MAX)
}

fn market_search_rank(entry: &MarketCatalogEntry, query_lower: &str) -> Option<(u8, u16, u16)> {
    if query_lower.is_empty() {
        return Some((0, 0, 0));
    }

    let ticker = &entry.ticker_info.ticker;
    let query_upper = query_lower.to_uppercase();
    let mut best: Option<(u8, u16, u16)> = None;
    let mut consider = |candidate: Option<(u8, u16, u16)>| {
        if let Some(candidate) = candidate
            && best.is_none_or(|current| candidate < current)
        {
            best = Some(candidate);
        }
    };

    consider(
        data::tickers_table::calc_search_rank(ticker, &query_upper)
            .map(|rank| (rank.bucket, rank.pos, rank.len)),
    );
    if let Some(asset_name) = known_asset_name(ticker) {
        consider(rank_candidate(
            asset_name.to_lowercase().as_str(),
            query_lower,
        ));
    }
    consider(
        rank_candidate(
            ticker.exchange.venue().to_string().to_lowercase().as_str(),
            query_lower,
        )
        .map(|(bucket, pos, len)| (bucket.saturating_add(4), pos, len)),
    );
    consider(
        rank_candidate(
            ticker.exchange.to_string().to_lowercase().as_str(),
            query_lower,
        )
        .map(|(bucket, pos, len)| (bucket.saturating_add(4), pos, len)),
    );

    best
}

fn rank_candidate(candidate: &str, query: &str) -> Option<(u8, u16, u16)> {
    if candidate.is_empty() {
        return None;
    }
    let len = candidate.len().min(u16::MAX as usize) as u16;
    if candidate == query {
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

fn known_asset_name(ticker: &Ticker) -> Option<&'static str> {
    let (display, _) = ticker.display_symbol_and_type();
    let upper = display.to_ascii_uppercase();
    let trimmed = upper
        .trim_end_matches(|character: char| {
            character.is_ascii_digit() || matches!(character, '.' | '_' | '-' | '/' | ':')
        })
        .trim_end_matches("PERP");
    let mut base = trimmed;
    for suffix in ["USDT", "USDC", "BUSD", "USD"] {
        if let Some(stripped) = base.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            base = stripped;
            break;
        }
    }
    asset_name_for_symbol(base)
}

fn asset_name_for_symbol(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "BTC" => "Bitcoin",
        "ETH" => "Ethereum",
        "SOL" => "Solana",
        "XRP" => "XRP",
        "BNB" => "BNB",
        "ADA" => "Cardano",
        "DOGE" => "Dogecoin",
        "AVAX" => "Avalanche",
        "LINK" => "Chainlink",
        "SUI" => "Sui",
        "ARB" => "Arbitrum",
        "OP" => "Optimism",
        "MATIC" => "Polygon",
        "DOT" => "Polkadot",
        "LTC" => "Litecoin",
        "TRX" => "TRON",
        "TON" => "Toncoin",
        "SHIB" => "Shiba Inu",
        "ATOM" => "Cosmos",
        "NEAR" => "NEAR",
        "APT" => "Aptos",
        "FIL" => "Filecoin",
        "UNI" => "Uniswap",
        "AAVE" => "Aave",
        "INJ" => "Injective",
        "SEI" => "Sei",
        "TIA" => "Celestia",
        "PEPE" => "Pepe",
        "WIF" => "dogwifhat",
        "ENA" => "Ethena",
        "ONDO" => "Ondo",
        "HYPE" => "Hyperliquid",
        _ => return None,
    })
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

fn panel_style(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            Color {
                a: 0.99,
                ..tokens.overlay_bg
            }
            .into(),
        ),
        border: Border {
            width: 1.0,
            radius: style::radius::LG.into(),
            color: tokens.border_strong,
        },
        shadow: Shadow {
            offset: Vector { x: 0.0, y: 8.0 },
            blur_radius: 24.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.55 } else { 0.2 }),
        },
        ..Default::default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::dashboard::tickers_table::{self, TickersTable};
    use data::tickers_table::Settings;
    use data::{MarketMetadata, MetadataSource};
    use exchange::adapter::{AdapterHandles, Exchange};
    use std::collections::HashMap;

    fn info(symbol: &str, exchange: Exchange) -> TickerInfo {
        let ticker = Ticker::new(symbol, exchange);
        TickerInfo::new(ticker, 0.01, 0.001, None)
    }

    fn build_table(infos: &[TickerInfo], favorites: &[Ticker]) -> TickersTable {
        let client = reqwest::Client::new();
        let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        let settings = Settings {
            favorited_tickers: vec![],
            selected_exchanges: vec![],
            ..Settings::default()
        };
        let (mut table, _task) =
            TickersTable::new_with_settings(&settings, handles, MarketMetadata::default());

        let mut by_venue: HashMap<Venue, HashMap<Ticker, Option<TickerInfo>>> = HashMap::new();
        for info in infos {
            by_venue
                .entry(info.ticker.exchange.venue())
                .or_default()
                .insert(info.ticker, Some(*info));
        }
        for (venue, entries) in by_venue {
            table
                .metadata
                .ingest(venue, &entries, MetadataSource::Fresh);
        }
        for ticker in favorites {
            table.update(tickers_table::Message::FavoriteTicker(*ticker));
        }
        table
    }

    #[test]
    fn market_type_and_venue_filters_narrow_results() {
        let btc_spot = info("BTCUSDT", Exchange::BinanceSpot);
        let btc_perp = info("BTCUSDT", Exchange::BinanceLinear);
        let eth_bybit = info("ETHUSDT", Exchange::BybitLinear);
        let sol_spot = info("SOLUSDT", Exchange::BinanceSpot);
        let table = build_table(&[btc_spot, btc_perp, eth_bybit, sol_spot], &[]);
        let mut switcher = MarketSwitcher::new();

        switcher.update(Message::Toggle, &table);
        assert!(switcher.is_open());

        switcher.update(Message::SetFilter(MarketFilter::Perpetuals), &table);
        let perps = switcher.filtered_entries(&table);
        assert_eq!(perps.len(), 2);
        assert!(
            perps
                .iter()
                .all(|entry| !matches!(entry.ticker_info.market_type(), MarketKind::Spot))
        );

        switcher.update(Message::SetFilter(MarketFilter::Spot), &table);
        let spots = switcher.filtered_entries(&table);
        assert_eq!(spots.len(), 2);
        assert!(
            spots
                .iter()
                .all(|entry| matches!(entry.ticker_info.market_type(), MarketKind::Spot))
        );

        switcher.update(Message::SetFilter(MarketFilter::All), &table);
        switcher.update(Message::SetVenue(Some(Venue::Bybit)), &table);
        let bybit = switcher.filtered_entries(&table);
        assert_eq!(bybit.len(), 1);
        assert_eq!(bybit[0].ticker_info.ticker.exchange.venue(), Venue::Bybit);

        switcher.update(Message::SetVenue(None), &table);
        assert_eq!(switcher.filtered_entries(&table).len(), 4);
    }

    #[test]
    fn favorites_filter_and_favorites_first_in_all() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BinanceLinear);
        let table = build_table(&[btc, eth], &[eth.ticker]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let all = switcher.filtered_entries(&table);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].ticker_info.ticker, eth.ticker);
        assert!(all[0].is_favorited);

        switcher.update(Message::SetFilter(MarketFilter::Favorites), &table);
        let favorites = switcher.filtered_entries(&table);
        assert_eq!(favorites.len(), 1);
        assert_eq!(favorites[0].ticker_info.ticker, eth.ticker);
    }

    #[test]
    fn search_matches_symbol_asset_name_and_exchange() {
        let eth = info("ETHUSDT", Exchange::BinanceSpot);
        let btc = info("BTCUSDT", Exchange::BybitLinear);
        let table = build_table(&[eth, btc], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        switcher.update(Message::SearchChanged("ethereum".into()), &table);
        let by_asset = switcher.filtered_entries(&table);
        assert_eq!(by_asset.len(), 1);
        assert_eq!(by_asset[0].ticker_info.ticker, eth.ticker);

        switcher.update(Message::SearchChanged("ethusdt".into()), &table);
        let by_symbol = switcher.filtered_entries(&table);
        assert_eq!(by_symbol.len(), 1);
        assert_eq!(by_symbol[0].ticker_info.ticker, eth.ticker);

        switcher.update(Message::SearchChanged("bybit".into()), &table);
        let by_exchange = switcher.filtered_entries(&table);
        assert_eq!(by_exchange.len(), 1);
        assert_eq!(by_exchange[0].ticker_info.ticker, btc.ticker);

        switcher.update(Message::SearchChanged("nomatch".into()), &table);
        assert!(switcher.filtered_entries(&table).is_empty());
    }

    #[test]
    fn same_symbol_across_exchanges_and_spot_vs_perp_stay_distinct() {
        let spot = info("BTCUSDT", Exchange::BinanceSpot);
        let linear = info("BTCUSDT", Exchange::BinanceLinear);
        let bybit = info("BTCUSDT", Exchange::BybitLinear);
        let table = build_table(&[spot, linear, bybit], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let entries = switcher.filtered_entries(&table);
        assert_eq!(entries.len(), 3);
        for info in [spot, linear, bybit] {
            let entry = entries
                .iter()
                .find(|entry| entry.ticker_info.ticker == info.ticker)
                .expect("each canonical ticker must be present");
            assert!(is_active_market(entry, Some(info)));
        }

        let spot_entry = entries
            .iter()
            .find(|entry| entry.ticker_info.ticker == spot.ticker)
            .expect("spot entry");
        assert!(!is_active_market(spot_entry, Some(linear)));
        assert!(!is_active_market(spot_entry, Some(bybit)));

        switcher.update(Message::SetFilter(MarketFilter::Spot), &table);
        let action = switcher.update(Message::ActivateHighlighted, &table);
        assert!(matches!(
            action,
            Some(Action::Select(selected)) if selected.ticker == spot.ticker
        ));
    }

    #[test]
    fn favorite_toggle_action_keeps_switcher_open_and_does_not_select() {
        let eth = info("ETHUSDT", Exchange::BinanceLinear);
        let mut table = build_table(&[eth], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let action = switcher.update(Message::ToggleFavorite(eth.ticker), &table);
        assert!(matches!(
            action,
            Some(Action::ToggleFavorite(ticker)) if ticker == eth.ticker
        ));
        assert!(switcher.is_open());
        assert!(switcher.search_query.is_empty());

        table.update(tickers_table::Message::FavoriteTicker(eth.ticker));
        let entries = table.market_catalog();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].is_favorited);
        let filtered = switcher.filtered_entries(&table);
        assert_eq!(filtered.len(), 1);
        assert!(filtered[0].is_favorited);
    }

    #[test]
    fn keyboard_moves_highlight_activates_selection_and_escape_dismisses() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BinanceLinear);
        let table = build_table(&[btc, eth], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let entries = switcher.filtered_entries(&table);
        assert_eq!(entries.len(), 2);
        let second = entries[1].ticker_info;

        assert_eq!(switcher.highlighted, 0);
        switcher.update(Message::MoveHighlight(1), &table);
        assert_eq!(switcher.highlighted, 1);
        switcher.update(Message::MoveHighlight(1), &table);
        assert_eq!(switcher.highlighted, 0);
        switcher.update(Message::MoveHighlight(-1), &table);
        assert_eq!(switcher.highlighted, 1);

        let action = switcher.update(Message::ActivateHighlighted, &table);
        assert!(matches!(
            action,
            Some(Action::Select(selected)) if selected.ticker == second.ticker
        ));
        assert!(!switcher.is_open());
        assert_eq!(switcher.highlighted, 0);

        switcher.update(Message::Toggle, &table);
        assert!(switcher.is_open());
        switcher.update(Message::SearchChanged("eth".into()), &table);
        switcher.update(Message::MoveHighlight(1), &table);
        assert!(switcher.handle_escape());
        assert!(!switcher.is_open());
        assert!(switcher.search_query.is_empty());
        assert_eq!(switcher.highlighted, 0);
        assert!(!switcher.handle_escape());
    }
}
