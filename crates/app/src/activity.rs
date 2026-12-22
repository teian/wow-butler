//! In-memory activity log shared by initialization and the GPUI shell.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use gpui_kit::Rgba;
use gpui_kit::assets::IconName;
use tokio::sync::broadcast;
use wow_butler_services::LogLevel as ServiceLogLevel;

use crate::theme::Accents;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityEntry {
    /// Monotonic id used to dismiss exactly the intended toast.
    pub id: u64,
    pub level: ActivityLevel,
    pub message: String,
    pub created_at: NaiveDateTime,
    pub toast: bool,
}

/// Marker type for the single visible activity toast.
pub struct ActivityToast;

#[derive(Clone)]
pub struct ActivityLog {
    entries: Arc<Mutex<Vec<ActivityEntry>>>,
    clock: Arc<dyn Fn() -> NaiveDateTime + Send + Sync + 'static>,
    next_id: Arc<AtomicU64>,
    events_tx: broadcast::Sender<ActivityEntry>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self::with_clock(|| Local::now().naive_local())
    }
}

impl ActivityLog {
    pub fn with_clock(clock: impl Fn() -> NaiveDateTime + Send + Sync + 'static) -> Self {
        let (events_tx, _) = broadcast::channel(200);
        Self {
            entries: Arc::new(Mutex::new(Vec::new())),
            clock: Arc::new(clock),
            next_id: Arc::new(AtomicU64::new(1)),
            events_tx,
        }
    }

    /// Append an entry at the newest-first position, retaining only the 200
    /// newest events. The log is deliberately memory-only and is never written
    /// to settings or addon storage.
    pub fn push(&self, level: ActivityLevel, message: impl Into<String>, toast: bool) {
        let entry = ActivityEntry {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            level,
            message: message.into(),
            created_at: (self.clock)(),
            toast,
        };
        {
            let mut entries = self.entries.lock().unwrap();
            entries.insert(0, entry.clone());
            entries.truncate(200);
        }
        // A lagging UI can catch up from `entries()`; no error is logged.
        // Every entry is emitted so the dialog also updates for toast=false.
        let _ = self.events_tx.send(entry);
    }

    pub fn info(&self, message: impl Into<String>) {
        self.push(ActivityLevel::Info, message, true);
    }

    pub fn success(&self, message: impl Into<String>) {
        self.push(ActivityLevel::Success, message, true);
    }

    pub fn warning(&self, message: impl Into<String>) {
        self.push(ActivityLevel::Warning, message, true);
    }

    pub fn error(&self, message: impl Into<String>) {
        self.push(ActivityLevel::Error, message, true);
    }

    /// Subscribe to every new entry, including entries with `toast = false`.
    /// The newest entry is also available from `entries().first()` after lag.
    pub fn subscribe(&self) -> broadcast::Receiver<ActivityEntry> {
        self.events_tx.subscribe()
    }

    /// Entries are newest-first, matching Flutter's activity provider and dialog.
    pub fn entries(&self) -> Vec<ActivityEntry> {
        self.entries.lock().unwrap().clone()
    }

    pub fn error_count(&self) -> usize {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.level == ActivityLevel::Error)
            .count()
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }

    pub fn toast_duration(level: ActivityLevel) -> Duration {
        if level == ActivityLevel::Error {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(3)
        }
    }
}

pub fn activity_icon(level: ActivityLevel) -> IconName {
    match level {
        ActivityLevel::Info => IconName::Info,
        ActivityLevel::Success => IconName::CircleCheck,
        ActivityLevel::Warning => IconName::TriangleAlert,
        ActivityLevel::Error => IconName::CircleX,
    }
}

pub fn activity_color(level: ActivityLevel, accents: &Accents) -> Rgba {
    match level {
        ActivityLevel::Info => accents.blue_light,
        ActivityLevel::Success => accents.green,
        ActivityLevel::Warning => accents.amber,
        ActivityLevel::Error => accents.red,
    }
}

pub fn activity_level_from_service(level: ServiceLogLevel) -> ActivityLevel {
    match level {
        ServiceLogLevel::Info => ActivityLevel::Info,
        ServiceLogLevel::Success => ActivityLevel::Success,
        ServiceLogLevel::Warning => ActivityLevel::Warning,
        ServiceLogLevel::Error => ActivityLevel::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> ActivityLog {
        ActivityLog::with_clock(|| {
            NaiveDateTime::parse_from_str("2026-01-01T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap()
        })
    }

    #[test]
    fn keeps_newest_200_first_and_counts_errors() {
        let log = log();
        for index in 0..205 {
            log.push(ActivityLevel::Info, format!("entry {index}"), false);
        }
        log.error("failed");
        let entries = log.entries();
        assert_eq!(entries.len(), 200);
        assert_eq!(entries.first().unwrap().message, "failed");
        assert_eq!(entries.last().unwrap().message, "entry 6");
        assert!(entries.first().unwrap().id > entries.last().unwrap().id);
        assert_eq!(log.error_count(), 1);
        assert_eq!(
            ActivityLog::toast_duration(ActivityLevel::Error),
            Duration::from_secs(6)
        );
        assert_eq!(
            ActivityLog::toast_duration(ActivityLevel::Info),
            Duration::from_secs(3)
        );
        log.clear();
        assert!(log.entries().is_empty());
    }

    #[tokio::test]
    async fn subscription_emits_every_entry_with_its_toast_flag() {
        let log = log();
        let mut receiver = log.subscribe();
        log.push(ActivityLevel::Info, "hidden", false);
        log.info("info");
        log.success("success");
        log.warning("warning");

        let hidden = receiver.recv().await.unwrap();
        let info = receiver.recv().await.unwrap();
        let success = receiver.recv().await.unwrap();
        let warning = receiver.recv().await.unwrap();
        assert_eq!(hidden.message, "hidden");
        assert!(!hidden.toast);
        assert_eq!(info.message, "info");
        assert!(info.toast);
        assert_eq!(info.level, ActivityLevel::Info);
        assert_eq!(success.level, ActivityLevel::Success);
        assert_eq!(warning.level, ActivityLevel::Warning);
        assert!(hidden.id < info.id && info.id < success.id && success.id < warning.id);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn service_levels_map_one_to_one() {
        assert_eq!(
            activity_level_from_service(ServiceLogLevel::Info),
            ActivityLevel::Info
        );
        assert_eq!(
            activity_level_from_service(ServiceLogLevel::Success),
            ActivityLevel::Success
        );
        assert_eq!(
            activity_level_from_service(ServiceLogLevel::Warning),
            ActivityLevel::Warning
        );
        assert_eq!(
            activity_level_from_service(ServiceLogLevel::Error),
            ActivityLevel::Error
        );
    }

    #[test]
    fn level_icons_and_colors_match_flutter() {
        let accents = Accents::new();
        assert_eq!(activity_icon(ActivityLevel::Info), IconName::Info);
        assert_eq!(activity_icon(ActivityLevel::Success), IconName::CircleCheck);
        assert_eq!(
            activity_icon(ActivityLevel::Warning),
            IconName::TriangleAlert
        );
        assert_eq!(activity_icon(ActivityLevel::Error), IconName::CircleX);
        assert_eq!(
            activity_color(ActivityLevel::Info, &accents),
            accents.blue_light
        );
        assert_eq!(
            activity_color(ActivityLevel::Success, &accents),
            accents.green
        );
        assert_eq!(
            activity_color(ActivityLevel::Warning, &accents),
            accents.amber
        );
        assert_eq!(activity_color(ActivityLevel::Error, &accents), accents.red);
    }
}
