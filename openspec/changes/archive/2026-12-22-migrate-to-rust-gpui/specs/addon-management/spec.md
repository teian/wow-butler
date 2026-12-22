## ADDED Requirements

### Requirement: Update checking and release selection
For managed addons the app SHALL refresh current release data per source
(batched where supported) and choose the newest release accepted by the
addon's channel: Stable accepts Stable, Beta accepts Stable/Beta, Alpha
accepts all; newest is determined by release date, then stability order when
dates are missing. An addon SHALL be updatable when it is managed, has a
latest release newer than the installed release (or a differing release
identity), is not pinned and not ignored; updates whose release has no
download URL or whose source disallows downloads SHALL require the website.
Automatic updates SHALL additionally require the addon's `autoUpdate` flag
and global auto-update. Changing an addon's channel SHALL trigger a fresh
check. Source failures SHALL produce warnings while other sources update.

#### Scenario: Channel acceptance
- **WHEN** an addon on Beta has releases Stable 1.0, Beta 1.1 and Alpha 1.2
- **THEN** Beta 1.1 is selected as its latest release

#### Scenario: Pinned addon still shows update but does not update
- **WHEN** a pinned addon has a newer release
- **THEN** the release is shown but the addon is excluded from manual batch
  and automatic updates

### Requirement: Update planning with fresh source data
Before updating or reinstalling, the app SHALL fetch the addon's current
remote record from its source by external ID for the installation flavor and
resolve the newest release for its channel, so short-lived download URLs are
fresh. Without force, if the resolved release ID equals the installed release
ID the update SHALL be a no-op that records the latest release; with force
(reinstall) it SHALL reinstall the current release. Missing source
availability, missing remote addon or missing flavor release SHALL raise a
German error naming the addon/source/flavor.

#### Scenario: Up-to-date check avoids download
- **WHEN** the source returns the same release ID as installed and force is
  false
- **THEN** no download occurs and the addon's latest release is marked
  up to date

### Requirement: Safe staging, download and archive extraction
Downloads SHALL be staged in `.wow-butler-staging/<id>` under the
installation's `Interface` folder (same filesystem as AddOns) and extracted
into a staging subfolder without touching AddOns; staging SHALL be discarded
on failure and after apply, and the staging root removed when empty.
Downloads SHALL report progress 0–0.8 (0.8 for a local archive file) and
extraction to 0.85. Zip extraction MUST write only regular files, skip
symlinks/directories, normalize backslash entry names to nested paths, and
skip entries escaping the extraction root (zip-slip protection). Extraction
SHALL return addon folders using these rules: ignore `__MACOSX` and dot
folders; a loose `.toc` at the archive root wraps all files into a folder
named after the TOC base name (stripping flavor suffixes such as `-Mainline`,
`-Classic`, `-Camelot`, `-Forever`); a single wrapper folder without a TOC is
unwrapped; folders are renamed to their TOC base name when the folder is
named after the release; only folders containing a TOC count. An empty result
SHALL be an error. Moving folders into AddOns SHALL use rename and fall back
to recursive copy on cross-device errors.

#### Scenario: Backslash archive entries become nested paths
- **WHEN** an addon zip contains `AtlasLootClassic\\AtlasLoot.lua`
- **THEN** extraction writes `AtlasLootClassic/AtlasLoot.lua` as a nested
  file, not a flat filename containing a backslash

#### Scenario: Zip-slip entry skipped
- **WHEN** an archive contains an entry `../outside.lua` or an absolute path
- **THEN** that entry is not written outside the staging extraction folder

#### Scenario: Loose root TOC wrapping
- **WHEN** an archive has TOC and Lua files directly at its root
- **THEN** they are wrapped into a folder named after the TOC base name and
  returned as one addon folder

#### Scenario: Failed extraction cleans up
- **WHEN** extraction finds no addon folders or fails mid-way
- **THEN** the staging folder is deleted and AddOns is unchanged

### Requirement: Apply installation, folder ownership and dependencies
Applying a prepared release SHALL remove the addon's previous folders and
any folders with the new names, move staged folders into `AddOns` (reporting
progress 0.95), and create or update the installed addon record: stable ID
for an existing addon or new ID, `installedVersion` from the release,
installed release ID, installed timestamp, source/key, metadata,
`downloadsAllowed`, requested or existing/default channel, preserved
auto-update/ignore/alternatives/manual-source/metadata, pinned false after an
update, folder order with the parent folder first, and other addons losing
claimed folder names (dropping entries with no folders left). Required
dependencies of the release SHALL be installed recursively from the same
source when not already present/visited, inheriting the channel; a failing
dependency SHALL NOT discard the main addon record or files. After install the
list SHALL be sorted by name case-insensitively and persisted. Installations
started from Discover SHALL track per-addon progress and log success/failure.

#### Scenario: Update preserves preferences
- **WHEN** an installed addon with channel Beta, ignored true and an
  alternative source is updated
- **THEN** the updated record keeps its ID, channel, ignored flag, alternative
  list and manual source, resets pinned, and records the new version

#### Scenario: Dependency installed automatically
- **WHEN** a CurseForge release declares a required dependency that is not
  installed and has a release for the channel
- **THEN** the dependency is downloaded and installed as well, and both appear
  in the addon list

#### Scenario: Dependency failure does not lose main addon
- **WHEN** installing a required dependency fails
- **THEN** the main addon remains recorded and installed and the failure is
  handled without removing it

### Requirement: Parallel update queue and limiter
Installs and updates SHALL run downloads in parallel up to the configured
`parallelDownloads` limit (default 5, minimum 1, re-read when tasks start)
while moving/applying into AddOns and mutating the persisted addon list run
serially in submission order. The update queue SHALL show each queued addon's
stage (waiting, downloading, extracting, done, failed), progress, target
version and error; reinstall SHALL run with force; before an update run the
WTF folder SHALL be backed up once (by default ZIP with scope WTF only,
`vor-update` suffix, skipped when unchanged) when `backupBeforeUpdate` is
enabled, and the backup message recorded; the queue SHALL be clearable only
when all items are finished. Concurrent saves/loads SHALL NOT overwrite each
other; failures SHALL mark the item failed, log an error, and free the
concurrency slot.

#### Scenario: Parallel downloads are bounded
- **WHEN** six updates are queued with `parallelDownloads = 2`
- **THEN** at most two downloads run at once while all six eventually apply
  serially and persist without lost updates

#### Scenario: Pre-update WTF backup
- **WHEN** an update run starts with `backupBeforeUpdate` enabled and WTF
  data changed since the last WTF backup
- **THEN** a ZIP archive with a `vor-update` suffix is created once for the
  run and its path/filename is shown as the backup message

### Requirement: Uninstall, reassign and per-addon preferences
Uninstalling SHALL delete all owned folders of the addon from
`Interface/AddOns` and remove its record, supporting single and batch actions
with confirmation and logging. The app SHALL persist changes for pin,
ignore, auto-update, channel, local external marking (managed addons
unaffected), manual source assignment, selecting a primary alternative,
resetting manual source (followed by rescan) and searching alternatives on
demand. Manual assignments and alternatives SHALL survive rescans; batch
operations SHALL apply to all selected addons and use `all`/`any` semantics
for toggles.

#### Scenario: Batch uninstall
- **WHEN** two addons are selected and the user confirms uninstall
- **THEN** both addons' folders are deleted, both records are removed and a
  single activity entry reports the batch

#### Scenario: Reset manual source
- **WHEN** an addon manually assigned to a source is reset to automatic
- **THEN** its `manualSource` flag is cleared and the rescan may choose a
  downloadable fallback again

### Requirement: My Addons operations
The My Addons page SHALL support searching by addon name, author or folder,
filtering by all/updates/pinned/ignored/external/website-only, selecting
rows and batch update/pin/ignore/uninstall/clear, updating individual rows,
reinstalling (repairing modified files), opening addon detail, scanning for
addons (including rematch) and installing a loose addon ZIP from the scan
menu. Row actions and status pills SHALL reflect update availability, pinned/
ignored/external/website-only status and active queue progress.

#### Scenario: Search and filters combine
- **WHEN** the user types "weak" in the filter box and selects "Updates"
- **THEN** only updatable addons whose name, author or folder contains
  "weak" (case-insensitive) are listed
