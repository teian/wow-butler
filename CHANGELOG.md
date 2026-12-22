# Changelog

All notable changes to WoW Butler are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.0.0] - 2026-12-22

### ⚠️ Breaking Changes

- **Complete rewrite from Flutter/Dart to Rust/GPUI.** The entire application
  has been ported from Flutter to a native Rust executable built on GPUI
  (Zed's GPU-accelerated UI framework) and the gpui-kit component toolkit.
  All features, data formats, and user workflows are preserved.

- **App ID changed from `de.fgehann.wow_butler` to `wow-butler`.**
  The data directory moves from `~/.local/share/de.fgehann.wow_butler/data/`
  to `~/.local/share/wow-butler/data/` on Linux (platform equivalents on
  macOS/Windows). **Existing users must manually migrate their data:**
  ```bash
  mv ~/.local/share/de.fgehann.wow_butler ~/.local/share/wow-butler
  ```

- **Windows installer changed from Inno Setup (`setup.exe`) to MSI.**
  The Inno Setup installer has been replaced by an nFPM-built MSI package.
  Users who previously installed via Inno Setup must uninstall it first,
  then install the MSI. User data is not affected. The MSI uses the same
  UpgradeCode as the old WiX MSI for in-place upgrades of existing MSI installs.

- **Linux runtime dependencies changed.** GTK 3 is no longer required.
  The app now depends on GPUI's graphics/windowing libraries (X11/Wayland,
  OpenGL/Vulkan). `git` and `xdg-desktop-portal` are recommended.

### Added

- **Native Rust architecture** with a Cargo workspace of four crates:
  - `wow-butler-core` — domain models, TOC parsing, fingerprints, archive handling
  - `wow-butler-sources` — CurseForge, Wago, WowUp Hub, TukUI, WoWInterface, GitHub clients
  - `wow-butler-services` — installation detection, addon sync/install/update, backups, scheduler
  - `wow-butler-app` — GPUI desktop application and `wow_butler` binary

- **System tray integration** on all platforms:
  - Linux: `ksni`/D-Bus StatusNotifierItem with host detection
  - Windows/macOS: `tray-icon`/`muda`
  - Close-to-tray: window hides instead of quitting when enabled
  - Tray menu: "WoW Butler öffnen", "Updates prüfen", "Beenden"

- **Settings page** with five configuration cards:
  - WoW-Installationen: scan, add via folder picker, remove
  - Updates: auto-update, check-on-start, intervals, parallel downloads, default channel
  - Quellen: API keys, source enable/priority, downloadable fallback, downloads directory
  - Backup: ZIP and Git backup configuration
  - System: theme, minimize-to-tray, data folder, restart onboarding

- **Onboarding flow**: 2-step setup with automatic installation detection
  and source selection

- **Background scheduler**: periodic update checks and scheduled ZIP/Git backups,
  running even when the window is hidden in the tray

- **Cross-platform packaging** via `just` + nFPM:
  - Linux: deb, rpm, Arch (pkg.tar.zst), portable tar.gz
  - Windows: MSI (shared UpgradeCode), portable zip
  - macOS: .app bundle, DMG, zip
  - SHA-256 checksums for all artifacts

- **GitHub Actions CI** for Rust/Cargo with native Linux/Windows/macOS runners,
  Cargo caching, and automated release publishing on `v*` tags

- **295 automated tests** across all crates covering models, sources, services,
  and UI logic

### Changed

- **UI framework**: Flutter → GPUI/gpui-kit. Visual design tokens (slate
  light/dark themes, Noto fonts, accent colors) are preserved.
- **File dialogs**: `file_picker` → `rfd` with XDG desktop portal (no GTK dependency)
- **HTTP client**: Dart `http` → `reqwest` with rustls
- **Version source**: `pubspec.yaml` → `Cargo.toml` `[workspace.package]`
- **Build system**: `flutter build` → `cargo build` + `just` task runner
- **Tool pins**: `mise.toml` now pins Rust, just, and nFPM (Flutter removed)

### Removed

- Flutter/Dart SDK dependency
- GTK 3 runtime dependency on Linux
- Inno Setup installer for Windows
- WiX Toolset dependency for Windows
- All Flutter/Dart source files (`lib/`, `test/`, platform runners)

### Fixed

- N/A (initial Rust release)

## [1.4.1] - 2026-11-XX

Last Flutter-based release. See git history for details.

[2.0.0]: https://github.com/teian/wow-butler/compare/v1.4.1...v2.0.0
[1.4.1]: https://github.com/teian/wow-butler/releases/tag/v1.4.1
