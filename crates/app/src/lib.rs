//! WoW Butler desktop application (GPUI/gpui-kit UI) and composition root.
//!
//! Only this crate depends on GPUI/gpui-kit. `gpui-kit` is the umbrella crate
//! that re-exports the matching `gpui` at its root, so `use gpui_kit::*` is the
//! GPUI API. The `extern crate ... as gpui` alias lets GPUI's derive macros
//! (which spell paths as `gpui::...`) resolve through the facade.

extern crate gpui_kit as gpui;

pub mod activity;
pub mod addon_detail;
pub mod addon_media;
mod app;
mod backups;
pub mod design;
mod discover;
pub mod my_addons;
pub mod onboarding;
pub mod paths;
pub mod platform;
mod remote;
mod remote_detail;
pub mod runtime;
pub mod settings;
pub mod shell;
mod theme;
pub mod tray;
mod website_install_dialog;

pub use app::run;
