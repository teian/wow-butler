## ADDED Requirements

### Requirement: ZIP backup creation and layout
ZIP backups SHALL be stored per installation under the backup root (configured
`zipBackup.directory`, or `<app data dir>/backups` when unset) in
`<backupRoot>/<installation slug>/<yyyy-MM-dd_HH-mm-ss>[_<suffix>].zip`.
Legacy `<variant>-<id8>` folders SHALL be merged into the current slug folder
when writable and still listed when unmerged. Archives SHALL include the
selected scope: `Interface/AddOns` and/or `WTF`, excluding WoW temporary files
(`*.bak`, `*.old`), relative paths using forward slashes, plus a manifest
`wow-butler-addons.json` containing `installation`, `createdAt`, `scope`
(`addons`, `wtf`), `fingerprint` and the full addon records. Archives SHALL be
written to a `.partial` temp file and renamed into place. Manual/scheduled/
pre-restore/pre-update suffixes SHALL follow the existing naming (`manuell`,
none for scheduled, `pre-restore`, `vor-update`).

#### Scenario: Backup contents and manifest
- **WHEN** a backup with default scope is created
- **THEN** the archive contains the addon files and WTF files (without
  `.bak`/`.old`) at their client-relative paths plus
  `wow-butler-addons.json`, and no `.partial` file remains

### Requirement: Change detection and retention
Before creating a ZIP backup, the app SHALL compute a scope fingerprint: WTF
files hashed by content (MD5), AddOns files by relative path/size/whole-second
modification time, skipping WoW temp files, sorted and SHA-1 hashed. The newest
up to 20 archives with the same scope SHALL be checked for a matching
fingerprint; if unchanged the existing archive SHALL be returned with
`created = false` and no new file written. After scheduled/manual creation the
service SHALL prune only unsuffixed scheduled archives beyond the configured
retention count (keeping the newest `retention`; `0` keeps everything);
suffixed archives SHALL never be pruned. Listing SHALL return archives from
current and legacy folders sorted newest first, deriving creation time from
the filename timestamp or file mtime, plus size.

#### Scenario: Unchanged WTF skipped
- **WHEN** a WTF-only backup is requested twice with no file content changes
  (even if timestamps changed)
- **THEN** the second call reports no new archive and the first archive is
  returned

#### Scenario: Retention preserves manual backups
- **WHEN** retention is 3, five scheduled archives and two suffixed archives
  exist
- **THEN** the two oldest scheduled archives are deleted while both suffixed
  archives remain

### Requirement: ZIP restore with pre-restore snapshot
Restoring a ZIP archive SHALL first create a `pre-restore` snapshot of the
current installation with the restore scope, then extract the archive safely
into `<clientPath>/.wow-butler-restore`, mirror `Interface/AddOns` and/or
`WTF` for the selected scope into the installation (mirror copies new/changed
files, removes files absent from the backup, ignores WoW temp files for WTF,
and preserves excluded files), and delete the staging folder afterwards. The
restore scope dialog SHALL let the user choose "Addons" (`Interface/AddOns`)
and/or "Einstellungen" (`WTF`), show the warning that the game should be
closed and the current state is saved first, and require confirmation.
Manifest addon records SHALL be read from the backup when addons were
restored; the app SHALL commit them, rescan the installation and check
updates afterwards. Failures SHALL be logged and leave a consistent state.

#### Scenario: Restore addons and settings
- **WHEN** the user restores a ZIP backup with both scopes selected
- **THEN** a pre-restore archive is created, AddOns and WTF become exact
  mirror copies of the backup, the manifest addon records are adopted, and
  the installation is rescanned and checked

### Requirement: Git backup repository and commits
Git backups SHALL use the system `git` executable with
`GIT_TERMINAL_PROMPT=0` and a German error when git is missing. The target
repository SHALL be initialized if needed on the configured branch
(`symbolic-ref HEAD`), with `.gitattributes` containing `* -text\n` and
`.gitignore` containing `*.bak\n*.old\n`, and `origin` added or updated from
`remoteUrl`. Each installation SHALL use `<repo>/<slug>/` containing
`Interface/AddOns` (unless `includeAddonFiles` is false, then that tree is
removed), `WTF` (unless `includeWtf` is false, then removed), `addons.json`
(addon records with `latestRelease` cleared) and `installation.json`; legacy
`<variant>-<id>` folders SHALL be migrated/used as a fallback. Mirroring SHALL
exclude nested `.git` directories in addon files and `.bak`/`.old` in WTF.
The app SHALL stage changes, detect no-change runs and return no commit,
otherwise commit with message "Backup `<label>` `<ISO timestamp>`" (or the
provided message) using the repo's configured identity or fallback
`WoW Butler <wow-butler@localhost>`, and return the commit hash. When
`autoPush` is enabled and a remote URL is set, the commit SHALL be pushed with
`git push -u origin <branch>`; push failures SHALL be reported separately from
the commit outcome.

#### Scenario: No changes produces no commit
- **WHEN** a Git backup runs with unchanged AddOns, WTF and addon records
- **THEN** no commit is created and the outcome has no commit hash

#### Scenario: Commit and auto push
- **WHEN** files changed, `autoPush` is on and a remote is configured
- **THEN** a commit is created and pushed to `origin <branch>`, and the
  outcome reports the commit hash and pushed state

### Requirement: Git history, restore and manifest reinstall
Git history SHALL list the most recent 100 commits touching the installation's
slug (or legacy slug) with hash, author date and subject, ordered newest
first. Restoring a commit SHALL first commit the current state with the
message "Stand vor Wiederherstellung von `<short hash>`", then use
`git archive --format=tar <commit> -- <slug>` (legacy slug fallback when the
current slug is absent in that commit), extract safely into
`<clientPath>/.wow-butler-restore`, mirror the selected scope into the
installation and remove staging. Reading the addon manifest at a commit SHALL
use `git show <commit>:<slug>/addons.json` (legacy fallback). The backup page
SHALL offer "Fehlende Addons aus diesem Stand installieren": parse the
manifest, list managed addons whose remote key is not currently installed,
confirm with the count/names (or report "Nichts zu tun"), and install each
missing addon from its source and channel (latest release for the channel)
with bounded parallel downloads, counting successes and logging failures.

#### Scenario: Restore from Git history
- **WHEN** the user restores a commit for AddOns only
- **THEN** the pre-restore commit is created, files are restored from the
  archive using safe extraction, the manifest is adopted, and the
  installation is rescanned and checked

#### Scenario: Reinstall missing addons
- **WHEN** a Git snapshot's manifest contains a managed addon not currently
  installed and its source has a release for its channel
- **THEN** the addon is downloaded and installed from that source

### Requirement: Backups page and controller
The Backups page SHALL show, for the selected installation, a "ZIP-Archive"
card with the backup root, "Ordner öffnen" and "Backup erstellen" actions, a
list of up to 50 archives with formatted creation date, filename, size,
"Wiederherstellen" and delete-with-confirmation; and a "Git-Historie" card
that reports missing git, or an unconfigured repository with a button to open
settings, or the repository path/remote/branch/version with Push (when remote
set) and "Commit erstellen" actions and up to 50 commits with message, date,
short hash, manifest-reinstall and restore actions. Actions SHALL be disabled
while a backup/restore is busy; each run SHALL log activity messages (created,
unchanged, commit hash/pushed, errors), update `lastRunAt` on settings, and
refresh the corresponding list after run/restore.

#### Scenario: Backup list refresh
- **WHEN** the user creates a ZIP backup from the Backups page
- **THEN** an activity success entry is logged, `lastRunAt` is updated and the
  new archive appears in the list
