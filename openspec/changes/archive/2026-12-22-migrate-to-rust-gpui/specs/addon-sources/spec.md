## ADDED Requirements

### Requirement: Source registry, priority and availability
The app SHALL provide six sources: CurseForge, Wago, WowUp Hub, TukUI,
WoWInterface and GitHub. The stored source priority order SHALL default to
TukUI, Wago, CurseForge, WowUp Hub, WoWInterface, GitHub, and SHALL be
preserved/updated from settings (new sources appended to existing orders).
Sources disabled in settings or unavailable SHALL be excluded from active
sources. Each source SHALL report availability: CurseForge requires a Core API
key (empty → missing-key reason; UUID-shaped author token → wrong-key-type
reason), Wago requires an access key of at least 20 characters, GitHub token is
optional, and the others require no authentication. Matching, primary source
selection, downloadable fallback and Discover SHALL use the priority order.

#### Scenario: Missing CurseForge key
- **WHEN** no CurseForge API key is configured
- **THEN** CurseForge is unavailable with the German message pointing to
  Einstellungen → Quellen and is not queried while other sources remain active

#### Scenario: Author token rejected
- **WHEN** the CurseForge key is a UUID authors token
- **THEN** CurseForge reports the author-token error and requires a Core API
  key from console.curseforge.com

### Requirement: CurseForge source
The CurseForge source SHALL use the Core API at `https://api.curseforge.com`
(game id 1) with the configured `x-api-key`, featured/search/browse with
flavor-specific `gameVersionTypeId` and optional category id, batch mod
lookup, file/fingerprint matching (`POST /v1/fingerprints/1`), TOC
`X-Curse-Project-ID` matching, and name/author fallback (including known
folder slugs and release-shipped folder checks). It SHALL map the stored
release file, modules, dependencies, download URL and distribution
permission (`downloadsAllowed`). API and download requests SHALL send the
pinned current-chrome `browserUserAgent` first; downloads SHALL resolve a
fresh download URL from the download-url endpoint and fall back to the stored
release URL (or use the stored URL when no key is configured), and SHALL offer
the WowUp-CF user agent as a second attempt with the exact format
`WowUp-Client/<version> (<osType>; <osRelease>; <osArch>; CF;  +https://wowup.io)`
(two spaces after `CF;`), with version/OS/arch derived per the existing
constants. Authors' distribution opt-outs SHALL mark the addon website-only
where applicable.

#### Scenario: Browser then WowUp download fallback
- **WHEN** a CurseForge CDN download is rejected with the browser user agent
- **THEN** the app retries the download with the WowUp-CF user agent and
  succeeds if the CDN accepts it

#### Scenario: Fingerprint match with modules
- **WHEN** a folder fingerprint matches a CurseForge file with modules
  `Foo` and `Foo_Options`
- **THEN** both on-disk folders are claimed by that mod and the release is
  recorded as installed

### Requirement: Wago source
The Wago source SHALL use `https://addons.wago.io/api/external` with a Bearer
access key, map flavors to Wago game versions (retail, classic, bc, wotlk,
cata, mop, forever), and support popular/featured, search, batch recent lookup
(`addons/_recents`), match (`addons/_match` with folder name, MD5 fingerprint
and optional `X-Wago-ID`), addon details (`addons/<id>`), and authenticated
downloads through the source's download request. Availability SHALL require
an access key and missing/short keys SHALL report the German key message.

#### Scenario: Wago match by MD5 hash or ID
- **WHEN** `addons/_match` returns an addon for a folder whose MD5 hash or
  `X-Wago-ID` matches
- **THEN** the folder is assigned to the Wago addon with its release and
  channel information

### Requirement: WowUp Hub source
The WowUp Hub source SHALL use `https://hub.wowup.io` without authentication,
map flavors to `retail`, `classic`, `burningCrusade`, `wotlk`, `cata`,
`mists` and `forever`, and support featured (`addons/featured/<game>` with
count/recent), search, batch lookup (`addons/batch/<game>`), by-id lookup,
MD5 fingerprint matching (`addons/fingerprint` preferring releases targeting
the client flavor) and details from addon releases/screenshots/topics.

#### Scenario: WowUp fingerprint matching
- **WHEN** a folder's MD5 fingerprint matches a WowUp Hub release targeting
  the installation's flavor
- **THEN** the addon is matched with its release and folder list

### Requirement: TukUI source
The TukUI source SHALL use `https://api.tukui.org/v1/addons` without
authentication, cache the listing for 2 minutes (download URLs are signed per
request), filter addons by flavor-compatible patch version, support
search/get-by-id/get-many, and match folders by `X-Tukui-ProjectID` or primary
directory name, claiming sibling directories from API metadata and
`X-Tukui-ProjectFolders`; installed version comparison SHALL ignore a leading
`v`/`V`. It SHALL support direct ElvUI/Tukui downloads with the app user agent
where required.

#### Scenario: Match ElvUI by project ID
- **WHEN** a folder TOC contains `X-Tukui-ProjectID` matching an ElvUI entry
  and the installation flavor has a compatible patch
- **THEN** the addon is matched and all owned TukUI folders are claimed

### Requirement: WoWInterface source
The WoWInterface source SHALL use the public Minion API at
`https://api.mmoui.com/v3/game/WOW` without a key, cache `filelist.json` for
15 minutes, support featured (top 60 by monthly downloads), search (name or
author substring, top 50 by total downloads), details via
`filedetails/<ids>.json`, and matching via TOC `X-WoWI-ID` plus the listing's
folder names. Compatibility SHALL map listing UICompatibility versions to
flavors, treat listings without compatibility entries as Retail only, and
never report Forever as compatible. Downloads SHALL use the WowInterface CDN
download endpoint.

#### Scenario: Forever has no WoWInterface addons
- **WHEN** browsing WoWInterface for a Forever installation
- **THEN** no WoWInterface addons are returned as compatible

### Requirement: GitHub source
The GitHub source SHALL use `https://api.github.com/repos` with optional
Bearer token, accept `owner/repo` and GitHub repository URLs (including known
project sites), and NOT support free-text catalog search (text search only
resolves a repo reference). It SHALL fetch repo metadata and up to 10
releases, skip drafts, pick the newest stable and newest prerelease asset per
flavor (excluding unsuitable assets), map prereleases to Beta channel, use
stargazers as download count, and fetch release README for details. Matching
SHALL only recognize known GitHub-only addon folders and existing repos with a
release for the flavor, and SHALL recognize an installed release by TOC
version unless the TOC was built for another flavor.

#### Scenario: Repository URL resolves
- **WHEN** the user searches for `https://github.com/owner/repo` or
  `owner/repo`
- **THEN** the GitHub repo is resolved and listed if accessible

#### Scenario: No build for the installation flavor
- **WHEN** a GitHub repo has no release asset compatible with the current
  flavor
- **THEN** the repo yields no releases for that flavor and is not used for
  matching or updates

### Requirement: Shared HTTP and description behavior
All sources SHALL share one HTTP client with a 30-second request timeout,
UTF-8 JSON parsing, `User-Agent: wow-butler/<version> (+https://github.com)`
where not overridden, streaming downloads with Content-Length progress, and
German error messages for timeouts, unreachable hosts, client errors, HTTP
status errors and invalid JSON. API keys/tokens SHALL NOT appear in logs or
activity messages. Remote descriptions SHALL be built from Markdown or HTML:
images collected from screenshots and embedded URLs, headings dropped, bullet
items turned into up to 8 features (max 180 characters each), remaining lines
into up to 4 paragraphs (max 700 characters each), and at most 10 unique
screenshots.

#### Scenario: Source timeout reported in German
- **WHEN** a source request to `api.example.invalid` times out
- **THEN** the error reports a timeout in German without leaking headers or
  keys

#### Scenario: Description extraction limits
- **WHEN** a CurseForge or Wago description contains headings, 12 bullets and
  6 paragraphs
- **THEN** the details contain at most 8 features, 4 paragraphs, no headings
  and up to 10 unique screenshot URLs
