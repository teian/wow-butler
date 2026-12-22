use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::models::{
    AddonFolder, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};
use wow_butler_core::toc::TocFile;
use wow_butler_sources::addon_source::AddonSource;
use wow_butler_sources::api_client::ApiClient;
use wow_butler_sources::github_source::GitHubSource;

const TOKEN: &str = "synthetic-token";

fn source(server: &MockServer) -> GitHubSource {
    GitHubSource::with_base_url(
        ApiClient::new(),
        Some(TOKEN.to_string()),
        Url::parse(&format!("{}/repos", server.uri())).unwrap(),
    )
}

fn remote(id: &str) -> RemoteAddon {
    RemoteAddon {
        source: AddonSourceId::GitHub,
        external_id: id.to_string(),
        name: id.to_string(),
        summary: Some("Fallback summary".to_string()),
        ..Default::default()
    }
}

fn asset(name: &str, url: &str) -> Value {
    json!({
        "name": name,
        "content_type": "application/zip",
        "browser_download_url": url,
        "size": 123
    })
}

fn release(id: i64, prerelease: bool, assets: Vec<Value>) -> Value {
    json!({
        "id": id,
        "tag_name": format!("v{id}.0"),
        "prerelease": prerelease,
        "draft": false,
        "published_at": "2026-12-17T00:00:00Z",
        "html_url": "https://example.invalid/changelog",
        "body": "Notes",
        "assets": assets
    })
}

fn folder(name: &str, flavor: &str) -> AddonFolder {
    let path = PathBuf::from("/AddOns")
        .join(name)
        .join(format!("{name}.toc"));
    let content = format!("## Title: {name}\n## Version: 1.0.11\n## X-Flavor: {flavor}\n");
    AddonFolder {
        name: name.to_string(),
        path: path.clone(),
        toc: Some(TocFile::parse(path, &content)),
        fingerprint: None,
        has_any_toc: true,
    }
}

#[tokio::test]
async fn get_by_id_picks_first_stable_and_prerelease_assets() {
    let server = MockServer::start().await;
    let source = source(&server);
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Repo"))
        .and(header("accept", "application/vnd.github+json"))
        .and(header("authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "Repo",
            "description": "Description",
            "owner": {"login": "Owner", "avatar_url": "https://cdn.example.invalid/avatar.png"},
            "html_url": "https://github.com/Owner/Repo",
            "stargazers_count": 42,
            "pushed_at": "2026-12-17T00:00:00Z"
        })))
        .mount(&server)
        .await;
    let mut draft = release(
        99,
        false,
        vec![asset(
            "Draft-Forever.zip",
            "https://cdn.example.invalid/draft.zip",
        )],
    );
    draft["draft"] = Value::Bool(true);
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Repo/releases"))
        .and(query_param("per_page", "10"))
        .and(header("authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            draft,
            release(
                1,
                false,
                vec![
                    asset("Addon-Cata.zip", "https://cdn.example.invalid/cata.zip"),
                    asset(
                        "Addon-Forever.zip",
                        "https://cdn.example.invalid/forever.zip"
                    )
                ]
            ),
            release(
                2,
                false,
                vec![asset(
                    "Addon-Forever-2.zip",
                    "https://cdn.example.invalid/2.zip"
                )]
            ),
            release(
                3,
                true,
                vec![asset(
                    "Addon-Beta-Forever.zip",
                    "https://cdn.example.invalid/beta.zip"
                )]
            ),
            release(
                4,
                true,
                vec![asset(
                    "Addon-Beta-2-Forever.zip",
                    "https://cdn.example.invalid/beta2.zip"
                )]
            )
        ])))
        .mount(&server)
        .await;

    let addon = source
        .get_by_id("Owner/Repo", GameFlavor::Forever)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(addon.name, "Repo");
    assert_eq!(addon.download_count, Some(42));
    assert_eq!(
        addon.updated_at.as_deref(),
        Some("2026-12-17T00:00:00.000Z")
    );
    assert_eq!(addon.releases.len(), 2);
    assert_eq!(addon.releases[0].id, "1");
    assert_eq!(addon.releases[0].channel, ReleaseChannel::Stable);
    assert_eq!(
        addon.releases[0].download_url,
        "https://cdn.example.invalid/forever.zip"
    );
    assert_eq!(addon.releases[1].id, "3");
    assert_eq!(addon.releases[1].channel, ReleaseChannel::Beta);
    assert_eq!(
        addon.releases[1].download_url,
        "https://cdn.example.invalid/beta.zip"
    );
    assert!(!source.supports_text_search());
}

#[tokio::test]
async fn packager_metadata_wins_and_failures_fall_back_to_filename_rules() {
    let server = MockServer::start().await;
    let source = source(&server);
    for repo in ["Owner/Packager", "Owner/Fallback"] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/{repo}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": repo})))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Packager/releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([release(
            1,
            false,
            vec![
                json!({
                    "name": "release.json",
                    "browser_download_url": format!("{}/packager.json", server.uri())
                }),
                asset(
                    "Addon-Classic.zip",
                    "https://cdn.example.invalid/classic.zip"
                ),
                asset(
                    "Addon-Forever.zip",
                    "https://cdn.example.invalid/forever.zip"
                )
            ]
        )])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/packager.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "releases": [{
                "nolib": false,
                "filename": "Addon-Classic.zip",
                "metadata": [{"flavor": "classic"}]
            }]
        })))
        .mount(&server)
        .await;
    let packed = source
        .get_by_id("Owner/Packager", GameFlavor::Vanilla)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        packed.releases[0].download_url,
        "https://cdn.example.invalid/classic.zip"
    );

    Mock::given(method("GET"))
        .and(path("/repos/Owner/Fallback/releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([release(
            2,
            false,
            vec![
                json!({
                    "name": "release.json",
                    "browser_download_url": format!("{}/broken.json", server.uri())
                }),
                asset("Addon-Cata.zip", "https://cdn.example.invalid/cata.zip"),
                asset(
                    "Addon-mainline.zip",
                    "https://cdn.example.invalid/mainline.zip"
                )
            ]
        )])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/broken.json"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let fallback = source
        .get_by_id("Owner/Fallback", GameFlavor::Retail)
        .await
        .unwrap()
        .unwrap();
    // Retail accepts an asset matching none of the other flavor patterns.
    assert_eq!(
        fallback.releases[0].download_url,
        "https://cdn.example.invalid/mainline.zip"
    );
}

#[tokio::test]
async fn search_handles_404_and_details_decode_readme() {
    let server = MockServer::start().await;
    let source = source(&server);
    assert!(
        source
            .search("details damage meter", GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Missing"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Error"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert!(
        source
            .search("Owner/Missing", GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        source
            .search("Owner/Error", GameFlavor::Retail)
            .await
            .is_err()
    );

    let markdown = "A sufficiently long readme paragraph.\n\n- Feature one";
    let encoded = BASE64.encode(markdown.as_bytes());
    let encoded = format!("{}\n{}", &encoded[..8], &encoded[8..]);
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Repo/readme"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": encoded})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/Owner/Missing/readme"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let details = source
        .details(&remote("Owner/Repo"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(
        details.paragraphs,
        ["A sufficiently long readme paragraph."]
    );
    assert_eq!(details.features, ["Feature one"]);
    let fallback = source
        .details(&remote("Owner/Missing"), GameFlavor::Retail)
        .await
        .unwrap();
    assert_eq!(fallback.paragraphs, ["Fallback summary"]);
}

#[tokio::test]
async fn known_repo_match_recognizes_installed_version_and_x_flavor() {
    let server = MockServer::start().await;
    let source = source(&server);
    Mock::given(method("GET"))
        .and(path("/repos/Questie/QuestieDB"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "QuestieDB"})))
        .mount(&server)
        .await;
    let mut questie_release = release(
        7,
        false,
        vec![asset(
            "QuestieDB-Forever.zip",
            "https://cdn.example.invalid/questie.zip",
        )],
    );
    questie_release["tag_name"] = Value::String("v1.0.11".to_string());
    Mock::given(method("GET"))
        .and(path("/repos/Questie/QuestieDB/releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([questie_release])))
        .mount(&server)
        .await;
    let folders = vec![folder("QuestieDB", "Forever"), folder("Other", "Forever")];
    let matches = source
        .match_folders(&folders, GameFlavor::Forever)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].folders, ["QuestieDB"]);
    assert_eq!(matches[0].installed_release.as_ref().unwrap().id, "7");

    let other_flavor = vec![folder("QuestieDB", "Cata")];
    let matches = source
        .match_folders(&other_flavor, GameFlavor::Forever)
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert!(matches[0].installed_release.is_none());
}
