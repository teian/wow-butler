//! Headless ZIP/Git backup controller — ported from
//! `lib/state/backup_controller.dart`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{Local, NaiveDateTime};
use wow_butler_core::datetime::format_flutter;
use wow_butler_core::models::{AppSettings, InstalledAddon, WowInstallation};
use wow_butler_core::sync::BackupScope;

use crate::addons_controller::{AddonsController, LogLevel, LogSink};
use crate::git_backup::{GitBackupService, GitCommit};
use crate::storage::{Storage, StorageError};
use crate::zip_backup::{ZipBackup, ZipBackupService};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupState {
    pub zip_running: bool,
    pub git_running: bool,
    pub restoring: bool,
}

impl BackupState {
    pub fn busy(&self) -> bool {
        self.zip_running || self.git_running || self.restoring
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupLogEntry {
    pub level: LogLevel,
    pub message: String,
    pub toast: bool,
}

type AddonsFactory = dyn Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static;

/// Coordinates backup services, settings persistence and addon restoration.
#[derive(Clone)]
pub struct BackupController {
    storage: Storage,
    settings: Arc<Mutex<AppSettings>>,
    addons: Arc<AddonsFactory>,
    zip: ZipBackupService,
    git: GitBackupService,
    state: Arc<Mutex<BackupState>>,
    logs: Arc<Mutex<Vec<BackupLogEntry>>>,
    log_sink: Option<LogSink>,
    zip_list_version: Arc<AtomicU64>,
    git_history_version: Arc<AtomicU64>,
    clock: Arc<dyn Fn() -> NaiveDateTime + Send + Sync + 'static>,
}

impl BackupController {
    pub fn new<F>(storage: Storage, settings: AppSettings, addons: F) -> Self
    where
        F: Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static,
    {
        Self::from_shared_settings(storage, Arc::new(Mutex::new(settings)), addons)
    }

    /// Construct with the exact settings object shared by the app and scheduler.
    pub fn from_shared_settings<F>(
        storage: Storage,
        settings: Arc<Mutex<AppSettings>>,
        addons: F,
    ) -> Self
    where
        F: Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static,
    {
        Self {
            storage,
            settings,
            addons: Arc::new(addons),
            zip: ZipBackupService,
            git: GitBackupService,
            state: Arc::new(Mutex::new(BackupState::default())),
            logs: Arc::new(Mutex::new(Vec::new())),
            log_sink: None,
            zip_list_version: Arc::new(AtomicU64::new(0)),
            git_history_version: Arc::new(AtomicU64::new(0)),
            clock: Arc::new(|| Local::now().naive_local()),
        }
    }

    pub fn with_clock(mut self, clock: impl Fn() -> NaiveDateTime + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Attach one application log destination while retaining the service-local
    /// log used by headless tests.
    pub fn with_log_sink(mut self, sink: LogSink) -> Self {
        self.log_sink = Some(sink);
        self
    }

    fn now(&self) -> NaiveDateTime {
        (self.clock)()
    }

    pub fn state(&self) -> BackupState {
        self.state.lock().unwrap().clone()
    }

    pub fn settings(&self) -> AppSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn logs(&self) -> Vec<BackupLogEntry> {
        self.logs.lock().unwrap().clone()
    }

    pub fn zip_list_version(&self) -> u64 {
        self.zip_list_version.load(Ordering::SeqCst)
    }

    pub fn git_history_version(&self) -> u64 {
        self.git_history_version.load(Ordering::SeqCst)
    }

    /// Update shared settings and persist them through the existing storage.
    pub async fn update_settings(
        &self,
        update: impl FnOnce(&mut AppSettings),
    ) -> Result<(), StorageError> {
        let updated = {
            let mut settings = self.settings.lock().unwrap();
            update(&mut settings);
            settings.clone()
        };
        self.storage.save_settings(&updated).await
    }

    fn log(&self, level: LogLevel, message: String, toast: bool) {
        self.logs.lock().unwrap().push(BackupLogEntry {
            level,
            message: message.clone(),
            toast,
        });
        if let Some(sink) = &self.log_sink {
            sink(level, &message, toast);
        }
    }

    fn zip_root(&self) -> PathBuf {
        self.settings()
            .zip_backup
            .directory
            .as_deref()
            .filter(|directory| !directory.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.storage.root().join("backups"))
    }

    /// Backup root for ZIP archives (configured directory or `<data>/backups`).
    pub fn zip_root_path(&self) -> PathBuf {
        self.zip_root()
    }

    /// List ZIP archives for an installation, newest first.
    pub async fn zip_list(&self, inst: &WowInstallation) -> Result<Vec<ZipBackup>, String> {
        self.zip
            .list(&self.zip_root(), inst)
            .await
            .map_err(|error| error.to_string())
    }

    /// Git commit history for an installation, newest first (up to 100).
    pub async fn git_history(&self, inst: &WowInstallation) -> Result<Vec<GitCommit>, String> {
        let config = self.settings().git_backup;
        self.git
            .history_default(&config, inst)
            .await
            .map_err(|error| error.to_string())
    }

    /// System git version, or `None` when git is not installed.
    pub async fn git_version(&self) -> Option<String> {
        self.git.git_version().await
    }

    /// Addon manifest at a commit (legacy slug fallback); `None` when unreadable.
    pub async fn git_manifest_at(
        &self,
        inst: &WowInstallation,
        hash: &str,
    ) -> Option<Vec<InstalledAddon>> {
        let config = self.settings().git_backup;
        self.git
            .manifest_at(&config, inst, hash)
            .await
            .ok()
            .flatten()
    }

    /// Delete a ZIP archive and invalidate the list. Failures are logged.
    pub async fn delete_zip(&self, backup: &ZipBackup) {
        if let Err(error) = self.zip.delete(backup).await {
            self.log(
                LogLevel::Error,
                format!("Backup löschen fehlgeschlagen: {error}"),
                true,
            );
        }
        self.zip_list_version.fetch_add(1, Ordering::SeqCst);
    }

    async fn addons_of(&self, inst: &WowInstallation) -> Vec<InstalledAddon> {
        let controller = (self.addons)(inst);
        let state = controller.state();
        if state.loaded {
            state.addons
        } else {
            self.storage.load_addons(&inst.id).await
        }
    }

    /// Run ZIP backups for all or selected installations.
    pub async fn run_zip(&self, only: Option<&[WowInstallation]>, scheduled: bool) {
        if self.state.lock().unwrap().zip_running {
            return;
        }
        self.state.lock().unwrap().zip_running = true;
        let settings = self.settings();
        let config = settings.zip_backup.clone();
        let installations = only
            .map(<[WowInstallation]>::to_vec)
            .unwrap_or(settings.installations.clone());
        let root = self.zip_root();
        for inst in installations {
            let result = self
                .zip
                .create_if_changed(
                    &root,
                    &inst,
                    &self.addons_of(&inst).await,
                    BackupScope {
                        addons: config.include_addons,
                        wtf: config.include_wtf,
                    },
                    if scheduled { None } else { Some("manuell") },
                )
                .await;
            match result {
                Ok(outcome) => {
                    if outcome.created {
                        if let Err(error) = self
                            .zip
                            .prune(&root, &inst, config.retention as usize)
                            .await
                        {
                            self.log(
                                LogLevel::Error,
                                format!("ZIP-Backup {} fehlgeschlagen: {error}", inst.label),
                                true,
                            );
                        } else {
                            self.log(
                                LogLevel::Success,
                                format!(
                                    "ZIP-Backup {}: {}",
                                    inst.label,
                                    outcome.backup.file_name()
                                ),
                                !scheduled,
                            );
                        }
                    } else {
                        self.log(
                            LogLevel::Info,
                            format!(
                                "ZIP-Backup {}: keine Änderungen seit {}",
                                inst.label,
                                outcome.backup.file_name()
                            ),
                            !scheduled,
                        );
                    }
                }
                Err(error) => self.log(
                    LogLevel::Error,
                    format!("ZIP-Backup {} fehlgeschlagen: {error}", inst.label),
                    true,
                ),
            }
            self.zip_list_version.fetch_add(1, Ordering::SeqCst);
        }
        if let Err(error) = self
            .update_settings(|settings| {
                settings.zip_backup.last_run_at = Some(format_flutter(self.now(), false));
            })
            .await
        {
            self.log(
                LogLevel::Error,
                format!("ZIP-Backup-Einstellungen speichern fehlgeschlagen: {error}"),
                true,
            );
        }
        self.state.lock().unwrap().zip_running = false;
    }

    /// Run Git backups for all or selected installations.
    pub async fn run_git(&self, only: Option<&[WowInstallation]>, scheduled: bool) {
        let settings = self.settings();
        let config = settings.git_backup.clone();
        if !config.is_configured() || self.state.lock().unwrap().git_running {
            return;
        }
        self.state.lock().unwrap().git_running = true;
        let installations = only
            .map(<[WowInstallation]>::to_vec)
            .unwrap_or(settings.installations.clone());
        for inst in installations {
            let result = self
                .git
                .backup(&config, &inst, &self.addons_of(&inst).await, None)
                .await;
            match result {
                Ok(outcome) => {
                    if let Some(commit) = outcome.commit {
                        self.log(
                            LogLevel::Success,
                            format!(
                                "Git-Backup {}: {}{}",
                                inst.label,
                                commit.chars().take(8).collect::<String>(),
                                if outcome.pushed { " (gepusht)" } else { "" }
                            ),
                            !scheduled,
                        );
                    } else {
                        self.log(
                            LogLevel::Info,
                            format!("Git-Backup {}: keine Änderungen", inst.label),
                            !scheduled,
                        );
                    }
                    if let Some(error) = outcome.push_error {
                        self.log(
                            LogLevel::Warning,
                            format!("Git-Push fehlgeschlagen: {error}"),
                            true,
                        );
                    }
                }
                Err(error) => self.log(
                    LogLevel::Error,
                    format!("Git-Backup {} fehlgeschlagen: {error}", inst.label),
                    true,
                ),
            }
            self.git_history_version.fetch_add(1, Ordering::SeqCst);
        }
        if let Err(error) = self
            .update_settings(|settings| {
                settings.git_backup.last_run_at = Some(format_flutter(self.now(), false));
            })
            .await
        {
            self.log(
                LogLevel::Error,
                format!("Git-Backup-Einstellungen speichern fehlgeschlagen: {error}"),
                true,
            );
        }
        self.state.lock().unwrap().git_running = false;
    }

    pub async fn push(&self) {
        let config = self.settings().git_backup;
        match self.git.push(&config).await {
            Ok(()) => self.log(
                LogLevel::Success,
                "Git-Repository gepusht".to_string(),
                true,
            ),
            Err(error) => self.log(
                LogLevel::Error,
                format!("Git-Push fehlgeschlagen: {error}"),
                true,
            ),
        }
    }

    pub async fn restore_zip(
        &self,
        inst: &WowInstallation,
        backup: &ZipBackup,
        scope: BackupScope,
    ) {
        self.state.lock().unwrap().restoring = true;
        let root = self.zip_root();
        let result: Result<Option<Vec<InstalledAddon>>, String> = async {
            let current = self.addons_of(inst).await;
            self.zip
                .restore(backup, &root, inst, &current, scope)
                .await
                .map_err(|error| error.to_string())?;
            Ok(if scope.addons {
                self.zip.read_manifest(backup).await
            } else {
                None
            })
        }
        .await;
        self.finish_restore(inst, result).await;
        self.zip_list_version.fetch_add(1, Ordering::SeqCst);
    }

    pub async fn restore_git(
        &self,
        inst: &WowInstallation,
        commit: &GitCommit,
        scope: BackupScope,
    ) {
        self.state.lock().unwrap().restoring = true;
        let config = self.settings().git_backup;
        let result: Result<Option<Vec<InstalledAddon>>, String> = async {
            let current = self.addons_of(inst).await;
            self.git
                .restore(&config, inst, &current, &commit.hash, scope)
                .await
                .map_err(|error| error.to_string())?;
            if scope.addons {
                self.git
                    .manifest_at(&config, inst, &commit.hash)
                    .await
                    .map_err(|error| error.to_string())
            } else {
                Ok(None)
            }
        }
        .await;
        self.finish_restore(inst, result).await;
        self.git_history_version.fetch_add(1, Ordering::SeqCst);
    }

    async fn finish_restore(
        &self,
        inst: &WowInstallation,
        result: Result<Option<Vec<InstalledAddon>>, String>,
    ) {
        match result {
            Ok(manifest) => {
                self.log(
                    LogLevel::Success,
                    format!("Wiederherstellung für {} abgeschlossen", inst.label),
                    true,
                );
                (self.addons)(inst).after_restore(manifest).await;
            }
            Err(error) => self.log(
                LogLevel::Error,
                format!("Wiederherstellung fehlgeschlagen: {error}"),
                true,
            ),
        }
        self.state.lock().unwrap().restoring = false;
    }
}
