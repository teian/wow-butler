//! Headless per-installation addon queue/controller.
//!
//! Downloads run through an async dynamic limiter. Applies and persistence are
//! serialized so concurrent prepares cannot overwrite each other's records.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use futures::future::join_all;
use wow_butler_core::models::AddonRelease;
use wow_butler_core::models::{
    AppSettings, InstalledAddon, ReleaseChannel, RemoteAddon, WowInstallation,
};

use crate::addon_service::{AddonError, AddonService, PreparedInstall, ProgressCallback};
use crate::async_limiter::AsyncLimiter;
use crate::storage::{Storage, StorageError};

pub type BackupHook = Arc<
    dyn Fn(
            WowInstallation,
            Vec<InstalledAddon>,
        ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>
        + Send
        + Sync
        + 'static,
>;

#[derive(Debug, thiserror::Error)]
enum ControllerError {
    #[error(transparent)]
    Addon(Box<AddonError>),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<AddonError> for ControllerError {
    fn from(error: AddonError) -> Self {
        Self::Addon(Box::new(error))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueStage {
    Waiting,
    Downloading,
    Extracting,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueueItem {
    pub addon_id: String,
    pub name: String,
    pub to_version: String,
    pub progress: f64,
    pub stage: QueueStage,
    pub error: Option<String>,
}

impl QueueItem {
    fn new(addon: &InstalledAddon, to_version: String) -> Self {
        Self {
            addon_id: addon.id.clone(),
            name: addon.name.clone(),
            to_version,
            progress: 0.0,
            stage: QueueStage::Waiting,
            error: None,
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.stage, QueueStage::Done | QueueStage::Failed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct AddonsState {
    pub addons: Vec<InstalledAddon>,
    pub loaded: bool,
    pub scanning: bool,
    pub checking: bool,
    /// Remote key -> progress for installs started from Discover.
    pub installing: HashMap<String, f64>,
    pub queue: Vec<QueueItem>,
    pub backup_message: Option<String>,
    pub last_checked: Option<String>,
}

impl AddonsState {
    pub fn queued(&self, addon_id: &str) -> Option<&QueueItem> {
        self.queue
            .iter()
            .find(|item| item.addon_id == addon_id && !item.finished())
    }

    pub fn queue_done(&self) -> bool {
        !self.queue.is_empty() && self.queue.iter().all(QueueItem::finished)
    }

    pub fn updatable(&self) -> Vec<InstalledAddon> {
        self.addons
            .iter()
            .filter(|addon| addon.has_update() && !addon.update_needs_website())
            .cloned()
            .collect()
    }
}

/// Serializable controller for one installation. Clones share all state.
#[derive(Clone)]
pub struct AddonsController {
    installation: WowInstallation,
    service: AddonService,
    storage: Storage,
    settings: Arc<dyn Fn() -> AppSettings + Send + Sync + 'static>,
    limiter: AsyncLimiter,
    state: Arc<Mutex<AddonsState>>,
    serial: Arc<tokio::sync::Mutex<()>>,
    backup_hook: Option<BackupHook>,
    logs: Arc<Mutex<Vec<LogEntry>>>,
}

impl AddonsController {
    pub fn new<S>(
        installation: WowInstallation,
        service: AddonService,
        storage: Storage,
        settings: S,
    ) -> Self
    where
        S: Fn() -> AppSettings + Send + Sync + 'static,
    {
        let settings: Arc<dyn Fn() -> AppSettings + Send + Sync> = Arc::new(settings);
        let limiter_settings = settings.clone();
        let limiter = AsyncLimiter::new(move || limiter_settings().parallel_downloads as usize);
        Self {
            installation,
            service,
            storage,
            settings,
            limiter,
            state: Arc::new(Mutex::new(AddonsState::default())),
            serial: Arc::new(tokio::sync::Mutex::new(())),
            backup_hook: None,
            logs: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Install the once-per-update-run WTF backup callback. Section 6's ZIP
    /// service supplies the production callback; tests can supply a recording
    /// hook without requiring the backup implementation yet.
    pub fn with_backup_hook<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(WowInstallation, Vec<InstalledAddon>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<String, String>> + Send + 'static,
    {
        self.backup_hook = Some(Arc::new(move |installation, addons| {
            Box::pin(hook(installation, addons))
        }));
        self
    }

    pub fn state(&self) -> AddonsState {
        self.state.lock().unwrap().clone()
    }

    /// Replace in-memory records during initial loading or test setup.
    pub fn set_addons(&self, addons: Vec<InstalledAddon>) {
        let mut state = self.state.lock().unwrap();
        state.addons = addons;
        state.loaded = true;
    }

    pub async fn load(&self) {
        let addons = self.storage.load_addons(&self.installation.id).await;
        self.set_addons(addons);
    }

    pub fn logs(&self) -> Vec<LogEntry> {
        self.logs.lock().unwrap().clone()
    }

    fn log(&self, level: LogLevel, message: String) {
        self.logs.lock().unwrap().push(LogEntry { level, message });
    }

    fn set_queue_stage(
        &self,
        addon_id: &str,
        stage: QueueStage,
        progress: Option<f64>,
        error: Option<String>,
    ) {
        let mut state = self.state.lock().unwrap();
        for item in state.queue.iter_mut() {
            if item.addon_id == addon_id && !item.finished() {
                item.stage = stage;
                if let Some(progress) = progress {
                    item.progress = progress;
                }
                if let Some(error) = error.as_ref() {
                    item.error = Some(error.clone());
                }
            }
        }
    }

    fn set_installing(&self, key: &str, value: Option<f64>) {
        let mut state = self.state.lock().unwrap();
        if let Some(value) = value {
            state.installing.insert(key.to_string(), value);
        } else {
            state.installing.remove(key);
        }
    }

    fn current_addon(&self, fallback: &InstalledAddon) -> InstalledAddon {
        self.state()
            .addons
            .iter()
            .find(|addon| addon.id == fallback.id)
            .cloned()
            .unwrap_or_else(|| fallback.clone())
    }

    async fn commit(&self, addons: Vec<InstalledAddon>) -> Result<(), ControllerError> {
        {
            let mut state = self.state.lock().unwrap();
            state.addons = addons.clone();
        }
        self.storage
            .save_addons(&self.installation.id, &addons)
            .await?;
        Ok(())
    }

    /// Rescan and reconcile the current installation, persisting the result
    /// and routing source warnings/errors to the activity log.
    pub async fn rescan(&self, rematch: bool) {
        let _guard = self.serial.lock().await;
        self.state.lock().unwrap().scanning = true;
        let result = self
            .service
            .sync(&self.installation, &self.state().addons, rematch)
            .await;
        match result {
            Ok(result) => {
                let warnings = result.warnings.clone();
                if let Err(error) = self.commit(result.addons).await {
                    self.log(
                        LogLevel::Error,
                        format!("Scan fehlgeschlagen ({}): {error}", self.installation.label),
                    );
                }
                for warning in warnings {
                    self.log(LogLevel::Warning, warning);
                }
            }
            Err(error) => self.log(
                LogLevel::Error,
                format!("Scan fehlgeschlagen ({}): {error}", self.installation.label),
            ),
        }
        self.state.lock().unwrap().scanning = false;
    }

    /// Install a loose archive, then rescan so normal source matching/local
    /// classification identifies the extracted folders.
    pub async fn install_archive(&self, archive: &Path) -> bool {
        let result = {
            let _guard = self.serial.lock().await;
            self.service
                .install_archive(&self.installation, archive)
                .await
        };
        match result {
            Ok(folders) => {
                self.rescan(false).await;
                self.log(
                    LogLevel::Success,
                    format!("{} installiert", folders.join(", ")),
                );
                true
            }
            Err(error) => {
                self.log(LogLevel::Error, error.to_string());
                false
            }
        }
    }

    pub async fn update(&self, addon: &InstalledAddon) {
        self.update_many(std::slice::from_ref(addon)).await;
    }

    pub async fn update_all(&self) {
        let targets = self.state().updatable();
        self.update_many(&targets).await;
    }

    /// Queue all eligible targets, run one WTF backup hook for the run, then
    /// prepare/downloads in parallel and apply/commit serially.
    pub async fn update_many(&self, addons: &[InstalledAddon]) {
        let state = self.state();
        let targets: Vec<InstalledAddon> = addons
            .iter()
            .filter(|addon| addon.has_update() && state.queued(&addon.id).is_none())
            .cloned()
            .collect();
        if targets.is_empty() {
            return;
        }
        let (base, clear_backup) = {
            let state = self.state.lock().unwrap();
            let done = state.queue_done();
            (
                if done {
                    Vec::new()
                } else {
                    state.queue.clone()
                },
                done,
            )
        };
        {
            let mut state = self.state.lock().unwrap();
            state.queue = base;
            for addon in &targets {
                state.queue.push(QueueItem::new(
                    addon,
                    addon
                        .latest_release
                        .as_ref()
                        .map(|release| release.version.clone())
                        .unwrap_or_else(|| "?".to_string()),
                ));
            }
            if clear_backup {
                state.backup_message = None;
            }
        }

        if (self.settings)().backup_before_update
            && let Some(hook) = self.backup_hook.clone()
        {
            let result = hook(self.installation.clone(), self.state().addons).await;
            match result {
                Ok(message) => self.state.lock().unwrap().backup_message = Some(message),
                Err(error) => self.log(
                    LogLevel::Warning,
                    format!("WTF-Sicherung vor dem Update fehlgeschlagen: {error}"),
                ),
            }
        }

        let _ = join_all(
            targets
                .into_iter()
                .map(|addon| self.run_queued(addon, false)),
        )
        .await;
    }

    pub async fn reinstall(&self, addon: &InstalledAddon) {
        if self.state().queued(&addon.id).is_some() {
            return;
        }
        let (base, clear_backup) = {
            let state = self.state.lock().unwrap();
            let done = state.queue_done();
            (
                if done {
                    Vec::new()
                } else {
                    state.queue.clone()
                },
                done,
            )
        };
        {
            let mut state = self.state.lock().unwrap();
            state.queue = base;
            state.queue.push(QueueItem::new(
                addon,
                addon
                    .installed_version
                    .clone()
                    .unwrap_or_else(|| "?".to_string()),
            ));
            if clear_backup {
                state.backup_message = None;
            }
        }
        self.run_queued(addon.clone(), true).await;
    }

    async fn run_queued(&self, addon: InstalledAddon, force: bool) {
        let progress_controller = self.clone();
        let progress_id = addon.id.clone();
        let progress: ProgressCallback = Arc::new(move |value| {
            let stage = if value < 0.8 {
                QueueStage::Downloading
            } else {
                QueueStage::Extracting
            };
            progress_controller.set_queue_stage(&progress_id, stage, Some(value), None);
        });

        let prepared: Result<Option<PreparedInstall>, ControllerError> = self
            .limiter
            .run(async {
                self.set_queue_stage(&addon.id, QueueStage::Downloading, Some(0.02), None);
                let current = self.current_addon(&addon);
                let plan = self
                    .service
                    .plan_update(&self.installation, &current, force)
                    .await?;
                if plan.up_to_date {
                    let _guard = self.serial.lock().await;
                    let current = self.current_addon(&addon);
                    let updated =
                        self.service
                            .mark_up_to_date(&self.state().addons, &current, &plan.release);
                    self.commit(updated).await?;
                    return Ok(None);
                }
                let prepared = self
                    .service
                    .prepare(
                        &self.installation,
                        &plan.remote,
                        &plan.release,
                        Some(progress.clone()),
                    )
                    .await?;
                Ok(Some(prepared))
            })
            .await;

        let prepared = match prepared {
            Ok(Some(prepared)) => prepared,
            Ok(None) => {
                self.set_queue_stage(&addon.id, QueueStage::Done, Some(1.0), None);
                return;
            }
            Err(error) => {
                self.fail_queued(&addon, error);
                return;
            }
        };
        let applied: Result<(), ControllerError> = async {
            let _guard = self.serial.lock().await;
            let current = self.current_addon(&addon);
            let updated = self
                .service
                .apply(
                    &self.installation,
                    &self.state().addons,
                    prepared,
                    Some(current.channel),
                    Some(progress.clone()),
                    None,
                )
                .await?;
            self.commit(updated).await?;
            Ok(())
        }
        .await;
        if let Err(error) = applied {
            self.fail_queued(&addon, error);
            return;
        }
        self.set_queue_stage(&addon.id, QueueStage::Done, Some(1.0), None);
    }

    fn fail_queued(&self, addon: &InstalledAddon, error: ControllerError) {
        let message = error.to_string();
        self.set_queue_stage(
            &addon.id,
            QueueStage::Failed,
            Some(1.0),
            Some(message.clone()),
        );
        self.log(LogLevel::Error, format!("{}: {message}", addon.name));
    }

    pub fn clear_queue(&self) {
        let mut state = self.state.lock().unwrap();
        if state.queue_done() {
            state.queue.clear();
            state.backup_message = None;
        }
    }

    /// Install from Discover or a local archive, returning whether it worked.
    pub async fn install(
        &self,
        remote: &RemoteAddon,
        release: &AddonRelease,
        channel: Option<ReleaseChannel>,
        archive: Option<&Path>,
    ) -> bool {
        let key = remote.key();
        self.set_installing(&key, Some(0.0));
        let progress_controller = self.clone();
        let progress_key = key.clone();
        let progress: ProgressCallback = Arc::new(move |value| {
            progress_controller.set_installing(&progress_key, Some(value));
        });
        let result: Result<(), ControllerError> = async {
            let prepared = match archive {
                Some(archive) => {
                    self.service
                        .prepare_file(
                            &self.installation,
                            remote,
                            release,
                            archive,
                            Some(progress.clone()),
                        )
                        .await?
                }
                None => {
                    self.limiter
                        .run(self.service.prepare(
                            &self.installation,
                            remote,
                            release,
                            Some(progress.clone()),
                        ))
                        .await?
                }
            };
            let _guard = self.serial.lock().await;
            let updated = self
                .service
                .apply(
                    &self.installation,
                    &self.state().addons,
                    prepared,
                    channel,
                    Some(progress.clone()),
                    None,
                )
                .await?;
            self.commit(updated).await?;
            Ok(())
        }
        .await;
        self.set_installing(&key, None);
        match result {
            Ok(()) => {
                self.log(
                    LogLevel::Success,
                    format!("{} {} installiert", remote.name, release.version),
                );
                true
            }
            Err(error) => {
                self.log(LogLevel::Error, format!("{}: {error}", remote.name));
                false
            }
        }
    }
}
