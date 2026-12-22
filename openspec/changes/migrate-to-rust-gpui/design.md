## Context

WoW Butler is a Flutter desktop app (~15.7k lines under `lib/`) with a clean
internal split that maps well to a Rust rewrite:

| Area | Current Flutter/Dart implementation |
| --- | --- |
| Models and game logic | `lib/core/` (addon/installation/settings models, flavor mapping, TOC parser/selector, Murmur2/MD5 folder fingerprints, safe archive extraction, directory mirror, limiter, formatting) |
| Services | `lib/services/` (installation detector, addon scanner, `AddonService` sync/match/install/update/apply, storage, ZIP/Git backups, download watcher) |
| Sources | `lib/sources/` (`ApiClient`, `AddonSource` trait, CurseForge, Wago, WowUp Hub, TukUI, WoWInterface, GitHub, description HTML/Markdown parser) |
| State | `lib/state/` (Riverpod providers/controllers for settings, per-installation addons, discovery, backups, navigation, scheduling, tray, activity log) |
| UI | `lib/ui/` (shell, title bar, sidebar, status bar, update queue, pages: My Addons, Addon detail, Discover, Remote detail, Backups, Settings, Onboarding; widgets/primitives, theme tokens, dialogs) |
| Persistence | `<app support>/de.fgehann.wow_butler/data/` (Linux observed `~/.local/share/de.fgehann.wow_butler/data/`): `settings.json`, `addons/<installationId>.json`, `backups/`, `cache/` |
| Native integrations | `window_manager` (frameless window/custom controls), `tray_manager` + `dbus` (StatusNotifier host check), `file_picker`, `url_launcher`, `path_provider` |
| Tests | 17 Dart test files covering models, TOC, fingerprints, sources/fallbacks, extraction, storage, detector, backups and website install |
| Build/CI | `mise.toml` (Flutter 3.50.1, nfpm), `tool/build_desktop.dart`, `packaging/windows/*`, `.github/workflows/desktop.yml` |

The target stack is Rust + GPUI (Zed's GPU-accelerated UI framework) and the
longbridge **gpui-kit** (`gpui-kit` / `gpui-component` 1.x) component and
theming toolkit. The rewrite must preserve behavior and on-disk contracts, not
merely recreate the screens. The current Flutter app is the oracle during the
transition.

## Goals / Non-Goals

**Goals:**

- One native Rust executable (`wow_butler`) for Linux, Windows and macOS,
  built with Cargo and no Flutter/Dart runtime or build dependency after
  parity.
- Full feature and data compatibility with the Flutter app: settings, addon
  records, ZIP/Git backups, source APIs/auth/user agents, German UI strings
  and formatting, tray/scheduler/onboarding behavior.
- A Cargo workspace with single-purpose crates under `crates/` (`core`,
  `sources`, `services`, `app`) where domain/services/sources/persistence are
  headless, unit- and integration-testable without GPUI, and only `app`
  depends on GPUI/gpui-kit; packaging lives outside Cargo in `justfile` +
  `tool/` + `packaging/`.
- GPUI + gpui-kit UI that visually and behaviorally matches the existing
  slate design (light/dark tokens, Noto fonts, custom title bar, pages,
  dialogs, queue, toasts).
- Same packaging matrix and application identity so upgrades replace the
  Flutter install without data loss.
- Verified parity gate before removing Flutter sources and tooling.

**Non-Goals:**

- New product features, redesigned navigation/layout, new addon sources, new
  backup formats, or changes to source API protocols.
- Migrating to a web/Electron/Tauri shell, mobile or WASM targets, or adding
  cloud sync/accounts.
- Changing the German UI language into a full i18n framework (existing strings
  stay German and are centralized for maintainability). German is the only
  supported locale; English translations and runtime language switching are out
  of scope (the Flutter `supportedLocales de/en` declaration is not carried
  forward).
- Code signing or notarization (Windows Authenticode, Apple Developer ID/
  notarization): release artifacts remain unsigned, matching the current
  Flutter builds. MSIX is only an optional artifact when the user supplies a
  publisher/signing certificate, not a required release artifact.
- Preserving the exact Dart code structure; internal Rust modules follow
  idiomatic Rust while preserving observable behavior and files.
- Supporting concurrent Flutter and Rust writers on the same data directory
  (single running app instance is assumed, as today; no instance lock is
  added).

## Decisions

### 1. Cargo workspace with clear crate boundaries

Use a virtual Cargo workspace at the repository root with small, single-purpose
member crates under `crates/`. The dependency graph is strictly one-way, which
makes each crate's job explicit, prevents accidental coupling, and gives
Cargo the maximum amount of parallel and cached compilation: GPUI/gpui-kit
live only in `crates/app`, so logic tests never compile the UI stack, and
UI-only edits rebuild only the `app` crate.

```text
wow-butler/
├── Cargo.toml              # virtual workspace: members = ["crates/core",
│                           # "crates/sources", "crates/services",
│                           # "crates/app"], resolver = "3",
│                           # [workspace.package], [workspace.dependencies],
│                           # [workspace.lints]
├── Cargo.lock              # committed for reproducible builds
├── rust-toolchain.toml     # pinned stable toolchain (also listed in mise.toml)
├── justfile                # developer/release task runner (check, test, package)
├── mise.toml               # pins rust, just, nfpm, packaging tools
├── crates/
│   ├── core/               # package wow-butler-core
│   │   ├── Cargo.toml
│   │   └── src/            # lib.rs, models/, game/, util/ (+ inline unit tests)
│   │                       # and tests/ integration tests + fixtures
│   ├── sources/            # package wow-butler-sources
│   │   ├── Cargo.toml
│   │   └── src/            # lib.rs, http.rs, addon_source.rs, curseforge.rs,
│   │                       # wago.rs, wowup.rs, tukui.rs, wowinterface.rs,
│   │                       # github.rs, description.rs
│   ├── services/           # package wow-butler-services
│   │   ├── Cargo.toml
│   │   └── src/            # lib.rs, installation_detector.rs, scanner.rs,
│   │                       # addon_service.rs, storage.rs, download_watcher.rs,
│   │                       # backups/{zip.rs, git.rs}
│   └── app/                # package wow-butler-app, [[bin]] name = "wow_butler"
│       ├── Cargo.toml
│       └── src/            # main.rs, lib.rs, app.rs (root GPUI app/services),
│                           # state/, ui/ (theme/tokens/widgets/pages/dialogs),
│                           # platform/ (tray/dialogs/open/paths)
├── packaging/              # declarative installer configs
│   ├── linux/nfpm.yaml     # deb + rpm + Arch package config
│   ├── windows/nfpm.yaml   # MSI (and optional MSIX) via nfpm ≥ 2.49.2
│   └── macos/bundle.sh     # .app bundle + ditto/hdiutil
├── tool/                   # small platform packaging scripts (no Cargo crate)
│   ├── package-linux.sh
│   ├── package-windows.ps1
│   └── package-macos.sh
└── assets/                 # existing icons/fonts; embedded by app via GPUI
```

**What each crate owns (and must not do):**

| Crate | Owns | Dependencies | Must not contain |
| --- | --- | --- | --- |
| `wow-butler-core` | Pure domain and formats: serde models (`AppSettings`, `WowInstallation`, `InstalledAddon`, releases, categories), flavor/client mapping, TOC parsing/selection, Murmur2/MD5 folder fingerprints, safe archive extraction/layout normalization, directory mirror/backup fingerprint helpers, dynamic limiter, German formatting and strings, typed errors | Only lightweight sync crates: `serde`, `serde_json`, `sha1`, `md-5`, `zip`, `tar`, `walkdir`, `regex`, `chrono`, `thiserror` | Network/HTTP, async runtime, filesystem orchestration, GPUI, platform APIs |
| `wow-butler-sources` | Addon provider clients only: shared HTTP client abstraction/reqwest implementation, `AddonSource` trait and the six providers (CurseForge, Wago, WowUp Hub, TukUI, WoWInterface, GitHub), auth headers/user agents/download-request selection, description HTML/Markdown parser | `wow-butler-core` + `reqwest` (rustls), `tokio` (for reqwest), `serde_json`, `url`, `async-trait` if needed | Writing to AddOns/WTF, installing addons, backups, storage, GPUI |
| `wow-butler-services` | Stateful operations on the user's installation and data: installation detection, addon folder scanner and `AddonService` sync/match/install/update/apply/queue, `Storage` JSON persistence, download watcher, ZIP/Git backup services | `wow-butler-core`, `wow-butler-sources`, `tokio`, filesystem/archive/hash/process crates it actually uses | GPUI/gpui-kit, windows, tray, UI state |
| `wow-butler-app` | The GPUI desktop application and composition root: root `AppState`/service registry, controllers, scheduler, UI pages/dialogs/chrome/theme/tokens, native integrations (tray, dialogs, opener, paths), and the `wow_butler` binary | `wow-butler-core`, `wow-butler-sources`, `wow-butler-services`, `gpui` + `gpui-kit`/`gpui-component`, tokio runtime, `tracing`, platform crates (`tray-icon`/`muda`, `ksni`/`zbus`, `rfd`, `open`, `image`, `dirs`) | Domain rules duplicated from `core`, direct HTTP implementations, backup/install logic |

Release packaging is deliberately **not** a Cargo crate: `justfile` dispatches
platform recipes to `tool/package-{linux,windows,macos}`, which build the app
and call declarative configs/tools (`nfpm` for Linux packages and Windows
MSI/MSIX, `ditto`/`hdiutil`, `tar`/`zip`, checksum tools). This keeps the
workspace to the four product crates and means packaging never compiles GPUI.

Dependency graph (enforced by Cargo, no cycles or feature flags):

```text
wow-butler-core  ←  wow-butler-sources  ←  wow-butler-services  ←  wow-butler-app
```

**Compilation and caching:**

- Heavy UI dependencies (`gpui`, `gpui-kit`, platform crates) are confined to
  `app`; `cargo test -p wow-butler-core -p wow-butler-sources -p wow-butler-services`
  runs headlessly without compiling `app`, and changes to `app`/`ui` never
  rebuild the lower crates.
- Workspace membership shares one `target/` directory and `Cargo.lock`, so
  crates build in parallel and unchanged crates/dependencies stay cached across
  builds. Each crate declares only the dependencies it uses, keeping feature
  unification and rebuild scope small.
- Fast inner loops: `cargo check -p wow-butler-services` / `cargo test -p
  wow-butler-core`; packaging lives outside Cargo (`just` + `tool/` scripts),
  so packaging tooling never builds GPUI or adds a crate; CI caches the Cargo
  registry/git caches and `target/` per platform (sccache optional). Standard
  dev profile remains incremental; no UI feature flags and no special build
  scripts are needed.
- Tests live with their crate: unit tests inline (`#[cfg(test)]`) and
  integration/data-compatibility tests in each crate's `tests/` (fixtures
  beside them). GPUI UI tests live in `app` and only run where a display is
  available.

**Shared modern Rust setup:**

- Workspace root sets `[workspace.package]` (`version`, `edition = "2024"`,
  `rust-version`, `license`, `repository`), `[workspace.dependencies]` (one
  pinned version per dependency, inherited by members with `workspace = true`)
  and `[workspace.lints]`; members use `version.workspace = true`, etc.
  `resolver = "3"` with MSRV-aware resolution; `Cargo.lock` committed; stable
  toolchain pinned via `rust-toolchain.toml`/`mise.toml`.
- `[workspace.lints]` enables strict rustc/clippy warnings and forbids
  `unsafe`; CI runs `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, tests per crate and packaging. Prefer
  `#[expect]` over `#[allow]`.
- Library crates (`core`, `sources`, `services`) return typed `thiserror`
  errors with German user-facing messages; `anyhow` is used only at the top of
  the `app` binary. Logging uses `tracing` (no `println!` in
  services/UI); API keys/tokens are redacted; avoid `unwrap`/`expect` on
  network, filesystem and user input.
- Modern module layout (`foo.rs` plus `foo/` folder for submodules, not
  `mod.rs`); default visibility is private/`pub(crate)`, each crate's
  `lib.rs` exposes only its public contract. Newtype IDs where helpful; serde
  structs keep the exact Dart JSON contract.

Use a shared `AppContext`/service registry in `app` (equivalent of Riverpod
providers) with `Arc`-shared services; the `state`/`ui` layer owns UI-facing
state and background task spawning.

Key dependencies (exact versions pinned in workspace `[workspace.dependencies]`
and `Cargo.lock`; validate in the milestone 0 spike):

- UI (`app` only): `gpui` + `gpui-kit`/`gpui-component` (single umbrella
  dependency re-exporting GPUI, base, component, assets/themes/icons), pinned
  to the same compatible release.
- Async/network: `tokio` (multi-thread runtime), `reqwest` with rustls and
  native root certificates (avoids an OpenSSL runtime dependency), streaming
  bodies for progress, `serde`/`serde_json`, `url`.
- Files/archives/hashes: `zip`, `tar`, `walkdir`, `tempfile`, `sha1`, `md-5`,
  `sha2`, custom Murmur2 port, `regex`, `unicase`/`unicode-normalization` if
  needed for matching, `chrono` (dates), `dirs`/XDG helpers.
- Desktop: platform tray (`tray-icon` + `muda` on Windows/macOS; `ksni` +
  `zbus` StatusNotifierItem on Linux), file dialogs via `rfd` with the
  XDG-desktop-portal backend on Linux (or GPUI platform dialog if sufficient),
  `open`/`xdg-open` for URLs/folders, `image` + async fetch for thumbnails.
- Dev/test: `wiremock`/local HTTP server or a custom mock `HttpClient`
  (deterministic source tests), `tempfile`, `tokio::test`, `insta` if snapshot
  fixtures are useful.

### 2. GPUI + gpui-kit UI architecture

- Root GPUI entity `AppState` holds settings, selected installation, current
  view/navigation, activity log, and a map of per-installation addon
  state/controllers; feature entities (`MyAddons`, `AddonDetail`,
  `Discover`, `RemoteDetail`, `Backups`, `Settings`, `Onboarding`, `TitleBar`,
  `Sidebar`, `StatusBar`, `UpdateQueue`) render with gpui-kit components
  (`Button`, `Input`, `Checkbox`, `Switch`, `Select`, `Tabs`, `Table`/
  `VirtualList`, `Modal`/`Dialog`, `Toast`/notification, tooltips, icons).
- Map the existing slate tokens (`WTokens` light/dark and `WColors`) into the
  gpui-kit theme (or a custom `Theme`/theme family based on gpui-kit's theme
  model) so component colors match `.ui/tokens.dart`. Bundle the existing
  icons/logos and Noto Sans / Noto Sans Mono assets, register them with GPUI,
  and use an icon asset source for gpui-kit icons (map Material icons used by
  the app to bundled SVGs or gpui-kit icon names; no network icon dependency).
- `WindowOptions` opens a 1260x800 centered window, min 1040x640, with no OS
  title bar (`titlebar: None`) and the custom 40px title bar: drag area via
  GPUI window move/drag API, double-click maximize, theme toggle, minimize,
  maximize/restore and close buttons. If a platform/window-manager cannot
  support frameless controls reliably (notably some Wayland compositors), the
  spike records the limitation and chooses the closest gpui/gpui-kit-native
  fallback while preserving window behavior; it must be verified on X11 and
  Wayland.
- Theme mode follows settings (`system`/`light`/`dark`); system mode observes
  GPUI appearance changes and re-renders.
- Navigation mirrors `nav_controller.dart` including views, detail tabs
  (Übersicht/Changelog/Versionen), back links, onboarding override and the
  `WOW_BUTLER_START_VIEW` development environment hook (for screenshot parity
  tooling). Per-installation page selection/filter resets on installation
  switch.
- Localization: German is the only UI locale; there is no English translation,
  language picker or i18n framework. A central `ui::strings` module (or typed
  constants) carries the exact German strings from the Flutter UI; date/number
  helpers port `lib/ui/format.dart`. Verify compact number output against
  Dart's `intl` `NumberFormat.compact(locale: 'de')` during the UI milestone
  and adjust the formatter/fixtures to match.

### 3. State flow, concurrency and persistence

- Services expose async APIs with progress callbacks/channels and a
  cancellation token. The GPUI app owns a tokio multi-thread runtime; tasks
  spawned on it send progress/results over channels (or update `WeakEntity`
  through `cx.update` on the foreground executor) and call `cx.notify()`.
  Long I/O (downloads, scans, fingerprinting, zip/tar, directory mirror,
  git subprocesses) never blocks the foreground executor. Use bounded
  channels and throttle progress updates to repaint rate.
- Mirror `AddonsController` as one async controller/actor per installation:
  a serial mutation queue/mutex for commits/applies plus a dynamic download
  limiter (tokio semaphore whose permits are adjusted when
  `parallelDownloads` changes; minimum 1). Queue state and per-addon install
  progress are observable state. WTF pre-update backup runs once per update
  run when enabled. `AddonService` stays stateless like Dart.
- Equivalent of Riverpod async providers for derived data (source registry
  from settings, download directory, zip backup list, git history, addon
  remote/details caches) are computed/memoized in app state and invalidated
  on the same triggers (installation/source/backup changes). Discovery uses a
  350ms debounce, generation counter to drop stale results, and per-source
  error map.
- Persistence (`Storage`) uses serde models with exact JSON field/enum names
  matching Dart `toJson`/`fromJson`, including defaults for missing fields and
  adding missing new sources to loaded priority lists. Writes go through a
  per-path async write chain, write indented JSON (2 spaces) to `<path>.tmp`,
  flush and rename atomically. Invalid JSON is renamed to `<path>.corrupt` and
  defaults/empty data are returned. Data directory resolution must match
  path_provider's app support path plus `/data`: verify each platform in the
  spike, with Linux expected `~/.local/share/de.fgehann.wow_butler/data`.
  Addon records are `addons/<installationId>.json`. Existing Flutter data
  needs no migration.

### 4. Port core algorithms with fixture parity

- Port `TocFile`/`TocSelector`, `FolderFingerprint` (including WoWUp scanner
  include traversal, CurseForge per-line includes vs MD5 multiline, murmur2
  file hash, case-insensitive resolution, invalid-path stop) and source
  parsers line-by-line from Dart, then validate against the existing test
  vectors/fixtures and real-world fixture archives (including backslash entry
  names, loose root TOC, wrapper folders, flavor-specific TOCs, Forever
  Camelot/Forever fallback).
- Safe ZIP extraction: use the `zip` crate with explicit regular-file-only
  extraction, convert `\` in entry names to `/`, reject absolute/`..`/drive
  paths and anything escaping the canonical extraction root, and skip
  symlink entries. Preserve the existing normalization of archive layout
  (`extractAddonArchive`, `orderFolders`). Staging location and `.partial`/
  temp naming stay compatible; clean up on error.
- `AddonService`: port sync reconciliation (managed folders, website-only
  re-identification, manual source preservation, priority matching, website
  match deferral, module attachment, local TOC refresh, website-only
  alternative search limits/7-day expiry, `isSameAddon` normalization/author
  rule, relink version recognition), update check/plan, prepare/stage/apply,
  dependencies/visited guard, archive install, uninstall and preferences as
  methods returning updated addon lists like Dart.
- Backups: port ZIP fingerprint (WTF MD5 content hashes, AddOns
  size/mtime), manifest, legacy slug migration, `.partial` rename, retention
  pruning of unsuffixed scheduled archives, mirror restore, and Git backup
  subprocess arguments/env/identity/ls-files semantics exactly. Test against
  archives and repositories created by the Flutter format fixtures.
- HTTP: one `reqwest` client with 30s timeout, redirects like Dart, UTF-8
  JSON, content-length streaming progress, and German error messages
  (`Zeitüberschreitung bei <host>`, `<host> nicht erreichbar: …`, etc.).
  Source implementations preserve endpoints, query parameters, headers/API
  keys, flavor mappings, cached lists (TukUI 2 min, WoWInterface 15 min),
  CurseForge browser and WowUp-CF user agents (exact versioned constants and
  two spaces after `CF;`), download-request retry ordering, distribution
  flags and match fallbacks. Secrets never enter logs or activity messages.
- Formatting/locale: port `format.dart`, `version_label`, `external_addons`
  prefixes and `addon_category` labels/aliases/CurseForge IDs exactly.

### 5. Native integrations

- Tray: Linux uses `ksni`/`zbus` StatusNotifierItem and detects a
  StatusNotifier host via
  `org.kde.StatusNotifierWatcher.NameHasOwner` (equivalent of current DBus
  check), avoiding a GTK main loop; Windows/macOS use `tray-icon` with `muda`
  menu items "WoW Butler öffnen", "Updates prüfen", "Beenden". Tray calls are
  serialized. Intercept window close in GPUI when tray mode is active, hide
  the window, keep the process/scheduler alive; if hiding fails, treat the
  tray as inactive so the app is never unreachable. Verify close interception,
  hide/show, and tray menu activation on each platform in milestone 0/4.
- Dialogs/file picker: use the platform file dialog (rfd xdg-desktop-portal
  backend on Linux for folder/ZIP selection, avoiding a GTK build dependency;
  fall back to GPUI platform dialog if it provides equivalent behavior).
  Confirmations/notices/restore-scope/source-assign/website dialogs are GPUI
  modals matching the existing layout.
- External actions: open URLs and folders with the platform opener
  (`xdg-open`, `open`, `explorer`/ShellExecute) or `open` crate; create the
  backup folder before opening. Resolve the system Downloads folder for the
  download watcher (XDG user dirs on Linux, KnownFolder on Windows, Downloads
  on macOS) matching path_provider's `getDownloadsDirectory`.
- Scheduler runs in the app/runtime as a tokio task: initial tick ~20s, then
  every minute, guarded against overlapping runs, with the same due checks
  and auto-update eligibility as Dart; runs also when the window is hidden in
  the tray. The app does not need a separate background daemon. Only the ZIP/
  Git `lastRunAt` timestamps persist in settings; the periodic update-check
  clock starts at app launch (resets on restart), and `checkOnStart` handles
  the startup check.
- Activity log is in-memory only: it keeps the 200 newest entries (level,
  message, time, toast flag) and emits toast events; it is cleared on quit and
  not persisted. Errors from background tasks are always routed there.

### 6. Testing and parity strategy

- Port every existing Dart test group to Rust tests with equivalent
  fixtures and assertions:
  - core: TOC parsing/selection, flavor mapping, folder fingerprints/Murmur2,
    addon categories, description parser, external prefixes/version labels,
    models/settings JSON round-trips and defaults, storage atomic writes and
    corrupt recovery, dynamic limiter.
  - sources: CurseForge key validation/user agents/download request fallbacks,
    GitHub repo parsing/installed release/flavor mismatch, WoWInterface
    compatibility, source matching/fallback/website-only decisions using mock
    sources and temp addon folders.
  - services: `extractAddonArchive`, `orderFolders`, `mirrorDirectorySync`,
    parallel install serialization, installation detector with temp
    prefix/fake clients and symlinks, download watcher filename matching and
    size stabilization, ZIP backup create/list/adopt/prune/restore/unchanged
    skip, Git backup create/commit/history/manifest/restore (integration tests
    run when `git` is available, otherwise skipped with an explicit note).
- Use a mock HTTP client or local `wiremock` server to assert endpoints,
  request headers/bodies (including exact user agents), retries and error
  mapping without touching real services. Fixture JSON can be captured from
  the current tests/docs and sanitized.
- Data compatibility tests: feed sample Flutter-written `settings.json` and
  `addons/*.json` (including old priority lists, legacy slugs, alternatives,
  release records) into Rust models and assert round-trip equality of known
  fields; read Flutter-created ZIP manifests/archives and Git layouts.
- UI verification: build a `docs/parity.md` checklist mapping each capability
  and Flutter file/page/test to Rust implementation, automated tests and
  manual checks; run the Flutter and Rust builds side by side with
  `WOW_BUTLER_START_VIEW` and compare screenshots/behavior for each page,
  dialog, theme and empty/loading/error state. GPUI integration/headless
  window tests from gpui-kit can cover component interactions where available;
  platform smoke tests run on native CI runners where a display exists.
- CI gates: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test -p wow-butler-core -p wow-butler-sources -p wow-butler-services`
  (headless), `cargo test -p wow-butler-app` on runners with a display,
  packaging build, and a parity doc check that no capability remains
  unverified before Flutter removal.

### 7. Flutter as oracle and cleanup sequence

Keep the Flutter sources/tests/CI build available in the repository until the
parity gate passes, so developers can run both and compare. During
development, Rust lives alongside Flutter (Cargo workspace with `crates/`,
Flutter files untouched) and CI may run both workflows. Only after all capabilities in
`docs/parity.md`, all ported tests, data compatibility checks and packaging
upgrades are verified: remove Flutter/Dart directories and tooling
(`lib/`, `test/`, `linux/`, `macos/`, `windows/`, `pubspec.*`,
`analysis_options.yaml`, `tool/build_desktop.dart`, old Inno Setup/WiX files
under `packaging/windows/`), replace `tool/build_desktop.dart` with the
`justfile` + `packaging/` + `tool/package-*` packaging setup, update `mise.toml`,
`.github/workflows/desktop.yml`, `README.md`, `agents.md`, `.gitignore` and
developer docs, and keep GPL-3.0 and asset/font notices.

### 8. Build, packaging and CI

- Use `just` as the task runner and keep packaging out of the Cargo workspace.
  The root `justfile` defines:
  - `just check` — `cargo fmt --check` + `cargo clippy --workspace --all-targets -- -D warnings`;
  - `just test` — headless crate tests (`core`/`sources`/`services`) plus
    `cargo test -p wow-butler-app` (UI tests run where a display exists);
  - `just run` — `cargo run -p wow-butler-app --bin wow_butler -- ...`;
  - `just package [--skip-build] [--archive-only]` — host-OS only (like the
    old build script), dispatching to `package-linux` / `package-windows` /
    `package-macos` and forwarding flags.
  On Windows `just` uses `set windows-shell := ["powershell.exe", "-NoLogo",
  "-NoProfile", "-Command"]` / invokes `powershell.exe -NoProfile -ExecutionPolicy
  Bypass -File tool/package-windows.ps1`. `tool/package-linux.sh`,
  `tool/package-windows.ps1` and `tool/package-macos.sh` handle version/arch
  detection, invoking `cargo build --release -p wow-butler-app`, packaging and
  SHA-256 checksums; declarative configs do the package layout
  (`packaging/linux/nfpm.yaml` for deb/rpm/Arch, `packaging/windows/nfpm.yaml`
  for the MSI and optional MSIX, `packaging/macos/bundle.sh` +
  `ditto`/`hdiutil` for `.app`/DMG/zip).
- Windows MSI details: nFPM (pinned to `2.49.2`, which added the MSI packager;
  MSIX is available from 2.46/2.49) uses the **same UpgradeCode as the old WiX
  MSI** (`19C7E1D8-478D-48A7-807F-EE8673CF7A25`) and per-machine install as
  default (matching the old MSI) with install folder, Start Menu shortcut,
  icon and license so existing WiX MSI installs upgrade in place. Product
  version is mapped exactly like the old build script: numeric `MAJOR.MINOR.PATCH`
  (first three SemVer components, prerelease suffix dropped) via nFPM's MSI
  version override, while artifact filenames keep the full display version and
  the display version appears in the app. Inno Setup (`wow-butler.iss`/
  `setup.exe`) and WiX 5 (`.wxs`/`.NET` SDK) are both removed; Windows ships
  the portable zip plus the nFPM MSI. Old Inno Setup installs are **not**
  upgraded automatically (different installer identity): the README documents
  uninstalling the old setup and installing the MSI; the app data directory in
  `%APPDATA%`/app support is unaffected. Optional MSIX is emitted only when a
  publisher/signing certificate is configured (unsigned MSIX is not a release
  artifact); signing/notarization remains out of scope. Linux/macOS artifact
  names and directory layout (`/usr/lib/wow-butler`, `/usr/bin/wow_butler`
  symlink, desktop entry, hicolor icons, license), checksums and `dist/`
  layout stay unchanged. Version is the workspace `[workspace.package]` version
  in the root `Cargo.toml`, validated as plain SemVer. Release CI produces
  Linux x64, Windows x64 and macOS universal artifacts (matching the current
  release matrix); other architecture names are produced only when built on a
  matching host/configuration. Rejected alternatives: an `xtask` crate (extra
  packaging crate/targets), a binary inside `app` (couples packaging to GPUI
  deps and blurs boundaries), `cargo-dist`/`cargo-packager` (don't cover the
  existing custom matrix without hooks).
- Packaging tool dependencies: `just` and `rust` pinned on all platforms and
  `nfpm = "2.49.2"` pinned for both Linux and Windows in `mise.toml` (remove
  the old `linux`-only nfpm pin); Linux uses `bash`, `tar`, `gzip`,
  `sha256sum`; Windows uses the OS-provided Windows PowerShell
  (`powershell.exe`: `Compress-Archive`, `Get-FileHash`, no extra install) and
  `nfpm` for MSI/MSIX only (no Inno Setup, no WiX/.NET SDK); macOS uses
  Xcode CLT tools (`ditto`, `hdiutil`, `shasum`, `lipo`). Windows PowerShell
  and nFPM MSI/MSIX are only needed on Windows packaging hosts/CI, not for
  regular builds/tests or Linux/macOS packaging. No Python or extra Rust
  tooling crate is required.
- Linux packages replace GTK 3 dependencies with the actual GPUI runtime
  dependencies (window/graphics libraries verified in the spike; keep `git`
  and portal/file-dialog recommendations), and portable archives include
  required libraries/resources. Document native prerequisites and verify
  upgrade/removal alongside the old Flutter packages.
- CI on GitHub Actions uses native Linux/Windows/macOS runners with `mise`
  installing the pinned Rust/`just`/`nfpm` toolchain and Cargo cache, runs
  `just check`/`just test` (or the underlying `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, headless crate
  tests `core`/`sources`/`services` plus `app` tests), packages with
  `just package` on each runner, uploads artifacts, and on `v*` tags attaches
  packages/checksums with updated release notes. Pin Rust/tool versions
  similarly to current Flutter pinning.
- Asset/font licensing: inventory assets and fonts (Noto Sans / Noto Sans
  Mono, icons, design images) and ship required license/attribution notices
  alongside the GPL-3.0 license. Consider `cargo deny`/license checks for Rust
  dependencies.

## Risks / Trade-offs

- **GPUI/gpui-kit gaps** (frameless window controls, window hide/close
  interception, system tray, native dialogs, virtual tables, remote images,
  icons, accessibility): these are the main feasibility risk. Mitigation:
  milestone 0 spike on Linux + compile checks on Windows/macOS, confirm
  GPUI 0.x/gpui-kit 1.x APIs before porting UI; use gpui-kit components and
  small custom GPUI elements where needed; pin exact versions and avoid
  tracking moving main branches.
- **Linux graphics/display differences** (Wayland vs X11, GPU drivers
  including NVIDIA, software rendering): GPUI uses its GPU renderer; verify on
  target machines (including the developer's Fedora/Proton setup) early, test
  whether a software/GL fallback is available, and document driver
  requirements/failures. A rendering mismatch blocks milestone 4 acceptance.
- **Tray on Linux/GNOME**: StatusNotifier support depends on a host extension;
  `ksni` behavior must match the current `tray_manager` experience. Keep the
  same availability detection and graceful fallback (normal quit when no tray
  host), and verify hidden-window restore.
- **Behavioral drift from the Dart implementation**: extensive porting
  (sources, archive quirks, fallback matching, backup manifests, German
  strings). Mitigation: port every test, use the Flutter app as oracle,
  differential/data-compatibility fixtures, and a per-capability parity
  matrix with explicit acceptance checks.
- **Data corruption / safety regressions**: storage atomicity, safe ZIP/TAR
  extraction (zip slip, symlinks, backslash entry names), mirror restore
  semantics, concurrent downloads and serial persistence. Mitigation: port
  existing safe-extraction tests plus additional traversal/backslash fixtures,
  serialized writes/mutations, crash-safe temp rename, backup pre-restore
  snapshots and integration tests on temp installations.
- **Packaging upgrade/regression**: same app id/desktop entry/install layout
  and data path are required so existing installs upgrade cleanly; Linux
  dependency changes (no GTK) may affect minimal systems. Mitigation: test
  install/upgrade/uninstall of deb/rpm/Arch tar on clean and existing-data
  environments; keep portal/XDG hints; check Windows installer identity and
  macOS bundle id/data path.
- **Scope and schedule**: the rewrite touches ~16k lines and many behaviors.
  Mitigation: milestone gates (core/services/UI/native/packaging), headless
  service work first, and removal of Flutter only after parity; no new
  features during the port.
- **Dependency/toolkit churn**: GPUI and gpui-kit are fast-moving. Mitigation:
  commit `Cargo.lock`, pin exact versions, upgrade deliberately with test and
  screenshot re-verification, and keep the app's service layer independent of
  UI APIs.
- **Licensing/attribution**: GPL-3.0 app with bundled fonts/icons/asset
  licenses; new crates carry their own licenses. Mitigation: retain LICENSE
  and asset notices, inventory bundled assets, check dependency licenses
  before distribution.

## Migration Plan

1. **Milestone 0 — bootstrap and feasibility spike**: add the Cargo workspace
   skeleton under `crates/` (`crates/core/`, `crates/sources/`, `crates/services/`,
   `crates/app/`), root `justfile`/`mise.toml`,
   workspace inheritance (`[workspace.package]`/`[workspace.dependencies]`/
   `[workspace.lints]`), toolchain/Cargo.lock, pin Rust/GPUI/gpui-kit, compile a
   window with custom title bar, theme switching, close/hide, tray prototype,
   file dialog, and a tokio background task -> GPUI update on Linux;
   compile-check Windows/macOS; verify the app data directory path per platform
   against Flutter's data; record results in design/README notes.
2. **Milestone 1 — core, storage and sources**: port `core` models/game/util
   algorithms, storage JSON/atomicity, installation detector, scanner (in
   `services` where it needs I/O), all `sources` clients and description
   parser; port model/source/storage/detector tests; set up mock HTTP
   fixtures. Gate: `cargo test -p wow-butler-core -p wow-butler-sources
   -p wow-butler-services` green without building GPUI.
3. **Milestone 2 — services**: port addon service sync/update/install/apply,
   parallel queue/limiter, website download watcher, ZIP/Git backups and
   scheduler logic; port remaining service/backup tests and add data
   compatibility fixtures; write `docs/parity.md` checklist and parity
   harness. Gate: all headless tests green and all data formats read/written
   identically.
4. **Milestone 3 — GPUI UI parity**: implement shell/theme/tokens/title bar/
   sidebar/status/queue/activity/toasts; My Addons, Addon detail, Discover,
   Remote detail, Onboarding, Backups, Settings, website dialog, source-assign
   dialog, confirmations; wire state/controllers and scheduler; compare
   screenshots/behavior with Flutter for light/dark and all states. Gate:
   every page/dialog/interaction in the parity checklist passes.
5. **Milestone 4 — native integrations and packaging**: complete tray on all
   platforms, dialogs/portal behavior, system theme, external links/folders;
   implement `just` + `packaging/` + `tool/package-*` packaging producing the
   full artifact matrix; update CI; test upgrades over Flutter installs and
   existing user data; verify native runtime dependencies and docs. Gate: full
   parity checklist + cross-platform builds/packages + upgrade test pass.
6. **Milestone 5 — cutover and cleanup**: switch release artifacts/version to
   Rust, remove Flutter sources/platform runners/tooling and update
   `mise.toml`, `.github/workflows`, README, agents.md, `.gitignore`; keep
   GPL-3.0 and asset notices. Tag the first Rust release. Rollback before
   cutover is simply continuing to ship the Flutter build; after cutover the
   Flutter release remains available as a previous version and user data
   remains compatible.

## Open Questions

- Which exact GPUI and gpui-kit versions are compatible and stable at
  bootstrap (including whether `gpui-kit` or separate `gpui`/`gpui-component`
  crates are needed for the chosen features)? Resolve in milestone 0 and pin.
- How well do frameless window dragging/controls, window hide/close
  interception and tray menu actions work with GPUI + selected tray crates on
  Linux X11/Wayland, Windows and macOS? Resolve with the milestone 0 spike.
- Which Linux tray implementation (`ksni` vs `tray-icon` with available
  backend) and file-dialog implementation (rfd portal vs GPUI platform dialog)
  best avoid a GTK dependency while matching current behavior?
- What is the exact path_provider app support directory on Windows and macOS
  for the current Flutter build (bundle id/company/product naming), and does
  it match a straightforward Rust `dirs`/platform lookup? Verify and hardcode
  the compatible path if not.
- Does GPUI's GPU renderer work reliably on the developer's Fedora/NVIDIA
  setup and in CI runners (software/headless rendering)? Decide whether a
  software/GL fallback is needed for acceptance tests.
- Which icon set/SVG assets are needed to replace Material icons used by the
  current UI, and how closely must compact number formatting match Dart
  `intl` German output? Verify with fixtures/screenshots in milestone 3.
- Which CI runner images support the pinned GPUI/graphics stack, and how
  should `cargo test -p wow-butler-app`/UI smoke tests run on CI (display via
  Xvfb, software renderer, or compile-only where no display exists)?
- What exact evidence closes `docs/parity.md` before Flutter removal (complete
  page/dialog/state screenshot set, ported test mapping, data-compat fixtures,
  platform install/upgrade smoke), and who signs off the gate?
