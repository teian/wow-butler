//! Wago Addons provider — ported from `lib/sources/wago_source.dart`.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::{Map, Value, json};
use url::Url;
use wow_butler_core::models::{
    AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};
use wow_butler_core::strings::availability;

use crate::addon_source::{AddonMatch, AddonSource, DownloadRequest, SourceError, SourceResult};
use crate::api_client::{ApiClient, JsonRead, dart_string};
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://addons.wago.io/api/external";
const PATCH_KEYS: [(&str, GameFlavor); 7] = [
    ("retail", GameFlavor::Retail),
    ("classic", GameFlavor::Vanilla),
    ("bc", GameFlavor::Tbc),
    ("wotlk", GameFlavor::Wrath),
    ("cata", GameFlavor::Cata),
    ("mop", GameFlavor::Mists),
    ("forever", GameFlavor::Forever),
];

#[derive(Clone, Debug)]
pub struct WagoSource {
    api: ApiClient,
    api_key: Option<String>,
    base: String,
}

impl WagoSource {
    pub fn new(api: ApiClient, api_key: Option<String>) -> Self {
        Self {
            api,
            api_key,
            base: BASE.to_string(),
        }
    }

    pub fn with_base_url(api: ApiClient, api_key: Option<String>, base: Url) -> Self {
        Self {
            api,
            api_key,
            base: base.as_str().trim_end_matches('/').to_string(),
        }
    }

    pub const fn game_version(flavor: GameFlavor) -> &'static str {
        match flavor {
            GameFlavor::Retail => "retail",
            GameFlavor::Vanilla => "classic",
            GameFlavor::Tbc => "bc",
            GameFlavor::Wrath => "wotlk",
            GameFlavor::Cata => "cata",
            GameFlavor::Mists => "mop",
            GameFlavor::Forever => "forever",
        }
    }

    fn base_uri(&self) -> Url {
        Url::parse(&self.base).expect("constructor validates the Wago base URL")
    }

    fn endpoint(&self, path: &str) -> SourceResult<Url> {
        Ok(Url::parse(&format!("{}{}", self.base, path))?)
    }

    fn headers(&self) -> SourceResult<HeaderMap> {
        let mut headers = HeaderMap::new();
        let value = format!("Bearer {}", self.api_key.as_deref().unwrap_or("null"));
        let value = HeaderValue::from_str(&value).map_err(|_| {
            SourceError::invalid_response(&self.base_uri(), "invalid Authorization header")
        })?;
        headers.insert(AUTHORIZATION, value);
        Ok(headers)
    }

    async fn get(&self, uri: &Url) -> SourceResult<Value> {
        Ok(self.api.get_json(uri, Some(&self.headers()?)).await?)
    }

    async fn post(&self, uri: &Url, body: &Value) -> SourceResult<Value> {
        Ok(self
            .api
            .post_json(uri, body, Some(&self.headers()?))
            .await?)
    }

    fn from_search_item(addon: &Map<String, Value>) -> RemoteAddon {
        RemoteAddon {
            source: AddonSourceId::Wago,
            external_id: addon.str("id").unwrap_or_default(),
            name: addon
                .str("display_name")
                .or_else(|| addon.str("name"))
                .unwrap_or_else(|| "?".to_string()),
            summary: addon.str("summary"),
            author: authors(addon.get("authors")),
            thumbnail_url: addon
                .str("thumbnail_image")
                .or_else(|| addon.str("thumbnail")),
            website_url: addon.str("website_url"),
            download_count: addon
                .integer("download_count")
                .and_then(|value| u64::try_from(value).ok()),
            releases: releases(addon.obj("releases")),
            downloads_allowed: true,
            ..Default::default()
        }
    }

    fn from_scan_addon(addon: &Map<String, Value>, fallback_id: Option<&str>) -> RemoteAddon {
        RemoteAddon {
            source: AddonSourceId::Wago,
            external_id: addon
                .str("id")
                .or_else(|| fallback_id.map(str::to_string))
                .unwrap_or_default(),
            name: addon
                .str("display_name")
                .or_else(|| addon.str("name"))
                .unwrap_or_else(|| "?".to_string()),
            summary: addon.str("summary"),
            author: authors(addon.get("authors")),
            thumbnail_url: addon
                .str("thumbnail")
                .or_else(|| addon.str("thumbnail_image")),
            website_url: addon.str("website_url"),
            releases: releases(
                addon
                    .obj("recent_releases")
                    .or_else(|| addon.obj("recent_release")),
            ),
            downloads_allowed: true,
            ..Default::default()
        }
    }
}

#[async_trait]
impl AddonSource for WagoSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::Wago
    }

    fn unavailable_reason(&self) -> Option<String> {
        let too_short = self
            .api_key
            .as_deref()
            .map(|key| key.encode_utf16().count() < 20)
            .unwrap_or(true);
        too_short.then(|| availability::WAGO_MISSING_KEY.to_string())
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut uri = self.endpoint("/addons/popular")?;
        uri.query_pairs_mut()
            .append_pair("game_version", Self::game_version(flavor));
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .objs("data")
            .into_iter()
            .map(Self::from_search_item)
            .collect())
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut uri = self.endpoint("/addons/_search")?;
        uri.query_pairs_mut()
            .append_pair("query", query)
            .append_pair("game_version", Self::game_version(flavor))
            .append_pair("stability", "alpha");
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .objs("data")
            .into_iter()
            .map(Self::from_search_item)
            .collect())
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        let ids = [external_id.to_string()];
        Ok(self.get_many(&ids, flavor).await?.into_iter().next())
    }

    async fn get_many(&self, ids: &[String], flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let uri = self.endpoint("/addons/_recents")?;
        let json = self
            .post(
                &uri,
                &json!({
                    "game_version": Self::game_version(flavor),
                    "addons": ids,
                }),
            )
            .await?;
        let root = root_object(&json, &uri)?;
        let empty = Map::new();
        let addons = root.obj("addons").unwrap_or(&empty);
        Ok(addons
            .iter()
            .filter_map(|(fallback_id, value)| {
                value
                    .as_object()
                    .map(|addon| Self::from_scan_addon(addon, Some(fallback_id)))
            })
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

        let request_addons: Vec<Value> = candidates
            .iter()
            .map(|folder| {
                let fingerprint = folder.fingerprint.as_ref().expect("filtered fingerprint");
                let mut addon = json!({
                    "name": folder.name,
                    "hash": fingerprint.md5,
                });
                if let Some(wago_id) = folder.toc.as_ref().and_then(|toc| toc.wago_id()) {
                    addon["wago"] = Value::String(wago_id);
                }
                addon
            })
            .collect();
        let uri = self.endpoint("/addons/_match")?;
        let json = self
            .post(
                &uri,
                &json!({
                    "game_version": Self::game_version(flavor),
                    "addons": request_addons,
                }),
            )
            .await?;
        let root = root_object(&json, &uri)?;

        let hashes: HashSet<String> = candidates
            .iter()
            .map(|folder| {
                folder
                    .fingerprint
                    .as_ref()
                    .expect("filtered fingerprint")
                    .md5
                    .clone()
            })
            .collect();
        let wago_id_by_folder: HashMap<String, String> = candidates
            .iter()
            .filter_map(|folder| {
                let toc = folder.toc.as_ref()?;
                Some((folder.name.to_lowercase(), toc.wago_id()?))
            })
            .collect();
        let on_disk: HashMap<String, String> = folders
            .iter()
            .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
            .collect();
        let mut matches = Vec::new();
        let mut seen = HashSet::new();

        for scan in root.objs("addons") {
            let modules = scan.obj("modules").cloned().unwrap_or_default();
            let remote = Self::from_scan_addon(scan, None);
            let hash_match = modules.values().filter_map(Value::as_object).any(|module| {
                module
                    .get("hash")
                    .and_then(Value::as_str)
                    .is_some_and(|hash| hashes.contains(hash))
            });
            let id_match = modules.keys().any(|name| {
                wago_id_by_folder
                    .get(&name.to_lowercase())
                    .is_some_and(|id| id == &remote.external_id)
            });
            if !(hash_match || id_match) || !seen.insert(remote.external_id.clone()) {
                continue;
            }

            let installed_release = scan.obj("matched_release").map(|installed| {
                let channel = channel_of(installed, ReleaseChannel::Stable);
                release(installed, channel)
            });
            let matched_folders = modules
                .iter()
                .filter(|(_, module)| {
                    module
                        .as_object()
                        .and_then(|module| module.get("hash"))
                        .is_some_and(Value::is_string)
                })
                .filter_map(|(name, _)| on_disk.get(&name.to_lowercase()).cloned())
                .collect();
            matches.push(AddonMatch {
                addon: remote,
                folders: matched_folders,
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
        let uri = self.endpoint(&format!("/addons/{}", addon.external_id))?;
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        let empty = Map::new();
        let addon = root.obj("data").unwrap_or(root);
        let releases_map = addon
            .obj("recent_releases")
            .or_else(|| addon.obj("recent_release"))
            .unwrap_or(&empty);
        let releases: Vec<&Map<String, Value>> =
            releases_map.values().filter_map(Value::as_object).collect();
        let mut flavors = Vec::new();
        let mut seen = HashSet::new();
        for release in releases {
            for (patch, flavor) in PATCH_KEYS {
                let key = format!("supported_{patch}_patch");
                if release.get(&key).is_some_and(|value| !value.is_null()) && seen.insert(flavor) {
                    flavors.push(flavor);
                }
            }
        }

        let screenshots = addon
            .get("gallery")
            .and_then(Value::as_array)
            .map(|gallery| {
                gallery
                    .iter()
                    .filter_map(|image| match image {
                        Value::String(url) => Some(url.clone()),
                        Value::Object(image) => ["url", "image", "src"]
                            .iter()
                            .find_map(|key| image.get(*key))
                            .filter(|value| !value.is_null())
                            .map(|value| dart_string(Some(value))),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(details_from_description(DescriptionInput {
            markdown: addon
                .str("description")
                .or_else(|| addon.str("summary"))
                .as_deref(),
            screenshots,
            flavors: (!flavors.is_empty()).then_some(flavors),
            ..Default::default()
        }))
    }

    fn download_request(&self, release: &AddonRelease) -> SourceResult<DownloadRequest> {
        let mut uri = Url::parse(&release.download_url)?;
        let query: Vec<(String, String)> = uri
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        uri.set_query(None);
        {
            let mut pairs = uri.query_pairs_mut();
            for (key, value) in query {
                if key != "token" {
                    pairs.append_pair(&key, &value);
                }
            }
            pairs.append_pair("token", self.api_key.as_deref().unwrap_or(""));
        }
        Ok(DownloadRequest::new(uri))
    }
}

fn root_object<'a>(value: &'a Value, uri: &Url) -> SourceResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| SourceError::invalid_response(uri, "expected a JSON object"))
}

fn releases(by_stability: Option<&Map<String, Value>>) -> Vec<AddonRelease> {
    let Some(by_stability) = by_stability else {
        return Vec::new();
    };
    ReleaseChannel::VALUES
        .iter()
        .copied()
        .filter_map(|channel| {
            by_stability
                .obj(channel.name())
                .map(|release_map| release(release_map, channel))
        })
        .collect()
}

fn release(release: &Map<String, Value>, channel: ReleaseChannel) -> AddonRelease {
    AddonRelease {
        id: release
            .str("label")
            .or_else(|| release.str("id"))
            .unwrap_or_default(),
        version: release.str("label").unwrap_or_else(|| "?".to_string()),
        channel,
        download_url: release
            .str("download_link")
            .or_else(|| release.str("link"))
            .unwrap_or_default(),
        released_at: release.date("created_at"),
        notes: release.str("changelog"),
        ..Default::default()
    }
}

fn channel_of(release: &Map<String, Value>, fallback: ReleaseChannel) -> ReleaseChannel {
    release
        .str("stability")
        .as_deref()
        .and_then(ReleaseChannel::try_parse)
        .unwrap_or(fallback)
}

fn authors(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(authors) => Some(authors.clone()),
        Value::Array(authors) if !authors.is_empty() => Some(
            authors
                .iter()
                .map(|author| match author {
                    Value::Object(author) => author
                        .get("name")
                        .filter(|name| !name.is_null())
                        .map(|name| dart_string(Some(name)))
                        .unwrap_or_default(),
                    _ => dart_string(Some(author)),
                })
                .filter(|author| !author.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_uses_twenty_utf16_code_units() {
        let api = ApiClient::new();
        assert!(
            WagoSource::new(api.clone(), None)
                .unavailable_reason()
                .is_some()
        );
        assert!(
            WagoSource::new(api.clone(), Some("k".repeat(19)))
                .unavailable_reason()
                .is_some()
        );
        assert!(
            WagoSource::new(api, Some("k".repeat(20)))
                .unavailable_reason()
                .is_none()
        );
    }

    #[test]
    fn flavor_mapping_matches_wago() {
        assert_eq!(WagoSource::game_version(GameFlavor::Retail), "retail");
        assert_eq!(WagoSource::game_version(GameFlavor::Vanilla), "classic");
        assert_eq!(WagoSource::game_version(GameFlavor::Tbc), "bc");
        assert_eq!(WagoSource::game_version(GameFlavor::Wrath), "wotlk");
        assert_eq!(WagoSource::game_version(GameFlavor::Cata), "cata");
        assert_eq!(WagoSource::game_version(GameFlavor::Mists), "mop");
        assert_eq!(WagoSource::game_version(GameFlavor::Forever), "forever");
    }

    #[test]
    fn author_shapes_and_empty_lists_match_dart() {
        assert_eq!(authors(Some(&json!("Author"))).as_deref(), Some("Author"));
        assert_eq!(authors(Some(&json!([]))), None);
        assert_eq!(
            authors(Some(&json!([{"name": "A"}, "B", {"name": ""}]))).as_deref(),
            Some("A, B")
        );
        assert_eq!(authors(Some(&json!([{}]))).as_deref(), Some(""));
    }

    #[test]
    fn download_request_replaces_token_and_preserves_other_query() {
        let source = WagoSource::new(ApiClient::new(), Some("secret".to_string()));
        let request = source
            .download_request(&AddonRelease {
                download_url: "https://cdn.example.invalid/a.zip?foo=bar&token=old".to_string(),
                ..Default::default()
            })
            .unwrap();
        let query: HashMap<String, String> = request
            .uri
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        assert_eq!(query.get("foo").map(String::as_str), Some("bar"));
        assert_eq!(query.get("token").map(String::as_str), Some("secret"));
        assert!(request.headers.is_empty());
    }
}
