pub mod aggr;
pub mod audio;
pub mod chart;
pub mod config;
pub mod layout;
pub mod log;
pub mod metadata;
pub mod news;
pub mod orderflow;
pub mod panel;
mod persistence;
pub mod store;
pub mod stream;
pub mod tickers_table;
pub mod util;

pub use audio::AudioStream;
pub use config::ScaleFactor;
pub use config::motion::MotionPreference;
pub use config::network::{Network, TradeFetchMode};
pub use config::sidebar::{self, Sidebar};
pub use config::state::{CURRENT_SAVED_STATE_VERSION, Layouts, State};
pub use config::theme::Theme;
pub use config::timezone::UserTimezone;
pub use layout::{Dashboard, Layout, Pane};
pub use metadata::{MarketMetadata, MetadataSource};
pub use persistence::{
    InternalError, MigrationReport, SAVED_STATE_PATH, StateLoadOutcome, cleanup_old_market_data,
    data_path, load_saved_state_file, load_saved_state_from_path,
    migrate_legacy_workspace_market_context, open_data_folder, open_url, read_from_file,
    save_saved_state_atomic, write_json_to_file, write_json_to_file_atomic_at,
};
pub use store::TickerStore;
