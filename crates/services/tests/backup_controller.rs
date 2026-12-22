use std::collections::HashMap;
use std::path::Path;

use wow_butler_core::models::{
    AppSettings, GameFlavor, GitBackupSettings, ReleaseChannel, WowClientType, WowInstallation,
    ZipBackupSettings,
};
use wow_butler_core::sync::BackupScope;
use wow_butler_services::addon_service::AddonService;
use wow_butler_services::addons_controller::{AddonsController, LogLevel};
use wow_butler_services::backup_controller::BackupController;
use wow_butler_services::git_backup::GitBackupService;
use wow_butler_services::storage::Storage;
use wow_butler_services::zip_backup::ZipBackupService;
use wow_butler_sources::{ApiClient, SourceRegistry};

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn installation(temp: &tempfile::TempDir) -> WowInstallation {
    let client = temp.path().join("wow/_retail_");
    write(&client.join("WTF/Config.wtf"), "SET a \"1\"");
    write(&client.join("WTF/Account/X/SV.lua.bak"), "old");
    write(&client.join("Interface/AddOns/A/A.toc"), "## Title: A");
    WowInstallation {
        id: "abcdef0123456789".to_string(),
        label: "Retail".to_string(),
        client_path: client.to_string_lossy().into_owned(),
        client_type: WowClientType::Retail,
        flavor: GameFlavor::Retail,
        game_version: None,
    }
}

fn settings(inst: &WowInstallation, zip_root: &Path, git_repo: &Path) -> AppSettings {
    AppSettings {
        installations: vec![inst.clone()],
        zip_backup: ZipBackupSettings {
            directory: Some(zip_root.to_string_lossy().into_owned()),
            ..Default::default()
        },
        git_backup: GitBackupSettings {
            repo_path: Some(git_repo.to_string_lossy().into_owned()),
            branch: "main".to_string(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn empty_registry() -> SourceRegistry {
    let settings = AppSettings {
        source_priority: Vec::new(),
        ..Default::default()
    };
    SourceRegistry::new(&settings, HashMap::new()).unwrap()
}

fn addons_controller(
    inst: &WowInstallation,
    storage: &Storage,
    settings: &AppSettings,
) -> AddonsController {
    let registry = empty_registry();
    let service = AddonService::new(
        ApiClient::new(),
        move || registry.clone(),
        || ReleaseChannel::Stable,
        || false,
    );
    let settings = settings.clone();
    AddonsController::new(inst.clone(), service, storage.clone(), move || {
        settings.clone()
    })
}

fn backup_controller(
    inst: &WowInstallation,
    storage: &Storage,
    settings: &AppSettings,
) -> (BackupController, AddonsController) {
    let addons = addons_controller(inst, storage, settings);
    addons.set_addons(Vec::new());
    let factory_addons = addons.clone();
    let controller = BackupController::new(storage.clone(), settings.clone(), move |_| {
        factory_addons.clone()
    });
    (controller, addons)
}

#[tokio::test]
async fn zip_run_persists_last_run_logs_toast_and_invalidates() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("zip");
    let settings = settings(&inst, &root, &temp.path().join("repo"));
    let storage = Storage::new(temp.path().join("data"));
    let (controller, _) = backup_controller(&inst, &storage, &settings);

    controller.run_zip(None, false).await;

    assert!(!controller.state().busy());
    assert_eq!(controller.zip_list_version(), 1);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success && entry.toast)
    );
    assert!(
        storage
            .load_settings()
            .await
            .zip_backup
            .last_run_at
            .is_some()
    );
    let service = ZipBackupService;
    assert_eq!(service.list(&root, &inst).await.unwrap().len(), 1);

    controller.run_zip(None, true).await;
    assert_eq!(controller.zip_list_version(), 2);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Info && !entry.toast)
    );
    assert_eq!(service.list(&root, &inst).await.unwrap().len(), 1);
}

#[tokio::test]
async fn zip_restore_reinstates_files_and_rescans() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("zip");
    let settings = settings(&inst, &root, &temp.path().join("repo"));
    let storage = Storage::new(temp.path().join("data"));
    let (controller, addons) = backup_controller(&inst, &storage, &settings);
    let service = ZipBackupService;
    let backup = service
        .create(&root, &inst, &[], BackupScope::all(), None, None)
        .await
        .unwrap();
    write(
        &inst.wtf_path().join("Config.wtf"),
        "broken state with another size",
    );
    std::fs::remove_dir_all(inst.addons_path().join("A")).unwrap();

    controller
        .restore_zip(&inst, &backup, BackupScope::all())
        .await;

    assert!(!controller.state().busy());
    assert_eq!(controller.zip_list_version(), 1);
    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert!(inst.addons_path().join("A/A.toc").exists());
    assert_eq!(addons.state().addons.len(), 1);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success && entry.toast)
    );
}

#[tokio::test]
async fn git_run_and_restore_adopt_manifest_and_invalidate() {
    let git = GitBackupService;
    if git.git_version().await.is_none() {
        eprintln!("skipping Git controller test: git is not available");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("zip");
    let repo = temp.path().join("repo");
    let settings = settings(&inst, &root, &repo);
    let storage = Storage::new(temp.path().join("data"));
    let (controller, addons) = backup_controller(&inst, &storage, &settings);

    controller.run_git(None, false).await;

    assert!(!controller.state().busy());
    assert_eq!(controller.git_history_version(), 1);
    assert!(
        storage
            .load_settings()
            .await
            .git_backup
            .last_run_at
            .is_some()
    );
    let history = git
        .history_default(&settings.git_backup, &inst)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    let commit = history[0].clone();
    write(
        &inst.wtf_path().join("Config.wtf"),
        "broken state with another size",
    );
    std::fs::remove_dir_all(inst.addons_path().join("A")).unwrap();

    controller
        .restore_git(&inst, &commit, BackupScope::all())
        .await;

    assert!(!controller.state().busy());
    assert_eq!(controller.git_history_version(), 2);
    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert!(inst.addons_path().join("A/A.toc").exists());
    assert_eq!(addons.state().addons.len(), 1);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success && entry.toast)
    );
}

#[tokio::test]
async fn zip_errors_are_contained_and_still_finish_run() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let not_a_directory = temp.path().join("not-a-directory");
    write(&not_a_directory, "file");
    let settings = settings(&inst, &not_a_directory, &temp.path().join("repo"));
    let storage = Storage::new(temp.path().join("data"));
    let (controller, _) = backup_controller(&inst, &storage, &settings);

    controller.run_zip(None, false).await;

    assert!(!controller.state().busy());
    assert_eq!(controller.zip_list_version(), 1);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Error)
    );
    assert!(
        storage
            .load_settings()
            .await
            .zip_backup
            .last_run_at
            .is_some()
    );
}
