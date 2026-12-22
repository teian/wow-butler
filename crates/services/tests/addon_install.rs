use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use url::Url;
use wiremock::matchers::{header, header_regex, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::models::{
    AddonAlternative, AddonFolder, AddonRelease, AddonSourceId, AppSettings, GameFlavor,
    InstalledAddon, ReleaseChannel, RemoteAddon, WowClientType, WowInstallation,
};
use wow_butler_services::addon_service::{AddonService, ProgressCallback};
use wow_butler_services::addons_controller::{AddonsController, LogLevel, QueueStage};
use wow_butler_services::storage::Storage;
use wow_butler_services::website_install::{WebsiteInstallFlow, WebsitePhase};
use wow_butler_sources::addon_source::{AddonMatch, AddonSource, SourceResult};
use wow_butler_sources::curseforge_source::CurseForgeSource;
use wow_butler_sources::{ApiClient, SharedSource, SourceRegistry};

#[derive(Clone)]
struct InstallSource {
    id: AddonSourceId,
    by_id: HashMap<String, RemoteAddon>,
    search_results: Vec<RemoteAddon>,
}

impl InstallSource {
    fn new() -> Self {
        Self {
            id: AddonSourceId::CurseForge,
            by_id: HashMap::new(),
            search_results: Vec::new(),
        }
    }
}

#[async_trait]
impl AddonSource for InstallSource {
    fn id(&self) -> AddonSourceId {
        self.id
    }

    async fn featured(&self, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(Vec::new())
    }

    async fn search(&self, _query: &str, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(self.search_results.clone())
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        _flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        Ok(self.by_id.get(external_id).cloned())
    }

    async fn get_many(
        &self,
        ids: &[String],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<RemoteAddon>> {
        Ok(ids
            .iter()
            .filter_map(|id| self.by_id.get(id).cloned())
            .collect())
    }

    async fn match_folders(
        &self,
        _folders: &[AddonFolder],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        Ok(Vec::new())
    }
}

fn registry(source: SharedSource) -> SourceRegistry {
    registry_many(vec![source])
}

fn registry_many(sources: Vec<SharedSource>) -> SourceRegistry {
    let settings = AppSettings {
        source_priority: sources.iter().map(|source| source.id()).collect(),
        ..Default::default()
    };
    let sources = sources
        .into_iter()
        .map(|source| (source.id(), source))
        .collect();
    SourceRegistry::new(&settings, sources).unwrap()
}

fn service_with_api(api: ApiClient, registry: SourceRegistry) -> AddonService {
    AddonService::new(
        api,
        move || registry.clone(),
        || ReleaseChannel::Stable,
        || false,
    )
}

fn service(registry: SourceRegistry) -> AddonService {
    service_with_api(ApiClient::new(), registry)
}

fn installation(temp: &tempfile::TempDir) -> WowInstallation {
    WowInstallation {
        id: "0123456789abcdef".to_string(),
        label: "Test".to_string(),
        client_path: temp.path().to_string_lossy().into_owned(),
        client_type: WowClientType::Retail,
        flavor: GameFlavor::Retail,
        game_version: None,
    }
}

fn remote(id: &str, name: &str, download_url: String) -> RemoteAddon {
    RemoteAddon {
        source: AddonSourceId::CurseForge,
        external_id: id.to_string(),
        name: name.to_string(),
        author: Some("Author".to_string()),
        downloads_allowed: true,
        releases: vec![AddonRelease {
            id: format!("{id}-release"),
            version: "1.0".to_string(),
            channel: ReleaseChannel::Stable,
            download_url,
            interfaces: vec![110200],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn target(remote: &RemoteAddon) -> InstalledAddon {
    InstalledAddon {
        id: format!("id-{}", remote.external_id),
        name: remote.name.clone(),
        folders: vec![remote.name.clone()],
        source: Some(remote.source),
        external_id: Some(remote.external_id.clone()),
        installed_release_id: Some("old".to_string()),
        installed_version: Some("0.9".to_string()),
        latest_release: remote.releases.first().cloned(),
        ..Default::default()
    }
}

fn zip_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn write_zip(path: &std::path::Path, entries: &[(&str, &str)]) {
    std::fs::write(path, zip_bytes(entries)).unwrap();
}

fn progress() -> (ProgressCallback, Arc<Mutex<Vec<f64>>>) {
    let values = Arc::new(Mutex::new(Vec::new()));
    let callback_values = values.clone();
    let callback: ProgressCallback = Arc::new(move |value| {
        callback_values.lock().unwrap().push(value);
    });
    (callback, values)
}

#[tokio::test]
async fn local_prepare_apply_preserves_records_and_cleans_staging() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let addons = inst.addons_path();
    std::fs::create_dir_all(addons.join("Foo")).unwrap();
    std::fs::create_dir_all(addons.join("Foo_Options")).unwrap();
    std::fs::create_dir_all(addons.join("Other")).unwrap();
    std::fs::write(addons.join("Foo/old.lua"), "old").unwrap();
    std::fs::write(addons.join("Other/keep.lua"), "keep").unwrap();
    let archive = temp.path().join("local.zip");
    write_zip(
        &archive,
        &[
            ("Foo/Foo.toc", "## Title: Foo\n"),
            ("Foo/new.lua", "new"),
            ("Foo_Options/Foo_Options.toc", "## Title: Options\n"),
        ],
    );
    let remote = remote("7", "Foo", String::new());
    let mut release = remote.releases[0].clone();
    release.id = "new".to_string();
    release.version = "2.0".to_string();
    release.download_url.clear();
    let existing = InstalledAddon {
        id: "stable".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string(), "Foo_Options".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        channel: ReleaseChannel::Beta,
        auto_update: false,
        ignored: true,
        pinned: true,
        manual_source: true,
        alternatives: vec![AddonAlternative {
            source: AddonSourceId::Wago,
            external_id: "99".to_string(),
            name: "Foo".to_string(),
            downloads_allowed: true,
        }],
        installed_at: Some("2020-01-01T00:00:00.000".to_string()),
        ..Default::default()
    };
    let other = InstalledAddon {
        id: "other".to_string(),
        name: "Other".to_string(),
        folders: vec!["Other".to_string()],
        ..Default::default()
    };
    let service = service(registry(Arc::new(InstallSource::new())));
    let (callback, values) = progress();

    let prepared = service
        .prepare_file(&inst, &remote, &release, &archive, Some(callback.clone()))
        .await
        .unwrap();
    assert!(prepared.staging_path().exists());
    assert_eq!(prepared.folders().len(), 2);
    let result = service
        .apply(
            &inst,
            &[existing, other],
            prepared,
            None,
            Some(callback),
            None,
        )
        .await
        .unwrap();

    let installed = result.iter().find(|addon| addon.id == "stable").unwrap();
    assert_eq!(installed.channel, ReleaseChannel::Beta);
    assert!(!installed.auto_update && installed.ignored && installed.manual_source);
    assert!(!installed.pinned);
    assert_eq!(installed.alternatives.len(), 1);
    assert_eq!(installed.installed_version.as_deref(), Some("2.0"));
    assert_eq!(installed.installed_release_id.as_deref(), Some("new"));
    assert_eq!(installed.folders.first().map(String::as_str), Some("Foo"));
    assert_ne!(
        installed.installed_at.as_deref(),
        Some("2020-01-01T00:00:00.000")
    );
    assert!(addons.join("Foo/new.lua").exists());
    assert!(!addons.join("Foo/old.lua").exists());
    assert!(addons.join("Other/keep.lua").exists());
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
    let values = values.lock().unwrap();
    for expected in [0.8, 0.85, 0.95, 1.0] {
        assert!(values.contains(&expected), "missing progress {expected}");
    }
}

#[tokio::test]
async fn prepare_retries_download_with_the_second_user_agent() {
    let server = MockServer::start().await;
    let api = ApiClient::new();
    let curseforge = CurseForgeSource::with_base_url(
        api.clone(),
        Some("synthetic-key".to_string()),
        Url::parse(&server.uri()).unwrap(),
    );
    let service = service_with_api(api, registry(Arc::new(curseforge)));
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let archive = zip_bytes(&[("Foo/Foo.toc", "## Title: Foo\n")]);
    let fresh_url = format!("{}/cdn.zip", server.uri());
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .and(header("x-api-key", "synthetic-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": fresh_url
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn.zip"))
        .and(header_regex("user-agent", "^Mozilla/5\\.0 "))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn.zip"))
        .and(header_regex("user-agent", "^WowUp-Client/2\\.25\\.4 "))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
        .mount(&server)
        .await;
    let remote = remote("42", "Foo", format!("{}/fallback.zip", server.uri()));
    let mut release = remote.releases[0].clone();
    release.id = "1234".to_string();

    let prepared = service
        .prepare(&inst, &remote, &release, None)
        .await
        .unwrap();
    assert_eq!(prepared.folders().len(), 1);
    let requests = server.received_requests().await.unwrap();
    let cdn: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/cdn.zip")
        .collect();
    assert_eq!(cdn.len(), 2);
    assert_eq!(
        cdn[0].headers["user-agent"],
        CurseForgeSource::BROWSER_USER_AGENT
    );
    assert_eq!(
        cdn[1].headers["user-agent"],
        CurseForgeSource::wowup_cf_user_agent()
    );
    prepared.discard().await;
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
}

#[tokio::test]
async fn install_processes_dependencies_and_contains_failures() {
    let server = MockServer::start().await;
    for (route, folder) in [("/main.zip", "Main"), ("/dep.zip", "Dep")] {
        let body = zip_bytes(&[(
            &format!("{folder}/{folder}.toc"),
            &format!("## Title: {folder}\n"),
        )]);
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/bad.zip"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let mut source = InstallSource::new();
    source.by_id.insert(
        "dep".to_string(),
        remote("dep", "Dep", format!("{}/dep.zip", server.uri())),
    );
    source.by_id.insert(
        "bad".to_string(),
        remote("bad", "Bad", format!("{}/bad.zip", server.uri())),
    );
    let service = service(registry(Arc::new(source)));
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut main = remote("main", "Main", format!("{}/main.zip", server.uri()));
    main.releases[0].dependencies = vec!["dep".to_string(), "bad".to_string(), "dep".to_string()];
    let release = main.releases[0].clone();

    let result = service
        .install(&inst, &[], &main, &release, None, None, None)
        .await
        .unwrap();
    assert_eq!(result.len(), 2);
    assert!(result.iter().any(|addon| addon.name == "Main"));
    assert!(result.iter().any(|addon| addon.name == "Dep"));
    assert!(!result.iter().any(|addon| addon.name == "Bad"));
    assert!(inst.addons_path().join("Main/Main.toc").exists());
    assert!(inst.addons_path().join("Dep/Dep.toc").exists());
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
}

#[tokio::test]
async fn invalid_archive_cleans_staging_and_reports_german_error() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let archive = temp.path().join("empty.zip");
    write_zip(&archive, &[("readme.txt", "not an addon")]);
    let remote = remote("7", "Foo", String::new());
    let release = remote.releases[0].clone();
    let service = service(registry(Arc::new(InstallSource::new())));

    let error = service
        .prepare_file(&inst, &remote, &release, &archive, None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Foo: Archiv enthält keine Addon-Ordner.");
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
}

#[tokio::test]
async fn update_marks_an_already_installed_release_without_downloading() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let remote = remote("7", "Foo", "http://127.0.0.1:1/not-used.zip".to_string());
    let mut source = InstallSource::new();
    source.by_id.insert("7".to_string(), remote.clone());
    let service = service(registry(Arc::new(source)));
    let addon = InstalledAddon {
        id: "a".to_string(),
        name: "Foo".to_string(),
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        installed_release_id: Some(remote.releases[0].id.clone()),
        ..Default::default()
    };

    let addons = vec![addon.clone()];
    let result = service
        .update(&inst, &addons, &addon, None, false)
        .await
        .unwrap();
    assert_eq!(
        result[0].latest_release.as_ref().unwrap().id,
        remote.releases[0].id
    );
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
}

#[tokio::test]
async fn controller_parallel_updates_commit_all_and_backup_once() {
    let server = MockServer::start().await;
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut source = InstallSource::new();
    let mut targets = Vec::new();
    for name in ["Alpha", "Beta", "Gamma"] {
        let id = name.to_lowercase();
        let remote = remote(&id, name, format!("{}/{name}.zip", server.uri()));
        let toc = format!("{name}/{name}.toc");
        let title = format!("## Title: {name}\n");
        let lua = format!("{name}/main.lua");
        let body = zip_bytes(&[(toc.as_str(), title.as_str()), (lua.as_str(), "--")]);
        Mock::given(method("GET"))
            .and(path(format!("/{name}.zip")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
            .mount(&server)
            .await;
        source.by_id.insert(id, remote.clone());
        targets.push(target(&remote));
    }
    let addon_service = service(registry(Arc::new(source)));
    let storage = Storage::new(temp.path().join("data"));
    let settings = AppSettings {
        parallel_downloads: 2,
        backup_before_update: true,
        ..Default::default()
    };
    let backup_calls = Arc::new(AtomicUsize::new(0));
    let hook_calls = backup_calls.clone();
    let controller =
        AddonsController::new(inst.clone(), addon_service, storage.clone(), move || {
            settings.clone()
        })
        .with_backup_hook(move |_, _| {
            let calls = hook_calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok("WTF gesichert → /tmp/backup".to_string())
            }
        });
    controller.set_addons(targets.clone());

    controller.update_many(&targets).await;

    assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
    let state = controller.state();
    assert!(state.queue_done());
    assert_eq!(state.queue.len(), 3);
    assert!(
        state
            .queue
            .iter()
            .all(|item| item.stage == QueueStage::Done && item.progress == 1.0)
    );
    assert_eq!(state.addons.len(), 3);
    assert_eq!(
        state.backup_message.as_deref(),
        Some("WTF gesichert → /tmp/backup")
    );
    let persisted = storage.load_addons(&inst.id).await;
    assert_eq!(persisted.len(), 3);
    for name in ["Alpha", "Beta", "Gamma"] {
        assert!(inst.addons_path().join(name).join("main.lua").exists());
    }
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
    controller.clear_queue();
    assert!(controller.state().queue.is_empty());
    assert!(controller.state().backup_message.is_none());
}

#[tokio::test]
async fn controller_marks_failed_reinstall_and_clears_finished_queue() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/bad.zip"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let remote = remote("bad", "Bad", format!("{}/bad.zip", server.uri()));
    let mut source = InstallSource::new();
    source.by_id.insert("bad".to_string(), remote.clone());
    let addon_service = service(registry(Arc::new(source)));
    let storage = Storage::new(temp.path().join("data"));
    let sink_entries = Arc::new(Mutex::new(Vec::new()));
    let sink = sink_entries.clone();
    let controller = AddonsController::new(inst.clone(), addon_service, storage, || {
        AppSettings::default()
    })
    .with_log_sink(Arc::new(move |level, message, toast| {
        sink.lock()
            .unwrap()
            .push((level, message.to_string(), toast));
    }));
    let mut addon = target(&remote);
    addon.installed_release_id = Some(remote.releases[0].id.clone());
    controller.set_addons(vec![addon.clone()]);

    controller.reinstall(&addon).await;

    let state = controller.state();
    assert_eq!(state.queue.len(), 1);
    assert_eq!(state.queue[0].from_version.as_deref(), Some("0.9"));
    assert_eq!(state.queue[0].stage, QueueStage::Failed);
    assert!(state.queue[0].error.as_deref().unwrap().contains("500"));
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Error)
    );
    let sink_entries = sink_entries.lock().unwrap();
    assert_eq!(sink_entries.len(), 1);
    assert_eq!(sink_entries[0].0, LogLevel::Error);
    assert!(sink_entries[0].2);
    assert_eq!(sink_entries[0].1, controller.logs()[0].message);
    drop(sink_entries);
    controller.clear_queue();
    assert!(controller.state().queue.is_empty());
}

#[tokio::test]
async fn controller_local_install_clears_progress_and_logs_success() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let archive = temp.path().join("local.zip");
    write_zip(&archive, &[("Foo/Foo.toc", "## Title: Foo\n")]);
    let remote = remote("7", "Foo", String::new());
    let release = remote.releases[0].clone();
    let addon_service = service(registry(Arc::new(InstallSource::new())));
    let storage = Storage::new(temp.path().join("data"));
    let controller = AddonsController::new(inst.clone(), addon_service, storage, || {
        AppSettings::default()
    });

    assert!(
        controller
            .install(&remote, &release, None, Some(&archive))
            .await
    );
    assert!(controller.state().installing.is_empty());
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success)
    );
    assert!(inst.addons_path().join("Foo/Foo.toc").exists());
}

#[tokio::test]
async fn website_flow_opens_page_and_confirms_manual_mismatch() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let downloads = temp.path().join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let archive = temp.path().join("Details-1.0-beta.zip");
    write_zip(&archive, &[("Details/Details.toc", "## Title: Details\n")]);
    let mut remote = remote("7", "Details", String::new());
    remote.website_url = Some("https://example.invalid/details".to_string());
    let mut release = remote.releases[0].clone();
    release.file_name = Some("Details-1.0.zip".to_string());
    let registry = registry(Arc::new(InstallSource::new()));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry.clone()),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let opened = Arc::new(Mutex::new(Vec::new()));
    let opened_hook = opened.clone();
    let confirmations = Arc::new(Mutex::new(Vec::new()));
    let confirmations_hook = confirmations.clone();
    let picked = archive.clone();
    let flow =
        WebsiteInstallFlow::new(controller, registry, remote, release, None, Some(downloads))
            .with_opener(move |url| opened_hook.lock().unwrap().push(url))
            .with_file_picker(move |_| {
                let picked = picked.clone();
                async move { Some(picked) }
            })
            .with_confirmer(move |message| {
                let confirmations = confirmations_hook.clone();
                async move {
                    confirmations.lock().unwrap().push(message);
                    true
                }
            })
            .with_watch_interval(Duration::from_millis(20));

    flow.start();
    assert!(flow.pick_file().await);

    assert_eq!(flow.snapshot().phase, WebsitePhase::Closed);
    assert_eq!(
        opened.lock().unwrap().as_slice(),
        ["https://example.invalid/details"]
    );
    let confirmations = confirmations.lock().unwrap();
    assert_eq!(confirmations.len(), 1);
    assert!(confirmations[0].contains("Details-1.0.zip"));
    assert!(confirmations[0].contains("Details-1.0-beta.zip"));
    drop(confirmations);
    assert!(inst.addons_path().join("Details/Details.toc").exists());
    flow.cancel();
}

#[tokio::test]
async fn website_flow_declined_mismatch_does_not_install() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let archive = temp.path().join("Details-1.0-beta.zip");
    write_zip(&archive, &[("Details/Details.toc", "## Title: Details\n")]);
    let remote = remote("7", "Details", String::new());
    let mut release = remote.releases[0].clone();
    release.file_name = Some("Details-1.0.zip".to_string());
    let registry = registry(Arc::new(InstallSource::new()));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry.clone()),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let picked = archive.clone();
    let flow = WebsiteInstallFlow::new(
        controller,
        registry,
        remote,
        release,
        None,
        Some(temp.path().to_path_buf()),
    )
    .with_file_picker(move |_| {
        let picked = picked.clone();
        async move { Some(picked) }
    })
    .with_confirmer(|_| async { false });

    assert!(!flow.pick_file().await);
    assert_eq!(flow.snapshot().phase, WebsitePhase::Waiting);
    assert!(!inst.addons_path().join("Details/Details.toc").exists());
    flow.cancel();
}

#[tokio::test]
async fn website_flow_rearms_watcher_after_a_failed_archive() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let downloads = temp.path().join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let invalid = temp.path().join("invalid.zip");
    std::fs::write(&invalid, b"not a zip").unwrap();
    let remote = remote("good", "Good", String::new());
    let release = remote.releases[0].clone();
    let registry = registry(Arc::new(InstallSource::new()));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry.clone()),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let picked = invalid.clone();
    let flow = WebsiteInstallFlow::new(
        controller.clone(),
        registry,
        remote,
        release,
        None,
        Some(downloads.clone()),
    )
    .with_file_picker(move |_| {
        let picked = picked.clone();
        async move { Some(picked) }
    })
    .with_watch_interval(Duration::from_millis(20));

    flow.start();
    assert!(!flow.pick_file().await);
    assert_eq!(flow.snapshot().phase, WebsitePhase::Waiting);
    assert!(flow.snapshot().last_error.is_some());

    let valid = downloads.join("Good.zip");
    write_zip(&valid, &[("Good/Good.toc", "## Title: Good\n")]);
    let mut closed = false;
    for _ in 0..100 {
        if flow.snapshot().phase == WebsitePhase::Closed {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(closed, "watcher did not install the valid retry archive");
    assert!(inst.addons_path().join("Good/Good.toc").exists());
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Error)
    );
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success)
    );
    flow.cancel();
}

#[tokio::test]
async fn website_flow_cancel_during_install_rejects_late_completion() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let downloads = temp.path().join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    // Many entries keep apply/commit busy across several awaits so the
    // cancellation below lands while the install is genuinely in flight.
    let mut entries = vec![(
        "Details/Details.toc".to_string(),
        "## Title: Details\n".to_string(),
    )];
    for ix in 0..64 {
        entries.push((format!("Details/file{ix}.lua"), format!("-- {ix}\n")));
    }
    let entry_refs: Vec<(&str, &str)> = entries
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect();
    let archive = temp.path().join("Details-1.0.zip");
    write_zip(&archive, &entry_refs);
    let mut remote = remote("7", "Details", String::new());
    remote.website_url = Some("https://example.invalid/details".to_string());
    let mut release = remote.releases[0].clone();
    release.file_name = Some("Details-1.0.zip".to_string());
    let registry = registry(Arc::new(InstallSource::new()));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry.clone()),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let transitions = Arc::new(Mutex::new(Vec::new()));
    let transitions_hook = transitions.clone();
    let picked = archive.clone();
    let flow = WebsiteInstallFlow::new(
        controller,
        registry,
        remote,
        release,
        None,
        Some(downloads.clone()),
    )
    .with_file_picker(move |_| {
        let picked = picked.clone();
        async move { Some(picked) }
    })
    .with_phase_hook(move |phase| transitions_hook.lock().unwrap().push(phase))
    .with_watch_interval(Duration::from_millis(20));

    flow.start();
    let in_flight = {
        let flow = flow.clone();
        tokio::spawn(async move { flow.pick_file().await })
    };
    // Run the pick task up to its first suspension point inside the
    // controller install, then cancel with no await in between: on the
    // current-thread runtime the install cannot advance between the phase
    // check and the cancel, so the completion below is genuinely late.
    let mut saw_installing = false;
    for _ in 0..64 {
        tokio::task::yield_now().await;
        match flow.snapshot().phase {
            WebsitePhase::Installing => {
                saw_installing = true;
                break;
            }
            WebsitePhase::Closed => break,
            WebsitePhase::Waiting => {}
        }
    }
    assert!(saw_installing, "install never entered the installing phase");
    flow.cancel();

    // The controller install really did complete late; the flow must reject
    // the result instead of reporting success or resurrecting itself.
    assert!(
        !in_flight.await.unwrap(),
        "late completion reported success after cancel"
    );
    assert!(inst.addons_path().join("Details/Details.toc").exists());
    assert_eq!(flow.snapshot().phase, WebsitePhase::Closed);

    // No retry watcher may re-arm: a new archive afterwards changes nothing.
    let late = downloads.join("Details-1.0.zip");
    write_zip(&late, &[("Details/Details.toc", "## Title: Details\n")]);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(flow.snapshot().phase, WebsitePhase::Closed);

    let transitions = transitions.lock().unwrap();
    assert_eq!(
        transitions.as_slice(),
        [WebsitePhase::Installing, WebsitePhase::Closed]
    );
}

#[tokio::test]
async fn loose_archive_replaces_folders_and_cleans_staging() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let addons = inst.addons_path();
    std::fs::create_dir_all(addons.join("MyAddon")).unwrap();
    std::fs::create_dir_all(addons.join("Other")).unwrap();
    std::fs::write(addons.join("MyAddon/old.lua"), "old").unwrap();
    std::fs::write(addons.join("Other/keep.lua"), "keep").unwrap();
    let archive = temp.path().join("loose.zip");
    write_zip(
        &archive,
        &[
            ("MyAddon/MyAddon.toc", "## Title: MyAddon\n"),
            ("MyAddon/new.lua", "new"),
        ],
    );
    let service = service(registry(Arc::new(InstallSource::new())));

    let folders = service.install_archive(&inst, &archive).await.unwrap();
    assert_eq!(folders, ["MyAddon"]);
    assert!(addons.join("MyAddon/new.lua").exists());
    assert!(!addons.join("MyAddon/old.lua").exists());
    assert!(addons.join("Other/keep.lua").exists());
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());

    let empty = temp.path().join("empty.zip");
    write_zip(&empty, &[("readme.txt", "not an addon")]);
    let error = service.install_archive(&inst, &empty).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "empty.zip: Archiv enthält keine Addon-Ordner."
    );
    assert!(!inst.interface_path().join(".wow-butler-staging").exists());
}

#[tokio::test]
async fn controller_loose_archive_rescans_and_persists_local_addon() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let archive = temp.path().join("loose.zip");
    write_zip(&archive, &[("MyAddon/MyAddon.toc", "## Title: MyAddon\n")]);
    let storage = Storage::new(temp.path().join("data"));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry(Arc::new(InstallSource::new()))),
        storage.clone(),
        AppSettings::default,
    );

    assert!(controller.install_archive(&archive).await);
    let state = controller.state();
    assert!(!state.scanning);
    assert_eq!(state.addons.len(), 1);
    assert_eq!(state.addons[0].name, "MyAddon");
    assert!(state.addons[0].source.is_none());
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Success)
    );
    assert_eq!(storage.load_addons(&inst.id).await.len(), 1);

    let empty = temp.path().join("empty.zip");
    write_zip(&empty, &[("readme.txt", "not an addon")]);
    assert!(!controller.install_archive(&empty).await);
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Error)
    );
}

#[tokio::test]
async fn controller_preferences_and_batch_uninstall_persist() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    for name in ["Local", "Managed"] {
        let directory = inst.addons_path().join(name);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("main.lua"), name).unwrap();
    }
    let local = InstalledAddon {
        id: "local".to_string(),
        name: "Local".to_string(),
        folders: vec!["Local".to_string()],
        ..Default::default()
    };
    let managed = InstalledAddon {
        id: "managed".to_string(),
        name: "Managed".to_string(),
        folders: vec!["Managed".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        ..Default::default()
    };
    let storage = Storage::new(temp.path().join("data"));
    let controller = AddonsController::new(
        inst.clone(),
        service(registry(Arc::new(InstallSource::new()))),
        storage.clone(),
        AppSettings::default,
    );
    controller.set_addons(vec![local.clone(), managed.clone()]);
    let ids = vec!["local".to_string(), "managed".to_string()];

    controller.set_auto_update(&managed, false).await;
    controller.set_ignored(&ids, true).await;
    controller.set_pinned(&ids, true).await;
    controller.set_external(&ids, true).await;
    controller.set_channel(&local, ReleaseChannel::Beta).await;

    let state = controller.state();
    let local_state = state
        .addons
        .iter()
        .find(|addon| addon.id == "local")
        .unwrap();
    assert_eq!(local_state.channel, ReleaseChannel::Beta);
    assert!(local_state.external && local_state.ignored && local_state.pinned);
    let managed_state = state
        .addons
        .iter()
        .find(|addon| addon.id == "managed")
        .unwrap();
    assert!(!managed_state.external && !managed_state.auto_update);
    assert!(managed_state.ignored && managed_state.pinned);
    assert_eq!(storage.load_addons(&inst.id).await.len(), 2);

    controller.uninstall_many(&[local, managed]).await;
    assert!(controller.state().addons.is_empty());
    assert!(!inst.addons_path().join("Local").exists());
    assert!(!inst.addons_path().join("Managed").exists());
    assert!(
        controller
            .logs()
            .iter()
            .any(|entry| entry.level == LogLevel::Info)
    );
    assert!(storage.load_addons(&inst.id).await.is_empty());
}

#[tokio::test]
async fn controller_find_assign_and_reset_source() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let folder = inst.addons_path().join("Foo");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Foo.toc"), "## Title: Foo\n## Version: 1.0\n").unwrap();
    let mut wago_remote = remote(
        "99",
        "Foo",
        "https://cdn.example.invalid/wago.zip".to_string(),
    );
    wago_remote.source = AddonSourceId::Wago;
    let mut wago = InstallSource::new();
    wago.id = AddonSourceId::Wago;
    wago.search_results = vec![wago_remote.clone()];
    wago.by_id.insert("99".to_string(), wago_remote);
    let registry = registry_many(vec![Arc::new(InstallSource::new()), Arc::new(wago)]);
    let controller = AddonsController::new(
        inst.clone(),
        service(registry),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let addon = InstalledAddon {
        id: "a".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        author: Some("Author".to_string()),
        installed_version: Some("1.0".to_string()),
        ..Default::default()
    };
    controller.set_addons(vec![addon.clone()]);

    assert_eq!(controller.find_alternatives(&addon).await, 1);
    let alternative = controller.state().addons[0].alternatives[0].clone();
    assert_eq!(alternative.key(), "wago:99");
    controller.set_primary_source(&addon, &alternative).await;
    let state = controller.state();
    assert_eq!(state.addons[0].source, Some(AddonSourceId::Wago));
    assert!(state.addons[0].manual_source);
    assert!(
        state.addons[0]
            .alternatives
            .iter()
            .any(|alternative| alternative.key() == "curseforge:7")
    );

    controller.reset_primary_source(&addon).await;
    assert!(!controller.state().addons[0].manual_source);
}

#[tokio::test]
async fn controller_initial_load_checks_and_auto_updates() {
    let server = MockServer::start().await;
    let body = zip_bytes(&[("Foo/Foo.toc", "## Title: Foo\n"), ("Foo/main.lua", "new")]);
    Mock::given(method("GET"))
        .and(path("/startup.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&server)
        .await;
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let folder = inst.addons_path().join("Foo");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Foo.toc"), "## Title: Foo\n## Version: 1.0\n").unwrap();
    let remote = remote("7", "Foo", format!("{}/startup.zip", server.uri()));
    let mut source = InstallSource::new();
    source.by_id.insert("7".to_string(), remote.clone());
    let storage = Storage::new(temp.path().join("data"));
    let addon = target(&remote);
    storage
        .save_addons(&inst.id, std::slice::from_ref(&addon))
        .await
        .unwrap();
    let settings = AppSettings {
        check_on_start: true,
        auto_update: true,
        parallel_downloads: 1,
        backup_before_update: false,
        ..Default::default()
    };
    let controller = AddonsController::new(
        inst.clone(),
        service(registry(Arc::new(source))),
        storage.clone(),
        move || settings.clone(),
    );

    controller.initial_load().await;

    let state = controller.state();
    assert!(state.loaded && !state.checking);
    assert!(state.queue_done());
    let installed = state
        .addons
        .iter()
        .find(|candidate| candidate.id == addon.id)
        .unwrap();
    assert_eq!(
        installed.installed_release_id.as_deref(),
        Some(remote.releases[0].id.as_str())
    );
    assert!(inst.addons_path().join("Foo/main.lua").exists());
    assert_eq!(storage.load_addons(&inst.id).await.len(), 1);

    controller.after_restore(None).await;
    assert!(!controller.state().checking);
}

#[tokio::test]
async fn controller_install_from_manifest_installs_only_missing() {
    let server = MockServer::start().await;
    let body = zip_bytes(&[("Foo/Foo.toc", "## Title: Foo\n")]);
    Mock::given(method("GET"))
        .and(path("/manifest.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&server)
        .await;
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let remote = remote("7", "Foo", format!("{}/manifest.zip", server.uri()));
    let mut source = InstallSource::new();
    source.by_id.insert("7".to_string(), remote.clone());
    let controller = AddonsController::new(
        inst.clone(),
        service(registry(Arc::new(source))),
        Storage::new(temp.path().join("data")),
        AppSettings::default,
    );
    let entry = target(&remote);

    assert_eq!(
        controller
            .install_from_manifest(std::slice::from_ref(&entry))
            .await,
        1
    );
    assert!(inst.addons_path().join("Foo/Foo.toc").exists());
    assert_eq!(controller.install_from_manifest(&[entry]).await, 0);
    controller
        .after_restore(Some(controller.state().addons.clone()))
        .await;
    assert_eq!(controller.state().addons.len(), 1);
}
