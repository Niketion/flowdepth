use std::borrow::Cow;

use crate::{
    Message as AppMessage,
    market_service::ConnectivityPhase,
    screen::dashboard::sidebar,
    style::{self, text_size},
    update::{ReleaseAvailability, UpdateCheckStatus, UpdateOutcome},
    version,
    widget::{
        mascot::{self, NeriState},
        pick_list,
    },
};
use data::{
    config::{MAX_SCALE, MIN_SCALE},
    sidebar as sidebar_config,
};
use exchange::SizeUnit;
use iced::{
    Alignment, Element, Length,
    widget::{button, column, container, row, text, toggler},
};

use super::{
    CONTROL_HEIGHT, Message, SettingsCategory, SettingsPageContext, badge, danger_button,
    section_card, section_card_with_header, setting_row, standard_button, value_text,
};

pub(super) fn general_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let timezone = pick_list(
        [data::UserTimezone::Utc, data::UserTimezone::Local],
        Some(ctx.timezone),
        AppMessage::SetTimezone,
    );

    let scale_value: f32 = ctx.ui_scale_factor.into();
    let decrease_enabled = scale_value > MIN_SCALE + 0.001;
    let increase_enabled = scale_value < MAX_SCALE - 0.001;
    let stepper_label = |label: &'static str| {
        container(
            text(label)
                .size(text_size::SECTION)
                .font(style::UI_FONT_MEDIUM)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
    };
    let mut decrease = button(
        container(stepper_label("-"))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(CONTROL_HEIGHT))
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(0)
    .style(style::controls::standard_button);
    if decrease_enabled {
        decrease = decrease.on_press(AppMessage::ScaleFactorChanged((scale_value - 0.1).into()));
    }
    let mut increase = button(
        container(stepper_label("+"))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(CONTROL_HEIGHT))
    .height(Length::Fixed(CONTROL_HEIGHT))
    .padding(0)
    .style(style::controls::standard_button);
    if increase_enabled {
        increase = increase.on_press(AppMessage::ScaleFactorChanged((scale_value + 0.1).into()));
    }
    let stepper: Element<'a, AppMessage> = row![
        decrease,
        text(format!("{:.0}%", scale_value * 100.0))
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        increase,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into();

    let sidebar_position = pick_list(
        [
            sidebar_config::Position::Left,
            sidebar_config::Position::Right,
        ],
        Some(ctx.sidebar_position),
        |position| AppMessage::Sidebar(sidebar::Message::SetSidebarPosition(position)),
    );

    vec![section_card(
        "Interface",
        "Core display and navigation preferences.",
        vec![
            setting_row(
                "Time zone",
                "Used for chart timestamps, tables, and status clocks.",
                timezone,
            ),
            setting_row(
                "Interface scale",
                "Scale the entire application interface in 10% steps.",
                stepper,
            ),
            setting_row(
                "Sidebar position",
                "Place the navigation rail on the left or right edge.",
                sidebar_position,
            ),
        ],
    )]
}

pub(super) fn market_data_sections<'a>(
    ctx: &SettingsPageContext<'a>,
) -> Vec<Element<'a, AppMessage>> {
    let size_unit_active = matches!(ctx.volume_size_unit, SizeUnit::Quote);
    let size_unit_toggle: Element<'a, AppMessage> = toggler(size_unit_active)
        .on_toggle(|checked| {
            let target = if checked {
                SizeUnit::Quote
            } else {
                SizeUnit::Base
            };
            let dialog = crate::screen::ConfirmDialog::new(
                "Changing the size display currency requires an application restart.".to_string(),
                Box::new(AppMessage::ApplyVolumeSizeUnit(target)),
            )
            .with_confirm_btn_text("Restart now".to_string());
            AppMessage::ToggleDialogModal(Some(dialog))
        })
        .style(style::controls::toggler)
        .into();
    let size_unit_control: Element<'a, AppMessage> = row![
        badge("Requires restart", style::controls::BadgeTone::Highlight),
        size_unit_toggle,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into();

    let cache_toggle: Element<'a, AppMessage> = toggler(ctx.cache_enabled)
        .on_toggle(AppMessage::SetMetadataCaching)
        .style(style::controls::toggler)
        .into();
    let refresh_label = if ctx.metadata_loading {
        "Refreshing…"
    } else {
        "Refresh Now"
    };
    let refresh = standard_button(
        refresh_label,
        Some(style::icons::UiIcon::Refresh),
        (!ctx.metadata_loading).then_some(AppMessage::RefreshMetadata),
    );
    let last_updated = if ctx.metadata_loading {
        "Refreshing metadata now…".to_string()
    } else {
        match ctx.metadata_last_update {
            Some(at) => format!("Last updated {}", data::util::relative_time_label(at)),
            None => "Metadata not fetched yet".to_string(),
        }
    };
    let network_editor = ctx
        .network_editor
        .view_embedded(ctx.network_config, ctx.network_restart_pending)
        .map(AppMessage::NetworkEditor);

    vec![
        section_card(
            "Display & Metadata",
            "Global display units and ticker metadata cache behavior.",
            vec![
                setting_row(
                    "Size in quote currency",
                    "Display sizes and volumes in quote currency (USD). Has no effect on inverse perpetuals or open interest.",
                    size_unit_control,
                ),
                setting_row(
                    "Cache ticker metadata",
                    "Store ticker metadata on disk between sessions to speed up startup.",
                    cache_toggle,
                ),
                setting_row("Metadata refresh", last_updated, refresh),
            ],
        ),
        section_card(
            "Network, Proxy, Trade Fetch & QuantWheel",
            "Saved proxy, market-data server, trade fetch mode, and QuantWheel sign-in. Network changes take effect after restart.",
            vec![network_editor],
        ),
    ]
}

pub(super) fn charts_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let open_market_data = standard_button(
        "Open Market Data & Connections",
        Some(style::icons::UiIcon::Globe),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::MarketDataConnections,
        ))),
    );
    let open_layouts = standard_button(
        "Open Workspaces & Layouts",
        Some(style::icons::UiIcon::Grid),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::WorkspacesLayouts,
        ))),
    );
    let open_add_view = standard_button(
        "Open Add View",
        Some(style::icons::UiIcon::Plus),
        Some(AppMessage::Sidebar(sidebar::Message::ToggleSidebarMenu(
            Some(sidebar_config::Menu::AddView),
        ))),
    );

    vec![
        section_card(
            "Global defaults",
            "Chart panes share a few global settings. Everything else is configured inside the pane that uses it.",
            vec![
                setting_row(
                    "Size unit",
                    "Charts, heatmaps, footprint, and Time & Sales use the Size in quote currency setting.",
                    open_market_data,
                ),
                setting_row(
                    "Workspace presets",
                    "Starter presets include chart, footprint, heatmap, ladder, tape, GEX, and News panes.",
                    open_layouts,
                ),
                setting_row(
                    "Active workspace",
                    "Panes in the active dashboard.",
                    value_text(format!(
                        "{} · {} panes",
                        ctx.active_layout_name, ctx.pane_count
                    )),
                ),
            ],
        ),
        section_card(
            "Per-pane configuration",
            "Candlestick, footprint, heatmap, ladder, Time & Sales, GEX, and News options live in each pane's Settings modal. Open a pane's Settings from its header, or use Add view to add or replace a pane.",
            vec![setting_row(
                "Add view",
                "Open the view picker to add or replace a pane.",
                open_add_view,
            )],
        ),
    ]
}

pub(super) fn indicators_sections<'a>(
    ctx: &SettingsPageContext<'a>,
) -> Vec<Element<'a, AppMessage>> {
    let open_market_data = standard_button(
        "Open Market Data & Connections",
        Some(style::icons::UiIcon::Globe),
        Some(AppMessage::SettingsPage(Message::SelectCategory(
            SettingsCategory::MarketDataConnections,
        ))),
    );
    let open_palette = standard_button(
        "Open Command Palette",
        Some(style::icons::UiIcon::Search),
        Some(AppMessage::CommandPalette(
            crate::modal::command_palette::Message::Toggle,
        )),
    );

    vec![
        section_card(
            "Global analytics connections",
            "QuantWheel authentication for GEX analytics is configured in Market Data & Connections.",
            vec![setting_row(
                "QuantWheel",
                "Sign in to QuantWheel to unlock GEX analytics results beyond anonymous access.",
                open_market_data,
            )],
        ),
        section_card(
            "Per-pane indicators & analytics",
            "Indicators, GEX levels, GEX overlays, heatmap indicators, and study parameters live in each pane's Indicators modal. There are no global indicator defaults in this build.",
            vec![
                setting_row(
                    "Active workspace",
                    "Panes in the active dashboard.",
                    value_text(format!(
                        "{} · {} panes",
                        ctx.active_layout_name, ctx.pane_count
                    )),
                ),
                setting_row(
                    "Indicators",
                    "Open the Command Palette to run indicator and pane commands.",
                    open_palette,
                ),
            ],
        ),
    ]
}

pub(super) fn audio_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let audio_controls = ctx
        .audio_stream
        .view_embedded(ctx.active_streams.clone())
        .map(AppMessage::AudioStream);
    vec![section_card(
        "Playback & Stream Alerts",
        "Control output volume and choose which trade streams trigger sounds. Thresholds are stored per stream.",
        vec![audio_controls],
    )]
}

pub(super) fn storage_sections<'a>() -> Vec<Element<'a, AppMessage>> {
    let open_folder = standard_button(
        "Open Data Folder",
        Some(style::icons::UiIcon::Folder),
        Some(AppMessage::DataFolderRequested),
    );
    let invalidate = danger_button(
        "Invalidate Market-Data Cache",
        Some(style::icons::UiIcon::Trash),
        AppMessage::ToggleDialogModal(Some(
            crate::screen::ConfirmDialog::new(
                "This deletes all cached market data and restarts indicator analysis. Continue?"
                    .to_string(),
                Box::new(AppMessage::InvalidateMarketDataCache),
            )
            .with_confirm_btn_text("Invalidate cache".to_string()),
        )),
    );

    vec![section_card(
        "Local storage",
        "Manage local application data and cached market history.",
        vec![
            setting_row(
                "Data folder",
                "Open the folder that stores configuration and cached data.",
                open_folder,
            ),
            setting_row(
                "Market-data cache",
                "Delete cached klines, trades, open interest, and bubble summaries, then fetch them again.",
                invalidate,
            ),
        ],
    )]
}

pub(super) fn diagnostics_sections<'a>(
    ctx: &SettingsPageContext<'a>,
) -> Vec<Element<'a, AppMessage>> {
    let debug_toggle: Element<'a, AppMessage> = toggler(ctx.debug_terminal_enabled)
        .on_toggle(AppMessage::ToggleDebugTerminal)
        .style(style::controls::toggler)
        .into();
    let (phase_label, phase_tone) = match ctx.connectivity_phase {
        ConnectivityPhase::Online => ("Online", style::controls::BadgeTone::Positive),
        ConnectivityPhase::Connecting => ("Connecting", style::controls::BadgeTone::Highlight),
        ConnectivityPhase::Offline => ("Offline", style::controls::BadgeTone::Negative),
    };
    let phase_badge: Element<'a, AppMessage> = badge(phase_label, phase_tone);
    let streams = value_text(format!(
        "{}/{} connected",
        ctx.connected_streams, ctx.expected_streams
    ));
    let offline_reason = ctx
        .offline_reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("None")
        .to_string();
    let open_folder = standard_button(
        "Open Data Folder",
        Some(style::icons::UiIcon::Folder),
        Some(AppMessage::DataFolderRequested),
    );

    vec![section_card(
        "Runtime diagnostics",
        "Inspect connectivity health and enable detailed logging.",
        vec![
            setting_row(
                "Debug terminal",
                "Show the live application log terminal.",
                debug_toggle,
            ),
            setting_row(
                "Connection phase",
                "Current aggregate market-data connection state.",
                phase_badge,
            ),
            setting_row(
                "Streams",
                "Connected market-data streams out of expected streams.",
                streams,
            ),
            setting_row(
                "Offline reason",
                "Last reported reason for a disconnected stream.",
                value_text(offline_reason),
            ),
            setting_row(
                "Data folder",
                "Open logs, configuration, and cache files.",
                open_folder,
            ),
        ],
    )]
}

fn build_commit_element<'a>() -> Element<'a, AppMessage> {
    let (_, commit_label) = version::app_build_version_parts();
    match (commit_label, version::build_commit_url()) {
        (Some(label), Some(url)) => {
            button(text(label).size(text_size::SMALL).font(style::AZERET_MONO))
                .padding(0)
                .style(style::button::text_link_secondary)
                .on_press(AppMessage::OpenUrlRequested(Cow::Owned(url)))
                .into()
        }
        _ => value_text("Release build"),
    }
}

pub(super) fn about_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let (version_label, _) = version::app_build_version_parts();
    let github: Element<'a, AppMessage> = button(
        text("GitHub repository")
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM),
    )
    .padding(0)
    .style(style::button::text_link)
    .on_press(AppMessage::OpenUrlRequested(Cow::Borrowed(
        version::GITHUB_REPOSITORY_URL,
    )))
    .into();
    let commit: Element<'a, AppMessage> = build_commit_element();

    let update_state = ctx.update_state;
    let checking = matches!(update_state.status, UpdateCheckStatus::Checking);
    let automatic_toggle: Element<'a, AppMessage> = toggler(update_state.automatic_checks)
        .on_toggle(AppMessage::SetAutomaticUpdateChecks)
        .style(style::controls::toggler)
        .into();
    let check_button = standard_button(
        if checking {
            "Checking…"
        } else {
            "Check for updates"
        },
        Some(style::icons::UiIcon::Refresh),
        (!checking).then_some(AppMessage::CheckForUpdatesManual),
    );
    let last_checked = match update_state.last_checked_at {
        Some(at) => format!(
            "{} UTC · {}",
            at.format("%Y-%m-%d %H:%M"),
            data::util::relative_time_label(at)
        ),
        None => "Never".to_string(),
    };
    let latest_known = update_state
        .latest_known_version()
        .unwrap_or("--")
        .to_string();
    let channel = update_state.installed.channel().label();
    let installed_version = update_state.installed.display_version();
    let mut update_rows: Vec<Element<'a, AppMessage>> = vec![
        setting_row(
            "Installed version",
            "Version and build channel of this installation.",
            value_text(installed_version),
        ),
        setting_row(
            "Build commit",
            "Source commit for this build.",
            build_commit_element(),
        ),
        setting_row(
            "Release channel",
            "Release channel used to compare versions.",
            value_text(channel),
        ),
        setting_row(
            "Latest available version",
            "Newest version reported by the last update check.",
            value_text(latest_known),
        ),
        setting_row(
            "Last update check",
            "Time of the most recent update check in UTC.",
            value_text(last_checked),
        ),
        setting_row(
            "Update status",
            "Result of the most recent update check.",
            value_text(update_state.status_summary()),
        ),
        setting_row(
            "Automatic update checks",
            "Check for new releases in the background at startup and periodically.",
            automatic_toggle,
        ),
        setting_row(
            "Manual check",
            "Check GitHub for updates now without waiting for the next scheduled check.",
            check_button,
        ),
    ];

    if let UpdateCheckStatus::Checked(UpdateOutcome::UpdateAvailable(info)) = &update_state.status {
        let view_release = standard_button(
            "View release",
            Some(style::icons::UiIcon::ExternalLink),
            Some(AppMessage::OpenUrlRequested(Cow::Owned(
                info.release_url.clone(),
            ))),
        );
        let mut actions = row![view_release].spacing(8).align_y(Alignment::Center);
        if info.availability == ReleaseAvailability::DownloadableRelease
            && let Some(url) = info.download_url.as_ref()
        {
            actions = actions.push(standard_button(
                "Download",
                Some(style::icons::UiIcon::Download),
                Some(AppMessage::OpenUrlRequested(Cow::Owned(url.clone()))),
            ));
        }
        let availability_detail = match info.availability {
            ReleaseAvailability::DownloadableRelease => {
                "A binary release for this platform is available."
            }
            ReleaseAvailability::ReleaseWithoutBinary => {
                "The release has no binary for this platform."
            }
            ReleaseAvailability::SourceTagOnly => "Source tag only · no binary release.",
        };
        let update_started_at = ctx
            .state
            .update_animation_started_at
            .or(update_state.status_changed_at)
            .unwrap_or(ctx.motion.now);
        let update_phase =
            ctx.motion
                .mascot_phase(NeriState::Updating, true, true, update_started_at);
        update_rows.push(
            container(
                row![
                    mascot::neri_animated::<AppMessage>(NeriState::Updating, 64.0, update_phase),
                    column![
                        text(format!("Update available: {}", info.available_version))
                            .size(text_size::BODY)
                            .font(style::UI_FONT_MEDIUM)
                            .style(style::title_text),
                        text(availability_detail)
                            .size(text_size::SMALL)
                            .style(style::secondary_text)
                            .wrapping(iced::widget::text::Wrapping::Word),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    actions,
                ]
                .spacing(16)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .into(),
        );
    }

    let brand_header: Element<'a, AppMessage> = row![
        container(style::brand::app_icon_svg(40.0))
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        column![
            text(style::brand::BRAND_NAME)
                .size(text_size::SETTINGS_SECTION)
                .font(style::UI_FONT_SEMIBOLD)
                .style(style::title_text),
            text(style::brand::BRAND_TAGLINE)
                .size(text_size::SMALL)
                .style(style::secondary_text),
        ]
        .spacing(2.0)
        .align_x(Alignment::Start),
    ]
    .spacing(12.0)
    .align_y(Alignment::Center)
    .into();

    vec![
        section_card_with_header(
            brand_header,
            vec![
                setting_row(
                    "Version",
                    "Application build version.",
                    value_text(version_label),
                ),
                setting_row("Commit", "Source commit for this build.", commit),
                setting_row(
                    "GitHub",
                    "Source code, releases, and issue tracker.",
                    github,
                ),
            ],
        ),
        section_card(
            "Updates",
            "Installed version, release channel, and background update checks.",
            update_rows,
        ),
        section_card(
            "License & attribution",
            "Open-source license and technology credits.",
            vec![
                setting_row(
                    "License",
                    "FlowDepth is free software licensed under the GNU General Public License v3.0 or later.",
                    value_text("GPL-3.0-or-later"),
                ),
                setting_row(
                    "Attribution",
                    "Built with Rust and iced. FlowDepth originated from FlowSurface. Market data comes from the configured exchange and options providers.",
                    value_text("Rust · iced"),
                ),
            ],
        ),
    ]
}
