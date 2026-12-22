//! Addon reconciliation and source fallback — ported from
//! `lib/services/addon_service.dart`.
//!
//! The service is stateless: callers provide the current records and persist
//! the returned list. Source factories are injectable so settings changes and
//! mock registries follow the same path as production.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Duration as ChronoDuration;
use futures::future::join_all;
use wow_butler_core::datetime::{format_flutter, parse_naive};
use wow_butler_core::models::{
    AddonAlternative, AddonFolder, AddonRelease, AddonSourceId, InstalledAddon, ReleaseChannel,
    RemoteAddon, WowInstallation,
};
use wow_butler_core::util::is_known_external_addon;
use wow_butler_sources::addon_source::{AddonMatch, SourceError};
use wow_butler_sources::{ApiClient, SourceRegistry};

use crate::addon_scanner::scan_addon_folders;
use crate::ids::new_id;

const MAX_ALTERNATIVE_SEARCHES: usize = 10;
const ALTERNATIVES_MAX_AGE_DAYS: i64 = 7;

#[derive(Debug, thiserror::Error)]
pub enum AddonError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error("{0}")]
    Message(String),
}

/// A result that can contain partial failures from independent sources.
#[derive(Clone, Debug, PartialEq)]
pub struct AddonsResult {
    pub addons: Vec<InstalledAddon>,
    pub warnings: Vec<String>,
}

/// A freshly resolved remote and the release an update would install.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdatePlan {
    pub remote: RemoteAddon,
    pub release: AddonRelease,
    pub up_to_date: bool,
}

type SourcesFactory = dyn Fn() -> SourceRegistry + Send + Sync + 'static;
type ChannelFactory = dyn Fn() -> ReleaseChannel + Send + Sync + 'static;
type PreferFactory = dyn Fn() -> bool + Send + Sync + 'static;

/// Scans, matches and reconciles addons for one installation.
#[derive(Clone)]
pub struct AddonService {
    /// Shared HTTP client used by the install/download methods added below.
    pub api: ApiClient,
    sources: Arc<SourcesFactory>,
    default_channel: Arc<ChannelFactory>,
    prefer_downloadable: Arc<PreferFactory>,
}

impl AddonService {
    pub fn new<S, C, P>(
        api: ApiClient,
        sources: S,
        default_channel: C,
        prefer_downloadable: P,
    ) -> Self
    where
        S: Fn() -> SourceRegistry + Send + Sync + 'static,
        C: Fn() -> ReleaseChannel + Send + Sync + 'static,
        P: Fn() -> bool + Send + Sync + 'static,
    {
        Self {
            api,
            sources: Arc::new(sources),
            default_channel: Arc::new(default_channel),
            prefer_downloadable: Arc::new(prefer_downloadable),
        }
    }

    /// Convenience constructor for a fixed registry and automatic fallback on.
    pub fn with_registry(
        api: ApiClient,
        registry: SourceRegistry,
        default_channel: ReleaseChannel,
    ) -> Self {
        Self::new(
            api,
            move || registry.clone(),
            move || default_channel,
            || true,
        )
    }

    fn registry(&self) -> SourceRegistry {
        (self.sources)()
    }

    /// Reconcile stored records with the folders currently on disk.
    pub async fn sync(
        &self,
        inst: &WowInstallation,
        stored: &[InstalledAddon],
        rematch: bool,
    ) -> Result<AddonsResult, AddonError> {
        let folders = scan_addon_folders(&inst.addons_path(), inst.flavor).await?;
        let by_name: HashMap<String, AddonFolder> = folders
            .iter()
            .map(|folder| (folder.name.to_lowercase(), folder.clone()))
            .collect();
        let mut warnings = Vec::new();
        let previous_by_folder: HashMap<String, InstalledAddon> = stored
            .iter()
            .filter_map(|addon| {
                addon
                    .folders
                    .first()
                    .map(|folder| (folder.to_lowercase(), addon.clone()))
            })
            .collect();
        let mut result: Vec<InstalledAddon> = Vec::new();

        if !rematch {
            for addon in stored {
                // Unmanaged and non-manual website-only entries are identified
                // again below, allowing newly configured sources to claim them.
                if !addon.is_managed() || (!addon.downloads_allowed && !addon.manual_source) {
                    continue;
                }
                let existing: Vec<String> = addon
                    .folders
                    .iter()
                    .filter_map(|name| {
                        by_name
                            .get(&name.to_lowercase())
                            .map(|folder| folder.name.clone())
                    })
                    .collect();
                if existing.is_empty() {
                    continue;
                }
                let mut kept = addon.clone();
                kept.folders = existing;
                result.push(kept);
            }
        }

        let owned: HashSet<String> = result
            .iter()
            .flat_map(|addon| addon.folders.iter())
            .map(|folder| folder.to_lowercase())
            .collect();
        let mut remaining: Vec<AddonFolder> = folders
            .iter()
            .filter(|folder| folder.has_any_toc && !owned.contains(&folder.name.to_lowercase()))
            .cloned()
            .collect();

        let registry = self.registry();
        let mut website_only: Vec<AddonMatch> = Vec::new();
        for source in registry
            .active()
            .into_iter()
            .filter(|source| source.supports_matching())
        {
            if !remaining.iter().any(|folder| folder.has_toc()) {
                break;
            }
            match source.match_folders(&remaining, inst.flavor).await {
                Ok(matches) => {
                    for addon_match in matches {
                        if addon_match.addon.downloads_allowed {
                            self.take_match(
                                inst,
                                addon_match,
                                &mut remaining,
                                &by_name,
                                &previous_by_folder,
                                &mut result,
                            );
                        } else {
                            website_only.push(addon_match);
                        }
                    }
                }
                Err(error) => {
                    warnings.push(format!("{}: {error}", source.id().label()));
                }
            }
        }

        // Website-only matches are used only when no downloadable source
        // claimed their folders; otherwise they become alternatives.
        for addon_match in website_only {
            let Some(first) = addon_match.folders.first() else {
                continue;
            };
            let first = first.to_lowercase();
            let owner = result.iter().position(|addon| {
                addon
                    .folders
                    .iter()
                    .any(|folder| folder.to_lowercase() == first)
            });
            let Some(owner) = owner else {
                self.take_match(
                    inst,
                    addon_match,
                    &mut remaining,
                    &by_name,
                    &previous_by_folder,
                    &mut result,
                );
                continue;
            };
            if result[owner].remote_key().as_deref() == Some(addon_match.addon.key().as_str()) {
                continue;
            }
            result[owner].alternatives = with_alternative(
                std::mem::take(&mut result[owner].alternatives),
                AddonAlternative::of(&addon_match.addon),
            );
        }

        // A manually or previously assigned website-only entry that no source
        // confirmed remains managed instead of turning into a local addon.
        if !rematch {
            for addon in stored {
                if !addon.is_managed() || addon.downloads_allowed {
                    continue;
                }
                let taken = claim(&mut remaining, &addon.folders);
                if !taken.is_empty() {
                    let mut kept = addon.clone();
                    kept.folders = taken;
                    result.push(kept);
                }
            }
        }

        add_unmanaged(&mut result, &remaining, &previous_by_folder);
        refresh_from_toc(&mut result, &by_name);
        self.fall_back_to_downloadable(inst, &mut result, &mut warnings)
            .await;
        result.sort_by_key(|addon| addon.name.to_lowercase());
        Ok(AddonsResult {
            addons: result,
            warnings,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn take_match(
        &self,
        inst: &WowInstallation,
        addon_match: AddonMatch,
        remaining: &mut Vec<AddonFolder>,
        by_name: &HashMap<String, AddonFolder>,
        previous_by_folder: &HashMap<String, InstalledAddon>,
        result: &mut Vec<InstalledAddon>,
    ) {
        let taken = claim(remaining, &addon_match.folders);
        if taken.is_empty() {
            return;
        }
        let previous = taken
            .first()
            .and_then(|folder| previous_by_folder.get(&folder.to_lowercase()))
            .cloned();
        result.push(self.build_from_match(inst, &addon_match, taken, by_name, previous.as_ref()));
    }

    fn build_from_match(
        &self,
        inst: &WowInstallation,
        addon_match: &AddonMatch,
        folders: Vec<String>,
        by_name: &HashMap<String, AddonFolder>,
        previous: Option<&InstalledAddon>,
    ) -> InstalledAddon {
        let first = folders
            .first()
            .map(|folder| folder.to_lowercase())
            .unwrap_or_default();
        let toc = by_name.get(&first).and_then(|folder| folder.toc.as_ref());
        let installed = addon_match.installed_release.clone();
        let mut channel = previous
            .map(|addon| addon.channel)
            .unwrap_or_else(|| (self.default_channel)());
        if let Some(release) = installed.as_ref()
            && release.channel > channel
        {
            channel = release.channel;
        }
        let remote = &addon_match.addon;
        let toc_version = toc
            .filter(|toc| !toc.built_for_other_flavor(inst.flavor))
            .and_then(|toc| toc.version());
        let alternatives = previous
            .map(|addon| addon.alternatives.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|alternative| alternative.key() != remote.key())
            .collect();
        InstalledAddon {
            id: previous
                .map(|addon| addon.id.clone())
                .unwrap_or_else(new_id),
            name: remote.name.clone(),
            folders,
            source: Some(remote.source),
            external_id: Some(remote.external_id.clone()),
            author: remote
                .author
                .clone()
                .or_else(|| toc.and_then(|toc| toc.author())),
            summary: remote
                .summary
                .clone()
                .or_else(|| toc.and_then(|toc| toc.notes())),
            thumbnail_url: remote.thumbnail_url.clone(),
            website_url: remote.website_url.clone(),
            installed_version: toc_version
                .or_else(|| installed.as_ref().map(|release| release.version.clone())),
            installed_release_id: installed.as_ref().map(|release| release.id.clone()),
            installed_at: previous.and_then(|addon| addon.installed_at.clone()),
            channel,
            auto_update: previous.map(|addon| addon.auto_update).unwrap_or(true),
            ignored: previous.map(|addon| addon.ignored).unwrap_or(false),
            pinned: previous.map(|addon| addon.pinned).unwrap_or(false),
            // Managed addons are never marked as external local addons.
            external: false,
            downloads_allowed: remote.downloads_allowed,
            // The OpenSpec reconciliation contract preserves this preference
            // during both normal sync and a full rematch.
            manual_source: previous.map(|addon| addon.manual_source).unwrap_or(false),
            alternatives,
            alternatives_checked_at: previous
                .and_then(|addon| addon.alternatives_checked_at.clone()),
            latest_release: remote.latest_for(channel).cloned(),
            interfaces: toc.map(|toc| toc.interfaces()).unwrap_or_default(),
        }
    }

    /// Refresh managed addon metadata and latest releases, grouping IDs per
    /// source and running independent source lookups in parallel.
    pub async fn check_updates(
        &self,
        inst: &WowInstallation,
        addons: &[InstalledAddon],
    ) -> AddonsResult {
        let registry = self.registry();
        let mut groups: Vec<(AddonSourceId, Vec<InstalledAddon>)> = Vec::new();
        for addon in addons.iter().filter(|addon| addon.is_managed()) {
            let Some(source_id) = addon.source else {
                continue;
            };
            if let Some((_, group)) = groups
                .iter_mut()
                .find(|(candidate, _)| *candidate == source_id)
            {
                group.push(addon.clone());
            } else {
                groups.push((source_id, vec![addon.clone()]));
            }
        }

        let lookups = groups.into_iter().map(|(source_id, group)| {
            let source = registry.get(source_id).cloned();
            let flavor = inst.flavor;
            async move {
                let Some(source) = source else {
                    return (
                        source_id,
                        Some("Quelle nicht konfiguriert".to_string()),
                        Ok::<Vec<RemoteAddon>, SourceError>(Vec::new()),
                    );
                };
                if !source.is_available() {
                    return (
                        source_id,
                        Some(
                            source
                                .unavailable_reason()
                                .unwrap_or_else(|| "null".to_string()),
                        ),
                        Ok::<Vec<RemoteAddon>, SourceError>(Vec::new()),
                    );
                }
                let mut seen = HashSet::new();
                let ids: Vec<String> = group
                    .iter()
                    .filter_map(|addon| addon.external_id.clone())
                    .filter(|id| seen.insert(id.clone()))
                    .collect();
                let result = source.get_many(&ids, flavor).await;
                (source_id, None, result)
            }
        });
        let mut remotes: HashMap<String, RemoteAddon> = HashMap::new();
        let mut warnings = Vec::new();
        for (source_id, unavailable, result) in join_all(lookups).await {
            if let Some(reason) = unavailable {
                warnings.push(format!("{}: {reason}", source_id.label()));
                continue;
            }
            match result {
                Ok(found) => {
                    for remote in found {
                        remotes.insert(remote.key(), remote);
                    }
                }
                Err(error) => warnings.push(format!("{}: {error}", source_id.label())),
            }
        }

        let updated = addons
            .iter()
            .map(|addon| {
                let mut updated = addon.clone();
                let key = addon.remote_key();
                if let Some(remote) = key.as_ref().and_then(|key| remotes.get(key)) {
                    updated.name = remote.name.clone();
                    updated.author = remote.author.clone();
                    updated.summary = remote.summary.clone();
                    updated.thumbnail_url = remote.thumbnail_url.clone();
                    updated.website_url = remote.website_url.clone();
                    updated.downloads_allowed = remote.downloads_allowed;
                    updated.latest_release = remote.latest_for(addon.channel).cloned();
                }
                updated
            })
            .collect();
        AddonsResult {
            addons: updated,
            warnings,
        }
    }

    /// Record a freshly confirmed release as the latest release of one addon.
    pub fn mark_up_to_date(
        &self,
        addons: &[InstalledAddon],
        addon: &InstalledAddon,
        release: &AddonRelease,
    ) -> Vec<InstalledAddon> {
        addons
            .iter()
            .map(|existing| {
                let mut existing = existing.clone();
                if existing.id == addon.id {
                    existing.latest_release = Some(release.clone());
                }
                existing
            })
            .collect()
    }

    /// Resolve fresh source data and the release an update should install.
    pub async fn plan_update(
        &self,
        inst: &WowInstallation,
        addon: &InstalledAddon,
        force: bool,
    ) -> Result<UpdatePlan, AddonError> {
        if !addon.is_managed() {
            return Err(AddonError::Message(format!(
                "{} ist keiner Quelle zugeordnet.",
                addon.name
            )));
        }
        let source_id = addon.source.unwrap_or(AddonSourceId::CurseForge);
        let registry = self.registry();
        let Some(source) = registry.get(source_id) else {
            return Err(AddonError::Message(format!(
                "Quelle nicht konfiguriert: {}",
                source_id.label()
            )));
        };
        if !source.is_available() {
            return Err(AddonError::Message(
                source
                    .unavailable_reason()
                    .unwrap_or_else(|| "Quelle nicht verfügbar".to_string()),
            ));
        }
        let external_id = addon.external_id.as_deref().unwrap_or_default();
        let remote = source.get_by_id(external_id, inst.flavor).await?;
        let release = remote
            .as_ref()
            .and_then(|remote| remote.latest_for(addon.channel))
            .cloned();
        let (Some(remote), Some(release)) = (remote, release) else {
            return Err(AddonError::Message(format!(
                "{}: Keine passende Version für {}.",
                addon.name,
                inst.flavor.label()
            )));
        };
        let up_to_date =
            !force && addon.installed_release_id.as_deref() == Some(release.id.as_str());
        Ok(UpdatePlan {
            remote,
            release,
            up_to_date,
        })
    }

    /// Search other active text sources for the same addon and update its
    /// alternative cache. A failed source leaves the timestamp unset so the
    /// next sync retries it.
    pub async fn with_alternatives(
        &self,
        inst: &WowInstallation,
        addon: &InstalledAddon,
        warnings: &mut Vec<String>,
    ) -> InstalledAddon {
        let registry = self.registry();
        let searches = registry
            .active()
            .into_iter()
            .filter(|source| source.supports_text_search() && Some(source.id()) != addon.source)
            .map(|source| {
                let name = addon.name.clone();
                let flavor = inst.flavor;
                async move {
                    let result = source.search(&name, flavor).await;
                    (source.id(), result)
                }
            });
        let results = join_all(searches).await;
        let mut failed = false;
        let mut alternatives = addon.alternatives.clone();
        for (source_id, result) in results {
            match result {
                Ok(hits) => {
                    for remote in hits {
                        if addon.remote_key().as_deref() == Some(remote.key().as_str()) {
                            continue;
                        }
                        if !Self::is_same_addon(addon, &remote) {
                            continue;
                        }
                        alternatives =
                            with_alternative(alternatives, AddonAlternative::of(&remote));
                    }
                }
                Err(error) => {
                    failed = true;
                    warnings.push(format!("{}: {error}", source_id.label()));
                }
            }
        }
        let mut updated = addon.clone();
        updated.alternatives = alternatives;
        updated.alternatives_checked_at = if failed {
            None
        } else {
            Some(format_flutter(chrono::Local::now().naive_local(), false))
        };
        updated
    }

    /// Whether a search hit has the same normalized name and, when both
    /// authors are known, at least one shared author token of length >= 3.
    pub fn is_same_addon(addon: &InstalledAddon, remote: &RemoteAddon) -> bool {
        if normalize_name(&addon.name) != normalize_name(&remote.name) {
            return false;
        }
        let own = author_tokens(addon.author.as_deref());
        let other = author_tokens(remote.author.as_deref());
        own.is_empty() || other.is_empty() || own.intersection(&other).next().is_some()
    }

    /// Link an installed record to a remote without reinstalling files.
    pub fn relink(
        &self,
        addon: &InstalledAddon,
        remote: &RemoteAddon,
        manual: bool,
    ) -> InstalledAddon {
        let same_source = addon.remote_key().as_deref() == Some(remote.key().as_str());
        let installed = if same_source {
            None
        } else {
            remote
                .releases
                .iter()
                .find(|release| {
                    normalize_version(Some(&release.version))
                        == normalize_version(addon.installed_version.as_deref())
                })
                .cloned()
        };
        let mut alternatives: Vec<AddonAlternative> = addon
            .alternatives
            .iter()
            .filter(|alternative| alternative.key() != remote.key())
            .cloned()
            .collect();
        if addon.is_managed() && !same_source {
            let previous = AddonAlternative {
                source: addon.source.unwrap_or(AddonSourceId::CurseForge),
                external_id: addon.external_id.clone().unwrap_or_default(),
                name: addon.name.clone(),
                downloads_allowed: addon.downloads_allowed,
            };
            alternatives = with_alternative(alternatives, previous);
        }
        let latest = remote.latest_for(addon.channel).cloned();
        let mut updated = addon.clone();
        updated.name = remote.name.clone();
        updated.source = Some(remote.source);
        updated.external_id = Some(remote.external_id.clone());
        updated.downloads_allowed = remote.downloads_allowed;
        updated.manual_source = manual;
        updated.alternatives = alternatives;
        updated.author = remote.author.clone();
        updated.summary = remote.summary.clone();
        updated.thumbnail_url = remote.thumbnail_url.clone();
        updated.website_url = remote.website_url.clone();
        if !same_source {
            updated.installed_release_id = installed.map(|release| release.id);
        }
        updated.latest_release = latest;
        updated
    }

    async fn downloadable_alternative(
        &self,
        inst: &WowInstallation,
        addon: &InstalledAddon,
    ) -> Option<RemoteAddon> {
        let registry = self.registry();
        let active: Vec<AddonSourceId> =
            registry.active().iter().map(|source| source.id()).collect();
        let mut candidates: Vec<AddonAlternative> = addon
            .alternatives
            .iter()
            .filter(|alternative| {
                alternative.downloads_allowed && active.contains(&alternative.source)
            })
            .cloned()
            .collect();
        candidates.sort_by_key(|alternative| {
            active
                .iter()
                .position(|id| *id == alternative.source)
                .unwrap_or(usize::MAX)
        });
        for alternative in candidates {
            let Some(source) = registry.get(alternative.source) else {
                continue;
            };
            let Ok(Some(remote)) = source
                .get_by_id(&alternative.external_id, inst.flavor)
                .await
            else {
                continue;
            };
            if remote.downloads_allowed && remote.latest_for(addon.channel).is_some() {
                return Some(remote);
            }
        }
        None
    }

    async fn fall_back_to_downloadable(
        &self,
        inst: &WowInstallation,
        addons: &mut [InstalledAddon],
        warnings: &mut Vec<String>,
    ) {
        if !(self.prefer_downloadable)() {
            return;
        }
        let mut searches = 0;
        for addon in addons.iter_mut() {
            let mut current = addon.clone();
            if !current.is_managed() || current.downloads_allowed || current.manual_source {
                continue;
            }
            if alternatives_stale(&current) && searches < MAX_ALTERNATIVE_SEARCHES {
                searches += 1;
                current = self.with_alternatives(inst, &current, warnings).await;
                *addon = current.clone();
            }
            if let Some(remote) = self.downloadable_alternative(inst, &current).await {
                *addon = self.relink(&current, &remote, false);
            }
        }
    }
}

fn claim(remaining: &mut Vec<AddonFolder>, folder_names: &[String]) -> Vec<String> {
    let free: HashMap<String, String> = remaining
        .iter()
        .map(|folder| (folder.name.to_lowercase(), folder.name.clone()))
        .collect();
    let taken: Vec<String> = folder_names
        .iter()
        .filter_map(|name| free.get(&name.to_lowercase()).cloned())
        .collect();
    let taken_lower: HashSet<String> = taken.iter().map(|name| name.to_lowercase()).collect();
    remaining.retain(|folder| !taken_lower.contains(&folder.name.to_lowercase()));
    taken
}

fn add_unmanaged(
    result: &mut Vec<InstalledAddon>,
    remaining: &[AddonFolder],
    previous_by_folder: &HashMap<String, InstalledAddon>,
) {
    let mut sorted = remaining.to_vec();
    sorted.sort_by_key(|folder| folder.name.encode_utf16().count());
    for folder in sorted {
        let lower = folder.name.to_lowercase();
        let dependencies: HashSet<String> = folder
            .toc
            .as_ref()
            .map(|toc| toc.dependencies())
            .unwrap_or_default()
            .into_iter()
            .map(|dependency| dependency.to_lowercase())
            .collect();
        let parent = result.iter().position(|addon| {
            let Some(primary) = addon.folders.first() else {
                return false;
            };
            let primary = primary.to_lowercase();
            let prefix = lower.starts_with(&format!("{primary}_"))
                || lower.starts_with(&format!("{primary}-"))
                || lower.starts_with(&format!("{primary}."));
            prefix
                && (dependencies.contains(&primary)
                    || folder
                        .toc
                        .as_ref()
                        .is_some_and(|toc| toc.is_load_on_demand()))
        });
        if let Some(parent) = parent {
            result[parent].folders.push(folder.name.clone());
            continue;
        }
        let previous = previous_by_folder.get(&lower);
        result.push(InstalledAddon {
            id: previous
                .map(|addon| addon.id.clone())
                .unwrap_or_else(new_id),
            name: folder
                .toc
                .as_ref()
                .map(|toc| toc.title())
                .unwrap_or_else(|| folder.name.clone()),
            folders: vec![folder.name.clone()],
            ignored: previous.map(|addon| addon.ignored).unwrap_or(false),
            pinned: previous.map(|addon| addon.pinned).unwrap_or(false),
            external: previous.map(|addon| addon.external).unwrap_or(false)
                || is_known_external_addon(&folder.name),
            ..Default::default()
        });
    }
}

fn refresh_from_toc(addons: &mut [InstalledAddon], by_name: &HashMap<String, AddonFolder>) {
    for addon in addons {
        let first = addon.folders.first().map(|folder| folder.to_lowercase());
        let Some(toc) = first
            .as_ref()
            .and_then(|name| by_name.get(name))
            .and_then(|folder| folder.toc.as_ref())
        else {
            continue;
        };
        if addon.is_managed() {
            addon.interfaces = toc.interfaces();
        } else {
            addon.name = toc.title();
            addon.author = toc.author();
            addon.summary = toc.notes();
            addon.installed_version = toc.version();
            addon.website_url = toc.website();
            addon.interfaces = toc.interfaces();
        }
    }
}

fn with_alternative(
    list: Vec<AddonAlternative>,
    alternative: AddonAlternative,
) -> Vec<AddonAlternative> {
    let key = alternative.key();
    let mut result: Vec<AddonAlternative> = list
        .into_iter()
        .filter(|existing| existing.key() != key)
        .collect();
    result.push(alternative);
    result
}

fn alternatives_stale(addon: &InstalledAddon) -> bool {
    let Some(checked) = addon.alternatives_checked_at.as_deref() else {
        return true;
    };
    parse_naive(checked)
        .map(|checked| {
            chrono::Local::now()
                .naive_local()
                .signed_duration_since(checked)
                > ChronoDuration::days(ALTERNATIVES_MAX_AGE_DAYS)
        })
        .unwrap_or(true)
}

fn normalize_name(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

fn author_tokens(value: Option<&str>) -> HashSet<String> {
    value
        .unwrap_or("")
        .to_lowercase()
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|part| part.len() >= 3)
        .map(str::to_string)
        .collect()
}

fn normalize_version(value: Option<&str>) -> String {
    let value = value.unwrap_or("");
    value
        .strip_prefix('v')
        .or_else(|| value.strip_prefix('V'))
        .unwrap_or(value)
        .to_string()
}
