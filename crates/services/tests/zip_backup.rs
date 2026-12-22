use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use wow_butler_core::models::{GameFlavor, WowClientType, WowInstallation};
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
        .map(|index| archive.by_index(index).unwrap().name().to_string())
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
