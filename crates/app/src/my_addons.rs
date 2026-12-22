//! My Addons presentation model and GPUI page.
//!
//! Pure filtering, badge, and label helpers are kept independent of rendering
//! so the Flutter behavior can be tested without a display.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    input::InputEvent,
    menu::{DropdownMenu, PopupMenuItem},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use url::Url;
use wow_butler_core::format::format_interface;
use wow_butler_core::models::{AddonSourceId, GameFlavor, InstalledAddon, WowInstallation};
use wow_butler_core::strings::WEBSITE_ONLY_MESSAGE;
use wow_butler_services::{AddonsController, AddonsState, QueueItem};
use wow_butler_sources::ApiClient;

use crate::activity::ActivityLog;
use crate::design::{
    BadgeTone, ButtonKind, Icon, IconName, InputState, NoticeTone, badge_with_colors, button, card,
    checkbox, confirmation_dialog, current as current_design, icon_button, input_state, notice,
    progress_with_style, search_input, small_button, status_pill as render_status_pill,
};
use crate::theme::{Accents, FONT_MONO, Tokens, fl};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddonFilter {
    All,
    Updates,
    Pinned,
    Ignored,
    External,
    WebsiteOnly,
}

impl AddonFilter {
    pub const VALUES: [Self; 6] = [
        Self::All,
        Self::Updates,
        Self::Pinned,
        Self::Ignored,
        Self::External,
        Self::WebsiteOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Alle",
            Self::Updates => "Updates",
            Self::Pinned => "Gepinnt",
            Self::Ignored => "Ignoriert",
            Self::External => "Extern",
            Self::WebsiteOnly => "Nur Website",
        }
    }

    fn optional(self) -> bool {
        matches!(self, Self::External | Self::WebsiteOnly)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterCounts {
    pub all: usize,
    pub updates: usize,
    pub pinned: usize,
    pub ignored: usize,
    pub external: usize,
    pub website_only: usize,
}

impl FilterCounts {
    pub fn of(addons: &[InstalledAddon]) -> Self {
        Self {
            all: addons.len(),
            // Deliberately matches AddonsState::updatable, while the Updates
            // filter below uses has_update and therefore also includes website.
            updates: addons
                .iter()
                .filter(|addon| addon.has_update() && !addon.update_needs_website())
                .count(),
            pinned: addons.iter().filter(|addon| addon.pinned).count(),
            ignored: addons.iter().filter(|addon| addon.ignored).count(),
            external: addons.iter().filter(|addon| is_external(addon)).count(),
            website_only: addons
                .iter()
                .filter(|addon| addon.is_managed() && !addon.downloads_allowed)
                .count(),
        }
    }

    pub fn get(self, filter: AddonFilter) -> usize {
        match filter {
            AddonFilter::All => self.all,
            AddonFilter::Updates => self.updates,
            AddonFilter::Pinned => self.pinned,
            AddonFilter::Ignored => self.ignored,
            AddonFilter::External => self.external,
            AddonFilter::WebsiteOnly => self.website_only,
        }
    }

    pub fn is_visible(self, filter: AddonFilter, current: AddonFilter) -> bool {
        !filter.optional() || self.get(filter) > 0 || current == filter
    }
}

pub fn is_external(addon: &InstalledAddon) -> bool {
    !addon.is_managed() && addon.external
}

pub fn matches_filter(addon: &InstalledAddon, filter: AddonFilter) -> bool {
    match filter {
        AddonFilter::All => true,
        AddonFilter::Updates => addon.has_update(),
        AddonFilter::Pinned => addon.pinned,
        AddonFilter::Ignored => addon.ignored,
        AddonFilter::External => is_external(addon),
        AddonFilter::WebsiteOnly => addon.is_managed() && !addon.downloads_allowed,
    }
}

pub fn matches_search(addon: &InstalledAddon, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || addon.name.to_lowercase().contains(&query)
        || addon
            .author
            .as_deref()
            .is_some_and(|author| author.to_lowercase().contains(&query))
        || addon
            .folders
            .iter()
            .any(|folder| folder.to_lowercase().contains(&query))
}

pub fn visible_addons(
    addons: &[InstalledAddon],
    filter: AddonFilter,
    query: &str,
) -> Vec<InstalledAddon> {
    addons
        .iter()
        .filter(|addon| matches_filter(addon, filter) && matches_search(addon, query))
        .cloned()
        .collect()
}

pub fn selected_addons(
    addons: &[InstalledAddon],
    selected: &HashSet<String>,
) -> Vec<InstalledAddon> {
    addons
        .iter()
        .filter(|addon| selected.contains(&addon.id))
        .cloned()
        .collect()
}

pub fn prune_selection(selected: &mut HashSet<String>, addons: &[InstalledAddon]) {
    selected.retain(|id| addons.iter().any(|addon| &addon.id == id));
}

pub fn all_checked(visible: &[InstalledAddon], selected: &HashSet<String>) -> bool {
    !visible.is_empty() && visible.iter().all(|addon| selected.contains(&addon.id))
}

pub fn toggle_all_visible(visible: &[InstalledAddon], selected: &mut HashSet<String>) {
    if all_checked(visible, selected) {
        // Flutter clears the entire selection, including hidden selected rows.
        selected.clear();
    } else {
        selected.extend(visible.iter().map(|addon| addon.id.clone()));
    }
}

pub fn reset_for_installation(filter: &mut AddonFilter, selected: &mut HashSet<String>) {
    *filter = AddonFilter::All;
    selected.clear();
}

pub fn status_pill(addon: &InstalledAddon) -> (&'static str, BadgeTone) {
    if is_external(addon) {
        ("EXTERN", BadgeTone::Amber)
    } else if !addon.is_managed() {
        ("LOKAL", BadgeTone::Neutral)
    } else if addon.ignored {
        ("IGNORIERT", BadgeTone::Neutral)
    } else if addon.pinned {
        ("GEPINNT", BadgeTone::Blue)
    } else if addon.update_needs_website() {
        ("UPDATE · WEBSITE", BadgeTone::Amber)
    } else if !addon.downloads_allowed {
        ("NUR WEBSITE", BadgeTone::Neutral)
    } else if addon.has_update() {
        ("UPDATE", BadgeTone::Orange)
    } else {
        ("AKTUELL", BadgeTone::Green)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceBadge {
    pub label: String,
    pub foreground: Hsla,
    pub background: Hsla,
}

pub fn source_badge(addon: &InstalledAddon, tokens: &Tokens, accents: &Accents) -> SourceBadge {
    if addon.source.is_none() && addon.external {
        return SourceBadge {
            label: "Extern".to_string(),
            foreground: accents.amber.into(),
            background: Hsla::from(accents.amber).opacity(0.14),
        };
    }
    let Some(source) = addon.source else {
        return SourceBadge {
            label: "Lokal".to_string(),
            foreground: tokens.fg2.into(),
            background: tokens.chip.into(),
        };
    };
    let (foreground, opacity) = match source {
        AddonSourceId::CurseForge => (accents.orange, 0.12),
        AddonSourceId::Wago => (accents.blue_light, 0.14),
        AddonSourceId::WowUp => (fl(0xFF8B5CF6), 0.14),
        AddonSourceId::TukUi => (fl(0xFF0D9488), 0.14),
        AddonSourceId::WowInterface => (fl(0xFF65A30D), 0.14),
        AddonSourceId::GitHub => {
            return SourceBadge {
                label: source.label().to_string(),
                foreground: tokens.fg2.into(),
                background: tokens.chip.into(),
            };
        }
    };
    SourceBadge {
        label: source.label().to_string(),
        foreground: foreground.into(),
        background: Hsla::from(foreground).opacity(opacity),
    }
}

/// Source colors for a remote result, shared by Discover and remote detail.
pub fn remote_source_badge(
    source: AddonSourceId,
    tokens: &Tokens,
    accents: &Accents,
) -> SourceBadge {
    source_badge(
        &InstalledAddon {
            source: Some(source),
            ..Default::default()
        },
        tokens,
        accents,
    )
}

pub fn game_version_of(addon: &InstalledAddon, installation: &WowInstallation) -> String {
    let interface = addon
        .interfaces
        .iter()
        .copied()
        .find(|interface| GameFlavor::from_interface(*interface) == installation.flavor)
        .or_else(|| addon.interfaces.first().copied());
    if let Some(interface) = interface {
        return format_interface(interface);
    }
    installation
        .game_version
        .as_deref()
        .map(|version| version.split('.').take(3).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| "—".to_string())
}

pub fn show_newer_version(addon: &InstalledAddon) -> bool {
    addon.newer_available() && !addon.ignored
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowAction {
    Progress(f64),
    Website,
    Update,
    None,
}

pub fn row_action(addon: &InstalledAddon, queued: Option<&QueueItem>) -> RowAction {
    if let Some(queued) = queued {
        RowAction::Progress(queued.progress)
    } else if addon.update_needs_website() {
        RowAction::Website
    } else if addon.has_update() {
        RowAction::Update
    } else {
        RowAction::None
    }
}

pub fn website_only_notice(count: usize) -> String {
    let subject = if count == 1 {
        "Ein Addon gibt".to_string()
    } else {
        format!("{count} Addons gibt")
    };
    format!(
        "{subject} es nur über die Website: Die Autoren erlauben keine direkten Downloads über Drittanbieter-Programme, und keine andere Quelle führt sie. Mit „Website“ lädst du ein Update im Browser herunter; WoW Butler installiert es danach automatisch."
    )
}

pub fn update_all_label(updates: usize) -> String {
    if updates > 0 {
        format!("Alle aktualisieren ({updates})")
    } else {
        "Alles aktuell".to_string()
    }
}

pub fn check_label(checking: bool) -> &'static str {
    if checking {
        "Prüfe…"
    } else {
        "Nach Updates suchen"
    }
}

pub fn batch_count_label(count: usize) -> String {
    format!("{count} ausgewählt")
}

pub fn batch_pin_target(selected: &[InstalledAddon]) -> bool {
    !selected.iter().all(|addon| addon.pinned)
}

pub fn batch_ignore_target(selected: &[InstalledAddon]) -> bool {
    !selected.iter().all(|addon| addon.ignored)
}

pub fn uninstall_title(count: usize) -> String {
    format!("{count} Addons deinstallieren?")
}

pub fn uninstall_message(selected: &[InstalledAddon]) -> String {
    selected
        .iter()
        .map(|addon| format!("• {}", addon.name))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn empty_text(addons_empty: bool) -> &'static str {
    if addons_empty {
        "Noch keine Addons installiert – unter „Entdecken“ findest du welche."
    } else {
        "Keine Addons für diesen Filter."
    }
}

pub fn initials(name: &str) -> String {
    let filtered: String = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == ' ')
        .collect();
    let initials: String = filtered
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    }
}

#[derive(Clone, Debug)]
pub enum MyAddonsEvent {
    OpenAddon(String),
    OpenWebsite(Box<InstalledAddon>),
}

type DialogCallback = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) -> bool>;

pub struct MyAddonsPage {
    installation: WowInstallation,
    controller: AddonsController,
    activity: ActivityLog,
    api: ApiClient,
    cache_dir: PathBuf,
    filter: AddonFilter,
    selected: HashSet<String>,
    query: String,
    search: Entity<InputState>,
    _search_subscription: Option<Subscription>,
}

impl EventEmitter<MyAddonsEvent> for MyAddonsPage {}

struct PageModel {
    state: AddonsState,
    visible: Vec<InstalledAddon>,
    selected: Vec<InstalledAddon>,
    counts: FilterCounts,
    all_checked: bool,
}

struct RowModel {
    addon: InstalledAddon,
    last: bool,
    checked: bool,
    queued: Option<QueueItem>,
}

impl MyAddonsPage {
    pub fn new(
        window: &mut Window,
        installation: WowInstallation,
        controller: AddonsController,
        activity: ActivityLog,
        api: ApiClient,
        cache_dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = input_state(
            window,
            cx,
            "".into(),
            "Installierte Addons filtern…".into(),
            false,
        );
        let subscription = cx.subscribe(&search, |page, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                page.query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        Self {
            installation,
            controller,
            activity,
            api,
            cache_dir,
            filter: AddonFilter::All,
            selected: HashSet::new(),
            query: String::new(),
            search,
            _search_subscription: Some(subscription),
        }
    }

    pub fn set_installation(
        &mut self,
        installation: WowInstallation,
        controller: AddonsController,
        cx: &mut Context<Self>,
    ) {
        self.installation = installation;
        self.controller = controller;
        reset_for_installation(&mut self.filter, &mut self.selected);
        // Deliberately keep the search input and query, as Flutter does.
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

    fn selected(&self) -> Vec<InstalledAddon> {
        selected_addons(&self.controller.state().addons, &self.selected)
    }

    fn model(&mut self) -> PageModel {
        let state = self.controller.state();
        prune_selection(&mut self.selected, &state.addons);
        let visible = visible_addons(&state.addons, self.filter, &self.query);
        let selected = selected_addons(&state.addons, &self.selected);
        let counts = FilterCounts::of(&state.addons);
        let all_checked = all_checked(&visible, &self.selected);
        PageModel {
            state,
            visible,
            selected,
            counts,
            all_checked,
        }
    }

    fn rescan(&self, rematch: bool, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.rescan(rematch).await;
        });
    }

    fn check_updates(&self, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.check_updates(false).await;
        });
    }

    fn update_all(&self, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.update_all().await;
        });
    }

    fn update_addon(&self, addon: InstalledAddon, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.update(&addon).await;
        });
    }

    fn install_zip(&self, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            if let Some(path) = crate::platform::pick_zip_file().await {
                let _ = controller.install_archive(&path).await;
            }
        });
    }

    fn open_addons_folder(&self) {
        if let Err(error) = crate::platform::open_folder(&self.installation.addons_path()) {
            self.activity.error(format!(
                "AddOns-Ordner konnte nicht geöffnet werden: {error}"
            ));
        }
    }

    fn set_selected(&mut self, id: String, checked: bool, cx: &mut Context<Self>) {
        if checked {
            self.selected.insert(id);
        } else {
            self.selected.remove(&id);
        }
        cx.notify();
    }

    fn batch_update(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        self.selected.clear();
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.update_many(&selected).await;
        });
        cx.notify();
    }

    fn batch_pin(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        let pin = batch_pin_target(&selected);
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        self.selected.clear();
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.set_pinned(&ids, pin).await;
        });
        cx.notify();
    }

    fn batch_ignore(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        let ignore = batch_ignore_target(&selected);
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        self.selected.clear();
        let controller = self.controller.clone();
        self.spawn_task(cx, async move {
            controller.set_ignored(&ids, ignore).await;
        });
        cx.notify();
    }

    fn uninstall_selected(&self, selected: Vec<InstalledAddon>, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        crate::app::runtime().spawn(async move {
            controller.uninstall_many(&selected).await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |page, cx| {
                    page.selected.clear();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn batch_uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected();
        let title = uninstall_title(selected.len());
        let message = uninstall_message(&selected);
        let weak = cx.entity().downgrade();
        let on_ok: DialogCallback = Rc::new(move |_, _, cx| {
            let _ = weak.update(cx, |page, cx| {
                page.uninstall_selected(selected.clone(), cx);
            });
            true
        });
        let on_cancel: DialogCallback = Rc::new(|_, _, _| true);
        window.open_alert_dialog(cx, move |_, _, cx| {
            confirmation_dialog(
                cx,
                title.clone().into(),
                message.clone().into(),
                "Deinstallieren".into(),
                true,
                {
                    let on_ok = on_ok.clone();
                    move |event, window, cx| on_ok(event, window, cx)
                },
                {
                    let on_cancel = on_cancel.clone();
                    move |event, window, cx| on_cancel(event, window, cx)
                },
            )
        });
    }

    fn scan_menu(
        &self,
        cx: &mut Context<Self>,
        scanning: bool,
        tokens: &Tokens,
    ) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let button = icon_button("scan-menu", IconName::Ellipsis, "Scannen", scanning, cx)
            .w(px(36.))
            .h(px(36.))
            .tooltip("Scannen");
        let button = if scanning {
            button.icon(Spinner::new().with_size(px(16.)).color(tokens.muted.into()))
        } else {
            button
        };
        button.dropdown_menu(move |menu, _, _| {
            menu.item(
                PopupMenuItem::new("Addon-Ordner neu scannen")
                    .icon(Icon::new(IconName::Folder).with_size(px(18.)))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            let _ = weak.update(cx, |page, cx| page.rescan(false, cx));
                        }
                    }),
            )
            .item(
                PopupMenuItem::new("Alle Addons neu zuordnen")
                    .icon(Icon::new(IconName::RefreshCw).with_size(px(18.)))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            let _ = weak.update(cx, |page, cx| page.rescan(true, cx));
                        }
                    }),
            )
            .item(
                PopupMenuItem::new("ZIP-Datei installieren …")
                    .icon(Icon::new(IconName::Download).with_size(px(18.)))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            let _ = weak.update(cx, |page, cx| page.install_zip(cx));
                        }
                    }),
            )
            .item(
                PopupMenuItem::new("AddOns-Ordner öffnen")
                    .icon(Icon::new(IconName::ExternalLink).with_size(px(18.)))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            let _ = weak.update(cx, |page, _| page.open_addons_folder());
                        }
                    }),
            )
        })
    }

    fn website_notice(&self, cx: &mut Context<Self>, count: usize) -> AnyElement {
        notice(
            None,
            website_only_notice(count).into(),
            Some(
                small_button(
                    "website-notice-show",
                    "Anzeigen",
                    ButtonKind::Outline,
                    false,
                    cx,
                )
                .on_click(cx.listener(|page, _, _, cx| {
                    page.filter = AddonFilter::WebsiteOnly;
                    cx.notify();
                }))
                .into_any_element(),
            ),
            NoticeTone::Warning,
            cx,
        )
    }

    fn render_header(
        &self,
        cx: &mut Context<Self>,
        model: &PageModel,
        tokens: &Tokens,
        accents: &Accents,
    ) -> impl IntoElement {
        let updates = model.counts.updates;
        let checking = model.state.checking;
        let path = self.installation.addons_path().display().to_string();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(28.))
            .pt(px(24.))
            .pb(px(16.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(24.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(tokens.fg)
                                    .child("Meine Addons"),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.))
                                    .text_color(tokens.muted)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(path),
                            ),
                    )
                    .child(self.scan_menu(cx, model.state.scanning, tokens))
                    .child(
                        button(
                            "check-updates",
                            check_label(checking),
                            ButtonKind::Outline,
                            checking,
                            cx,
                        )
                        .icon(Icon::new(IconName::RefreshCw).with_size(px(15.)))
                        .on_click(cx.listener(|page, _, _, cx| {
                            cx.stop_propagation();
                            page.check_updates(cx);
                        })),
                    )
                    .child(
                        button(
                            "update-all",
                            update_all_label(updates),
                            ButtonKind::Primary,
                            updates == 0,
                            cx,
                        )
                        .icon(Icon::new(IconName::Download).with_size(px(15.)))
                        .on_click(cx.listener(|page, _, _, cx| {
                            cx.stop_propagation();
                            page.update_all(cx);
                        })),
                    ),
            )
            .when(model.counts.website_only > 0, |this| {
                this.child(self.website_notice(cx, model.counts.website_only))
            })
            .child(if model.selected.is_empty() {
                self.render_filters(cx, model, tokens, accents)
            } else {
                self.render_batch(cx, model, tokens, accents)
            })
    }

    fn render_filters(
        &self,
        cx: &mut Context<Self>,
        model: &PageModel,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let mut pills = Vec::new();
        for filter in AddonFilter::VALUES {
            if model.counts.is_visible(filter, self.filter) {
                pills.push(self.filter_pill(
                    filter,
                    model.counts.get(filter),
                    self.filter == filter,
                    tokens,
                    accents,
                    cx,
                ));
            }
        }
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .child(
                div()
                    .w(px(280.))
                    .flex_none()
                    .child(search_input(&self.search, cx)),
            )
            .child(
                div()
                    .id("filter-pills")
                    .flex_1()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(pills),
            )
            .into_any_element()
    }

    fn filter_pill(
        &self,
        filter: AddonFilter,
        count: usize,
        active: bool,
        tokens: &Tokens,
        accents: &Accents,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let foreground = if active { tokens.sel_fg } else { tokens.muted };
        let background: Hsla = if active {
            tokens.sel.into()
        } else {
            tokens.surface.into()
        };
        div()
            .id(format!("filter-{}", filter.label()))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(if active { accents.blue } else { tokens.border })
            .bg(background)
            .hover(|style| style.bg(tokens.alt))
            .on_click(cx.listener(move |page, _, _, cx| {
                page.filter = filter;
                cx.notify();
            }))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(foreground)
                    .child(filter.label()),
            )
            .child(
                div()
                    .opacity(0.8)
                    .font_family(FONT_MONO)
                    .text_size(px(11.))
                    .text_color(foreground)
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    fn render_batch(
        &self,
        cx: &mut Context<Self>,
        model: &PageModel,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(36.))
            .pl(px(14.))
            .pr(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(accents.blue_light)
            .bg(tokens.sel)
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.sel_fg)
                    .child(batch_count_label(model.selected.len())),
            )
            .child(batch_action(
                "Aktualisieren",
                tokens,
                tokens.fg,
                cx.listener(|page, _, _, cx| page.batch_update(cx)),
            ))
            .child(batch_action(
                "Pinnen",
                tokens,
                tokens.fg,
                cx.listener(|page, _, _, cx| page.batch_pin(cx)),
            ))
            .child(batch_action(
                "Ignorieren",
                tokens,
                tokens.fg,
                cx.listener(|page, _, _, cx| page.batch_ignore(cx)),
            ))
            .child(batch_action(
                "Deinstallieren",
                tokens,
                accents.red,
                cx.listener(|page, _, window, cx| page.batch_uninstall(window, cx)),
            ))
            .child(div().flex_none().w(px(4.)))
            .child(
                icon_button("batch-clear", IconName::X, "Auswahl aufheben", false, cx)
                    .w(px(26.))
                    .h(px(26.))
                    .text_color(tokens.sel_fg)
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.selected.clear();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_table(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        model: &PageModel,
        tokens: &Tokens,
        accents: &Accents,
    ) -> impl IntoElement {
        let loading =
            !model.state.loaded || (model.state.scanning && model.state.addons.is_empty());
        let rows = model.visible.iter().enumerate().map(|(index, addon)| {
            let row = RowModel {
                addon: addon.clone(),
                last: index + 1 == model.visible.len(),
                checked: self.selected.contains(&addon.id),
                queued: model.state.queued(&addon.id).cloned(),
            };
            self.render_row(window, cx, &row, tokens, accents)
        });
        let body = if loading {
            div()
                .flex()
                .items_center()
                .justify_center()
                .p(px(32.))
                .child(Spinner::new().with_size(px(22.)).color(accents.blue.into()))
                .into_any_element()
        } else if model.visible.is_empty() {
            div()
                .flex()
                .items_center()
                .justify_center()
                .px(px(16.))
                .py(px(32.))
                .text_size(px(13.))
                .text_color(tokens.muted)
                .child(empty_text(model.state.addons.is_empty()))
                .into_any_element()
        } else {
            div().flex().flex_col().children(rows).into_any_element()
        };
        div().flex_none().mx(px(28.)).mb(px(24.)).child(card(
            div()
                .flex()
                .flex_col()
                .child(self.render_table_header(cx, model, tokens))
                .child(body),
            cx,
        ))
    }

    fn render_table_header(
        &self,
        cx: &mut Context<Self>,
        model: &PageModel,
        tokens: &Tokens,
    ) -> impl IntoElement {
        let visible = model.visible.clone();
        div()
            .flex()
            .items_center()
            .w_full()
            .px(px(16.))
            .py(px(10.))
            .bg(tokens.alt)
            .border_b_1()
            .border_color(tokens.border)
            .child(addon_columns([
                checkbox("addon-select-all", model.all_checked)
                    .on_change(cx.listener(move |page, checked, _, cx| {
                        cx.stop_propagation();
                        if *checked {
                            page.selected
                                .extend(visible.iter().map(|addon| addon.id.clone()));
                        } else {
                            page.selected.clear();
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                caption("ADDON", tokens),
                caption("VERSION", tokens),
                caption("QUELLE", tokens),
                caption("SPIEL", tokens),
                caption("STATUS", tokens),
                div().into_any_element(),
            ]))
    }

    fn render_row(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        model: &RowModel,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        let addon = &model.addon;
        let id = addon.id.clone();
        let action = row_action(addon, model.queued.as_ref());
        let source = source_badge(addon, tokens, accents);
        let (status, tone) = status_pill(addon);
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let thumbnail_url = addon.thumbnail_url.clone();
        let thumbnail_name = addon.name.clone();
        let thumbnail =
            window.use_keyed_state(format!("addon-thumbnail-{id}"), cx, |window, cx| {
                Thumbnail::new(
                    thumbnail_url.clone(),
                    thumbnail_name.clone(),
                    api.clone(),
                    cache_dir.clone(),
                    window,
                    cx,
                )
            });
        let version = addon
            .installed_version
            .clone()
            .unwrap_or_else(|| "—".to_string());
        let newer = show_newer_version(addon).then(|| {
            addon
                .latest_release
                .as_ref()
                .map(|release| release.version.clone())
                .unwrap_or_default()
        });
        let author = addon
            .author
            .clone()
            .or_else(|| addon.folders.first().cloned())
            .unwrap_or_default();
        let game = game_version_of(addon, &self.installation);
        let row_background: Hsla = if model.checked {
            tokens.sel.into()
        } else {
            transparent_white()
        };
        let event_id = id.clone();

        div()
            .id(format!("addon-row-{id}"))
            .flex()
            .items_center()
            .w_full()
            .px(px(16.))
            .py(px(10.))
            .bg(row_background)
            .hover(|style| style.bg(tokens.hover))
            .border_b_1()
            .border_color(tokens.border)
            .when(model.last, |this| this.border_b_0())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(MyAddonsEvent::OpenAddon(event_id.clone()));
            }))
            .child(addon_columns([
                checkbox(format!("addon-check-{id}"), model.checked)
                    .on_change(cx.listener(move |page, checked, _, cx| {
                        cx.stop_propagation();
                        page.set_selected(id.clone(), *checked, cx);
                    }))
                    .into_any_element(),
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(thumbnail)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.fg)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(addon.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(tokens.muted)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(author),
                            ),
                    )
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(12.))
                            .text_color(tokens.fg2)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(version),
                    )
                    .when_some(newer, |this, version| {
                        this.child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(12.))
                                .text_color(accents.orange)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(format!("→ {version}")),
                        )
                    })
                    .into_any_element(),
                badge_with_colors(source.label, source.foreground, source.background),
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(12.))
                    .text_color(tokens.muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(game)
                    .into_any_element(),
                render_status_pill(status, tone, cx),
                self.render_row_action(cx, addon, action, tokens, accents),
            ]))
            .into_any_element()
    }

    fn render_row_action(
        &self,
        cx: &mut Context<Self>,
        addon: &InstalledAddon,
        action: RowAction,
        tokens: &Tokens,
        accents: &Accents,
    ) -> AnyElement {
        match action {
            RowAction::Progress(progress) => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().child(progress_with_style(
                    format!("addon-progress-{}", addon.id),
                    Some(progress as f32),
                    4.0,
                    accents.blue.into(),
                    cx,
                )))
                .child(
                    div()
                        .w(px(36.))
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .text_color(tokens.muted)
                        .text_align(TextAlign::Right)
                        .child(format!("{}%", (progress * 100.0).round() as i64)),
                )
                .into_any_element(),
            RowAction::Website => small_button(
                format!("addon-website-{}", addon.id),
                "Website",
                ButtonKind::OutlineBlue,
                false,
                cx,
            )
            .icon(Icon::new(IconName::ExternalLink).with_size(px(14.)))
            .tooltip(WEBSITE_ONLY_MESSAGE)
            .on_click(cx.listener({
                let addon = addon.clone();
                move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(MyAddonsEvent::OpenWebsite(Box::new(addon.clone())));
                }
            }))
            .into_any_element(),
            RowAction::Update => small_button(
                format!("addon-update-{}", addon.id),
                "Aktualisieren",
                ButtonKind::OutlineBlue,
                false,
                cx,
            )
            .on_click(cx.listener({
                let addon = addon.clone();
                move |page, _, _, cx| {
                    cx.stop_propagation();
                    page.update_addon(addon.clone(), cx);
                }
            }))
            .into_any_element(),
            RowAction::None => div().text_color(tokens.muted).child("—").into_any_element(),
        }
    }
}

impl Render for MyAddonsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model();
        let design = current_design(cx);
        let tokens = design.tokens;
        let accents = design.accents;
        div()
            .id("my-addons-scroll")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .min_h_0()
            .child(self.render_header(cx, &model, &tokens, &accents))
            .child(self.render_table(window, cx, &model, &tokens, &accents))
    }
}

pub struct Thumbnail {
    name: String,
    image: Option<Arc<Image>>,
    size: f32,
}

impl Thumbnail {
    pub fn new(
        url: Option<String>,
        name: String,
        api: ApiClient,
        cache_dir: PathBuf,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self {
            name,
            image: None,
            size: 34.0,
        };
        let Some(url) = url.filter(|url| !url.trim().is_empty()) else {
            return this;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::app::runtime().spawn(async move {
            let image = load_thumbnail(&url, &api, &cache_dir).await;
            let _ = tx.send(image);
        });
        cx.spawn(async move |weak, cx| {
            if let Some(Some((format, bytes))) = rx.recv().await {
                let _ = weak.update(cx, |this, cx| {
                    this.image = Some(Arc::new(Image::from_bytes(format, bytes)));
                    cx.notify();
                });
            }
        })
        .detach();
        this
    }

    pub fn with_size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl Render for Thumbnail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = current_design(cx).tokens;
        div()
            .w(px(self.size))
            .h(px(self.size))
            .flex_none()
            .overflow_hidden()
            .rounded(px(if self.size >= 56.0 { 8.0 } else { 6.0 }))
            .border_1()
            .border_color(tokens.border)
            .bg(tokens.alt)
            .child(if let Some(image) = &self.image {
                img(ImageSource::Image(image.clone()))
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(if self.size >= 56.0 {
                        16.0
                    } else if self.size >= 40.0 {
                        12.0
                    } else {
                        11.0
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.fg2)
                    .child(initials(&self.name))
                    .into_any_element()
            })
    }
}

pub(crate) async fn load_thumbnail(
    url: &str,
    api: &ApiClient,
    cache_dir: &Path,
) -> Option<(ImageFormat, Vec<u8>)> {
    let url = Url::parse(url).ok()?;
    let mut hasher = DefaultHasher::new();
    url.as_str().hash(&mut hasher);
    let path = cache_dir
        .join("thumbnails")
        .join(format!("{:x}.img", hasher.finish()));
    if let Ok(bytes) = tokio::fs::read(&path).await {
        if let Some(format) = image_format(&bytes) {
            return Some((format, bytes));
        }
        let _ = tokio::fs::remove_file(&path).await;
    }
    // Never expose a partial download as a cached image. Invalid or interrupted
    // downloads are removed and retried on the next render.
    let partial = path.with_extension("partial");
    let _ = tokio::fs::remove_file(&partial).await;
    api.download(&url, &partial, None, None).await.ok()?;
    let bytes = tokio::fs::read(&partial).await.ok()?;
    let Some(format) = image_format(&bytes) else {
        let _ = tokio::fs::remove_file(&partial).await;
        return None;
    };
    tokio::fs::rename(&partial, &path).await.ok()?;
    Some((format, bytes))
}

fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"GIF8") {
        Some(ImageFormat::Gif)
    } else {
        None
    }
}

fn caption(label: &'static str, tokens: &Tokens) -> AnyElement {
    div()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(tokens.muted)
        .child(label)
        .into_any_element()
}

fn batch_action(
    label: &'static str,
    tokens: &Tokens,
    color: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(format!("batch-{label}"))
        .flex_none()
        .px(px(10.))
        .py(px(5.))
        .ml(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(tokens.border)
        .bg(tokens.surface)
        .hover(|style| style.bg(tokens.alt))
        .on_click(on_click)
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(label),
        )
        .into_any_element()
}

fn addon_columns(cells: [AnyElement; 7]) -> AnyElement {
    let mut cells = cells.into_iter();
    let next = |cells: &mut std::array::IntoIter<AnyElement, 7>| {
        cells.next().expect("seven addon columns")
    };
    div()
        .flex()
        .items_center()
        .w_full()
        .child(div().w(px(28.)).flex_none().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(div().flex_grow(24.0).min_w_0().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(div().flex_grow(16.0).min_w_0().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(div().w(px(104.)).flex_none().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(div().w(px(72.)).flex_none().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(div().w(px(104.)).flex_none().child(next(&mut cells)))
        .child(div().flex_none().w(px(12.)))
        .child(
            div()
                .w(px(118.))
                .flex_none()
                .flex()
                .justify_end()
                .child(next(&mut cells)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports avoid gpui-kit's exported `test` attribute macro.
    use super::{
        AddonFilter, FilterCounts, RowAction, batch_count_label, batch_ignore_target,
        batch_pin_target, check_label, empty_text, game_version_of, image_format, initials,
        matches_search, prune_selection, reset_for_installation, row_action, show_newer_version,
        source_badge, status_pill, toggle_all_visible, uninstall_message, uninstall_title,
        update_all_label, visible_addons, website_only_notice,
    };
    use crate::design::BadgeTone;
    use crate::theme::{Accents, Tokens, fl};
    use gpui_kit::{Hsla, ImageFormat};
    use std::collections::HashSet;
    use wow_butler_core::models::{
        AddonRelease, AddonSourceId, GameFlavor, InstalledAddon, WowClientType, WowInstallation,
    };
    use wow_butler_services::QueueItem;

    fn installation(flavor: GameFlavor) -> WowInstallation {
        WowInstallation {
            id: "inst".to_string(),
            label: "Retail".to_string(),
            client_path: "/wow/_retail_".to_string(),
            client_type: WowClientType::Retail,
            flavor,
            game_version: Some("11.2.0.62213".to_string()),
        }
    }

    fn managed(id: &str) -> InstalledAddon {
        InstalledAddon {
            id: id.to_string(),
            name: id.to_string(),
            folders: vec![id.to_string()],
            source: Some(AddonSourceId::CurseForge),
            external_id: Some(id.to_string()),
            installed_version: Some("1.0".to_string()),
            ..Default::default()
        }
    }

    fn update(id: &str, downloads_allowed: bool) -> InstalledAddon {
        InstalledAddon {
            downloads_allowed,
            latest_release: Some(AddonRelease {
                id: "new".to_string(),
                version: "2.0".to_string(),
                download_url: "https://example.invalid/new.zip".to_string(),
                ..Default::default()
            }),
            ..managed(id)
        }
    }

    #[test]
    fn counts_search_and_update_quirk_match_flutter() {
        let addons = vec![
            managed("current"),
            update("update", true),
            update("website", false),
            InstalledAddon {
                pinned: true,
                ..managed("pinned")
            },
            InstalledAddon {
                ignored: true,
                ..update("ignored", true)
            },
            InstalledAddon {
                external: true,
                ..InstalledAddon::default()
            },
        ];
        let counts = FilterCounts::of(&addons);
        assert_eq!(counts.all, 6);
        assert_eq!(counts.updates, 1);
        assert_eq!(counts.pinned, 1);
        assert_eq!(counts.ignored, 1);
        assert_eq!(counts.external, 1);
        assert_eq!(counts.website_only, 1);
        assert_eq!(
            visible_addons(&addons, AddonFilter::Updates, "")
                .iter()
                .map(|addon| addon.id.as_str())
                .collect::<Vec<_>>(),
            vec!["update", "website"]
        );
        assert!(counts.is_visible(AddonFilter::External, AddonFilter::All));
        assert!(!FilterCounts::default().is_visible(AddonFilter::External, AddonFilter::All));
        assert!(FilterCounts::default().is_visible(AddonFilter::External, AddonFilter::External));
        assert!(matches_search(&addons[0], " CURRENT "));
        assert!(matches_search(&addons[0], "current"));
        assert!(!matches_search(&addons[0], "missing"));
    }

    #[test]
    fn status_precedence_matches_flutter() {
        let external = InstalledAddon {
            external: true,
            ..Default::default()
        };
        assert_eq!(status_pill(&external), ("EXTERN", BadgeTone::Amber));
        assert_eq!(
            status_pill(&InstalledAddon::default()),
            ("LOKAL", BadgeTone::Neutral)
        );
        assert_eq!(
            status_pill(&InstalledAddon {
                ignored: true,
                ..managed("ignored")
            }),
            ("IGNORIERT", BadgeTone::Neutral)
        );
        assert_eq!(
            status_pill(&InstalledAddon {
                pinned: true,
                ..managed("pinned")
            }),
            ("GEPINNT", BadgeTone::Blue)
        );
        assert_eq!(
            status_pill(&update("website", false)),
            ("UPDATE · WEBSITE", BadgeTone::Amber)
        );
        assert_eq!(
            status_pill(&InstalledAddon {
                downloads_allowed: false,
                ..managed("website-current")
            }),
            ("NUR WEBSITE", BadgeTone::Neutral)
        );
        assert_eq!(
            status_pill(&update("update", true)),
            ("UPDATE", BadgeTone::Orange)
        );
        assert_eq!(
            status_pill(&managed("current")),
            ("AKTUELL", BadgeTone::Green)
        );
    }

    #[test]
    fn source_game_and_row_helpers_match_flutter() {
        let tokens = Tokens::dark();
        let accents = Accents::new();
        let curse = source_badge(&managed("curse"), &tokens, &accents);
        assert_eq!(curse.label, "CurseForge");
        assert_eq!(curse.foreground, Hsla::from(accents.orange));
        let wowup = source_badge(
            &InstalledAddon {
                source: Some(AddonSourceId::WowUp),
                ..managed("wowup")
            },
            &tokens,
            &accents,
        );
        assert_eq!(wowup.label, "WowUp Hub");
        assert_eq!(wowup.foreground, Hsla::from(fl(0xFF8B5CF6)));
        let local = source_badge(&InstalledAddon::default(), &tokens, &accents);
        assert_eq!(local.label, "Lokal");
        let external = source_badge(
            &InstalledAddon {
                external: true,
                ..Default::default()
            },
            &tokens,
            &accents,
        );
        assert_eq!(external.label, "Extern");
        let sourced_external = source_badge(
            &InstalledAddon {
                source: Some(AddonSourceId::CurseForge),
                external: true,
                ..Default::default()
            },
            &tokens,
            &accents,
        );
        assert_eq!(sourced_external.label, "CurseForge");

        let mut addon = managed("game");
        addon.interfaces = vec![110200, 11507];
        assert_eq!(
            game_version_of(&addon, &installation(GameFlavor::Retail)),
            "11.2.0"
        );
        assert_eq!(
            game_version_of(&addon, &installation(GameFlavor::Vanilla)),
            "1.15.7"
        );
        addon.interfaces.clear();
        assert_eq!(
            game_version_of(&addon, &installation(GameFlavor::Retail)),
            "11.2.0"
        );
        let mut no_version = installation(GameFlavor::Retail);
        no_version.game_version = None;
        assert_eq!(game_version_of(&addon, &no_version), "—");

        let queued = QueueItem {
            addon_id: "game".to_string(),
            name: "Game".to_string(),
            from_version: Some("1.0".to_string()),
            to_version: "2.0".to_string(),
            progress: 0.4,
            stage: wow_butler_services::QueueStage::Downloading,
            error: None,
        };
        assert_eq!(
            row_action(&update("game", false), Some(&queued)),
            RowAction::Progress(0.4)
        );
        assert_eq!(row_action(&update("game", false), None), RowAction::Website);
        assert_eq!(row_action(&update("game", true), None), RowAction::Update);
        assert_eq!(row_action(&managed("game"), None), RowAction::None);
        assert!(show_newer_version(&update("game", true)));
        assert!(!show_newer_version(&InstalledAddon {
            ignored: true,
            ..update("game", true)
        }));
    }

    #[test]
    fn labels_selection_and_initials_match_flutter() {
        assert_eq!(update_all_label(2), "Alle aktualisieren (2)");
        assert_eq!(update_all_label(0), "Alles aktuell");
        assert_eq!(check_label(true), "Prüfe…");
        assert_eq!(check_label(false), "Nach Updates suchen");
        assert_eq!(batch_count_label(3), "3 ausgewählt");
        assert_eq!(uninstall_title(2), "2 Addons deinstallieren?");
        assert_eq!(
            uninstall_message(&[managed("One"), managed("Two")]),
            "• One\n• Two"
        );
        assert!(website_only_notice(1).starts_with("Ein Addon gibt es nur über die Website:"));
        assert!(website_only_notice(2).starts_with("2 Addons gibt es nur über die Website:"));
        assert_eq!(
            empty_text(true),
            "Noch keine Addons installiert – unter „Entdecken“ findest du welche."
        );
        assert_eq!(empty_text(false), "Keine Addons für diesen Filter.");
        assert_eq!(initials("My Cool Addon"), "MC");
        assert_eq!(initials("Details!"), "D");
        assert_eq!(initials("!!!"), "?");

        let selected = vec![managed("one"), managed("two")];
        assert!(batch_pin_target(&selected));
        assert!(batch_ignore_target(&selected));
        let pinned = vec![InstalledAddon {
            pinned: true,
            ..managed("one")
        }];
        assert!(!batch_pin_target(&pinned));
        let ignored = vec![InstalledAddon {
            ignored: true,
            ..managed("one")
        }];
        assert!(!batch_ignore_target(&ignored));

        let visible = vec![managed("one"), managed("two")];
        let mut selected = HashSet::from(["one".to_string(), "hidden".to_string()]);
        toggle_all_visible(&visible, &mut selected);
        assert_eq!(selected.len(), 3);
        assert!(
            selected.contains("one") && selected.contains("two") && selected.contains("hidden")
        );
        toggle_all_visible(&visible, &mut selected);
        assert!(selected.is_empty());
        prune_selection(&mut selected, &visible);
        assert!(selected.is_empty());

        let mut filter = AddonFilter::WebsiteOnly;
        let mut selected = HashSet::from(["one".to_string()]);
        reset_for_installation(&mut filter, &mut selected);
        assert_eq!(filter, AddonFilter::All);
        assert!(selected.is_empty());
    }

    #[test]
    fn thumbnail_formats_are_detected_from_bytes() {
        assert!(matches!(
            image_format(b"\x89PNG\r\n\x1a\nrest"),
            Some(ImageFormat::Png)
        ));
        assert!(matches!(
            image_format(&[0xFF, 0xD8, 0xFF, 0x00]),
            Some(ImageFormat::Jpeg)
        ));
        assert!(matches!(
            image_format(b"RIFF1234WEBP"),
            Some(ImageFormat::Webp)
        ));
        assert!(matches!(image_format(b"GIF89a"), Some(ImageFormat::Gif)));
        assert!(image_format(b"not an image").is_none());
    }
}
