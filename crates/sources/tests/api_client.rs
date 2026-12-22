use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::header::{
    ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT as USER_AGENT_HEADER,
};
use serde_json::{Map, Value, json};
use url::Url;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use wow_butler_sources::api_client::{
    ApiClient, JsonRead, USER_AGENT, html_to_text, normalize_date, plain_text,
};

fn url(server: &MockServer, path: &str) -> Url {
    Url::parse(&format!("{}{}", server.uri(), path)).unwrap()
}

#[tokio::test]
async fn get_and_post_send_default_and_custom_headers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/get"))
        .and(header(USER_AGENT_HEADER.as_str(), USER_AGENT))
        .and(header(ACCEPT.as_str(), "application/json"))
        .and(header("x-api-key", "synthetic"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [1, 2]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/post"))
        .and(header(CONTENT_TYPE.as_str(), "application/json"))
        .and(body_json(json!({"modIds": [1, 2]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;

    let client = ApiClient::new();
    let mut headers = HeaderMap::new();
    headers.insert("x-api-key", HeaderValue::from_static("synthetic"));
    let get = client
        .get_json(&url(&server, "/get"), Some(&headers))
        .await
        .unwrap();
    assert_eq!(get["data"], json!([1, 2]));
    let post = client
        .post_json(&url(&server, "/post"), &json!({"modIds": [1, 2]}), None)
        .await
        .unwrap();
    assert_eq!(post["data"], json!([]));

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].headers[USER_AGENT_HEADER], USER_AGENT);
    assert_eq!(requests[0].headers["x-api-key"], "synthetic");
    assert_eq!(
        requests[1].body_json::<Value>().unwrap(),
        json!({"modIds": [1, 2]})
    );
}

#[tokio::test]
async fn extra_headers_override_defaults() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/agent"))
        .and(header(USER_AGENT_HEADER.as_str(), "custom-agent"))
        .and(header(ACCEPT.as_str(), "*/*"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .mount(&server)
        .await;
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT_HEADER, HeaderValue::from_static("custom-agent"));
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

    let result = ApiClient::new()
        .get_json(&url(&server, "/agent"), Some(&headers))
        .await
        .unwrap();
    assert_eq!(result["ok"], true);
}

#[tokio::test]
async fn status_empty_and_invalid_responses_match_flutter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/denied"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bad-json"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bad-utf8"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0xff]))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/empty"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let client = ApiClient::new();
    let error = client
        .get_json(&url(&server, "/denied"), None)
        .await
        .unwrap_err();
    assert_eq!(error.status_code, Some(403));
    assert_eq!(
        error.to_string(),
        "Zugriff verweigert – API-Schlüssel prüfen (HTTP 403)"
    );
    for path in ["/bad-json", "/bad-utf8"] {
        let error = client
            .get_json(&url(&server, path), None)
            .await
            .unwrap_err();
        assert_eq!(error.message, "Ungültige Antwort von 127.0.0.1");
        assert_eq!(error.status_code, None);
    }
    assert_eq!(
        client
            .get_json(&url(&server, "/empty"), None)
            .await
            .unwrap(),
        Value::Null
    );
}

#[tokio::test]
async fn timeout_and_connection_errors_are_german() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/slow"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(200)))
        .mount(&server)
        .await;
    let client = ApiClient::with_timeout(Duration::from_millis(30));
    let error = client
        .get_json(&url(&server, "/slow"), None)
        .await
        .unwrap_err();
    assert_eq!(error.message, "Zeitüberschreitung bei 127.0.0.1");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let uri = Url::parse(&format!("http://{address}/unreachable")).unwrap();
    let error = ApiClient::new().get_json(&uri, None).await.unwrap_err();
    assert!(
        error.message.starts_with("127.0.0.1 nicht erreichbar:"),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn download_streams_to_disk_and_reports_content_length_progress() {
    let server = MockServer::start().await;
    let body = vec![7_u8; 16 * 1024];
    Mock::given(method("GET"))
        .and(path("/addon.zip"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(body.clone())
                .append_header(CONTENT_TYPE.as_str(), "application/zip")
                .append_header("content-length", body.len().to_string()),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/missing.zip"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("nested/addon.zip");
    let progress = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&progress);
    let callback = move |value: f64| recorded.lock().unwrap().push(value);
    let client = ApiClient::new();
    client
        .download(&url(&server, "/addon.zip"), &target, None, Some(&callback))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), body);
    {
        let progress = progress.lock().unwrap();
        assert!(!progress.is_empty());
        assert_eq!(progress.last(), Some(&1.0));
    }

    let missing = temp.path().join("missing.zip");
    let error = client
        .download(&url(&server, "/missing.zip"), &missing, None, None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Download fehlgeschlagen (HTTP 404)");
    assert!(!missing.exists());
}

#[tokio::test]
async fn redirects_are_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/redirect"))
        .respond_with(ResponseTemplate::new(302).append_header("location", "/final"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/final"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"done": true})))
        .mount(&server)
        .await;

    let result = ApiClient::new()
        .get_json(&url(&server, "/redirect"), None)
        .await
        .unwrap();
    assert_eq!(result["done"], true);
}

#[test]
fn loose_json_helpers_match_flutter_conversions() {
    let mut object = Map::new();
    object.insert("empty".into(), json!(""));
    object.insert("number".into(), json!(42));
    object.insert("float".into(), json!(3.9));
    object.insert("string".into(), json!("42"));
    object.insert("object".into(), json!({"x": 1}));
    object.insert("objects".into(), json!([{"x": 1}, 4, {"x": 2}]));
    object.insert("date".into(), json!("2026-12-11T18:31:13.8+02:00"));

    assert_eq!(object.str("empty"), None);
    assert_eq!(object.str("number").as_deref(), Some("42"));
    assert_eq!(object.integer("float"), Some(3));
    assert_eq!(object.integer("string"), Some(42));
    assert_eq!(object.obj("object").unwrap()["x"], 1);
    assert_eq!(object.objs("objects").len(), 2);
    assert_eq!(
        object.date("date").as_deref(),
        Some("2026-12-11T16:31:13.800Z")
    );
}

#[test]
fn dates_match_dart_oracle() {
    assert_eq!(
        normalize_date("2026-12-11T16:31:13.800Z").as_deref(),
        Some("2026-12-11T16:31:13.800Z")
    );
    assert_eq!(
        normalize_date("2026-12-11T18:31:13.8+02:00").as_deref(),
        Some("2026-12-11T16:31:13.800Z")
    );
    assert_eq!(
        normalize_date("2026-12-17 10:08:48.933633").as_deref(),
        Some("2026-12-17T10:08:48.933633")
    );
    assert_eq!(
        normalize_date("2026-12-17").as_deref(),
        Some("2026-12-17T00:00:00.000")
    );
    assert_eq!(normalize_date("not-a-date"), None);
}

#[test]
fn html_helpers_preserve_text_structure_and_limits() {
    assert_eq!(
        plain_text("<p>A&nbsp;&amp;&quot;B&quot;</p>", 300),
        "A &\"B\""
    );
    assert_eq!(plain_text("abcdef", 3), "abc…");
    assert_eq!(
        html_to_text(
            "<h2>Overview</h2><p>Long enough paragraph.</p><ul><li>Scores</li><li>Raid progress</li></ul>"
        ),
        "Overview\nLong enough paragraph.\n- Scores\n- Raid progress"
    );
}
