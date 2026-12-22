//! Addon provider contract — ported from `lib/sources/addon_source.dart`.

use async_trait::async_trait;
use reqwest::header::HeaderMap;
use url::Url;
use wow_butler_core::models::{
    AddonCategory, AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, RemoteAddon,
};

use crate::api_client::ApiError;

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("Ungültige URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("Ungültige Antwort von {host}: {message}")]
    InvalidResponse { host: String, message: String },
    #[error("Ungültige JSON-Antwort: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Dateizugriff fehlgeschlagen: {0}")]
    Io(#[from] std::io::Error),
}

impl SourceError {
    pub fn invalid_response(uri: &Url, message: impl Into<String>) -> Self {
        Self::InvalidResponse {
            host: uri.host_str().unwrap_or_default().to_string(),
            message: message.into(),
        }
    }
}

pub type SourceResult<T> = Result<T, SourceError>;

/// An installed addon identified by a source, covering one or more folders.
#[derive(Clone, Debug, PartialEq)]
pub struct AddonMatch {
    pub addon: RemoteAddon,
    /// Names of the matched folders; the primary folder comes first.
    pub folders: Vec<String>,
    /// The release currently on disk, when the source can identify it.
    pub installed_release: Option<AddonRelease>,
}

/// One request to try for a release download, including source auth headers.
#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub uri: Url,
    pub headers: HeaderMap,
}

impl DownloadRequest {
    pub fn new(uri: Url) -> Self {
        Self {
            uri,
            headers: HeaderMap::new(),
        }
    }

    pub fn with_headers(uri: Url, headers: HeaderMap) -> Self {
        Self { uri, headers }
    }
}

/// A place addons are published: CurseForge, Wago, WowUp Hub, TukUI,
/// WoWInterface or GitHub.
#[async_trait]
pub trait AddonSource: Send + Sync {
    fn id(&self) -> AddonSourceId;

    /// Why the source cannot be used right now (for example a missing key).
    fn unavailable_reason(&self) -> Option<String> {
        None
    }

    fn is_available(&self) -> bool {
        self.unavailable_reason().is_none()
    }

    fn supports_text_search(&self) -> bool {
        true
    }

    fn supports_matching(&self) -> bool {
        true
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>>;

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>>;

    /// List addons for Discover, optionally narrowed to a category. Sources
    /// with a server-side taxonomy (CurseForge) override this method.
    async fn browse(
        &self,
        query: &str,
        flavor: GameFlavor,
        category: Option<AddonCategory>,
    ) -> SourceResult<Vec<RemoteAddon>> {
        let results = if query.is_empty() {
            self.featured(flavor).await?
        } else {
            self.search(query, flavor).await?
        };
        Ok(match category {
            Some(category) => results
                .into_iter()
                .filter(|addon| category.matches(addon))
                .collect(),
            None => results,
        })
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>>;

    async fn get_many(&self, ids: &[String], flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>>;

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>>;

    async fn details(
        &self,
        addon: &RemoteAddon,
        _flavor: GameFlavor,
    ) -> SourceResult<AddonDetails> {
        Ok(AddonDetails {
            paragraphs: addon.summary.iter().cloned().collect(),
            ..Default::default()
        })
    }

    async fn changelog(
        &self,
        _external_id: &str,
        release: &AddonRelease,
    ) -> SourceResult<Option<String>> {
        Ok(release.notes.clone())
    }

    fn website_download_url(&self, addon: &RemoteAddon, _release: &AddonRelease) -> Option<String> {
        addon.website_url.clone()
    }

    fn download_request(&self, release: &AddonRelease) -> SourceResult<DownloadRequest> {
        Ok(DownloadRequest::new(Url::parse(&release.download_url)?))
    }

    async fn download_requests(
        &self,
        _addon: &RemoteAddon,
        release: &AddonRelease,
    ) -> SourceResult<Vec<DownloadRequest>> {
        Ok(vec![self.download_request(release)?])
    }
}
