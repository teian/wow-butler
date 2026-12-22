//! Headless per-installation addon queue/controller.
//!
//! Downloads run through an async dynamic limiter. Applies and persistence are
//! serialized so concurrent prepares cannot overwrite each other's records.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use futures::future::join_all;
use wow_butler_core::datetime::format_flutter;
use wow_butler_core::models::AddonRelease;
use wow_butler_core::models::{
    AddonAlternative, AppSettings, InstalledAddon, ReleaseChannel, RemoteAddon, WowInstallation,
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

/// Application-independent log destination. The app adapter maps levels and
/// forwards entries to its UI activity log without services depending on GPUI.
pub type LogSink = Arc<dyn Fn(LogLevel, &str, bool) + Send + Sync + 'static>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
    /// Whether the desktop should also show this entry as a toast.
    pub toast: bool,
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
    /// Version before this queued operation, when known. The desktop-shell
    /// spec requires current → target in the queue even though Flutter 1.4.1
    /// renders only the target.
    pub from_version: Option<String>,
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
            from_version: addon.installed_version.clone(),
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
    log_sink: Option<LogSink>,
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
            log_sink: None,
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

    /// Attach one application log destination. Clones share the sink, and the
    /// composition root attaches it only when constructing the cached controller.
    pub fn with_log_sink(mut self, sink: LogSink) -> Self {
        self.log_sink = Some(sink);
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
        self.log_with_toast(level, message, true);
    }

    fn log_with_toast(&self, level: LogLevel, message: String, toast: bool) {
        self.logs.lock().unwrap().push(LogEntry {
            level,
            message: message.clone(),
            toast,
        });
        if let Some(sink) = &self.log_sink {
            sink(level, &message, toast);
        }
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
                    self.log_with_toast(LogLevel::Warning, warning, false);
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

impl AddonsController {
    /// Initial storage load, reconciliation and optional startup update check.
    pub async fn initial_load(&self) {
        self.load().await;
        self.rescan(false).await;
        if (self.settings)().check_on_start {
            self.check_updates(true).await;
        }
    }

    /// Adopt a restored manifest, then rescan and refresh update metadata.
    pub async fn after_restore(&self, manifest: Option<Vec<InstalledAddon>>) {
        if let Some(manifest) = manifest {
            let result = {
                let _guard = self.serial.lock().await;
                self.commit(manifest).await
            };
            if let Err(error) = result {
                self.log(
                    LogLevel::Error,
                    format!("Wiederherstellung fehlgeschlagen: {error}"),
                );
                return;
            }
        }
        self.rescan(false).await;
        self.check_updates(false).await;
    }

    /// Refresh releases and optionally install eligible automatic updates.
    pub async fn check_updates(&self, auto_update: bool) {
        {
            let mut state = self.state.lock().unwrap();
            if state.checking {
                return;
            }
            state.checking = true;
        }
        let result: Result<(), ControllerError> = async {
            let _guard = self.serial.lock().await;
            let result = self
                .service
                .check_updates(&self.installation, &self.state().addons)
                .await;
            let warnings = result.warnings.clone();
            self.commit(result.addons).await?;
            for warning in warnings {
                self.log_with_toast(LogLevel::Warning, warning, false);
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                self.state.lock().unwrap().last_checked =
                    Some(format_flutter(chrono::Local::now().naive_local(), false));
            }
            Err(error) => self.log(
                LogLevel::Error,
                format!("Update-Prüfung fehlgeschlagen: {error}"),
            ),
        }
        self.state.lock().unwrap().checking = false;

        if auto_update && (self.settings)().auto_update {
            let targets: Vec<InstalledAddon> = self
                .state()
                .updatable()
                .into_iter()
                .filter(|addon| addon.auto_update)
                .collect();
            self.update_many(&targets).await;
        }
    }

    async fn modify<F>(&self, ids: &HashSet<String>, modify: F) -> Result<(), ControllerError>
    where
        F: Fn(&InstalledAddon) -> InstalledAddon,
    {
        let _guard = self.serial.lock().await;
        let updated = self
            .state()
            .addons
            .iter()
            .map(|addon| {
                if ids.contains(&addon.id) {
                    modify(addon)
                } else {
                    addon.clone()
                }
            })
            .collect();
        self.commit(updated).await
    }

    async fn modify_logged<F>(&self, ids: &HashSet<String>, modify: F) -> bool
    where
        F: Fn(&InstalledAddon) -> InstalledAddon,
    {
        match self.modify(ids, modify).await {
            Ok(()) => true,
            Err(error) => {
                self.log(LogLevel::Error, format!("Änderung fehlgeschlagen: {error}"));
                false
            }
        }
    }

    pub async fn set_channel(&self, addon: &InstalledAddon, channel: ReleaseChannel) {
        let ids = HashSet::from([addon.id.clone()]);
        if self
            .modify_logged(&ids, |addon| {
                let mut addon = addon.clone();
                addon.channel = channel;
                addon
            })
            .await
        {
            self.check_updates(false).await;
        }
    }

    pub async fn set_auto_update(&self, addon: &InstalledAddon, value: bool) {
        let ids = HashSet::from([addon.id.clone()]);
        self.modify_logged(&ids, |addon| {
            let mut addon = addon.clone();
            addon.auto_update = value;
            addon
        })
        .await;
    }

    pub async fn set_ignored(&self, ids: &[String], value: bool) {
        let ids: HashSet<String> = ids.iter().cloned().collect();
        self.modify_logged(&ids, |addon| {
            let mut addon = addon.clone();
            addon.ignored = value;
            addon
        })
        .await;
    }

    pub async fn set_pinned(&self, ids: &[String], value: bool) {
        let ids: HashSet<String> = ids.iter().cloned().collect();
        self.modify_logged(&ids, |addon| {
            let mut addon = addon.clone();
            addon.pinned = value;
            addon
        })
        .await;
    }

    pub async fn set_external(&self, ids: &[String], value: bool) {
        let ids: HashSet<String> = ids.iter().cloned().collect();
        self.modify_logged(&ids, |addon| {
            let mut addon = addon.clone();
            if !addon.is_managed() {
                addon.external = value;
            }
            addon
        })
        .await;
    }

    pub async fn assign_source(&self, addon: &InstalledAddon, remote: &RemoteAddon) {
        let ids = HashSet::from([addon.id.clone()]);
        if self
            .modify_logged(&ids, |addon| self.service.relink(addon, remote, true))
            .await
        {
            self.log(
                LogLevel::Success,
                format!(
                    "{} ist jetzt {} zugeordnet",
                    remote.name,
                    remote.source.label()
                ),
            );
        }
    }

    pub async fn set_primary_source(&self, addon: &InstalledAddon, alternative: &AddonAlternative) {
        let registry = self.service.registry();
        let Some(source) = registry.get(alternative.source).cloned() else {
            self.log(
                LogLevel::Error,
                format!("Quelle nicht konfiguriert: {}", alternative.source.label()),
            );
            return;
        };
        if !source.is_available() {
            self.log(
                LogLevel::Error,
                format!(
                    "{}: {}",
                    source.id().label(),
                    source
                        .unavailable_reason()
                        .unwrap_or_else(|| "null".to_string())
                ),
            );
            return;
        }
        match source
            .get_by_id(&alternative.external_id, self.installation.flavor)
            .await
        {
            Ok(Some(remote)) => self.assign_source(addon, &remote).await,
            Ok(None) => self.log(
                LogLevel::Error,
                format!(
                    "{} ist auf {} nicht mehr verfügbar.",
                    alternative.name,
                    source.id().label()
                ),
            ),
            Err(error) => self.log(LogLevel::Error, format!("{}: {error}", addon.name)),
        }
    }

    pub async fn reset_primary_source(&self, addon: &InstalledAddon) {
        let ids = HashSet::from([addon.id.clone()]);
        if self
            .modify_logged(&ids, |addon| {
                let mut addon = addon.clone();
                addon.manual_source = false;
                addon
            })
            .await
        {
            self.rescan(false).await;
        }
    }

    pub async fn find_alternatives(&self, addon: &InstalledAddon) -> usize {
        let mut warnings = Vec::new();
        let found = self
            .service
            .with_alternatives(&self.installation, addon, &mut warnings)
            .await;
        // Flutter calls withAlternatives without a warnings list here, so these
        // source warnings are intentionally not copied into the activity log.
        let _ = warnings;
        let count = found.alternatives.len();
        let ids = HashSet::from([addon.id.clone()]);
        if self
            .modify_logged(&ids, move |addon| {
                let mut addon = addon.clone();
                addon.alternatives = found.alternatives.clone();
                addon.alternatives_checked_at = found.alternatives_checked_at.clone();
                addon
            })
            .await
        {
            count
        } else {
            0
        }
    }

    pub async fn uninstall(&self, addon: &InstalledAddon) {
        self.uninstall_many(std::slice::from_ref(addon)).await;
    }

    pub async fn uninstall_many(&self, addons: &[InstalledAddon]) {
        if addons.is_empty() {
            return;
        }
        let result: Result<(), ControllerError> = async {
            let _guard = self.serial.lock().await;
            let mut list = self.state().addons;
            for addon in addons {
                list = self
                    .service
                    .uninstall(&self.installation, &list, addon)
                    .await?;
            }
            self.commit(list).await?;
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                let message = if addons.len() == 1 {
                    format!("{} deinstalliert", addons[0].name)
                } else {
                    format!("{} Addons deinstalliert", addons.len())
                };
                self.log(LogLevel::Info, message);
            }
            Err(error) => self.log(
                LogLevel::Error,
                format!("Deinstallation fehlgeschlagen: {error}"),
            ),
        }
    }

    /// Install managed manifest entries missing from the current state.
    pub async fn install_from_manifest(&self, manifest: &[InstalledAddon]) -> usize {
        let registry = self.service.registry();
        let current = self.state().addons;
        let entries: Vec<InstalledAddon> = manifest
            .iter()
            .filter(|entry| {
                entry.is_managed()
                    && !current
                        .iter()
                        .any(|addon| addon.remote_key() == entry.remote_key())
            })
            .cloned()
            .collect();
        let results = join_all(entries.into_iter().map(|entry| {
            let registry = registry.clone();
            async move {
                let result: Result<bool, AddonError> = async {
                    let Some(source_id) = entry.source else {
                        return Ok(false);
                    };
                    let Some(source) = registry.get(source_id).cloned() else {
                        return Ok(false);
                    };
                    if !source.is_available() {
                        return Ok(false);
                    }
                    let remote = source
                        .get_by_id(
                            entry.external_id.as_deref().unwrap_or_default(),
                            self.installation.flavor,
                        )
                        .await?;
                    let Some(remote) = remote else {
                        return Ok(false);
                    };
                    let Some(release) = remote.latest_for(entry.channel).cloned() else {
                        return Ok(false);
                    };
                    Ok(self
                        .install(&remote, &release, Some(entry.channel), None)
                        .await)
                }
                .await;
                match result {
                    Ok(installed) => installed,
                    Err(error) => {
                        self.log(LogLevel::Error, format!("{}: {error}", entry.name));
                        false
                    }
                }
            }
        }))
        .await;
        results.into_iter().filter(|installed| *installed).count()
    }
}
