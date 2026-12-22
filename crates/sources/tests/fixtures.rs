//! Sanitized recorded-shape fixtures and per-source wire contract checks.
//! All URLs and credentials in these fixtures are synthetic.

use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_core::models::GameFlavor;
use wow_butler_sources::addon_source::AddonSource;
use wow_butler_sources::api_client::{ApiClient, USER_AGENT};
use wow_butler_sources::curseforge_source::CurseForgeSource;
use wow_butler_sources::github_source::GitHubSource;
use wow_butler_sources::tukui_source::TukuiSource;
use wow_butler_sources::wago_source::WagoSource;
use wow_butler_sources::wowinterface_source::WowInterfaceSource;
use wow_butler_sources::wowup_source::WowUpSource;

const CF_KEY: &str = "synthetic-fixture-key";
const WAGO_KEY: &str = "12345678901234567890";
const GITHUB_TOKEN: &str = "synthetic-fixture-token";

fn fixture(source: &str) -> Value {
    serde_json::from_str(source).expect("sanitized fixture must contain valid JSON")
}

#[tokio::test]
async fn curseforge_fixture_asserts_body_key_endpoint_and_browser_agent() {
    let server = MockServer::start().await;
    let source = CurseForgeSource::with_base_url(
        ApiClient::new(),
        Some(CF_KEY.to_string()),
        Url::parse(&server.uri()).unwrap(),
    );
    Mock::given(method("POST"))
        .and(path("/v1/mods/featured"))
        .and(body_json(json!({
            "gameId": 1,
            "gameVersionTypeId": 517,
            "excludedModIds": []
        })))
        .and(header("x-api-key", CF_KEY))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture(include_str!("fixtures/curseforge.json"))),
        )
        .mount(&server)
        .await;

    let addons = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 1);
    assert_eq!(addons[0].external_id, "42");
    assert_eq!(addons[0].releases[0].id, "420");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["x-api-key"], CF_KEY);
    assert_eq!(
        requests[0].headers["user-agent"],
        CurseForgeSource::BROWSER_USER_AGENT
    );
}

#[tokio::test]
async fn wago_fixture_asserts_bearer_key_and_flavor_query() {
    let server = MockServer::start().await;
    let source = WagoSource::with_base_url(
        ApiClient::new(),
        Some(WAGO_KEY.to_string()),
        Url::parse(&format!("{}/api/external", server.uri())).unwrap(),
    );
    Mock::given(method("GET"))
        .and(path("/api/external/addons/popular"))
        .and(query_param("game_version", "retail"))
        .and(header("authorization", format!("Bearer {WAGO_KEY}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture(include_str!("fixtures/wago.json"))),
        )
        .mount(&server)
        .await;

    let addons = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 1);
    assert_eq!(addons[0].external_id, "fixture");
    assert_eq!(addons[0].releases[0].version, "1.0.0");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].headers["authorization"],
        format!("Bearer {WAGO_KEY}")
    );
    assert_eq!(requests[0].url.query_pairs().count(), 1);
}

#[tokio::test]
async fn wowup_fixture_asserts_featured_query_and_default_agent() {
    let server = MockServer::start().await;
    let source = WowUpSource::with_base_url(ApiClient::new(), Url::parse(&server.uri()).unwrap());
    Mock::given(method("GET"))
        .and(path("/addons/featured/retail"))
        .and(query_param("count", "60"))
        .and(query_param("recent", "30"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture(include_str!("fixtures/wowup.json"))),
        )
        .mount(&server)
        .await;

    let addons = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 1);
    assert_eq!(addons[0].external_id, "fixture");
    assert_eq!(addons[0].releases[0].id, "420");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["user-agent"], USER_AGENT);
    assert_eq!(requests[0].url.query_pairs().count(), 2);
}

#[tokio::test]
async fn tukui_fixture_asserts_listing_endpoint_and_default_agent() {
    let server = MockServer::start().await;
    let source = TukuiSource::with_base_url(
        ApiClient::new(),
        Url::parse(&format!("{}/v1", server.uri())).unwrap(),
    );
    Mock::given(method("GET"))
        .and(path("/v1/addons"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture(include_str!("fixtures/tukui.json"))),
        )
        .mount(&server)
        .await;

    let addons = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 1);
    assert_eq!(addons[0].external_id, "1");
    assert_eq!(addons[0].releases[0].version, "1.0.0");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["user-agent"], USER_AGENT);
    assert!(requests[0].url.query().is_none());
}

#[tokio::test]
async fn wowinterface_fixture_asserts_filelist_endpoint_and_default_agent() {
    let server = MockServer::start().await;
    let source = WowInterfaceSource::with_base_url(
        ApiClient::new(),
        Url::parse(&format!("{}/v3/game/WOW", server.uri())).unwrap(),
    );
    Mock::given(method("GET"))
        .and(path("/v3/game/WOW/filelist.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture(include_str!("fixtures/wowinterface.json"))),
        )
        .mount(&server)
        .await;

    let addons = source.featured(GameFlavor::Retail).await.unwrap();
    assert_eq!(addons.len(), 1);
    assert_eq!(addons[0].external_id, "1");
    assert_eq!(addons[0].download_count, Some(42));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["user-agent"], USER_AGENT);
    assert!(requests[0].url.query().is_none());
}

#[tokio::test]
async fn github_fixture_asserts_repo_endpoints_token_and_accept_header() {
    let server = MockServer::start().await;
    let source = GitHubSource::with_base_url(
        ApiClient::new(),
        Some(GITHUB_TOKEN.to_string()),
        Url::parse(&format!("{}/repos", server.uri())).unwrap(),
    );
    Mock::given(method("GET"))
        .and(path("/repos/FixtureOwner/Fixture"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture(include_str!("fixtures/github.json"))),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/FixtureOwner/Fixture/releases"))
        .and(query_param("per_page", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;

    let addon = source
        .get_by_id("FixtureOwner/Fixture", GameFlavor::Retail)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(addon.name, "Fixture");
    assert_eq!(addon.download_count, Some(42));
    assert!(addon.releases.is_empty());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    let repo = requests
        .iter()
        .find(|request| request.url.path() == "/repos/FixtureOwner/Fixture")
        .unwrap();
    assert_eq!(
        repo.headers["authorization"],
        format!("Bearer {GITHUB_TOKEN}")
    );
    assert_eq!(repo.headers["accept"], "application/vnd.github+json");
    assert_eq!(repo.headers["user-agent"], USER_AGENT);
}
