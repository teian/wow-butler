//! Application initialization and service composition, independent of GPUI.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use wow_butler_core::models::{
    AppSettings, AppThemeMode, InstalledAddon, RemoteAddon, WowInstallation,
};
use wow_butler_services::{
    AddonService, AddonsController, BackupController, InstallationDetector, InstallationError,
    InstallationManager, LogSink, Scheduler, Storage, StorageError, UpdatePlan,
};
use wow_butler_sources::{ApiClient, SourceRegistry, SourceRegistryError};

use crate::activity::{ActivityLog, activity_level_from_service};

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error(transparent)]
    Installation(#[from] InstallationError),
    #[error(transparent)]
    Registry(#[from] SourceRegistryError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppView {
    Installed,
    Browse,
    Detail,
    BrowseDetail,
    Backups,
    Settings,
    Onboarding,
}

impl AppView {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "installed" => Some(Self::Installed),
            "browse" => Some(Self::Browse),
            "detail" => Some(Self::Detail),
            "browseDetail" => Some(Self::BrowseDetail),
            "backups" => Some(Self::Backups),
            "settings" => Some(Self::Settings),
            "onboarding" => Some(Self::Onboarding),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppState {
    pub settings: AppSettings,
    pub selected_installation_id: Option<String>,
    pub view: AppView,
    pub detail_id: Option<String>,
    /// Addon shown in `BrowseDetail`, matching Flutter's NavState.remote.
    pub remote: Option<RemoteAddon>,
    pub theme_mode: AppThemeMode,
}

impl AppState {
    pub fn new(settings: AppSettings) -> Self {
        let start = std::env::var("WOW_BUTLER_START_VIEW").ok();
        Self::with_start_view(settings, start.as_deref())
    }

    pub fn with_start_view(settings: AppSettings, start: Option<&str>) -> Self {
        let selected_installation_id = settings
            .selected_installation()
            .map(|installation| installation.id.clone());
        let view = start
            .and_then(AppView::parse)
            .unwrap_or(if settings.installations.is_empty() {
                AppView::Onboarding
            } else {
                AppView::Installed
            });
        let theme_mode = settings.theme_mode;
        Self {
            settings,
            selected_installation_id,
            view,
            detail_id: None,
            remote: None,
            theme_mode,
        }
    }

    /// Navigate to a top-level view, resetting detail-specific state like
    /// Flutter's `NavController.go`.
    pub fn go(&mut self, view: AppView) {
        self.view = view;
        self.detail_id = None;
        self.remote = None;
    }

    /// Open a local addon detail page and remember its addon id for the subtitle.
    pub fn open_addon(&mut self, addon_id: String) {
        self.view = AppView::Detail;
        self.detail_id = Some(addon_id);
        self.remote = None;
    }

    /// Open a Discover result. Task 7.8 renders this payload in BrowseDetail.
    pub fn open_remote(&mut self, addon: RemoteAddon) {
        self.view = AppView::BrowseDetail;
        self.detail_id = None;
        self.remote = Some(addon);
    }

    /// Select an installation and leave local addon detail on installation
    /// switch, matching the Flutter sidebar behavior.
    pub fn select_installation(&mut self, installation_id: String) {
        self.settings.selected_installation_id = Some(installation_id.clone());
        self.selected_installation_id = Some(installation_id);
        if self.view == AppView::Detail {
            self.go(AppView::Installed);
        }
    }
}

/// Cloneable composition root. Clones share settings, activity and storage.
#[derive(Clone)]
pub struct AppServices {
    storage: Storage,
    settings: Arc<Mutex<AppSettings>>,
    api: ApiClient,
    addon_service: AddonService,
    installation_manager: InstallationManager,
    activity: ActivityLog,
    state: Arc<Mutex<AppState>>,
    controllers: Arc<Mutex<HashMap<String, AddonsController>>>,
    backup: Arc<Mutex<Option<BackupController>>>,
}

impl AppServices {
    pub async fn initialize(data_dir: PathBuf) -> Result<Self, InitError> {
        Self::initialize_with_activity(data_dir, ActivityLog::default()).await
    }

    pub async fn initialize_with_activity(
        data_dir: PathBuf,
        activity: ActivityLog,
    ) -> Result<Self, InitError> {
        Self::initialize_with_detector_and_activity(data_dir, InstallationDetector::new(), activity)
            .await
    }

    pub async fn initialize_with_detector(
        data_dir: PathBuf,
        detector: InstallationDetector,
    ) -> Result<Self, InitError> {
        Self::initialize_with_detector_and_activity(data_dir, detector, ActivityLog::default())
            .await
    }

    pub async fn initialize_with_detector_and_activity(
        data_dir: PathBuf,
        detector: InstallationDetector,
        activity: ActivityLog,
    ) -> Result<Self, InitError> {
        let storage = Storage::new(data_dir);
        let mut settings = storage.load_settings().await;
        let installation_manager = InstallationManager::new(storage.clone(), detector);
        installation_manager
            .dedupe_installations(&mut settings)
            .await?;
        let settings = Arc::new(Mutex::new(settings));
        let api = ApiClient::new();

        let registry_settings = settings.clone();
        let registry_api = api.clone();
        let channel_settings = settings.clone();
        let prefer_settings = settings.clone();
        let addon_service = AddonService::new(
            api.clone(),
            move || registry(&registry_api, &registry_settings.lock().unwrap()),
            move || channel_settings.lock().unwrap().default_channel,
            move || prefer_settings.lock().unwrap().prefer_downloadable_source,
        );
        let state = AppState::new(settings.lock().unwrap().clone());
        Ok(Self {
            storage,
            settings,
            api,
            addon_service,
            installation_manager,
            activity,
            state: Arc::new(Mutex::new(state)),
            controllers: Arc::new(Mutex::new(HashMap::new())),
            backup: Arc::new(Mutex::new(None)),
        })
    }

    pub fn state(&self) -> AppState {
        self.state.lock().unwrap().clone()
    }

    /// Apply an optimistic UI navigation/state change to the same state that
    /// `update_settings` refreshes. GPUI reads a fresh snapshot on every render.
    pub fn update_state(&self, update: impl FnOnce(&mut AppState)) {
        update(&mut self.state.lock().unwrap());
    }

    pub fn settings(&self) -> AppSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn selected_installation(&self) -> Option<WowInstallation> {
        self.settings().selected_installation().cloned()
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn installation_manager(&self) -> &InstallationManager {
        &self.installation_manager
    }

    pub fn activity(&self) -> ActivityLog {
        self.activity.clone()
    }

    pub fn record_error(&self, message: impl Into<String>) {
        self.activity.error(message);
    }

    /// Mutate and persist shared settings, then refresh derived UI state.
    pub async fn update_settings(
        &self,
        update: impl FnOnce(&mut AppSettings),
    ) -> Result<(), StorageError> {
        let updated = {
            let mut settings = self.settings.lock().unwrap();
            update(&mut settings);
            settings.clone()
        };
        self.storage.save_settings(&updated).await?;
        let mut state = self.state.lock().unwrap();
        state.selected_installation_id = updated
            .selected_installation()
            .map(|installation| installation.id.clone());
        state.theme_mode = updated.theme_mode;
        if state.view == AppView::Installed && updated.installations.is_empty() {
            state.view = AppView::Onboarding;
        }
        state.settings = updated;
        Ok(())
    }

    /// Detect new WoW installations and add them to settings. Returns the
    /// number of newly added installations.
    pub async fn detect_and_add_installations(&self) -> Result<usize, String> {
        let mut settings = self.settings.lock().unwrap().clone();
        let count = self
            .installation_manager
            .detect_installations(&mut settings)
            .await
            .map_err(|e| e.to_string())?;
        self.storage
            .save_settings(&settings)
            .await
            .map_err(|e| e.to_string())?;
        *self.settings.lock().unwrap() = settings.clone();
        self.refresh_state_from_settings(&settings);
        Ok(count)
    }

    /// Add installations found from a user-selected folder. Returns the number
    /// of newly added installations.
    pub async fn add_installations_from_folder(
        &self,
        dir: &std::path::Path,
    ) -> Result<usize, String> {
        let found = self
            .installation_manager
            .detector()
            .from_user_path(dir)
            .await
            .map_err(|e| e.to_string())?;
        if found.is_empty() {
            return Ok(0);
        }
        let mut settings = self.settings.lock().unwrap().clone();
        let added = self
            .installation_manager
            .add_installations(&mut settings, &found)
            .await
            .map_err(|e| e.to_string())?;
        self.storage
            .save_settings(&settings)
            .await
            .map_err(|e| e.to_string())?;
        *self.settings.lock().unwrap() = settings.clone();
        self.refresh_state_from_settings(&settings);
        Ok(added)
    }

    /// Remove an installation from settings by id.
    pub async fn remove_installation_by_id(&self, id: &str) -> Result<(), String> {
        let mut settings = self.settings.lock().unwrap().clone();
        self.installation_manager
            .remove_installation(&mut settings, id)
            .await
            .map_err(|e| e.to_string())?;
        self.storage
            .save_settings(&settings)
            .await
            .map_err(|e| e.to_string())?;
        *self.settings.lock().unwrap() = settings.clone();
        self.refresh_state_from_settings(&settings);
        Ok(())
    }

    fn refresh_state_from_settings(&self, settings: &AppSettings) {
        let mut state = self.state.lock().unwrap();
        state.selected_installation_id = settings
            .selected_installation()
            .map(|installation| installation.id.clone());
        state.theme_mode = settings.theme_mode;
        if state.view == AppView::Installed && settings.installations.is_empty() {
            state.view = AppView::Onboarding;
        }
        state.settings = settings.clone();
    }

    fn log_sink(&self) -> LogSink {
        let activity = self.activity.clone();
        Arc::new(move |level, message, toast| {
            activity.push(activity_level_from_service(level), message, toast);
        })
    }

    pub fn addons_controller(&self, inst: &WowInstallation) -> AddonsController {
        let mut controllers = self.controllers.lock().unwrap();
        controllers
            .entry(inst.id.clone())
            .or_insert_with(|| {
                let settings = self.settings.clone();
                AddonsController::new(
                    inst.clone(),
                    self.addon_service.clone(),
                    self.storage.clone(),
                    move || settings.lock().unwrap().clone(),
                )
                .with_log_sink(self.log_sink())
            })
            .clone()
    }

    /// Resolve fresh remote/release data for a website update on the caller's
    /// async runtime. UI callers bridge the result back to GPUI.
    pub async fn plan_update(
        &self,
        installation: &WowInstallation,
        addon: &InstalledAddon,
        force: bool,
    ) -> Result<UpdatePlan, String> {
        self.addon_service
            .plan_update(installation, addon, force)
            .await
            .map_err(|error| error.to_string())
    }

    pub fn backup_controller(&self) -> BackupController {
        let mut backup = self.backup.lock().unwrap();
        backup
            .get_or_insert_with(|| {
                let services = self.clone();
                BackupController::from_shared_settings(
                    self.storage.clone(),
                    self.settings.clone(),
                    move |inst| services.addons_controller(inst),
                )
                .with_log_sink(self.log_sink())
            })
            .clone()
    }

    pub fn scheduler(&self, backup: BackupController) -> Scheduler {
        let services = self.clone();
        Scheduler::with_system_clock(backup, move |inst| services.addons_controller(inst))
    }

    /// The API client is shared by dynamically rebuilt source registries.
    pub fn api(&self) -> &ApiClient {
        &self.api
    }

    /// Build a registry from the latest settings for lazy detail/search work.
    pub fn sources(&self) -> SourceRegistry {
        registry(&self.api, &self.settings())
    }
}

fn registry(api: &ApiClient, settings: &AppSettings) -> SourceRegistry {
    SourceRegistry::from_settings(api.clone(), settings)
        .expect("the production registry always contains all six sources")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wow_butler_core::models::{GameFlavor, WowClientType};

    fn installation(id: &str, path: &std::path::Path) -> WowInstallation {
        WowInstallation {
            id: id.to_string(),
            label: "Retail".to_string(),
            client_path: path.to_string_lossy().into_owned(),
            client_type: WowClientType::Retail,
            flavor: GameFlavor::Retail,
            game_version: None,
        }
    }

    #[test]
    fn start_view_and_selection_fall_back_cleanly() {
        let settings = AppSettings::default();
        let state = AppState::with_start_view(settings.clone(), None);
        assert_eq!(state.view, AppView::Onboarding);
        assert_eq!(state.selected_installation_id, None);
        let state = AppState::with_start_view(settings, Some("browse"));
        assert_eq!(state.view, AppView::Browse);
        for (name, expected) in [
            ("installed", AppView::Installed),
            ("browse", AppView::Browse),
            ("detail", AppView::Detail),
            ("browseDetail", AppView::BrowseDetail),
            ("backups", AppView::Backups),
            ("settings", AppView::Settings),
            ("onboarding", AppView::Onboarding),
        ] {
            assert_eq!(AppView::parse(name), Some(expected));
        }
        assert_eq!(AppView::parse("invalid"), None);
        let settings = AppSettings {
            installations: vec![installation("a", std::path::Path::new("/wow/_retail_"))],
            ..Default::default()
        };
        assert_eq!(
            AppState::with_start_view(settings, Some("invalid")).view,
            AppView::Installed
        );

        let mut state = AppState::with_start_view(AppSettings::default(), Some("detail"));
        state.detail_id = Some("addon-id".to_string());
        state.go(AppView::Backups);
        assert_eq!(state.view, AppView::Backups);
        assert_eq!(state.detail_id, None);
    }

    #[test]
    fn remote_navigation_carries_and_clears_the_remote_payload() {
        let mut state = AppState::with_start_view(AppSettings::default(), Some("browse"));
        state.open_remote(RemoteAddon {
            name: "Remote".to_string(),
            ..Default::default()
        });
        assert_eq!(state.view, AppView::BrowseDetail);
        assert_eq!(
            state.remote.as_ref().map(|addon| addon.name.as_str()),
            Some("Remote")
        );
        assert_eq!(state.detail_id, None);
        state.go(AppView::Browse);
        assert!(state.remote.is_none());
        state.open_remote(RemoteAddon::default());
        state.open_addon("local".to_string());
        assert!(state.remote.is_none());
        assert_eq!(state.detail_id.as_deref(), Some("local"));
    }

    #[test]
    fn installation_selection_leaves_local_detail() {
        let settings = AppSettings {
            installations: vec![
                installation("a", std::path::Path::new("/wow/a")),
                installation("b", std::path::Path::new("/wow/b")),
            ],
            selected_installation_id: Some("a".to_string()),
            ..Default::default()
        };
        let mut state = AppState::with_start_view(settings, Some("detail"));
        state.open_addon("addon".to_string());
        assert_eq!(state.view, AppView::Detail);
        assert_eq!(state.detail_id.as_deref(), Some("addon"));
        state.select_installation("b".to_string());
        assert_eq!(state.selected_installation_id.as_deref(), Some("b"));
        assert_eq!(
            state.settings.selected_installation_id.as_deref(),
            Some("b")
        );
        assert_eq!(state.view, AppView::Installed);
        assert_eq!(state.detail_id, None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn initialization_dedupes_and_shares_settings() {
        use crate::activity::ActivityLevel;
        use wow_butler_core::models::InstalledAddon;
        use wow_butler_services::DetectorPlatform;

        let temp = tempfile::tempdir().unwrap();
        // macOS symlinks /var -> /private/var. Canonicalize so stored paths
        // match the canonical paths used by the dedup logic.
        let temp_root = std::fs::canonicalize(temp.path()).unwrap();
        let direct = temp_root.join("direct/_retail_");
        let linked = temp_root.join("linked/_retail_");
        std::fs::create_dir_all(direct.join("Interface/AddOns")).unwrap();
        std::fs::create_dir_all(direct.join("WTF")).unwrap();
        std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&direct, &linked).unwrap();
        let storage = Storage::new(temp_root.join("data"));
        let settings = AppSettings {
            installations: vec![installation("a", &direct), installation("b", &linked)],
            selected_installation_id: Some("b".to_string()),
            ..Default::default()
        };
        storage.save_settings(&settings).await.unwrap();
        let detector = InstallationDetector::with_platform_and_home(
            DetectorPlatform::Linux,
            temp_root.to_path_buf(),
        );
        let activity = ActivityLog::default();
        let services = AppServices::initialize_with_detector_and_activity(
            temp_root.join("data"),
            detector,
            activity.clone(),
        )
        .await
        .unwrap();
        let state = services.state();
        assert_eq!(state.settings.installations.len(), 1);
        assert_eq!(state.selected_installation_id.as_deref(), Some("b"));
        assert_eq!(state.view, AppView::Installed);

        let installation = state.settings.installations[0].clone();
        let first = services.addons_controller(&installation);
        first.set_addons(vec![InstalledAddon {
            id: "shared".to_string(),
            ..Default::default()
        }]);
        let second = services.addons_controller(&installation);
        assert_eq!(second.state().addons[0].id, "shared");

        let mut receiver = activity.subscribe();
        first
            .uninstall_many(&[InstalledAddon {
                id: "missing".to_string(),
                name: "Missing".to_string(),
                folders: vec!["Missing".to_string()],
                ..Default::default()
            }])
            .await;
        let event = receiver.recv().await.unwrap();
        assert_eq!(event.message, "Missing deinstalliert");
        assert_eq!(event.level, ActivityLevel::Info);
        assert!(event.toast);
        assert_eq!(activity.entries()[0].message, "Missing deinstalliert");

        services
            .update_settings(|settings| settings.theme_mode = AppThemeMode::Dark)
            .await
            .unwrap();
        let backup = services.backup_controller();
        assert_eq!(backup.settings().theme_mode, AppThemeMode::Dark);
        assert_eq!(services.state().theme_mode, AppThemeMode::Dark);
        services.update_state(|state| state.go(AppView::Backups));
        assert_eq!(services.state().view, AppView::Backups);
        services.update_state(|state| state.go(AppView::Installed));
        let first_backup = services.backup_controller();
        first_backup.run_zip(None, false).await;
        let second_backup = services.backup_controller();
        assert_eq!(second_backup.zip_list_version(), 1);
        services
            .update_settings(|settings| settings.installations.clear())
            .await
            .unwrap();
        assert_eq!(services.state().view, AppView::Onboarding);
        services.record_error("initialization failed");
        assert_eq!(services.activity().error_count(), 1);
        assert_eq!(activity.error_count(), 1);
    }
}
