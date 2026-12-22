//! Git-backed addon snapshots — ported from
//! `lib/services/backup/git_backup_service.dart` (backup/push portion).

use std::io::Cursor;
use std::path::Path;

use chrono::{Local, NaiveDateTime};
use wow_butler_core::archive::{ArchiveError, extract_tar_safely};
use wow_butler_core::datetime::format_flutter;
use wow_butler_core::models::{GitBackupSettings, InstalledAddon, WowInstallation};
use wow_butler_core::sync::{BackupScope, is_wow_temp_file, mirror_directory_sync};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Archivfehler: {0}")]
    Archive(#[from] ArchiveError),
    #[error("{0}")]
    Message(String),
    #[error("Git-Aufgabe fehlgeschlagen: {0}")]
    Task(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBackupOutcome {
    /// `None` when nothing changed since the previous backup.
    pub commit: Option<String>,
    pub pushed: bool,
    pub push_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommit {
    pub hash: String,
    pub date: NaiveDateTime,
    pub message: String,
}

impl GitCommit {
    pub fn short_hash(&self) -> String {
        self.hash.chars().take(8).collect()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GitBackupService;

#[derive(Debug)]
struct GitOutput {
    code: i32,
    stdout: String,
    stderr: String,
}

#[derive(Debug)]
struct GitBytesOutput {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
}

impl GitBackupService {
    pub async fn git_version(&self) -> Option<String> {
        let output = tokio::process::Command::new("git")
            .arg("--version")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Initialize the repository, branch, attributes, ignore rules and origin.
    pub async fn ensure_repo(&self, settings: &GitBackupSettings) -> Result<(), GitError> {
        let repo = repo_path(settings)?;
        tokio::fs::create_dir_all(repo).await?;
        if tokio::fs::metadata(repo.join(".git")).await.is_err() {
            self.git(repo, &["init".to_string()]).await?;
            self.git(
                repo,
                &[
                    "symbolic-ref".to_string(),
                    "HEAD".to_string(),
                    format!("refs/heads/{}", settings.branch),
                ],
            )
            .await?;
        }
        tokio::fs::write(repo.join(".gitattributes"), "* -text\n").await?;
        tokio::fs::write(repo.join(".gitignore"), "*.bak\n*.old\n").await?;

        if let Some(remote) = settings
            .remote_url
            .as_deref()
            .map(str::trim)
            .filter(|remote| !remote.is_empty())
        {
            let current = self
                .git_result(
                    repo,
                    &[
                        "remote".to_string(),
                        "get-url".to_string(),
                        "origin".to_string(),
                    ],
                )
                .await?;
            if current.code != 0 {
                self.git(
                    repo,
                    &[
                        "remote".to_string(),
                        "add".to_string(),
                        "origin".to_string(),
                        remote.to_string(),
                    ],
                )
                .await?;
            } else if current.stdout.trim() != remote {
                self.git(
                    repo,
                    &[
                        "remote".to_string(),
                        "set-url".to_string(),
                        "origin".to_string(),
                        remote.to_string(),
                    ],
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Mirror one installation and commit it when anything changed.
    pub async fn backup(
        &self,
        settings: &GitBackupSettings,
        inst: &WowInstallation,
        addons: &[InstalledAddon],
        message: Option<&str>,
    ) -> Result<GitBackupOutcome, GitError> {
        self.ensure_repo(settings).await?;
        let repo = repo_path(settings)?;
        let target = repo.join(inst.slug());
        let legacy = repo.join(inst.legacy_slug());
        let moved = tokio::fs::metadata(&legacy).await.is_ok()
            && tokio::fs::metadata(&target).await.is_err();
        if moved {
            tokio::fs::rename(&legacy, &target).await?;
        }
        let client_path = inst.client_path_buf();
        let include_addons = settings.include_addon_files;
        let include_wtf = settings.include_wtf;
        let task_target = target.clone();
        tokio::task::spawn_blocking(move || {
            mirror_into_repo(&task_target, &client_path, include_addons, include_wtf)
        })
        .await
        .map_err(|error| GitError::Task(error.to_string()))??;

        let records: Vec<InstalledAddon> = addons
            .iter()
            .map(|addon| {
                let mut addon = addon.clone();
                addon.latest_release = None;
                addon
            })
            .collect();
        tokio::fs::write(
            target.join("addons.json"),
            serde_json::to_string_pretty(&records)?,
        )
        .await?;
        tokio::fs::write(
            target.join("installation.json"),
            serde_json::to_string_pretty(inst)?,
        )
        .await?;

        if moved {
            // The old worktree path no longer exists after the rename. Remove
            // its index entry explicitly when tracked; --ignore-unmatch makes
            // this a no-op for a previously untracked legacy folder.
            self.git(
                repo,
                &[
                    "rm".to_string(),
                    "-r".to_string(),
                    "--cached".to_string(),
                    "--ignore-unmatch".to_string(),
                    "--".to_string(),
                    inst.legacy_slug(),
                ],
            )
            .await?;
        }
        let mut add_args = vec!["add".to_string(), "-A".to_string(), "--".to_string()];
        add_args.push(inst.slug());
        add_args.push(".gitattributes".to_string());
        add_args.push(".gitignore".to_string());
        self.git(repo, &add_args).await?;
        let diff = self
            .git_result(
                repo,
                &[
                    "diff".to_string(),
                    "--cached".to_string(),
                    "--quiet".to_string(),
                ],
            )
            .await?;
        if diff.code == 0 {
            return Ok(GitBackupOutcome::default());
        }

        let mut commit_args = self.identity_args(repo).await?;
        commit_args.extend([
            "commit".to_string(),
            "-q".to_string(),
            "-m".to_string(),
            message.map(str::to_string).unwrap_or_else(|| {
                format!(
                    "Backup {} {}",
                    inst.label,
                    format_flutter(Local::now().naive_local(), false)
                )
            }),
        ]);
        self.git(repo, &commit_args).await?;
        let hash = self
            .git(repo, &["rev-parse".to_string(), "HEAD".to_string()])
            .await?
            .trim()
            .to_string();
        let remote_configured = settings
            .remote_url
            .as_deref()
            .map(str::trim)
            .is_some_and(|remote| !remote.is_empty());
        if !settings.auto_push || !remote_configured {
            return Ok(GitBackupOutcome {
                commit: Some(hash),
                ..Default::default()
            });
        }
        match self.push(settings).await {
            Ok(()) => Ok(GitBackupOutcome {
                commit: Some(hash),
                pushed: true,
                push_error: None,
            }),
            Err(error) => Ok(GitBackupOutcome {
                commit: Some(hash),
                pushed: false,
                push_error: Some(error.to_string()),
            }),
        }
    }

    pub async fn push(&self, settings: &GitBackupSettings) -> Result<(), GitError> {
        let repo = repo_path(settings)?;
        self.git(
            repo,
            &[
                "push".to_string(),
                "-u".to_string(),
                "origin".to_string(),
                settings.branch.clone(),
            ],
        )
        .await?;
        Ok(())
    }

    /// List commits touching the current or legacy installation folder.
    pub async fn history(
        &self,
        settings: &GitBackupSettings,
        inst: &WowInstallation,
        limit: usize,
    ) -> Result<Vec<GitCommit>, GitError> {
        let Some(repo) = settings.repo_path.as_deref().map(Path::new) else {
            return Ok(Vec::new());
        };
        if tokio::fs::metadata(repo.join(".git")).await.is_err() {
            return Ok(Vec::new());
        }
        let head = self
            .git_result(
                repo,
                &[
                    "rev-parse".to_string(),
                    "--verify".to_string(),
                    "HEAD".to_string(),
                ],
            )
            .await?;
        if head.code != 0 {
            return Ok(Vec::new());
        }
        let output = self
            .git(
                repo,
                &[
                    "log".to_string(),
                    "-n".to_string(),
                    limit.to_string(),
                    "--format=%H%x1f%aI%x1f%s".to_string(),
                    "--".to_string(),
                    inst.slug(),
                    inst.legacy_slug(),
                ],
            )
            .await?;
        let mut commits = Vec::new();
        for line in output.lines() {
            let parts: Vec<&str> = line.split('\x1f').collect();
            if parts.len() != 3 {
                continue;
            }
            let Ok(date) = chrono::DateTime::parse_from_rfc3339(parts[1]) else {
                continue;
            };
            commits.push(GitCommit {
                hash: parts[0].to_string(),
                date: date.naive_utc(),
                message: parts[2].to_string(),
            });
        }
        Ok(commits)
    }

    pub async fn history_default(
        &self,
        settings: &GitBackupSettings,
        inst: &WowInstallation,
    ) -> Result<Vec<GitCommit>, GitError> {
        self.history(settings, inst, 100).await
    }

    /// Read the addon manifest at a commit, falling back to the legacy slug.
    pub async fn manifest_at(
        &self,
        settings: &GitBackupSettings,
        inst: &WowInstallation,
        commit: &str,
    ) -> Result<Option<Vec<InstalledAddon>>, GitError> {
        let repo = repo_path(settings)?;
        let slug = self.slug_at(repo, inst, commit).await?;
        let output = self
            .git_result(
                repo,
                &["show".to_string(), format!("{commit}:{slug}/addons.json")],
            )
            .await?;
        if output.code != 0 {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(&output.stdout)?))
    }

    /// Commit the current state, then restore files from a historical commit.
    pub async fn restore(
        &self,
        settings: &GitBackupSettings,
        inst: &WowInstallation,
        current_addons: &[InstalledAddon],
        commit: &str,
        scope: BackupScope,
    ) -> Result<(), GitError> {
        let message = format!("Stand vor Wiederherstellung von {}", short_hash(commit));
        self.backup(settings, inst, current_addons, Some(&message))
            .await?;
        let repo = repo_path(settings)?;
        let slug = self.slug_at(repo, inst, commit).await?;
        let output = self
            .git_bytes_result(
                repo,
                &[
                    "archive".to_string(),
                    "--format=tar".to_string(),
                    commit.to_string(),
                    "--".to_string(),
                    slug.clone(),
                ],
            )
            .await?;
        if output.code != 0 {
            return Err(GitError::Message(format!(
                "git archive: {}",
                output.stderr.trim()
            )));
        }
        let client_path = inst.client_path_buf();
        tokio::task::spawn_blocking(move || {
            restore_tar_sync(output.stdout, &slug, &client_path, scope)
        })
        .await
        .map_err(|error| GitError::Task(error.to_string()))??;
        Ok(())
    }

    async fn slug_at(
        &self,
        repo: &Path,
        inst: &WowInstallation,
        commit: &str,
    ) -> Result<String, GitError> {
        let result = self
            .git_result(
                repo,
                &[
                    "cat-file".to_string(),
                    "-e".to_string(),
                    format!("{commit}:{}", inst.slug()),
                ],
            )
            .await?;
        Ok(if result.code == 0 {
            inst.slug()
        } else {
            inst.legacy_slug()
        })
    }

    async fn identity_args(&self, repo: &Path) -> Result<Vec<String>, GitError> {
        let email = self
            .git_result(repo, &["config".to_string(), "user.email".to_string()])
            .await?;
        if email.code == 0 && !email.stdout.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![
            "-c".to_string(),
            "user.name=WoW Butler".to_string(),
            "-c".to_string(),
            "user.email=wow-butler@localhost".to_string(),
        ])
    }

    async fn git(&self, repo: &Path, args: &[String]) -> Result<String, GitError> {
        let output = self.git_result(repo, args).await?;
        if output.code != 0 {
            let command = args
                .iter()
                .find(|argument| !argument.starts_with('-') && !argument.contains('='))
                .map(String::as_str)
                .unwrap_or("git");
            let error = output.stderr.trim();
            return Err(GitError::Message(format!(
                "git {command}: {}",
                if error.is_empty() {
                    format!("Exit-Code {}", output.code)
                } else {
                    error.to_string()
                }
            )));
        }
        Ok(output.stdout)
    }

    async fn git_result(&self, repo: &Path, args: &[String]) -> Result<GitOutput, GitError> {
        let output = tokio::process::Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .map_err(|_| {
                GitError::Message(
                    "git wurde nicht gefunden. Bitte git installieren und zum PATH hinzufügen."
                        .to_string(),
                )
            })?;
        Ok(GitOutput {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    async fn git_bytes_result(
        &self,
        repo: &Path,
        args: &[String],
    ) -> Result<GitBytesOutput, GitError> {
        let output = tokio::process::Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .map_err(|_| {
                GitError::Message(
                    "git wurde nicht gefunden. Bitte git installieren und zum PATH hinzufügen."
                        .to_string(),
                )
            })?;
        Ok(GitBytesOutput {
            code: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

fn repo_path(settings: &GitBackupSettings) -> Result<&Path, GitError> {
    settings
        .repo_path
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| GitError::Message("Git-Repository nicht konfiguriert.".to_string()))
}

fn restore_tar_sync(
    tar: Vec<u8>,
    slug: &str,
    client_path: &Path,
    scope: BackupScope,
) -> Result<(), GitError> {
    let staging = client_path.join(".wow-butler-restore");
    let result = (|| {
        if staging.exists() {
            std::fs::remove_dir_all(&staging)?;
        }
        extract_tar_safely(Cursor::new(tar), &staging)?;
        let root = staging.join(slug);
        let addons = root.join("Interface/AddOns");
        if scope.addons && addons.is_dir() {
            mirror_directory_sync(&addons, &client_path.join("Interface/AddOns"), None)?;
        }
        let wtf = root.join("WTF");
        if scope.wtf && wtf.is_dir() {
            mirror_directory_sync(&wtf, &client_path.join("WTF"), Some(&is_wow_temp_file))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn short_hash(hash: &str) -> String {
    hash.chars().take(8).collect()
}

fn mirror_into_repo(
    target: &Path,
    client_path: &Path,
    include_addons: bool,
    include_wtf: bool,
) -> Result<(), GitError> {
    let addons_target = target.join("Interface/AddOns");
    if include_addons {
        mirror_directory_sync(
            &client_path.join("Interface/AddOns"),
            &addons_target,
            Some(&exclude_nested_git),
        )?;
    } else if target.join("Interface").exists() {
        std::fs::remove_dir_all(target.join("Interface"))?;
    }
    let wtf_target = target.join("WTF");
    if include_wtf {
        mirror_directory_sync(
            &client_path.join("WTF"),
            &wtf_target,
            Some(&is_wow_temp_file),
        )?;
    } else if wtf_target.exists() {
        std::fs::remove_dir_all(wtf_target)?;
    }
    Ok(())
}

fn exclude_nested_git(relative: &str) -> bool {
    relative.split('/').any(|part| part == ".git")
}
