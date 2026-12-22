//! Shared HTTP/JSON client — ported from `lib/sources/api_client.dart`.

use std::error::Error as _;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use regex::Regex;
use reqwest::header::{
    ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT as USER_AGENT_HEADER,
};
use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt as _;
use url::Url;
use wow_butler_core::strings::source_error;

pub const USER_AGENT: &str = concat!(
    "wow-butler/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com)"
);
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// German user-facing HTTP error with the same optional status/URI as Dart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub message: String,
    pub status_code: Option<u16>,
    pub uri: Option<Url>,
}

impl ApiError {
    fn new(message: String, uri: &Url, status_code: Option<u16>) -> Self {
        Self {
            message,
            status_code,
            uri: Some(uri.clone()),
        }
    }

    fn timeout(uri: &Url) -> Self {
        Self::new(source_error::timeout(host(uri)), uri, None)
    }

    fn status(uri: &Url, status: u16, download: bool) -> Self {
        let message = if download {
            source_error::DOWNLOAD_FAILED.to_string()
        } else {
            source_error::http_status(status).to_string()
        };
        Self::new(message, uri, Some(status))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&source_error::with_status(&self.message, self.status_code))
    }
}

impl std::error::Error for ApiError {}

/// Cloneable reqwest wrapper shared by all addon sources.
#[derive(Clone, Debug)]
pub struct ApiClient {
    client: reqwest::Client,
    timeout: Duration,
}

impl Default for ApiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiClient {
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_TIMEOUT)
    }

    /// Construct with an explicit timeout. The 30-second production default is
    /// shortened in tests without changing request behavior.
    pub fn with_timeout(timeout: Duration) -> Self {
        let client = reqwest::Client::builder()
            // Dart's http.BaseRequest defaults to five redirects.
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .expect("the static reqwest client configuration must be valid");
        Self { client, timeout }
    }

    pub async fn get_json(
        &self,
        uri: &Url,
        headers: Option<&HeaderMap>,
    ) -> Result<Value, ApiError> {
        let request = self
            .client
            .get(uri.clone())
            .headers(merged_headers(headers));
        let (status, body) = self.send_bytes(request, uri).await?;
        parse_json_response(uri, status, &body)
    }

    pub async fn post_json(
        &self,
        uri: &Url,
        body: &Value,
        headers: Option<&HeaderMap>,
    ) -> Result<Value, ApiError> {
        let mut merged = merged_headers(headers);
        merged.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let body = serde_json::to_vec(body).map_err(|error| {
            ApiError::new(
                source_error::client_error(host(uri), &error.to_string()),
                uri,
                None,
            )
        })?;
        let request = self.client.post(uri.clone()).headers(merged).body(body);
        let (status, response_body) = self.send_bytes(request, uri).await?;
        parse_json_response(uri, status, &response_body)
    }

    /// Raw text GET with the supplied headers and no timeout, used by TukUI's
    /// changelog endpoint, which bypasses ApiClient in Dart. Reqwest adds its
    /// transport-level `Accept: */*`; this path never forces `application/json`.
    pub async fn get_text_raw(
        &self,
        uri: &Url,
        headers: &HeaderMap,
    ) -> Result<(u16, String), ApiError> {
        let response = self
            .client
            .get(uri.clone())
            .headers(headers.clone())
            .send()
            .await
            .map_err(|error| map_reqwest_error(error, uri))?;
        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(|error| map_reqwest_error(error, uri))?;
        Ok((status, body))
    }

    /// Stream a download into `target`, reporting `0..1` progress when the
    /// server supplies a positive Content-Length. Each chunk has its own
    /// timeout, matching Dart's streaming timeout rather than a total-file
    /// deadline.
    pub async fn download(
        &self,
        uri: &Url,
        target: &Path,
        headers: Option<&HeaderMap>,
        on_progress: Option<&(dyn Fn(f64) + Send + Sync + '_)>,
    ) -> Result<(), ApiError> {
        let request = self
            .client
            .get(uri.clone())
            .headers(merged_headers(headers));
        let mut response = match tokio::time::timeout(self.timeout, request.send()).await {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => return Err(map_reqwest_error(error, uri)),
            Err(_) => return Err(ApiError::timeout(uri)),
        };
        let status = response.status().as_u16();
        if status >= 400 {
            return Err(ApiError::status(uri, status, true));
        }

        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| map_io_error(error, uri))?;
        }
        let mut file = tokio::fs::File::create(target)
            .await
            .map_err(|error| map_io_error(error, uri))?;
        let total = response.content_length();
        let mut received = 0_u64;

        let stream_result: Result<(), ApiError> = async {
            loop {
                let chunk = match tokio::time::timeout(self.timeout, response.chunk()).await {
                    Ok(Ok(chunk)) => chunk,
                    Ok(Err(error)) => return Err(map_reqwest_error(error, uri)),
                    Err(_) => return Err(ApiError::timeout(uri)),
                };
                let Some(chunk) = chunk else {
                    break;
                };
                file.write_all(&chunk)
                    .await
                    .map_err(|error| map_io_error(error, uri))?;
                received += chunk.len() as u64;
                if let Some(total) = total.filter(|total| *total > 0) {
                    if let Some(callback) = on_progress {
                        callback(received as f64 / total as f64);
                    }
                }
            }
            Ok(())
        }
        .await;

        // Dart closes the sink in `finally`, including on stream failures.
        let close_result = file
            .shutdown()
            .await
            .map_err(|error| map_io_error(error, uri));
        stream_result?;
        close_result
    }

    async fn send_bytes(
        &self,
        request: reqwest::RequestBuilder,
        uri: &Url,
    ) -> Result<(u16, Vec<u8>), ApiError> {
        let request = async {
            let response = request.send().await?;
            let status = response.status().as_u16();
            let body = response.bytes().await?.to_vec();
            Ok::<(u16, Vec<u8>), reqwest::Error>((status, body))
        };
        match tokio::time::timeout(self.timeout, request).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(error)) => Err(map_reqwest_error(error, uri)),
            Err(_) => Err(ApiError::timeout(uri)),
        }
    }
}

fn parse_json_response(uri: &Url, status: u16, body: &[u8]) -> Result<Value, ApiError> {
    if status >= 400 {
        return Err(ApiError::status(uri, status, false));
    }
    if body.is_empty() {
        return Ok(Value::Null);
    }
    let text = std::str::from_utf8(body)
        .map_err(|_| ApiError::new(source_error::invalid_json(host(uri)), uri, None))?;
    serde_json::from_str(text)
        .map_err(|_| ApiError::new(source_error::invalid_json(host(uri)), uri, None))
}

fn merged_headers(extra: Option<&HeaderMap>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT_HEADER, HeaderValue::from_static(USER_AGENT));
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    if let Some(extra) = extra {
        for (name, value) in extra {
            headers.insert(name.clone(), value.clone());
        }
    }
    headers
}

fn host(uri: &Url) -> &str {
    uri.host_str().unwrap_or_default()
}

fn map_reqwest_error(error: reqwest::Error, uri: &Url) -> ApiError {
    if error.is_timeout() {
        return ApiError::timeout(uri);
    }
    let message = deepest_error_message(&error, uri);
    if error.is_connect() {
        ApiError::new(source_error::unreachable(host(uri), &message), uri, None)
    } else {
        ApiError::new(source_error::client_error(host(uri), &message), uri, None)
    }
}

fn map_io_error(error: std::io::Error, uri: &Url) -> ApiError {
    ApiError::new(
        source_error::client_error(host(uri), &error.to_string()),
        uri,
        None,
    )
}

/// Use the root cause for readable connection errors and remove URL query
/// strings so credentials can never leak through an error message.
fn deepest_error_message(error: &reqwest::Error, uri: &Url) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        message = error.to_string();
        source = error.source();
    }
    if let Some(query) = uri.query() {
        message = message.replace(&format!("?{query}"), "");
    }
    message.replace(uri.as_str(), host(uri))
}

/// Helpers for reading loosely typed provider JSON like Dart's JsonRead.
pub trait JsonRead {
    fn str(&self, key: &str) -> Option<String>;
    fn integer(&self, key: &str) -> Option<i64>;
    fn date(&self, key: &str) -> Option<String>;
    fn obj(&self, key: &str) -> Option<&Map<String, Value>>;
    fn objs(&self, key: &str) -> Vec<&Map<String, Value>>;
}

impl JsonRead for Map<String, Value> {
    fn str(&self, key: &str) -> Option<String> {
        let value = self.get(key)?;
        if value.is_null() {
            return None;
        }
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(value) => value.to_string(),
            Value::Number(value) => value.to_string(),
            _ => value.to_string(),
        };
        (!text.is_empty()).then_some(text)
    }

    fn integer(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Value::Number(number) => number
                .as_i64()
                .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()))
                .or_else(|| number.as_f64().map(|value| value as i64)),
            Value::String(value) => value.parse().ok(),
            _ => None,
        }
    }

    fn date(&self, key: &str) -> Option<String> {
        normalize_date(self.get(key)?.as_str()?)
    }

    fn obj(&self, key: &str) -> Option<&Map<String, Value>> {
        self.get(key)?.as_object()
    }

    fn objs(&self, key: &str) -> Vec<&Map<String, Value>> {
        self.get(key)
            .and_then(Value::as_array)
            .map(|values| values.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default()
    }
}

/// String interpolation of a dynamic Dart value (`${value}`), including
/// `null` and non-string JSON values.
pub fn dart_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "null".to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(value) => value.to_string(),
    }
}

/// Normalize a provider timestamp to Flutter's DateTime.toIso8601String form.
pub fn normalize_date(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(date) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(wow_butler_core::datetime::format_flutter(
            date.naive_utc(),
            true,
        ));
    }
    if let Some(date) = wow_butler_core::datetime::parse_naive(value) {
        let utc = value.ends_with('Z') || value.ends_with('z');
        return Some(wow_butler_core::datetime::format_flutter(date, utc));
    }
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
        .map(|date| wow_butler_core::datetime::format_flutter(date, false))
}

/// Remove HTML tags, decode the entities used by the app, collapse whitespace,
/// and truncate by Dart/UTF-16 code units.
pub fn plain_text(html: &str, max_length: usize) -> String {
    let tags = Regex::new(r"<[^>]*>").expect("static tag regex");
    let whitespace = Regex::new(r"\s+").expect("static whitespace regex");
    let text = tags.replace_all(html, " ");
    let text = text
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let text = whitespace.replace_all(&text, " ");
    truncate_utf16(text.trim(), max_length)
}

fn truncate_utf16(text: &str, max_length: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= max_length {
        return text.to_string();
    }
    format!("{}…", String::from_utf16_lossy(&units[..max_length]))
}

/// Convert an HTML changelog to plain text while preserving paragraph/list
/// structure as newlines.
pub fn html_to_text(html: &str) -> String {
    let breaks = Regex::new(r"(?i)<\s*br\s*/?>").expect("static br regex");
    let list_item = Regex::new(r"(?i)<\s*li[^>]*>").expect("static li regex");
    let closing =
        Regex::new(r"(?i)</\s*(p|div|h[1-6]|ul|ol|li)\s*>").expect("static closing-tag regex");
    let text = breaks.replace_all(html, "\n");
    let text = list_item.replace_all(&text, "\n- ");
    let text = closing.replace_all(&text, "\n");
    text.split('\n')
        .map(|line| plain_text(line, 1 << 20))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
