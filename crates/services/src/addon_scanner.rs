//! Addon folder scanning — ported from `lib/services/addon_scanner.dart`.
//!
//! Filesystem traversal and fingerprint hashing are synchronous at the core;
//! the async entry point moves the complete scan onto Tokio's blocking pool so
//! a UI foreground executor never performs the work.

use std::io;
use std::path::{Path, PathBuf};

use wow_butler_core::fingerprint::FolderFingerprint;
use wow_butler_core::models::{AddonFolder, GameFlavor};
use wow_butler_core::toc::{TocFile, TocSelector};

/// Scan all top-level addon folders without blocking the async caller.
pub async fn scan_addon_folders(
    addons_path: &Path,
    flavor: GameFlavor,
) -> io::Result<Vec<AddonFolder>> {
    let path = addons_path.to_path_buf();
    tokio::task::spawn_blocking(move || scan_addon_folders_sync(&path, flavor))
        .await
        .map_err(|error| io::Error::other(format!("addon scan task failed: {error}")))?
}

/// Synchronous scanner used by the async wrapper and by headless callers.
pub fn scan_addon_folders_sync(
    addons_path: &Path,
    flavor: GameFlavor,
) -> io::Result<Vec<AddonFolder>> {
    // Directory.existsSync() is false for a missing path or a regular file.
    match std::fs::metadata(addons_path) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    }

    let entries = std::fs::read_dir(addons_path)?;
    let mut folders = Vec::new();
    for entry in entries {
        // An unreadable entry must not abort the remaining scan.
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // read_dir's file_type does not follow links, matching Dart's
        // listSync(followLinks: false): directories and every link are candidates.
        if !file_type.is_dir() && !file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        folders.push(scan_folder_sync(&entry.path(), flavor));
    }
    folders.sort_by_key(|folder| folder.name.to_lowercase());
    Ok(folders)
}

/// Scan one folder, returning an empty-folder record on directory read errors.
pub fn scan_folder_sync(path: &Path, flavor: GameFlavor) -> AddonFolder {
    let name = folder_name(path);
    let mut toc_paths: Vec<PathBuf> = Vec::new();
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return empty_folder(name, path),
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return empty_folder(name, path);
        };
        // Directory.listSync(followLinks: true) treats links to files as files.
        let Ok(metadata) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if entry
            .path()
            .extension()
            .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("toc"))
            .unwrap_or(false)
        {
            toc_paths.push(entry.path());
        }
    }
    if toc_paths.is_empty() {
        return empty_folder(name, path);
    }

    let selected = TocSelector::select(&name, &toc_paths, flavor);
    let toc = selected
        .as_deref()
        .and_then(|selected| TocFile::read(selected).ok());
    // Dart computes the fingerprint whenever any TOC exists, even if the
    // selected TOC cannot be read or belongs to another flavor.
    let fingerprint = Some(FolderFingerprint::compute(path));
    AddonFolder {
        name,
        path: path.to_path_buf(),
        toc,
        fingerprint,
        has_any_toc: true,
    }
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn empty_folder(name: String, path: &Path) -> AddonFolder {
    AddonFolder {
        name,
        path: path.to_path_buf(),
        toc: None,
        fingerprint: None,
        has_any_toc: false,
    }
}
