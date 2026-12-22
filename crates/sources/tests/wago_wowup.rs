use std::path::PathBuf;

use serde_json::json;
use url::Url;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::fingerprint::FolderFingerprint;
use wow_butler_core::models::{
    AddonFolder, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};
use wow_butler_core::toc::TocFile;
use wow_butler_sources::addon_source::AddonSource;
use wow_butler_sources::api_client::ApiClient;
use wow_butler_sources::wago_source::WagoSource;
use wow_butler_sources::wowup_source::WowUpSource;

const KEY: &str = "12345678901234567890";

fn folder(name: &str, hash: Option<&str>, wago_id: Option<&str>) -> AddonFolder {
    let path = PathBuf::from("/AddOns")
        .join(name)
        .join(format!("{name}.toc"));
    let mut content = format!("## Title: {name}\n## Version: 1.0\n");
    if let Some(wago_id) = wago_id {
        content.push_str(&format!("## X-Wago-ID: {wago_id}\n"));
    }
    AddonFolder {
        name: name.to_string(),
        path: path.clone(),
        toc: Some(TocFile::parse(path, &content)),
        fingerprint: hash.map(|hash| FolderFingerprint {
            curse: 0,
            md5: hash.to_string(),
        }),
        has_any_toc: true,
    }
}

fn remote(source: AddonSourceId, id: &str) -> RemoteAddon {
    RemoteAddon {
        source,
        external_id: id.to_string(),
        name: id.to_string(),
        ..Default::default()
    }
}

fn wago(server: &MockServer) -> WagoSource {
    WagoSource::with_base_url(
        ApiClient::new(),
        Some(KEY.to_string()),
        Url::parse(&format!("{}/api/external", server.uri())).unwrap(),
    )
}

fn wowup(server: &MockServer) -> WowUpSource {
    WowUpSource::with_base_url(ApiClient::new(), Url::parse(&server.uri()).unwrap())
}

#[tokio::test]
async fn wago_featured_search_and_ordered_recents() {
    let server = MockServer::start().await;
    let source = wago(&server);
    let search_item = json!({
        "id": "a",
        "display_name": "Addon",
        "summary": "Summary",
        "authors": [{"name": "Author"}],
        "thumbnail_image": "search-image",
        "thumbnail": "scan-image",
        "download_count": 42,
        "releases": {
            "stable": {"label": "1.0", "download_link": "https://cdn.example.invalid/1.zip"},
            "beta": {"label": "2.0-beta", "link": "https://cdn.example.invalid/2.zip"}
        }
    });
    Mock::given(method("GET"))
        .and(path("/api/external/addons/popular"))
        .and(query_param("game_version", "retail"))
        .and(header("authorization", format!("Bearer {KEY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [search_item]})))
        .mount(&server)
        .await;
    let featured = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(featured.len(), 1);
    assert_eq!(featured[0].external_id, "a");
    assert_eq!(featured[0].thumbnail_url.as_deref(), Some("search-image"));
    assert_eq!(featured[0].download_count, Some(42));
    assert_eq!(featured[0].releases.len(), 2);
    assert_eq!(featured[0].releases[0].channel, ReleaseChannel::Stable);
    assert_eq!(featured[0].releases[1].channel, ReleaseChannel::Beta);

    Mock::given(method("GET"))
        .and(path("/api/external/addons/_search"))
        .and(query_param("query", "abc"))
        .and(query_param("game_version", "mop"))
        .and(query_param("stability", "alpha"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;
    assert!(
        source
            .search("abc", GameFlavor::Mists)
            .await
            .unwrap()
            .is_empty()
    );

    Mock::given(method("POST"))
        .and(path("/api/external/addons/_recents"))
        .and(body_json(
            json!({"game_version": "retail", "addons": ["a", "fallback"]}),
        ))
        .and(header("authorization", format!("Bearer {KEY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "addons": {
                "fallback": {
                    "display_name": "Fallback",
                    "recent_release": {"stable": {"label": "1.0"}}
                },
                "a": {
                    "id": "a",
                    "thumbnail": "scan-image",
                    "thumbnail_image": "search-image"
                }
            }
        })))
        .mount(&server)
        .await;
    let ids = vec!["a".to_string(), "fallback".to_string()];
    let addons = source.get_many(&ids, GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 2);
    assert_eq!(addons[0].external_id, "fallback");
    assert_eq!(addons[1].external_id, "a");
    assert_eq!(addons[1].thumbnail_url.as_deref(), Some("scan-image"));
    assert_eq!(addons[0].releases[0].version, "1.0");
}

#[tokio::test]
async fn wago_match_supports_hash_and_id_with_module_claiming_quirks() {
    let server = MockServer::start().await;
    let source = wago(&server);
    let folders = vec![
        folder("Alpha", Some("hash-a"), None),
        folder("Beta", Some("hash-b"), Some("remote-2")),
        folder("Extra", None, None),
    ];
    Mock::given(method("POST"))
        .and(path("/api/external/addons/_match"))
        .and(body_json(json!({
            "game_version": "retail",
            "addons": [
                {"name": "Alpha", "hash": "hash-a"},
                {"name": "Beta", "hash": "hash-b", "wago": "remote-2"}
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "addons": [
                {
                    "id": "remote-1",
                    "display_name": "Remote One",
                    "modules": {
                        "Alpha": {"hash": "hash-a"},
                        "Extra": {"hash": "not-sent"}
                    },
                    "matched_release": {
                        "label": "1.2",
                        "stability": "beta",
                        "download_link": "https://cdn.example.invalid/1.zip"
                    }
                },
                {
                    "id": "remote-2",
                    "display_name": "Remote Two",
                    "modules": {"Beta": {}}
                }
            ]
        })))
        .mount(&server)
        .await;

    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].addon.external_id, "remote-1");
    assert_eq!(matches[0].folders, ["Alpha", "Extra"]);
    assert_eq!(
        matches[0].installed_release.as_ref().unwrap().channel,
        ReleaseChannel::Beta
    );
    // X-Wago-ID can identify the addon, but modules without a string hash
    // claim no folders, matching the Dart implementation.
    assert_eq!(matches[1].addon.external_id, "remote-2");
    assert!(matches[1].folders.is_empty());
}

#[tokio::test]
async fn wago_details_reads_patch_flavors_and_gallery_shapes() {
    let server = MockServer::start().await;
    let source = wago(&server);
    Mock::given(method("GET"))
        .and(path("/api/external/addons/remote-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "description": "A sufficiently long description for the details paragraph.",
                "recent_releases": {
                    "stable": {
                        "supported_mop_patch": "5.5.0",
                        "supported_forever_patch": "1.60.0"
                    }
                },
                "gallery": [
                    "https://cdn.example.invalid/string.png",
                    {"url": "https://cdn.example.invalid/url.png"},
                    {"image": "https://cdn.example.invalid/image.png"},
                    {"src": "https://cdn.example.invalid/src.png"}
                ]
            }
        })))
        .mount(&server)
        .await;
    let details = source
        .details(&remote(AddonSourceId::Wago, "remote-1"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(details.paragraphs.len(), 1);
    assert_eq!(
        details.flavors,
        Some(vec![GameFlavor::Mists, GameFlavor::Forever])
    );
    assert_eq!(details.screenshots.len(), 4);
    assert_eq!(
        details.screenshots[0],
        "https://cdn.example.invalid/string.png"
    );
    assert_eq!(
        details.screenshots[3],
        "https://cdn.example.invalid/src.png"
    );
}

#[tokio::test]
async fn wowup_featured_dedups_and_batch_uses_numeric_ids() {
    let server = MockServer::start().await;
    let source = wowup(&server);
    let addon = |id: i64| {
        json!({
            "id": id,
            "repository_name": format!("Addon {id}"),
            "description": "<p>Summary</p>",
            "current_release": {
                "id": id * 10,
                "tag_name": "1.0",
                "download_url": "https://cdn.example.invalid/a.zip",
                "game_versions": [{"game_type": "retail", "interface": 110200}]
            }
        })
    };
    Mock::given(method("GET"))
        .and(path("/addons/featured/retail"))
        .and(query_param("count", "60"))
        .and(query_param("recent", "30"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "addons": [addon(1), addon(2)],
            "recent": [addon(2), addon(3)]
        })))
        .mount(&server)
        .await;
    let featured = source.featured(GameFlavor::Retail).await.unwrap();
    let ids: Vec<&str> = featured
        .iter()
        .map(|addon| addon.external_id.as_str())
        .collect();
    assert_eq!(ids, ["1", "2", "3"]);
    assert_eq!(featured[0].summary.as_deref(), Some("Summary"));
    assert_eq!(
        featured[0].website_url.as_deref(),
        Some("https://wowup.io/addons/1")
    );

    Mock::given(method("GET"))
        .and(path("/addons/search/classic"))
        .and(query_param("query", "abc"))
        .and(query_param("limit", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"addons": []})))
        .mount(&server)
        .await;
    assert!(
        source
            .search("abc", GameFlavor::Vanilla)
            .await
            .unwrap()
            .is_empty()
    );

    Mock::given(method("POST"))
        .and(path("/addons/batch/burningCrusade"))
        .and(body_json(json!({"addonIds": [1, 2]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"addons": []})))
        .mount(&server)
        .await;
    let ids = vec!["1".to_string(), "2".to_string()];
    assert!(
        source
            .get_many(&ids, GameFlavor::Tbc)
            .await
            .unwrap()
            .is_empty()
    );
    let invalid = vec!["not-a-number".to_string()];
    assert!(source.get_many(&invalid, GameFlavor::Tbc).await.is_err());
}

#[tokio::test]
async fn wowup_match_prefers_flavor_and_first_addon_id_wins() {
    let server = MockServer::start().await;
    let source = wowup(&server);
    let folders = vec![
        folder("Alpha", Some("hash-a"), None),
        folder("Beta", Some("hash-b"), None),
        folder("Extra", None, None),
    ];
    let exact = |release_id: i64, game_type: &str, folder_name: &str, hash: &str| {
        let matched = json!({
            "id": release_id,
            "tag_name": "1.0",
            "download_url": "https://cdn.example.invalid/a.zip",
            "game_versions": [{"game_type": game_type, "interface": 110200}],
            "addonFolders": [
                {"folder_name": folder_name, "fingerprint": hash},
                {"folder_name": "Extra", "fingerprint": hash}
            ]
        });
        json!({
            "id": 1,
            "repository_name": "Addon",
            "matched_release": matched.clone(),
            "current_release": matched
        })
    };
    Mock::given(method("POST"))
        .and(path("/addons/fingerprint"))
        .and(body_json(json!({"fingerprints": ["hash-a", "hash-b"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "exactMatches": [
                exact(100, "classic", "Alpha", "hash-a"),
                exact(200, "retail", "Beta", "hash-b")
            ]
        })))
        .mount(&server)
        .await;
    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].folders, ["Beta", "Extra"]);
    assert_eq!(matches[0].installed_release.as_ref().unwrap().id, "200");
    assert_eq!(matches[0].addon.releases[0].id, "200");
}

#[tokio::test]
async fn wowup_details_uses_first_release_and_preserves_empty_flavor_set() {
    let server = MockServer::start().await;
    let source = wowup(&server);
    Mock::given(method("GET"))
        .and(path("/addons/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "addon": {
                "description": "<p>A sufficiently long description for the details paragraph.</p>",
                "releases": [{
                    "game_versions": [{"game_type": "retail"}],
                    "previews": [
                        {"preview_type": "image", "url": "https://cdn.example.invalid/image.png"},
                        {"preview_type": "video", "url": "https://cdn.example.invalid/video.png"}
                    ]
                }],
                "current_release": {
                    "game_versions": [{"game_type": "forever"}],
                    "previews": [{"preview_type": "image", "url": "https://cdn.example.invalid/ignored.png"}]
                },
                "topics": ["Interface", 123]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/addons/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"addon": {}})))
        .mount(&server)
        .await;

    let details = source
        .details(&remote(AddonSourceId::WowUp, "1"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(details.paragraphs.len(), 1);
    assert_eq!(
        details.screenshots,
        ["https://cdn.example.invalid/image.png"]
    );
    assert_eq!(details.category.as_deref(), Some("Interface"));
    assert_eq!(
        details.flavors,
        Some(vec![GameFlavor::Retail, GameFlavor::Forever])
    );

    let empty = source
        .details(&remote(AddonSourceId::WowUp, "2"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(empty.flavors, Some(Vec::new()));
    assert!(empty.screenshots.is_empty());
}
