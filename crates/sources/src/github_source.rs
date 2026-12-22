//! GitHub releases provider — ported from `lib/sources/github_source.dart`.

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use regex::Regex;
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::{Map, Value};
use url::Url;
use wow_butler_core::models::{
    AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};
use wow_butler_core::toc::TocFile;

use crate::addon_source::{AddonMatch, AddonSource, SourceError, SourceResult};
use crate::api_client::{ApiClient, ApiError, JsonRead, dart_string};
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://api.github.com/repos";

#[derive(Clone, Debug)]
pub struct GitHubSource {
    api: ApiClient,
    token: Option<String>,
    base: String,
}

impl GitHubSource {
    pub fn new(api: ApiClient, token: Option<String>) -> Self {
        Self {
            api,
            token,
            base: BASE.to_string(),
        }
    }

    pub fn with_base_url(api: ApiClient, token: Option<String>, base: Url) -> Self {
        Self {
            api,
            token,
            base: base.as_str().trim_end_matches('/').to_string(),
        }
    }

    fn base_uri(&self) -> Url {
        Url::parse(&self.base).expect("constructor validates the GitHub base URL")
    }

    fn endpoint(&self, path: &str) -> SourceResult<Url> {
        Ok(Url::parse(&format!("{}{}", self.base, path))?)
    }

    fn headers(&self) -> SourceResult<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        if let Some(token) = self.token.as_deref().filter(|token| !token.is_empty()) {
            let value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                SourceError::invalid_response(&self.base_uri(), "invalid Authorization header")
            })?;
            headers.insert(AUTHORIZATION, value);
        }
        Ok(headers)
    }

    async fn get(&self, uri: &Url) -> SourceResult<Value> {
        Ok(self.api.get_json(uri, Some(&self.headers()?)).await?)
    }

    /// Parse `owner/repo` from a repository reference or known project site.
    pub fn parse_repo(input: &str) -> Option<String> {
        let trimmed = input.trim();
        let normalized = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let uri = Url::parse(&normalized).ok();
        if let Some(host) = uri
            .as_ref()
            .and_then(Url::host_str)
            .map(|host| host.to_lowercase())
            .map(|host| host.strip_prefix("www.").unwrap_or(&host).to_string())
        {
            if host == "ellesmereui.com" {
                return Some("EllesmereGaming/EllesmereUI".to_string());
            }
        }

        let pattern = Regex::new(
            r"^(?:https?://)?(?:www\.)?(?:github\.com/)?([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+?)(?:\.git)?(?:/.*)?$",
        )
        .expect("static repository regex");
        let captures = pattern.captures(trimmed)?;
        Some(format!(
            "{}/{}",
            captures.get(1)?.as_str(),
            captures.get(2)?.as_str()
        ))
    }

    pub const fn packager_flavor(flavor: GameFlavor) -> &'static str {
        match flavor {
            GameFlavor::Retail => "mainline",
            GameFlavor::Vanilla => "classic",
            GameFlavor::Tbc => "bcc",
            GameFlavor::Wrath => "wrath",
            GameFlavor::Cata => "cata",
            GameFlavor::Mists => "mists",
            GameFlavor::Forever => "forever",
        }
    }

    pub fn installed_release(
        toc: &TocFile,
        releases: &[AddonRelease],
        flavor: GameFlavor,
    ) -> Option<AddonRelease> {
        if toc.built_for_other_flavor(flavor) {
            return None;
        }
        let version = normalize_version(&toc.version()?);
        releases
            .iter()
            .find(|release| normalize_version(&release.version) == version)
            .cloned()
    }

    async fn pick_asset(
        &self,
        release: &Map<String, Value>,
        flavor: GameFlavor,
    ) -> SourceResult<Option<AddonRelease>> {
        let assets: Vec<Map<String, Value>> = release.objs("assets").into_iter().cloned().collect();
        let zips: Vec<Map<String, Value>> = assets
            .iter()
            .filter(|asset| is_zip(asset))
            .cloned()
            .collect();
        let mut asset = None;

        if let Some(meta) = assets
            .iter()
            .find(|asset| asset.get("name").and_then(Value::as_str) == Some("release.json"))
        {
            let packed: SourceResult<Option<Map<String, Value>>> = async {
                let url = meta.str("browser_download_url").ok_or_else(|| {
                    SourceError::invalid_response(&self.base_uri(), "missing release.json URL")
                })?;
                let uri = Url::parse(&url)?;
                let json = self.get(&uri).await?;
                let root = root_object(&json, &uri)?;
                let entry = root.objs("releases").into_iter().find(|entry| {
                    if entry.get("nolib") == Some(&Value::Bool(true)) {
                        return false;
                    }
                    entry.objs("metadata").iter().any(|metadata| {
                        metadata.get("flavor").and_then(Value::as_str)
                            == Some(Self::packager_flavor(flavor))
                    })
                });
                Ok(entry.and_then(|entry| {
                    zips.iter()
                        .find(|asset| asset.get("name") == entry.get("filename"))
                        .cloned()
                }))
            }
            .await;
            // Every packager-metadata failure falls back to filename rules.
            if let Ok(selected) = packed {
                asset = selected;
            }
        }

        if asset.is_none() {
            let usable: Vec<&Map<String, Value>> = zips
                .iter()
                .filter(|asset| {
                    !asset
                        .str("name")
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains("-nolib")
                })
                .collect();
            if let Some(pattern) = flavor_pattern(flavor) {
                asset = usable
                    .into_iter()
                    .find(|asset| pattern.is_match(&asset.str("name").unwrap_or_default()))
                    .cloned();
            } else {
                let patterns = all_flavor_patterns();
                asset = usable
                    .into_iter()
                    .find(|asset| {
                        let name = asset.str("name").unwrap_or_default();
                        !patterns.iter().any(|pattern| pattern.is_match(&name))
                    })
                    .cloned();
            }
        }

        let Some(asset) = asset else {
            return Ok(None);
        };
        let download_url = asset.str("browser_download_url").ok_or_else(|| {
            SourceError::invalid_response(&self.base_uri(), "missing asset download URL")
        })?;
        Ok(Some(AddonRelease {
            id: dart_string(release.get("id")),
            version: release
                .str("tag_name")
                .or_else(|| release.str("name"))
                .unwrap_or_else(|| "?".to_string()),
            channel: if release.get("prerelease") == Some(&Value::Bool(true)) {
                ReleaseChannel::Beta
            } else {
                ReleaseChannel::Stable
            },
            download_url,
            released_at: release.date("published_at"),
            file_name: asset.str("name"),
            changelog_url: release.str("html_url"),
            notes: release.str("body"),
            size: asset
                .integer("size")
                .and_then(|size| u64::try_from(size).ok()),
            ..Default::default()
        }))
    }
}

#[async_trait]
impl AddonSource for GitHubSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::GitHub
    }

    fn supports_text_search(&self) -> bool {
        false
    }

    async fn featured(&self, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(Vec::new())
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let Some(repo) = Self::parse_repo(query) else {
            return Ok(Vec::new());
        };
        match self.get_by_id(&repo, flavor).await {
            Ok(addon) => Ok(addon.into_iter().collect()),
            Err(SourceError::Api(ApiError {
                status_code: Some(404),
                ..
            })) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        let repo_uri = self.endpoint(&format!("/{external_id}"))?;
        let repo = self.get(&repo_uri).await?;
        let repo = root_object(&repo, &repo_uri)?;
        let releases_uri = self.endpoint(&format!("/{external_id}/releases?per_page=10"))?;
        let releases_json = self.get(&releases_uri).await?;
        let releases = releases_json
            .as_array()
            .ok_or_else(|| SourceError::invalid_response(&releases_uri, "expected a JSON array"))?;
        let releases: Vec<&Map<String, Value>> = releases
            .iter()
            .filter_map(Value::as_object)
            .filter(|release| release.get("draft") != Some(&Value::Bool(true)))
            .collect();

        let mut picked = Vec::new();
        for prerelease in [false, true] {
            for release in releases.iter().filter(|release| {
                release.get("prerelease").and_then(Value::as_bool) == Some(prerelease)
            }) {
                if let Some(release) = self.pick_asset(release, flavor).await? {
                    picked.push(release);
                    break;
                }
            }
        }

        Ok(Some(RemoteAddon {
            source: AddonSourceId::GitHub,
            external_id: external_id.to_string(),
            name: repo.str("name").unwrap_or_else(|| external_id.to_string()),
            summary: repo.str("description"),
            author: repo.obj("owner").and_then(|owner| owner.str("login")),
            thumbnail_url: repo.obj("owner").and_then(|owner| owner.str("avatar_url")),
            website_url: repo.str("html_url"),
            download_count: repo
                .integer("stargazers_count")
                .and_then(|count| u64::try_from(count).ok()),
            updated_at: repo.date("pushed_at"),
            releases: picked,
            downloads_allowed: true,
        }))
    }

    async fn get_many(&self, ids: &[String], flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut results = Vec::new();
        // Sequential, to stay well within the unauthenticated rate limit.
        for id in ids {
            if let Some(addon) = self.get_by_id(id, flavor).await? {
                results.push(addon);
            }
        }
        Ok(results)
    }

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        let mut matches = Vec::new();
        for folder in folders {
            let Some(toc) = folder.toc.as_ref() else {
                continue;
            };
            if folder.name.to_lowercase() != "questiedb" {
                continue;
            }
            let Some(addon) = self.get_by_id("Questie/QuestieDB", flavor).await? else {
                continue;
            };
            if addon.releases.is_empty() {
                continue;
            }
            matches.push(AddonMatch {
                installed_release: Self::installed_release(toc, &addon.releases, flavor),
                addon,
                folders: vec![folder.name.clone()],
            });
        }
        Ok(matches)
    }

    async fn details(
        &self,
        addon: &RemoteAddon,
        _flavor: GameFlavor,
    ) -> SourceResult<AddonDetails> {
        let uri = self.endpoint(&format!("/{}/readme", addon.external_id))?;
        let readme: SourceResult<Option<String>> = async {
            let json = self.get(&uri).await?;
            let root = root_object(&json, &uri)?;
            let Some(content) = root.str("content") else {
                return Ok(None);
            };
            let bytes = BASE64
                .decode(content.replace('\n', ""))
                .map_err(|_| SourceError::invalid_response(&uri, "invalid readme base64"))?;
            Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
        }
        .await;
        let readme = match readme {
            Ok(readme) => readme,
            Err(SourceError::Api(ApiError {
                status_code: Some(404),
                ..
            })) => None,
            Err(error) => return Err(error),
        };
        let Some(readme) = readme else {
            return Ok(AddonDetails {
                paragraphs: addon.summary.iter().cloned().collect(),
                ..Default::default()
            });
        };
        Ok(details_from_description(DescriptionInput {
            markdown: Some(&readme),
            ..Default::default()
        }))
    }
}

fn root_object<'a>(value: &'a Value, uri: &Url) -> SourceResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| SourceError::invalid_response(uri, "expected a JSON object"))
}

fn normalize_version(version: &str) -> String {
    let version = version.trim();
    version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version)
        .to_string()
}

fn is_zip(asset: &Map<String, Value>) -> bool {
    let content_type = asset.str("content_type");
    let name = asset.str("name").unwrap_or_default().to_lowercase();
    content_type.as_deref() == Some("application/zip")
        || content_type.as_deref() == Some("application/x-zip-compressed")
        || name.ends_with(".zip")
}

fn flavor_pattern(flavor: GameFlavor) -> Option<Regex> {
    let pattern = match flavor {
        GameFlavor::Retail => return None,
        GameFlavor::Vanilla => r"[-_](classic|vanilla)\.zip$",
        GameFlavor::Tbc => r"[-_](bc|bcc|tbc)\.zip$",
        GameFlavor::Wrath => r"[-_](wrath|wotlkc)\.zip$",
        GameFlavor::Cata => r"[-_]cata\.zip$",
        GameFlavor::Mists => r"[-_]mists\.zip$",
        GameFlavor::Forever => r"[-_](forever|camelot)\.zip$",
    };
    Some(Regex::new(&format!("(?i){pattern}")).expect("static flavor asset regex"))
}

fn all_flavor_patterns() -> Vec<Regex> {
    [
        GameFlavor::Vanilla,
        GameFlavor::Tbc,
        GameFlavor::Wrath,
        GameFlavor::Cata,
        GameFlavor::Mists,
        GameFlavor::Forever,
    ]
    .into_iter()
    .map(|flavor| flavor_pattern(flavor).expect("non-retail flavor pattern"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn repository_parsing_matches_flutter_tests() {
        assert_eq!(
            GitHubSource::parse_repo("Owner/Repo").as_deref(),
            Some("Owner/Repo")
        );
        assert_eq!(
            GitHubSource::parse_repo("https://github.com/Owner/Repo").as_deref(),
            Some("Owner/Repo")
        );
        assert_eq!(
            GitHubSource::parse_repo("https://github.com/Owner/Repo.git").as_deref(),
            Some("Owner/Repo")
        );
        assert_eq!(
            GitHubSource::parse_repo("github.com/Owner/Repo/releases/tag/v1").as_deref(),
            Some("Owner/Repo")
        );
        for input in [
            "https://ellesmereui.com/",
            "https://www.ellesmereui.com/download",
            "ellesmereui.com",
        ] {
            assert_eq!(
                GitHubSource::parse_repo(input).as_deref(),
                Some("EllesmereGaming/EllesmereUI")
            );
        }
        assert_eq!(GitHubSource::parse_repo("ellesmere"), None);
        assert_eq!(GitHubSource::parse_repo("details damage meter"), None);
    }

    #[test]
    fn installed_release_checks_version_and_x_flavor() {
        let toc = TocFile::parse(
            PathBuf::from("/AddOns/QuestieDB/QuestieDB.toc"),
            "## Version: 1.0.11\n## X-Flavor: Forever\n",
        );
        let releases = vec![
            AddonRelease {
                id: "1".to_string(),
                version: "v1.0.11".to_string(),
                ..Default::default()
            },
            AddonRelease {
                id: "2".to_string(),
                version: "v1.0.10".to_string(),
                ..Default::default()
            },
        ];
        assert_eq!(
            GitHubSource::installed_release(&toc, &releases, GameFlavor::Forever)
                .unwrap()
                .id,
            "1"
        );
        let other = TocFile::parse(
            PathBuf::from("/AddOns/QuestieDB/QuestieDB.toc"),
            "## Version: 1.0.11\n## X-Flavor: Cata\n",
        );
        assert!(GitHubSource::installed_release(&other, &releases, GameFlavor::Forever).is_none());
    }
}
