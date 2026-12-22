//! Root GPUI view and window setup.
//!
//! Opens a frameless 1260x800 (min 1040x640) centered window with a custom
//! 40px title bar and applies the shared slate design system.

use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::*;

use crate::activity::ActivityLog;
use crate::design::{ButtonKind, Icon, IconName, apply_theme, assets, button, progress};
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
        let initializing = services.is_none() && initial_error.is_none();
        let subtitle = if initializing {
            "Initialisierung…".into()
        } else if initial_error.is_some() {
            "Initialisierung fehlgeschlagen".into()
        } else {
            subtitle_for(&state)
        };
        let root = Self {
            services,
            state,
            activity,
            initial_error,
            theme_mode,
            subtitle,
            icon_dark: assets::logo(true),
            icon_light: assets::logo(false),
            progress: 0.0,
            picked_folder: None,
        };
        let system_dark = is_system_dark(window);
        apply_theme(cx, root.theme_mode, system_dark);
        root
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
        system_dark: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            Some(Ok(services)) => {
                self.state = services.state();
                self.theme_mode = configured_theme_mode(&self.state);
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
        apply_theme(cx, self.theme_mode, system_dark);
        cx.notify();
    }

    fn persist_theme_mode(&self, cx: &mut Context<Self>) {
        let Some(services) = self.services.clone() else {
            return;
        };
        let mode = match self.theme_mode {
            ThemeMode::System => AppThemeMode::System,
            ThemeMode::Light => AppThemeMode::Light,
            ThemeMode::Dark => AppThemeMode::Dark,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Option<String>>();
        runtime().spawn(async move {
            let error = services
                .update_settings(|settings| settings.theme_mode = mode)
                .await
                .err()
                .map(|error| error.to_string());
            let _ = tx.send(error);
        });
        cx.spawn(async move |weak, cx| {
            if let Some(Some(error)) = rx.recv().await {
                let _ = weak.update(cx, |root, cx| {
                    root.activity
                        .error(format!("Design konnte nicht gespeichert werden: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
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
                    .flex()
                    .w(px(28.))
                    .h(px(28.))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(accents.side_muted)
                    .hover(|s| s.bg(accents.side_hover).text_color(accents.side_text))
                    .text_size(px(15.))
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
        .flex()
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
        let system_dark = is_system_dark(window);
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
                    .child(progress("demo-progress", Some(self.progress), cx))
                    // Task 1.5 spike: native folder dialog via XDG portal.
                    .child(
                        button(
                            "pick-folder",
                            ui::PICK_FOLDER,
                            ButtonKind::Outline,
                            false,
                            cx,
                        )
                        .mt(px(8.))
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
                        })),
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
        // Embed the complete Lucide/GPUI Kit catalog: the UI never fetches
        // icons from the network. Application PNG logos are embedded separately.
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            assets::load_fonts(cx);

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
                let _ = weak.update_in(cx, |root, window, cx| {
                    let system_dark = is_system_dark(window);
                    root.complete_initialization(result, activity, system_dark, cx);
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
