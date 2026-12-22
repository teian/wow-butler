//! Root GPUI view and window setup.
//!
//! Opens a frameless 1260x800 (min 1040x640) centered window and renders the
//! application shell: custom title bar, sidebar, content, update queue and
//! status bar. Feature pages replace the content placeholder in later tasks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::component::{
    Sizable as _, WindowExt as _, button::ButtonVariant, dialog::DialogId, label::Label,
    notification::Notification,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::activity::{ActivityEntry, ActivityLog, ActivityToast, activity_color, activity_icon};
use crate::addon_detail::{AddonDetailEvent, AddonDetailPage};
use crate::backups::{BackupsContext, BackupsEvent, BackupsPage};
use crate::design::{
    Icon, IconName, apply_theme, assets, current as current_design, icon_button,
    progress_with_style, with_tooltip,
};
use crate::discover::{DiscoverContext, DiscoverEvent, DiscoverPage, DiscoverWebsite};
use crate::my_addons::{MyAddonsEvent, MyAddonsPage};
use crate::onboarding::OnboardingPage;
use crate::remote::RemoteDetailsCache;
use crate::remote_detail::{RemoteDetailEvent, RemoteDetailPage};
use crate::runtime::{AppServices, AppState, AppView, InitError};
use crate::settings::SettingsPage;
use crate::shell::{
    installation_version, is_onboarding, queue_stage_style, queue_summary, shell_color,
    status_summary, subtitle_for, version_transition, view_label,
};
use crate::theme::{Accents, FONT_MONO, FONT_SANS, ThemeMode, Tokens, fl};
use crate::tray::{TrayEvent, TrayIcon, TrayState, detect_tray_host};
use crate::website_install_dialog::{
    WebsiteDialogEvent, WebsiteInstallContext, WebsiteInstallDialog,
};
use wow_butler_core::format::format_date_time;
use wow_butler_core::models::{
    AddonRelease, AppSettings, AppThemeMode, ReleaseChannel, RemoteAddon, WowInstallation,
};
use wow_butler_core::strings::{WEBSITE_ONLY_MESSAGE, ui};
use wow_butler_services::{AddonsController, AddonsState, QueueItem, QueueStage, UpdatePlan};

/// Shared multi-thread tokio runtime for background services (downloads,
/// scans, backups). Tasks spawned on it report progress over channels that a
/// GPUI foreground task forwards into entity updates.
static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime")
    })
}

/// Root view: owns theme mode and UI snapshots. `AppServices` owns the shared
/// state and per-installation controller registry; this view refreshes its state
/// snapshot on every render and loads each shared controller once.
pub struct Root {
    services: Option<AppServices>,
    window_handle: AnyWindowHandle,
    state: AppState,
    activity: ActivityLog,
    initial_error: Option<String>,
    theme_mode: ThemeMode,
    icon_dark: Arc<Image>,
    icon_light: Arc<Image>,
    controllers: HashMap<String, AddonsController>,
    my_addons_page: Option<Entity<MyAddonsPage>>,
    page_installation: Option<WowInstallation>,
    _my_addons_subscription: Option<Subscription>,
    discover_page: Option<Entity<DiscoverPage>>,
    _discover_subscription: Option<Subscription>,
    detail_page: Option<Entity<AddonDetailPage>>,
    detail_installation_id: Option<String>,
    detail_addon_id: Option<String>,
    detail_remote_key: Option<String>,
    _detail_subscription: Option<Subscription>,
    remote_detail_page: Option<Entity<RemoteDetailPage>>,
    remote_details_cache: RemoteDetailsCache,
    _remote_detail_subscription: Option<Subscription>,
    backups_page: Option<Entity<BackupsPage>>,
    _backups_subscription: Option<Subscription>,
    settings_page: Option<Entity<SettingsPage>>,
    onboarding_page: Option<Entity<OnboardingPage>>,
    website_dialog: Option<Entity<WebsiteInstallDialog>>,
    website_dialog_id: Option<DialogId>,
    _website_dialog_subscription: Option<Subscription>,
    queue_expanded: bool,
    _activity_task: Option<Task<()>>,
    _controller_update_task: Option<Task<()>>,
    tray_state: TrayState,
    tray_icon: Option<TrayIcon>,
    tray_event_tx: tokio::sync::mpsc::UnboundedSender<TrayEvent>,
    _tray_event_task: Option<Task<()>>,
    scheduler: Option<wow_butler_services::Scheduler>,
}

impl Root {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        services: Option<AppServices>,
        activity: ActivityLog,
        initial_error: Option<String>,
    ) -> Self {
        let state = services
            .as_ref()
            .map(|services| services.state())
            .unwrap_or_else(|| AppState::with_start_view(AppSettings::default(), None));
        let theme_mode = configured_theme_mode(&state);
        let tray_state = TrayState::new();
        let (tray_event_tx, mut tray_event_rx) =
            tokio::sync::mpsc::unbounded_channel::<TrayEvent>();
        let mut root = Self {
            services,
            window_handle: window.window_handle(),
            state,
            activity,
            initial_error,
            theme_mode,
            icon_dark: assets::logo(true),
            icon_light: assets::logo(false),
            controllers: HashMap::new(),
            my_addons_page: None,
            page_installation: None,
            _my_addons_subscription: None,
            discover_page: None,
            _discover_subscription: None,
            detail_page: None,
            detail_installation_id: None,
            detail_addon_id: None,
            detail_remote_key: None,
            _detail_subscription: None,
            remote_detail_page: None,
            remote_details_cache: RemoteDetailsCache::default(),
            _remote_detail_subscription: None,
            backups_page: None,
            _backups_subscription: None,
            settings_page: None,
            onboarding_page: None,
            website_dialog: None,
            website_dialog_id: None,
            _website_dialog_subscription: None,
            queue_expanded: true,
            _activity_task: None,
            _controller_update_task: None,
            tray_state: tray_state.clone(),
            tray_icon: None,
            tray_event_tx,
            _tray_event_task: None,
            scheduler: None,
        };
        root.subscribe_activity(cx);
        root.ensure_controllers(cx);
        root.subscribe_controller_updates(cx);
        root.subscribe_tray_events(cx, &mut tray_event_rx);

        // Intercept window close: when the tray is active and minimizeToTray
        // is enabled, hide (minimize) instead of quitting (tasks 1.4, 7.13).
        let close_tray_state = tray_state.clone();
        window.on_window_should_close(cx, move |window, _cx| {
            if close_tray_state.is_active() {
                window.minimize_window();
                false // prevent close
            } else {
                true // allow close
            }
        });

        let system_dark = is_system_dark(window);
        apply_theme(cx, root.theme_mode, system_dark);
        root
    }

    fn subscribe_activity(&mut self, cx: &mut Context<Self>) {
        let mut entries = self.activity.subscribe();
        self._activity_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                match entries.recv().await {
                    Ok(entry) => {
                        let _ = weak.update_in(cx, |root, window, cx| {
                            if entry.toast {
                                root.show_toast(entry, window, cx);
                            }
                            cx.notify();
                        });
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = weak.update_in(cx, |_, _, cx| cx.notify());
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
    }

    /// Forward tray menu events into the GPUI foreground (tasks 1.4, 7.13).
    fn subscribe_tray_events(
        &mut self,
        cx: &mut Context<Self>,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<TrayEvent>,
    ) {
        let mut rx = std::mem::replace(rx, tokio::sync::mpsc::unbounded_channel().1);
        self._tray_event_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                match rx.recv().await {
                    Some(TrayEvent::Open) => {
                        let _ = weak.update_in(cx, |_, window, cx| {
                            window.activate_window();
                            cx.notify();
                        });
                    }
                    Some(TrayEvent::CheckUpdates) => {
                        let _ = weak.update_in(cx, |root, _, cx| {
                            root.check_all_for_updates(cx);
                        });
                    }
                    Some(TrayEvent::Quit) => {
                        let _ = weak.update_in(cx, |_, window, cx| {
                            window.remove_window();
                            cx.quit();
                        });
                        break;
                    }
                    None => break,
                }
            }
        }));
    }

    /// Create or destroy the tray icon to match the current settings and host
    /// availability. Called after initialization and whenever `minimizeToTray`
    /// changes (tasks 1.4, 7.13).
    fn sync_tray(&mut self, cx: &mut Context<Self>) {
        let Some(services) = &self.services else {
            return;
        };
        let settings = services.settings();
        let want_tray = settings.minimize_to_tray;
        let host_available = detect_tray_host();
        self.tray_state.set_available(host_available);

        if want_tray && host_available && self.tray_icon.is_none() {
            let tx = self.tray_event_tx.clone();
            self.tray_icon = TrayIcon::new(move |event| {
                let _ = tx.send(event);
            });
            if self.tray_icon.is_some() {
                self.tray_state.set_active(true);
            }
        } else if (!want_tray || !host_available) && self.tray_icon.is_some() {
            self.tray_icon = None;
            self.tray_state.set_active(false);
            // If the window was hidden, show it so the app stays reachable.
            let _ = self
                .window_handle
                .update(cx, |_, window, _| window.activate_window());
        }
        cx.notify();
    }

    /// Trigger an update check for all installations (tray "Updates prüfen").
    fn check_all_for_updates(&self, cx: &mut Context<Self>) {
        let Some(services) = self.services.clone() else {
            return;
        };
        for installation in services.settings().installations {
            let controller = services.addons_controller(&installation);
            runtime().spawn(async move {
                controller.check_updates(false).await;
            });
        }
        cx.notify();
    }

    /// Start the background scheduler (task 7.15). Runs ZIP/Git backups and
    /// periodic update checks on the tokio runtime; keeps running while the
    /// window is hidden in the tray. Only ZIP/Git `lastRunAt` persists; the
    /// update-check clock is session-only.
    fn start_scheduler(&mut self) {
        if self.scheduler.is_some() {
            return;
        }
        let Some(services) = self.services.clone() else {
            return;
        };
        let backup = services.backup_controller();
        let scheduler = services.scheduler(backup);
        // `Scheduler::start` spawns its own tokio tasks; launch from the
        // shared runtime so the timers live on the multi-thread pool.
        let s = scheduler.clone();
        runtime().spawn(async move {
            s.start();
        });
        self.scheduler = Some(scheduler);
    }

    /// Refresh mutable controller state at a throttled repaint rate. Log
    /// delivery itself is synchronous through the services' attached LogSink.
    fn subscribe_controller_updates(&mut self, cx: &mut Context<Self>) {
        if self._controller_update_task.is_some() {
            return;
        }
        self._controller_update_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    fn show_toast(&self, entry: ActivityEntry, window: &mut Window, cx: &mut Context<Self>) {
        // Flutter hides the current SnackBar before showing the next one. The
        // per-entry id prevents an older timer from dismissing the new toast.
        window.remove_notification::<ActivityToast>(cx);
        let level = entry.level;
        let accents = Accents::new();
        let notification = Notification::new()
            .id1::<ActivityToast>(entry.id)
            .message(entry.message.clone())
            .icon(
                Icon::new(activity_icon(level))
                    .with_size(px(16.))
                    .text_color(activity_color(level, &accents)),
            )
            .placement(Anchor::BottomCenter)
            .autohide(false)
            .bg(fl(0xFF0F172A))
            .text_color(fl(0xFFF1F5F9))
            .rounded(px(6.));
        window.push_notification(notification, cx);

        let duration = ActivityLog::toast_duration(level);
        let id = entry.id;
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(duration).await;
            let _ = cx.update(|window, cx| {
                window.remove_notification1::<ActivityToast>(id, cx);
            });
        })
        .detach();
    }

    fn open_activity_dialog(&self, window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| ActivityDialogView::new(self.activity.clone(), cx));
        window.open_alert_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Protokoll")
                .width(px(680.))
                .centered()
                .ok_text("Schließen")
                .ok_variant(ButtonVariant::Default)
                .on_ok(|_, _, _| true)
                .on_cancel(|_, _, _| true)
                .child(view.clone())
        });
    }

    /// Refresh the local snapshot from the composition root so settings changes
    /// made by any current or future page are visible on the next render.
    fn refresh_state(&mut self) {
        if let Some(services) = &self.services {
            self.state = services.state();
        }
    }

    fn selected_installation(&self) -> Option<WowInstallation> {
        self.state.settings.selected_installation().cloned()
    }

    fn selected_controller(&self) -> Option<&AddonsController> {
        let installation = self.selected_installation()?;
        self.controllers.get(&installation.id)
    }

    fn selected_addons_state(&self) -> Option<AddonsState> {
        self.selected_controller().map(AddonsController::state)
    }

    fn controller_state(&self, installation_id: &str) -> AddonsState {
        self.controllers
            .get(installation_id)
            .map(AddonsController::state)
            .unwrap_or_default()
    }

    fn is_initializing(&self) -> bool {
        self.services.is_none() && self.initial_error.is_none()
    }

    fn subtitle(&self) -> SharedString {
        if self.is_initializing() {
            return "Initialisierung…".into();
        }
        if self.initial_error.is_some() {
            return "Initialisierung fehlgeschlagen".into();
        }
        let addons = self.selected_addons_state();
        subtitle_for(&self.state, addons.as_ref()).into()
    }

    fn ensure_controllers(&mut self, cx: &mut Context<Self>) {
        let Some(services) = self.services.clone() else {
            return;
        };
        for installation in services.settings().installations {
            self.ensure_controller(&installation, cx);
        }
    }

    fn ensure_controller(
        &mut self,
        installation: &WowInstallation,
        cx: &mut Context<Self>,
    ) -> Option<AddonsController> {
        if let Some(controller) = self.controllers.get(&installation.id) {
            return Some(controller.clone());
        }
        let controller = self.services.as_ref()?.addons_controller(installation);
        self.controllers
            .insert(installation.id.clone(), controller.clone());
        let loading = controller.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        runtime().spawn(async move {
            loading.initial_load().await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        Some(controller)
    }

    fn sync_my_addons_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let installation = self.selected_installation();
        if self.my_addons_page.is_some() && self.page_installation == installation {
            return;
        }
        self.page_installation = installation.clone();
        let (Some(installation), Some(controller), Some(services)) = (
            installation,
            self.selected_controller().cloned(),
            self.services.clone(),
        ) else {
            return;
        };
        if let Some(page) = self.my_addons_page.clone() {
            page.update(cx, |page, cx| {
                page.set_installation(installation, controller, cx);
            });
            return;
        }

        let activity = self.activity.clone();
        let api = services.api().clone();
        let cache_dir = crate::paths::cache_dir();
        let page = cx.new(|cx| {
            MyAddonsPage::new(
                window,
                installation,
                controller,
                activity,
                api,
                cache_dir,
                cx,
            )
        });
        let subscription = cx.subscribe(&page, |root, _, event, cx| match event {
            MyAddonsEvent::OpenAddon(id) => root.open_addon(id.clone(), cx),
            MyAddonsEvent::OpenWebsite(addon) => root.open_website(addon, cx),
        });
        self.my_addons_page = Some(page);
        self._my_addons_subscription = Some(subscription);
    }

    /// Discover is created on first use, then retained like Flutter's provider.
    /// The page itself compares installation/source configuration on every render.
    fn sync_discover_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.discover_page.is_none() && self.state.view != AppView::Browse {
            return;
        }
        let (Some(installation), Some(controller), Some(services)) = (
            self.selected_installation(),
            self.selected_controller().cloned(),
            self.services.clone(),
        ) else {
            return;
        };
        let context = DiscoverContext {
            installation,
            controller,
            settings: self.state.settings.clone(),
            api: services.api().clone(),
            cache_dir: crate::paths::cache_dir(),
            registry: services.sources(),
        };
        if let Some(page) = self.discover_page.clone() {
            page.update(cx, |page, cx| {
                page.set_context(window, context, cx);
            });
            return;
        }

        let page = cx.new(|cx| DiscoverPage::new(window, context, cx));
        let subscription = cx.subscribe(&page, |root, _, event, cx| match event {
            DiscoverEvent::OpenRemote(addon) => root.open_remote(addon, cx),
            DiscoverEvent::OpenWebsite(request) => root.open_discover_website(request, cx),
        });
        page.update(cx, |page, cx| page.refresh(cx));
        self.discover_page = Some(page);
        self._discover_subscription = Some(subscription);
    }

    /// Keep one lazy detail entity. Leaving Detail clears its identity; a new
    /// addon resets the tab, while a source-key change reloads remote data only.
    fn sync_detail_page(&mut self, cx: &mut Context<Self>) {
        if self.state.view != AppView::Detail {
            if self.detail_installation_id.is_some() || self.detail_addon_id.is_some() {
                if let Some(page) = &self.detail_page {
                    page.update(cx, |page, cx| page.clear_detail(cx));
                }
                self.detail_installation_id = None;
                self.detail_addon_id = None;
                self.detail_remote_key = None;
            }
            return;
        }
        let (Some(installation), Some(controller), Some(services), Some(addon_id)) = (
            self.selected_installation(),
            self.selected_controller().cloned(),
            self.services.clone(),
            self.state.detail_id.clone(),
        ) else {
            return;
        };
        let remote_key = controller
            .state()
            .addons
            .iter()
            .find(|addon| addon.id == addon_id)
            .and_then(|addon| addon.remote_key());
        let installation_changed =
            self.detail_installation_id.as_deref() != Some(installation.id.as_str());
        let addon_changed = self.detail_addon_id.as_deref() != Some(addon_id.as_str());
        let source_changed = !addon_changed && self.detail_remote_key != remote_key;
        if !installation_changed && !addon_changed && !source_changed {
            return;
        }

        if let Some(page) = &self.detail_page {
            let page = page.clone();
            let installation = installation.clone();
            let controller = controller.clone();
            let addon_id = addon_id.clone();
            let remote_key = remote_key.clone();
            page.update(cx, |page, cx| {
                if installation_changed {
                    page.set_installation(installation, controller, cx);
                }
                page.sync_addon(addon_id, remote_key, cx);
            });
        } else {
            let activity = self.activity.clone();
            let api = services.api().clone();
            let cache_dir = crate::paths::cache_dir();
            let page = cx.new(|_| {
                AddonDetailPage::new(
                    installation.clone(),
                    controller.clone(),
                    services.clone(),
                    activity,
                    api,
                    cache_dir,
                )
            });
            let subscription = cx.subscribe(&page, |root, _, event, cx| match event {
                AddonDetailEvent::Back => root.go(AppView::Installed, cx),
                AddonDetailEvent::OpenWebsite(addon) => root.open_website(addon, cx),
                AddonDetailEvent::OverlayChanged => cx.notify(),
            });
            page.update(cx, |page, cx| {
                page.sync_addon(addon_id.clone(), remote_key.clone(), cx);
            });
            self.detail_page = Some(page);
            self._detail_subscription = Some(subscription);
        }
        self.detail_installation_id = Some(installation.id);
        self.detail_addon_id = Some(addon_id);
        self.detail_remote_key = remote_key;
    }

    fn sync_remote_detail_page(&mut self, cx: &mut Context<Self>) {
        if self.state.view != AppView::BrowseDetail {
            if let Some(page) = &self.remote_detail_page {
                page.update(cx, |page, cx| page.clear_remote(cx));
            }
            return;
        }
        let (Some(installation), Some(controller), Some(services)) = (
            self.selected_installation(),
            self.selected_controller().cloned(),
            self.services.clone(),
        ) else {
            return;
        };
        let settings = self.state.settings.clone();
        let remote = self.state.remote.clone();
        if let Some(page) = self.remote_detail_page.clone() {
            page.update(cx, |page, cx| {
                page.set_context(installation, controller, settings, remote, cx);
            });
            return;
        }

        let api = services.api().clone();
        let cache_dir = crate::paths::cache_dir();
        let cache = self.remote_details_cache.clone();
        let page = cx.new(|_| {
            RemoteDetailPage::new(
                installation.clone(),
                controller.clone(),
                services,
                settings.clone(),
                api,
                cache_dir,
                cache,
            )
        });
        let subscription = cx.subscribe(&page, |root, _, event, cx| match event {
            RemoteDetailEvent::Back => root.go(AppView::Browse, cx),
            RemoteDetailEvent::OpenUrl(url) => root.open_remote_url(url, cx),
            RemoteDetailEvent::OpenWebsite(request) => root.open_discover_website(request, cx),
            RemoteDetailEvent::OverlayChanged => cx.notify(),
        });
        page.update(cx, |page, cx| {
            page.set_context(installation, controller, settings, remote, cx);
        });
        self.remote_detail_page = Some(page);
        self._remote_detail_subscription = Some(subscription);
    }

    /// Backups is created on first use, then retained; the page reads fresh
    /// settings from the shared backup controller on every render.
    fn sync_backups_page(&mut self, cx: &mut Context<Self>) {
        if self.backups_page.is_none() && self.state.view != AppView::Backups {
            return;
        }
        let (Some(installation), Some(controller), Some(services)) = (
            self.selected_installation(),
            self.selected_controller().cloned(),
            self.services.clone(),
        ) else {
            return;
        };
        let context = BackupsContext {
            installation,
            backup: services.backup_controller(),
            addons: controller,
            window_handle: self.window_handle,
        };
        if let Some(page) = self.backups_page.clone() {
            page.update(cx, |page, cx| page.set_context(context, cx));
            return;
        }
        let page = cx.new(|cx| BackupsPage::new(context, cx));
        let subscription = cx.subscribe(&page, |root, _, event, cx| match event {
            BackupsEvent::OpenSettings => root.go(AppView::Settings, cx),
        });
        self.backups_page = Some(page);
        self._backups_subscription = Some(subscription);
    }

    fn sync_settings_page(&mut self, cx: &mut Context<Self>) {
        if self.settings_page.is_none() && self.state.view != AppView::Settings {
            return;
        }
        let Some(services) = self.services.clone() else {
            return;
        };
        if self.settings_page.is_none() {
            self.settings_page = Some(cx.new(|cx| SettingsPage::new(services, cx)));
        }
    }

    fn sync_onboarding_page(&mut self, cx: &mut Context<Self>) {
        let onboarding = is_onboarding(&self.state);
        if self.onboarding_page.is_none() && !onboarding {
            return;
        }
        let Some(services) = self.services.clone() else {
            return;
        };
        if onboarding && self.onboarding_page.is_none() {
            self.onboarding_page = Some(cx.new(|cx| OnboardingPage::new(services, cx)));
        } else if !onboarding {
            self.onboarding_page = None;
        }
    }

    fn open_website_install(
        &mut self,
        remote: RemoteAddon,
        release: AddonRelease,
        channel: Option<ReleaseChannel>,
        cx: &mut Context<Self>,
    ) {
        let (Some(controller), Some(services)) =
            (self.selected_controller().cloned(), self.services.clone())
        else {
            return;
        };
        if self.website_dialog.is_some() || self.website_dialog_id.is_some() {
            self.close_website_dialog(cx);
        }
        let context = WebsiteInstallContext {
            controller,
            registry: services.sources(),
            remote,
            release,
            channel,
            downloads_directory: services
                .settings()
                .downloads_directory
                .clone()
                .map(PathBuf::from),
            activity: self.activity.clone(),
        };
        let dialog = cx.new(|cx| WebsiteInstallDialog::new(self.window_handle, context, cx));
        let subscription = cx.subscribe(&dialog, |root, _, event, cx| match event {
            WebsiteDialogEvent::Closed => root.close_website_dialog(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.start(cx));
        self.website_dialog = Some(dialog.clone());
        self._website_dialog_subscription = Some(subscription);
        // Window updates cannot nest: borrowing the window synchronously
        // from inside one fails with "window not found". Open the host after
        // the current dispatch instead, skipping if this dialog was replaced
        // or closed again before the task ran.
        let handle = self.window_handle;
        cx.spawn(async move |weak, cx| {
            let _ = weak.update(cx, |root, cx| {
                let current = root
                    .website_dialog
                    .as_ref()
                    .map(|dialog| dialog.entity_id());
                if current != Some(dialog.entity_id()) {
                    return;
                }
                root.website_dialog_id = handle
                    .update(cx, |_, window, cx| {
                        WebsiteInstallDialog::open_host(&dialog, window, cx)
                    })
                    .ok();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn close_website_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.website_dialog.take() {
            dialog.update(cx, |dialog, cx| dialog.cancel(cx));
        }
        self._website_dialog_subscription = None;
        // Close by id so a confirmation alert stacked above this dialog
        // keeps its own place in the dialog stack. Deferred like the open:
        // window updates cannot nest.
        if let Some(id) = self.website_dialog_id.take() {
            let handle = self.window_handle;
            cx.spawn(async move |_, cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    window.close_dialog_by_id(id, cx);
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn open_remote_url(&self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = crate::platform::open_url(url) {
            if let Some(services) = &self.services {
                services.record_error(format!("Website konnte nicht geöffnet werden: {error}"));
            }
        }
        cx.notify();
    }

    fn open_remote(&mut self, addon: &RemoteAddon, cx: &mut Context<Self>) {
        let addon = addon.clone();
        if let Some(services) = self.services.clone() {
            services.update_state(|state| state.open_remote(addon));
            self.state = services.state();
        } else {
            self.state.open_remote(addon);
        }
        cx.notify();
    }

    fn open_discover_website(&mut self, request: &DiscoverWebsite, cx: &mut Context<Self>) {
        self.open_website_install(request.remote.clone(), request.release.clone(), None, cx);
    }

    fn open_addon(&mut self, addon_id: String, cx: &mut Context<Self>) {
        if let Some(services) = self.services.clone() {
            services.update_state(|state| state.open_addon(addon_id));
            self.state = services.state();
        } else {
            self.state.open_addon(addon_id);
        }
        cx.notify();
    }

    fn open_website(
        &mut self,
        addon: &wow_butler_core::models::InstalledAddon,
        cx: &mut Context<Self>,
    ) {
        if addon.update_needs_website() {
            let (Some(installation), Some(services)) =
                (self.selected_installation(), self.services.clone())
            else {
                return;
            };
            let plan_addon = addon.clone();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Result<UpdatePlan, String>>();
            crate::app::runtime().spawn(async move {
                let result = services.plan_update(&installation, &plan_addon, true).await;
                let _ = tx.send(result);
            });
            let name = addon.name.clone();
            let channel = addon.channel;
            cx.spawn(async move |weak, cx| {
                if let Some(result) = rx.recv().await {
                    let _ = weak.update(cx, |root, cx| match result {
                        Ok(plan) => {
                            root.open_website_install(plan.remote, plan.release, Some(channel), cx);
                        }
                        Err(error) => root.activity.error(format!("{name}: {error}")),
                    });
                }
            })
            .detach();
            return;
        }
        let Some(url) = addon
            .website_url
            .as_deref()
            .filter(|url| !url.trim().is_empty())
        else {
            self.activity.warning(WEBSITE_ONLY_MESSAGE);
            cx.notify();
            return;
        };
        if let Err(error) = crate::platform::open_url(url) {
            self.activity
                .error(format!("Website konnte nicht geöffnet werden: {error}"));
        }
        cx.notify();
    }

    fn complete_initialization(
        &mut self,
        result: Option<Result<AppServices, InitError>>,
        activity: ActivityLog,
        system_dark: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            Some(Ok(services)) => {
                self.state = services.state();
                self.theme_mode = configured_theme_mode(&self.state);
                self.services = Some(services);
                self.initial_error = None;
                self.ensure_controllers(cx);
                self.subscribe_controller_updates(cx);
                self.sync_tray(cx);
                self.start_scheduler();
            }
            Some(Err(error)) => {
                let message = format!("Initialisierung fehlgeschlagen: {error}");
                activity.error(message.clone());
                self.initial_error = Some(message);
            }
            None => {
                let message = "Initialisierung fehlgeschlagen: kein Ergebnis".to_string();
                activity.error(message.clone());
                self.initial_error = Some(message);
            }
        }
        apply_theme(cx, self.theme_mode, system_dark);
        cx.notify();
    }

    fn persist_settings(
        &self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut AppSettings) + Send + 'static,
        error_prefix: &'static str,
    ) {
        let Some(services) = self.services.clone() else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Option<String>>();
        runtime().spawn(async move {
            let error = services
                .update_settings(update)
                .await
                .err()
                .map(|error| error.to_string());
            let _ = tx.send(error);
        });
        cx.spawn(async move |weak, cx| {
            if let Some(error) = rx.recv().await {
                let _ = weak.update(cx, |root, cx| {
                    root.refresh_state();
                    root.sync_tray(cx);
                    if let Some(error) = error {
                        root.activity.error(format!("{error_prefix}: {error}"));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn persist_theme_mode(&mut self, cx: &mut Context<Self>) {
        let mode = match self.theme_mode {
            ThemeMode::System => AppThemeMode::System,
            ThemeMode::Light => AppThemeMode::Light,
            ThemeMode::Dark => AppThemeMode::Dark,
        };
        if let Some(services) = self.services.clone() {
            services.update_state(|state| state.theme_mode = mode);
            self.state = services.state();
        }
        self.persist_settings(
            cx,
            move |settings| settings.theme_mode = mode,
            "Design konnte nicht gespeichert werden",
        );
    }

    fn select_installation(&mut self, installation_id: String, cx: &mut Context<Self>) {
        let Some(installation) = self
            .state
            .settings
            .installations
            .iter()
            .find(|installation| installation.id == installation_id)
            .cloned()
        else {
            return;
        };
        if let Some(services) = self.services.clone() {
            services.update_state(|state| state.select_installation(installation_id.clone()));
            self.state = services.state();
        } else {
            self.state.select_installation(installation_id.clone());
        }
        self.ensure_controller(&installation, cx);
        self.persist_settings(
            cx,
            move |settings| settings.selected_installation_id = Some(installation_id),
            "Installation konnte nicht gespeichert werden",
        );
        cx.notify();
    }

    fn go(&mut self, view: AppView, cx: &mut Context<Self>) {
        if let Some(services) = self.services.clone() {
            services.update_state(|state| state.go(view));
            self.state = services.state();
        } else {
            self.state.go(view);
        }
        cx.notify();
    }

    fn clear_queue(&self, cx: &mut Context<Self>) {
        if let Some(controller) = self.selected_controller() {
            controller.clear_queue();
            cx.notify();
        }
    }

    fn is_dark(&self, system_dark: bool) -> bool {
        match self.theme_mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        }
    }

    /// The custom 40px title bar.
    fn render_title_bar(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
        is_dark: bool,
    ) -> impl IntoElement {
        let icon = if is_dark {
            self.icon_dark.clone()
        } else {
            self.icon_light.clone()
        };
        let subtitle = self.subtitle();

        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(40.))
            .pl(px(14.))
            .pr(px(10.))
            .bg(tokens.side)
            .border_b_1()
            .border_color(tokens.line)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .h_full()
                    .gap(px(12.))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .child(
                        img(ImageSource::Image(icon))
                            .w(px(20.))
                            .h(px(20.))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(fl(0xFFE2E8F0))
                            .whitespace_nowrap()
                            .child(ui::APP_TITLE),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(accents.side_label)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .min_w_0()
                            .child(subtitle),
                    ),
            )
            .child(with_tooltip(
                div()
                    .id("theme-toggle")
                    .flex_none()
                    .flex()
                    .w(px(28.))
                    .h(px(28.))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(accents.side_muted)
                    .hover(|style| style.bg(accents.side_hover).text_color(accents.side_text))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let system_dark = is_system_dark(window);
                        this.theme_mode = toggled_theme_mode(this.theme_mode, system_dark);
                        apply_theme(cx, this.theme_mode, system_dark);
                        this.persist_theme_mode(cx);
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if is_dark {
                            IconName::Sun
                        } else {
                            IconName::Moon
                        })
                        .size_4(),
                    ),
                "Theme wechseln",
            ))
            .child(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h(px(18.))
                    .mx(px(12.))
                    .bg(accents.side_hover),
            )
            .child(window_button(
                "btn-minimize",
                IconName::Minus,
                11.0,
                accents,
                cx.listener(|_, _, window, _| window.minimize_window()),
            ))
            .child(div().flex_none().w(px(8.)))
            .child(window_button(
                "btn-maximize",
                IconName::Square,
                10.0,
                accents,
                cx.listener(|_, _, window, _| window.zoom_window()),
            ))
            .child(div().flex_none().w(px(8.)))
            .child(window_button(
                "btn-close",
                IconName::X,
                11.0,
                accents,
                cx.listener(|this, _, window, _| {
                    // When close-to-tray is active, hide instead of quitting
                    // (tasks 1.4, 7.13). The OS-level close path is handled by
                    // `on_window_should_close` registered in `Root::new`.
                    if this.tray_state.is_active() {
                        window.minimize_window();
                    } else {
                        window.remove_window();
                    }
                }),
            ))
    }

    fn render_startup(&self, tokens: &Tokens, accents: &Accents) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .text_size(px(13.))
            .text_color(tokens.muted)
            .child(if self.is_initializing() {
                "Initialisierung…"
            } else {
                ""
            })
            .child(
                div()
                    .text_color(accents.red)
                    .child(self.initial_error.clone().unwrap_or_default()),
            )
    }

    fn render_onboarding(&self, _tokens: &Tokens) -> AnyElement {
        if let Some(page) = &self.onboarding_page {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .min_h_0()
                .child(page.clone())
                .into_any_element();
        }
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child("Einrichtung"),
            )
            .into_any_element()
    }

    fn render_content(&self, tokens: &Tokens) -> AnyElement {
        if self.state.view == AppView::Installed {
            if let Some(page) = &self.my_addons_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        if self.state.view == AppView::Browse {
            if let Some(page) = &self.discover_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        if self.state.view == AppView::BrowseDetail {
            if let Some(page) = &self.remote_detail_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        if self.state.view == AppView::Detail {
            if let Some(page) = &self.detail_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        if self.state.view == AppView::Backups {
            if let Some(page) = &self.backups_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        if self.state.view == AppView::Settings {
            if let Some(page) = &self.settings_page {
                return div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(page.clone())
                    .into_any_element();
            }
        }
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .min_h_0()
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(tokens.muted)
                    .child(view_label(self.state.view)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(tokens.muted)
                    .child(ui::CONTENT_PLACEHOLDER),
            )
            .into_any_element()
    }

    fn render_shell(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
        addons: &AddonsState,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .min_h_0()
            .child(self.render_sidebar(cx, tokens, accents, addons))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .child(self.render_content(tokens))
                    .child(self.render_update_queue(cx, tokens, accents, addons))
                    .child(self.render_status_bar(cx, tokens, accents, addons)),
            )
    }

    fn render_sidebar(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
        selected_addons: &AddonsState,
    ) -> impl IntoElement {
        let selected_id = self
            .selected_installation()
            .map(|installation| installation.id)
            .unwrap_or_default();
        let installations = self.state.settings.installations.clone();
        let view = self.state.view;
        let clients = installations.into_iter().map(|installation| {
            let id = installation.id.clone();
            let selected = id == selected_id;
            let state = self.controller_state(&id);
            client_item(
                installation,
                selected,
                &state,
                accents,
                cx.listener(move |this, _, _, cx| this.select_installation(id.clone(), cx)),
            )
        });

        div()
            .flex_none()
            .flex()
            .flex_col()
            .w(px(232.))
            .h_full()
            .bg(tokens.side)
            .border_r_1()
            .border_color(tokens.line)
            .child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(16.))
                    .pb(px(12.))
                    .child(
                        div()
                            .px(px(4.))
                            .pb(px(8.))
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(accents.side_label)
                            .child("WOW-CLIENT"),
                    )
                    .children(clients),
            )
            .child(div().flex_none().h(px(1.)).mx(px(12.)).bg(tokens.line))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(12.))
                    .child(nav_item(
                        "nav-installed",
                        IconName::Package,
                        "Meine Addons",
                        matches!(view, AppView::Installed | AppView::Detail),
                        Some(selected_addons.addons.len()),
                        accents,
                        cx.listener(|this, _, _, cx| this.go(AppView::Installed, cx)),
                    ))
                    .child(nav_item(
                        "nav-browse",
                        IconName::Search,
                        "Entdecken",
                        matches!(view, AppView::Browse | AppView::BrowseDetail),
                        None,
                        accents,
                        cx.listener(|this, _, _, cx| this.go(AppView::Browse, cx)),
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(12.))
                    .border_t_1()
                    .border_color(tokens.line)
                    .child(nav_item(
                        "nav-backups",
                        IconName::Archive,
                        "Backups",
                        view == AppView::Backups,
                        None,
                        accents,
                        cx.listener(|this, _, _, cx| this.go(AppView::Backups, cx)),
                    ))
                    .child(nav_item(
                        "nav-settings",
                        IconName::SlidersHorizontal,
                        "Einstellungen",
                        view == AppView::Settings,
                        None,
                        accents,
                        cx.listener(|this, _, _, cx| this.go(AppView::Settings, cx)),
                    )),
            )
    }

    fn render_status_bar(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
        addons: &AddonsState,
    ) -> AnyElement {
        let Some(installation) = self.selected_installation() else {
            return div().into_any_element();
        };
        let errors = self.activity.error_count();
        let summary = status_summary(&installation, addons, &self.state.settings, errors);
        let protocol_color = if errors > 0 {
            accents.red
        } else {
            tokens.muted
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .h(px(28.))
            .px(px(16.))
            .bg(tokens.alt)
            .border_t_1()
            .border_color(tokens.border)
            .font_family(FONT_MONO)
            .text_size(px(11.))
            .text_color(tokens.muted)
            .whitespace_nowrap()
            .overflow_hidden()
            .child(
                div()
                    .w(px(6.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(accents.green)
                    .flex_none(),
            )
            .child(div().flex_none().w(px(6.)))
            .child(summary.installation)
            .child(div().flex_none().w(px(16.)))
            .child(summary.counts)
            .child(div().flex_none().w(px(16.)))
            .child(summary.last_check)
            .child(div().flex_1())
            .child(
                div()
                    .id("protocol-link")
                    .flex_none()
                    .text_color(protocol_color)
                    .hover(|style| {
                        style.text_color(if errors > 0 { accents.red } else { tokens.fg })
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_activity_dialog(window, cx);
                    }))
                    .child(summary.protocol),
            )
            .child(div().flex_none().w(px(16.)))
            .child(summary.auto_update)
            .into_any_element()
    }

    fn render_update_queue(
        &self,
        cx: &mut Context<Self>,
        tokens: &Tokens,
        accents: &Accents,
        addons: &AddonsState,
    ) -> AnyElement {
        let on_expand = cx.listener(|this, _, _, cx| {
            this.queue_expanded = !this.queue_expanded;
            cx.notify();
        });
        let on_clear = cx.listener(|this, _, _, cx| this.clear_queue(cx));
        Self::queue_panel(
            cx,
            self.queue_expanded,
            on_expand,
            on_clear,
            tokens,
            accents,
            addons,
        )
    }

    fn queue_panel(
        cx: &App,
        expanded: bool,
        on_expand: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        tokens: &Tokens,
        accents: &Accents,
        addons: &AddonsState,
    ) -> AnyElement {
        let Some(summary) = queue_summary(addons) else {
            return div().into_any_element();
        };
        let color = shell_color(summary.color, tokens, accents);
        let percent = (summary.progress * 100.0).round() as i64;
        let rows = addons.queue.iter().map(|item| {
            div()
                .w(relative(0.5))
                .px(px(14.))
                .child(queue_row(item, tokens, accents, cx))
                .into_any_element()
        });

        div()
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .bg(tokens.surface)
            .border_t_1()
            .border_color(tokens.border)
            .shadow(vec![BoxShadow {
                color: fl(0x0F0F172A).into(),
                offset: point(px(0.), px(-4.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(28.))
                    .py(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.fg)
                                            .child(summary.title),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.))
                                            .text_color(tokens.muted)
                                            .child(format!(
                                                "{} / {}",
                                                summary.finished, summary.total
                                            )),
                                    ),
                            )
                            .when_some(addons.backup_message.clone(), |this, message| {
                                this.child(
                                    div()
                                        .mt(px(2.))
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
                                        .text_color(tokens.muted)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(message),
                                )
                            }),
                    )
                    .child(div().w(px(260.)).flex_none().child(progress_with_style(
                        "queue-total",
                        Some(summary.progress as f32),
                        6.0,
                        color.into(),
                        cx,
                    )))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .font_family(FONT_MONO)
                            .text_size(px(12.))
                            .text_color(tokens.fg)
                            .text_align(TextAlign::Right)
                            .child(format!("{percent}%")),
                    )
                    .child(
                        div()
                            .id("queue-expand")
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accents.blue)
                            .hover(|style| style.text_color(accents.blue_hover))
                            .on_click(on_expand)
                            .child(if expanded { "Einklappen" } else { "Details" }),
                    )
                    .when(summary.done, |this| {
                        this.child(
                            icon_button("queue-clear", IconName::X, "Schließen", false, cx)
                                .tooltip("Schließen")
                                .on_click(on_clear),
                        )
                    }),
            )
            .when(expanded, |this| {
                this.child(
                    div()
                        .id("queue-details")
                        .max_h(px(140.))
                        .overflow_y_scroll()
                        .px(px(28.))
                        .pb(px(12.))
                        .child(div().flex().flex_wrap().children(rows)),
                )
            })
            .into_any_element()
    }
}

struct ActivityDialogView {
    activity: ActivityLog,
    _activity_task: Option<Task<()>>,
}

impl ActivityDialogView {
    fn new(activity: ActivityLog, cx: &mut Context<Self>) -> Self {
        let mut entries = activity.subscribe();
        let task = cx.spawn(async move |weak, cx| {
            loop {
                match entries.recv().await {
                    Ok(_) => {
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = weak.update(cx, |_, cx| cx.notify());
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Self {
            activity,
            _activity_task: Some(task),
        }
    }
}

impl Render for ActivityDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        activity_dialog_content(&self.activity, cx)
    }
}

fn activity_dialog_content(log: &ActivityLog, cx: &App) -> AnyElement {
    let design = current_design(cx);
    let tokens = design.tokens;
    let accents = design.accents;
    let entries = log.entries();
    if entries.is_empty() {
        return div()
            .w_full()
            .h(px(460.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(tokens.muted)
            .child("Noch keine Ereignisse.")
            .into_any_element();
    }

    div()
        .id("activity-entries")
        .w_full()
        .h(px(460.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(entries.into_iter().map(|entry| {
            let color = activity_color(entry.level, &accents);
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .py(px(8.))
                .border_b_1()
                .border_color(tokens.border)
                .child(
                    Icon::new(activity_icon(entry.level))
                        .with_size(px(16.))
                        .text_color(color)
                        .mt(px(2.)),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(entry.message.clone())
                            .id(format!("activity-message-{}", entry.id))
                            .selectable(true)
                            .text_size(px(13.))
                            .text_color(tokens.fg),
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .ml(px(12.))
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .text_color(tokens.muted)
                        .whitespace_nowrap()
                        .child(format_date_time(Some(entry.created_at))),
                )
                .into_any_element()
        }))
        .into_any_element()
}

fn client_item(
    installation: WowInstallation,
    selected: bool,
    state: &AddonsState,
    accents: &Accents,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let updates = state.updatable().len();
    let dot_color = if selected {
        accents.orange
    } else {
        accents.side_dot_border
    };
    let dot_fill: Hsla = if selected {
        accents.orange.into()
    } else {
        transparent_white()
    };
    let background: Hsla = if selected {
        accents.side_hover.into()
    } else {
        transparent_white()
    };
    div()
        .id(format!("client-{}", installation.id))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(8.))
        .mb(px(2.))
        .rounded(px(6.))
        .bg(background)
        .hover(|style| style.bg(accents.side_hover))
        .on_click(on_click)
        .child(
            div()
                .w(px(8.))
                .h(px(8.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(dot_color)
                .bg(dot_fill),
        )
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
                        .text_color(accents.side_text)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(installation.label.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.))
                        .text_color(accents.side_label)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(installation_version(&installation).to_string()),
                ),
        )
        .when(updates > 0, |this| {
            this.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .rounded(px(4.))
                    .bg(accents.orange)
                    .text_color(fl(0xFFFFFFFF))
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .line_height(relative(1.6))
                    .child(updates.to_string()),
            )
        })
        .into_any_element()
}

fn nav_item(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    active: bool,
    count: Option<usize>,
    accents: &Accents,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let color = if active {
        accents.side_text
    } else {
        accents.side_muted
    };
    let background: Hsla = if active {
        accents.side_hover.into()
    } else {
        transparent_white()
    };
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .w_full()
        .h(px(36.))
        .px(px(12.))
        .rounded(px(6.))
        .bg(background)
        .hover(|style| style.bg(accents.side_hover))
        .on_click(on_click)
        .when(active, |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(7.))
                    .bottom(px(7.))
                    .w(px(3.))
                    .rounded(px(2.))
                    .bg(accents.orange),
            )
        })
        .child(Icon::new(icon).with_size(px(16.)).text_color(color))
        .child(div().flex_none().w(px(10.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(color)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(label),
        )
        .when_some(count, |this, count| {
            this.child(
                div()
                    .flex_none()
                    .font_family(FONT_MONO)
                    .text_size(px(11.))
                    .text_color(accents.side_label)
                    .child(count.to_string()),
            )
        })
}

fn queue_row(item: &QueueItem, tokens: &Tokens, accents: &Accents, cx: &App) -> AnyElement {
    let (label, label_color) = queue_stage_style(item.stage);
    let label_color = shell_color(label_color, tokens, accents);
    let bar_color = match item.stage {
        QueueStage::Done => accents.green,
        QueueStage::Failed => accents.red,
        _ => accents.blue,
    };
    div()
        .id(format!("queue-row-{}", item.addon_id))
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(5.))
        .border_t_1()
        .border_color(tokens.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.fg)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(item.name.clone()),
        )
        .child(
            div()
                .flex_none()
                .font_family(FONT_MONO)
                .text_size(px(11.))
                .text_color(tokens.muted)
                .whitespace_nowrap()
                .child(version_transition(item)),
        )
        .child(div().w(px(80.)).flex_none().child(progress_with_style(
            format!("queue-progress-{}", item.addon_id),
            Some(item.progress as f32),
            4.0,
            bar_color.into(),
            cx,
        )))
        .child(
            div()
                .w(px(64.))
                .flex_none()
                .text_align(TextAlign::Right)
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(label_color)
                .child(label),
        )
        .when_some(item.error.clone(), with_tooltip)
        .into_any_element()
}

fn toggled_theme_mode(mode: ThemeMode, system_dark: bool) -> ThemeMode {
    match mode {
        ThemeMode::System => {
            if system_dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        ThemeMode::Light | ThemeMode::Dark => mode.toggled(),
    }
}

fn appearance_is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

fn is_system_dark(window: &Window) -> bool {
    appearance_is_dark(window.appearance())
}

fn configured_theme_mode(state: &AppState) -> ThemeMode {
    // Settings provide the default; the development hook overrides it for
    // screenshot and parity runs both before and after async initialization.
    match std::env::var("WOW_BUTLER_THEME").as_deref() {
        Ok("light") => ThemeMode::Light,
        Ok("dark") => ThemeMode::Dark,
        Ok("system") => ThemeMode::System,
        _ => map_theme(state.theme_mode),
    }
}

fn map_theme(mode: AppThemeMode) -> ThemeMode {
    match mode {
        AppThemeMode::System => ThemeMode::System,
        AppThemeMode::Light => ThemeMode::Light,
        AppThemeMode::Dark => ThemeMode::Dark,
    }
}

/// A circular title-bar window control button (22x22), as in the Flutter app.
fn window_button(
    id: &'static str,
    icon: IconName,
    icon_size: f32,
    accents: &Accents,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover_color = if icon == IconName::X {
        accents.red
    } else {
        fl(0xFF334155)
    };
    div()
        .id(id)
        .flex_none()
        .flex()
        .w(px(22.))
        .h(px(22.))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(accents.side_hover)
        .text_color(fl(0xFFCBD5E1))
        .hover(move |style| style.bg(hover_color))
        .on_click(on_click)
        .child(Icon::new(icon).with_size(px(icon_size)))
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_state();
        self.sync_my_addons_page(window, cx);
        self.sync_discover_page(window, cx);
        self.sync_detail_page(cx);
        self.sync_remote_detail_page(cx);
        self.sync_backups_page(cx);
        self.sync_settings_page(cx);
        self.sync_onboarding_page(cx);
        let system_dark = is_system_dark(window);
        let is_dark = self.is_dark(system_dark);
        let tokens = Tokens::for_mode(self.theme_mode, system_dark);
        let accents = Accents::new();
        let initializing = self.is_initializing();
        let failed = self.initial_error.is_some();
        let onboarding = !initializing && !failed && is_onboarding(&self.state);
        let addons = self.selected_addons_state().unwrap_or_default();
        let (lightbox, assign_dialog) = self
            .detail_page
            .as_ref()
            .map(|page| page.read(cx).overlays())
            .unwrap_or((None, None));
        let remote_lightbox = self
            .remote_detail_page
            .as_ref()
            .and_then(|page| page.read(cx).overlays());

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.app)
            .text_color(tokens.fg)
            .font_family(FONT_SANS)
            .child(self.render_title_bar(cx, &tokens, &accents, is_dark))
            .child(if initializing || failed {
                self.render_startup(&tokens, &accents).into_any_element()
            } else if onboarding {
                self.render_onboarding(&tokens).into_any_element()
            } else {
                self.render_shell(cx, &tokens, &accents, &addons)
                    .into_any_element()
            })
            .children(lightbox)
            .children(assign_dialog)
            .children(remote_lightbox)
    }
}

/// Entry point: build the GPUI application, load bundled fonts and open the
/// main window.
pub fn run() {
    let activity = ActivityLog::default();
    let app_activity = activity.clone();
    gpui_kit::application()
        // Embed the complete Lucide/GPUI Kit catalog: the UI never fetches
        // icons from the network. Application PNG logos are embedded separately.
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            assets::load_fonts(cx);

            let activity = app_activity.clone();
            let initialization_activity = activity.clone();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            runtime().spawn(async move {
                let result = AppServices::initialize_with_activity(
                    crate::paths::data_dir(),
                    initialization_activity,
                )
                .await;
                let _ = tx.send(result);
            });
            let window_activity = activity.clone();
            let bounds = Bounds::centered(None, size(px(1260.), px(800.)), cx);
            let window_task = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1040.), px(640.))),
                    titlebar: None,
                    // On Linux, `titlebar: None` does not suppress the native
                    // server-side decorations. `WindowDecorations::Client`
                    // tells the window manager to let the app draw its own
                    // title bar (matches macOS/Windows `titlebar: None`).
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("wow-butler".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    window.set_window_title(ui::APP_TITLE);
                    let activity = window_activity.clone();
                    cx.new(|cx| Root::new(window, cx, None, activity, None))
                },
            );

            cx.spawn(async move |cx| {
                let result = rx.recv().await;
                let Ok((_window, entity)) = window_task.await else {
                    return;
                };
                let weak = entity.downgrade();
                let _ = weak.update_in(cx, |root, window, cx| {
                    let system_dark = is_system_dark(window);
                    root.complete_initialization(result, activity, system_dark, cx);
                });
            })
            .detach();
        });
    // The log is memory-only and is explicitly empty after every quit.
    activity.clear();
}

#[cfg(test)]
mod tests {
    // Explicit imports avoid gpui-kit's exported `test` attribute macro.
    use super::{appearance_is_dark, toggled_theme_mode};
    use crate::theme::ThemeMode;
    use gpui_kit::WindowAppearance;

    #[test]
    fn system_appearance_includes_vibrant_variants() {
        assert!(!appearance_is_dark(WindowAppearance::Light));
        assert!(!appearance_is_dark(WindowAppearance::VibrantLight));
        assert!(appearance_is_dark(WindowAppearance::Dark));
        assert!(appearance_is_dark(WindowAppearance::VibrantDark));
    }

    #[test]
    fn theme_toggle_uses_the_resolved_system_brightness() {
        assert_eq!(
            toggled_theme_mode(ThemeMode::System, false),
            ThemeMode::Dark
        );
        assert_eq!(
            toggled_theme_mode(ThemeMode::System, true),
            ThemeMode::Light
        );
        assert_eq!(toggled_theme_mode(ThemeMode::Light, true), ThemeMode::Dark);
        assert_eq!(toggled_theme_mode(ThemeMode::Dark, false), ThemeMode::Light);
    }
}
