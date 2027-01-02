use std::collections::HashSet;

use super::visual::{self, Icon as NewsIcon};
use super::{Message, NewsTracker, event_key, reaction};
use crate::style;
use crate::widget::mascot::{self, NeriState};
use crate::widget::pick_list;
use data::news::{Article, effective_assets, evidence};
use iced::{
    Element, Length,
    widget::{
        button, checkbox, column, container, radio, responsive, row, rule, scrollable, text,
        text_input,
    },
};

impl NewsTracker {
    pub fn view(&self) -> Element<'_, Message> {
        responsive(move |size| self.view_at(size.width, size.height)).into()
    }

    pub(super) fn view_at(&self, width: f32, height: f32) -> Element<'_, Message> {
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
        let controls = column![
            container(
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
            .padding([style::spacing::XXS, style::spacing::XXS])
            .width(Length::Fill),
            rule::horizontal(1.0).style(style::split_ruler),
        ]
        .spacing(style::spacing::XS)
        .width(Length::Fill);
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
            body = body.push(self.view_sources_panel());
        } else if let Some(article) = selected
            && (width < 760.0 || height < 420.0)
        {
            body = body.push(self.view_article_detail(article).height(Length::Fill));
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
                body = body.push(self.view_filters_panel(height));
            }
            for section in self.view_feed_table(width, selected, configured, healthy) {
                body = body.push(section);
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

    fn view_sources_panel(&self) -> Element<'_, Message> {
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
        container(
            scrollable(panel)
                .height(Length::Fill)
                .style(style::scroll_bar),
        )
        .padding(style::spacing::SM)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(elevated_panel_style)
        .into()
    }

    fn view_filters_panel(&self, height: f32) -> Element<'_, Message> {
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
                pick_list(categories, Some(category), Message::Category).width(Length::Fill)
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
        container(
            scrollable(filters)
                .height(Length::Fixed((height * 0.35).clamp(70.0, 185.0)))
                .style(style::scroll_bar),
        )
        .padding(style::spacing::SM)
        .width(Length::Fill)
        .style(elevated_panel_style)
        .into()
    }

    fn has_explicit_filters(&self) -> bool {
        let config = &self.config;
        !config.search.trim().is_empty()
            || config
                .source
                .as_deref()
                .is_some_and(|source| !source.trim().is_empty())
            || config
                .category
                .as_deref()
                .is_some_and(|category| !category.trim().is_empty())
            || config.min_impact > 0
            || !config.assets.trim().is_empty()
            || config.lookback_hours > 0
            || config.exclude_macro
    }

    fn view_feed_table<'a>(
        &'a self,
        width: f32,
        selected: Option<&'a Article>,
        configured: usize,
        healthy: usize,
    ) -> Vec<Element<'a, Message>> {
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
        let mut sections: Vec<Element<'a, Message>> = vec![info.into()];
        let mut tape = column![].spacing(0);
        let count = visible.len();
        let row_padding_y = if self.config.comfortable { 8.0 } else { 4.0 };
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
                    .width(Length::Fill)
                    .align_y(iced::Alignment::Center),
            )
            .padding(0)
            .width(Length::Fill)
            .on_press(Message::Select(article.url.clone()))
            .style(move |theme, status| table_row_style(theme, status, is_selected));
            tape = tape.push(row_button);
            tape = tape.push(divider_line(0.5));
        }
        if count == 0 {
            let has_filters = self.has_explicit_filters();
            let filter_zero = has_filters
                && !(configured > 0 && healthy == 0)
                && !(self.loading && self.fetched.is_none());
            let idle_zero =
                self.articles.is_empty() && !has_filters && (self.paused || self.fetched.is_none());
            let neri_state = if filter_zero {
                Some(NeriState::Searching)
            } else if idle_zero {
                Some(NeriState::Sleeping)
            } else {
                None
            };
            let message = if self.loading && self.fetched.is_none() {
                "Waiting for headlines…"
            } else if configured > 0 && healthy == 0 {
                "Sources unavailable. Open source status or retry."
            } else if self.articles.is_empty() {
                if self.paused {
                    "Automatic updates are paused. No headlines received."
                } else if self.fetched.is_none() {
                    "Waiting for headlines…"
                } else {
                    "No recent headlines received."
                }
            } else {
                "No events match these filters."
            };
            let mut empty_content = column![]
                .spacing(style::spacing::SM)
                .align_x(iced::Alignment::Center);
            if let Some(state) = neri_state {
                empty_content = empty_content.push(mascot::neri::<Message>(state, 84.0));
            }
            empty_content = empty_content
                .push(
                    text(message)
                        .size(style::text_size::EMPHASIS)
                        .style(style::secondary_text),
                )
                .push(visual::named_action(
                    NewsIcon::Reset,
                    "Reset filters".into(),
                    Message::ResetFilters,
                ));
            tape = tape.push(
                container(empty_content)
                    .padding(style::spacing::LG)
                    .width(Length::Fill)
                    .align_x(iced::Alignment::Center)
                    .style(card_style),
            );
        }
        let list: Element<_> = column![
            table_header(show_source, show_time),
            container(
                scrollable(tape)
                    .id(self.scroll_id.clone())
                    .on_scroll(|viewport| Message::Scrolled(viewport.relative_offset().y > 0.01))
                    .height(Length::Fill)
                    .style(style::scroll_bar),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(0)
            .clip(true),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
        sections.push(if let Some(article) = selected {
            row![
                container(list)
                    .width(Length::FillPortion(3))
                    .height(Length::Fill)
                    .padding(0)
                    .clip(true)
                    .style(elevated_panel_style),
                self.view_article_detail(article)
                    .width(Length::FillPortion(2))
            ]
            .spacing(style::spacing::SM)
            .height(Length::Fill)
            .into()
        } else {
            container(list)
                .padding(0)
                .width(Length::Fill)
                .height(Length::Fill)
                .clip(true)
                .style(elevated_panel_style)
                .into()
        });
        sections
    }

    fn view_article_detail<'a>(
        &'a self,
        article: &'a Article,
    ) -> iced::widget::Container<'a, Message> {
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
