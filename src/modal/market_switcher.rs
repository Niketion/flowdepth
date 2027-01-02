use crate::screen::dashboard::tickers_table::TickersTable;
use crate::style::motion::MotionContext;
use crate::style::{self, UiTokens};
use crate::widget::market_picker::{
    self, MIN_LIST_HEIGHT, MarketPicker, MarketPickerCallbacks, MarketPickerContext,
};
use crate::widget::mascot::NeriState;
use exchange::{Ticker, TickerInfo, adapter::Venue};
use iced::widget::{button, column, container, responsive, row, scrollable, space, text};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Theme, Vector};
use std::rc::Rc;
use std::time::Instant;

pub use crate::widget::market_picker::MarketFilter;

pub const DROPDOWN_WIDTH: f32 = 420.0;
const FIXED_CHROME_HEIGHT: f32 = 232.0;

fn dropdown_max_list_height(available_height: f32) -> f32 {
    (available_height - FIXED_CHROME_HEIGHT - 16.0).max(MIN_LIST_HEIGHT)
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
    Scrolled(scrollable::Viewport),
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
    picker: MarketPicker,
    highlighted: usize,
    opened_at: Option<Instant>,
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
        self.opened_at = None;
        self.picker.clear_search();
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
                    self.opened_at = Some(Instant::now());
                    self.picker.clear_search();
                    self.highlighted = 0;
                }
                None
            }
            Message::Dismiss => {
                self.dismiss();
                None
            }
            Message::SearchChanged(query) => {
                self.picker.set_search_query(query);
                self.highlighted = 0;
                None
            }
            Message::ClearSearch => {
                self.picker.clear_search();
                self.highlighted = 0;
                None
            }
            Message::ClearFilters => {
                self.picker.clear_filters();
                self.highlighted = 0;
                None
            }
            Message::SetFilter(filter) => {
                self.picker.set_filter(filter);
                self.highlighted = 0;
                None
            }
            Message::SetVenue(venue) => {
                self.picker.set_venue(venue);
                self.highlighted = 0;
                None
            }
            Message::Scrolled(viewport) => {
                self.picker.handle_scroll(viewport);
                None
            }
            Message::MoveHighlight(delta) => {
                let len = self.picker.filtered_len(tickers);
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
                let len = self.picker.filtered_len(tickers);
                if len == 0 {
                    return None;
                }
                let index = self.highlighted.min(len - 1);
                let ticker_info = self.picker.filtered_ticker_info(tickers, index)?;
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

    #[cfg(test)]
    pub fn view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
    ) -> Element<'a, Message> {
        self.view_inner(tickers, active_market, None)
    }

    pub fn view_with_motion<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        self.view_inner(tickers, active_market, Some(motion))
    }

    fn view_inner<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
        motion: Option<MotionContext>,
    ) -> Element<'a, Message> {
        responsive(move |available| self.panel_view(tickers, active_market, available, motion))
            .into()
    }

    fn panel_view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        active_market: Option<TickerInfo>,
        available: iced::Size,
        motion: Option<MotionContext>,
    ) -> Element<'a, Message> {
        let width = DROPDOWN_WIDTH.min(available.width.max(240.0));
        let max_list_height = dropdown_max_list_height(available.height);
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
            button(style::icon_text(style::Icon::Close, style::sizing::ICON_XS))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(|theme, status| style::controls::icon_button(theme, status, false))
                .on_press(Message::Dismiss),
        ]
        .align_y(Alignment::Center);

        let on_search: market_picker::PickerCallback<'a, String, Message> =
            Rc::new(Message::SearchChanged);
        let on_set_filter: market_picker::PickerCallback<'a, MarketFilter, Message> =
            Rc::new(Message::SetFilter);
        let on_set_venue: market_picker::PickerCallback<'a, Option<Venue>, Message> =
            Rc::new(Message::SetVenue);
        let on_scroll: market_picker::PickerCallback<'a, scrollable::Viewport, Message> =
            Rc::new(Message::Scrolled);
        let on_toggle_favorite: market_picker::PickerCallback<'a, Ticker, Message> =
            Rc::new(Message::ToggleFavorite);
        let on_select: market_picker::PickerCallback<'a, TickerInfo, Message> =
            Rc::new(Message::Select);
        let callbacks = MarketPickerCallbacks {
            on_search,
            on_clear_search: Message::ClearSearch,
            on_clear_filters: Message::ClearFilters,
            on_set_filter,
            on_set_venue,
            on_scroll,
            on_toggle_favorite,
            on_select,
            on_add: None,
            on_remove: None,
        };
        let mascot_phase = motion.and_then(|motion| {
            let started_at = self.opened_at.unwrap_or(motion.now);
            motion.mascot_phase(NeriState::Connecting, true, true, started_at)
        });
        let picker_view = self.picker.view(
            tickers,
            callbacks,
            MarketPickerContext {
                active_market,
                selected_tickers: None,
                base_ticker: None,
                mascot_phase,
                highlighted: Some(self.highlighted),
                max_list_height,
                fill_height: false,
            },
        );

        container(column![header, picker_view].spacing(8))
            .width(Length::Fixed(width))
            .padding(12)
            .style(panel_style)
            .into()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::dashboard::tickers_table::{self, TickersTable};
    use crate::widget::market_picker::{ROW_STRIDE, total_virtual_height, virtual_window};
    use data::tickers_table::Settings;
    use data::{MarketMetadata, MetadataSource};
    use exchange::adapter::{AdapterHandles, Exchange};
    use exchange::{Ticker, TickerInfo};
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
            table.update(tickers_table::Message::UpdateMetadata(
                venue,
                entries,
                MetadataSource::Fresh,
            ));
        }
        for ticker in favorites {
            table.update(tickers_table::Message::FavoriteTicker(*ticker));
        }
        table
    }

    fn synthetic_table(count: usize) -> TickersTable {
        let infos: Vec<TickerInfo> = (0..count)
            .map(|index| info(&format!("SYM{index}USDT"), Exchange::BinanceLinear))
            .collect();
        build_table(&infos, &[])
    }

    fn filtered_infos(switcher: &MarketSwitcher, table: &TickersTable) -> Vec<TickerInfo> {
        switcher
            .picker
            .filtered_indices_snapshot(table)
            .into_iter()
            .filter_map(|index| {
                table
                    .indexed_catalog()
                    .get(index)
                    .map(|entry| entry.ticker_info)
            })
            .collect()
    }

    #[test]
    fn market_type_and_venue_filters_narrow_results() {
        use exchange::adapter::MarketKind;

        let btc_spot = info("BTCUSDT", Exchange::BinanceSpot);
        let btc_perp = info("BTCUSDT", Exchange::BinanceLinear);
        let eth_bybit = info("ETHUSDT", Exchange::BybitLinear);
        let sol_spot = info("SOLUSDT", Exchange::BinanceSpot);
        let table = build_table(&[btc_spot, btc_perp, eth_bybit, sol_spot], &[]);
        let mut switcher = MarketSwitcher::new();

        switcher.update(Message::Toggle, &table);
        assert!(switcher.is_open());

        switcher.update(Message::SetFilter(MarketFilter::Perpetuals), &table);
        let perps = filtered_infos(&switcher, &table);
        assert_eq!(perps.len(), 2);
        assert!(
            perps
                .iter()
                .all(|entry| !matches!(entry.market_type(), MarketKind::Spot))
        );

        switcher.update(Message::SetFilter(MarketFilter::Spot), &table);
        let spots = filtered_infos(&switcher, &table);
        assert_eq!(spots.len(), 2);
        assert!(
            spots
                .iter()
                .all(|entry| matches!(entry.market_type(), MarketKind::Spot))
        );

        switcher.update(Message::SetFilter(MarketFilter::All), &table);
        switcher.update(Message::SetVenue(Some(Venue::Bybit)), &table);
        let bybit = filtered_infos(&switcher, &table);
        assert_eq!(bybit.len(), 1);
        assert_eq!(bybit[0].ticker.exchange.venue(), Venue::Bybit);

        switcher.update(Message::SetVenue(None), &table);
        assert_eq!(filtered_infos(&switcher, &table).len(), 4);
    }

    #[test]
    fn favorites_filter_and_favorites_first_in_all() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BinanceLinear);
        let table = build_table(&[btc, eth], &[eth.ticker]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let all = filtered_infos(&switcher, &table);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].ticker, eth.ticker);
        let eth_entry = table
            .indexed_catalog()
            .iter()
            .find(|entry| entry.ticker_info.ticker == eth.ticker)
            .expect("eth entry");
        assert!(eth_entry.is_favorited);

        switcher.update(Message::SetFilter(MarketFilter::Favorites), &table);
        let favorites = filtered_infos(&switcher, &table);
        assert_eq!(favorites.len(), 1);
        assert_eq!(favorites[0].ticker, eth.ticker);
    }

    #[test]
    fn search_matches_symbol_asset_name_and_exchange() {
        let eth = info("ETHUSDT", Exchange::BinanceSpot);
        let btc = info("BTCUSDT", Exchange::BybitLinear);
        let table = build_table(&[eth, btc], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        switcher.update(Message::SearchChanged("ethereum".into()), &table);
        let by_asset = filtered_infos(&switcher, &table);
        assert_eq!(by_asset.len(), 1);
        assert_eq!(by_asset[0].ticker, eth.ticker);

        switcher.update(Message::SearchChanged("ethusdt".into()), &table);
        let by_symbol = filtered_infos(&switcher, &table);
        assert_eq!(by_symbol.len(), 1);
        assert_eq!(by_symbol[0].ticker, eth.ticker);

        switcher.update(Message::SearchChanged("bybit".into()), &table);
        let by_exchange = filtered_infos(&switcher, &table);
        assert_eq!(by_exchange.len(), 1);
        assert_eq!(by_exchange[0].ticker, btc.ticker);

        switcher.update(Message::SearchChanged("nomatch".into()), &table);
        assert!(filtered_infos(&switcher, &table).is_empty());
    }

    #[test]
    fn same_symbol_across_exchanges_and_spot_vs_perp_stay_distinct() {
        let spot = info("BTCUSDT", Exchange::BinanceSpot);
        let linear = info("BTCUSDT", Exchange::BinanceLinear);
        let bybit = info("BTCUSDT", Exchange::BybitLinear);
        let table = build_table(&[spot, linear, bybit], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let entries = filtered_infos(&switcher, &table);
        assert_eq!(entries.len(), 3);
        for info in [spot, linear, bybit] {
            assert!(
                entries.iter().any(|entry| entry.ticker == info.ticker),
                "each canonical ticker must be present"
            );
        }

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
        assert!(switcher.picker.search_query().is_empty());

        table.update(tickers_table::Message::FavoriteTicker(eth.ticker));
        let entries = table.indexed_catalog();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].is_favorited);
        let filtered = filtered_infos(&switcher, &table);
        assert_eq!(filtered.len(), 1);
    }

    #[test]
    fn keyboard_moves_highlight_activates_selection_and_escape_dismisses() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BinanceLinear);
        let table = build_table(&[btc, eth], &[]);
        let mut switcher = MarketSwitcher::new();
        switcher.update(Message::Toggle, &table);

        let entries = filtered_infos(&switcher, &table);
        assert_eq!(entries.len(), 2);
        let second = entries[1];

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
        assert!(switcher.picker.search_query().is_empty());
        assert_eq!(switcher.highlighted, 0);
        assert!(!switcher.handle_escape());
    }

    #[test]
    fn market_switcher_virtual_window_renders_at_most_22_of_3000_tickers() {
        let table = synthetic_table(3_000);
        assert_eq!(table.indexed_catalog().len(), 3_000);
        let picker = MarketPicker::new();
        assert_eq!(picker.filtered_len(&table), 3_000);

        let viewport = 420.0_f32;
        let total_height = total_virtual_height(3_000);
        let bottom_scroll = (total_height - viewport).max(0.0);
        for scroll_y in [0.0, bottom_scroll / 2.0, bottom_scroll] {
            let window = virtual_window(scroll_y, viewport, 3_000);
            let rendered_rows = window.visible_count();
            assert!(
                rendered_rows <= 22,
                "scroll {scroll_y}: rendered {rendered_rows} rows"
            );
            assert!(rendered_rows >= 8, "scroll {scroll_y}: too few rows");
            assert!(window.first <= window.last);
            assert!(window.last <= 3_000);
            assert!(
                (window.rendered_height() - total_height).abs() < 0.01,
                "scroll {scroll_y}: space math mismatch"
            );
            let visible_height = rendered_rows as f32 * ROW_STRIDE;
            assert!(
                (window.top_space + visible_height + window.bottom_space - total_height).abs()
                    < 0.01
            );
        }
    }

    #[test]
    fn dropdown_list_height_scales_with_viewport_without_premature_cap() {
        assert!(dropdown_max_list_height(720.0) > 420.0);
        assert!(dropdown_max_list_height(1080.0) > dropdown_max_list_height(720.0));
        assert!(dropdown_max_list_height(1440.0) > dropdown_max_list_height(1080.0));
        for viewport in [720.0_f32, 1080.0, 1440.0, 2160.0] {
            let list_height = dropdown_max_list_height(viewport);
            assert!(
                list_height + FIXED_CHROME_HEIGHT <= viewport,
                "dropdown must not overflow {viewport} px"
            );
        }
        assert_eq!(dropdown_max_list_height(200.0), MIN_LIST_HEIGHT);
    }

    #[test]
    fn market_switcher_filter_cache_hits_and_invalidations() {
        let mut table = synthetic_table(3_000);
        let mut picker = MarketPicker::new();

        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(picker.cache_rebuilds(), 1);

        for _ in 0..8 {
            assert_eq!(picker.filtered_len(&table), 3_000);
        }
        picker.set_scroll_offset_y(12_345.0);
        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(
            picker.cache_rebuilds(),
            1,
            "repeated frames and scrolling must hit the cache"
        );

        picker.set_search_query("SYM2999".into());
        assert_eq!(picker.filtered_len(&table), 1);
        assert_eq!(picker.cache_rebuilds(), 2);
        assert_eq!(picker.scroll_offset().y, 0.0);

        picker.set_scroll_offset_y(40.0);
        picker.set_filter(MarketFilter::Favorites);
        assert_eq!(picker.filtered_len(&table), 0);
        assert_eq!(picker.cache_rebuilds(), 3);
        assert_eq!(picker.scroll_offset().y, 0.0);

        picker.set_filter(MarketFilter::All);
        assert_eq!(picker.filtered_len(&table), 1);
        assert_eq!(picker.cache_rebuilds(), 4);

        picker.set_search_query(String::new());
        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(picker.cache_rebuilds(), 5);

        picker.set_scroll_offset_y(500.0);
        picker.set_venue(Some(Venue::Binance));
        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(picker.cache_rebuilds(), 6);
        assert_eq!(picker.scroll_offset().y, 0.0);

        let revision_before = table.catalog_revision();
        table.update(tickers_table::Message::FavoriteTicker(Ticker::new(
            "SYM2999USDT",
            Exchange::BinanceLinear,
        )));
        assert!(table.catalog_revision() > revision_before);
        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(picker.cache_rebuilds(), 7);
        assert_eq!(picker.filtered_len(&table), 3_000);
        assert_eq!(picker.cache_rebuilds(), 7);
    }
}
