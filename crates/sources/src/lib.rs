//! Addon provider clients for WoW Butler.
//!
//! Depends only on [`wow-butler-core`] plus HTTP/async crates. Never writes to
//! AddOns/WTF, never touches backups or storage, and has no UI dependencies.

pub mod api_client;

pub use api_client::{ApiClient, ApiError, USER_AGENT};
