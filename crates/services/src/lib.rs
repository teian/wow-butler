//! Stateful services for WoW Butler.
//!
//! Installation detection, the addon folder scanner, the addon
//! sync/match/install/update service, JSON storage, the download watcher and
//! the ZIP/Git backup services. Depends on [`wow-butler-core`] and
//! [`wow-butler-sources`] plus the I/O crates it uses; no GPUI, windows, tray
//! or UI state.

// Keep the one-way crate dependency explicit until source-backed services land.
use wow_butler_sources as _;

pub mod addon_scanner;
pub mod addon_service;
pub mod addons_controller;
pub mod async_limiter;
pub mod backup_controller;
pub mod download_watcher;
pub mod git_backup;
mod ids;
pub mod installation_detector;
pub mod installation_settings;
pub mod scheduler;
pub mod storage;
pub mod website_install;
pub mod zip_backup;

pub use addon_scanner::{scan_addon_folders, scan_addon_folders_sync, scan_folder_sync};
pub use addon_service::{
    AddonError, AddonService, AddonsResult, PreparedInstall, ProgressCallback, UpdatePlan,
};
pub use addons_controller::{
    AddonsController, AddonsState, LogEntry, LogLevel, LogSink, QueueItem, QueueStage,
};
pub use async_limiter::AsyncLimiter;
pub use backup_controller::{BackupController, BackupLogEntry, BackupState};
pub use download_watcher::DownloadWatcher;
pub use git_backup::{GitBackupOutcome, GitBackupService, GitCommit, GitError};
pub use installation_detector::{DetectorPlatform, InstallationDetector};
pub use installation_settings::{InstallationError, InstallationManager};
pub use scheduler::Scheduler;
pub use storage::{Storage, StorageError};
pub use website_install::{WebsiteInstallFlow, WebsitePhase, WebsiteSnapshot};
pub use zip_backup::{ZipBackup, ZipBackupError, ZipBackupService, ZipCreateOutcome};
