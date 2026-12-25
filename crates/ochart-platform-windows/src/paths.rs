//! Application data paths derived from the user's local app data folder.

use std::path::PathBuf;

use ochart_platform::{PlatformError, PlatformErrorKind};

/// Directory name under `%LOCALAPPDATA%` owned by OChart.
const APP_DIRECTORY_NAME: &str = "OChart";

/// Returns `%LOCALAPPDATA%\OChart` without creating it.
///
/// Falls back to `%USERPROFILE%\AppData\Local\OChart` when `LOCALAPPDATA` is unset.
///
/// # Errors
///
/// Returns [`PlatformErrorKind::NotFound`] when neither environment variable is available.
pub fn app_data_dir() -> Result<PathBuf, PlatformError> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(local).join(APP_DIRECTORY_NAME));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join(APP_DIRECTORY_NAME));
    }
    Err(PlatformError::new(
        PlatformErrorKind::NotFound,
        "neither LOCALAPPDATA nor USERPROFILE is set",
    ))
}

/// Returns `%LOCALAPPDATA%\OChart`, creating the directory (and parents) when missing.
///
/// # Errors
///
/// Returns an error when the app data directory cannot be resolved or created.
pub fn ensure_app_data_dir() -> Result<PathBuf, PlatformError> {
    let directory = app_data_dir()?;
    std::fs::create_dir_all(&directory)?;
    Ok(directory)
}
