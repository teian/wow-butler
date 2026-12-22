//! Stateful services for WoW Butler.
//!
//! Installation detection, the addon folder scanner, the addon
//! sync/match/install/update service, JSON storage, the download watcher and
//! the ZIP/Git backup services. Depends on [`wow-butler-core`] and
//! [`wow-butler-sources`] plus the I/O crates it uses; no GPUI, windows, tray
//! or UI state.

pub mod storage;

pub use storage::{Storage, StorageError};
