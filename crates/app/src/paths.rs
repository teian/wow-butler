//! Platform data/directory resolution matching Flutter's `path_provider`.
//!
//! The Flutter app stores its data in `<application support dir>/data`:
//! `settings.json`, `addons/<installationId>.json`, `backups/`, `cache/`.
//! These helpers resolve the same locations so existing user data is reused
//! without migration (task 1.7; see `docs/parity.md`).
//!
//! Verified on Linux against the real Flutter data directory
//! (`~/.local/share/de.fgehann.wow_butler/data`). The macOS/Windows application
//! ids are the bundle/product ids used by the Flutter runners and are to be
//! re-confirmed on those platforms (they are the milestone 0 open question).

use std::path::PathBuf;

/// Linux / Windows application id (desktop entry / product name).
#[cfg(not(target_os = "macos"))]
const APP_ID: &str = "de.fgehann.wow_butler";
/// macOS bundle id (CFBundleIdentifier of the Flutter runner).
#[cfg(target_os = "macos")]
const APP_ID: &str = "de.fgehann.wowButler";

/// The application support directory (`path_provider` /
/// `getApplicationSupportDirectory`), without the trailing `data`.
pub fn app_support_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join(APP_ID)
}

/// The WoW Butler data directory: `<app support>/data`.
pub fn data_dir() -> PathBuf {
    app_support_dir().join("data")
}

/// `<data>/settings.json`.
pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// `<data>/addons/<installationId>.json`.
pub fn addons_path(installation_id: &str) -> PathBuf {
    data_dir()
        .join("addons")
        .join(format!("{installation_id}.json"))
}

/// `<data>/backups` (default ZIP backup root when none is configured).
pub fn backups_dir() -> PathBuf {
    data_dir().join("backups")
}

/// `<data>/cache`.
pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

/// The system downloads directory (`path_provider` / `getDownloadsDirectory`),
/// used by the website-download watcher when no directory is configured.
pub fn downloads_dir() -> Option<PathBuf> {
    dirs::download_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_is_under_app_support() {
        assert_eq!(data_dir(), app_support_dir().join("data"));
        assert!(settings_path().ends_with("data/settings.json"));
        assert!(addons_path("abc123").ends_with("data/addons/abc123.json"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_matches_flutter_path_provider() {
        // path_provider on Linux: $XDG_DATA_HOME/<app id> or ~/.local/share/<app id>.
        let home = std::env::var("HOME").expect("HOME set");
        let expected = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from(&home).join(".local/share"))
            .join("de.fgehann.wow_butler")
            .join("data");
        assert_eq!(data_dir(), expected);
        // The real Flutter data directory exists on the dev machine; the Rust
        // resolution must point at the same place (no migration).
        if expected.exists() {
            assert!(expected.join("settings.json").exists());
        }
    }
}
