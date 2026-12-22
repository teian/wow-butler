//! WoW client discovery — ported from `lib/services/installation_detector.dart`.
//!
//! The detector owns filesystem orchestration in the services crate. Platform
//! and home-directory injection keep the platform-specific root layouts
//! testable on every host without changing the production defaults.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

#[cfg(test)]
mod tests {
    use super::*;

    fn detector(platform: DetectorPlatform, home: &Path) -> InstallationDetector {
        InstallationDetector::with_platform_and_home(platform, home.to_path_buf())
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
}
