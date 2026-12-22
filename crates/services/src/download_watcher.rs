//! Polling browser-download watcher — ported from
//! `lib/services/download_watcher.dart`.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;

#[derive(Clone, Debug)]
struct ScanEntry {
    path: PathBuf,
    fingerprint: String,
    size: u64,
}

#[derive(Default)]
struct State {
    snapshot: Option<HashMap<PathBuf, String>>,
    sizes: HashMap<PathBuf, u64>,
    cancelled: bool,
    completed: Option<PathBuf>,
}

struct Inner {
    directory: PathBuf,
    file_name: String,
    addon_name: String,
    interval: Duration,
    state: Mutex<State>,
    notify: tokio::sync::Notify,
}

/// Waits for a new or changed ZIP whose size is stable across two polls.
/// Clones share cancellation and completion state.
#[derive(Clone)]
pub struct DownloadWatcher {
    inner: Arc<Inner>,
}

impl DownloadWatcher {
    pub fn new(
        directory: PathBuf,
        file_name: impl Into<String>,
        addon_name: impl Into<String>,
        interval: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                directory,
                file_name: file_name.into(),
                addon_name: addon_name.into(),
                interval,
                state: Mutex::new(State::default()),
                notify: tokio::sync::Notify::new(),
            }),
        }
    }

    pub fn with_defaults(directory: PathBuf, file_name: impl Into<String>) -> Self {
        Self::new(directory, file_name, "", Duration::from_secs(1))
    }

    /// Wait until a candidate completes, or return `None` when cancelled.
    /// The initial snapshot is taken synchronously when this method is called,
    /// matching Dart's `wait()` behavior before the returned future is polled.
    pub fn wait(&self) -> impl Future<Output = Option<PathBuf>> + Send + 'static {
        {
            let mut state = self.inner.state.lock().unwrap();
            if state.completed.is_none() && !state.cancelled {
                if state.snapshot.is_none() {
                    state.snapshot = Some(scan(&self.inner.directory));
                }
                state.sizes.clear();
            }
        }
        let watcher = self.clone();
        async move {
            {
                let state = watcher.inner.state.lock().unwrap();
                if let Some(completed) = state.completed.as_ref() {
                    return Some(completed.clone());
                }
                if state.cancelled {
                    return None;
                }
            }
            loop {
                let notified = watcher.inner.notify.notified();
                tokio::select! {
                    _ = tokio::time::sleep(watcher.inner.interval) => {}
                    _ = notified => {}
                }
                {
                    let state = watcher.inner.state.lock().unwrap();
                    if let Some(completed) = state.completed.as_ref() {
                        return Some(completed.clone());
                    }
                    if state.cancelled {
                        return None;
                    }
                }
                if let Some(path) = watcher.poll() {
                    return Some(path);
                }
            }
        }
    }

    /// Stop polling. A completed result remains available to later `wait`
    /// calls; a cancelled incomplete wait returns `None`.
    pub fn cancel(&self) {
        self.inner.state.lock().unwrap().cancelled = true;
        self.inner.notify.notify_waiters();
    }

    fn poll(&self) -> Option<PathBuf> {
        let snapshot = self
            .inner
            .state
            .lock()
            .unwrap()
            .snapshot
            .clone()
            .unwrap_or_default();
        let current = scan_entries(&self.inner.directory);
        let fresh: Vec<ScanEntry> = current
            .into_iter()
            .filter(|entry| snapshot.get(&entry.path) != Some(&entry.fingerprint))
            .collect();
        let mut candidates: Vec<ScanEntry> = fresh
            .iter()
            .filter(|entry| Self::matches(&base_name(&entry.path), &self.inner.file_name))
            .cloned()
            .collect();
        candidates.extend(
            fresh
                .iter()
                .filter(|entry| {
                    let name = base_name(&entry.path);
                    !Self::matches(&name, &self.inner.file_name)
                        && Self::mentions(&name, &self.inner.addon_name)
                })
                .cloned(),
        );

        let mut state = self.inner.state.lock().unwrap();
        for entry in candidates {
            if entry.size == 0 {
                continue;
            }
            if state.sizes.get(&entry.path) == Some(&entry.size) {
                state.completed = Some(entry.path.clone());
                state.cancelled = true;
                self.inner.notify.notify_waiters();
                return Some(entry.path);
            }
            state.sizes.insert(entry.path, entry.size);
        }
        None
    }

    /// Whether `name` is the expected download, including browser duplicate
    /// suffixes such as ` (1)`, `(2)` and `-1` before `.zip`.
    pub fn matches(name: &str, expected: &str) -> bool {
        let lower = name.to_lowercase();
        if !lower.ends_with(".zip") {
            return false;
        }
        if expected.is_empty() {
            return true;
        }
        let want = expected.to_lowercase();
        if lower == want {
            return true;
        }
        let path = Path::new(&want);
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let extension = path
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        let duplicate = Regex::new(&format!(
            r"^{}(?: ?\(\d+\)|-\d+){}$",
            regex::escape(&stem),
            regex::escape(&extension)
        ))
        .expect("static duplicate-download regex");
        duplicate.is_match(&lower)
    }

    /// Whether a ZIP's normalized basename mentions the addon name.
    pub fn mentions(name: &str, addon_name: &str) -> bool {
        let addon = normalize(addon_name);
        if addon.is_empty() || !name.to_lowercase().ends_with(".zip") {
            return false;
        }
        let stem = Path::new(name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        normalize(&stem).contains(&addon)
    }
}

fn scan(directory: &Path) -> HashMap<PathBuf, String> {
    scan_entries(directory)
        .into_iter()
        .map(|entry| (entry.path, entry.fingerprint))
        .collect()
}

fn scan_entries(directory: &Path) -> Vec<ScanEntry> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if !path
            .extension()
            .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("zip"))
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        result.push(ScanEntry {
            fingerprint: format!("{}:{modified}", metadata.len()),
            size: metadata.len(),
            path,
        });
    }
    result
}

fn base_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}
