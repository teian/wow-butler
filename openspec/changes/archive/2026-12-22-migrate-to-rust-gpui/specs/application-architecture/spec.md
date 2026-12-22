## ADDED Requirements

### Requirement: Single native Rust executable
The application SHALL be built with Cargo as a single native executable named
`wow_butler`, with no Dart, Flutter, web view or embedded scripting runtime
required at build time or runtime. It SHALL build and run on Linux, Windows
and macOS from the flat Rust workspace at the repository root.

#### Scenario: Build and launch without Flutter
- **WHEN** a developer runs `cargo build --release` in a clean checkout without
  Flutter or Dart installed
- **THEN** the build produces the `wow_butler` executable and launching it
  opens the application without any Flutter/Dart files being present

#### Scenario: Flutter sources removed after parity
- **WHEN** the Rust implementation has passed the parity acceptance gate
- **THEN** `lib/`, `test/`, `linux/`, `macos/`, `windows/`, `pubspec.yaml`,
  `pubspec.lock`, `analysis_options.yaml` and the Flutter entries in
  `mise.toml` are removed and the project builds only from the Cargo workspace

### Requirement: UI built on GPUI and gpui-kit
All user interface SHALL be implemented with GPUI and the pinned longbridge
`gpui-kit` (`gpui-component`) toolkit. GPUI and gpui-kit SHALL be pinned to
exact versions in `Cargo.toml`/`Cargo.lock`, and the app SHALL use gpui-kit
components and theming rather than an embedded browser, Flutter engine or
platform-native widget toolkit for its main window.

#### Scenario: Application shell renders with GPUI
- **WHEN** the application starts
- **THEN** the window, title bar, sidebar, pages, dialogs, inputs, lists,
  buttons and overlays are GPUI/gpui-kit elements and `Cargo.lock` records the
  pinned GPUI/gpui-kit revisions

### Requirement: Cargo workspace with clear crate boundaries
The repository SHALL use a Cargo workspace at its root with single-purpose
member crates under `crates/`: `core` (pure domain models, game formats,
fingerprints, safe archive/fs helpers, formatting), `sources` (HTTP client and
the six addon provider clients), `services` (installation detection, addon
scanning/install/update queue, storage, download watcher, ZIP/Git backups),
and `app` (GPUI/gpui-kit UI, controllers, native integrations and the
`wow_butler` binary). Dependencies SHALL be strictly one-way (`core` ←
`sources` ← `services` ← `app`), each crate SHALL declare only the
dependencies it uses, and only `app` SHALL depend on `gpui`/`gpui-kit`.
Domain, source and service code MUST be usable and testable headlessly without
building the app/GPUI crates. Release packaging SHALL live outside the Cargo
workspace in the root `justfile` with configs under `packaging/` and scripts
under `tool/`, not as an extra workspace crate.

#### Scenario: Headless crate tests run without a display or GPUI
- **WHEN** `cargo test -p wow-butler-core -p wow-butler-sources -p
  wow-butler-services` is run in a headless CI job with no display server
- **THEN** domain, source, storage, installation, install/update and backup
  tests compile and pass without building `wow-butler-app` or GPUI/gpui-kit
  and without opening a window

#### Scenario: Dependency boundaries are enforced by Cargo
- **WHEN** the workspace dependency graph is inspected (`cargo tree -p
  wow-butler-core`, `-p wow-butler-sources`, `-p wow-butler-services`)
- **THEN** `core` has no dependencies on `sources`/`services`/`app` or HTTP/
  async/UI crates, `sources` depends only on `core` and HTTP crates,
  `services` depends only on `core`/`sources` and I/O crates, and none of them
  depends on `gpui` or `gpui-kit`/`gpui-component`

#### Scenario: UI changes rebuild only the app crate
- **WHEN** a file under `crates/app/` is edited and `cargo build` is rerun
- **THEN** Cargo rebuilds `wow-butler-app` reusing cached builds of `core`,
  `sources`, `services` and the GPUI dependencies

### Requirement: Off-UI-thread execution and cancellation
Network requests, filesystem scans, fingerprint hashing, archive extraction/creation, directory mirroring, Git subprocesses and scheduled jobs SHALL
run asynchronously off the GPUI foreground thread. Concurrency SHALL be
bounded (parallel downloads by the configured limit, staging/applying
serialized per installation), progress SHALL be reported to the UI, and
operations SHALL be cancellable or cleanly stopped on shutdown without
blocking the UI thread.

#### Scenario: UI remains responsive during slow I/O
- **WHEN** a large addon download, folder scan or backup is in progress
- **THEN** the UI continues to repaint and accept navigation and input while
  progress updates arrive

#### Scenario: Shutdown cancels background work
- **WHEN** the user quits the application while downloads, scans or backups
  are running
- **THEN** running tasks are cancelled or awaited on a background path and the
  process exits without leaving a hung task or corrupt partial output

### Requirement: Error handling and activity reporting
Failures in scans, source calls, downloads, installs, restores, backups and native integrations SHALL
be caught, reported through the activity log and appropriate user-facing notice, and
SHALL NOT panic, crash or corrupt the persisted addon/settings state. Partial failures
(for example one unreachable source) SHALL leave successful results usable and collect warnings.

#### Scenario: Failed download is contained
- **WHEN** an addon download fails or an archive is invalid
- **THEN** the queue item is marked failed with its error, an error entry is
  added to the activity log, staging data is cleaned up, and the app remains
  usable with unchanged installed addons

#### Scenario: Partial source failure
- **WHEN** one source fails during sync, update check or discovery while
  others answer
- **THEN** the other sources' results are used and the failed source is
  reported as a warning/error without aborting the whole operation

### Requirement: Behavioral parity gate
The Flutter implementation SHALL serve as the behavioral oracle until every
capability in this change is verified in Rust. Existing Dart tests SHALL be
ported to Rust with equivalent assertions, and release/removal of the Flutter
app SHALL occur only after the parity checklist covering all capabilities,
data formats and platform behaviors passes.

#### Scenario: Parity checklist controls removal
- **WHEN** a capability is not yet verified against the Flutter reference
- **THEN** the Flutter sources and build remain available as reference and the
  Rust app is not declared the replacement release
