//! Settings page: installations, updates, sources, backup and system cards,
//! ported from `lib/ui/pages/settings_page.dart`. All changes apply immediately
//! and persist through `AppServices::update_settings`.

use std::path::PathBuf;

use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wow_butler_core::models::{AddonSourceId, AppSettings, AppThemeMode, ReleaseChannel};

use crate::design::{
    BadgeTone, ButtonKind, IconName, TextRole, badge, card, current as current_design, icon_button,
    segmented, small_button, text, toggle,
};
use crate::runtime::AppServices;

pub struct SettingsPage {
    services: AppServices,
    scanning: bool,
}

#[derive(Clone, Copy)]
enum DirectoryTarget {
    Downloads,
    ZipBackup,
    GitRepo,
}

impl SettingsPage {
    pub fn new(services: AppServices, _cx: &mut Context<Self>) -> Self {
        Self {
            services,
            scanning: false,
        }
    }

    fn settings(&self) -> AppSettings {
        self.services.settings()
    }

    fn persist(
        &self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut AppSettings) + Send + 'static,
    ) {
        let services = self.services.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        crate::app::runtime().spawn(async move {
            if let Err(error) = services.update_settings(update).await {
                services.record_error(format!(
                    "Einstellung konnte nicht gespeichert werden: {error}"
                ));
            }
            let _ = tx.send(());
        });
        cx.spawn(async move |weak, cx| {
            if rx.recv().await.is_some() {
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn spawn_task(
        &self,
        cx: &mut Context<Self>,
        task: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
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

    fn scan_installations(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let services = self.services.clone();
        self.spawn_task(cx, async move {
            match services.detect_and_add_installations().await {
                Ok(count) => {
                    let msg = if count == 0 {
                        "Keine neuen Installationen gefunden".to_string()
                    } else {
                        format!("{count} Installation(en) hinzugefügt")
                    };
                    services.activity().info(msg);
                }
                Err(error) => {
                    services.record_error(format!("Suche fehlgeschlagen: {error}"));
                }
            }
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                this.scanning = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_and_add_installation(&mut self, cx: &mut Context<Self>) {
        let services = self.services.clone();
        self.spawn_task(cx, async move {
            let Some(dir) = crate::platform::pick_folder().await else {
                return;
            };
            match services.add_installations_from_folder(&dir).await {
                Ok(0) => {
                    services.activity().warning(format!(
                        "In „{}“ wurde kein WoW-Client gefunden.",
                        dir.display()
                    ));
                }
                Ok(added) => {
                    let msg = if added == 0 {
                        "Installation ist bereits eingerichtet.".to_string()
                    } else {
                        format!("{added} Installation(en) hinzugefügt")
                    };
                    services.activity().info(msg);
                }
                Err(error) => {
                    services.record_error(format!(
                        "Installation konnte nicht hinzugefügt werden: {error}"
                    ));
                }
            }
        });
    }

    fn remove_installation(&mut self, id: String, cx: &mut Context<Self>) {
        let services = self.services.clone();
        self.spawn_task(cx, async move {
            if let Err(error) = services.remove_installation_by_id(&id).await {
                services.record_error(format!(
                    "Installation konnte nicht entfernt werden: {error}"
                ));
            }
        });
    }

    fn pick_directory(&mut self, cx: &mut Context<Self>, target: DirectoryTarget) {
        let services = self.services.clone();
        self.spawn_task(cx, async move {
            if let Some(dir) = crate::platform::pick_folder().await {
                let path = dir.to_string_lossy().into_owned();
                let result = match target {
                    DirectoryTarget::Downloads => {
                        services
                            .update_settings(|s| s.downloads_directory = Some(path))
                            .await
                    }
                    DirectoryTarget::ZipBackup => {
                        services
                            .update_settings(|s| {
                                s.zip_backup.directory = Some(path);
                                s.zip_backup.enabled = true;
                            })
                            .await
                    }
                    DirectoryTarget::GitRepo => {
                        services
                            .update_settings(|s| {
                                s.git_backup.repo_path = Some(path);
                                s.git_backup.enabled = true;
                            })
                            .await
                    }
                };
                if let Err(error) = result {
                    services
                        .record_error(format!("Ordner konnte nicht gespeichert werden: {error}"));
                }
            }
        });
    }

    // -- Card renderers ------------------------------------------------------

    fn render_installations_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings();
        let tokens = current_design(cx).tokens;
        let scanning = self.scanning;
        let weak = cx.entity().downgrade();

        let rows: Vec<AnyElement> = settings
            .installations
            .iter()
            .map(|inst| {
                let label = inst.label.clone();
                let version = inst.game_version.clone().unwrap_or_else(|| inst.flavor.label().to_string());
                let path = inst.client_path.clone();
                let via = install_via(&inst.client_path);
                let open_path = path.clone();
                let remove_id = inst.id.clone();
                let remove_label = label.clone();
                let row_weak = weak.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .px(px(20.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(tokens.border)
                    .child(
                        div()
                            .w(px(140.0))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.fg)
                                    .child(label),
                            )
                            .child(text(version, TextRole::Mono, cx)),
                    )
                    .child(div().flex_1().min_w_0().child(text(path, TextRole::Mono, cx)))
                    .child(badge(via, BadgeTone::Neutral, cx))
                    .child(
                        icon_button("settings-open-folder", IconName::Folder, "Ordner öffnen", false, cx)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = crate::platform::open_folder(&PathBuf::from(&open_path)) {
                                    this.services.record_error(format!("Ordner konnte nicht geöffnet werden: {e}"));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        icon_button("settings-remove", IconName::Trash, "Entfernen", false, cx)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let rid = remove_id.clone();
                                let rlabel = remove_label.clone();
                                let dialog_weak = row_weak.clone();
                                window.open_alert_dialog(cx, move |dialog, _, cx| {
                                    let rid = rid.clone();
                                    let dialog_weak = dialog_weak.clone();
                                    dialog
                                        .title(format!("{rlabel} entfernen?"))
                                        .child(text(
                                            "Die Installation wird nur aus WoW Butler entfernt. Addons und Einstellungen auf der Festplatte bleiben unverändert.",
                                            TextRole::Body,
                                            cx,
                                        ))
                                        .ok_text("Entfernen")
                                        .cancel_text("Abbrechen")
                                        .on_ok(move |_, _, cx| {
                                            let rid = rid.clone();
                                            let _ = dialog_weak.update(cx, |this: &mut SettingsPage, cx| {
                                                this.remove_installation(rid, cx);
                                            });
                                            true
                                        })
                                });
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect();

        card(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(20.0))
                        .py(px(16.0))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(text("WoW-Installationen", TextRole::CardTitle, cx))
                                .child(text(
                                    "Wine-, Lutris-, Bottles- und Proton-Prefixe werden unterstützt",
                                    TextRole::Muted,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(
                                    small_button(
                                        "settings-scan",
                                        if scanning { "Suche…" } else { "Erneut suchen" },
                                        ButtonKind::Outline,
                                        scanning,
                                        cx,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.scan_installations(cx))),
                                )
                                .child(
                                    small_button("settings-add", "Hinzufügen", ButtonKind::Blue, false, cx)
                                        .on_click(cx.listener(|this, _, _, cx| this.pick_and_add_installation(cx))),
                                ),
                        ),
                )
                .children(rows),
            cx,
        )
    }

    fn render_updates_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings();
        let auto_update = settings.auto_update;
        let check_on_start = settings.check_on_start;
        let backup_before = settings.backup_before_update;
        let interval = settings.update_check_minutes;
        let parallel = settings.parallel_downloads;
        let channel = settings.default_channel;
        let weak = cx.entity().downgrade();

        card(
            div()
                .flex()
                .flex_col()
                .child(crate::design::section_header("Updates".into(), None, cx))
                .child(setting_row(
                    "Automatisch aktualisieren",
                    Some("Gepinnte und ignorierte Addons ausgenommen"),
                    toggle("set-auto-update", auto_update, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            this.persist(cx, move |s| s.auto_update = !auto_update);
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "Beim Start prüfen",
                    Some("Sucht direkt nach dem Öffnen nach Updates"),
                    toggle("set-check-start", check_on_start, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            this.persist(cx, move |s| s.check_on_start = !check_on_start);
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "WTF-Ordner vor Updates sichern",
                    None,
                    toggle("set-backup-before", backup_before, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            this.persist(cx, move |s| s.backup_before_update = !backup_before);
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "Prüfintervall",
                    Some("Solange WoW Butler läuft"),
                    segmented(
                        "set-interval",
                        vec![
                            (60u32, "1 h".into()),
                            (360u32, "6 h".into()),
                            (1440u32, "24 h".into()),
                            (0u32, "Nie".into()),
                        ],
                        if [60, 360, 1440, 0].contains(&interval) {
                            interval
                        } else {
                            360
                        },
                        {
                            let weak = weak.clone();
                            move |value: u32, _, cx: &mut App| {
                                let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                    this.persist(cx, move |s| s.update_check_minutes = value);
                                });
                            }
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    "Parallele Downloads",
                    Some("Wie viele Addons gleichzeitig geladen werden"),
                    segmented(
                        "set-parallel",
                        vec![
                            (1u32, "1".into()),
                            (2u32, "2".into()),
                            (3u32, "3".into()),
                            (5u32, "5".into()),
                            (8u32, "8".into()),
                            (10u32, "10".into()),
                        ],
                        if [1, 2, 3, 5, 8, 10].contains(&parallel) {
                            parallel
                        } else {
                            5
                        },
                        {
                            let weak = weak.clone();
                            move |value: u32, _, cx: &mut App| {
                                let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                    this.persist(cx, move |s| s.parallel_downloads = value);
                                });
                            }
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    "Standard-Kanal",
                    Some("Pro Addon in der Detailansicht überschreibbar"),
                    segmented(
                        "set-channel",
                        vec![
                            (ReleaseChannel::Stable, "Stable".into()),
                            (ReleaseChannel::Beta, "Beta".into()),
                            (ReleaseChannel::Alpha, "Alpha".into()),
                        ],
                        channel,
                        {
                            let weak = weak.clone();
                            move |value: ReleaseChannel, _, cx: &mut App| {
                                let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                    this.persist(cx, move |s| s.default_channel = value);
                                });
                            }
                        },
                        cx,
                    ),
                    cx,
                )),
            cx,
        )
    }

    fn render_sources_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings();
        let tokens = current_design(cx).tokens;
        let accents = current_design(cx).accents;
        let registry = self.services.sources();

        let source_rows: Vec<AnyElement> = settings
            .source_priority
            .iter()
            .map(|id| {
                let id = *id;
                let enabled = !settings.disabled_sources.contains(&id);
                let unavailable = registry
                    .get(id)
                    .and_then(|s| s.unavailable_reason().map(|r| r.to_string()));
                let display_hint = unavailable.unwrap_or_else(|| source_hint(id).to_string());
                let is_available = registry.get(id).map(|s| s.is_available()).unwrap_or(false);
                let help_url = source_help_url(id);

                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .px(px(20.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(tokens.border)
                    .child(badge(id.label(), source_badge_tone(id), cx))
                    .child(
                        div().flex_1().min_w_0().child(
                            div()
                                .text_size(px(13.0))
                                .text_color(if is_available {
                                    tokens.muted
                                } else {
                                    accents.amber
                                })
                                .child(display_hint),
                        ),
                    )
                    .when_some(help_url, |this, url| {
                        this.child(
                            icon_button("settings-source-help", IconName::Info, "Hilfe", false, cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(e) = crate::platform::open_url(url) {
                                        this.services.record_error(format!(
                                            "Hilfe konnte nicht geöffnet werden: {e}"
                                        ));
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        toggle("settings-source-toggle", enabled, cx).on_change(cx.listener(
                            move |this, _value: &bool, _, cx| {
                                this.persist(cx, move |s| {
                                    if enabled {
                                        if !s.disabled_sources.contains(&id) {
                                            s.disabled_sources.push(id);
                                        }
                                    } else {
                                        s.disabled_sources.retain(|x| *x != id);
                                    }
                                });
                            },
                        )),
                    )
                    .into_any_element()
            })
            .collect();

        let prefer_downloadable = settings.prefer_downloadable_source;
        let downloads_dir = settings.downloads_directory.clone();

        card(
            div()
                .flex()
                .flex_col()
                .child(crate::design::section_header(
                    "Quellen".into(),
                    Some("Die oberste Quelle ist primär; pro Addon in der Detailansicht überschreibbar.".into()),
                    cx,
                ))
                .children(source_rows)
                .child(setting_row(
                    "Auf andere Quellen ausweichen",
                    Some("Lädt von der nächsten Quelle, wenn der Autor keine direkten Downloads erlaubt"),
                    toggle("set-prefer-downloadable", prefer_downloadable, cx).on_change(cx.listener(move |this, _value: &bool, _, cx| {
                        this.persist(cx, move |s| s.prefer_downloadable_source = !prefer_downloadable);
                    })),
                    cx,
                ))
                .child(setting_row(
                    "Download-Ordner des Browsers",
                    Some("Hier wartet WoW Butler auf Website-Downloads"),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .max_w(px(300.0))
                                .child(text(
                                    downloads_dir.unwrap_or_else(|| "Nicht festgelegt".to_string()),
                                    TextRole::Mono,
                                    cx,
                                )),
                        )
                        .child(
                            small_button("set-downloads-dir", "Wählen", ButtonKind::Outline, false, cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_directory(cx, DirectoryTarget::Downloads);
                                })),
                        ),
                    cx,
                )),
            cx,
        )
    }

    fn render_backup_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings();
        let zip = &settings.zip_backup;
        let git = &settings.git_backup;

        let zip_enabled = zip.enabled;
        let zip_configured = zip.directory.is_some();
        let zip_interval = zip.interval_hours;
        let zip_retention = zip.retention;
        let zip_include_addons = zip.include_addons;
        let zip_dir = zip.directory.clone();

        let git_enabled = git.enabled;
        let git_configured = git.repo_path.is_some();
        let git_repo = git.repo_path.clone();
        let git_include_files = git.include_addon_files;
        let git_auto_push = git.auto_push;
        let git_has_remote = git
            .remote_url
            .as_ref()
            .map(|u| !u.is_empty())
            .unwrap_or(false);
        let weak = cx.entity().downgrade();

        card(
            div()
                .flex()
                .flex_col()
                .child(crate::design::section_header(
                    "Backup".into(),
                    Some("ZIP-Archive und versionierte Sicherung per Git".into()),
                    cx,
                ))
                .child(setting_row(
                    "ZIP-Backups automatisch erstellen",
                    Some("Addons und WTF-Ordner in regelmäßigen Abständen"),
                    toggle("set-zip-enabled", zip_enabled, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            if zip_configured {
                                this.persist(cx, move |s| s.zip_backup.enabled = !zip_enabled);
                            }
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "Zielordner",
                    None,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().max_w(px(300.0)).child(text(
                            zip_dir.unwrap_or_else(|| "Nicht festgelegt".to_string()),
                            TextRole::Mono,
                            cx,
                        )))
                        .child(
                            small_button("set-zip-dir", "Wählen", ButtonKind::Outline, false, cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_directory(cx, DirectoryTarget::ZipBackup);
                                })),
                        ),
                    cx,
                ))
                .child(setting_row(
                    "Intervall und Aufbewahrung",
                    Some("Ältere automatische Backups werden gelöscht"),
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(segmented(
                            "set-zip-interval",
                            vec![
                                (6u32, "6 h".into()),
                                (24u32, "24 h".into()),
                                (168u32, "Woche".into()),
                            ],
                            if [6, 24, 168].contains(&zip_interval) {
                                zip_interval
                            } else {
                                24
                            },
                            {
                                let weak = weak.clone();
                                move |value: u32, _, cx: &mut App| {
                                    let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                        this.persist(cx, move |s| {
                                            s.zip_backup.interval_hours = value
                                        });
                                    });
                                }
                            },
                            cx,
                        ))
                        .child(segmented(
                            "set-zip-retention",
                            vec![
                                (5u32, "5".into()),
                                (10u32, "10".into()),
                                (20u32, "20".into()),
                                (0u32, "Alle".into()),
                            ],
                            if [5, 10, 20, 0].contains(&zip_retention) {
                                zip_retention
                            } else {
                                10
                            },
                            {
                                let weak = weak.clone();
                                move |value: u32, _, cx: &mut App| {
                                    let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                        this.persist(cx, move |s| s.zip_backup.retention = value);
                                    });
                                }
                            },
                            cx,
                        )),
                    cx,
                ))
                .child(setting_row(
                    "Umfang",
                    None,
                    segmented(
                        "set-zip-scope",
                        vec![(true, "Addons + WTF".into()), (false, "Nur WTF".into())],
                        zip_include_addons,
                        {
                            let weak = weak.clone();
                            move |value: bool, _, cx: &mut App| {
                                let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                    this.persist(cx, move |s| {
                                        s.zip_backup.include_addons = value;
                                        s.zip_backup.include_wtf = true;
                                    });
                                });
                            }
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    "Git-Backups automatisch erstellen",
                    Some("Jede Sicherung ist ein Commit mit vollständiger Historie"),
                    toggle("set-git-enabled", git_enabled, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            if git_configured {
                                this.persist(cx, move |s| s.git_backup.enabled = !git_enabled);
                            }
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "Repository",
                    None,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().max_w(px(300.0)).child(text(
                            git_repo.unwrap_or_else(|| "Nicht festgelegt".to_string()),
                            TextRole::Mono,
                            cx,
                        )))
                        .child(
                            small_button("set-git-repo", "Wählen", ButtonKind::Outline, false, cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_directory(cx, DirectoryTarget::GitRepo);
                                })),
                        ),
                    cx,
                ))
                .child(setting_row(
                    "Addon-Dateien versionieren",
                    Some("Aus: nur die Addon-Liste – Addons lassen sich daraus neu installieren"),
                    toggle("set-git-include-files", git_include_files, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            this.persist(cx, move |s| {
                                s.git_backup.include_addon_files = !git_include_files
                            });
                        },
                    )),
                    cx,
                ))
                .child(setting_row(
                    "Nach jedem Backup pushen",
                    None,
                    toggle("set-git-auto-push", git_auto_push, cx).on_change(cx.listener(
                        move |this, _value: &bool, _, cx| {
                            if git_has_remote {
                                this.persist(cx, move |s| s.git_backup.auto_push = !git_auto_push);
                            }
                        },
                    )),
                    cx,
                )),
            cx,
        )
    }

    fn render_system_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings();
        let theme_mode = settings.theme_mode;
        let minimize_to_tray = settings.minimize_to_tray;
        let data_dir = crate::paths::data_dir();
        let data_dir_str = data_dir.to_string_lossy().into_owned();
        let tray_available = crate::tray::detect_tray_host();
        let weak = cx.entity().downgrade();

        card(
            div()
                .flex()
                .flex_col()
                .child(crate::design::section_header("System".into(), None, cx))
                .child(setting_row(
                    "Darstellung",
                    None,
                    segmented(
                        "set-theme",
                        vec![
                            (AppThemeMode::Light, "Hell".into()),
                            (AppThemeMode::Dark, "Dunkel".into()),
                            (AppThemeMode::System, "System".into()),
                        ],
                        theme_mode,
                        {
                            let weak = weak.clone();
                            move |value: AppThemeMode, _, cx: &mut App| {
                                let _ = weak.update(cx, |this: &mut SettingsPage, cx| {
                                    this.persist(cx, move |s| s.theme_mode = value);
                                });
                            }
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    "In die Symbolleiste minimieren",
                    Some(if tray_available {
                        "Schließen blendet das Fenster aus; Updates und Backups laufen weiter."
                    } else {
                        "Keine Symbolleiste gefunden. GNOME braucht die Erweiterung „AppIndicator and KStatusNotifierItem Support“."
                    }),
                    toggle("set-minimize-tray", minimize_to_tray && tray_available, cx)
                        .on_change(cx.listener(move |this, _value: &bool, _, cx| {
                            if tray_available {
                                this.persist(cx, move |s| s.minimize_to_tray = !minimize_to_tray);
                            }
                        })),
                    cx,
                ))
                .child(setting_row(
                    "Datenordner",
                    Some(&data_dir_str),
                    small_button("set-open-data", "Öffnen", ButtonKind::Outline, false, cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Err(e) = crate::platform::open_folder(&data_dir) {
                                this.services.record_error(format!("Ordner konnte nicht geöffnet werden: {e}"));
                            }
                            cx.notify();
                        }),
                    ),
                    cx,
                ))
                .child(setting_row(
                    "Einrichtung erneut starten",
                    Some("Installationen neu suchen und Quellen wählen"),
                    small_button("set-restart-onboarding", "Starten", ButtonKind::Outline, false, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.services.update_state(|state| {
                                state.go(crate::runtime::AppView::Onboarding);
                            });
                            cx.notify();
                        }),
                    ),
                    cx,
                )),
            cx,
        )
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-scroll")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(860.0))
                    .px(px(28.0))
                    .pt(px(24.0))
                    .pb(px(40.0))
                    .flex()
                    .flex_col()
                    .child(text("Einstellungen", TextRole::Title, cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_installations_card(cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_updates_card(cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_sources_card(cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_backup_card(cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_system_card(cx))
                    .child(div().h(px(20.0)))
                    .child(text(
                        format!("WoW Butler {} · Rust", env!("CARGO_PKG_VERSION")),
                        TextRole::Mono,
                        cx,
                    )),
            )
    }
}

// -- Helpers -----------------------------------------------------------------

fn setting_row(
    label: &'static str,
    hint: Option<&str>,
    trailing: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let tokens = current_design(cx).tokens;
    div()
        .flex()
        .items_center()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(tokens.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.fg)
                        .child(label),
                )
                .when_some(hint, |this, hint| {
                    this.child(text(hint, TextRole::Muted, cx))
                }),
        )
        .child(div().flex_none().child(trailing))
        .into_any_element()
}

/// Detect the installation method from the client path, matching Flutter's
/// `installVia` in `lib/ui/widgets/primitives.dart`.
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
        AddonSourceId::CurseForge => "Eigener API-Key von console.curseforge.com",
        AddonSourceId::Wago => "Wago-API-Key, für Abonnenten von Wago",
        AddonSourceId::WowUp => "GitHub-Addons aus dem WowUp Hub",
        AddonSourceId::TukUi => "ElvUI und Tukui direkt von tukui.org",
        AddonSourceId::WowInterface => "Addons von wowinterface.com über die Minion-API",
        AddonSourceId::GitHub => "Releases aus Repositories, Token hebt das Rate-Limit",
    }
}

fn source_help_url(id: AddonSourceId) -> Option<&'static str> {
    match id {
        AddonSourceId::CurseForge => Some("https://console.curseforge.com/"),
        AddonSourceId::Wago => Some("https://addons.wago.io/account/apikeys"),
        AddonSourceId::GitHub => Some("https://github.com/settings/personal-access-tokens/new"),
        _ => None,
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
