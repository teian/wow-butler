//! Folder fingerprints compatible with CurseForge (murmur2) and Wago/WowUp
//! Hub (MD5) — ported from `lib/core/fingerprint/` (itself a port of WoWUp's
//! `curse-folder-scanner.ts` / `wowup-folder-scanner.ts`).
//!
//! Only files the game client actually loads are hashed: the folder's TOCs,
//! `Bindings.xml`, and everything reachable through TOC entries and XML
//! `Include`/`Script` tags. Include resolution is case-insensitive (matters on
//! case-sensitive filesystems) and stops on invalid path characters or paths
//! escaping the addon.
//!
//! The Dart original uses regex backreferences (`\1`) and lookbehind
//! (`(?<!\.\.)`), which Rust's `regex` crate does not support, so the patterns
//! here use `fancy-regex` to preserve the exact matching behavior.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fancy_regex::Regex as FancyRegex;
use path_clean::PathClean;
use regex::Regex;

/// 32-bit MurmurHash2 as used by CurseForge fingerprints (seed 1).
pub fn murmur2(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1e995;
    let mut length = data.len();
    let mut h = seed ^ (length as u32);
    let mut i = 0usize;
    while length >= 4 {
        let mut k = (data[i] as u32)
            | ((data[i + 1] as u32) << 8)
            | ((data[i + 2] as u32) << 16)
            | ((data[i + 3] as u32) << 24);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
        i += 4;
        length -= 4;
    }
    match length {
        3 => {
            h ^= (data[i + 2] as u32) << 16;
            h ^= (data[i + 1] as u32) << 8;
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (data[i + 1] as u32) << 8;
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

/// CurseForge file fingerprint: murmur2 over the file with whitespace bytes
/// (tab, LF, CR, space) removed.
pub fn curse_file_fingerprint(data: &[u8]) -> u32 {
    let filtered: Vec<u8> = data
        .iter()
        .copied()
        .filter(|b| !matches!(b, 9 | 10 | 13 | 32))
        .collect();
    murmur2(&filtered, 1)
}

fn md5_hex(data: &[u8]) -> String {
    use md5::Digest;
    let digest = md5::Md5::digest(data);
    format!("{:x}", digest)
}

// --- Regexes (fancy-regex for backreference/lookbehind fidelity) ---

fn toc_file_re() -> &'static FancyRegex {
    static RE: OnceLock<FancyRegex> = OnceLock::new();
    RE.get_or_init(|| {
        FancyRegex::new(r"(?i)^([^/]+)/\1([-_|](?:mainline|bcc|tbc|classic|vanilla|wrath|wotlkc|cata|mists))?\.toc$").unwrap()
    })
}

fn toc_includes_re() -> &'static FancyRegex {
    static RE: OnceLock<FancyRegex> = OnceLock::new();
    RE.get_or_init(|| FancyRegex::new(r"(?im)^\s*((?:(?<!\.\.).)+\.(?:xml|lua))\s*$").unwrap())
}

fn xml_includes_re() -> &'static FancyRegex {
    static RE: OnceLock<FancyRegex> = OnceLock::new();
    RE.get_or_init(|| {
        FancyRegex::new(r#"(?is)<(?:Include|Script)\s+file=["']((?:(?<!\.\.).)+)["']\s*/>"#)
            .unwrap()
    })
}

fn bindings_xml_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^[^/]+/bindings\.xml$").unwrap())
}

fn toc_comments_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)\s*#.*$").unwrap())
}

fn xml_comments_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}

fn invalid_path_chars_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[|\x00-\x1f]").unwrap())
}

/// Fingerprints of one addon folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderFingerprint {
    /// CurseForge murmur2 fingerprint.
    pub curse: u32,
    /// Lowercase hex MD5 fingerprint used by Wago and the WowUp Hub.
    pub md5: String,
}

impl FolderFingerprint {
    /// Computes both fingerprints for the addon folder at `folder_path`.
    pub fn compute(folder_path: &Path) -> FolderFingerprint {
        let scanner = Scanner::new(folder_path);
        let curse_files = scanner.matching_files(true);
        let md5_files = scanner.matching_files(false);

        let mut curse_hashes: Vec<u32> = curse_files
            .iter()
            .filter_map(|f| scanner.curse_hash(f))
            .collect();
        curse_hashes.sort_unstable();
        let mut md5_hashes: Vec<String> = md5_files
            .iter()
            .filter_map(|f| scanner.md5_hash(f))
            .collect();
        md5_hashes.sort();

        let curse_joined: String = curse_hashes.iter().map(u32::to_string).collect();
        let curse = murmur2(curse_joined.as_bytes(), 1);
        let md5 = md5_hex(md5_hashes.concat().as_bytes());
        FolderFingerprint { curse, md5 }
    }
}

struct Scanner {
    folder_path: PathBuf,
    /// Lowercase absolute path -> real path, to resolve includes whose case
    /// differs from the file on disk (matters on case-sensitive filesystems).
    file_map: HashMap<String, PathBuf>,
    bytes_cache: RefCell<HashMap<PathBuf, Option<Vec<u8>>>>,
}

impl Scanner {
    fn new(folder_path: &Path) -> Self {
        let mut file_map = HashMap::new();
        for entry in walkdir::WalkDir::new(folder_path).follow_links(true) {
            let Ok(entry) = entry else { continue };
            if entry.file_type().is_file() {
                let path = entry.path().to_path_buf();
                // Normalize path separators to `/` so include lookups match
                // regardless of platform (Windows walkdir yields `\`).
                let key = path.to_string_lossy().replace('\\', "/").to_lowercase();
                file_map.insert(key, path);
            }
        }
        Self {
            folder_path: folder_path.to_path_buf(),
            file_map,
            bytes_cache: RefCell::new(HashMap::new()),
        }
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        if let Some(cached) = self.bytes_cache.borrow().get(path) {
            return cached.clone();
        }
        let bytes = std::fs::read(path).ok();
        self.bytes_cache
            .borrow_mut()
            .insert(path.to_path_buf(), bytes.clone());
        bytes
    }

    fn curse_hash(&self, path: &Path) -> Option<u32> {
        self.read(path).map(|b| curse_file_fingerprint(&b))
    }

    fn md5_hash(&self, path: &Path) -> Option<String> {
        self.read(path).map(|b| md5_hex(&b))
    }

    /// Relative path from `parent`, with backslashes converted to `/`, lowercased.
    fn rel_lower(&self, file: &Path, parent: &Path) -> String {
        let rel = file
            .strip_prefix(parent)
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|_| file.to_path_buf());
        rel.to_string_lossy().replace('\\', "/").to_lowercase()
    }

    fn matching_files(&self, per_line_includes: bool) -> Vec<PathBuf> {
        let parent = self
            .folder_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        let mut entry_points: Vec<PathBuf> = Vec::new();
        let mut result: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();

        let mut all: Vec<PathBuf> = self.file_map.values().cloned().collect();
        all.sort_by_key(|p| p.to_string_lossy().replace('\\', "/").to_lowercase());
        for file in all {
            let rel = self.rel_lower(&file, &parent);
            if toc_file_re().is_match(&rel).unwrap_or(false) {
                entry_points.push(file);
            } else if bindings_xml_re().is_match(&rel) && seen.insert(file.clone()) {
                result.push(file);
            }
        }
        for toc in entry_points {
            self.process_include(&toc, &mut result, &mut seen, per_line_includes);
        }
        result
    }

    fn process_include(
        &self,
        path: &Path,
        result: &mut Vec<PathBuf>,
        seen: &mut HashSet<PathBuf>,
        per_line: bool,
    ) {
        let key = path
            .clean()
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let Some(real) = self.file_map.get(&key).cloned() else {
            return;
        };
        if !seen.insert(real.clone()) {
            return;
        }
        result.push(real.clone());

        // Dart compares p.extension(real) (with dot) case-sensitively to
        // ".toc"/".xml"; Rust's extension() omits the dot, so compare to
        // "toc"/"xml" case-sensitively to match.
        let ext = real
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        if ext != "toc" && ext != "xml" {
            return;
        }
        let Some(bytes) = self.read(&real) else {
            return;
        };
        let content = String::from_utf8_lossy(&bytes).into_owned();
        let is_toc = ext == "toc";
        let content = if is_toc {
            toc_comments_re().replace_all(&content, "").into_owned()
        } else {
            xml_comments_re().replace_all(&content, "").into_owned()
        };

        let includes: Vec<String> = if per_line {
            // CurseForge mimics .NET regex behaviour and matches line by line.
            let re = if is_toc {
                toc_includes_re()
            } else {
                xml_includes_re()
            };
            content
                .split('\n')
                .filter_map(|line| {
                    re.captures(line.trim())
                        .ok()
                        .flatten()
                        .and_then(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
                })
                .collect()
        } else {
            let re = if is_toc {
                toc_includes_re()
            } else {
                xml_includes_re()
            };
            re.captures_iter(&content)
                .filter_map(|c| c.ok())
                .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
                .collect()
        };

        let dir = real.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for include in includes {
            if invalid_path_chars_re().is_match(&include) {
                break;
            }
            let normalized = include.replace('\\', std::path::MAIN_SEPARATOR_STR);
            let joined = dir.join(&normalized);
            self.process_include(&joined, result, seen, per_line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur2_reference_vectors() {
        assert_eq!(murmur2(b"", 1), 0x5bd1_5e36);
        assert_eq!(murmur2(b"hello", 1), 0xa631_918e);
        assert_eq!(murmur2(b"abcde", 1), 0xcec8_5d7e);
        assert_eq!(
            murmur2(b"The quick brown fox jumps over the lazy dog", 1),
            0x1e10_49e7
        );
    }

    #[test]
    fn curse_file_fingerprint_ignores_whitespace() {
        assert_eq!(
            curse_file_fingerprint(b"a b\nc\td\re"),
            curse_file_fingerprint(b"abcde")
        );
        assert_eq!(curse_file_fingerprint(b"abcde"), 0xcec8_5d7e);
        assert_ne!(
            curse_file_fingerprint(b"abcde"),
            curse_file_fingerprint(b"abcdf")
        );
    }

    /// Build a temp addon folder with the given files and compute fingerprints.
    fn fingerprint_of(files: &[(&str, &str)]) -> FolderFingerprint {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("wowbutler-fp-{}-{}", std::process::id(), unique));
        let _ = std::fs::remove_dir_all(&dir);
        let addon = dir.join("TestAddon");
        for (name, content) in files {
            let path = addon.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
        }
        let fp = FolderFingerprint::compute(&addon);
        let _ = std::fs::remove_dir_all(&dir);
        fp
    }

    #[test]
    fn only_reachable_files_are_hashed() {
        // Referenced files + TOC are hashed; the unreferenced file is excluded.
        let with_unreferenced = fingerprint_of(&[
            ("TestAddon.toc", "## Title: Test\nCore.lua\n"),
            ("Core.lua", "print('core')"),
            ("Unreferenced.lua", "print('nope')"),
        ]);
        let without_unreferenced = fingerprint_of(&[
            ("TestAddon.toc", "## Title: Test\nCore.lua\n"),
            ("Core.lua", "print('core')"),
        ]);
        assert_eq!(
            with_unreferenced, without_unreferenced,
            "unreferenced file must not affect the fingerprint"
        );
    }

    #[test]
    fn case_insensitive_include_resolution() {
        // TOC includes `Core.lua` but the file on disk is `core.Lua`.
        let lower = fingerprint_of(&[
            ("TestAddon.toc", "Core.lua\n"),
            ("core.Lua", "print('core')"),
        ]);
        let exact = fingerprint_of(&[
            ("TestAddon.toc", "Core.lua\n"),
            ("Core.lua", "print('core')"),
        ]);
        assert_eq!(lower, exact, "case-insensitive include must resolve");
    }

    #[test]
    fn xml_includes_are_followed() {
        let with_xml = fingerprint_of(&[
            ("TestAddon.toc", "TestAddon.xml\n"),
            ("TestAddon.xml", "<Ui><Script file=\"Embedded.lua\"/></Ui>"),
            ("Embedded.lua", "print('embedded')"),
        ]);
        let without_embedded = fingerprint_of(&[
            ("TestAddon.toc", "TestAddon.xml\n"),
            ("TestAddon.xml", "<Ui><Script file=\"Embedded.lua\"/></Ui>"),
        ]);
        assert_ne!(
            with_xml, without_embedded,
            "XML-included file must affect the fingerprint"
        );
    }

    #[test]
    fn bindings_xml_is_always_included() {
        let with_bindings = fingerprint_of(&[
            ("TestAddon.toc", "## Title: Test\n"),
            ("Bindings.xml", "<Bindings/>"),
        ]);
        let without_bindings = fingerprint_of(&[("TestAddon.toc", "## Title: Test\n")]);
        assert_ne!(with_bindings, without_bindings);
    }

    #[test]
    fn fingerprint_is_deterministic() {
        let a = fingerprint_of(&[("TestAddon.toc", "Core.lua\n"), ("Core.lua", "x")]);
        let b = fingerprint_of(&[("TestAddon.toc", "Core.lua\n"), ("Core.lua", "x")]);
        assert_eq!(a, b);
    }
}
