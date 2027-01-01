use exchange::{Ticker, TickerInfo};
use iced::{Element, widget::Id};

use crate::dashboard::tickers_table::TickersTable;
use crate::widget::market_picker::{
    MAX_LIST_HEIGHT, MarketFilter, MarketPicker, MarketPickerCallbacks, MarketPickerContext,
    PickerCallback, ROW_HEIGHT,
};

const PANE_MODAL_CHROME_HEIGHT: f32 = 150.0;

#[derive(Debug, Clone, PartialEq)]
pub enum RowSelection {
    Switch(TickerInfo),
    Add(TickerInfo),
    Remove(TickerInfo),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    RowSelected(RowSelection),
    ToggleFavorite(Ticker),
}

#[derive(Debug)]
pub struct MiniPanel {
    picker: MarketPicker,
}

impl Default for MiniPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for MiniPanel {
    fn clone(&self) -> Self {
        Self {
            picker: self.picker.clone(),
        }
    }
}

impl PartialEq for MiniPanel {
    fn eq(&self, other: &Self) -> bool {
        self.picker == other.picker
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    SearchChanged(String),
    ClearSearch,
    ClearFilters,
    SetFilter(MarketFilter),
    SetVenue(Option<exchange::adapter::Venue>),
    Scrolled(iced::widget::scrollable::Viewport),
    RowSelected(RowSelection),
    ToggleFavorite(Ticker),
}

impl MiniPanel {
    pub fn new() -> Self {
        Self {
            picker: MarketPicker::new(),
        }
    }

    pub fn for_supported_options() -> Self {
        Self {
            picker: MarketPicker::for_supported_options(),
        }
    }

    pub fn for_options_underlying(underlying: exchange::options::OptionsUnderlying) -> Self {
        Self {
            picker: MarketPicker::for_options_underlying(underlying),
        }
    }

    pub fn search_box_id(&self) -> Id {
        self.picker.search_box_id()
    }

    pub fn update(&mut self, message: Message) -> Option<Action> {
        match message {
            Message::SearchChanged(query) => self.picker.set_search_query(query),
            Message::ClearSearch => self.picker.clear_search(),
            Message::ClearFilters => self.picker.clear_filters(),
            Message::SetFilter(filter) => self.picker.set_filter(filter),
            Message::SetVenue(venue) => self.picker.set_venue(venue),
            Message::Scrolled(viewport) => self.picker.handle_scroll(viewport),
            Message::RowSelected(selection) => return Some(Action::RowSelected(selection)),
            Message::ToggleFavorite(ticker) => return Some(Action::ToggleFavorite(ticker)),
        }
        None
    }

    pub fn view<'a>(
        &'a self,
        table: &'a TickersTable,
        selected_tickers: Option<Vec<TickerInfo>>,
        base_ticker: Option<TickerInfo>,
    ) -> Element<'a, Message> {
        iced::widget::responsive(move |bounds| {
            let multi_select = selected_tickers.is_some();
            let max_list_height =
                (bounds.height - PANE_MODAL_CHROME_HEIGHT).clamp(ROW_HEIGHT, MAX_LIST_HEIGHT);
            let on_search: PickerCallback<'a, String, Message> =
                std::rc::Rc::new(Message::SearchChanged);
            let on_set_filter: PickerCallback<'a, MarketFilter, Message> =
                std::rc::Rc::new(Message::SetFilter);
            let on_set_venue: PickerCallback<'a, Option<exchange::adapter::Venue>, Message> =
                std::rc::Rc::new(Message::SetVenue);
            let on_scroll: PickerCallback<'a, iced::widget::scrollable::Viewport, Message> =
                std::rc::Rc::new(Message::Scrolled);
            let on_toggle_favorite: PickerCallback<'a, Ticker, Message> =
                std::rc::Rc::new(Message::ToggleFavorite);
            let on_select: PickerCallback<'a, TickerInfo, Message> =
                std::rc::Rc::new(|info| Message::RowSelected(RowSelection::Switch(info)));
            let on_add: Option<PickerCallback<'a, TickerInfo, Message>> = multi_select.then(|| {
                let callback: PickerCallback<'a, TickerInfo, Message> =
                    std::rc::Rc::new(|info| Message::RowSelected(RowSelection::Add(info)));
                callback
            });
            let on_remove: Option<PickerCallback<'a, TickerInfo, Message>> =
                multi_select.then(|| {
                    let callback: PickerCallback<'a, TickerInfo, Message> =
                        std::rc::Rc::new(|info| Message::RowSelected(RowSelection::Remove(info)));
                    callback
                });
            let callbacks = MarketPickerCallbacks {
                on_search,
                on_clear_search: Message::ClearSearch,
                on_clear_filters: Message::ClearFilters,
                on_set_filter,
                on_set_venue,
                on_scroll,
                on_toggle_favorite,
                on_select,
                on_add,
                on_remove,
            };
            self.picker.view(
                table,
                callbacks,
                MarketPickerContext {
                    active_market: if multi_select { None } else { base_ticker },
                    selected_tickers: selected_tickers.clone(),
                    base_ticker,
                    mascot_phase: None,
                    highlighted: None,
                    max_list_height,
                },
            )
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::dashboard::tickers_table::{Message as TableMessage, TickersTable};
    use data::tickers_table::Settings;
    use data::{MarketMetadata, MetadataSource};
    use exchange::adapter::{AdapterHandles, Exchange, Venue};
    use exchange::options::OptionsUnderlying;
    use std::collections::HashMap;

    fn info(symbol: &str, exchange: Exchange) -> TickerInfo {
        let ticker = Ticker::new(symbol, exchange);
        TickerInfo::new(ticker, 0.01, 0.001, None)
    }

    fn build_table(infos: &[TickerInfo]) -> TickersTable {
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
            table.update(TableMessage::UpdateMetadata(
                venue,
                entries,
                MetadataSource::Fresh,
            ));
        }
        table
    }

    fn visible_tickers(panel: &MiniPanel, table: &TickersTable) -> Vec<Ticker> {
        panel
            .picker
            .filtered_indices_snapshot(table)
            .into_iter()
            .filter_map(|index| {
                table
                    .indexed_catalog()
                    .get(index)
                    .map(|entry| entry.ticker_info.ticker)
            })
            .collect()
    }

    #[test]
    fn mini_panel_single_select_emits_switch_action_and_clones() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let mut panel = MiniPanel::new();
        let cloned = panel.clone();
        assert_eq!(panel, cloned);

        let action = panel.update(Message::RowSelected(RowSelection::Switch(btc)));
        assert!(matches!(
            action,
            Some(Action::RowSelected(RowSelection::Switch(selected))) if selected == btc
        ));
    }

    #[test]
    fn mini_panel_multi_select_emits_add_and_remove_actions() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BybitLinear);
        let mut panel = MiniPanel::new();

        let add = panel.update(Message::RowSelected(RowSelection::Add(eth)));
        assert!(matches!(
            add,
            Some(Action::RowSelected(RowSelection::Add(selected))) if selected == eth
        ));
        let remove = panel.update(Message::RowSelected(RowSelection::Remove(btc)));
        assert!(matches!(
            remove,
            Some(Action::RowSelected(RowSelection::Remove(selected))) if selected == btc
        ));
    }

    #[test]
    fn mini_panel_filters_supported_options_and_underlying() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let eth = info("ETHUSDT", Exchange::BybitLinear);
        let xrp = info("XRPUSDT", Exchange::BinanceLinear);
        let xaut = info("XAUTUSDT", Exchange::BybitLinear);
        let table = build_table(&[btc, eth, xrp, xaut]);

        let all = MiniPanel::new();
        assert_eq!(visible_tickers(&all, &table).len(), 4);

        let supported = MiniPanel::for_supported_options();
        let supported_tickers = visible_tickers(&supported, &table);
        assert_eq!(supported_tickers.len(), 3);
        assert!(supported_tickers.contains(&btc.ticker));
        assert!(supported_tickers.contains(&eth.ticker));
        assert!(supported_tickers.contains(&xaut.ticker));
        assert!(!supported_tickers.contains(&xrp.ticker));

        let gld = MiniPanel::for_options_underlying(OptionsUnderlying::Gld);
        assert_eq!(visible_tickers(&gld, &table), vec![xaut.ticker]);

        let sol = MiniPanel::for_options_underlying(OptionsUnderlying::Sol);
        assert!(visible_tickers(&sol, &table).is_empty());
    }

    #[test]
    fn mini_panel_toggle_favorite_emits_action() {
        let eth = info("ETHUSDT", Exchange::BybitLinear);
        let mut panel = MiniPanel::new();
        let action = panel.update(Message::ToggleFavorite(eth.ticker));
        assert!(matches!(
            action,
            Some(Action::ToggleFavorite(ticker)) if ticker == eth.ticker
        ));
    }

    #[test]
    fn mini_panel_picker_messages_filter_and_reset_scroll() {
        let btc = info("BTCUSDT", Exchange::BinanceSpot);
        let eth = info("ETHUSDT", Exchange::BybitLinear);
        let table = build_table(&[btc, eth]);
        let mut panel = MiniPanel::new();
        panel.update(Message::SetFilter(MarketFilter::Perpetuals));
        assert_eq!(visible_tickers(&panel, &table), vec![eth.ticker]);
        panel.update(Message::SetVenue(Some(Venue::Bybit)));
        assert_eq!(visible_tickers(&panel, &table), vec![eth.ticker]);
        panel.update(Message::SearchChanged("eth".into()));
        panel.update(Message::ClearSearch);
        panel.update(Message::ClearFilters);
        assert_eq!(visible_tickers(&panel, &table).len(), 2);
    }
}
