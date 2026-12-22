//! Source collection configured from app settings — ported from
//! `lib/sources/source_registry.dart`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wow_butler_core::models::{AddonSourceId, AppSettings};

use crate::addon_source::AddonSource;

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
