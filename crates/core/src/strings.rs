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
