//! Source collection configured from app settings — ported from
//! `lib/sources/source_registry.dart`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wow_butler_core::models::{AddonSourceId, AppSettings};

use crate::addon_source::AddonSource;
use crate::api_client::ApiClient;
use crate::curseforge_source::CurseForgeSource;
use crate::github_source::GitHubSource;
use crate::tukui_source::TukuiSource;
use crate::wago_source::WagoSource;
use crate::wowinterface_source::WowInterfaceSource;
use crate::wowup_source::WowUpSource;

pub type SharedSource = Arc<dyn AddonSource>;

#[derive(Debug, thiserror::Error)]
pub enum SourceRegistryError {
    #[error("Quelle nicht konfiguriert: {0}")]
    MissingSource(String),
}

/// All sources configured from the current settings.
#[derive(Clone)]
pub struct SourceRegistry {
    sources: HashMap<AddonSourceId, SharedSource>,
    priority: Vec<AddonSourceId>,
    disabled: HashSet<AddonSourceId>,
}

impl SourceRegistry {
    pub fn new(
        settings: &AppSettings,
        sources: HashMap<AddonSourceId, SharedSource>,
    ) -> Result<Self, SourceRegistryError> {
        for id in &settings.source_priority {
            if !sources.contains_key(id) {
                return Err(SourceRegistryError::MissingSource(id.label().to_string()));
            }
        }
        Ok(Self {
            sources,
            priority: settings.source_priority.clone(),
            disabled: settings.disabled_sources.iter().copied().collect(),
        })
    }

    /// Build the production six-source registry from application settings.
    /// CurseForge alone also considers the runtime/compile-time credential;
    /// the other providers retain their explicit settings-based configuration.
    pub fn from_settings(
        api: ApiClient,
        settings: &AppSettings,
    ) -> Result<Self, SourceRegistryError> {
        let mut sources: HashMap<AddonSourceId, SharedSource> = HashMap::new();
        sources.insert(
            AddonSourceId::CurseForge,
            Arc::new(CurseForgeSource::new(
                api.clone(),
                Self::curseforge_api_key(settings),
            )),
        );
        sources.insert(
            AddonSourceId::Wago,
            Arc::new(WagoSource::new(api.clone(), settings.wago_api_key.clone())),
        );
        sources.insert(
            AddonSourceId::WowUp,
            Arc::new(WowUpSource::new(api.clone())),
        );
        sources.insert(
            AddonSourceId::TukUi,
            Arc::new(TukuiSource::new(api.clone())),
        );
        sources.insert(
            AddonSourceId::WowInterface,
            Arc::new(WowInterfaceSource::new(api.clone())),
        );
        sources.insert(
            AddonSourceId::GitHub,
            Arc::new(GitHubSource::new(api, settings.github_token.clone())),
        );
        Self::new(settings, sources)
    }

    /// Resolve the CurseForge key as user settings → runtime environment →
    /// optional compile-time pipeline credential.
    pub fn curseforge_api_key(settings: &AppSettings) -> Option<String> {
        crate::credentials::curseforge_api_key(settings.curseforge_api_key.as_deref())
    }

    pub fn get(&self, id: AddonSourceId) -> Option<&SharedSource> {
        self.sources.get(&id)
    }

    /// Every configured source in matching/discover priority order.
    pub fn all(&self) -> Vec<SharedSource> {
        self.priority
            .iter()
            .filter_map(|id| self.sources.get(id).cloned())
            .collect()
    }

    /// Enabled and configured sources in matching priority order.
    pub fn active(&self) -> Vec<SharedSource> {
        self.all()
            .into_iter()
            .filter(|source| !self.disabled.contains(&source.id()) && source.is_available())
            .collect()
    }
}
