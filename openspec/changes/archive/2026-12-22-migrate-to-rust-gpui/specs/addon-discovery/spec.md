## ADDED Requirements

### Requirement: Parallel multi-source discovery
The Discover controller SHALL query every active source in parallel for the
selected installation's flavor. An empty query SHALL request each source's
featured/popular list; a non-empty query SHALL request search/browse with the
optional category; a query exactly matching a category label or alias SHALL
activate that category and browse with an empty text query. Results SHALL be
merged by round-robin interleaving across sources in priority order, removing
duplicate keys, so each source's top hits appear near the top. Per-source
errors SHALL be recorded without failing other sources. Queries SHALL be
debounced by 350 ms; stale responses from an older generation SHALL be
discarded; changing the installation or source configuration SHALL reload the
empty query.

#### Scenario: Interleaved results
- **WHEN** source A returns [A1, A2] and source B returns [B1]
- **THEN** the visible result order is [A1, B1, A2]

#### Scenario: Category tag search
- **WHEN** the user types "minimap" into the search
- **THEN** the Map & Minimap category is activated and each source browses
  that category with an empty text query

#### Scenario: One source fails
- **WHEN** Wago errors while CurseForge and TukUI return results
- **THEN** CurseForge and TukUI results are shown and the Wago error is
  displayed in the source problems area

### Requirement: Discover categories
The app SHALL define the curated categories with German labels, CurseForge
category IDs and aliases: Aktionsleisten (1018), Auktion & Wirtschaft (1002),
Taschen & Inventar (1009), Bosskämpfe (1014), Buffs & Debuffs (1005), Chat
(1001), Klassen & Rotation (1020), Kampf & Meter (1019), HUDs (1039), Karte &
Minimap (1011), Berufe (1015), PvP & Arena (1004), Quests & Leveln (1013),
Raid-Frames (1037), Tooltips (1055), Einheitenfenster (1016). Category parsing
SHALL match labels and aliases case-insensitively; sources with server-side
taxonomy (CurseForge) SHALL filter by category ID, others SHALL filter results
by keyword matches over name and summary.

#### Scenario: Category filters keyword sources
- **WHEN** the user selects "Taschen & Inventar" and WowUp Hub returns an
  addon whose name/summary mentions "inventory" or "bag"
- **THEN** the addon is shown; one mentioning neither is hidden

### Requirement: Discover page UI
The Discover page SHALL show a title "Entdecken", a contextual subtitle naming
the installation label/version or flavor and explaining repository/category
search, a search input ("Addons auf allen Quellen suchen…") with debounce, a
source filter segmented control ("Alle" plus every enabled source), category
chips, source availability/problem notices, a loading state, and results as
cards in two columns showing thumbnail/initials, name, author, summary,
download count, update date and source badge. Each card SHALL open a remote
detail view; addons can be installed directly from the card/detail with
progress, installed state, and website-only handling.

#### Scenario: Open remote detail
- **WHEN** the user clicks a Discover result card
- **THEN** the remote detail page opens with a back link to "Entdecken"

#### Scenario: Install from Discover
- **WHEN** the user clicks install on a downloadable addon card
- **THEN** a download starts, progress is shown for that addon, and on success
  it appears in My Addons

### Requirement: Remote addon detail page
The remote detail page SHALL display a back link, header with addon media/
initials, name, author, source badge, category and install/update action
(including progress, installed state, website-only button/notice), a
screenshot gallery with loading placeholder and no-screenshots notice, parsed
description (paragraphs and features) with loading state, a metadata card
(downloads, updated date, website), a compatibility card, and release
information. Install action SHALL choose the newest release of the default
channel, falling back to the newest Alpha release when the default channel has
none. Website-only addons SHALL show the explanatory notice and open the
website-install dialog.

#### Scenario: Install release fallback
- **WHEN** the default channel is Stable but an addon only has Alpha releases
- **THEN** the install action uses the newest Alpha release

### Requirement: Installed addon detail page
The addon detail page SHALL show a back link, media/name/author/source/status,
website/open button or website-update button when the update needs the
website, update/reinstall/uninstall actions with queue progress,
"Über Website installieren"/update flow where applicable, and a right column
with management controls (channel, auto-update, pin, ignore, reinstall,
uninstall), source alternatives (current source, alternatives with "als
primäre Quelle"/set-primary, find alternatives, reset manual source, source
assignment dialog) and compatibility card. Tabs SHALL be "Übersicht",
"Changelog" and "Versionen" (Changelog/Versionen only for managed addons).
Overview SHALL show screenshots, description, installed version, download
count, game version, folder chips, dependencies and release notes;
Changelog SHALL load the source changelog asynchronously; Versions SHALL list
known releases/channels and allow choosing the channel.

#### Scenario: Open addon detail tabs
- **WHEN** the user opens an installed managed addon and clicks "Changelog"
- **THEN** the changelog loads from the source and is displayed; local addons
  only show the overview tab

#### Scenario: Switch channel
- **WHEN** the user switches an addon from Stable to Alpha
- **THEN** the channel is persisted and an update check refreshes its latest
  release

### Requirement: Remote media and async details
Thumbnails SHALL load asynchronously with an initials placeholder while
loading or on failure; screenshot galleries SHALL load images asynchronously
with loading/error fallbacks and source attribution/placeholder when no
screenshots exist. Addon details (description, screenshots, category, flavors)
and remote metadata SHALL be fetched lazily, cached per addon/installation/key
for the session, and errors SHALL not crash the page.

#### Scenario: Thumbnail failure
- **WHEN** an addon thumbnail URL fails to load
- **THEN** the initials tile is shown instead of a broken image
