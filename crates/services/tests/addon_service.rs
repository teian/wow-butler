use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use wow_butler_core::models::{
    AddonAlternative, AddonSourceId, AppSettings, GameFlavor, InstalledAddon, ReleaseChannel,
    RemoteAddon, WowClientType, WowInstallation,
};
use wow_butler_core::models::{AddonFolder, AddonRelease};
use wow_butler_services::addon_service::AddonService;
use wow_butler_sources::addon_source::{AddonMatch, AddonSource, SourceError, SourceResult};
use wow_butler_sources::{ApiClient, SharedSource, SourceRegistry};

#[derive(Clone)]
struct MockSource {
    id: AddonSourceId,
    unavailable: Option<String>,
    matching: bool,
    text_search: bool,
    matches: Vec<AddonMatch>,
    search_results: Vec<RemoteAddon>,
    by_id: HashMap<String, RemoteAddon>,
    fail_matching: bool,
    fail_get_many: bool,
    fail_search: Arc<AtomicBool>,
    search_calls: Arc<AtomicUsize>,
    get_many_calls: Arc<Mutex<Vec<Vec<String>>>>,
}

impl MockSource {
    fn new(id: AddonSourceId) -> Self {
        Self {
            id,
            unavailable: None,
            matching: true,
            text_search: true,
            matches: Vec::new(),
            search_results: Vec::new(),
            by_id: HashMap::new(),
            fail_matching: false,
            fail_get_many: false,
            fail_search: Arc::new(AtomicBool::new(false)),
            search_calls: Arc::new(AtomicUsize::new(0)),
            get_many_calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn set_fail_search(&self, failed: bool) {
        self.fail_search.store(failed, Ordering::SeqCst);
    }

    fn search_calls(&self) -> usize {
        self.search_calls.load(Ordering::SeqCst)
    }

    fn get_many_calls(&self) -> Vec<Vec<String>> {
        self.get_many_calls.lock().unwrap().clone()
    }
}

fn mock_error() -> SourceError {
    SourceError::InvalidResponse {
        host: "mock".to_string(),
        message: "synthetic failure".to_string(),
    }
}

#[async_trait]
impl AddonSource for MockSource {
    fn id(&self) -> AddonSourceId {
        self.id
    }

    fn unavailable_reason(&self) -> Option<String> {
        self.unavailable.clone()
    }

    fn supports_matching(&self) -> bool {
        self.matching
    }

    fn supports_text_search(&self) -> bool {
        self.text_search
    }

    async fn featured(&self, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(Vec::new())
    }

    async fn search(&self, _query: &str, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        self.search_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_search.load(Ordering::SeqCst) {
            Err(mock_error())
        } else {
            Ok(self.search_results.clone())
        }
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
        self.get_many_calls.lock().unwrap().push(ids.to_vec());
        if self.fail_get_many {
            return Err(mock_error());
        }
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
        if self.fail_matching {
            Err(mock_error())
        } else {
            Ok(self.matches.clone())
        }
    }
}

fn remote(
    source: AddonSourceId,
    id: &str,
    name: &str,
    author: &str,
    downloads_allowed: bool,
) -> RemoteAddon {
    RemoteAddon {
        source,
        external_id: id.to_string(),
        name: name.to_string(),
        author: Some(author.to_string()),
        downloads_allowed,
        releases: vec![AddonRelease {
            id: format!("{id}-release"),
            version: "1.0".to_string(),
            channel: ReleaseChannel::Stable,
            download_url: if downloads_allowed {
                format!("https://cdn.example.invalid/{id}.zip")
            } else {
                String::new()
            },
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn addon_match(remote: RemoteAddon, folders: &[&str]) -> AddonMatch {
    AddonMatch {
        installed_release: remote.releases.first().cloned(),
        addon: remote,
        folders: folders.iter().map(|folder| (*folder).to_string()).collect(),
    }
}

fn registry(sources: Vec<SharedSource>) -> SourceRegistry {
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

fn make_service(registry: SourceRegistry, prefer_downloadable: bool) -> AddonService {
    AddonService::new(
        ApiClient::new(),
        move || registry.clone(),
        || ReleaseChannel::Stable,
        move || prefer_downloadable,
    )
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

fn write_toc(inst: &WowInstallation, folder: &str, extra: &str) {
    let directory = inst.addons_path().join(folder);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join(format!("{folder}.toc")),
        format!("{extra}## Title: {folder}\n## Interface: 110200\n## Version: 1.0\n"),
    )
    .unwrap();
    std::fs::write(directory.join("core.lua"), "-- core").unwrap();
}

#[tokio::test]
async fn sync_preserves_managed_preferences_and_reidentifies_local_records() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Managed", "");
    write_toc(
        &inst,
        "Local",
        "## Title: Local Title\n## Author: Local Author\n## Notes: Local notes\n## Version: 2.0\n## X-Website: https://example.invalid/local\n",
    );
    let managed = InstalledAddon {
        id: "managed-id".to_string(),
        name: "Old managed".to_string(),
        folders: vec!["Managed".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        channel: ReleaseChannel::Beta,
        auto_update: false,
        ignored: true,
        pinned: true,
        manual_source: true,
        downloads_allowed: true,
        ..Default::default()
    };
    let local = InstalledAddon {
        id: "local-id".to_string(),
        name: "Old local".to_string(),
        folders: vec!["Local".to_string()],
        ignored: true,
        pinned: true,
        ..Default::default()
    };
    let service = make_service(registry(Vec::new()), false);

    let result = service.sync(&inst, &[managed, local], false).await.unwrap();
    assert_eq!(result.addons.len(), 2);
    let managed = result
        .addons
        .iter()
        .find(|addon| addon.id == "managed-id")
        .unwrap();
    assert_eq!(managed.folders, ["Managed"]);
    assert_eq!(managed.channel, ReleaseChannel::Beta);
    assert!(!managed.auto_update && managed.ignored && managed.pinned);
    assert!(managed.manual_source);
    assert_eq!(managed.interfaces, [110200]);
    let local = result
        .addons
        .iter()
        .find(|addon| addon.id == "local-id")
        .unwrap();
    assert_eq!(local.name, "Local Title");
    assert_eq!(local.author.as_deref(), Some("Local Author"));
    assert_eq!(local.summary.as_deref(), Some("Local notes"));
    assert_eq!(local.installed_version.as_deref(), Some("2.0"));
    assert_eq!(
        local.website_url.as_deref(),
        Some("https://example.invalid/local")
    );
    assert!(local.ignored && local.pinned);
}

#[tokio::test]
async fn sync_uses_priority_and_defers_website_only_matches_as_alternatives() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "");
    let mut curseforge = MockSource::new(AddonSourceId::CurseForge);
    curseforge.matches = vec![addon_match(
        remote(AddonSourceId::CurseForge, "7", "Foo", "Author", false),
        &["Foo"],
    )];
    let mut wago = MockSource::new(AddonSourceId::Wago);
    let wago_remote = remote(AddonSourceId::Wago, "99", "Foo", "Author", true);
    wago.matches = vec![addon_match(wago_remote, &["Foo"])];
    let service = make_service(registry(vec![Arc::new(curseforge), Arc::new(wago)]), false);

    let result = service.sync(&inst, &[], false).await.unwrap();
    assert_eq!(result.addons.len(), 1);
    let addon = &result.addons[0];
    assert_eq!(addon.source, Some(AddonSourceId::Wago));
    assert!(addon.downloads_allowed);
    assert_eq!(
        addon
            .alternatives
            .iter()
            .map(|alternative| alternative.key())
            .collect::<Vec<_>>(),
        ["curseforge:7"]
    );

    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "");
    let mut first = MockSource::new(AddonSourceId::CurseForge);
    first.matches = vec![addon_match(
        remote(AddonSourceId::CurseForge, "1", "Foo", "Author", true),
        &["Foo"],
    )];
    let mut second = MockSource::new(AddonSourceId::Wago);
    second.matches = vec![addon_match(
        remote(AddonSourceId::Wago, "2", "Foo", "Author", true),
        &["Foo"],
    )];
    let service = make_service(registry(vec![Arc::new(first), Arc::new(second)]), false);
    let result = service.sync(&inst, &[], false).await.unwrap();
    assert_eq!(result.addons[0].source, Some(AddonSourceId::CurseForge));
}

#[tokio::test]
async fn sync_attaches_modules_and_marks_known_external_locals() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(
        &inst,
        "Foo",
        "## Title: Parent\n## Author: Author\n## Version: 3.0\n",
    );
    write_toc(&inst, "Foo_Options", "## Deps: Foo\n");
    write_toc(&inst, "ZygorGuidesViewer", "");
    let service = make_service(registry(Vec::new()), false);

    let result = service.sync(&inst, &[], false).await.unwrap();
    let parent = result
        .addons
        .iter()
        .find(|addon| addon.name == "Parent")
        .unwrap();
    assert_eq!(parent.folders, ["Foo", "Foo_Options"]);
    assert_eq!(parent.installed_version.as_deref(), Some("3.0"));
    let external = result
        .addons
        .iter()
        .find(|addon| addon.name == "ZygorGuidesViewer")
        .unwrap();
    assert!(external.external);
}

#[tokio::test]
async fn sync_contains_source_errors_and_keeps_unconfirmed_website_assignments() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "");
    let mut failing = MockSource::new(AddonSourceId::CurseForge);
    failing.fail_matching = true;
    let service = make_service(registry(vec![Arc::new(failing)]), false);
    let stored = InstalledAddon {
        id: "website-id".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        downloads_allowed: false,
        ..Default::default()
    };

    let result = service.sync(&inst, &[stored], false).await.unwrap();
    assert_eq!(result.warnings.len(), 1);
    assert!(result.warnings[0].contains("CurseForge"));
    assert_eq!(result.addons.len(), 1);
    assert_eq!(result.addons[0].id, "website-id");
    assert_eq!(result.addons[0].source, Some(AddonSourceId::CurseForge));
    assert!(!result.addons[0].downloads_allowed);
}

#[tokio::test]
async fn sync_falls_back_to_a_downloadable_alternative_and_relinks_version() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "## Author: Author\n");
    let cf_remote = remote(AddonSourceId::CurseForge, "7", "Foo", "Author", false);
    let hub_remote = remote(AddonSourceId::WowUp, "99", "Foo", "Author", true);
    let mut curseforge = MockSource::new(AddonSourceId::CurseForge);
    curseforge.matches = vec![addon_match(cf_remote, &["Foo"])];
    let mut wowup = MockSource::new(AddonSourceId::WowUp);
    wowup.search_results = vec![hub_remote.clone()];
    wowup.by_id.insert("99".to_string(), hub_remote);
    let service = make_service(registry(vec![Arc::new(curseforge), Arc::new(wowup)]), true);

    let result = service.sync(&inst, &[], false).await.unwrap();
    assert_eq!(result.addons.len(), 1);
    let addon = &result.addons[0];
    assert_eq!(addon.source, Some(AddonSourceId::WowUp));
    assert_eq!(addon.external_id.as_deref(), Some("99"));
    assert!(addon.downloads_allowed);
    assert!(!addon.manual_source);
    assert_eq!(addon.installed_release_id.as_deref(), Some("99-release"));
    assert_eq!(
        addon
            .alternatives
            .iter()
            .map(|alternative| alternative.key())
            .collect::<Vec<_>>(),
        ["curseforge:7"]
    );
}

#[tokio::test]
async fn full_rematch_keeps_identity_and_preferences() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "");
    let remote = remote(AddonSourceId::CurseForge, "7", "Foo", "Author", true);
    let mut source = MockSource::new(AddonSourceId::CurseForge);
    source.matches = vec![addon_match(remote, &["Foo"])];
    let service = make_service(registry(vec![Arc::new(source)]), false);
    let stored = InstalledAddon {
        id: "stable-id".to_string(),
        name: "Old".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        channel: ReleaseChannel::Beta,
        auto_update: false,
        ignored: true,
        pinned: true,
        manual_source: true,
        installed_at: Some("2026-01-01T00:00:00.000".to_string()),
        alternatives: vec![AddonAlternative {
            source: AddonSourceId::Wago,
            external_id: "99".to_string(),
            name: "Foo".to_string(),
            downloads_allowed: true,
        }],
        ..Default::default()
    };

    let result = service.sync(&inst, &[stored], true).await.unwrap();
    let addon = &result.addons[0];
    assert_eq!(addon.id, "stable-id");
    assert_eq!(addon.channel, ReleaseChannel::Beta);
    assert!(!addon.auto_update && addon.ignored && addon.pinned);
    assert!(addon.manual_source);
    assert_eq!(
        addon.installed_at.as_deref(),
        Some("2026-01-01T00:00:00.000")
    );
    assert_eq!(addon.alternatives.len(), 1);
    assert_eq!(addon.alternatives[0].key(), "wago:99");
}

#[tokio::test]
async fn alternative_search_failure_clears_timestamp_and_next_search_retries() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut source = MockSource::new(AddonSourceId::Wago);
    source.search_results = vec![remote(AddonSourceId::Wago, "99", "Foo", "Author", true)];
    let source = Arc::new(source);
    source.set_fail_search(true);
    let service = make_service(registry(vec![source.clone()]), false);
    let addon = InstalledAddon {
        name: "Foo".to_string(),
        author: Some("Author".to_string()),
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        ..Default::default()
    };
    let mut warnings = Vec::new();

    let failed = service
        .with_alternatives(&inst, &addon, &mut warnings)
        .await;
    assert!(failed.alternatives_checked_at.is_none());
    assert_eq!(warnings.len(), 1);

    source.set_fail_search(false);
    let succeeded = service
        .with_alternatives(&inst, &failed, &mut warnings)
        .await;
    assert!(succeeded.alternatives_checked_at.is_some());
    assert!(
        succeeded
            .alternatives
            .iter()
            .any(|alternative| alternative.key() == "wago:99")
    );
    assert_eq!(source.search_calls(), 2);
    assert_eq!(warnings.len(), 1);
}

#[tokio::test]
async fn downloadable_alternatives_follow_registry_priority() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    write_toc(&inst, "Foo", "");
    let wago_remote = remote(AddonSourceId::Wago, "99", "Foo", "Author", true);
    let wowup_remote = remote(AddonSourceId::WowUp, "100", "Foo", "Author", true);
    let mut wago = MockSource::new(AddonSourceId::Wago);
    wago.by_id.insert("99".to_string(), wago_remote.clone());
    let mut wowup = MockSource::new(AddonSourceId::WowUp);
    wowup.by_id.insert("100".to_string(), wowup_remote.clone());
    let stored = InstalledAddon {
        id: "website-id".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        installed_version: Some("1.0".to_string()),
        downloads_allowed: false,
        alternatives: vec![
            AddonAlternative::of(&wowup_remote),
            AddonAlternative::of(&wago_remote),
        ],
        // A future timestamp is fresh, so this test isolates candidate order
        // from the name-search path.
        alternatives_checked_at: Some("2999-01-01T00:00:00.000".to_string()),
        ..Default::default()
    };
    let service = make_service(
        registry(vec![
            Arc::new(MockSource::new(AddonSourceId::CurseForge)),
            Arc::new(wago),
            Arc::new(wowup),
        ]),
        true,
    );

    let result = service.sync(&inst, &[stored], false).await.unwrap();
    assert_eq!(result.addons[0].source, Some(AddonSourceId::Wago));
    assert_eq!(result.addons[0].external_id.as_deref(), Some("99"));
}

#[tokio::test]
async fn alternative_searches_are_capped_at_ten_per_sync() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut stored = Vec::new();
    for index in 0..11 {
        let name = format!("Foo{index}");
        write_toc(&inst, &name, "");
        stored.push(InstalledAddon {
            id: format!("id-{index}"),
            name: name.clone(),
            folders: vec![name],
            source: Some(AddonSourceId::CurseForge),
            external_id: Some(index.to_string()),
            downloads_allowed: false,
            ..Default::default()
        });
    }
    let search_source = Arc::new(MockSource::new(AddonSourceId::Wago));
    let service = make_service(
        registry(vec![
            Arc::new(MockSource::new(AddonSourceId::CurseForge)),
            search_source.clone(),
        ]),
        true,
    );

    let result = service.sync(&inst, &stored, false).await.unwrap();
    assert_eq!(result.addons.len(), 11);
    assert_eq!(search_source.search_calls(), 10);
}

#[test]
fn relink_clears_an_unknown_installed_release_only_when_source_changes() {
    let service = make_service(registry(Vec::new()), false);
    let addon = InstalledAddon {
        id: "id".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        installed_version: Some("1.0".to_string()),
        installed_release_id: Some("old".to_string()),
        ..Default::default()
    };
    let mut different = remote(AddonSourceId::Wago, "100", "Foo", "Author", true);
    different.releases[0].version = "2.0".to_string();
    let linked = service.relink(&addon, &different, false);
    assert!(linked.installed_release_id.is_none());
    assert_eq!(linked.latest_release.as_ref().unwrap().id, "100-release");
    assert!(
        linked
            .alternatives
            .iter()
            .any(|alternative| alternative.key() == "curseforge:7")
    );

    let mut same = remote(AddonSourceId::CurseForge, "7", "Foo", "Author", true);
    same.releases[0].version = "2.0".to_string();
    let linked = service.relink(&addon, &same, false);
    assert_eq!(linked.installed_release_id.as_deref(), Some("old"));
}

#[tokio::test]
async fn check_updates_groups_ids_and_refreshes_channel_releases() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut seven = remote(
        AddonSourceId::CurseForge,
        "7",
        "New Seven",
        "New Author",
        true,
    );
    seven.summary = Some("new summary".to_string());
    seven.releases = vec![
        AddonRelease {
            id: "stable".to_string(),
            version: "1.0".to_string(),
            channel: ReleaseChannel::Stable,
            released_at: Some("2026-01-01T00:00:00.000Z".to_string()),
            ..Default::default()
        },
        AddonRelease {
            id: "beta".to_string(),
            version: "2.0".to_string(),
            channel: ReleaseChannel::Beta,
            released_at: Some("2026-02-01T00:00:00.000Z".to_string()),
            ..Default::default()
        },
        AddonRelease {
            id: "alpha".to_string(),
            version: "3.0".to_string(),
            channel: ReleaseChannel::Alpha,
            released_at: Some("2026-03-01T00:00:00.000Z".to_string()),
            ..Default::default()
        },
    ];
    let eight = remote(AddonSourceId::CurseForge, "8", "Eight", "Author", true);
    let hub = remote(AddonSourceId::WowUp, "99", "Hub", "Author", true);
    let mut curseforge = MockSource::new(AddonSourceId::CurseForge);
    curseforge.by_id.insert("7".to_string(), seven);
    curseforge.by_id.insert("8".to_string(), eight);
    let mut wowup = MockSource::new(AddonSourceId::WowUp);
    wowup.by_id.insert("99".to_string(), hub);
    let curseforge = Arc::new(curseforge);
    let wowup = Arc::new(wowup);
    let service = make_service(registry(vec![curseforge.clone(), wowup.clone()]), false);
    let addons = vec![
        InstalledAddon {
            id: "a".to_string(),
            name: "Old".to_string(),
            source: Some(AddonSourceId::CurseForge),
            external_id: Some("7".to_string()),
            channel: ReleaseChannel::Beta,
            ..Default::default()
        },
        InstalledAddon {
            id: "b".to_string(),
            name: "Old duplicate".to_string(),
            source: Some(AddonSourceId::CurseForge),
            external_id: Some("7".to_string()),
            ..Default::default()
        },
        InstalledAddon {
            id: "c".to_string(),
            name: "Old eight".to_string(),
            source: Some(AddonSourceId::CurseForge),
            external_id: Some("8".to_string()),
            ..Default::default()
        },
        InstalledAddon {
            id: "d".to_string(),
            name: "Old hub".to_string(),
            source: Some(AddonSourceId::WowUp),
            external_id: Some("99".to_string()),
            ..Default::default()
        },
        InstalledAddon {
            id: "local".to_string(),
            name: "Local".to_string(),
            ..Default::default()
        },
    ];

    let result = service.check_updates(&inst, &addons).await;
    assert!(result.warnings.is_empty());
    assert_eq!(
        curseforge.get_many_calls(),
        vec![vec!["7".to_string(), "8".to_string()]]
    );
    assert_eq!(wowup.get_many_calls(), vec![vec!["99".to_string()]]);
    let beta = result.addons.iter().find(|addon| addon.id == "a").unwrap();
    assert_eq!(beta.name, "New Seven");
    assert_eq!(beta.summary.as_deref(), Some("new summary"));
    assert_eq!(beta.latest_release.as_ref().unwrap().id, "beta");
    let stable = result.addons.iter().find(|addon| addon.id == "b").unwrap();
    assert_eq!(stable.latest_release.as_ref().unwrap().id, "stable");
    assert_eq!(
        result
            .addons
            .iter()
            .find(|addon| addon.id == "local")
            .unwrap()
            .name,
        "Local"
    );
}

#[tokio::test]
async fn check_updates_contains_unavailable_and_failed_sources() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut unavailable = MockSource::new(AddonSourceId::CurseForge);
    unavailable.unavailable = Some("missing key".to_string());
    let mut failing = MockSource::new(AddonSourceId::Wago);
    failing.fail_get_many = true;
    let hub_remote = remote(AddonSourceId::WowUp, "99", "Fresh", "Author", true);
    let mut wowup = MockSource::new(AddonSourceId::WowUp);
    wowup.by_id.insert("99".to_string(), hub_remote);
    let service = make_service(
        registry(vec![
            Arc::new(unavailable),
            Arc::new(failing),
            Arc::new(wowup),
        ]),
        false,
    );
    let addons = vec![
        InstalledAddon {
            id: "cf".to_string(),
            name: "CF".to_string(),
            source: Some(AddonSourceId::CurseForge),
            external_id: Some("7".to_string()),
            ..Default::default()
        },
        InstalledAddon {
            id: "wago".to_string(),
            name: "Wago".to_string(),
            source: Some(AddonSourceId::Wago),
            external_id: Some("8".to_string()),
            ..Default::default()
        },
        InstalledAddon {
            id: "hub".to_string(),
            name: "Hub".to_string(),
            source: Some(AddonSourceId::WowUp),
            external_id: Some("99".to_string()),
            ..Default::default()
        },
    ];

    let result = service.check_updates(&inst, &addons).await;
    assert_eq!(result.warnings.len(), 2);
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("CurseForge"))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Wago"))
    );
    assert_eq!(
        result
            .addons
            .iter()
            .find(|addon| addon.id == "hub")
            .unwrap()
            .name,
        "Fresh"
    );
    assert_eq!(
        result
            .addons
            .iter()
            .find(|addon| addon.id == "cf")
            .unwrap()
            .name,
        "CF"
    );
}

#[test]
fn mark_up_to_date_and_update_state_keep_model_rules() {
    let service = make_service(registry(Vec::new()), false);
    let target = InstalledAddon {
        id: "a".to_string(),
        name: "A".to_string(),
        source: Some(AddonSourceId::Wago),
        external_id: Some("abc".to_string()),
        installed_release_id: Some("old".to_string()),
        auto_update: false,
        ..Default::default()
    };
    let other = InstalledAddon {
        id: "b".to_string(),
        name: "B".to_string(),
        ..Default::default()
    };
    let release = AddonRelease {
        id: "new".to_string(),
        version: "2.0".to_string(),
        download_url: "https://cdn.example.invalid/new.zip".to_string(),
        ..Default::default()
    };
    let updated = service.mark_up_to_date(&[target.clone(), other], &target, &release);
    assert_eq!(updated[0].latest_release.as_ref().unwrap().id, "new");
    assert!(updated[1].latest_release.is_none());
    assert!(!updated[0].auto_update);

    let mut state = updated[0].clone();
    assert!(state.has_update());
    state.pinned = true;
    assert!(state.newer_available());
    assert!(!state.has_update());
    state.pinned = false;
    state.ignored = true;
    assert!(!state.has_update());
    state.ignored = false;
    state.downloads_allowed = false;
    assert!(state.update_needs_website());
    assert!(!InstalledAddon::default().has_update());
}

#[tokio::test]
async fn plan_update_uses_fresh_remote_channel_release_and_force_flag() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let mut remote = remote(
        AddonSourceId::CurseForge,
        "7",
        "Fresh remote",
        "Author",
        true,
    );
    remote.releases = vec![
        AddonRelease {
            id: "stable".to_string(),
            version: "1.0".to_string(),
            channel: ReleaseChannel::Stable,
            released_at: Some("2026-01-01T00:00:00.000Z".to_string()),
            ..Default::default()
        },
        AddonRelease {
            id: "beta".to_string(),
            version: "2.0".to_string(),
            channel: ReleaseChannel::Beta,
            released_at: Some("2026-02-01T00:00:00.000Z".to_string()),
            ..Default::default()
        },
    ];
    let mut source = MockSource::new(AddonSourceId::CurseForge);
    source.by_id.insert("7".to_string(), remote);
    let service = make_service(registry(vec![Arc::new(source)]), false);
    let addon = InstalledAddon {
        id: "a".to_string(),
        name: "Cached".to_string(),
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        channel: ReleaseChannel::Beta,
        installed_release_id: Some("beta".to_string()),
        ..Default::default()
    };

    let plan = service.plan_update(&inst, &addon, false).await.unwrap();
    assert!(plan.up_to_date);
    assert_eq!(plan.remote.name, "Fresh remote");
    assert_eq!(plan.release.id, "beta");
    let forced = service.plan_update(&inst, &addon, true).await.unwrap();
    assert!(!forced.up_to_date);
}

#[tokio::test]
async fn plan_update_reports_german_unmanaged_unavailable_and_missing_release_errors() {
    let temp = tempfile::tempdir().unwrap();
    let inst = installation(&temp);
    let service = make_service(registry(Vec::new()), false);
    let local = InstalledAddon {
        name: "Local".to_string(),
        ..Default::default()
    };
    let error = service.plan_update(&inst, &local, false).await.unwrap_err();
    assert_eq!(error.to_string(), "Local ist keiner Quelle zugeordnet.");

    let managed = InstalledAddon {
        name: "Foo".to_string(),
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        ..Default::default()
    };
    let mut unavailable = MockSource::new(AddonSourceId::CurseForge);
    unavailable.unavailable = Some("CurseForge fehlt der Schlüssel".to_string());
    let service = make_service(registry(vec![Arc::new(unavailable)]), false);
    let error = service
        .plan_update(&inst, &managed, false)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "CurseForge fehlt der Schlüssel");

    let service = make_service(
        registry(vec![Arc::new(MockSource::new(AddonSourceId::CurseForge))]),
        false,
    );
    let error = service
        .plan_update(&inst, &managed, false)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Foo: Keine passende Version für Retail.");

    let mut empty = MockSource::new(AddonSourceId::CurseForge);
    empty.by_id.insert(
        "7".to_string(),
        remote(AddonSourceId::CurseForge, "7", "Foo", "Author", true),
    );
    empty.by_id.get_mut("7").unwrap().releases.clear();
    let service = make_service(registry(vec![Arc::new(empty)]), false);
    let error = service
        .plan_update(&inst, &managed, false)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Foo: Keine passende Version für Retail.");
}

#[test]
fn same_addon_normalizes_names_and_requires_a_shared_author_when_known() {
    let addon = InstalledAddon {
        name: "Foo-Bar!".to_string(),
        author: Some("Plus Mouse".to_string()),
        ..Default::default()
    };
    let same = remote(AddonSourceId::Wago, "1", "foobar", "mouse", true);
    let other = remote(AddonSourceId::Wago, "2", "Foo Bar", "Someone Else", true);
    assert!(AddonService::is_same_addon(&addon, &same));
    assert!(!AddonService::is_same_addon(&addon, &other));
}

#[test]
fn relink_manual_preserves_the_previous_source_as_an_alternative() {
    let service = make_service(registry(Vec::new()), false);
    let addon = InstalledAddon {
        id: "id".to_string(),
        name: "Foo".to_string(),
        folders: vec!["Foo".to_string()],
        source: Some(AddonSourceId::CurseForge),
        external_id: Some("7".to_string()),
        installed_version: Some("1.0".to_string()),
        installed_release_id: Some("old".to_string()),
        alternatives: vec![AddonAlternative {
            source: AddonSourceId::WowUp,
            external_id: "99".to_string(),
            name: "Foo".to_string(),
            downloads_allowed: true,
        }],
        ..Default::default()
    };
    let remote = remote(AddonSourceId::Wago, "100", "Foo", "Author", true);
    let linked = service.relink(&addon, &remote, true);
    assert!(linked.manual_source);
    assert_eq!(linked.source, Some(AddonSourceId::Wago));
    assert_eq!(linked.installed_release_id.as_deref(), Some("100-release"));
    assert!(
        linked
            .alternatives
            .iter()
            .any(|alternative| alternative.key() == "curseforge:7")
    );
}
