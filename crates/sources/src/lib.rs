//! Addon provider clients for WoW Butler.
//!
//! Depends only on [`wow-butler-core`] plus HTTP/async crates. Never writes to
//! AddOns/WTF, never touches backups or storage, and has no UI dependencies.

pub mod addon_source;
pub mod api_client;
mod cache;
mod credentials;
pub mod curseforge_source;
pub mod description;
pub mod github_source;
pub mod source_registry;
pub mod tukui_source;
pub mod wago_source;
pub mod wowinterface_source;
pub mod wowup_source;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub use addon_source::{AddonMatch, AddonSource, DownloadRequest, SourceError, SourceResult};
pub use api_client::{ApiClient, ApiError, USER_AGENT};
pub use source_registry::{SharedSource, SourceRegistry, SourceRegistryError};
