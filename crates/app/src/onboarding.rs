//! Onboarding flow: 2-step setup (installation detection + source selection),
//! ported from `lib/ui/pages/onboarding_page.dart`. Shown when no installation
//! is configured or when restarted from Settings.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wow_butler_core::models::{AddonSourceId, AppSettings, WowInstallation};

use crate::design::{
    BadgeTone, ButtonKind, IconName, TextRole, badge, button, checkbox, current as current_design,
    small_button, text, toggle,
};
use crate::runtime::AppServices;

pub struct OnboardingPage {
    services: AppServices,
    step: usize,
    searching: bool,
    clients: Vec<WowInstallation>,
    checked: std::collections::HashSet<String>,
}

impl OnboardingPage {
    pub fn new(services: AppServices, cx: &mut Context<Self>) -> Self {
        let settings = services.settings();
        let clients = settings.installations.clone();
        let checked: std::collections::HashSet<String> =
            clients.iter().map(|c| c.id.clone()).collect();
        let mut page = Self {
            services,
            step: 1,
            searching: true,
            clients,
            checked,
        };
        page.detect(cx);
        page
    }

    fn detect(&mut self, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<WowInstallation>>();
        crate::app::runtime().spawn(async move {
            let manager = services.installation_manager();
            let mut settings = services.settings();
            if let Ok(found) = manager.detector().detect().await {
                let _ = tx.send(found);
            } else {
                let _ = tx.send(Vec::new());
            }
            let _ = &mut settings;
        });
        cx.spawn(async move |weak, cx| {
            if let Some(found) = rx.recv().await {
                let _ = weak.update(cx, |this: &mut OnboardingPage, cx| {
                    for inst in found {
                        if !this.clients.iter().any(|c| c.id == inst.id) {
                            this.checked.insert(inst.id.clone());
                            this.clients.push(inst);
                        }
                    }
                    this.searching = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<WowInstallation>>();
        crate::app::runtime().spawn(async move {
            let Some(dir) = crate::platform::pick_folder().await else {
                let _ = tx.send(Vec::new());
                return;
            };
            let manager = services.installation_manager();
            match manager.detector().from_user_path(&dir).await {
                Ok(found) => {
                    let _ = tx.send(found);
                }
                Err(_) => {
                    services.activity().warning(format!(
                        "In „{}“ wurde kein WoW-Client gefunden.",
                        dir.display()
                    ));
                    let _ = tx.send(Vec::new());
                }
            }
        });
        cx.spawn(async move |weak, cx| {
            if let Some(found) = rx.recv().await {
                let _ = weak.update(cx, |this: &mut OnboardingPage, cx| {
                    for inst in found {
                        if !this.clients.iter().any(|c| c.id == inst.id) {
                            this.checked.insert(inst.id.clone());
                            this.clients.push(inst);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_client(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.checked.contains(id) {
            self.checked.remove(id);
        } else {
            self.checked.insert(id.to_string());
        }
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let selected: Vec<WowInstallation> = self
            .clients
            .iter()
            .filter(|c| self.checked.contains(&c.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        let services = self.services.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        crate::app::runtime().spawn(async move {
            let _ = services
                .update_settings(|s| {
                    let current = s.selected_installation_id.clone();
                    s.installations = selected.clone();
                    s.selected_installation_id =
                        if selected.iter().any(|i| Some(&i.id) == current.as_ref()) {
                            current
                        } else {
                            Some(selected[0].id.clone())
                        };
                })
                .await;
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |this: &mut OnboardingPage, cx| {
                    this.services.update_state(|state| {
                        state.go(crate::runtime::AppView::Installed);
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn persist(
        &self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut AppSettings) + Send + 'static,
    ) {
        let services = self.services.clone();
        crate::app::runtime().spawn(async move {
            let _ = services.update_settings(update).await;
        });
        cx.notify();
    }
}

impl Render for OnboardingPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = current_design(cx).tokens;
        let accents = current_design(cx).accents;
        let settings = self.services.settings();
        let data_dir = crate::paths::data_dir();
        let step = self.step;

        div()
            .id("onboarding-scroll")
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.app)
            .p(px(32.0))
            .overflow_y_scroll()
            .child(
                div()
                    .w(px(640.0))
                    .flex()
                    .flex_col()
                    .bg(tokens.surface)
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(px(8.0))
                    .overflow_hidden()
                    // Header: step indicator + progress bars
                    .child(
                        div()
                            .px(px(32.0))
                            .pt(px(28.0))
                            .pb(px(20.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_family(crate::theme::FONT_MONO)
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(accents.orange)
                                            .child(format!("{step} / 2")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(tokens.muted)
                                            .child("EINRICHTUNG"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(3.0))
                                            .rounded(px(2.0))
                                            .bg(accents.orange),
                                    )
                                    .child(div().flex_1().h(px(3.0)).rounded(px(2.0)).bg(
                                        if step == 2 {
                                            accents.orange
                                        } else {
                                            tokens.track
                                        },
                                    )),
                            ),
                    )
                    // Step content
                    .child(div().px(px(32.0)).pb(px(24.0)).child(if step == 1 {
                        self.render_step_clients(cx)
                    } else {
                        self.render_step_sources(cx, &settings)
                    }))
                    // Footer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(32.0))
                            .py(px(16.0))
                            .bg(tokens.alt)
                            .border_t_1()
                            .border_color(tokens.border)
                            .child(div().flex_1().min_w_0().child(text(
                                if step == 1 {
                                    format!(
                                        "{} von {} Installationen ausgewählt",
                                        self.checked.len(),
                                        self.clients.len()
                                    )
                                } else {
                                    format!(
                                        "Einstellungen werden in {} gespeichert",
                                        data_dir.display()
                                    )
                                },
                                TextRole::Muted,
                                cx,
                            )))
                            .when(step == 2, |this| {
                                this.child(
                                    small_button(
                                        "onboarding-back",
                                        "Zurück",
                                        ButtonKind::Outline,
                                        false,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.step = 1;
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .child(
                                button(
                                    "onboarding-next",
                                    if step == 1 {
                                        "Weiter"
                                    } else {
                                        "Addons einlesen"
                                    },
                                    ButtonKind::Primary,
                                    self.checked.is_empty(),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.step == 1 {
                                            this.step = 2;
                                            cx.notify();
                                        } else {
                                            this.finish(cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            )
    }
}

impl OnboardingPage {
    fn render_step_clients(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = current_design(cx).tokens;
        let searching = self.searching;

        let rows: Vec<AnyElement> = self
            .clients
            .iter()
            .map(|client| {
                let id = client.id.clone();
                let on = self.checked.contains(&id);
                let label = client.label.clone();
                let version = client
                    .game_version
                    .clone()
                    .unwrap_or_else(|| client.flavor.label().to_string());
                let path = client.client_path.clone();
                let via = install_via(&path);
                let element_id = format!("onboarding-client-{id}");
                let checkbox_id = format!("cb-{id}");
                let click_id = id.clone();
                div()
                    .id(element_id)
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .border_b_1()
                    .border_color(tokens.border)
                    .bg(if on { tokens.sel } else { tokens.surface })
                    .hover(|style| style.bg(tokens.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_client(&click_id, cx)))
                    .child(checkbox(checkbox_id, on))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.fg)
                                            .child(label),
                                    )
                                    .child(text(version, TextRole::Mono, cx)),
                            )
                            .child(text(path, TextRole::Mono, cx)),
                    )
                    .child(badge(via, BadgeTone::Neutral, cx))
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(text(
                        if searching {
                            "Suche WoW-Installationen …"
                        } else if self.clients.is_empty() {
                            "Keine Installation gefunden"
                        } else {
                            "WoW-Installationen gefunden"
                        },
                        TextRole::Title,
                        cx,
                    ))
                    .child(text(
                        "Durchsucht wurden Standardpfade sowie Wine-, Lutris-, Bottles- und Steam-Proton-Prefixe. Wähle die Clients, deren Addons WoW Butler verwalten soll.",
                        TextRole::Muted,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .when(searching, |this| {
                        this.child(
                            div()
                                .p(px(16.0))
                                .child(crate::design::progress("onboarding-searching", None, cx)),
                        )
                    })
                    .children(rows)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(16.0))
                            .py(px(12.0))
                            .bg(tokens.alt)
                            .child(
                                crate::design::icon(IconName::Folder, tokens.fg2.into()).size_4(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(13.0))
                                    .text_color(tokens.fg2)
                                    .child("Installation nicht dabei?"),
                            )
                            .child(
                                div()
                                    .id("onboarding-pick-folder")
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(current_design(cx).accents.blue)
                                    .hover(|style| style.text_color(current_design(cx).accents.blue))
                                    .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)))
                                    .child("Ordner manuell wählen"),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_step_sources(&self, cx: &mut Context<Self>, settings: &AppSettings) -> AnyElement {
        let tokens = current_design(cx).tokens;
        let registry = self.services.sources();

        let source_rows: Vec<AnyElement> =
            settings
                .source_priority
                .iter()
                .map(|id| {
                    let id = *id;
                    let enabled = !settings.disabled_sources.contains(&id);
                    let unavailable = registry
                        .get(id)
                        .and_then(|s| s.unavailable_reason().map(|r| r.to_string()));
                    let hint = unavailable.unwrap_or_else(|| source_hint(id).to_string());
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(tokens.border)
                        .child(badge(id.label(), source_badge_tone(id), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.0))
                                .text_color(tokens.muted)
                                .child(hint),
                        )
                        .child(toggle("onboarding-source-toggle", enabled, cx).on_change(
                            cx.listener(move |this, _v: &bool, _, cx| {
                                this.persist(cx, move |s| {
                                    if enabled {
                                        if !s.disabled_sources.contains(&id) {
                                            s.disabled_sources.push(id);
                                        }
                                    } else {
                                        s.disabled_sources.retain(|x| *x != id);
                                    }
                                });
                            }),
                        ))
                        .into_any_element()
                })
                .collect();

        let auto_update = settings.auto_update;
        let backup_before = settings.backup_before_update;

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(text("Quellen und Updates", TextRole::Title, cx))
                    .child(text(
                        "Alles lässt sich später unter Einstellungen ändern.",
                        TextRole::Muted,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .children(source_rows)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .px(px(16.0))
                            .py(px(12.0))
                            .border_b_1()
                            .border_color(tokens.border)
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(tokens.fg)
                                            .child("Addons automatisch aktualisieren"),
                                    )
                                    .child(text(
                                        "Beim Start und im gewählten Intervall",
                                        TextRole::Muted,
                                        cx,
                                    )),
                            )
                            .child(toggle("onboarding-auto-update", auto_update, cx).on_change(
                                cx.listener(move |this, _v: &bool, _, cx| {
                                    this.persist(cx, move |s| s.auto_update = !auto_update);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .px(px(16.0))
                            .py(px(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(tokens.fg)
                                            .child("WTF-Ordner vor Updates sichern"),
                                    )
                                    .child(text(
                                        "Addon-Einstellungen bleiben wiederherstellbar",
                                        TextRole::Muted,
                                        cx,
                                    )),
                            )
                            .child(
                                toggle("onboarding-backup-before", backup_before, cx).on_change(
                                    cx.listener(move |this, _v: &bool, _, cx| {
                                        this.persist(cx, move |s| {
                                            s.backup_before_update = !backup_before
                                        });
                                    }),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn install_via(client_path: &str) -> &'static str {
    let path = client_path.replace('\\', "/").to_lowercase();
    if path.contains("/compatdata/") {
        "PROTON"
    } else if path.contains("bottles") {
        "BOTTLES"
    } else if path.contains("/.wine/") {
        "WINE"
    } else if path.contains("/drive_c/") {
        "LUTRIS"
    } else {
        "NATIV"
    }
}

fn source_hint(id: AddonSourceId) -> &'static str {
    match id {
        AddonSourceId::CurseForge => "Größter Addon-Katalog",
        AddonSourceId::Wago => "Wago Addons",
        AddonSourceId::WowUp => "GitHub-Addons aus dem WowUp Hub",
        AddonSourceId::TukUi => "ElvUI und Tukui direkt von tukui.org",
        AddonSourceId::WowInterface => "Addons von wowinterface.com",
        AddonSourceId::GitHub => "Releases aus beliebigen Repositories",
    }
}

fn source_badge_tone(id: AddonSourceId) -> BadgeTone {
    match id {
        AddonSourceId::CurseForge => BadgeTone::Orange,
        AddonSourceId::Wago => BadgeTone::Blue,
        AddonSourceId::WowUp => BadgeTone::Neutral,
        AddonSourceId::TukUi => BadgeTone::Green,
        AddonSourceId::WowInterface => BadgeTone::Amber,
        AddonSourceId::GitHub => BadgeTone::Neutral,
    }
}
