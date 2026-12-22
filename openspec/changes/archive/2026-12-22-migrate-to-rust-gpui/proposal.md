## Why

WoW Butler is a ~15.7k-line Flutter/Dart desktop application whose runtime and
build depend on the Flutter engine, Dart SDK, GTK 3 and a set of platform
plugins. Replacing it with a single native Rust executable built on GPUI and
the gpui-kit (gpui-component) toolkit removes that toolchain and engine
overhead, gives direct control over window, tray and file-system behavior, and
keeps the app fast and lightweight while preserving every existing workflow and
all user data. The Flutter implementation remains the behavioral reference
until the Rust app reaches verified parity.

## What Changes

- Create a Cargo workspace at the repository root with single-purpose crates
  under `crates/` and one-way dependencies: `core` (pure domain/formats),
  `sources` (addon API clients), `services` (install/update/storage/backups),
  and `app` (GPUI/gpui-kit UI + binary `wow_butler`). Only `app` depends on
  GPUI, so logic crates build and test headlessly and compile fast; the
  workspace builds one native executable for Linux, Windows and macOS with the
  existing `de.fgehann.wow_butler` application identity and data locations.
  Release packaging lives outside Cargo in a root `justfile` with declarative
  configs under `packaging/` and small platform scripts under `tool/`.
- Build the entire desktop UI with GPUI and the pinned longbridge `gpui-kit`
  (`gpui-component`) toolkit: custom title bar, sidebar, pages, dialogs,
  tables/lists, forms, toasts, theme tokens, icons and embedded assets.
- Port all domain and service behavior to Rust: WoW client detection (Wine,
  Lutris, Bottles, Steam Proton, native Windows/macOS), addon folder scanning,
  TOC parsing, WowUp-compatible folder fingerprints, source matching,
  CurseForge/Wago/WowUp Hub/TukUI/WoWInterface/GitHub clients, discovery,
  install/update/uninstall with staging and dependency resolution,
  website-only download watching, ZIP and Git backups, scheduler, tray
  behavior, activity log and JSON persistence.
- Preserve on-disk and external contracts: `settings.json`,
  `addons/<installationId>.json`, ZIP backup layout/manifest, Git backup
  layout/history, legacy backup folder migration, installation IDs, source
  user agents/API headers, German UI strings and formatting.
- Replace the Dart test suite with Rust tests covering the same behaviors and
  add differential/parity checks against the Flutter implementation.
- Replace the Flutter desktop build, packaging tooling and GitHub Actions
  workflow with Rust/Cargo equivalents producing the same Linux/macOS package
  types, names and Windows portable zip/MSI conventions, except that the
  Windows Inno Setup `setup.exe` is dropped and replaced by the nFPM MSI (with
  optional MSIX). Linux/macOS artifact names and layouts stay unchanged.
- **BREAKING**: after parity is verified, remove the Flutter/Dart app, `lib/`,
  `test/`, `linux/`, `macos/`, `windows/`, `pubspec.*`, `analysis_options.yaml`
  and the Flutter toolchain configuration from `mise.toml`; building and
  running the project changes from `flutter build`/`flutter run` to Cargo, the
  Windows installer changes from Inno Setup `setup.exe` + WiX MSI to a single
  nFPM MSI (old Inno installs must be uninstalled before installing the MSI;
  user data is unaffected), and Linux runtime dependencies change from GTK 3/
  Flutter plugins to GPUI's graphics/windowing libraries (and optional tray/
  dialog dependencies). Release artifacts remain unsigned/unnotarized.

## Capabilities

### New Capabilities

- `application-architecture`: Native Rust/GPUI application structure, Cargo
  workspace with clear crate boundaries (`core`, `sources`, `services`,
  `app`) and headless UI-independent crates, off-UI-thread execution, error
  handling and behavioral parity with the Flutter reference.
- `desktop-shell`: Main window, custom title bar, navigation/onboarding,
  update queue, status bar, activity log/toasts, system tray, scheduler,
  dialogs/links, themes, visual design tokens and German localization.
- `game-installations`: Detection and validation of WoW clients across native,
  Wine, Lutris, Bottles and Steam Proton prefixes, version/flavor resolution,
  user-selected paths, deduplication and per-installation storage metadata.
- `addon-identification`: Scanning `Interface/AddOns`, TOC selection and
  parsing, WowUp-compatible folder fingerprints, matching/relinking to sources,
  local/module/external addon classification and alternative sources.
- `addon-sources`: The six addon providers (CurseForge, Wago, WowUp Hub, TukUI,
  WoWInterface, GitHub), source priority/availability, API authentication and
  user agents, search/browse/match/download/details and description parsing.
- `addon-management`: Sync reconciliation, update checking and plans,
  parallel download queue, safe archive extraction/staging, install, apply,
  dependencies, reinstall, uninstall and per-addon preferences.
- `addon-discovery`: Parallel multi-source discovery search/browse, categories,
  result merging, Discover page, remote and installed addon detail pages,
  media/description/changelog/versions presentation.
- `website-install`: Website-only addon handling, browser download watching,
  manual archive selection and installation from downloaded archives.
- `backups`: ZIP snapshots (scope, change detection, retention, manifest,
  pre-update/pre-restore backups, restore, delete) and Git repositories
  (commit per change, optional push, history, restore, manifest reinstall).
- `settings-persistence`: Compatible settings and addon-record JSON schema,
  atomic serialized writes, corrupt-file recovery, settings editing, API keys,
  data directory compatibility and migration of existing Flutter data.
- `build-packaging`: Cargo build, cross-platform packaging (portable archives,
  Linux deb/rpm/Arch, Windows MSI/MSIX, macOS DMG), versioning, CI workflow
  and removal of Flutter/Dart build dependencies after parity.

### Modified Capabilities

None. This repository has no existing OpenSpec capability specifications.

## Impact

The change replaces the whole Dart implementation under `lib/` and its tests
under `test/`, the Flutter platform runners (`linux/`, `windows/`, `macos/`),
`tool/build_desktop.dart`, `pubspec.yaml`/`pubspec.lock`, `mise.toml` Flutter
configuration and `.github/workflows/desktop.yml`. New Rust crates, tests,
packaging tooling and documentation are added. Existing users keep
their settings, addon records, backups and Git history without migration;
packaging keeps the app id, desktop entry, binary name and install layout so
upgrades replace the Flutter build. The app remains GPL-3.0 and all bundled
assets/fonts keep their notices. No network API, source behavior or third-party
addon data is changed.
