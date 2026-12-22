## ADDED Requirements

### Requirement: Compatible data directory and file layout
The app SHALL use the same application support data directory as the Flutter
build (`<app support dir>/data`, for example
`~/.local/share/de.fgehann.wow_butler/data` on Linux, respecting XDG and the
platform equivalents on macOS/Windows). It SHALL store settings in
`<data>/settings.json` and per-installation addon records in
`<data>/addons/<installationId>.json`, plus cache/backups under the same data
root. Existing files from the Flutter app SHALL be read without manual
migration and rewritten compatibly so both implementations can read them
during the transition.

#### Scenario: Existing Flutter data is reused
- **WHEN** the Rust app starts with an existing Flutter
  `~/.local/share/de.fgehann.wow_butler/data/settings.json`
- **THEN** installations, API keys, source priority, preferences and
  per-installation addon records load unchanged without creating a new
  location

### Requirement: Settings schema and defaults
`settings.json` SHALL round-trip the existing schema: `themeMode` (system/
light/dark, default system), `installations`, `selectedInstallationId`,
`sourcePriority` (default [tukui, wago, curseforge, wowup, wowinterface,
github], missing new sources appended to loaded orders), `disabledSources`,
`curseforgeApiKey`, `wagoApiKey`, `githubToken`, `updateCheckMinutes`
(default 360, 0 disables automatic checks), `parallelDownloads` (default 5,
values below 1 fall back to default), `preferDownloadableSource` (default
true), `downloadsDirectory`, `autoUpdate` (default true), `checkOnStart`
(default true), `defaultChannel` (default stable), `backupBeforeUpdate`
(default true), `minimizeToTray` (default true), `zipBackup` and `gitBackup`.
`zipBackup` SHALL default to enabled false, includeAddons true, includeWtf
true, intervalHours 24, retention 10; `gitBackup` SHALL default to enabled
false, branch `main`, includeAddonFiles true, includeWtf true, autoPush false,
intervalHours 24. Unknown/missing fields SHALL fall back to defaults without
losing valid stored fields.

#### Scenario: Round trip settings
- **WHEN** settings with installations, keys, source priority, zip and git
  backup settings are saved and loaded
- **THEN** every field is preserved and `toJson`/`fromJson` is compatible with
  the existing Flutter field names and enum names

#### Scenario: Old priority list gains new source
- **WHEN** a stored `sourcePriority` only lists five sources
- **THEN** GitHub is appended to the loaded priority list

### Requirement: Addon record schema and persistence
Per-installation addon records SHALL round-trip the existing `InstalledAddon`
JSON model: `id`, `name`, `folders`, source/externalId, author, summary,
thumbnailUrl, websiteUrl, installedVersion, installedReleaseId, installedAt,
channel, autoUpdate, ignored, pinned, external, downloadsAllowed,
manualSource, alternatives (source/externalId/name/downloadsAllowed),
alternativesCheckedAt, latestRelease (release id, version, channel,
downloadUrl, releasedAt, fileName, changelogUrl, interfaces, dependencies,
notes, size) and interfaces. Addons SHALL be loaded when an installation is
opened, saved after every mutation/scan/update/restore, and sorted by name
case-insensitively. Unknown fields SHALL be tolerated on load.

#### Scenario: Addon state survives restart
- **WHEN** an addon is pinned, ignored, assigned a channel, has alternatives
  and a latest release, and the app restarts
- **THEN** the addon's record is identical after reload

### Requirement: Atomic and serialized storage writes
Persistence writes SHALL create parent directories, write pretty-printed JSON
(indent 2) to a temp file with flushing, and rename it atomically into place.
Concurrent saves to the same path SHALL be serialized in call order so no
temp-file race or lost rename occurs and no temp file is left behind.
Settings and addon file writes SHALL be durable across crashes (no
half-written file) and the last write SHALL win.

#### Scenario: Concurrent saves do not race
- **WHEN** 20 settings saves are issued concurrently on one path
- **THEN** all complete without error, the last write is stored, and no
  `settings.json.tmp` remains

### Requirement: Corrupt file recovery
If a JSON settings or addon file cannot be parsed, the app SHALL keep the
corrupt file for inspection by renaming it to `<path>.corrupt` and start from
default/empty data instead of crashing. Missing files SHALL yield defaults/
empty lists. Read errors other than format errors SHALL not panic the app.

#### Scenario: Corrupt settings file
- **WHEN** `settings.json` contains invalid JSON
- **THEN** it is renamed to `settings.json.corrupt` and the app loads default
  settings, continuing to start

### Requirement: Settings UI
The Settings page SHALL provide cards for: "WoW-Installationen" (list, scan
for installations, add via folder picker, remove with confirmation);
"Updates" (auto-update toggle with pinned/ignored hint, check on start,
WTF backup before updates with target folder hint, check interval choices
including 60/360/1440 minutes and manual 0, parallel downloads choices
including 1/2/3/5/10, default channel choices Stable/Beta/Alpha);
"Quellen" (API key fields for CurseForge, Wago, optional GitHub with
validation/hints and help links, source enable toggles and priority
reordering, "Auf andere Quellen ausweichen" toggle, browser downloads
directory picker); "Backup" (ZIP enable/destination with picker, interval and
retention, scope include addons/WTF, Git enable/repository with picker,
remote and branch, include addon files, include WTF, auto push, interval,
restore shortcut and "Backup erstellen" action); and "System" (appearance
segmented Hell/Dunkel/System, minimize-to-tray toggle with tray-availability
hint, data folder path with "Öffnen", "Einrichtung erneut starten" with
"Starten"). Changing any setting SHALL apply immediately and persist.

#### Scenario: Changing parallel downloads applies to next tasks
- **WHEN** the user changes "Parallele Downloads" from 5 to 2
- **THEN** the setting is saved and subsequent queued downloads use a limit
  of 2

#### Scenario: Tray toggle disabled without host
- **WHEN** no tray host is available on Linux
- **THEN** the minimize-to-tray toggle is disabled and shows the explanation
  about the GNOME AppIndicator/KStatusNotifierItem extension
