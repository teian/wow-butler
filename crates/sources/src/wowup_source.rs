//! WowUp Hub provider — ported from `lib/sources/wowup_source.dart`.

use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use url::Url;
use wow_butler_core::models::{
    AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};

use crate::addon_source::{AddonMatch, AddonSource, SourceError, SourceResult};
use crate::api_client::{ApiClient, JsonRead, dart_string, plain_text};
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://hub.wowup.io";
const WEBSITE: &str = "https://wowup.io";

#[derive(Clone, Debug)]
pub struct WowUpSource {
    api: ApiClient,
    base: String,
}

impl WowUpSource {
    pub fn new(api: ApiClient) -> Self {
        Self {
            api,
            base: BASE.to_string(),
        }
    }

    pub fn with_base_url(api: ApiClient, base: Url) -> Self {
        Self {
            api,
            base: base.as_str().trim_end_matches('/').to_string(),
        }
    }

    pub const fn game_type(flavor: GameFlavor) -> &'static str {
        match flavor {
            GameFlavor::Retail => "retail",
            GameFlavor::Vanilla => "classic",
            GameFlavor::Tbc => "burningCrusade",
            GameFlavor::Wrath => "wotlk",
            GameFlavor::Cata => "cata",
            GameFlavor::Mists => "mists",
            GameFlavor::Forever => "forever",
        }
    }

    fn base_uri(&self) -> Url {
        Url::parse(&self.base).expect("constructor validates the WowUp base URL")
    }

    fn endpoint(&self, path: &str) -> SourceResult<Url> {
        Ok(Url::parse(&format!("{}{}", self.base, path))?)
    }

    async fn get(&self, uri: &Url) -> SourceResult<Value> {
        Ok(self.api.get_json(uri, None).await?)
    }

    async fn post(&self, uri: &Url, body: &Value) -> SourceResult<Value> {
        Ok(self.api.post_json(uri, body, None).await?)
    }

    fn to_remote(addon: &Map<String, Value>, flavor: GameFlavor) -> RemoteAddon {
        let game_type = Self::game_type(flavor);
        let mut release_maps: Vec<&Map<String, Value>> = addon.objs("releases");
        release_maps.extend(addon.obj("current_release"));
        let description = addon.str("description");
        let id = dart_string(addon.get("id"));
        let mut seen = HashSet::new();
        let mut releases = Vec::new();
        for release in release_maps
            .into_iter()
            .filter(|release| targets(Some(release), game_type))
        {
            if !seen.insert(dart_string(release.get("id"))) {
                continue;
            }
            if let Some(release) = to_release(release) {
                releases.push(release);
            }
        }
        RemoteAddon {
            source: AddonSourceId::WowUp,
            external_id: id.clone(),
            name: addon
                .str("repository_name")
                .or_else(|| addon.str("repository"))
                .unwrap_or_else(|| "?".to_string()),
            summary: description.map(|description| plain_text(&description, 300)),
            author: addon.str("owner_name"),
            thumbnail_url: addon
                .str("image_url")
                .or_else(|| addon.str("owner_image_url")),
            website_url: Some(
                addon
                    .str("homepage")
                    .unwrap_or_else(|| format!("{WEBSITE}/addons/{id}")),
            ),
            download_count: addon
                .integer("total_download_count")
                .and_then(|value| u64::try_from(value).ok()),
            releases,
            downloads_allowed: true,
            ..Default::default()
        }
    }
}

#[async_trait]
impl AddonSource for WowUpSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::WowUp
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut uri = self.endpoint(&format!("/addons/featured/{}", Self::game_type(flavor)))?;
        uri.query_pairs_mut()
            .append_pair("count", "60")
            .append_pair("recent", "30");
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        let mut seen = HashSet::new();
        Ok(root
            .objs("addons")
            .into_iter()
            .chain(root.objs("recent"))
            .filter(|addon| seen.insert(dart_string(addon.get("id"))))
            .map(|addon| Self::to_remote(addon, flavor))
            .collect())
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut uri = self.endpoint(&format!("/addons/search/{}", Self::game_type(flavor)))?;
        uri.query_pairs_mut()
            .append_pair("query", query)
            .append_pair("limit", "50");
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .objs("addons")
            .into_iter()
            .map(|addon| Self::to_remote(addon, flavor))
            .collect())
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        let uri = self.endpoint(&format!("/addons/{external_id}"))?;
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .obj("addon")
            .map(|addon| Self::to_remote(addon, flavor)))
    }

    async fn get_many(&self, ids: &[String], flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let addon_ids = ids
            .iter()
            .map(|id| {
                id.parse::<i64>().map_err(|_| {
                    SourceError::invalid_response(&self.base_uri(), "invalid numeric addon ID")
                })
            })
            .collect::<SourceResult<Vec<_>>>()?;
        let uri = self.endpoint(&format!("/addons/batch/{}", Self::game_type(flavor)))?;
        let json = self.post(&uri, &json!({"addonIds": addon_ids})).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .objs("addons")
            .into_iter()
            .map(|addon| Self::to_remote(addon, flavor))
            .collect())
    }

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        let candidates: Vec<&AddonFolder> = folders
            .iter()
            .filter(|folder| folder.has_toc() && folder.fingerprint.is_some())
            .collect();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut seen_hashes = HashSet::new();
        let hashes: Vec<String> = candidates
            .iter()
            .map(|folder| {
                folder
                    .fingerprint
                    .as_ref()
                    .expect("filtered fingerprint")
                    .md5
                    .clone()
            })
            .filter(|hash| seen_hashes.insert(hash.clone()))
            .collect();
        let uri = self.endpoint("/addons/fingerprint")?;
        let json = self.post(&uri, &json!({"fingerprints": hashes})).await?;
        let root = root_object(&json, &uri)?;
        let game_type = Self::game_type(flavor);
        let hash_set: HashSet<String> = hashes.into_iter().collect();
        let on_disk: std::collections::HashMap<String, String> = folders
            .iter()
            .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
            .collect();

        let mut exact = root.objs("exactMatches");
        exact.sort_by(|a, b| {
            targets(b.obj("matched_release"), game_type)
                .cmp(&targets(a.obj("matched_release"), game_type))
        });
        let mut matches: Vec<AddonMatch> = Vec::new();
        let mut seen = HashSet::new();
        for addon in exact {
            let Some(release) = addon.obj("matched_release") else {
                continue;
            };
            let addon_folders = release.objs("addonFolders");
            if !addon_folders.iter().any(|folder| {
                folder
                    .get("fingerprint")
                    .and_then(Value::as_str)
                    .is_some_and(|hash| hash_set.contains(hash))
            }) {
                continue;
            }
            let remote = Self::to_remote(addon, flavor);
            if !seen.insert(remote.external_id.clone()) {
                continue;
            }
            let matched_folders = addon_folders
                .iter()
                .filter_map(|folder| {
                    let name = folder
                        .get("folder_name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_lowercase();
                    on_disk.get(&name).cloned()
                })
                .collect();
            matches.push(AddonMatch {
                addon: remote,
                folders: matched_folders,
                installed_release: to_release(release),
            });
        }
        Ok(matches)
    }

    async fn details(
        &self,
        addon: &RemoteAddon,
        _flavor: GameFlavor,
    ) -> SourceResult<AddonDetails> {
        let uri = self.endpoint(&format!("/addons/{}", addon.external_id))?;
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        let empty = Map::new();
        let addon = root.obj("addon").unwrap_or(&empty);
        let mut releases = addon.objs("releases");
        releases.extend(addon.obj("current_release"));
        let types: HashSet<String> = releases
            .iter()
            .flat_map(|release| release.objs("game_versions"))
            .filter_map(|version| version.get("game_type"))
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let screenshots = releases
            .first()
            .map(|release| {
                release
                    .objs("previews")
                    .into_iter()
                    .filter(|preview| {
                        preview.get("preview_type").and_then(Value::as_str) != Some("video")
                    })
                    .filter_map(|preview| preview.str("url"))
                    .collect()
            })
            .unwrap_or_default();
        let category = addon
            .get("topics")
            .and_then(Value::as_array)
            .and_then(|topics| topics.iter().find_map(Value::as_str))
            .map(str::to_string);
        let flavors = GameFlavor::VALUES
            .iter()
            .copied()
            .filter(|flavor| types.contains(Self::game_type(*flavor)))
            .collect();
        Ok(details_from_description(DescriptionInput {
            html: addon.str("description").as_deref(),
            screenshots,
            category,
            flavors: Some(flavors),
            ..Default::default()
        }))
    }
}

fn root_object<'a>(value: &'a Value, uri: &Url) -> SourceResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| SourceError::invalid_response(uri, "expected a JSON object"))
}

fn targets(release: Option<&Map<String, Value>>, game_type: &str) -> bool {
    release.is_some_and(|release| {
        release
            .objs("game_versions")
            .iter()
            .any(|version| version.get("game_type").and_then(Value::as_str) == Some(game_type))
    })
}

fn to_release(release: &Map<String, Value>) -> Option<AddonRelease> {
    let download_url = release.str("download_url")?;
    Some(AddonRelease {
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
        notes: release.str("body"),
        interfaces: release
            .objs("game_versions")
            .iter()
            .filter_map(|version| dart_string(version.get("interface")).parse::<u32>().ok())
            .collect(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flavor_mapping_matches_wowup() {
        assert_eq!(WowUpSource::game_type(GameFlavor::Retail), "retail");
        assert_eq!(WowUpSource::game_type(GameFlavor::Vanilla), "classic");
        assert_eq!(WowUpSource::game_type(GameFlavor::Tbc), "burningCrusade");
        assert_eq!(WowUpSource::game_type(GameFlavor::Wrath), "wotlk");
        assert_eq!(WowUpSource::game_type(GameFlavor::Cata), "cata");
        assert_eq!(WowUpSource::game_type(GameFlavor::Mists), "mists");
        assert_eq!(WowUpSource::game_type(GameFlavor::Forever), "forever");
    }

    #[test]
    fn releases_without_download_url_are_dropped() {
        let release = json!({"id": 1, "tag_name": "1.0", "game_versions": []});
        assert!(to_release(release.as_object().unwrap()).is_none());
        let release = json!({
            "id": 1,
            "tag_name": "1.0",
            "download_url": "https://cdn.example.invalid/a.zip",
            "prerelease": true,
            "game_versions": [{"interface": 110200}]
        });
        let release = to_release(release.as_object().unwrap()).unwrap();
        assert_eq!(release.channel, ReleaseChannel::Beta);
        assert_eq!(release.interfaces, [110200]);
    }
}
