use super::cleanup::data_path;
use super::migration::{migrate_saved_state_value, sanitize_state};
use crate::config::state::{CURRENT_SAVED_STATE_VERSION, State};

use ::log::{error, info, warn};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const SAVED_STATE_PATH: &str = "saved-state.json";
pub(super) const SAVED_STATE_BACKUP_PATH: &str = "saved-state.backup.json";
pub(super) const SAVED_STATE_BACKUP_RETENTION: usize = 5;

#[derive(Debug, Clone)]
pub struct MigrationReport {
    pub from_version: u32,
    pub to_version: u32,
    pub warnings: Vec<String>,
}

impl MigrationReport {
    pub(super) fn new(from_version: u32) -> Self {
        Self {
            from_version,
            to_version: CURRENT_SAVED_STATE_VERSION,
            warnings: Vec::new(),
        }
    }

    pub fn migrated(&self) -> bool {
        self.from_version != self.to_version
    }

    pub fn recovered(&self) -> bool {
        !self.warnings.is_empty()
    }
}

#[derive(Clone)]
pub enum StateLoadOutcome {
    Loaded(State),
    Migrated {
        state: State,
        from_version: u32,
        to_version: u32,
        backup_path: Option<PathBuf>,
    },
    Recovered {
        state: State,
        warnings: Vec<String>,
        backup_path: Option<PathBuf>,
    },
    Corrupt {
        error: String,
        original_path: PathBuf,
        backup_path: Option<PathBuf>,
    },
    MissingDefault(State),
}

pub fn write_json_to_file(json: &str, file_name: &str) -> std::io::Result<()> {
    let path = data_path(Some(file_name));

    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid state file path")
    })?;

    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
    }

    // Write to a temp file and rename so the previous good state survives a
    // crash or partial write.
    let tmp_path = path.with_extension("tmp");

    let write_result = File::create(&tmp_path).and_then(|mut file| {
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp_path, &path)
    });

    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

pub fn read_from_file(file_name: &str) -> Result<State, Box<dyn std::error::Error>> {
    let path = data_path(Some(file_name));

    let file_open_result = File::open(&path);
    let mut file = match file_open_result {
        Ok(file) => file,
        Err(e) => return Err(Box::new(e)),
    };

    let mut contents = String::new();
    if let Err(e) = file.read_to_string(&mut contents) {
        return Err(Box::new(e));
    }

    match serde_json::from_str(&contents) {
        Ok(state) => Ok(state),
        Err(e) => {
            // If parsing fails, backup the file
            drop(file); // Close the file before renaming

            // Create backup file with different name to prevent overwriting it
            let backup_file_name = if let Some(pos) = file_name.rfind('.') {
                format!("{}_old{}", &file_name[..pos], &file_name[pos..])
            } else {
                format!("{}_old", file_name)
            };

            let backup_path = data_path(Some(&backup_file_name));

            if let Err(rename_err) = std::fs::rename(&path, &backup_path) {
                warn!(
                    "Failed to backup corrupted state file '{}' to '{}': {}",
                    path.display(),
                    backup_path.display(),
                    rename_err
                );
            } else {
                info!(
                    "Backed up corrupted state file to '{}'. It can be restored manually.",
                    backup_path.display()
                );
            }

            Err(Box::new(e))
        }
    }
}

pub fn load_saved_state_file() -> StateLoadOutcome {
    let path = data_path(Some(SAVED_STATE_PATH));
    load_saved_state_from_path(&path)
}

/// Loads the saved application state from `path`.
///
/// A missing file returns [`StateLoadOutcome::MissingDefault`]. A corrupt or
/// incompatible file is copied to a backup next to the original before
/// [`StateLoadOutcome::Corrupt`] is returned.
///
/// # Examples
///
/// ```
/// use flowsurface_data::{StateLoadOutcome, load_saved_state_from_path};
///
/// let dir = std::env::temp_dir().join(format!(
///     "flowsurface-doctest-state-{}",
///     std::process::id()
/// ));
/// let _ = std::fs::remove_dir_all(&dir);
/// std::fs::create_dir_all(&dir).unwrap();
///
/// let path = dir.join("saved-state.json");
/// assert!(matches!(
///     load_saved_state_from_path(&path),
///     StateLoadOutcome::MissingDefault(_)
/// ));
///
/// std::fs::write(&path, "{ not json").unwrap();
/// assert!(matches!(
///     load_saved_state_from_path(&path),
///     StateLoadOutcome::Corrupt { .. }
/// ));
///
/// std::fs::remove_dir_all(&dir).unwrap();
/// ```
pub fn load_saved_state_from_path(path: &Path) -> StateLoadOutcome {
    info!("SAVED_STATE LoadStart | path={}", path.display());

    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            info!("SAVED_STATE Missing | action=default");
            return StateLoadOutcome::MissingDefault(State::default());
        }
        Err(err) => {
            error!("SAVED_STATE ReadFailed | error={err}");
            return StateLoadOutcome::Corrupt {
                error: err.to_string(),
                original_path: path.to_path_buf(),
                backup_path: backup_saved_state(path, "corrupt").ok(),
            };
        }
    };

    let mut value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => {
            error!("SAVED_STATE ParseFailed | error={err}");
            let backup_path = backup_saved_state(path, "corrupt").ok();
            return StateLoadOutcome::Corrupt {
                error: err.to_string(),
                original_path: path.to_path_buf(),
                backup_path,
            };
        }
    };

    let report = migrate_saved_state_value(&mut value);
    if report.migrated() {
        info!(
            "SAVED_STATE MigrateStart | from_version={} to_version={}",
            report.from_version, report.to_version
        );
    }

    if report.from_version > CURRENT_SAVED_STATE_VERSION {
        let error = format!(
            "saved state version {} is newer than supported version {}",
            report.from_version, CURRENT_SAVED_STATE_VERSION
        );
        error!("SAVED_STATE Incompatible | error={error}");
        return StateLoadOutcome::Corrupt {
            error,
            original_path: path.to_path_buf(),
            backup_path: backup_saved_state(path, "incompatible").ok(),
        };
    }

    let mut state: State = match serde_json::from_value(value) {
        Ok(state) => state,
        Err(err) => {
            error!("SAVED_STATE DeserializeFailed | error={err}");
            let backup_path = backup_saved_state(path, "corrupt").ok();
            return StateLoadOutcome::Corrupt {
                error: err.to_string(),
                original_path: path.to_path_buf(),
                backup_path,
            };
        }
    };

    let migrated = report.migrated();
    let from_version = report.from_version;
    let to_version = report.to_version;
    state.saved_state_version = CURRENT_SAVED_STATE_VERSION;
    let mut warnings = report.warnings;
    sanitize_state(&mut state, &mut warnings);

    if migrated {
        let backup_path = backup_saved_state(path, "v0").ok();
        match serde_json::to_string(&state)
            .map_err(std::io::Error::other)
            .and_then(|json| write_json_to_file_atomic_at(&json, path))
        {
            Ok(()) => {
                info!(
                    "SAVED_STATE Migrated | from_version={} to_version={} backup={}",
                    from_version,
                    to_version,
                    backup_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "none".to_string())
                );
            }
            Err(err) => warn!("SAVED_STATE MigratedWriteFailed | error={err}"),
        }

        return StateLoadOutcome::Migrated {
            state,
            from_version,
            to_version,
            backup_path,
        };
    }

    if !warnings.is_empty() {
        let backup_path = backup_saved_state(path, "recovered").ok();
        warn!("SAVED_STATE Recovered | warnings={}", warnings.join("; "));
        match serde_json::to_string(&state)
            .map_err(std::io::Error::other)
            .and_then(|json| write_json_to_file_atomic_at(&json, path))
        {
            Ok(()) => {
                info!(
                    "SAVED_STATE RecoveredWriteComplete | backup={}",
                    backup_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "none".to_string())
                );
            }
            Err(err) => warn!("SAVED_STATE RecoveredWriteFailed | error={err}"),
        }
        return StateLoadOutcome::Recovered {
            state,
            warnings,
            backup_path,
        };
    }

    StateLoadOutcome::Loaded(state)
}

pub fn save_saved_state_atomic(state: &State) -> std::io::Result<()> {
    let path = data_path(Some(SAVED_STATE_PATH));
    let json = serde_json::to_string(state).map_err(std::io::Error::other)?;
    write_json_to_file_atomic_at(&json, &path)
}

pub fn write_json_to_file_atomic_at(json: &str, path: &Path) -> std::io::Result<()> {
    info!("SAVED_STATE SaveStart | path={}", path.display());
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid state file path")
    })?;

    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
    }

    let tmp_path = path.with_extension("json.tmp");
    info!(
        "SAVED_STATE SaveAtomic | tmp={} final={}",
        tmp_path.display(),
        path.display()
    );

    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
    }

    if path.exists() {
        let rolling_backup = parent.join(SAVED_STATE_BACKUP_PATH);
        std::fs::copy(path, &rolling_backup)?;
    }

    #[cfg(target_os = "windows")]
    {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
    }

    std::fs::rename(&tmp_path, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp_path);
    })?;

    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }

    cleanup_saved_state_backups(parent);
    info!("SAVED_STATE SaveComplete | path={}", path.display());
    Ok(())
}

fn backup_saved_state(path: &Path, reason: &str) -> std::io::Result<PathBuf> {
    if !path.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "saved state file does not exist",
        ));
    }

    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid state file path")
    })?;
    let backup_path = parent.join(format!(
        "saved-state.{reason}.{}.json",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    ));
    std::fs::copy(path, &backup_path)?;
    info!("SAVED_STATE BackupCreated | path={}", backup_path.display());
    Ok(backup_path)
}

fn cleanup_saved_state_backups(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };

    let mut backups = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if name.starts_with("saved-state.") && name.ends_with(".json") {
                Some((path, entry.metadata().and_then(|m| m.modified()).ok()))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();

    backups.sort_by_key(|(_, modified)| *modified);
    let remove_count = backups.len().saturating_sub(SAVED_STATE_BACKUP_RETENTION);
    for (path, _) in backups.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}
