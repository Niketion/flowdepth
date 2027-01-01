mod reaction;
mod view;
#[allow(dead_code)]
mod visual;

use data::news::{Article, Config, classify, effective_assets};
use iced::Subscription;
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
