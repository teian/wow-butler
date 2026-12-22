//! JSON file persistence below the application-support data directory —
//! ported from `lib/services/storage.dart`.
//!
//! Writes go through a single background writer actor fed by a channel. The
//! send is synchronous, so concurrent saves are processed in call order (the
//! last save wins) and never race on the shared `.tmp` file. Each write goes
//! to `<path>.tmp`, is flushed, then atomically renamed into place. Unparseable
//! files are renamed to `<path>.corrupt` and defaults are returned.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use wow_butler_core::models::{AppSettings, InstalledAddon};

/// Errors from storage operations.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("storage writer stopped")]
    WriterStopped,
}

struct WriteRequest {
    path: PathBuf,
    content: String,
    respond_to: oneshot::Sender<Result<(), StorageError>>,
}

/// JSON file storage rooted at the application data directory.
///
/// Cheap to clone; clones share the same writer actor.
#[derive(Clone)]
pub struct Storage {
    root: PathBuf,
    sender: mpsc::UnboundedSender<WriteRequest>,
}

impl Storage {
    /// Create a storage rooted at `root`, spawning the background writer.
    /// Must be called within a Tokio runtime.
    pub fn new(root: PathBuf) -> Self {
        let (sender, mut receiver) = mpsc::unbounded_channel::<WriteRequest>();
        tokio::spawn(async move {
            while let Some(request) = receiver.recv().await {
                let result = write_json_atomic(&request.path, &request.content).await;
                let _ = request.respond_to.send(result);
            }
        });
        Self { root, sender }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn addons_path(&self, installation_id: &str) -> PathBuf {
        self.root
            .join("addons")
            .join(format!("{}.json", installation_id))
    }

    pub fn cache_path(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Load settings; missing/corrupt files yield defaults.
    pub async fn load_settings(&self) -> AppSettings {
        match self.read_json(&self.settings_path()).await {
            Some(value @ Value::Object(_)) => serde_json::from_value(value).unwrap_or_default(),
            _ => AppSettings::default(),
        }
    }

    /// Save settings. The write is enqueued synchronously (preserving call
    /// order); the returned future completes when the write finishes.
    pub fn save_settings(
        &self,
        settings: &AppSettings,
    ) -> impl std::future::Future<Output = Result<(), StorageError>> + Send + 'static {
        let content = serde_json::to_string_pretty(settings).unwrap_or_default();
        let receiver = self.enqueue(self.settings_path(), content);
        async move { flatten(receiver).await }
    }

    /// Load the addon records for an installation; missing/corrupt yields [].
    pub async fn load_addons(&self, installation_id: &str) -> Vec<InstalledAddon> {
        match self.read_json(&self.addons_path(installation_id)).await {
            Some(value @ Value::Array(_)) => serde_json::from_value(value).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Save addon records for an installation (enqueued synchronously).
    pub fn save_addons(
        &self,
        installation_id: &str,
        addons: &[InstalledAddon],
    ) -> impl std::future::Future<Output = Result<(), StorageError>> + Send + 'static {
        let content = serde_json::to_string_pretty(addons).unwrap_or_default();
        let receiver = self.enqueue(self.addons_path(installation_id), content);
        async move { flatten(receiver).await }
    }

    fn enqueue(
        &self,
        path: PathBuf,
        content: String,
    ) -> oneshot::Receiver<Result<(), StorageError>> {
        let (tx, rx) = oneshot::channel();
        if self
            .sender
            .send(WriteRequest {
                path,
                content,
                respond_to: tx,
            })
            .is_err()
        {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(StorageError::WriterStopped));
            return rx;
        }
        rx
    }

    /// Read and parse a JSON file. Returns `None` when missing or unreadable;
    /// renames unparseable files to `<path>.corrupt` and returns `None`.
    async fn read_json(&self, path: &Path) -> Option<Value> {
        if !tokio::fs::try_exists(path).await.unwrap_or(false) {
            return None;
        }
        let content = tokio::fs::read_to_string(path).await.ok()?;
        match serde_json::from_str(&content) {
            Ok(value) => Some(value),
            Err(_) => {
                let corrupt = append_suffix(path, "corrupt");
                let _ = tokio::fs::rename(path, corrupt).await;
                None
            }
        }
    }
}

async fn flatten(
    receiver: oneshot::Receiver<Result<(), StorageError>>,
) -> Result<(), StorageError> {
    match receiver.await {
        Ok(result) => result,
        Err(_) => Err(StorageError::WriterStopped),
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".");
    os.push(suffix);
    PathBuf::from(os)
}

async fn write_json_atomic(path: &Path, content: &str) -> Result<(), StorageError> {
    use tokio::io::AsyncWriteExt;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = append_suffix(path, "tmp");
    let mut file = tokio::fs::File::create(&tmp).await?;
    file.write_all(content.as_bytes()).await?;
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&tmp, path).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wow_butler_core::models::ReleaseChannel;

    fn tempdir(name: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "wowbutler-storage-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn settings_with_minutes(minutes: u32) -> AppSettings {
        AppSettings {
            update_check_minutes: minutes,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn concurrent_saves_do_not_race_and_last_write_wins() {
        let tmp = tempdir("concurrent");
        let storage = Storage::new(tmp.clone());
        // Enqueue 20 saves synchronously in call order, then await them.
        let mut receivers = Vec::new();
        for i in 0..20 {
            receivers.push(storage.save_settings(&settings_with_minutes(i)));
        }
        for rx in receivers {
            rx.await.unwrap();
        }
        let loaded = storage.load_settings().await;
        assert_eq!(loaded.update_check_minutes, 19, "last write wins");
        assert!(
            !tmp.join("settings.json.tmp").exists(),
            "no temp file left behind"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn settings_round_trip() {
        let tmp = tempdir("roundtrip");
        let storage = Storage::new(tmp.clone());
        let settings = AppSettings {
            wago_api_key: Some("key".into()),
            default_channel: ReleaseChannel::Beta,
            ..Default::default()
        };
        storage.save_settings(&settings).await.unwrap();
        let loaded = storage.load_settings().await;
        assert_eq!(loaded.wago_api_key.as_deref(), Some("key"));
        assert_eq!(loaded.default_channel, ReleaseChannel::Beta);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn addons_round_trip() {
        let tmp = tempdir("addons");
        let storage = Storage::new(tmp.clone());
        let addons = vec![InstalledAddon {
            id: "a".into(),
            name: "Foo".into(),
            folders: vec!["Foo".into()],
            ..Default::default()
        }];
        storage.save_addons("inst1", &addons).await.unwrap();
        let loaded = storage.load_addons("inst1").await;
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Foo");
        assert!(storage.load_addons("missing").await.is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn corrupt_file_is_renamed_and_defaults_loaded() {
        let tmp = tempdir("corrupt");
        let storage = Storage::new(tmp.clone());
        std::fs::write(tmp.join("settings.json"), "{ not valid json").unwrap();
        let loaded = storage.load_settings().await;
        assert_eq!(loaded, AppSettings::default());
        assert!(
            tmp.join("settings.json.corrupt").exists(),
            "corrupt file kept for inspection"
        );
        assert!(!tmp.join("settings.json").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn writes_use_two_space_indent() {
        let tmp = tempdir("indent");
        let storage = Storage::new(tmp.clone());
        storage
            .save_settings(&AppSettings::default())
            .await
            .unwrap();
        let content = std::fs::read_to_string(tmp.join("settings.json")).unwrap();
        assert!(content.contains("\n  \""), "two-space indent: {}", content);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
