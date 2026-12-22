//! Periodic backup/update scheduler — ported from `lib/state/scheduler.dart`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use wow_butler_core::datetime::parse_naive;
use wow_butler_core::models::WowInstallation;

use crate::addons_controller::AddonsController;
use crate::backup_controller::BackupController;

pub type Clock = Arc<dyn Fn() -> NaiveDateTime + Send + Sync + 'static>;
type AddonsFactory = dyn Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static;

#[derive(Clone)]
pub struct Scheduler {
    backup: BackupController,
    addons: Arc<AddonsFactory>,
    clock: Clock,
    last_update_check: Arc<Mutex<NaiveDateTime>>,
    running: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    startup_delay: Duration,
    period: Duration,
    tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl Scheduler {
    pub fn new<F, C>(backup: BackupController, addons: F, clock: C) -> Self
    where
        F: Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static,
        C: Fn() -> NaiveDateTime + Send + Sync + 'static,
    {
        let now = clock();
        Self {
            backup,
            addons: Arc::new(addons),
            clock: Arc::new(clock),
            last_update_check: Arc::new(Mutex::new(now)),
            running: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            startup_delay: Duration::from_secs(20),
            period: Duration::from_secs(60),
            tasks: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_system_clock<F>(backup: BackupController, addons: F) -> Self
    where
        F: Fn(&WowInstallation) -> AddonsController + Send + Sync + 'static,
    {
        Self::new(backup, addons, || Local::now().naive_local())
    }

    pub fn with_intervals(mut self, startup_delay: Duration, period: Duration) -> Self {
        self.startup_delay = startup_delay;
        self.period = period;
        self
    }

    /// Start the independent startup and periodic timers.
    pub fn start(&self) {
        if self.cancelled.load(Ordering::SeqCst) || !self.tasks.lock().unwrap().is_empty() {
            return;
        }
        let startup = self.clone();
        let startup_task = tokio::spawn(async move {
            tokio::time::sleep(startup.startup_delay).await;
            if !startup.cancelled.load(Ordering::SeqCst) {
                startup.tick().await;
            }
        });
        let periodic = self.clone();
        let periodic_task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(periodic.period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Tokio intervals tick immediately once; Dart's periodic timer
            // first fires after a full period.
            interval.tick().await;
            loop {
                interval.tick().await;
                if periodic.cancelled.load(Ordering::SeqCst) {
                    break;
                }
                periodic.tick().await;
            }
        });
        let mut tasks = self.tasks.lock().unwrap();
        tasks.push(startup_task);
        tasks.push(periodic_task);
    }

    /// Stop both timers. Clones share the cancellation flag and task list.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Run one scheduler pass. Concurrent callers are skipped rather than
    /// queued, matching the Dart `_running` guard.
    pub async fn tick(&self) {
        if self.cancelled.load(Ordering::SeqCst)
            || self
                .running
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return;
        }
        let _guard = RunningGuard {
            running: self.running.clone(),
        };
        self.tick_inner().await;
    }

    async fn tick_inner(&self) {
        let settings = self.backup.settings();
        let now = (self.clock)();
        let zip = settings.zip_backup.clone();
        if zip.enabled
            && zip.is_configured()
            && zip.interval_hours > 0
            && due(
                zip.last_run_at.as_deref(),
                chrono::Duration::hours(zip.interval_hours as i64),
                now,
            )
        {
            self.backup.run_zip(None, true).await;
        }

        let git = settings.git_backup.clone();
        if git.enabled
            && git.is_configured()
            && git.interval_hours > 0
            && due(
                git.last_run_at.as_deref(),
                chrono::Duration::hours(git.interval_hours as i64),
                now,
            )
        {
            self.backup.run_git(None, true).await;
        }

        let minutes = settings.update_check_minutes;
        let should_check = {
            let mut last = self.last_update_check.lock().unwrap();
            if minutes > 0
                && now.signed_duration_since(*last) >= chrono::Duration::minutes(minutes as i64)
            {
                *last = now;
                true
            } else {
                false
            }
        };
        if should_check {
            for inst in settings.installations {
                (self.addons)(&inst).check_updates(true).await;
            }
        }
    }
}

struct RunningGuard {
    running: Arc<AtomicBool>,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

fn due(last: Option<&str>, interval: chrono::Duration, now: NaiveDateTime) -> bool {
    let Some(last) = last else {
        return true;
    };
    parse_naive(last)
        .map(|last| now.signed_duration_since(last) >= interval)
        .unwrap_or(true)
}
