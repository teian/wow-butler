//! Discover page and its page-local multi-source controller. Source requests
//! run in parallel on Tokio; ranked lists are interleaved round-robin and stale
//! generations are discarded like Flutter's DiscoverController.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;

use futures::future::join_all;
use gpui_kit::component::{
    Sizable as _,
    input::{InputEvent, InputState},
    spinner::Spinner,
};
use gpui_kit::*;
use wow_butler_core::format::format_count;
use wow_butler_core::models::{
    AddonCategory, AddonRelease, AddonSourceId, AppSettings, GameFlavor, ReleaseChannel,
    RemoteAddon, WowInstallation,
};
use wow_butler_core::strings::WEBSITE_ONLY_MESSAGE;
use wow_butler_services::{AddonsController, AddonsState};
use wow_butler_sources::{ApiClient, SharedSource, SourceRegistry};

use crate::design::{
    ButtonKind, Icon, IconName, badge_with_colors, current as current_design, icon_button,
    progress_with_style, search_input, segmented, small_button, with_tooltip,
};
use crate::my_addons::{Thumbnail, remote_source_badge};
use crate::remote::{format_remote_relative, generation_is_current};
use crate::theme::{Accents, FONT_MONO, Tokens};

#[derive(Clone, Debug)]
pub struct DiscoverWebsite {
    pub remote: RemoteAddon,
    pub release: AddonRelease,
}

#[derive(Clone, Debug)]
pub enum DiscoverEvent {
    OpenRemote(Box<RemoteAddon>),
    OpenWebsite(Box<DiscoverWebsite>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardActionKind {
    Progress,
    Installed,
    Website,
    Unavailable,
    Install,
}

/// Round-robin merge in source-priority order, with the first occurrence of a
/// remote key winning.
pub fn interleave(lists: Vec<Vec<RemoteAddon>>) -> Vec<RemoteAddon> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for index in 0..longest {
        for list in &lists {
            if let Some(addon) = list.get(index)
                && seen.insert(addon.key())
            {
                results.push(addon.clone());
            }
        }
    }
    results
}

/// Exact category labels/aliases act as tags only when no category is selected.
pub fn effective_query(
    query: &str,
    selected: Option<AddonCategory>,
) -> (String, Option<AddonCategory>) {
    let query = query.trim().to_string();
    if selected.is_none()
        && let Some(category) = AddonCategory::parse(&query)
    {
        return (String::new(), Some(category));
    }
    (query, selected)
}

pub fn visible_results(results: &[RemoteAddon], filter: Option<AddonSourceId>) -> Vec<RemoteAddon> {
    results
        .iter()
        .filter(|addon| filter.is_none_or(|source| addon.source == source))
        .cloned()
        .collect()
}

/// Newest release for the default channel, falling back to Alpha when the
/// default channel has no build.
pub fn release_to_install(addon: &RemoteAddon, channel: ReleaseChannel) -> Option<AddonRelease> {
    addon
        .latest_for(channel)
        .or_else(|| addon.latest_for(ReleaseChannel::Alpha))
        .cloned()
}

/// The website-install spec also treats an empty release URL as website-only.
pub fn needs_website(addon: &RemoteAddon, release: &AddonRelease) -> bool {
    !addon.downloads_allowed || release.download_url.trim().is_empty()
}

fn card_action_kind(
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

pub fn install_label(release: &AddonRelease) -> String {
    if release.channel == ReleaseChannel::Stable {
        "Installieren".to_string()
    } else {
        format!("Installieren ({})", release.channel.label())
    }
}

pub fn discover_subtitle(installation: &WowInstallation) -> String {
    let version = installation
        .game_version
        .as_deref()
        .map(|version| version.split('.').take(3).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| installation.flavor.label().to_string());
    format!(
        "Durchsucht aktive Quellen für {} {} – GitHub-Repositories als owner/repo oder URL einfügen, Kategorien auch als Suchbegriff (z. B. „minimap\", „quests\")",
        installation.label, version
    )
}

pub fn discover_meta(
    addon: &RemoteAddon,
    release: Option<&AddonRelease>,
    now: chrono::NaiveDateTime,
) -> String {
    let mut meta = Vec::new();
    if let Some(count) = addon.download_count {
        if addon.source == AddonSourceId::GitHub {
            meta.push(format!("★ {}", format_count(Some(count))));
        } else {
            meta.push(format!("{} DL", format_count(Some(count))));
        }
    }
    let date = release
        .and_then(|release| release.released_at.as_deref())
        .or(addon.updated_at.as_deref());
    if date.is_some() {
        meta.push(format_remote_relative(date, now));
    }
    if let Some(release) = release {
        meta.push(release.version.clone());
    }
    meta.join("   ")
}

pub fn source_configuration_changed(old: &AppSettings, new: &AppSettings) -> bool {
    old.source_priority != new.source_priority
        || old.disabled_sources != new.disabled_sources
        || old.curseforge_api_key != new.curseforge_api_key
        || old.wago_api_key != new.wago_api_key
        || old.github_token != new.github_token
}

fn source_problem(label: &str, unavailable: Option<&str>, error: Option<&str>) -> Option<String> {
    unavailable
        .or(error)
        .map(|message| format!("{label}: {message}"))
}

struct DiscoverLoad {
    generation: u64,
    results: Vec<RemoteAddon>,
    errors: HashMap<AddonSourceId, String>,
}

async fn browse_all(
    sources: Vec<SharedSource>,
    query: String,
    flavor: GameFlavor,
    category: Option<AddonCategory>,
) -> (Vec<RemoteAddon>, HashMap<AddonSourceId, String>) {
    let responses = join_all(sources.into_iter().map(|source| {
        let query = query.clone();
        async move {
            let id = source.id();
            let result = source.browse(&query, flavor, category).await;
            (id, result)
        }
    }))
    .await;
    let mut lists = Vec::new();
    let mut errors = HashMap::new();
    for (id, result) in responses {
        match result {
            Ok(addons) => lists.push(addons),
            Err(error) => {
                lists.push(Vec::new());
                errors.insert(id, error.to_string());
            }
        }
    }
    (interleave(lists), errors)
}

#[derive(Clone)]
pub(crate) struct DiscoverContext {
    pub(crate) installation: WowInstallation,
    pub(crate) controller: AddonsController,
    pub(crate) settings: AppSettings,
    pub(crate) api: ApiClient,
    pub(crate) cache_dir: PathBuf,
    pub(crate) registry: SourceRegistry,
}

pub struct DiscoverPage {
    installation: WowInstallation,
    controller: AddonsController,
    api: ApiClient,
    cache_dir: PathBuf,
    settings: AppSettings,
    registry: SourceRegistry,
    search: Entity<InputState>,
    _search_subscription: Option<Subscription>,
    query: String,
    results: Vec<RemoteAddon>,
    loading: bool,
    errors: HashMap<AddonSourceId, String>,
    source_filter: Option<AddonSourceId>,
    category: Option<AddonCategory>,
    generation: u64,
    scroll_handle: ScrollHandle,
}

impl EventEmitter<DiscoverEvent> for DiscoverPage {}

impl DiscoverPage {
    pub fn new(window: &mut Window, context: DiscoverContext, cx: &mut Context<Self>) -> Self {
        let DiscoverContext {
            installation,
            controller,
            settings,
            api,
            cache_dir,
            registry,
        } = context;
        let search = crate::design::input_state(
            window,
            cx,
            "".into(),
            "Addons auf allen Quellen suchen…".into(),
            false,
        );
        let subscription = cx.subscribe(&search, |page, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = state.read(cx).value().to_string();
                page.query = query.clone();
                page.schedule_search(query, cx);
            }
        });
        Self {
            installation,
            controller,
            api,
            cache_dir,
            settings,
            registry,
            search,
            _search_subscription: Some(subscription),
            query: String::new(),
            results: Vec::new(),
            loading: true,
            errors: HashMap::new(),
            source_filter: None,
            category: None,
            generation: 0,
            scroll_handle: ScrollHandle::new(),
        }
    }

    /// Refresh mutable context on every root render. Installation/flavor and
    /// source-configuration changes reset and reload the empty query.
    pub fn set_context(
        &mut self,
        window: &mut Window,
        context: DiscoverContext,
        cx: &mut Context<Self>,
    ) {
        let DiscoverContext {
            installation,
            controller,
            settings,
            api,
            cache_dir,
            registry,
        } = context;
        let reload = self.installation.id != installation.id
            || self.installation.flavor != installation.flavor
            || source_configuration_changed(&self.settings, &settings);
        self.installation = installation;
        self.controller = controller;
        self.settings = settings;
        self.api = api;
        self.cache_dir = cache_dir;
        self.registry = registry;
        if reload {
            self.query.clear();
            self.source_filter = None;
            self.category = None;
            self.results.clear();
            self.errors.clear();
            self.search.update(cx, |search, cx| {
                search.set_value("", window, cx);
            });
            self.run(String::new(), cx);
        } else {
            // The root's 200 ms controller refresh also repaints install progress.
            cx.notify();
        }
    }

    fn schedule_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(350))
                .await;
            let _ = weak.update(cx, |page, cx| {
                if generation_is_current(generation, page.generation) {
                    page.run(query, cx);
                }
            });
        })
        .detach();
    }

    fn run(&mut self, query: String, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = true;
        self.errors.clear();
        cx.notify();
        let (query, category) = effective_query(&query, self.category);
        let flavor = self.installation.flavor;
        let sources = self.registry.active();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let (results, errors) = browse_all(sources, query, flavor, category).await;
            let _ = tx.send(DiscoverLoad {
                generation,
                results,
                errors,
            });
        });
        cx.spawn(async move |weak, cx| {
            if let Some(load) = rx.recv().await {
                let _ = weak.update(cx, |page, cx| {
                    if !generation_is_current(load.generation, page.generation) {
                        return;
                    }
                    page.loading = false;
                    page.results = load.results;
                    page.errors = load.errors;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.query.clone();
        self.run(query, cx);
    }

    fn set_filter(&mut self, filter: Option<AddonSourceId>, cx: &mut Context<Self>) {
        self.source_filter = filter;
        cx.notify();
    }

    fn set_category(&mut self, category: Option<AddonCategory>, cx: &mut Context<Self>) {
        self.category = category;
        let query = self.query.clone();
        self.run(query, cx);
    }

    fn toggle_category(&mut self, category: AddonCategory, cx: &mut Context<Self>) {
        let category = if self.category == Some(category) {
            None
        } else {
            Some(category)
        };
        self.set_category(category, cx);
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

    fn render_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.controller.state();
        let results = visible_results(&self.results, self.source_filter);
        let enabled: Vec<SharedSource> = self
            .registry
            .all()
            .into_iter()
            .filter(|source| self.settings.is_source_enabled(source.id()))
            .collect();
        let problems: Vec<String> = enabled
            .iter()
            .filter_map(|source| {
                let unavailable = source.unavailable_reason();
                source_problem(
                    source.id().label(),
                    unavailable.as_deref(),
                    self.errors.get(&source.id()).map(String::as_str),
                )
            })
            .collect();
        let tokens = current_design(cx).tokens;
        let accents = Accents::new();

        let options = std::iter::once((None, "Alle".into()))
            .chain(
                enabled
                    .iter()
                    .map(|source| (Some(source.id()), source.id().label().into())),
            )
            .collect();
        let weak = cx.entity().downgrade();
        let source_filter = segmented(
            "discover-source-filter",
            options,
            self.source_filter,
            move |filter, _, cx| {
                let _ = weak.update(cx, |page, cx| page.set_filter(filter, cx));
            },
            cx,
        );
        let trailing = if self.loading {
            Spinner::new()
                .with_size(px(16.0))
                .color(tokens.strong.into())
                .into_any_element()
        } else {
            icon_button(
                "discover-refresh",
                IconName::RefreshCw,
                "Neu laden",
                false,
                cx,
            )
            .tooltip("Neu laden")
            .on_click(cx.listener(|page, _, _, cx| page.refresh(cx)))
            .into_any_element()
        };
        let search_row = div()
            .flex()
            .items_center()
            .w_full()
            .child(
                search_input(&self.search, cx)
                    .text_size(px(14.0))
                    .w(px(460.0))
                    .max_w(px(460.0))
                    .mr(px(12.0)),
            )
            .child(div().flex_1().min_w_0())
            .child(trailing);
        let controls = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .w_full()
            .child(search_row)
            .child(source_filter);

        let mut categories = div().flex().flex_wrap().gap(px(6.0));
        categories =
            categories.child(self.category_chip("Alle".to_string(), None, cx, &tokens, &accents));
        for category in AddonCategory::VALUES {
            categories = categories.child(self.category_chip(
                category.label().to_string(),
                Some(*category),
                cx,
                &tokens,
                &accents,
            ));
        }

        let mut header = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.0))
            .w_full()
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(relative(1.25))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tokens.fg)
                    .child("Entdecken"),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(tokens.muted)
                    .child(discover_subtitle(&self.installation)),
            )
            .child(controls)
            .child(categories);
        if !problems.is_empty() {
            let mut problem_list = div().flex().flex_col().gap(px(2.0)).w_full();
            for problem in problems {
                problem_list = problem_list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .w_full()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .with_size(px(14.0))
                                .text_color(accents.amber),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(12.0))
                                .text_color(tokens.muted)
                                .child(problem),
                        ),
                );
            }
            header = header.child(problem_list);
        }

        let mut content = div().flex().flex_col().w_full().gap(px(12.0));
        if results.is_empty() {
            if self.loading {
                content = content.child(progress_with_style(
                    "discover-loading",
                    None,
                    4.0,
                    tokens.strong.into(),
                    cx,
                ));
            } else {
                content = content.child(
                    div()
                        .w_full()
                        .p(px(40.0))
                        .text_align(TextAlign::Center)
                        .text_size(px(13.0))
                        .text_color(tokens.muted)
                        .child("Keine Treffer. Suchbegriff, Kategorie oder Quelle anpassen."),
                );
            }
        } else {
            for pair in results.chunks(2) {
                let mut row = div()
                    .flex()
                    .items_stretch()
                    .gap(px(12.0))
                    .w_full()
                    .child(self.render_card(&pair[0], &state, window, cx, &tokens, &accents));
                if let Some(right) = pair.get(1) {
                    row = row.child(self.render_card(right, &state, window, cx, &tokens, &accents));
                } else {
                    row = row.child(div().flex_1().into_any_element());
                }
                content = content.child(row);
            }
        }

        div()
            .id("discover-scroll")
            .track_scroll(&self.scroll_handle)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(16.0))
                    .px(px(28.0))
                    .pt(px(24.0))
                    .pb(px(28.0))
                    .child(header)
                    .child(content),
            )
            .into_any_element()
    }

    fn category_chip(
        &self,
        label: String,
        category: Option<AddonCategory>,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let selected = self.category == category;
        let background = if selected { tokens.sel } else { tokens.chip };
        let hover_background = if selected { tokens.sel } else { tokens.hover };
        let foreground = if selected {
            tokens.sel_fg
        } else {
            tokens.muted
        };
        let hover_foreground = if selected { tokens.sel_fg } else { tokens.fg };
        let border = if selected {
            accents.blue_light
        } else {
            tokens.border
        };
        div()
            .id(format!("discover-category-{label}"))
            .px(px(10.0))
            .py(px(5.0))
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(12.0))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(foreground)
            .hover(move |style| style.bg(hover_background).text_color(hover_foreground))
            .on_click(cx.listener(move |page, _, _, cx| match category {
                Some(category) => page.toggle_category(category, cx),
                None => page.set_category(None, cx),
            }))
            .child(label)
            .into_any_element()
    }

    fn render_card(
        &self,
        addon: &RemoteAddon,
        state: &AddonsState,
        window: &mut Window,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let key = addon.key();
        let release = release_to_install(addon, self.settings.default_channel);
        let progress = state.installing.get(&key).copied();
        let installed = state
            .addons
            .iter()
            .any(|installed| installed.remote_key().as_deref() == Some(key.as_str()));
        let action_kind = card_action_kind(addon, release.as_ref(), progress, installed);
        let meta = discover_meta(addon, release.as_ref(), chrono::Local::now().naive_local());
        let thumbnail_url = addon.thumbnail_url.clone();
        let thumbnail_name = addon.name.clone();
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let thumbnail = window.use_keyed_state(
            format!(
                "discover-thumbnail-{key}-{}",
                thumbnail_url.as_deref().unwrap_or_default()
            ),
            cx,
            |window, cx| {
                Thumbnail::new(thumbnail_url, thumbnail_name, api, cache_dir, window, cx)
                    .with_size(40.0)
            },
        );
        let source = remote_source_badge(addon.source, tokens, accents);
        let unavailable = || {
            with_tooltip(
                div()
                    .id(format!("discover-unavailable-{key}"))
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(tokens.muted)
                    .child("Nicht verfügbar"),
                format!(
                    "Keine Version für {} verfügbar",
                    self.installation.flavor.label()
                ),
            )
            .into_any_element()
        };
        let action = match (action_kind, release.clone()) {
            (CardActionKind::Progress, _) => {
                let value = progress.unwrap_or(0.0);
                div()
                    .w(px(120.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().child(progress_with_style(
                        format!("discover-progress-{key}"),
                        Some(value as f32),
                        4.0,
                        accents.blue.into(),
                        cx,
                    )))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.muted)
                            .child(format!("{}%", (value * 100.0).round() as i64)),
                    )
                    .into_any_element()
            }
            (CardActionKind::Installed, _) => div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(Hsla::from(accents.green).opacity(0.14))
                .child(
                    Icon::new(IconName::Check)
                        .with_size(px(12.0))
                        .text_color(accents.green),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(accents.green)
                        .child("INSTALLIERT"),
                )
                .into_any_element(),
            (CardActionKind::Website, Some(release)) => small_button(
                format!("discover-website-{key}"),
                "Über Website installieren",
                ButtonKind::Blue,
                false,
                cx,
            )
            .icon(Icon::new(IconName::ExternalLink).with_size(px(14.0)))
            .tooltip(WEBSITE_ONLY_MESSAGE)
            .on_click(cx.listener({
                let addon = addon.clone();
                move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(DiscoverEvent::OpenWebsite(Box::new(DiscoverWebsite {
                        remote: addon.clone(),
                        release: release.clone(),
                    })));
                }
            }))
            .into_any_element(),
            (CardActionKind::Unavailable, _) => unavailable(),
            (CardActionKind::Install, Some(release)) => small_button(
                format!("discover-install-{key}"),
                install_label(&release),
                ButtonKind::Blue,
                false,
                cx,
            )
            .icon(Icon::new(IconName::Download).with_size(px(14.0)))
            .on_click(cx.listener({
                let addon = addon.clone();
                move |page, _, _, cx| {
                    cx.stop_propagation();
                    page.install(addon.clone(), release.clone(), cx);
                }
            }))
            .into_any_element(),
            (CardActionKind::Website, None) | (CardActionKind::Install, None) => unavailable(),
        };

        div()
            .id(format!("discover-card-{key}"))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .px(px(18.0))
            .py(px(16.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(tokens.border)
            .bg(tokens.surface)
            .shadow(vec![BoxShadow {
                color: tokens.shadow.into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(3.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .on_click(cx.listener({
                let addon = addon.clone();
                move |_, _, _, cx| {
                    cx.emit(DiscoverEvent::OpenRemote(Box::new(addon.clone())));
                }
            }))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(thumbnail)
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
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.fg)
                                    .child(addon.name.clone()),
                            )
                            .children(addon.author.clone().map(|author| {
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.0))
                                    .text_color(tokens.muted)
                                    .child(author)
                                    .into_any_element()
                            })),
                    )
                    .child(badge_with_colors(
                        source.label,
                        source.foreground,
                        source.background,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .whitespace_normal()
                    .line_clamp(3)
                    .text_size(px(13.0))
                    .line_height(relative(1.55))
                    .text_color(tokens.fg2)
                    .child(addon.summary.clone().unwrap_or_default()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.muted)
                            .child(meta),
                    )
                    .child(action),
            )
            .into_any_element()
    }
}

impl Render for DiscoverPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_page(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CardActionKind, browse_all, card_action_kind, discover_meta, discover_subtitle,
        effective_query, install_label, interleave, needs_website, release_to_install,
        source_configuration_changed, source_problem, visible_results,
    };
    use crate::remote::generation_is_current;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use wow_butler_core::datetime::parse_naive;
    use wow_butler_core::models::{
        AddonCategory, AddonFolder, AddonRelease, AddonSourceId, AppSettings, GameFlavor,
        ReleaseChannel, RemoteAddon, WowClientType, WowInstallation,
    };
    use wow_butler_sources::{AddonMatch, AddonSource, SharedSource, SourceError, SourceResult};

    fn addon(source: AddonSourceId, id: &str, name: &str) -> RemoteAddon {
        RemoteAddon {
            source,
            external_id: id.to_string(),
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn release(id: &str, channel: ReleaseChannel, date: &str) -> AddonRelease {
        AddonRelease {
            id: id.to_string(),
            version: id.to_string(),
            channel,
            download_url: "https://example.invalid/addon.zip".to_string(),
            released_at: Some(date.to_string()),
            ..Default::default()
        }
    }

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

    type RecordedQuery = (String, GameFlavor, Option<AddonCategory>);
    type QueryLog = Arc<Mutex<Vec<RecordedQuery>>>;

    #[derive(Clone)]
    struct MockSource {
        id: AddonSourceId,
        result: Result<Vec<RemoteAddon>, String>,
        calls: Arc<AtomicUsize>,
        queries: QueryLog,
    }

    impl MockSource {
        fn new(id: AddonSourceId, result: Result<Vec<RemoteAddon>, String>) -> Self {
            Self {
                id,
                result,
                calls: Arc::new(AtomicUsize::new(0)),
                queries: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    #[async_trait::async_trait]
    impl AddonSource for MockSource {
        fn id(&self) -> AddonSourceId {
            self.id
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

        async fn browse(
            &self,
            query: &str,
            flavor: GameFlavor,
            category: Option<AddonCategory>,
        ) -> SourceResult<Vec<RemoteAddon>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.queries
                .lock()
                .unwrap()
                .push((query.to_string(), flavor, category));
            match &self.result {
                Ok(addons) => Ok(addons.clone()),
                Err(message) => Err(SourceError::InvalidResponse {
                    host: "example.invalid".to_string(),
                    message: message.clone(),
                }),
            }
        }
    }

    #[test]
    fn interleave_is_round_robin_and_first_key_wins() {
        let a1 = addon(AddonSourceId::CurseForge, "a1", "A1");
        let a2 = addon(AddonSourceId::CurseForge, "a2", "A2");
        let b1 = addon(AddonSourceId::Wago, "b1", "B1");
        let results = interleave(vec![vec![a1, a2], vec![b1]]);
        let names: Vec<String> = results.into_iter().map(|addon| addon.name).collect();
        assert_eq!(names, ["A1", "B1", "A2"]);

        let first = addon(AddonSourceId::CurseForge, "shared", "first");
        let duplicate = addon(AddonSourceId::CurseForge, "shared", "duplicate");
        let other = addon(AddonSourceId::Wago, "other", "other");
        let results = interleave(vec![vec![first.clone()], vec![duplicate, other]]);
        let names: Vec<String> = results.into_iter().map(|addon| addon.name).collect();
        assert_eq!(names, ["first", "other"]);

        // Keys are source-qualified: the same external id at another source is
        // a distinct addon and must not be removed.
        let cross_source = addon(AddonSourceId::Wago, "shared", "cross-source");
        assert_eq!(interleave(vec![vec![first], vec![cross_source]]).len(), 2);
    }

    #[test]
    fn category_tags_only_override_an_unselected_category() {
        assert_eq!(
            effective_query("  minimap  ", None),
            (String::new(), Some(AddonCategory::Maps))
        );
        assert_eq!(
            effective_query("minimap", Some(AddonCategory::Bags)),
            ("minimap".to_string(), Some(AddonCategory::Bags))
        );
        assert_eq!(effective_query(" weak ", None), ("weak".to_string(), None));
    }

    #[test]
    fn source_filter_only_changes_visibility() {
        let results = vec![
            addon(AddonSourceId::CurseForge, "c", "Curse"),
            addon(AddonSourceId::Wago, "w", "Wago"),
        ];
        assert_eq!(visible_results(&results, None).len(), 2);
        let visible = visible_results(&results, Some(AddonSourceId::Wago));
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].name, "Wago");
    }

    #[test]
    fn install_release_uses_default_channel_then_alpha_fallback() {
        let stable = release("stable", ReleaseChannel::Stable, "2026-01-01T00:00:00");
        let alpha = release("alpha", ReleaseChannel::Alpha, "2026-02-01T00:00:00");
        let mut remote = addon(AddonSourceId::CurseForge, "id", "Addon");
        remote.releases = vec![alpha.clone(), stable.clone()];
        assert_eq!(
            release_to_install(&remote, ReleaseChannel::Stable).map(|release| release.id),
            Some("stable".to_string())
        );
        assert_eq!(
            release_to_install(&remote, ReleaseChannel::Alpha).map(|release| release.id),
            Some("alpha".to_string())
        );
        remote.releases = vec![alpha];
        assert_eq!(
            release_to_install(&remote, ReleaseChannel::Stable).map(|release| release.id),
            Some("alpha".to_string())
        );
    }

    #[test]
    fn card_action_precedence_and_website_rules_match_the_spec() {
        let mut remote = addon(AddonSourceId::CurseForge, "id", "Addon");
        let release = release("1", ReleaseChannel::Stable, "2026-01-01T00:00:00");
        assert_eq!(
            card_action_kind(&remote, Some(&release), Some(0.5), true),
            CardActionKind::Progress
        );
        assert_eq!(
            card_action_kind(&remote, Some(&release), None, true),
            CardActionKind::Installed
        );
        assert_eq!(
            card_action_kind(&remote, Some(&release), None, false),
            CardActionKind::Install
        );
        assert_eq!(
            card_action_kind(&remote, None, None, false),
            CardActionKind::Unavailable
        );
        remote.downloads_allowed = false;
        assert!(needs_website(&remote, &release));
        assert_eq!(
            card_action_kind(&remote, Some(&release), None, false),
            CardActionKind::Website
        );
        remote.downloads_allowed = true;
        let empty = AddonRelease {
            download_url: String::new(),
            ..release
        };
        assert!(needs_website(&remote, &empty));
        assert_eq!(
            card_action_kind(&remote, Some(&empty), None, false),
            CardActionKind::Website
        );
    }

    #[test]
    fn metadata_marks_github_stars_and_includes_relative_date_and_version() {
        let now = parse_naive("2026-12-17T12:00:00").unwrap();
        let mut remote = addon(AddonSourceId::GitHub, "id", "Addon");
        remote.download_count = Some(999);
        let release = AddonRelease {
            version: "2.0".to_string(),
            released_at: Some("2026-12-17T11:59:00".to_string()),
            ..Default::default()
        };
        assert_eq!(
            discover_meta(&remote, Some(&release), now),
            "★ 999   vor 1 Min.   2.0"
        );
        remote.source = AddonSourceId::CurseForge;
        remote.updated_at = Some("2026-12-17T11:59:00".to_string());
        assert_eq!(discover_meta(&remote, None, now), "999 DL   vor 1 Min.");
    }

    #[test]
    fn source_configuration_invalidates_but_default_channel_does_not() {
        let old = AppSettings::default();
        let mut new = old.clone();
        assert!(!source_configuration_changed(&old, &new));
        new.default_channel = ReleaseChannel::Alpha;
        assert!(!source_configuration_changed(&old, &new));
        new.disabled_sources = vec![AddonSourceId::Wago];
        assert!(source_configuration_changed(&old, &new));
        let mut new = old.clone();
        new.curseforge_api_key = Some("synthetic-new-key".to_string());
        assert!(source_configuration_changed(&old, &new));
    }

    #[test]
    fn labels_problems_and_generations_are_deterministic() {
        assert_eq!(
            install_label(&release("1", ReleaseChannel::Beta, "2026-01-01T00:00:00")),
            "Installieren (Beta)"
        );
        assert_eq!(
            source_problem("Wago", Some("key missing"), Some("request failed")),
            Some("Wago: key missing".to_string())
        );
        assert_eq!(source_problem("Wago", None, None), None);
        assert!(discover_subtitle(&installation()).contains("Retail 11.2.5"));
        assert!(discover_subtitle(&installation()).contains("owner/repo oder URL"));
        assert!(generation_is_current(3, 3));
        assert!(!generation_is_current(2, 3));
    }

    #[tokio::test]
    async fn browse_all_keeps_successes_and_reports_failed_sources() {
        let a = MockSource::new(
            AddonSourceId::CurseForge,
            Ok(vec![
                addon(AddonSourceId::CurseForge, "a1", "A1"),
                addon(AddonSourceId::CurseForge, "a2", "A2"),
            ]),
        );
        let b = MockSource::new(AddonSourceId::Wago, Err("synthetic failure".to_string()));
        let c = MockSource::new(
            AddonSourceId::TukUi,
            Ok(vec![addon(AddonSourceId::TukUi, "c1", "C1")]),
        );
        let calls = [&a, &b, &c].map(|source| source.calls.clone());
        let queries = [&a, &b, &c].map(|source| source.queries.clone());
        let sources: Vec<SharedSource> = vec![Arc::new(a), Arc::new(b), Arc::new(c)];

        let (results, errors) = browse_all(
            sources,
            String::new(),
            GameFlavor::Retail,
            Some(AddonCategory::Maps),
        )
        .await;
        let names: Vec<String> = results.into_iter().map(|addon| addon.name).collect();
        assert_eq!(names, ["A1", "C1", "A2"]);
        assert_eq!(errors.len(), 1);
        assert!(errors[&AddonSourceId::Wago].contains("synthetic failure"));
        for call in calls {
            assert_eq!(call.load(Ordering::SeqCst), 1);
        }
        for query in queries {
            assert_eq!(
                query.lock().unwrap().as_slice(),
                [(String::new(), GameFlavor::Retail, Some(AddonCategory::Maps))]
            );
        }
    }
}
