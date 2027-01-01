mod reaction;
#[allow(dead_code)]
mod visual;
use visual::Icon as NewsIcon;

use crate::style;
use crate::widget::pick_list;
use data::news::{Article, Config, classify, effective_assets, evidence};
use iced::{
    Element, Length, Subscription,
    widget::{
        button, checkbox, column, container, radio, responsive, row, scrollable, text, text_input,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
    time::{Duration, Instant},
};

const FEEDS: [(&str, &str); 3] = [
    (
        "CoinDesk",
        "https://www.coindesk.com/arc/outboundfeeds/rss/",
    ),
    ("Cointelegraph", "https://cointelegraph.com/rss"),
    ("Decrypt", "https://decrypt.co/feed"),
];

#[derive(Debug, Clone)]
pub struct SourceState {
    name: String,
    status: String,
    healthy: bool,
    configured: bool,
    last_success: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Batch {
    articles: Vec<Article>,
    sources: Vec<SourceState>,
    fetched: i64,
}

#[derive(Debug, Clone)]
pub enum Message {
    Fetched(Batch),
    Search(String),
    Assets(String),
    Source(String),
    Minimum(u8),
    Sort(bool),
    Pause(bool),
    Refresh,
    Select(String),
    Open(String),
    CloseDetail,
    ToggleFilters,
    ToggleSources,
    ResetFilters,
    Category(String),
    Period(String),
    Macro(bool),
    Comfortable(bool),
    AssetToggled(String),
    MarketSource(data::layout::pane::MarketSource),
    Scrolled(bool),
    RevealNew,
    Fetching(u64),
    FetchedGeneration(u64, Batch),
    ReactionAsset(String),
    ReactionRefresh,
    FeedReactionResult(reaction::Request, Result<Box<reaction::Snapshot>, String>),
    ReactionResult(
        reaction::Request,
        u64,
        Result<Box<reaction::Snapshot>, String>,
    ),
}

pub struct NewsTracker {
    pub config: Config,
    pub generation: u64,
    articles: Vec<Article>,
    sources: Vec<SourceState>,
    selected: Option<String>,
    paused: bool,
    fetched: Option<i64>,
    pub link_error: Option<String>,
    loading: bool,
    manual_refresh: bool,
    filters_open: bool,
    sources_open: bool,
    reading: bool,
    pending: Vec<Article>,
    pub scroll_id: iced::widget::Id,
    reaction_asset: String,
    reaction_nonce: u64,
    reaction_force: bool,
    reaction_state: reaction::State,
    reaction_history: HashMap<String, reaction::Snapshot>,
    feed_reactions: HashMap<reaction::Request, Result<Box<reaction::Snapshot>, String>>,
    cached_feed_requests: Vec<reaction::Request>,
}

impl NewsTracker {
    pub fn new(config: Config) -> Self {
        let mut tracker = Self {
            config,
            generation: 0,
            articles: vec![],
            sources: vec![],
            selected: None,
            paused: false,
            fetched: None,
            link_error: None,
            loading: true,
            manual_refresh: false,
            filters_open: false,
            sources_open: false,
            reading: false,
            pending: vec![],
            scroll_id: iced::widget::Id::unique(),
            reaction_asset: "BTC".into(),
            reaction_nonce: 0,
            reaction_force: false,
            reaction_state: reaction::State::Idle,
            reaction_history: HashMap::new(),
            feed_reactions: HashMap::new(),
            cached_feed_requests: Vec::new(),
        };
        tracker.refresh_feed_requests_cache();
        tracker
    }

    #[cfg(test)]
    pub(crate) fn seed_visual_fixture(&mut self) {
        use data::news::reaction::{Candle, Reading, Response};

        const FETCHED_AT: i64 = 1_735_689_600;

        self.loading = false;
        self.fetched = Some(FETCHED_AT);
        self.pending.clear();
        self.sources = [
            ("Decrypt", "Feed reachable, 42 items parsed"),
            ("Cointelegraph", "Feed reachable, 36 items parsed"),
            ("CoinDesk", "Feed reachable, 28 items parsed"),
        ]
        .into_iter()
        .map(|(name, status)| SourceState {
            name: name.into(),
            status: status.into(),
            healthy: true,
            configured: true,
            last_success: Some(FETCHED_AT),
        })
        .collect();
        self.articles = vec![
            Article {
                title: "Bitcoin climbs as spot ETF inflows hit a six-week high".into(),
                url: "https://decrypt.co/visual/bitcoin-etf-inflows".into(),
                source: "Decrypt".into(),
                provider: "Decrypt".into(),
                published: FETCHED_AT - 180,
                assets: vec!["BTC".into()],
                category: "Markets".into(),
                impact: 92,
                reason: "High-impact Bitcoin ETF flow headline".into(),
            },
            Article {
                title: "Ethereum staking yields tighten as validator exits queue".into(),
                url: "https://cointelegraph.com/visual/ethereum-staking-yields".into(),
                source: "Cointelegraph".into(),
                provider: "Cointelegraph".into(),
                published: FETCHED_AT - 320,
                assets: vec!["ETH".into()],
                category: "Markets".into(),
                impact: 86,
                reason: "Ethereum validator queue and staking yield update".into(),
            },
            Article {
                title: "Bitcoin miners hold record reserves into next difficulty adjustment".into(),
                url: "https://coindesk.com/visual/bitcoin-miner-reserves".into(),
                source: "CoinDesk".into(),
                provider: "CoinDesk".into(),
                published: FETCHED_AT - 540,
                assets: vec!["BTC".into()],
                category: "On-Chain".into(),
                impact: 84,
                reason: "Bitcoin miner reserve data released".into(),
            },
            Article {
                title: "Ethereum layer-two activity reaches new monthly high".into(),
                url: "https://decrypt.co/visual/ethereum-layer-two-activity".into(),
                source: "Decrypt".into(),
                provider: "Decrypt".into(),
                published: FETCHED_AT - 760,
                assets: vec!["ETH".into()],
                category: "Technology".into(),
                impact: 82,
                reason: "Ethereum layer-two throughput and fee update".into(),
            },
            Article {
                title: "Regulators outline new crypto custody rules for exchanges".into(),
                url: "https://coindesk.com/visual/crypto-custody-rules".into(),
                source: "CoinDesk".into(),
                provider: "CoinDesk".into(),
                published: FETCHED_AT - 980,
                assets: vec!["BTC".into()],
                category: "Regulation".into(),
                impact: 88,
                reason: "Crypto custody rule proposal published".into(),
            },
            Article {
                title: "Ethereum developers confirm next network upgrade timeline".into(),
                url: "https://cointelegraph.com/visual/ethereum-upgrade-timeline".into(),
                source: "Cointelegraph".into(),
                provider: "Cointelegraph".into(),
                published: FETCHED_AT - 1_220,
                assets: vec!["ETH".into()],
                category: "Technology".into(),
                impact: 90,
                reason: "Ethereum network upgrade scheduling update".into(),
            },
        ];

        let snapshots: [(&str, [f64; 3], f64); 6] = [
            ("BTC", [-0.31, -1.08, -2.34], 49_000.0),
            ("ETH", [0.09, 0.27, 0.84], 3_080.0),
            ("BTC", [-0.22, -0.67, -1.15], 49_050.0),
            ("ETH", [-0.14, -0.52, -1.28], 3_075.0),
            ("BTC", [0.48, 0.92, 1.71], 49_100.0),
            ("ETH", [0.61, 1.14, 2.36], 3_090.0),
        ];
        self.feed_reactions.clear();
        for (article, (asset, readings, baseline_price)) in self.articles.iter().zip(snapshots) {
            let request = Self::feed_request(article);
            let published_ms = article.published * 1_000;
            let response = Response {
                baseline: Candle {
                    open_ms: published_ms - 60_000,
                    close_ms: published_ms - 1_000,
                    price: baseline_price,
                },
                readings: readings.map(Reading::Observed),
                path: vec![
                    (0.0, 0.0),
                    (300.0, readings[0]),
                    (3_600.0, readings[1]),
                    (86_400.0, readings[2]),
                ],
            };
            self.feed_reactions.insert(
                request,
                Ok(Box::new(reaction::Snapshot {
                    asset: asset.into(),
                    pair: format!("{asset}USDT"),
                    published: article.published,
                    fetched: FETCHED_AT,
                    response,
                    benchmark: None,
                    benchmark_error: None,
                })),
            );
        }
        self.refresh_feed_requests_cache();
    }

    fn merge(&mut self, articles: Vec<Article>) {
        let incoming: HashSet<_> = articles.iter().map(|a| canonical_url(&a.url)).collect();
        self.articles
            .retain(|a| !incoming.contains(&canonical_url(&a.url)));
        self.articles.extend(articles);
        self.articles
            .sort_by_key(|a| std::cmp::Reverse(a.published));
        let now = chrono::Utc::now().timestamp();
        let mut urls = HashSet::new();
        self.articles.retain(|a| {
            a.published >= now - 7 * 86400
                && a.published <= now + 300
                && urls.insert(canonical_url(&a.url))
        });
        self.articles.truncate(500);
        self.feed_reactions.retain(|request, _| {
            self.articles
                .iter()
                .any(|a| a.url == request.article_url && a.published == request.published)
        });
    }

    fn clear_hidden_selection(&mut self) {
        if self.selected.as_ref().is_some_and(|url| {
            !self
                .articles
                .iter()
                .any(|a| &a.url == url && a.matches(&self.config))
        }) {
            self.selected = None;
        }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::FetchedGeneration(generation, batch) => {
                if generation == self.generation {
                    self.update(Message::Fetched(batch));
                }
            }
            Message::Fetching(generation) => {
                if generation == self.generation {
                    self.loading = true;
                }
            }
            Message::Fetched(mut batch) => {
                if self.paused && !self.manual_refresh {
                    return;
                }
                if self.fetched.is_some() && (self.reading || self.selected.is_some()) {
                    for incoming in &batch.articles {
                        if let Some(existing) = self
                            .articles
                            .iter_mut()
                            .find(|a| canonical_url(&a.url) == canonical_url(&incoming.url))
                        {
                            existing.provider.clone_from(&incoming.provider);
                        }
                    }
                    let known: HashSet<_> = self
                        .articles
                        .iter()
                        .chain(&self.pending)
                        .map(|a| canonical_url(&a.url))
                        .collect();
                    self.pending.extend(
                        batch
                            .articles
                            .into_iter()
                            .filter(|a| !known.contains(&canonical_url(&a.url))),
                    );
                    self.pending.truncate(500);
                } else {
                    self.merge(batch.articles);
                }
                for source in &mut batch.sources {
                    if !source.healthy {
                        source.last_success = self
                            .sources
                            .iter()
                            .find(|previous| previous.name == source.name)
                            .and_then(|s| s.last_success);
                    }
                }
                self.sources = batch.sources;
                self.fetched = Some(batch.fetched);
                self.loading = false;
                self.manual_refresh = false;
                self.clear_hidden_selection();
            }
            Message::Search(s) => self.config.search = s,
            Message::Assets(s) => {
                if !s.trim().is_empty() {
                    self.config.market_source = data::layout::pane::MarketSource::Independent;
                }
                self.config.assets = s;
            }
            Message::Source(s) => self.config.source = (s != "All sources").then_some(s),
            Message::Category(s) => self.config.category = (s != "All categories").then_some(s),
            Message::Period(s) => {
                self.config.lookback_hours = match s.as_str() {
                    "1 hour" => 1,
                    "24 hours" => 24,
                    _ => 0,
                }
            }
            Message::Macro(v) => self.config.exclude_macro = !v,
            Message::Comfortable(v) => self.config.comfortable = v,
            Message::AssetToggled(asset) => {
                let mut selected = effective_assets(&self.config);
                if selected.contains(&asset) {
                    selected.retain(|s| s != &asset);
                } else {
                    selected.push(asset);
                }
                self.config.assets = selected.join(",");
                self.config.market_source = data::layout::pane::MarketSource::Independent;
            }
            Message::MarketSource(market_source) => {
                self.config.market_source = market_source;
                if market_source == data::layout::pane::MarketSource::Workspace {
                    self.config.assets.clear();
                }
            }
            Message::Minimum(n) => self.config.min_impact = n,
            Message::Sort(v) => self.config.sort_by_impact = v,
            Message::Pause(v) => {
                self.paused = v;
                self.generation += 1;
                self.manual_refresh = false;
                self.loading = !v;
            }
            Message::Refresh => {
                if !self.loading {
                    self.manual_refresh = true;
                    self.loading = true;
                    self.generation += 1;
                }
            }
            Message::Select(url) => {
                self.reaction_asset = self
                    .reaction_history
                    .get(&url)
                    .map(|snapshot| snapshot.asset.clone())
                    .or_else(|| {
                        self.articles
                            .iter()
                            .find(|a| a.url == url)
                            .and_then(|a| a.assets.first().cloned())
                    })
                    .unwrap_or("BTC".into());
                self.reaction_nonce += 1;
                self.reaction_force = false;
                self.reaction_state = reaction::State::Loading;
                self.selected = Some(url);
                self.link_error = None;
                self.sources_open = false;
            }
            Message::CloseDetail => self.selected = None,
            Message::ToggleFilters => self.filters_open = !self.filters_open,
            Message::ToggleSources => self.sources_open = !self.sources_open,
            Message::ResetFilters => {
                self.config = Config {
                    market_source: self.config.market_source,
                    workspace_asset: self.config.workspace_asset.clone(),
                    ..Config::default()
                };
                self.selected = None;
            }
            Message::Scrolled(reading) => self.reading = reading,
            Message::RevealNew => {
                let pending = std::mem::take(&mut self.pending);
                self.merge(pending);
                self.reading = false;
                self.selected = None;
            }
            Message::ReactionAsset(asset) => {
                self.reaction_asset = data::news::normalize_asset(&asset);
                self.reaction_nonce += 1;
                self.reaction_force = false;
                self.reaction_state = reaction::State::Loading;
            }
            Message::ReactionRefresh => {
                self.reaction_nonce += 1;
                self.reaction_force = true;
                self.reaction_state = reaction::State::Loading;
            }
            Message::FeedReactionResult(request, result) => {
                if self
                    .articles
                    .iter()
                    .any(|a| Self::feed_request(a) == request)
                {
                    self.feed_reactions.insert(request, result);
                }
            }
            Message::ReactionResult(request, nonce, result) => {
                let current = self
                    .selected
                    .as_ref()
                    .and_then(|url| self.articles.iter().find(|a| &a.url == url));
                if nonce == self.reaction_nonce
                    && request.asset == self.reaction_asset
                    && current.is_some_and(|a| {
                        a.url == request.article_url && a.published == request.published
                    })
                {
                    self.reaction_state = match result {
                        Ok(snapshot) => {
                            if self.reaction_history.len() >= 64
                                && let Some(oldest) = self
                                    .reaction_history
                                    .iter()
                                    .min_by_key(|(_, data)| data.published)
                                    .map(|(url, _)| url.clone())
                            {
                                self.reaction_history.remove(&oldest);
                            }
                            self.reaction_history
                                .insert(request.article_url, (*snapshot).clone());
                            reaction::State::Ready(snapshot)
                        }
                        Err(error) => reaction::State::Failed(error),
                    };
                }
            }
            Message::Open(url) => {
                if valid_url(&url) {
                    self.link_error = data::open_url(&url).err().map(|e| e.to_string());
                }
            }
        }
        self.clear_hidden_selection();
        self.refresh_feed_requests_cache();
    }

    pub fn subscription(
        &self,
        id: uuid::Uuid,
        proxy: Option<exchange::proxy::Proxy>,
    ) -> Subscription<Message> {
        let news = self.feed_subscription(id, proxy.clone());
        let feed_reactions = self.feed_reaction_subscription(id, proxy.clone());
        let reaction = self
            .selected
            .as_ref()
            .and_then(|url| self.articles.iter().find(|article| &article.url == url))
            .map(|article| {
                let request = reaction::Request {
                    article_url: article.url.clone(),
                    asset: self.reaction_asset.clone(),
                    published: article.published,
                };
                Subscription::run_with(
                    (
                        id,
                        request,
                        self.reaction_nonce,
                        NewsNetwork(proxy),
                        self.reaction_force,
                    ),
                    |context| {
                        let (request, nonce, network, force) =
                            (context.1.clone(), context.2, context.3.clone(), context.4);
                        iced::futures::stream::unfold(false, move |wait| {
                            let request = request.clone();
                            let network = network.clone();
                            async move {
                                if wait {
                                    tokio::time::sleep(Duration::from_secs(60)).await;
                                }
                                let result = reaction::fetch(&request, &network, force && !wait)
                                    .await
                                    .map(Box::new);
                                Some((Message::ReactionResult(request, nonce, result), true))
                            }
                        })
                    },
                )
            })
            .unwrap_or_else(Subscription::none);
        Subscription::batch([news, reaction, feed_reactions])
    }

    fn feed_request(article: &Article) -> reaction::Request {
        reaction::Request {
            article_url: article.url.clone(),
            asset: article
                .assets
                .first()
                .cloned()
                .unwrap_or_else(|| "BTC".into()),
            published: article.published,
        }
    }

    pub(crate) fn refresh_feed_requests_cache(&mut self) {
        self.cached_feed_requests = self.feed_requests();
    }

    fn feed_requests(&self) -> Vec<reaction::Request> {
        let mut articles: Vec<_> = self
            .articles
            .iter()
            .filter(|a| a.matches(&self.config))
            .collect();
        if self.config.sort_by_impact {
            articles.sort_by(|a, b| b.impact.cmp(&a.impact).then(b.published.cmp(&a.published)));
        }
        let mut titles = HashSet::new();
        articles
            .into_iter()
            .filter(|a| titles.insert(event_key(&a.title)))
            .map(Self::feed_request)
            .collect()
    }

    fn feed_reaction_subscription(
        &self,
        id: uuid::Uuid,
        proxy: Option<exchange::proxy::Proxy>,
    ) -> Subscription<Message> {
        let requests = &self.cached_feed_requests;
        if self.paused || requests.is_empty() {
            return Subscription::none();
        }
        Subscription::run_with((id, requests.clone(), NewsNetwork(proxy)), |context| {
            let requests = context.1.clone();
            let network = context.2.clone();
            iced::futures::stream::unfold(0usize, move |mut index| {
                let requests = requests.clone();
                let network = network.clone();
                async move {
                    if index == requests.len() {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        index = 0;
                    }
                    let request = requests[index].clone();
                    // Keep automatic history requests bounded and paced across the feed.
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let result = reaction::fetch(&request, &network, false)
                        .await
                        .map(Box::new);
                    Some((Message::FeedReactionResult(request, result), index + 1))
                }
            })
        })
    }

    fn feed_subscription(
        &self,
        id: uuid::Uuid,
        proxy: Option<exchange::proxy::Proxy>,
    ) -> Subscription<Message> {
        if self.paused && !self.manual_refresh {
            return Subscription::none();
        }
        Subscription::run_with(
            (id, self.generation, self.paused, NewsNetwork(proxy)),
            |context| {
                let (generation, paused, network) = (context.1, context.2, context.3.clone());
                iced::futures::stream::unfold((0u8, false), move |(phase, fetched)| {
                    let network = network.clone();
                    async move {
                        match phase {
                            0 => Some((Message::Fetching(generation), (1, fetched))),
                            1 => Some((
                                Message::FetchedGeneration(
                                    generation,
                                    fetch_cached(&network, !fetched && generation > 0).await,
                                ),
                                (2, true),
                            )),
                            _ if paused => None,
                            _ => {
                                tokio::time::sleep(Duration::from_secs(120)).await;
                                Some((Message::Fetching(generation), (1, fetched)))
                            }
                        }
                    }
                })
            },
        )
    }

    fn stale(&self, article: &Article) -> bool {
        self.sources
            .iter()
            .any(|s| s.name == article.provider && s.configured && !s.healthy)
    }

    pub fn view(&self) -> Element<'_, Message> {
        responsive(move |size| self.view_at(size.width, size.height)).into()
    }

    fn view_at(&self, width: f32, height: f32) -> Element<'_, Message> {
        let compact = height < 520.0 || width < 520.0;
        let healthy = self.sources.iter().filter(|s| s.healthy).count();
        let configured = self.sources.iter().filter(|s| s.configured).count();
        let health = if self.fetched.is_none() {
            "Connecting".into()
        } else {
            format!("{healthy}/{configured} sources")
        };
        let transport = row![
            visual::icon(NewsIcon::Clock, 14),
            text(if self.loading {
                "Updating..."
            } else if self.paused {
                "Paused"
            } else {
                "Auto 120s"
            })
            .size(style::text_size::SMALL)
            .style(style::secondary_text),
            visual::action(
                NewsIcon::Refresh,
                "Refresh news",
                (!self.loading).then_some(Message::Refresh),
                false
            ),
            visual::action(
                if self.paused {
                    NewsIcon::Play
                } else {
                    NewsIcon::Pause
                },
                if self.paused {
                    "Resume automatic updates"
                } else {
                    "Pause automatic updates"
                },
                Some(Message::Pause(!self.paused)),
                self.paused
            ),
        ]
        .spacing(style::spacing::XXS)
        .align_y(iced::Alignment::Center);
        let controls = container(
            row![
                transport,
                visual::named_toggle(
                    NewsIcon::News,
                    health,
                    Message::ToggleSources,
                    self.sources_open
                )
            ]
            .spacing(style::spacing::SM)
            .align_y(iced::Alignment::Center)
            .wrap(),
        )
        .padding([style::spacing::XS, style::spacing::SM])
        .width(Length::Fill)
        .style(elevated_panel_style);
        let selected = self
            .selected
            .as_ref()
            .and_then(|url| self.articles.iter().find(|a| &a.url == url));
        let mut body = column![controls].spacing(if compact {
            style::spacing::XS
        } else {
            style::spacing::SM
        });
        if self.sources_open {
            let mut panel = column![
                row![
                    text("News sources")
                        .size(style::text_size::TITLE)
                        .style(style::title_text),
                    visual::action(
                        NewsIcon::Back,
                        "Back to news feed",
                        Some(Message::ToggleSources),
                        false
                    )
                ]
                .spacing(style::spacing::SM)
                .align_y(iced::Alignment::Center)
            ]
            .spacing(style::spacing::SM);
            for source in &self.sources {
                let success = source
                    .last_success
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%d %b %H:%M %:z")
                            .to_string()
                    })
                    .unwrap_or("none yet".into());
                let state = if source.configured {
                    Some(source.healthy)
                } else {
                    None
                };
                let pill_label = match state {
                    Some(true) => "Healthy",
                    Some(false) => "Unavailable",
                    None => "Not configured",
                };
                panel = panel.push(
                    container(
                        column![
                            row![
                                visual::icon(NewsIcon::News, 18),
                                text(&source.name)
                                    .size(style::text_size::SECTION)
                                    .style(style::title_text),
                                iced::widget::space::horizontal(),
                                pill(pill_label.into(), state)
                            ]
                            .spacing(style::spacing::SM)
                            .align_y(iced::Alignment::Center),
                            text(&source.status)
                                .size(style::text_size::BODY)
                                .style(style::secondary_text),
                            style::mono_text(format!("Last success: {success}"))
                                .size(style::text_size::SMALL)
                                .style(style::muted_text)
                        ]
                        .spacing(style::spacing::XS),
                    )
                    .padding(style::spacing::SM)
                    .width(Length::Fill)
                    .style(card_style),
                );
            }
            if self.sources.is_empty() {
                panel = panel.push(
                    text("Contacting publishers...")
                        .size(style::text_size::BODY)
                        .style(style::muted_text),
                );
            }
            body = body.push(
                container(
                    scrollable(panel)
                        .height(Length::Fill)
                        .style(style::scroll_bar),
                )
                .padding(style::spacing::SM)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(elevated_panel_style),
            );
        } else if let Some(article) = selected
            && (width < 760.0 || height < 420.0)
        {
            body = body.push(self.detail(article).height(Length::Fill));
        } else {
            let search = row![
                container(visual::icon(NewsIcon::Search, 14))
                    .height(26)
                    .align_y(iced::Alignment::Center),
                text_input("Search headlines or topics", &self.config.search)
                    .on_input(Message::Search)
                    .padding([2.0, style::spacing::SM])
                    .style(text_input_style),
                visual::action(
                    NewsIcon::Filter,
                    "Show or hide news filters",
                    Some(Message::ToggleFilters),
                    self.filters_open
                ),
                visual::action(
                    NewsIcon::Reset,
                    "Reset all news filters",
                    Some(Message::ResetFilters),
                    false
                )
            ]
            .spacing(style::spacing::XS)
            .align_y(iced::Alignment::Center);
            body = body.push(search);
            if self.filters_open {
                let mut sources = vec!["All sources".to_string()];
                sources.extend(self.articles.iter().map(|a| a.source.clone()));
                sources.sort();
                sources.dedup();
                let source = self.config.source.clone().unwrap_or("All sources".into());
                if !sources.contains(&source) {
                    sources.push(source.clone());
                }
                let categories = [
                    "All categories",
                    "Security",
                    "Systemic risk",
                    "Macro",
                    "Regulation",
                    "Institutional",
                    "Supply / listing",
                    "Network",
                    "Market",
                ]
                .map(str::to_owned);
                let category = self
                    .config
                    .category
                    .clone()
                    .unwrap_or("All categories".into());
                let period = match self.config.lookback_hours {
                    1 => "1 hour",
                    24 => "24 hours",
                    _ => "7 days",
                };
                let mut assets = row![].spacing(style::spacing::XS);
                let selected_assets = effective_assets(&self.config);
                for symbol in ["BTC", "ETH", "SOL", "LINK"] {
                    let active = selected_assets.iter().any(|s| s == symbol);
                    let selection_mark: Element<'_, Message> = if active {
                        visual::icon(NewsIcon::Check, 12)
                            .style(|theme: &iced::Theme, _| {
                                let tokens = style::UiTokens::from_theme(theme);
                                iced::widget::svg::Style {
                                    color: Some(tokens.accent),
                                }
                            })
                            .into()
                    } else {
                        iced::widget::space().width(12).into()
                    };
                    assets = assets.push(
                        button(
                            row![
                                visual::asset(symbol, 20),
                                text(symbol).size(style::text_size::SMALL),
                                selection_mark
                            ]
                            .spacing(style::spacing::XS)
                            .align_y(iced::Alignment::Center),
                        )
                        .padding([style::spacing::XS, style::spacing::SM - 2.0])
                        .on_press(Message::AssetToggled(symbol.into()))
                        .style(move |theme, status| filter_chip_style(theme, status, active)),
                    );
                }
                let filters = column![
                    row![
                        radio(
                            "Workspace market",
                            data::layout::pane::MarketSource::Workspace,
                            Some(self.config.market_source),
                            Message::MarketSource,
                        ),
                        radio(
                            "Independent",
                            data::layout::pane::MarketSource::Independent,
                            Some(self.config.market_source),
                            Message::MarketSource,
                        )
                    ]
                    .spacing(style::spacing::SM)
                    .align_y(iced::Alignment::Center),
                    text_input("Watchlist: BTC, Ethereum, SOLUSDT...", &self.config.assets)
                        .on_input(Message::Assets)
                        .padding([style::spacing::XS, style::spacing::SM])
                        .style(text_input_style),
                    assets.wrap(),
                    row![
                        pick_list(sources, Some(source), Message::Source).width(Length::Fill),
                        pick_list(categories, Some(category), Message::Category)
                            .width(Length::Fill)
                    ]
                    .spacing(style::spacing::XS),
                    row![
                        text("Relevance >=")
                            .size(style::text_size::BODY)
                            .style(style::secondary_text),
                        pick_list(
                            [0, 25, 50, 75, 90],
                            Some(self.config.min_impact),
                            Message::Minimum
                        ),
                        pick_list(
                            ["1 hour", "24 hours", "7 days"].map(str::to_owned),
                            Some(period.to_string()),
                            Message::Period
                        )
                    ]
                    .spacing(style::spacing::XS)
                    .align_y(iced::Alignment::Center),
                    checkbox(self.config.sort_by_impact)
                        .label("Highest relevance first")
                        .on_toggle(Message::Sort),
                    checkbox(!self.config.exclude_macro)
                        .label("Include macro in watchlist")
                        .on_toggle(Message::Macro),
                    checkbox(self.config.comfortable)
                        .label("Expanded rows")
                        .on_toggle(Message::Comfortable),
                ]
                .spacing(style::spacing::SM);
                body = body.push(
                    container(
                        scrollable(filters)
                            .height(Length::Fixed((height * 0.35).clamp(70.0, 185.0)))
                            .style(style::scroll_bar),
                    )
                    .padding(style::spacing::SM)
                    .width(Length::Fill)
                    .style(elevated_panel_style),
                );
            }
            let mut visible: Vec<_> = self
                .articles
                .iter()
                .filter(|a| a.matches(&self.config))
                .collect();
            if self.config.sort_by_impact {
                visible.sort_by(|a, b| b.impact.cmp(&a.impact).then(b.published.cmp(&a.published)));
            }
            let mut titles = HashSet::new();
            visible.retain(|a| titles.insert(event_key(&a.title)));
            let show_source = width >= 420.0;
            let show_time = width >= 340.0;
            let mut info = row![
                text(format!(
                    "{} events | Local time | Relevance \u{2265} {}",
                    visible.len(),
                    self.config.min_impact
                ))
                .size(style::text_size::SMALL)
                .style(style::muted_text)
            ]
            .spacing(style::spacing::SM)
            .align_y(iced::Alignment::Center);
            if !self.pending.is_empty() {
                info = info.push(visual::named_toggle(
                    NewsIcon::New,
                    format!("{} new", self.pending.len()),
                    Message::RevealNew,
                    true,
                ));
            }
            body = body.push(info);
            let mut tape = column![].spacing(0);
            let count = visible.len();
            let row_padding_y = if self.config.comfortable { 9.0 } else { 5.0 };
            for article in visible {
                let timestamp = chrono::DateTime::from_timestamp(article.published, 0)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%d %b %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let request = Self::feed_request(article);
                let snapshot = self
                    .feed_reactions
                    .get(&request)
                    .and_then(|result| result.as_ref().ok())
                    .map(Box::as_ref)
                    .or_else(|| self.reaction_history.get(&article.url));
                let (pill_label, pill_value) = match snapshot {
                    Some(snapshot) => {
                        let value = [1, 0, 2].into_iter().find_map(|index| {
                            match snapshot.response.readings[index] {
                                data::news::reaction::Reading::Observed(value) => Some(value),
                                _ => None,
                            }
                        });
                        let label = reaction::summary(snapshot).map_or_else(
                            || format!("{} \u{2014}", snapshot.asset),
                            |summary| {
                                let mut parts = summary.split_whitespace();
                                match (parts.next(), parts.next(), parts.next()) {
                                    (Some(asset), Some(_horizon), Some(change)) => {
                                        format!("{asset} {change}")
                                    }
                                    _ => summary,
                                }
                            },
                        );
                        (label, value)
                    }
                    None => (format!("{} \u{2026}", request.asset), None),
                };
                let is_selected = self.selected.as_ref() == Some(&article.url);
                let mut cells = row![
                    container(
                        style::mono_text(article.impact.to_string())
                            .size(11.0)
                            .style(|theme: &iced::Theme| {
                                let tokens = style::UiTokens::from_theme(theme);
                                iced::widget::text::Style {
                                    color: Some(tokens.highlight),
                                }
                            }),
                    )
                    .width(Length::Fixed(32.0)),
                    text(&article.title)
                        .size(11.5)
                        .line_height(1.25)
                        .style(style::title_text)
                        .width(Length::Fill),
                ]
                .spacing(style::spacing::SM)
                .align_y(iced::Alignment::Start);
                if show_source {
                    cells = cells.push(
                        container(
                            text(&article.source)
                                .size(10.5)
                                .wrapping(iced::widget::text::Wrapping::None)
                                .style(style::secondary_text),
                        )
                        .width(Length::Fixed(86.0))
                        .clip(true),
                    );
                }
                if show_time {
                    cells = cells.push(
                        container(
                            style::mono_text(timestamp)
                                .size(10.0)
                                .wrapping(iced::widget::text::Wrapping::None)
                                .style(style::muted_text),
                        )
                        .width(Length::Fixed(86.0))
                        .clip(true),
                    );
                }
                cells = cells.push(
                    container(response_pill(pill_label, pill_value))
                        .width(Length::Fixed(84.0))
                        .align_x(iced::Alignment::End),
                );
                let row_button = button(
                    container(cells)
                        .padding([row_padding_y, style::spacing::SM])
                        .width(Length::Fill),
                )
                .padding(0)
                .width(Length::Fill)
                .on_press(Message::Select(article.url.clone()))
                .style(move |theme, status| table_row_style(theme, status, is_selected));
                tape = tape.push(row_button);
                tape = tape.push(divider_line(0.5));
            }
            if count == 0 {
                let message = if self.loading && self.fetched.is_none() {
                    "Loading headlines..."
                } else if configured > 0 && healthy == 0 {
                    "Sources unavailable. Open source status or retry."
                } else if self.articles.is_empty() {
                    "No recent headlines received."
                } else {
                    "No events match these filters."
                };
                tape = tape.push(
                    container(
                        column![
                            text(message)
                                .size(style::text_size::EMPHASIS)
                                .style(style::secondary_text),
                            visual::named_action(
                                NewsIcon::Reset,
                                "Reset filters".into(),
                                Message::ResetFilters
                            )
                        ]
                        .spacing(style::spacing::SM)
                        .align_x(iced::Alignment::Center),
                    )
                    .padding(style::spacing::LG)
                    .width(Length::Fill)
                    .align_x(iced::Alignment::Center)
                    .style(card_style),
                );
            }
            let list: Element<_> = column![
                table_header(show_source, show_time),
                scrollable(tape)
                    .id(self.scroll_id.clone())
                    .on_scroll(|viewport| Message::Scrolled(viewport.relative_offset().y > 0.01))
                    .height(Length::Fill)
                    .style(style::scroll_bar),
            ]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
            if let Some(article) = selected {
                body = body.push(
                    row![
                        container(list)
                            .width(Length::FillPortion(3))
                            .height(Length::Fill)
                            .padding(0)
                            .style(elevated_panel_style),
                        self.detail(article).width(Length::FillPortion(2))
                    ]
                    .spacing(style::spacing::SM)
                    .height(Length::Fill),
                );
            } else {
                body = body.push(
                    container(list)
                        .padding(0)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(elevated_panel_style),
                );
            }
        }
        if let Some(error) = &self.link_error {
            body = body.push(text(error).size(style::text_size::SMALL).style(
                |theme: &iced::Theme| {
                    let tokens = style::UiTokens::from_theme(theme);
                    iced::widget::text::Style {
                        color: Some(tokens.negative),
                    }
                },
            ));
        }
        container(body)
            .padding(if compact {
                [style::spacing::XS, style::spacing::SM]
            } else {
                [style::spacing::MD, style::spacing::MD]
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(root_style)
            .into()
    }

    fn detail<'a>(&'a self, article: &'a Article) -> iced::widget::Container<'a, Message> {
        let mut content = column![
            text(&article.title)
                .size(style::text_size::TITLE)
                .style(style::title_text),
            row![
                relevance_chip(article.impact),
                text(format!("Relevance | {}", article.category))
                    .size(style::text_size::BODY)
                    .style(style::secondary_text),
                visual::named_action(
                    NewsIcon::Link,
                    "Source".into(),
                    Message::Open(article.url.clone())
                )
            ]
            .spacing(style::spacing::SM)
            .align_y(iced::Alignment::Center),
            text(if article.assets.is_empty() {
                evidence(&article.title).to_string()
            } else {
                format!(
                    "{} | {}",
                    article.assets.join(" / "),
                    evidence(&article.title)
                )
            })
            .size(style::text_size::BODY)
            .style(style::secondary_text),
        ]
        .spacing(style::spacing::SM);
        let mut assets = vec!["BTC".to_string(), "ETH".to_string(), "SOL".to_string()];
        assets.extend(article.assets.iter().cloned());
        assets.push(self.reaction_asset.clone());
        assets.sort();
        assets.dedup();
        content = content.push(
            column![
                text("Observed market response")
                    .size(style::text_size::SECTION)
                    .style(style::title_text),
                row![
                    pick_list(
                        assets,
                        Some(self.reaction_asset.clone()),
                        Message::ReactionAsset
                    ),
                    visual::action(
                        NewsIcon::Refresh,
                        "Reload historical prices",
                        (!matches!(self.reaction_state, reaction::State::Loading))
                            .then_some(Message::ReactionRefresh),
                        false
                    )
                ]
                .spacing(style::spacing::SM)
                .align_y(iced::Alignment::Center),
            ]
            .spacing(style::spacing::XS + 2.0),
        );
        if !article.assets.contains(&self.reaction_asset) {
            content = content.push(
                text("Comparison asset; not identified in this headline.")
                    .size(style::text_size::SMALL)
                    .style(style::muted_text),
            );
        }
        content = match &self.reaction_state {
            reaction::State::Idle | reaction::State::Loading => content.push(
                text("Loading historical prices...")
                    .size(style::text_size::BODY)
                    .style(style::secondary_text),
            ),
            reaction::State::Failed(error) => {
                content.push(text(error).size(style::text_size::BODY).style(
                    |theme: &iced::Theme| {
                        let tokens = style::UiTokens::from_theme(theme);
                        iced::widget::text::Style {
                            color: Some(tokens.negative),
                        }
                    },
                ))
            }
            reaction::State::Ready(snapshot) => content.push(reaction::view(snapshot)),
        };
        content = content
            .push(
                text("About the relevance score")
                    .size(style::text_size::BODY)
                    .style(style::title_text),
            )
            .push(
                text(&article.reason)
                    .size(style::text_size::BODY)
                    .style(style::secondary_text),
            )
            .push(
                text("Editorial relevance is separate from observed returns and does not express a probability.")
                    .size(style::text_size::SMALL)
                    .style(style::muted_text),
            );
        if self.stale(article) {
            content = content.push(
                text("Source unavailable; this headline may be stale.")
                    .size(style::text_size::BODY)
                    .style(style::stale_text),
            );
        }
        for related in self
            .articles
            .iter()
            .filter(|a| event_key(&a.title) == event_key(&article.title))
        {
            let domain = url::Url::parse(&related.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            content = content.push(visual::named_action(
                NewsIcon::Link,
                format!("{} · {domain}", related.source),
                Message::Open(related.url.clone()),
            ));
        }
        container(
            column![
                visual::named_action(NewsIcon::Back, "Back to feed".into(), Message::CloseDetail),
                scrollable(content)
                    .height(Length::Fill)
                    .style(style::scroll_bar)
            ]
            .spacing(style::spacing::SM)
            .height(Length::Fill),
        )
        .padding(style::spacing::MD)
        .height(Length::Fill)
        .style(elevated_panel_style)
    }
}

fn root_style(theme: &iced::Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(iced::Background::Color(tokens.panel_bg)),
        ..Default::default()
    }
}

fn elevated_panel_style(theme: &iced::Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(iced::Background::Color(tokens.elevated_bg)),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::MD.into(),
            color: tokens.border_default,
        },
        ..Default::default()
    }
}

fn card_style(theme: &iced::Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(iced::Background::Color(tokens.panel_bg)),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: tokens.border_subtle,
        },
        ..Default::default()
    }
}

fn divider_line<'a>(alpha: f32) -> Element<'a, Message> {
    container(iced::widget::space::horizontal())
        .height(Length::Fixed(1.0))
        .width(Length::Fill)
        .style(move |theme: &iced::Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            container::Style {
                background: Some(iced::Background::Color(tokens.divider.scale_alpha(alpha))),
                ..Default::default()
            }
        })
        .into()
}

fn table_header(show_source: bool, show_time: bool) -> Element<'static, Message> {
    let header_text = |label: &'static str| {
        text(label)
            .size(10.5)
            .font(style::UI_FONT_MEDIUM)
            .style(style::muted_text)
            .wrapping(iced::widget::text::Wrapping::None)
    };
    let mut cells = row![
        container(header_text("REL")).width(Length::Fixed(32.0)),
        container(header_text("Headline")).width(Length::Fill),
    ]
    .spacing(style::spacing::SM)
    .align_y(iced::Alignment::Center);
    if show_source {
        cells = cells.push(container(header_text("Source")).width(Length::Fixed(86.0)));
    }
    if show_time {
        cells = cells.push(container(header_text("Time")).width(Length::Fixed(86.0)));
    }
    cells = cells.push(
        container(header_text("\u{0394} Asset"))
            .width(Length::Fixed(84.0))
            .align_x(iced::Alignment::End),
    );
    column![
        container(cells)
            .padding([0.0, style::spacing::SM])
            .height(Length::Fixed(22.0))
            .align_y(iced::Alignment::Center)
            .width(Length::Fill)
            .style(|theme: &iced::Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                container::Style {
                    background: Some(iced::Background::Color(tokens.header_bg)),
                    ..Default::default()
                }
            }),
        divider_line(1.0),
    ]
    .spacing(0)
    .width(Length::Fill)
    .into()
}

fn table_row_style(theme: &iced::Theme, status: button::Status, selected: bool) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else {
            tokens.text_primary
        },
        background: Some(iced::Background::Color(if selected {
            tokens.selection_bg
        } else if hovered {
            tokens.hover_surface
        } else {
            tokens.panel_bg
        })),
        border: iced::Border {
            width: 0.0,
            radius: 0.0.into(),
            color: tokens.panel_bg,
        },
        ..Default::default()
    }
}

fn response_pill(label: String, value: Option<f64>) -> Element<'static, Message> {
    container(
        style::mono_text(label)
            .size(10.0)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(move |theme: &iced::Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                iced::widget::text::Style {
                    color: Some(match value {
                        Some(value) if value > 0.0 => tokens.positive,
                        Some(value) if value < 0.0 => tokens.negative,
                        _ => tokens.text_secondary,
                    }),
                }
            }),
    )
    .padding([2.0, 6.0])
    .style(move |theme: &iced::Theme| {
        let tokens = style::UiTokens::from_theme(theme);
        let (background, border) = match value {
            Some(value) if value > 0.0 => {
                (tokens.positive_subtle, tokens.positive.scale_alpha(0.45))
            }
            Some(value) if value < 0.0 => {
                (tokens.negative_subtle, tokens.negative.scale_alpha(0.45))
            }
            _ => (tokens.elevated_bg, tokens.border_subtle),
        };
        container::Style {
            text_color: Some(tokens.text_primary),
            background: Some(iced::Background::Color(background)),
            border: iced::Border {
                width: 1.0,
                radius: style::radius::MD.into(),
                color: border,
            },
            ..Default::default()
        }
    })
    .into()
}

fn filter_chip_style(theme: &iced::Theme, status: button::Status, active: bool) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: Some(iced::Background::Color(if active {
            tokens.selection_bg
        } else if hovered {
            tokens.accent_subtle
        } else {
            tokens.panel_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if active {
                tokens.accent
            } else if disabled {
                tokens.border_subtle
            } else if hovered {
                tokens.border_strong
            } else {
                tokens.border_default
            },
        },
        ..Default::default()
    }
}

fn text_input_style(
    theme: &iced::Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let (background, border) = match status {
        Status::Focused { .. } => (tokens.input_bg, tokens.accent),
        Status::Hovered => (tokens.input_bg, tokens.border_strong),
        Status::Disabled => (tokens.panel_bg, tokens.border_subtle),
        Status::Active => (tokens.input_bg, tokens.border_default),
    };
    iced::widget::text_input::Style {
        background: background.into(),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: border,
        },
        placeholder: tokens.text_muted,
        value: tokens.text_primary,
        selection: tokens.selection_bg,
    }
}

fn pill(label: String, state: Option<bool>) -> Element<'static, Message> {
    container(text(label).size(style::text_size::TINY))
        .padding([style::spacing::XXS, style::spacing::XS + 1.0])
        .style(move |theme: &iced::Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            let (color, background) = match state {
                Some(true) => (tokens.positive, tokens.positive_subtle),
                Some(false) => (tokens.negative, tokens.negative_subtle),
                None => (tokens.text_secondary, tokens.elevated_bg),
            };
            container::Style {
                text_color: Some(color),
                background: Some(iced::Background::Color(background)),
                border: iced::Border {
                    width: 1.0,
                    radius: style::radius::SM.into(),
                    color: color.scale_alpha(0.55),
                },
                ..Default::default()
            }
        })
        .into()
}

fn relevance_chip(score: u8) -> Element<'static, Message> {
    let highlighted = score >= 75;
    container(
        column![
            text("REL")
                .size(style::text_size::TINY)
                .style(style::muted_text),
            relevance(score)
        ]
        .spacing(style::spacing::XXS)
        .align_x(iced::Alignment::Center),
    )
    .width(40)
    .padding([style::spacing::XS, style::spacing::XXS])
    .style(move |theme: &iced::Theme| {
        let tokens = style::UiTokens::from_theme(theme);
        container::Style {
            text_color: Some(if highlighted {
                tokens.highlight
            } else {
                tokens.text_primary
            }),
            background: Some(iced::Background::Color(if highlighted {
                tokens.highlight_subtle
            } else {
                tokens.panel_bg
            })),
            border: iced::Border {
                width: 1.0,
                radius: style::radius::SM.into(),
                color: if highlighted {
                    tokens.highlight.scale_alpha(0.55)
                } else {
                    tokens.border_subtle
                },
            },
            ..Default::default()
        }
    })
    .into()
}

fn relevance(score: u8) -> iced::widget::Text<'static> {
    style::mono_text(format!("{score}"))
        .size(style::text_size::BODY)
        .style(move |theme: &iced::Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::text::Style {
                color: Some(if score >= 75 {
                    tokens.highlight
                } else {
                    tokens.text_primary
                }),
            }
        })
}

fn event_key(title: &str) -> String {
    title
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn valid_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| {
        matches!(u.scheme(), "https" | "http")
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

fn canonical_url(value: &str) -> String {
    if let Ok(mut url) = url::Url::parse(value) {
        url.set_fragment(None);
        let query: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| !k.starts_with("utm_") && k != "fbclid")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        url.set_query(None);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        return url.to_string();
    }
    value.into()
}

#[derive(Clone)]
struct NewsNetwork(Option<exchange::proxy::Proxy>);
impl std::hash::Hash for NewsNetwork {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(
            &self
                .0
                .as_ref()
                .map(|proxy| serde_json::to_string(proxy).unwrap_or_default()),
            state,
        );
    }
}

async fn fetch_cached(network: &NewsNetwork, force: bool) -> Batch {
    type Cache = Option<(u64, Instant, Batch)>;
    static CACHE: OnceLock<tokio::sync::Mutex<Cache>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| tokio::sync::Mutex::new(None))
        .lock()
        .await;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(network, &mut hasher);
    let key = std::hash::Hasher::finish(&hasher);
    if !force
        && let Some((cached_key, fetched, batch)) = &*cache
        && *cached_key == key
        && fetched.elapsed() < Duration::from_secs(120)
    {
        return batch.clone();
    }
    let batch = fetch_with_proxy(network.0.as_ref()).await;
    *cache = Some((key, Instant::now(), batch.clone()));
    batch
}

#[cfg(test)]
async fn fetch() -> Batch {
    fetch_with_proxy(None).await
}

async fn fetch_with_proxy(proxy: Option<&exchange::proxy::Proxy>) -> Batch {
    let mut batch = Batch {
        articles: vec![],
        sources: vec![],
        fetched: chrono::Utc::now().timestamp(),
    };
    let builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Flowsurface NewsTracker/1.0");
    let Ok(client) = exchange::adapter::proxy::try_apply_proxy(builder, proxy).build() else {
        batch.sources.push(SourceState {
            name: "All sources".into(),
            status: "HTTP client initialization failed".into(),
            healthy: false,
            configured: true,
            last_success: None,
        });
        return batch;
    };
    let results = iced::futures::future::join_all(FEEDS.iter().map(|(name, url)| async {
        let result = async {
            let response = client
                .get(*url)
                .send()
                .await
                .map_err(|_| "network error")?
                .error_for_status()
                .map_err(|_| "HTTP error")?;
            let bytes = read_capped(response).await?;
            parse_rss(&bytes, name).map_err(|_| "invalid RSS")
        }
        .await;
        (*name, result)
    }))
    .await;
    for (name, result) in results {
        let status = match result {
            Ok(articles) => {
                let count = articles.len();
                batch.articles.extend(articles);
                if count == 0 {
                    "no usable headlines".into()
                } else {
                    format!("OK ({count})")
                }
            }
            Err(error) => format!("{error} · retained headlines may be stale"),
        };
        batch.sources.push(SourceState {
            name: name.into(),
            healthy: status.starts_with("OK") || status == "no usable headlines",
            configured: true,
            last_success: (status.starts_with("OK") || status == "no usable headlines")
                .then(|| chrono::Utc::now().timestamp()),
            status,
        });
    }
    let token = std::env::var("CRYPTOPANIC_AUTH_TOKEN").unwrap_or_default();
    let status = if token.trim().is_empty() {
        "Not configured. Add your API token before starting the app.".into()
    } else {
        match fetch_cryptopanic(&client, &token).await {
            Ok(articles) => {
                let count = articles.len();
                batch.articles.extend(articles);
                format!("OK ({count})")
            }
            Err(error) => format!("{error} · retained headlines may be stale"),
        }
    };
    batch.sources.push(SourceState {
        name: "CryptoPanic".into(),
        healthy: status.starts_with("OK"),
        configured: !token.trim().is_empty(),
        last_success: status
            .starts_with("OK")
            .then(|| chrono::Utc::now().timestamp()),
        status,
    });
    batch.fetched = chrono::Utc::now().timestamp();
    batch
}

async fn read_capped(mut response: reqwest::Response) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "read error")? {
        if bytes.len() + chunk.len() > 2_000_000 {
            return Err("feed too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn fetch_cryptopanic(
    client: &reqwest::Client,
    token: &str,
) -> Result<Vec<Article>, &'static str> {
    let plan = std::env::var("CRYPTOPANIC_API_PLAN").unwrap_or("growth".into());
    if !matches!(plan.as_str(), "growth" | "growth_weekly" | "enterprise") {
        return Err("invalid API plan");
    }
    let response = client
        .get(format!("https://cryptopanic.com/api/{plan}/v2/posts/"))
        .query(&[("auth_token", token), ("public", "true"), ("kind", "news")])
        .send()
        .await
        .map_err(|_| "network error")?;
    // Never format reqwest errors: the request URL contains the secret token.
    if !response.status().is_success() {
        return Err("HTTP error: check API token / plan / quota");
    }
    let bytes = read_capped(response).await?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| "invalid JSON")?;
    parse_cryptopanic(&value)
}

fn parse_cryptopanic(value: &serde_json::Value) -> Result<Vec<Article>, &'static str> {
    let posts = value["results"].as_array().ok_or("missing results")?;
    Ok(posts
        .iter()
        .filter_map(|post| {
            let title = post["title"].as_str()?;
            let url = post["original_url"]
                .as_str()
                .filter(|url| valid_url(url))
                .or_else(|| post["url"].as_str().filter(|url| valid_url(url)))?;
            let published = chrono::DateTime::parse_from_rfc3339(post["published_at"].as_str()?)
                .ok()?
                .timestamp();
            let symbols = post["instruments"]
                .as_array()
                .or_else(|| post["currencies"].as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|v| {
                            v["code"]
                                .as_str()
                                .or_else(|| v["symbol"].as_str())
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (assets, category, impact, reason) = classify(title, symbols);
            let source = post["source"]["title"].as_str().unwrap_or("CryptoPanic");
            Some(Article {
                title: title.into(),
                url: url.into(),
                source: source.into(),
                provider: "CryptoPanic".into(),
                published,
                assets,
                category,
                impact,
                reason,
            })
        })
        .take(100)
        .collect())
}

fn parse_rss(bytes: &[u8], source: &str) -> Result<Vec<Article>, quick_xml::Error> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut articles = Vec::new();
    let mut in_item = false;
    let mut field = String::new();
    let (mut title, mut link, mut date) = (String::new(), String::new(), String::new());
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    date.clear();
                }
                field = name;
            }
            Event::Text(e) if in_item => {
                let value = e.xml_content()?.into_owned();
                match field.as_str() {
                    "title" => title.push_str(&value),
                    "link" => link.push_str(&value),
                    "pubDate" => date.push_str(&value),
                    _ => {}
                }
            }
            Event::CData(e) if in_item => {
                let value = e.xml_content()?.into_owned();
                match field.as_str() {
                    "title" => title.push_str(&value),
                    "link" => link.push_str(&value),
                    "pubDate" => date.push_str(&value),
                    _ => {}
                }
            }
            Event::GeneralRef(e) if in_item => {
                let name = e.decode()?;
                let resolved = e.resolve_char_ref()?.or_else(|| match name.as_ref() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => None,
                });
                if let Some(c) = resolved {
                    match field.as_str() {
                        "title" => title.push(c),
                        "link" => link.push(c),
                        _ => {}
                    }
                }
            }
            Event::End(e) => {
                if e.local_name().as_ref() == b"item" {
                    if !title.trim().is_empty()
                        && valid_url(link.trim())
                        && let Ok(published) = chrono::DateTime::parse_from_rfc2822(date.trim())
                            .or_else(|_| chrono::DateTime::parse_from_rfc3339(date.trim()))
                    {
                        let (assets, category, impact, reason) = classify(&title, vec![]);
                        articles.push(Article {
                            title: title.trim().into(),
                            url: link.trim().into(),
                            source: source.into(),
                            provider: source.into(),
                            published: published.timestamp(),
                            assets,
                            category,
                            impact,
                            reason,
                        });
                    }
                    in_item = false;
                }
                field.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(articles)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn article(title: &str, url: &str, published: i64) -> Article {
        Article {
            title: title.into(),
            url: url.into(),
            source: "test".into(),
            provider: "test".into(),
            published,
            assets: vec!["BTC".into()],
            category: "Market".into(),
            impact: 35,
            reason: String::new(),
        }
    }

    #[test]
    fn feed_reaction_requests_exist_without_opening_and_follow_filters() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![
                Article {
                    assets: vec!["ETH".into()],
                    ..article("Ethereum upgrade", "https://example.com/a", now - 1000)
                },
                Article {
                    assets: vec!["ETH".into()],
                    ..article("Ethereum upgrade", "https://example.com/b", now - 1000)
                },
                article("Bitcoin adoption", "https://example.com/c", now - 2000),
            ],
        }));
        assert!(tracker.selected.is_none());
        let requests = tracker.feed_requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].asset, "ETH");
        tracker.update(Message::FeedReactionResult(
            requests[0].clone(),
            Err("unsupported".into()),
        ));
        assert!(tracker.feed_reactions.contains_key(&requests[0]));
        assert!(tracker.selected.is_none());
        assert!(matches!(tracker.reaction_state, reaction::State::Idle));
        let mut stale = requests[0].clone();
        stale.published -= 60;
        tracker.update(Message::FeedReactionResult(
            stale.clone(),
            Err("obsolete".into()),
        ));
        assert!(!tracker.feed_reactions.contains_key(&stale));
        tracker.update(Message::Search("Bitcoin".into()));
        assert_eq!(tracker.feed_requests().len(), 1);
        assert_eq!(tracker.feed_requests()[0].asset, "BTC");
    }

    #[test]
    fn cached_feed_requests_stay_identical_across_updates() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![
                article("Bitcoin adoption", "https://example.com/a", now - 1000),
                Article {
                    assets: vec!["ETH".into()],
                    ..article("Ethereum upgrade", "https://example.com/b", now - 1000)
                },
            ],
        }));
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::Minimum(50));
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::Sort(false));
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::Search("Ethereum".into()));
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.config.workspace_asset = Some("ETH".into());
        tracker.config.market_source = data::layout::pane::MarketSource::Workspace;
        tracker.refresh_feed_requests_cache();
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::Sort(true));
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
        tracker.update(Message::ResetFilters);
        assert_eq!(tracker.cached_feed_requests, tracker.feed_requests());
    }

    #[test]
    fn reaction_results_cannot_overwrite_another_article_or_asset() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![article("BTC story", "https://example.com/a", now - 90_000)],
        }));
        tracker.update(Message::Select("https://example.com/a".into()));
        let request = reaction::Request {
            article_url: "https://example.com/a".into(),
            asset: "BTC".into(),
            published: now - 90_000,
        };
        let nonce = tracker.reaction_nonce;
        tracker.update(Message::ReactionAsset("ETH".into()));
        tracker.update(Message::ReactionResult(
            request,
            nonce,
            Err("old error".into()),
        ));
        assert!(matches!(tracker.reaction_state, reaction::State::Loading));
        let request = reaction::Request {
            article_url: "https://example.com/a".into(),
            asset: "ETH".into(),
            published: now - 90_000,
        };
        tracker.update(Message::CloseDetail);
        tracker.update(Message::ReactionResult(
            request,
            tracker.reaction_nonce,
            Err("closed article error".into()),
        ));
        assert!(matches!(tracker.reaction_state, reaction::State::Loading));
    }

    #[test]
    fn manual_refresh_pause_pending_and_selection_are_consistent() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![article("Bitcoin story", "https://example.com/a", now)],
        }));
        tracker.update(Message::Select("https://example.com/a".into()));
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![article("New BTC story", "https://example.com/b", now + 1)],
        }));
        assert_eq!(tracker.articles.len(), 1);
        assert_eq!(tracker.pending.len(), 1);
        tracker.update(Message::RevealNew);
        assert_eq!(tracker.articles.len(), 2);
        assert!(tracker.selected.is_none());
        tracker.update(Message::Select("https://example.com/a".into()));
        tracker.update(Message::Search("nothing-matches".into()));
        assert!(tracker.selected.is_none());
        tracker.update(Message::Pause(true));
        tracker.update(Message::Refresh);
        let generation = tracker.generation;
        tracker.update(Message::FetchedGeneration(
            generation - 1,
            Batch {
                fetched: 1,
                sources: vec![],
                articles: vec![],
            },
        ));
        assert_ne!(tracker.fetched, Some(1));
        tracker.update(Message::FetchedGeneration(
            generation,
            Batch {
                fetched: now,
                sources: vec![],
                articles: vec![],
            },
        ));
        assert!(tracker.paused);
        assert!(!tracker.manual_refresh);
        assert!(!tracker.loading);
    }

    #[test]
    fn failed_sources_keep_success_time_and_corroborating_links() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        let source = SourceState {
            name: "CoinDesk".into(),
            status: "OK".into(),
            healthy: true,
            configured: true,
            last_success: Some(now),
        };
        let mut a = article("BTC event", "https://example.com/a", now);
        a.source = "CoinDesk".into();
        a.provider = "CoinDesk".into();
        let mut b = article("BTC event", "https://example.com/b", now);
        b.source = "Decrypt".into();
        b.provider = "Decrypt".into();
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![source.clone()],
            articles: vec![a, b],
        }));
        assert_eq!(tracker.articles.len(), 2);
        let failure = SourceState {
            healthy: false,
            status: "network error".into(),
            last_success: None,
            ..source
        };
        tracker.update(Message::Fetched(Batch {
            fetched: now + 1,
            sources: vec![failure],
            articles: vec![],
        }));
        assert_eq!(tracker.sources[0].last_success, Some(now));
        assert!(tracker.stale(&tracker.articles[0]));
    }

    #[test]
    fn news_merge_retains_failed_sources_and_bounds_history() {
        let now = chrono::Utc::now().timestamp();
        let mut tracker = NewsTracker::new(Config::default());
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![
                article("Bitcoin story", "https://example.com/a?utm_source=x", now),
                article("Bitcoin story", "https://example.com/a", now),
                article("Expired", "https://example.com/old", now - 8 * 86400),
            ],
        }));
        assert_eq!(tracker.articles.len(), 1);
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![SourceState {
                name: "test".into(),
                status: "network error".into(),
                healthy: false,
                configured: true,
                last_success: None,
            }],
            articles: vec![],
        }));
        assert_eq!(tracker.articles.len(), 1);
        tracker.update(Message::Pause(true));
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: vec![article("Ignored", "https://example.com/b", now)],
        }));
        assert_eq!(tracker.articles.len(), 1);
        tracker.update(Message::Refresh);
        assert!(tracker.paused);
        assert_eq!(tracker.generation, 2);
        tracker.update(Message::Fetched(Batch {
            fetched: now,
            sources: vec![],
            articles: (0..600)
                .map(|n| {
                    article(
                        &format!("Story {n}"),
                        &format!("https://example.com/{n}"),
                        now,
                    )
                })
                .collect(),
        }));
        assert_eq!(tracker.articles.len(), 500);
    }

    #[test]
    #[ignore = "requires network access to the live RSS publishers"]
    fn live_news_sources() {
        let batch = tokio::runtime::Runtime::new().unwrap().block_on(fetch());
        for (name, _) in FEEDS {
            let count = batch.articles.iter().filter(|a| a.source == name).count();
            println!("{name}: {count} parsed headlines");
            assert!(
                count > 0,
                "{}",
                batch
                    .sources
                    .iter()
                    .find(|s| s.name == name)
                    .unwrap()
                    .status
            );
        }
        let mut tracker = NewsTracker::new(Config::default());
        tracker.update(Message::Fetched(batch));
        assert!(!tracker.articles.is_empty());
        println!("Retained: {} headlines", tracker.articles.len());
    }

    #[test]
    fn rss_entities_cdata_dates_and_safe_links() {
        let xml = br#"<rss><channel><item><title>Bitcoin &amp; ETH &#38; ETF</title><link><![CDATA[https://example.com/a]]></link><pubDate>Fri, 09 Oct 2026 10:00:00 +0000</pubDate></item><item><title>bad</title><link>file:///secret</link><pubDate>Fri, 09 Oct 2026 10:00:00 +0000</pubDate></item></channel></rss>"#;
        let articles = parse_rss(xml, "test").unwrap();
        assert_eq!(articles.len(), 1);
        assert_eq!(articles[0].title, "Bitcoin & ETH & ETF");
        assert_eq!(articles[0].assets, ["BTC", "ETH"]);
        assert!(parse_rss(b"<rss><item></rss>", "test").is_err());
    }
    #[test]
    fn cryptopanic_supports_plan_dependent_fields() {
        let value = serde_json::json!({"results": [{"title":"SOL upgrade", "original_url":"https://example.com/source", "url":"https://cryptopanic.com/news/1", "published_at":"2026-10-09T10:00:00Z", "instruments":[{"code":"SOL"}]}]});
        let articles = parse_cryptopanic(&value).unwrap();
        assert_eq!(articles[0].url, "https://example.com/source");
        assert_eq!(articles[0].assets, ["SOL"]);
        assert_eq!(articles[0].source, "CryptoPanic");
        assert!(parse_cryptopanic(&serde_json::json!({"error":"quota"})).is_err());
    }
    #[test]
    fn canonical_links_keep_meaningful_queries() {
        assert_eq!(
            canonical_url("https://example.com/a?id=1&utm_source=x#top"),
            "https://example.com/a?id=1"
        );
        assert!(!valid_url("javascript:alert(1)"));
    }
}

#[cfg(test)]
#[path = "news/preview.rs"]
mod preview;
