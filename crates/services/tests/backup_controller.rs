use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDateTime;
use wow_butler_core::models::{
    AddonRelease, AddonSourceId, AppSettings, GameFlavor, GitBackupSettings, InstalledAddon,
    ReleaseChannel, WowClientType, WowInstallation, ZipBackupSettings,
};
use wow_butler_core::sync::BackupScope;
use wow_butler_services::addon_service::AddonService;
use wow_butler_services::addons_controller::{AddonsController, LogLevel};
use wow_butler_services::backup_controller::BackupController;
use wow_butler_services::git_backup::GitBackupService;
use wow_butler_services::scheduler::Scheduler;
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

fn timestamp() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("2026-01-01T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap()
}

fn update_record(id: &str) -> InstalledAddon {
    InstalledAddon {
        id: id.to_string(),
        name: id.to_string(),
        source: Some(AddonSourceId::CurseForge),
        external_id: Some(id.to_string()),
        installed_release_id: Some("old".to_string()),
        latest_release: Some(AddonRelease {
            id: "new".to_string(),
            version: "2.0".to_string(),
            download_url: "https://cdn.example.invalid/new.zip".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn zip_run_persists_last_run_logs_toast_and_invalidates() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("zip");
    let settings = settings(&inst, &root, &temp.path().join("repo"));
    let storage = Storage::new(temp.path().join("data"));
    let (controller, _) = backup_controller(&inst, &storage, &settings);
    let sink_entries = Arc::new(Mutex::new(Vec::new()));
    let sink = sink_entries.clone();
    let controller = controller.with_log_sink(Arc::new(move |level, message, toast| {
        sink.lock()
            .unwrap()
            .push((level, message.to_string(), toast));
    }));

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
    let sink_entries = sink_entries.lock().unwrap();
    assert_eq!(sink_entries.len(), 2);
    assert_eq!(sink_entries[0].0, LogLevel::Success);
    assert!(sink_entries[0].2);
    assert_eq!(sink_entries[1].0, LogLevel::Info);
    assert!(!sink_entries[1].2);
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

#[tokio::test]
async fn scheduler_honors_zip_due_interval_and_disabled_settings() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("zip");
    let mut settings = settings(&inst, &root, &temp.path().join("repo"));
    settings.zip_backup.enabled = true;
    settings.zip_backup.interval_hours = 1;
    settings.zip_backup.last_run_at = None;
    settings.update_check_minutes = 0;
    let storage = Storage::new(temp.path().join("data"));
    let (backup, addons) = backup_controller(&inst, &storage, &settings);
    let now = Arc::new(Mutex::new(timestamp()));
    let backup = backup.with_clock({
        let now = now.clone();
        move || *now.lock().unwrap()
    });
    let probe = backup.clone();
    let scheduler = Scheduler::new(backup, move |_| addons.clone(), {
        let now = now.clone();
        move || *now.lock().unwrap()
    });

    scheduler.tick().await;
    assert_eq!(probe.zip_list_version(), 1);
    scheduler.tick().await;
    assert_eq!(probe.zip_list_version(), 1);

    *now.lock().unwrap() += chrono::Duration::minutes(30);
    scheduler.tick().await;
    assert_eq!(probe.zip_list_version(), 1);
    *now.lock().unwrap() += chrono::Duration::minutes(30);
    scheduler.tick().await;
    assert_eq!(probe.zip_list_version(), 2);

    probe
        .update_settings(|settings| settings.zip_backup.enabled = false)
        .await
        .unwrap();
    *now.lock().unwrap() += chrono::Duration::hours(2);
    scheduler.tick().await;
    assert_eq!(probe.zip_list_version(), 2);
    scheduler.cancel();
}

#[tokio::test]
async fn scheduler_waits_full_update_interval_and_filters_auto_updates() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut settings = settings(&inst, &temp.path().join("zip"), &temp.path().join("repo"));
    settings.update_check_minutes = 60;
    settings.auto_update = true;
    let storage = Storage::new(temp.path().join("data"));
    let (backup, addons) = backup_controller(&inst, &storage, &settings);
    let mut pinned = update_record("pinned");
    pinned.pinned = true;
    let mut ignored = update_record("ignored");
    ignored.ignored = true;
    let mut opted_out = update_record("opted-out");
    opted_out.auto_update = false;
    let mut website = update_record("website");
    website.downloads_allowed = false;
    addons.set_addons(vec![
        update_record("normal"),
        pinned,
        ignored,
        opted_out,
        website,
    ]);
    let now = Arc::new(Mutex::new(timestamp()));
    let backup = backup.with_clock({
        let now = now.clone();
        move || *now.lock().unwrap()
    });
    let factory_addons = addons.clone();
    let scheduler = Scheduler::new(backup, move |_| factory_addons.clone(), {
        let now = now.clone();
        move || *now.lock().unwrap()
    });

    scheduler.tick().await;
    assert!(addons.state().last_checked.is_none());
    assert!(addons.state().queue.is_empty());
    *now.lock().unwrap() += chrono::Duration::minutes(59);
    scheduler.tick().await;
    assert!(addons.state().last_checked.is_none());
    *now.lock().unwrap() += chrono::Duration::minutes(1);
    scheduler.tick().await;

    let state = addons.state();
    assert!(state.last_checked.is_some());
    let ids: Vec<&str> = state
        .queue
        .iter()
        .map(|item| item.addon_id.as_str())
        .collect();
    assert_eq!(ids, ["normal"]);
    scheduler.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduler_skips_concurrent_ticks() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut settings = settings(&inst, &temp.path().join("zip"), &temp.path().join("repo"));
    settings.update_check_minutes = 0;
    let storage = Storage::new(temp.path().join("data"));
    let (backup, addons) = backup_controller(&inst, &storage, &settings);
    let now = Arc::new(Mutex::new(timestamp()));
    let backup = backup.with_clock({
        let now = now.clone();
        move || *now.lock().unwrap()
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let scheduler = Scheduler::new(backup, move |_| addons.clone(), {
        let calls = calls.clone();
        let now = now.clone();
        move || {
            let call = calls.fetch_add(1, Ordering::SeqCst) + 1;
            if call == 1 {
                std::thread::sleep(Duration::from_millis(150));
            }
            *now.lock().unwrap()
        }
    });
    calls.store(0, Ordering::SeqCst);

    let first = tokio::spawn({
        let scheduler = scheduler.clone();
        async move { scheduler.tick().await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(scheduler.is_running());
    tokio::time::timeout(Duration::from_millis(50), scheduler.tick())
        .await
        .unwrap();
    first.await.unwrap();
    assert!(!scheduler.is_running());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    scheduler.cancel();
}

#[tokio::test]
async fn scheduler_honors_git_due_interval_and_disabled_settings() {
    let git = GitBackupService;
    if git.git_version().await.is_none() {
        eprintln!("skipping Git scheduler test: git is not available");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut settings = settings(&inst, &temp.path().join("zip"), &temp.path().join("repo"));
    settings.zip_backup.enabled = false;
    settings.git_backup.enabled = true;
    settings.git_backup.interval_hours = 1;
    settings.git_backup.last_run_at = None;
    settings.update_check_minutes = 0;
    let storage = Storage::new(temp.path().join("data"));
    let (backup, addons) = backup_controller(&inst, &storage, &settings);
    let now = Arc::new(Mutex::new(timestamp()));
    let backup = backup.with_clock({
        let now = now.clone();
        move || *now.lock().unwrap()
    });
    let probe = backup.clone();
    let scheduler = Scheduler::new(backup, move |_| addons.clone(), {
        let now = now.clone();
        move || *now.lock().unwrap()
    });

    scheduler.tick().await;
    assert_eq!(probe.git_history_version(), 1);
    scheduler.tick().await;
    assert_eq!(probe.git_history_version(), 1);
    *now.lock().unwrap() += chrono::Duration::hours(1);
    scheduler.tick().await;
    assert_eq!(probe.git_history_version(), 2);
    probe
        .update_settings(|settings| settings.git_backup.enabled = false)
        .await
        .unwrap();
    *now.lock().unwrap() += chrono::Duration::hours(2);
    scheduler.tick().await;
    assert_eq!(probe.git_history_version(), 2);
    scheduler.cancel();
}
