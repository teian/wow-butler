//! Platform data/directory resolution matching Flutter's `path_provider`.
//!
//! The app stores its data in `<application support dir>/data`:
//! `settings.json`, `addons/<installationId>.json`, `backups/`, `cache/`.
//!
//! **App ID changed from `de.fgehann.wow_butler` to `wow-butler`** — existing
//! Flutter-era data at `~/.local/share/de.fgehann.wow_butler/data/` must be
//! manually migrated to `~/.local/share/wow-butler/data/`.

use std::path::PathBuf;

/// Application id for data directory and window identity.
const APP_ID: &str = "wow-butler";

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
    fn linux_data_dir_uses_app_id() {
        let home = std::env::var("HOME").expect("HOME set");
        let expected = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from(&home).join(".local/share"))
            .join("wow-butler")
            .join("data");
        assert_eq!(data_dir(), expected);
    }
}
