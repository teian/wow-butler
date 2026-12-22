//! Installed-addon detail page (task 7.6). Remote data is page-local and
//! lazy like Flutter's autoDispose providers: identity changes reset the tab,
//! source changes preserve it, and stale completions are discarded by generation.

use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;

use futures::future::join_all;
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    input::{InputEvent, InputState},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wow_butler_core::datetime::{cmp_iso, parse_naive};
use wow_butler_core::format::{format_count, format_date, format_interface};
use wow_butler_core::models::{
    AddonAlternative, AddonDetails, AddonRelease, AddonSourceId, AppSettings, GameFlavor,
    InstalledAddon, ReleaseChannel, RemoteAddon, WowInstallation,
};
use wow_butler_core::strings::WEBSITE_ONLY_MESSAGE;
use wow_butler_core::util::is_known_external_addon;
use wow_butler_services::{AddonsController, AddonsState, QueueItem};
use wow_butler_sources::{ApiClient, SharedSource, SourceRegistry};

use crate::activity::ActivityLog;
use crate::addon_media::{
    GalleryEvent, LightboxEvent, ScreenshotGallery, ScreenshotLightbox, caps, compatibility_card,
    description_body, no_screenshots, screenshot_placeholder,
};
use crate::design::{
    BadgeTone, ButtonKind, Icon, IconName, badge, badge_with_colors, button, card,
    confirmation_dialog, current as current_design, progress, progress_with_style, search_input,
    segmented, small_button, status_pill as render_status_pill, toggle, with_tooltip,
};
use crate::my_addons::{Thumbnail, game_version_of, source_badge, status_pill};
use crate::runtime::AppServices;
use crate::theme::{Accents, FONT_MONO, Tokens, fl};

#[derive(Clone, Debug)]
pub enum AddonDetailEvent {
    Back,
    OpenWebsite(Box<InstalledAddon>),
    OverlayChanged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Overview,
    Changelog,
    Versions,
}

impl DetailTab {
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Übersicht",
            Self::Changelog => "Changelog",
            Self::Versions => "Versionen",
        }
    }
}

/// Flutter's detail `_short`: only versions longer than 16 characters are
/// shortened, and the suffix contains eleven characters (not the shell's
/// shorter table-version helper).
pub fn short_version(version: &str) -> String {
    let len = version.chars().count();
    if len > 16 {
        version.chars().skip(len - 11).collect()
    } else {
        version.to_string()
    }
}

pub fn release_game_version(release: &AddonRelease, installation: &WowInstallation) -> String {
    let interface = release
        .interfaces
        .iter()
        .copied()
        .find(|interface| GameFlavor::from_interface(*interface) == installation.flavor)
        .or_else(|| release.interfaces.first().copied());
    if let Some(interface) = interface {
        return format_interface(interface);
    }
    installation
        .game_version
        .as_deref()
        .map(|version| version.split('.').take(3).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| "—".to_string())
}

pub fn dependency_names(addon: &InstalledAddon, all_addons: &[InstalledAddon]) -> Vec<String> {
    addon
        .latest_release
        .as_ref()
        .map(|release| {
            release
                .dependencies
                .iter()
                .map(|id| {
                    all_addons
                        .iter()
                        .find(|candidate| {
                            candidate.source == addon.source
                                && candidate.external_id.as_ref() == Some(id)
                        })
                        .map(|candidate| candidate.name.clone())
                        .unwrap_or_else(|| format!("#{id}"))
                })
                .collect()
        })
        .unwrap_or_default()
}

const EPOCH: &str = "1970-01-01T00:00:00";

/// Newest first, with missing dates at Flutter's `DateTime(0)` epoch.
pub fn sorted_releases(remote: &RemoteAddon) -> Vec<AddonRelease> {
    let mut releases = remote.releases.clone();
    releases.sort_by(|a, b| {
        cmp_iso(
            b.released_at.as_deref().unwrap_or(EPOCH),
            a.released_at.as_deref().unwrap_or(EPOCH),
        )
    });
    releases
}

/// Changelog uses at most four releases and injects the installed release when
/// the remote no longer lists it.
pub fn changelog_releases(addon: &InstalledAddon, remote: &RemoteAddon) -> Vec<AddonRelease> {
    let mut releases = sorted_releases(remote);
    if let Some(installed_id) = addon.installed_release_id.as_deref()
        && !releases.iter().any(|release| release.id == installed_id)
    {
        releases.push(AddonRelease {
            id: installed_id.to_string(),
            version: addon
                .installed_version
                .clone()
                .unwrap_or_else(|| installed_id.to_string()),
            channel: addon.channel,
            download_url: String::new(),
            ..Default::default()
        });
    }
    releases
}

/// Equivalent of `^\s*([-*•]|#+)\s*` followed by Dart's `trim()`.
pub fn clean_changelog_line(line: &str) -> String {
    let mut value = line.trim_start();
    if let Some(first) = value.chars().next()
        && matches!(first, '-' | '*' | '•')
    {
        value = &value[first.len_utf8()..];
        value = value.trim_start();
    } else if value.starts_with('#') {
        value = value.trim_start_matches('#').trim_start();
    }
    value.trim().to_string()
}

pub fn clean_changelog(text: &str) -> Vec<String> {
    text.split('\n')
        .map(clean_changelog_line)
        .filter(|line| !line.is_empty())
        .take(14)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChangelogEntry {
    pub version: String,
    pub channel: ReleaseChannel,
    pub date: Option<String>,
    pub installed: bool,
    pub is_new: bool,
    pub lines: Vec<String>,
}

pub fn changelog_entry(
    addon: &InstalledAddon,
    release: &AddonRelease,
    text: Option<String>,
) -> ChangelogEntry {
    let installed_id = addon.installed_release_id.as_deref();
    ChangelogEntry {
        version: release.version.clone(),
        channel: release.channel,
        date: release.released_at.clone(),
        installed: installed_id == Some(release.id.as_str()),
        is_new: addon
            .latest_release
            .as_ref()
            .map(|latest| latest.id.as_str())
            == Some(release.id.as_str())
            && installed_id != Some(release.id.as_str()),
        lines: clean_changelog(text.as_deref().unwrap_or_default()),
    }
}

async fn load_changelog(
    source: SharedSource,
    addon: InstalledAddon,
    remote: RemoteAddon,
) -> Vec<ChangelogEntry> {
    let mut entries = Vec::new();
    for release in changelog_releases(&addon, &remote).into_iter().take(4) {
        // Individual release-note failures are deliberately swallowed.
        let text = source
            .changelog(&remote.external_id, &release)
            .await
            .ok()
            .flatten();
        entries.push(changelog_entry(&addon, &release, text));
    }
    entries
}

pub fn sorted_alternatives(
    addon: &InstalledAddon,
    priority: &[AddonSourceId],
) -> Vec<AddonAlternative> {
    let mut alternatives = addon.alternatives.clone();
    alternatives.sort_by_key(|alternative| {
        priority
            .iter()
            .position(|source| *source == alternative.source)
            .map(|index| index as isize)
            .unwrap_or(-1)
    });
    alternatives
}

/// Active-source order is retained, each source contributes at most ten
/// results before cross-source deduplication by `RemoteAddon::key()`.
pub fn dedupe_search_results(per_source: Vec<Vec<RemoteAddon>>) -> Vec<RemoteAddon> {
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for list in per_source {
        for remote in list.into_iter().take(10) {
            if seen.insert(remote.key()) {
                results.push(remote);
            }
        }
    }
    results
}

fn release_date_in_timezone<Tz: chrono::TimeZone>(
    date: &str,
    timezone: &Tz,
) -> Option<chrono::NaiveDateTime> {
    chrono::DateTime::parse_from_rfc3339(date)
        .ok()
        .map(|date| date.with_timezone(timezone).naive_local())
        .or_else(|| parse_naive(date))
}

pub fn format_release_date(date: Option<&str>) -> String {
    format_date(date.and_then(|date| release_date_in_timezone(date, &chrono::Local)))
}

#[derive(Default)]
struct RemoteState {
    loading: bool,
    remote: Option<RemoteAddon>,
    error: Option<String>,
    details: Option<AddonDetails>,
    details_loading: bool,
    changelog_loading: bool,
    changelog: Vec<ChangelogEntry>,
    changelog_error: Option<String>,
}

#[derive(Debug)]
enum RemoteEvent {
    Remote {
        generation: u64,
        result: Result<Option<RemoteAddon>, String>,
    },
    Details {
        generation: u64,
        result: Result<AddonDetails, String>,
    },
    Changelog {
        generation: u64,
        entries: Vec<ChangelogEntry>,
    },
}

pub fn generation_is_current(candidate: u64, current: u64) -> bool {
    candidate == current
}

impl RemoteEvent {
    fn generation(&self) -> u64 {
        match self {
            Self::Remote { generation, .. }
            | Self::Details { generation, .. }
            | Self::Changelog { generation, .. } => *generation,
        }
    }
}

pub struct AddonDetailPage {
    installation: WowInstallation,
    controller: AddonsController,
    services: AppServices,
    activity: ActivityLog,
    api: ApiClient,
    cache_dir: PathBuf,
    addon_id: Option<String>,
    remote_key: Option<String>,
    generation: u64,
    assign_generation: u64,
    alternatives_generation: u64,
    tab: DetailTab,
    remote: RemoteState,
    gallery: Option<Entity<ScreenshotGallery>>,
    gallery_key: Option<String>,
    _gallery_subscription: Option<Subscription>,
    lightbox: Option<Entity<ScreenshotLightbox>>,
    _lightbox_subscription: Option<Subscription>,
    assign_dialog: Option<Entity<AssignSourceDialog>>,
    _assign_subscription: Option<Subscription>,
    assigning: bool,
    searching_alternatives: bool,
}

impl EventEmitter<AddonDetailEvent> for AddonDetailPage {}

impl AddonDetailPage {
    pub fn new(
        installation: WowInstallation,
        controller: AddonsController,
        services: AppServices,
        activity: ActivityLog,
        api: ApiClient,
        cache_dir: PathBuf,
    ) -> Self {
        Self {
            installation,
            controller,
            services,
            activity,
            api,
            cache_dir,
            addon_id: None,
            remote_key: None,
            generation: 0,
            assign_generation: 0,
            alternatives_generation: 0,
            tab: DetailTab::Overview,
            remote: RemoteState::default(),
            gallery: None,
            gallery_key: None,
            _gallery_subscription: None,
            lightbox: None,
            _lightbox_subscription: None,
            assign_dialog: None,
            _assign_subscription: None,
            assigning: false,
            searching_alternatives: false,
        }
    }

    /// Root presents these above the entire window, including sidebar and
    /// title bar, matching Flutter's showDialog barrier.
    pub(crate) fn overlays(
        &self,
    ) -> (
        Option<Entity<ScreenshotLightbox>>,
        Option<Entity<AssignSourceDialog>>,
    ) {
        (self.lightbox.clone(), self.assign_dialog.clone())
    }

    fn notify_overlay_change(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.emit(AddonDetailEvent::OverlayChanged);
    }

    pub fn set_installation(
        &mut self,
        installation: WowInstallation,
        controller: AddonsController,
        cx: &mut Context<Self>,
    ) {
        self.clear_detail(cx);
        self.installation = installation;
        self.controller = controller;
        cx.notify();
    }

    pub fn clear_detail(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.addon_id = None;
        self.remote_key = None;
        self.tab = DetailTab::Overview;
        self.remote = RemoteState::default();
        self.clear_overlays();
        cx.notify();
    }

    fn clear_overlays(&mut self) {
        self.assign_generation = self.assign_generation.wrapping_add(1);
        self.alternatives_generation = self.alternatives_generation.wrapping_add(1);
        self.gallery = None;
        self.gallery_key = None;
        self._gallery_subscription = None;
        self.lightbox = None;
        self._lightbox_subscription = None;
        self.assign_dialog = None;
        self._assign_subscription = None;
        self.assigning = false;
        self.searching_alternatives = false;
    }

    /// Called by the root only when installation/addon/source identity changes.
    pub fn sync_addon(
        &mut self,
        addon_id: String,
        remote_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.addon_id.as_deref() == Some(addon_id.as_str()) && self.remote_key == remote_key {
            return;
        }
        let identity_changed = self.addon_id.as_deref() != Some(addon_id.as_str());
        self.addon_id = Some(addon_id);
        self.remote_key = remote_key;
        if identity_changed {
            self.tab = DetailTab::Overview;
            self.clear_overlays();
        }
        self.reload_remote(cx);
        cx.notify();
    }

    fn addon(&self) -> Option<InstalledAddon> {
        let id = self.addon_id.as_deref()?;
        self.controller
            .state()
            .addons
            .into_iter()
            .find(|addon| addon.id == id)
    }

    fn reload_remote(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.remote = RemoteState::default();
        let Some(addon) = self.addon() else {
            return;
        };
        let (Some(source_id), Some(external_id)) = (addon.source, addon.external_id.clone()) else {
            return;
        };
        let registry = self.services.sources();
        let Some(source) = registry
            .get(source_id)
            .cloned()
            .filter(|source| source.is_available())
        else {
            return;
        };
        self.remote.loading = true;
        self.remote.details_loading = true;
        self.remote.changelog_loading = true;
        let flavor = self.installation.flavor;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let result = source
                .get_by_id(&external_id, flavor)
                .await
                .map_err(|error| error.to_string());
            let _ = tx.send(RemoteEvent::Remote {
                generation,
                result: result.clone(),
            });
            let Ok(Some(remote)) = result else {
                return;
            };
            let details_source = source.clone();
            let details_remote = remote.clone();
            let details = async move {
                details_source
                    .details(&details_remote, flavor)
                    .await
                    .map_err(|error| error.to_string())
            };
            let changelog = load_changelog(source, addon, remote);
            let (details, entries) = futures::join!(details, changelog);
            let _ = tx.send(RemoteEvent::Details {
                generation,
                result: details,
            });
            let _ = tx.send(RemoteEvent::Changelog {
                generation,
                entries,
            });
        });
        cx.spawn(async move |weak, cx| {
            while let Some(event) = rx.recv().await {
                let _ = weak.update(cx, |page, cx| page.apply_remote_event(event, cx));
            }
        })
        .detach();
    }

    fn apply_remote_event(&mut self, event: RemoteEvent, cx: &mut Context<Self>) {
        if !generation_is_current(event.generation(), self.generation) {
            return;
        }
        match event {
            RemoteEvent::Remote { result, .. } => {
                self.remote.loading = false;
                match result {
                    Ok(Some(remote)) => self.remote.remote = Some(remote),
                    Ok(None) => {
                        self.remote.remote = None;
                        self.remote.details_loading = false;
                        self.remote.changelog_loading = false;
                    }
                    Err(error) => {
                        self.remote.error = Some(error.clone());
                        self.remote.changelog_error = Some(error);
                        self.remote.details_loading = false;
                        self.remote.changelog_loading = false;
                    }
                }
            }
            RemoteEvent::Details { result, .. } => {
                self.remote.details_loading = false;
                match result {
                    Ok(details) => self.remote.details = Some(details),
                    Err(_) => self.remote.details = None,
                }
            }
            RemoteEvent::Changelog { entries, .. } => {
                self.remote.changelog_loading = false;
                self.remote.changelog = entries;
            }
        }
        cx.notify();
    }

    fn spawn_task(&self, cx: &mut Context<Self>, task: impl Future<Output = ()> + Send + 'static) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        crate::app::runtime().spawn(async move {
            task.await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn update_addon(&self, addon: InstalledAddon, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move { controller.update(&addon).await });
    }

    fn reinstall(&self, addon: InstalledAddon, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move { controller.reinstall(&addon).await });
    }

    fn install_release(
        &self,
        addon: InstalledAddon,
        remote: RemoteAddon,
        release: AddonRelease,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller
                .install(&remote, &release, Some(addon.channel), None)
                .await;
        });
    }

    fn set_channel(&self, addon: InstalledAddon, channel: ReleaseChannel, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(
            cx,
            async move { controller.set_channel(&addon, channel).await },
        );
    }

    fn set_auto_update(&self, addon: InstalledAddon, value: bool, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.set_auto_update(&addon, value).await
        });
    }

    fn set_flag(
        &self,
        addon: InstalledAddon,
        value: bool,
        flag: DetailFlag,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controller.clone();
        let ids = vec![addon.id.clone()];
        self.spawn_task(cx, async move {
            match flag {
                DetailFlag::Pinned => controller.set_pinned(&ids, value).await,
                DetailFlag::Ignored => controller.set_ignored(&ids, value).await,
                DetailFlag::External => controller.set_external(&ids, value).await,
            }
        });
    }

    fn set_primary_source(
        &self,
        addon: InstalledAddon,
        alternative: AddonAlternative,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.set_primary_source(&addon, &alternative).await;
        });
    }

    fn reset_primary_source(&self, addon: InstalledAddon, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(
            cx,
            async move { controller.reset_primary_source(&addon).await },
        );
    }

    fn find_alternatives(&mut self, addon: InstalledAddon, cx: &mut Context<Self>) {
        if self.searching_alternatives {
            return;
        }
        self.searching_alternatives = true;
        let generation = self.alternatives_generation;
        let controller = self.controller.clone();
        let activity = self.activity.clone();
        let name = addon.name.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let count = controller.find_alternatives(&addon).await;
            let _ = tx.send(count);
        });
        cx.spawn(async move |weak, cx| {
            if let Some(count) = rx.recv().await {
                let _ = weak.update(cx, |page, cx| {
                    if !generation_is_current(generation, page.alternatives_generation) {
                        return;
                    }
                    page.searching_alternatives = false;
                    if count == 0 {
                        activity.info(format!("Keine andere Quelle führt {name}."));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn confirm_uninstall(
        &self,
        addon: InstalledAddon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{} deinstallieren?", addon.name);
        let message = format!(
            "Folgende Ordner werden gelöscht:\n\n{}",
            addon
                .folders
                .iter()
                .map(|folder| format!("• {folder}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |_, _, cx| {
            confirmation_dialog(
                cx,
                title.clone().into(),
                message.clone().into(),
                "Deinstallieren".into(),
                true,
                {
                    let weak = weak.clone();
                    let addon = addon.clone();
                    move |_, _, cx| {
                        let _ = weak.update(cx, |page, cx| page.uninstall(addon.clone(), cx));
                        true
                    }
                },
                |_, _, _| true,
            )
        });
    }

    fn uninstall(&self, addon: InstalledAddon, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            controller.uninstall(&addon).await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |_, cx| cx.emit(AddonDetailEvent::Back));
            }
        })
        .detach();
    }

    fn open_assign_dialog(
        &mut self,
        addon: InstalledAddon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let registry = self.services.sources();
        let dialog = cx.new(|cx| {
            AssignSourceDialog::new(
                window,
                addon.clone(),
                self.installation.flavor,
                registry,
                cx,
            )
        });
        let query = addon.name.clone();
        dialog.update(cx, |dialog, cx| dialog.start_search(query, cx));
        self._assign_subscription = Some(cx.subscribe(&dialog, |page, _, event, cx| match event {
            AssignSourceEvent::Close => {
                page.assign_generation = page.assign_generation.wrapping_add(1);
                page.assign_dialog = None;
                page._assign_subscription = None;
                page.assigning = false;
                page.notify_overlay_change(cx);
            }
            AssignSourceEvent::Selected(remote) => {
                page.assign_source(remote.as_ref().clone(), cx);
            }
        }));
        self.assign_dialog = Some(dialog);
        self.notify_overlay_change(cx);
    }

    fn assign_source(&mut self, remote: RemoteAddon, cx: &mut Context<Self>) {
        let Some(addon) = self.addon() else {
            return;
        };
        if self.assigning {
            return;
        }
        self.assigning = true;
        let generation = self.assign_generation;
        if let Some(dialog) = &self.assign_dialog {
            dialog.update(cx, |dialog, cx| dialog.set_assigning(true, cx));
        }
        let controller = self.controller.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            controller.assign_source(&addon, &remote).await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |page, cx| {
                    if !generation_is_current(generation, page.assign_generation) {
                        return;
                    }
                    page.assigning = false;
                    page.assign_dialog = None;
                    page._assign_subscription = None;
                    page.notify_overlay_change(cx);
                });
            }
        })
        .detach();
    }

    fn open_lightbox(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gallery) = &self.gallery else {
            return;
        };
        let (urls, source_label) = gallery.read(cx).lightbox_model();
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let lightbox =
            cx.new(|cx| ScreenshotLightbox::new(urls, source_label, index, api, cache_dir, cx));
        let focus_handle = lightbox.read(cx).focus_handle();
        focus_handle.focus(window, cx);
        self._lightbox_subscription = Some(cx.subscribe(&lightbox, |page, _, event, cx| {
            let LightboxEvent::Close(index) = event;
            if let Some(gallery) = &page.gallery {
                gallery.update(cx, |gallery, cx| gallery.set_index(*index, cx));
            }
            page.lightbox = None;
            page._lightbox_subscription = None;
            page.notify_overlay_change(cx);
        }));
        self.lightbox = Some(lightbox);
        self.notify_overlay_change(cx);
    }

    fn sync_gallery(
        &mut self,
        addon: &InstalledAddon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screenshots = self
            .remote
            .details
            .as_ref()
            .map(|details| details.screenshots.clone())
            .unwrap_or_default();
        let key = if addon.is_managed() && !screenshots.is_empty() {
            Some(format!("{}:{screenshots:?}", addon.id))
        } else {
            None
        };
        if self.gallery_key == key {
            return;
        }
        self.gallery_key = key;
        let had_lightbox = self.lightbox.is_some();
        self.lightbox = None;
        self._lightbox_subscription = None;
        if self.gallery_key.is_none() {
            self.gallery = None;
            self._gallery_subscription = None;
            if had_lightbox {
                self.notify_overlay_change(cx);
            }
            return;
        }
        let gallery = cx.new(|_| {
            ScreenshotGallery::new(
                screenshots,
                addon
                    .source
                    .map(|source| source.label())
                    .unwrap_or("Website")
                    .to_string(),
                self.api.clone(),
                self.cache_dir.clone(),
            )
        });
        self._gallery_subscription =
            Some(
                cx.subscribe_in(&gallery, window, |page, _, event, window, cx| {
                    let GalleryEvent::OpenLightbox(index) = event;
                    page.open_lightbox(*index, window, cx);
                }),
            );
        self.gallery = Some(gallery);
        if had_lightbox {
            self.notify_overlay_change(cx);
        }
    }

    fn render_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.controller.state();
        let addon = self
            .addon_id
            .as_deref()
            .and_then(|id| state.addons.iter().find(|addon| addon.id == id).cloned());
        let Some(addon) = addon else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(current_design(cx).tokens.muted)
                        .child("Addon nicht mehr vorhanden."),
                )
                .into_any_element();
        };
        self.sync_gallery(&addon, window, cx);
        let settings = self.services.settings();
        let tokens = current_design(cx).tokens;
        let accents = Accents::new();
        let queued = state.queued(&addon.id).cloned();
        let managed = addon.is_managed();
        let active_tab = if managed {
            self.tab
        } else {
            DetailTab::Overview
        };
        let tab_content = match active_tab {
            DetailTab::Overview => self.render_overview(&addon, &state, cx, &tokens, &accents),
            DetailTab::Changelog => self.render_changelog(cx, &tokens, &accents),
            DetailTab::Versions => self.render_versions(&addon, &state, cx, &tokens, &accents),
        };
        let main_card = card(
            div()
                .flex()
                .flex_col()
                .child(self.render_tabs(managed, active_tab, cx, &tokens, &accents))
                .child(tab_content),
            cx,
        );
        let mut sidebar = div()
            .w(px(320.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(self.render_manage(&addon, &settings, cx, &tokens, &accents));
        if managed {
            sidebar = sidebar
                .child(self.render_sources(&addon, &settings, cx, &tokens, &accents))
                .child(compatibility_card(
                    &settings.installations,
                    self.installation.flavor,
                    self.remote
                        .details
                        .as_ref()
                        .and_then(|details| details.flavors.as_deref()),
                    cx,
                ));
        }
        let scroll = div()
            .id("detail-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(16.0))
                    .px(px(28.0))
                    .pt(px(20.0))
                    .pb(px(28.0))
                    .child(
                        div()
                            .id("detail-back")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .self_start()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.muted)
                            .hover(|style| style.text_color(tokens.fg))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(AddonDetailEvent::Back);
                            }))
                            .child(Icon::new(IconName::ChevronLeft).with_size(px(18.0)))
                            .child("Meine Addons"),
                    )
                    .child(self.render_header(
                        &addon,
                        queued.as_ref(),
                        window,
                        cx,
                        &tokens,
                        &accents,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(16.0))
                            .w_full()
                            .child(div().flex_1().min_w_0().child(main_card))
                            .child(sidebar),
                    ),
            );
        scroll.into_any_element()
    }

    fn render_header(
        &self,
        addon: &InstalledAddon,
        queued: Option<&QueueItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let thumbnail_url = addon.thumbnail_url.clone();
        let thumbnail_name = addon.name.clone();
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let thumbnail_key = format!(
            "detail-thumbnail-{}-{}",
            addon.id,
            thumbnail_url.as_deref().unwrap_or_default()
        );
        let thumbnail = window.use_keyed_state(thumbnail_key, cx, |window, cx| {
            Thumbnail::new(thumbnail_url, thumbnail_name, api, cache_dir, window, cx)
                .with_size(56.0)
        });
        let source = source_badge(addon, tokens, accents);
        let (status, tone) = status_pill(addon);
        let mut header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(16.0))
            .w_full()
            .child(thumbnail)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(24.0))
                            .line_height(relative(1.25))
                            .font_weight(FontWeight::BOLD)
                            .text_color(tokens.fg)
                            .child(addon.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(10.0))
                            .children(addon.author.clone().map(|author| {
                                div()
                                    .max_w(px(260.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .text_color(tokens.muted)
                                    .child(author)
                                    .into_any_element()
                            }))
                            .child(badge_with_colors(
                                source.label,
                                source.foreground,
                                source.background,
                            ))
                            .child(render_status_pill(status, tone, cx)),
                    ),
            );
        let mut actions = div().flex().items_center().flex_wrap().gap(px(8.0));
        if addon.website_url.is_some() {
            let needs_website = addon.update_needs_website();
            let source_label = addon
                .source
                .map(|source| source.label())
                .unwrap_or("Website");
            let label = if needs_website {
                format!("Update auf {source_label} laden")
            } else {
                format!("Auf {source_label} öffnen")
            };
            let button = button(
                "detail-website",
                label,
                if needs_website {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Outline
                },
                false,
                cx,
            )
            .icon(Icon::new(IconName::ExternalLink).with_size(px(16.0)))
            .when(needs_website, |this| this.tooltip(WEBSITE_ONLY_MESSAGE))
            .on_click(cx.listener({
                let addon = addon.clone();
                move |_, _, _, cx| {
                    cx.emit(AddonDetailEvent::OpenWebsite(Box::new(addon.clone())));
                }
            }));
            actions = actions.child(button);
        }
        if addon.has_update() && !addon.update_needs_website() && queued.is_none() {
            if let Some(latest) = &addon.latest_release {
                actions = actions.child(
                    button(
                        "detail-update",
                        format!("Auf {} aktualisieren", short_version(&latest.version)),
                        ButtonKind::Primary,
                        false,
                        cx,
                    )
                    .icon(Icon::new(IconName::Download).with_size(px(16.0)))
                    .on_click(cx.listener({
                        let addon = addon.clone();
                        move |page, _, _, cx| page.update_addon(addon.clone(), cx)
                    })),
                );
            }
        }
        if let Some(queued) = queued {
            actions = actions.child(div().w(px(160.0)).child(progress_with_style(
                "detail-progress",
                Some(queued.progress as f32),
                4.0,
                accents.blue.into(),
                cx,
            )));
        }
        header = header.child(actions);
        header.into_any_element()
    }

    fn render_tabs(
        &self,
        managed: bool,
        current: DetailTab,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let mut tabs = vec![DetailTab::Overview];
        if managed {
            tabs.extend([DetailTab::Changelog, DetailTab::Versions]);
        }
        let mut row = div()
            .flex()
            .w_full()
            .px(px(12.0))
            .border_b_1()
            .border_color(tokens.border);
        for tab in tabs {
            let selected = tab == current;
            row = row.child(
                div()
                    .id(format!("detail-tab-{:?}", tab))
                    .mr(px(4.0))
                    .px(px(10.0))
                    .py(px(12.0))
                    .border_b_2()
                    .border_color(if selected {
                        accents.orange
                    } else {
                        fl(0x00000000)
                    })
                    .text_size(px(13.0))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected { tokens.fg } else { tokens.muted })
                    .hover(|style| style.text_color(tokens.fg))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.tab = tab;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }
        row.into_any_element()
    }

    fn render_overview(
        &self,
        addon: &InstalledAddon,
        state: &AddonsState,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        _accents: &Accents,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().w_full().gap(px(16.0)).p(px(20.0));
        if addon.is_managed() {
            let screenshots = self
                .remote
                .details
                .as_ref()
                .map(|details| details.screenshots.as_slice())
                .unwrap_or_default();
            body = body.child(if self.remote.details_loading {
                screenshot_placeholder(true, cx)
            } else if screenshots.is_empty() {
                no_screenshots(
                    addon
                        .source
                        .map(|source| source.label())
                        .unwrap_or("Website"),
                    cx,
                )
            } else if let Some(gallery) = &self.gallery {
                gallery.clone().into_any_element()
            } else {
                screenshot_placeholder(false, cx)
            });
        }
        body = body.child(description_body(
            self.remote.details.as_ref(),
            self.remote.details_loading,
            addon.summary.as_deref(),
            cx,
        ));
        let downloads = if let Some(remote) = &self.remote.remote {
            remote
                .download_count
                .map(|count| format_count(Some(count)))
                .unwrap_or_else(|| "—".to_string())
        } else if self.remote.loading {
            "…".to_string()
        } else {
            "—".to_string()
        };
        body = body.child(
            div()
                .flex()
                .w_full()
                .overflow_hidden()
                .rounded(px(6.0))
                .border_1()
                .border_color(tokens.border)
                .bg(tokens.border)
                .gap(px(1.0))
                .child(stat_cell(
                    "INSTALLIERT",
                    short_version(addon.installed_version.as_deref().unwrap_or("—")),
                    tokens,
                ))
                .child(stat_cell("DOWNLOADS", downloads, tokens))
                .child(stat_cell(
                    "SPIELVERSION",
                    game_version_of(addon, &self.installation),
                    tokens,
                )),
        );
        body = body
            .child(caps("ORDNER IN INTERFACE/ADDONS", tokens))
            .child(
                div().flex().flex_wrap().gap(px(6.0)).children(
                    addon
                        .folders
                        .iter()
                        .map(|folder| folder_chip(folder.clone(), tokens, false)),
                ),
            );
        let dependencies = dependency_names(addon, &state.addons);
        if !dependencies.is_empty() {
            body = body.child(caps("ABHÄNGIGKEITEN", tokens)).child(
                div().flex().flex_wrap().gap(px(6.0)).children(
                    dependencies
                        .into_iter()
                        .map(|dependency| folder_chip(dependency, tokens, true)),
                ),
            );
        }
        body.into_any_element()
    }

    fn render_changelog(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        _accents: &Accents,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .px(px(20.0))
            .pt(px(8.0))
            .pb(px(20.0));
        if self.remote.changelog_loading {
            return body
                .py(px(24.0))
                .child(progress("changelog-loading", None, cx))
                .into_any_element();
        }
        if let Some(error) = &self.remote.changelog_error {
            return body
                .py(px(16.0))
                .child(muted_text(error.clone(), tokens))
                .into_any_element();
        }
        if self.remote.changelog.is_empty() {
            return body
                .py(px(16.0))
                .child(muted_text("Kein Changelog verfügbar.".to_string(), tokens))
                .into_any_element();
        }
        let len = self.remote.changelog.len();
        for (index, entry) in self.remote.changelog.iter().enumerate() {
            let mut header = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg)
                        .child(entry.version.clone()),
                )
                .child(muted_text(
                    format_release_date(entry.date.as_deref()),
                    tokens,
                ));
            if entry.is_new {
                header = header.child(badge("NEU", BadgeTone::Orange, cx));
            }
            if entry.installed {
                header = header.child(badge("INSTALLIERT", BadgeTone::Green, cx));
            }
            let mut section = div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(8.0))
                .py(px(14.0))
                .child(header);
            if entry.lines.is_empty() {
                section = section.child(muted_text("Keine Release-Notes.".to_string(), tokens));
            } else {
                for line in &entry.lines {
                    section = section.child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(tokens.muted)
                                    .child("–"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .whitespace_normal()
                                    .text_size(px(13.0))
                                    .line_height(relative(1.55))
                                    .text_color(tokens.fg2)
                                    .child(line.clone()),
                            ),
                    );
                }
            }
            body = body.child(
                div()
                    .w_full()
                    .when(index + 1 < len, |this| {
                        this.border_b_1().border_color(tokens.border)
                    })
                    .child(section),
            );
        }
        body.into_any_element()
    }

    fn render_versions(
        &self,
        addon: &InstalledAddon,
        state: &AddonsState,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        if self.remote.loading {
            return div()
                .p(px(20.0))
                .child(progress("versions-loading", None, cx))
                .into_any_element();
        }
        if let Some(error) = &self.remote.error {
            return div()
                .p(px(20.0))
                .child(muted_text(error.clone(), tokens))
                .into_any_element();
        }
        let Some(remote) = &self.remote.remote else {
            return div()
                .p(px(20.0))
                .child(muted_text(
                    format!(
                        "Keine Versionen für {} gefunden.",
                        self.installation.flavor.label()
                    ),
                    tokens,
                ))
                .into_any_element();
        };
        let releases = sorted_releases(remote);
        if releases.is_empty() {
            return div()
                .p(px(20.0))
                .child(muted_text(
                    format!(
                        "Keine Versionen für {} gefunden.",
                        self.installation.flavor.label()
                    ),
                    tokens,
                ))
                .into_any_element();
        }
        let installing = state.installing.contains_key(&remote.key());
        let blue_hover = accents.blue_hover;
        let mut table = div().flex().flex_col().w_full().child(version_row(
            vec![
                plain_cell("VERSION", tokens, true),
                plain_cell("KANAL", tokens, true),
                plain_cell("DATUM", tokens, true),
                plain_cell("SPIEL", tokens, true),
                div().into_any_element(),
            ],
            tokens,
        ));
        for release in releases {
            let installed = addon.installed_release_id.as_deref() == Some(release.id.as_str());
            let trailing = if installed {
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accents.green)
                    .child("Installiert")
                    .into_any_element()
            } else {
                div()
                    .id(format!("install-release-{}", release.id))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accents.blue)
                    .opacity(if installing { 0.45 } else { 1.0 })
                    .hover(move |style| style.text_color(blue_hover))
                    .on_click(cx.listener({
                        let addon = addon.clone();
                        let remote = remote.clone();
                        let release = release.clone();
                        move |page, _, _, cx| {
                            if !installing {
                                page.install_release(
                                    addon.clone(),
                                    remote.clone(),
                                    release.clone(),
                                    cx,
                                );
                            }
                        }
                    }))
                    .child("Installieren")
                    .into_any_element()
            };
            table = table.child(version_row(
                vec![
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(tokens.fg)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(release.version.clone())
                        .into_any_element(),
                    channel_badge(release.channel, cx),
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(tokens.fg2)
                        .child(format_release_date(release.released_at.as_deref()))
                        .into_any_element(),
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(tokens.fg2)
                        .child(release_game_version(&release, &self.installation))
                        .into_any_element(),
                    trailing,
                ],
                tokens,
            ));
        }
        table.into_any_element()
    }

    fn render_manage(
        &self,
        addon: &InstalledAddon,
        settings: &AppSettings,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        _accents: &Accents,
    ) -> AnyElement {
        let managed = addon.is_managed();
        let channel_weak = cx.entity().downgrade();
        let channel_addon = addon.clone();
        let mut content = div().flex().flex_col().w_full().child(
            div()
                .px(px(18.0))
                .pt(px(14.0))
                .pb(px(10.0))
                .child(caps("VERWALTUNG", tokens)),
        );
        if managed {
            content = content
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(18.0))
                        .pb(px(14.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.fg)
                                .child("Release-Kanal"),
                        )
                        .child(segmented(
                            "detail-channel",
                            vec![
                                (ReleaseChannel::Stable, "Stable".into()),
                                (ReleaseChannel::Beta, "Beta".into()),
                                (ReleaseChannel::Alpha, "Alpha".into()),
                            ],
                            addon.channel,
                            move |channel, _, cx| {
                                let _ = channel_weak.update(cx, |page, cx| {
                                    page.set_channel(channel_addon.clone(), channel, cx);
                                });
                            },
                            cx,
                        )),
                )
                .child(toggle_row(
                    "detail-auto-update",
                    "Automatisch aktualisieren",
                    if settings.auto_update {
                        "Folgt der globalen Einstellung"
                    } else {
                        "Global deaktiviert"
                    },
                    addon.auto_update,
                    tokens,
                    cx.listener({
                        let addon = addon.clone();
                        move |page, value: &bool, _, cx| {
                            page.set_auto_update(addon.clone(), *value, cx);
                        }
                    }),
                    cx,
                ))
                .child(toggle_row(
                    "detail-pinned",
                    "Version pinnen",
                    &format!(
                        "Bleibt auf {}",
                        short_version(addon.installed_version.as_deref().unwrap_or("—"))
                    ),
                    addon.pinned,
                    tokens,
                    cx.listener({
                        let addon = addon.clone();
                        move |page, value: &bool, _, cx| {
                            page.set_flag(addon.clone(), *value, DetailFlag::Pinned, cx);
                        }
                    }),
                    cx,
                ));
        } else if addon
            .folders
            .first()
            .is_some_and(|folder| !is_known_external_addon(folder))
        {
            content = content.child(toggle_row(
                "detail-external",
                "Extern verwaltet",
                "Nur per Abo oder externer Software erhältlich",
                addon.external,
                tokens,
                cx.listener({
                    let addon = addon.clone();
                    move |page, value: &bool, _, cx| {
                        page.set_flag(addon.clone(), *value, DetailFlag::External, cx);
                    }
                }),
                cx,
            ));
        }
        content = content.child(toggle_row(
            "detail-ignored",
            "Ignorieren",
            "Keine Update-Hinweise",
            addon.ignored,
            tokens,
            cx.listener({
                let addon = addon.clone();
                move |page, value: &bool, _, cx| {
                    page.set_flag(addon.clone(), *value, DetailFlag::Ignored, cx);
                }
            }),
            cx,
        ));
        let assign = button(
            "detail-assign-source",
            if managed {
                "Andere Quelle zuordnen"
            } else {
                "Quelle zuordnen"
            },
            if managed {
                ButtonKind::Outline
            } else {
                ButtonKind::Blue
            },
            false,
            cx,
        )
        .icon(Icon::new(IconName::Link).with_size(px(16.0)))
        .w_full()
        .on_click(cx.listener({
            let addon = addon.clone();
            move |page, _, window, cx| page.open_assign_dialog(addon.clone(), window, cx)
        }));
        let actions = div().flex().flex_col().gap(px(8.0)).child(assign).child(
            div()
                .flex()
                .gap(px(8.0))
                .children(if managed {
                    Some(
                        button(
                            "detail-reinstall",
                            "Neu installieren",
                            ButtonKind::Outline,
                            false,
                            cx,
                        )
                        .flex_1()
                        .on_click(cx.listener({
                            let addon = addon.clone();
                            move |page, _, _, cx| page.reinstall(addon.clone(), cx)
                        }))
                        .into_any_element(),
                    )
                } else {
                    None
                })
                .child(
                    button(
                        "detail-uninstall",
                        "Deinstallieren",
                        ButtonKind::Danger,
                        false,
                        cx,
                    )
                    .icon(Icon::new(IconName::Trash).with_size(px(16.0)))
                    .flex_1()
                    .on_click(cx.listener({
                        let addon = addon.clone();
                        move |page, _, window, cx| page.confirm_uninstall(addon.clone(), window, cx)
                    })),
                ),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(card(content, cx))
            .child(actions)
            .into_any_element()
    }

    fn render_sources(
        &self,
        addon: &InstalledAddon,
        settings: &AppSettings,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let mut content = div().flex().flex_col().w_full().child(
            div()
                .px(px(18.0))
                .pt(px(14.0))
                .pb(px(10.0))
                .child(caps("QUELLEN", tokens)),
        );
        if let Some(source) = addon.source {
            let label = if addon.manual_source {
                "PRIMÄR · FEST"
            } else {
                "PRIMÄR"
            };
            let tooltip = if addon.manual_source {
                "Von dir gewählt; wird nicht automatisch gewechselt"
            } else {
                "Automatisch gewählt"
            };
            let trailing = with_tooltip(
                div()
                    .id("detail-primary-source")
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tokens.fg)
                    .child(label),
                tooltip,
            )
            .into_any_element();
            content = content.child(source_row(
                source,
                addon.downloads_allowed,
                trailing,
                tokens,
                accents,
                cx,
            ));
        }
        for alternative in sorted_alternatives(addon, &settings.source_priority) {
            let trailing = small_button(
                format!("primary-{}", alternative.key()),
                "Als primär",
                ButtonKind::Outline,
                false,
                cx,
            )
            .tooltip(format!(
                "Updates künftig von {} laden",
                alternative.source.label()
            ))
            .on_click(cx.listener({
                let addon = addon.clone();
                let alternative = alternative.clone();
                move |page, _, _, cx| {
                    page.set_primary_source(addon.clone(), alternative.clone(), cx);
                }
            }))
            .into_any_element();
            content = content.child(source_row(
                alternative.source,
                alternative.downloads_allowed,
                trailing,
                tokens,
                accents,
                cx,
            ));
        }
        let mut search_row = div()
            .flex()
            .gap(px(8.0))
            .px(px(18.0))
            .pt(px(4.0))
            .pb(px(14.0))
            .child(
                small_button(
                    "detail-find-alternatives",
                    if self.searching_alternatives {
                        "Suche …"
                    } else {
                        "Andere Quellen suchen"
                    },
                    ButtonKind::Outline,
                    self.searching_alternatives,
                    cx,
                )
                .icon(Icon::new(IconName::Search).with_size(px(14.0)))
                .flex_1()
                .on_click(cx.listener({
                    let addon = addon.clone();
                    move |page, _, _, cx| page.find_alternatives(addon.clone(), cx)
                })),
            );
        if addon.manual_source {
            search_row = search_row.child(
                small_button(
                    "detail-reset-primary",
                    "Automatisch",
                    ButtonKind::Outline,
                    false,
                    cx,
                )
                .tooltip("Festlegung aufheben. Die aktuelle Quelle bleibt; erlaubt sie nur Downloads über die Website, wechselt WoW Butler automatisch zur nächsten Quelle in der Reihenfolge der Einstellungen.")
                .on_click(cx.listener({
                    let addon = addon.clone();
                    move |page, _, _, cx| page.reset_primary_source(addon.clone(), cx)
                })),
            );
        }
        content = content.child(search_row);
        card(content, cx)
    }
}

#[derive(Clone, Copy)]
enum DetailFlag {
    Pinned,
    Ignored,
    External,
}

#[derive(Clone, Debug)]
enum AssignSourceEvent {
    Close,
    Selected(Box<RemoteAddon>),
}

/// 540×520 source picker with a 350ms debounce, immediate Enter submission,
/// parallel active-source searches and generation-guarded results.
pub struct AssignSourceDialog {
    addon: InstalledAddon,
    flavor: GameFlavor,
    sources: Vec<SharedSource>,
    search: Entity<InputState>,
    _search_subscription: Option<Subscription>,
    query: String,
    results: Vec<RemoteAddon>,
    loading: bool,
    assigning: bool,
    generation: u64,
}

impl EventEmitter<AssignSourceEvent> for AssignSourceDialog {}

impl AssignSourceDialog {
    fn new(
        window: &mut Window,
        addon: InstalledAddon,
        flavor: GameFlavor,
        registry: SourceRegistry,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = addon.name.clone();
        let search = crate::design::input_state(
            window,
            cx,
            query.clone().into(),
            "Suche in allen aktiven Quellen…".into(),
            false,
        );
        let subscription = cx.subscribe(&search, |dialog, state, event, cx| {
            let value = state.read(cx).value().to_string();
            match event {
                InputEvent::Change => {
                    dialog.query = value.clone();
                    dialog.schedule_search(value, cx);
                }
                InputEvent::PressEnter { .. } => {
                    dialog.query = value.clone();
                    dialog.start_search(value, cx);
                }
                _ => {}
            }
        });
        Self {
            addon,
            flavor,
            sources: registry.active(),
            search,
            _search_subscription: Some(subscription),
            query,
            results: Vec::new(),
            loading: false,
            assigning: false,
            generation: 0,
        }
    }

    fn set_assigning(&mut self, assigning: bool, cx: &mut Context<Self>) {
        self.assigning = assigning;
        cx.notify();
    }

    fn schedule_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(350))
                .await;
            let _ = weak.update(cx, |dialog, cx| {
                if generation_is_current(generation, dialog.generation) {
                    dialog.start_search(query, cx);
                }
            });
        })
        .detach();
    }

    fn start_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let query = query.trim().to_string();
        self.query = query.clone();
        if query.is_empty() {
            self.results.clear();
            self.loading = false;
            cx.notify();
            return;
        }
        self.loading = true;
        cx.notify();
        let flavor = self.flavor;
        let sources = self.sources.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let per_source = join_all(sources.into_iter().map(|source| {
                let query = query.clone();
                async move { source.search(&query, flavor).await.unwrap_or_default() }
            }))
            .await;
            let _ = tx.send((generation, dedupe_search_results(per_source)));
        });
        cx.spawn(async move |weak, cx| {
            if let Some((generation, results)) = rx.recv().await {
                let _ = weak.update(cx, |dialog, cx| {
                    if !generation_is_current(generation, dialog.generation) {
                        return;
                    }
                    dialog.loading = false;
                    dialog.results = results;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn render_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = current_design(cx).tokens;
        let accents = Accents::new();
        let mut results = div()
            .id("assign-results")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .gap(px(2.0));
        if self.loading {
            results = results.items_center().justify_center().child(
                Spinner::new()
                    .with_size(px(22.0))
                    .color(tokens.muted.into()),
            );
        } else if self.results.is_empty() {
            results = results
                .items_center()
                .justify_center()
                .child(muted_text("Keine Treffer.".to_string(), &tokens));
        } else {
            for remote in &self.results {
                let version = remote
                    .latest_for(self.addon.channel)
                    .or_else(|| remote.releases.first())
                    .map(|release| release.version.clone())
                    .unwrap_or_else(|| "—".to_string());
                let row = div()
                    .id(format!("assign-result-{}", remote.key()))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .hover(|style| style.bg(tokens.hover))
                    .on_click(cx.listener({
                        let remote = remote.clone();
                        move |dialog, _, _, cx| {
                            if !dialog.assigning {
                                cx.emit(AssignSourceEvent::Selected(Box::new(remote.clone())));
                            }
                        }
                    }))
                    .child(div().w(px(84.0)).flex_none().child(source_badge_for_id(
                        remote.source,
                        &tokens,
                        &accents,
                        cx,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.fg)
                                    .child(remote.name.clone()),
                            )
                            .children(remote.author.clone().map(|author| {
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0))
                                    .text_color(tokens.muted)
                                    .child(author)
                                    .into_any_element()
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(tokens.muted)
                            .child(version),
                    );
                results = results.child(row);
            }
        }
        div()
            .id("assign-source-overlay")
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(fl(0xB30B1120))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(AssignSourceEvent::Close)))
            .child(
                div()
                    .id("assign-source-dialog")
                    .w(px(540.0))
                    .h(px(520.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(18.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(tokens.border)
                    .bg(tokens.surface)
                    .shadow(vec![BoxShadow {
                        color: fl(0x400F172A).into(),
                        offset: point(px(0.0), px(12.0)),
                        blur_radius: px(30.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(tokens.fg)
                            .child("Quelle zuordnen"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(tokens.muted)
                            .child(format!(
                                "„{}\" wird mit dem gewählten Treffer verknüpft – ohne Neuinstallation.",
                                self.addon.name
                            )),
                    )
                    .child(div().h(px(8.0)))
                    .child(search_input(&self.search, cx))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(tokens.muted)
                            .child("GitHub-Addons: owner/repo oder Repository-URL einfügen."),
                    )
                    .child(div().h(px(6.0)))
                    .child(results),
            )
            .into_any_element()
    }
}

impl Render for AddonDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_page(window, cx)
    }
}

impl Render for AssignSourceDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_dialog(cx)
    }
}

fn muted_text(text: String, tokens: &Tokens) -> AnyElement {
    div()
        .whitespace_normal()
        .text_size(px(13.0))
        .text_color(tokens.muted)
        .child(text)
        .into_any_element()
}

fn channel_badge(channel: ReleaseChannel, cx: &App) -> AnyElement {
    let tone = match channel {
        ReleaseChannel::Stable => BadgeTone::Green,
        ReleaseChannel::Beta => BadgeTone::Blue,
        ReleaseChannel::Alpha => BadgeTone::Amber,
    };
    badge(channel.label().to_uppercase(), tone, cx)
}

fn plain_cell(text: &'static str, tokens: &Tokens, header: bool) -> AnyElement {
    div()
        .text_size(px(if header { 10.0 } else { 12.0 }))
        .font_weight(if header {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if header { tokens.muted } else { tokens.fg2 })
        .child(text)
        .into_any_element()
}

fn stat_cell(label: &'static str, value: String, tokens: &Tokens) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .px(px(14.0))
        .py(px(12.0))
        .bg(tokens.surface)
        .child(caps(label, tokens))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(FONT_MONO)
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg)
                .child(value),
        )
        .into_any_element()
}

fn folder_chip(label: String, tokens: &Tokens, outlined: bool) -> AnyElement {
    div()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .when(outlined, |this| this.border_1().border_color(tokens.border))
        .when(!outlined, |this| this.bg(tokens.chip))
        .when(outlined, |this| {
            this.text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg2)
        })
        .when(!outlined, |this| {
            this.font_family(FONT_MONO)
                .text_size(px(12.0))
                .text_color(tokens.fg2)
        })
        .child(label)
        .into_any_element()
}

fn version_row(cells: Vec<AnyElement>, tokens: &Tokens) -> AnyElement {
    let mut cells = cells.into_iter();
    let version = cells.next().unwrap_or_else(|| div().into_any_element());
    let channel = cells.next().unwrap_or_else(|| div().into_any_element());
    let date = cells.next().unwrap_or_else(|| div().into_any_element());
    let game = cells.next().unwrap_or_else(|| div().into_any_element());
    let trailing = cells.next().unwrap_or_else(|| div().into_any_element());
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .w_full()
        .px(px(20.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(tokens.border)
        .child(div().flex_1().min_w_0().child(version))
        .child(div().w(px(80.0)).flex_none().child(channel))
        .child(div().w(px(90.0)).flex_none().child(date))
        .child(div().w(px(70.0)).flex_none().child(game))
        .child(
            div()
                .w(px(100.0))
                .flex_none()
                .flex()
                .justify_end()
                .child(trailing),
        )
        .into_any_element()
}

fn toggle_row(
    id: &'static str,
    label: &'static str,
    hint: &str,
    value: bool,
    tokens: &Tokens,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(18.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(tokens.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.fg)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.muted)
                        .child(hint.to_string()),
                ),
        )
        .child(
            toggle(id, value, cx)
                .accessibility_label(label)
                .on_change(on_change),
        )
        .into_any_element()
}

fn source_badge_for_id(
    source: AddonSourceId,
    tokens: &Tokens,
    accents: &Accents,
    _cx: &App,
) -> AnyElement {
    let addon = InstalledAddon {
        source: Some(source),
        ..Default::default()
    };
    let badge = source_badge(&addon, tokens, accents);
    badge_with_colors(badge.label, badge.foreground, badge.background)
}

fn source_row(
    source: AddonSourceId,
    downloads_allowed: bool,
    trailing: AnyElement,
    tokens: &Tokens,
    accents: &Accents,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(18.0))
        .pb(px(10.0))
        .child(
            div()
                .w(px(84.0))
                .flex_none()
                .child(source_badge_for_id(source, tokens, accents, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .text_color(tokens.muted)
                .child(if downloads_allowed {
                    "Download in der App"
                } else {
                    "Nur über Website"
                }),
        )
        .child(trailing)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        changelog_entry, changelog_releases, clean_changelog, clean_changelog_line,
        dedupe_search_results, dependency_names, format_release_date, generation_is_current,
        release_date_in_timezone, release_game_version, short_version, sorted_alternatives,
        sorted_releases,
    };
    use wow_butler_core::models::{
        AddonAlternative, AddonRelease, AddonSourceId, GameFlavor, InstalledAddon, ReleaseChannel,
        RemoteAddon, WowClientType, WowInstallation,
    };

    fn release(id: &str, version: &str, date: Option<&str>) -> AddonRelease {
        AddonRelease {
            id: id.to_string(),
            version: version.to_string(),
            released_at: date.map(str::to_string),
            ..Default::default()
        }
    }

    fn remote_with(releases: Vec<AddonRelease>) -> RemoteAddon {
        RemoteAddon {
            source: AddonSourceId::CurseForge,
            external_id: "remote".to_string(),
            name: "Remote".to_string(),
            releases,
            ..Default::default()
        }
    }

    fn installation(flavor: GameFlavor) -> WowInstallation {
        WowInstallation {
            id: "installation".to_string(),
            label: "Test".to_string(),
            client_path: "/example.invalid".to_string(),
            client_type: WowClientType::Retail,
            flavor,
            game_version: Some("11.2.5.12345".to_string()),
        }
    }

    #[test]
    fn detail_shortening_uses_the_last_eleven_chars_only_above_sixteen() {
        assert_eq!(short_version("1234567890123456"), "1234567890123456");
        assert_eq!(short_version("12345678901234567"), "78901234567");
        assert_eq!(short_version("1.0.0"), "1.0.0");
    }

    #[test]
    fn release_game_version_prefers_the_installation_flavor() {
        let installation = installation(GameFlavor::Retail);
        let matching = AddonRelease {
            interfaces: vec![11507, 110200],
            ..Default::default()
        };
        assert_eq!(release_game_version(&matching, &installation), "11.2.0");
        let fallback = AddonRelease {
            interfaces: vec![11507],
            ..Default::default()
        };
        assert_eq!(release_game_version(&fallback, &installation), "1.15.7");
        assert_eq!(
            release_game_version(&AddonRelease::default(), &installation),
            "11.2.5"
        );
    }

    #[test]
    fn dependencies_resolve_only_within_the_same_source() {
        let addon = InstalledAddon {
            source: Some(AddonSourceId::CurseForge),
            latest_release: Some(AddonRelease {
                dependencies: vec!["1".to_string(), "2".to_string(), "3".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let all = vec![
            InstalledAddon {
                name: "One".to_string(),
                source: Some(AddonSourceId::CurseForge),
                external_id: Some("1".to_string()),
                ..Default::default()
            },
            InstalledAddon {
                name: "Two".to_string(),
                source: Some(AddonSourceId::CurseForge),
                external_id: Some("2".to_string()),
                ..Default::default()
            },
            InstalledAddon {
                name: "Wrong source".to_string(),
                source: Some(AddonSourceId::Wago),
                external_id: Some("3".to_string()),
                ..Default::default()
            },
        ];
        assert_eq!(dependency_names(&addon, &all), ["One", "Two", "#3"]);
    }

    #[test]
    fn releases_sort_newest_first_with_missing_dates_at_epoch() {
        let remote = remote_with(vec![
            release("old", "1", Some("2025-12-31T00:00:00")),
            release("missing", "2", None),
            release("new", "3", Some("2026-01-01T00:00:00")),
            release("pre-epoch", "4", Some("1969-12-31T00:00:00")),
        ]);
        let ids: Vec<String> = sorted_releases(&remote)
            .into_iter()
            .map(|release| release.id)
            .collect();
        assert_eq!(ids, ["new", "old", "missing", "pre-epoch"]);
    }

    #[test]
    fn changelog_injects_an_absent_installed_release_after_sorting() {
        let addon = InstalledAddon {
            installed_release_id: Some("installed".to_string()),
            installed_version: Some("1.0".to_string()),
            channel: ReleaseChannel::Beta,
            ..Default::default()
        };
        let remote = remote_with(vec![release("new", "2.0", Some("2026-01-01T00:00:00"))]);
        let releases = changelog_releases(&addon, &remote);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].id, "new");
        assert_eq!(releases[1].id, "installed");
        assert_eq!(releases[1].version, "1.0");
        assert_eq!(releases[1].channel, ReleaseChannel::Beta);
        assert!(releases[1].download_url.is_empty());

        let remote = remote_with(vec![
            release("installed", "1.0", None),
            release("new", "2.0", Some("2026-01-01T00:00:00")),
        ]);
        assert_eq!(changelog_releases(&addon, &remote).len(), 2);
    }

    #[test]
    fn changelog_cleanup_matches_bullets_headings_trimming_and_limit() {
        assert_eq!(clean_changelog_line("  * First  "), "First");
        assert_eq!(clean_changelog_line("## Heading"), "Heading");
        assert_eq!(clean_changelog_line("###"), "");
        assert_eq!(clean_changelog_line("• Bullet"), "Bullet");
        assert_eq!(clean_changelog_line("  plain text  "), "plain text");
        let text = (0..20)
            .map(|index| format!("- Line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = clean_changelog(&text);
        assert_eq!(lines.len(), 14);
        assert_eq!(lines.first().map(String::as_str), Some("Line 0"));
        assert_eq!(lines.last().map(String::as_str), Some("Line 13"));
    }

    #[test]
    fn changelog_entry_marks_installed_and_new_independently() {
        let addon = InstalledAddon {
            installed_release_id: Some("installed".to_string()),
            latest_release: Some(release("new", "2.0", None)),
            ..Default::default()
        };
        let new = changelog_entry(
            &addon,
            &release("new", "2.0", None),
            Some("* Change".to_string()),
        );
        assert!(new.is_new);
        assert!(!new.installed);
        assert_eq!(new.lines, ["Change"]);
        let installed = changelog_entry(&addon, &release("installed", "1.0", None), None);
        assert!(!installed.is_new);
        assert!(installed.installed);
        assert!(installed.lines.is_empty());
    }

    #[test]
    fn alternatives_follow_priority_with_unlisted_sources_first() {
        let addon = InstalledAddon {
            alternatives: vec![
                AddonAlternative {
                    source: AddonSourceId::Wago,
                    external_id: "w".to_string(),
                    ..Default::default()
                },
                AddonAlternative {
                    source: AddonSourceId::GitHub,
                    external_id: "g".to_string(),
                    ..Default::default()
                },
                AddonAlternative {
                    source: AddonSourceId::CurseForge,
                    external_id: "c".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let sorted = sorted_alternatives(&addon, &[AddonSourceId::CurseForge, AddonSourceId::Wago]);
        let sources: Vec<AddonSourceId> = sorted.into_iter().map(|alt| alt.source).collect();
        assert_eq!(
            sources,
            [
                AddonSourceId::GitHub,
                AddonSourceId::CurseForge,
                AddonSourceId::Wago
            ]
        );
    }

    #[test]
    fn search_dedupes_after_taking_ten_per_source() {
        let duplicate = |id: &str| RemoteAddon {
            source: AddonSourceId::CurseForge,
            external_id: id.to_string(),
            name: id.to_string(),
            ..Default::default()
        };
        let mut first: Vec<RemoteAddon> = (0..10).map(|_| duplicate("same")).collect();
        first.push(duplicate("eleventh"));
        let second = vec![duplicate("same"), duplicate("other")];
        let results = dedupe_search_results(vec![first, second]);
        let ids: Vec<String> = results
            .into_iter()
            .map(|remote| remote.external_id)
            .collect();
        assert_eq!(ids, ["same", "other"]);
        assert!(!ids.contains(&"eleventh".to_string()));
    }

    #[test]
    fn stale_generations_are_rejected() {
        assert!(generation_is_current(7, 7));
        assert!(!generation_is_current(6, 7));
    }

    #[test]
    fn release_dates_use_german_format_and_dash_fallback() {
        assert_eq!(
            format_release_date(Some("2026-12-17T22:33:37.000")),
            "17.12.2026"
        );
        assert_eq!(format_release_date(None), "–");
        assert_eq!(format_release_date(Some("invalid")), "–");
    }

    #[test]
    fn zoned_release_dates_convert_to_the_local_calendar_day() {
        let offset = chrono::FixedOffset::east_opt(2 * 60 * 60).unwrap();
        let date = release_date_in_timezone("2026-12-17T23:30:00Z", &offset);
        assert_eq!(wow_butler_core::format::format_date(date), "18.12.2026");
        let naive = release_date_in_timezone("2026-12-17T23:30:00.000", &offset);
        assert_eq!(wow_butler_core::format::format_date(naive), "17.12.2026");
    }
}
