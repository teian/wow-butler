## ADDED Requirements

### Requirement: Automatic WoW client detection
The app SHALL scan well-known locations for WoW client folders and detect
supported client types by folder name: `_retail_`, `_ptr_`, `_xptr_`,
`_beta_`, `_classic_`, `_classic_ptr_`, `_classic_beta_`, `_classic_era_`,
`_classic_era_ptr_`, `_anniversary_`, `_forever_`. Search roots SHALL cover
Windows drive letters C–J under `Program Files (x86)\World of Warcraft`,
`Program Files\World of Warcraft`, `\World of Warcraft`, `\Games\World of
Warcraft` and `\Battle.net\World of Warcraft`; macOS `/Applications/World of
Warcraft` and `~/Applications/World of Warcraft`; and Linux native `~/.wine`,
`~/Games/battlenet`, `~/Games/battle-net`, `~/Games/world-of-warcraft`,
subdirectories of `~/Games`, Bottles (`~/.local/share/bottles/bottles` and
Flatpak `~/.var/app/com.usebottles.bottles/data/bottles/bottles`), and Steam
Proton `compatdata/*/pfx` under both `~/.local/share/Steam/steamapps` and
`~/.steam/steam/steamapps`, each with `drive_c/Program Files (x86)/World of
Warcraft` and `drive_c/Program Files/World of Warcraft`.

#### Scenario: Detect client in Steam Proton prefix
- **WHEN** a prefix contains `drive_c/Program Files (x86)/World of
  Warcraft/_retail_` with `Interface` or `WTF` or a WoW executable
- **THEN** detection returns a Retail installation for that client path

#### Scenario: Detect multiple client folders
- **WHEN** a WoW root contains `_retail_`, `_classic_era_` and
  `_anniversary_` client folders
- **THEN** all three are returned, sorted by client type order, with their
  corresponding client types and default flavors

### Requirement: Client validation and metadata resolution
A directory SHALL be accepted as a client only when its name matches a known
client folder and it looks like a client: it contains `.flavor.info`, an
`Interface` directory, a `WTF` directory, a `wow*.exe` file, or a `World of
Warcraft*.app` bundle. The client path SHALL be canonicalized through symlinks
(falling back to normalized absolute path). The app SHALL read `.flavor.info`
to obtain the Battle.net product code (second non-empty line) and `.build.info`
(pipe-separated table with `Product` and `Version` columns) to obtain the game
version. The flavor SHALL be derived from the version's major/minor numbers
(major 1 with minor ≥ 60 → Forever, major 1 otherwise → Classic Era, 2 → TBC,
3 → Wrath, 4 → Cataclysm, 5 → Mists, otherwise Retail), falling back to the
client type's default flavor when no version can be read.

#### Scenario: Version and flavor from build info
- **WHEN** `.flavor.info` names product `wow_forever` and `.build.info` has
  version `1.60.0.12345` for that product
- **THEN** the installation reports game version `1.60.0.12345` and flavor
  Forever

#### Scenario: Missing version falls back to client type
- **WHEN** a `_classic_` client has no readable `.build.info`
- **THEN** the installation uses the Classic client type's default flavor
  (Mists Classic)

### Requirement: Stable installation identity and deduplication
Installation IDs SHALL be the SHA-1 hex digest of the normalized absolute
client path (lower-cased on Windows). On Windows macOS and Linux, two paths
resolving to the same physical directory through symlinks SHALL be treated as
the same installation; deduplication SHALL prefer the explicitly preferred
ID, then an entry whose stored path is already canonical, then the first
seen.

#### Scenario: Symlinked routes collapse to one installation
- **WHEN** `~/.steam/steam` is a symlink to `~/.local/share/Steam` and both
  roots yield the same `_retail_` client
- **THEN** detection/merge returns one installation with the canonical path

### Requirement: User-selected installation paths
The app SHALL accept a user-chosen folder that is a WoW root, a client
folder, or an `Interface`/`AddOns` subfolder, walk up to the client folder
when necessary, and resolve all clients under the chosen root. Added
installations SHALL persist label, path, client type, flavor and detected
game version; users SHALL be able to remove an installation (with
confirmation) and rescan/reselect. Settings SHALL keep a selected installation
ID and fall back to the first installation when the ID is missing.

#### Scenario: Choosing an AddOns folder
- **WHEN** the user selects `.../_retail_/Interface/AddOns`
- **THEN** the app resolves and adds the `_retail_` client installation

### Requirement: Installation paths and backup slugs
Each installation SHALL expose its `Interface/AddOns`, `Interface` and `WTF`
paths relative to the client folder. Its backup slug SHALL be the client type
name (for example `retail`, `classicEra`, `forever`) and its legacy slug
`<clientType>-<first 8 chars of id>`; backup discovery SHALL recognize both
the current and legacy folder naming schemes. The installation JSON SHALL
round-trip `id`, `label`, `clientPath`, `clientType`, `flavor` and
`gameVersion` compatibly with the existing `settings.json`.

#### Scenario: Backup folder migration
- **WHEN** an existing backup root contains a legacy folder named
  `retail-ab12cd34` for this installation
- **THEN** archives in it are recognized and moved into the `retail` folder
  when writable

### Requirement: Installation management UI
Settings SHALL show a "WoW-Installationen" card with the detected/managed
installations, a "Suche…"/"Erneut suchen" scan action, an "Hinzufügen" folder
picker action, a refresh action for detected installations, and a remove
action with confirmation. The sidebar SHALL let the user switch the active
installation, and the onboarding flow SHALL detect installations and let the
user add one manually, select sources/API keys and scan addons.

#### Scenario: Remove installation with confirmation
- **WHEN** the user removes an installation in settings and confirms
- **THEN** it is deleted from settings and no longer appears in the selector
  or status bar
