//! Safe archive extraction and addon-archive layout normalization — ported
//! from `lib/core/util/archive_extract.dart` and the `extractAddonArchive` /
//! `orderFolders` helpers in `lib/services/addon_service.dart`.

use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use path_clean::PathClean;
use regex::Regex;

/// Errors from archive extraction.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no addon folders found in archive")]
    NoAddonFolders,
}

fn is_symlink_mode(mode: Option<u32>) -> bool {
    // S_IFMT == S_IFLNK (0o120000) in the unix mode bits.
    mode.map(|m| m & 0o170000 == 0o120000).unwrap_or(false)
}

/// Writes the regular-file entries of a zip archive below `out_dir`.
///
/// Only regular files are written: directories and symlinks are skipped, `\`
/// in entry names is treated as a path separator (nested paths), and any entry
/// that would escape `out_dir` (zip slip) is skipped. Mirrors
/// `extractArchiveSafely`.
pub fn extract_archive_safely<R: Read + Seek>(
    reader: R,
    out_dir: &Path,
) -> Result<(), ArchiveError> {
    let root = std::path::absolute(out_dir)?.clean();
    std::fs::create_dir_all(&root)?;
    let mut archive = zip::ZipArchive::new(reader)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() || is_symlink_mode(entry.unix_mode()) || !entry.is_file() {
            continue;
        }
        let name = entry.name()?.replace('\\', "/");
        let target = root.join(&name).clean();
        // Zip-slip containment: only write inside the extraction root.
        if !target.starts_with(&root) {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

/// Extract regular files from a TAR archive with the same containment rules
/// as ZIP extraction. Links, absolute/drive paths and parent traversal are
/// skipped; backslashes become nested path separators.
pub fn extract_tar_safely<R: Read>(reader: R, out_dir: &Path) -> Result<(), ArchiveError> {
    let root = std::path::absolute(out_dir)?.clean();
    std::fs::create_dir_all(&root)?;
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let raw_name = entry.path_bytes();
        let name = String::from_utf8_lossy(raw_name.as_ref()).replace('\\', "/");
        if unsafe_archive_path(&name) {
            continue;
        }
        let target = root.join(&name).clean();
        if !target.starts_with(&root) {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

fn unsafe_archive_path(name: &str) -> bool {
    let path = Path::new(name);
    name.as_bytes().get(1) == Some(&b':')
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
}

fn flavor_suffix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)[-_](mainline|classic|vanilla|tbc|bcc|wrath|wotlkc|cata|mists|camelot|forever)$",
        )
        .unwrap()
    })
}

/// Base name of a TOC file with any flavor suffix (`-Mainline`, `_Classic`,
/// `-Camelot`, ...) stripped.
pub fn toc_base_name(toc_path: &Path) -> String {
    let stem = toc_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    flavor_suffix_re().replace(&stem, "").into_owned()
}

fn has_toc(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(|e| e.ok()).any(|e| {
        e.file_type().map(|t| t.is_file()).unwrap_or(false)
            && e.path()
                .extension()
                .map(|x| x.to_string_lossy().eq_ignore_ascii_case("toc"))
                .unwrap_or(false)
    })
}

fn subdirs(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            !name.starts_with("__MACOSX") && !name.starts_with('.')
        })
        .collect()
}

fn toc_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|x| x.to_string_lossy().eq_ignore_ascii_case("toc"))
                    .unwrap_or(false)
        })
        .collect()
}

/// Extracts the addon zip at `zip_path` into `out_dir` and returns the paths
/// of the addon folders inside, normalizing common packaging quirks (loose
/// root TOC wrapping, single wrapper-folder unwrapping, release-named folder
/// renaming). Mirrors `extractAddonArchive`.
pub fn extract_addon_archive(
    zip_path: &Path,
    out_dir: &Path,
) -> Result<Vec<PathBuf>, ArchiveError> {
    let file = std::fs::File::open(zip_path)?;
    extract_archive_safely(file, out_dir)?;

    let mut dirs = subdirs(out_dir);

    // Loose TOC at the archive root: wrap everything into a folder named
    // after the TOC (in a `_wrap` sibling of out_dir, as the Dart code does).
    let root_toc = toc_files(out_dir).into_iter().next();
    if let Some(root_toc) = root_toc {
        let name = toc_base_name(&root_toc);
        let wrapper = out_dir
            .parent()
            .unwrap_or(out_dir)
            .join("_wrap")
            .join(&name);
        std::fs::create_dir_all(&wrapper)?;
        if let Ok(entries) = std::fs::read_dir(out_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let dest = wrapper.join(entry.file_name());
                let _ = std::fs::rename(entry.path(), dest);
            }
        }
        return Ok(vec![wrapper]);
    }

    // A single wrapper folder (e.g. GitHub source archives) around the addons.
    if dirs.len() == 1 && !has_toc(&dirs[0]) {
        let inner = subdirs(&dirs[0]);
        if inner.iter().any(|d| has_toc(d)) {
            dirs = inner;
        }
    }

    let mut result = Vec::new();
    for dir in dirs.iter().filter(|d| has_toc(d)) {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let toc_names: Vec<String> = toc_files(dir).iter().map(|f| toc_base_name(f)).collect();
        if toc_names.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            result.push(dir.clone());
            continue;
        }
        // Folder named after the release (`MyAddon-1.2.3`): rename to the TOC.
        let Some(first_toc) = toc_names.first() else {
            continue;
        };
        let target = dir.parent().unwrap_or(dir).join(first_toc);
        std::fs::rename(dir, &target)?;
        result.push(target);
    }
    if result.is_empty() {
        return Err(ArchiveError::NoAddonFolders);
    }
    Ok(result)
}

/// Puts the folder that others are named after first (`ElvUI` before
/// `ElvUI_Options`). Mirrors `orderFolders`.
pub fn order_folders(names: &[String], preferred: Option<&str>) -> Vec<String> {
    let score = |n: &str| -> i64 {
        if let Some(pref) = preferred {
            if n.eq_ignore_ascii_case(pref) {
                return -1000;
            }
        }
        let lower = n.to_lowercase();
        -((names
            .iter()
            .filter(|o| *o != n && o.to_lowercase().starts_with(&lower))
            .count()) as i64)
    };
    let mut sorted = names.to_vec();
    sorted.sort_by(|a, b| {
        let s = score(a).cmp(&score(b));
        if s != std::cmp::Ordering::Equal {
            s
        } else {
            a.len().cmp(&b.len())
        }
    });
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tempdir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("wowbutler-arch-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Create a zip with the given entry names/contents.
    fn make_zip(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (entry_name, content) in files {
            writer.start_file(*entry_name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn returns_top_level_addon_folders() {
        let tmp = tempdir("toplevel");
        let zip = make_zip(
            &tmp,
            "a.zip",
            &[
                ("ElvUI/ElvUI.toc", ""),
                ("ElvUI_Options/ElvUI_Options.toc", ""),
            ],
        );
        let out = extract_addon_archive(&zip, &tmp.join("x")).unwrap();
        let names: Vec<String> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"ElvUI".to_string()));
        assert!(names.contains(&"ElvUI_Options".to_string()));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn unwraps_single_wrapper_folder() {
        let tmp = tempdir("wrapper");
        let zip = make_zip(&tmp, "a.zip", &[("repo-1.0/MyAddon/MyAddon.toc", "")]);
        let out = extract_addon_archive(&zip, &tmp.join("x")).unwrap();
        let names: Vec<String> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["MyAddon"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn renames_release_named_folder_after_toc() {
        let tmp = tempdir("rename");
        let zip = make_zip(&tmp, "a.zip", &[("MyAddon-1.2.3/MyAddon_Mainline.toc", "")]);
        let out = extract_addon_archive(&zip, &tmp.join("x")).unwrap();
        let names: Vec<String> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["MyAddon"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn wraps_loose_files_at_root() {
        let tmp = tempdir("loose");
        let zip = make_zip(
            &tmp,
            "a.zip",
            &[("Loose.toc", ""), ("core.lua", "print(1)")],
        );
        let out = extract_addon_archive(&zip, &tmp.join("x")).unwrap();
        let names: Vec<String> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["Loose"]);
        assert!(out[0].join("core.lua").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn backslash_entries_become_nested_paths() {
        let tmp = tempdir("backslash");
        // Build a zip whose entry names contain real backslashes by patching
        // the raw bytes (the writer normalizes names on write).
        let zip = make_zip(
            &tmp,
            "bs.zip",
            &[
                ("BS/BS.toc", ""),
                ("BS/Mod/core.lua", ""),
                ("BS/Loc/deDE.lua", ""),
            ],
        );
        let mut bytes = std::fs::read(&zip).unwrap();
        for marker in ["BS/", "Mod/"] {
            let needle = marker.as_bytes();
            for i in 0..bytes.len().saturating_sub(needle.len()) {
                if &bytes[i..i + needle.len()] == needle && bytes[i + needle.len() - 1] == b'/' {
                    bytes[i + needle.len() - 1] = b'\\';
                }
            }
        }
        std::fs::write(&zip, &bytes).unwrap();

        let out = extract_addon_archive(&zip, &tmp.join("x")).unwrap();
        let names: Vec<String> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["BS"]);
        let root = &out[0];
        assert!(root.join("BS.toc").exists());
        assert!(root.join("Mod").join("core.lua").exists());
        assert!(root.join("Loc").join("deDE.lua").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn zip_slip_entries_are_skipped() {
        let tmp = tempdir("zipslip");
        let zip = make_zip(
            &tmp,
            "a.zip",
            &[("../outside.lua", "x"), ("Safe/ok.lua", "y")],
        );
        // '../outside.lua' may be rejected by the writer; if present it must not escape.
        let out_dir = tmp.join("x");
        let _ = extract_archive_safely(std::fs::File::open(&zip).unwrap(), &out_dir);
        assert!(!tmp.join("outside.lua").exists(), "zip-slip entry escaped");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tar_extraction_skips_traversal_and_normalizes_backslashes() {
        let tmp = tempdir("tarslip");
        let mut bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut bytes);
            for (name, content) in [
                ("Safe/ok.lua", "y"),
                ("../outside.lua", "x"),
                (r"BS\Mod\core.lua", "z"),
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(tar::EntryType::Regular);
                header
                    .set_path(if name.contains("..") { "safe" } else { name })
                    .unwrap();
                header.set_mode(0o644);
                header.set_size(content.len() as u64);
                if name.contains("..") {
                    // tar::Header rejects this path through its checked setter;
                    // write the raw field to exercise our extractor's guard.
                    let bytes = header.as_mut_bytes();
                    bytes[..name.len()].copy_from_slice(name.as_bytes());
                    bytes[name.len()] = 0;
                }
                header.set_cksum();
                builder.append(&header, content.as_bytes()).unwrap();
            }
            builder.finish().unwrap();
        }
        let out = tmp.join("out");
        extract_tar_safely(std::io::Cursor::new(bytes), &out).unwrap();
        assert!(out.join("Safe/ok.lua").exists());
        assert!(out.join("BS/Mod/core.lua").exists());
        assert!(!tmp.join("outside.lua").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn order_folders_parent_first() {
        let names = vec![
            "ElvUI_Options".to_string(),
            "ElvUI_Libraries".to_string(),
            "ElvUI".to_string(),
        ];
        assert_eq!(order_folders(&names, None).first().unwrap(), "ElvUI");
        let ab = vec!["B".to_string(), "A".to_string()];
        assert_eq!(order_folders(&ab, Some("B")).first().unwrap(), "B");
    }

    #[test]
    fn toc_base_name_strips_flavor_suffix() {
        assert_eq!(toc_base_name(Path::new("MyAddon_Mainline.toc")), "MyAddon");
        assert_eq!(toc_base_name(Path::new("MyAddon-Classic.toc")), "MyAddon");
        assert_eq!(toc_base_name(Path::new("MyAddon-Camelot.toc")), "MyAddon");
        assert_eq!(toc_base_name(Path::new("MyAddon.toc")), "MyAddon");
    }
}
