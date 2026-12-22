use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use wow_butler_core::models::{
    AddonRelease, GameFlavor, GitBackupSettings, InstalledAddon, WowClientType, WowInstallation,
};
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
