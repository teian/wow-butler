//! Filesystem synchronization and backup-fingerprint helpers — ported from
//! `lib/core/util/file_sync.dart` and `backupFingerprintSync` in
//! `lib/services/backup/zip_backup_service.dart`.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Which parts of an installation a backup covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackupScope {
    pub addons: bool,
    pub wtf: bool,
}

impl BackupScope {
    pub fn all() -> Self {
        Self {
            addons: true,
            wtf: true,
        }
    }
    pub fn addons_only() -> Self {
        Self {
            addons: true,
            wtf: false,
        }
    }
    pub fn wtf_only() -> Self {
        Self {
            addons: false,
            wtf: true,
        }
    }
}

impl Default for BackupScope {
    fn default() -> Self {
        Self::all()
    }
}

fn md5_hex(data: &[u8]) -> String {
    use md5::Digest;
    format!("{:x}", md5::Md5::digest(data))
}

fn sha1_hex(data: &[u8]) -> String {
    use sha1::Digest;
    format!("{:x}", sha1::Sha1::digest(data))
}

/// Backup files the game writes next to saved variables (`.bak` / `.old`).
pub fn is_wow_temp_file(relative_path: &str) -> bool {
    let lower = relative_path.to_lowercase();
    lower.ends_with(".bak") || lower.ends_with(".old")
}

/// Total size of all files below `path` in bytes (0 when missing).
pub fn directory_size_sync(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

fn rel_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
}

fn mtime_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn needs_copy(source: &Path, target: &Path) -> bool {
    let Ok(tmeta) = std::fs::metadata(target) else {
        return true;
    };
    let Ok(smeta) = std::fs::metadata(source) else {
        return true;
    };
    smeta.len() != tmeta.len() || mtime_secs(&smeta) != mtime_secs(&tmeta)
}

/// Makes `target` an exact copy of `source`: copies new or changed files and
/// deletes files that no longer exist in `source`. Paths matching `exclude`
/// (relative, `/`-separated) are neither copied nor deleted, and `.git`
/// directories are always preserved. Mirrors `mirrorDirectorySync`.
pub fn mirror_directory_sync(
    source: &Path,
    target: &Path,
    exclude: Option<&dyn Fn(&str) -> bool>,
) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    if !source.exists() {
        // Remove everything not excluded.
        for entry in walkdir::WalkDir::new(target)
            .follow_links(false)
            .min_depth(1)
        {
            let Ok(entry) = entry else { continue };
            let rel = rel_path(entry.path(), target);
            if exclude.map(|x| x(&rel)).unwrap_or(false) {
                continue;
            }
            if entry.file_type().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            } else {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        return Ok(());
    }

    // Copy phase: new/changed files and directories.
    let mut wanted: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in walkdir::WalkDir::new(source)
        .follow_links(true)
        .min_depth(1)
    {
        let Ok(entry) = entry else { continue };
        let rel = rel_path(entry.path(), source);
        if exclude.map(|x| x(&rel)).unwrap_or(false) {
            continue;
        }
        wanted.insert(rel.clone());
        let out = target.join(&rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&out)?;
        } else if entry.file_type().is_file() && needs_copy(entry.path(), &out) {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(entry.path(), &out)?;
            // Preserve mtime so size/mtime-based comparisons stay stable.
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if let Ok(f) = std::fs::File::options().write(true).open(&out) {
                        let _ = f.set_modified(mtime);
                    }
                }
            }
        }
    }

    // Delete phase: deepest paths first so directories empty before removal.
    let mut existing: Vec<PathBuf> = walkdir::WalkDir::new(target)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .map(|e| e.path().to_path_buf())
        .collect();
    existing.sort_by_key(|p| std::cmp::Reverse(p.to_string_lossy().len()));
    for path in existing {
        let rel = rel_path(&path, target);
        if wanted.contains(&rel) || exclude.map(|x| x(&rel)).unwrap_or(false) {
            continue;
        }
        if rel == ".git" || rel.starts_with(".git/") {
            continue;
        }
        if path.is_dir() {
            // Keep folders that still hold excluded files (e.g. `*.bak`).
            if std::fs::read_dir(&path)
                .map(|mut d| d.next().is_none())
                .unwrap_or(false)
            {
                let _ = std::fs::remove_dir(&path);
            }
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    Ok(())
}

/// Identifies the state of the data a backup of `scope` would contain.
///
/// WTF files are hashed by content (the game rewrites saved variables on every
/// logout, so timestamps change even when nothing else does). The much larger
/// AddOns tree is compared by size and whole-second modification time. Mirrors
/// `backupFingerprintSync`.
pub fn backup_fingerprint_sync(client_path: &Path, scope: BackupScope) -> String {
    let mut entries: Vec<String> = Vec::new();
    let mut walk = |relative: &str, content: bool| {
        let dir = client_path.join(relative);
        if !dir.exists() {
            return;
        }
        for entry in walkdir::WalkDir::new(&dir)
            .follow_links(true)
            .min_depth(1)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let rel = rel_path(entry.path(), client_path);
            if is_wow_temp_file(&rel) {
                continue;
            }
            if content {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                entries.push(format!("{}|{}", rel, md5_hex(&bytes)));
            } else {
                let meta = entry.metadata().ok();
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let secs = meta.as_ref().map(mtime_secs).unwrap_or(0);
                entries.push(format!("{}|{}|{}", rel, size, secs));
            }
        }
    };
    if scope.addons {
        walk("Interface/AddOns", false);
    }
    if scope.wtf {
        walk("WTF", true);
    }
    entries.sort();
    sha1_hex(entries.join("\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "wowbutler-sync-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn temp_file_predicate() {
        assert!(is_wow_temp_file("WTF/Account/x.lua.bak"));
        assert!(is_wow_temp_file("a.OLD"));
        assert!(!is_wow_temp_file("a.lua"));
    }

    #[test]
    fn mirror_copies_updates_deletes_and_preserves_excluded() {
        let tmp = tempdir("mirror");
        let src = tmp.join("src");
        let dst = tmp.join("dst");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("keep.txt"), "new").unwrap();
        std::fs::write(src.join("sub/a.lua"), "a").unwrap();
        std::fs::write(dst.join("stale.txt"), "old").unwrap();
        std::fs::write(dst.join("x.bak"), "excluded").unwrap();

        mirror_directory_sync(&src, &dst, Some(&is_wow_temp_file)).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("keep.txt")).unwrap(),
            "new"
        );
        assert!(dst.join("sub/a.lua").exists());
        assert!(!dst.join("stale.txt").exists(), "stale file deleted");
        assert!(dst.join("x.bak").exists(), "excluded file preserved");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mirror_preserves_git_dir() {
        let tmp = tempdir("git");
        let src = tmp.join("src");
        let dst = tmp.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(dst.join(".git")).unwrap();
        std::fs::write(src.join("a.lua"), "a").unwrap();
        std::fs::write(dst.join(".git/config"), "gitdir").unwrap();
        mirror_directory_sync(&src, &dst, None).unwrap();
        assert!(dst.join(".git/config").exists(), ".git preserved");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn directory_size_sums_files() {
        let tmp = tempdir("size");
        std::fs::write(tmp.join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        std::fs::write(tmp.join("sub/b.bin"), vec![0u8; 50]).unwrap();
        assert_eq!(directory_size_sync(&tmp), 150);
        assert_eq!(directory_size_sync(&tmp.join("nope")), 0);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn backup_fingerprint_detects_content_change() {
        let tmp = tempdir("fp");
        let client = tmp.join("client");
        std::fs::create_dir_all(client.join("WTF/Account")).unwrap();
        std::fs::create_dir_all(client.join("Interface/AddOns")).unwrap();
        std::fs::write(client.join("WTF/Account/saved.lua"), "v1").unwrap();
        std::fs::write(client.join("Interface/AddOns/a.lua"), "a").unwrap();

        let fp1 = backup_fingerprint_sync(&client, BackupScope::all());
        // Same content -> same fingerprint.
        assert_eq!(fp1, backup_fingerprint_sync(&client, BackupScope::all()));
        // WTF content change -> fingerprint changes (content-hashed).
        std::fs::write(client.join("WTF/Account/saved.lua"), "v2").unwrap();
        let fp2 = backup_fingerprint_sync(&client, BackupScope::all());
        assert_ne!(fp1, fp2);
        // Temp files are ignored.
        std::fs::write(client.join("WTF/Account/saved.lua.bak"), "junk").unwrap();
        assert_eq!(fp2, backup_fingerprint_sync(&client, BackupScope::all()));
        // Scope filtering: WTF-only ignores AddOns changes.
        let wtf_only_1 = backup_fingerprint_sync(&client, BackupScope::wtf_only());
        std::fs::write(client.join("Interface/AddOns/a.lua"), "changed").unwrap();
        assert_eq!(
            wtf_only_1,
            backup_fingerprint_sync(&client, BackupScope::wtf_only())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
