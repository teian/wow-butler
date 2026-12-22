## ADDED Requirements

### Requirement: Cargo build and toolchain
The project SHALL build with a pinned Rust toolchain from `mise.toml` (or
explicitly documented stable Rust) via `cargo build --release`, with a
`Cargo.lock` committed for reproducible builds. Workspace dependencies and
toolchain versions SHALL be pinned via root `[workspace.package]`/
`[workspace.dependencies]`/`[workspace.lints]` (edition 2024, resolver 3),
and builds SHALL not require Flutter or the Dart SDK. The application version
SHALL be a plain SemVer version (`MAJOR.MINOR.PATCH`, optional `-PRERELEASE`,
no build number) sourced from the workspace `Cargo.toml` and exposed
consistently to the binary, packaged names and about/version display.

#### Scenario: Debug build and tests
- **WHEN** a developer runs `cargo build`, `cargo test -p wow-butler-core -p
  wow-butler-sources -p wow-butler-services`, and `cargo test -p
  wow-butler-app` after installing the pinned Rust toolchain
- **THEN** the workspace builds, headless crate tests pass without building
  GPUI, and app tests pass without Flutter/Dart installed

### Requirement: just-based task and packaging tooling
Developer and release tasks SHALL be driven by a root `justfile` (not an
`xtask` or other packaging crate in the Cargo workspace). `just` SHALL provide
`check`, `test`, `run` and `package` tasks: `check` runs formatting and clippy;
`test` runs the headless crate tests plus app tests; `run` runs the
`wow_butler` binary; `package` is host-OS only and dispatches to platform
scripts under `tool/` (`package-linux.sh`, `package-windows.ps1`,
`package-macos.sh`), forwarding `--skip-build` and `--archive-only`.
Packaging layouts SHALL be declarative where tools support it
(`packaging/linux/nfpm.yaml`, `packaging/windows/nfpm.yaml`,
`packaging/macos/bundle.sh`). The Cargo workspace MUST contain only the
product crates `core`, `sources`, `services` and `app`.
Developer/packaging tools (`just`, `rust`, `nfpm` 2.49.2, etc.) SHALL be
pinned in `mise.toml` and documented per platform, with `nfpm = "2.49.2"`
pinned for both Linux and Windows; packaging SHALL NOT require Flutter, Dart,
Python, Inno Setup or WiX/.NET. Windows-only packaging helpers (built-in
Windows PowerShell `powershell.exe` and nFPM MSI/MSIX) SHALL be required only
on Windows packaging hosts/CI, never for regular builds, tests or packaging on
Linux/macOS; the `justfile` SHALL configure `windows-shell`/invoke built-in
`powershell.exe` on Windows.

#### Scenario: Packaging lives outside the Cargo workspace
- **WHEN** the workspace members in root `Cargo.toml` are inspected
- **THEN** only `crates/core`, `crates/sources`, `crates/services` and
  `crates/app` are members; packaging is implemented by `justfile`, `tool/`
  scripts and `packaging/` configs with pinned tool versions in `mise.toml`

#### Scenario: just task entry points
- **WHEN** a developer runs `just check`, `just test`, `just run` or `just
  package` on Linux, Windows or macOS
- **THEN** the corresponding check/test/run or host-OS packaging recipe runs
  and `just package --archive-only`/`--skip-build` are forwarded to the
  platform script

#### Scenario: Minimal toolchain dependencies
- **WHEN** a developer follows the setup instructions on a platform
- **THEN** only `just`, Rust and the platform packaging tools (`nfpm` ≥ 2.49.2
  + `tar`/`sha256sum` on Linux; OS-provided `powershell.exe` + `nfpm` ≥ 2.49.2
  on Windows; Xcode CLT
  `ditto`/`hdiutil`/`shasum` on macOS) are required, with no Inno Setup,
  WiX/.NET, Python or extra Rust packaging crate needed

### Requirement: Application identity and binary naming
The built executable SHALL keep the name `wow_butler` (with `.exe` on
Windows), Linux application id `de.fgehann.wow_butler`, macOS bundle
`wow_butler.app`, and the existing desktop entry/icon assets so desktop
integration continues and installer upgrades replace the Flutter build where
the installer identity allows (Linux packages, macOS app, WiX MSI via shared
UpgradeCode; old Inno Setup migration documented separately).

#### Scenario: Linux package replaces old build
- **WHEN** the Rust RPM is installed over the previous Flutter RPM
- **THEN** `/usr/bin/wow_butler` launches the Rust app, the desktop entry
  `de.fgehann.wow_butler.desktop` still resolves, and the existing user data
  directory is used

### Requirement: Windows MSI identity, versioning and migration
The nFPM-generated Windows MSI SHALL use the same UpgradeCode as the previous
WiX MSI (`19C7E1D8-478D-48A7-807F-EE8673CF7A25`) and default to per-machine
installation in the existing Program Files location with Start Menu shortcut,
icon and license, so existing WiX MSI installations upgrade in place. Its MSI
ProductVersion SHALL map SemVer exactly like the previous packaging script
(numeric `MAJOR.MINOR.PATCH` taking the first three components and dropping a
prerelease suffix, via nFPM's MSI version override), while artifact filenames
and the app version retain the full display SemVer string. Inno Setup
`setup.exe` SHALL be dropped; old Inno Setup installs are not auto-upgraded
and documentation SHALL instruct uninstalling the old setup before installing
the MSI, without touching the app data directory.

#### Scenario: Upgrade from old WiX MSI
- **WHEN** the Rust MSI with a newer version is installed over the old Flutter
  WiX MSI
- **THEN** Windows Installer recognizes the shared UpgradeCode and upgrades
  in place, keeping the existing user data directory

#### Scenario: Prerelease MSI version
- **WHEN** packaging version `1.5.0-beta.1`
- **THEN** the MSI ProductVersion/override is numeric `1.5.0`, the filename
  contains `1.5.0-beta.1`, and the app reports `1.5.0-beta.1`

#### Scenario: Migration from Inno Setup
- **WHEN** a user has the old Inno Setup `setup.exe` installed and runs the
  MSI without uninstalling it
- **THEN** the MSI does not silently upgrade the Inno install; the README
  documents uninstalling the old setup first, and the user data in the app
  support directory remains intact

### Requirement: Packaged artifacts
The packaging tooling SHALL produce, on the respective target OS, the
following artifact matrix in `dist/` with SHA-256 checksums (the Windows
artifact set intentionally replaces the former Inno Setup `setup.exe` with
the nFPM MSI):
Linux portable `wow-butler-<version>-linux-<arch>.tar.gz`, `.deb`, `.rpm`
and `.pkg.tar.zst` installed under `/usr/lib/wow-butler` with a
`/usr/bin/wow_butler` launcher, desktop entry, icons and license; Windows
portable `wow-butler-<version>-windows-<arch>.zip` plus an MSI produced by
nFPM's MSI packager `wow-butler-<version>-windows-<arch>.msi` (stable
product/upgrade identity, install folder, Start Menu shortcut, icon and
license; optional `.msix` from the same nFPM config only when a
publisher/signing certificate is configured, never required in release CI);
macOS `.dmg` and `.zip` containing `wow_butler.app` (universal Intel+Apple
Silicon by default, or single arch when configured). Release CI SHALL produce
Linux x64, Windows x64 and macOS universal artifacts (matching the current
release matrix); other architecture names (`x64`, `arm64`) are produced when
built on a matching host/configuration. The `just package` task and platform
scripts SHALL support rebuilding from existing artifacts and archive-only
mode, and SHALL verify the version format and architecture naming (`x64`,
`arm64`, `universal`). Linux packages SHALL declare the actual GPUI runtime
dependencies and recommend `git` and a portal/file-dialog package instead of
GTK 3 where GTK is no longer required.

#### Scenario: Linux packaging
- **WHEN** `just package` runs on Linux after a release build
- **THEN** `dist/` contains the portable tar.gz, deb, rpm and Arch packages
  plus their SHA-256 files, with the binary named `wow_butler` and launcher
  at `/usr/bin/wow_butler`

#### Scenario: Windows and macOS artifacts
- **WHEN** `just package` runs on Windows or macOS
- **THEN** the Windows portable zip + nFPM MSI (no setup.exe/Inno/WiX) or
  macOS DMG/zip files are produced with version/architecture in their names
  and matching checksums; optional MSIX is only added when configured with a
  signing/publisher certificate

### Requirement: Signing, notarization and MSIX scope
Release artifacts SHALL remain unsigned and unnotarized, matching the current
Flutter builds; Windows Authenticode signing, Apple Developer ID signing and
macOS notarization (and macOS App Sandbox) are out of scope. MSIX SHALL be an
optional extra produced only when a publisher/signing certificate is
configured and MUST NOT be required for CI or release artifacts.

#### Scenario: Default release artifacts are unsigned
- **WHEN** a release tag is built in CI
- **THEN** the release contains the Linux archives/packages, Windows portable
  zip + unsigned MSI, and macOS unsigned `.app` DMG/zip without signing steps
  or an MSIX artifact

#### Scenario: MSIX only when signing is configured
- **WHEN** a publisher identity and signing certificate are explicitly
  supplied to the Windows packaging configuration
- **THEN** the Windows packaging script may emit an optional signed `.msix`
  alongside the MSI and portable zip

### Requirement: GPUI runtime prerequisites
Documentation and packaging SHALL document the native libraries required by
GPUI on each platform (for example Linux windowing/graphics libraries and
Wayland/X11 support, macOS frameworks, Windows runtime/VC++ redistributable),
and the app SHALL fail gracefully with a clear message if a required native
component is unavailable rather than silently rendering incorrectly.

#### Scenario: Linux dependency documentation
- **WHEN** a user reads the README/install instructions for a Linux package
- **THEN** the documented runtime dependencies match those declared by the
  packages and no longer instruct installing Flutter or GTK 3-only
  prerequisites

### Requirement: CI build, test and release workflow
GitHub Actions SHALL build and test the Rust app on native Linux, Windows and
macOS runners on push, pull request and manual dispatch, installing the
pinned tools (`just`, Rust, `nfpm`, etc.) via `mise`/setup actions, caching
Cargo dependencies/target artifacts, running formatting/lint checks (for
example `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
warnings`), headless crate tests plus app tests, and packaging the artifacts
per platform with `just package`. Tagged releases (`v*`) SHALL attach the
artifacts to the GitHub release with release notes listing every file,
checksum and install hint as before.

#### Scenario: CI on pull request
- **WHEN** a pull request is opened
- **THEN** the workflow builds, lints, tests and packages on Linux, Windows
  and macOS and uploads the per-platform artifacts

#### Scenario: Release on tag
- **WHEN** a tag matching `v*` is pushed
- **THEN** built packages and checksums are attached to the GitHub release
  with a generated descriptive release note

### Requirement: Remove Flutter tooling after parity
After parity is verified, the repository SHALL remove the Flutter/Dart
application, platform runner directories, Dart build/packaging scripts, tests
and `pubspec` files, update `.gitignore`, `README.md`, `agents.md`,
`mise.toml` and developer docs for the Cargo workflow, and retain only the
licenses/attribution of assets and dependencies that remain shipped. The
resulting repository SHALL contain no Flutter/Dart build dependency.

#### Scenario: Clean post-migration repository
- **WHEN** the migration is complete
- **THEN** a clean checkout builds the app with the documented Cargo command
  and `rg --files` shows no Dart/Flutter sources, pubspec or Flutter CI steps
