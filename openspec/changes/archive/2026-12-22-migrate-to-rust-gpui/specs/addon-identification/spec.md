## ADDED Requirements

### Requirement: Addon folder scanning
The scanner SHALL enumerate top-level entries of `Interface/AddOns` that are
directories or symlinks, skip names starting with `.`, and for each folder
locate all `.toc` files (case-insensitive extension), selecting the TOC for the
installation's flavor and reading its metadata, file list and dependencies. It
SHALL compute the folder fingerprint when a TOC exists and mark whether the
folder has any TOC at all. Missing or unreadable folders SHALL yield no
entries rather than fail the scan. Results SHALL be sorted case-insensitively
by folder name.

#### Scenario: Scan finds addon folders
- **WHEN** `Interface/AddOns` contains `Details`, `WeakAuras`, a hidden
  `.git` folder and a folder without any TOC
- **THEN** `Details` and `WeakAuras` are scanned with TOC metadata and
  fingerprints, `.git` is skipped and the TOC-less folder has no selected TOC

### Requirement: TOC selection by game flavor
The TOC selector SHALL prefer the flavor-specific TOC (for example
`Name-Cata.toc`, `Name-Mists.toc`, `Name-Wrath.toc`, `Name-Vanilla.toc`,
`Name-TBC.toc`, `Name-Mainline.toc`, `Name-Classic.toc`, `Name-Camelot.toc`)
and fall back to the plain `Name.toc` when appropriate. It SHALL return no
loadable TOC when only TOCs for other flavors exist, and for Forever SHALL
prefer the Camelot TOC then the Forever TOC according to the existing rules.

#### Scenario: Flavor-specific TOC wins
- **WHEN** a folder has both `MyAddon.toc` and `MyAddon-Mists.toc` and the
  installation flavor is Mists Classic
- **THEN** `MyAddon-Mists.toc` is selected

#### Scenario: No loadable TOC
- **WHEN** a folder only has a `MyAddon-Mainline.toc` and the flavor is
  Classic Era
- **THEN** the selector returns no TOC for that folder

### Requirement: TOC parsing
TOC parsing SHALL trim lines, ignore blank lines and `#` comments, parse
`## Key: Value` metadata case-insensitively with the first declaration winning,
and collect non-comment lines as the ordered file list. It SHALL strip WoW UI
escape codes from Title/Notes/Author, ignore unreplaced packager version tokens
starting with `@` (treating them as no version), parse comma-separated
`Interface` versions into integers, and read dependency lists from
`Dependencies`, `RequiredDeps`, `Dep`, `Dependancies` or `Deps` (in that
order) and `OptionalDeps`, splitting on commas and trimming. It SHALL expose
project IDs `X-Curse-Project-ID`, `X-Wago-ID`, `X-WoWI-ID`,
`X-Tukui-ProjectID`, `X-Website`, the TukUI `X-Tukui-ProjectFolders` list, the
`X-Flavor` mismatch flag, and `LoadOnDemand == 1`.

#### Scenario: Metadata and multi-client interfaces
- **WHEN** a TOC contains `## Interface: 110200, 110205`, `## Title: My|r Addon`
  and `## Version: @project-version@`
- **THEN** interfaces are `[110200, 110205]`, title is "My Addon" and version
  is absent

#### Scenario: Dependency aliases
- **WHEN** a TOC declares `## Deps: Foo, Bar` and `## OptionalDeps: Baz`
- **THEN** required dependencies are `["Foo", "Bar"]` and optional
  dependencies are `["Baz"]`

### Requirement: WowUp-compatible folder fingerprints
The app SHALL compute the CurseForge murmur2 folder fingerprint and the MD5
folder fingerprint used by Wago and WowUp Hub. Only files the game client
actually loads SHALL be hashed: the folder's TOCs, `Bindings.xml`, and files
reachable through TOC entries and XML `<Include>`/`<Script file="...">` tags,
with TOC/XML comments removed. Include resolution SHALL be case-insensitive on
case-sensitive filesystems and SHALL stop on invalid path characters
(`|`, control characters) or paths escaping the addon. CurseForge matching
SHALL parse TOC includes per line like the .NET regex, while the MD5 pass SHALL
use multiline matching. Per-file hashes SHALL be sorted, joined and hashed
(the CurseForge file hash is murmur2 with whitespace bytes ignored); folder
hashes SHALL be `murmur2(ascii(joined sorted curse file hashes))` and
`md5(utf8(joined sorted md5 hex hashes))`.

#### Scenario: Only reachable files are hashed
- **WHEN** a folder contains a TOC, referenced Lua/XML files and an
  unreferenced Lua file
- **THEN** the fingerprint hashes the TOC and referenced files and excludes
  the unreferenced file

#### Scenario: Case-insensitive include resolution
- **WHEN** a TOC includes `Core.lua` but the file on disk is `core.Lua`
- **THEN** the include resolves and the file is included in the fingerprint

### Requirement: Source matching in priority order
Sync SHALL match still-unclaimed addon folders through active sources in the
configured source priority order. Each source SHALL be asked to match the
remaining folders using fingerprints and/or TOC project IDs; matches the app
can download take the folders, while website-only matches SHALL only be used
when no downloadable source matched (otherwise remembered as alternatives).
TOC-derived IDs SHALL be used (for example CurseForge project ID, Wago ID,
WoWInterface ID, TukUI ID); sources without fingerprint support may fall back
to TOC name/author matching where implemented (for example CurseForge).
Unidentified folders SHALL become local addons, and source errors SHALL be
reported as warnings without aborting matching of other sources.

#### Scenario: Fingerprint match assigns source
- **WHEN** a folder's fingerprints match a Wago addon and Wago is active
- **THEN** the folder is assigned to the matched Wago addon with its name,
  author, summary, thumbnail, website, source key and latest release

#### Scenario: Website-only match deferred
- **WHEN** CurseForge returns a match whose author disallows third-party
  downloads and Wago returns a downloadable match
- **THEN** the addon is assigned to Wago and the CurseForge entry is kept as
  an alternative

### Requirement: Managed addon reconciliation and preferences
Without rematch, sync SHALL keep managed addons whose folders still exist
(re-reading their current folder names), re-identify stored entries without a
source, entries whose source only allows website downloads (unless a manual
source was chosen), and entries for which a new key/source may now match. It
SHALL preserve stable IDs and per-addon preferences (channel, auto-update,
pinned, ignored, alternatives, manual source, installed metadata) across
rescans, and with rematch SHALL re-identify everything from scratch while
keeping those preferences. Stored website-only assignments not confirmed by a
source SHALL remain as they were. Local addons SHALL refresh display metadata
(title, author, notes, version, website, interfaces) from their TOC on each
sync, while managed addons only refresh TOC interfaces.

#### Scenario: Preferences survive rescan
- **WHEN** an addon is pinned, ignored, has channel Beta and auto-update off,
  and the user runs a normal rescan
- **THEN** the addon keeps its ID, folders and all four preferences

### Requirement: Local, module and external addon classification
Folders that remain unmatched SHALL be added as local addons named by TOC
title (or folder name) with folders, TOC metadata, and external flag. A
folder that is a module of another addon SHALL be attached to the parent's
folder list when its name starts with `<parent>_`, `<parent>-` or `<parent>.`
and it depends on the parent or has `LoadOnDemand = 1`. Local addons SHALL be
marked external when their folder name starts with a known external prefix
(`zygorguidesviewer`, `rxpguides`, `tradeskillmaster_apphelper`,
`weakaurascompanion`) or when manually marked; manual marks SHALL survive
syncs and managed addons SHALL never be marked external. Local addons SHALL
never be updated or installed by the app.

#### Scenario: Module folder joins parent
- **WHEN** `ElvUI_Options` names `ElvUI` in its dependencies and `ElvUI` is
  matched
- **THEN** `ElvUI_Options` is added to `ElvUI`'s folders instead of appearing
  as a separate local addon

#### Scenario: Known external addon
- **WHEN** a TOC-less or unmatched folder is named `ZygorGuidesViewer`
- **THEN** it appears as a local addon marked external

### Requirement: Alternatives and manual relinking
The app SHALL search other active text-search sources by addon name for
managed website-only addons (when `preferDownloadableSource` is on), store hits
with the same normalized name and (when both sides have authors) a shared
author token of at least 3 characters as alternatives with a checked timestamp,
retry failed sources on a later sync (up to 10 searches per sync, results valid
for 7 days), and switch to the first downloadable alternative in source
priority order if it has a release for the addon's channel. Users SHALL be able
to manually assign a source, choose an alternative as primary, find
alternatives on demand, or reset to automatic. Relinking SHALL not reinstall
files: the installed release is recognized by version match when possible,
otherwise the next update installs the current release; the previous source
becomes an alternative and manual assignment SHALL be remembered.

#### Scenario: Choose alternative as primary
- **WHEN** an installed CurseForge addon has a Wago alternative and the user
  selects it as primary
- **THEN** its primary source becomes Wago, CurseForge is kept as an
  alternative, manual source is set, and files on disk are untouched

#### Scenario: Namesake by another author ignored
- **WHEN** a search returns an addon with the same name but an unrelated
  author
- **THEN** it is not stored as an alternative
