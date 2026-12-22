//! Remote addon detail page for Discover results. Successful details are
//! cached per installation/flavor/remote key until app quit; errors are not
//! cached and stale UI completions are discarded by generation.

use std::future::Future;
use std::path::PathBuf;

use gpui_kit::component::Sizable as _;
use gpui_kit::*;
use wow_butler_core::models::{
    AddonDetails, AddonRelease, AppSettings, GameFlavor, RemoteAddon, WowInstallation,
};
use wow_butler_core::strings::WEBSITE_ONLY_MESSAGE;
use wow_butler_services::{AddonsController, AddonsState};
use wow_butler_sources::{ApiClient, SharedSource};

use crate::addon_media::{
    GalleryEvent, LightboxEvent, ScreenshotGallery, ScreenshotLightbox, caps,
    compatibility_card_with_support, description_body, no_screenshots, screenshot_placeholder,
};
use crate::design::{
    ButtonKind, Icon, IconName, NoticeTone, badge_with_colors, button, card,
    current as current_design, notice, progress_with_style,
};
use crate::discover::source_configuration_changed;
use crate::my_addons::{Thumbnail, remote_source_badge};
use crate::remote::{
    CardActionKind, RemoteDetailsCache, RemoteDetailsKey, RemoteWebsite, card_action_kind,
    generation_is_current, install_label, needs_website, release_to_install, remote_meta_rows,
};
use crate::runtime::AppServices;
use crate::theme::{Accents, FONT_MONO, Tokens};

#[derive(Clone, Debug)]
pub enum RemoteDetailEvent {
    Back,
    OpenUrl(String),
    OpenWebsite(Box<RemoteWebsite>),
    OverlayChanged,
}

pub fn website_notice(addon: &RemoteAddon, release: Option<&AddonRelease>) -> Option<String> {
    let required =
        !addon.downloads_allowed || release.is_some_and(|release| needs_website(addon, release));
    required.then(|| {
        format!(
            "Der Autor von {} hat direkte Downloads über Drittanbieter-Programme wie WoW Butler abgeschaltet. Über „Über Website installieren“ lädst du die Datei im Browser herunter; WoW Butler installiert sie danach automatisch und zeigt weiter Updates an.",
            addon.name
        )
    })
}

struct DetailsLoad {
    generation: u64,
    key: RemoteDetailsKey,
    result: Result<AddonDetails, String>,
}

async fn fetch_details(
    source: SharedSource,
    remote: RemoteAddon,
    flavor: GameFlavor,
    cache: RemoteDetailsCache,
    key: RemoteDetailsKey,
    epoch: u64,
) -> Result<AddonDetails, String> {
    let result = source
        .details(&remote, flavor)
        .await
        .map_err(|error| error.to_string());
    if let Ok(details) = &result {
        cache.insert_if_epoch(key, details.clone(), epoch);
    }
    result
}

struct HeaderModel<'a> {
    addon: &'a RemoteAddon,
    release: Option<AddonRelease>,
    category: Option<&'a str>,
    state: &'a AddonsState,
}

pub struct RemoteDetailPage {
    installation: WowInstallation,
    controller: AddonsController,
    services: AppServices,
    settings: AppSettings,
    api: ApiClient,
    cache_dir: PathBuf,
    details_cache: RemoteDetailsCache,
    remote: Option<RemoteAddon>,
    current_key: Option<RemoteDetailsKey>,
    generation: u64,
    loading: bool,
    details: Option<AddonDetails>,
    error: Option<String>,
    gallery: Option<Entity<ScreenshotGallery>>,
    gallery_key: Option<String>,
    _gallery_subscription: Option<Subscription>,
    lightbox: Option<Entity<ScreenshotLightbox>>,
    _lightbox_subscription: Option<Subscription>,
}

impl EventEmitter<RemoteDetailEvent> for RemoteDetailPage {}

impl RemoteDetailPage {
    pub fn new(
        installation: WowInstallation,
        controller: AddonsController,
        services: AppServices,
        settings: AppSettings,
        api: ApiClient,
        cache_dir: PathBuf,
        details_cache: RemoteDetailsCache,
    ) -> Self {
        Self {
            installation,
            controller,
            services,
            settings,
            api,
            cache_dir,
            details_cache,
            remote: None,
            current_key: None,
            generation: 0,
            loading: false,
            details: None,
            error: None,
            gallery: None,
            gallery_key: None,
            _gallery_subscription: None,
            lightbox: None,
            _lightbox_subscription: None,
        }
    }

    pub(crate) fn overlays(&self) -> Option<Entity<ScreenshotLightbox>> {
        self.lightbox.clone()
    }

    fn notify_overlay_change(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.emit(RemoteDetailEvent::OverlayChanged);
    }

    pub fn set_context(
        &mut self,
        installation: WowInstallation,
        controller: AddonsController,
        settings: AppSettings,
        remote: Option<RemoteAddon>,
        cx: &mut Context<Self>,
    ) {
        if source_configuration_changed(&self.settings, &settings) {
            self.details_cache.clear();
            self.current_key = None;
        }
        self.installation = installation;
        self.controller = controller;
        self.settings = settings;
        let key = remote
            .as_ref()
            .map(|addon| RemoteDetailsKey::new(&self.installation, addon));
        if key == self.current_key {
            self.remote = remote;
            cx.notify();
            return;
        }

        self.remote = remote;
        self.current_key = key.clone();
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.details = None;
        self.error = None;
        self.clear_gallery();
        if let Some(key) = key {
            if let Some(details) = self.details_cache.get(&key) {
                self.details = Some(details);
            } else {
                self.loading = true;
                self.spawn_details(key, cx);
            }
        }
        cx.notify();
    }

    pub fn clear_remote(&mut self, cx: &mut Context<Self>) {
        if self.current_key.is_none() && self.remote.is_none() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.current_key = None;
        self.remote = None;
        self.loading = false;
        self.details = None;
        self.error = None;
        self.clear_gallery();
        cx.notify();
    }

    fn clear_gallery(&mut self) {
        self.gallery = None;
        self.gallery_key = None;
        self._gallery_subscription = None;
        self.lightbox = None;
        self._lightbox_subscription = None;
    }

    fn spawn_details(&mut self, key: RemoteDetailsKey, cx: &mut Context<Self>) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        let generation = self.generation;
        let source = self.services.sources().get(remote.source).cloned();
        let Some(source) = source else {
            self.loading = false;
            self.error = Some(format!(
                "Quelle nicht konfiguriert: {}",
                remote.source.label()
            ));
            return;
        };
        let flavor = self.installation.flavor;
        let cache = self.details_cache.clone();
        let epoch = cache.epoch();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let result = fetch_details(source, remote, flavor, cache, key.clone(), epoch).await;
            let _ = tx.send(DetailsLoad {
                generation,
                key,
                result,
            });
        });
        cx.spawn(async move |weak, cx| {
            if let Some(load) = rx.recv().await {
                let _ = weak.update(cx, |page, cx| {
                    if !generation_is_current(load.generation, page.generation)
                        || page.current_key.as_ref() != Some(&load.key)
                    {
                        return;
                    }
                    page.loading = false;
                    match load.result {
                        Ok(details) => page.details = Some(details),
                        Err(error) => page.error = Some(error),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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

    fn install(&self, addon: RemoteAddon, release: AddonRelease, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.install(&addon, &release, None, None).await;
        });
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

    fn sync_gallery(&mut self, addon: &RemoteAddon, window: &mut Window, cx: &mut Context<Self>) {
        let screenshots = self
            .details
            .as_ref()
            .map(|details| details.screenshots.clone())
            .unwrap_or_default();
        let key = (!screenshots.is_empty()).then(|| format!("{}:{screenshots:?}", addon.key()));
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
                addon.source.label().to_string(),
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
        let Some(addon) = self.remote.clone() else {
            return div().into_any_element();
        };
        self.sync_gallery(&addon, window, cx);
        let state = self.controller.state();
        let details = self.details.clone();
        let tokens = current_design(cx).tokens;
        let accents = Accents::new();
        let release = release_to_install(&addon, self.settings.default_channel);
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .w_full()
            .child(
                div()
                    .id("remote-detail-back")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .self_start()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.muted)
                    .hover(|style| style.text_color(tokens.fg))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RemoteDetailEvent::Back)))
                    .child(Icon::new(IconName::ChevronLeft).with_size(px(18.0)))
                    .child("Entdecken"),
            )
            .child(
                self.render_header(
                    HeaderModel {
                        addon: &addon,
                        release: release.clone(),
                        category: details
                            .as_ref()
                            .and_then(|details| details.category.as_deref()),
                        state: &state,
                    },
                    window,
                    cx,
                    &tokens,
                    &accents,
                ),
            );
        if let Some(message) = website_notice(&addon, release.as_ref()) {
            content = content.child(notice(
                Some("Download über die Website.".into()),
                message.into(),
                None,
                NoticeTone::Warning,
                cx,
            ));
        }
        let screenshots = details
            .as_ref()
            .map(|details| details.screenshots.as_slice())
            .unwrap_or_default();
        content = content.child(if self.loading {
            screenshot_placeholder(true, cx)
        } else if self.error.is_some() {
            div().into_any_element()
        } else if screenshots.is_empty() {
            no_screenshots(addon.source.label(), cx)
        } else if let Some(gallery) = &self.gallery {
            gallery.clone().into_any_element()
        } else {
            screenshot_placeholder(false, cx)
        });
        let description = card(
            div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .p(px(20.0))
                .child(caps("BESCHREIBUNG", &tokens))
                .child(description_body(
                    details.as_ref(),
                    self.loading,
                    addon.summary.as_deref(),
                    cx,
                )),
            cx,
        );
        let sidebar = div()
            .w(px(320.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(self.render_meta(&addon, release.as_ref(), cx, &tokens))
            .child(compatibility_card_with_support(
                &self.settings.installations,
                self.installation.flavor,
                details
                    .as_ref()
                    .and_then(|details| details.flavors.as_deref()),
                !addon.releases.is_empty(),
                cx,
            ));
        content = content.child(
            div()
                .flex()
                .items_start()
                .gap(px(16.0))
                .w_full()
                .child(div().flex_1().min_w_0().child(description))
                .child(sidebar),
        );
        div()
            .id("remote-detail-scroll")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .px(px(28.0))
                    .pt(px(20.0))
                    .pb(px(32.0))
                    .child(content),
            )
            .into_any_element()
    }

    fn render_header(
        &self,
        model: HeaderModel,
        window: &mut Window,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let HeaderModel {
            addon,
            release,
            category,
            state,
        } = model;
        let key = addon.key();
        let thumbnail_url = addon.thumbnail_url.clone();
        let thumbnail_name = addon.name.clone();
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let thumbnail = window.use_keyed_state(
            format!(
                "remote-detail-thumbnail-{key}-{}",
                thumbnail_url.as_deref().unwrap_or_default()
            ),
            cx,
            |window, cx| {
                Thumbnail::new(thumbnail_url, thumbnail_name, api, cache_dir, window, cx)
                    .with_size(64.0)
            },
        );
        let source = remote_source_badge(addon.source, tokens, accents);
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
                            .children(category.map(|category| {
                                badge_with_colors(
                                    category.to_string(),
                                    tokens.fg2.into(),
                                    tokens.chip.into(),
                                )
                            })),
                    ),
            );
        let mut actions = div().flex().items_center().flex_wrap().gap(px(8.0));
        if let Some(url) = addon.website_url.clone() {
            actions = actions.child(
                button(
                    "remote-detail-open-page",
                    format!("Auf {} öffnen", addon.source.label()),
                    ButtonKind::Outline,
                    false,
                    cx,
                )
                .icon(Icon::new(IconName::ExternalLink).with_size(px(16.0)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(RemoteDetailEvent::OpenUrl(url.clone()));
                })),
            );
        }
        actions = actions.child(self.render_action(
            &HeaderModel {
                addon,
                release,
                category,
                state,
            },
            cx,
            tokens,
            accents,
        ));
        header = header.child(actions);
        header.into_any_element()
    }

    fn render_action(
        &self,
        model: &HeaderModel,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let addon = model.addon.clone();
        let release = model.release.clone();
        let state = model.state;
        let key = addon.key();
        let progress = state.installing.get(&key).copied();
        let installed = state
            .addons
            .iter()
            .any(|addon| addon.remote_key().as_deref() == Some(key.as_str()));
        let kind = card_action_kind(&addon, release.as_ref(), progress, installed);
        let unavailable = || {
            div()
                .text_size(px(13.0))
                .text_color(tokens.muted)
                .child(format!(
                    "Keine Version für {}",
                    self.installation.flavor.label()
                ))
                .into_any_element()
        };
        match (kind, release) {
            (CardActionKind::Progress, _) => {
                let value = progress.unwrap_or(0.0);
                div()
                    .w(px(180.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().child(progress_with_style(
                        format!("remote-detail-progress-{key}"),
                        Some(value as f32),
                        6.0,
                        accents.blue.into(),
                        cx,
                    )))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(12.0))
                            .text_color(tokens.muted)
                            .child(format!("{}%", (value * 100.0).round() as i64)),
                    )
                    .into_any_element()
            }
            (CardActionKind::Installed, _) => div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(Hsla::from(accents.green).opacity(0.14))
                .child(
                    Icon::new(IconName::Check)
                        .with_size(px(14.0))
                        .text_color(accents.green),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(accents.green)
                        .child("INSTALLIERT"),
                )
                .into_any_element(),
            (CardActionKind::Website, Some(release)) => button(
                "remote-detail-website-install",
                "Über Website installieren",
                ButtonKind::Primary,
                false,
                cx,
            )
            .icon(Icon::new(IconName::ExternalLink).with_size(px(16.0)))
            .tooltip(WEBSITE_ONLY_MESSAGE)
            .on_click(cx.listener({
                let addon = addon.clone();
                move |_, _, _, cx| {
                    cx.emit(RemoteDetailEvent::OpenWebsite(Box::new(RemoteWebsite {
                        remote: addon.clone(),
                        release: release.clone(),
                    })));
                }
            }))
            .into_any_element(),
            (CardActionKind::Install, Some(release)) => button(
                "remote-detail-install",
                install_label(&release),
                ButtonKind::Primary,
                false,
                cx,
            )
            .icon(Icon::new(IconName::Download).with_size(px(16.0)))
            .on_click(cx.listener({
                let addon = addon.clone();
                move |page, _, _, cx| page.install(addon.clone(), release.clone(), cx)
            }))
            .into_any_element(),
            (CardActionKind::Unavailable, _)
            | (CardActionKind::Website, None)
            | (CardActionKind::Install, None) => unavailable(),
        }
    }

    fn render_meta(
        &self,
        addon: &RemoteAddon,
        release: Option<&AddonRelease>,
        cx: &mut Context<Self>,
        tokens: &Tokens,
    ) -> AnyElement {
        let rows = remote_meta_rows(
            addon,
            release,
            &self.installation,
            chrono::Local::now().naive_local(),
        );
        let mut content = div().flex().flex_col().w_full().child(
            div()
                .px(px(18.0))
                .pt(px(14.0))
                .pb(px(6.0))
                .child(caps("DETAILS", tokens)),
        );
        for (label, value) in rows {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .px(px(18.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(tokens.border)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.0))
                            .text_color(tokens.muted)
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(12.0))
                            .text_color(tokens.fg)
                            .child(value),
                    ),
            );
        }
        card(content, cx)
    }
}

impl Render for RemoteDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_page(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{fetch_details, website_notice};
    use crate::remote::{RemoteDetailsCache, RemoteDetailsKey};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wow_butler_core::models::{
        AddonDetails, AddonFolder, AddonRelease, AddonSourceId, GameFlavor, RemoteAddon,
        WowClientType, WowInstallation,
    };
    use wow_butler_sources::{AddonMatch, AddonSource, SharedSource, SourceError, SourceResult};

    fn addon() -> RemoteAddon {
        RemoteAddon {
            source: AddonSourceId::CurseForge,
            external_id: "addon".to_string(),
            name: "Details!".to_string(),
            ..Default::default()
        }
    }

    struct MockSource {
        result: Result<AddonDetails, String>,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl AddonSource for MockSource {
        fn id(&self) -> AddonSourceId {
            AddonSourceId::CurseForge
        }

        async fn featured(&self, _: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
            Ok(Vec::new())
        }

        async fn search(&self, _: &str, _: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
            Ok(Vec::new())
        }

        async fn get_by_id(&self, _: &str, _: GameFlavor) -> SourceResult<Option<RemoteAddon>> {
            Ok(None)
        }

        async fn get_many(&self, _: &[String], _: GameFlavor) -> SourceResult<Vec<RemoteAddon>> {
            Ok(Vec::new())
        }

        async fn match_folders(
            &self,
            _: &[AddonFolder],
            _: GameFlavor,
        ) -> SourceResult<Vec<AddonMatch>> {
            Ok(Vec::new())
        }

        async fn details(&self, _: &RemoteAddon, _: GameFlavor) -> SourceResult<AddonDetails> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.result {
                Ok(details) => Ok(details.clone()),
                Err(message) => Err(SourceError::InvalidResponse {
                    host: "example.invalid".to_string(),
                    message: message.clone(),
                }),
            }
        }
    }

    fn installation() -> WowInstallation {
        WowInstallation {
            id: "installation".to_string(),
            label: "Retail".to_string(),
            client_path: "/example.invalid".to_string(),
            client_type: WowClientType::Retail,
            flavor: GameFlavor::Retail,
            game_version: None,
        }
    }

    #[test]
    fn website_notice_covers_disallowed_and_empty_url_releases() {
        let mut addon = addon();
        let release = AddonRelease {
            download_url: "https://example.invalid/addon.zip".to_string(),
            ..Default::default()
        };
        assert!(website_notice(&addon, Some(&release)).is_none());
        addon.downloads_allowed = false;
        let notice = website_notice(&addon, None).expect("disallowed addon has a notice");
        assert!(notice.contains("Details!"));
        assert!(notice.contains("WoW Butler installiert sie danach automatisch"));
        addon.downloads_allowed = true;
        let empty = AddonRelease {
            download_url: "  ".to_string(),
            ..release
        };
        assert!(website_notice(&addon, Some(&empty)).is_some());
    }

    #[tokio::test]
    async fn fetch_details_cache_success_but_not_errors() {
        let cache = RemoteDetailsCache::default();
        let key = RemoteDetailsKey::new(&installation(), &addon());
        let success = MockSource {
            result: Ok(AddonDetails {
                category: Some("Fixture".to_string()),
                ..Default::default()
            }),
            calls: Arc::new(AtomicUsize::new(0)),
        };
        let calls = success.calls.clone();
        let source: SharedSource = Arc::new(success);
        let details = fetch_details(
            source,
            addon(),
            GameFlavor::Retail,
            cache.clone(),
            key.clone(),
            cache.epoch(),
        )
        .await
        .expect("fixture details");
        assert_eq!(details.category.as_deref(), Some("Fixture"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            cache.get(&key).and_then(|details| details.category),
            Some("Fixture".to_string())
        );

        let failure_key = RemoteDetailsKey {
            remote_key: "curseforge:failure".to_string(),
            ..key
        };
        let failure = MockSource {
            result: Err("synthetic failure".to_string()),
            calls: Arc::new(AtomicUsize::new(0)),
        };
        let source: SharedSource = Arc::new(failure);
        let result = fetch_details(
            source,
            addon(),
            GameFlavor::Retail,
            cache.clone(),
            failure_key.clone(),
            cache.epoch(),
        )
        .await;
        assert!(result.is_err());
        assert!(cache.get(&failure_key).is_none());
    }
}
