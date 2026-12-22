//! CurseForge Core API provider — ported from
//! `lib/sources/curseforge_source.dart`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use async_trait::async_trait;
use regex::Regex;
use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde_json::{Map, Value, json};
use url::Url;
use wow_butler_core::models::{
    AddonCategory, AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor,
    ReleaseChannel, RemoteAddon,
};
use wow_butler_core::strings::availability;
use wow_butler_core::util::{is_known_external_addon, version_label};

use crate::addon_source::{AddonMatch, AddonSource, DownloadRequest, SourceError, SourceResult};
use crate::api_client::{ApiClient, JsonRead, dart_string, html_to_text};
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://api.curseforge.com";
const GAME_ID: u32 = 1;
const MAX_NAME_SEARCHES: usize = 25;
const API_KEY_HEADER: HeaderName = HeaderName::from_static("x-api-key");

#[derive(Clone, Debug)]
pub struct CurseForgeSource {
    api: ApiClient,
    api_key: Option<String>,
    base: String,
}

impl CurseForgeSource {
    /// Current desktop Chrome UA used for API requests and the first download
    /// attempt. Keep this in sync with the Flutter source.
    pub const BROWSER_USER_AGENT: &'static str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";
    pub const WOWUP_CF_VERSION: &'static str = "2.25.4";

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

    pub const fn game_version_type_id(flavor: GameFlavor) -> u32 {
        match flavor {
            GameFlavor::Retail => 517,
            GameFlavor::Vanilla => 67408,
            GameFlavor::Tbc => 73246,
            GameFlavor::Wrath => 73713,
            GameFlavor::Cata => 77522,
            GameFlavor::Mists => 79434,
            GameFlavor::Forever => 88568,
        }
    }

    pub fn browser_user_agent() -> &'static str {
        Self::BROWSER_USER_AGENT
    }

    /// WowUp-CF's fallback UA, including its intentional two spaces after
    /// `CF;`. The host-specific values are cached after the first call.
    pub fn wowup_cf_user_agent() -> &'static str {
        static USER_AGENT_VALUE: OnceLock<String> = OnceLock::new();
        USER_AGENT_VALUE
            .get_or_init(|| {
                format!(
                    "WowUp-Client/{} ({}; {}; {}; CF;  +https://wowup.io)",
                    Self::WOWUP_CF_VERSION,
                    os_type(),
                    os_release(),
                    os_arch()
                )
            })
            .as_str()
    }

    fn base_uri(&self) -> Url {
        Url::parse(&self.base).expect("constructor validates the CurseForge base URL")
    }

    fn endpoint(&self, path: &str) -> SourceResult<Url> {
        Ok(Url::parse(&format!("{}{}", self.base, path))?)
    }

    fn headers(&self) -> SourceResult<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(Self::BROWSER_USER_AGENT),
        );
        headers.insert(API_KEY_HEADER, self.api_key_header()?);
        Ok(headers)
    }

    fn api_key_header(&self) -> SourceResult<HeaderValue> {
        HeaderValue::from_str(self.api_key.as_deref().unwrap_or("")).map_err(|_| {
            SourceError::invalid_response(&self.base_uri(), "invalid CurseForge API key header")
        })
    }

    fn download_headers(&self, user_agent: &str) -> SourceResult<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(user_agent).map_err(|_| {
                SourceError::invalid_response(&self.base_uri(), "invalid download user agent")
            })?,
        );
        headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
        headers.insert(API_KEY_HEADER, self.api_key_header()?);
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

    fn to_remote(addon: &Map<String, Value>, flavor: GameFlavor) -> RemoteAddon {
        let type_id = Self::game_version_type_id(flavor);
        let files: Vec<&Map<String, Value>> = addon
            .objs("latestFiles")
            .into_iter()
            .filter(|file| file.get("exposeAsAlternative") != Some(&Value::Bool(true)))
            .filter(|file| is_compatible(file, type_id))
            .collect();
        let releases: Vec<AddonRelease> = files.into_iter().filter_map(to_release).collect();
        let downloads_allowed = if releases.is_empty() {
            addon.get("allowModDistribution") != Some(&Value::Bool(false))
        } else {
            releases
                .iter()
                .any(|release| !release.download_url.is_empty())
        };
        let authors = addon.objs("authors");
        RemoteAddon {
            source: AddonSourceId::CurseForge,
            external_id: dart_string(addon.get("id")),
            name: addon.str("name").unwrap_or_else(|| "?".to_string()),
            summary: addon.str("summary"),
            author: authors.first().and_then(|author| author.str("name")),
            thumbnail_url: addon.obj("logo").and_then(|logo| logo.str("thumbnailUrl")),
            website_url: addon.obj("links").and_then(|links| links.str("websiteUrl")),
            download_count: addon
                .integer("downloadCount")
                .and_then(|count| u64::try_from(count).ok()),
            updated_at: addon
                .date("dateReleased")
                .or_else(|| addon.date("dateModified")),
            releases,
            downloads_allowed,
        }
    }

    async fn match_by_toc_id(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
        matched: &[AddonMatch],
        matched_mods: &HashSet<i64>,
    ) -> SourceResult<Vec<AddonMatch>> {
        let claimed: HashSet<String> = matched
            .iter()
            .flat_map(|addon_match| addon_match.folders.iter())
            .map(|folder| folder.to_lowercase())
            .collect();
        // A Vec of groups preserves the first project-ID insertion order while
        // allowing later folders with the same ID to join the group.
        let mut by_project: Vec<(i64, Vec<&AddonFolder>)> = Vec::new();
        for folder in folders {
            if !folder.has_toc() || claimed.contains(&folder.name.to_lowercase()) {
                continue;
            }
            let Some(toc) = folder.toc.as_ref() else {
                continue;
            };
            let Some(raw_id) = toc.curse_project_id() else {
                continue;
            };
            let Ok(id) = raw_id.parse::<i64>() else {
                continue;
            };
            if matched_mods.contains(&id) {
                continue;
            }
            if let Some((_, group)) = by_project.iter_mut().find(|(project, _)| *project == id) {
                group.push(folder);
            } else {
                by_project.push((id, vec![folder]));
            }
        }
        if by_project.is_empty() {
            return Ok(Vec::new());
        }

        let uri = self.endpoint("/v1/mods")?;
        let ids: Vec<i64> = by_project.iter().map(|(id, _)| *id).collect();
        let json = self.post(&uri, &json!({"modIds": ids})).await?;
        let root = root_object(&json, &uri)?;
        let on_disk = on_disk_names(folders);
        let mut matches = Vec::new();
        for module in root.objs("data") {
            let Some(id) = module.integer("id") else {
                continue;
            };
            let Some((_, declaring)) = by_project.iter().find(|(project, _)| *project == id) else {
                continue;
            };
            matches.push(self.match_from_mod(module, declaring, &on_disk, flavor));
        }
        Ok(matches)
    }

    async fn match_by_name(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
        matched: &[AddonMatch],
    ) -> SourceResult<Vec<AddonMatch>> {
        let mut claimed: HashSet<String> = matched
            .iter()
            .flat_map(|addon_match| addon_match.folders.iter())
            .map(|folder| folder.to_lowercase())
            .collect();
        let mut claimed_mods: HashSet<String> = matched
            .iter()
            .map(|addon_match| addon_match.addon.external_id.clone())
            .collect();
        let candidates: Vec<&AddonFolder> = folders
            .iter()
            .filter(|folder| {
                let Some(toc) = folder.toc.as_ref() else {
                    return false;
                };
                folder.has_toc()
                    && !claimed.contains(&folder.name.to_lowercase())
                    && (known_slug(&folder.name).is_some()
                        || toc.author().is_some_and(|author| !author.is_empty()))
                    && !toc.is_load_on_demand()
                    && !is_known_external_addon(&folder.name)
            })
            .take(MAX_NAME_SEARCHES)
            .collect();
        let on_disk = on_disk_names(folders);
        let mut matches = Vec::new();

        for folder in candidates {
            if claimed.contains(&folder.name.to_lowercase()) {
                continue;
            }
            let Some(toc) = folder.toc.as_ref() else {
                continue;
            };
            let slug = known_slug(&folder.name);
            let Ok(mut uri) = self.endpoint("/v1/mods/search") else {
                continue;
            };
            {
                let mut query = uri.query_pairs_mut();
                query.append_pair("gameId", &GAME_ID.to_string());
                if let Some(slug) = slug {
                    query.append_pair("slug", slug);
                } else {
                    query.append_pair("searchFilter", &toc.title());
                }
                query
                    .append_pair(
                        "gameVersionTypeId",
                        &Self::game_version_type_id(flavor).to_string(),
                    )
                    .append_pair("pageSize", "20");
            }

            // A failed name search must not discard fingerprint/TOC matches or
            // prevent later folders from being tried.
            let Ok(json) = self.get(&uri).await else {
                continue;
            };
            let Ok(root) = root_object(&json, &uri) else {
                continue;
            };
            let author = toc.author().map(|author| author.to_lowercase());
            let mut selected = None;
            for module in root.objs("data") {
                if claimed_mods.contains(&dart_string(module.get("id"))) {
                    continue;
                }
                let accepted = if let Some(slug) = slug {
                    module.get("slug").and_then(Value::as_str) == Some(slug)
                } else {
                    let by_author = module.objs("authors").iter().any(|candidate| {
                        let name = candidate.str("name").unwrap_or_default().to_lowercase();
                        author.as_ref().is_some_and(|author| name == *author)
                    });
                    let ships_folder = module.objs("latestFiles").iter().any(|file| {
                        file.objs("modules").iter().any(|module_folder| {
                            module_folder.str("name").unwrap_or_default().to_lowercase()
                                == folder.name.to_lowercase()
                        })
                    });
                    by_author && ships_folder
                };
                if accepted {
                    selected = Some(module);
                    break;
                }
            }
            let Some(module) = selected else {
                continue;
            };
            let declaring = [folder];
            let addon_match = self.match_from_mod(module, &declaring, &on_disk, flavor);
            claimed.extend(
                addon_match
                    .folders
                    .iter()
                    .map(|folder| folder.to_lowercase()),
            );
            claimed_mods.insert(addon_match.addon.external_id.clone());
            matches.push(addon_match);
        }
        Ok(matches)
    }

    /// Match a raw mod to declaring folders and the newest compatible file's
    /// modules. The installed release is recognized from the declaring TOC.
    fn match_from_mod(
        &self,
        module: &Map<String, Value>,
        declaring: &[&AddonFolder],
        on_disk: &HashMap<String, String>,
        flavor: GameFlavor,
    ) -> AddonMatch {
        let type_id = Self::game_version_type_id(flavor);
        let mut files: Vec<&Map<String, Value>> = module
            .objs("latestFiles")
            .into_iter()
            .filter(|file| file.get("exposeAsAlternative") != Some(&Value::Bool(true)))
            .filter(|file| is_compatible(file, type_id))
            .collect();
        files.sort_by(|a, b| {
            b.integer("id")
                .unwrap_or(0)
                .cmp(&a.integer("id").unwrap_or(0))
        });

        let toc = declaring.first().and_then(|folder| folder.toc.as_ref());
        let toc_version = toc
            .filter(|toc| !toc.built_for_other_flavor(flavor))
            .and_then(|toc| toc.version())
            .map(|version| strip_leading_v(&version));
        let installed_file = files.iter().copied().find(|file| {
            let Some(toc_version) = toc_version.as_ref() else {
                return false;
            };
            let version = file.str("displayName").unwrap_or_default();
            strip_leading_v(&version_label(&version)) == *toc_version
        });

        let mut seen = HashSet::new();
        let mut matched_folders = Vec::new();
        for folder in declaring {
            if seen.insert(folder.name.clone()) {
                matched_folders.push(folder.name.clone());
            }
        }
        if let Some(file) = files.first() {
            for module_folder in file.objs("modules") {
                let name = module_folder
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_lowercase();
                if let Some(actual) = on_disk.get(&name)
                    && seen.insert(actual.clone())
                {
                    matched_folders.push(actual.clone());
                }
            }
        }

        AddonMatch {
            addon: Self::to_remote(module, flavor),
            folders: matched_folders,
            installed_release: installed_file.and_then(to_release),
        }
    }

    async fn resolve_download_url(
        &self,
        addon: &RemoteAddon,
        release: &AddonRelease,
    ) -> SourceResult<Url> {
        if self.api_key.as_deref().is_some_and(|key| !key.is_empty()) {
            let fresh: SourceResult<Url> = async {
                let uri = self.endpoint(&format!(
                    "/v1/mods/{}/files/{}/download-url",
                    addon.external_id, release.id
                ))?;
                let json = self.get(&uri).await?;
                let root = root_object(&json, &uri)?;
                let url = root
                    .str("data")
                    .filter(|url| !url.is_empty())
                    .ok_or_else(|| {
                        SourceError::invalid_response(&uri, "empty CurseForge download URL")
                    })?;
                Ok(Url::parse(&url)?)
            }
            .await;
            if let Ok(url) = fresh {
                return Ok(url);
            }
        }
        Ok(Url::parse(&release.download_url)?)
    }
}

#[async_trait]
impl AddonSource for CurseForgeSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::CurseForge
    }

    fn unavailable_reason(&self) -> Option<String> {
        let key = self.api_key.as_deref().unwrap_or("");
        if key.is_empty() {
            return Some(availability::CURSEFORGE_MISSING_KEY.to_string());
        }
        if author_token_regex().is_match(key) {
            return Some(availability::CURSEFORGE_AUTHOR_TOKEN.to_string());
        }
        None
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let uri = self.endpoint("/v1/mods/featured")?;
        let json = self
            .post(
                &uri,
                &json!({
                    "gameId": GAME_ID,
                    "gameVersionTypeId": Self::game_version_type_id(flavor),
                    "excludedModIds": [],
                }),
            )
            .await?;
        let root = root_object(&json, &uri)?;
        let empty = Map::new();
        let data = root.obj("data").unwrap_or(&empty);
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for module in data
            .objs("popular")
            .into_iter()
            .chain(data.objs("recentlyUpdated"))
            .chain(data.objs("featured"))
        {
            let id = dart_string(module.get("id"));
            if seen.insert(id) {
                result.push(Self::to_remote(module, flavor));
            }
        }
        Ok(result)
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let mut uri = self.endpoint("/v1/mods/search")?;
        uri.query_pairs_mut()
            .append_pair("gameId", &GAME_ID.to_string())
            .append_pair("searchFilter", query)
            .append_pair(
                "gameVersionTypeId",
                &Self::game_version_type_id(flavor).to_string(),
            )
            .append_pair("sortField", "2")
            .append_pair("sortOrder", "desc")
            .append_pair("pageSize", "50");
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(required_data(root, &uri)?
            .into_iter()
            .map(|module| Self::to_remote(module, flavor))
            .collect())
    }

    async fn browse(
        &self,
        query: &str,
        flavor: GameFlavor,
        category: Option<AddonCategory>,
    ) -> SourceResult<Vec<RemoteAddon>> {
        let Some(category) = category else {
            return if query.is_empty() {
                self.featured(flavor).await
            } else {
                self.search(query, flavor).await
            };
        };
        let mut uri = self.endpoint("/v1/mods/search")?;
        {
            let mut params = uri.query_pairs_mut();
            params.append_pair("gameId", &GAME_ID.to_string());
            if !query.is_empty() {
                params.append_pair("searchFilter", query);
            }
            params
                .append_pair("categoryId", &category.curseforge_id().to_string())
                .append_pair(
                    "gameVersionTypeId",
                    &Self::game_version_type_id(flavor).to_string(),
                )
                .append_pair("sortField", "2")
                .append_pair("sortOrder", "desc")
                .append_pair("pageSize", "50");
        }
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(required_data(root, &uri)?
            .into_iter()
            .map(|module| Self::to_remote(module, flavor))
            .collect())
    }

    async fn get_by_id(
        &self,
        external_id: &str,
        flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        let uri = self.endpoint(&format!("/v1/mods/{external_id}"))?;
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .obj("data")
            .map(|module| Self::to_remote(module, flavor)))
    }

    async fn get_many(&self, ids: &[String], flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mod_ids = ids
            .iter()
            .map(|id| {
                id.parse::<i64>().map_err(|_| {
                    SourceError::invalid_response(&self.base_uri(), "invalid numeric addon ID")
                })
            })
            .collect::<SourceResult<Vec<_>>>()?;
        let uri = self.endpoint("/v1/mods")?;
        let json = self.post(&uri, &json!({"modIds": mod_ids})).await?;
        let root = root_object(&json, &uri)?;
        Ok(root
            .objs("data")
            .into_iter()
            .map(|module| Self::to_remote(module, flavor))
            .collect())
    }

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        // Dart's map literal replaces duplicate fingerprint values without
        // changing the first key's insertion position.
        let mut by_fingerprint: Vec<(u32, &AddonFolder)> = Vec::new();
        for folder in folders
            .iter()
            .filter(|folder| folder.has_toc() && folder.fingerprint.is_some())
        {
            let fingerprint = folder
                .fingerprint
                .as_ref()
                .expect("filtered fingerprint")
                .curse;
            if let Some((_, existing)) = by_fingerprint
                .iter_mut()
                .find(|(candidate, _)| *candidate == fingerprint)
            {
                *existing = folder;
            } else {
                by_fingerprint.push((fingerprint, folder));
            }
        }
        let type_id = Self::game_version_type_id(flavor);
        let mut by_mod: Vec<(i64, Map<String, Value>)> = Vec::new();

        if !by_fingerprint.is_empty() {
            let uri = self.endpoint(&format!("/v1/fingerprints/{GAME_ID}"))?;
            let fingerprints: Vec<u32> = by_fingerprint.iter().map(|(hash, _)| *hash).collect();
            let json = self
                .post(&uri, &json!({"fingerprints": fingerprints}))
                .await?;
            let root = root_object(&json, &uri)?;
            let empty = Map::new();
            let data = root.obj("data").unwrap_or(&empty);
            let exact = data.objs("exactMatches");
            for (fingerprint, _) in &by_fingerprint {
                let candidates: Vec<&Map<String, Value>> = exact
                    .iter()
                    .copied()
                    .filter(|candidate| {
                        candidate.obj("file").is_some_and(|file| {
                            file.objs("modules").iter().any(|module| {
                                module.get("fingerprint").and_then(Value::as_i64)
                                    == Some(i64::from(*fingerprint))
                            })
                        })
                    })
                    .collect();
                let best = candidates
                    .iter()
                    .copied()
                    .find(|candidate| {
                        candidate
                            .obj("file")
                            .is_some_and(|file| is_compatible(file, type_id))
                    })
                    .or_else(|| candidates.first().copied());
                if let Some(best) = best
                    && let Some(id) = best.integer("id")
                    && !by_mod.iter().any(|(existing, _)| *existing == id)
                {
                    by_mod.push((id, best.clone()));
                }
            }
        }

        let ids: Vec<String> = by_mod.iter().map(|(id, _)| id.to_string()).collect();
        let mods = if ids.is_empty() {
            Vec::new()
        } else {
            self.get_many(&ids, flavor).await?
        };
        let on_disk = on_disk_names(folders);
        let mut matches = Vec::new();
        for remote in mods {
            let Ok(id) = remote.external_id.parse::<i64>() else {
                continue;
            };
            let Some((_, matched)) = by_mod.iter().find(|(candidate, _)| *candidate == id) else {
                continue;
            };
            let Some(file) = matched.obj("file") else {
                continue;
            };
            let matched_folders = file
                .objs("modules")
                .iter()
                .filter_map(|module| {
                    let name = module
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_lowercase();
                    on_disk.get(&name).cloned()
                })
                .collect();
            matches.push(AddonMatch {
                addon: remote,
                folders: matched_folders,
                installed_release: to_release(file),
            });
        }

        let matched_mods: HashSet<i64> = by_mod.iter().map(|(id, _)| *id).collect();
        matches.extend(
            self.match_by_toc_id(folders, flavor, &matches, &matched_mods)
                .await?,
        );
        matches.extend(self.match_by_name(folders, flavor, &matches).await?);
        Ok(matches)
    }

    async fn details(
        &self,
        addon: &RemoteAddon,
        _flavor: GameFlavor,
    ) -> SourceResult<AddonDetails> {
        let mod_uri = self.endpoint(&format!("/v1/mods/{}", addon.external_id))?;
        let description_uri =
            self.endpoint(&format!("/v1/mods/{}/description", addon.external_id))?;
        let (mod_response, description_response) =
            tokio::join!(self.get(&mod_uri), self.get(&description_uri));
        let mod_json = mod_response?;
        let description_json = description_response?;
        let mod_root = root_object(&mod_json, &mod_uri)?;
        let description_root = root_object(&description_json, &description_uri)?;
        let empty = Map::new();
        let module = mod_root.obj("data").unwrap_or(&empty);
        let html = description_root.str("data");

        let mut type_ids = HashSet::new();
        for file in module.objs("latestFiles") {
            for version in file.objs("sortableGameVersions") {
                if let Some(id) = version.get("gameVersionTypeId").and_then(Value::as_i64) {
                    type_ids.insert(id);
                }
            }
        }
        let screenshots = module
            .objs("screenshots")
            .iter()
            .filter_map(|screenshot| screenshot.str("url"))
            .collect();
        let categories = module.objs("categories");
        let category = categories.first().and_then(|category| category.str("name"));
        let flavors = GameFlavor::VALUES
            .iter()
            .copied()
            .filter(|flavor| type_ids.contains(&i64::from(Self::game_version_type_id(*flavor))))
            .collect();
        Ok(details_from_description(DescriptionInput {
            html: html.as_deref(),
            screenshots,
            category,
            flavors: Some(flavors),
            ..Default::default()
        }))
    }

    async fn changelog(
        &self,
        external_id: &str,
        release: &AddonRelease,
    ) -> SourceResult<Option<String>> {
        let uri = self.endpoint(&format!(
            "/v1/mods/{external_id}/files/{}/changelog",
            release.id
        ))?;
        let json = self.get(&uri).await?;
        let root = root_object(&json, &uri)?;
        Ok(root.str("data").map(|html| html_to_text(&html)))
    }

    fn website_download_url(&self, addon: &RemoteAddon, release: &AddonRelease) -> Option<String> {
        let page = addon
            .website_url
            .as_deref()
            .filter(|page| !page.is_empty())?;
        let base = page.strip_suffix('/').unwrap_or(page);
        Some(format!("{base}/download/{}", release.id))
    }

    async fn download_requests(
        &self,
        addon: &RemoteAddon,
        release: &AddonRelease,
    ) -> SourceResult<Vec<DownloadRequest>> {
        let uri = self.resolve_download_url(addon, release).await?;
        Ok(vec![
            DownloadRequest::with_headers(
                uri.clone(),
                self.download_headers(Self::BROWSER_USER_AGENT)?,
            ),
            DownloadRequest::with_headers(uri, self.download_headers(Self::wowup_cf_user_agent())?),
        ])
    }
}

fn root_object<'a>(value: &'a Value, uri: &Url) -> SourceResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| SourceError::invalid_response(uri, "expected a JSON object"))
}

fn required_data<'a>(
    root: &'a Map<String, Value>,
    uri: &Url,
) -> SourceResult<Vec<&'a Map<String, Value>>> {
    let values = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| SourceError::invalid_response(uri, "expected a data array"))?;
    Ok(values.iter().filter_map(Value::as_object).collect())
}

fn is_compatible(file: &Map<String, Value>, type_id: u32) -> bool {
    file.objs("sortableGameVersions").iter().any(|version| {
        version.get("gameVersionTypeId").and_then(Value::as_i64) == Some(i64::from(type_id))
    })
}

fn to_release(file: &Map<String, Value>) -> Option<AddonRelease> {
    let file_id = file.integer("id")?;
    let file_name = file.str("fileName").unwrap_or_default();
    let download_url = file.str("downloadUrl").unwrap_or_default();
    let channel = match file.get("releaseType").and_then(Value::as_i64) {
        Some(2) => ReleaseChannel::Beta,
        Some(3) => ReleaseChannel::Alpha,
        _ => ReleaseChannel::Stable,
    };
    let dependencies = file
        .objs("dependencies")
        .iter()
        .filter(|dependency| dependency.get("relationType").and_then(Value::as_i64) == Some(3))
        .map(|dependency| dart_string(dependency.get("modId")))
        .collect();
    Some(AddonRelease {
        id: file_id.to_string(),
        version: version_label(&file.str("displayName").unwrap_or(file_name.clone())),
        channel,
        download_url,
        released_at: file.date("fileDate"),
        file_name: Some(file_name),
        size: file
            .integer("fileLength")
            .and_then(|size| u64::try_from(size).ok()),
        dependencies,
        ..Default::default()
    })
}

fn on_disk_names(folders: &[AddonFolder]) -> HashMap<String, String> {
    folders
        .iter()
        .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
        .collect()
}

fn known_slug(folder_name: &str) -> Option<&'static str> {
    (folder_name.to_lowercase() == "questiedb").then_some("questiedb")
}

fn strip_leading_v(version: &str) -> String {
    version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version)
        .to_string()
}

fn author_token_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
            .expect("static CurseForge author-token regex")
    })
}

fn os_type() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows_NT",
        "macos" => "Darwin",
        _ => "Linux",
    }
}

#[cfg(target_os = "linux")]
fn os_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|release| release.trim().to_string())
        .filter(|release| !release.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(target_os = "macos")]
fn os_release() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|release| !release.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(target_os = "windows")]
fn os_release() -> String {
    let output = std::process::Command::new("cmd")
        .args(["/C", "ver"])
        .output();
    let Ok(output) = output else {
        return "unknown".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    static VERSION: OnceLock<Regex> = OnceLock::new();
    VERSION
        .get_or_init(|| Regex::new(r"\d+\.\d+(?:\.\d+)*").expect("static Windows version regex"))
        .find(&text)
        .map(|version| version.as_str().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn os_release() -> String {
    "unknown".to_string()
}

fn os_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_and_flavor_ids_match_flutter() {
        let api = ApiClient::new();
        assert!(
            CurseForgeSource::new(api.clone(), None)
                .unavailable_reason()
                .is_some()
        );
        assert!(
            CurseForgeSource::new(api.clone(), Some(String::new()))
                .unavailable_reason()
                .is_some()
        );
        let author = CurseForgeSource::new(
            api.clone(),
            Some("123e4567-e89b-12d3-a456-426614174000".to_string()),
        );
        assert!(
            author
                .unavailable_reason()
                .unwrap()
                .contains("console.curseforge.com")
        );
        assert!(
            CurseForgeSource::new(
                api,
                Some("$2a$10$synthetic-synthetic-synthetic".to_string())
            )
            .unavailable_reason()
            .is_none()
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Retail),
            517
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Vanilla),
            67408
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Tbc),
            73246
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Wrath),
            73713
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Cata),
            77522
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Mists),
            79434
        );
        assert_eq!(
            CurseForgeSource::game_version_type_id(GameFlavor::Forever),
            88568
        );
    }

    #[test]
    fn user_agents_have_the_exact_fallback_shape() {
        assert!(CurseForgeSource::BROWSER_USER_AGENT.starts_with("Mozilla/5.0 "));
        assert!(CurseForgeSource::BROWSER_USER_AGENT.contains("Chrome/"));
        let wowup = CurseForgeSource::wowup_cf_user_agent();
        assert!(wowup.starts_with("WowUp-Client/2.25.4 ("));
        assert!(wowup.contains("; CF;  +https://wowup.io)"));
        assert!(wowup.ends_with(" +https://wowup.io)"));
    }

    #[test]
    fn release_mapping_preserves_website_only_and_dependencies() {
        let file = json!({
            "id": 420,
            "displayName": "QuestieDB1.0.11.zip",
            "fileName": "QuestieDB-1.0.11-Forever.zip",
            "downloadUrl": null,
            "releaseType": 2,
            "fileDate": "2026-12-17T00:00:00Z",
            "fileLength": 123,
            "dependencies": [
                {"relationType": 3, "modId": 7},
                {"relationType": 1, "modId": 8}
            ]
        });
        let release = to_release(file.as_object().unwrap()).unwrap();
        assert_eq!(release.id, "420");
        assert_eq!(release.version, "1.0.11");
        assert_eq!(release.channel, ReleaseChannel::Beta);
        assert_eq!(release.download_url, "");
        assert_eq!(
            release.file_name.as_deref(),
            Some("QuestieDB-1.0.11-Forever.zip")
        );
        assert_eq!(release.dependencies, ["7"]);
        assert_eq!(release.size, Some(123));
    }
}
