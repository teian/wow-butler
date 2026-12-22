use std::collections::HashMap;
use std::sync::Arc;

use wow_butler_core::models::{
    AddonCategory, AddonRelease, AddonSourceId, AppSettings, DEFAULT_SOURCE_PRIORITY, GameFlavor,
    RemoteAddon,
};

use crate::addon_source::AddonSource;
use crate::api_client::ApiClient;
use crate::source_registry::{SharedSource, SourceRegistry, SourceRegistryError};
use crate::test_support::StubSource;

fn remote(source: AddonSourceId, id: &str, name: &str, summary: Option<&str>) -> RemoteAddon {
    RemoteAddon {
        source,
        external_id: id.to_string(),
        name: name.to_string(),
        summary: summary.map(str::to_string),
        website_url: Some(format!("https://example.invalid/{id}")),
        ..Default::default()
    }
}

#[tokio::test]
async fn source_defaults_cover_browse_details_and_downloads() {
    let mut source = StubSource::new(AddonSourceId::WowUp);
    source.featured_results = vec![
        remote(
            AddonSourceId::WowUp,
            "1",
            "Inventory",
            Some("Bags and items"),
        ),
        remote(AddonSourceId::WowUp, "2", "Map", Some("World map")),
    ];
    source.search_results = vec![remote(
        AddonSourceId::WowUp,
        "3",
        "Search result",
        Some("Summary"),
    )];

    let featured = source
        .browse("", GameFlavor::Retail, Some(AddonCategory::Bags))
        .await
        .unwrap();
    assert_eq!(featured.len(), 1);
    assert_eq!(featured[0].name, "Inventory");
    let searched = source
        .browse("query", GameFlavor::Retail, None)
        .await
        .unwrap();
    assert_eq!(searched.len(), 1);
    assert_eq!(searched[0].name, "Search result");

    let addon = remote(AddonSourceId::WowUp, "3", "Search result", Some("Summary"));
    let details = source.details(&addon, GameFlavor::Retail).await.unwrap();
    assert_eq!(details.paragraphs, ["Summary"]);
    let release = AddonRelease {
        download_url: "https://cdn.example.invalid/addon.zip".to_string(),
        notes: Some("Notes".to_string()),
        ..Default::default()
    };
    assert_eq!(
        source.changelog("3", &release).await.unwrap().as_deref(),
        Some("Notes")
    );
    assert_eq!(
        source.website_download_url(&addon, &release).as_deref(),
        Some("https://example.invalid/3")
    );
    let requests = source.download_requests(&addon, &release).await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].uri.as_str(), release.download_url);
    assert!(requests[0].headers.is_empty());

    source.text_search = false;
    source.matching = false;
    assert!(!source.supports_text_search());
    assert!(!source.supports_matching());
}

fn all_sources() -> HashMap<AddonSourceId, SharedSource> {
    AddonSourceId::VALUES
        .iter()
        .copied()
        .map(|id| {
            let source: SharedSource = Arc::new(StubSource::new(id));
            (id, source)
        })
        .collect()
}

fn ids(sources: Vec<SharedSource>) -> Vec<AddonSourceId> {
    sources.iter().map(|source| source.id()).collect()
}

#[tokio::test]
async fn registry_preserves_priority_and_filters_active_sources() {
    let mut sources = all_sources();
    sources.insert(
        AddonSourceId::Wago,
        Arc::new(StubSource {
            unavailable: Some("missing key".to_string()),
            ..StubSource::new(AddonSourceId::Wago)
        }),
    );
    let settings = AppSettings {
        source_priority: vec![
            AddonSourceId::GitHub,
            AddonSourceId::CurseForge,
            AddonSourceId::Wago,
            AddonSourceId::WowUp,
            AddonSourceId::TukUi,
            AddonSourceId::WowInterface,
        ],
        disabled_sources: vec![AddonSourceId::CurseForge],
        ..Default::default()
    };
    let registry = SourceRegistry::new(&settings, sources).unwrap();

    assert_eq!(
        ids(registry.all()),
        [
            AddonSourceId::GitHub,
            AddonSourceId::CurseForge,
            AddonSourceId::Wago,
            AddonSourceId::WowUp,
            AddonSourceId::TukUi,
            AddonSourceId::WowInterface,
        ]
    );
    assert_eq!(
        ids(registry.active()),
        [
            AddonSourceId::GitHub,
            AddonSourceId::WowUp,
            AddonSourceId::TukUi,
            AddonSourceId::WowInterface,
        ]
    );
    assert_eq!(
        registry
            .get(AddonSourceId::Wago)
            .unwrap()
            .unavailable_reason()
            .as_deref(),
        Some("missing key")
    );
}

#[test]
fn registry_uses_default_priority_and_rejects_missing_sources() {
    let settings = AppSettings::default();
    let registry = SourceRegistry::new(&settings, all_sources()).unwrap();
    assert_eq!(ids(registry.active()), DEFAULT_SOURCE_PRIORITY);

    let mut sources = all_sources();
    sources.remove(&AddonSourceId::GitHub);
    assert!(matches!(
        SourceRegistry::new(&settings, sources),
        Err(SourceRegistryError::MissingSource(label)) if label == "GitHub"
    ));
}

#[test]
fn production_factory_builds_all_sources_and_applies_settings() {
    let settings = AppSettings {
        curseforge_api_key: Some("synthetic-core-key".to_string()),
        wago_api_key: Some("12345678901234567890".to_string()),
        github_token: Some("synthetic-token".to_string()),
        ..Default::default()
    };
    let registry = SourceRegistry::from_settings(ApiClient::new(), &settings).unwrap();
    assert_eq!(ids(registry.all()), DEFAULT_SOURCE_PRIORITY);
    assert_eq!(ids(registry.active()), DEFAULT_SOURCE_PRIORITY);

    let settings = AppSettings {
        curseforge_api_key: Some("synthetic-core-key".to_string()),
        wago_api_key: Some("short".to_string()),
        disabled_sources: vec![AddonSourceId::TukUi],
        ..Default::default()
    };
    let registry = SourceRegistry::from_settings(ApiClient::new(), &settings).unwrap();
    assert_eq!(ids(registry.all()), DEFAULT_SOURCE_PRIORITY);
    assert_eq!(
        ids(registry.active()),
        [
            AddonSourceId::CurseForge,
            AddonSourceId::WowUp,
            AddonSourceId::WowInterface,
            AddonSourceId::GitHub,
        ]
    );
    assert!(
        registry
            .get(AddonSourceId::Wago)
            .unwrap()
            .unavailable_reason()
            .is_some()
    );
}
