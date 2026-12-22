//! TukUI provider — ported from `lib/sources/tukui_source.dart`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use serde_json::{Map, Value};
use url::Url;
use wow_butler_core::models::{
    AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};

use crate::addon_source::{AddonMatch, AddonSource, SourceError, SourceResult};
use crate::api_client::{
    ApiClient, JsonRead, USER_AGENT as APP_USER_AGENT, dart_string, normalize_date,
};
use crate::cache::TimedCache;
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://api.tukui.org/v1";
const CACHE_TTL: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug)]
pub struct TukuiSource {
    api: ApiClient,
    base: String,
    cache: TimedCache,
}

impl TukuiSource {
    pub fn new(api: ApiClient) -> Self {
        Self::with_base_url_and_ttl(api, Url::parse(BASE).expect("static TukUI URL"), CACHE_TTL)
    }

    pub fn with_base_url(api: ApiClient, base: Url) -> Self {
        Self::with_base_url_and_ttl(api, base, CACHE_TTL)
    }

    pub fn with_base_url_and_ttl(api: ApiClient, base: Url, ttl: Duration) -> Self {
        Self {
            api,
            base: base.as_str().trim_end_matches('/').to_string(),
            cache: TimedCache::new(ttl),
        }
    }

    fn endpoint(&self, path: &str) -> SourceResult<Url> {
        Ok(Url::parse(&format!("{}{}", self.base, path))?)
    }

    async fn all(&self) -> SourceResult<Arc<Vec<Map<String, Value>>>> {
        let uri = self.endpoint("/addons")?;
        self.cache
            .get_or_fetch(async {
                let json = self.api.get_json(&uri, None).await?;
                let values = json
                    .as_array()
                    .ok_or_else(|| SourceError::invalid_response(&uri, "expected a JSON array"))?;
                Ok(values
                    .iter()
                    .filter_map(Value::as_object)
                    .cloned()
                    .collect())
            })
            .await
    }

    /// The patch this addon supports for `flavor`, if any.
    pub fn patch_for(addon: &Map<String, Value>, flavor: GameFlavor) -> Option<String> {
        let patches: Vec<String> = addon
            .get("patch")
            .and_then(Value::as_array)
            .map(|patches| {
                patches
                    .iter()
                    .map(|patch| dart_string(Some(patch)))
                    .collect()
            })
            .unwrap_or_default();
        let prefix = match flavor {
            GameFlavor::Vanilla => Some("1."),
            GameFlavor::Tbc => Some("2."),
            GameFlavor::Wrath => Some("3."),
            GameFlavor::Cata => Some("4."),
            GameFlavor::Mists => Some("5."),
            GameFlavor::Forever => Some("1.6"),
            GameFlavor::Retail => None,
        };
        if let Some(prefix) = prefix {
            return patches.into_iter().find(|patch| patch.starts_with(prefix));
        }
        patches.into_iter().find(|patch| {
            patch
                .split('.')
                .next()
                .and_then(|major| major.parse::<i64>().ok())
                .unwrap_or(0)
                >= 6
        })
    }

    fn to_remote(addon: &Map<String, Value>) -> RemoteAddon {
        let version = addon.str("version").unwrap_or_else(|| "?".to_string());
        let updated = normalize_date(&format!(
            "{}T00:00:00Z",
            dart_string(addon.get("last_update"))
        ));
        let releases = addon
            .str("url")
            .map(|url| {
                vec![AddonRelease {
                    id: version.clone(),
                    version: version.clone(),
                    channel: ReleaseChannel::Stable,
                    download_url: url,
                    released_at: updated.clone(),
                    changelog_url: addon.str("changelog_url"),
                    ..Default::default()
                }]
            })
            .unwrap_or_default();
        RemoteAddon {
            source: AddonSourceId::TukUi,
            external_id: dart_string(addon.get("id")),
            name: addon.str("name").unwrap_or_else(|| "?".to_string()),
            summary: addon.str("small_desc"),
            author: addon.str("author"),
            thumbnail_url: addon
                .str("logo_square_url")
                .or_else(|| addon.str("screenshot_url")),
            website_url: addon.str("web_url"),
            updated_at: updated,
            releases,
            downloads_allowed: true,
            ..Default::default()
        }
    }
}

#[async_trait]
impl AddonSource for TukuiSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::TukUi
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(self
            .all()
            .await?
            .iter()
            .filter(|addon| Self::patch_for(addon, flavor).is_some())
            .map(Self::to_remote)
            .collect())
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let query = query.to_lowercase();
        Ok(self
            .all()
            .await?
            .iter()
            .filter(|addon| {
                Self::patch_for(addon, flavor).is_some()
                    && format!(
                        "{} {} {}",
                        dart_string(addon.get("name")),
                        dart_string(addon.get("slug")),
                        dart_string(addon.get("small_desc"))
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .map(Self::to_remote)
            .collect())
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        _flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        Ok(self
            .all()
            .await?
            .iter()
            .find(|addon| {
                dart_string(addon.get("id")) == external_id
                    || addon.get("slug").and_then(Value::as_str) == Some(external_id)
            })
            .map(Self::to_remote))
    }

    async fn get_many(
        &self,
        ids: &[String],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<RemoteAddon>> {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        Ok(self
            .all()
            .await?
            .iter()
            .filter(|addon| wanted.contains(dart_string(addon.get("id")).as_str()))
            .map(Self::to_remote)
            .collect())
    }

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        let all = self.all().await?;
        let on_disk: HashMap<String, String> = folders
            .iter()
            .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
            .collect();
        let mut matches = Vec::new();

        for addon in all.iter() {
            let directories: Vec<String> = addon
                .get("directories")
                .and_then(Value::as_array)
                .map(|directories| {
                    directories
                        .iter()
                        .map(|directory| dart_string(Some(directory)))
                        .collect()
                })
                .unwrap_or_default();
            let primary = directories.first().map(|name| name.to_lowercase());
            let folder = folders.iter().find(|folder| {
                let Some(toc) = folder.toc.as_ref() else {
                    return false;
                };
                if let Some(project_id) = toc.tukui_project_id() {
                    return project_id == dart_string(addon.get("id"));
                }
                Some(folder.name.to_lowercase()) == primary
            });
            let Some(folder) = folder else {
                continue;
            };
            let toc = folder.toc.as_ref().expect("matched folder has a TOC");
            let mut owned = Vec::new();
            let mut seen = HashSet::new();
            for name in std::iter::once(folder.name.clone()).chain(
                directories
                    .iter()
                    .cloned()
                    .chain(toc.tukui_project_folders())
                    .filter_map(|name| on_disk.get(&name.to_lowercase()).cloned()),
            ) {
                if seen.insert(name.clone()) {
                    owned.push(name);
                }
            }
            let version = toc.version().map(|version| strip_v(&version));
            let installed_release = version.map(|version| AddonRelease {
                id: version.clone(),
                version,
                channel: ReleaseChannel::Stable,
                download_url: String::new(),
                ..Default::default()
            });
            matches.push(AddonMatch {
                addon: Self::to_remote(addon),
                folders: owned,
                installed_release,
            });
        }
        Ok(matches)
    }

    async fn details(
        &self,
        addon: &RemoteAddon,
        _flavor: GameFlavor,
    ) -> SourceResult<AddonDetails> {
        let all = self.all().await?;
        let Some(listed) = all
            .iter()
            .find(|listed| dart_string(listed.get("id")) == addon.external_id)
        else {
            return Ok(AddonDetails {
                paragraphs: addon.summary.iter().cloned().collect(),
                ..Default::default()
            });
        };
        let mut screenshots: Vec<String> = listed
            .get("gallery_url")
            .and_then(Value::as_array)
            .map(|gallery| {
                gallery
                    .iter()
                    .map(|image| dart_string(Some(image)))
                    .collect()
            })
            .unwrap_or_default();
        screenshots.extend(listed.str("screenshot_url"));
        let flavors = GameFlavor::VALUES
            .iter()
            .copied()
            .filter(|flavor| Self::patch_for(listed, *flavor).is_some())
            .collect();
        Ok(details_from_description(DescriptionInput {
            markdown: listed
                .str("desc")
                .or_else(|| listed.str("small_desc"))
                .as_deref(),
            screenshots,
            category: Some("Interface".to_string()),
            flavors: Some(flavors),
            ..Default::default()
        }))
    }

    async fn changelog(
        &self,
        _external_id: &str,
        release: &AddonRelease,
    ) -> SourceResult<Option<String>> {
        let Some(url) = &release.changelog_url else {
            return Ok(None);
        };
        let uri = Url::parse(url)?;
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(APP_USER_AGENT));
        let (status, body) = self.api.get_text_raw(&uri, &headers).await?;
        Ok((status == 200).then_some(body))
    }
}

fn strip_v(version: &str) -> String {
    version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_compatibility_preserves_prefix_quirks() {
        let addon = json!({"patch": ["1.15.2", "1.60.1", "5.5.4", "11.0.2"]});
        let addon = addon.as_object().unwrap();
        assert_eq!(
            TukuiSource::patch_for(addon, GameFlavor::Vanilla).as_deref(),
            Some("1.15.2")
        );
        assert_eq!(
            TukuiSource::patch_for(addon, GameFlavor::Forever).as_deref(),
            Some("1.60.1")
        );
        assert_eq!(
            TukuiSource::patch_for(addon, GameFlavor::Mists).as_deref(),
            Some("5.5.4")
        );
        assert_eq!(
            TukuiSource::patch_for(addon, GameFlavor::Retail).as_deref(),
            Some("11.0.2")
        );

        let forever_only = json!({"patch": ["1.60.1"]});
        assert_eq!(
            TukuiSource::patch_for(forever_only.as_object().unwrap(), GameFlavor::Vanilla)
                .as_deref(),
            Some("1.60.1")
        );
    }
}
