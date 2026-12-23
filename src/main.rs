#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod chart;
#[cfg(test)]
mod config_verification;
mod connector;
mod debug_terminal;
mod indicators;
mod layout;
mod logger;
mod market_service;
mod modal;
mod notify;
mod power_guard;
mod screen;
mod style;
mod version;
mod widget;
mod window;
mod windowing;

use connector::client::DataSources;
use data::config::theme::default_theme;
use data::{layout::WindowSpec, sidebar};
use layout::LayoutId;
use modal::{LayoutManager, ThemeEditor, audio::AudioStream, network_editor::NetworkEditor};
use modal::{dashboard_modal, main_dialog_modal};
use notify::Notifications;
use screen::dashboard::{self, Dashboard};
use widget::{
    confirm_dialog_container,
    toast::{self, Toast},
    tooltip,
};

use crate::widget::pick_list;
use iced::{
    Alignment, Element, Length, Subscription, Task, Theme, keyboard, padding,
    widget::{
        button, column, container, progress_bar, row, scrollable, text,
        tooltip::Position as TooltipPosition,
    },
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

const STARTUP_MIN_VISIBLE: Duration = Duration::from_millis(900);
const STARTUP_READY_SETTLE: Duration = Duration::from_millis(650);
const STARTUP_WINDOW_WIDTH: f32 = 500.0;
const STARTUP_WINDOW_HEIGHT: f32 = 420.0;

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
            fonts: vec![
                Cow::Borrowed(style::AZERET_MONO_BYTES),
                Cow::Borrowed(style::ICONS_BYTES),
            ],
            default_text_size: style::text_size::BODY.into(),
            ..Default::default()
        })
        .title(Flowsurface::title)
        .theme(Flowsurface::theme)
        .scale_factor(Flowsurface::scale_factor)
        .subscription(Flowsurface::subscription);

    if let Err(err) = daemon.run() {
        let message = format!("Runtime error: {err}");
        log::error!("{message}");
        logger::report_stderr(&message);
    }
}

struct Flowsurface {
    main_window: window::Window,
    sidebar: dashboard::Sidebar,
    layout_manager: LayoutManager,
    theme_editor: ThemeEditor,
    network_editor: NetworkEditor,
    network_config: data::Network,
    data_sources: Arc<DataSources>,
    audio_stream: AudioStream,
    confirm_dialog: Option<screen::ConfirmDialog<Message>>,
    startup_warning: Option<StartupWarning>,
    save_state_enabled: bool,
    volume_size_unit: exchange::SizeUnit,
    ui_scale_factor: data::ScaleFactor,
    timezone: data::UserTimezone,
    theme: data::Theme,
    notifications: Notifications,
    windowing_mode: WindowingMode,
    market_connectivity: market_service::MarketConnectivity,
    iceberg_detectors: connector::iceberg::IcebergDetectorRegistry,
    debug_terminal: debug_terminal::State,
    gex_coordinator: connector::gex::GexDataCoordinator,
    deribit_options_client: Option<exchange::options::deribit::DeribitOptionsClient>,
    quantwheel_gex_client: Option<exchange::options::quantwheel::QuantWheelGexClient>,
    derive_options_client: Option<exchange::options::derive::DeriveOptionsClient>,
    gex_monitor_client: Option<exchange::options::gex_monitor::GexMonitorClient>,
    startup_loading: StartupLoading,
    startup_main_window_target: StartupMainWindowTarget,
    closing_startup_window: Option<window::Id>,
}

#[derive(Debug, Clone, Copy)]
struct StartupMainWindowTarget {
    position: window::Position,
    size: iced::Size,
}

#[derive(Debug)]
struct StartupLoading {
    started_at: Instant,
    ready_since: Option<Instant>,
    finished: bool,
}

impl StartupLoading {
    fn new() -> Self {
        Self {
            started_at: Instant::now(),
            ready_since: None,
            finished: false,
        }
    }

    fn is_active(&self) -> bool {
        !self.finished
    }

    fn observe(&mut self, ready: bool, now: Instant) -> bool {
        if self.finished {
            return false;
        }
        if !ready {
            self.ready_since = None;
            return false;
        }

        let ready_since = *self.ready_since.get_or_insert(now);
        if now.duration_since(self.started_at) >= STARTUP_MIN_VISIBLE
            && now.duration_since(ready_since) >= STARTUP_READY_SETTLE
        {
            self.finished = true;
            return true;
        }

        false
    }
}

struct StartupViewState {
    progress: f32,
    detail: String,
}

fn startup_fun_message() -> &'static str {
    const MESSAGES: &[&str] = &[
        "Oiling the gears…",
        "Decoding market-maker intentions…",
        "Calling Wall Street…",
        "Teaching candles to behave…",
        "Convincing liquidity to show up…",
        "Counting invisible orders…",
        "Calibrating the crystal ball…",
        "Negotiating with the spread…",
        "Waking up the order book…",
        "Asking the whales to make room…",
        "Polishing the price ladder…",
        "Herding rogue candlesticks…",
        "Synchronizing with New York…",
        "Looking for the missing liquidity…",
        "Reading tea leaves in the tape…",
        "Turning coffee into alpha…",
        "Checking if the trend is still your friend…",
        "Summoning the opening bell…",
        "Feeding the data hamsters…",
        "Aligning bids and asks…",
        "Looking under the spread…",
        "Warming up the matching engine…",
        "Making volatility feel welcome…",
        "Asking the bears to wait outside…",
        "Convincing bulls to take the stairs…",
        "Counting ticks so you do not have to…",
        "Finding support in all the right places…",
        "Making resistance slightly less resistant…",
        "Checking whether the candles are sentient…",
        "Translating whale noises into charts…",
        "Rehearsing a very convincing breakout…",
        "Removing emotions from the order book…",
    ];
    let elapsed_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    MESSAGES[(elapsed_ms / 2_200) as usize % MESSAGES.len()]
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
        revision: u64,
        result: Result<(), String>,
    },
    QuantWheelGexFetchCompleted(connector::gex::QuantWheelFetchCompletion),
    DeriveInstrumentsFetchCompleted(connector::gex::DeriveInstrumentsFetchResult),
    DeriveTradesFetchCompleted(connector::gex::DeriveTradesFetchResult),
    GexProxyFetchCompleted(
        (
            exchange::options::OptionsUnderlying,
            Result<exchange::options::gex_monitor::GexProxyHistoryResponse, Arc<str>>,
        ),
    ),
    WindowEvent(window::Event),
    ExitRequested(HashMap<window::Id, WindowSpec>),
    RestartRequested(Option<HashMap<window::Id, WindowSpec>>),
    SaveStateRequested(HashMap<window::Id, WindowSpec>),
    GoBack,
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
    RefreshMetadata,
    ApplyVolumeSizeUnit(exchange::SizeUnit),
    RemoveNotification(usize),
    StartupContinueWithDefault,
    StartupExitWithoutOverwrite,
    StartupWarningNoop,
    ConnectionOverlayNoop,
    ToggleDialogModal(Option<screen::ConfirmDialog<Message>>),
    ThemeEditor(modal::theme_editor::Message),
    NetworkEditor(modal::network_editor::Message),
    Layouts(modal::layout_manager::Message),
    TemplateImported(Result<Option<Vec<u8>>, String>),
    TemplateExported(Result<Option<String>, String>),
    AudioStream(modal::audio::Message),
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
            main_window: window::Window::new(main_window_id),
            layout_manager: saved_state.layout_manager,
            theme_editor: ThemeEditor::new(saved_state.custom_theme),
            audio_stream,
            sidebar,
            data_sources,
            confirm_dialog: None,
            startup_warning,
            save_state_enabled,
            timezone: saved_state.timezone,
            ui_scale_factor: saved_state.scale_factor,
            volume_size_unit: saved_state.volume_size_unit,
            theme: saved_state.theme,
            notifications: Notifications::new(),
            network_config: saved_state.network.clone(),
            network_editor: NetworkEditor::new(&saved_state.network, None),
            windowing_mode,
            market_connectivity: market_service::MarketConnectivity::new(),
            iceberg_detectors: connector::iceberg::IcebergDetectorRegistry::default(),
            debug_terminal: debug_terminal::State::new(saved_state.debug_terminal_enabled),
            gex_coordinator: connector::gex::GexDataCoordinator::default(),
            deribit_options_client,
            quantwheel_gex_client,
            derive_options_client,
            gex_monitor_client,
            startup_loading: StartupLoading::new(),
            startup_main_window_target,
            closing_startup_window: None,
        };

        if let Some(err) = audio_init_err {
            state
                .notifications
                .push(Toast::error(format!("Audio disabled: {err}")));
        }

        match &state.startup_warning {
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

        if state.layout_manager.layouts.is_empty() {
            log::error!("No layouts available after loading state; creating a default layout");
            state.layout_manager = LayoutManager::new();
        }

        let active_layout_id = state
            .layout_manager
            .active_layout_id()
            .or_else(|| {
                state
                    .layout_manager
                    .layouts
                    .first()
                    .map(|layout| &layout.id)
            })
            .map(|layout| layout.unique);

        let load_layout = active_layout_id
            .map(|uid| state.load_layout(uid, main_window_id))
            .unwrap_or_else(|| {
                log::error!("No active layout could be selected at startup");
                Task::none()
            });

        (
            state,
            open_main_window
                .discard()
                .chain(load_layout)
                .chain(launch_sidebar.map(Message::Sidebar)),
        )
    }

    fn apply_connectivity_transition(
        &mut self,
        transition: market_service::ConnectivityTransition,
    ) -> Task<Message> {
        match transition {
            market_service::ConnectivityTransition::None => Task::none(),
            market_service::ConnectivityTransition::WentOffline => {
                log::warn!(
                    "MARKET Offline | connected_streams={} expected_streams={} reason={:?}",
                    self.market_connectivity.connected_count(),
                    self.market_connectivity.expected_count(),
                    self.market_connectivity.last_reason()
                );
                Task::none()
            }
            market_service::ConnectivityTransition::Restored => {
                log::info!(
                    "MARKET Restored | connected_streams={} expected_streams={} action=resume_and_backfill",
                    self.market_connectivity.connected_count(),
                    self.market_connectivity.expected_count()
                );
                self.gex_coordinator.reconnect();

                let data_sources = Arc::clone(&self.data_sources);
                let main_window_id = self.main_window.id;
                let reconnect_time = exchange::UnixMs::now();
                self.active_dashboard_mut()
                    .execute_reconnect_backfill(&data_sources, main_window_id, reconnect_time)
                    .map(move |msg| Message::Dashboard {
                        layout_id: None,
                        event: msg,
                    })
            }
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::MarketWsEvent(event) => app::market_events::handle_ws_event(self, event),
            Message::Tick(now) => app::tick::handle(self, now),
            Message::GexFetchCompleted(completion) => {
                app::market_events::handle_gex_fetch_completed(self, completion)
            }
            Message::GexPersistentSaveCompleted { revision, result } => {
                app::market_events::handle_gex_persistent_save_completed(self, revision, result)
            }
            Message::QuantWheelGexFetchCompleted(result) => {
                app::market_events::handle_quantwheel_gex_fetch_completed(self, result)
            }
            Message::GexProxyFetchCompleted(result) => {
                app::market_events::handle_gex_proxy_fetch_completed(self, result)
            }
            Message::DeriveInstrumentsFetchCompleted(completion) => {
                app::market_events::handle_derive_instruments_fetch_completed(self, completion)
            }
            Message::DeriveTradesFetchCompleted(completion) => {
                app::market_events::handle_derive_trades_fetch_completed(self, completion)
            }
            Message::WindowEvent(event) => app::layout_window::handle_window_event(self, event),
            Message::ExitRequested(windows) => {
                app::layout_window::handle_exit_requested(self, windows)
            }
            Message::SaveStateRequested(windows) => {
                app::layout_window::handle_save_state_requested(self, windows)
            }
            Message::RestartRequested(windows) => {
                app::layout_window::handle_restart_requested(self, windows)
            }
            Message::GoBack => app::layout_window::handle_go_back(self),
            Message::ThemeSelected(theme) => app::layout_window::handle_theme_selected(self, theme),
            Message::Dashboard { layout_id, event } => {
                app::layout_window::handle_dashboard_message(self, layout_id, event)
            }
            Message::RemoveNotification(index) => {
                self.notifications.remove(index);
                Task::none()
            }
            Message::StartupContinueWithDefault => {
                self.save_state_enabled = true;
                self.startup_warning = None;
                self.notifications.push(Toast::warn(
                    "Default layout is active. The next save will overwrite saved-state.json; the backup remains available.",
                ));
                Task::none()
            }
            Message::StartupExitWithoutOverwrite => {
                self.save_state_enabled = false;
                power_guard::windows_power::cleanup();
                iced::exit()
            }
            Message::StartupWarningNoop | Message::ConnectionOverlayNoop => Task::none(),
            Message::SetTimezone(tz) => {
                self.timezone = tz;
                Task::none()
            }
            Message::SetMetadataCaching(enabled) => {
                self.sidebar.set_cache_enabled(enabled);
                Task::none()
            }
            Message::RefreshMetadata => {
                if let Some(task) = self.sidebar.force_refresh_metadata() {
                    task.map(Message::Sidebar)
                } else {
                    Task::none()
                }
            }
            Message::ScaleFactorChanged(value) => {
                self.ui_scale_factor = value;
                Task::none()
            }
            Message::InvalidateMarketDataCache => {
                app::modals::handle_invalidate_market_data_cache(self)
            }
            Message::InvalidateMarketDataCacheCompleted(result) => {
                app::modals::handle_invalidate_market_data_cache_completed(self, result)
            }
            Message::ToggleDebugTerminal(enabled) => {
                app::modals::handle_toggle_debug_terminal(self, enabled)
            }
            Message::DebugTerminal(message) => app::modals::handle_debug_terminal(self, message),
            Message::ToggleDialogModal(dialog) => {
                self.confirm_dialog = dialog;
                Task::none()
            }
            Message::Layouts(message) => app::layout_window::handle_layouts(self, message),
            Message::TemplateImported(result) => {
                app::layout_window::handle_template_imported(self, result)
            }
            Message::TemplateExported(result) => {
                app::layout_window::handle_template_exported(self, result)
            }
            Message::AudioStream(message) => app::modals::handle_audio_stream(self, message),
            Message::DataFolderRequested => app::modals::handle_data_folder_requested(self),
            Message::OpenUrlRequested(url) => app::modals::handle_open_url_requested(self, url),
            Message::ThemeEditor(msg) => app::modals::handle_theme_editor(self, msg),
            Message::NetworkEditor(msg) => app::modals::handle_network_editor(self, msg),
            Message::Sidebar(message) => app::modals::handle_sidebar(self, message),
            Message::ApplyVolumeSizeUnit(pref) => {
                app::layout_window::handle_apply_volume_size_unit(self, pref)
            }
        }
    }

    fn startup_dependencies_ready(&self) -> bool {
        let mut dashboard = self
            .active_dashboard()
            .startup_load_status(self.main_window.id);
        if self.deribit_options_client.is_none() {
            dashboard.loading_gex = 0;
        }

        !self.sidebar.is_metadata_loading()
            && dashboard.is_ready()
            && self.market_connectivity.is_online()
    }

    fn startup_view_state(&self) -> StartupViewState {
        let (metadata_loaded, metadata_total) = self.sidebar.metadata_loading_progress();
        let mut dashboard = self
            .active_dashboard()
            .startup_load_status(self.main_window.id);
        if self.deribit_options_client.is_none() {
            dashboard.loading_gex = 0;
        }

        if self.sidebar.is_metadata_loading() {
            let ratio = if metadata_total == 0 {
                0.0
            } else {
                metadata_loaded as f32 / metadata_total as f32
            };
            return StartupViewState {
                progress: 0.08 + ratio * 0.24,
                detail: format!("Loading market metadata ({metadata_loaded}/{metadata_total})…"),
            };
        }
        if dashboard.unresolved_streams > 0 {
            return StartupViewState {
                progress: 0.42,
                detail: format!(
                    "Resolving data sources for {} chart{}…",
                    dashboard.unresolved_streams,
                    if dashboard.unresolved_streams == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
            };
        }
        if dashboard.initializing_panes > 0 {
            return StartupViewState {
                progress: 0.56,
                detail: format!(
                    "Preparing {} chart{}…",
                    dashboard.initializing_panes,
                    if dashboard.initializing_panes == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
            };
        }
        if !self.market_connectivity.is_online() {
            let connected = self.market_connectivity.connected_count();
            let expected = self.market_connectivity.expected_count();
            let ratio = if expected == 0 {
                0.0
            } else {
                connected as f32 / expected as f32
            };
            return StartupViewState {
                progress: 0.62 + ratio * 0.14,
                detail: if expected == 0 {
                    "Starting market services…".to_string()
                } else {
                    format!("Connecting market streams ({connected}/{expected})…")
                },
            };
        }
        if dashboard.loading_panes > 0 {
            return StartupViewState {
                progress: 0.82,
                detail: format!(
                    "Loading initial data for {} chart{}…",
                    dashboard.loading_panes,
                    if dashboard.loading_panes == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
            };
        }
        if dashboard.loading_gex > 0 {
            return StartupViewState {
                progress: 0.92,
                detail: "Loading options and GEX data…".to_string(),
            };
        }

        StartupViewState {
            progress: 0.98,
            detail: if dashboard.pane_count == 0 {
                "Preparing workspace…".to_string()
            } else {
                "Opening workspace…".to_string()
            },
        }
    }

    fn startup_loading_view(&self) -> Element<'_, Message> {
        let state = self.startup_view_state();
        let modal = container(
            column![
                widget::startup_loading_animation(),
                text("Starting FlowSurface")
                    .size(crate::style::text_size::TITLE)
                    .font(iced::Font {
                        weight: iced::font::Weight::Bold,
                        ..Default::default()
                    }),
                progress_bar(0.0..=1.0, state.progress).girth(Length::Fixed(8.0)),
                text(state.detail)
                    .size(crate::style::text_size::BODY)
                    .style(|_| iced::widget::text::Style {
                        color: Some(iced::Color::from_rgb8(148, 155, 164)),
                    }),
                text(startup_fun_message())
                    .size(crate::style::text_size::SMALL)
                    .style(|_| iced::widget::text::Style {
                        color: Some(iced::Color::from_rgb8(114, 120, 128)),
                    }),
            ]
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .spacing(18),
        )
        .width(Length::Fixed(440.0))
        .padding([28, 34])
        .style(style::startup_modal);

        container(modal)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(style::startup_backdrop)
            .into()
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if self.closing_startup_window == Some(id) {
            return self.startup_loading_view();
        }

        if self.startup_loading.is_active() {
            if id == self.main_window.id {
                return self.startup_loading_view();
            }

            return container(column![])
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::startup_backdrop)
                .into();
        }

        if self.debug_terminal.is_window(id) {
            let content = self.debug_terminal.view().map(Message::DebugTerminal);
            return self.with_connection_overlay(content);
        }

        let dashboard = self.active_dashboard();
        let sidebar_pos = self.sidebar.position();

        let tickers_table = &self.sidebar.tickers_table;

        let content = if id == self.main_window.id {
            let sidebar_view = self
                .sidebar
                .view(
                    self.audio_stream.volume(),
                    self.market_connectivity.phase(),
                    self.market_connectivity.connected_count(),
                    self.market_connectivity.expected_count(),
                )
                .map(Message::Sidebar);

            let dashboard_view = dashboard
                .view(
                    &self.main_window,
                    tickers_table,
                    self.timezone,
                    self.windowing_mode.allows_native_popout(),
                )
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                });

            let header_title = {
                #[cfg(target_os = "macos")]
                {
                    iced::widget::center(
                        text("FLOWSURFACE")
                            .font(iced::Font {
                                weight: iced::font::Weight::Bold,
                                ..Default::default()
                            })
                            .size(crate::style::text_size::TITLE)
                            .style(style::title_text),
                    )
                    .height(20)
                    .align_y(Alignment::Center)
                    .padding(padding::top(4))
                }
                #[cfg(not(target_os = "macos"))]
                {
                    column![]
                }
            };

            let base = column![
                header_title,
                match sidebar_pos {
                    sidebar::Position::Left => row![sidebar_view, dashboard_view,],
                    sidebar::Position::Right => row![dashboard_view, sidebar_view],
                }
                .spacing(4)
                .padding(8),
            ];

            // In embedded mode, show debug terminal as a docked bottom panel
            let base_with_debug = if self.debug_terminal.is_embedded_visible() {
                let debug_panel = container(self.debug_terminal.view().map(Message::DebugTerminal))
                    .height(Length::FillPortion(2))
                    .width(Length::Fill);
                column![
                    container(base).height(Length::FillPortion(5)),
                    iced::widget::rule::horizontal(2).style(style::split_ruler),
                    debug_panel,
                ]
                .into()
            } else {
                base.into()
            };

            if let Some(menu) = self.sidebar.active_menu() {
                self.view_with_modal(base_with_debug, dashboard, menu)
            } else {
                base_with_debug
            }
        } else {
            container(
                dashboard
                    .view_window(
                        id,
                        &self.main_window,
                        tickers_table,
                        self.timezone,
                        self.windowing_mode.allows_native_popout(),
                    )
                    .map(move |msg| Message::Dashboard {
                        layout_id: None,
                        event: msg,
                    }),
            )
            .padding(padding::top(style::TITLE_PADDING_TOP))
            .into()
        };

        let content = if let Some(StartupWarning::SavedStateCorrupt { .. }) = &self.startup_warning
        {
            main_dialog_modal(
                content,
                self.startup_warning_modal(),
                Message::StartupWarningNoop,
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
        .into();

        self.with_connection_overlay(content)
    }

    fn with_connection_overlay<'a>(
        &'a self,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        if self.market_connectivity.overlay_visible() {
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
        let connected = self.market_connectivity.connected_count();
        let expected = self.market_connectivity.expected_count();

        let status_icon = container(text("!").size(36))
            .width(Length::Fixed(64.0))
            .height(Length::Fixed(64.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|theme: &Theme| {
                let palette = theme.palette();
                container::Style {
                    text_color: Some(palette.danger.base.color),
                    background: Some(palette.danger.weak.color.into()),
                    ..container::Style::default()
                }
            });

        container(
            column![
                status_icon,
                text("No connection").size(crate::style::text_size::TITLE),
                text("Market data is temporarily unavailable. Charts are paused to prevent incomplete or misleading updates.")
                    .wrapping(iced::widget::text::Wrapping::Word)
                    .width(Length::Fill),
                text(format!(
                    "Reconnecting automatically… ({connected}/{expected} streams restored)"
                ))
                .size(crate::style::text_size::BODY),
                text("As soon as the connection is restored, missing trades and candles will be fetched and the charts will resume.")
                    .wrapping(iced::widget::text::Wrapping::Word)
                    .width(Length::Fill),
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

    fn startup_warning_modal(&self) -> Element<'_, Message> {
        let Some(StartupWarning::SavedStateCorrupt {
            error,
            original_path,
            backup_path,
        }) = &self.startup_warning
        else {
            return container(column![]).into();
        };

        let backup_text = backup_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Backup could not be created.".to_string());

        let body = format!(
            "FlowSurface could not load your saved layout.\n\nOriginal file:\n{}\n\nBackup:\n{}\n\nError:\n{}\n\nYou can continue with a default layout. If you continue, the next save will overwrite saved-state.json. Your backup will remain available.",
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
            .spacing(16)
            .width(Length::Fill),
        )
        .width(Length::Fixed(620.0))
        .padding(24)
        .style(style::dashboard_modal)
        .into()
    }

    fn theme(&self, _window: window::Id) -> iced_core::Theme {
        self.theme.clone().into()
    }

    fn title(&self, _window: window::Id) -> String {
        if self.debug_terminal.is_window(_window) {
            return "Flowsurface Debug Terminal".to_string();
        }

        if let Some(id) = self.layout_manager.active_layout_id() {
            format!("Flowsurface [{}]", id.name)
        } else {
            "Flowsurface".to_string()
        }
    }

    fn scale_factor(&self, _window: window::Id) -> f32 {
        self.ui_scale_factor.into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let window_events = window::events().map(Message::WindowEvent);
        let sidebar = self.sidebar.subscription().map(Message::Sidebar);

        let exchange_streams = self
            .active_dashboard()
            .market_subscriptions(&self.data_sources.exchange)
            .map(Message::MarketWsEvent);

        let layout_id = self.layout_manager.active_layout_id().map(|id| id.unique);
        let news = self
            .active_dashboard()
            .news_subscriptions(self.main_window.id, self.network_config.proxy.as_ref())
            .with(layout_id)
            .map(|(layout_id, event)| Message::Dashboard { layout_id, event });
        let tick = iced::time::every(Duration::from_millis(16)).map(Message::Tick);
        let debug_terminal = if self.debug_terminal.should_poll() {
            iced::time::every(Duration::from_millis(500))
                .map(|_| Message::DebugTerminal(debug_terminal::Message::Refresh))
        } else {
            Subscription::none()
        };

        let hotkeys = keyboard::listen().filter_map(|event| {
            let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
                return None;
            };
            match key {
                keyboard::Key::Named(keyboard::key::Named::Escape) => Some(Message::GoBack),
                keyboard::Key::Character(value)
                    if modifiers.control()
                        && !modifiers.shift()
                        && value.eq_ignore_ascii_case("k") =>
                {
                    Some(Message::Sidebar(dashboard::sidebar::Message::TickersTable(
                        dashboard::tickers_table::Message::ToggleTable,
                    )))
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
                _ => None,
            }
        });

        Subscription::batch(vec![
            exchange_streams,
            news,
            sidebar,
            window_events,
            tick,
            debug_terminal,
            hotkeys,
        ])
    }

    fn debug_window_label(&self, id: window::Id) -> &'static str {
        if id == self.main_window.id {
            "main"
        } else if self.debug_terminal.is_window(id) {
            "debug_terminal"
        } else if self.active_dashboard().popout.contains_key(&id) {
            "popout"
        } else {
            "unknown"
        }
    }

    fn active_dashboard(&self) -> &Dashboard {
        let active_layout = self
            .layout_manager
            .active_layout_id()
            .expect("No active layout");
        self.layout_manager
            .get(active_layout.unique)
            .map(|layout| &layout.dashboard)
            .expect("No active dashboard")
    }

    fn active_dashboard_mut(&mut self) -> &mut Dashboard {
        let active_layout = self
            .layout_manager
            .active_layout_id()
            .expect("No active layout");
        self.layout_manager
            .get_mut(active_layout.unique)
            .map(|layout| &mut layout.dashboard)
            .expect("No active dashboard")
    }

    fn sync_gex_dashboard(&mut self, now: exchange::UnixMs) {
        let coordinator = &mut self.gex_coordinator;
        for dashboard in self.layout_manager.iter_dashboards_mut() {
            dashboard.sync_gex(coordinator, now);
        }
    }

    fn load_layout(&mut self, layout_uid: uuid::Uuid, main_window: window::Id) -> Task<Message> {
        if let Err(err) = self.layout_manager.set_active_layout(layout_uid) {
            log::error!("Failed to set active layout: {}", err);
            return Task::none();
        }

        self.layout_manager
            .park_inactive_layouts(layout_uid, main_window);

        let windowing_mode = self.windowing_mode;
        let open_native_popouts = !self.startup_loading.is_active();
        self.layout_manager
            .get_mut(layout_uid)
            .map(|layout| {
                layout
                    .dashboard
                    .load_layout(main_window, windowing_mode, open_native_popouts)
                    .map(move |msg| Message::Dashboard {
                        layout_id: Some(layout_uid),
                        event: msg,
                    })
            })
            .unwrap_or_else(|| {
                log::error!("Active layout missing after selection: {}", layout_uid);
                Task::none()
            })
    }

    fn open_startup_popouts(&mut self) -> Task<Message> {
        if !self.windowing_mode.allows_native_popout() {
            return Task::none();
        }
        let Some(layout_id) = self.layout_manager.active_layout_id().map(|id| id.unique) else {
            return Task::none();
        };

        self.layout_manager
            .get_mut(layout_id)
            .map(|layout| {
                layout
                    .dashboard
                    .open_popout_windows()
                    .map(move |event| Message::Dashboard {
                        layout_id: Some(layout_id),
                        event,
                    })
            })
            .unwrap_or_else(Task::none)
    }

    fn open_main_dashboard_window(&mut self) -> Task<Message> {
        let old_window = self.main_window.id;
        let target = self.startup_main_window_target;
        let config = window::Settings {
            size: target.size,
            position: target.position,
            exit_on_close_request: false,
            ..window::settings()
        };
        let (new_window, open) = window::open(config);
        self.closing_startup_window = Some(old_window);
        self.main_window = window::Window::new(new_window);

        Task::batch([window::close(old_window), open.then(|_| Task::none())])
    }

    fn view_with_modal<'a>(
        &'a self,
        base: Element<'a, Message>,
        dashboard: &'a Dashboard,
        menu: sidebar::Menu,
    ) -> Element<'a, Message> {
        let sidebar_pos = self.sidebar.position();

        match menu {
            sidebar::Menu::Settings => {
                let settings_modal = {
                    let theme_picklist = {
                        let mut themes: Vec<iced::Theme> = iced_core::Theme::ALL.to_vec();

                        let default_theme = iced_core::Theme::Custom(default_theme().into());
                        themes.push(default_theme);

                        if let Some(custom_theme) = &self.theme_editor.custom_theme {
                            themes.push(custom_theme.clone());
                        }

                        pick_list(themes, Some(self.theme.0.clone()), |theme| {
                            Message::ThemeSelected(theme)
                        })
                    };

                    let toggle_theme_editor = button(text("Theme editor")).on_press(
                        Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(Some(
                            sidebar::Menu::ThemeEditor,
                        ))),
                    );

                    let timezone_picklist = pick_list(
                        [data::UserTimezone::Utc, data::UserTimezone::Local],
                        Some(self.timezone),
                        Message::SetTimezone,
                    );

                    let size_in_quote_ccy_checkbox = {
                        let is_active = match self.volume_size_unit {
                            exchange::SizeUnit::Quote => true,
                            exchange::SizeUnit::Base => false,
                        };

                        let checkbox = iced::widget::checkbox(is_active)
                            .label("Size in quote currency")
                            .on_toggle(|checked| {
                                let on_dialog_confirm = Message::ApplyVolumeSizeUnit(if checked {
                                    exchange::SizeUnit::Quote
                                } else {
                                    exchange::SizeUnit::Base
                                });

                                let confirm_dialog = screen::ConfirmDialog::new(
                                    "Changing size display currency requires application restart"
                                        .to_string(),
                                    Box::new(on_dialog_confirm.clone()),
                                )
                                .with_confirm_btn_text("Restart now".to_string());

                                Message::ToggleDialogModal(Some(confirm_dialog))
                            });

                        tooltip(
                            checkbox,
                            Some(
                                "Display sizes/volumes in quote currency (USD).\n- Has no effect on inverse perps or open interest",
                            ),
                            TooltipPosition::Top,
                        )
                    };

                    let cache_metadata_checkbox = {
                        let cache_enabled = self.sidebar.cache_enabled();

                        let checkbox = tooltip(
                            iced::widget::checkbox(cache_enabled)
                                .label("Cache ticker metadata")
                                .on_toggle(Message::SetMetadataCaching),
                            Some("Cache ticker metadata for faster startup."),
                            TooltipPosition::Top,
                        );

                        if !cache_enabled {
                            column![row![checkbox].height(24).align_y(iced::Alignment::Center)]
                        } else {
                            let loading = self.sidebar.is_metadata_loading();

                            let refresh_btn = {
                                let btn = button(crate::style::icon_text(
                                    crate::style::Icon::Refresh,
                                    12,
                                ))
                                .style(move |theme, status| {
                                    style::button::modifier(theme, status, loading)
                                });
                                let btn = if loading {
                                    btn
                                } else {
                                    btn.on_press(Message::RefreshMetadata)
                                };

                                tooltip(
                                    btn,
                                    if loading { None } else { Some("Refresh now") },
                                    TooltipPosition::Top,
                                )
                            };

                            let last_updated = {
                                let last_update = self.sidebar.last_metadata_update();

                                let label = if loading {
                                    "Refreshing metadata…".to_string()
                                } else {
                                    match last_update {
                                        Some(at) => {
                                            format!(
                                                "Metadata last update: {}",
                                                data::util::relative_time_label(at)
                                            )
                                        }
                                        None => "Metadata not fetched yet".to_string(),
                                    }
                                };

                                text(label)
                                    .size(crate::style::text_size::SMALL)
                                    .style(style::secondary_text)
                            };

                            column![
                                row![checkbox, refresh_btn]
                                    .align_y(iced::Alignment::Center)
                                    .spacing(8),
                                last_updated,
                            ]
                            .spacing(4)
                        }
                    };

                    let sidebar_pos_picklist = pick_list(
                        [sidebar::Position::Left, sidebar::Position::Right],
                        Some(sidebar_pos),
                        |pos| {
                            Message::Sidebar(dashboard::sidebar::Message::SetSidebarPosition(pos))
                        },
                    );

                    let scale_factor = {
                        let current_value: f32 = self.ui_scale_factor.into();

                        let decrease_btn = if current_value > data::config::MIN_SCALE {
                            button(text("-"))
                                .on_press(Message::ScaleFactorChanged((current_value - 0.1).into()))
                        } else {
                            button(text("-"))
                        };

                        let increase_btn = if current_value < data::config::MAX_SCALE {
                            button(text("+"))
                                .on_press(Message::ScaleFactorChanged((current_value + 0.1).into()))
                        } else {
                            button(text("+"))
                        };

                        container(
                            row![
                                decrease_btn,
                                text(format!("{:.0}%", current_value * 100.0))
                                    .size(crate::style::text_size::SECTION),
                                increase_btn,
                            ]
                            .align_y(Alignment::Center)
                            .spacing(8)
                            .padding(4),
                        )
                        .style(style::modal_container)
                    };

                    let debug_terminal_checkbox = {
                        let checkbox = iced::widget::checkbox(self.debug_terminal.enabled())
                            .label("Debug terminal")
                            .on_toggle(Message::ToggleDebugTerminal);

                        tooltip(
                            checkbox,
                            Some("Open a popup terminal with detailed application logs"),
                            TooltipPosition::Top,
                        )
                    };

                    let open_data_folder = {
                        let button =
                            button(text("Open data folder")).on_press(Message::DataFolderRequested);

                        tooltip(
                            button,
                            Some("Open the folder where the data & config is stored"),
                            TooltipPosition::Top,
                        )
                    };

                    let invalidate_market_data_cache = {
                        let clear_button = button(text("Invalidate market-data cache")).on_press(
                            Message::ToggleDialogModal(Some(
                                screen::ConfirmDialog::new(
                                    "This deletes all cached market data and restarts indicator analysis. Continue?"
                                        .to_string(),
                                    Box::new(Message::InvalidateMarketDataCache),
                                )
                                .with_confirm_btn_text("Invalidate cache".to_string()),
                            )),
                        );

                        tooltip(
                            clear_button,
                            Some(
                                "Delete cached klines, trades, open interest and bubble summaries, then fetch them again",
                            ),
                            TooltipPosition::Top,
                        )
                    };

                    let version_info = {
                        let (version_label, commit_label) = version::app_build_version_parts();

                        let github_link_button =
                            button(text(version_label).size(crate::style::text_size::EMPHASIS))
                                .padding(0)
                                .style(style::button::text_link)
                                .on_press(Message::OpenUrlRequested(Cow::Borrowed(
                                    version::GITHUB_REPOSITORY_URL,
                                )));

                        let github_button: Element<'_, Message> = iced::widget::tooltip(
                            github_link_button,
                            container(
                                row![
                                    text("GitHub"),
                                    style::icon_text(style::Icon::ExternalLink, 12),
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center),
                            )
                            .style(style::tooltip)
                            .padding(8),
                            TooltipPosition::Top,
                        )
                        .into();

                        if let (Some(commit_label), Some(commit_url)) =
                            (commit_label, version::build_commit_url())
                        {
                            let commit_button =
                                button(text(commit_label).size(crate::style::text_size::SMALL))
                                    .padding(0)
                                    .style(style::button::text_link_secondary)
                                    .on_press(Message::OpenUrlRequested(Cow::Owned(commit_url)));

                            column![github_button, commit_button]
                                .spacing(2)
                                .align_x(Alignment::End)
                                .into()
                        } else {
                            github_button
                        }
                    };

                    let footer = column![
                        container(version_info)
                            .width(iced::Length::Fill)
                            .align_x(Alignment::End),
                    ]
                    .spacing(8);

                    let column_content = split_column![
                        column![open_data_folder,].spacing(8),
                        column![text("Sidebar position").size(crate::style::text_size::SECTION), sidebar_pos_picklist,].spacing(12),
                        column![text("Time zone").size(crate::style::text_size::SECTION), timezone_picklist,].spacing(12),
                        column![
                            text("Market data").size(crate::style::text_size::SECTION),
                            size_in_quote_ccy_checkbox,
                            cache_metadata_checkbox,
                            invalidate_market_data_cache,
                        ].spacing(12),
                        column![text("Theme").size(crate::style::text_size::SECTION), theme_picklist,].spacing(12),
                        column![text("Interface scale").size(crate::style::text_size::SECTION), scale_factor,].spacing(12),
                        column![
                            text("Experimental").size(crate::style::text_size::SECTION),
                            column![
                                debug_terminal_checkbox,
                                toggle_theme_editor
                            ]
                            .spacing(8),
                        ]
                        .spacing(12),
                        footer,
                        ; spacing = 16, align_x = Alignment::Start
                    ];

                    let content = scrollable::Scrollable::with_direction(
                        column_content,
                        scrollable::Direction::Vertical(
                            scrollable::Scrollbar::new().width(8).scroller_width(6),
                        ),
                    );

                    container(content)
                        .align_x(Alignment::Start)
                        .width(iced::Length::Fit.max(240))
                        .padding(24)
                        .style(style::dashboard_modal)
                };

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

                if let Some(dialog) = &self.confirm_dialog {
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
                let manage_layout_modal = {
                    container(
                        self.layout_manager
                            .view(&self.sidebar.tickers_table)
                            .map(Message::Layouts),
                    )
                    .width(if self.layout_manager.is_selecting_market() {
                        420
                    } else {
                        260
                    })
                    .padding(24)
                    .style(style::dashboard_modal)
                };

                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(48).top(84)),
                    sidebar::Position::Right => (Alignment::End, padding::right(48).top(84)),
                };

                dashboard_modal(
                    base,
                    manage_layout_modal,
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::Start,
                    align_x,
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

                let trade_streams_list = dashboard.streams.trade_streams(None);

                dashboard_modal(
                    base,
                    self.audio_stream
                        .view(trade_streams_list)
                        .map(Message::AudioStream),
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::End,
                    align_x,
                )
            }
            sidebar::Menu::ThemeEditor => {
                let (align_x, padding) = match sidebar_pos {
                    sidebar::Position::Left => (Alignment::Start, padding::left(44).bottom(4)),
                    sidebar::Position::Right => (Alignment::End, padding::right(44).bottom(4)),
                };

                dashboard_modal(
                    base,
                    self.theme_editor
                        .view(&self.theme.0)
                        .map(Message::ThemeEditor),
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
                    self.network_editor
                        .view(&self.network_config)
                        .map(Message::NetworkEditor),
                    Message::Sidebar(dashboard::sidebar::Message::ToggleSidebarMenu(None)),
                    padding,
                    Alignment::End,
                    align_x,
                );

                if let Some(dialog) = &self.confirm_dialog {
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

    fn save_state_to_disk(&mut self, windows: &HashMap<window::Id, WindowSpec>) {
        self.active_dashboard_mut()
            .popout
            .iter_mut()
            .for_each(|(id, (_, window_spec))| {
                if let Some(new_window_spec) = windows.get(id) {
                    *window_spec = *new_window_spec;
                }
            });

        self.sidebar.sync_tickers_table_settings();

        let mut ser_layouts = vec![];
        for layout in &self.layout_manager.layouts {
            if let Some(layout) = self.layout_manager.get(layout.id.unique) {
                let serialized_dashboard = data::Dashboard::from(&layout.dashboard);
                ser_layouts.push(data::Layout {
                    name: layout.id.name.clone(),
                    dashboard: serialized_dashboard,
                });
            }
        }

        let layouts = data::Layouts {
            layouts: ser_layouts,
            active_layout: self
                .layout_manager
                .active_layout_id()
                .map(|layout| layout.name.to_string())
                .clone(),
        };

        let main_window_spec = windows
            .iter()
            .find(|(id, _)| **id == self.main_window.id)
            .map(|(_, spec)| *spec);

        let audio_cfg = data::AudioStream::from(&self.audio_stream);

        let state = data::State::from_parts(
            layouts,
            self.theme.clone(),
            self.theme_editor.custom_theme.clone().map(data::Theme),
            main_window_spec,
            self.timezone,
            self.sidebar.state.clone(),
            self.ui_scale_factor,
            audio_cfg,
            self.network_config.for_persistence(),
            self.volume_size_unit,
            self.debug_terminal.enabled(),
            self.sidebar.cache_enabled(),
        );

        match data::save_saved_state_atomic(&state) {
            Ok(()) => {
                log::info!("Persisted state to {}", data::SAVED_STATE_PATH);
            }
            Err(e) => {
                log::error!("SAVED_STATE SaveFailed | error={e}");
            }
        }

        self.sidebar.persist_metadata_cache();
    }

    fn restart(&mut self) -> Task<Message> {
        let mut windows_to_close: Vec<window::Id> = if self.startup_loading.is_active() {
            Vec::new()
        } else {
            self.active_dashboard().popout.keys().copied().collect()
        };
        windows_to_close.push(self.main_window.id);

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
    use super::{STARTUP_MIN_VISIBLE, STARTUP_READY_SETTLE, StartupLoading};
    use std::time::{Duration, Instant};

    #[test]
    fn startup_finishes_only_after_dependencies_stay_ready() {
        let now = Instant::now();
        let mut startup = StartupLoading {
            started_at: now - STARTUP_MIN_VISIBLE,
            ready_since: None,
            finished: false,
        };

        assert!(!startup.observe(true, now));
        assert!(!startup.observe(false, now + Duration::from_millis(100)));
        assert!(!startup.observe(true, now + Duration::from_millis(200)));
        assert!(startup.observe(
            true,
            now + Duration::from_millis(200) + STARTUP_READY_SETTLE
        ));
        assert!(!startup.is_active());
    }
}
