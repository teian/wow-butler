## ADDED Requirements

### Requirement: Main window and custom title bar
The app SHALL open a frameless desktop window titled "WoW Butler" that draws a
custom 40-pixel title bar with drag-to-move area, the light/dark app icon,
"WoW Butler", a contextual subtitle, a theme toggle button (sun/moon), and
minimize, maximize/restore and close controls. The initial window size SHALL
be 1260x800, minimum size 1040x640, and the window SHALL be centered on first
show. The subtitle SHALL show "Einrichtung" during onboarding, or
"`<installation label>` — `<page name>`" otherwise (Meine Addons, Entdecken,
Backups, Einstellungen, or the open addon's name).

#### Scenario: Startup window geometry and title
- **WHEN** the app starts
- **THEN** a 1260x800 centered window opens with the custom title bar showing
  "WoW Butler" and the current page subtitle, and the window cannot be
  resized below 1040x640

#### Scenario: Subtitle follows navigation
- **WHEN** the user opens an addon detail page for "Details!" in the Retail
  installation
- **THEN** the title bar subtitle shows "Retail — Details!"

### Requirement: Navigation, onboarding and detail views
The app SHALL provide a dark sidebar with "Meine Addons", "Entdecken",
"Backups" and "Einstellungen", showing the current installation selector and
client information. When no installation is configured or the user restarts
onboarding from settings, the onboarding flow SHALL replace the shell. Addon
detail and remote detail pages SHALL have back links to "Meine Addons" or
"Entdecken" respectively. Switching the selected installation SHALL reset
per-installation selection and filters on "Meine Addons".

#### Scenario: First launch without installations
- **WHEN** no WoW installation is configured
- **THEN** the onboarding flow is shown and selecting or detecting an
  installation advances setup to source selection and addon scanning

#### Scenario: Sidebar navigation
- **WHEN** the user clicks "Entdecken" in the sidebar
- **THEN** the Discover page is shown and the sidebar highlights it

### Requirement: My Addons page
The "Meine Addons" page SHALL list the selected installation's addons in a
table with selection checkbox, name/version/author, source badge, game version,
status, and row actions, search/filter pills ("Alle", "Updates", "Gepinnt",
"Ignoriert", and when applicable "Extern" and "Nur Website" with counts),
toolbar actions ("Nach Updates suchen", "Alle aktualisieren (n)" or "Alles
aktuell", scan/rematch menu), a website-only notice with filter shortcut, and a
batch action bar for selected addons (update, pin, ignore, uninstall with
confirmation, clear). Empty states SHALL explain that no addons are installed
or none match the filter.

#### Scenario: Filter and batch action
- **WHEN** the user selects the "Updates" filter and two addon checkboxes
- **THEN** only updatable addons are listed and the batch bar offers update,
  pin, ignore, uninstall and clear for the selection

### Requirement: Update queue panel
The bottom of the shell SHALL show the update queue while items are present:
each queued addon's name, target/current version, stage (waiting,
downloading, extracting, done, failed), progress bar and failure message,
plus a clear action once all items are finished. Progress SHALL update as
downloads/extraction advance and failed items SHALL show their error.

#### Scenario: Queue progress and completion
- **WHEN** an update is queued and progresses through download and
  extraction to completion
- **THEN** its queue row moves from waiting to downloading to extracting to
  done and reaches full progress; on failure it shows failed with the error
  text

### Requirement: Status bar and activity log
A 28-pixel status bar SHALL show the installation label and game version (or
flavor), "`n` Addons · `m` Updates", scan/check status or "Zuletzt geprüft
HH:mm", a "Protokoll" link (or "Protokoll · `n` Fehler" in red when errors
exist), and "Auto-Update AN · <interval>" or "Auto-Update AUS". The activity
log SHALL be in-memory only, SHALL keep the newest 200 events with level
(info, success, warning, error), message, time and toast flag, and SHALL be
cleared on app quit (not persisted to disk); new toast-enabled events SHALL be
shown as toasts (3 seconds for non-errors, 6 seconds for errors), and the
"Protokoll" dialog SHALL list all events with level icon/color and timestamp.
The `lastChecked` display value is session-only and resets on restart.

#### Scenario: Error toast and log count
- **WHEN** an operation fails and logs an error
- **THEN** an error toast is shown for 6 seconds, the status bar shows
  "Protokoll · 1 Fehler" and the protocol dialog lists the entry

#### Scenario: Log is empty after restart
- **WHEN** the app logs events and is then restarted
- **THEN** the activity log starts empty and shows no errors from the previous
  session (only settings/addon/backup state persists)

### Requirement: System tray integration
Where a system tray is available, the app SHALL create a tray icon with menu
items "WoW Butler öffnen", "Updates prüfen" and "Beenden". With
`minimizeToTray` enabled and a tray active, a window close request SHALL hide
the window instead of quitting while scheduled checks and backups continue;
the tray menu SHALL restore the window, trigger an update check, or quit.
Disabling tray mode or losing the tray SHALL show a hidden window rather than
leaving the app unreachable. Tray availability SHALL be true on Windows and
macOS, and on Linux only when a StatusNotifier host (for example
`org.kde.StatusNotifierWatcher`) is present on the session bus. When no tray
is available the setting SHALL be disabled with an explanatory hint and
closing the window SHALL exit normally.

#### Scenario: Close hides to tray
- **WHEN** the tray is available, "In die Symbolleiste minimieren" is on, and
  the user clicks the window close button
- **THEN** the window is hidden, the process keeps running, and choosing
  "WoW Butler öffnen" in the tray shows it again

#### Scenario: No tray host on Linux
- **WHEN** the app runs on Linux without a StatusNotifier host
- **THEN** the tray toggle is disabled with a hint naming the GNOME
  AppIndicator/KStatusNotifierItem extension and closing the window quits

### Requirement: Background scheduler
The app SHALL run a background scheduler that ticks shortly after startup
(about 20 seconds) and then once per minute. On each tick it SHALL run ZIP
backups when enabled, configured, interval > 0 and due since `lastRunAt`, Git
backups under the same rules, and update checks for all installations when
`updateCheckMinutes > 0` and the interval has elapsed. Update checks SHALL
auto-update eligible addons when global `autoUpdate` is on: addons with an
update that does not require the website, per-addon `autoUpdate` enabled, not
pinned and not ignored. `checkOnStart` SHALL trigger a check on initial load.
Only ZIP/Git `lastRunAt` values SHALL persist; the periodic update-check clock
(and `lastChecked`) is session-only and starts/resets at app launch, so the
first periodic check waits a full interval unless `checkOnStart` runs the
startup check.

#### Scenario: Scheduled backup runs when due
- **WHEN** a ZIP backup is enabled with a 24-hour interval and `lastRunAt` is
  older than 24 hours
- **THEN** the next scheduler tick creates the backup (if data changed) and
  updates `lastRunAt`

#### Scenario: Update-check timer resets on restart
- **WHEN** the app restarts with `updateCheckMinutes = 360` and
  `checkOnStart = false`
- **THEN** no periodic update check runs until 360 minutes after the new
  launch (no `lastUpdateCheck` is loaded from settings)

#### Scenario: Auto-update skips protected addons
- **WHEN** an automatic update check finds updates for a pinned addon, an
  ignored addon, an addon with auto-update off, and a normal addon
- **THEN** only the normal addon is updated automatically

### Requirement: Native dialogs and external links
The app SHALL use native/desktop-integrated dialogs for selecting WoW folders
or addon folders, choosing a downloaded archive file, and confirming
destructive actions. It SHALL open addon websites, download pages, backup
folders, the data folder and configuration files through the platform's
default browser/file manager, and SHALL display inline confirmation dialogs
for destructive operations with German titles, messages and labels.

#### Scenario: Add installation via folder picker
- **WHEN** the user chooses a folder containing a WoW client in the folder
  picker
- **THEN** the resolved installation(s) are added to settings and become
  selectable

#### Scenario: Open addon website
- **WHEN** the user clicks "Auf `<source>` öffnen"
- **THEN** the addon's website URL opens in the system default browser

### Requirement: Theme and visual design tokens
The app SHALL support theme modes `system`, `light` and `dark`, persisted in
settings, and SHALL apply the existing Wow Butler slate design tokens for
light and dark themes (app/surface/alt/border/strong/foreground/muted/hover/
chip/selection/shadow/sidebar/track colors) plus fixed accent colors (orange,
blue, green, red, amber, disabled, sidebar colors). The theme toggle in the
title bar SHALL switch between light and dark. Fonts Noto Sans and Noto Sans
Mono and the existing app icons/image assets SHALL be bundled with the app.
gpui-kit theme customization SHALL be mapped to these tokens so components
match the existing design.

#### Scenario: Theme toggle
- **WHEN** the app is in dark mode and the user clicks the title bar theme
  button
- **THEN** the UI switches to the light token set and `themeMode` is saved

#### Scenario: System theme follows OS
- **WHEN** `themeMode` is `system` and the OS color scheme changes between
  light and dark
- **THEN** the app updates its colors accordingly

### Requirement: German UI language and formatting
All user-facing text, activity messages and error messages SHALL be German,
preserving the existing wording of the Flutter app. German SHALL be the only
supported UI locale; English translations, a language picker and runtime
language switching are out of scope (do not carry forward `supportedLocales
de/en`). Dates and numbers SHALL be formatted for the `de` locale: compact
counts (`NumberFormat.compact('de')`), dates `dd.MM.yyyy`, date-times
`dd.MM.yyyy HH:mm`, relative times ("gerade eben", "vor N Min.", "vor N Std.",
"vor N Tag(en)"), byte sizes (B/KB/MB/GB with one decimal except B), and
interface versions (`110200` → `11.2.0`).

#### Scenario: Date and count formatting
- **WHEN** the UI formats 1000 downloads, 16.12.2026 14:05, and interface
  110200
- **THEN** it displays the German compact count ("1.000"), "16.12.2026
  14:05" and "11.2.0" matching the Flutter formatting

#### Scenario: Only German locale is offered
- **WHEN** the app starts on a machine with an English OS locale
- **THEN** the UI remains German and no language selection control exists
