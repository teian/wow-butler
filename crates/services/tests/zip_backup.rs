use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use wow_butler_core::models::{GameFlavor, InstalledAddon, WowClientType, WowInstallation};
use wow_butler_services::zip_backup::{BackupScope, MANIFEST_NAME, ZipBackupService};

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

fn archive_names(path: &Path) -> HashSet<String> {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    (0..archive.len())
        .map(|index| archive.by_index(index).unwrap().name().unwrap().to_string())
        .collect()
}

fn read_manifest(path: &Path) -> Value {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut manifest = archive.by_name(MANIFEST_NAME).unwrap();
    let mut text = String::new();
    manifest.read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn stores_archives_per_variant_and_adopts_legacy_folders() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    write(&root.join("retail-abcdef01/2026-01-01_10-00-00.zip"), "x");
    write(&root.join("retail-12345678/2026-01-02_10-00-00.zip"), "x");
    write(&root.join("classic-abcdef01/2026-01-03_10-00-00.zip"), "x");
    let service = ZipBackupService;

    let backup = service
        .create(&root, &inst, &[], BackupScope::all(), None, None)
        .await
        .unwrap();

    assert_eq!(backup.path.parent().unwrap(), root.join("retail"));
    assert_eq!(service.list(&root, &inst).await.unwrap().len(), 3);
    let directories: HashSet<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        directories,
        HashSet::from(["retail".to_string(), "classic-abcdef01".to_string()])
    );
}

#[tokio::test]
async fn creates_manifest_with_relative_entries_and_excludes_temp_files() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let service = ZipBackupService;

    let backup = service
        .create(
            &root,
            &inst,
            &[],
            BackupScope::all(),
            Some("vor-update"),
            None,
        )
        .await
        .unwrap();

    assert!(backup.file_name().ends_with("_vor-update.zip"));
    assert!(backup.size_bytes > 0);
    let names = archive_names(&backup.path);
    assert!(names.contains("Interface/AddOns/A/A.toc"));
    assert!(names.contains("WTF/Config.wtf"));
    assert!(names.contains(MANIFEST_NAME));
    assert!(!names.iter().any(|name| name.ends_with(".bak")));
    assert!(!names.iter().any(|name| name.ends_with(".old")));
    assert!(!PathBuf::from(format!("{}.partial", backup.path.display())).exists());

    let manifest = read_manifest(&backup.path);
    assert_eq!(manifest["scope"], json!({"addons": true, "wtf": true}));
    assert_eq!(
        manifest["installation"]["clientPath"].as_str(),
        Some(inst.client_path.as_str())
    );
    assert!(manifest["createdAt"].as_str().unwrap().contains('T'));
    assert_eq!(manifest["fingerprint"].as_str().unwrap().len(), 40);
    assert!(manifest["addons"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn lists_legacy_archives_that_could_not_be_merged() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    for directory in ["retail", "retail-12345678"] {
        write(&root.join(directory).join("2026-01-01_10-00-00.zip"), "x");
    }
    let service = ZipBackupService;

    let backups = service.list(&root, &inst).await.unwrap();
    let parents: HashSet<String> = backups
        .iter()
        .map(|backup| {
            backup
                .path
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        parents,
        HashSet::from(["retail".to_string(), "retail-12345678".to_string()])
    );
}

#[tokio::test]
async fn change_detection_skips_unchanged_and_separates_scopes() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let service = ZipBackupService;
    let scope = BackupScope::wtf_only();

    let first = service
        .create_if_changed(&root, &inst, &[], scope, Some("vor-update"))
        .await
        .unwrap();
    assert!(first.created);
    let second = service
        .create_if_changed(&root, &inst, &[], scope, Some("vor-update"))
        .await
        .unwrap();
    assert!(!second.created);
    assert_eq!(first.backup.path, second.backup.path);

    let config = inst.wtf_path().join("Config.wtf");
    write(&config, "SET a \"1\"");
    std::fs::File::options()
        .write(true)
        .open(&config)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_893_456_000))
        .unwrap();
    assert!(
        !service
            .create_if_changed(&root, &inst, &[], scope, Some("vor-update"))
            .await
            .unwrap()
            .created
    );
    write(&inst.wtf_path().join("x.old"), "noise");
    assert!(
        !service
            .create_if_changed(&root, &inst, &[], scope, Some("vor-update"))
            .await
            .unwrap()
            .created
    );

    let full = service
        .create_if_changed(&root, &inst, &[], BackupScope::all(), None)
        .await
        .unwrap();
    assert!(full.created);
    write(&config, "SET a \"2\"");
    let changed = service
        .create_if_changed(&root, &inst, &[], scope, Some("changed"))
        .await
        .unwrap();
    assert!(changed.created);
    assert_eq!(service.list(&root, &inst).await.unwrap().len(), 3);
}

#[tokio::test]
async fn prune_deletes_only_old_unsuffixed_archives_and_zero_keeps_all() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let directory = root.join("retail");
    for day in 1..=5 {
        write(&directory.join(format!("2026-01-0{day}_00-00-00.zip")), "x");
    }
    let manual = directory.join("2026-01-06_00-00-00_manuell.zip");
    let pre_restore = directory.join("2026-01-07_00-00-00_pre-restore.zip");
    write(&manual, "x");
    write(&pre_restore, "x");
    let service = ZipBackupService;

    service.prune(&root, &inst, 3).await.unwrap();

    assert!(!directory.join("2026-01-01_00-00-00.zip").exists());
    assert!(!directory.join("2026-01-02_00-00-00.zip").exists());
    for day in 3..=5 {
        assert!(
            directory
                .join(format!("2026-01-0{day}_00-00-00.zip"))
                .exists()
        );
    }
    assert!(manual.exists());
    assert!(pre_restore.exists());

    let oldest = directory.join("2025-12-31_00-00-00.zip");
    write(&oldest, "x");
    service.prune(&root, &inst, 0).await.unwrap();
    assert!(oldest.exists());
}

#[tokio::test]
async fn restore_recovers_files_preserves_temp_and_creates_pre_restore() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let service = ZipBackupService;
    let full = service
        .create(&root, &inst, &[], BackupScope::all(), None, None)
        .await
        .unwrap();
    write(&inst.wtf_path().join("Config.wtf"), "broken");
    std::fs::remove_dir_all(inst.addons_path().join("A")).unwrap();

    service
        .restore(&full, &root, &inst, &[], BackupScope::all())
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert!(inst.addons_path().join("A/A.toc").exists());
    assert!(inst.wtf_path().join("Account/X/SV.lua.bak").exists());
    assert!(!inst.client_path_buf().join(".wow-butler-restore").exists());
    assert!(
        service
            .list(&root, &inst)
            .await
            .unwrap()
            .iter()
            .any(|backup| backup.file_name().contains("_pre-restore.zip"))
    );
    assert!(service.read_manifest(&full).await.unwrap().is_empty());
}

#[tokio::test]
async fn restore_respects_scope_and_round_trips_manifest_addons() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let service = ZipBackupService;
    let addon = InstalledAddon {
        id: "addon-id".to_string(),
        name: "A".to_string(),
        folders: vec!["A".to_string()],
        ..Default::default()
    };
    let backup = service
        .create(
            &root,
            &inst,
            &[addon],
            BackupScope::wtf_only(),
            Some("manifest"),
            None,
        )
        .await
        .unwrap();
    let manifest = service.read_manifest(&backup).await.unwrap();
    assert_eq!(manifest.len(), 1);
    assert_eq!(manifest[0].id, "addon-id");
    assert_eq!(manifest[0].folders, ["A"]);

    write(&inst.wtf_path().join("Config.wtf"), "broken");
    write(&inst.addons_path().join("A/A.toc"), "broken");
    service
        .restore(&backup, &root, &inst, &[], BackupScope::wtf_only())
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert_eq!(
        std::fs::read_to_string(inst.addons_path().join("A/A.toc")).unwrap(),
        "broken"
    );
    assert!(!inst.client_path_buf().join(".wow-butler-restore").exists());
}

#[tokio::test]
async fn delete_removes_the_archive_file() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let root = temp.path().join("backups");
    let service = ZipBackupService;
    let backup = service
        .create(&root, &inst, &[], BackupScope::all(), None, None)
        .await
        .unwrap();
    assert!(backup.path.exists());

    service.delete(&backup).await.unwrap();

    assert!(!backup.path.exists());
    assert!(service.list(&root, &inst).await.unwrap().is_empty());
}
