//! Global application shell: compact header, data-health status bar, and
//! pure formatting helpers. Every displayed metric comes from real runtime
//! state supplied by the caller.

use std::borrow::Cow;

use crate::{
    Message,
    market_service::ConnectivityPhase,
    screen::dashboard::{self, DashboardHealthSummary},
    style::{self, UiTokens, icon_text, radius, sizing, spacing, text_size},
};
use exchange::{
    TickerInfo, TickerStats,
    adapter::{MarketKind, Venue},
    unit::{MinTicksize, Price},
};
use iced::{
    Alignment, Border, Color, Element, Length, Theme, padding,
    widget::{
        Space, button, column, container, container::Style as ContainerStyle, responsive, row,
        rule, space, svg, text, text::Style as TextStyle,
    },
};

static BRAND_MARK_SVG_HANDLE: std::sync::OnceLock<svg::Handle> = std::sync::OnceLock::new();

fn brand_mark_handle() -> svg::Handle {
    BRAND_MARK_SVG_HANDLE
        .get_or_init(|| svg::Handle::from_memory(BRAND_MARK_SVG))
        .clone()
}

const BRAND_MARK_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20" fill="none"><path d="M2.6 9.8C4 9.8 4.6 5.6 6.2 5.6C7.8 5.6 8.4 13.2 10 13.2C11.6 13.2 12.2 7.2 13.8 7.2C15.2 7.2 15.9 9.8 17.4 9.8" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.6 14.4C4 14.4 4.8 12.2 6.4 12.2C8 12.2 8.5 15.2 10.1 15.2C11.7 15.2 12.4 13 14 13C15.2 13 15.9 14.4 17.4 14.4" stroke="#ffffff" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" opacity="0.55"/></svg>"##;

/// Borrowed state needed to render the global header for the main window.
pub struct HeaderContext<'a> {
    /// Name of the active workspace layout.
    pub layout_name: &'a str,
    /// Active market selected from the focused compatible pane, or the first
    /// compatible pane for display when no pane is focused.
    pub active_market: Option<TickerInfo>,
    /// Component title of the pane that supplies `active_market`.
    pub active_pane_title: Option<&'static str>,
    /// Real cached ticker stats for the active market, when available.
    pub ticker_stats: Option<TickerStats>,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
    /// True while any sidebar/popover menu is open, to suppress trigger tooltips.
    pub menu_open: bool,
}

/// State needed to render the compact bottom status bar.
pub struct StatusBarContext<'a> {
    pub health: DashboardHealthSummary,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
    pub offline_reason: Option<&'a str>,
    pub debug_terminal_enabled: bool,
    pub active_venue: Option<Venue>,
    pub now_utc: Option<chrono::DateTime<chrono::Utc>>,
}

fn toggle_market_switcher_message() -> Message {
    Message::MarketSwitcher(crate::modal::market_switcher::Message::Toggle)
}

fn open_sidebar_menu(menu: data::sidebar::Menu) -> Message {
    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(Some(menu)))
}

fn phase_color(phase: ConnectivityPhase, tokens: UiTokens) -> Color {
    match phase {
        ConnectivityPhase::Online => tokens.positive,
        ConnectivityPhase::Connecting => tokens.highlight,
        ConnectivityPhase::Offline => tokens.negative,
    }
}

fn rounded_price_change(change: f32) -> f32 {
    (change * 100.0).round() / 100.0
}

/// Formats a percentage change with an explicit sign (for example `+2.14%`
/// or `-0.85%`). Non-finite inputs render as an em dash rather than a
/// fabricated number.
pub fn format_price_change(change: f32) -> String {
    if !change.is_finite() {
        return "--".to_string();
    }

    let rounded = rounded_price_change(change);
    if rounded > 0.0 {
        format!("+{rounded:.2}%")
    } else if rounded < 0.0 {
        format!("{rounded:.2}%")
    } else {
        "+0.00%".to_string()
    }
}

/// Formats the minimal header connection label. The real stream ratio is shown
/// only while streams are missing; connected, connecting, and offline states
/// stay compact so the header indicator does not compete with search.
pub fn format_connectivity_label(
    phase: ConnectivityPhase,
    connected: usize,
    expected: usize,
) -> String {
    match phase {
        ConnectivityPhase::Online if expected > 0 && connected < expected => {
            format!("Live ({connected}/{expected})")
        }
        ConnectivityPhase::Online => "Live".to_string(),
        ConnectivityPhase::Connecting => "Connecting".to_string(),
        ConnectivityPhase::Offline => "Offline".to_string(),
    }
}

/// Formats the status-bar feed label with the real stream ratio or the real
/// offline reason when available.
pub fn format_feed_status_label(
    phase: ConnectivityPhase,
    connected: usize,
    expected: usize,
    offline_reason: Option<&str>,
) -> String {
    match phase {
        ConnectivityPhase::Online if expected > 0 && connected < expected => {
            format!("Connected · {connected}/{expected} streams")
        }
        ConnectivityPhase::Online => "Connected".to_string(),
        ConnectivityPhase::Connecting if expected > 0 => {
            format!("Connecting · {connected}/{expected}")
        }
        ConnectivityPhase::Connecting => "Connecting".to_string(),
        ConnectivityPhase::Offline => match offline_reason
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        {
            Some(reason) => format!("Offline · {reason}"),
            None => "Offline".to_string(),
        },
    }
}

/// Formats the real data-activity badge from backfill and pane loading state.
pub fn format_data_activity_label(
    pending_backfills: usize,
    loading_panes: usize,
    reconnecting_panes: usize,
) -> String {
    if pending_backfills > 0 {
        format!("Backfilling {pending_backfills}")
    } else {
        let active_loads = loading_panes.saturating_add(reconnecting_panes);
        if active_loads > 0 {
            format!("Loading {active_loads}")
        } else {
            "Backfill complete".to_string()
        }
    }
}

/// Formats the warning pill label when stale or blocked panes exist.
pub fn format_warning_label(stale_panes: usize, blocked_panes: usize) -> Option<String> {
    let mut parts = Vec::new();
    if stale_panes > 0 {
        parts.push(format!("Stale {stale_panes}"));
    }
    if blocked_panes > 0 {
        parts.push(format!("Blocked {blocked_panes}"));
    }

    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Formats the market type tag shown next to the active symbol.
pub fn format_market_tag(market_kind: MarketKind) -> &'static str {
    match market_kind {
        MarketKind::Spot => "SPOT",
        MarketKind::LinearPerps | MarketKind::InversePerps => "PERP",
    }
}

/// Formats a price with the instrument's real tick precision.
pub fn format_mark_price(price: Price, precision: MinTicksize) -> String {
    price.to_string(precision)
}

/// Debug terminal toggle label.
pub fn format_logs_label(_enabled: bool) -> &'static str {
    "Logs"
}

/// Formats a UTC timestamp as local wall-clock time (`HH:MM:SS`).
pub fn format_local_time(now: chrono::DateTime<chrono::Utc>) -> String {
    now.with_timezone(&chrono::Local)
        .format("%H:%M:%S")
        .to_string()
}

/// Formats a UTC timestamp as UTC wall-clock time (`HH:MM:SS`).
pub fn format_utc_time(now: chrono::DateTime<chrono::Utc>) -> String {
    now.format("%H:%M:%S").to_string()
}

fn status_dot_element<'a>(phase: ConnectivityPhase, size: f32) -> Element<'a, crate::Message> {
    container(
        Space::new()
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .style(move |theme: &Theme| {
        style::controls::status_dot(phase_color(phase, UiTokens::from_theme(theme)), size)
    })
    .into()
}

fn status_icon<'a>(
    icon: style::icons::UiIcon,
    color: impl Fn(&Theme) -> Color + 'static,
) -> Element<'a, crate::Message> {
    container(style::icons::ui_icon_styled(icon, sizing::ICON_XS, color))
        .width(Length::Fixed(f32::from(sizing::ICON_XS)))
        .height(Length::Fixed(f32::from(sizing::ICON_XS)))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

fn quick_icon_button(
    icon: style::icons::UiIcon,
    tooltip_label: &'static str,
    message: Message,
    suppressed: bool,
) -> Element<'static, crate::Message> {
    let content = container(style::icons::ui_icon(icon, sizing::ICON_MD))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let button = button(content)
        .width(Length::Fixed(sizing::CONTROL_MD))
        .height(Length::Fixed(sizing::CONTROL_MD))
        .padding(0)
        .style(|theme, status| style::controls::icon_button(theme, status, false))
        .on_press(message);

    crate::widget::tooltip_suppressed(
        button,
        Some(tooltip_label),
        iced::widget::tooltip::Position::Bottom,
        std::time::Duration::ZERO,
        suppressed,
    )
}

fn clock_label<'a>(prefix: &'static str, time: String) -> Element<'a, crate::Message> {
    row![
        text(prefix)
            .font(style::AZERET_MONO)
            .size(text_size::SMALL)
            .style(style::muted_text),
        text(time)
            .font(style::AZERET_MONO)
            .size(text_size::SMALL)
            .style(style::secondary_text),
    ]
    .spacing(0.0)
    .align_y(Alignment::Center)
    .into()
}

fn divider_rule(theme: &Theme) -> iced::widget::rule::Style {
    iced::widget::rule::Style {
        color: UiTokens::from_theme(theme).divider,
        radius: iced::border::Radius::default(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

fn price_change_text_style(change: f32) -> impl Fn(&Theme) -> TextStyle {
    move |theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        let rounded = rounded_price_change(change);
        let color = if rounded > 0.0 {
            tokens.positive
        } else if rounded < 0.0 {
            tokens.negative
        } else {
            tokens.text_secondary
        };
        TextStyle { color: Some(color) }
    }
}

fn header_surface(theme: &Theme) -> ContainerStyle {
    let tokens = UiTokens::from_theme(theme);
    ContainerStyle {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.header_bg.into()),
        ..Default::default()
    }
}

fn status_bar_surface(theme: &Theme) -> ContainerStyle {
    let tokens = UiTokens::from_theme(theme);
    ContainerStyle {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.app_bg.into()),
        ..Default::default()
    }
}

fn vertical_divider<'a>(height: f32) -> Element<'a, crate::Message> {
    container(
        Space::new()
            .width(Length::Fixed(1.0))
            .height(Length::Fixed(height)),
    )
    .width(Length::Fixed(1.0))
    .height(Length::Fixed(height))
    .style(|theme: &Theme| ContainerStyle {
        background: Some(UiTokens::from_theme(theme).divider.into()),
        ..Default::default()
    })
    .into()
}

/// Renders the global header for the main window.
///
/// The header content row is `sizing::HEADER_HEIGHT` tall; macOS adds the
/// native `TITLE_PADDING_TOP` above it so the brand and controls clear the
/// full-size titlebar traffic lights without a duplicated center title row.
pub fn header_view<'a>(ctx: HeaderContext<'a>) -> Element<'a, crate::Message> {
    let HeaderContext {
        layout_name,
        active_market,
        active_pane_title,
        ticker_stats,
        connectivity_phase,
        connected_streams,
        expected_streams,
        menu_open,
    } = ctx;
    let _ = active_pane_title;

    let brand_mark = container(svg(brand_mark_handle()).width(20.0).height(20.0).style(
        |theme: &Theme, _| svg::Style {
            color: Some(UiTokens::from_theme(theme).text_primary),
        },
    ))
    .width(Length::Fixed(20.0))
    .height(Length::Fixed(sizing::CONTROL_MD))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);

    let brand = row![
        brand_mark,
        text("FLOWDEPTH")
            .font(style::UI_FONT_SEMIBOLD)
            .size(text_size::BRAND)
            .style(style::title_text),
    ]
    .height(Length::Fixed(sizing::CONTROL_MD))
    .spacing(spacing::XS + 2.0)
    .align_y(Alignment::Center);

    let layout_button = button(
        row![
            text(layout_name)
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::BODY)
                .style(style::title_text),
            style::icons::ui_icon(style::icons::UiIcon::ChevronDown, sizing::ICON_XS),
        ]
        .spacing(spacing::XS + 1.0)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(sizing::CONTROL_MD))
    .padding(padding::left(spacing::SM).right(spacing::SM))
    .style(style::controls::standard_button)
    .on_press(open_sidebar_menu(data::sidebar::Menu::Layout));
    let layout_dropdown = crate::widget::tooltip_suppressed(
        layout_button,
        Some("Workspaces"),
        iced::widget::tooltip::Position::Bottom,
        std::time::Duration::ZERO,
        menu_open,
    );

    let market_tooltip = "Workspace market: switches all workspace-following panes";
    let (market_button, price_readout): (
        Element<'a, crate::Message>,
        Option<Element<'a, crate::Message>>,
    ) = if let Some(ticker_info) = active_market {
        let (symbol, market_kind) = ticker_info.ticker.display_symbol_and_type();
        let venue = ticker_info.ticker.exchange.venue();
        let market_tag = format_market_tag(market_kind);

        let market_button = button(
            row![
                text(symbol)
                    .font(style::UI_FONT_MEDIUM)
                    .size(text_size::BODY)
                    .style(style::title_text),
                container(
                    text(market_tag)
                        .font(style::UI_FONT_SEMIBOLD)
                        .size(text_size::META)
                        .style(style::secondary_text),
                )
                .padding(padding::top(1.0).bottom(1.0).left(4.0).right(4.0))
                .style(|theme: &Theme| {
                    style::controls::badge(theme, style::controls::BadgeTone::Neutral)
                }),
                icon_text(style::venue_icon(venue), sizing::ICON_XS).style(style::secondary_text),
                text(venue.to_string())
                    .font(style::UI_FONT_MEDIUM)
                    .size(text_size::SMALL)
                    .style(style::title_text),
                style::icons::ui_icon(style::icons::UiIcon::ChevronDown, sizing::ICON_XS),
            ]
            .spacing(spacing::XS + 1.0)
            .align_y(Alignment::Center),
        )
        .height(Length::Fixed(sizing::CONTROL_MD))
        .padding(padding::left(spacing::SM).right(spacing::SM))
        .style(style::controls::standard_button)
        .on_press(toggle_market_switcher_message());

        let market_button = crate::widget::tooltip::SmartTooltip::new(
            market_button,
            container(text(market_tooltip))
                .style(style::tooltip)
                .padding(8),
            iced::widget::tooltip::Position::Bottom,
        )
        .delay(crate::widget::DEFAULT_TOOLTIP_DELAY)
        .suppressed(menu_open)
        .into();

        let price_readout = ticker_stats.map(|stats| {
            container(
                row![
                    text(format_mark_price(
                        stats.mark_price,
                        ticker_info.min_ticksize,
                    ))
                    .font(style::AZERET_MONO)
                    .size(text_size::SECTION)
                    .style(style::title_text),
                    text(format_price_change(stats.daily_price_chg))
                        .font(style::AZERET_MONO)
                        .size(text_size::SECTION)
                        .style(price_change_text_style(stats.daily_price_chg)),
                ]
                .spacing(spacing::SM)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(sizing::CONTROL_MD))
            .align_y(Alignment::Center)
            .into()
        });

        (market_button, price_readout)
    } else {
        let select_button = button(
            row![
                style::icons::ui_icon(style::icons::UiIcon::Globe, sizing::ICON_XS),
                text("Select market")
                    .font(style::UI_FONT_MEDIUM)
                    .size(text_size::SMALL)
                    .style(style::title_text),
                style::icons::ui_icon(style::icons::UiIcon::ChevronDown, sizing::ICON_XS),
            ]
            .spacing(spacing::XS + 1.0)
            .align_y(Alignment::Center),
        )
        .height(Length::Fixed(sizing::CONTROL_MD))
        .padding(padding::left(spacing::SM).right(spacing::SM))
        .style(style::controls::standard_button)
        .on_press(toggle_market_switcher_message());

        let select_button = crate::widget::tooltip::SmartTooltip::new(
            select_button,
            container(text(market_tooltip))
                .style(style::tooltip)
                .padding(8),
            iced::widget::tooltip::Position::Bottom,
        )
        .delay(crate::widget::DEFAULT_TOOLTIP_DELAY)
        .suppressed(menu_open)
        .into();

        (select_button, None)
    };

    let connection_label =
        format_connectivity_label(connectivity_phase, connected_streams, expected_streams);
    let connection_status = button(
        row![
            status_dot_element(connectivity_phase, 6.0),
            text(connection_label)
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::SMALL)
                .style(style::title_text),
        ]
        .spacing(spacing::XS + 1.0)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(sizing::CONTROL_MD))
    .padding(padding::left(spacing::SM).right(spacing::SM))
    .style(|theme, status| style::controls::icon_button(theme, status, false))
    .on_press(open_sidebar_menu(data::sidebar::Menu::Network));

    let quick_actions: Element<'a, crate::Message> = row![
        quick_icon_button(
            style::icons::UiIcon::Save,
            "Save layout",
            open_sidebar_menu(data::sidebar::Menu::Layout),
            menu_open,
        ),
        quick_icon_button(
            style::icons::UiIcon::Plus,
            "Add view",
            open_sidebar_menu(data::sidebar::Menu::AddView),
            menu_open,
        ),
    ]
    .height(Length::Fixed(sizing::CONTROL_MD))
    .spacing(spacing::XXS)
    .align_y(Alignment::Center)
    .into();

    let search_hint = if cfg!(target_os = "macos") {
        "(Cmd+K)"
    } else {
        "(Ctrl+K)"
    };
    let search: Element<'a, crate::Message> =
        responsive(move |available| -> Element<'a, crate::Message> {
            let width = available.width.min(330.0);
            if width < 96.0 {
                return Space::new().width(Length::Fixed(0.0)).into();
            }

            let (label, show_hint) = if width >= 320.0 {
                ("Search symbols, panels, or commands...", true)
            } else if width >= 240.0 {
                ("Search symbols, panels...", true)
            } else if width >= 150.0 {
                ("Search...", true)
            } else {
                ("", true)
            };

            let mut content = row![style::icons::ui_icon_muted(
                style::icons::UiIcon::Search,
                sizing::ICON_SM,
            )]
            .spacing(spacing::XS + 1.0)
            .align_y(Alignment::Center);

            if !label.is_empty() {
                content = content.push(
                    text(label)
                        .font(style::UI_FONT_MEDIUM)
                        .size(text_size::SMALL)
                        .style(style::secondary_text),
                );
            }

            if show_hint {
                content = content.push(space::horizontal()).push(
                    container(
                        text(search_hint)
                            .font(style::AZERET_MONO)
                            .size(text_size::TINY)
                            .style(style::secondary_text),
                    )
                    .padding(padding::top(1.0).bottom(1.0).left(4.0).right(4.0))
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

            container(
                button(content)
                    .width(Length::Fixed(width))
                    .height(Length::Fixed(sizing::CONTROL_MD))
                    .padding(padding::left(spacing::SM).right(spacing::SM))
                    .style(style::controls::standard_button)
                    .on_press(Message::CommandPalette(
                        crate::modal::command_palette::Message::Toggle,
                    )),
            )
            .width(Length::Fill)
            .align_x(Alignment::End)
            .clip(true)
            .into()
        })
        .width(Length::Fill)
        .height(Length::Shrink)
        .into();

    let mut header_row = row![brand, layout_dropdown, vertical_divider(18.0)]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);

    header_row = header_row.push(market_button);
    if let Some(price_readout) = price_readout {
        header_row = header_row.push(price_readout);
    }
    header_row = header_row.push(vertical_divider(18.0));

    header_row = header_row
        .push(connection_status)
        .push(vertical_divider(18.0))
        .push(quick_actions)
        .push(space::horizontal())
        .push(search);

    let header_bar = column![
        container(header_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(padding::left(spacing::MD).right(spacing::MD)),
        rule::horizontal(1.0).style(divider_rule),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(sizing::HEADER_HEIGHT));

    container(header_bar)
        .width(Length::Fill)
        .height(Length::Fixed(
            sizing::HEADER_HEIGHT + style::TITLE_PADDING_TOP,
        ))
        .padding(padding::top(style::TITLE_PADDING_TOP))
        .style(header_surface)
        .into()
}

/// Renders the compact data-health status bar for the main window.
pub fn status_bar_view<'a>(ctx: StatusBarContext<'a>) -> Element<'a, crate::Message> {
    let StatusBarContext {
        health,
        connectivity_phase,
        connected_streams,
        expected_streams,
        offline_reason,
        debug_terminal_enabled,
        active_venue,
        now_utc,
    } = ctx;

    let feed_label = format_feed_status_label(
        connectivity_phase,
        connected_streams,
        expected_streams,
        offline_reason,
    );
    let activity_label = format_data_activity_label(
        health.pending_backfills,
        health.loading_panes,
        health.reconnecting_panes,
    );
    let activity_active =
        health.pending_backfills > 0 || health.loading_panes > 0 || health.reconnecting_panes > 0;
    let activity_icon = status_icon(
        if activity_active {
            style::icons::UiIcon::Refresh
        } else {
            style::icons::UiIcon::CheckCircle
        },
        move |theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            if activity_active {
                tokens.highlight
            } else {
                tokens.positive
            }
        },
    );
    let activity_style = move |theme: &Theme| TextStyle {
        color: Some({
            let tokens = UiTokens::from_theme(theme);
            if activity_active {
                tokens.highlight
            } else {
                tokens.positive
            }
        }),
    };

    let warning_badge: Option<Element<'a, crate::Message>> =
        format_warning_label(health.stale_panes, health.blocked_panes).map(|label| {
            container(
                row![
                    status_icon(style::icons::UiIcon::AlertTriangle, |theme: &Theme| {
                        UiTokens::from_theme(theme).warning
                    }),
                    text(label)
                        .font(style::UI_FONT_MEDIUM)
                        .size(text_size::SMALL)
                        .style(style::title_text),
                ]
                .spacing(spacing::XS)
                .align_y(Alignment::Center),
            )
            .padding(padding::top(1.0).bottom(1.0).left(6.0).right(6.0))
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                ContainerStyle {
                    background: Some(tokens.highlight_subtle.into()),
                    border: Border {
                        radius: radius::SM.into(),
                        width: 1.0,
                        color: tokens.highlight,
                    },
                    ..Default::default()
                }
            })
            .into()
        });

    let terminal_icon = status_icon(style::icons::UiIcon::Terminal, move |theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        if debug_terminal_enabled {
            tokens.accent
        } else {
            tokens.text_muted
        }
    });
    let logs_button = button(
        row![
            terminal_icon,
            text(format_logs_label(debug_terminal_enabled))
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::SMALL)
                .style(move |theme: &Theme| TextStyle {
                    color: Some(if debug_terminal_enabled {
                        UiTokens::from_theme(theme).accent
                    } else {
                        UiTokens::from_theme(theme).text_secondary
                    }),
                }),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(sizing::CONTROL_SM))
    .padding(padding::left(6.0).right(6.0))
    .style(move |theme, status| style::controls::icon_button(theme, status, debug_terminal_enabled))
    .on_press(Message::ToggleDebugTerminal(!debug_terminal_enabled));

    let now = now_utc.unwrap_or_else(chrono::Utc::now);
    let local_time = format_local_time(now);
    let utc_time = format_utc_time(now);

    let mut bar_row = row![].spacing(spacing::SM).align_y(Alignment::Center);

    if let Some(venue) = active_venue {
        bar_row = bar_row
            .push(icon_text(style::venue_icon(venue), sizing::ICON_XS).style(style::secondary_text))
            .push(
                text(venue.to_string())
                    .font(style::UI_FONT_MEDIUM)
                    .size(text_size::SMALL)
                    .style(style::title_text),
            );
    }

    bar_row = bar_row
        .push(status_dot_element(connectivity_phase, 6.0))
        .push(
            text(feed_label)
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::SMALL)
                .style(style::title_text),
        )
        .push(vertical_divider(14.0))
        .push(activity_icon)
        .push(
            text(activity_label)
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::SMALL)
                .style(activity_style),
        );

    if let Some(warning_badge) = warning_badge {
        bar_row = bar_row.push(warning_badge);
    }

    bar_row = bar_row
        .push(space::horizontal())
        .push(logs_button)
        .push(vertical_divider(14.0))
        .push(clock_label("Local ", local_time))
        .push(vertical_divider(14.0))
        .push(clock_label("UTC ", utc_time));

    let status_bar = column![
        rule::horizontal(1.0).style(divider_rule),
        container(bar_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(padding::left(spacing::MD).right(spacing::MD)),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(sizing::STATUS_BAR_HEIGHT));

    container(status_bar)
        .width(Length::Fill)
        .height(Length::Fixed(sizing::STATUS_BAR_HEIGHT))
        .style(status_bar_surface)
        .into()
}

const UPDATE_BANNER_HEIGHT: f32 = 32.0;

fn update_banner_surface(theme: &Theme) -> ContainerStyle {
    let tokens = UiTokens::from_theme(theme);
    ContainerStyle {
        text_color: Some(tokens.text_primary),
        background: Some(
            data::config::theme::mix_color(tokens.elevated_bg, tokens.accent_subtle, 0.35).into(),
        ),
        ..Default::default()
    }
}

/// Renders the discreet update notification banner shown below the header
/// when a newer release is available and has not been dismissed.
pub fn update_banner_view<'a>(
    update: &'a crate::update::AvailableUpdate,
) -> Element<'a, crate::Message> {
    let downloadable =
        update.availability == crate::update::ReleaseAvailability::DownloadableRelease;
    let icon = style::icons::ui_icon(
        if downloadable {
            style::icons::UiIcon::Download
        } else {
            style::icons::UiIcon::Info
        },
        sizing::ICON_XS,
    );
    let mut summary = format!(
        "{} → {}",
        update.installed_version, update.available_version
    );
    if update.availability == crate::update::ReleaseAvailability::SourceTagOnly {
        summary.push_str(" · Source tag only · no binary release");
    }

    let mut banner_row = row![
        icon,
        text(summary)
            .font(style::UI_FONT_MEDIUM)
            .size(text_size::SMALL)
            .style(style::title_text),
        container(
            text(update.channel.label())
                .font(style::UI_FONT_MEDIUM)
                .size(text_size::META)
                .style(style::secondary_text),
        )
        .padding(padding::top(1.0).bottom(1.0).left(6.0).right(6.0))
        .style(|theme: &Theme| style::controls::badge(theme, style::controls::BadgeTone::Neutral)),
        space::horizontal(),
        button(
            container(
                text("View release")
                    .font(style::UI_FONT_MEDIUM)
                    .size(text_size::SMALL)
                    .align_y(Alignment::Center),
            )
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .height(Length::Fixed(sizing::CONTROL_SM))
        .padding([0.0, 8.0])
        .style(style::controls::standard_button)
        .on_press(Message::OpenUrlRequested(Cow::Owned(
            update.release_url.clone(),
        ))),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    if downloadable && let Some(url) = &update.download_url {
        banner_row = banner_row.push(
            button(
                container(
                    text("Download")
                        .font(style::UI_FONT_MEDIUM)
                        .size(text_size::SMALL)
                        .align_y(Alignment::Center),
                )
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(sizing::CONTROL_SM))
            .padding([0.0, 8.0])
            .style(style::controls::standard_button)
            .on_press(Message::OpenUrlRequested(Cow::Owned(url.clone()))),
        );
    }

    let dismiss = button(
        container(style::icons::ui_icon(
            style::icons::UiIcon::Close,
            sizing::ICON_XS,
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(sizing::CONTROL_SM))
    .height(Length::Fixed(sizing::CONTROL_SM))
    .padding(0)
    .style(|theme, status| style::controls::icon_button(theme, status, false))
    .on_press(Message::DismissUpdateNotification(update.tag_name.clone()));
    banner_row = banner_row.push(dismiss);

    let bar = column![
        container(banner_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(padding::left(spacing::MD).right(spacing::MD)),
        rule::horizontal(1.0).style(divider_rule),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(UPDATE_BANNER_HEIGHT));

    container(bar)
        .width(Length::Fill)
        .height(Length::Fixed(UPDATE_BANNER_HEIGHT))
        .style(update_banner_surface)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::adapter::Exchange;

    #[test]
    fn price_change_formats_explicit_sign_and_precision() {
        assert_eq!(format_price_change(2.14), "+2.14%");
        assert_eq!(format_price_change(-0.85), "-0.85%");
        assert_eq!(format_price_change(0.0), "+0.00%");
        assert_eq!(format_price_change(-0.0), "+0.00%");
        assert_eq!(format_price_change(12.346), "+12.35%");
        assert_eq!(format_price_change(-12.346), "-12.35%");
        assert_eq!(format_price_change(-0.001), "+0.00%");
        assert_eq!(format_price_change(f32::NAN), "--");
        assert_eq!(format_price_change(f32::INFINITY), "--");
        assert_eq!(format_price_change(f32::NEG_INFINITY), "--");
    }

    #[test]
    fn connectivity_label_shows_real_ratio_only_when_streams_are_missing() {
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Online, 4, 4),
            "Live"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Online, 2, 4),
            "Live (2/4)"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Connecting, 2, 4),
            "Connecting"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Offline, 0, 4),
            "Offline"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Online, 0, 0),
            "Live"
        );
    }

    #[test]
    fn feed_status_label_uses_real_phase_ratio_and_reason() {
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Online, 4, 4, None),
            "Connected"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Online, 2, 4, None),
            "Connected · 2/4 streams"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Connecting, 2, 4, None),
            "Connecting · 2/4"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Offline, 0, 4, Some("websocket closed")),
            "Offline · websocket closed"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Offline, 0, 4, Some("  ")),
            "Offline"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Offline, 0, 4, None),
            "Offline"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Online, 0, 0, None),
            "Connected"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Connecting, 0, 0, None),
            "Connecting"
        );
    }

    #[test]
    fn data_activity_label_reports_real_backfill_and_loading_counts() {
        assert_eq!(format_data_activity_label(0, 0, 0), "Backfill complete");
        assert_eq!(format_data_activity_label(2, 0, 0), "Backfilling 2");
        assert_eq!(format_data_activity_label(2, 3, 1), "Backfilling 2");
        assert_eq!(format_data_activity_label(0, 3, 0), "Loading 3");
        assert_eq!(format_data_activity_label(0, 0, 2), "Loading 2");
        assert_eq!(format_data_activity_label(0, 1, 2), "Loading 3");
    }

    #[test]
    fn warning_label_requires_stale_or_blocked_panes() {
        assert_eq!(format_warning_label(0, 0), None);
        assert_eq!(format_warning_label(2, 0), Some("Stale 2".to_string()));
        assert_eq!(format_warning_label(0, 1), Some("Blocked 1".to_string()));
        assert_eq!(
            format_warning_label(2, 3),
            Some("Stale 2 · Blocked 3".to_string())
        );
    }

    #[test]
    fn market_tag_is_explicit() {
        assert_eq!(format_market_tag(MarketKind::Spot), "SPOT");
        assert_eq!(format_market_tag(MarketKind::LinearPerps), "PERP");
        assert_eq!(format_market_tag(MarketKind::InversePerps), "PERP");
    }

    #[test]
    fn mark_price_uses_instrument_precision() {
        let min_ticksize = MinTicksize::from(0.01);
        assert_eq!(
            format_mark_price(Price::from_f64(64_250.5), min_ticksize),
            "64250.50"
        );

        let coarse_ticksize = MinTicksize::from(0.1);
        assert_eq!(
            format_mark_price(Price::from_f64(64_250.5), coarse_ticksize),
            "64250.5"
        );
    }

    #[test]
    fn status_bar_labels_are_compact_and_truthful() {
        let now = chrono::DateTime::from_timestamp(1_735_689_600, 0).expect("valid timestamp");
        assert_eq!(format_utc_time(now), "00:00:00");
        assert_eq!(
            format_local_time(now),
            now.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        );
        assert_eq!(format_local_time(now).len(), 8);

        assert_eq!(format_logs_label(false), "Logs");
        assert_eq!(format_logs_label(true), "Logs");
    }

    #[test]
    fn shell_views_render_without_fabricating_missing_stats() {
        let ticker = exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let ticker_info = TickerInfo::new(ticker, 0.01, 0.001, None);
        let summary = DashboardHealthSummary::default();
        let summary_for_status = summary.clone();

        let _header = header_view(HeaderContext {
            layout_name: "Workspace",
            active_market: Some(ticker_info),
            active_pane_title: Some("Candlestick"),
            ticker_stats: None,
            connectivity_phase: ConnectivityPhase::Connecting,
            connected_streams: 2,
            expected_streams: 4,
            menu_open: false,
        });
        let _header_without_market = header_view(HeaderContext {
            layout_name: "Workspace",
            active_market: None,
            active_pane_title: None,
            ticker_stats: None,
            connectivity_phase: ConnectivityPhase::Offline,
            connected_streams: 0,
            expected_streams: 0,
            menu_open: false,
        });
        let _status_bar = status_bar_view(StatusBarContext {
            health: summary_for_status,
            connectivity_phase: ConnectivityPhase::Online,
            connected_streams: 2,
            expected_streams: 4,
            offline_reason: None,
            debug_terminal_enabled: false,
            active_venue: Some(Venue::Binance),
            now_utc: chrono::DateTime::from_timestamp(1_735_689_600, 0),
        });
        let _status_bar_without_venue = status_bar_view(StatusBarContext {
            health: summary,
            connectivity_phase: ConnectivityPhase::Offline,
            connected_streams: 0,
            expected_streams: 4,
            offline_reason: Some("websocket closed"),
            debug_terminal_enabled: true,
            active_venue: None,
            now_utc: None,
        });
    }
}
