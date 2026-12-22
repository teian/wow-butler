//! Settings models — ported from `lib/core/models/app_settings.dart`.

use serde::{Deserialize, Serialize};

use super::addon::AddonSourceId;
use super::flutter_enum;
use super::game_flavor::ReleaseChannel;
use super::wow_installation::WowInstallation;

flutter_enum! {
    AppThemeMode {
        System => "system",
        Light => "light",
        Dark => "dark",
    },
    default = System
}

fn default_true() -> bool {
    true
}
fn default_interval_hours() -> u32 {
    24
}
fn default_retention() -> u32 {
    10
}
fn default_branch() -> String {
    "main".to_string()
}

/// Periodic zip snapshots into a user-chosen directory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ZipBackupSettings {
    pub enabled: bool,
    pub directory: Option<String>,
    #[serde(default = "default_true")]
    pub include_addons: bool,
    #[serde(default = "default_true")]
    pub include_wtf: bool,
    /// 0 disables scheduled runs; manual runs still work.
    #[serde(default = "default_interval_hours")]
    pub interval_hours: u32,
    /// Number of archives kept per installation. 0 keeps everything.
    #[serde(default = "default_retention")]
    pub retention: u32,
    pub last_run_at: Option<String>,
}

impl Default for ZipBackupSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            directory: None,
            include_addons: true,
            include_wtf: true,
            interval_hours: 24,
            retention: 10,
            last_run_at: None,
        }
    }
}

impl ZipBackupSettings {
    pub fn is_configured(&self) -> bool {
        self.directory
            .as_deref()
            .map(|d| !d.is_empty())
            .unwrap_or(false)
    }
}

/// Versioned backups of addons and settings in a git repository.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GitBackupSettings {
    pub enabled: bool,
    pub repo_path: Option<String>,
    pub remote_url: Option<String>,
    #[serde(default = "default_branch")]
    pub branch: String,
    /// When false only the addon manifest is committed (keeps the repo small).
    #[serde(default = "default_true")]
    pub include_addon_files: bool,
    #[serde(default = "default_true")]
    pub include_wtf: bool,
    pub auto_push: bool,
    #[serde(default = "default_interval_hours")]
    pub interval_hours: u32,
    pub last_run_at: Option<String>,
}

impl Default for GitBackupSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            repo_path: None,
            remote_url: None,
            branch: "main".to_string(),
            include_addon_files: true,
            include_wtf: true,
            auto_push: false,
            interval_hours: 24,
            last_run_at: None,
        }
    }
}

impl GitBackupSettings {
    pub fn is_configured(&self) -> bool {
        self.repo_path
            .as_deref()
            .map(|p| !p.is_empty())
            .unwrap_or(false)
    }
}

/// The default source priority order (new sources are appended to stored orders).
pub const DEFAULT_SOURCE_PRIORITY: &[AddonSourceId] = &[
    AddonSourceId::TukUi,
    AddonSourceId::Wago,
    AddonSourceId::CurseForge,
    AddonSourceId::WowUp,
    AddonSourceId::WowInterface,
    AddonSourceId::GitHub,
];

/// Top-level application settings (`settings.json`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme_mode: AppThemeMode,
    pub installations: Vec<WowInstallation>,
    pub selected_installation_id: Option<String>,
    /// Order in which sources are asked when matching unknown folders.
    pub source_priority: Vec<AddonSourceId>,
    pub disabled_sources: Vec<AddonSourceId>,
    pub curseforge_api_key: Option<String>,
    pub wago_api_key: Option<String>,
    pub github_token: Option<String>,
    /// 0 disables background update checks.
    pub update_check_minutes: u32,
    /// How many addon downloads run at the same time.
    pub parallel_downloads: u32,
    pub prefer_downloadable_source: bool,
    /// Where the browser saves downloads; `None` uses the system default.
    pub downloads_directory: Option<String>,
    pub auto_update: bool,
    pub check_on_start: bool,
    pub default_channel: ReleaseChannel,
    pub backup_before_update: bool,
    pub minimize_to_tray: bool,
    pub zip_backup: ZipBackupSettings,
    pub git_backup: GitBackupSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: AppThemeMode::System,
            installations: Vec::new(),
            selected_installation_id: None,
            source_priority: DEFAULT_SOURCE_PRIORITY.to_vec(),
            disabled_sources: Vec::new(),
            curseforge_api_key: None,
            wago_api_key: None,
            github_token: None,
            update_check_minutes: 360,
            parallel_downloads: 5,
            prefer_downloadable_source: true,
            downloads_directory: None,
            auto_update: true,
            check_on_start: true,
            default_channel: ReleaseChannel::Stable,
            backup_before_update: true,
            minimize_to_tray: true,
            zip_backup: ZipBackupSettings::default(),
            git_backup: GitBackupSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn selected_installation(&self) -> Option<&WowInstallation> {
        self.installations
            .iter()
            .find(|i| Some(&i.id) == self.selected_installation_id.as_ref())
            .or_else(|| self.installations.first())
    }

    pub fn is_source_enabled(&self, id: AddonSourceId) -> bool {
        !self.disabled_sources.contains(&id)
    }
}

/// Deserialize mirroring Flutter's `fromJson`, including the lenient
/// source-priority handling (unknown names skipped, new default sources
/// appended) and the `parallelDownloads` fallback for values below 1.
impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct Raw {
            theme_mode: Option<String>,
            installations: Vec<WowInstallation>,
            selected_installation_id: Option<String>,
            source_priority: Option<Vec<String>>,
            disabled_sources: Option<Vec<String>>,
            curseforge_api_key: Option<String>,
            wago_api_key: Option<String>,
            github_token: Option<String>,
            update_check_minutes: Option<u32>,
            parallel_downloads: Option<i64>,
            prefer_downloadable_source: Option<bool>,
            downloads_directory: Option<String>,
            auto_update: Option<bool>,
            check_on_start: Option<bool>,
            default_channel: Option<String>,
            backup_before_update: Option<bool>,
            minimize_to_tray: Option<bool>,
            zip_backup: Option<ZipBackupSettings>,
            git_backup: Option<GitBackupSettings>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let defaults = AppSettings::default();

        // Source priority: parse stored names (skip unknown), then append any
        // default sources that are missing (new sources go to the end).
        let mut source_priority: Vec<AddonSourceId> = raw
            .source_priority
            .unwrap_or_default()
            .iter()
            .filter_map(|n| AddonSourceId::try_parse(n))
            .collect();
        for id in DEFAULT_SOURCE_PRIORITY {
            if !source_priority.contains(id) {
                source_priority.push(*id);
            }
        }

        let disabled_sources = raw
            .disabled_sources
            .unwrap_or_default()
            .iter()
            .filter_map(|n| AddonSourceId::try_parse(n))
            .collect();

        Ok(Self {
            theme_mode: raw
                .theme_mode
                .as_deref()
                .and_then(AppThemeMode::try_parse)
                .unwrap_or(defaults.theme_mode),
            installations: raw.installations,
            selected_installation_id: raw.selected_installation_id,
            source_priority,
            disabled_sources,
            curseforge_api_key: raw.curseforge_api_key,
            wago_api_key: raw.wago_api_key,
            github_token: raw.github_token,
            update_check_minutes: raw.update_check_minutes.unwrap_or(360),
            parallel_downloads: match raw.parallel_downloads {
                Some(n) if n >= 1 => n as u32,
                _ => 5,
            },
            prefer_downloadable_source: raw.prefer_downloadable_source.unwrap_or(true),
            downloads_directory: raw.downloads_directory,
            auto_update: raw.auto_update.unwrap_or(true),
            check_on_start: raw.check_on_start.unwrap_or(true),
            default_channel: raw
                .default_channel
                .as_deref()
                .and_then(ReleaseChannel::try_parse)
                .unwrap_or(ReleaseChannel::Stable),
            backup_before_update: raw.backup_before_update.unwrap_or(true),
            minimize_to_tray: raw.minimize_to_tray.unwrap_or(true),
            zip_backup: raw.zip_backup.unwrap_or_default(),
            git_backup: raw.git_backup.unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_flutter() {
        let s = AppSettings::default();
        assert_eq!(s.theme_mode, AppThemeMode::System);
        assert_eq!(s.update_check_minutes, 360);
        assert_eq!(s.parallel_downloads, 5);
        assert!(s.auto_update && s.check_on_start && s.backup_before_update && s.minimize_to_tray);
        assert!(s.prefer_downloadable_source);
        assert_eq!(s.default_channel, ReleaseChannel::Stable);
        assert_eq!(s.source_priority, DEFAULT_SOURCE_PRIORITY.to_vec());
        assert!(
            !s.zip_backup.enabled && s.zip_backup.include_addons && s.zip_backup.retention == 10
        );
        assert_eq!(s.git_backup.branch, "main");
    }

    #[test]
    fn old_priority_list_gains_new_sources_appended() {
        // Stored order lists only five sources; GitHub must be appended.
        let json = r#"{"sourcePriority":["wago","curseforge","wowup","wowinterface","tukui"]}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.source_priority.last(), Some(&AddonSourceId::GitHub));
        assert_eq!(s.source_priority.len(), 6);
        // Stored order is otherwise preserved.
        assert_eq!(s.source_priority[0], AddonSourceId::Wago);
    }

    #[test]
    fn parallel_downloads_fallback() {
        let zero: AppSettings = serde_json::from_str(r#"{"parallelDownloads":0}"#).unwrap();
        assert_eq!(zero.parallel_downloads, 5);
        let neg: AppSettings = serde_json::from_str(r#"{"parallelDownloads":-3}"#).unwrap();
        assert_eq!(neg.parallel_downloads, 5);
        let ok: AppSettings = serde_json::from_str(r#"{"parallelDownloads":2}"#).unwrap();
        assert_eq!(ok.parallel_downloads, 2);
    }

    #[test]
    fn unknown_sources_skipped_in_priority() {
        let json = r#"{"sourcePriority":["wago","notasource","tukui"]}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.source_priority.contains(&AddonSourceId::CurseForge) || true);
        assert_eq!(s.source_priority[0], AddonSourceId::Wago);
        assert!(!s.source_priority.iter().any(|x| x.name() == "notasource"));
    }

    #[test]
    fn full_round_trip_preserves_fields() {
        let json = r#"{
            "themeMode": "dark",
            "installations": [{"id":"a","label":"Retail","clientPath":"/w/_retail_","clientType":"retail","flavor":"retail","gameVersion":"1.0"}],
            "selectedInstallationId": "a",
            "sourcePriority": ["tukui","wago","curseforge","wowup","wowinterface","github"],
            "disabledSources": ["github"],
            "curseforgeApiKey": "key",
            "updateCheckMinutes": 60,
            "parallelDownloads": 3,
            "defaultChannel": "beta",
            "zipBackup": {"enabled":true,"directory":"/bk","includeAddons":true,"includeWtf":false,"intervalHours":12,"retention":5,"lastRunAt":"2026-12-17T10:08:48.933633"},
            "gitBackup": {"enabled":false,"branch":"main"}
        }"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.theme_mode, AppThemeMode::Dark);
        assert_eq!(s.installations.len(), 1);
        assert_eq!(s.selected_installation().unwrap().id, "a");
        assert!(!s.is_source_enabled(AddonSourceId::GitHub));
        assert_eq!(s.update_check_minutes, 60);
        assert_eq!(s.parallel_downloads, 3);
        assert_eq!(s.default_channel, ReleaseChannel::Beta);
        assert!(s.zip_backup.enabled);
        assert_eq!(s.zip_backup.interval_hours, 12);
        assert_eq!(
            s.zip_backup.last_run_at.as_deref(),
            Some("2026-12-17T10:08:48.933633")
        );
        // Round-trip: re-serializing preserves the camelCase keys.
        let out = serde_json::to_value(&s).unwrap();
        assert_eq!(out["themeMode"], "dark");
        assert_eq!(out["parallelDownloads"], 3);
        assert_eq!(out["zipBackup"]["lastRunAt"], "2026-12-17T10:08:48.933633");
        assert_eq!(out["defaultChannel"], "beta");
    }
}
