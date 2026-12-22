# Parity checklist — Flutter → Rust/GPUI

This document tracks behavioral parity between the Flutter reference app and
the Rust/GPUI rewrite (`openspec/changes/migrate-to-rust-gpui`). The Flutter
implementation remains the behavioral oracle until every row is verified.
**Flutter sources are removed only after every capability below is checked**
(tasks 8.9/8.10).

Legend: [x] verified · [~] partial / spike done · [ ] not started ·
"auto" = automated test · "manual" = on-platform manual check.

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
| Windows + macOS compile | [ ] | deferred to native CI runners (task 8.5); cross-check from Linux not reliable (C deps/SDK) |
| System tray (Linux ksni/zbus, Win/mac tray-icon) | [ ] | task 1.4 |
| Native file dialogs without GTK (rfd portal) | [ ] | task 1.5 |

### Known limitations / platform notes (milestone 0)

- **Wayland focus:** GPUI windows are created and render, but KWin may not
  raise them above already-focused windows (focus-stealing prevention). This
  is a window-manager stacking behavior, not a rendering defect.
- **Frameless controls:** drag uses `Window::start_window_move()` on
  mouse-down (reliable on Wayland/X11). Native `window_control_area` hitboxes
  primarily benefit Windows DWM; per-platform feel to be confirmed manually.
- **App tests on headless CI:** current app tests are headless logic tests.
  Display-bound UI tests will need Xvfb/a display (open question).
- **macOS/Windows app ids** for the data dir are recorded in
  `crates/app/src/paths.rs` and must be re-confirmed on those platforms.

## Capability parity

Each capability lists the Rust work, the automated tests, and the manual
verification required before it counts as at parity.

### application-architecture
- [~] Cargo workspace + crate boundaries — auto: `cargo tree` boundary check (task 1.1/1.2)
- [x] Off-UI-thread execution bridge — auto: task 1.6 spike
- [ ] Typed errors + activity reporting — milestone 1/4
- [ ] Behavioral parity gate (this document) — continuous

### settings-persistence
- [ ] serde models round-trip Flutter JSON — auto: task 2.1 + data-compat fixtures
- [ ] Atomic/serialized storage writes, corrupt recovery — auto: task 2.10 (port `storage_test`)
- [ ] Data-directory compatibility — auto: task 1.7 (Linux done); manual: macOS/Windows
- [ ] Settings UI cards — manual: task 7.11

### game-installations
- [ ] Detection roots (Win/macOS/Linux/Wine/Lutris/Bottles/Proton) — auto: task 3.1/3.2 (port `installation_detector_test`)
- [ ] Client validation, `.flavor.info`/`.build.info`, flavor derivation — auto: task 3.2
- [ ] Stable SHA-1 installation ids + symlink dedupe — auto: task 3.2
- [ ] User-selected paths, add/remove/refresh — auto+manual: task 3.3/3.4, 7.11

### addon-identification
- [ ] TOC parsing + `TocSelector` — auto: task 2.3 (port `toc_test`)
- [ ] Murmur2 + folder fingerprints (CurseForge/MD5) — auto: task 2.4 (port `fingerprint_test`)
- [ ] Folder scanner — auto: task 5.1
- [ ] Sync reconciliation, matching, alternatives/relink — auto: tasks 5.2/5.3 (port `source_matching`/`source_fallback`/`website_only`)
- [ ] Local/module/external classification — auto: task 5.2 + `external_addons` (task 2.8)

### addon-sources
- [ ] Shared HTTP client (30s timeout, German errors, streaming) — auto: task 4.1
- [ ] Source registry/priority/availability — auto: task 4.2
- [ ] CurseForge — auto: task 4.3 (port `curseforge_source_test`/`curseforge_download_test`)
- [ ] Wago — auto: task 4.4
- [ ] WowUp Hub — auto: task 4.5
- [ ] TukUI — auto: task 4.6
- [ ] WoWInterface — auto: task 4.7 (port `wowinterface_source_test`)
- [ ] GitHub — auto: task 4.8 (port `github_source_test`)
- [ ] Description conversion — auto: task 4.9 (port `description_test`)
- [ ] Recorded fixtures + request assertions — auto: task 4.10

### addon-management
- [ ] Safe extraction/staging/layout normalization — auto: task 2.5 (port `addon_service_test` archive cases)
- [ ] Update checking/planning — auto: tasks 5.4/5.5
- [ ] Prepare/stage/apply + dependencies — auto: task 5.6
- [ ] Parallel queue + limiter + pre-update WTF backup — auto: task 5.7 (port `parallel_install_test`)
- [ ] Uninstall/preferences/batch — auto+manual: task 5.11, 7.5

### addon-discovery
- [~] Multi-source parallel search + interleave + debounce — auto: task 7.7 pure/mock-source tests; manual parity: task 7.17
- [ ] Categories — auto: task 2.8 (port `addon_category_test`)
- [~] Discover + remote/installed detail pages — auto: tasks 7.6/7.7/7.8 tests and isolated renders; manual parity: task 7.17

### website-install
- [ ] Website-only detection/messaging — auto: task 5.3 + `website_only` tests
- [ ] Browser download watcher — auto: task 5.8 (port `DownloadWatcher` tests)
- [~] Website-install dialog + loose archive install — auto: tasks 5.9/5.10 services and 7.9 adapter tests/end-to-end fixtures; manual parity: task 7.17

### backups
- [x] ZIP create/layout/manifest — auto: task 6.1 (port `zip_backup_test`)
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
- [ ] System tray + close-to-tray — manual: tasks 1.4, 7.13
- [ ] Background scheduler — auto: task 6.7 (time-injected)
- [ ] Native dialogs + external links — manual: tasks 1.5, 7.14
- [ ] Theme tokens + German formatting — auto: task 2.8/2.9 + manual: 7.2

Task 7.3 notes:
- `AppServices` owns one shared controller per installation for UI, backups and
  scheduler; the root refreshes its state snapshot from that composition root on
  every render instead of maintaining a divergent settings copy.
- Queue rows intentionally show **current → target** because the desktop-shell
  spec requires both versions. Flutter 1.4.1 renders only the target; this is a
  spec-led divergence to revisit during the final parity review (task 7.17).
- GPUI `test-support` interaction tests remain task 7.16. Its current dependency
  chain selects `proptest 1.12` (Rust 1.88), while the workspace declares Rust
  1.85; do not enable it without deliberately resolving that toolchain mismatch.

Task 7.4 notes:
- Initialization/settings errors use the shared activity log and have isolated
  toast/dialog smoke coverage. Addon/backup controller logs are bridged by the
  `LogSink` added in task 7.5, including `toast: false`; see the notes below.

Task 7.5 notes:
- Cached addon/backup controllers now attach one `LogSink` each, delivering
  background entries immediately to the shared activity log with their toast
  flag. A separate 200 ms refresh keeps mutable controller state/progress visible.
- Website updates open the task 7.9 watched-folder dialog after a forced fresh
  update plan; ordinary website links still open directly.

Task 7.6 notes:
- Detail remote data is page-local and lazy like Flutter's auto-dispose
  providers. Addon identity changes reset the tab; source-key changes preserve
  it and reload remote data. Generation guards drop stale completions.
- The task's “notes” wording maps to Flutter's description/`fallbackSummary`
  behavior. Flutter 1.4.1 has no separate notes model or section, so the Rust
  page deliberately does not invent a duplicate notes section.
- Screenshots reuse the partial-download-safe image cache. The gallery includes
  wrapping arrows, counter, thumbnail strip and a zoom/pan lightbox. Lightbox
  and assign-source overlays are presented by Root so their barrier covers the
  whole window like Flutter's `showDialog`.
- The assign-source dialog keeps Flutter's 350 ms debounce, immediate submit,
  parallel active-source searches, ten-results-per-source limit and key dedupe.
- Website updates use the task 7.9 dialog with a freshly planned remote/release;
  ordinary website links still open directly.

Task 7.7 notes:
- Discover is created on first use and then retained. Installation/flavor and
  source-configuration changes reset and reload the empty query; other renders
  only refresh context. Searches use a 350 ms debounce and generation guards.
- Active sources are browsed in parallel. Ranked lists are round-robin
  interleaved with source-qualified key dedupe, and per-source failures remain
  visible without discarding successful results. Mock-source tests cover the
  real fan-out/merge/error path.
- Search + refresh occupy the first control row and source segments the second.
  This responsive layout avoids gpui-kit's segmented control pushing refresh
  onto an otherwise empty row at narrower widths; it is a small visual
  divergence from Flutter's single row to revisit in task 7.17.
- Card actions use the controller's per-key progress and installed records.
  Following the website-install spec, an empty release download URL is also
  treated as website-only; Flutter's card relies on the controller error for
  that case. This spec-led difference is intentional.
- Result cards store the selected `RemoteAddon` in `AppState.remote` and navigate
  to `BrowseDetail`. Remote detail rendering is implemented in task 7.8.
- Website-only cards open the task 7.9 dialog with their remote/release payload
  instead of opening the URL directly.

Task 7.8 notes:
- Remote details are cached per installation id, flavor and remote key until app
  quit, as required by the spec. Successful fetches insert on the background
  path even if the originating page closed; errors are not cached and can be
  retried. Source-configuration changes invalidate the cache and advance an
  epoch, preventing older in-flight fetches from reinserting stale details. This
  is deliberate session retention rather than Flutter provider's auto-dispose
  lifetime.
- UI completions remain generation-guarded. The back link returns to Discover;
  install actions share Discover's default-channel→Alpha fallback, progress and
  installed precedence. Empty release URLs remain website-only per spec.
- Metadata includes ellipsized long versions, local relative dates, download or
  GitHub star counts, byte size and game version. Compatibility assumes the
  current flavor only when the addon has releases and details have not reported
  a flavor set. Gallery lightboxes are presented by Root over the whole window.
  They use ScaleDown at 100% and Contain while zoomed, exact viewport-pixel
  geometry with centered scaling and bounded pan, and GPUI's positive-up /
  negative-down scroll direction. Scroll propagation is stopped at the lightbox.
  Real wheel-up and wheel-down captures verified enlargement and return to
  native size.
- Verified isolated renders: default header/gallery/metadata, root lightbox,
  website notice/action, 42% progress, no-screenshots, delayed loading and detail
  error fallback. Installed-action behavior is covered by shared action tests;
  a separate installed-window capture was not obtained because KWin refused the
  focus change.

Task 7.9 notes:
- Root presents one website-install dialog hosted by gpui-component's `Dialog`:
  the host owns the focus trap, backdrop occlusion and Escape policy, so the
  keyboard modality gap of the earlier hand-rolled overlay (`occlude()` blocks
  only the mouse) is closed. The backdrop never dismisses (Flutter
  `barrierDismissible: false`); Escape equals "Abbrechen" and cancels the flow;
  Enter on the dialog shell is vetoed. The host never closes itself — Root
  closes the dialog by id, so a mismatch alert stacked above keeps its place.
- `WebsiteInstallFlow` performs browser opening, watching, picking and
  installation on Tokio; a window handle returns mismatch confirmations to
  GPUI without blocking the UI thread. A phase hook repaints the hosted
  content on every transition, including watcher-driven completions.
- Installed website updates resolve a forced fresh plan before opening the dialog.
  Discover and remote-detail actions pass their existing remote/release payload.
  Ordinary website links still open directly.
- The dialog includes browser reopen, watched-folder status, manual ZIP selection,
  expected-name/mismatch confirmation, waiting/installing phases, disabled actions
  while installing, cancel and close-on-success. Failed installs return to waiting
  and re-arm the watcher in the existing service flow.
- Cancellation is race-safe: generation/phase checks after the install await,
  before retry arming and after watcher assignment reject late completions, so a
  canceled flow is never resurrected. `website_flow_cancel_during_install_rejects_
  late_completion` pins this deterministically (current-thread runtime, cancel
  between the phase check and the late completion; fails on the pre-fix code).
- Verified end to end with local ZIPs and a no-browser fixture opener: an actual
  click on the mismatch confirmation installed the addon and closed the dialog;
  creating the expected ZIP after watcher startup also installed it automatically.
  The TOC appeared in the isolated AddOns folder and the addon appeared in My
  Addons. Waiting-text wrapping was corrected after the visual check.
- Host rework verified end to end on an isolated Xvfb display with a fixture
  installation (temporary env-gated auto-open harness, reverted afterwards;
  fake `xdg-open` captured browser opens): the host dialog renders with dimmed
  backdrop; six Tab presses cycle focus through the dialog's buttons
  (pick → cancel → reopen) without ever reaching background controls; Escape
  cancels the flow and closes the dialog, and a ZIP dropped afterwards is
  ignored (watcher stays stopped); backdrop clicks and background nav clicks
  are blocked; a watched ZIP installs and closes the dialog on success with
  the addon appearing in My Addons; the mismatch alert stacks above the dialog,
  and when the watcher installs while the alert is open the website dialog
  closes by id while the alert stays open and responsive — the late
  confirmation is rejected (no double install); Enter activates the focused
  button (reopen/cancel verified). Window open/close is deferred out of the
  current dispatch because GPUI window updates cannot nest (a synchronous
  `window_handle.update` from inside one fails with "window not found").
  Initial focus lands on the first control (framework behavior), so the
  `on_ok` veto only guards the shell-focus edge case. The remaining
  page-by-page Flutter comparison is task 7.17.

Task 7.10 notes:
- Backups page (`crates/app/src/backups.rs`) ports `lib/ui/pages/backups_page.dart`:
  ZIP-Archive card (root subtitle, Ordner öffnen, Backup erstellen/Sichert…,
  up to 50 rows with date, filename · size, Wiederherstellen, delete with
  destructive confirm) and Git-Historie card (git-missing notice, unconfigured
  CTA to Settings, repo · remote (branch) · git version subtitle, Push when a
  remote is set, Commit erstellen/Committet…, up to 50 commits with message,
  date · short hash, manifest-reinstall and restore actions). Actions disable
  while the controller is busy; lists reload when the controller's list
  versions change (runs, restores, deletes).
- The restore scope dialog (Addons/Einstellungen checkboxes, game-closed
  warning, Abbrechen/Wiederherstellen) is hosted by the gpui-component Dialog
  like the website dialog: focus trap, backdrop occlusion, Escape = cancel,
  Enter vetoed on the shell. Confirming runs the controller restore, which
  creates the `pre-restore` snapshot, mirrors the scope, adopts the manifest
  and rescans/checks afterwards.
- Service additions: `ZipBackupService::delete` (test:
  `delete_removes_the_archive_file`) and BackupController read wrappers
  (`zip_list`, `git_history`, `git_version`, `git_manifest_at`, `zip_root_path`,
  `delete_zip`). Manifest reinstall reuses `AddonsController::install_from_manifest`
  (managed + missing by remote key, limiter-bounded installs).
- Verified end to end on the isolated Xvfb fixture (`WOW_BUTLER_START_VIEW=backups`,
  fake `xdg-open`): ZIP create wrote `<root>/retail/<ts>_manuell.zip` and the
  list refreshed; Git commit initialized the repo and committed
  "Backup Retail Fixture <ISO>" with the history row appearing; the scope
  dialog toggled checkboxes, cancelled without side effects, and confirming
  created the `_pre-restore.zip` snapshot, refreshed the list (newest first)
  and updated the status-bar check time; delete removed the file after the
  destructive confirm; manifest reinstall showed "Nichts zu tun" when all
  addons were installed and "1 Addons installieren?" with the bullet list when
  one was missing — confirming logged the source error as a toast and status-bar
  error count without crashing (error containment); the unconfigured Git card
  CTA navigated to Settings; a PATH without git showed the git-missing notice;
  Ordner öffnen created the root and invoked the opener; `lastRunAt` persisted
  for both ZIP and Git.
- Observation for task 7.17: git history rows format the commit author date as
  UTC (`naive_utc` in `GitBackupService::history`) while commit messages use
  local time — a pre-existing task 6.5 service behavior to align with Flutter.

### build-packaging
- [x] Cargo build + pinned toolchain + `Cargo.lock` — auto: task 1.1
- [x] just-based tasks (`check`/`test`/`run`/`package` dispatch) — auto: task 1.1
- [ ] Linux packaging (deb/rpm/Arch/tar.gz) — manual: task 8.1
- [ ] Windows MSI (shared UpgradeCode) + portable zip — manual: task 8.2
- [ ] macOS DMG/zip — manual: task 8.3
- [ ] Version from workspace SemVer — auto: task 8.4
- [ ] Release CI matrix — manual: task 8.5
- [ ] Remove Flutter after parity — manual: task 8.10

## Open questions (from design.md) — to resolve

- [x] Compatible GPUI/gpui-kit versions → `gpui-kit 1.1.0` / `gpui 0.3.0` (pinned).
- [ ] Frameless drag/controls + tray feel on each platform (manual, tasks 1.4/7.13).
- [ ] Linux tray (ksni vs tray-icon) and dialog (rfd portal vs GPUI) choice (tasks 1.4/1.5).
- [ ] Exact path_provider dirs on Windows/macOS (task 1.7 recorded; confirm on-platform).
- [ ] GPUI renderer on NVIDIA + CI headless/software rendering (partially verified on dev machine).
- [ ] Icon set replacing Material icons; compact-number formatting vs Dart `intl` (milestone 3/7).
- [ ] CI runners for the GPUI graphics stack; app tests via Xvfb or compile-only (task 8.5).
- [ ] Evidence required to close this checklist before Flutter removal (task 8.9).
