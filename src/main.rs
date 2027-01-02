#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
#[cfg(test)]
mod bench_replay;
mod chart;
#[cfg(test)]
mod config_verification;
mod connector;
mod debug_terminal;
#[cfg(any(target_os = "windows", test))]
mod docking;
mod indicators;
mod layout;
mod logger;
mod market_service;
mod modal;
mod notify;
mod power_guard;
mod screen;
mod style;
#[cfg(test)]
mod ui_verification;
pub mod update;
mod version;
mod widget;
mod window;
mod windowing;

use connector::client::DataSources;
use data::{layout::WindowSpec, sidebar};
use layout::LayoutId;
use modal::{LayoutManager, audio::AudioStream, network_editor::NetworkEditor};
use modal::{dashboard_modal, main_dialog_modal};
use notify::Notifications;
use screen::dashboard::{self, Dashboard};
use widget::{
    confirm_dialog_container,
    mascot::{self, NeriState},
    startup_splash,
    toast::{self, Toast},
    tooltip,
};

use iced::{
    Alignment, Element, Length, Subscription, Task, keyboard, padding,
    widget::{button, column, container, row, text, tooltip::Position as TooltipPosition},
};
use std::{
    borrow::Cow,
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
    vec,
};
use windowing::WindowingMode;

/// Set to `true` to emit window focus/unfocus and tick diagnostic logs.
/// These are useful for debugging multi-window issues but noisy in normal use.
const DEBUG_WINDOW_DIAGNOSTICS: bool = false;

const STARTUP_WINDOW_WIDTH: f32 = 640.0;
const STARTUP_WINDOW_HEIGHT: f32 = 400.0;

fn template_file_name(name: &str) -> String {
    let stem = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_ascii_lowercase();
    format!(
        "{}.flowsurface-template.json",
        if stem.is_empty() { "dashboard" } else { &stem }
    )
}

fn main() {
    logger::install_panic_hook();

    if let Err(err) = logger::setup(cfg!(debug_assertions)) {
        logger::report_stderr(&format!("Failed to initialize logger: {err}"));
    }

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    log::info!(
        "BUILD Info | git_sha={} branch={} profile={}",
        version::BUILD_GIT_SHA.unwrap_or("unknown"),
        version::BUILD_GIT_BRANCH.unwrap_or("unknown"),
        profile
    );

    std::thread::spawn(data::cleanup_old_market_data);

    let daemon = iced::daemon(Flowsurface::new, Flowsurface::update, Flowsurface::view)
        .settings(iced::Settings {
            antialiasing: true,
            default_text_size: style::text_size::BODY.into(),
            ..Default::default()
        })
        .font(style::INTER_REGULAR_BYTES)
        .font(style::INTER_MEDIUM_BYTES)
        .font(style::INTER_SEMIBOLD_BYTES)
        .font(style::AZERET_MONO_BYTES)
        .font(style::ICONS_BYTES)
        .default_font(style::UI_FONT)
        .title(Flowsurface::title)
        .theme(Flowsurface::theme)
        .scale_factor(Flowsurface::scale_factor)
        .subscription(Flowsurface::subscription);

    if let Err(err) = daemon.run() {
        let message = format!("Runtime error: {err}");
        log::error!("{message}");
        logger::report_stderr(&message);
    }
    let _ = connector::persistent_cache::shutdown_market_cache_worker(
        connector::persistent_cache::CACHE_WORKER_SHUTDOWN_TIMEOUT,
    );
}

struct Flowsurface {
    window: app::state::WindowState,
    #[cfg(target_os = "windows")]
    docking: app::state::DockingState,
    workspace: app::state::WorkspaceState,
    market: app::state::MarketServices,
    gex: app::state::GexServices,
    modals: app::state::ModalState,
    settings: app::state::SettingsState,
    notifications: Notifications,
}

#[cfg(target_os = "windows")]
struct PendingDock {
    layout: uuid::Uuid,
    pane: uuid::Uuid,
    remote: window::docking::peer::Remote,
    offer: Arc<window::docking::peer::Offer>,
}

#[derive(Debug, Clone, Copy)]
struct StartupMainWindowTarget {
    position: window::Position,
    size: iced::Size,
}

#[derive(Debug)]
struct StartupLoading {
    started_at: Instant,
    finished: bool,
    visual_progress: f32,
    last_visual_update: Instant,
}

impl StartupLoading {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            started_at: now,
            finished: false,
            visual_progress: 0.0,
            last_visual_update: now,
        }
    }

    fn is_active(&self) -> bool {
        !self.finished
    }

    /// Releases startup animation state once the splash window completes.
    fn finish(&mut self, now: Instant) {
        self.finished = true;
        self.visual_progress = 0.0;
        self.last_visual_update = now;
    }

    /// Transitions immediately on the first tick whose dependencies are ready.
    ///
    /// `startup_dependencies_ready` is synchronously accurate while the splash
    /// is visible: metadata completion leaves saved panes `Waiting` with
    /// placeholder content until later ticks resolve streams and initialize
    /// charts, so readiness cannot flap true between metadata completion and
    /// chart initialization. Once every guard clears there is no artificial
    /// minimum-visible or settle delay.
    ///
    /// Subtle edge case: after `ResolveContent` creates a chart, the pane
    /// remains `Ready` until its first interval-driven fetch marks it
    /// `Loading`. If streams and connectivity finish inside that window, the
    /// splash completes one fetch interval before historical data arrives;
    /// this keeps workspaces whose charts never fetch (for example news) from
    /// holding startup open.
    fn observe(&mut self, ready: bool, now: Instant) -> bool {
        if self.finished || !ready {
            return false;
        }
        self.finish(now);
        true
    }

    /// Smooths visual progress in Standard visible mode and snaps it otherwise.
    /// The displayed value never exceeds the truthful target.
    fn animate(
        &mut self,
        target: f32,
        preference: data::MotionPreference,
        window_visible: bool,
        now: Instant,
    ) {
        if self.finished {
            return;
        }
        let target = if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if preference == data::MotionPreference::Standard && window_visible {
            let dt = now
                .saturating_duration_since(self.last_visual_update)
                .as_secs_f32();
            self.visual_progress =
                startup_splash::smooth_progress(self.visual_progress, target, dt);
        } else {
            self.visual_progress = target;
        }
        self.last_visual_update = now;
    }

    fn visual_progress(&self) -> f32 {
        self.visual_progress
    }
}

fn startup_progress_snapshot(
    workspace: &app::state::WorkspaceState,
    window_state: &app::state::WindowState,
    market: &app::state::MarketServices,
    gex: &app::state::GexServices,
) -> startup_splash::StartupProgressSnapshot {
    let (metadata_loaded, metadata_total) = workspace.sidebar.metadata_loading_progress();
    let mut dashboard = workspace
        .active_dashboard()
        .startup_load_status(window_state.main_window.id);
    if gex.deribit_options_client.is_none() {
        dashboard.loading_gex = 0;
    }

    startup_splash::StartupProgressSnapshot {
        metadata_loading: workspace.sidebar.is_metadata_loading(),
        metadata_loaded,
        metadata_total,
        unresolved_streams: dashboard.unresolved_streams,
        initializing_panes: dashboard.initializing_panes,
        loading_panes: dashboard.loading_panes,
        loading_gex: dashboard.loading_gex,
        pane_count: dashboard.pane_count,
        connectivity_online: market.market_connectivity.is_online(),
        connected_streams: market.market_connectivity.connected_count(),
        expected_streams: market.market_connectivity.expected_count(),
    }
}

fn startup_loading_content(
    state: startup_splash::StartupViewState,
    visual_progress: f32,
    motion: startup_splash::StartupSplashMotion,
    variant: style::brand::BrandMarkVariant,
) -> Element<'static, Message> {
    startup_splash::view(state, visual_progress, motion, variant)
}

fn connection_lost_modal_content(
    connected: usize,
    expected: usize,
    motion: style::motion::MotionContext,
    started_at: Instant,
) -> Element<'static, Message> {
    let mascot: Element<'static, Message> = if connected == 0 {
        mascot::neri::<Message>(NeriState::Offline, 124.0)
    } else {
        let phase = motion.mascot_phase(NeriState::Connecting, true, true, started_at);
        mascot::neri_animated::<Message>(NeriState::Connecting, 124.0, phase)
    };

    container(
        column![
            mascot,
            text("Connection interrupted")
                .size(crate::style::text_size::TITLE)
                .font(style::UI_FONT_SEMIBOLD)
                .style(style::title_text),
            text("Market data is temporarily unavailable. Charts are paused to prevent incomplete or misleading updates.")
                .wrapping(iced::widget::text::Wrapping::Word)
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .style(style::secondary_text),
            text(format!(
                "Reconnecting automatically… ({connected}/{expected} streams restored)"
            ))
            .size(crate::style::text_size::BODY)
            .font(style::UI_FONT_MEDIUM)
            .style(style::title_text),
            text("As soon as the connection is restored, missing trades and candles will be fetched and the charts will resume.")
                .wrapping(iced::widget::text::Wrapping::Word)
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .style(style::secondary_text),
        ]
        .spacing(14)
        .align_x(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fixed(480.0))
    .padding(28)
    .style(style::dashboard_modal)
    .into()
}

#[derive(Debug, Clone)]
enum StartupWarning {
    SavedStateCorrupt {
        error: String,
        original_path: PathBuf,
        backup_path: Option<PathBuf>,
    },
    SavedStateRecovered {
        warnings: Vec<String>,
        backup_path: Option<PathBuf>,
    },
    SavedStateMigrated {
        from_version: u32,
        to_version: u32,
        backup_path: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
enum Message {
    Sidebar(dashboard::sidebar::Message),
    MarketWsEvent(exchange::Event),
    Dashboard {
        /// If `None`, the active layout is used for the event.
        layout_id: Option<uuid::Uuid>,
        event: dashboard::Message,
    },
    Tick(std::time::Instant),
    GexFetchCompleted(connector::gex::GexFetchResult),
    GexPersistentSaveCompleted {
        epoch: u64,
        revision: u64,
        result: Result<(), String>,
    },
    GexCacheLoadCompleted(connector::gex::GexCacheLoadResult),
    QuantWheelGexFetchCompleted(connector::gex::QuantWheelFetchCompletion),
    DeriveInstrumentsFetchCompleted(connector::gex::DeriveInstrumentsFetchResult),
    DeriveTradesFetchCompleted(connector::gex::DeriveTradesFetchResult),
    GexProxyFetchCompleted(connector::gex::GexProxyFetchCompletion),
    WindowEvent(window::Event),
    #[cfg(target_os = "windows")]
    DockPopout(window::docking::ConfirmedDrop),
    #[cfg(target_os = "windows")]
    DockPeerOffer(window::docking::peer::Incoming),
    #[cfg(target_os = "windows")]
    DockPeerResult(window::Id, Result<bool, String>),
    ExitRequested(HashMap<window::Id, WindowSpec>),
    RestartRequested(Option<HashMap<window::Id, WindowSpec>>),
    SaveStateRequested(HashMap<window::Id, WindowSpec>),
    GoBack,
    CommandPalette(modal::command_palette::Message),
    SettingsPage(screen::settings_page::Message),
    DataFolderRequested,
    OpenUrlRequested(Cow<'static, str>),
    ThemeSelected(iced_core::Theme),
    ScaleFactorChanged(data::ScaleFactor),
    SetTimezone(data::UserTimezone),
    InvalidateMarketDataCache,
    InvalidateMarketDataCacheCompleted(Result<(), String>),
    ToggleDebugTerminal(bool),
    DebugTerminal(debug_terminal::Message),
    SetMetadataCaching(bool),
    SetAutoSaveWorkspaces(bool),
    SetRestoreLastWorkspace(bool),
    SetMotionPreference(data::MotionPreference),
    RefreshMetadata,
    CheckForUpdatesManual,
    UpdateCheckCompleted(Result<update::CheckResponse, update::UpdateCheckError>),
    SetAutomaticUpdateChecks(bool),
    DismissUpdateNotification(String),
    ApplyVolumeSizeUnit(exchange::SizeUnit),
    RemoveNotification(usize),
    StartupContinueWithDefault,
    StartupExitWithoutOverwrite,
    StartupWarningNoop,
    ConnectionOverlayNoop,
    ToggleDialogModal(Option<screen::ConfirmDialog<Message>>),
    NetworkEditor(modal::network_editor::Message),
    Layouts(modal::layout_manager::Message),
    MarketSwitcher(modal::market_switcher::Message),
    TemplateImported(Result<Option<Vec<u8>>, String>),
    TemplateExported(Result<Option<String>, String>),
    AudioStream(modal::audio::Message),
}

fn command_palette_context<'a>(
    workspace: &'a app::state::WorkspaceState,
    main_window: window::Id,
    main_window_height: f32,
    debug_terminal_enabled: bool,
) -> modal::command_palette::PaletteContext<'a> {
    let dashboard = workspace.active_dashboard();
    let focused = dashboard.focus.and_then(|(window, pane)| {
        dashboard
            .get_pane(main_window, window, pane)
            .map(|state| (window, pane, state))
    });
    let focused_main_pane = focused
        .as_ref()
        .and_then(|(window, pane, _)| (*window == main_window).then_some(*pane));
    let can_toggle_maximize = focused_main_pane.is_some() && dashboard.panes.len() > 1;
    let focused_is_maximized = focused_main_pane.is_some() && dashboard.panes.maximized().is_some();
    let can_open_indicators = focused
        .as_ref()
        .is_some_and(|(_, _, state)| state.supports_indicator_modal());

    modal::command_palette::PaletteContext {
        layouts: &workspace.layout_manager.layouts,
        active_layout: workspace
            .layout_manager
            .active_layout_id()
            .map(|layout| layout.unique),
        tickers: workspace.sidebar.tickers_info(),
        can_toggle_maximize,
        focused_is_maximized,
        can_open_indicators,
        debug_terminal_enabled,
        available_height: main_window_height,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThemeGalleryKey {
    Navigate(screen::settings_page::GalleryNavAction),
    Activate,
    ClearFocus,
}

fn theme_gallery_key_event(
    event: iced::Event,
    status: iced::event::Status,
    _window: window::Id,
) -> Option<ThemeGalleryKey> {
    use keyboard::key::Named;
    use screen::settings_page::GalleryNavAction;

    if status != iced::event::Status::Ignored {
        return None;
    }

    let iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };

    match key {
        keyboard::Key::Named(Named::ArrowLeft) => {
            Some(ThemeGalleryKey::Navigate(GalleryNavAction::Left))
        }
        keyboard::Key::Named(Named::ArrowRight) => {
            Some(ThemeGalleryKey::Navigate(GalleryNavAction::Right))
        }
        keyboard::Key::Named(Named::ArrowUp) => {
            Some(ThemeGalleryKey::Navigate(GalleryNavAction::Up))
        }
        keyboard::Key::Named(Named::ArrowDown) => {
            Some(ThemeGalleryKey::Navigate(GalleryNavAction::Down))
        }
        keyboard::Key::Named(Named::Tab) => Some(ThemeGalleryKey::Navigate(if modifiers.shift() {
            GalleryNavAction::Prev
        } else {
            GalleryNavAction::Next
        })),
        keyboard::Key::Named(Named::Home) => {
            Some(ThemeGalleryKey::Navigate(GalleryNavAction::First))
        }
        keyboard::Key::Named(Named::End) => Some(ThemeGalleryKey::Navigate(GalleryNavAction::Last)),
        keyboard::Key::Named(Named::Enter) | keyboard::Key::Named(Named::Space) => {
            Some(ThemeGalleryKey::Activate)
        }
        keyboard::Key::Named(Named::Escape) => Some(ThemeGalleryKey::ClearFocus),
        _ => None,
    }
}

impl Flowsurface {
    fn new() -> (Self, Task<Message>) {
        let load_outcome = layout::load_saved_state();
        let (mut saved_state, startup_warning, save_state_enabled) = match load_outcome {
            layout::SavedStateLoadOutcome::Loaded(state)
            | layout::SavedStateLoadOutcome::MissingDefault(state) => (state, None, true),
            layout::SavedStateLoadOutcome::Migrated {
                state,
                from_version,
                to_version,
                backup_path,
            } => (
                state,
                Some(StartupWarning::SavedStateMigrated {
                    from_version,
                    to_version,
                    backup_path,
                }),
                true,
            ),
            layout::SavedStateLoadOutcome::Recovered {
                state,
                warnings,
                backup_path,
            } => (
                state,
                Some(StartupWarning::SavedStateRecovered {
                    warnings,
                    backup_path,
                }),
                true,
            ),
            layout::SavedStateLoadOutcome::Corrupt {
                error,
                original_path,
                backup_path,
            } => (
                layout::SavedState::default(),
                Some(StartupWarning::SavedStateCorrupt {
                    error,
                    original_path,
                    backup_path,
                }),
                false,
            ),
        };

        if window::recover_offscreen_position(&mut saved_state.main_window) {
            log::warn!(
                "WINDOW SavedPositionRecovered | reason=no_reachable_title_bar action=open_centered"
            );
        }

        let (main_window_id, open_main_window, startup_main_window_target) = {
            let (position, size) = saved_state.window();
            let config = window::startup_popup_settings(iced::Size::new(
                STARTUP_WINDOW_WIDTH,
                STARTUP_WINDOW_HEIGHT,
            ));
            let (id, open) = window::open(config);
            (id, open, StartupMainWindowTarget { position, size })
        };

        let data_sources = Arc::new(DataSources::new(&saved_state.network));
        let deribit_options_client = exchange::options::deribit::DeribitOptionsClient::new(
            saved_state.network.proxy.as_ref(),
        )
        .map_err(|error| {
            log::error!("GEX client initialization failed: {error}");
            error
        })
        .ok();
        let quantwheel_gex_client = exchange::options::quantwheel::QuantWheelGexClient::new(
            saved_state.network.proxy.as_ref(),
            saved_state.network.quantwheel_session_cookie.as_deref(),
        )
        .map_err(|error| {
            log::error!("QuantWheel GEX client initialization failed: {error}");
            error
        })
        .ok();
        let gex_monitor_client = exchange::options::gex_monitor::GexMonitorClient::new(
            saved_state.network.proxy.as_ref(),
        )
        .map_err(|error| {
            log::error!("GEX Monitor client initialization failed: {error}");
            error
        })
        .ok();
        let derive_options_client =
            exchange::options::derive::DeriveOptionsClient::new(saved_state.network.proxy.as_ref())
                .map_err(|error| {
                    log::error!("Derive options client initialization failed: {error}");
                    error
                })
                .ok();

        let (sidebar, launch_sidebar) =
            dashboard::Sidebar::new(&saved_state, data_sources.exchange.clone());

        let (audio_stream, audio_init_err) = AudioStream::new(saved_state.audio_cfg);

        let windowing_mode = WindowingMode::platform_default();
        log::info!(
            "WINDOW Mode | mode={windowing_mode} reason={reason}",
            reason = windowing_mode.reason()
        );

        // Keep Windows awake while the application is running.
        #[cfg(target_os = "windows")]
        {
            power_guard::windows_power::init();
        }

        let mut state = Self {
            window: app::state::WindowState {
                main_window: window::Window::new(main_window_id),
                windowing_mode,
                startup_loading: StartupLoading::new(),
                startup_main_window_target,
                main_window_width: startup_main_window_target.size.width,
                main_window_height: startup_main_window_target.size.height,
                main_window_minimized: false,
                motion_clock: Instant::now(),
                closing_startup_window: None,
                #[cfg(target_os = "windows")]
                closing_main_window: false,
            },
            #[cfg(target_os = "windows")]
            docking: app::state::DockingState::default(),
            workspace: app::state::WorkspaceState {
                layout_manager: saved_state.layout_manager,
                sidebar,
                save_state_enabled,
                theme: saved_state.theme,
                favorite_drawing_tools:
                    data::chart::kline::drawing::sanitize_favorite_drawing_tools(
                        saved_state.favorite_drawing_tools,
                    ),
                auto_save_workspaces: saved_state.auto_save_workspaces,
                restore_last_workspace: saved_state.restore_last_workspace,
                motion_preference: saved_state.motion_preference,
                os_reduced_motion: style::motion::os_prefers_reduced_motion(),
            },
            market: app::state::MarketServices {
                data_sources,
                audio_stream,
                market_connectivity: market_service::MarketConnectivity::new(),
                iceberg_detectors: connector::iceberg::IcebergDetectorRegistry::default(),
            },
            gex: app::state::GexServices {
                gex_coordinator: connector::gex::GexDataCoordinator::default(),
                deribit_options_client,
                quantwheel_gex_client,
                derive_options_client,
                gex_monitor_client,
                last_synced_gex_revision: None,
                last_synced_gex_layout: None,
                last_periodic_gex_sync: None,
                last_submitted_consumers: Vec::new(),
            },
            modals: app::state::ModalState {
                command_palette: modal::command_palette::CommandPalette::default(),
                market_switcher: modal::market_switcher::MarketSwitcher::new(),
                confirm_dialog: None,
                startup_warning,
                network_editor: NetworkEditor::new(&saved_state.network),
                debug_terminal: debug_terminal::State::new(saved_state.debug_terminal_enabled),
                settings_page: screen::settings_page::SettingsPageState::default(),
            },
            settings: app::state::SettingsState {
                settings: modal::settings::Settings {
                    timezone: saved_state.timezone,
                    ui_scale_factor: saved_state.scale_factor,
                    volume_size_unit: saved_state.volume_size_unit,
                },
                network_config: saved_state.network.clone(),
                running_network_config: saved_state.network.clone(),
                update: update::UpdateState::new(
                    saved_state.automatic_update_checks,
                    saved_state.dismissed_update_version,
                ),
            },
            notifications: Notifications::new(),
        };

        let startup_update_task =
            if state
                .settings
                .update
                .begin_check(false, Instant::now(), chrono::Utc::now())
            {
                let installed = state.settings.update.installed.clone();
                let snapshot = state.settings.update.cached_snapshot.clone();
                let proxy = state.settings.network_config.proxy.clone();
                Task::perform(
                    update::check_for_updates(
                        installed,
                        update::TargetPlatform::current(),
                        proxy,
                        snapshot,
                    ),
                    Message::UpdateCheckCompleted,
                )
            } else {
                Task::none()
            };

        if let Some(err) = audio_init_err {
            state
                .notifications
                .push(Toast::error(format!("Audio disabled: {err}")));
        }

        match &state.modals.startup_warning {
            Some(StartupWarning::SavedStateMigrated {
                from_version,
                to_version,
                backup_path,
            }) => state.notifications.push(Toast::info(format!(
                "Saved layout migrated from version {from_version} to {to_version}. Backup: {}",
                backup_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".to_string())
            ))),
            Some(StartupWarning::SavedStateRecovered {
                warnings,
                backup_path,
            }) => state.notifications.push(Toast::warn(format!(
                "Saved layout was repaired: {} Backup: {}",
                warnings.join("; "),
                backup_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".to_string())
            ))),
            Some(StartupWarning::SavedStateCorrupt { .. }) | None => {}
        }

        if state.workspace.layout_manager.layouts.is_empty() {
            log::error!("No layouts available after loading state; creating a default layout");
            state.workspace.layout_manager = LayoutManager::new();
        }

        let favorite_drawing_tools = state.workspace.favorite_drawing_tools.clone();
        for dashboard in state.workspace.layout_manager.iter_dashboards_mut() {
            dashboard.sync_favorite_drawing_tools(&favorite_drawing_tools);
        }

        let active_layout_id = layout::resolve_startup_active_layout(
            &state.workspace.layout_manager,
            state.workspace.restore_last_workspace,
        )
        .map(|layout| layout.unique);

        let load_layout = active_layout_id
            .map(|uid| {
                state
                    .workspace
                    .load_layout(&state.window, uid, main_window_id)
            })
            .unwrap_or_else(|| {
                log::error!("No active layout could be selected at startup");
                Task::none()
            });

        (
            state,
            Task::batch([
                open_main_window.discard(),
                load_layout,
                launch_sidebar.map(Message::Sidebar),
                startup_update_task,
            ]),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::MarketWsEvent(event) => app::market_events::handle_ws_event(
                &mut self.market,
                &mut self.gex,
                &mut self.workspace,
                &mut self.notifications,
                self.window.main_window.id,
                event,
            ),
            Message::Tick(now) => app::tick::handle(
                &mut self.window,
                &mut self.market,
                &mut self.gex,
                &mut self.workspace,
                &mut self.modals,
                &mut self.settings,
                &self.notifications,
                now,
            ),
            Message::GexFetchCompleted(completion) => {
                app::market_events::handle_gex_fetch_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    completion,
                )
            }
            Message::GexPersistentSaveCompleted {
                epoch,
                revision,
                result,
            } => app::market_events::handle_gex_persistent_save_completed(
                &mut self.gex,
                epoch,
                revision,
                result,
            ),
            Message::GexCacheLoadCompleted(result) => {
                app::market_events::handle_gex_cache_load_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    result,
                )
            }
            Message::QuantWheelGexFetchCompleted(result) => {
                app::market_events::handle_quantwheel_gex_fetch_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    result,
                )
            }
            Message::GexProxyFetchCompleted(result) => {
                app::market_events::handle_gex_proxy_fetch_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    result,
                )
            }
            Message::DeriveInstrumentsFetchCompleted(completion) => {
                app::market_events::handle_derive_instruments_fetch_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    completion,
                )
            }
            Message::DeriveTradesFetchCompleted(completion) => {
                app::market_events::handle_derive_trades_fetch_completed(
                    &mut self.gex,
                    &mut self.workspace,
                    completion,
                )
            }
            Message::WindowEvent(event) => app::layout_window::handle_window_event(
                &mut self.window,
                #[cfg(target_os = "windows")]
                &mut self.docking,
                &mut self.workspace,
                &mut self.modals.debug_terminal,
                event,
            ),
            #[cfg(target_os = "windows")]
            Message::DockPopout(drop) => app::layout_window::handle_dock_popout(
                &self.window,
                &mut self.docking,
                &mut self.workspace,
                drop,
            ),
            #[cfg(target_os = "windows")]
            Message::DockPeerOffer(offer) => app::layout_window::handle_dock_peer_offer(
                &self.window,
                &mut self.docking,
                &mut self.workspace,
                self.modals.confirm_dialog.as_ref(),
                self.modals.command_palette.is_open(),
                offer,
            ),
            #[cfg(target_os = "windows")]
            Message::DockPeerResult(window, result) => app::layout_window::handle_dock_peer_result(
                &self.window,
                &mut self.docking,
                &mut self.workspace,
                &mut self.notifications,
                window,
                result,
            ),
            Message::ExitRequested(windows) => app::layout_window::handle_exit_requested(
                app::layout_window::SaveStateContext {
                    workspace: &mut self.workspace,
                    main_window: self.window.main_window.id,
                    audio_stream: &self.market.audio_stream,
                    settings: &self.settings.settings,
                    network_config: &self.settings.network_config,
                    update: &self.settings.update,
                    debug_terminal: &self.modals.debug_terminal,
                    gex_coordinator: &mut self.gex.gex_coordinator,
                },
                windows,
            ),
            Message::SaveStateRequested(windows) => {
                app::layout_window::handle_save_state_requested(
                    app::layout_window::SaveStateContext {
                        workspace: &mut self.workspace,
                        main_window: self.window.main_window.id,
                        audio_stream: &self.market.audio_stream,
                        settings: &self.settings.settings,
                        network_config: &self.settings.network_config,
                        update: &self.settings.update,
                        debug_terminal: &self.modals.debug_terminal,
                        gex_coordinator: &mut self.gex.gex_coordinator,
                    },
                    windows,
                )
            }
            Message::RestartRequested(windows) => {
                let outcome = app::layout_window::handle_restart_requested(
                    app::layout_window::SaveStateContext {
                        workspace: &mut self.workspace,
                        main_window: self.window.main_window.id,
                        audio_stream: &self.market.audio_stream,
                        settings: &self.settings.settings,
                        network_config: &self.settings.network_config,
                        update: &self.settings.update,
                        debug_terminal: &self.modals.debug_terminal,
                        gex_coordinator: &mut self.gex.gex_coordinator,
                    },
                    &mut self.modals.confirm_dialog,
                    windows,
                );
                match outcome {
                    app::layout_window::RestartOutcome::Handled(task) => task,
                    app::layout_window::RestartOutcome::Restart => self.restart(),
                }
            }
            Message::GoBack => {
                if self.modals.command_palette.is_open() {
                    self.modals.command_palette.close();
                    Task::none()
                } else {
                    app::layout_window::handle_go_back(
                        &mut self.workspace,
                        &mut self.modals.confirm_dialog,
                        &mut self.modals.market_switcher,
                        self.window.main_window.id,
                    )
                }
            }
            Message::SettingsPage(message) => {
                if matches!(
                    &message,
                    screen::settings_page::Message::Open(_)
                        | screen::settings_page::Message::OpenWorkspaces(_)
                ) {
                    self.workspace.sidebar.close_overlays();
                    self.modals.market_switcher.dismiss();
                }
                let active_market = self
                    .workspace
                    .active_workspace_market(self.window.main_window.id);
                let action = self
                    .modals
                    .settings_page
                    .update_with_market_action(message, active_market);
                if let Some(screen::settings_page::Action::ToggleFavorite(ticker)) = action {
                    self.workspace
                        .sidebar
                        .tickers_table
                        .update(dashboard::tickers_table::Message::FavoriteTicker(ticker));
                }
                Task::none()
            }
            Message::CommandPalette(message) => {
                if matches!(&message, modal::command_palette::Message::Toggle) {
                    self.modals.market_switcher.dismiss();
                }
                let (task, action) = {
                    let ctx = command_palette_context(
                        &self.workspace,
                        self.window.main_window.id,
                        self.window.main_window_height,
                        self.modals.debug_terminal.enabled(),
                    );
                    self.modals.command_palette.update(message, &ctx)
                };
                let action_task = match action {
                    Some(action) => app::modals::handle_command_palette(
                        &mut self.workspace,
                        self.modals.debug_terminal.enabled(),
                        &self.market.data_sources,
                        &self.window,
                        action,
                    ),
                    None => Task::none(),
                };
                Task::batch([task, action_task])
            }
            Message::ThemeSelected(theme) => {
                if self.modals.settings_page.focused_theme_index.is_some() {
                    self.modals.settings_page.focused_theme_index =
                        data::config::theme::predefined_themes()
                            .iter()
                            .position(|candidate| candidate == &theme);
                }
                app::layout_window::handle_theme_selected(
                    &mut self.workspace,
                    self.window.main_window.id,
                    theme,
                )
            }
            Message::Dashboard { layout_id, event } => {
                app::layout_window::handle_dashboard_message(
                    &self.window,
                    #[cfg(target_os = "windows")]
                    &self.docking,
                    &mut self.workspace,
                    &self.market.data_sources,
                    &mut self.notifications,
                    layout_id,
                    event,
                )
            }
            Message::RemoveNotification(index) => {
                self.notifications.remove(index);
                Task::none()
            }
            Message::StartupContinueWithDefault => {
                self.workspace.save_state_enabled = true;
                self.modals.startup_warning = None;
                self.notifications.push(Toast::warn(
                    "Default layout is active. The next save will overwrite saved-state.json; the backup remains available.",
                ));
                Task::none()
            }
            Message::StartupExitWithoutOverwrite => {
                self.workspace.save_state_enabled = false;
                connector::persistent_cache::shutdown_market_cache_worker(
                    connector::persistent_cache::CACHE_WORKER_SHUTDOWN_TIMEOUT,
                );
                power_guard::windows_power::cleanup();
                iced::exit()
            }
            Message::StartupWarningNoop | Message::ConnectionOverlayNoop => Task::none(),
            Message::SetTimezone(tz) => {
                self.settings.settings.timezone = tz;
                Task::none()
            }
            Message::SetMetadataCaching(enabled) => {
                self.workspace.sidebar.set_cache_enabled(enabled);
                Task::none()
            }
            Message::SetAutoSaveWorkspaces(enabled) => {
                self.workspace.auto_save_workspaces = enabled;
                Task::none()
            }
            Message::SetRestoreLastWorkspace(enabled) => {
                self.workspace.restore_last_workspace = enabled;
                Task::none()
            }
            Message::SetMotionPreference(preference) => {
                if self.workspace.motion_preference != Some(preference) {
                    self.workspace.motion_preference = Some(preference);
                    app::persistence::save_state_task(&self.workspace, &self.window)
                } else {
                    Task::none()
                }
            }
            Message::CheckForUpdatesManual => {
                if self
                    .settings
                    .update
                    .begin_check(true, Instant::now(), chrono::Utc::now())
                {
                    let installed = self.settings.update.installed.clone();
                    let snapshot = self.settings.update.cached_snapshot.clone();
                    let proxy = self.settings.network_config.proxy.clone();
                    Task::perform(
                        update::check_for_updates(
                            installed,
                            update::TargetPlatform::current(),
                            proxy,
                            snapshot,
                        ),
                        Message::UpdateCheckCompleted,
                    )
                } else {
                    Task::none()
                }
            }
            Message::UpdateCheckCompleted(result) => {
                self.settings.update.apply_result(result, Instant::now());
                Task::none()
            }
            Message::SetAutomaticUpdateChecks(enabled) => {
                self.settings
                    .update
                    .set_automatic_checks(enabled, Instant::now());
                Task::none()
            }
            Message::DismissUpdateNotification(tag_name) => {
                self.settings.update.dismiss_notification(tag_name);
                Task::none()
            }
            Message::RefreshMetadata => {
                if let Some(task) = self.workspace.sidebar.force_refresh_metadata() {
                    task.map(Message::Sidebar)
                } else {
                    Task::none()
                }
            }
            Message::ScaleFactorChanged(value) => {
                self.settings.settings.ui_scale_factor = value;
                Task::none()
            }
            Message::InvalidateMarketDataCache => app::modals::handle_invalidate_market_data_cache(
                &mut self.modals.confirm_dialog,
                &mut self.gex.gex_coordinator,
            ),
            Message::InvalidateMarketDataCacheCompleted(result) => {
                app::modals::handle_invalidate_market_data_cache_completed(
                    &mut self.workspace,
                    &self.window,
                    &mut self.notifications,
                    result,
                )
            }
            Message::ToggleDebugTerminal(enabled) => app::modals::handle_toggle_debug_terminal(
                &mut self.modals.debug_terminal,
                &self.window,
                enabled,
            ),
            Message::DebugTerminal(message) => app::modals::handle_debug_terminal(
                &mut self.modals.debug_terminal,
                &mut self.notifications,
                message,
            ),
            Message::ToggleDialogModal(dialog) => {
                self.modals.confirm_dialog = dialog;
                Task::none()
            }
            Message::Layouts(message) => {
                let switches_workspace = matches!(
                    &message,
                    modal::layout_manager::Message::SelectActive(_)
                        | modal::layout_manager::Message::ActivateHighlighted
                        | modal::layout_manager::Message::CreateFromPreset(_)
                );
                if switches_workspace {
                    self.modals
                        .settings_page
                        .update(screen::settings_page::Message::Close);
                }
                let existing_ids = self
                    .workspace
                    .layout_manager
                    .layouts
                    .iter()
                    .map(|layout| layout.id.unique)
                    .collect::<Vec<_>>();
                let task = app::layout_window::handle_layouts(
                    &self.window,
                    &self.market.data_sources.exchange,
                    &mut self.workspace,
                    &mut self.notifications,
                    message,
                );
                if self.modals.settings_page.open
                    && let Some(created) = self
                        .workspace
                        .layout_manager
                        .layouts
                        .iter()
                        .find(|layout| !existing_ids.contains(&layout.id.unique))
                {
                    self.modals.settings_page.report_workspace_created(
                        format!("Workspace \"{}\" created.", created.id.name),
                        Instant::now(),
                    );
                }
                task
            }
            Message::MarketSwitcher(message) => {
                if matches!(&message, modal::market_switcher::Message::Toggle)
                    && !self.modals.market_switcher.is_open()
                {
                    self.workspace.sidebar.set_menu(None);
                    self.workspace.sidebar.close_overlays();
                    self.modals
                        .settings_page
                        .update(screen::settings_page::Message::Close);
                    self.workspace.layout_manager.reset_switcher_state();
                }
                app::layout_window::handle_market_switcher(
                    &mut self.modals.market_switcher,
                    &self.window,
                    &self.market.data_sources.exchange,
                    &mut self.workspace,
                    message,
                )
            }
            Message::TemplateImported(result) => {
                let existing_ids = self
                    .workspace
                    .layout_manager
                    .layouts
                    .iter()
                    .map(|layout| layout.id.unique)
                    .collect::<Vec<_>>();
                let task = app::layout_window::handle_template_imported(
                    &mut self.workspace,
                    &mut self.notifications,
                    result,
                );
                if self.modals.settings_page.open
                    && let Some(created) = self
                        .workspace
                        .layout_manager
                        .layouts
                        .iter()
                        .find(|layout| !existing_ids.contains(&layout.id.unique))
                {
                    self.modals.settings_page.report_workspace_created(
                        format!("Workspace \"{}\" imported.", created.id.name),
                        Instant::now(),
                    );
                }
                task
            }
            Message::TemplateExported(result) => {
                app::layout_window::handle_template_exported(&mut self.notifications, result)
            }
            Message::AudioStream(message) => app::modals::handle_audio_stream(
                &mut self.market.audio_stream,
                &mut self.notifications,
                message,
            ),
            Message::DataFolderRequested => {
                app::modals::handle_data_folder_requested(&mut self.notifications)
            }
            Message::OpenUrlRequested(url) => {
                app::modals::handle_open_url_requested(&mut self.notifications, url)
            }
            Message::NetworkEditor(msg) => app::modals::handle_network_editor(
                &mut self.modals.network_editor,
                &mut self.settings,
                &mut self.modals.confirm_dialog,
                &self.window,
                &mut self.workspace,
                &mut self.gex,
                msg,
            ),
            Message::Sidebar(message) => {
                if matches!(
                    &message,
                    dashboard::sidebar::Message::ToggleSidebarMenu(Some(_))
                        | dashboard::sidebar::Message::ToggleSettingsPage
                        | dashboard::sidebar::Message::OpenWorkspaceManager
                        | dashboard::sidebar::Message::TickersTable(
                            dashboard::tickers_table::Message::ToggleTable
                        )
                ) {
                    self.modals.market_switcher.dismiss();
                }
                let settings_category = match &message {
                    dashboard::sidebar::Message::ToggleSidebarMenu(Some(menu)) => {
                        screen::settings_page::SettingsCategory::from_sidebar_menu(*menu)
                    }
                    _ => None,
                };
                if let Some(category) = settings_category {
                    return Task::done(Message::SettingsPage(
                        screen::settings_page::Message::Open(Some(category)),
                    ));
                }
                app::modals::handle_sidebar(
                    &mut self.workspace,
                    &mut self.modals.settings_page,
                    &mut self.modals.network_editor,
                    &self.settings.network_config,
                    &self.market.data_sources,
                    &self.window,
                    &mut self.notifications,
                    message,
                )
            }
            Message::ApplyVolumeSizeUnit(pref) => {
                app::layout_window::handle_apply_volume_size_unit(
                    &self.workspace,
                    self.window.main_window.id,
                    &mut self.settings.settings,
                    &mut self.modals.confirm_dialog,
                    pref,
                )
            }
        }
    }

    fn startup_view_state(&self) -> startup_splash::StartupViewState {
        startup_progress_snapshot(&self.workspace, &self.window, &self.market, &self.gex)
            .view_state()
    }

    fn startup_loading_view(&self) -> Element<'_, Message> {
        let state = self.startup_view_state();
        let active = self.window.startup_loading.is_active();
        let visual_progress = if active {
            self.window.startup_loading.visual_progress()
        } else {
            state.progress
        };
        let splash_style = startup_splash::startup_splash_style(
            active,
            self.workspace.effective_motion_preference(),
            self.window.is_main_window_visible(),
        );
        let motion = match splash_style {
            startup_splash::StartupSplashStyle::Animated => {
                let elapsed = self
                    .window
                    .motion_clock
                    .saturating_duration_since(self.window.startup_loading.started_at)
                    .as_secs_f32();
                startup_splash::StartupSplashMotion::Animated {
                    elapsed_secs: elapsed,
                }
            }
            startup_splash::StartupSplashStyle::StaticFramed => {
                startup_splash::StartupSplashMotion::StaticFramed
            }
            startup_splash::StartupSplashStyle::Static => {
                startup_splash::StartupSplashMotion::Static
            }
        };
        let variant = style::brand::mark_variant_for_theme(&self.workspace.theme.0);
        startup_loading_content(state, visual_progress, motion, variant)
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if self.window.closing_startup_window == Some(id) {
            return self.startup_loading_view();
        }

        if self.window.startup_loading.is_active() {
            if id == self.window.main_window.id {
                return self.startup_loading_view();
            }

            return container(column![])
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::startup_surface)
                .into();
        }

        if self.modals.debug_terminal.is_window(id) {
            let content = self
                .modals
                .debug_terminal
                .view()
                .map(Message::DebugTerminal);
            return self.with_connection_overlay(content);
        }

        let dashboard = self.active_dashboard();
        let sidebar_pos = self.workspace.sidebar.position();
        let motion = self.workspace.motion_context(
            self.window.is_main_window_visible(),
            self.window.motion_clock,
        );

        let tickers_table = &self.workspace.sidebar.tickers_table;

        let content = if id == self.window.main_window.id {
            let settings_page_open = self.modals.settings_page.open;
            let workspace_manager_active = settings_page_open
                && self.modals.settings_page.category
                    == screen::settings_page::SettingsCategory::WorkspacesLayouts;
            let sidebar_view = self
                .workspace
                .sidebar
                .view(
                    self.market.audio_stream.volume(),
                    settings_page_open,
                    workspace_manager_active,
                )
                .map(Message::Sidebar);

            let dashboard_view = dashboard
                .view(
                    &self.window.main_window,
                    tickers_table,
                    self.settings.settings.timezone,
                    self.window.windowing_mode.allows_native_popout(),
                    motion,
                )
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                });
            #[cfg(target_os = "windows")]
            let dashboard_view = if !self.window.windowing_mode.allows_native_popout() {
                dashboard_view
            } else {
                let minimum = self
                    .dock_receiver_active()
                    .then(|| dashboard.docking_minimum())
                    .flatten();
                iced::widget::Stack::new()
                    .push(dashboard_view)
                    .push(
                        iced::widget::canvas(window::docking::Measure {
                            id,
                            layout: self
                                .workspace
                                .layout_manager
                                .active_layout_id()
                                .map(|id| id.unique),
                            minimum,
                            zoom: f64::from(self.scale_factor(id)),
                        })
                        .width(Length::Fill)
                        .height(Length::Fill),
                    )
                    .into()
            };

            let pane_area: Element<'_, Message> = if settings_page_open {
                let active_layout_name = self
                    .workspace
                    .layout_manager
                    .active_layout_id()
                    .map_or("Workspace", |id| id.name.as_str());
                let layout_count = self.workspace.layout_manager.layouts.len();
                let pane_count = dashboard.panes.len();
                let active_streams = dashboard
                    .streams
                    .trade_streams(None, |ticker| self.workspace.sidebar.ticker_info(ticker));
                screen::settings_page::view(screen::settings_page::SettingsPageContext {
                    state: &self.modals.settings_page,
                    current_theme: &self.workspace.theme.0,
                    network_editor: &self.modals.network_editor,
                    network_config: &self.settings.network_config,
                    audio_stream: &self.market.audio_stream,
                    layout_manager: &self.workspace.layout_manager,
                    tickers_table,
                    active_workspace_market: self
                        .workspace
                        .active_workspace_market(self.window.main_window.id),
                    timezone: self.settings.settings.timezone,
                    ui_scale_factor: self.settings.settings.ui_scale_factor,
                    sidebar_position: sidebar_pos,
                    volume_size_unit: self.settings.settings.volume_size_unit,
                    cache_enabled: self.workspace.sidebar.cache_enabled(),
                    metadata_loading: self.workspace.sidebar.is_metadata_loading(),
                    metadata_last_update: self.workspace.sidebar.last_metadata_update(),
                    debug_terminal_enabled: self.modals.debug_terminal.enabled(),
                    connectivity_phase: self.market.market_connectivity.phase(),
                    connected_streams: self.market.market_connectivity.connected_count(),
                    expected_streams: self.market.market_connectivity.expected_count(),
                    offline_reason: self.market.market_connectivity.last_reason(),
                    active_layout_name,
                    layout_count,
                    pane_count,
                    auto_save_workspaces: self.workspace.auto_save_workspaces,
                    restore_last_workspace: self.workspace.restore_last_workspace,
                    motion,
                    os_reduced_motion: self.workspace.os_reduced_motion,
                    network_restart_pending: self
                        .settings
                        .network_config
                        .requires_restart_from(&self.settings.running_network_config),
                    active_streams,
                    update_state: &self.settings.update,
                })
            } else {
                dashboard_view
            };

            let health = dashboard.health_summary(self.window.main_window.id);
            let active_market = self
                .workspace
                .active_workspace_market(self.window.main_window.id)
                .or(health.active_market);
            let ticker_stats = active_market.and_then(|ticker_info| {
                self.workspace
                    .sidebar
                    .tickers_table
                    .ticker_stats(&ticker_info.ticker)
            });
            let layout_name = self
                .workspace
                .layout_manager
                .active_layout_id()
                .map_or("Workspace", |id| id.name.as_str());

            let menu_open = self.workspace.sidebar.active_menu().is_some()
                || settings_page_open
                || self.modals.command_palette.is_open()
                || self.modals.market_switcher.is_open();
            let header = screen::shell::header_view(screen::shell::HeaderContext {
                layout_name,
                brand_mark: style::brand::mark_variant_for_theme(&self.workspace.theme.0),
                active_market,
                active_pane_title: health.active_pane_title,
                ticker_stats,
                connectivity_phase: self.market.market_connectivity.phase(),
                connected_streams: self.market.market_connectivity.connected_count(),
                expected_streams: self.market.market_connectivity.expected_count(),
                menu_open,
            });

            let workspace_row = match sidebar_pos {
                sidebar::Position::Left => row![sidebar_view, pane_area],
                sidebar::Position::Right => row![pane_area, sidebar_view],
            }
            .spacing(style::sizing::PANE_GAP)
            .padding(style::sizing::PANE_GAP);

            // In embedded mode, keep the docked debug terminal inside the
            // workspace area so shell chrome stays at the top and bottom.
            let workspace_area: Element<'_, Message> =
                if self.modals.debug_terminal.is_embedded_visible() {
                    let debug_panel = container(
                        self.modals
                            .debug_terminal
                            .view()
                            .map(Message::DebugTerminal),
                    )
                    .height(Length::FillPortion(2))
                    .width(Length::Fill)
                    .clip(true);
                    container(
                        column![
                            container(workspace_row)
                                .width(Length::Fill)
                                .height(Length::FillPortion(5))
                                .clip(true),
                            iced::widget::rule::horizontal(2).style(style::split_ruler),
                            debug_panel,
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .clip(true)
                    .into()
                } else {
                    container(workspace_row)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .clip(true)
                        .into()
                };

            let status_bar = screen::shell::status_bar_view(screen::shell::StatusBarContext {
                health,
                connectivity_phase: self.market.market_connectivity.phase(),
                connected_streams: self.market.market_connectivity.connected_count(),
                expected_streams: self.market.market_connectivity.expected_count(),
                offline_reason: self.market.market_connectivity.last_reason(),
                debug_terminal_enabled: self.modals.debug_terminal.enabled(),
                active_venue: active_market.map(|ticker_info| ticker_info.ticker.exchange.venue()),
                now_utc: None,
            });

            let base: Element<'_, Message> = if let Some(available) = self
                .settings
                .update
                .visible_notification()
                .filter(|_| !self.window.startup_loading.is_active())
            {
                column![
                    header,
                    screen::shell::update_banner_view(available),
                    workspace_area,
                    status_bar
                ]
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            } else {
                column![header, workspace_area, status_bar]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };

            let content = if settings_page_open {
                if let Some(dialog) = &self.modals.confirm_dialog {
                    let dialog_content =
                        confirm_dialog_container(dialog.clone(), Message::ToggleDialogModal(None));
                    main_dialog_modal(base, dialog_content, Message::ToggleDialogModal(None))
                } else {
                    base
                }
            } else if let Some(menu) = self.workspace.sidebar.active_menu() {
                self.view_with_modal(base, dashboard, menu)
            } else {
                base
            };

            if self.modals.market_switcher.is_open() {
                let switcher_view = widget::motion_reveal::reveal(
                    self.modals
                        .market_switcher
                        .view_with_motion(
                            &self.workspace.sidebar.tickers_table,
                            active_market,
                            motion,
                        )
                        .map(Message::MarketSwitcher),
                    2,
                    Duration::from_millis(style::motion::DURATION_DROPDOWN_MS),
                    false,
                    motion,
                );
                let window_width = self.window.main_window_width;
                let max_left =
                    (window_width - modal::market_switcher::DROPDOWN_WIDTH - 8.0).max(8.0);
                let left = (window_width * 0.16).clamp(8.0, 240.0).min(max_left);
                dashboard_modal(
                    content,
                    switcher_view,
                    Message::MarketSwitcher(modal::market_switcher::Message::Dismiss),
                    padding::top(style::TITLE_PADDING_TOP + style::sizing::HEADER_HEIGHT + 6.0)
                        .bottom(8.0)
                        .left(left)
                        .right(8.0),
                    Alignment::Start,
                    Alignment::Start,
                )
            } else {
                content
            }
        } else {
            container(
                dashboard
                    .view_window(
                        id,
                        &self.window.main_window,
                        tickers_table,
                        self.settings.settings.timezone,
                        self.window.windowing_mode.allows_native_popout(),
                        motion,
                    )
                    .map(move |msg| Message::Dashboard {
                        layout_id: None,
                        event: msg,
                    }),
            )
            .padding(padding::top(style::TITLE_PADDING_TOP))
            .into()
        };

        let content =
            if let Some(StartupWarning::SavedStateCorrupt { .. }) = &self.modals.startup_warning {
                main_dialog_modal(
                    content,
                    self.startup_warning_modal(),
                    Message::StartupWarningNoop,
                )
            } else {
                content
            };

        let content = if self.modals.command_palette.is_open() {
            let ctx = command_palette_context(
                &self.workspace,
                self.window.main_window.id,
                self.window.main_window_height,
                self.modals.debug_terminal.enabled(),
            );
            let palette_view = widget::motion_reveal::reveal(
                self.modals.command_palette.view(&ctx),
                1,
                Duration::from_millis(style::motion::DURATION_DROPDOWN_MS),
                false,
                motion,
            );
            main_dialog_modal(
                content,
                palette_view,
                Message::CommandPalette(modal::command_palette::Message::Close),
            )
        } else {
            content
        };

        let content = toast::Manager::new(
            content,
            self.notifications.toasts(),
            match sidebar_pos {
                sidebar::Position::Left => Alignment::Start,
                sidebar::Position::Right => Alignment::End,
            },
            Message::RemoveNotification,
        )
        .motion(motion)
        .into();

        self.with_connection_overlay(content)
    }

    fn with_connection_overlay<'a>(
        &'a self,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        if self.market.market_connectivity.overlay_visible() {
            main_dialog_modal(
                content,
                self.connection_lost_modal(),
                Message::ConnectionOverlayNoop,
            )
        } else {
            content
        }
    }

    fn connection_lost_modal(&self) -> Element<'_, Message> {
        let connected = self.market.market_connectivity.connected_count();
        let expected = self.market.market_connectivity.expected_count();
        let motion = self.workspace.motion_context(
            self.window.is_main_window_visible(),
            self.window.motion_clock,
        );
        let started_at = self
            .market
            .market_connectivity
            .incomplete_since()
            .unwrap_or(self.window.motion_clock);
        connection_lost_modal_content(connected, expected, motion, started_at)
    }

    fn startup_warning_modal(&self) -> Element<'_, Message> {
        let Some(StartupWarning::SavedStateCorrupt {
            error,
            original_path,
            backup_path,
        }) = &self.modals.startup_warning
        else {
            return container(column![]).into();
        };

        let backup_text = backup_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Backup could not be created.".to_string());

        let body = format!(
            "FlowDepth could not load your saved layout.\n\nOriginal file:\n{}\n\nBackup:\n{}\n\nError:\n{}\n\nYou can continue with a default layout. If you continue, the next save will overwrite saved-state.json. Your backup will remain available.",
            original_path.display(),
            backup_text,
            error
        );

        container(
            column![
                text("Saved layout corrupted").size(crate::style::text_size::TITLE),
                text(body)
                    .wrapping(iced::widget::text::Wrapping::Word)
                    .width(Length::Fill),
                row![
                    button(text("Open backup folder")).on_press(Message::DataFolderRequested),
                    button(text("Exit without overwriting"))
                        .style(|theme, status| style::button::transparent(theme, status, false))
                        .on_press(Message::StartupExitWithoutOverwrite),
                    button(text("Continue with default layout"))
                        .on_press(Message::StartupContinueWithDefault),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(style::spacing::LG)
            .width(Length::Fill),
        )
        .width(Length::Fixed(620.0))
        .padding(24)
        .style(style::dashboard_modal)
        .into()
    }

    fn theme(&self, _window: window::Id) -> iced_core::Theme {
        self.workspace.theme.clone().into()
    }

    fn title(&self, _window: window::Id) -> String {
        if self.modals.debug_terminal.is_window(_window) {
            return "FlowDepth Debug Terminal".to_string();
        }

        if let Some(id) = self.workspace.layout_manager.active_layout_id() {
            format!("FlowDepth [{}]", id.name)
        } else {
            "FlowDepth".to_string()
        }
    }

    fn scale_factor(&self, _window: window::Id) -> f32 {
        self.settings.settings.ui_scale_factor.into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let window_events = window::events().map(Message::WindowEvent);
        let sidebar = self.workspace.sidebar.subscription().map(Message::Sidebar);

        let exchange_streams = self
            .active_dashboard()
            .market_subscriptions(&self.market.data_sources.exchange, |ticker| {
                self.workspace.sidebar.ticker_info(ticker)
            })
            .map(Message::MarketWsEvent);

        let layout_id = self
            .workspace
            .layout_manager
            .active_layout_id()
            .map(|id| id.unique);
        let news = self
            .active_dashboard()
            .news_subscriptions(
                self.window.main_window.id,
                self.settings.running_network_config.proxy.as_ref(),
            )
            .with(layout_id)
            .map(|(layout_id, event)| Message::Dashboard { layout_id, event });
        let tick = iced::time::every(Duration::from_millis(16)).map(Message::Tick);
        let debug_terminal = if self.modals.debug_terminal.should_poll() {
            iced::time::every(Duration::from_millis(500))
                .map(|_| Message::DebugTerminal(debug_terminal::Message::Refresh))
        } else {
            Subscription::none()
        };

        let palette_open = self.modals.command_palette.is_open();
        let theme_gallery_active = self.modals.settings_page.open
            && self.modals.settings_page.category
                == screen::settings_page::SettingsCategory::Appearance
            && !palette_open;
        let theme_gallery_focus_active =
            theme_gallery_active && self.modals.settings_page.focused_theme_index.is_some();
        let layout_switcher_open = self.workspace.sidebar.is_menu_active(sidebar::Menu::Layout);
        let market_switcher_open = self.modals.market_switcher.is_open();
        let text_overlay_open = palette_open
            || layout_switcher_open
            || market_switcher_open
            || self.modals.confirm_dialog.is_some();
        let workspace_ids = self
            .workspace
            .layout_manager
            .layouts
            .iter()
            .take(9)
            .map(|layout| layout.id.unique)
            .collect::<Vec<_>>();
        let hotkeys = keyboard::listen()
            .with((
                palette_open,
                theme_gallery_focus_active,
                layout_switcher_open,
                market_switcher_open,
                text_overlay_open,
                workspace_ids,
            ))
            .filter_map(
                |(
                    (
                        palette_open,
                        theme_gallery_focus_active,
                        layout_switcher_open,
                        market_switcher_open,
                        text_overlay_open,
                        workspace_ids,
                    ),
                    event,
                )| {
                    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
                        return None;
                    };
                    if palette_open {
                        return match key {
                            keyboard::Key::Named(keyboard::key::Named::Escape) => {
                                Some(Message::GoBack)
                            }
                            keyboard::Key::Named(keyboard::key::Named::ArrowUp) => {
                                Some(Message::CommandPalette(
                                    modal::command_palette::Message::MoveSelection(-1),
                                ))
                            }
                            keyboard::Key::Named(keyboard::key::Named::ArrowDown) => {
                                Some(Message::CommandPalette(
                                    modal::command_palette::Message::MoveSelection(1),
                                ))
                            }
                            keyboard::Key::Character(value)
                                if modifiers.command()
                                    && !modifiers.shift()
                                    && value.eq_ignore_ascii_case("k") =>
                            {
                                Some(Message::CommandPalette(
                                    modal::command_palette::Message::Toggle,
                                ))
                            }
                            _ => None,
                        };
                    }
                    if market_switcher_open {
                        match &key {
                            keyboard::Key::Named(keyboard::key::Named::ArrowUp) => {
                                return Some(Message::MarketSwitcher(
                                    modal::market_switcher::Message::MoveHighlight(-1),
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::ArrowDown) => {
                                return Some(Message::MarketSwitcher(
                                    modal::market_switcher::Message::MoveHighlight(1),
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::Enter) => {
                                return Some(Message::MarketSwitcher(
                                    modal::market_switcher::Message::ActivateHighlighted,
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::Escape) => {
                                return Some(Message::GoBack);
                            }
                            _ => {}
                        }
                    }
                    if layout_switcher_open {
                        match &key {
                            keyboard::Key::Named(keyboard::key::Named::ArrowUp) => {
                                return Some(Message::Layouts(
                                    modal::layout_manager::Message::MoveHighlight(-1),
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::ArrowDown) => {
                                return Some(Message::Layouts(
                                    modal::layout_manager::Message::MoveHighlight(1),
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::Enter) => {
                                return Some(Message::Layouts(
                                    modal::layout_manager::Message::ActivateHighlighted,
                                ));
                            }
                            keyboard::Key::Named(keyboard::key::Named::Escape) => {
                                return Some(Message::GoBack);
                            }
                            _ => {}
                        }
                    }
                    match key {
                        keyboard::Key::Named(keyboard::key::Named::Escape)
                            if theme_gallery_focus_active =>
                        {
                            None
                        }
                        keyboard::Key::Named(keyboard::key::Named::Escape) => Some(Message::GoBack),
                        keyboard::Key::Character(value)
                            if modifiers.command()
                                && !modifiers.shift()
                                && value.eq_ignore_ascii_case("k") =>
                        {
                            Some(Message::CommandPalette(
                                modal::command_palette::Message::Toggle,
                            ))
                        }
                        keyboard::Key::Character(value)
                            if modifiers.control()
                                && modifiers.shift()
                                && value.eq_ignore_ascii_case("a") =>
                        {
                            Some(Message::Sidebar(
                                dashboard::sidebar::Message::ToggleSidebarMenu(Some(
                                    sidebar::Menu::AddView,
                                )),
                            ))
                        }
                        keyboard::Key::Character(value)
                            if modifiers.control()
                                && !modifiers.shift()
                                && !modifiers.alt()
                                && !text_overlay_open
                                && value.chars().count() == 1 =>
                        {
                            let digit = value.chars().next()?;
                            if ('1'..='9').contains(&digit) {
                                let index = digit.to_digit(10)? as usize - 1;
                                workspace_ids.get(index).copied().map(|id| {
                                    Message::Layouts(modal::layout_manager::Message::SelectActive(
                                        id,
                                    ))
                                })
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                },
            );

        let theme_gallery = if theme_gallery_active {
            let active_index = data::config::theme::predefined_themes()
                .iter()
                .position(|theme| theme == &self.workspace.theme.0)
                .unwrap_or(0);
            let context = (
                screen::settings_page::theme_gallery_columns_for_window(
                    self.window.main_window_width,
                ),
                self.modals.settings_page.focused_theme_index,
                active_index,
            );
            iced::event::listen_with(theme_gallery_key_event)
                .with(context)
                .filter_map(|((columns, focused_index, active_index), key)| match key {
                    ThemeGalleryKey::Navigate(action) => Some(Message::SettingsPage(
                        screen::settings_page::Message::NavigateThemes {
                            action,
                            columns,
                            active_index,
                        },
                    )),
                    ThemeGalleryKey::Activate => focused_index.and_then(|index| {
                        data::config::theme::predefined_themes()
                            .get(index)
                            .cloned()
                            .map(Message::ThemeSelected)
                    }),
                    ThemeGalleryKey::ClearFocus => focused_index.map(|_| {
                        Message::SettingsPage(screen::settings_page::Message::ClearThemeFocus)
                    }),
                })
        } else {
            Subscription::none()
        };

        Subscription::batch(vec![
            exchange_streams,
            news,
            sidebar,
            window_events,
            tick,
            debug_terminal,
            hotkeys,
            theme_gallery,
            #[cfg(target_os = "windows")]
            if self.window.windowing_mode.allows_native_popout() && !self.window.closing_main_window
            {
                window::docking::peer::listen().map(Message::DockPeerOffer)
            } else {
                Subscription::none()
            },
        ])
    }

    #[cfg(target_os = "windows")]
    fn dock_receiver_active(&self) -> bool {
        app::layout_window::dock_receiver_active(
            &self.window,
            &self.workspace,
            self.modals.confirm_dialog.as_ref(),
            self.modals.command_palette.is_open(),
        )
    }

    fn active_dashboard(&self) -> &Dashboard {
        self.workspace.active_dashboard()
    }

    fn view_with_modal<'a>(
        &'a self,
        base: Element<'a, Message>,
        dashboard: &'a Dashboard,
        menu: sidebar::Menu,
    ) -> Element<'a, Message> {
        let sidebar_pos = self.workspace.sidebar.position();

        match menu {
            sidebar::Menu::Settings => {
                let settings_modal = self.settings.settings.view(
                    &self.workspace.theme.0,
                    &self.workspace.sidebar,
                    self.modals.debug_terminal.enabled(),
                );
                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(44).bottom(4)),
                    sidebar::Position::Right => (Alignment::End, padding::right(44).bottom(4)),
                };

                let base_content = dashboard_modal(
                    base,
                    settings_modal,
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::End,
                    align_x,
                );

                if let Some(dialog) = &self.modals.confirm_dialog {
                    let dialog_content =
                        confirm_dialog_container(dialog.clone(), Message::ToggleDialogModal(None));

                    main_dialog_modal(
                        base_content,
                        dialog_content,
                        Message::ToggleDialogModal(None),
                    )
                } else {
                    base_content
                }
            }
            sidebar::Menu::Layout => {
                let manage_layout_modal = self
                    .workspace
                    .layout_manager
                    .view(&self.workspace.sidebar.tickers_table)
                    .map(Message::Layouts);

                let padding = padding::left(138.0)
                    .right(8.0)
                    .top(style::TITLE_PADDING_TOP + style::sizing::HEADER_HEIGHT + 6.0)
                    .bottom(8.0);

                dashboard_modal(
                    base,
                    manage_layout_modal,
                    Message::Layouts(modal::layout_manager::Message::Dismiss),
                    padding,
                    Alignment::Start,
                    Alignment::Start,
                )
            }
            sidebar::Menu::AddView => {
                let add_view = container(
                    column![
                        text("Add view").size(crate::style::text_size::TITLE),
                        widget::add_view::selector(2, |kind| Message::Sidebar(
                            dashboard::sidebar::Message::AddViewSelected(kind)
                        )),
                    ]
                    .spacing(12),
                )
                .width(316)
                .padding(16)
                .style(style::dashboard_modal);

                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(48).top(44)),
                    sidebar::Position::Right => (Alignment::End, padding::right(48).top(44)),
                };
                dashboard_modal(
                    base,
                    add_view,
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::Start,
                    align_x,
                )
            }
            sidebar::Menu::Audio => {
                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(48).bottom(84)),
                    sidebar::Position::Right => (Alignment::End, padding::right(48).bottom(84)),
                };

                let trade_streams_list = dashboard
                    .streams
                    .trade_streams(None, |ticker| self.workspace.sidebar.ticker_info(ticker));

                dashboard_modal(
                    base,
                    self.market
                        .audio_stream
                        .view(trade_streams_list)
                        .map(Message::AudioStream),
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::End,
                    align_x,
                )
            }
            sidebar::Menu::Network => {
                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(48).bottom(44)),
                    sidebar::Position::Right => (Alignment::End, padding::right(48).bottom(44)),
                };

                let base_content = dashboard_modal(
                    base,
                    self.modals
                        .network_editor
                        .view(
                            &self.settings.network_config,
                            self.settings
                                .network_config
                                .requires_restart_from(&self.settings.running_network_config),
                        )
                        .map(Message::NetworkEditor),
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::End,
                    align_x,
                );

                if let Some(dialog) = &self.modals.confirm_dialog {
                    let dialog_content =
                        confirm_dialog_container(dialog.clone(), Message::ToggleDialogModal(None));

                    main_dialog_modal(
                        base_content,
                        dialog_content,
                        Message::ToggleDialogModal(None),
                    )
                } else {
                    base_content
                }
            }
        }
    }

    fn restart(&mut self) -> Task<Message> {
        let mut windows_to_close: Vec<window::Id> = if self.window.startup_loading.is_active() {
            Vec::new()
        } else {
            self.active_dashboard().popout.keys().copied().collect()
        };
        windows_to_close.push(self.window.main_window.id);

        let close_windows = Task::batch(
            windows_to_close
                .into_iter()
                .map(window::close)
                .collect::<Vec<_>>(),
        );

        let (new_state, init_task) = Flowsurface::new();
        *self = new_state;

        close_windows.chain(init_task)
    }
}

#[cfg(test)]
mod startup_tests {
    use super::StartupLoading;
    use crate::widget::startup_splash::StartupProgressSnapshot;
    use data::MotionPreference;
    use std::time::{Duration, Instant};

    fn ready_snapshot() -> StartupProgressSnapshot {
        StartupProgressSnapshot {
            metadata_loading: false,
            metadata_loaded: 4,
            metadata_total: 4,
            unresolved_streams: 0,
            initializing_panes: 0,
            loading_panes: 0,
            loading_gex: 0,
            pane_count: 2,
            connectivity_online: true,
            connected_streams: 3,
            expected_streams: 3,
        }
    }

    #[test]
    fn startup_transitions_immediately_on_first_ready_tick() {
        let now = Instant::now();
        let mut startup = StartupLoading::new();
        assert!(startup.is_active());
        assert!(!startup.observe(false, now));
        assert!(!startup.observe(false, now + Duration::from_millis(16)));
        assert!(startup.observe(true, now + Duration::from_millis(16)));
        assert!(!startup.is_active());
        assert!(!startup.observe(true, now + Duration::from_millis(32)));
    }

    #[test]
    fn startup_does_not_flap_ready_before_streams_and_charts_initialize() {
        let now = Instant::now();
        let mut startup = StartupLoading::new();
        let mut snapshot = ready_snapshot();
        snapshot.unresolved_streams = 2;
        snapshot.initializing_panes = 2;
        snapshot.connectivity_online = false;
        assert!(!snapshot.dependencies_ready());
        assert!(!startup.observe(snapshot.dependencies_ready(), now));

        // Streams resolved, but saved panes still have placeholder content.
        snapshot.unresolved_streams = 0;
        snapshot.connectivity_online = true;
        assert!(!snapshot.dependencies_ready());
        assert!(!startup.observe(
            snapshot.dependencies_ready(),
            now + Duration::from_millis(16)
        ));

        // Chart initialized, initial data still loading.
        snapshot.initializing_panes = 0;
        snapshot.loading_panes = 1;
        assert!(!snapshot.dependencies_ready());
        assert!(!startup.observe(
            snapshot.dependencies_ready(),
            now + Duration::from_millis(32)
        ));

        snapshot.loading_panes = 0;
        assert!(snapshot.dependencies_ready());
        assert!(startup.observe(
            snapshot.dependencies_ready(),
            now + Duration::from_millis(48)
        ));
        assert!(!startup.is_active());
    }

    #[test]
    fn startup_visual_progress_smooths_only_in_standard_visible_mode() {
        let now = Instant::now();
        let mut startup = StartupLoading::new();
        startup.animate(
            0.5,
            MotionPreference::Standard,
            true,
            now + Duration::from_millis(16),
        );
        let first = startup.visual_progress();
        assert!(
            first > 0.0 && first < 0.5,
            "smoothed progress must stay below its target"
        );
        startup.animate(
            0.5,
            MotionPreference::Standard,
            true,
            now + Duration::from_millis(32),
        );
        let second = startup.visual_progress();
        assert!(second > first && second < 0.5);

        startup.animate(
            0.5,
            MotionPreference::Reduced,
            true,
            now + Duration::from_millis(48),
        );
        assert_eq!(startup.visual_progress(), 0.5);

        startup.animate(
            0.3,
            MotionPreference::Standard,
            true,
            now + Duration::from_millis(64),
        );
        assert!(startup.visual_progress() >= 0.3 && startup.visual_progress() < 0.5);

        let mut disabled = StartupLoading::new();
        disabled.animate(
            0.42,
            MotionPreference::Disabled,
            true,
            now + Duration::from_millis(16),
        );
        assert_eq!(disabled.visual_progress(), 0.42);

        let mut hidden = StartupLoading::new();
        hidden.animate(
            0.42,
            MotionPreference::Standard,
            false,
            now + Duration::from_millis(16),
        );
        assert_eq!(hidden.visual_progress(), 0.42);
    }

    #[test]
    fn startup_finish_releases_animation_state() {
        let now = Instant::now();
        let mut startup = StartupLoading::new();
        startup.animate(
            0.5,
            MotionPreference::Reduced,
            true,
            now + Duration::from_millis(16),
        );
        assert_eq!(startup.visual_progress(), 0.5);
        assert!(startup.observe(true, now + Duration::from_millis(32)));
        assert!(!startup.is_active());
        assert_eq!(startup.visual_progress(), 0.0);

        startup.animate(
            0.8,
            MotionPreference::Standard,
            true,
            now + Duration::from_millis(48),
        );
        assert_eq!(startup.visual_progress(), 0.0);
    }
}
