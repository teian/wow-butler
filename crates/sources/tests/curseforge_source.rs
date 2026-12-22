use std::path::PathBuf;

use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{body_json, header, header_regex, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::fingerprint::FolderFingerprint;
use wow_butler_core::models::{
    AddonCategory, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel,
    RemoteAddon,
};
use wow_butler_core::toc::TocFile;
use wow_butler_sources::addon_source::AddonSource;
use wow_butler_sources::api_client::ApiClient;
use wow_butler_sources::curseforge_source::CurseForgeSource;

const KEY: &str = "synthetic-core-key";
const BROWSER: &str = CurseForgeSource::BROWSER_USER_AGENT;

fn exact_header(value: &str) -> String {
    format!("^{}$", regex::escape(value))
}

fn cf_source(server: &MockServer, key: Option<&str>) -> CurseForgeSource {
    CurseForgeSource::with_base_url(
        ApiClient::new(),
        key.map(str::to_string),
        Url::parse(&server.uri()).unwrap(),
    )
}

fn folder(name: &str, metadata: &[(&str, &str)], fingerprint: Option<u32>) -> AddonFolder {
    let path = PathBuf::from("/AddOns")
        .join(name)
        .join(format!("{name}.toc"));
    let mut content = String::new();
    for (key, value) in metadata {
        content.push_str(&format!("## {key}: {value}\n"));
    }
    AddonFolder {
        name: name.to_string(),
        path: path.clone(),
        toc: Some(TocFile::parse(path, &content)),
        fingerprint: fingerprint.map(|curse| FolderFingerprint {
            curse,
            md5: format!("md5-{curse}"),
        }),
        has_any_toc: true,
    }
}

fn file(id: i64, display_name: &str, type_id: u32, modules: Value) -> Value {
    json!({
        "id": id,
        "displayName": display_name,
        "fileName": format!("{display_name}.zip"),
        "downloadUrl": format!("https://cdn.example.invalid/{id}.zip"),
        "releaseType": 1,
        "fileDate": "2026-12-17T00:00:00Z",
        "fileLength": 100 + id,
        "sortableGameVersions": [{"gameVersionTypeId": type_id}],
        "modules": modules,
        "dependencies": []
    })
}

fn module(id: i64, author: &str, files: Vec<Value>) -> Value {
    json!({
        "id": id,
        "slug": format!("addon-{id}"),
        "name": format!("Addon {id}"),
        "summary": "Summary",
        "authors": [{"name": author}],
        "logo": {"thumbnailUrl": "https://cdn.example.invalid/logo.png"},
        "links": {"websiteUrl": "https://www.curseforge.com/wow/addons/addon"},
        "downloadCount": 42,
        "dateReleased": "2026-12-17T00:00:00Z",
        "allowModDistribution": true,
        "latestFiles": files
    })
}

fn remote(id: &str) -> RemoteAddon {
    RemoteAddon {
        source: AddonSourceId::CurseForge,
        external_id: id.to_string(),
        name: "TestAddon".to_string(),
        website_url: Some("https://www.curseforge.com/wow/addons/test/".to_string()),
        ..Default::default()
    }
}

fn release() -> AddonRelease {
    AddonRelease {
        id: "1234".to_string(),
        version: "1.0.0".to_string(),
        channel: ReleaseChannel::Stable,
        download_url: "https://cdn.fallback/legacy.zip".to_string(),
        ..Default::default()
    }
}

#[tokio::test]
async fn featured_deduplicates_and_maps_releases_and_distribution_flags() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let retail = CurseForgeSource::game_version_type_id(GameFlavor::Retail);
    let forever = CurseForgeSource::game_version_type_id(GameFlavor::Forever);
    let mut first = module(
        1,
        "Author",
        vec![
            file(10, "Addon1.0.0.zip", retail, json!([{"name": "Addon"}])),
            file(11, "Addon2.0.0.zip", forever, json!([{"name": "Addon"}])),
        ],
    );
    first["latestFiles"][0]["exposeAsAlternative"] = Value::Bool(true);
    first["allowModDistribution"] = Value::Bool(false);
    let second = module(2, "Another", vec![]);
    let third = module(3, "Third", vec![]);
    Mock::given(method("POST"))
        .and(path("/v1/mods/featured"))
        .and(body_json(json!({
            "gameId": 1,
            "gameVersionTypeId": retail,
            "excludedModIds": []
        })))
        .and(header("x-api-key", KEY))
        .and(header_regex("user-agent", &exact_header(BROWSER)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "popular": [first],
                "recentlyUpdated": [module(1, "Author", vec![]), second],
                "featured": [third]
            }
        })))
        .mount(&server)
        .await;

    let featured = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(featured.len(), 3);
    assert_eq!(featured[0].external_id, "1");
    assert_eq!(featured[1].external_id, "2");
    assert_eq!(featured[2].external_id, "3");
    // The only compatible file is an alternative, so the mod flag decides.
    assert!(!featured[0].downloads_allowed);
    assert!(featured[0].releases.is_empty());
    assert_eq!(featured[0].author.as_deref(), Some("Author"));
    assert_eq!(featured[0].download_count, Some(42));
    assert_eq!(
        featured[0].updated_at.as_deref(),
        Some("2026-12-17T00:00:00.000Z")
    );
}

#[tokio::test]
async fn search_browse_get_by_id_and_get_many_use_the_core_endpoints() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let retail = CurseForgeSource::game_version_type_id(GameFlavor::Retail);
    let item = module(
        42,
        "Author",
        vec![file(
            420,
            "Addon1.0.0.zip",
            retail,
            json!([{"name": "Addon"}]),
        )],
    );
    Mock::given(method("GET"))
        .and(path("/v1/mods/search"))
        .and(query_param("gameId", "1"))
        .and(query_param("searchFilter", "abc"))
        .and(query_param("gameVersionTypeId", retail.to_string()))
        .and(query_param("sortField", "2"))
        .and(query_param("sortOrder", "desc"))
        .and(query_param("pageSize", "50"))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [item.clone()]})))
        .mount(&server)
        .await;
    let found = source.search("abc", GameFlavor::Retail).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].releases[0].id, "420");
    assert_eq!(found[0].releases[0].version, "1.0.0");

    Mock::given(method("GET"))
        .and(path("/v1/mods/search"))
        .and(query_param("gameId", "1"))
        .and(query_param(
            "categoryId",
            AddonCategory::Bags.curseforge_id().to_string(),
        ))
        .and(query_param("gameVersionTypeId", retail.to_string()))
        .and(query_param("sortField", "2"))
        .and(query_param("sortOrder", "desc"))
        .and(query_param("pageSize", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;
    assert!(
        source
            .browse("", GameFlavor::Retail, Some(AddonCategory::Bags))
            .await
            .unwrap()
            .is_empty()
    );

    Mock::given(method("GET"))
        .and(path("/v1/mods/42"))
        .and(header_regex("user-agent", &exact_header(BROWSER)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": item})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/mods/43"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    assert_eq!(
        source
            .get_by_id("42", GameFlavor::Retail)
            .await
            .unwrap()
            .unwrap()
            .external_id,
        "42"
    );
    assert!(
        source
            .get_by_id("43", GameFlavor::Retail)
            .await
            .unwrap()
            .is_none()
    );

    Mock::given(method("POST"))
        .and(path("/v1/mods"))
        .and(body_json(json!({"modIds": [42, 43]})))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;
    let ids = vec!["42".to_string(), "43".to_string()];
    assert!(
        source
            .get_many(&ids, GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        source
            .get_many(&[], GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        source
            .get_many(&["not-a-number".to_string()], GameFlavor::Retail)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn download_requests_resolve_fresh_url_and_offer_browser_then_wowup() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .and(header("x-api-key", KEY))
        .and(header_regex("user-agent", &exact_header(BROWSER)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": "https://cdn.fresh/file.zip"
        })))
        .mount(&server)
        .await;

    let requests = source
        .download_requests(&remote("42"), &release())
        .await
        .unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].uri.as_str(), "https://cdn.fresh/file.zip");
    assert_eq!(requests[1].uri, requests[0].uri);
    assert_eq!(requests[0].headers["user-agent"], BROWSER);
    assert_eq!(
        requests[1].headers["user-agent"],
        CurseForgeSource::wowup_cf_user_agent()
    );
    for request in &requests {
        assert_eq!(request.headers["x-api-key"], KEY);
        assert_eq!(request.headers["accept"], "*/*");
    }
}

#[tokio::test]
async fn download_request_order_retries_cdn_with_wowup_agent() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let cdn_url = format!("{}/cdn/addon.zip", server.uri());
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": cdn_url})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn/addon.zip"))
        .and(header("x-api-key", KEY))
        .and(header_regex("user-agent", &exact_header(BROWSER)))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn/addon.zip"))
        .and(header("x-api-key", KEY))
        .and(header_regex(
            "user-agent",
            &exact_header(CurseForgeSource::wowup_cf_user_agent()),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"zip".to_vec()))
        .mount(&server)
        .await;

    let requests = source
        .download_requests(&remote("42"), &release())
        .await
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let api = ApiClient::new();
    let first = api
        .download(
            &requests[0].uri,
            &temp.path().join("first.zip"),
            Some(&requests[0].headers),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(first.status_code, Some(403));
    api.download(
        &requests[1].uri,
        &temp.path().join("second.zip"),
        Some(&requests[1].headers),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(temp.path().join("second.zip")).unwrap(),
        b"zip"
    );

    let requests = server.received_requests().await.unwrap();
    let cdn: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/cdn/addon.zip")
        .collect();
    assert_eq!(cdn.len(), 2);
    assert_eq!(cdn[0].headers["user-agent"], BROWSER);
    assert_eq!(
        cdn[1].headers["user-agent"],
        CurseForgeSource::wowup_cf_user_agent()
    );
}

#[tokio::test]
async fn download_requests_fall_back_on_error_empty_url_and_missing_key() {
    let release = release();
    let addon = remote("42");

    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let requests = source.download_requests(&addon, &release).await.unwrap();
    assert!(
        requests
            .iter()
            .all(|request| request.uri.as_str() == release.download_url)
    );

    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": ""})))
        .mount(&server)
        .await;
    let requests = source.download_requests(&addon, &release).await.unwrap();
    assert!(
        requests
            .iter()
            .all(|request| request.uri.as_str() == release.download_url)
    );

    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": "not a valid absolute URL"})),
        )
        .mount(&server)
        .await;
    let requests = source.download_requests(&addon, &release).await.unwrap();
    assert!(
        requests
            .iter()
            .all(|request| request.uri.as_str() == release.download_url)
    );

    let server = MockServer::start().await;
    let source = cf_source(&server, None);
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/download-url"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": "https://cdn.invalid/no"})),
        )
        .expect(0)
        .mount(&server)
        .await;
    let requests = source.download_requests(&addon, &release).await.unwrap();
    assert!(
        requests
            .iter()
            .all(|request| request.uri.as_str() == release.download_url)
    );
    assert!(
        requests
            .iter()
            .all(|request| request.headers["x-api-key"].is_empty())
    );
}

#[tokio::test]
async fn details_and_changelog_join_endpoints_and_convert_html() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let retail = CurseForgeSource::game_version_type_id(GameFlavor::Retail);
    let forever = CurseForgeSource::game_version_type_id(GameFlavor::Forever);
    Mock::given(method("GET"))
        .and(path("/v1/mods/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "latestFiles": [
                    {"sortableGameVersions": [{"gameVersionTypeId": retail}]},
                    {"sortableGameVersions": [{"gameVersionTypeId": forever}]}
                ],
                "screenshots": [{"url": "https://cdn.example.invalid/shot.png"}, {}],
                "categories": [{"name": "Bags"}]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/description"))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": "<h2>Heading</h2><p>A sufficiently long description paragraph.</p><ul><li>Feature one</li></ul>"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/mods/42/files/1234/changelog"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": "<p>First line</p><ul><li>Second line</li></ul>"
        })))
        .mount(&server)
        .await;

    let details = source
        .details(&remote("42"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(
        details.paragraphs,
        ["A sufficiently long description paragraph."]
    );
    assert_eq!(details.features, ["Feature one"]);
    assert_eq!(
        details.screenshots,
        ["https://cdn.example.invalid/shot.png"]
    );
    assert_eq!(details.category.as_deref(), Some("Bags"));
    assert_eq!(
        details.flavors,
        Some(vec![GameFlavor::Retail, GameFlavor::Forever])
    );
    assert_eq!(
        source.changelog("42", &release()).await.unwrap().as_deref(),
        Some("First line\n- Second line")
    );
    assert_eq!(
        source
            .website_download_url(&remote("42"), &release())
            .as_deref(),
        Some("https://www.curseforge.com/wow/addons/test/download/1234")
    );
}

#[tokio::test]
async fn fingerprint_match_prefers_compatible_file_and_claims_all_modules() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let retail = CurseForgeSource::game_version_type_id(GameFlavor::Retail);
    let vanilla = CurseForgeSource::game_version_type_id(GameFlavor::Vanilla);
    let folders = vec![
        folder(
            "Alpha",
            &[("Title", "Alpha"), ("Version", "1.0")],
            Some(111),
        ),
        folder("Beta", &[("Title", "Beta"), ("Version", "1.0")], Some(222)),
        folder("Extra", &[("Title", "Extra")], None),
    ];
    let exact = json!([
        {
            "id": 1,
            "file": file(100, "Wrong1.0.zip", vanilla, json!([
                {"name": "Alpha", "fingerprint": 111},
                {"name": "Extra", "fingerprint": 999}
            ]))
        },
        {
            "id": 2,
            "file": file(200, "Right1.0.zip", retail, json!([
                {"name": "Alpha", "fingerprint": 111},
                {"name": "Extra", "fingerprint": 999}
            ]))
        },
        {
            "id": 3,
            "file": file(300, "Beta1.0.zip", retail, json!([
                {"name": "Beta", "fingerprint": 222},
                {"name": "Extra", "fingerprint": 999}
            ]))
        }
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/fingerprints/1"))
        .and(body_json(json!({"fingerprints": [111, 222]})))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"exactMatches": exact}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/mods"))
        .and(body_json(json!({"modIds": [2, 3]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                module(2, "Author", vec![file(200, "Right1.0.zip", retail, json!([]))]),
                module(3, "Author", vec![file(300, "Beta1.0.zip", retail, json!([]))])
            ]
        })))
        .mount(&server)
        .await;

    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].addon.external_id, "2");
    assert_eq!(matches[0].folders, ["Alpha", "Extra"]);
    assert_eq!(matches[0].installed_release.as_ref().unwrap().id, "200");
    assert_eq!(matches[1].addon.external_id, "3");
    assert_eq!(matches[1].folders, ["Beta", "Extra"]);
    assert_eq!(matches[1].installed_release.as_ref().unwrap().id, "300");
}

#[tokio::test]
async fn toc_project_id_match_uses_newest_compatible_file_and_toc_version() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let retail = CurseForgeSource::game_version_type_id(GameFlavor::Retail);
    let folders = vec![
        folder(
            "Alpha",
            &[
                ("Title", "Alpha"),
                ("Version", "v1.0"),
                ("X-Curse-Project-ID", "42"),
            ],
            None,
        ),
        folder("Extra", &[("Title", "Extra")], None),
    ];
    let newest = file(
        201,
        "v1.0",
        retail,
        json!([{"name": "Alpha"}, {"name": "Extra"}]),
    );
    let older = file(200, "2.0", retail, json!([{"name": "Alpha"}]));
    Mock::given(method("POST"))
        .and(path("/v1/mods"))
        .and(body_json(json!({"modIds": [42]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [module(42, "Author", vec![older, newest])]
        })))
        .mount(&server)
        .await;

    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].folders, ["Alpha", "Extra"]);
    assert_eq!(matches[0].installed_release.as_ref().unwrap().id, "201");
    assert_eq!(
        matches[0].installed_release.as_ref().unwrap().version,
        "v1.0"
    );
}

#[tokio::test]
async fn name_fallback_requires_author_and_shipped_folder_and_swallows_search_errors() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let forever = CurseForgeSource::game_version_type_id(GameFlavor::Forever);
    let threat = folder(
        "ForeverThreat",
        &[
            ("Title", "ForeverThreat"),
            ("Author", "Loyftwa"),
            ("Version", "1.7.1"),
        ],
        None,
    );
    let wrong_author = module(
        1,
        "SomeoneElse",
        vec![file(
            10,
            "ForeverThreat1.7.1.zip",
            forever,
            json!([{"name": "ForeverThreat"}]),
        )],
    );
    let wrong_folder = module(
        2,
        "Loyftwa",
        vec![file(
            20,
            "ForeverThreat1.7.1.zip",
            forever,
            json!([{"name": "ForeverThreatOther"}]),
        )],
    );
    let correct = module(
        3,
        "loyftwa",
        vec![file(
            30,
            "ForeverThreat1.7.1.zip",
            forever,
            json!([{"name": "ForeverThreat"}]),
        )],
    );
    Mock::given(method("GET"))
        .and(path("/v1/mods/search"))
        .and(query_param("gameId", "1"))
        .and(query_param("searchFilter", "ForeverThreat"))
        .and(query_param("gameVersionTypeId", forever.to_string()))
        .and(query_param("pageSize", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [wrong_author, wrong_folder, correct]
        })))
        .mount(&server)
        .await;

    let matches = source
        .match_folders(&[threat], GameFlavor::Forever)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].addon.external_id, "3");
    assert_eq!(matches[0].folders, ["ForeverThreat"]);
    assert_eq!(
        matches[0].installed_release.as_ref().unwrap().version,
        "1.7.1"
    );

    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    Mock::given(method("GET"))
        .and(path("/v1/mods/search"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let threat = folder(
        "ForeverThreat",
        &[("Title", "ForeverThreat"), ("Author", "Loyftwa")],
        None,
    );
    assert!(
        source
            .match_folders(&[threat], GameFlavor::Forever)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn known_slug_match_preserves_distribution_and_x_flavor_rules() {
    let server = MockServer::start().await;
    let source = cf_source(&server, Some(KEY));
    let forever = CurseForgeSource::game_version_type_id(GameFlavor::Forever);
    let questie = folder(
        "QuestieDB",
        &[
            ("Title", "QuestieDB"),
            ("Version", "1.0.11"),
            ("X-Flavor", "Cata"),
        ],
        None,
    );
    let mut mod_json = module(
        42,
        "Lawgon",
        vec![file(420, "1.0.11", forever, json!([{"name": "QuestieDB"}]))],
    );
    mod_json["slug"] = Value::String("questiedb".to_string());
    mod_json["allowModDistribution"] = Value::Bool(false);
    mod_json["latestFiles"][0]["downloadUrl"] = Value::Null;
    Mock::given(method("GET"))
        .and(path("/v1/mods/search"))
        .and(query_param("slug", "questiedb"))
        .and(query_param("gameVersionTypeId", forever.to_string()))
        .and(query_param("pageSize", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [mod_json]})))
        .mount(&server)
        .await;

    let matches = source
        .match_folders(&[questie], GameFlavor::Forever)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert!(!matches[0].addon.downloads_allowed);
    assert!(matches[0].installed_release.is_none());
}
