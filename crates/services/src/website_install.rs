//! Headless website-only install flow — ported from the logic in
//! `lib/ui/widgets/website_install_dialog.dart`.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wow_butler_core::models::{AddonRelease, ReleaseChannel, RemoteAddon};
use wow_butler_sources::SourceRegistry;

use crate::addons_controller::AddonsController;
use crate::download_watcher::DownloadWatcher;

pub type OpenHook = Arc<dyn Fn(String) + Send + Sync + 'static>;
pub type PickHook = Arc<
    dyn Fn(Option<PathBuf>) -> Pin<Box<dyn Future<Output = Option<PathBuf>> + Send>>
        + Send
        + Sync
        + 'static,
>;
pub type ConfirmHook =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync + 'static>;
/// Runs after every phase transition, once the state lock is released. UI
/// adapters use it to repaint without polling the snapshot.
pub type PhaseHook = Arc<dyn Fn(WebsitePhase) + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebsitePhase {
    Waiting,
    Installing,
    Closed,
}

#[derive(Clone, Debug)]
pub struct WebsiteSnapshot {
    pub phase: WebsitePhase,
    pub watched_directory: Option<PathBuf>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug)]
struct State {
    phase: WebsitePhase,
    last_error: Option<String>,
}

/// Coordinates browser download, manual file selection and installation.
/// Clones share the current phase and watcher generation.
#[derive(Clone)]
pub struct WebsiteInstallFlow {
    controller: AddonsController,
    registry: SourceRegistry,
    remote: RemoteAddon,
    release: AddonRelease,
    channel: Option<ReleaseChannel>,
    downloads_directory: Option<PathBuf>,
    watch_interval: Duration,
    opener: OpenHook,
    picker: Option<PickHook>,
    confirmer: Option<ConfirmHook>,
    phase_hook: PhaseHook,
    state: Arc<Mutex<State>>,
    watcher: Arc<Mutex<Option<DownloadWatcher>>>,
    generation: Arc<AtomicU64>,
}

impl WebsiteInstallFlow {
    pub fn new(
        controller: AddonsController,
        registry: SourceRegistry,
        remote: RemoteAddon,
        release: AddonRelease,
        channel: Option<ReleaseChannel>,
        downloads_directory: Option<PathBuf>,
    ) -> Self {
        let downloads_directory = downloads_directory.or_else(dirs::download_dir);
        Self {
            controller,
            registry,
            remote,
            release,
            channel,
            downloads_directory,
            watch_interval: Duration::from_secs(1),
            opener: Arc::new(|_| {}),
            picker: None,
            confirmer: None,
            phase_hook: Arc::new(|_| {}),
            state: Arc::new(Mutex::new(State {
                phase: WebsitePhase::Waiting,
                last_error: None,
            })),
            watcher: Arc::new(Mutex::new(None)),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn with_opener(mut self, opener: impl Fn(String) + Send + Sync + 'static) -> Self {
        self.opener = Arc::new(opener);
        self
    }

    pub fn with_file_picker<F, Fut>(mut self, picker: F) -> Self
    where
        F: Fn(Option<PathBuf>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<PathBuf>> + Send + 'static,
    {
        self.picker = Some(Arc::new(move |directory| Box::pin(picker(directory))));
        self
    }

    pub fn with_confirmer<F, Fut>(mut self, confirmer: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        self.confirmer = Some(Arc::new(move |message| Box::pin(confirmer(message))));
        self
    }

    pub fn with_phase_hook(mut self, hook: impl Fn(WebsitePhase) + Send + Sync + 'static) -> Self {
        self.phase_hook = Arc::new(hook);
        self
    }

    pub fn with_watch_interval(mut self, interval: Duration) -> Self {
        self.watch_interval = interval;
        self
    }

    pub fn snapshot(&self) -> WebsiteSnapshot {
        let state = self.state.lock().unwrap();
        WebsiteSnapshot {
            phase: state.phase,
            watched_directory: self.downloads_directory.clone(),
            last_error: state.last_error.clone(),
        }
    }

    /// Open the download page immediately and start watching the configured
    /// (or system) Downloads directory.
    pub fn start(&self) {
        self.open_download_page();
        self.arm_watcher();
    }

    pub fn page_url(&self) -> Option<String> {
        self.registry
            .get(self.remote.source)
            .and_then(|source| source.website_download_url(&self.remote, &self.release))
    }

    pub fn open_download_page(&self) {
        if self.state.lock().unwrap().phase != WebsitePhase::Waiting {
            return;
        }
        if let Some(url) = self.page_url() {
            (self.opener)(url);
        }
    }

    /// Pick a local archive, requiring confirmation when its name differs
    /// from the release's expected filename.
    pub async fn pick_file(&self) -> bool {
        if self.state.lock().unwrap().phase != WebsitePhase::Waiting {
            return false;
        }
        let Some(picker) = self.picker.clone() else {
            return false;
        };
        let picked = picker(self.downloads_directory.clone()).await;
        let Some(path) = picked else {
            return false;
        };
        let expected = self.file_name();
        let chosen = base_name(&path);
        if !expected.is_empty() && !DownloadWatcher::matches(&chosen, &expected) {
            let message = format!(
                "Erwartet wird „{expected}“, gewählt wurde „{chosen}“. Die Datei wird trotzdem als {} {} installiert.",
                self.remote.name, self.release.version
            );
            let confirmed = match self.confirmer.as_ref() {
                Some(confirmer) => confirmer(message).await,
                None => false,
            };
            if !confirmed {
                return false;
            }
        }
        self.install(path).await
    }

    /// Install a watched or manually chosen archive. Failure returns to the
    /// waiting phase and arms a fresh watcher even for the same directory.
    pub async fn install(&self, path: PathBuf) -> bool {
        {
            let mut state = self.state.lock().unwrap();
            if state.phase != WebsitePhase::Waiting {
                return false;
            }
            state.phase = WebsitePhase::Installing;
            state.last_error = None;
        }
        (self.phase_hook)(WebsitePhase::Installing);
        self.cancel_watcher();
        let generation = self.generation.load(Ordering::SeqCst);
        let installed = self
            .controller
            .install(&self.remote, &self.release, self.channel, Some(&path))
            .await;
        if !self.install_is_current(generation) {
            return false;
        }
        if installed {
            {
                let mut state = self.state.lock().unwrap();
                if state.phase != WebsitePhase::Installing
                    || self.generation.load(Ordering::SeqCst) != generation
                {
                    return false;
                }
                state.phase = WebsitePhase::Closed;
                state.last_error = None;
            }
            (self.phase_hook)(WebsitePhase::Closed);
            return true;
        }

        let error = self
            .controller
            .logs()
            .last()
            .map(|entry| entry.message.clone())
            .unwrap_or_else(|| "Installation fehlgeschlagen".to_string());
        {
            let mut state = self.state.lock().unwrap();
            if state.phase != WebsitePhase::Installing
                || self.generation.load(Ordering::SeqCst) != generation
            {
                return false;
            }
            state.phase = WebsitePhase::Waiting;
            state.last_error = Some(error);
        }
        (self.phase_hook)(WebsitePhase::Waiting);
        if self.generation.load(Ordering::SeqCst) != generation {
            return false;
        }
        self.arm_watcher();
        false
    }

    fn install_is_current(&self, generation: u64) -> bool {
        self.state.lock().unwrap().phase == WebsitePhase::Installing
            && self.generation.load(Ordering::SeqCst) == generation
    }

    /// Close the flow and stop the active watcher.
    pub fn cancel(&self) {
        let transitioned = {
            let mut state = self.state.lock().unwrap();
            let transitioned = state.phase != WebsitePhase::Closed;
            state.phase = WebsitePhase::Closed;
            transitioned
        };
        self.cancel_watcher();
        if transitioned {
            (self.phase_hook)(WebsitePhase::Closed);
        }
    }

    fn file_name(&self) -> String {
        self.release.file_name.clone().unwrap_or_default()
    }

    fn cancel_watcher(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(watcher) = self.watcher.lock().unwrap().take() {
            watcher.cancel();
        }
    }

    fn arm_watcher(&self) {
        self.cancel_watcher();
        let Some(directory) = self.downloads_directory.clone() else {
            return;
        };
        if self.state.lock().unwrap().phase != WebsitePhase::Waiting {
            return;
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let watcher = DownloadWatcher::new(
            directory,
            self.file_name(),
            self.remote.name.clone(),
            self.watch_interval,
        );
        *self.watcher.lock().unwrap() = Some(watcher.clone());
        if self.state.lock().unwrap().phase != WebsitePhase::Waiting {
            watcher.cancel();
            self.watcher.lock().unwrap().take();
            return;
        }
        // Take the snapshot before spawning, just like Dart's `wait().then`.
        let waiting = watcher.wait();
        let flow = self.clone();
        tokio::spawn(async move {
            if let Some(path) = waiting.await
                && flow.generation.load(Ordering::SeqCst) == generation
            {
                flow.install(path).await;
            }
        });
    }
}

fn base_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
