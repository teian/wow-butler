//! Shared remote-addon presentation, action and session-cache helpers.
//! Zoned RFC-3339 timestamps are converted to local time like Flutter's
//! `DateTime.toLocal()`; naive timestamps already represent local wall time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{NaiveDateTime, TimeZone};
use wow_butler_core::datetime::parse_naive;
use wow_butler_core::format::{
    format_bytes, format_count, format_date, format_interface, format_relative,
};
use wow_butler_core::models::{
    AddonDetails, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
    WowInstallation,
};

pub(crate) fn generation_is_current(candidate: u64, current: u64) -> bool {
    candidate == current
}

pub(crate) fn release_date_in_timezone<Tz: TimeZone>(
    date: &str,
    timezone: &Tz,
) -> Option<NaiveDateTime> {
    chrono::DateTime::parse_from_rfc3339(date)
        .ok()
        .map(|date| date.with_timezone(timezone).naive_local())
        .or_else(|| parse_naive(date))
}

pub(crate) fn format_remote_date(date: Option<&str>) -> String {
    format_date(date.and_then(|date| release_date_in_timezone(date, &chrono::Local)))
}

pub(crate) fn format_remote_relative(date: Option<&str>, now: NaiveDateTime) -> String {
    let date = date.and_then(|date| release_date_in_timezone(date, &chrono::Local));
    format_relative(date, now)
}

#[derive(Clone, Debug)]
pub(crate) struct RemoteWebsite {
    pub remote: RemoteAddon,
    pub release: AddonRelease,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardActionKind {
    Progress,
    Installed,
    Website,
    Unavailable,
    Install,
}

/// Newest release for the default channel, falling back to Alpha when the
/// default channel has no build.
pub(crate) fn release_to_install(
    addon: &RemoteAddon,
    channel: ReleaseChannel,
) -> Option<AddonRelease> {
    addon
        .latest_for(channel)
        .or_else(|| addon.latest_for(ReleaseChannel::Alpha))
        .cloned()
}

/// The website-install spec also treats an empty release URL as website-only.
pub(crate) fn needs_website(addon: &RemoteAddon, release: &AddonRelease) -> bool {
    !addon.downloads_allowed || release.download_url.trim().is_empty()
}

pub(crate) fn card_action_kind(
    addon: &RemoteAddon,
    release: Option<&AddonRelease>,
    progress: Option<f64>,
    installed: bool,
) -> CardActionKind {
    if progress.is_some() {
        CardActionKind::Progress
    } else if installed {
        CardActionKind::Installed
    } else if release.is_some_and(|release| needs_website(addon, release)) {
        CardActionKind::Website
    } else if release.is_none() {
        CardActionKind::Unavailable
    } else {
        CardActionKind::Install
    }
}

pub(crate) fn install_label(release: &AddonRelease) -> String {
    if release.channel == ReleaseChannel::Stable {
        "Installieren".to_string()
    } else {
        format!("Installieren ({})", release.channel.label())
    }
}

/// Remote detail prefixes an ellipsis when shortening a long version.
pub(crate) fn remote_version_short(version: &str) -> String {
    let len = version.chars().count();
    if len > 16 {
        format!("…{}", version.chars().skip(len - 11).collect::<String>())
    } else {
        version.to_string()
    }
}

pub(crate) fn remote_game_version(
    release: Option<&AddonRelease>,
    installation: &WowInstallation,
) -> String {
    let interface = release.and_then(|release| {
        release
            .interfaces
            .iter()
            .copied()
            .find(|interface| GameFlavor::from_interface(*interface) == installation.flavor)
            .or_else(|| release.interfaces.first().copied())
    });
    if let Some(interface) = interface {
        return format_interface(interface);
    }
    installation
        .game_version
        .as_deref()
        .map(|version| version.split('.').take(3).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| installation.flavor.label().to_string())
}

pub(crate) fn remote_meta_rows(
    addon: &RemoteAddon,
    release: Option<&AddonRelease>,
    installation: &WowInstallation,
    now: NaiveDateTime,
) -> Vec<(&'static str, String)> {
    let version = release
        .map(|release| remote_version_short(&release.version))
        .unwrap_or_else(|| "—".to_string());
    let updated = format_remote_relative(
        release
            .and_then(|release| release.released_at.as_deref())
            .or(addon.updated_at.as_deref()),
        now,
    );
    let downloads_label = if addon.source == AddonSourceId::GitHub {
        "Sterne"
    } else {
        "Downloads"
    };
    let downloads = addon
        .download_count
        .map(|count| format_count(Some(count)))
        .unwrap_or_else(|| "—".to_string());
    let size = release
        .and_then(|release| release.size)
        .map(format_bytes)
        .unwrap_or_else(|| "—".to_string());
    vec![
        ("Version", version),
        ("Aktualisiert", updated),
        (downloads_label, downloads),
        ("Größe", size),
        ("Spielversion", remote_game_version(release, installation)),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RemoteDetailsKey {
    pub installation_id: String,
    pub flavor: GameFlavor,
    pub remote_key: String,
}

impl RemoteDetailsKey {
    pub fn new(installation: &WowInstallation, addon: &RemoteAddon) -> Self {
        Self {
            installation_id: installation.id.clone(),
            flavor: installation.flavor,
            remote_key: addon.key(),
        }
    }
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<RemoteDetailsKey, AddonDetails>,
    epoch: u64,
}

/// Successful details live until app quit. Errors are not cached, so a later
/// open can retry. Insertion happens on the background path even if the page
/// that started the request has since been closed. An epoch fences off fetches
/// that started before a source-configuration clear.
#[derive(Clone, Default)]
pub(crate) struct RemoteDetailsCache {
    state: Arc<Mutex<CacheState>>,
}

impl RemoteDetailsCache {
    pub fn get(&self, key: &RemoteDetailsKey) -> Option<AddonDetails> {
        self.state.lock().unwrap().entries.get(key).cloned()
    }

    pub fn epoch(&self) -> u64 {
        self.state.lock().unwrap().epoch
    }

    pub fn insert_if_epoch(
        &self,
        key: RemoteDetailsKey,
        details: AddonDetails,
        epoch: u64,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.epoch != epoch {
            return false;
        }
        state.entries.insert(key, details);
        true
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.entries.clear();
        state.epoch = state.epoch.wrapping_add(1);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.state.lock().unwrap().entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CardActionKind, RemoteDetailsCache, RemoteDetailsKey, card_action_kind, format_remote_date,
        release_date_in_timezone, release_to_install, remote_meta_rows, remote_version_short,
    };
    use wow_butler_core::datetime::parse_naive;
    use wow_butler_core::format::format_date;
    use wow_butler_core::models::{
        AddonDetails, AddonRelease, AddonSourceId, GameFlavor, ReleaseChannel, RemoteAddon,
        WowClientType, WowInstallation,
    };

    fn installation() -> WowInstallation {
        WowInstallation {
            id: "installation".to_string(),
            label: "Retail".to_string(),
            client_path: "/example.invalid".to_string(),
            client_type: WowClientType::Retail,
            flavor: GameFlavor::Retail,
            game_version: Some("11.2.5.12345".to_string()),
        }
    }

    fn addon() -> RemoteAddon {
        RemoteAddon {
            source: AddonSourceId::CurseForge,
            external_id: "addon".to_string(),
            name: "Addon".to_string(),
            ..Default::default()
        }
    }

    fn release(id: &str, channel: ReleaseChannel) -> AddonRelease {
        AddonRelease {
            id: id.to_string(),
            version: id.to_string(),
            channel,
            download_url: "https://example.invalid/addon.zip".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn zoned_dates_convert_to_the_local_calendar_day() {
        let offset = chrono::FixedOffset::east_opt(2 * 60 * 60).unwrap();
        let date = release_date_in_timezone("2026-12-17T23:30:00Z", &offset);
        assert_eq!(format_date(date), "18.12.2026");
        let naive = release_date_in_timezone("2026-12-17T23:30:00.000", &offset);
        assert_eq!(format_date(naive), "17.12.2026");
    }

    #[test]
    fn naive_date_format_and_invalid_fallback_are_stable() {
        assert_eq!(
            format_remote_date(Some("2026-12-17T22:33:37.000")),
            "17.12.2026"
        );
        assert_eq!(format_remote_date(None), "–");
        assert_eq!(format_remote_date(Some("invalid")), "–");
    }

    #[test]
    fn release_fallback_and_action_precedence_are_shared() {
        let mut addon = addon();
        let alpha = release("alpha", ReleaseChannel::Alpha);
        addon.releases = vec![alpha.clone()];
        assert_eq!(
            release_to_install(&addon, ReleaseChannel::Stable).map(|release| release.id),
            Some("alpha".to_string())
        );
        assert_eq!(
            card_action_kind(&addon, Some(&alpha), Some(0.5), true),
            CardActionKind::Progress
        );
        assert_eq!(
            card_action_kind(&addon, Some(&alpha), None, true),
            CardActionKind::Installed
        );
        assert_eq!(
            card_action_kind(&addon, Some(&alpha), None, false),
            CardActionKind::Install
        );
        assert_eq!(
            card_action_kind(&addon, None, None, false),
            CardActionKind::Unavailable
        );
    }

    #[test]
    fn remote_version_and_meta_rows_match_flutter_shape() {
        assert_eq!(remote_version_short("1234567890123456"), "1234567890123456");
        assert_eq!(remote_version_short("12345678901234567"), "…78901234567");
        let mut addon = addon();
        addon.download_count = Some(1234);
        let release = AddonRelease {
            version: "1.0".to_string(),
            size: Some(2048),
            interfaces: vec![110205],
            ..Default::default()
        };
        let now = parse_naive("2026-12-17T12:00:00").unwrap();
        let rows = remote_meta_rows(&addon, Some(&release), &installation(), now);
        assert_eq!(rows[0], ("Version", "1.0".to_string()));
        assert_eq!(rows[2], ("Downloads", "1234".to_string()));
        assert_eq!(rows[3], ("Größe", "2.0 KB".to_string()));
        assert_eq!(rows[4], ("Spielversion", "11.2.5".to_string()));
    }

    #[test]
    fn details_cache_is_scoped_to_installation_flavor_and_remote_key() {
        let cache = RemoteDetailsCache::default();
        let installation = installation();
        let addon = addon();
        let key = RemoteDetailsKey::new(&installation, &addon);
        assert_eq!(cache.len(), 0);
        let epoch = cache.epoch();
        assert!(cache.insert_if_epoch(
            key.clone(),
            AddonDetails {
                category: Some("Fixture".to_string()),
                ..Default::default()
            },
            epoch,
        ));
        assert_eq!(cache.len(), 1);
        assert_eq!(
            cache.get(&key).and_then(|details| details.category),
            Some("Fixture".to_string())
        );
        let mut other_installation = installation.clone();
        other_installation.id = "other".to_string();
        assert!(
            cache
                .get(&RemoteDetailsKey::new(&other_installation, &addon))
                .is_none()
        );
        let mut other_flavor = installation.clone();
        other_flavor.flavor = GameFlavor::Vanilla;
        assert!(
            cache
                .get(&RemoteDetailsKey::new(&other_flavor, &addon))
                .is_none()
        );
        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn details_cache_rejects_inserts_from_before_a_clear() {
        let cache = RemoteDetailsCache::default();
        let key = RemoteDetailsKey::new(&installation(), &addon());
        let stale_epoch = cache.epoch();
        cache.clear();
        assert!(!cache.insert_if_epoch(
            key.clone(),
            AddonDetails {
                category: Some("stale".to_string()),
                ..Default::default()
            },
            stale_epoch,
        ));
        assert_eq!(cache.len(), 0);
        let current_epoch = cache.epoch();
        assert!(cache.insert_if_epoch(
            key.clone(),
            AddonDetails {
                category: Some("fresh".to_string()),
                ..Default::default()
            },
            current_epoch,
        ));
        assert_eq!(
            cache.get(&key).and_then(|details| details.category),
            Some("fresh".to_string())
        );
    }
}
