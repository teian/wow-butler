//! ZIP snapshots — ported from `lib/services/backup/zip_backup_service.dart`.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{Local, NaiveDateTime};
use serde_json::{Value, json};
use walkdir::WalkDir;
use wow_butler_core::archive::{ArchiveError, extract_archive_safely};
use wow_butler_core::models::{InstalledAddon, WowInstallation};
use wow_butler_core::sync::{backup_fingerprint_sync, is_wow_temp_file, mirror_directory_sync};

pub use wow_butler_core::sync::BackupScope;

pub const MANIFEST_NAME: &str = "wow-butler-addons.json";

#[derive(Debug, thiserror::Error)]
pub enum ZipBackupError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Archivfehler: {0}")]
    Archive(#[from] ArchiveError),
    #[error("Sicherungsaufgabe fehlgeschlagen: {0}")]
    Task(String),
}

#[derive(Clone, Debug)]
pub struct ZipBackup {
    pub path: PathBuf,
    pub created_at: NaiveDateTime,
    pub size_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ZipCreateOutcome {
    pub backup: ZipBackup,
    pub created: bool,
}

impl ZipBackup {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ZipBackupService;

impl ZipBackupService {
    /// Create a ZIP and its manifest, returning the completed archive.
    pub async fn create(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
        addons: &[InstalledAddon],
        scope: BackupScope,
        suffix: Option<&str>,
        fingerprint: Option<String>,
    ) -> Result<ZipBackup, ZipBackupError> {
        let fingerprint = match fingerprint {
            Some(fingerprint) => fingerprint,
            None => fingerprint_async(inst, scope).await?,
        };
        let directory = self.dir_for(backup_root, inst).await?;
        tokio::fs::create_dir_all(&directory).await?;
        let suffix = suffix
            .map(|suffix| format!("_{suffix}"))
            .unwrap_or_default();
        let name = format!("{}{suffix}.zip", Local::now().format("%Y-%m-%d_%H-%M-%S"));
        let zip_path = directory.join(name);
        let manifest = serde_json::to_string(&json!({
            "installation": inst,
            "createdAt": format_flutter(Local::now().naive_local()),
            "scope": {"addons": scope.addons, "wtf": scope.wtf},
            "fingerprint": fingerprint,
            "addons": addons,
        }))?;
        let client_path = inst.client_path_buf();
        let task_path = zip_path.clone();
        let task_manifest = manifest.clone();
        tokio::task::spawn_blocking(move || {
            create_zip_sync(&task_path, &client_path, scope, &task_manifest)
        })
        .await
        .map_err(|error| ZipBackupError::Task(error.to_string()))??;
        let size_bytes = tokio::fs::metadata(&zip_path).await?.len();
        Ok(ZipBackup {
            path: zip_path,
            created_at: Local::now().naive_local(),
            size_bytes,
        })
    }

    /// Create only when the newest archive with the same scope has a different
    /// fingerprint. At most the 20 newest archives are inspected.
    pub async fn create_if_changed(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
        addons: &[InstalledAddon],
        scope: BackupScope,
        suffix: Option<&str>,
    ) -> Result<ZipCreateOutcome, ZipBackupError> {
        let fingerprint = fingerprint_async(inst, scope).await?;
        if let Some((backup, previous)) = self.latest_with_scope(backup_root, inst, scope).await?
            && previous.as_deref() == Some(fingerprint.as_str())
        {
            return Ok(ZipCreateOutcome {
                backup,
                created: false,
            });
        }
        let backup = self
            .create(backup_root, inst, addons, scope, suffix, Some(fingerprint))
            .await?;
        Ok(ZipCreateOutcome {
            backup,
            created: true,
        })
    }

    async fn latest_with_scope(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
        scope: BackupScope,
    ) -> Result<Option<(ZipBackup, Option<String>)>, ZipBackupError> {
        for backup in self.list(backup_root, inst).await?.into_iter().take(20) {
            let Some(manifest) = read_manifest_json(&backup.path).await else {
                continue;
            };
            let Some(manifest_scope) = manifest.get("scope").and_then(Value::as_object) else {
                continue;
            };
            if manifest_scope.get("addons").and_then(Value::as_bool) == Some(scope.addons)
                && manifest_scope.get("wtf").and_then(Value::as_bool) == Some(scope.wtf)
            {
                let fingerprint = manifest
                    .get("fingerprint")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                return Ok(Some((backup, fingerprint)));
            }
        }
        Ok(None)
    }

    /// Delete only unsuffixed scheduled archives beyond `keep`; zero keeps all.
    pub async fn prune(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
        keep: usize,
    ) -> Result<(), ZipBackupError> {
        if keep == 0 {
            return Ok(());
        }
        let scheduled: Vec<ZipBackup> = self
            .list(backup_root, inst)
            .await?
            .into_iter()
            .filter(|backup| {
                backup
                    .path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().len() == 19)
                    .unwrap_or(false)
            })
            .collect();
        for old in scheduled.into_iter().skip(keep) {
            tokio::fs::remove_file(old.path).await?;
        }
        Ok(())
    }

    /// Save the current state as `pre-restore`, then restore the selected
    /// scope through a safely extracted staging directory.
    pub async fn restore(
        &self,
        backup: &ZipBackup,
        backup_root: &Path,
        inst: &WowInstallation,
        current_addons: &[InstalledAddon],
        scope: BackupScope,
    ) -> Result<(), ZipBackupError> {
        self.create(
            backup_root,
            inst,
            current_addons,
            scope,
            Some("pre-restore"),
            None,
        )
        .await?;
        let zip_path = backup.path.clone();
        let client_path = inst.client_path_buf();
        tokio::task::spawn_blocking(move || restore_sync(&zip_path, &client_path, scope))
            .await
            .map_err(|error| ZipBackupError::Task(error.to_string()))??;
        Ok(())
    }

    /// Read the addon records from an archive manifest; foreign or invalid
    /// archives return `None` rather than failing the caller.
    pub async fn read_manifest(&self, backup: &ZipBackup) -> Option<Vec<InstalledAddon>> {
        let manifest = read_manifest_json(&backup.path).await?;
        let addons = manifest.get("addons")?.as_array()?;
        addons
            .iter()
            .map(|addon| serde_json::from_value(addon.clone()).ok())
            .collect()
    }

    /// Delete an archive file.
    pub async fn delete(&self, backup: &ZipBackup) -> Result<(), ZipBackupError> {
        tokio::fs::remove_file(&backup.path).await?;
        Ok(())
    }

    /// List current and unmerged legacy archives, newest first.
    pub async fn list(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
    ) -> Result<Vec<ZipBackup>, ZipBackupError> {
        let mut directories = vec![self.dir_for(backup_root, inst).await?];
        if tokio::fs::metadata(backup_root).await.is_ok() {
            let mut entries = tokio::fs::read_dir(backup_root).await?;
            while let Some(entry) = entries.next_entry().await? {
                if !entry.file_type().await?.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if inst.is_legacy_slug(&name) {
                    directories.push(entry.path());
                }
            }
        }

        let mut backups = Vec::new();
        for directory in directories {
            if tokio::fs::metadata(&directory).await.is_err() {
                continue;
            }
            let mut entries = tokio::fs::read_dir(&directory).await?;
            while let Some(entry) = entries.next_entry().await? {
                let path = entry.path();
                if !path
                    .extension()
                    .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("zip"))
                    .unwrap_or(false)
                {
                    continue;
                }
                let metadata = match tokio::fs::metadata(&path).await {
                    Ok(metadata) if metadata.is_file() => metadata,
                    _ => continue,
                };
                let created_at = created_at(&path, &metadata);
                backups.push(ZipBackup {
                    path,
                    created_at,
                    size_bytes: metadata.len(),
                });
            }
        }
        backups.sort_by_key(|backup| std::cmp::Reverse(backup.created_at));
        Ok(backups)
    }

    /// Return the current slug directory, adopting legacy folders when possible.
    async fn dir_for(
        &self,
        backup_root: &Path,
        inst: &WowInstallation,
    ) -> Result<PathBuf, ZipBackupError> {
        let directory = backup_root.join(inst.slug());
        if tokio::fs::metadata(backup_root).await.is_err() {
            return Ok(directory);
        }
        let mut entries = tokio::fs::read_dir(backup_root).await?;
        while let Some(entry) = entries.next_entry().await? {
            if !entry.file_type().await?.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !inst.is_legacy_slug(&name) {
                continue;
            }
            let old = entry.path();
            let moved: Result<(), std::io::Error> = async {
                tokio::fs::create_dir_all(&directory).await?;
                let mut old_entries = tokio::fs::read_dir(&old).await?;
                while let Some(old_entry) = old_entries.next_entry().await? {
                    let target = directory.join(old_entry.file_name());
                    if tokio::fs::metadata(&target).await.is_ok() {
                        continue;
                    }
                    tokio::fs::rename(old_entry.path(), target).await?;
                }
                let mut remaining = tokio::fs::read_dir(&old).await?;
                if remaining.next_entry().await?.is_none() {
                    tokio::fs::remove_dir(&old).await?;
                }
                Ok(())
            }
            .await;
            // Read-only or otherwise unmergeable folders simply stay in place.
            let _ = moved;
        }
        Ok(directory)
    }
}

fn restore_sync(
    zip_path: &Path,
    client_path: &Path,
    scope: BackupScope,
) -> Result<(), ZipBackupError> {
    let staging = client_path.join(".wow-butler-restore");
    let result = (|| {
        if staging.exists() {
            std::fs::remove_dir_all(&staging)?;
        }
        let file = std::fs::File::open(zip_path)?;
        extract_archive_safely(file, &staging)?;
        let addons = staging.join("Interface/AddOns");
        if scope.addons && addons.is_dir() {
            mirror_directory_sync(&addons, &client_path.join("Interface/AddOns"), None)?;
        }
        let wtf = staging.join("WTF");
        if scope.wtf && wtf.is_dir() {
            mirror_directory_sync(&wtf, &client_path.join("WTF"), Some(&is_wow_temp_file))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

async fn read_manifest_json(path: &Path) -> Option<Value> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(path).ok()?;
        let mut archive = zip::ZipArchive::new(file).ok()?;
        let mut manifest = archive.by_name(MANIFEST_NAME).ok()?;
        let mut text = String::new();
        manifest.read_to_string(&mut text).ok()?;
        serde_json::from_str(&text).ok()
    })
    .await
    .ok()?
}

async fn fingerprint_async(
    inst: &WowInstallation,
    scope: BackupScope,
) -> Result<String, ZipBackupError> {
    let client_path = inst.client_path_buf();
    tokio::task::spawn_blocking(move || backup_fingerprint_sync(&client_path, scope))
        .await
        .map_err(|error| ZipBackupError::Task(error.to_string()))
}

fn create_zip_sync(
    zip_path: &Path,
    client_path: &Path,
    scope: BackupScope,
    manifest: &str,
) -> Result<(), ZipBackupError> {
    let temporary = append_suffix(zip_path, "partial");
    let result = (|| {
        let file = std::fs::File::create(&temporary)?;
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for relative in [("Interface/AddOns", scope.addons), ("WTF", scope.wtf)] {
            if !relative.1 {
                continue;
            }
            let root = client_path.join(relative.0);
            if !root.exists() {
                continue;
            }
            for entry in WalkDir::new(&root).follow_links(true) {
                let entry = entry.map_err(|error| std::io::Error::other(error.to_string()))?;
                if !entry.file_type().is_file() {
                    continue;
                }
                let relative_path = entry
                    .path()
                    .strip_prefix(client_path)
                    .map_err(|error| std::io::Error::other(error.to_string()))?
                    .to_string_lossy()
                    .replace('\\', "/");
                if is_wow_temp_file(&relative_path) {
                    continue;
                }
                writer.start_file(relative_path, options)?;
                let mut input = std::fs::File::open(entry.path())?;
                std::io::copy(&mut input, &mut writer)?;
            }
        }
        writer.start_file(MANIFEST_NAME, options)?;
        std::io::Write::write_all(&mut writer, manifest.as_bytes())?;
        writer.finish()?;
        std::fs::rename(&temporary, zip_path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn created_at(path: &Path, metadata: &std::fs::Metadata) -> NaiveDateTime {
    let base = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if base.len() >= 19
        && let Some(prefix) = base.get(..19)
        && let Ok(created) = NaiveDateTime::parse_from_str(prefix, "%Y-%m-%d_%H-%M-%S")
    {
        return created;
    }
    metadata
        .modified()
        .map(system_time_naive)
        .unwrap_or_else(|_| Local::now().naive_local())
}

fn system_time_naive(time: SystemTime) -> NaiveDateTime {
    chrono::DateTime::<Local>::from(time).naive_local()
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(".");
    value.push(suffix);
    PathBuf::from(value)
}

fn format_flutter(date: NaiveDateTime) -> String {
    wow_butler_core::datetime::format_flutter(date, false)
}
