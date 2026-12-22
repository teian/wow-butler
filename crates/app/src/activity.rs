//! In-memory activity log shared by initialization and the GPUI shell.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityEntry {
    pub level: ActivityLevel,
    pub message: String,
    pub created_at: NaiveDateTime,
    pub toast: bool,
}

#[derive(Clone)]
pub struct ActivityLog {
    entries: Arc<Mutex<Vec<ActivityEntry>>>,
    clock: Arc<dyn Fn() -> NaiveDateTime + Send + Sync + 'static>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self::with_clock(|| Local::now().naive_local())
    }
}

impl ActivityLog {
    pub fn with_clock(clock: impl Fn() -> NaiveDateTime + Send + Sync + 'static) -> Self {
        Self {
            entries: Arc::new(Mutex::new(Vec::new())),
            clock: Arc::new(clock),
        }
    }

    /// Append an entry, retaining only the newest 200. The log is deliberately
    /// memory-only and is never written to settings or addon storage.
    pub fn push(&self, level: ActivityLevel, message: impl Into<String>, toast: bool) {
        let entry = ActivityEntry {
            level,
            message: message.into(),
            created_at: (self.clock)(),
            toast,
        };
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= 200 {
            entries.remove(0);
        }
        entries.push(entry);
    }

    pub fn error(&self, message: impl Into<String>) {
        self.push(ActivityLevel::Error, message, true);
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_newest_200_and_counts_errors() {
        let log = ActivityLog::with_clock(|| {
            NaiveDateTime::parse_from_str("2026-01-01T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap()
        });
        for index in 0..205 {
            log.push(ActivityLevel::Info, format!("entry {index}"), false);
        }
        log.error("failed");
        let entries = log.entries();
        assert_eq!(entries.len(), 200);
        assert_eq!(entries.first().unwrap().message, "entry 6");
        assert_eq!(entries.last().unwrap().message, "failed");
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
}
