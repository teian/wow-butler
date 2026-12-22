//! WoWInterface provider through the public Minion API — ported from
//! `lib/sources/wowinterface_source.dart`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use url::Url;
use wow_butler_core::models::{
    AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
};

use crate::addon_source::{AddonMatch, AddonSource, SourceError, SourceResult};
use crate::api_client::{ApiClient, JsonRead, dart_string, html_to_text, plain_text};
use crate::cache::TimedCache;
use crate::description::{DescriptionInput, details_from_description};

const BASE: &str = "https://api.mmoui.com/v3/game/WOW";
const DOWNLOAD_BASE: &str = "https://cdn.wowinterface.com/downloads/getfile.php";
const CACHE_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug)]
pub struct WowInterfaceSource {
    api: ApiClient,
    base: String,
    cache: TimedCache,
}

impl WowInterfaceSource {
    pub fn new(api: ApiClient) -> Self {
        Self::with_base_url_and_ttl(
            api,
            Url::parse(BASE).expect("static WoWInterface URL"),
            CACHE_TTL,
        )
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
        let uri = self.endpoint("/filelist.json")?;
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

    pub fn is_compatible(addon: &Map<String, Value>, flavor: GameFlavor) -> bool {
        if flavor == GameFlavor::Forever {
            return false;
        }
        let entries: Vec<&Map<String, Value>> = addon
            .get("UICompatibility")
            .and_then(Value::as_array)
            .map(|entries| entries.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default();
        if entries.is_empty() {
            return flavor == GameFlavor::Retail;
        }
        entries.iter().any(|entry| {
            let version = dart_string(entry.get("version"));
            let mut parts = version.split('.');
            let Some(major) = parts.next().and_then(|part| part.parse::<i64>().ok()) else {
                return false;
            };
            let minor = parts
                .next()
                .and_then(|part| part.parse::<i64>().ok())
                .unwrap_or(0);
            flavor_from_signed(major, minor) == flavor
        })
    }

    fn to_remote(addon: &Map<String, Value>, details: Option<&Map<String, Value>>) -> RemoteAddon {
        let summary = details.map(|details| {
            plain_text(
                &strip_bbcode(&details.str("UIDescription").unwrap_or_default()),
                300,
            )
        });
        let thumbnail_url = addon
            .get("UIIMG_Thumbs")
            .and_then(Value::as_array)
            .and_then(|images| images.first())
            .map(|image| dart_string(Some(image)));
        let download_count = addon
            .get("UIDownloadTotal")
            .filter(|value| !value.is_null())
            .or_else(|| addon.get("UIHitCount"))
            .and_then(|value| dart_string(Some(value)).parse::<i64>().ok())
            .and_then(|value| u64::try_from(value).ok());
        RemoteAddon {
            source: AddonSourceId::WowInterface,
            external_id: dart_string(addon.get("UID")),
            name: addon.str("UIName").unwrap_or_else(|| "?".to_string()),
            summary,
            author: addon.str("UIAuthorName"),
            thumbnail_url,
            website_url: addon.str("UIFileInfoURL"),
            download_count,
            updated_at: date(addon).as_ref().map(format_date),
            releases: release(addon, details).into_iter().collect(),
            downloads_allowed: true,
        }
    }
}

#[async_trait]
impl AddonSource for WowInterfaceSource {
    fn id(&self) -> AddonSourceId {
        AddonSourceId::WowInterface
    }

    async fn featured(&self, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let all = self.all().await?;
        let mut addons: Vec<&Map<String, Value>> = all
            .iter()
            .filter(|addon| Self::is_compatible(addon, flavor))
            .collect();
        addons.sort_by(|a, b| {
            numeric_field(b, "UIDownloadMonthly").cmp(&numeric_field(a, "UIDownloadMonthly"))
        });
        Ok(addons
            .into_iter()
            .take(60)
            .map(|addon| Self::to_remote(addon, None))
            .collect())
    }

    async fn search(&self, query: &str, flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        let query = query.to_lowercase();
        let all = self.all().await?;
        let mut addons: Vec<&Map<String, Value>> = all
            .iter()
            .filter(|addon| Self::is_compatible(addon, flavor))
            .filter(|addon| {
                format!(
                    "{} {}",
                    dart_string(addon.get("UIName")),
                    dart_string(addon.get("UIAuthorName"))
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();
        addons.sort_by(|a, b| {
            numeric_field(b, "UIDownloadTotal").cmp(&numeric_field(a, "UIDownloadTotal"))
        });
        Ok(addons
            .into_iter()
            .take(50)
            .map(|addon| Self::to_remote(addon, None))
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

    async fn get_many(
        &self,
        ids: &[String],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<RemoteAddon>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let all = self.all().await?;
        let listed: HashMap<String, &Map<String, Value>> = all
            .iter()
            .map(|addon| (dart_string(addon.get("UID")), addon))
            .collect();
        let uri = self.endpoint(&format!("/filedetails/{}.json", ids.join(",")))?;
        let json = self.api.get_json(&uri, None).await?;
        let details = json
            .as_array()
            .ok_or_else(|| SourceError::invalid_response(&uri, "expected a JSON array"))?;
        Ok(details
            .iter()
            .filter_map(Value::as_object)
            .map(|detail| {
                let id = dart_string(detail.get("UID"));
                let addon = listed.get(&id).copied().unwrap_or(detail);
                Self::to_remote(addon, Some(detail))
            })
            .collect())
    }

    async fn match_folders(
        &self,
        folders: &[AddonFolder],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        let mut by_id: Vec<(String, Vec<AddonFolder>)> = Vec::new();
        for folder in folders {
            let Some(toc) = folder.toc.as_ref() else {
                continue;
            };
            let Some(id) = toc.wow_interface_id() else {
                continue;
            };
            if let Some((_, group)) = by_id.iter_mut().find(|(key, _)| key == &id) {
                group.push(folder.clone());
            } else {
                by_id.push((id, vec![folder.clone()]));
            }
        }
        if by_id.is_empty() {
            return Ok(Vec::new());
        }

        let all = self.all().await?;
        let listed: HashMap<String, &Map<String, Value>> = all
            .iter()
            .map(|addon| (dart_string(addon.get("UID")), addon))
            .collect();
        let on_disk: HashMap<String, String> = folders
            .iter()
            .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
            .collect();
        let mut matches = Vec::new();
        for (id, group) in by_id {
            let Some(addon) = listed.get(&id).copied() else {
                continue;
            };
            let version = clean_version(addon.str("UIVersion"));
            let toc_version = clean_version(
                group
                    .first()
                    .and_then(|folder| folder.toc.as_ref())
                    .and_then(|toc| toc.version()),
            );
            let mut owned = Vec::new();
            let mut seen = HashSet::new();
            for name in group.iter().map(|folder| folder.name.clone()).chain(
                addon
                    .get("UIDir")
                    .and_then(Value::as_array)
                    .map(|directories| {
                        directories
                            .iter()
                            .map(|directory| dart_string(Some(directory)))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|name| on_disk.get(&name.to_lowercase()).cloned()),
            ) {
                if seen.insert(name.clone()) {
                    owned.push(name);
                }
            }
            let installed_release = (toc_version.is_some() && toc_version == version)
                .then(|| release(addon, None))
                .flatten();
            matches.push(AddonMatch {
                addon: Self::to_remote(addon, None),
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
        let listed = all
            .iter()
            .find(|listed| dart_string(listed.get("UID")) == addon.external_id)
            .cloned();
        let uri = self.endpoint(&format!("/filedetails/{}.json", addon.external_id))?;
        let json = self.api.get_json(&uri, None).await?;
        let details = json
            .as_array()
            .ok_or_else(|| SourceError::invalid_response(&uri, "expected a JSON array"))?
            .iter()
            .find_map(Value::as_object);
        let markdown = strip_bbcode(
            &details
                .and_then(|details| details.str("UIDescription"))
                .unwrap_or_default(),
        );
        let screenshots = listed
            .as_ref()
            .and_then(|listed| listed.get("UIIMGs"))
            .and_then(Value::as_array)
            .map(|images| {
                images
                    .iter()
                    .map(|image| dart_string(Some(image)))
                    .collect()
            })
            .unwrap_or_default();
        let flavors = listed.as_ref().map(|listed| {
            GameFlavor::VALUES
                .iter()
                .copied()
                .filter(|flavor| Self::is_compatible(listed, *flavor))
                .collect()
        });
        Ok(details_from_description(DescriptionInput {
            markdown: Some(&markdown),
            screenshots,
            flavors,
            ..Default::default()
        }))
    }

    async fn changelog(
        &self,
        external_id: &str,
        _release: &AddonRelease,
    ) -> SourceResult<Option<String>> {
        let uri = self.endpoint(&format!("/filedetails/{external_id}.json"))?;
        let json = self.api.get_json(&uri, None).await?;
        let log = json
            .as_array()
            .ok_or_else(|| SourceError::invalid_response(&uri, "expected a JSON array"))?
            .iter()
            .find_map(Value::as_object)
            .and_then(|details| details.str("UIChangeLog"));
        Ok(log.map(|log| strip_bbcode(&html_to_text(&log))))
    }
}

fn release(
    addon: &Map<String, Value>,
    details: Option<&Map<String, Value>>,
) -> Option<AddonRelease> {
    let version = clean_version(
        details
            .and_then(|details| details.str("UIVersion"))
            .or_else(|| addon.str("UIVersion")),
    )?;
    let date = details.and_then(date).or_else(|| date(addon));
    let url = details
        .and_then(|details| details.str("UIDownload"))
        .or_else(|| {
            date.as_ref().map(|date| {
                format!(
                    "{DOWNLOAD_BASE}?id={}&d={}&minion",
                    dart_string(addon.get("UID")),
                    date.timestamp_millis() / 1000
                )
            })
        })?;
    Some(AddonRelease {
        id: version.clone(),
        version,
        channel: ReleaseChannel::Stable,
        download_url: url,
        released_at: date.as_ref().map(format_date),
        file_name: details.and_then(|details| details.str("UIFileName")),
        ..Default::default()
    })
}

fn date(addon: &Map<String, Value>) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::from_timestamp_millis(addon.integer("UIDate")?)
}

fn format_date(date: &chrono::DateTime<chrono::Utc>) -> String {
    wow_butler_core::datetime::format_flutter(date.naive_utc(), true)
}

fn numeric_field(addon: &Map<String, Value>, key: &str) -> i64 {
    dart_string(addon.get(key)).parse().unwrap_or(0)
}

fn flavor_from_signed(major: i64, minor: i64) -> GameFlavor {
    let Ok(major) = u32::try_from(major) else {
        return GameFlavor::Retail;
    };
    GameFlavor::from_version(major, u32::try_from(minor).unwrap_or(0))
}

fn clean_version(version: Option<String>) -> Option<String> {
    let version = version?;
    let version = version.trim();
    let version = version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    (!version.is_empty()).then(|| version.to_string())
}

fn strip_bbcode(text: &str) -> String {
    let url = Regex::new(r"(?is)\[URL=[^\]]*\](.*?)\[/URL\]").expect("static URL BBCode regex");
    let image = Regex::new(r"(?is)\[IMG\].*?\[/IMG\]").expect("static image BBCode regex");
    let list = Regex::new(r"(?m)^\s*\[\*\]\s*").expect("static list BBCode regex");
    let tags = Regex::new(
        r"(?i)\[/?(B|I|U|S|URL|COLOR|SIZE|FONT|CENTER|LEFT|RIGHT|QUOTE|CODE|LIST|INDENT|HIGHLIGHT|SPOILER|H[1-6])[^\]]*\]",
    )
    .expect("static tag BBCode regex");
    let text = url.replace_all(text, |captures: &Captures<'_>| {
        captures
            .get(1)
            .map(|capture| capture.as_str().to_string())
            .unwrap_or_default()
    });
    let text = image.replace_all(&text, "");
    let text = list.replace_all(&text, "- ");
    tags.replace_all(&text, "").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listing(versions: &[&str]) -> Map<String, Value> {
        let mut listing = json!({"UID": "1", "UIName": "Test"});
        if !versions.is_empty() {
            listing["UICompatibility"] = Value::Array(
                versions
                    .iter()
                    .map(|version| json!({"version": version, "name": version}))
                    .collect(),
            );
        }
        listing.as_object().unwrap().clone()
    }

    #[test]
    fn compatibility_matches_flutter_tests() {
        let addon = listing(&["11.0.2", "1.15.2", "4.4.0"]);
        assert!(WowInterfaceSource::is_compatible(
            &addon,
            GameFlavor::Retail
        ));
        assert!(WowInterfaceSource::is_compatible(
            &addon,
            GameFlavor::Vanilla
        ));
        assert!(WowInterfaceSource::is_compatible(&addon, GameFlavor::Cata));
        assert!(!WowInterfaceSource::is_compatible(
            &addon,
            GameFlavor::Mists
        ));

        let empty = listing(&[]);
        assert!(WowInterfaceSource::is_compatible(
            &empty,
            GameFlavor::Retail
        ));
        assert!(!WowInterfaceSource::is_compatible(
            &empty,
            GameFlavor::Vanilla
        ));
        assert!(!WowInterfaceSource::is_compatible(
            &listing(&["1.60.1"]),
            GameFlavor::Forever
        ));
    }

    #[test]
    fn bbcode_and_versions_are_cleaned() {
        assert_eq!(
            strip_bbcode("[B]Bold[/B] [URL=https://example.org]Link[/URL][IMG]x[/IMG]\n[*] Item"),
            "Bold Link\n- Item"
        );
        assert_eq!(
            clean_version(Some(" v1.54.04 ".to_string())).as_deref(),
            Some("1.54.04")
        );
        assert_eq!(clean_version(Some("V".to_string())), None);
    }
}
