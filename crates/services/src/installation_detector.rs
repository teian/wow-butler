//! WoW client discovery — ported from `lib/services/installation_detector.dart`.
//!
//! The detector owns filesystem orchestration in the services crate. Platform
//! and home-directory injection keep the platform-specific root layouts
//! testable on every host without changing the production defaults.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use path_clean::PathClean;
use sha1::Digest as _;
use wow_butler_core::models::{GameFlavor, WowClientType, WowInstallation};

const WOW_FOLDER: &str = "World of Warcraft";
const WINE_PATHS: [&str; 2] = [
    "drive_c/Program Files (x86)/World of Warcraft",
    "drive_c/Program Files/World of Warcraft",
];

/// Operating-system family used for detection-root selection and path IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectorPlatform {
    Windows,
    MacOs,
    Linux,
}

impl DetectorPlatform {
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// Finds WoW game clients on disk and reads their version information.
#[derive(Clone, Debug)]
pub struct InstallationDetector {
    platform: DetectorPlatform,
    home: PathBuf,
}

impl Default for InstallationDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallationDetector {
    pub fn new() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        Self {
            platform: DetectorPlatform::current(),
            home,
        }
    }

    /// Construct a detector for an explicit platform and home directory.
    /// This is useful for portable tests of the other platforms' root layouts.
    pub fn with_platform_and_home(platform: DetectorPlatform, home: PathBuf) -> Self {
        Self { platform, home }
    }

    /// Well-known installation roots, restricted to existing directories and
    /// deduplicated in discovery order.
    pub async fn candidate_roots(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut existing = Vec::new();
        for root in self.candidate_root_paths().await {
            if !seen.insert(root.clone()) {
                continue;
            }
            if tokio::fs::metadata(&root)
                .await
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false)
            {
                existing.push(root);
            }
        }
        existing
    }

    /// Scan all well-known roots, collapsing repeat routes by installation ID.
    pub async fn detect(&self) -> io::Result<Vec<WowInstallation>> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for root in self.candidate_roots().await {
            for installation in self.clients_in(&root).await? {
                if seen.insert(installation.id.clone()) {
                    found.push(installation);
                }
            }
        }
        Ok(found)
    }

    /// Resolve a user-chosen WoW root, client folder, or `Interface`/`AddOns`
    /// subfolder to its client or clients.
    pub async fn from_user_path(&self, path: &Path) -> io::Result<Vec<WowInstallation>> {
        let mut directory = path.clean();
        for _ in 0..3 {
            let name = directory
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if name == "addons" || name == "interface" {
                directory = dirname(&directory);
            }
        }

        if let Some(client) = self.client_at(&directory).await? {
            return Ok(vec![client]);
        }
        self.clients_in(&directory).await
    }

    /// Find validated client folders directly below `root`, sorted by the
    /// client-type declaration order used by Flutter's enum index.
    pub async fn clients_in(&self, root: &Path) -> io::Result<Vec<WowInstallation>> {
        if !tokio::fs::metadata(root)
            .await
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
        {
            return Ok(Vec::new());
        }

        let mut entries = match tokio::fs::read_dir(root).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut result = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            if !entry.file_type().await?.is_dir() {
                continue;
            }
            if let Some(client) = self.client_at(&entry.path()).await? {
                result.push(client);
            }
        }
        result.sort_by_key(|installation| installation.client_type);
        Ok(result)
    }

    async fn client_at(&self, client_path: &Path) -> io::Result<Option<WowInstallation>> {
        let Some(folder_name) = client_path.file_name().map(|name| name.to_string_lossy()) else {
            return Ok(None);
        };
        let Some(client_type) = WowClientType::from_folder_name(&folder_name) else {
            return Ok(None);
        };
        if !self.looks_like_client(client_path).await? {
            return Ok(None);
        }

        let client_path = self.canonical(client_path).await?;
        let root = client_path.parent().unwrap_or_else(|| Path::new(""));
        let product = self.read_flavor_product(&client_path).await;
        let version = self.read_build_version(root, product.as_deref()).await;
        let flavor = Self::flavor_for_version(client_type, version.as_deref());
        let id = self.installation_id(&client_path)?;

        Ok(Some(WowInstallation {
            id,
            label: client_type.label().to_string(),
            client_path: path_string(&client_path),
            client_type,
            flavor,
            game_version: version,
        }))
    }

    /// Resolve symlinks to one physical path, falling back to a normalized
    /// absolute path when the stored route no longer exists.
    async fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        match tokio::fs::canonicalize(path).await {
            Ok(canonical) if self.platform == DetectorPlatform::Windows => {
                Ok(strip_windows_verbatim(canonical))
            }
            Ok(canonical) => Ok(canonical),
            Err(_) => normalize_absolute(path),
        }
    }

    /// Drop stored installations that address the same physical client via
    /// different routes. Preference order: explicit ID, already-canonical
    /// stored path, then first seen. Group order remains first-seen order.
    pub async fn dedupe_by_path(
        &self,
        installations: &[WowInstallation],
        preferred_id: Option<&str>,
    ) -> io::Result<Vec<WowInstallation>> {
        let mut by_canonical: HashMap<String, WowInstallation> = HashMap::new();
        let mut order = Vec::new();

        for installation in installations {
            let canonical = self.canonical(Path::new(&installation.client_path)).await?;
            let mut key = path_string(&canonical);
            if self.platform == DetectorPlatform::Windows {
                key = key.to_lowercase();
            }

            let replace = match by_canonical.get(&key) {
                None => {
                    order.push(key.clone());
                    by_canonical.insert(key.clone(), installation.clone());
                    false
                }
                Some(existing) => {
                    Some(installation.id.as_str()) == preferred_id
                        || (Some(existing.id.as_str()) != preferred_id
                            && self.paths_equal(&installation.client_path, &canonical)?
                            && !self.paths_equal(&existing.client_path, &canonical)?)
                }
            };
            if replace {
                by_canonical.insert(key, installation.clone());
            }
        }

        let mut result = Vec::with_capacity(order.len());
        for key in order {
            if let Some(installation) = by_canonical.remove(&key) {
                result.push(installation);
            }
        }
        Ok(result)
    }

    /// SHA-1 of the normalized absolute client path, lower-cased on Windows.
    pub fn installation_id(&self, client_path: &Path) -> io::Result<String> {
        let normalized = normalize_absolute(client_path)?;
        Ok(self.installation_id_for_normalized(&normalized))
    }

    fn installation_id_for_normalized(&self, normalized: &Path) -> String {
        let mut normalized = path_string(normalized);
        if self.platform == DetectorPlatform::Windows {
            normalized = normalized.to_lowercase();
        }
        format!("{:x}", sha1::Sha1::digest(normalized.as_bytes()))
    }

    fn paths_equal(&self, stored: &str, canonical: &Path) -> io::Result<bool> {
        let stored = normalize_absolute(Path::new(stored))?;
        let canonical = normalize_absolute(canonical)?;
        if self.platform == DetectorPlatform::Windows {
            Ok(path_string(&stored).to_lowercase() == path_string(&canonical).to_lowercase())
        } else {
            Ok(stored == canonical)
        }
    }

    async fn looks_like_client(&self, client_path: &Path) -> io::Result<bool> {
        if tokio::fs::metadata(client_path.join(".flavor.info"))
            .await
            .map(|metadata| metadata.is_file())
            .unwrap_or(false)
            || tokio::fs::metadata(client_path.join("Interface"))
                .await
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false)
            || tokio::fs::metadata(client_path.join("WTF"))
                .await
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false)
        {
            return Ok(true);
        }

        let mut entries = match tokio::fs::read_dir(client_path).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if (name.starts_with("wow") && name.ends_with(".exe"))
                || (name.starts_with("world of warcraft") && name.ends_with(".app"))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `.flavor.info` holds the Battle.net product code on its second
    /// non-empty line. Unreadable metadata simply provides no product.
    async fn read_flavor_product(&self, client_path: &Path) -> Option<String> {
        let content = tokio::fs::read_to_string(client_path.join(".flavor.info"))
            .await
            .ok()?;
        content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .nth(1)
            .map(str::to_string)
    }

    /// Read the product's Version column from the pipe-separated `.build.info`
    /// table at the installation root.
    async fn read_build_version(&self, root: &Path, product: Option<&str>) -> Option<String> {
        let product = product?;
        let content = tokio::fs::read_to_string(root.join(".build.info"))
            .await
            .ok()?;
        let mut lines = content.lines();
        let header: Vec<&str> = lines
            .next()?
            .split('|')
            .map(|column| column.split_once('!').map_or(column, |(prefix, _)| prefix))
            .collect();
        let version_column = header.iter().position(|column| *column == "Version")?;
        let product_column = header.iter().position(|column| *column == "Product")?;

        for line in lines {
            let columns: Vec<&str> = line.split('|').collect();
            if columns.len() <= product_column || columns.len() <= version_column {
                continue;
            }
            if columns.get(product_column).copied() == Some(product) {
                return columns
                    .get(version_column)
                    .map(|version| (*version).to_string());
            }
        }
        None
    }

    fn flavor_for_version(client_type: WowClientType, version: Option<&str>) -> GameFlavor {
        let Some(version) = version else {
            return client_type.default_flavor();
        };
        let mut parts = version.split('.');
        let Some(major) = parts.next().and_then(|part| part.parse::<u32>().ok()) else {
            return client_type.default_flavor();
        };
        let minor = parts
            .next()
            .and_then(|part| part.parse::<u32>().ok())
            .unwrap_or(0);
        GameFlavor::from_version(major, minor)
    }

    async fn candidate_root_paths(&self) -> Vec<PathBuf> {
        match self.platform {
            DetectorPlatform::Windows => {
                let mut roots = Vec::new();
                for drive in ['C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'] {
                    roots.extend([
                        PathBuf::from(format!(r"{drive}:\Program Files (x86)\{WOW_FOLDER}")),
                        PathBuf::from(format!(r"{drive}:\Program Files\{WOW_FOLDER}")),
                        PathBuf::from(format!(r"{drive}:\{WOW_FOLDER}")),
                        PathBuf::from(format!(r"{drive}:\Games\{WOW_FOLDER}")),
                        PathBuf::from(format!(r"{drive}:\Battle.net\{WOW_FOLDER}")),
                    ]);
                }
                roots
            }
            DetectorPlatform::MacOs => vec![
                PathBuf::from("/Applications").join(WOW_FOLDER),
                self.home.join("Applications").join(WOW_FOLDER),
            ],
            DetectorPlatform::Linux => {
                let games = self.home.join("Games");
                let bottles = self.home.join(".local/share/bottles/bottles");
                let flatpak_bottles = self
                    .home
                    .join(".var/app/com.usebottles.bottles/data/bottles/bottles");
                let steam = self.home.join(".local/share/Steam/steamapps/compatdata");
                let legacy_steam = self.home.join(".steam/steam/steamapps/compatdata");

                let mut prefixes = vec![
                    self.home.join(".wine"),
                    games.join("battlenet"),
                    games.join("battle-net"),
                    games.join("world-of-warcraft"),
                ];
                prefixes.extend(Self::subdirs(&games).await);
                prefixes.extend(Self::subdirs(&bottles).await);
                prefixes.extend(Self::subdirs(&flatpak_bottles).await);
                for compatdata in [steam, legacy_steam] {
                    for directory in Self::subdirs(&compatdata).await {
                        prefixes.push(directory.join("pfx"));
                    }
                }

                let mut roots = Vec::new();
                for prefix in prefixes {
                    for wine_path in WINE_PATHS {
                        roots.push(prefix.join(wine_path));
                    }
                }
                roots
            }
        }
    }

    /// Direct child directories, without following directory symlinks. Any
    /// directory-read failure yields no children, matching the Dart helper.
    async fn subdirs(path: &Path) -> Vec<PathBuf> {
        let Ok(mut entries) = tokio::fs::read_dir(path).await else {
            return Vec::new();
        };
        let mut result = Vec::new();
        loop {
            match entries.next_entry().await {
                Ok(Some(entry)) => match entry.file_type().await {
                    Ok(file_type) if file_type.is_dir() => result.push(entry.path()),
                    Ok(_) => {}
                    Err(_) => return Vec::new(),
                },
                Ok(None) => return result,
                Err(_) => return Vec::new(),
            }
        }
    }
}

fn dirname(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => path.to_path_buf(),
    }
}

fn normalize_absolute(path: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(path)?.clean())
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Rust uses verbatim paths for Windows canonicalization; Dart's resolved
/// paths use the ordinary drive/UNC form, which is also what settings stored.
fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    let text = path_string(&path);
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detector(platform: DetectorPlatform, home: &Path) -> InstallationDetector {
        InstallationDetector::with_platform_and_home(platform, home.to_path_buf())
    }

    fn create_client(root: &Path, folder: &str) -> PathBuf {
        let client = root.join(folder);
        std::fs::create_dir_all(client.join("Interface")).unwrap();
        client
    }

    #[cfg(unix)]
    fn stored_installation(id: &str, path: &Path, client_type: WowClientType) -> WowInstallation {
        WowInstallation {
            id: id.to_string(),
            label: client_type.label().to_string(),
            client_path: path_string(path),
            client_type,
            flavor: client_type.default_flavor(),
            game_version: None,
        }
    }

    #[tokio::test]
    async fn windows_roots_cover_c_through_j_and_five_locations() {
        let detector = detector(DetectorPlatform::Windows, Path::new("unused"));
        let roots = detector.candidate_root_paths().await;
        assert_eq!(roots.len(), 8 * 5);

        for drive in ['C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'] {
            for suffix in [
                r"Program Files (x86)\World of Warcraft",
                r"Program Files\World of Warcraft",
                r"World of Warcraft",
                r"Games\World of Warcraft",
                r"Battle.net\World of Warcraft",
            ] {
                let expected = format!(r"{drive}:\{suffix}");
                assert!(
                    roots.iter().any(|root| root.to_string_lossy() == expected),
                    "missing {expected}"
                );
            }
        }
    }

    #[tokio::test]
    async fn mac_roots_cover_system_and_user_applications() {
        let home = Path::new("/Users/test");
        let detector = detector(DetectorPlatform::MacOs, home);
        assert_eq!(
            detector.candidate_root_paths().await,
            vec![
                PathBuf::from("/Applications/World of Warcraft"),
                PathBuf::from("/Users/test/Applications/World of Warcraft"),
            ]
        );
    }

    #[tokio::test]
    async fn linux_roots_cover_wine_games_bottles_and_proton() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let detector = detector(DetectorPlatform::Linux, home);

        let prefixes = vec![
            home.join(".wine"),
            home.join("Games/battlenet"),
            home.join("Games/battle-net"),
            home.join("Games/world-of-warcraft"),
            home.join("Games/lutris"),
            home.join(".local/share/bottles/bottles/prefix"),
            home.join(".var/app/com.usebottles.bottles/data/bottles/bottles/prefix"),
            home.join(".local/share/Steam/steamapps/compatdata/1/pfx"),
            home.join(".steam/steam/steamapps/compatdata/2/pfx"),
        ];
        let mut expected = HashSet::new();
        for prefix in &prefixes {
            for wine_path in WINE_PATHS {
                let root = prefix.join(wine_path);
                std::fs::create_dir_all(&root).unwrap();
                expected.insert(root);
            }
        }
        // Explicit Games prefixes also occur in the Games subdirectory scan;
        // candidate_roots must collapse those duplicates.
        let roots = detector.candidate_roots().await;
        let actual: HashSet<PathBuf> = roots.iter().cloned().collect();
        assert_eq!(actual, expected);
        assert_eq!(roots.len(), expected.len());
    }

    #[tokio::test]
    async fn candidate_roots_filter_missing_paths_and_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let detector = detector(DetectorPlatform::Linux, home);
        let file_root = home.join(".wine").join(WINE_PATHS[0]);
        std::fs::create_dir_all(file_root.parent().unwrap()).unwrap();
        std::fs::write(&file_root, "not a directory").unwrap();

        assert!(detector.candidate_roots().await.is_empty());
    }

    #[test]
    fn installation_ids_match_dart_oracle() {
        // Linux path assertions use installation_id() which calls
        // normalize_absolute() — host-OS-dependent. On Windows, absolute()
        // prepends a drive letter to Unix-style paths, changing the hash.
        #[cfg(unix)]
        {
            let linux = detector(DetectorPlatform::Linux, Path::new("unused"));
            assert_eq!(
                linux.installation_id(Path::new("/wow/_retail_")).unwrap(),
                "7dff35f83957b81eadf40061daf910e48c61c990"
            );
            assert_eq!(
                linux
                    .installation_id(Path::new("/wow/../wow/_classic_era_"))
                    .unwrap(),
                "8dbcd52d125b8e7c23cf404bf0af9d4a21033dd8"
            );
        }

        // Windows paths use installation_id_for_normalized() directly,
        // bypassing host-OS-dependent normalize_absolute().
        let windows = detector(DetectorPlatform::Windows, Path::new("unused"));
        assert_eq!(
            windows.installation_id_for_normalized(Path::new(r"C:\Wow\_Retail_")),
            "636f2fa17e10abcab85dd38583a03e27bac443d5"
        );
    }

    #[tokio::test]
    async fn client_validation_markers_and_type_sorting() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(WOW_FOLDER);
        let detector = detector(DetectorPlatform::Linux, temp.path());

        let _ = create_client(&root, "_retail_");
        let ptr = root.join("_ptr_");
        std::fs::create_dir_all(ptr.join("WTF")).unwrap();
        let xptr = root.join("_xptr_");
        std::fs::create_dir_all(&xptr).unwrap();
        std::fs::write(xptr.join(".flavor.info"), "").unwrap();
        let beta = root.join("_beta_");
        std::fs::create_dir_all(&beta).unwrap();
        std::fs::write(beta.join("WoW.EXE"), "").unwrap();
        std::fs::create_dir_all(root.join("_classic_/World of Warcraft.app")).unwrap();

        // A known folder name alone is insufficient; an unknown folder is
        // rejected even when it contains Interface.
        std::fs::create_dir_all(root.join("_classic_era_")).unwrap();
        std::fs::create_dir_all(root.join("unknown/Interface")).unwrap();

        let found = detector.clients_in(&root).await.unwrap();
        let types: Vec<WowClientType> = found.iter().map(|install| install.client_type).collect();
        assert_eq!(
            types,
            vec![
                WowClientType::Retail,
                WowClientType::Ptr,
                WowClientType::Xptr,
                WowClientType::Beta,
                WowClientType::Classic,
            ]
        );
        assert_eq!(found.last().unwrap().flavor, GameFlavor::Mists);
    }

    #[tokio::test]
    async fn build_info_supplies_version_and_flavor_with_default_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(WOW_FOLDER);
        let detector = detector(DetectorPlatform::Linux, temp.path());

        let forever = create_client(&root, "_forever_");
        std::fs::write(
            forever.join(".flavor.info"),
            "\nWorld of Warcraft\n  wow_forever  \n",
        )
        .unwrap();
        std::fs::write(
            root.join(".build.info"),
            "Product!x|Version!y|Ignored\n\
             wow_retail|11.2.0.1|x\n\
             wow_forever|1.60.0.12345|x\n",
        )
        .unwrap();

        let installation = detector.client_at(&forever).await.unwrap().unwrap();
        assert_eq!(installation.client_type, WowClientType::Forever);
        assert_eq!(installation.flavor, GameFlavor::Forever);
        assert_eq!(installation.game_version.as_deref(), Some("1.60.0.12345"));
        assert_eq!(installation.label, "Forever");

        let retail = create_client(&root, "_retail_");
        std::fs::write(retail.join(".flavor.info"), "WoW\nwow_retail\n").unwrap();
        let installation = detector.client_at(&retail).await.unwrap().unwrap();
        assert_eq!(installation.game_version.as_deref(), Some("11.2.0.1"));
        assert_eq!(installation.flavor, GameFlavor::Retail);

        let classic = root.join("_classic_");
        std::fs::create_dir_all(classic.join("WTF")).unwrap();
        let installation = detector.client_at(&classic).await.unwrap().unwrap();
        assert_eq!(installation.game_version, None);
        assert_eq!(installation.flavor, GameFlavor::Mists);
    }

    #[test]
    fn version_parsing_maps_major_minor_and_falls_back() {
        assert_eq!(
            InstallationDetector::flavor_for_version(WowClientType::Retail, Some("1.60.0.12345")),
            GameFlavor::Forever
        );
        assert_eq!(
            InstallationDetector::flavor_for_version(WowClientType::Retail, Some("1.15.0.1")),
            GameFlavor::Vanilla
        );
        assert_eq!(
            InstallationDetector::flavor_for_version(WowClientType::Classic, Some("2.invalid")),
            GameFlavor::Tbc
        );
        assert_eq!(
            InstallationDetector::flavor_for_version(WowClientType::Classic, Some("invalid")),
            GameFlavor::Mists
        );
        assert_eq!(
            InstallationDetector::flavor_for_version(WowClientType::Classic, None),
            GameFlavor::Mists
        );
    }

    #[tokio::test]
    async fn user_path_accepts_root_client_interface_and_addons() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(WOW_FOLDER);
        let retail = create_client(&root, "_retail_");
        let forever = create_client(&root, "_forever_");
        let interface = retail.join("Interface");
        let addons = interface.join("AddOns");
        std::fs::create_dir_all(&addons).unwrap();
        let detector = detector(DetectorPlatform::Linux, temp.path());

        for path in [&retail, &interface, &addons] {
            let found = detector.from_user_path(path).await.unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].client_type, WowClientType::Retail);
        }
        let found = detector.from_user_path(&forever).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].client_type, WowClientType::Forever);
        assert_eq!(found[0].flavor, GameFlavor::Forever);

        let found = detector.from_user_path(&root).await.unwrap();
        let types: Vec<WowClientType> = found.iter().map(|install| install.client_type).collect();
        assert_eq!(types, [WowClientType::Retail, WowClientType::Forever]);
        assert!(
            detector
                .from_user_path(&temp.path().join("missing"))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_routes_resolve_to_the_same_installation() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        let client = create_client(&real.join(WOW_FOLDER), "_forever_");
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let detector = detector(DetectorPlatform::Linux, temp.path());

        let direct = detector.from_user_path(&client).await.unwrap();
        let via_link = detector
            .from_user_path(&link.join(WOW_FOLDER).join("_forever_"))
            .await
            .unwrap();
        assert_eq!(direct.len(), 1);
        assert_eq!(via_link.len(), 1);
        assert_eq!(direct[0].id, via_link[0].id);
        assert_eq!(direct[0].client_path, via_link[0].client_path);
        assert_eq!(
            direct[0].client_path,
            path_string(&std::fs::canonicalize(client).unwrap())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dedupe_prefers_id_then_canonical_path_then_first_seen() {
        let temp = tempfile::tempdir().unwrap();
        // macOS symlinks /var -> /private/var and /tmp -> /private/tmp.
        // Canonicalize the temp root so stored paths match canonical paths.
        let temp_root = std::fs::canonicalize(temp.path()).unwrap();
        let real = temp_root.join("real");
        let client = create_client(&real.join(WOW_FOLDER), "_retail_");
        let link = temp_root.join("link");
        let link2 = temp_root.join("link2");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        std::os::unix::fs::symlink(&real, &link2).unwrap();
        let linked = link.join(WOW_FOLDER).join("_retail_");
        let linked2 = link2.join(WOW_FOLDER).join("_retail_");
        let other = create_client(&temp_root.join("elsewhere"), "_classic_era_");
        let detector = detector(DetectorPlatform::Linux, &temp_root);

        let direct_entry = stored_installation("a", &client, WowClientType::Retail);
        let linked_entry = stored_installation("b", &linked, WowClientType::Retail);
        let other_entry = stored_installation("c", &other, WowClientType::ClassicEra);

        let kept = detector
            .dedupe_by_path(
                &[
                    direct_entry.clone(),
                    linked_entry.clone(),
                    other_entry.clone(),
                ],
                Some("b"),
            )
            .await
            .unwrap();
        let ids: Vec<&str> = kept.iter().map(|install| install.id.as_str()).collect();
        assert_eq!(ids, ["b", "c"]);

        let kept = detector
            .dedupe_by_path(&[linked_entry.clone(), direct_entry, other_entry], None)
            .await
            .unwrap();
        let ids: Vec<&str> = kept.iter().map(|install| install.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
        assert_eq!(kept[0].client_path, path_string(&client));

        let kept = detector
            .dedupe_by_path(
                &[
                    linked_entry,
                    stored_installation("a", &linked2, WowClientType::Retail),
                ],
                None,
            )
            .await
            .unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "b");
    }

    #[tokio::test]
    async fn detect_finds_sorted_clients_in_steam_proton_prefix() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(
            ".local/share/Steam/steamapps/compatdata/123/pfx/drive_c/Program Files (x86)/World of Warcraft",
        );
        let _ = create_client(&root, "_anniversary_");
        let _ = create_client(&root, "_retail_");
        let _ = create_client(&root, "_classic_era_");
        let detector = detector(DetectorPlatform::Linux, temp.path());

        let found = detector.detect().await.unwrap();
        let types: Vec<WowClientType> = found.iter().map(|install| install.client_type).collect();
        let flavors: Vec<GameFlavor> = found.iter().map(|install| install.flavor).collect();
        assert_eq!(
            types,
            [
                WowClientType::Retail,
                WowClientType::ClassicEra,
                WowClientType::Anniversary,
            ]
        );
        assert_eq!(
            flavors,
            [GameFlavor::Retail, GameFlavor::Vanilla, GameFlavor::Tbc]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn detect_collapses_symlinked_steam_routes() {
        let temp = tempfile::tempdir().unwrap();
        let steam = temp.path().join(".local/share/Steam");
        let client = create_client(
            &steam.join("steamapps/compatdata/123/pfx/drive_c/Program Files/World of Warcraft"),
            "_retail_",
        );
        std::fs::create_dir_all(temp.path().join(".steam")).unwrap();
        std::os::unix::fs::symlink(&steam, temp.path().join(".steam/steam")).unwrap();
        let detector = detector(DetectorPlatform::Linux, temp.path());

        let found = detector.detect().await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].client_path,
            path_string(&std::fs::canonicalize(client).unwrap())
        );
    }
}
