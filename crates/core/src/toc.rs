//! `.toc` file parsing and flavor-based TOC selection — ported from
//! `lib/core/toc/toc_file.dart`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::models::GameFlavor;

fn meta_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^##\s*([^:]+?)\s*:\s*(.*)$").unwrap())
}

fn ui_escape_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\|c[0-9a-fA-F]{8}|\|r|\|T[^|]*\|t|\|A[^|]*\|a").unwrap())
}

/// Removes WoW UI escape sequences (colors, textures, atlases).
pub fn strip_ui_escapes(s: &str) -> String {
    ui_escape_re().replace_all(s, "").into_owned()
}

/// Parsed `.toc` file of an addon folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TocFile {
    pub path: PathBuf,
    /// Metadata with lower-cased keys (first declaration wins).
    metadata: HashMap<String, String>,
    /// Non-comment lines: the Lua/XML files the client loads, in order.
    pub files: Vec<String>,
}

impl TocFile {
    pub fn new(path: PathBuf, metadata: HashMap<String, String>, files: Vec<String>) -> Self {
        let metadata = metadata
            .into_iter()
            .map(|(k, v)| (k.to_lowercase(), v))
            .collect();
        Self {
            path,
            metadata,
            files,
        }
    }

    /// Case-insensitive metadata lookup.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.metadata.get(&key.to_lowercase()).map(|s| s.as_str())
    }

    pub fn folder_name(&self) -> String {
        self.path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn title(&self) -> String {
        let folder = self.folder_name();
        match self.get("Title") {
            None => folder,
            Some(raw) => {
                let clean = strip_ui_escapes(raw).trim().to_string();
                if clean.is_empty() { folder } else { clean }
            }
        }
    }

    pub fn notes(&self) -> Option<String> {
        self.get("Notes")
            .map(|raw| strip_ui_escapes(raw).trim().to_string())
    }

    pub fn author(&self) -> Option<String> {
        self.get("Author")
            .map(|raw| strip_ui_escapes(raw).trim().to_string())
    }

    pub fn version(&self) -> Option<String> {
        let raw = self.get("Version")?.trim();
        // Unreplaced packager tokens carry no information.
        if raw.is_empty() || raw.starts_with('@') {
            None
        } else {
            Some(raw.to_string())
        }
    }

    /// `## Interface` may list several comma-separated versions.
    pub fn interfaces(&self) -> Vec<u32> {
        self.get("Interface")
            .unwrap_or("")
            .split(',')
            .filter_map(|part| part.trim().parse::<u32>().ok())
            .collect()
    }

    fn list(&self, keys: &[&str]) -> Vec<String> {
        for key in keys {
            if let Some(raw) = self.get(key) {
                return raw
                    .split(',')
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
            }
        }
        Vec::new()
    }

    pub fn dependencies(&self) -> Vec<String> {
        self.list(&[
            "Dependencies",
            "RequiredDeps",
            "Dep",
            "Dependancies",
            "Deps",
        ])
    }

    pub fn optional_dependencies(&self) -> Vec<String> {
        self.list(&["OptionalDeps"])
    }

    /// Folder names bundled with this addon according to TukUI metadata.
    pub fn tukui_project_folders(&self) -> Vec<String> {
        self.list(&["X-Tukui-ProjectFolders"])
    }

    fn id(&self, key: &str) -> Option<String> {
        let v = self.get(key)?.trim();
        if v.is_empty() {
            None
        } else {
            Some(v.to_string())
        }
    }

    pub fn curse_project_id(&self) -> Option<String> {
        self.id("X-Curse-Project-ID")
    }
    pub fn wago_id(&self) -> Option<String> {
        self.id("X-Wago-ID")
    }
    pub fn wow_interface_id(&self) -> Option<String> {
        self.id("X-WoWI-ID")
    }
    pub fn tukui_project_id(&self) -> Option<String> {
        self.id("X-Tukui-ProjectID")
    }
    pub fn website(&self) -> Option<String> {
        self.id("X-Website")
    }

    /// Whether a packager marked this as a build for another game version.
    pub fn built_for_other_flavor(&self, flavor: GameFlavor) -> bool {
        match self.get("X-Flavor") {
            Some(built_for) => {
                let built_for = built_for.trim().to_lowercase();
                !built_for.is_empty() && built_for != flavor.name()
            }
            None => false,
        }
    }

    /// A folder shipping `LoadOnDemand` with a parent dependency is a module.
    pub fn is_load_on_demand(&self) -> bool {
        self.get("LoadOnDemand").map(|v| v.trim()) == Some("1")
    }

    /// Parse TOC content. Lines are trimmed; blank lines and `#` comments are
    /// ignored; `## Key: Value` metadata is case-insensitive with the first
    /// declaration winning; other lines are the ordered file list.
    pub fn parse(path: PathBuf, content: &str) -> Self {
        let mut metadata: HashMap<String, String> = HashMap::new();
        let mut files = Vec::new();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with("##") {
                if let Some(m) = meta_line_re().captures(line) {
                    // First declaration wins, case-insensitively (the key is
                    // lower-cased before the first-wins check). Note: the Dart
                    // code lower-cases *after* an exact-key putIfAbsent, which
                    // makes case-variant duplicates order-dependent; the spec
                    // requires deterministic first-wins, so we do it here.
                    metadata
                        .entry(m[1].to_lowercase())
                        .or_insert_with(|| m[2].to_string());
                }
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            files.push(line.to_string());
        }
        Self::new(path, metadata, files)
    }

    /// Read and parse a TOC file, tolerating a UTF-8 BOM and Latin-1 bytes.
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let mut content = String::from_utf8_lossy(&bytes).into_owned();
        if content.starts_with('\u{FEFF}') {
            content.remove(0);
        }
        Ok(Self::parse(path.to_path_buf(), &content))
    }
}

/// Selects the TOC the game client would load for a given flavor.
pub struct TocSelector;

impl TocSelector {
    fn suffixes(flavor: GameFlavor) -> &'static [&'static str] {
        match flavor {
            GameFlavor::Retail => &["mainline"],
            GameFlavor::Mists => &["mists", "classic"],
            GameFlavor::Cata => &["cata", "classic"],
            GameFlavor::Wrath => &["wrath", "wotlkc", "classic"],
            GameFlavor::Tbc => &["tbc", "bcc", "classic"],
            GameFlavor::Vanilla => &["vanilla", "classic"],
            // The Forever client accepts its internal codename and public name.
            GameFlavor::Forever => &["camelot", "forever"],
        }
    }

    const ALL_SUFFIXES: &'static [&'static str] = &[
        "mainline", "classic", "vanilla", "tbc", "bcc", "wrath", "wotlkc", "cata", "mists",
        "standard", "camelot", "forever",
    ];

    /// Returns the TOC file name suffix (lowercase) or `None` for a plain TOC.
    pub fn suffix_of(folder_name: &str, toc_file_name: &str) -> Option<String> {
        let base = Path::new(toc_file_name)
            .file_stem()?
            .to_string_lossy()
            .to_lowercase();
        let folder = folder_name.to_lowercase();
        if base == folder {
            return None;
        }
        if !base.starts_with(&folder) || base.len() <= folder.len() + 1 {
            return None;
        }
        let sep = base.as_bytes()[folder.len()] as char;
        if sep != '_' && sep != '-' {
            return None;
        }
        let suffix = &base[folder.len() + 1..];
        if Self::ALL_SUFFIXES.contains(&suffix) {
            Some(suffix.to_string())
        } else {
            None
        }
    }

    /// Picks the best TOC path among `toc_paths` (all inside `folder_name`).
    pub fn select(folder_name: &str, toc_paths: &[PathBuf], flavor: GameFlavor) -> Option<PathBuf> {
        let folder_lower = folder_name.to_lowercase();
        let mut by_suffix: HashMap<Option<String>, PathBuf> = HashMap::new();
        for path in toc_paths {
            let name = path.file_name()?.to_string_lossy().into_owned();
            let base = Path::new(&name)
                .file_stem()?
                .to_string_lossy()
                .to_lowercase();
            let suffix = Self::suffix_of(folder_name, &name);
            if suffix.is_none() && base != folder_lower {
                continue;
            }
            by_suffix.entry(suffix).or_insert_with(|| path.clone());
        }
        for suffix in Self::suffixes(flavor) {
            if let Some(m) = by_suffix.get(&Some(suffix.to_string())) {
                return Some(m.clone());
            }
        }
        by_suffix.get(&None).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toc(content: &str) -> TocFile {
        TocFile::parse(PathBuf::from("/addons/MyAddon/MyAddon.toc"), content)
    }

    #[test]
    fn parses_metadata_and_files() {
        let t = toc(
            "## Title: My|r Addon\n## Interface: 110200, 110205\n## Version: @project-version@\nCore.lua\n# comment\nUI.xml\n",
        );
        assert_eq!(t.title(), "My Addon");
        assert_eq!(t.interfaces(), vec![110200, 110205]);
        assert_eq!(t.version(), None); // packager token
        assert_eq!(t.files, vec!["Core.lua", "UI.xml"]);
    }

    #[test]
    fn first_declaration_wins_and_case_insensitive() {
        let t = toc("## Title: First\n## title: Second\n## AUTHOR: Bob\n");
        assert_eq!(t.title(), "First");
        assert_eq!(t.author().as_deref(), Some("Bob"));
    }

    #[test]
    fn dependency_aliases() {
        let t = toc("## Deps: Foo, Bar\n## OptionalDeps: Baz\n");
        assert_eq!(t.dependencies(), vec!["Foo", "Bar"]);
        assert_eq!(t.optional_dependencies(), vec!["Baz"]);
        let t2 = toc("## Dependancies: A\n");
        assert_eq!(t2.dependencies(), vec!["A"]);
    }

    #[test]
    fn project_ids_and_flags() {
        let t = toc(
            "## X-Curse-Project-ID: 123\n## X-Wago-ID: abc\n## X-WoWI-ID: 42\n## X-Tukui-ProjectID: 7\n## X-Website: https://x\n## X-Tukui-ProjectFolders: A, B\n## X-Flavor: Cata\n## LoadOnDemand: 1\n",
        );
        assert_eq!(t.curse_project_id().as_deref(), Some("123"));
        assert_eq!(t.wago_id().as_deref(), Some("abc"));
        assert_eq!(t.wow_interface_id().as_deref(), Some("42"));
        assert_eq!(t.tukui_project_id().as_deref(), Some("7"));
        assert_eq!(t.website().as_deref(), Some("https://x"));
        assert_eq!(t.tukui_project_folders(), vec!["A", "B"]);
        assert!(t.built_for_other_flavor(GameFlavor::Forever));
        assert!(!t.built_for_other_flavor(GameFlavor::Cata));
        assert!(t.is_load_on_demand());
    }

    #[test]
    fn title_falls_back_to_folder_and_strips_escapes() {
        let t = TocFile::parse(
            PathBuf::from("/addons/CoolAddon/CoolAddon.toc"),
            "## Title: |cffff0000Red|r\n",
        );
        assert_eq!(t.title(), "Red");
        let no_title = TocFile::parse(PathBuf::from("/addons/CoolAddon/CoolAddon.toc"), "");
        assert_eq!(no_title.title(), "CoolAddon");
    }

    #[test]
    fn selector_prefers_flavor_specific_toc() {
        let folder = "MyAddon";
        let paths = vec![
            PathBuf::from("/a/MyAddon/MyAddon.toc"),
            PathBuf::from("/a/MyAddon/MyAddon-Mists.toc"),
            PathBuf::from("/a/MyAddon/MyAddon-Mainline.toc"),
        ];
        assert_eq!(
            TocSelector::select(folder, &paths, GameFlavor::Mists),
            Some(PathBuf::from("/a/MyAddon/MyAddon-Mists.toc"))
        );
        assert_eq!(
            TocSelector::select(folder, &paths, GameFlavor::Retail),
            Some(PathBuf::from("/a/MyAddon/MyAddon-Mainline.toc"))
        );
        // Classic Era has no matching suffix here -> plain fallback.
        assert_eq!(
            TocSelector::select(folder, &paths, GameFlavor::Vanilla),
            Some(PathBuf::from("/a/MyAddon/MyAddon.toc"))
        );
    }

    #[test]
    fn selector_no_loadable_toc() {
        let folder = "MyAddon";
        let paths = vec![PathBuf::from("/a/MyAddon/MyAddon-Mainline.toc")];
        // Only a Mainline TOC and flavor is Classic Era -> no loadable TOC.
        assert_eq!(
            TocSelector::select(folder, &paths, GameFlavor::Vanilla),
            None
        );
    }

    #[test]
    fn selector_forever_prefers_camelot() {
        let folder = "MyAddon";
        let paths = vec![
            PathBuf::from("/a/MyAddon/MyAddon-Forever.toc"),
            PathBuf::from("/a/MyAddon/MyAddon-Camelot.toc"),
        ];
        assert_eq!(
            TocSelector::select(folder, &paths, GameFlavor::Forever),
            Some(PathBuf::from("/a/MyAddon/MyAddon-Camelot.toc"))
        );
    }

    #[test]
    fn suffix_of_detection() {
        assert_eq!(TocSelector::suffix_of("MyAddon", "MyAddon.toc"), None);
        assert_eq!(
            TocSelector::suffix_of("MyAddon", "MyAddon-Mists.toc").as_deref(),
            Some("mists")
        );
        assert_eq!(
            TocSelector::suffix_of("MyAddon", "MyAddon_Classic.toc").as_deref(),
            Some("classic")
        );
        assert_eq!(TocSelector::suffix_of("MyAddon", "MyAddon-Other.toc"), None);
        assert_eq!(TocSelector::suffix_of("MyAddon", "Other.toc"), None);
    }
}
