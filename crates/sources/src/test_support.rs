use async_trait::async_trait;
use wow_butler_core::models::{AddonFolder, AddonSourceId, GameFlavor, RemoteAddon};

use crate::addon_source::{AddonMatch, AddonSource, SourceResult};

pub struct StubSource {
    pub id: AddonSourceId,
    pub unavailable: Option<String>,
    pub text_search: bool,
    pub matching: bool,
    pub featured_results: Vec<RemoteAddon>,
    pub search_results: Vec<RemoteAddon>,
}

impl StubSource {
    pub fn new(id: AddonSourceId) -> Self {
        Self {
            id,
            unavailable: None,
            text_search: true,
            matching: true,
            featured_results: Vec::new(),
            search_results: Vec::new(),
        }
    }
}

#[async_trait]
impl AddonSource for StubSource {
    fn id(&self) -> AddonSourceId {
        self.id
    }

    fn unavailable_reason(&self) -> Option<String> {
        self.unavailable.clone()
    }

    fn supports_text_search(&self) -> bool {
        self.text_search
    }

    fn supports_matching(&self) -> bool {
        self.matching
    }

    async fn featured(&self, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(self.featured_results.clone())
    }

    async fn search(&self, _query: &str, _flavor: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
        Ok(self.search_results.clone())
    }

    async fn get_by_id(
        &self,
        _external_id: &str,
        _flavor: GameFlavor,
    ) -> SourceResult<Option<RemoteAddon>> {
        Ok(None)
    }

    async fn get_many(
        &self,
        _ids: &[String],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<RemoteAddon>> {
        Ok(Vec::new())
    }

    async fn match_folders(
        &self,
        _folders: &[AddonFolder],
        _flavor: GameFlavor,
    ) -> SourceResult<Vec<AddonMatch>> {
        Ok(Vec::new())
    }
}
