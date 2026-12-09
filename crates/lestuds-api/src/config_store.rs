//! Serialized read-modify-write updates to the shared `config.json`.
//!
//! Pairing approval, the capture route's last-used lane, and the desktop settings
//! view all change different fields of one file. They take the same
//! [`ConfigLock`], re-read the live configuration under that lock, save the full
//! document atomically, and only then publish it to the shared lock. Two writers
//! therefore cannot race and overwrite each other's fields.

use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::{io, path::Path};

use lestuds_store::config::{Config, ConfigError, Token};
use tokio::sync::{Mutex, RwLock};

/// Serializes read-modify-write changes to the shared configuration.
///
/// One instance is created by the process that hosts the API and is cloned into
/// [`crate::AppState`], [`crate::ApiHandle`], the pairing manager and the desktop
/// settings service. The lock is per process; M3 assumes one process writes config.
pub type ConfigLock = Arc<Mutex<()>>;

/// A callback a test can run while holding the config mutation lock.
type ConfigReadHook = Arc<dyn Fn() + Send + Sync>;

static CONFIG_READ_HOOK: OnceLock<StdMutex<Option<ConfigReadHook>>> = OnceLock::new();

/// A test hook installed between a config read and its save.
///
/// Tests use this to pause every writer in the same window. With one shared
/// [`ConfigLock`] the writes serialize and preserve each other's fields; without
/// it every writer saves the same stale document. Production never installs one.
#[doc(hidden)]
pub struct ConfigReadHookGuard;

impl Drop for ConfigReadHookGuard {
    fn drop(&mut self) {
        *hook_slot().lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[doc(hidden)]
#[must_use]
pub fn install_config_read_hook(hook: impl Fn() + Send + Sync + 'static) -> ConfigReadHookGuard {
    *hook_slot().lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    ConfigReadHookGuard
}

fn hook_slot() -> &'static StdMutex<Option<ConfigReadHook>> {
    CONFIG_READ_HOOK.get_or_init(|| StdMutex::new(None))
}

pub fn run_config_read_hook() {
    let hook = hook_slot()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(hook) = hook {
        hook();
    }
}

/// Apply `update` to the live configuration, save it, then publish it.
///
/// The live config is re-read *under* `lock`, so a writer never saves a stale copy
/// captured before another writer committed. When the update leaves the document
/// unchanged, the file is not rewritten. Returns whether the configuration changed.
///
/// # Errors
///
/// Returns [`ConfigError::Io`] or [`ConfigError::InvalidConfig`] when the new
/// document cannot be saved. On failure the live configuration is unchanged.
pub async fn update_config(
    home: &Path,
    config: &RwLock<Config>,
    lock: &Mutex<()>,
    update: impl FnOnce(&mut Config),
) -> Result<bool, ConfigError> {
    let _guard = lock.lock().await;
    let current = config.read().await.clone();
    run_config_read_hook();
    let mut next = current.clone();
    update(&mut next);
    if next == current {
        return Ok(false);
    }
    // Disk IO runs on a blocking thread while the lock stays held, so writes
    // remain serialized without stalling the runtime.
    save_off_thread(&next, home).await?;
    *config.write().await = next;
    Ok(true)
}

/// Save `config` to `home` on a blocking thread.
///
/// # Errors
///
/// Propagates [`Config::save`] failures; a panicked or cancelled save is
/// reported as [`ConfigError::Io`].
pub async fn save_off_thread(config: &Config, home: &Path) -> Result<(), ConfigError> {
    let config = config.clone();
    let home = home.to_path_buf();
    tokio::task::spawn_blocking(move || config.save(&home))
        .await
        .map_err(|error| ConfigError::Io(io::Error::other(error)))?
}

/// Persist a new loopback port. The caller validates the range.
///
/// # Errors
///
/// Propagates [`update_config`] save failures.
pub async fn set_port(
    home: &Path,
    config: &RwLock<Config>,
    lock: &Mutex<()>,
    port: u16,
) -> Result<(), ConfigError> {
    update_config(home, config, lock, |live| live.port = port).await?;
    Ok(())
}

/// Persist the auto-file capture toggle.
///
/// # Errors
///
/// Propagates [`update_config`] save failures.
pub async fn set_auto_file(
    home: &Path,
    config: &RwLock<Config>,
    lock: &Mutex<()>,
    enabled: bool,
) -> Result<(), ConfigError> {
    update_config(home, config, lock, |live| {
        live.auto_file_captures = enabled;
    })
    .await?;
    Ok(())
}

/// Persist the removal of one paired extension origin.
///
/// # Errors
///
/// Propagates [`update_config`] save failures.
pub async fn remove_paired_origin(
    home: &Path,
    config: &RwLock<Config>,
    lock: &Mutex<()>,
    origin: &str,
) -> Result<(), ConfigError> {
    update_config(home, config, lock, |live| {
        live.paired_origins.retain(|paired| paired != origin);
    })
    .await?;
    Ok(())
}

/// Write a fresh `0600` token, then swap the live shared token.
///
/// The shared configuration lock serializes rotation against pairing approval, so
/// an approval either delivers the new token or the extension re-pairs after the
/// old token stops verifying. The old token is invalid for requests as soon as
/// its replacement is published here.
///
/// # Errors
///
/// Propagates [`Token::rotate`] random or filesystem failures. On failure the live
/// token is unchanged.
pub async fn rotate_token(
    home: &Path,
    token: &RwLock<Token>,
    lock: &Mutex<()>,
) -> Result<Token, ConfigError> {
    let _guard = lock.lock().await;
    let home = home.to_path_buf();
    let rotated = tokio::task::spawn_blocking(move || Token::rotate(&home))
        .await
        .map_err(|error| ConfigError::Io(io::Error::other(error)))??;
    *token.write().await = rotated.clone();
    Ok(rotated)
}
