# <img src="assets/icon/wow-butler-64.png" width="28" alt=""> WoW Butler

Addon-Manager für World of Warcraft (Rust/GPUI, Linux/Windows/macOS) mit dem Funktionsumfang von WowUp.

## Screenshots

![Meine Addons](docs/screenshots/my-addons.png)

| Entdecken | Backups | Einstellungen |
| --- | --- | --- |
| ![Entdecken](docs/screenshots/discover.png) | ![Backups](docs/screenshots/backups.png) | ![Einstellungen](docs/screenshots/settings.png) |

## Funktionen

- **Quellen:** CurseForge, Wago, WowUp Hub, TukUI (ElvUI/Tukui direkt), WoWInterface und GitHub-Releases, parallel durchsucht. Die Priorität beim Zuordnen ist einstellbar.
- **Erkennung installierter Addons:** über die Folder-Fingerprints von WowUp (Murmur2 für CurseForge, MD5 für Wago/WowUp Hub), TOC-IDs (`X-Curse-Project-ID`, `X-Wago-ID`, `X-WoWI-ID`) und TukUI-Metadaten. Nicht zugeordnete Addons lassen sich nachträglich manuell einer Quelle zuordnen.
- **Clients:** Retail, PTR/Beta, Classic (Mists), Classic Era, Anniversary und WoW Forever. Die Spielversion wird aus `.build.info` gelesen. Unter Linux werden Wine-, Lutris-, Bottles- und Steam-Proton-Prefixe automatisch gefunden.
- **Quellenwahl:** Die Reihenfolge der Quellen in den Einstellungen bestimmt die primäre Quelle. Pro Addon zeigt die Detailansicht alle Quellen, die es führen; jede lässt sich dort als primär festlegen.
- **Gesperrte Downloads:** Manche Autoren erlauben auf CurseForge keine Downloads über Drittanbieter-Programme. WoW Butler weicht dann automatisch auf die nächste Quelle aus, die das Addon führt (abschaltbar). Gibt es keine, öffnet „Über Website installieren“ die Downloadseite im Browser. Sobald die Datei im Download-Ordner liegt, installiert WoW Butler sie; alternativ lässt sich die ZIP-Datei auswählen. Danach meldet die App Updates wie gewohnt.
- **Updates:** Kanäle Stable/Beta/Alpha pro Addon, Pinnen, Ignorieren, Auto-Update, Update-Warteschlange mit parallelen Downloads (Standard 5, einstellbar) und Abhängigkeiten (CurseForge).
- **Symbolleiste:** Schließen blendet das Fenster aus, WoW Butler prüft im Hintergrund weiter auf Updates und erstellt Backups. Das Symbol in der Symbolleiste öffnet das Fenster, stößt eine Prüfung an oder beendet die App (abschaltbar). Unter Linux braucht es einen StatusNotifier-Host, also KDE oder GNOME mit der Erweiterung „AppIndicator and KStatusNotifierItem Support“.
- **Backups:**
  - ZIP-Archive in einen frei wählbaren Ordner, periodisch mit Aufbewahrung. Ein neues Archiv entsteht nur, wenn sich die Daten geändert haben.
  - Vor Updates wird der WTF-Ordner gesichert.
  - Git-Repository mit Commit pro Sicherung, optionalem Push und Wiederherstellung aus der Historie. Aus einem gespeicherten Stand lassen sich Addons auch neu installieren.

## API-Schlüssel

CurseForge und Wago brauchen eigene Schlüssel, für GitHub ist ein Token optional.
Eingetragen werden sie unter **Einstellungen → Quellen**. Das **?**-Symbol neben dem
Feld zeigt die Schritte und öffnet per Klick die passende Seite. Ohne Schlüssel bleibt
die jeweilige Quelle inaktiv; die übrigen Quellen funktionieren weiter.

### CurseForge (kostenlos)

1. Auf https://console.curseforge.com anmelden bzw. registrieren.
2. Im Menü **API keys** den Schlüssel kopieren. Er beginnt mit `$2a$10$`.

Ein Autoren-Token (Format `1234abcd-…`) ist kein API-Key und funktioniert nicht.

### Wago

1. Auf https://addons.wago.io mit dem Wago-Konto anmelden.
2. Unter https://addons.wago.io/account/apikeys einen Schlüssel erzeugen und kopieren.

Wago stellt die Schlüssel für Abonnenten (Patreon) bereit.

### GitHub (optional)

Ohne Token erlaubt GitHub 60 Anfragen pro Stunde, mit Token 5.000.

1. Unter https://github.com/settings/personal-access-tokens/new
   (Settings → Developer settings → Personal access tokens) einen
   *Fine-grained token* anlegen.
2. Bei **Repository access** „Public repositories“ wählen; weitere Berechtigungen
   sind nicht nötig.
3. Den Token (beginnt mit `github_pat_`) kopieren.

## Entwicklung

```bash
mise install          # Rust, just und nfpm aus mise.toml
just check            # cargo fmt --check + clippy
just test             # Alle Crate-Tests
just run              # App starten
```

Git-Backups benötigen ein installiertes `git`.

## Desktop-Builds

Release-Builds werden auf dem jeweiligen Betriebssystem erstellt. Voraussetzungen:
Rust aus `mise.toml` (`mise install` installiert auch `just` und `nfpm`).

- **Linux:** Clang, CMake, Ninja, pkg-config, X11-/Wayland- und OpenGL-Entwicklungsbibliotheken
  (`libx11-dev libxi-dev libxcursor-dev libxrandr-dev libgl1-mesa-dev libwayland-dev`
  bzw. entsprechende `*-devel`-Pakete); für die Pakete [nfpm](https://nfpm.goreleaser.com),
  das `mise install` mitinstalliert. **Kein GTK 3 mehr nötig.**
- **Windows:** Visual Studio 2022 mit „Desktop development with C++“ und Windows SDK;
  für das MSI [nfpm](https://nfpm.goreleaser.com) (unter Windows via `mise install`).
  **Inno Setup und WiX werden nicht mehr benötigt.**
- **macOS:** Xcode Command Line Tools (`ditto`, `hdiutil`, `shasum`).

Auf dem jeweiligen System im Projektordner ausführen:

```bash
just package              # Baut und verpackt für das aktuelle OS
just package --skip-build # Vorhandenen Release-Build erneut verpacken
just package --archive-only # Nur portables Archiv, keine Installer
```

Pakete, Installer und ihre SHA-256-Prüfsummen liegen in `dist/`:

| Plattform | Datei | Installation |
| --- | --- | --- |
| Debian/Ubuntu | `wow-butler-<version>-<arch>.deb` | `sudo apt install ./<datei>.deb` |
| Fedora | `wow-butler-<version>-<arch>.rpm` | `sudo dnf install ./<datei>.rpm` |
| Arch Linux | `wow-butler-<version>-<arch>.pkg.tar.zst` | `sudo pacman -U <datei>.pkg.tar.zst` |
| Linux (portabel) | `wow-butler-<version>-linux-x64.tar.gz` | entpacken, `wow_butler` starten |
| Windows (MSI) | `wow-butler-<version>-x64.msi` | MSI für alle Benutzer (ersetzt Inno Setup) |
| Windows (portabel) | `wow-butler-<version>-windows-x64.zip` | entpacken, `wow_butler.exe` starten |
| macOS | `wow-butler-<version>-macos-universal.dmg` | `wow_butler.app` auf „Programme“ ziehen |
| macOS | `wow-butler-<version>-macos-universal.zip` | `wow_butler.app` in „Programme“ verschieben |

Die Version in `Cargo.toml` (`[workspace.package]`) ist eine reine SemVer-Version
(`MAJOR.MINOR.PATCH`); der Build bricht sonst ab.

**Windows-Hinweis:** Der Inno-Setup-Installer (`setup.exe`) wurde durch das MSI
ersetzt. Wer bisher mit Inno Setup installiert hat, deinstalliert das alte Setup
zuerst und installiert dann das MSI. Die Benutzerdaten bleiben dabei unverändert.
Das MSI verwendet denselben UpgradeCode wie das frühere WiX-MSI und aktualisiert
existierende MSI-Installationen direkt.

Die Linux-Pakete installieren die App nach `/usr/lib/wow-butler` mit dem Befehl
`wow_butler`, Startmenü-Eintrag und Icons; sie empfehlen `git` (Git-Backups) sowie
`xdg-desktop-portal` (Ordnerauswahl). Die macOS-App ist für direkte Verteilung
ohne App Sandbox konfiguriert, damit WoW-Ordner und Git erreichbar sind.
Die Builds enthalten keine Publisher-Signatur oder Apple-Notarisierung.

Der GitHub-Actions-Workflow `.github/workflows/desktop.yml` baut und prüft alle drei
Plattformen auf nativen Runnern bei Push, Pull Request und manuellem Start. Nach
einem erfolgreichen Lauf können die Archive unter **Actions → Desktop builds →
Artifacts** heruntergeladen werden. Bei einem Tag `v*` werden sie zusätzlich an das
GitHub-Release angehängt; dessen Beschreibung verlinkt jede Datei samt
Installationshinweis (`.github/scripts/release-notes.sh`), gefolgt von den
automatisch erzeugten Release Notes.

## Lizenz

WoW Butler ist freie Software unter der
[GNU General Public License v3.0](LICENSE) (GPL-3.0).
