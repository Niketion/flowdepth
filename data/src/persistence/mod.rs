//! Saved-state persistence, atomic writes, migration/sanitization and data cleanup.

mod cleanup;
mod migration;
mod state_io;

pub use cleanup::{cleanup_old_market_data, data_path, open_data_folder, open_url};
pub use migration::migrate_legacy_workspace_market_context;
pub use state_io::{
    MigrationReport, SAVED_STATE_PATH, StateLoadOutcome, load_saved_state_file,
    load_saved_state_from_path, read_from_file, save_saved_state_atomic, write_json_to_file,
    write_json_to_file_atomic_at,
};

#[derive(thiserror::Error, Debug, Clone)]
pub enum InternalError {
    #[error("Fetch error: {0}")]
    Fetch(String),
    #[error("Layout error: {0}")]
    Layout(String),
}

#[cfg(test)]
mod tests;
