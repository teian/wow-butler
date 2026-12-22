use std::path::PathBuf;
use std::time::Duration;

use reqwest::header::{ACCEPT, USER_AGENT};
use serde_json::json;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::models::{AddonFolder, AddonRelease, AddonSourceId, GameFlavor, RemoteAddon};
use wow_butler_core::toc::TocFile;
use wow_butler_sources::addon_source::AddonSource;
use wow_butler_sources::api_client::{ApiClient, USER_AGENT as APP_USER_AGENT};
use wow_butler_sources::tukui_source::TukuiSource;
use wow_butler_sources::wowinterface_source::WowInterfaceSource;

fn folder(name: &str, metadata: &str) -> AddonFolder {
    let path = PathBuf::from("/AddOns")
        .join(name)
        .join(format!("{name}.toc"));
    let content = format!("## Title: {name}\n{metadata}");
    AddonFolder {
        name: name.to_string(),
        path: path.clone(),
        toc: Some(TocFile::parse(path, &content)),
        fingerprint: None,
        has_any_toc: true,
    }
}

fn remote(source: AddonSourceId, id: &str) -> RemoteAddon {
    RemoteAddon {
        source,
        external_id: id.to_string(),
        name: id.to_string(),
        summary: Some("Fallback summary".to_string()),
        ..Default::default()
    }
}

fn tukui(server: &MockServer) -> TukuiSource {
    TukuiSource::with_base_url(
        ApiClient::new(),
        Url::parse(&format!("{}/v1", server.uri())).unwrap(),
    )
}

fn wowinterface(server: &MockServer) -> WowInterfaceSource {
    WowInterfaceSource::with_base_url(
        ApiClient::new(),
        Url::parse(&format!("{}/v3/game/WOW", server.uri())).unwrap(),
    )
}

#[tokio::test]
async fn tukui_list_methods_share_cache_and_zero_ttl_expires() {
    let server = MockServer::start().await;
    let listings = json!([
        {
            "id": 1,
            "name": "RetailAddon",
            "slug": "retail",
            "small_desc": "First",
            "patch": ["11.0.2"],
            "last_update": "2026-12-17",
            "version": "1.0",
            "url": "https://cdn.example.invalid/1.zip"
        },
        {
            "id": 2,
            "name": "ElvUI",
            "slug": "elvui",
            "small_desc": "Mists addon",
            "patch": ["5.5.4"],
            "last_update": "2026-12-17",
            "version": "5.5",
            "url": "https://cdn.example.invalid/2.zip"
        }
    ]);
    Mock::given(method("GET"))
        .and(path("/v1/addons"))
        .respond_with(ResponseTemplate::new(200).set_body_json(listings))
        .mount(&server)
        .await;
    let source = tukui(&server);

    let retail = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(retail.len(), 1);
    assert_eq!(retail[0].external_id, "1");
    assert_eq!(
        retail[0].updated_at.as_deref(),
        Some("2026-12-17T00:00:00.000Z")
    );
    assert_eq!(retail[0].releases[0].id, "1.0");
    let mists = source.featured(GameFlavor::Mists).await.unwrap();
    assert_eq!(mists.len(), 1);
    assert_eq!(mists[0].external_id, "2");
    assert_eq!(
        source
            .search("elvui", GameFlavor::Mists)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        source
            .get_by_id("elvui", GameFlavor::Retail)
            .await
            .unwrap()
            .unwrap()
            .external_id,
        "2"
    );
    let ids = vec!["1".to_string()];
    assert_eq!(
        source
            .get_many(&ids, GameFlavor::Mists)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    let expiring = TukuiSource::with_base_url_and_ttl(
        ApiClient::new(),
        Url::parse(&format!("{}/v1", server.uri())).unwrap(),
        Duration::ZERO,
    );
    expiring.featured(GameFlavor::Retail).await.unwrap();
    expiring.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn tukui_match_claims_siblings_and_v_stripped_version() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/addons"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": 1,
            "name": "ElvUI",
            "directories": ["ElvUI", "ElvUI_Options"],
            "patch": ["11.0.2"],
            "version": "1.2",
            "url": "https://cdn.example.invalid/elvui.zip"
        }])))
        .mount(&server)
        .await;
    let source = tukui(&server);
    let folders = vec![
        folder(
            "ElvUI",
            "## Version: v1.2\n## X-Tukui-ProjectID: 1\n## X-Tukui-ProjectFolders: Extra\n",
        ),
        folder("ElvUI_Options", "## Version: 1.2\n"),
        folder("Extra", "## Version: 1.2\n"),
    ];
    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].folders, ["ElvUI", "ElvUI_Options", "Extra"]);
    let installed = matches[0].installed_release.as_ref().unwrap();
    assert_eq!(installed.id, "1.2");
    assert_eq!(installed.version, "1.2");
    assert!(installed.download_url.is_empty());

    let wrong_id = vec![folder(
        "ElvUI",
        "## Version: 1.2\n## X-Tukui-ProjectID: wrong\n",
    )];
    assert!(
        source
            .match_folders(&wrong_id, GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn tukui_details_and_changelog_use_raw_user_agent_only() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/addons"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": 1,
            "name": "ElvUI",
            "desc": "A sufficiently long description for the details paragraph.",
            "gallery_url": ["https://cdn.example.invalid/gallery.png"],
            "screenshot_url": "https://cdn.example.invalid/screen.png",
            "patch": ["5.5.4", "11.0.2"]
        }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/change"))
        .respond_with(ResponseTemplate::new(200).set_body_string("raw <b>text</b>"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/missing"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let source = tukui(&server);

    let details = source
        .details(&remote(AddonSourceId::TukUi, "1"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(details.paragraphs.len(), 1);
    assert_eq!(details.category.as_deref(), Some("Interface"));
    assert_eq!(
        details.flavors,
        Some(vec![GameFlavor::Retail, GameFlavor::Mists])
    );
    assert_eq!(details.screenshots.len(), 2);
    let fallback = source
        .details(&remote(AddonSourceId::TukUi, "unknown"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(fallback.paragraphs, ["Fallback summary"]);

    let changelog = source
        .changelog(
            "1",
            &AddonRelease {
                changelog_url: Some(format!("{}/change", server.uri())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(changelog.as_deref(), Some("raw <b>text</b>"));
    let missing = source
        .changelog(
            "1",
            &AddonRelease {
                changelog_url: Some(format!("{}/missing", server.uri())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(missing, None);

    let requests = server.received_requests().await.unwrap();
    let request = requests
        .iter()
        .find(|request| request.url.path() == "/change")
        .unwrap();
    assert_eq!(request.headers[USER_AGENT], APP_USER_AGENT);
    // Reqwest supplies its transport default `*/*`, but the raw path does not
    // force the JSON client's `application/json` Accept header.
    assert_ne!(request.headers[ACCEPT], "application/json");
}

#[tokio::test]
async fn wowinterface_lists_sort_and_get_many_merges_details() {
    let server = MockServer::start().await;
    let listing = |id: i64, name: &str, monthly: i64, total: i64| {
        json!({
            "UID": id,
            "UIName": name,
            "UIAuthorName": "Author",
            "UICompatibility": [{"version": "11.0.2"}],
            "UIDownloadMonthly": monthly,
            "UIDownloadTotal": total,
            "UIDate": 0,
            "UIVersion": "1.0",
            "UIIMG_Thumbs": ["thumb"]
        })
    };
    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filelist.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            listing(1, "Alpha", 10, 100),
            listing(2, "Beta", 20, 50)
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filedetails/1,2.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"UID": 2, "UIVersion": "2.1", "UIDate": 2000},
            {
                "UID": 1,
                "UIVersion": "1.1",
                "UIDate": 1000,
                "UIDownload": "https://cdn.example.invalid/authoritative.zip",
                "UIDescription": "[B]A sufficiently long summary[/B]",
                "UIFileName": "alpha.zip"
            }
        ])))
        .mount(&server)
        .await;
    let source = wowinterface(&server);

    let featured = source.featured(GameFlavor::Retail).await.unwrap();
    let ids: Vec<&str> = featured
        .iter()
        .map(|addon| addon.external_id.as_str())
        .collect();
    assert_eq!(ids, ["2", "1"]);
    let search = source.search("author", GameFlavor::Retail).await.unwrap();
    let ids: Vec<&str> = search
        .iter()
        .map(|addon| addon.external_id.as_str())
        .collect();
    assert_eq!(ids, ["1", "2"]);

    let ids = vec!["1".to_string(), "2".to_string()];
    let addons = source.get_many(&ids, GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 2);
    assert_eq!(addons[0].external_id, "2");
    assert_eq!(
        addons[0].releases[0].download_url,
        "https://cdn.wowinterface.com/downloads/getfile.php?id=2&d=2&minion"
    );
    assert_eq!(addons[1].external_id, "1");
    assert_eq!(
        addons[1].releases[0].download_url,
        "https://cdn.example.invalid/authoritative.zip"
    );
    assert_eq!(
        addons[1].releases[0].file_name.as_deref(),
        Some("alpha.zip")
    );
    assert_eq!(
        addons[1].summary.as_deref(),
        Some("A sufficiently long summary")
    );
    assert_eq!(
        addons[1].updated_at.as_deref(),
        Some("1970-01-01T00:00:00.000Z")
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.url.path() == "/v3/game/WOW/filelist.json")
            .count(),
        1
    );
}

#[tokio::test]
async fn wowinterface_match_requires_toc_id_and_exact_clean_version() {
    let server = MockServer::start().await;
    let source = wowinterface(&server);
    let no_id = vec![folder("Alpha", "## Version: 1.0\n")];
    assert!(
        source
            .match_folders(&no_id, GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(server.received_requests().await.unwrap().is_empty());

    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filelist.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "UID": 1,
            "UIName": "Alpha",
            "UIVersion": "v1.54.04",
            "UIDir": ["Alpha", "Alpha_Options"],
            "UICompatibility": [{"version": "11.0.2"}],
            "UIDate": 0
        }])))
        .mount(&server)
        .await;
    let folders = vec![
        folder("Alpha", "## Version: 1.54.04\n## X-WoWI-ID: 1\n"),
        folder("Alpha_Options", "## Version: 1.54.04\n"),
    ];
    let matches = source
        .match_folders(&folders, GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].folders, ["Alpha", "Alpha_Options"]);
    assert_eq!(matches[0].installed_release.as_ref().unwrap().id, "1.54.04");
    assert_eq!(
        matches[0].installed_release.as_ref().unwrap().download_url,
        "https://cdn.wowinterface.com/downloads/getfile.php?id=1&d=0&minion"
    );

    let mismatch = vec![folder("Alpha", "## Version: 1.0\n## X-WoWI-ID: 1\n")];
    let matches = source
        .match_folders(&mismatch, GameFlavor::Retail)
        .await
        .unwrap();
    assert!(matches[0].installed_release.is_none());
}

#[tokio::test]
async fn wowinterface_details_and_changelog_strip_bbcode() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filelist.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "UID": 1,
            "UIName": "Alpha",
            "UIIMGs": ["https://cdn.example.invalid/image.png"],
            "UICompatibility": [{"version": "11.0.2"}, {"version": "1.15.2"}]
        }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filedetails/1.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "UID": 1,
            "UIDescription": "[B]A sufficiently long description[/B] [URL=https://example.org]Link[/URL]",
            "UIChangeLog": "<p>[B]Change[/B]</p>\n[*] Item"
        }])))
        .mount(&server)
        .await;
    let source = wowinterface(&server);

    let details = source
        .details(
            &remote(AddonSourceId::WowInterface, "1"),
            GameFlavor::Retail,
        )
        .await
        .unwrap();
    assert_eq!(details.paragraphs.len(), 1);
    assert!(details.paragraphs[0].contains("A sufficiently long description Link"));
    assert_eq!(
        details.screenshots,
        ["https://cdn.example.invalid/image.png"]
    );
    assert_eq!(
        details.flavors,
        Some(vec![GameFlavor::Retail, GameFlavor::Vanilla])
    );
    let changelog = source
        .changelog("1", &AddonRelease::default())
        .await
        .unwrap();
    assert_eq!(changelog.as_deref(), Some("Change\n- Item"));
}
