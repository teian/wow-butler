## ADDED Requirements

### Requirement: Website-only detection and messaging
An addon SHALL be treated as website-only when its source reports that the
author disallows third-party downloads (`downloadsAllowed = false`) or when
the release has no download URL / the source only offers a website download.
Direct download/install SHALL be refused with the German message "Der Autor
erlaubt keine direkten Downloads über Drittanbieter-Programme. Lade die Datei
über die Website herunter; WoW Butler installiert sie danach." The UI SHALL
surface website-only addons as notices, a "Nur Website" filter/count on My
Addons, a website-only badge/action and explanatory dialog/notice on detail
views and update actions. Automatic fallback to another downloadable source
SHALL follow the settings and manual-source rules from addon-identification.

#### Scenario: Block direct download
- **WHEN** an install/update is attempted for a release with a disallowed
  download or empty URL
- **THEN** it fails with the German website-only message and no download is
  attempted

#### Scenario: Website-only filter
- **WHEN** the installation contains managed addons that cannot be downloaded
- **THEN** My Addons shows the website-only notice with a shortcut that
  filters to those addons and hides the filter pill when the count is zero

### Requirement: Browser download watcher
The website-install dialog SHALL open the source's website download URL in
the default browser immediately, watch the configured downloads directory (or
system downloads directory when unset) with a 1-second poll, and detect a new
`.zip` archive that was not present in the initial folder snapshot (compared
by path and size/modification snapshot, not modification time alone). A file
counts only when its size is non-zero and unchanged between two consecutive
polls. Candidate matching SHALL prefer exact expected filename matches
(case-insensitive, allowing browser duplicate suffixes ` (1)`, `(2)`, `-1`
before `.zip`), then new zips whose normalized basename (lowercase, removing
non-alphanumerics) contains the normalized addon name, and when no expected
filename is known any new `.zip`. Watching SHALL stop on dialog close/cancel
and when installation starts.

#### Scenario: Duplicate filename from browser
- **WHEN** the expected release filename is `Details-1.0.zip` and the browser
  saves `Details-1.0 (1).zip`
- **THEN** the watcher recognizes and installs the downloaded file once its
  size stops changing

#### Scenario: Unrelated new zip ignored when expected name is known
- **WHEN** a new `OtherAddon.zip` appears while waiting for
  `Details-1.0.zip` and its name does not mention the addon
- **THEN** it is not installed automatically

#### Scenario: Partial download not accepted
- **WHEN** a new zip is still growing between polls
- **THEN** the watcher waits until two consecutive polls report the same size

### Requirement: Manual archive installation
The website-install dialog SHALL show the watched folder, let the user browse
for a downloaded `.zip` manually, warn with a confirmation when the chosen
file name does not match the expected release filename (explaining what was
expected and chosen, and offering "Installieren"), and install the chosen
archive as the specified addon release and channel. After a successful
install the dialog SHALL close; after a failure it SHALL return to waiting and
resume watching (re-arming the watcher even for the same directory).
Installation from a local archive SHALL copy the file into staging, use the
same safe extraction/validation rules as downloaded archives, and apply the
release metadata/record as a normal install.

#### Scenario: Wrong manually chosen file requires confirmation
- **WHEN** the expected file is `Details-1.0.zip` and the user picks
  `Details-1.0-beta.zip`
- **THEN** a confirmation dialog warns about the mismatch and only installs
  after the user confirms

#### Scenario: Retry after failed archive
- **WHEN** installation of the picked archive fails
- **THEN** the dialog shows the failure in the activity log, returns to the
  waiting phase and continues watching the folder

### Requirement: Install loose addon archive
My Addons SHALL allow installing an addon from a local ZIP archive without a
selected source/release (for example an addon downloaded from a website or
exported by another manager). The archive SHALL be extracted safely via
staging into `Interface/AddOns`, replacing folders of the same name, and the
installation SHALL rescan and identify the resulting folders through normal
source matching/local classification; empty archives SHALL fail in German.

#### Scenario: Loose archive identified after rescan
- **WHEN** the user installs a local ZIP of a CurseForge addon via the scan
  menu
- **THEN** the folders are extracted into AddOns, a rescan matches the addon
  to its source and it appears as managed
