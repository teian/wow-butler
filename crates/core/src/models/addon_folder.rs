//! Addon folder model — ported from `lib/core/models/addon_folder.dart`.
//!
//! This is a scanner result type (not persisted to JSON), produced when
//! scanning `Interface/AddOns`.

use std::path::PathBuf;

use crate::fingerprint::FolderFingerprint;
use crate::toc::TocFile;

/// A top-level folder in `Interface/AddOns` as found on disk.
#[derive(Clone, Debug)]
pub struct AddonFolder {
    pub name: String,
    pub path: PathBuf,
    /// The TOC the game would load for the installation's flavor. `None` means
    /// the folder is not loadable by this client (or not an addon at all).
    pub toc: Option<TocFile>,
    /// `None` when the folder has no TOC at all.
    pub fingerprint: Option<FolderFingerprint>,
    /// Whether the folder has a TOC for any game flavor.
    pub has_any_toc: bool,
}

impl AddonFolder {
    pub fn has_toc(&self) -> bool {
        self.toc.is_some()
    }
}
