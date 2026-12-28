//! Global application shell: compact header, data-health status bar, and
//! pure formatting helpers. Every displayed metric comes from real runtime
//! state supplied by the caller.

use crate::{
    Message,
    market_service::ConnectivityPhase,
    screen::dashboard::{self, DashboardHealthSummary},
    style::{self, Icon, UiTokens, icon_text, radius, sizing, spacing, text_size},
};
use data::layout::pane::LinkGroup;
use exchange::{
    TickerInfo, TickerStats,
    adapter::MarketKind,
    unit::{MinTicksize, Price},
};
use iced::{
    Alignment, Border, Color, Element, Font, Length, Theme, padding,
    widget::{
        Space, button,
        button::{Status as ButtonStatus, Style as ButtonStyle},
        column, container,
        container::Style as ContainerStyle,
        row, rule, space, text,
        text::Style as TextStyle,
    },
};

/// Borrowed state needed to render the global header for the main window.
pub struct HeaderContext<'a> {
    /// Name of the active workspace layout.
    pub layout_name: &'a str,
    /// Active market selected from the focused/linked panes, with its exact
    /// link group (`None` means the pane is intentionally independent).
    pub active_market: Option<(TickerInfo, Option<LinkGroup>)>,
    /// Real cached ticker stats for the active market, when available.
    pub ticker_stats: Option<TickerStats>,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
}

/// State needed to render the compact bottom status bar.
pub struct StatusBarContext<'a> {
    pub health: DashboardHealthSummary,
    pub connectivity_phase: ConnectivityPhase,
    pub connected_streams: usize,
    pub expected_streams: usize,
    pub offline_reason: Option<&'a str>,
    pub timezone: data::UserTimezone,
    pub debug_terminal_enabled: bool,
}

fn toggle_markets_message() -> Message {
    Message::Sidebar(dashboard::sidebar::Message::TickersTable(
        dashboard::tickers_table::Message::ToggleTable,
    ))
}

fn open_sidebar_menu(menu: data::sidebar::Menu) -> Message {
    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(Some(menu)))
}

fn phase_label(phase: ConnectivityPhase) -> &'static str {
    match phase {
        ConnectivityPhase::Online => "Online",
        ConnectivityPhase::Connecting => "Connecting",
        ConnectivityPhase::Offline => "Offline",
    }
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
        return "—".to_string();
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

/// Formats the header connection pill label, appending the real stream ratio
/// only when there are expected streams.
pub fn format_connectivity_label(
    phase: ConnectivityPhase,
    connected: usize,
    expected: usize,
) -> String {
    let label = phase_label(phase);
    if expected > 0 {
        format!("{label} ({connected}/{expected})")
    } else {
        label.to_string()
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
        ConnectivityPhase::Online if expected > 0 => {
            format!("Online · {connected}/{expected} streams")
        }
        ConnectivityPhase::Online => "Online".to_string(),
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
            "Synced".to_string()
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

/// Formats the pane link state explicitly; independent panes are never
/// presented as linked to a group.
pub fn format_link_label(link_group: Option<LinkGroup>) -> String {
    match link_group {
        Some(group) => format!("Link {group}"),
        None => "Independent".to_string(),
    }
}

/// Formats a price with the instrument's real tick precision.
pub fn format_mark_price(price: Price, precision: MinTicksize) -> String {
    price.to_string(precision)
}

/// Short timezone label for the status bar.
pub fn format_timezone_label(timezone: data::UserTimezone) -> &'static str {
    match timezone {
        data::UserTimezone::Utc => "UTC",
        data::UserTimezone::Local => "Local",
    }
}

/// Pane count label with correct pluralization.
pub fn format_pane_count(pane_count: usize) -> String {
    if pane_count == 1 {
        "1 pane".to_string()
    } else {
        format!("{pane_count} panes")
    }
}

/// Debug terminal toggle label.
pub fn format_logs_label(enabled: bool) -> &'static str {
    if enabled { "Logs: On" } else { "Logs" }
}

fn phase_text_style(phase: ConnectivityPhase) -> impl Fn(&Theme) -> TextStyle {
    move |theme: &Theme| TextStyle {
        color: Some(phase_color(phase, UiTokens::from_theme(theme))),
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

fn pill_button_style(theme: &Theme, status: ButtonStatus) -> ButtonStyle {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, text_color) = match status {
        ButtonStatus::Disabled => (tokens.input_bg, tokens.border_subtle, tokens.text_disabled),
        ButtonStatus::Active => (tokens.input_bg, tokens.border_subtle, tokens.text_primary),
        ButtonStatus::Hovered => (
            tokens.accent_subtle,
            tokens.accent_hover,
            tokens.text_primary,
        ),
        ButtonStatus::Pressed => (tokens.selection_bg, tokens.accent, tokens.text_primary),
    };

    ButtonStyle {
        text_color,
        background: Some(background.into()),
        border: Border {
            radius: radius::SM.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

fn connectivity_pill_style(
    theme: &Theme,
    status: ButtonStatus,
    phase: ConnectivityPhase,
) -> ButtonStyle {
    let tokens = UiTokens::from_theme(theme);
    let accent = phase_color(phase, tokens);

    let (background, border_color, text_color) = match status {
        ButtonStatus::Disabled => (tokens.input_bg, tokens.border_subtle, tokens.text_disabled),
        ButtonStatus::Active => (
            tokens.input_bg,
            accent.scale_alpha(0.55),
            tokens.text_primary,
        ),
        ButtonStatus::Hovered => (tokens.accent_subtle, accent, tokens.text_primary),
        ButtonStatus::Pressed => (tokens.selection_bg, accent, tokens.text_primary),
    };

    ButtonStyle {
        text_color,
        background: Some(background.into()),
        border: Border {
            radius: radius::SM.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

fn status_button_style(theme: &Theme, status: ButtonStatus, is_active: bool) -> ButtonStyle {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, text_color) = match status {
        ButtonStatus::Disabled => (tokens.input_bg, tokens.border_subtle, tokens.text_disabled),
        ButtonStatus::Active if is_active => (tokens.accent_subtle, tokens.accent, tokens.accent),
        ButtonStatus::Active => (tokens.input_bg, tokens.border_subtle, tokens.text_secondary),
        ButtonStatus::Hovered if is_active => {
            (tokens.accent_subtle, tokens.accent_hover, tokens.accent)
        }
        ButtonStatus::Hovered => (
            tokens.accent_subtle.scale_alpha(0.7),
            tokens.accent_hover,
            tokens.text_primary,
        ),
        ButtonStatus::Pressed => (tokens.selection_bg, tokens.accent, tokens.text_primary),
    };

    ButtonStyle {
        text_color,
        background: Some(background.into()),
        border: Border {
            radius: radius::SM.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

fn tag_chip<'a>(label: &'a str) -> Element<'a, Message> {
    container(text(label).size(text_size::TINY).style(style::muted_text))
        .padding(padding::top(1.0).bottom(1.0).left(4.0).right(4.0))
        .style(|theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            ContainerStyle {
                background: Some(tokens.input_bg.into()),
                border: Border {
                    radius: radius::XS.into(),
                    width: 1.0,
                    color: tokens.border_subtle,
                },
                ..Default::default()
            }
        })
        .into()
}

fn link_chip<'a>(link_group: Option<LinkGroup>) -> Element<'a, Message> {
    let linked = link_group.is_some();
    let label = format_link_label(link_group);

    container(
        text(label)
            .size(text_size::TINY)
            .style(move |theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                TextStyle {
                    color: Some(if linked {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    }),
                }
            }),
    )
    .padding(padding::top(1.0).bottom(1.0).left(4.0).right(4.0))
    .style(move |theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        ContainerStyle {
            background: if linked {
                Some(tokens.accent_subtle.into())
            } else {
                None
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: if linked {
                    tokens.accent
                } else {
                    tokens.border_default
                },
            },
            ..Default::default()
        }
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
        ticker_stats,
        connectivity_phase,
        connected_streams,
        expected_streams,
    } = ctx;

    let brand_accent = container(
        Space::new()
            .width(Length::Fixed(2.0))
            .height(Length::Fixed(14.0)),
    )
    .style(|theme: &Theme| ContainerStyle {
        background: Some(UiTokens::from_theme(theme).accent.into()),
        border: Border {
            radius: radius::XS.into(),
            ..Default::default()
        },
        ..Default::default()
    });

    let brand = row![
        brand_accent,
        text("FLOWDEPTH")
            .font(Font {
                weight: iced::font::Weight::Bold,
                ..Default::default()
            })
            .size(text_size::SECTION)
            .style(style::title_text),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    let layout_pill = button(
        row![
            icon_text(Icon::Layout, sizing::ICON_SM).style(style::secondary_text),
            text(layout_name)
                .size(text_size::SMALL)
                .style(style::title_text),
        ]
        .spacing(spacing::XS + 1.0)
        .align_y(Alignment::Center),
    )
    .padding(padding::top(3.0).bottom(3.0).left(7.0).right(9.0))
    .style(pill_button_style)
    .on_press(open_sidebar_menu(data::sidebar::Menu::Layout));

    let market_pill: Option<Element<'a, crate::Message>> =
        active_market.map(|(ticker_info, link_group)| {
            let (symbol, market_kind) = ticker_info.ticker.display_symbol_and_type();
            let venue_icon = style::venue_icon(ticker_info.ticker.exchange.venue());
            let market_tag = format_market_tag(market_kind);

            let mut content = row![
                icon_text(venue_icon, sizing::ICON_SM).style(style::secondary_text),
                text(symbol).size(text_size::BODY).style(style::title_text),
                tag_chip(market_tag),
                link_chip(link_group),
            ]
            .spacing(spacing::XS + 2.0)
            .align_y(Alignment::Center);

            if let Some(stats) = ticker_stats {
                content = content
                    .push(
                        style::mono_text(format_mark_price(
                            stats.mark_price,
                            ticker_info.min_ticksize,
                        ))
                        .size(text_size::BODY)
                        .style(style::title_text),
                    )
                    .push(
                        style::mono_text(format_price_change(stats.daily_price_chg))
                            .size(text_size::BODY)
                            .style(price_change_text_style(stats.daily_price_chg)),
                    );
            }

            button(content)
                .padding(padding::top(3.0).bottom(3.0).left(7.0).right(9.0))
                .style(pill_button_style)
                .on_press(toggle_markets_message())
                .into()
        });

    let search_button = button(
        row![
            icon_text(Icon::Search, sizing::ICON_SM).style(style::secondary_text),
            text("Search / Commands")
                .size(text_size::SMALL)
                .style(style::title_text),
            container(
                style::mono_text(if cfg!(target_os = "macos") {
                    "Cmd+K"
                } else {
                    "Ctrl+K"
                })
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
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .padding(padding::top(3.0).bottom(3.0).left(7.0).right(9.0))
    .style(pill_button_style)
    .on_press(Message::CommandPalette(
        crate::modal::command_palette::Message::Toggle,
    ));

    let connection_label =
        format_connectivity_label(connectivity_phase, connected_streams, expected_streams);
    let connection_button = button(
        row![
            text("●")
                .size(9)
                .style(phase_text_style(connectivity_phase)),
            text(connection_label)
                .size(text_size::SMALL)
                .style(style::title_text),
        ]
        .spacing(spacing::XS + 1.0)
        .align_y(Alignment::Center),
    )
    .padding(padding::top(3.0).bottom(3.0).left(7.0).right(9.0))
    .style(move |theme, status| connectivity_pill_style(theme, status, connectivity_phase))
    .on_press(open_sidebar_menu(data::sidebar::Menu::Network));

    let mut header_row = row![brand, layout_pill]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    if let Some(market_pill) = market_pill {
        header_row = header_row.push(market_pill);
    }
    header_row = header_row
        .push(space::horizontal())
        .push(search_button)
        .push(connection_button);

    let header_bar = column![
        container(header_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(padding::left(spacing::MD).right(spacing::MD)),
        rule::horizontal(1.0).style(style::split_ruler),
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
        timezone,
        debug_terminal_enabled,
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

    let activity_badge = container(text(activity_label).size(text_size::SMALL).style(
        move |theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            TextStyle {
                color: Some(if activity_active {
                    tokens.highlight
                } else {
                    tokens.text_secondary
                }),
            }
        },
    ))
    .padding(padding::top(1.0).bottom(1.0).left(6.0).right(6.0))
    .style(move |theme: &Theme| {
        let tokens = UiTokens::from_theme(theme);
        ContainerStyle {
            background: Some(
                if activity_active {
                    tokens.highlight_subtle
                } else {
                    tokens.input_bg
                }
                .into(),
            ),
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: if activity_active {
                    tokens.highlight.scale_alpha(0.75)
                } else {
                    tokens.border_subtle
                },
            },
            ..Default::default()
        }
    });

    let warning_label = format_warning_label(health.stale_panes, health.blocked_panes);

    let logs_label = format_logs_label(debug_terminal_enabled);
    let logs_button = button(
        text(logs_label)
            .size(text_size::SMALL)
            .style(style::title_text),
    )
    .padding(padding::top(1.0).bottom(1.0).left(6.0).right(6.0))
    .style(move |theme, status| status_button_style(theme, status, debug_terminal_enabled))
    .on_press(Message::ToggleDebugTerminal(!debug_terminal_enabled));

    let mut bar_row = row![
        text("●")
            .size(8)
            .style(phase_text_style(connectivity_phase)),
        text(feed_label)
            .size(text_size::SMALL)
            .style(style::title_text),
        activity_badge,
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    if let Some(warning_label) = warning_label {
        let warning_badge = container(
            row![
                text("!")
                    .size(text_size::SMALL)
                    .style(|theme: &Theme| TextStyle {
                        color: Some(UiTokens::from_theme(theme).warning),
                    }),
                text(warning_label)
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
        });

        bar_row = bar_row.push(warning_badge);
    }

    bar_row = bar_row
        .push(space::horizontal())
        .push(
            text(format_pane_count(health.pane_count))
                .size(text_size::SMALL)
                .style(style::secondary_text),
        )
        .push(
            style::mono_text(format_timezone_label(timezone))
                .size(text_size::SMALL)
                .style(style::secondary_text),
        )
        .push(logs_button);

    let status_bar = column![
        rule::horizontal(1.0).style(style::split_ruler),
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
        assert_eq!(format_price_change(f32::NAN), "—");
        assert_eq!(format_price_change(f32::INFINITY), "—");
        assert_eq!(format_price_change(f32::NEG_INFINITY), "—");
    }

    #[test]
    fn connectivity_label_appends_only_real_stream_ratio() {
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Online, 4, 4),
            "Online (4/4)"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Connecting, 2, 4),
            "Connecting (2/4)"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Offline, 0, 4),
            "Offline (0/4)"
        );
        assert_eq!(
            format_connectivity_label(ConnectivityPhase::Online, 0, 0),
            "Online"
        );
    }

    #[test]
    fn feed_status_label_uses_real_phase_ratio_and_reason() {
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Online, 4, 4, None),
            "Online · 4/4 streams"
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
            "Online"
        );
        assert_eq!(
            format_feed_status_label(ConnectivityPhase::Connecting, 0, 0, None),
            "Connecting"
        );
    }

    #[test]
    fn data_activity_label_reports_real_backfill_and_loading_counts() {
        assert_eq!(format_data_activity_label(0, 0, 0), "Synced");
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
    fn market_tag_and_link_label_are_explicit() {
        assert_eq!(format_market_tag(MarketKind::Spot), "SPOT");
        assert_eq!(format_market_tag(MarketKind::LinearPerps), "PERP");
        assert_eq!(format_market_tag(MarketKind::InversePerps), "PERP");

        assert_eq!(format_link_label(Some(LinkGroup::A)), "Link 1");
        assert_eq!(format_link_label(Some(LinkGroup::I)), "Link 9");
        assert_eq!(format_link_label(None), "Independent");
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
        assert_eq!(format_timezone_label(data::UserTimezone::Utc), "UTC");
        assert_eq!(format_timezone_label(data::UserTimezone::Local), "Local");

        assert_eq!(format_pane_count(0), "0 panes");
        assert_eq!(format_pane_count(1), "1 pane");
        assert_eq!(format_pane_count(4), "4 panes");

        assert_eq!(format_logs_label(false), "Logs");
        assert_eq!(format_logs_label(true), "Logs: On");
    }

    #[test]
    fn shell_views_render_without_fabricating_missing_stats() {
        let ticker = exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let ticker_info = TickerInfo::new(ticker, 0.01, 0.001, None);
        let summary = DashboardHealthSummary::default();
        let summary_for_status = summary.clone();

        let _header = header_view(HeaderContext {
            layout_name: "Workspace",
            active_market: Some((ticker_info, Some(LinkGroup::A))),
            ticker_stats: None,
            connectivity_phase: ConnectivityPhase::Connecting,
            connected_streams: 2,
            expected_streams: 4,
        });
        let _header_without_market = header_view(HeaderContext {
            layout_name: "Workspace",
            active_market: None,
            ticker_stats: None,
            connectivity_phase: ConnectivityPhase::Offline,
            connected_streams: 0,
            expected_streams: 0,
        });
        let _status_bar = status_bar_view(StatusBarContext {
            health: summary_for_status,
            connectivity_phase: ConnectivityPhase::Online,
            connected_streams: 0,
            expected_streams: 0,
            offline_reason: None,
            timezone: data::UserTimezone::Utc,
            debug_terminal_enabled: false,
        });
    }
}
