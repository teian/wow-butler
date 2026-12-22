//! Pure domain models, game formats, fingerprints and helpers for WoW Butler.
//!
//! This crate is intentionally headless: no network, no async runtime, no
//! GPUI and no platform APIs. Everything here is unit- and integration-testable
//! without a display.

pub mod archive;
pub mod datetime;
pub mod fingerprint;
pub mod format;
pub mod limiter;
pub mod models;
pub mod strings;
pub mod sync;
pub mod toc;
pub mod util;
