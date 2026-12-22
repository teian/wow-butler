use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use wow_butler_core::models::{
    AddonRelease, GameFlavor, GitBackupSettings, InstalledAddon, WowClientType, WowInstallation,
};
use wow_butler_core::sync::BackupScope;
use wow_butler_services::git_backup::GitBackupService;

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn installation(temp: &tempfile::TempDir) -> WowInstallation {
    let client = temp.path().join("wow/_retail_");
    write(&client.join("WTF/Config.wtf"), "SET a \"1\"");
    write(&client.join("WTF/Account/X/SV.lua.bak"), "old");
    write(&client.join("Interface/AddOns/A/A.toc"), "## Title: A");
    write(&client.join("Interface/AddOns/A/.git/config"), "nested");
    WowInstallation {
        id: "abcdef0123456789".to_string(),
        label: "Retail".to_string(),
        client_path: client.to_string_lossy().into_owned(),
        client_type: WowClientType::Retail,
        flavor: GameFlavor::Retail,
        game_version: None,
    }
}

fn settings(repo: &Path) -> GitBackupSettings {
    GitBackupSettings {
        repo_path: Some(repo.to_string_lossy().into_owned()),
        branch: "main".to_string(),
        ..Default::default()
    }
}

fn git(repo: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap()
}

async fn require_git(service: &GitBackupService) -> bool {
    if service.git_version().await.is_some() {
        true
    } else {
        eprintln!("skipping Git backup test: git is not available");
        false
    }
}

#[tokio::test]
async fn ensure_repo_backup_migrates_legacy_and_detects_no_change() {
    let service = GitBackupService;
    if !require_git(&service).await {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let repo = temp.path().join("repo");
    let settings = settings(&repo);
    service.ensure_repo(&settings).await.unwrap();
    assert!(repo.join(".git").exists());
    assert_eq!(
        std::fs::read_to_string(repo.join(".gitattributes")).unwrap(),
        "* -text\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join(".gitignore")).unwrap(),
        "*.bak\n*.old\n"
    );
    write(&repo.join("retail-abcdef01/old.txt"), "old");
    // Force the fallback identity path without changing global Git config.
    assert!(git(&repo, &["config", "user.email", ""]).status.success());
    let addon = InstalledAddon {
        id: "a".to_string(),
        name: "A".to_string(),
        folders: vec!["A".to_string()],
        latest_release: Some(AddonRelease {
            id: "latest".to_string(),
            version: "1.0".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let outcome = service
        .backup(&settings, &inst, std::slice::from_ref(&addon), None)
        .await
        .unwrap();
    assert!(outcome.commit.is_some());
    assert!(!outcome.pushed);
    assert!(repo.join("retail/old.txt").exists());
    assert!(!repo.join("retail-abcdef01").exists());
    assert!(!repo.join("retail/Interface/AddOns/A/.git/config").exists());
    assert!(!repo.join("retail/WTF/Account/X/SV.lua.bak").exists());
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(repo.join("retail/addons.json")).unwrap())
            .unwrap();
    assert!(manifest[0]["latestRelease"].is_null());
    let installation: Value = serde_json::from_str(
        &std::fs::read_to_string(repo.join("retail/installation.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        installation["clientPath"].as_str(),
        Some(inst.client_path.as_str())
    );

    let second = service
        .backup(&settings, &inst, &[addon], None)
        .await
        .unwrap();
    assert!(second.commit.is_none());
}

#[tokio::test]
async fn push_success_and_push_error_are_reported() {
    let service = GitBackupService;
    if !require_git(&service).await {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let remote = temp.path().join("remote.git");
    assert!(
        git(
            temp.path(),
            &["init", "--bare", remote.to_string_lossy().as_ref()],
        )
        .status
        .success()
    );
    let repo = temp.path().join("repo");
    let mut settings = settings(&repo);
    settings.remote_url = Some(remote.to_string_lossy().into_owned());
    settings.auto_push = true;

    let pushed = service.backup(&settings, &inst, &[], None).await.unwrap();
    assert!(pushed.pushed);
    assert!(pushed.push_error.is_none());
    let hash = pushed.commit.unwrap();
    let remote_head = Command::new("git")
        .arg("--git-dir")
        .arg(&remote)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&remote_head.stdout).trim(), hash);

    settings.remote_url = Some(
        temp.path()
            .join("missing/remote.git")
            .to_string_lossy()
            .into_owned(),
    );
    write(
        &inst.wtf_path().join("Config.wtf"),
        "SET a \"2\" -- changed",
    );
    let failed = service.backup(&settings, &inst, &[], None).await.unwrap();
    assert!(failed.commit.is_some());
    assert!(!failed.pushed);
    assert!(failed.push_error.is_some());
}

#[tokio::test]
async fn history_manifest_and_restore_support_legacy_slugs() {
    let service = GitBackupService;
    if !require_git(&service).await {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let repo = temp.path().join("repo");
    let settings = settings(&repo);
    service.ensure_repo(&settings).await.unwrap();
    let addon = InstalledAddon {
        id: "legacy-addon".to_string(),
        name: "Legacy".to_string(),
        folders: vec!["A".to_string()],
        ..Default::default()
    };
    write(
        &repo.join("retail-abcdef01/addons.json"),
        &serde_json::to_string_pretty(&vec![addon]).unwrap(),
    );
    write(
        &repo.join("retail-abcdef01/Interface/AddOns/A/A.toc"),
        "## Title: A",
    );
    write(&repo.join("retail-abcdef01/WTF/Config.wtf"), "SET a \"1\"");
    assert!(
        git(
            &repo,
            &[
                "add",
                "-A",
                "--",
                "retail-abcdef01",
                ".gitattributes",
                ".gitignore"
            ],
        )
        .status
        .success()
    );
    assert!(
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-q",
                "-m",
                "legacy snapshot",
            ],
        )
        .status
        .success()
    );
    let hash = String::from_utf8(git(&repo, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_string();

    let manifest = service
        .manifest_at(&settings, &inst, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(manifest[0].id, "legacy-addon");
    let history = service.history(&settings, &inst, 100).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].message, "legacy snapshot");
    assert_eq!(
        history[0].short_hash(),
        hash.chars().take(8).collect::<String>()
    );

    write(
        &inst.wtf_path().join("Config.wtf"),
        "broken state with a different size",
    );
    std::fs::remove_dir_all(inst.addons_path().join("A")).unwrap();
    service
        .restore(&settings, &inst, &[], &hash, BackupScope::all())
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert!(inst.addons_path().join("A/A.toc").exists());
    assert!(!inst.client_path_buf().join(".wow-butler-restore").exists());
    let history = service.history(&settings, &inst, 100).await.unwrap();
    assert!(
        history[0]
            .message
            .starts_with("Stand vor Wiederherstellung von ")
    );

    write(
        &inst.wtf_path().join("Config.wtf"),
        "broken again with another size",
    );
    write(&inst.addons_path().join("A/A.toc"), "broken addon");
    service
        .restore(&settings, &inst, &[], &hash, BackupScope::wtf_only())
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(inst.wtf_path().join("Config.wtf")).unwrap(),
        "SET a \"1\""
    );
    assert_eq!(
        std::fs::read_to_string(inst.addons_path().join("A/A.toc")).unwrap(),
        "broken addon"
    );
}
