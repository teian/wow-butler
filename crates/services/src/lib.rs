//! Stateful services for WoW Butler.
//!
//! Installation detection, the addon folder scanner, the addon
//! sync/match/install/update service, JSON storage, the download watcher and
//! the ZIP/Git backup services. Depends on [`wow-butler-core`] and
//! [`wow-butler-sources`] plus the I/O crates it uses; no GPUI, windows, tray
//! or UI state.

pub mod installation_detector;
pub mod storage;

pub use installation_detector::{DetectorPlatform, InstallationDetector};
pub use storage::{Storage, StorageError};
