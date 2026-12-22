//! System tray integration (tasks 1.4, 7.13).
//!
//! Linux uses `ksni` (StatusNotifierItem over D-Bus) and detects a
//! StatusNotifier host via `org.kde.StatusNotifierWatcher.NameHasOwner`,
//! matching the Flutter `tray_manager` + D-Bus check without a GTK main loop.
//! Windows/macOS use `tray-icon` with a `muda` menu.
//!
//! When the tray is active and `minimizeToTray` is enabled, the window close
//! button hides the window instead of quitting; the scheduler keeps running.
//! The tray menu offers "WoW Butler öffnen", "Updates prüfen" and "Beenden".

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Shared tray state: whether a tray icon is currently available and whether
/// close-to-tray is active. Written by the tray owner, read by the close
/// handler and the settings page.
#[derive(Clone, Default)]
pub struct TrayState {
    available: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
}

impl TrayState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a tray host/icon is available on this platform right now.
    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    /// Whether the tray icon is currently shown and close-to-tray is active.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn set_available(&self, value: bool) {
        self.available.store(value, Ordering::SeqCst);
    }

    pub fn set_active(&self, value: bool) {
        self.active.store(value, Ordering::SeqCst);
    }
}

/// Events emitted by the tray menu, forwarded into the GPUI foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// "WoW Butler öffnen" — restore/show the hidden window.
    Open,
    /// "Updates prüfen" — trigger an update check for all installations.
    CheckUpdates,
    /// "Beenden" — quit the application.
    Quit,
}

/// Detect whether a StatusNotifier host is present on the session bus (Linux).
/// Equivalent of the Flutter D-Bus `NameHasOwner` check for
/// `org.kde.StatusNotifierWatcher`.
#[cfg(target_os = "linux")]
pub fn detect_tray_host() -> bool {
    use dbus::blocking::Connection;
    let Ok(connection) = Connection::new_session() else {
        return false;
    };
    let proxy = connection.with_proxy(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        std::time::Duration::from_millis(500),
    );
    let (has_owner,): (bool,) = proxy
        .method_call(
            "org.freedesktop.DBus",
            "NameHasOwner",
            ("org.kde.StatusNotifierWatcher",),
        )
        .unwrap_or((false,));
    has_owner
}

#[cfg(not(target_os = "linux"))]
pub fn detect_tray_host() -> bool {
    // Windows and macOS always have a system tray.
    true
}

/// Platform tray icon handle. The concrete type differs per platform; the app
/// keeps it alive for the process lifetime and drops it on quit.
pub struct TrayIcon {
    _inner: PlatformTray,
}

#[cfg(target_os = "linux")]
struct PlatformTray {
    _handle: ksni::Handle<WowButlerTray>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct PlatformTray {
    _icon: tray_icon::TrayIcon,
    _menu: muda::Menu,
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
struct PlatformTray;

#[cfg(target_os = "linux")]
struct WowButlerTray {
    on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for WowButlerTray {
    fn id(&self) -> String {
        "wow-butler".into()
    }

    fn title(&self) -> String {
        "WoW Butler".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_name(&self) -> String {
        "wow-butler".into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "WoW Butler".into(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let on_event = &self.on_event;
        vec![
            StandardItem {
                label: "WoW Butler öffnen".into(),
                activate: Box::new({
                    let on_event = on_event.clone();
                    move |_| on_event(TrayEvent::Open)
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Updates prüfen".into(),
                activate: Box::new({
                    let on_event = on_event.clone();
                    move |_| on_event(TrayEvent::CheckUpdates)
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Beenden".into(),
                activate: Box::new({
                    let on_event = on_event.clone();
                    move |_| on_event(TrayEvent::Quit)
                }),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.on_event)(TrayEvent::Open);
    }
}

impl TrayIcon {
    /// Create the platform tray icon with the standard menu. Returns `None`
    /// when no tray host is available. `on_event` is called from the tray
    /// thread; it must be cheap and thread-safe (typically a channel send).
    pub fn new(on_event: impl Fn(TrayEvent) + Send + Sync + 'static) -> Option<Self> {
        platform_create(Arc::new(on_event)).map(|inner| Self { _inner: inner })
    }
}

#[cfg(target_os = "linux")]
fn platform_create(
    on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
) -> Option<PlatformTray> {
    let tray = WowButlerTray { on_event };
    let service = ksni::TrayService::new(tray);
    let handle = service.handle();
    service.spawn();
    Some(PlatformTray { _handle: handle })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn platform_create(
    on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
) -> Option<PlatformTray> {
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::TrayIconBuilder;

    let menu = Menu::new();
    let open_item = MenuItem::new("WoW Butler öffnen", true, None);
    let check_item = MenuItem::new("Updates prüfen", true, None);
    let quit_item = MenuItem::new("Beenden", true, None);
    let _ = menu.append_items(&[
        &open_item,
        &check_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip("WoW Butler")
        .build()
        .ok()?;

    let open_id = open_item.id().clone();
    let check_id = check_item.id().clone();
    let quit_id = quit_item.id().clone();
    let handler = move |event: MenuEvent| {
        if event.id == open_id {
            on_event(TrayEvent::Open);
        } else if event.id == check_id {
            on_event(TrayEvent::CheckUpdates);
        } else if event.id == quit_id {
            on_event(TrayEvent::Quit);
        }
    };
    muda::MenuEvent::set_event_handler(Some(handler));

    Some(PlatformTray {
        _icon: icon,
        _menu: menu,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn platform_create(
    _on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
) -> Option<PlatformTray> {
    None
}
