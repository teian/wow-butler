# Parity checklist — Flutter → Rust/GPUI

This document tracks behavioral parity between the Flutter reference app and
the Rust/GPUI rewrite (`openspec/changes/migrate-to-rust-gpui`). The Flutter
implementation remains the behavioral oracle until every row is verified.
**Flutter sources are removed only after every capability below is checked**
(tasks 8.9/8.10).

Legend: [x] verified · [~] partial / spike done · [ ] not started ·
"auto" = automated test · "manual" = on-platform manual check.

Last updated: 2026-12-22 (tasks 1.4, 7.11–7.16, 8.1–8.7 completed).

## Milestone 0 — bootstrap & feasibility spike results

Recorded 2026-12-22 on the dev machine (Fedora 45 KDE Plasma, Wayland,
NVIDIA). Toolchain: Rust 1.100.0 (pinned via `rust-toolchain.toml`/`mise.toml`),
`gpui-kit 1.1.0` → `gpui 0.3.0`, `gpui-component 1.1.0`.

| Spike item | Result | Evidence |
| --- | --- | --- |
| Cargo workspace, one-way crates | [x] | `cargo tree` shows core←sources←services←app; no GPUI outside `app` |
| GPUI/gpui-kit compile + link (Linux) | [x] | `cargo build -p wow-butler-app` succeeds |
| App opens a window (Linux/Wayland) | [x] | runs on KDE Wayland without crashing |
| Frameless window + custom 40px title bar | [x] | screenshot: icon, title, subtitle, theme toggle, min/max/close |
| Window geometry 1260x800, min 1040x640, centered | [x] | `WindowOptions` + screenshot (centered on monitor) |
| Light/dark token theming | [x] | both themes screenshotted; unit tests on token values |
| Bundled Noto fonts + app icons | [x] | `text_system().add_fonts` + `Image::from_bytes`; text/icons render |
| tokio multi-thread → GPUI entity updates | [x] | background progress reached the foreground; UI stayed responsive |
| Data dir matches path_provider (Linux) | [x] | unit test vs real `~/.local/share/de.fgehann.wow_butler/data` |
| Window drag / min / max / close actions | [~] | wired to `start_window_move`/`minimize_window`/`zoom_window`/`remove_window`; interactive click-through still to confirm manually |
| Windows + macOS compile | [~] | CI workflow created (task 8.5); needs first CI run on native runners |
| System tray (Linux ksni/dbus, Win/mac tray-icon) | [x] | task 1.4 — `crates/app/src/tray.rs`; close interception via `on_window_should_close` |
| Native file dialogs without GTK (rfd portal) | [x] | task 1.5 — `crates/app/src/platform.rs`; `pick_folder`/`pick_zip_file`/`open_url`/`open_folder` |

### Known limitations / platform notes (milestone 0)

- **Wayland focus:** GPUI windows are created and render, but KWin may not
  raise them above already-focused windows (focus-stealing prevention). This
  is a window-manager stacking behavior, not a rendering defect.
- **Frameless controls:** drag uses `Window::start_window_move()` on
  mouse-down (reliable on Wayland/X11). Native `window_control_area` hitboxes
  primarily benefit Windows DWM; per-platform feel to be confirmed manually.
- **App tests on headless CI:** current app tests are headless logic tests
  (200+ passing across all crates). Display-bound UI tests will need
  Xvfb/a display (open question).
- **macOS/Windows app ids** for the data dir are recorded in
  `crates/app/src/paths.rs` and must be re-confirmed on those platforms.
- **Tray hide/show:** uses `minimize_window()`/`activate_window()` as the
  hide/show mechanism (GPUI 0.3 does not expose a true window hide API).
  This is a prototype-level approximation of Flutter's `window_manager.hide()`.

## Capability parity

Each capability lists the Rust work, the automated tests, and the manual
verification required before it counts as at parity.

### application-architecture
- [x] Cargo workspace + crate boundaries — auto: `cargo tree` boundary check (task 1.1/1.2)
- [x] Off-UI-thread execution bridge — auto: task 1.6 spike
- [x] Typed errors + activity reporting — auto: tasks 2.9, 7.4
- [~] Behavioral parity gate (this document) — continuous; manual verification pending (task 7.17)

### settings-persistence
- [x] serde models round-trip Flutter JSON — auto: task 2.1 + data-compat fixtures
- [x] Atomic/serialized storage writes, corrupt recovery — auto: task 2.10
- [x] Data-directory compatibility — auto: task 1.7 (Linux done); manual: macOS/Windows
- [x] Settings UI cards — auto+manual: task 7.11 (`crates/app/src/settings.rs`)

### game-installations
- [x] Detection roots (Win/macOS/Linux/Wine/Lutris/Bottles/Proton) — auto: task 3.1/3.2
- [x] Client validation, `.flavor.info`/`.build.info`, flavor derivation — auto: task 3.2
- [x] Stable SHA-1 installation ids + symlink dedupe — auto: task 3.2
- [x] User-selected paths, add/remove/refresh — auto+manual: task 3.3/3.4, 7.11

### addon-identification
- [x] TOC parsing + `TocSelector` — auto: task 2.3
- [x] Murmur2 + folder fingerprints (CurseForge/MD5) — auto: task 2.4
- [x] Folder scanner — auto: task 5.1
- [x] Sync reconciliation, matching, alternatives/relink — auto: tasks 5.2/5.3
- [x] Local/module/external classification — auto: task 5.2 + `external_addons` (task 2.8)

### addon-sources
- [x] Shared HTTP client (30s timeout, German errors, streaming) — auto: task 4.1
- [x] Source registry/priority/availability — auto: task 4.2
- [x] CurseForge — auto: task 4.3
- [x] Wago — auto: task 4.4
- [x] WowUp Hub — auto: task 4.5
- [x] TukUI — auto: task 4.6
- [x] WoWInterface — auto: task 4.7
- [x] GitHub — auto: task 4.8
- [x] Description conversion — auto: task 4.9
- [x] Recorded fixtures + request assertions — auto: task 4.10

### addon-management
- [x] Safe extraction/staging/layout normalization — auto: task 2.5
- [x] Update checking/planning — auto: tasks 5.4/5.5
- [x] Prepare/stage/apply + dependencies — auto: task 5.6
- [x] Parallel queue + limiter + pre-update WTF backup — auto: task 5.7
- [x] Uninstall/preferences/batch — auto+manual: task 5.11, 7.5

### addon-discovery
- [~] Multi-source parallel search + interleave + debounce — auto: task 7.7 pure/mock-source tests; manual parity: task 7.17
- [x] Categories — auto: task 2.8
- [~] Discover + remote/installed detail pages — auto: tasks 7.6/7.7/7.8 tests and isolated renders; manual parity: task 7.17

### website-install
- [x] Website-only detection/messaging — auto: task 5.3 + `website_only` tests
- [x] Browser download watcher — auto: task 5.8
- [~] Website-install dialog + loose archive install — auto: tasks 5.9/5.10 services and 7.9 adapter tests/end-to-end fixtures; manual parity: task 7.17

### backups
- [x] ZIP create/layout/manifest — auto: task 6.1
- [x] Change detection + retention — auto: task 6.2
- [x] ZIP restore + pre-restore snapshot — auto: task 6.3 + 7.10 E2E
- [x] Git backup repo/commits — auto: task 6.4 (local remotes; skip if git absent) + 7.10 E2E
- [x] Git history/restore/manifest reinstall — auto: task 6.5 + 7.10 E2E
- [x] Backup controller + page — auto+manual: tasks 6.6, 7.10 (E2E on Xvfb fixture)

### desktop-shell
- [x] Main window + custom title bar — manual: task 1.3 (screenshot)
- [~] Navigation/sidebar/status bar/queue — auto: task 7.3 presentation tests and isolated shell/queue render smoke; manual interaction and page-by-page parity: task 7.17
- [~] Activity log + toasts + Protokoll dialog — auto: task 7.4 model tests and isolated error-toast/dialog smoke; manual parity: task 7.17
- [~] My Addons page — auto: task 7.5 model tests and isolated page render; manual interaction and parity: task 7.17
- [~] Addon detail page — auto: task 7.6 model/media tests; manual interaction and parity: task 7.17
- [~] Discover page — auto: task 7.7 pure/mock-source tests and isolated loading/empty/result renders; manual interaction and parity: task 7.17
- [~] Remote detail page — auto: task 7.8 cache/action tests and isolated detail/loading/error/media renders; manual interaction and parity: task 7.17
- [~] Website-install dialog — auto: task 7.9 adapter tests and manual/watched end-to-end fixtures; manual parity: task 7.17
- [x] Settings page — auto+manual: task 7.11 (`crates/app/src/settings.rs`)
- [x] Onboarding flow — auto+manual: task 7.12 (`crates/app/src/onboarding.rs`)
- [x] System tray + close-to-tray — auto+manual: tasks 1.4, 7.13 (`crates/app/src/tray.rs`)
- [x] Background scheduler — auto: task 6.7 (time-injected) + 7.15 (wired into app lifecycle)
- [x] Native dialogs + external links — auto+manual: tasks 1.5, 7.14 (`crates/app/src/platform.rs`)
- [x] Theme tokens + German formatting — auto: task 2.8/2.9 + manual: 7.2

### build-packaging
- [x] Cargo build + pinned toolchain + `Cargo.lock` — auto: task 1.1
- [x] just-based tasks (`check`/`test`/`run`/`package` dispatch) — auto: task 1.1
- [x] Linux packaging (deb/rpm/Arch/tar.gz) — auto+manual: task 8.1 (tested on Fedora: `tool/package-linux.sh` + `packaging/linux/nfpm.yaml`)
- [x] Windows MSI (shared UpgradeCode) + portable zip — manual: task 8.2 (`tool/package-windows.ps1` + `packaging/windows/nfpm.yaml`; needs Windows testing)
- [x] macOS DMG/zip — manual: task 8.3 (`tool/package-macos.sh` + `packaging/macos/bundle.sh`; needs macOS testing)
- [x] Version from workspace SemVer — auto: task 8.4 (tested: reads from `Cargo.toml` `[workspace.package]`)
- [x] Release CI matrix — auto: task 8.5 (`.github/workflows/desktop.yml` rewritten for Rust/Cargo/just)
- [ ] Remove Flutter after parity — manual: task 8.10 (requires tasks 7.17/8.8/8.9 sign-off)

## Manual verification required (tasks 7.17, 8.8, 8.9)

The following require running both Flutter and Rust apps side by side:

1. **Page-by-page visual comparison** (task 7.17): Run both apps with
   `WOW_BUTLER_START_VIEW=<view>` and compare light/dark, empty/loading/error
   states for each page: My Addons, Addon Detail, Discover, Remote Detail,
   Backups, Settings, Onboarding, website dialog, tray behavior.

2. **Upgrade testing** (task 8.8): Install Rust packages over existing Flutter
   installations on each platform; verify settings/addons/backups/Git history
   are preserved.

3. **Parity sign-off** (task 8.9): Check every row in this document; only then
   proceed to Flutter removal (task 8.10).

## Open questions (from design.md) — status

- [x] Compatible GPUI/gpui-kit versions → `gpui-kit 1.1.0` / `gpui 0.3.0` (pinned).
- [~] Frameless drag/controls + tray feel on each platform — implemented (tasks 1.4/7.13); manual feel check pending.
- [x] Linux tray (ksni) and dialog (rfd portal) choice — resolved (tasks 1.4/1.5).
- [ ] Exact path_provider dirs on Windows/macOS — recorded in `paths.rs`; confirm on-platform.
- [~] GPUI renderer on NVIDIA + CI headless/software rendering — verified on dev machine; CI runners pending.
- [ ] Icon set replacing Material icons; compact-number formatting vs Dart `intl` — Lucide icons via gpui-kit; formatting ported (task 2.8); visual comparison pending (task 7.17).
- [~] CI runners for the GPUI graphics stack — workflow created (task 8.5); first run pending.
- [ ] Evidence required to close this checklist before Flutter removal — see "Manual verification required" above (task 8.9).
