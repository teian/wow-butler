//! Addon models — ported from `lib/core/models/addon.dart`.
//!
//! JSON field names are camelCase exactly as Flutter's `toJson`. Timestamps are
//! raw ISO-8601 strings (see [`crate::datetime`]) for byte-exact round-trips.
//! Missing fields fall back to the same defaults as Flutter's `fromJson`.

use serde::{Deserialize, Serialize};

use super::flutter_enum;
use super::game_flavor::{GameFlavor, ReleaseChannel};

flutter_enum! {
    AddonSourceId {
        CurseForge => "curseforge",
        Wago => "wago",
        WowUp => "wowup",
        TukUi => "tukui",
        WowInterface => "wowinterface",
        GitHub => "github",
    },
    default = CurseForge
}

impl AddonSourceId {
    pub fn label(self) -> &'static str {
        match self {
            Self::CurseForge => "CurseForge",
            Self::Wago => "Wago",
            Self::WowUp => "WowUp Hub",
            Self::TukUi => "TukUI",
            Self::WowInterface => "WoWInterface",
            Self::GitHub => "GitHub",
        }
    }
}

fn default_channel() -> ReleaseChannel {
    ReleaseChannel::Stable
}
fn default_true() -> bool {
    true
}

/// A downloadable build of an addon.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddonRelease {
    pub id: String,
    pub version: String,
    #[serde(default = "default_channel")]
    pub channel: ReleaseChannel,
    pub download_url: String,
    pub released_at: Option<String>,
    pub file_name: Option<String>,
    pub changelog_url: Option<String>,
    pub interfaces: Vec<u32>,
    /// External ids (same source) of addons this release requires.
    pub dependencies: Vec<String>,
    /// Release notes. Flutter keeps this transient (not in `toJson`); we
    /// persist it when present (a harmless superset) and omit it when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub size: Option<u64>,
}

/// An addon as listed by a source (search results, featured lists, matches).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteAddon {
    pub source: AddonSourceId,
    pub external_id: String,
    pub name: String,
    pub summary: Option<String>,
    pub author: Option<String>,
    pub thumbnail_url: Option<String>,
    pub website_url: Option<String>,
    pub download_count: Option<u64>,
    pub updated_at: Option<String>,
    /// Latest known releases, typically one per channel.
    pub releases: Vec<AddonRelease>,
    #[serde(default = "default_true")]
    pub downloads_allowed: bool,
}

impl Default for RemoteAddon {
    fn default() -> Self {
        Self {
            source: AddonSourceId::default(),
            external_id: String::new(),
            name: String::new(),
            summary: None,
            author: None,
            thumbnail_url: None,
            website_url: None,
            download_count: None,
            updated_at: None,
            releases: Vec::new(),
            downloads_allowed: true,
        }
    }
}

impl RemoteAddon {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.name(), self.external_id)
    }

    /// The newest release acceptable for `channel` (by date, then stability).
    pub fn latest_for(&self, channel: ReleaseChannel) -> Option<&AddonRelease> {
        let mut candidates: Vec<&AddonRelease> = self
            .releases
            .iter()
            .filter(|r| channel.accepts(r.channel))
            .collect();
        candidates.sort_by(|a, b| newest_first(a, b));
        candidates.first().copied()
    }
}

/// Newest first: by release date when both present, else more stable first.
fn newest_first(a: &AddonRelease, b: &AddonRelease) -> std::cmp::Ordering {
    match (&a.released_at, &b.released_at) {
        (Some(ad), Some(bd)) => crate::datetime::cmp_iso(bd, ad),
        _ => a.channel.cmp(&b.channel),
    }
}

/// Another source that publishes the same addon as an installed one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddonAlternative {
    pub source: AddonSourceId,
    pub external_id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub downloads_allowed: bool,
}

impl Default for AddonAlternative {
    fn default() -> Self {
        Self {
            source: AddonSourceId::default(),
            external_id: String::new(),
            name: String::new(),
            downloads_allowed: true,
        }
    }
}

impl AddonAlternative {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.name(), self.external_id)
    }

    pub fn of(remote: &RemoteAddon) -> Self {
        Self {
            source: remote.source,
            external_id: remote.external_id.clone(),
            name: remote.name.clone(),
            downloads_allowed: remote.downloads_allowed,
        }
    }
}

/// An addon present in an installation's `Interface/AddOns` folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InstalledAddon {
    pub id: String,
    pub name: String,
    /// Top-level folders in `Interface/AddOns` owned by this addon; first is primary.
    pub folders: Vec<String>,
    /// `None` when the addon could not be matched to any source.
    pub source: Option<AddonSourceId>,
    pub external_id: Option<String>,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub thumbnail_url: Option<String>,
    pub website_url: Option<String>,
    pub installed_version: Option<String>,
    pub installed_release_id: Option<String>,
    pub installed_at: Option<String>,
    #[serde(default = "default_channel")]
    pub channel: ReleaseChannel,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    pub ignored: bool,
    pub pinned: bool,
    pub external: bool,
    #[serde(default = "default_true")]
    pub downloads_allowed: bool,
    pub manual_source: bool,
    pub alternatives: Vec<AddonAlternative>,
    pub alternatives_checked_at: Option<String>,
    pub latest_release: Option<AddonRelease>,
    pub interfaces: Vec<u32>,
}

impl Default for InstalledAddon {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            folders: Vec::new(),
            source: None,
            external_id: None,
            author: None,
            summary: None,
            thumbnail_url: None,
            website_url: None,
            installed_version: None,
            installed_release_id: None,
            installed_at: None,
            channel: ReleaseChannel::Stable,
            auto_update: true,
            ignored: false,
            pinned: false,
            external: false,
            downloads_allowed: true,
            manual_source: false,
            alternatives: Vec::new(),
            alternatives_checked_at: None,
            latest_release: None,
            interfaces: Vec::new(),
        }
    }
}

impl InstalledAddon {
    pub fn is_managed(&self) -> bool {
        self.source.is_some() && self.external_id.is_some()
    }

    pub fn remote_key(&self) -> Option<String> {
        match (self.source, &self.external_id) {
            (Some(source), Some(id)) => Some(format!("{}:{}", source.name(), id)),
            _ => None,
        }
    }

    /// A release other than the installed one is available.
    pub fn newer_available(&self) -> bool {
        if !self.is_managed() {
            return false;
        }
        let Some(latest) = &self.latest_release else {
            return false;
        };
        match &self.installed_release_id {
            Some(installed_id) => latest.id != *installed_id,
            None => Some(&latest.version) != self.installed_version.as_ref(),
        }
    }

    /// Whether the addon takes part in updates.
    pub fn has_update(&self) -> bool {
        self.newer_available() && !self.ignored && !self.pinned
    }

    /// The author disallows third-party downloads, so the update needs the website.
    pub fn update_needs_website(&self) -> bool {
        if !self.has_update() {
            return false;
        }
        if !self.downloads_allowed {
            return true;
        }
        self.latest_release
            .as_ref()
            .map(|r| r.download_url.is_empty())
            .unwrap_or(false)
    }
}

/// Extended information for the addon detail page, loaded on demand.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddonDetails {
    pub paragraphs: Vec<String>,
    pub features: Vec<String>,
    pub screenshots: Vec<String>,
    pub category: Option<String>,
    /// Game flavors the addon publishes files for; `None` when unknown.
    pub flavors: Option<Vec<GameFlavor>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_id_names_match_flutter() {
        assert_eq!(AddonSourceId::CurseForge.name(), "curseforge");
        assert_eq!(AddonSourceId::WowUp.name(), "wowup");
        assert_eq!(AddonSourceId::WowInterface.name(), "wowinterface");
        assert_eq!(AddonSourceId::GitHub.name(), "github");
    }

    #[test]
    fn release_round_trip_and_defaults() {
        let json = r#"{"id":"1","version":"1.0","channel":"beta","downloadUrl":"https://x/y.zip"}"#;
        let r: AddonRelease = serde_json::from_str(json).unwrap();
        assert_eq!(r.channel, ReleaseChannel::Beta);
        assert!(r.interfaces.is_empty());
        assert!(r.released_at.is_none());
        // Round-trip preserves the camelCase keys.
        let out = serde_json::to_value(&r).unwrap();
        assert_eq!(out["downloadUrl"], "https://x/y.zip");
        assert_eq!(out["channel"], "beta");
    }

    #[test]
    fn rust_defaults_match_flutter_constructor_defaults() {
        assert!(RemoteAddon::default().downloads_allowed);
        assert!(AddonAlternative::default().downloads_allowed);
        let installed = InstalledAddon::default();
        assert!(installed.auto_update);
        assert!(installed.downloads_allowed);
        assert_eq!(installed.channel, ReleaseChannel::Stable);
        assert!(!installed.ignored && !installed.pinned && !installed.external);
    }

    #[test]
    fn installed_addon_defaults_and_flags() {
        let json = r#"{"id":"a","name":"Foo","folders":["Foo"],"source":"wago","externalId":"12"}"#;
        let a: InstalledAddon = serde_json::from_str(json).unwrap();
        assert!(a.is_managed());
        assert_eq!(a.remote_key().as_deref(), Some("wago:12"));
        assert!(a.auto_update); // default true
        assert!(a.downloads_allowed); // default true
        assert!(!a.ignored && !a.pinned && !a.external && !a.manual_source);
        assert_eq!(a.channel, ReleaseChannel::Stable);
        assert!(!a.has_update()); // no latest release
    }

    #[test]
    fn update_detection() {
        let mut a = InstalledAddon {
            id: "a".into(),
            name: "Foo".into(),
            folders: vec!["Foo".into()],
            source: Some(AddonSourceId::CurseForge),
            external_id: Some("1".into()),
            installed_version: Some("1.0".into()),
            installed_release_id: Some("100".into()),
            ..Default::default()
        };
        a.latest_release = Some(AddonRelease {
            id: "101".into(),
            version: "1.1".into(),
            download_url: "https://x".into(),
            ..Default::default()
        });
        assert!(a.newer_available());
        assert!(a.has_update());
        a.pinned = true;
        assert!(!a.has_update()); // pinned excludes from updates
        a.pinned = false;
        a.latest_release.as_mut().unwrap().download_url = String::new();
        assert!(a.update_needs_website()); // empty URL -> website
    }

    #[test]
    fn latest_for_channel_selection() {
        // Dates present: newest by date wins within the channel's acceptance.
        let remote = RemoteAddon {
            source: AddonSourceId::Wago,
            external_id: "1".into(),
            name: "Foo".into(),
            releases: vec![
                AddonRelease {
                    id: "s".into(),
                    version: "1.0".into(),
                    channel: ReleaseChannel::Stable,
                    download_url: String::new(),
                    released_at: Some("2026-01-01T00:00:00Z".into()),
                    ..Default::default()
                },
                AddonRelease {
                    id: "b".into(),
                    version: "1.1".into(),
                    channel: ReleaseChannel::Beta,
                    download_url: String::new(),
                    released_at: Some("2026-02-01T00:00:00Z".into()),
                    ..Default::default()
                },
                AddonRelease {
                    id: "a".into(),
                    version: "1.2".into(),
                    channel: ReleaseChannel::Alpha,
                    download_url: String::new(),
                    released_at: Some("2026-03-01T00:00:00Z".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // Beta channel accepts Stable+Beta; the newer Beta 1.1 wins (spec scenario).
        assert_eq!(remote.latest_for(ReleaseChannel::Beta).unwrap().id, "b");
        assert_eq!(remote.latest_for(ReleaseChannel::Stable).unwrap().id, "s");
        assert_eq!(remote.latest_for(ReleaseChannel::Alpha).unwrap().id, "a");

        // Without dates, Flutter falls back to the most stable acceptable release.
        let no_dates = RemoteAddon {
            releases: vec![
                AddonRelease {
                    id: "s".into(),
                    channel: ReleaseChannel::Stable,
                    ..Default::default()
                },
                AddonRelease {
                    id: "b".into(),
                    channel: ReleaseChannel::Beta,
                    ..Default::default()
                },
            ],
            ..remote.clone()
        };
        assert_eq!(no_dates.latest_for(ReleaseChannel::Beta).unwrap().id, "s");
    }
}
