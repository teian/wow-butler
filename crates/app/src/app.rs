//! Root GPUI view and window setup for the milestone 0 window prototype.
//!
//! Implements task 1.3: a frameless 1260x800 (min 1040x640) centered window
//! with a custom 40px title bar (drag region, theme toggle, minimize /
//! maximize / close), light/dark token theming and the bundled Noto fonts.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::*;

use crate::activity::ActivityLog;
use crate::runtime::{AppServices, AppState, AppView, InitError};
use crate::theme::{Accents, FONT_SANS, ThemeMode, Tokens};
use wow_butler_core::models::{AppSettings, AppThemeMode};
use wow_butler_core::strings::ui;

/// Shared multi-thread tokio runtime for background services (downloads,
/// scans, backups). Tasks spawned on it report progress over channels that a
/// GPUI foreground task forwards into entity updates (task 1.6).
static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime")
    })
}

/// Embedded bundled assets (repo-root `assets/`). Proper asset-source
/// embedding arrives with the design-system milestone; `include_bytes!` keeps
/// the prototype self-contained.
mod assets {
    pub const FONT_SANS_REGULAR: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");
    pub const FONT_SANS_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Medium.ttf");
    pub const FONT_SANS_SEMIBOLD: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSans-SemiBold.ttf");
    pub const FONT_SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf");
    pub const FONT_MONO_REGULAR: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf");
    pub const ICON_DARK: &[u8] = include_bytes!("../../../assets/icon/wow-butler-64.png");
    pub const ICON_LIGHT: &[u8] = include_bytes!("../../../assets/icon/wow-butler-light-64.png");
}

/// Root view: owns the theme mode and the title-bar subtitle.
pub struct Root {
    services: Option<AppServices>,
    state: AppState,
    activity: ActivityLog,
    initial_error: Option<String>,
    theme_mode: ThemeMode,
    subtitle: SharedString,
    icon_dark: Arc<Image>,
    icon_light: Arc<Image>,
    /// Demo background-task progress (task 1.6 spike), 0.0..=1.0.
    progress: f32,
    /// Result of the demo folder dialog (task 1.5 spike).
    picked_folder: Option<String>,
}

impl Root {
    pub fn new(
        _window: &mut Window,
        _cx: &mut Context<Self>,
        services: Option<AppServices>,
        activity: ActivityLog,
        initial_error: Option<String>,
    ) -> Self {
        let state = services
            .as_ref()
            .map(|services| services.state())
            .unwrap_or_else(|| AppState::with_start_view(AppSettings::default(), None));
        // Settings provide the default; the existing development hook still
        // overrides it for screenshot/parity runs.
        let theme_mode = match std::env::var("WOW_BUTLER_THEME").as_deref() {
            Ok("light") => ThemeMode::Light,
            Ok("dark") => ThemeMode::Dark,
            Ok("system") => ThemeMode::System,
            _ => map_theme(state.theme_mode),
        };
        let initializing = services.is_none() && initial_error.is_none();
        let subtitle = if initializing {
            "Initialisierung…".into()
        } else if initial_error.is_some() {
            "Initialisierung fehlgeschlagen".into()
        } else {
            subtitle_for(&state)
        };
        Self {
            services,
            state,
            activity,
            initial_error,
            theme_mode,
            subtitle,
            icon_dark: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                assets::ICON_DARK.to_vec(),
            )),
            icon_light: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                assets::ICON_LIGHT.to_vec(),
            )),
            progress: 0.0,
            picked_folder: None,
        }
    }

    fn selected_installation_label(&self) -> Option<String> {
        self.services
            .as_ref()
            .and_then(|services| services.selected_installation())
            .or_else(|| self.state.settings.selected_installation().cloned())
            .map(|installation| installation.label)
    }

    fn is_initializing(&self) -> bool {
        self.services.is_none() && self.initial_error.is_none()
    }

    fn complete_initialization(
        &mut self,
        result: Option<Result<AppServices, InitError>>,
        activity: ActivityLog,
        cx: &mut Context<Self>,
    ) {
        match result {
            Some(Ok(services)) => {
                self.state = services.state();
                self.theme_mode = map_theme(self.state.theme_mode);
                self.subtitle = subtitle_for(&self.state);
                self.services = Some(services);
                self.initial_error = None;
            }
            Some(Err(error)) => {
                let message = format!("Initialisierung fehlgeschlagen: {error}");
                activity.error(message.clone());
                self.initial_error = Some(message);
                self.subtitle = "Initialisierung fehlgeschlagen".into();
            }
            None => {
                let message = "Initialisierung fehlgeschlagen: kein Ergebnis".to_string();
                activity.error(message.clone());
                self.initial_error = Some(message);
                self.subtitle = "Initialisierung fehlgeschlagen".into();
            }
        }
        cx.notify();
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
        let subtitle = self.subtitle.clone();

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
            // Drag region: everything left of the window controls moves the
            // window. Buttons are siblings, so clicking them never drags.
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .h_full()
                    .gap(px(12.))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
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
                            .text_color(gpui::rgb(0xFFE2E8F0))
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
            // Theme toggle.
            .child(
                div()
                    .id("theme-toggle")
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(accents.side_muted)
                    .hover(|s| s.bg(accents.side_hover).text_color(accents.side_text))
                    .text_size(px(15.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.theme_mode = this.theme_mode.toggled();
                        cx.notify();
                    }))
                    .child(if is_dark { "\u{2600}" } else { "\u{263E}" }),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h(px(18.))
                    .mx(px(12.))
                    .bg(accents.side_hover),
            )
            // Minimize.
            .child(window_button(
                "btn-minimize",
                "\u{2212}",
                accents,
                cx.listener(|_, _, window, _| window.minimize_window()),
            ))
            .child(div().flex_none().w(px(8.)))
            // Maximize / restore.
            .child(window_button(
                "btn-maximize",
                "\u{25A1}",
                accents,
                cx.listener(|_, _, window, _| window.zoom_window()),
            ))
            .child(div().flex_none().w(px(8.)))
            // Close.
            .child(window_button(
                "btn-close",
                "\u{2715}",
                accents,
                cx.listener(|_, _, window, _| window.remove_window()),
            ))
    }
}

fn map_theme(mode: AppThemeMode) -> ThemeMode {
    match mode {
        AppThemeMode::System => ThemeMode::System,
        AppThemeMode::Light => ThemeMode::Light,
        AppThemeMode::Dark => ThemeMode::Dark,
    }
}

fn view_label(view: AppView) -> &'static str {
    match view {
        AppView::Installed => "Meine Addons",
        AppView::Browse => "Entdecken",
        AppView::Detail | AppView::BrowseDetail => "Details",
        AppView::Backups => "Backups",
        AppView::Settings => "Einstellungen",
        AppView::Onboarding => "Einrichtung",
    }
}

fn subtitle_for(state: &AppState) -> SharedString {
    if state.view == AppView::Onboarding {
        return "Einrichtung".into();
    }
    let page = view_label(state.view);
    match state.settings.selected_installation() {
        Some(installation) => format!("{} — {page}", installation.label).into(),
        None => page.into(),
    }
}

/// A circular title-bar window control button (22x22), as in the Flutter app.
/// Clickable divs must be stateful (`.id(...)`) for `on_click`.
fn window_button(
    id: &'static str,
    glyph: &'static str,
    accents: &Accents,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover_color = if glyph == "\u{2715}" {
        accents.red
    } else {
        accents.side_hover
    };
    div()
        .id(id)
        .flex_none()
        .w(px(22.))
        .h(px(22.))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(accents.side_hover)
        .text_color(gpui::rgb(0xFFCBD5E1))
        .text_size(px(11.))
        .hover(move |s| s.bg(hover_color))
        .on_click(on_click)
        .child(glyph)
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let system_dark = window.appearance() == WindowAppearance::Dark;
        let is_dark = self.is_dark(system_dark);
        let tokens = Tokens::for_mode(self.theme_mode, system_dark);
        let accents = Accents::new();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.app)
            .text_color(tokens.fg)
            .font_family(FONT_SANS)
            .child(self.render_title_bar(cx, &tokens, &accents, is_dark))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .text_color(tokens.muted)
                    .child(
                        self.selected_installation_label()
                            .map(|label| format!("{} · {label}", view_label(self.state.view)))
                            .unwrap_or_else(|| view_label(self.state.view).to_string()),
                    )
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
                    .child(format!(
                        "Protokoll · {} Fehler",
                        self.activity.error_count()
                    ))
                    .child(ui::CONTENT_PLACEHOLDER)
                    .child(ui::background_task_progress(
                        f64::from(self.progress) * 100.0,
                    ))
                    // Task 1.5 spike: native folder dialog via XDG portal.
                    .child(
                        div()
                            .id("pick-folder")
                            .mt(px(8.))
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(tokens.surface)
                            .border_1()
                            .border_color(tokens.border)
                            .text_color(tokens.fg)
                            .hover(|s| s.bg(tokens.alt))
                            .on_click(cx.listener(|_, _, _, cx| {
                                let (tx, mut rx) =
                                    tokio::sync::mpsc::unbounded_channel::<Option<String>>();
                                runtime().spawn(async move {
                                    let picked = crate::platform::pick_folder().await;
                                    let _ = tx.send(picked.map(|p| p.display().to_string()));
                                });
                                // Context::spawn hands us this view's WeakEntity.
                                cx.spawn(async move |weak, cx| {
                                    if let Some(result) = rx.recv().await {
                                        let _ = weak.update(cx, |entity, cx| {
                                            entity.picked_folder = result;
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            }))
                            .child(ui::PICK_FOLDER),
                    )
                    .child(
                        self.picked_folder
                            .clone()
                            .map(|p| ui::picked_folder(&p))
                            .unwrap_or_default(),
                    ),
            )
    }
}

/// Entry point: build the GPUI application, load bundled fonts and open the
/// main window.
pub fn run() {
    let activity = ActivityLog::default();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            load_fonts(cx);

            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            runtime().spawn(async move {
                let _ = tx.send(AppServices::initialize(crate::paths::data_dir()).await);
            });
            let activity = activity.clone();
            let window_activity = activity.clone();
            let bounds = Bounds::centered(None, size(px(1260.), px(800.)), cx);
            let window_task = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1040.), px(640.))),
                    titlebar: None,
                    app_id: Some("de.fgehann.wow_butler".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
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
                let _ = weak.update(cx, |root, cx| {
                    root.complete_initialization(result, activity, cx);
                });

                // Preserve the milestone-0 foreground/background bridge while
                // the full pages are assembled in the following UI tasks.
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<f32>();
                runtime().spawn(async move {
                    for step in 0..=100u32 {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        if tx.send(step as f32 / 100.0).is_err() {
                            break;
                        }
                    }
                });
                while let Some(progress) = rx.recv().await {
                    let _ = weak.update(cx, |entity, cx| {
                        entity.progress = progress;
                        cx.notify();
                    });
                }
            })
            .detach();
        });
}

/// Register the bundled Noto fonts with the GPUI text system.
fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(assets::FONT_SANS_REGULAR),
        Cow::Borrowed(assets::FONT_SANS_MEDIUM),
        Cow::Borrowed(assets::FONT_SANS_SEMIBOLD),
        Cow::Borrowed(assets::FONT_SANS_BOLD),
        Cow::Borrowed(assets::FONT_MONO_REGULAR),
    ];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("failed to load bundled fonts: {err}");
    }
}
