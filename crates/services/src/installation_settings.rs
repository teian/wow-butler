//! Persistent installation-settings operations, ported from
//! `lib/state/settings_controller.dart` without tying the services crate to UI
//! state. The caller owns the `AppSettings`; every mutation is saved through
//! the same atomic storage used by the rest of the app.

use std::collections::HashSet;
use std::io;

use wow_butler_core::models::{AppSettings, WowInstallation};

use crate::installation_detector::InstallationDetector;
use crate::storage::{Storage, StorageError};

#[derive(Debug, thiserror::Error)]
pub enum InstallationError {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Installation-related settings mutations and detection coordination.
#[derive(Clone)]
pub struct InstallationManager {
    storage: Storage,
    detector: InstallationDetector,
}

impl InstallationManager {
    pub fn new(storage: Storage, detector: InstallationDetector) -> Self {
        Self { storage, detector }
    }

    pub fn detector(&self) -> &InstallationDetector {
        &self.detector
    }

    pub async fn select_installation(
        &self,
        settings: &mut AppSettings,
        id: &str,
    ) -> Result<(), StorageError> {
        settings.selected_installation_id = Some(id.to_string());
        self.storage.save_settings(settings).await
    }

    /// Add installations whose IDs are not already known and return the number
    /// added. The first fresh installation becomes selected only when no
    /// selection was stored.
    pub async fn add_installations(
        &self,
        settings: &mut AppSettings,
        found: &[WowInstallation],
    ) -> Result<usize, StorageError> {
        let known: HashSet<String> = settings
            .installations
            .iter()
            .map(|installation| installation.id.clone())
            .collect();
        let fresh: Vec<WowInstallation> = found
            .iter()
            .filter(|installation| !known.contains(&installation.id))
            .cloned()
            .collect();
        if fresh.is_empty() {
            return Ok(0);
        }

        settings.installations.extend(fresh.iter().cloned());
        if settings.selected_installation_id.is_none() {
            settings.selected_installation_id =
                fresh.first().map(|installation| installation.id.clone());
        }
        self.storage.save_settings(settings).await?;
        Ok(fresh.len())
    }

    /// Replace the stored metadata for an installation with the same ID.
    pub async fn update_installation(
        &self,
        settings: &mut AppSettings,
        installation: &WowInstallation,
    ) -> Result<(), StorageError> {
        for existing in &mut settings.installations {
            if existing.id == installation.id {
                *existing = installation.clone();
            }
        }
        self.storage.save_settings(settings).await
    }

    /// Remove an installation from settings only; files on disk are untouched.
    /// Removing the selected ID selects the first remaining installation.
    pub async fn remove_installation(
        &self,
        settings: &mut AppSettings,
        id: &str,
    ) -> Result<(), StorageError> {
        settings
            .installations
            .retain(|installation| installation.id != id);
        if settings.selected_installation_id.as_deref() == Some(id) {
            settings.selected_installation_id = settings
                .installations
                .first()
                .map(|installation| installation.id.clone());
        }
        self.storage.save_settings(settings).await
    }

    /// Collapse stored symlink twins, preserving the selected ID where
    /// possible and falling back to the first kept installation otherwise.
    /// Returns whether settings changed and were saved.
    pub async fn dedupe_installations(
        &self,
        settings: &mut AppSettings,
    ) -> Result<bool, InstallationError> {
        if settings.installations.len() < 2 {
            return Ok(false);
        }
        let kept = self
            .detector
            .dedupe_by_path(
                &settings.installations,
                settings.selected_installation_id.as_deref(),
            )
            .await?;
        if kept.len() == settings.installations.len() {
            return Ok(false);
        }

        settings.installations = kept;
        let selection_is_known = settings
            .selected_installation_id
            .as_ref()
            .is_some_and(|id| {
                settings
                    .installations
                    .iter()
                    .any(|installation| &installation.id == id)
            });
        if !selection_is_known {
            settings.selected_installation_id = settings
                .installations
                .first()
                .map(|installation| installation.id.clone());
        }
        self.storage.save_settings(settings).await?;
        Ok(true)
    }

    /// Detect installed clients, refresh version/flavor metadata for known IDs,
    /// then add newly discovered clients. Returns only the number newly added.
    pub async fn detect_installations(
        &self,
        settings: &mut AppSettings,
    ) -> Result<usize, InstallationError> {
        let found = self.detector.detect().await?;
        for installation in &found {
            let Some(known) = settings
                .installations
                .iter()
                .find(|known| known.id == installation.id)
                .cloned()
            else {
                continue;
            };
            if known.game_version != installation.game_version {
                let mut refreshed = known;
                refreshed.flavor = installation.flavor;
                // Flutter's copyWith ignores a null gameVersion. Preserve that
                // behavior when build metadata disappears: the flavor refreshes
                // but the last known version remains stored.
                if let Some(version) = &installation.game_version {
                    refreshed.game_version = Some(version.clone());
                }
                self.update_installation(settings, &refreshed).await?;
            }
        }
        Ok(self.add_installations(settings, &found).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use wow_butler_core::models::{GameFlavor, WowClientType};

    use super::*;
    use crate::installation_detector::DetectorPlatform;

    fn installation(id: &str, client_type: WowClientType) -> WowInstallation {
        stored_at(
            id,
            &PathBuf::from(format!("/wow/{id}/{}", client_type.folder_name())),
            client_type,
        )
    }

    fn stored_at(id: &str, path: &Path, client_type: WowClientType) -> WowInstallation {
        WowInstallation {
            id: id.to_string(),
            label: client_type.label().to_string(),
            client_path: path.to_string_lossy().into_owned(),
            client_type,
            flavor: client_type.default_flavor(),
            game_version: None,
        }
    }

    fn manager(temp: &tempfile::TempDir) -> (InstallationManager, Storage) {
        manager_at(temp.path())
    }

    fn manager_at(path: &Path) -> (InstallationManager, Storage) {
        let storage = Storage::new(path.to_path_buf());
        let detector = InstallationDetector::with_platform_and_home(
            DetectorPlatform::Linux,
            path.to_path_buf(),
        );
        (InstallationManager::new(storage.clone(), detector), storage)
    }

    #[test]
    fn selection_falls_back_to_the_first_installation() {
        let retail = installation("a", WowClientType::Retail);
        let classic = installation("b", WowClientType::Classic);
        let mut settings = AppSettings {
            installations: vec![retail, classic],
            selected_installation_id: Some("missing".to_string()),
            ..Default::default()
        };
        assert_eq!(
            settings
                .selected_installation()
                .map(|install| install.id.as_str()),
            Some("a")
        );
        settings.selected_installation_id = None;
        assert_eq!(
            settings
                .selected_installation()
                .map(|install| install.id.as_str()),
            Some("a")
        );
    }

    #[tokio::test]
    async fn add_select_update_and_remove_are_persisted() {
        let temp = tempfile::tempdir().unwrap();
        let (manager, storage) = manager(&temp);
        let retail = installation("a", WowClientType::Retail);
        let classic = installation("b", WowClientType::Classic);
        let mut settings = AppSettings::default();

        assert_eq!(
            manager
                .add_installations(&mut settings, &[retail.clone(), classic.clone()])
                .await
                .unwrap(),
            2
        );
        assert_eq!(settings.selected_installation_id.as_deref(), Some("a"));
        assert_eq!(
            manager
                .add_installations(&mut settings, std::slice::from_ref(&retail))
                .await
                .unwrap(),
            0
        );

        manager
            .select_installation(&mut settings, "b")
            .await
            .unwrap();
        let mut updated = classic.clone();
        updated.game_version = Some("5.5.0.12345".to_string());
        updated.flavor = GameFlavor::Mists;
        manager
            .update_installation(&mut settings, &updated)
            .await
            .unwrap();
        let loaded = storage.load_settings().await;
        assert_eq!(loaded.selected_installation_id.as_deref(), Some("b"));
        assert_eq!(
            loaded.installations[1].game_version.as_deref(),
            Some("5.5.0.12345")
        );

        manager
            .remove_installation(&mut settings, "a")
            .await
            .unwrap();
        assert_eq!(settings.selected_installation_id.as_deref(), Some("b"));
        manager
            .add_installations(&mut settings, std::slice::from_ref(&retail))
            .await
            .unwrap();
        manager
            .remove_installation(&mut settings, "b")
            .await
            .unwrap();
        assert_eq!(settings.selected_installation_id.as_deref(), Some("a"));
        assert_eq!(settings.installations, vec![retail.clone()]);

        manager
            .remove_installation(&mut settings, "a")
            .await
            .unwrap();
        let loaded = storage.load_settings().await;
        assert!(loaded.installations.is_empty());
        assert_eq!(loaded.selected_installation_id, None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dedupe_persists_canonical_winner_and_selection_fallback() {
        let temp = tempfile::tempdir().unwrap();
        // macOS symlinks /var -> /private/var. Canonicalize so stored paths
        // match the canonical paths used by the dedup logic.
        let temp_root = std::fs::canonicalize(temp.path()).unwrap();
        let (manager, storage) = manager_at(&temp_root);
        let real = temp_root.join("real");
        let direct = real.join("World of Warcraft/_retail_");
        std::fs::create_dir_all(direct.join("Interface")).unwrap();
        let link = temp_root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let linked = link.join("World of Warcraft/_retail_");

        let mut settings = AppSettings {
            installations: vec![
                stored_at("b", &linked, WowClientType::Retail),
                stored_at("a", &direct, WowClientType::Retail),
            ],
            selected_installation_id: Some("missing".to_string()),
            ..Default::default()
        };
        assert!(manager.dedupe_installations(&mut settings).await.unwrap());
        assert_eq!(settings.installations.len(), 1);
        assert_eq!(settings.installations[0].id, "a");
        assert_eq!(settings.selected_installation_id.as_deref(), Some("a"));

        let loaded = storage.load_settings().await;
        assert_eq!(loaded, settings);
        assert!(!manager.dedupe_installations(&mut settings).await.unwrap());
    }

    #[tokio::test]
    async fn detect_refreshes_known_metadata_and_adds_new_clients() {
        let temp = tempfile::tempdir().unwrap();
        let (manager, storage) = manager(&temp);
        let root = temp
            .path()
            .join(".wine/drive_c/Program Files (x86)/World of Warcraft");
        let classic = root.join("_classic_");
        std::fs::create_dir_all(classic.join("Interface")).unwrap();
        std::fs::write(classic.join(".flavor.info"), "WoW\nwow_classic\n").unwrap();
        let build_info = root.join(".build.info");
        std::fs::write(&build_info, "Product|Version\nwow_classic|4.4.0.1\n").unwrap();
        let mut settings = AppSettings::default();

        let found = manager.detector().detect().await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].flavor, GameFlavor::Cata);
        assert_eq!(
            manager
                .add_installations(&mut settings, &found)
                .await
                .unwrap(),
            1
        );
        let classic_id = found[0].id.clone();

        std::fs::write(&build_info, "Product|Version\nwow_classic|5.5.0.12345\n").unwrap();
        assert_eq!(
            manager.detect_installations(&mut settings).await.unwrap(),
            0
        );
        assert_eq!(settings.installations.len(), 1);
        assert_eq!(
            settings.installations[0].game_version.as_deref(),
            Some("5.5.0.12345")
        );
        assert_eq!(settings.installations[0].flavor, GameFlavor::Mists);
        assert_eq!(storage.load_settings().await, settings);

        std::fs::create_dir_all(root.join("_retail_/Interface")).unwrap();
        assert_eq!(
            manager.detect_installations(&mut settings).await.unwrap(),
            1
        );
        assert_eq!(settings.installations.len(), 2);
        assert_eq!(
            settings.selected_installation_id.as_deref(),
            Some(classic_id.as_str())
        );
        assert_eq!(storage.load_settings().await, settings);

        // Match Flutter copyWith: losing .build.info refreshes flavor but does
        // not erase the last known version.
        std::fs::remove_file(&build_info).unwrap();
        assert_eq!(
            manager.detect_installations(&mut settings).await.unwrap(),
            0
        );
        let refreshed = settings
            .installations
            .iter()
            .find(|installation| installation.id == classic_id)
            .unwrap();
        assert_eq!(refreshed.game_version.as_deref(), Some("5.5.0.12345"));
        assert_eq!(refreshed.flavor, GameFlavor::Mists);
    }
}
