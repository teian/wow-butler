//! Centralized German user-facing strings — the single source of truth for
//! UI, activity and error text (task 2.9). German is the only UI locale.
//!
//! Strings here are copied verbatim from the Flutter app. UI-layout strings
//! are added here as the corresponding pages are built (milestone 7); the
//! source/error/activity strings are complete now. API keys and tokens must
//! never be interpolated into these messages (no secrets in logs).

/// Shown when an author disallows downloads through third-party tools.
pub const WEBSITE_ONLY_MESSAGE: &str = "Der Autor erlaubt keine direkten Downloads über Drittanbieter-Programme. Lade die Datei über die Website herunter; WoW Butler installiert sie danach.";

/// Source availability / API-key messages.
pub mod availability {
    pub const CURSEFORGE_MISSING_KEY: &str =
        "CurseForge benötigt einen API-Schlüssel (Einstellungen → Quellen).";
    pub const CURSEFORGE_AUTHOR_TOKEN: &str = "Der Schlüssel ist ein Autoren-Token – benötigt wird ein Core-API-Key von console.curseforge.com.";
    pub const WAGO_MISSING_KEY: &str = "Wago benötigt einen Access-Key (Einstellungen → Quellen).";
}

/// System-tray menu labels.
pub mod tray {
    pub const OPEN: &str = "WoW Butler öffnen";
    pub const CHECK_UPDATES: &str = "Updates prüfen";
    pub const QUIT: &str = "Beenden";
}

/// UI strings. This module is the single source of truth and grows as pages
/// are built (milestone 7); the strings below back the current shell prototype.
pub mod ui {
    pub const APP_TITLE: &str = "WoW Butler";
    pub const DEFAULT_SUBTITLE: &str = "Meine Addons";
    pub const CONTENT_PLACEHOLDER: &str = "Inhalt (Prototyp)";
    pub const PICK_FOLDER: &str = "Ordner wählen…";

    pub fn background_task_progress(percent: f64) -> String {
        format!("Hintergrund-Task: {:.0}%", percent)
    }

    pub fn picked_folder(path: &str) -> String {
        format!("Gewählt: {}", path)
    }

    /// Backups page strings (from `lib/ui/pages/backups_page.dart`).
    pub mod backups {
        pub const TITLE: &str = "Backups";
        pub const PRE_RESTORE_HINT: &str =
            "Vor jeder Wiederherstellung wird der aktuelle Stand automatisch gesichert.";
        pub const ZIP_CARD_TITLE: &str = "ZIP-Archive";
        pub const OPEN_FOLDER: &str = "Ordner öffnen";
        pub const CREATE_BACKUP: &str = "Backup erstellen";
        pub const CREATING_BACKUP: &str = "Sichert…";
        pub const NO_ZIP_BACKUPS: &str = "Noch keine ZIP-Backups für diese Installation.";
        pub const RESTORE: &str = "Wiederherstellen";
        pub const DELETE: &str = "Löschen";
        pub const DELETE_TITLE: &str = "Backup löschen?";
        pub const GIT_CARD_TITLE: &str = "Git-Historie";
        pub const GIT_MISSING: &str =
            "git wurde nicht gefunden. Installiere git, um versionierte Backups zu nutzen.";
        pub const GIT_UNCONFIGURED: &str = "Noch kein Repository eingerichtet";
        pub const GIT_SETUP_CTA: &str = "In Einstellungen einrichten";
        pub const PUSH: &str = "Push";
        pub const CREATE_COMMIT: &str = "Commit erstellen";
        pub const COMMITTING: &str = "Committet…";
        pub const NO_COMMITS: &str = "Noch keine Commits für diese Installation.";
        pub const INSTALL_MISSING_TOOLTIP: &str = "Fehlende Addons aus diesem Stand installieren";
        pub const NOTHING_TO_DO_TITLE: &str = "Nichts zu tun";
        pub const NOTHING_TO_DO_MESSAGE: &str =
            "Alle Addons aus diesem Stand sind bereits installiert.";
        pub const SCOPE_ADDONS_LABEL: &str = "Addons";
        pub const SCOPE_ADDONS_HINT: &str = "Interface/AddOns";
        pub const SCOPE_WTF_LABEL: &str = "Einstellungen";
        pub const SCOPE_WTF_HINT: &str = "WTF – Tastenbelegung, Makros, SavedVariables";
        pub const SCOPE_WARNING: &str =
            "Das Spiel sollte dabei geschlossen sein. Der aktuelle Stand wird vorher gesichert.";
        pub const CANCEL: &str = "Abbrechen";
        pub const INSTALL: &str = "Installieren";
        pub const OK: &str = "OK";

        pub fn page_subtitle(installation_label: &str) -> String {
            format!("{installation_label} · {PRE_RESTORE_HINT}")
        }

        pub fn restore_zip_title(created: &str) -> String {
            format!("Backup vom {created} wiederherstellen?")
        }

        pub fn restore_git_title(date: &str, short_hash: &str) -> String {
            format!("Stand vom {date} ({short_hash}) wiederherstellen?")
        }

        pub fn install_missing_title(count: usize) -> String {
            format!("{count} Addons installieren?")
        }

        pub fn install_missing_message(names: &[String]) -> String {
            names
                .iter()
                .map(|name| format!("• {name}"))
                .collect::<Vec<_>>()
                .join("\n")
        }

        /// Git card subtitle: repo path, optional remote (branch) and git version.
        pub fn git_subtitle(
            repo_path: &str,
            remote: Option<(&str, &str)>,
            version: Option<&str>,
        ) -> String {
            let mut parts = vec![repo_path.to_string()];
            if let Some((url, branch)) = remote {
                parts.push(format!("→ {url} ({branch})"));
            }
            if let Some(version) = version {
                parts.push(version.to_string());
            }
            parts.join("  ·  ")
        }
    }
}

/// German formatting of source/HTTP errors (from `lib/sources/api_client.dart`).
pub mod source_error {
    pub fn timeout(host: &str) -> String {
        format!("Zeitüberschreitung bei {}", host)
    }

    pub fn unreachable(host: &str, message: &str) -> String {
        format!("{} nicht erreichbar: {}", host, message)
    }

    pub fn client_error(host: &str, message: &str) -> String {
        format!("{}: {}", host, message)
    }

    pub fn http_status(status: u16) -> &'static str {
        match status {
            401 | 403 => "Zugriff verweigert – API-Schlüssel prüfen",
            404 => "Nicht gefunden",
            429 => "Zu viele Anfragen – bitte später erneut versuchen",
            s if s >= 500 => "Serverfehler",
            _ => "Anfrage fehlgeschlagen",
        }
    }

    pub fn invalid_json(host: &str) -> String {
        format!("Ungültige Antwort von {}", host)
    }

    pub const DOWNLOAD_FAILED: &str = "Download fehlgeschlagen";

    /// `ApiException.toString`: appends the status code when present.
    pub fn with_status(message: &str, status: Option<u16>) -> String {
        match status {
            Some(code) => format!("{} (HTTP {})", message, code),
            None => message.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_error_messages_match_flutter() {
        assert_eq!(
            source_error::timeout("api.example.com"),
            "Zeitüberschreitung bei api.example.com"
        );
        assert_eq!(
            source_error::unreachable("api.example.com", "Connection refused"),
            "api.example.com nicht erreichbar: Connection refused"
        );
        assert_eq!(
            source_error::http_status(401),
            "Zugriff verweigert – API-Schlüssel prüfen"
        );
        assert_eq!(
            source_error::http_status(403),
            "Zugriff verweigert – API-Schlüssel prüfen"
        );
        assert_eq!(source_error::http_status(404), "Nicht gefunden");
        assert_eq!(
            source_error::http_status(429),
            "Zu viele Anfragen – bitte später erneut versuchen"
        );
        assert_eq!(source_error::http_status(500), "Serverfehler");
        assert_eq!(source_error::http_status(503), "Serverfehler");
        assert_eq!(source_error::http_status(400), "Anfrage fehlgeschlagen");
        assert_eq!(
            source_error::invalid_json("api.example.com"),
            "Ungültige Antwort von api.example.com"
        );
        assert_eq!(source_error::DOWNLOAD_FAILED, "Download fehlgeschlagen");
        assert_eq!(
            source_error::with_status("Nicht gefunden", Some(404)),
            "Nicht gefunden (HTTP 404)"
        );
        assert_eq!(
            source_error::with_status("Zeitüberschreitung", None),
            "Zeitüberschreitung"
        );
    }

    #[test]
    fn key_messages_match_flutter() {
        assert_eq!(
            availability::CURSEFORGE_MISSING_KEY,
            "CurseForge benötigt einen API-Schlüssel (Einstellungen → Quellen)."
        );
        assert_eq!(
            availability::WAGO_MISSING_KEY,
            "Wago benötigt einen Access-Key (Einstellungen → Quellen)."
        );
        assert!(availability::CURSEFORGE_AUTHOR_TOKEN.contains("console.curseforge.com"));
        assert!(WEBSITE_ONLY_MESSAGE.starts_with("Der Autor erlaubt keine direkten Downloads"));
        assert_eq!(tray::OPEN, "WoW Butler öffnen");
        assert_eq!(tray::CHECK_UPDATES, "Updates prüfen");
        assert_eq!(tray::QUIT, "Beenden");
    }
}
