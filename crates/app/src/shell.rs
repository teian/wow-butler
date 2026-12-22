//! Pure presentation model for the desktop shell.
//!
//! Keeping labels and queue/status calculations independent of GPUI makes the
//! Flutter behavior testable without a display. Rendering lives in `app.rs`.

use wow_butler_core::datetime::parse_naive;
use wow_butler_core::models::{AppSettings, WowInstallation};
use wow_butler_services::{AddonsState, QueueItem, QueueStage};

use crate::runtime::{AppState, AppView};
use crate::theme::{Accents, Tokens};

pub fn is_onboarding(state: &AppState) -> bool {
    state.view == AppView::Onboarding || state.settings.selected_installation().is_none()
}

pub fn view_label(view: AppView) -> &'static str {
    match view {
        AppView::Installed => "Meine Addons",
        AppView::Browse => "Entdecken",
        AppView::Detail | AppView::BrowseDetail => "Details",
        AppView::Backups => "Backups",
        AppView::Settings => "Einstellungen",
        AppView::Onboarding => "Einrichtung",
    }
}

pub fn subtitle_for(state: &AppState, addons: Option<&AddonsState>) -> String {
    if is_onboarding(state) {
        return "Einrichtung".to_string();
    }
    let Some(installation) = state.settings.selected_installation() else {
        return "Einrichtung".to_string();
    };
    let page = match state.view {
        AppView::Installed => "Meine Addons".to_string(),
        AppView::Browse | AppView::BrowseDetail => "Entdecken".to_string(),
        AppView::Detail => state
            .detail_id
            .as_deref()
            .and_then(|detail_id| {
                addons?
                    .addons
                    .iter()
                    .find(|addon| addon.id == detail_id)
                    .map(|addon| addon.name.clone())
            })
            .unwrap_or_default(),
        AppView::Backups => "Backups".to_string(),
        AppView::Settings => "Einstellungen".to_string(),
        AppView::Onboarding => "Einrichtung".to_string(),
    };
    format!("{} — {page}", installation.label)
}

pub fn installation_version(installation: &WowInstallation) -> &str {
    installation
        .game_version
        .as_deref()
        .unwrap_or_else(|| installation.flavor.label())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSummary {
    pub installation: String,
    pub counts: String,
    pub last_check: String,
    pub protocol: String,
    pub auto_update: String,
}

pub fn status_summary(
    installation: &WowInstallation,
    state: &AddonsState,
    settings: &AppSettings,
    errors: usize,
) -> StatusSummary {
    let last_check = if state.scanning {
        "Scanne AddOns …".to_string()
    } else if state.checking {
        "Prüfe Updates …".to_string()
    } else {
        let time = state
            .last_checked
            .as_deref()
            .and_then(parse_naive)
            .map(|datetime| datetime.format("%H:%M").to_string())
            .unwrap_or_else(|| "–".to_string());
        format!("Zuletzt geprüft {time}")
    };
    let protocol = if errors == 0 {
        "Protokoll".to_string()
    } else {
        format!("Protokoll · {errors} Fehler")
    };
    let auto_update = if settings.auto_update {
        format!(
            "Auto-Update AN · {}",
            update_interval(settings.update_check_minutes)
        )
    } else {
        "Auto-Update AUS".to_string()
    };
    StatusSummary {
        installation: format!(
            "{} {}",
            installation.label,
            installation_version(installation)
        ),
        counts: format!(
            "{} Addons · {} Updates",
            state.addons.len(),
            state.updatable().len()
        ),
        last_check,
        protocol,
        auto_update,
    }
}

pub fn update_interval(minutes: u32) -> String {
    match minutes {
        0 => "manuell".to_string(),
        value if value % 60 == 0 => format!("alle {} h", value / 60),
        value => format!("alle {value} min"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellColor {
    Muted,
    Blue,
    Green,
    Amber,
    Red,
    Orange,
}

pub fn shell_color(color: ShellColor, tokens: &Tokens, accents: &Accents) -> gpui_kit::Rgba {
    match color {
        ShellColor::Muted => tokens.muted,
        ShellColor::Blue => accents.blue,
        ShellColor::Green => accents.green,
        ShellColor::Amber => accents.amber,
        ShellColor::Red => accents.red,
        ShellColor::Orange => accents.orange,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueueSummary {
    pub title: String,
    pub finished: usize,
    pub total: usize,
    pub failed: usize,
    pub done: bool,
    pub progress: f64,
    pub color: ShellColor,
}

pub fn queue_summary(state: &AddonsState) -> Option<QueueSummary> {
    if state.queue.is_empty() {
        return None;
    }
    let done = state.queue_done();
    let finished = state.queue.iter().filter(|item| item.finished()).count();
    let failed = state
        .queue
        .iter()
        .filter(|item| item.stage == QueueStage::Failed)
        .count();
    let progress = state
        .queue
        .iter()
        .map(|item| {
            if item.progress.is_finite() {
                item.progress.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .sum::<f64>()
        / state.queue.len() as f64;
    let title = if done {
        if failed > 0 {
            format!("Updates abgeschlossen, {failed} fehlgeschlagen")
        } else {
            "Updates installiert".to_string()
        }
    } else {
        "Updates werden installiert".to_string()
    };
    let color = if !done {
        ShellColor::Blue
    } else if failed > 0 {
        ShellColor::Amber
    } else {
        ShellColor::Green
    };
    Some(QueueSummary {
        title,
        finished,
        total: state.queue.len(),
        failed,
        done,
        progress,
        color,
    })
}

pub fn queue_stage_style(stage: QueueStage) -> (&'static str, ShellColor) {
    match stage {
        QueueStage::Waiting => ("WARTET", ShellColor::Muted),
        QueueStage::Downloading => ("LÄDT", ShellColor::Blue),
        QueueStage::Extracting => ("ENTPACKT", ShellColor::Blue),
        QueueStage::Done => ("FERTIG", ShellColor::Green),
        QueueStage::Failed => ("FEHLER", ShellColor::Red),
    }
}

pub fn short_version(version: &str) -> String {
    let chars: Vec<char> = version.chars().collect();
    if chars.len() <= 16 {
        return version.to_string();
    }
    format!("…{}", chars[chars.len() - 10..].iter().collect::<String>())
}

/// The desktop-shell spec requires current and target versions. Flutter 1.4.1
/// shows only the target; the arrow is an intentional spec-led divergence.
pub fn version_transition(item: &QueueItem) -> String {
    let target = short_version(&item.to_version);
    match item.from_version.as_deref() {
        Some(current) if !current.is_empty() && current != item.to_version => {
            format!("{} → {target}", short_version(current))
        }
        _ => target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wow_butler_core::models::{
        AddonRelease, AddonSourceId, GameFlavor, InstalledAddon, WowClientType,
    };

    fn installation() -> WowInstallation {
        WowInstallation {
            id: "retail-id".to_string(),
            label: "Retail".to_string(),
            client_path: "/wow/_retail_".to_string(),
            client_type: WowClientType::Retail,
            flavor: GameFlavor::Retail,
            game_version: Some("11.2.0.62213".to_string()),
        }
    }

    fn state_with_installation() -> AppState {
        let settings = AppSettings {
            installations: vec![installation()],
            selected_installation_id: Some("retail-id".to_string()),
            ..Default::default()
        };
        AppState::with_start_view(settings, None)
    }

    fn update_addon(id: &str, name: &str) -> InstalledAddon {
        InstalledAddon {
            id: id.to_string(),
            name: name.to_string(),
            source: Some(AddonSourceId::CurseForge),
            external_id: Some(id.to_string()),
            installed_version: Some("1.0".to_string()),
            latest_release: Some(AddonRelease {
                id: "release-2".to_string(),
                version: "2.0".to_string(),
                download_url: "https://example.invalid/addon.zip".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn onboarding_and_subtitles_match_the_shell() {
        let mut state = state_with_installation();
        assert!(!is_onboarding(&state));
        assert_eq!(subtitle_for(&state, None), "Retail — Meine Addons");
        state.view = AppView::BrowseDetail;
        assert_eq!(subtitle_for(&state, None), "Retail — Entdecken");
        state.view = AppView::Detail;
        assert_eq!(subtitle_for(&state, None), "Retail — ");
        state.detail_id = Some("addon-1".to_string());
        let addons = AddonsState {
            addons: vec![update_addon("addon-1", "Details!")],
            ..Default::default()
        };
        assert_eq!(subtitle_for(&state, Some(&addons)), "Retail — Details!");
        state.view = AppView::Onboarding;
        assert!(is_onboarding(&state));
        assert_eq!(subtitle_for(&state, Some(&addons)), "Einrichtung");
        state.view = AppView::Installed;
        state.settings.installations.clear();
        assert!(is_onboarding(&state));
        assert_eq!(subtitle_for(&state, None), "Einrichtung");
    }

    #[test]
    fn status_summarizes_counts_checks_errors_and_intervals() {
        let installation = installation();
        let mut settings = AppSettings {
            update_check_minutes: 90,
            ..Default::default()
        };
        let state = AddonsState {
            addons: vec![
                update_addon("addon-1", "One"),
                InstalledAddon {
                    id: "addon-2".to_string(),
                    name: "Two".to_string(),
                    ..Default::default()
                },
            ],
            last_checked: Some("2026-12-16T14:05:00.000".to_string()),
            ..Default::default()
        };
        let summary = status_summary(&installation, &state, &settings, 2);
        assert_eq!(summary.installation, "Retail 11.2.0.62213");
        assert_eq!(summary.counts, "2 Addons · 1 Updates");
        assert_eq!(summary.last_check, "Zuletzt geprüft 14:05");
        assert_eq!(summary.protocol, "Protokoll · 2 Fehler");
        assert_eq!(summary.auto_update, "Auto-Update AN · alle 90 min");

        let scanning = AddonsState {
            scanning: true,
            ..state.clone()
        };
        assert_eq!(
            status_summary(&installation, &scanning, &settings, 0).last_check,
            "Scanne AddOns …"
        );
        let checking = AddonsState {
            checking: true,
            ..state.clone()
        };
        assert_eq!(
            status_summary(&installation, &checking, &settings, 0).last_check,
            "Prüfe Updates …"
        );
        settings.auto_update = false;
        settings.update_check_minutes = 0;
        assert_eq!(update_interval(0), "manuell");
        assert_eq!(update_interval(360), "alle 6 h");
        assert_eq!(
            status_summary(&installation, &state, &settings, 0).auto_update,
            "Auto-Update AUS"
        );
    }

    #[test]
    fn queue_summary_handles_progress_completion_and_failures() {
        let queue = vec![
            QueueItem {
                addon_id: "one".to_string(),
                name: "One".to_string(),
                from_version: Some("1.0".to_string()),
                to_version: "2.0".to_string(),
                progress: 1.0,
                stage: QueueStage::Done,
                error: None,
            },
            QueueItem {
                addon_id: "two".to_string(),
                name: "Two".to_string(),
                from_version: Some("2.0".to_string()),
                to_version: "3.0".to_string(),
                progress: 0.5,
                stage: QueueStage::Failed,
                error: Some("failed".to_string()),
            },
        ];
        let state = AddonsState {
            queue,
            ..Default::default()
        };
        let summary = queue_summary(&state).unwrap();
        assert!(summary.done);
        assert_eq!(summary.finished, 2);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.progress, 0.75);
        assert_eq!(summary.color, ShellColor::Amber);
        assert_eq!(summary.title, "Updates abgeschlossen, 1 fehlgeschlagen");
        assert_eq!(
            queue_stage_style(QueueStage::Waiting),
            ("WARTET", ShellColor::Muted)
        );
        assert_eq!(
            queue_stage_style(QueueStage::Downloading),
            ("LÄDT", ShellColor::Blue)
        );
        assert_eq!(
            queue_stage_style(QueueStage::Extracting),
            ("ENTPACKT", ShellColor::Blue)
        );
        assert_eq!(
            queue_stage_style(QueueStage::Done),
            ("FERTIG", ShellColor::Green)
        );
        assert_eq!(
            queue_stage_style(QueueStage::Failed),
            ("FEHLER", ShellColor::Red)
        );
        assert_eq!(short_version("12345678901234567890"), "…1234567890");
        assert_eq!(short_version("1.2.3"), "1.2.3");
        assert_eq!(version_transition(&state.queue[0]), "1.0 → 2.0");
        assert_eq!(version_transition(&state.queue[1]), "2.0 → 3.0");
        assert!(queue_summary(&AddonsState::default()).is_none());
    }
}
