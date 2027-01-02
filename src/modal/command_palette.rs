//! Keyboard-first command palette backed exclusively by existing application
//! commands and live workspace state.

use crate::layout::Layout;
use crate::layout::presets::WorkspacePreset;
use crate::style::{self, UiTokens, radius, spacing, text_size};
use crate::widget::mascot::{self, NeriState};
use data::layout::pane::ContentKind;
use data::sidebar;
use exchange::{Ticker, TickerInfo};
use iced::widget::button::{Status as ButtonStatus, Style as ButtonStyle};
use iced::widget::container::Style as ContainerStyle;
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Task, Theme, padding};
use rustc_hash::FxHashMap;
use uuid::Uuid;

const CARD_WIDTH: f32 = 560.0;
const CARD_VIEWPORT_FRACTION: f32 = 0.70;
const CARD_MAX_LIST_HEIGHT: f32 = 680.0;
const CARD_CHROME_HEIGHT: f32 = 140.0;
const ENTRY_HEIGHT: f32 = 46.0;
const CARD_MIN_LIST_HEIGHT: f32 = ENTRY_HEIGHT * 3.0;
const EMPTY_LIST_HEIGHT: f32 = 136.0;
const QUERY_MARKET_LIMIT: usize = 24;
const EMPTY_QUERY_MARKET_LIMIT: usize = 6;
const ADD_VIEW_SHORTCUT: &str = "Ctrl+Shift+A";

const CATEGORY_APPLICATION: &str = "Application";
const CATEGORY_PANELS: &str = "Panels";
const CATEGORY_PANE: &str = "Pane";
const CATEGORY_VIEWS: &str = "Views";
const CATEGORY_PRESETS: &str = "Presets";
const CATEGORY_LAYOUTS: &str = "Layouts";
const CATEGORY_MARKETS: &str = "Markets";

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    Close,
    QueryChanged(String),
    MoveSelection(isize),
    ExecuteSelected,
    Execute(CommandAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandAction {
    AddView(ContentKind),
    SelectLayout(Uuid),
    CreatePreset(WorkspacePreset),
    SwitchMarket(TickerInfo),
    OpenMenu(sidebar::Menu),
    OpenAppearance,
    ToggleMarkets,
    ToggleDebugTerminal,
    ToggleFocusedPaneMaximize,
    OpenFocusedPaneIndicators,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<&'static str>,
    pub action: CommandAction,
}

pub struct PaletteContext<'a> {
    pub layouts: &'a [Layout],
    pub active_layout: Option<Uuid>,
    pub tickers: &'a FxHashMap<Ticker, Option<TickerInfo>>,
    pub can_toggle_maximize: bool,
    pub focused_is_maximized: bool,
    pub can_open_indicators: bool,
    pub debug_terminal_enabled: bool,
}

pub struct CommandPalette {
    is_open: bool,
    query: String,
    selected: usize,
    input_id: iced::widget::Id,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self {
            is_open: false,
            query: String::new(),
            selected: 0,
            input_id: iced::widget::Id::unique(),
        }
    }
}

impl CommandPalette {
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }

    pub fn update(
        &mut self,
        message: Message,
        ctx: &PaletteContext<'_>,
    ) -> (Task<crate::Message>, Option<CommandAction>) {
        match message {
            Message::Toggle => {
                self.is_open = !self.is_open;
                self.query.clear();
                self.selected = 0;

                let task = if self.is_open {
                    iced::widget::operation::focus(self.input_id.clone())
                } else {
                    Task::none()
                };
                (task, None)
            }
            Message::Close => {
                self.is_open = false;
                (Task::none(), None)
            }
            Message::QueryChanged(query) => {
                self.query = query;
                self.selected = 0;
                (Task::none(), None)
            }
            Message::MoveSelection(delta) => {
                let count = matching_entries(ctx, &self.query).len();
                if count == 0 {
                    self.selected = 0;
                } else {
                    let current = self.selected.min(count - 1) as isize;
                    self.selected = (current + delta).rem_euclid(count as isize) as usize;
                }
                (Task::none(), None)
            }
            Message::ExecuteSelected => {
                let entries = matching_entries(ctx, &self.query);
                let index = self.selected.min(entries.len().saturating_sub(1));
                let action = entries.get(index).map(|entry| entry.action.clone());
                if action.is_some() {
                    self.is_open = false;
                }
                (Task::none(), action)
            }
            Message::Execute(action) => {
                self.is_open = false;
                (Task::none(), Some(action))
            }
        }
    }

    pub fn view<'a>(&'a self, ctx: &PaletteContext<'_>) -> Element<'a, crate::Message> {
        let entries = matching_entries(ctx, &self.query);
        iced::widget::responsive(move |available| self.view_sized(&entries, available)).into()
    }

    fn view_sized<'a>(
        &'a self,
        entries: &[CommandEntry],
        available: iced::Size,
    ) -> Element<'a, crate::Message> {
        let selected_index = if entries.is_empty() {
            None
        } else {
            Some(self.selected.min(entries.len() - 1))
        };

        let search_input = text_input("Search commands, views, layouts, markets...", &self.query)
            .id(self.input_id.clone())
            .on_input(|query| crate::Message::CommandPalette(Message::QueryChanged(query)))
            .on_submit(crate::Message::CommandPalette(Message::ExecuteSelected))
            .padding(padding::top(8.0).bottom(8.0).left(10.0).right(10.0))
            .size(text_size::BODY)
            .width(Length::Fill)
            .style(style::controls::search_input);

        let search_row = row![
            style::icons::ui_icon_muted(style::icons::UiIcon::Search, 14),
            search_input,
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);

        let list_height = palette_list_height(entries.len(), available.height);

        let list_content: Element<'a, crate::Message> = if entries.is_empty() {
            container(
                column![
                    mascot::neri::<crate::Message>(NeriState::Searching, 68.0),
                    text("No matching commands or markets")
                        .size(text_size::BODY)
                        .style(style::secondary_text),
                ]
                .spacing(spacing::XS)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fixed(list_height))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else {
            let mut list = column![].spacing(spacing::XXS).width(Length::Fill);
            for (index, entry) in entries.iter().enumerate() {
                let selected = selected_index == Some(index);
                list = list.push(entry_row(entry, selected));
            }
            scrollable(list)
                .height(Length::Fixed(list_height))
                .style(style::scroll_bar)
                .into()
        };

        let footer = row![
            text(format!("{} results", entries.len()))
                .size(text_size::TINY)
                .style(style::muted_text),
            space::horizontal(),
            text("↑↓ Navigate · Enter Run · Esc Close")
                .size(text_size::TINY)
                .style(style::muted_text),
        ]
        .width(Length::Fill)
        .align_y(Alignment::Center);

        container(
            column![search_row, list_content, footer]
                .spacing(spacing::SM)
                .width(Length::Fill),
        )
        .width(Length::Fixed(CARD_WIDTH))
        .height(Length::Shrink)
        .padding(spacing::MD)
        .style(|theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            ContainerStyle {
                text_color: Some(tokens.text_primary),
                background: Some(tokens.overlay_bg.into()),
                border: Border {
                    radius: radius::LG.into(),
                    width: 1.0,
                    color: tokens.border_strong,
                },
                shadow: Shadow {
                    offset: iced::Vector { x: 0.0, y: 8.0 },
                    blur_radius: 24.0,
                    color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.55 } else { 0.25 }),
                },
                ..Default::default()
            }
        })
        .into()
    }
}

fn palette_max_list_height(available_height: f32) -> f32 {
    (available_height * CARD_VIEWPORT_FRACTION - CARD_CHROME_HEIGHT)
        .clamp(CARD_MIN_LIST_HEIGHT, CARD_MAX_LIST_HEIGHT)
}

fn palette_list_height(entry_count: usize, available_height: f32) -> f32 {
    let max_height = palette_max_list_height(available_height);
    if entry_count == 0 {
        EMPTY_LIST_HEIGHT.min(max_height)
    } else {
        (entry_count as f32 * ENTRY_HEIGHT).clamp(ENTRY_HEIGHT, max_height)
    }
}

fn entry_row<'a>(entry: &CommandEntry, selected: bool) -> Element<'a, crate::Message> {
    let category_chip = container(
        text(entry.category)
            .size(text_size::TINY)
            .style(style::secondary_text),
    )
    .width(Length::Fixed(78.0))
    .align_x(Alignment::Center)
    .padding(padding::top(1.0).bottom(1.0).left(5.0).right(5.0))
    .style(|theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        ContainerStyle {
            background: Some(tokens.control_bg.into()),
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: tokens.border_default,
            },
            ..Default::default()
        }
    });

    let mut content = row![]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    if selected {
        content = content.push(
            container(space::horizontal())
                .width(Length::Fixed(2.0))
                .height(Length::Fixed(18.0))
                .style(|theme: &Theme| {
                    let tokens = UiTokens::from_theme(theme);
                    ContainerStyle {
                        background: Some(tokens.accent.into()),
                        border: Border {
                            radius: radius::XS.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }
                }),
        );
    }

    content = content.push(category_chip).push(
        column![
            text(entry.title.clone())
                .size(text_size::BODY)
                .style(style::title_text),
            text(entry.subtitle.clone())
                .size(text_size::TINY)
                .style(style::muted_text),
        ]
        .spacing(1.0)
        .width(Length::Fill),
    );

    if let Some(shortcut) = entry.shortcut {
        content = content.push(
            container(
                style::mono_text(shortcut)
                    .size(text_size::TINY)
                    .style(style::secondary_text),
            )
            .padding(padding::top(1.0).bottom(1.0).left(5.0).right(5.0))
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                ContainerStyle {
                    background: Some(tokens.panel_bg.into()),
                    border: Border {
                        radius: radius::XS.into(),
                        width: 1.0,
                        color: tokens.border_subtle,
                    },
                    ..Default::default()
                }
            }),
        );
    }

    button(content)
        .width(Length::Fill)
        .padding(padding::top(6.0).bottom(6.0).left(8.0).right(8.0))
        .style(move |theme: &Theme, status: ButtonStatus| {
            let tokens = UiTokens::from_theme(theme);
            let hovered = matches!(status, ButtonStatus::Hovered | ButtonStatus::Pressed);
            ButtonStyle {
                text_color: tokens.text_primary,
                background: if selected {
                    Some(tokens.elevated_bg.into())
                } else if hovered {
                    Some(tokens.accent_subtle.into())
                } else {
                    None
                },
                border: Border {
                    radius: radius::SM.into(),
                    width: 1.0,
                    color: if selected {
                        tokens.accent.scale_alpha(0.55)
                    } else if hovered {
                        tokens.border_default
                    } else {
                        Color::TRANSPARENT
                    },
                },
                ..Default::default()
            }
        })
        .on_press(crate::Message::CommandPalette(Message::Execute(
            entry.action.clone(),
        )))
        .into()
}

pub fn matching_entries(ctx: &PaletteContext<'_>, query: &str) -> Vec<CommandEntry> {
    let mut entries = vec![
        CommandEntry {
            category: CATEGORY_APPLICATION,
            title: "Settings".to_string(),
            subtitle: "Open application settings".to_string(),
            shortcut: None,
            action: CommandAction::OpenMenu(sidebar::Menu::Settings),
        },
        CommandEntry {
            category: CATEGORY_APPLICATION,
            title: "Network".to_string(),
            subtitle: "Configure network proxy and server".to_string(),
            shortcut: None,
            action: CommandAction::OpenMenu(sidebar::Menu::Network),
        },
        CommandEntry {
            category: CATEGORY_APPLICATION,
            title: "Appearance".to_string(),
            subtitle: "Choose the application theme".to_string(),
            shortcut: None,
            action: CommandAction::OpenAppearance,
        },
        CommandEntry {
            category: CATEGORY_APPLICATION,
            title: "Audio".to_string(),
            subtitle: "Configure audio volume and alerts".to_string(),
            shortcut: None,
            action: CommandAction::OpenMenu(sidebar::Menu::Audio),
        },
        CommandEntry {
            category: CATEGORY_PANELS,
            title: "Markets".to_string(),
            subtitle: "Toggle the markets table".to_string(),
            shortcut: None,
            action: CommandAction::ToggleMarkets,
        },
        CommandEntry {
            category: CATEGORY_PANELS,
            title: "Logs / Debug Terminal".to_string(),
            subtitle: if ctx.debug_terminal_enabled {
                "Hide the debug terminal".to_string()
            } else {
                "Show the debug terminal".to_string()
            },
            shortcut: None,
            action: CommandAction::ToggleDebugTerminal,
        },
    ];

    if ctx.can_toggle_maximize {
        let (title, subtitle) = if ctx.focused_is_maximized {
            ("Restore Active Pane", "Restore the focused pane layout")
        } else {
            ("Maximize Active Pane", "Expand the focused pane")
        };
        entries.push(CommandEntry {
            category: CATEGORY_PANE,
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            shortcut: None,
            action: CommandAction::ToggleFocusedPaneMaximize,
        });
    }

    if ctx.can_open_indicators {
        entries.push(CommandEntry {
            category: CATEGORY_PANE,
            title: "Indicators on Focused Chart".to_string(),
            subtitle: "Open indicator settings for the focused chart".to_string(),
            shortcut: None,
            action: CommandAction::OpenFocusedPaneIndicators,
        });
    }

    entries.push(CommandEntry {
        category: CATEGORY_VIEWS,
        title: "Add View Menu".to_string(),
        subtitle: "Open the add view menu".to_string(),
        shortcut: Some(ADD_VIEW_SHORTCUT),
        action: CommandAction::OpenMenu(sidebar::Menu::AddView),
    });

    for kind in ContentKind::ADDABLE {
        entries.push(CommandEntry {
            category: CATEGORY_VIEWS,
            title: kind.to_string(),
            subtitle: content_kind_subtitle(kind).to_string(),
            shortcut: None,
            action: CommandAction::AddView(kind),
        });
    }

    for preset in WorkspacePreset::ALL {
        entries.push(CommandEntry {
            category: CATEGORY_PRESETS,
            title: preset.name().to_string(),
            subtitle: preset.summary().to_string(),
            shortcut: None,
            action: CommandAction::CreatePreset(preset),
        });
    }

    for layout in ctx.layouts {
        entries.push(CommandEntry {
            category: CATEGORY_LAYOUTS,
            title: layout.id.name.clone(),
            subtitle: if ctx.active_layout == Some(layout.id.unique) {
                "Current workspace layout".to_string()
            } else {
                "Switch workspace layout".to_string()
            },
            shortcut: None,
            action: CommandAction::SelectLayout(layout.id.unique),
        });
    }

    let mut markets: Vec<TickerInfo> = ctx
        .tickers
        .values()
        .filter_map(|ticker_info| *ticker_info)
        .collect();
    markets.sort_by_cached_key(|ticker_info| {
        let (symbol, _) = ticker_info.ticker.display_symbol_and_type();
        let (raw_symbol, _) = ticker_info.ticker.to_full_symbol_and_type();
        (
            symbol.to_ascii_lowercase(),
            ticker_info.ticker.exchange.to_string(),
            raw_symbol,
        )
    });
    for ticker_info in markets {
        let ticker = ticker_info.ticker;
        let (symbol, market_kind) = ticker.display_symbol_and_type();
        entries.push(CommandEntry {
            category: CATEGORY_MARKETS,
            title: symbol,
            subtitle: format!("{} · {}", ticker.exchange.venue(), market_kind),
            shortcut: None,
            action: CommandAction::SwitchMarket(ticker_info),
        });
    }

    let normalized_query = query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ");
    let tokens = normalized_query
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();

    let mut ranked = entries
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            rank_entry(&entry, &normalized_query, &tokens).map(|rank| (rank, index, entry))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, index, _)| (*rank, *index));

    let market_limit = if tokens.is_empty() {
        EMPTY_QUERY_MARKET_LIMIT
    } else {
        QUERY_MARKET_LIMIT
    };
    let mut included_markets = 0usize;

    ranked
        .into_iter()
        .filter_map(|(_, _, entry)| {
            if matches!(&entry.action, CommandAction::SwitchMarket(_)) {
                if included_markets >= market_limit {
                    return None;
                }
                included_markets += 1;
            }
            Some(entry)
        })
        .collect()
}

fn rank_entry(entry: &CommandEntry, normalized_query: &str, tokens: &[String]) -> Option<u8> {
    if tokens.is_empty() {
        return Some(0);
    }

    let category = entry.category.to_lowercase();
    let title = entry.title.to_lowercase();
    let subtitle = entry.subtitle.to_lowercase();
    let haystack = format!("{category} {title} {subtitle}");
    if !tokens.iter().all(|token| haystack.contains(token)) {
        return None;
    }

    let rank = if title == normalized_query {
        0
    } else if title.starts_with(normalized_query) {
        1
    } else if title.contains(normalized_query) {
        2
    } else if category.contains(normalized_query) || subtitle.contains(normalized_query) {
        3
    } else {
        4
    };
    Some(rank)
}

fn content_kind_subtitle(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::CandlestickChart => "Add a candlestick chart pane",
        ContentKind::FootprintChart => "Add a footprint cluster chart pane",
        ContentKind::ShaderHeatmap => "Add a liquidity heatmap chart pane",
        ContentKind::Ladder => "Add a DOM price ladder pane",
        ContentKind::TimeAndSales => "Add a time and sales tape pane",
        ContentKind::GexChart => "Add a GEX options chart pane",
        ContentKind::ComparisonChart => "Add a comparison chart pane",
        ContentKind::NewsTracker => "Add a news tracker pane",
        ContentKind::Starter | ContentKind::HeatmapChart => "Add a chart pane",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::LayoutId;
    use crate::screen::dashboard::Dashboard;
    use exchange::adapter::Exchange;

    struct Fixture {
        layouts: Vec<Layout>,
        tickers: FxHashMap<Ticker, Option<TickerInfo>>,
    }

    impl Fixture {
        fn context(&self) -> PaletteContext<'_> {
            PaletteContext {
                layouts: &self.layouts,
                active_layout: self.layouts.first().map(|layout| layout.id.unique),
                tickers: &self.tickers,
                can_toggle_maximize: false,
                focused_is_maximized: false,
                can_open_indicators: false,
                debug_terminal_enabled: false,
            }
        }
    }

    fn ticker_info(symbol: &str, exchange: Exchange) -> TickerInfo {
        TickerInfo::new(Ticker::new(symbol, exchange), 0.01, 0.001, None)
    }

    fn send(
        palette: &mut CommandPalette,
        message: Message,
        ctx: &PaletteContext<'_>,
    ) -> Option<CommandAction> {
        let (task, action) = palette.update(message, ctx);
        drop(task);
        action
    }

    fn fixture_with_tickers(tickers: Vec<TickerInfo>) -> Fixture {
        let mut ticker_map = FxHashMap::default();
        for info in tickers {
            ticker_map.insert(info.ticker, Some(info));
        }

        let first_id = Uuid::new_v4();
        let second_id = Uuid::new_v4();
        let layouts = vec![
            Layout {
                id: LayoutId {
                    unique: first_id,
                    name: "Main Layout".to_string(),
                },
                market: None,
                template_source: None,
                dashboard: Dashboard::empty(first_id),
            },
            Layout {
                id: LayoutId {
                    unique: second_id,
                    name: "Options Layout".to_string(),
                },
                market: None,
                template_source: None,
                dashboard: Dashboard::empty(second_id),
            },
        ];

        Fixture {
            layouts,
            tickers: ticker_map,
        }
    }

    #[test]
    fn palette_list_height_scales_with_viewport_and_stays_compact() {
        let tall_720 = palette_list_height(24, 720.0);
        let tall_1080 = palette_list_height(24, 1080.0);
        let tall_1440 = palette_list_height(24, 1440.0);

        assert!(tall_720 > 0.0);
        assert_eq!(tall_720, 720.0 * 0.70 - CARD_CHROME_HEIGHT);
        assert!(tall_1080 > tall_720);
        assert!(tall_1440 > tall_1080);
        assert_eq!(tall_1440, CARD_MAX_LIST_HEIGHT);
        for (viewport, list_height) in [(720.0, tall_720), (1080.0, tall_1080), (1440.0, tall_1440)]
        {
            assert!(
                list_height + CARD_CHROME_HEIGHT <= viewport,
                "palette must not overflow {viewport} px"
            );
        }

        assert_eq!(palette_list_height(2, 1080.0), 2.0 * ENTRY_HEIGHT);
        assert_eq!(palette_list_height(0, 1080.0), EMPTY_LIST_HEIGHT);
        assert_eq!(palette_max_list_height(100.0), CARD_MIN_LIST_HEIGHT);
    }

    #[test]
    fn matches_core_actions_case_insensitively_and_across_tokens() {
        let fixture = fixture_with_tickers(vec![ticker_info("BTCUSDT", Exchange::BinanceLinear)]);
        let ctx = fixture.context();

        let settings = matching_entries(&ctx, "sEtTiNgS");
        assert!(
            settings
                .iter()
                .any(|entry| { entry.action == CommandAction::OpenMenu(sidebar::Menu::Settings) })
        );

        let cases = [
            (
                "application network proxy",
                CommandAction::OpenMenu(sidebar::Menu::Network),
            ),
            (
                "audio volume",
                CommandAction::OpenMenu(sidebar::Menu::Audio),
            ),
            ("markets table", CommandAction::ToggleMarkets),
            ("panels debug terminal", CommandAction::ToggleDebugTerminal),
        ];
        for (query, expected) in cases {
            let entries = matching_entries(&ctx, query);
            assert!(
                entries.iter().any(|entry| entry.action == expected),
                "query {query:?} should match {expected:?}"
            );
        }

        for query in ["appearance", "theme"] {
            let entries = matching_entries(&ctx, query);
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.action == CommandAction::OpenAppearance),
                "query {query:?} should match Appearance"
            );
        }
        assert!(
            matching_entries(&ctx, "")
                .iter()
                .all(|entry| entry.title != "Theme Editor"),
            "legacy Theme Editor command must not exist"
        );
        assert!(
            matching_entries(&ctx, "theme editor")
                .iter()
                .all(|entry| entry.title != "Theme Editor"),
            "legacy Theme Editor command must not be searchable"
        );
    }

    #[test]
    fn matches_views_presets_and_layouts() {
        let fixture = fixture_with_tickers(Vec::new());
        let ctx = fixture.context();

        for kind in ContentKind::ADDABLE {
            let entries = matching_entries(&ctx, &kind.to_string());
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.action == CommandAction::AddView(kind)),
                "view {kind} should match its title"
            );
        }

        for preset in WorkspacePreset::ALL {
            let entries = matching_entries(&ctx, &preset.name().to_lowercase());
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.action == CommandAction::CreatePreset(preset)),
                "preset {} should match its name",
                preset.name()
            );
        }

        for layout in &fixture.layouts {
            let entries = matching_entries(&ctx, &layout.id.name);
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.action == CommandAction::SelectLayout(layout.id.unique)),
                "layout {} should match its name",
                layout.id.name
            );
        }
    }

    #[test]
    fn matches_markets_and_caps_large_result_sets() {
        let mut tickers = vec![ticker_info("BTCUSDT", Exchange::BinanceLinear)];
        for index in 0..40 {
            tickers.push(ticker_info(
                &format!("SYM{index:02}USDT"),
                Exchange::BinanceLinear,
            ));
        }
        let fixture = fixture_with_tickers(tickers);
        let ctx = fixture.context();

        let btc = ctx
            .tickers
            .values()
            .filter_map(|info| *info)
            .find(|info| info.ticker.to_full_symbol_and_type().0 == "BTCUSDT")
            .expect("fixture should include BTCUSDT");
        let btc_matches = matching_entries(&ctx, "btc");
        assert!(
            btc_matches
                .iter()
                .any(|entry| entry.action == CommandAction::SwitchMarket(btc))
        );

        let market_matches = matching_entries(&ctx, "BINANCE usdt");
        let market_entries = market_matches
            .iter()
            .filter(|entry| matches!(&entry.action, CommandAction::SwitchMarket(_)))
            .collect::<Vec<_>>();
        assert_eq!(market_entries.len(), QUERY_MARKET_LIMIT);
        assert_eq!(market_entries[0].title, "BTCUSDT");
    }

    #[test]
    fn empty_query_shows_core_sections_without_ticker_dump() {
        let mut tickers = Vec::new();
        for index in 0..40 {
            tickers.push(ticker_info(
                &format!("SYM{index:02}USDT"),
                Exchange::BinanceLinear,
            ));
        }
        let fixture = fixture_with_tickers(tickers);
        let ctx = fixture.context();
        let entries = matching_entries(&ctx, "");

        assert!(
            entries
                .iter()
                .any(|entry| entry.action == CommandAction::OpenMenu(sidebar::Menu::Settings))
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(&entry.action, CommandAction::AddView(_)))
                .count(),
            ContentKind::ADDABLE.len()
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(&entry.action, CommandAction::CreatePreset(_)))
                .count(),
            WorkspacePreset::ALL.len()
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(&entry.action, CommandAction::SelectLayout(_)))
                .count(),
            fixture.layouts.len()
        );

        let market_count = entries
            .iter()
            .filter(|entry| matches!(&entry.action, CommandAction::SwitchMarket(_)))
            .count();
        assert_eq!(market_count, EMPTY_QUERY_MARKET_LIMIT);
        assert!(market_count < fixture.tickers.len());
    }

    #[test]
    fn move_selection_wraps_and_execute_selected_runs_highlighted_action() {
        let fixture = fixture_with_tickers(vec![ticker_info("BTCUSDT", Exchange::BinanceLinear)]);
        let ctx = fixture.context();
        let mut palette = CommandPalette::default();

        assert_eq!(send(&mut palette, Message::Toggle, &ctx), None);
        assert!(palette.is_open());

        let count = matching_entries(&ctx, "").len();
        assert!(count > 2);

        let _ = send(&mut palette, Message::MoveSelection(-1), &ctx);
        assert_eq!(palette.selected, count - 1);
        let _ = send(&mut palette, Message::MoveSelection(1), &ctx);
        assert_eq!(palette.selected, 0);
        let _ = send(
            &mut palette,
            Message::MoveSelection(count as isize + 2),
            &ctx,
        );
        assert_eq!(palette.selected, 2);

        let _ = send(
            &mut palette,
            Message::QueryChanged("settings".to_string()),
            &ctx,
        );
        assert_eq!(palette.selected, 0);
        let action = send(&mut palette, Message::ExecuteSelected, &ctx);
        assert_eq!(
            action,
            Some(CommandAction::OpenMenu(sidebar::Menu::Settings))
        );
        assert!(!palette.is_open());

        let _ = send(&mut palette, Message::Toggle, &ctx);
        let _ = send(&mut palette, Message::QueryChanged("btc".to_string()), &ctx);
        let _ = send(&mut palette, Message::MoveSelection(-1), &ctx);
        let _ = send(&mut palette, Message::Toggle, &ctx);
        assert!(!palette.is_open());
        assert!(palette.query.is_empty());
        assert_eq!(palette.selected, 0);
    }

    #[test]
    fn execute_closes_palette_and_returns_action() {
        let fixture = fixture_with_tickers(Vec::new());
        let ctx = fixture.context();
        let mut palette = CommandPalette::default();

        let _ = send(&mut palette, Message::Toggle, &ctx);
        assert!(palette.is_open());
        let action = send(
            &mut palette,
            Message::Execute(CommandAction::ToggleMarkets),
            &ctx,
        );
        assert_eq!(action, Some(CommandAction::ToggleMarkets));
        assert!(!palette.is_open());
    }

    #[test]
    fn conditional_commands_appear_only_when_enabled() {
        let fixture = fixture_with_tickers(vec![ticker_info("BTCUSDT", Exchange::BinanceLinear)]);
        let disabled = fixture.context();
        let entries = matching_entries(&disabled, "");
        assert!(!entries.iter().any(|entry| matches!(
            entry.action,
            CommandAction::ToggleFocusedPaneMaximize | CommandAction::OpenFocusedPaneIndicators
        )));
        assert!(matching_entries(&disabled, "maximize").is_empty());
        assert!(matching_entries(&disabled, "indicators").is_empty());

        let mut maximize_ctx = fixture.context();
        maximize_ctx.can_toggle_maximize = true;
        let maximize_entries = matching_entries(&maximize_ctx, "maximize");
        assert!(
            maximize_entries
                .iter()
                .any(|entry| entry.action == CommandAction::ToggleFocusedPaneMaximize)
        );
        assert_eq!(maximize_entries[0].title, "Maximize Active Pane");

        maximize_ctx.focused_is_maximized = true;
        let restore_entries = matching_entries(&maximize_ctx, "restore");
        assert!(
            restore_entries
                .iter()
                .any(|entry| entry.action == CommandAction::ToggleFocusedPaneMaximize)
        );
        assert_eq!(restore_entries[0].title, "Restore Active Pane");
        assert!(
            !matching_entries(&maximize_ctx, "maximize")
                .iter()
                .any(|entry| entry.action == CommandAction::ToggleFocusedPaneMaximize)
        );

        let mut indicators_ctx = fixture.context();
        indicators_ctx.can_open_indicators = true;
        let indicator_entries = matching_entries(&indicators_ctx, "indicators");
        assert!(
            indicator_entries
                .iter()
                .any(|entry| entry.action == CommandAction::OpenFocusedPaneIndicators)
        );
    }
}
