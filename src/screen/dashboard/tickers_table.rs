use crate::style::{self, Icon, icon_text};
use crate::widget::market_picker::{
    self, MarketFilter, MarketPicker, MarketPickerCallbacks, MarketPickerContext, PickerCallback,
};
use data::{
    InternalError, MarketMetadata, MetadataSource,
    layout::pane::ContentKind,
    tickers_table::{
        Settings, SortOptions, TickerRowData, compare_ticker_rows_by_sort, known_asset_names,
        venue_label, venue_lower,
    },
};
use exchange::{
    Ticker, TickerInfo, TickerStats,
    adapter::{AdapterHandles, Exchange, MarketKind, Venue},
};
use iced::{
    Alignment, Element, Length, Subscription, Task,
    widget::{button, column, container, row, scrollable, space, text},
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

/// How often to refresh stats while the ticker table is visible (seconds).
const ACTIVE_UPDATE_INTERVAL: u64 = 13;

/// How often to refresh stats while the ticker table is hidden (seconds).
const INACTIVE_UPDATE_INTERVAL: u64 = 300;

/// Wait this long after exchange toggles before firing one merged stats fetch (milliseconds).
const EXCHANGE_TOGGLE_DEBOUNCE_MS: u64 = 1_000;

/// Internal tick for debounce checks and loading-dot animation updates (milliseconds).
const EXCHANGE_TOGGLE_DEBOUNCE_TICK_MS: u64 = 200;

const DRAWER_CHROME_HEIGHT: f32 = 200.0;

fn drawer_max_list_height(available_height: f32) -> f32 {
    (available_height - DRAWER_CHROME_HEIGHT).max(market_picker::MIN_LIST_HEIGHT)
}

fn available_markets(venue: Venue) -> &'static [MarketKind] {
    match venue {
        Venue::Binance | Venue::Bybit | Venue::Okex => &MarketKind::ALL,
        Venue::Hyperliquid => &[MarketKind::Spot, MarketKind::LinearPerps],
        // Skip metadata fetch for Mexc spot as it requires protobuf for websocket
        // TODO: include after protobuf implementation and Mexc spot markets ready to stream
        Venue::Mexc => &[MarketKind::LinearPerps, MarketKind::InversePerps],
    }
}

pub enum Action {
    TickerSelected(TickerInfo, Option<ContentKind>),
    ErrorOccurred(data::InternalError),
    Fetch(Task<Message>),
    FocusWidget(iced::widget::Id),
    MetadataUpdated(Option<Task<Message>>),
}

#[derive(Debug, Clone)]
pub enum Message {
    UpdateSearchQuery(String),
    ClearSearch,
    ClearFilters,
    SetMarketFilter(MarketFilter),
    SetVenueFilter(Option<Venue>),
    TickerSelected(Ticker, Option<ContentKind>),
    FavoriteTicker(Ticker),
    Scrolled(scrollable::Viewport),
    DebounceExchangeFetchTick,
    ToggleTable,
    FetchStats,
    /// Metadata for a venue, tagged with its origin. A fresh network result
    /// is always applied; a cache seed carries the venue's on-disk freshness
    /// stamp and is applied only if nothing newer has landed. A stale seed is
    /// served immediately; the queued background refresh replaces it when it
    /// lands.
    UpdateMetadata(Venue, HashMap<Ticker, Option<TickerInfo>>, MetadataSource),
    UpdateStats(Venue, HashMap<Ticker, TickerStats>),
    MetadataFetchFailed(Venue, data::InternalError),
    StatsFetchFailed(Venue, data::InternalError),
}

/// Pre-indexed market row used by every market picker surface.
#[derive(Debug, Clone)]
pub struct IndexedMarketEntry {
    pub ticker_info: TickerInfo,
    pub stats: Option<TickerStats>,
    pub is_favorited: bool,
    pub display_symbol: String,
    pub symbol_lower: String,
    pub symbol_upper: String,
    pub raw_upper: String,
    pub asset_name: Option<&'static str>,
    pub asset_lower: &'static str,
    pub venue: Venue,
    pub venue_label: &'static str,
    pub venue_lower: &'static str,
    pub exchange_lower: String,
    pub exchange_order: usize,
    pub is_spot: bool,
    pub gex_underlying: Option<exchange::options::OptionsUnderlying>,
}

pub struct TickersTable {
    pub metadata: MarketMetadata,
    ticker_rows: Vec<TickerRowData>,
    pub favorited_tickers: FxHashSet<Ticker>,
    indexed_catalog: Vec<IndexedMarketEntry>,
    catalog_revision: u64,
    picker: MarketPicker,
    pub is_shown: bool,
    unavailable_exchanges: FxHashSet<Venue>,
    selected_exchanges: FxHashSet<Venue>,
    selected_markets: FxHashSet<MarketKind>,
    selected_sort_option: SortOptions,
    show_favorites: bool,
    row_index: FxHashMap<Ticker, usize>,
    stats_fetch_state: StatsFetchState,
    handles: AdapterHandles,
}

impl TickersTable {
    pub fn new(handles: AdapterHandles, metadata: MarketMetadata) -> (Self, Task<Message>) {
        Self::new_with_settings(&Settings::default(), handles, metadata)
    }

    pub fn new_with_settings(
        settings: &Settings,
        handles: AdapterHandles,
        mut metadata: MarketMetadata,
    ) -> (Self, Task<Message>) {
        let selected_exchanges = settings.selected_exchanges.to_vec();
        let selected_exchanges_set: FxHashSet<Venue> =
            settings.selected_exchanges.iter().cloned().collect();
        let selected_markets_set: FxHashSet<MarketKind> =
            settings.selected_markets.iter().cloned().collect();

        let fetch_metadata = selected_exchanges
            .iter()
            .map(|venue: &Venue| {
                metadata.begin_fetch(*venue);
                fetch_metadata_task_with_cache(&handles, &metadata, *venue)
            })
            .collect::<Vec<_>>();

        let mut picker =
            MarketPicker::new().with_search_id(iced::widget::Id::new("full_ticker_search_box"));
        if settings.show_favorites {
            picker.set_filter(MarketFilter::Favorites);
        } else if selected_markets_set.len() == 1
            && selected_markets_set.contains(&MarketKind::Spot)
        {
            picker.set_filter(MarketFilter::Spot);
        } else if !selected_markets_set.contains(&MarketKind::Spot) {
            picker.set_filter(MarketFilter::Perpetuals);
        }
        if selected_exchanges_set.len() == 1
            && let Some(venue) = selected_exchanges_set.iter().next().copied()
        {
            picker.set_venue(Some(venue));
        }

        (
            Self {
                metadata,
                ticker_rows: Vec::new(),
                favorited_tickers: settings.favorited_tickers.iter().cloned().collect(),
                indexed_catalog: Vec::new(),
                catalog_revision: 0,
                picker,
                selected_sort_option: settings.selected_sort_option,
                is_shown: false,
                unavailable_exchanges: FxHashSet::default(),
                selected_exchanges: selected_exchanges_set,
                selected_markets: selected_markets_set,
                show_favorites: settings.show_favorites,
                row_index: FxHashMap::default(),
                stats_fetch_state: StatsFetchState::default(),
                handles,
            },
            Task::batch(fetch_metadata),
        )
    }

    pub fn settings(&self) -> Settings {
        Settings {
            favorited_tickers: self.favorited_tickers.iter().copied().collect(),
            show_favorites: self.show_favorites,
            selected_sort_option: self.selected_sort_option,
            selected_exchanges: self.selected_exchanges.iter().cloned().collect(),
            selected_markets: self.selected_markets.iter().cloned().collect(),
        }
    }

    /// Returns the cached ticker stats for `ticker` when the table has real
    /// data for it. Returns `None` when stats have not been fetched yet.
    pub fn ticker_stats(&self, ticker: &Ticker) -> Option<TickerStats> {
        let indexed = self
            .row_index
            .get(ticker)
            .and_then(|&index| self.ticker_rows.get(index))
            .filter(|row| row.ticker == *ticker);
        indexed
            .or_else(|| self.ticker_rows.iter().find(|row| row.ticker == *ticker))
            .map(|row| row.stats)
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision
    }

    pub fn indexed_catalog(&self) -> &[IndexedMarketEntry] {
        &self.indexed_catalog
    }

    pub fn view(&self, available: iced::Size) -> Element<'_, Message> {
        let header = row![
            text("Markets")
                .font(style::UI_FONT_SEMIBOLD)
                .size(style::text_size::SECTION)
                .style(style::title_text),
            space::horizontal(),
            button(icon_text(Icon::Close, style::sizing::ICON_XS))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(|theme, status| style::controls::icon_button(theme, status, false))
                .on_press(Message::ToggleTable),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill);

        let on_search: PickerCallback<'_, String, Message> = Rc::new(Message::UpdateSearchQuery);
        let on_set_filter: PickerCallback<'_, MarketFilter, Message> =
            Rc::new(Message::SetMarketFilter);
        let on_set_venue: PickerCallback<'_, Option<Venue>, Message> =
            Rc::new(Message::SetVenueFilter);
        let on_scroll: PickerCallback<'_, scrollable::Viewport, Message> =
            Rc::new(Message::Scrolled);
        let on_toggle_favorite: PickerCallback<'_, Ticker, Message> =
            Rc::new(Message::FavoriteTicker);
        let on_select: PickerCallback<'_, TickerInfo, Message> =
            Rc::new(|info| Message::TickerSelected(info.ticker, None));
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
        let max_list_height = drawer_max_list_height(available.height);
        let picker_view = self.picker.view(
            self,
            callbacks,
            MarketPickerContext {
                active_market: None,
                selected_tickers: None,
                base_ticker: None,
                mascot_phase: None,
                highlighted: None,
                max_list_height,
                fill_height: true,
            },
        );

        container(column![header, picker_view].spacing(8).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(10)
            .into()
    }

    pub fn update(&mut self, message: Message) -> Option<Action> {
        match message {
            Message::UpdateSearchQuery(query) => {
                self.picker.set_search_query(query);
            }
            Message::ClearSearch => {
                self.picker.clear_search();
            }
            Message::ClearFilters => {
                self.picker.clear_filters();
                self.show_favorites = false;
                self.selected_markets = MarketKind::ALL.into_iter().collect();
                return self.apply_venue_filter(None);
            }
            Message::SetMarketFilter(filter) => {
                self.apply_market_filter(filter);
            }
            Message::SetVenueFilter(venue) => {
                return self.apply_venue_filter(venue);
            }
            Message::FavoriteTicker(ticker) => {
                self.favorite_ticker(ticker);
                self.rebuild_indexed_catalog();
            }
            Message::Scrolled(viewport) => {
                self.picker.handle_scroll(viewport);
            }
            Message::DebounceExchangeFetchTick => {
                if !self.stats_fetch_state.debounce_is_ready(Instant::now()) {
                    return None;
                }

                self.stats_fetch_state.clear_debounce();

                if let Some(task) = self.selected_stats_fetch_task() {
                    return Some(Action::Fetch(task));
                }
            }
            Message::TickerSelected(ticker, content) => {
                let ticker_info = self.metadata.tickers().get(&ticker).cloned().flatten();

                if let Some(ticker_info) = ticker_info {
                    return Some(Action::TickerSelected(ticker_info, content));
                } else {
                    log::warn!(
                        "Ticker info not found for {ticker:?} on {:?}",
                        ticker.exchange
                    );
                }
            }
            Message::ToggleTable => {
                self.is_shown = !self.is_shown;

                if self.is_shown {
                    return Some(Action::FocusWidget("full_ticker_search_box".into()));
                }
            }
            Message::FetchStats => {
                if let Some(task) = self.selected_stats_fetch_task() {
                    return Some(Action::Fetch(task));
                }
            }
            Message::UpdateStats(venue, stats) => {
                let can_sort = self.stats_fetch_state.complete_venue(venue);
                self.update_ticker_rows(venue, stats);

                if can_sort {
                    self.sort_ticker_rows();
                }
                self.rebuild_indexed_catalog();
            }
            Message::StatsFetchFailed(venue, err) => {
                let can_sort = self.stats_fetch_state.complete_venue(venue);

                if can_sort {
                    self.sort_ticker_rows();
                }

                return Some(Action::ErrorOccurred(err));
            }
            Message::UpdateMetadata(venue, info, source) => {
                self.metadata.ingest(venue, &info, source);
                if venue == Venue::Hyperliquid {
                    self.ticker_rows.retain(|row| {
                        row.exchange.venue() != venue
                            || self.metadata.tickers().contains_key(&row.ticker)
                    });
                    self.rebuild_index();
                }
                self.rebuild_indexed_catalog();

                if !matches!(
                    source,
                    MetadataSource::Cached {
                        refresh_pending: true,
                        ..
                    }
                ) {
                    self.complete_metadata_fetch(venue);
                }

                let stats_fetch = if self.selected_exchanges.contains(&venue) {
                    let venues = std::iter::once(venue).collect::<FxHashSet<_>>();
                    self.build_stats_fetch_task(venues)
                } else {
                    None
                };
                return Some(Action::MetadataUpdated(stats_fetch));
            }
            Message::MetadataFetchFailed(venue, err) => {
                self.metadata.complete_fetch(venue);

                if self.metadata.usable_entries_for(venue).is_empty() {
                    self.unavailable_exchanges.insert(venue);
                    self.stats_fetch_state.on_exchange_disabled(venue);
                    return Some(Action::ErrorOccurred(err));
                }

                log::warn!(
                    "Ticker metadata refresh failed for {venue:?}, continuing with cached data: {err}"
                );
            }
        }
        None
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let stats_fetch = iced::time::every(Duration::from_secs(if self.is_shown {
            ACTIVE_UPDATE_INTERVAL
        } else {
            INACTIVE_UPDATE_INTERVAL
        }))
        .map(|_| Message::FetchStats);

        let debounce_tick =
            iced::time::every(Duration::from_millis(EXCHANGE_TOGGLE_DEBOUNCE_TICK_MS))
                .map(|_| Message::DebounceExchangeFetchTick);

        Subscription::batch([stats_fetch, debounce_tick])
    }

    pub fn is_metadata_loading(&self) -> bool {
        self.metadata.any_in_flight()
    }

    /// The most recent metadata freshness stamp across the selected venues.
    pub fn last_metadata_update(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.metadata.latest_update_for(&self.selected_exchanges)
    }

    /// Refetch metadata for all selected venues now, bypassing the cache.
    /// Venues already being fetched are skipped; results merge in and stamp
    /// freshness, so the on-disk cache is refreshed on shutdown.
    pub fn force_refresh_metadata(&mut self) -> Option<Task<Message>> {
        let tasks = self
            .selected_exchanges
            .iter()
            .copied()
            .filter(|venue| self.metadata.begin_fetch(*venue))
            .map(|venue| fetch_metadata_task(&self.handles, venue))
            .collect::<Vec<_>>();

        (!tasks.is_empty()).then(|| Task::batch(tasks))
    }

    fn complete_metadata_fetch(&mut self, venue: Venue) {
        self.metadata.complete_fetch(venue);
        self.unavailable_exchanges.remove(&venue);
    }

    pub fn metadata_loading_progress(&self) -> (usize, usize) {
        let total = self.selected_exchanges.len();
        let pending = self
            .selected_exchanges
            .iter()
            .filter(|venue| self.metadata.is_in_flight(**venue))
            .count();
        (total.saturating_sub(pending), total)
    }

    fn selected_stats_fetch_task(&mut self) -> Option<Task<Message>> {
        let selected_venues = self
            .metadata
            .tickers()
            .keys()
            .map(|t| t.exchange.venue())
            .filter(|venue| {
                self.selected_exchanges.contains(venue)
                    && !self.unavailable_exchanges.contains(venue)
            })
            .collect::<FxHashSet<_>>();

        self.build_stats_fetch_task(selected_venues)
    }

    fn build_stats_fetch_task(&mut self, venues: FxHashSet<Venue>) -> Option<Task<Message>> {
        if venues.is_empty() {
            return None;
        }

        let now = Instant::now();
        let min_interval = Duration::from_secs(ACTIVE_UPDATE_INTERVAL);

        let scheduled = self
            .stats_fetch_state
            .schedule_venues(venues, now, min_interval);

        if scheduled.is_empty() {
            return None;
        }

        let fetch_tasks = scheduled
            .into_iter()
            .map(|venue| fetch_ticker_stats_task(&self.handles, venue, self.metadata.tickers()))
            .collect::<Vec<Task<Message>>>();

        Some(Task::batch(fetch_tasks))
    }

    fn apply_market_filter(&mut self, filter: MarketFilter) {
        self.picker.set_filter(filter);
        match filter {
            MarketFilter::All => {
                self.show_favorites = false;
                self.selected_markets = MarketKind::ALL.into_iter().collect();
            }
            MarketFilter::Favorites => {
                self.show_favorites = true;
                self.selected_markets = MarketKind::ALL.into_iter().collect();
            }
            MarketFilter::Perpetuals => {
                self.show_favorites = false;
                self.selected_markets = [MarketKind::LinearPerps, MarketKind::InversePerps]
                    .into_iter()
                    .collect();
            }
            MarketFilter::Spot => {
                self.show_favorites = false;
                self.selected_markets = std::iter::once(MarketKind::Spot).collect();
            }
        }
    }

    fn apply_venue_filter(&mut self, venue: Option<Venue>) -> Option<Action> {
        self.picker.set_venue(venue);
        let new_exchanges: FxHashSet<Venue> = match venue {
            Some(venue) => std::iter::once(venue).collect(),
            None => Venue::ALL.iter().copied().collect(),
        };
        let removed: Vec<Venue> = self
            .selected_exchanges
            .iter()
            .copied()
            .filter(|old| !new_exchanges.contains(old))
            .collect();
        for venue in removed {
            self.stats_fetch_state.on_exchange_disabled(venue);
        }

        let mut tasks = Vec::new();
        for venue in new_exchanges.iter().copied() {
            if self.selected_exchanges.contains(&venue) {
                continue;
            }
            if self.metadata.needs_fetch(venue) && !self.unavailable_exchanges.contains(&venue) {
                if self.metadata.begin_fetch(venue) {
                    tasks.push(fetch_metadata_task_with_cache(
                        &self.handles,
                        &self.metadata,
                        venue,
                    ));
                }
            } else {
                self.stats_fetch_state
                    .on_exchange_enabled(venue, Instant::now());
            }
        }
        self.selected_exchanges = new_exchanges;

        (!tasks.is_empty()).then(|| Action::Fetch(Task::batch(tasks)))
    }

    fn rebuild_indexed_catalog(&mut self) {
        let entries = self.metadata.tickers();
        let mut catalog = Vec::with_capacity(entries.len());
        for (ticker, info) in entries {
            let Some(ticker_info) = info else {
                continue;
            };
            let ticker = *ticker;
            let ticker_info = *ticker_info;
            let stats = self.ticker_stats(&ticker);
            let is_favorited = self.favorited_tickers.contains(&ticker);
            let (display_symbol, _) = ticker.display_symbol_and_type();
            let (raw_symbol, _) = ticker.to_full_symbol_and_type();
            let symbol_lower = display_symbol.to_ascii_lowercase();
            let symbol_upper = display_symbol.to_ascii_uppercase();
            let raw_upper = raw_symbol.to_ascii_uppercase();
            let (asset_name, asset_lower) = match known_asset_names(&ticker) {
                Some((name, lower)) => (Some(name), lower),
                None => (None, ""),
            };
            let venue = ticker.exchange.venue();
            let venue_label_text = venue_label(venue);
            let venue_lower_text = venue_lower(venue);
            let exchange_lower = ticker.exchange.to_string().to_ascii_lowercase();
            let exchange_order = Venue::ALL
                .iter()
                .position(|candidate| *candidate == venue)
                .unwrap_or(usize::MAX);
            let is_spot = matches!(ticker.market_type(), MarketKind::Spot);
            let gex_underlying = exchange::options::resolve_gex_source(ticker)
                .map(|source| source.source_underlying());

            catalog.push(IndexedMarketEntry {
                ticker_info,
                stats,
                is_favorited,
                display_symbol,
                symbol_lower,
                symbol_upper,
                raw_upper,
                asset_name,
                asset_lower,
                venue,
                venue_label: venue_label_text,
                venue_lower: venue_lower_text,
                exchange_lower,
                exchange_order,
                is_spot,
                gex_underlying,
            });
        }
        self.indexed_catalog = catalog;
        self.catalog_revision = self.catalog_revision.saturating_add(1);
    }

    fn favorite_ticker(&mut self, ticker: Ticker) {
        let is_favorited = if self.favorited_tickers.contains(&ticker) {
            self.favorited_tickers.remove(&ticker);
            false
        } else {
            self.favorited_tickers.insert(ticker);
            true
        };

        if let Some(&idx) = self.row_index.get(&ticker) {
            self.ticker_rows[idx].is_favorited = is_favorited;
        }
    }

    fn update_ticker_rows(&mut self, venue: Venue, stats: HashMap<Ticker, TickerStats>) {
        let perps =
            (venue == Venue::Hyperliquid).then(|| self.metadata.hyperliquid_perps_by_symbol());
        let iter = stats.into_iter().filter_map(|(ticker, stats)| {
            if ticker.exchange.venue() != venue {
                return None;
            }
            if self.metadata.tickers().contains_key(&ticker) {
                return Some((ticker, stats));
            }
            if ticker.exchange == Exchange::HyperliquidLinear {
                let symbol = ticker.to_full_symbol_and_type().0;
                return perps.as_ref()?.get(&symbol).map(|&known| (known, stats));
            }
            None
        });

        for (ticker, new_stats) in iter {
            if let Some(&idx) = self.row_index.get(&ticker) {
                let row = &mut self.ticker_rows[idx];
                row.previous_stats = Some(row.stats);
                row.stats = new_stats;
            } else {
                let new_row = TickerRowData {
                    exchange: ticker.exchange,
                    ticker,
                    stats: new_stats,
                    previous_stats: None,
                    is_favorited: self.favorited_tickers.contains(&ticker),
                };
                self.ticker_rows.push(new_row);
                let idx = self.ticker_rows.len() - 1;
                self.row_index.insert(ticker, idx);
            }
        }
    }

    fn sort_ticker_rows(&mut self) {
        self.ticker_rows
            .sort_unstable_by(|a, b| compare_ticker_rows_by_sort(a, b, self.selected_sort_option));
        self.rebuild_index();
    }

    fn rebuild_index(&mut self) {
        self.row_index.clear();
        for (i, row) in self.ticker_rows.iter().enumerate() {
            self.row_index.insert(row.ticker, i);
        }
    }
}

/// Small timer state for exchange-toggle debouncing.
#[derive(Debug)]
enum DebounceState {
    /// No debounce pending.
    Idle,
    /// Fetch is delayed until deadline.
    Waiting { deadline: Instant },
}

fn fetch_ticker_stats_task(
    handles: &AdapterHandles,
    venue: Venue,
    tickers_info: &FxHashMap<Ticker, Option<TickerInfo>>,
) -> Task<Message> {
    let markets_to_fetch = available_markets(venue);
    let requires_contract_sizes = matches!(venue, Venue::Binance | Venue::Mexc);

    let contract_sizes = requires_contract_sizes.then(|| {
        tickers_info
            .iter()
            .filter_map(|(ticker, info)| {
                (ticker.exchange.venue() == venue).then_some(())?;
                let contract_size = info.as_ref()?.contract_size?;
                Some((*ticker, contract_size))
            })
            .collect()
    });

    let handles = handles.clone();
    let fetch = async move {
        handles
            .fetch_ticker_stats(venue, markets_to_fetch, contract_sizes)
            .await
    };

    Task::perform(fetch, move |result| match result {
        Ok(ticker_rows) => Message::UpdateStats(venue, ticker_rows),
        Err(err) => {
            log::error!("Ticker stats fetch failed for {venue:?}: {err}");
            Message::StatsFetchFailed(
                venue,
                InternalError::Fetch(format!("{venue:?}: {}", err.ui_message())),
            )
        }
    })
}

/// Metadata for a venue: served from the on-disk cache when it is enabled and
/// populated, with a background network refresh queued when the cache is
/// stale. Without a cache, the metadata is fetched from the network.
fn fetch_metadata_task_with_cache(
    handles: &AdapterHandles,
    metadata: &MarketMetadata,
    venue: Venue,
) -> Task<Message> {
    if metadata.cache_enabled() {
        let cached = metadata.usable_entries_for(venue);
        if !cached.is_empty() {
            let refresh_pending = metadata.needs_fetch(venue);
            let source = MetadataSource::Cached {
                fetched_at: metadata.last_updated_for(venue).unwrap_or_default(),
                refresh_pending,
            };
            let seed = Task::done(Message::UpdateMetadata(venue, cached, source));
            if refresh_pending {
                return Task::batch([seed, fetch_metadata_task(handles, venue)]);
            }
            return seed;
        }
    }
    fetch_metadata_task(handles, venue)
}

fn fetch_metadata_task(handles: &AdapterHandles, venue: Venue) -> Task<Message> {
    let markets_to_fetch = available_markets(venue);
    let handles = handles.clone();
    let fetch = async move {
        handles
            .fetch_ticker_metadata_with_coverage(venue, markets_to_fetch)
            .await
    };

    Task::perform(fetch, move |result| match result {
        Ok(metadata) => {
            let source = if metadata.complete {
                MetadataSource::Fresh
            } else {
                MetadataSource::Partial
            };
            Message::UpdateMetadata(venue, metadata.entries, source)
        }
        Err(err) => {
            log::error!("Ticker metadata fetch failed for {venue:?}: {err}");
            Message::MetadataFetchFailed(
                venue,
                InternalError::Fetch(format!("{venue:?}: {}", err.ui_message())),
            )
        }
    })
}

/// Keeps ticker-stats fetch behavior predictable and spam-safe.
///
/// - `debounce`: wait a short time after exchange toggles before fetching.
/// - `in_flight_venues`: exchanges currently being fetched (avoid duplicates).
/// - `last_started_at`: last fetch start times (enforce cooldown/rate-limit).
/// - `force_refresh_venues`: one-time cooldown bypass for first enable.
#[derive(Debug)]
struct StatsFetchState {
    debounce: DebounceState,
    in_flight_venues: FxHashSet<Venue>,
    last_started_at: FxHashMap<Venue, Instant>,
    force_refresh_venues: FxHashSet<Venue>,
}

impl Default for StatsFetchState {
    fn default() -> Self {
        Self {
            debounce: DebounceState::Idle,
            in_flight_venues: FxHashSet::default(),
            last_started_at: FxHashMap::default(),
            force_refresh_venues: FxHashSet::default(),
        }
    }
}

impl StatsFetchState {
    /// Called when user enables an exchange filter.
    /// Starts/restarts debounce and marks first-time venues for one immediate refresh.
    fn on_exchange_enabled(&mut self, venue: Venue, now: Instant) {
        // Allow one cooldown bypass when enabling a venue for the first time in-session.
        if !self.last_started_at.contains_key(&venue) {
            self.force_refresh_venues.insert(venue);
        }

        self.debounce = DebounceState::Waiting {
            deadline: now + Duration::from_millis(EXCHANGE_TOGGLE_DEBOUNCE_MS),
        };
    }

    fn on_exchange_disabled(&mut self, venue: Venue) {
        self.force_refresh_venues.remove(&venue);
    }

    /// Returns true when the pending debounce delay has elapsed.
    fn debounce_is_ready(&self, now: Instant) -> bool {
        matches!(self.debounce, DebounceState::Waiting { deadline } if now >= deadline)
    }

    /// Clears pending debounce after a debounced fetch attempt.
    fn clear_debounce(&mut self) {
        self.debounce = DebounceState::Idle;
    }

    /// Picks venues that are allowed to fetch now and marks them as started/in-flight.
    fn schedule_venues(
        &mut self,
        venues: FxHashSet<Venue>,
        now: Instant,
        min_interval: Duration,
    ) -> Vec<Venue> {
        let mut scheduled = Vec::new();

        for venue in venues.into_iter() {
            if self.in_flight_venues.contains(&venue) {
                continue;
            }

            let force_refresh = self.force_refresh_venues.contains(&venue);
            let within_cooldown = self
                .last_started_at
                .get(&venue)
                .is_some_and(|last| now.duration_since(*last) < min_interval);

            if within_cooldown && !force_refresh {
                continue;
            }

            scheduled.push(venue);
        }

        for venue in scheduled.iter().copied() {
            self.in_flight_venues.insert(venue);
            self.last_started_at.insert(venue, now);
            self.force_refresh_venues.remove(&venue);
        }

        scheduled
    }

    /// Marks a venue request as completed and returns true when no fetches are in-flight.
    fn complete_venue(&mut self, venue: Venue) -> bool {
        self.in_flight_venues.remove(&venue);
        self.in_flight_venues.is_empty()
    }
}

#[cfg(test)]
mod options_filter_tests {
    use super::*;
    use exchange::options::OptionsUnderlying;
    use exchange::unit::{Price, Qty};

    fn info(symbol: &str, exchange: Exchange) -> TickerInfo {
        let ticker = Ticker::new(symbol, exchange);
        TickerInfo::new(ticker, 0.01, 0.001, None)
    }

    fn build_table(infos: &[TickerInfo], settings: &Settings) -> TickersTable {
        let client = reqwest::Client::new();
        let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        let (mut table, _task) =
            TickersTable::new_with_settings(settings, handles, MarketMetadata::default());
        let mut by_venue: HashMap<Venue, HashMap<Ticker, Option<TickerInfo>>> = HashMap::new();
        for info in infos {
            by_venue
                .entry(info.ticker.exchange.venue())
                .or_default()
                .insert(info.ticker, Some(*info));
        }
        for (venue, entries) in by_venue {
            table.update(Message::UpdateMetadata(
                venue,
                entries,
                MetadataSource::Fresh,
            ));
        }
        table
    }

    fn test_settings() -> Settings {
        Settings {
            favorited_tickers: vec![],
            selected_exchanges: vec![],
            ..Settings::default()
        }
    }

    #[test]
    fn drawer_list_height_scales_past_old_cap_without_overflow() {
        let tall = drawer_max_list_height(1000.0);
        assert!(tall > 420.0, "drawer list must not cap at 420 px");
        assert_eq!(tall, 1000.0 - DRAWER_CHROME_HEIGHT);

        for viewport in [720.0_f32, 1080.0, 1440.0, 2160.0] {
            let list_height = drawer_max_list_height(viewport);
            assert!(
                list_height + DRAWER_CHROME_HEIGHT <= viewport,
                "drawer list must fit inside {viewport} px"
            );
        }
        assert!(drawer_max_list_height(1080.0) > drawer_max_list_height(720.0));
        assert!(drawer_max_list_height(200.0) >= market_picker::MIN_LIST_HEIGHT);
    }

    #[test]
    fn indexed_catalog_marks_supported_gex_underlyings() {
        let infos = [
            info("BTCUSDT", Exchange::BinanceLinear),
            info("ETHUSDT", Exchange::BinanceLinear),
            info("XAUTUSDT", Exchange::BybitLinear),
            info("SOLUSDT", Exchange::BinanceLinear),
            info("XRPUSDT", Exchange::BinanceLinear),
        ];
        let table = build_table(&infos, &test_settings());
        let underlying = |symbol: &str| {
            table
                .indexed_catalog()
                .iter()
                .find(|entry| entry.display_symbol == symbol)
                .expect("catalog entry")
                .gex_underlying
        };
        assert_eq!(underlying("BTCUSDT"), Some(OptionsUnderlying::Btc));
        assert_eq!(underlying("ETHUSDT"), Some(OptionsUnderlying::Eth));
        assert_eq!(underlying("XAUTUSDT"), Some(OptionsUnderlying::Gld));
        assert_eq!(underlying("SOLUSDT"), Some(OptionsUnderlying::Sol));
        assert_eq!(underlying("XRPUSDT"), None);
    }

    #[test]
    fn catalog_revision_changes_only_on_catalog_updates() {
        let btc = info("BTCUSDT", Exchange::BinanceLinear);
        let mut table = build_table(&[btc], &test_settings());
        let revision = table.catalog_revision();
        assert!(revision > 0);

        let entries = table.indexed_catalog();
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.display_symbol, "BTCUSDT");
        assert_eq!(entry.symbol_lower, "btcusdt");
        assert_eq!(entry.symbol_upper, "BTCUSDT");
        assert_eq!(entry.raw_upper, "BTCUSDT");
        assert_eq!(entry.asset_name, Some("Bitcoin"));
        assert_eq!(entry.asset_lower, "bitcoin");
        assert_eq!(entry.venue, Venue::Binance);
        assert_eq!(entry.venue_label, "Binance");
        assert_eq!(entry.venue_lower, "binance");
        assert!(!entry.exchange_lower.is_empty());
        assert!(!entry.is_spot);

        table.update(Message::UpdateSearchQuery("eth".into()));
        table.update(Message::SetMarketFilter(MarketFilter::Perpetuals));
        table.update(Message::SetVenueFilter(Some(Venue::Binance)));
        assert_eq!(table.catalog_revision(), revision);
        assert_eq!(table.indexed_catalog().len(), 1);

        table.update(Message::UpdateStats(
            Venue::Binance,
            HashMap::from([(
                btc.ticker,
                TickerStats {
                    mark_price: Price::from_f64(50_000.0),
                    daily_price_chg: 1.5,
                    daily_volume: Qty::from_f64(1_000_000.0),
                },
            )]),
        ));
        let revision_after_stats = table.catalog_revision();
        assert!(revision_after_stats > revision);
        let stats_entry = &table.indexed_catalog()[0];
        assert!(stats_entry.stats.is_some());

        table.update(Message::FavoriteTicker(btc.ticker));
        assert!(table.catalog_revision() > revision_after_stats);
        assert!(table.indexed_catalog()[0].is_favorited);
    }

    #[test]
    fn picker_filter_changes_persist_in_settings() {
        let btc = info("BTCUSDT", Exchange::BinanceSpot);
        let mut table = build_table(&[btc], &test_settings());
        table.update(Message::SetMarketFilter(MarketFilter::Spot));
        assert_eq!(table.settings().selected_markets, vec![MarketKind::Spot]);
        assert!(!table.settings().show_favorites);

        table.update(Message::SetMarketFilter(MarketFilter::Favorites));
        assert!(table.settings().show_favorites);

        table.update(Message::SetVenueFilter(Some(Venue::Binance)));
        assert_eq!(table.settings().selected_exchanges, vec![Venue::Binance]);

        table.update(Message::ClearFilters);
        let settings = table.settings();
        assert!(!settings.show_favorites);
        assert_eq!(settings.selected_markets.len(), MarketKind::ALL.len());
        assert_eq!(settings.selected_exchanges.len(), Venue::ALL.len());
    }
}

#[cfg(test)]
mod metadata_action_tests {
    use super::*;

    #[test]
    fn metadata_update_emits_metadata_updated_action() {
        let client = reqwest::Client::new();
        let handles = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        let (mut table, _task) = TickersTable::new_with_settings(
            &Settings::default(),
            handles,
            MarketMetadata::default(),
        );
        let ticker = Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let info = TickerInfo::new(ticker, 0.01, 0.001, None);
        let entries = HashMap::from([(ticker, Some(info))]);

        let action = table.update(Message::UpdateMetadata(
            Venue::Binance,
            entries,
            MetadataSource::Fresh,
        ));
        assert!(matches!(action, Some(Action::MetadataUpdated(_))));
    }
}
