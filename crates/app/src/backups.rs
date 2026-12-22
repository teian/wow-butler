//! Backups page: ZIP archive card and Git history card for the selected
//! installation, ported from `lib/ui/pages/backups_page.dart`. Lists load on
//! Tokio and bridge back over channels; the controller's list versions
//! invalidate them after runs/restores/deletes.

use gpui_kit::component::{Sizable as _, WindowExt as _, dialog::DialogId};
use gpui_kit::*;
use wow_butler_core::format::{format_bytes, format_date_time};
use wow_butler_core::models::{InstalledAddon, WowInstallation};
use wow_butler_core::strings::ui::backups as strings;
use wow_butler_core::sync::BackupScope;
use wow_butler_services::{AddonsController, BackupController, GitCommit, ZipBackup};

use crate::design::{
    ButtonKind, Icon, IconName, TextRole, card, checkbox, confirmation_dialog,
    current as current_design, icon, icon_button, progress, small_button, text, with_tooltip,
};
use crate::theme::{FONT_MONO, Tokens};

#[derive(Clone)]
pub(crate) struct BackupsContext {
    pub installation: WowInstallation,
    pub backup: BackupController,
    pub addons: AddonsController,
    pub window_handle: AnyWindowHandle,
}

#[derive(Clone, Debug)]
pub enum BackupsEvent {
    OpenSettings,
}

#[derive(Clone, Debug)]
enum LoadState<T> {
    Loading,
    Ready(T),
    Error(String),
}

#[derive(Clone, Debug)]
enum PendingRestore {
    Zip(ZipBackup),
    Git(GitCommit),
}

struct ListsLoaded {
    generation: u64,
    zip: Result<Vec<ZipBackup>, String>,
    history: Result<Vec<GitCommit>, String>,
    git_version: Option<String>,
}

/// Managed manifest entries whose remote key is not currently installed.
pub fn missing_from_manifest(
    manifest: &[InstalledAddon],
    current: &[InstalledAddon],
) -> Vec<InstalledAddon> {
    manifest
        .iter()
        .filter(|entry| {
            entry.is_managed()
                && !current
                    .iter()
                    .any(|addon| addon.remote_key() == entry.remote_key())
        })
        .cloned()
        .collect()
}

pub fn zip_row_meta(backup: &ZipBackup) -> String {
    format!(
        "{} · {}",
        backup.file_name(),
        format_bytes(backup.size_bytes)
    )
}

pub fn commit_row_meta(commit: &GitCommit) -> String {
    format!(
        "{} · {}",
        format_date_time(Some(commit.date)),
        commit.short_hash()
    )
}

pub struct BackupsPage {
    installation: WowInstallation,
    backup: BackupController,
    addons: AddonsController,
    window_handle: AnyWindowHandle,
    zip_list: LoadState<Vec<ZipBackup>>,
    git_history: LoadState<Vec<GitCommit>>,
    git_version: LoadState<Option<String>>,
    seen_zip_version: u64,
    seen_git_version: u64,
    load_generation: u64,
    scope_dialog: Option<Entity<RestoreScopeDialog>>,
    pending_restore: Option<PendingRestore>,
    _scope_subscription: Option<Subscription>,
}

impl EventEmitter<BackupsEvent> for BackupsPage {}

impl BackupsPage {
    pub(crate) fn new(context: BackupsContext, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            installation: context.installation,
            backup: context.backup,
            addons: context.addons,
            window_handle: context.window_handle,
            zip_list: LoadState::Loading,
            git_history: LoadState::Loading,
            git_version: LoadState::Loading,
            seen_zip_version: 0,
            seen_git_version: 0,
            load_generation: 0,
            scope_dialog: None,
            pending_restore: None,
            _scope_subscription: None,
        };
        page.reload(cx);
        page
    }

    /// Installation switch: adopt the new context and reload both lists.
    pub(crate) fn set_context(&mut self, context: BackupsContext, cx: &mut Context<Self>) {
        if self.installation.id == context.installation.id {
            return;
        }
        self.installation = context.installation;
        self.backup = context.backup;
        self.addons = context.addons;
        self.window_handle = context.window_handle;
        self.scope_dialog = None;
        self.pending_restore = None;
        self._scope_subscription = None;
        self.reload(cx);
    }

    /// Reload both lists when the controller invalidated them (runs, restores,
    /// deletes bump the list versions).
    fn sync_versions(&mut self, cx: &mut Context<Self>) {
        if self.backup.zip_list_version() != self.seen_zip_version
            || self.backup.git_history_version() != self.seen_git_version
        {
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        self.seen_zip_version = self.backup.zip_list_version();
        self.seen_git_version = self.backup.git_history_version();
        self.zip_list = LoadState::Loading;
        self.git_history = LoadState::Loading;
        self.git_version = LoadState::Loading;
        let backup = self.backup.clone();
        let inst = self.installation.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ListsLoaded>();
        crate::app::runtime().spawn(async move {
            let zip = backup.zip_list(&inst).await;
            let history = backup.git_history(&inst).await;
            let git_version = backup.git_version().await;
            let _ = tx.send(ListsLoaded {
                generation,
                zip,
                history,
                git_version,
            });
        });
        cx.spawn(async move |weak, cx| {
            if let Some(loaded) = rx.recv().await {
                let _ = weak.update(cx, |page, cx| page.apply_loaded(loaded, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn apply_loaded(&mut self, loaded: ListsLoaded, cx: &mut Context<Self>) {
        if loaded.generation != self.load_generation {
            return;
        }
        self.zip_list = match loaded.zip {
            Ok(list) => LoadState::Ready(list),
            Err(error) => LoadState::Error(error),
        };
        self.git_history = match loaded.history {
            Ok(list) => LoadState::Ready(list),
            Err(error) => LoadState::Error(error),
        };
        self.git_version = LoadState::Ready(loaded.git_version);
        cx.notify();
    }

    fn run_zip(&self, cx: &mut Context<Self>) {
        let backup = self.backup.clone();
        let inst = self.installation.clone();
        crate::app::runtime().spawn(async move {
            backup.run_zip(Some(&[inst]), false).await;
        });
        cx.notify();
    }

    fn run_git(&self, cx: &mut Context<Self>) {
        let backup = self.backup.clone();
        let inst = self.installation.clone();
        crate::app::runtime().spawn(async move {
            backup.run_git(Some(&[inst]), false).await;
        });
        cx.notify();
    }

    fn push(&self, cx: &mut Context<Self>) {
        let backup = self.backup.clone();
        crate::app::runtime().spawn(async move {
            backup.push().await;
        });
        cx.notify();
    }

    fn delete_zip(&self, backup: ZipBackup, window: &mut Window, cx: &mut Context<Self>) {
        let controller = self.backup.clone();
        let file_name = backup.file_name();
        window.open_alert_dialog(cx, move |_, _, cx| {
            confirmation_dialog(
                cx,
                strings::DELETE_TITLE.into(),
                file_name.clone().into(),
                strings::DELETE.into(),
                true,
                {
                    let controller = controller.clone();
                    let backup = backup.clone();
                    move |_, _, _| {
                        let controller = controller.clone();
                        let backup = backup.clone();
                        crate::app::runtime().spawn(async move {
                            controller.delete_zip(&backup).await;
                        });
                        true
                    }
                },
                |_, _, _| true,
            )
        });
        cx.notify();
    }

    fn open_scope_dialog(
        &mut self,
        pending: PendingRestore,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dialog, _id) = RestoreScopeDialog::open(window, cx, title);
        self._scope_subscription = Some(cx.subscribe(&dialog, |page, _, event, cx| match event {
            RestoreScopeEvent::Cancel => {
                page.scope_dialog = None;
                page.pending_restore = None;
                page._scope_subscription = None;
                cx.notify();
            }
            RestoreScopeEvent::Confirm(scope) => {
                let pending = page.pending_restore.take();
                page.scope_dialog = None;
                page._scope_subscription = None;
                if let Some(pending) = pending {
                    page.run_restore(pending, *scope, cx);
                }
                cx.notify();
            }
        }));
        self.scope_dialog = Some(dialog);
        self.pending_restore = Some(pending);
        cx.notify();
    }

    fn run_restore(&self, pending: PendingRestore, scope: BackupScope, cx: &mut Context<Self>) {
        let backup = self.backup.clone();
        let inst = self.installation.clone();
        crate::app::runtime().spawn(async move {
            match pending {
                PendingRestore::Zip(backup_file) => {
                    backup.restore_zip(&inst, &backup_file, scope).await;
                }
                PendingRestore::Git(commit) => {
                    backup.restore_git(&inst, &commit, scope).await;
                }
            }
        });
        cx.notify();
    }

    /// "Fehlende Addons aus diesem Stand installieren": read the manifest at
    /// the commit, diff against the installed addons and confirm before
    /// installing the missing ones.
    fn install_missing_from(&self, commit: GitCommit, cx: &mut Context<Self>) {
        let backup = self.backup.clone();
        let inst = self.installation.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Option<Vec<InstalledAddon>>>();
        crate::app::runtime().spawn(async move {
            let manifest = backup.git_manifest_at(&inst, &commit.hash).await;
            let _ = tx.send(manifest);
        });
        cx.spawn(async move |weak, cx| {
            let Some(manifest) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |page, cx| page.confirm_install_missing(manifest, cx));
        })
        .detach();
    }

    fn confirm_install_missing(
        &mut self,
        manifest: Option<Vec<InstalledAddon>>,
        cx: &mut Context<Self>,
    ) {
        let Some(manifest) = manifest else {
            return;
        };
        let current = self.addons.state().addons;
        let missing = missing_from_manifest(&manifest, &current);
        let handle = self.window_handle;
        let addons = self.addons.clone();
        let _ = handle.update(cx, |_, window, cx| {
            if missing.is_empty() {
                window.open_alert_dialog(cx, move |_, _, cx| {
                    confirmation_dialog(
                        cx,
                        strings::NOTHING_TO_DO_TITLE.into(),
                        strings::NOTHING_TO_DO_MESSAGE.into(),
                        strings::OK.into(),
                        false,
                        |_, _, _| true,
                        |_, _, _| true,
                    )
                });
                return;
            }
            let title = strings::install_missing_title(missing.len());
            let names: Vec<String> = missing.iter().map(|addon| addon.name.clone()).collect();
            let message = strings::install_missing_message(&names);
            window.open_alert_dialog(cx, move |_, _, cx| {
                confirmation_dialog(
                    cx,
                    title.clone().into(),
                    message.clone().into(),
                    strings::INSTALL.into(),
                    false,
                    {
                        let addons = addons.clone();
                        let missing = missing.clone();
                        move |_, _, _| {
                            let addons = addons.clone();
                            let missing = missing.clone();
                            crate::app::runtime().spawn(async move {
                                addons.install_from_manifest(&missing).await;
                            });
                            true
                        }
                    },
                    |_, _, _| true,
                )
            });
        });
    }

    fn render_zip_card(&self, busy: bool, zip_running: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = current_design(cx).tokens;
        let root = self.backup.zip_root_path();
        let root_text = root.display().to_string();
        let create_label = if zip_running {
            strings::CREATING_BACKUP
        } else {
            strings::CREATE_BACKUP
        };
        let installation = self.installation.clone();
        let header = div()
            .flex()
            .items_start()
            .gap(px(12.0))
            .px(px(20.0))
            .py(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(text(strings::ZIP_CARD_TITLE, TextRole::CardTitle, cx))
                    .child(text(root_text.clone(), TextRole::Mono, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        small_button(
                            "backups-open-folder",
                            strings::OPEN_FOLDER,
                            ButtonKind::Outline,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, window, cx| {
                            if let Err(error) = crate::platform::open_folder(&root) {
                                window.push_notification(
                                    gpui_kit::component::notification::Notification::new()
                                        .message(format!("Ordner öffnen fehlgeschlagen: {error}")),
                                    cx,
                                );
                            }
                        })),
                    )
                    .child(
                        small_button(
                            "backups-create-zip",
                            create_label,
                            ButtonKind::Blue,
                            busy,
                            cx,
                        )
                        .on_click(cx.listener(move |page, _, _, cx| page.run_zip(cx))),
                    ),
            );
        let body = match &self.zip_list {
            LoadState::Loading => list_loading(cx),
            LoadState::Error(error) => list_empty(error.clone(), &tokens),
            LoadState::Ready(items) if items.is_empty() => {
                list_empty(strings::NO_ZIP_BACKUPS.to_string(), &tokens)
            }
            LoadState::Ready(items) => {
                let mut list = div().flex().flex_col();
                for backup in items.iter().take(50) {
                    let created = format_date_time(Some(backup.created_at));
                    let restore_backup = backup.clone();
                    let delete_backup = backup.clone();
                    let restore_title = created.clone();
                    let actions = div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            small_button(
                                format!("backups-restore-zip-{}", backup.file_name()),
                                strings::RESTORE,
                                ButtonKind::Outline,
                                busy,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |page, _, window, cx| {
                                    let title = strings::restore_zip_title(&restore_title);
                                    page.open_scope_dialog(
                                        PendingRestore::Zip(restore_backup.clone()),
                                        title,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            with_tooltip(
                                icon_button(
                                    format!("backups-delete-zip-{}", backup.file_name()),
                                    IconName::Trash,
                                    strings::DELETE,
                                    false,
                                    cx,
                                ),
                                strings::DELETE,
                            )
                            .on_click(cx.listener(
                                move |page, _, window, cx| {
                                    page.delete_zip(delete_backup.clone(), window, cx);
                                },
                            )),
                        );
                    list = list.child(list_row(
                        IconName::Archive,
                        created,
                        zip_row_meta(backup),
                        actions.into_any_element(),
                        &tokens,
                    ));
                }
                list.into_any_element()
            }
        };
        let _ = installation;
        card(div().flex().flex_col().child(header).child(body), cx)
    }

    fn render_git_card(&self, busy: bool, git_running: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = current_design(cx).tokens;
        let settings = self.backup.settings();
        let config = settings.git_backup.clone();
        let git_version = match &self.git_version {
            LoadState::Ready(version) => version.clone(),
            _ => None,
        };
        // git missing entirely.
        if matches!(&self.git_version, LoadState::Ready(None)) {
            return card(
                div()
                    .flex()
                    .flex_col()
                    .child(card_header(strings::GIT_CARD_TITLE, None, None, cx))
                    .child(list_empty(strings::GIT_MISSING.to_string(), &tokens)),
                cx,
            );
        }
        // Repository not configured yet.
        if !config.is_configured() {
            return card(
                div()
                    .flex()
                    .flex_col()
                    .child(card_header(
                        strings::GIT_CARD_TITLE,
                        Some(strings::GIT_UNCONFIGURED.to_string()),
                        Some(
                            small_button(
                                "backups-git-setup",
                                strings::GIT_SETUP_CTA,
                                ButtonKind::Blue,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(|page, _, _, cx| {
                                cx.emit(BackupsEvent::OpenSettings);
                                let _ = page;
                            }))
                            .into_any_element(),
                        ),
                        cx,
                    ))
                    .into_any_element(),
                cx,
            );
        }
        let repo_path = config.repo_path.clone().unwrap_or_default();
        let has_remote = config
            .remote_url
            .as_deref()
            .map(|url| !url.trim().is_empty())
            .unwrap_or(false);
        let remote = has_remote.then(|| {
            (
                config.remote_url.clone().unwrap_or_default(),
                config.branch.clone(),
            )
        });
        let subtitle = strings::git_subtitle(
            &repo_path,
            remote
                .as_ref()
                .map(|(url, branch)| (url.as_str(), branch.as_str())),
            git_version.as_deref(),
        );
        let mut actions = div().flex().items_center().gap(px(8.0));
        if has_remote {
            actions = actions.child(
                small_button(
                    "backups-git-push",
                    strings::PUSH,
                    ButtonKind::Outline,
                    busy,
                    cx,
                )
                .icon(Icon::new(IconName::CloudUpload).with_size(px(14.0)))
                .on_click(cx.listener(|page, _, _, cx| page.push(cx))),
            );
        }
        let commit_label = if git_running {
            strings::COMMITTING
        } else {
            strings::CREATE_COMMIT
        };
        actions = actions.child(
            small_button(
                "backups-create-commit",
                commit_label,
                ButtonKind::Blue,
                busy,
                cx,
            )
            .on_click(cx.listener(|page, _, _, cx| page.run_git(cx))),
        );
        let header = card_header(
            strings::GIT_CARD_TITLE,
            Some(subtitle),
            Some(actions.into_any_element()),
            cx,
        );
        let body = match &self.git_history {
            LoadState::Loading => list_loading(cx),
            LoadState::Error(error) => list_empty(error.clone(), &tokens),
            LoadState::Ready(commits) if commits.is_empty() => {
                list_empty(strings::NO_COMMITS.to_string(), &tokens)
            }
            LoadState::Ready(commits) => {
                let mut list = div().flex().flex_col();
                for commit in commits.iter().take(50) {
                    let date = format_date_time(Some(commit.date));
                    let restore_commit = commit.clone();
                    let missing_commit = commit.clone();
                    let actions = div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            with_tooltip(
                                icon_button(
                                    format!("backups-missing-{}", commit.short_hash()),
                                    IconName::ListPlus,
                                    strings::INSTALL_MISSING_TOOLTIP,
                                    false,
                                    cx,
                                ),
                                strings::INSTALL_MISSING_TOOLTIP,
                            )
                            .on_click(cx.listener(
                                move |page, _, _, cx| {
                                    page.install_missing_from(missing_commit.clone(), cx);
                                },
                            )),
                        )
                        .child(
                            small_button(
                                format!("backups-restore-git-{}", commit.short_hash()),
                                strings::RESTORE,
                                ButtonKind::Outline,
                                busy,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |page, _, window, cx| {
                                    let title = strings::restore_git_title(
                                        &date,
                                        &restore_commit.short_hash(),
                                    );
                                    page.open_scope_dialog(
                                        PendingRestore::Git(restore_commit.clone()),
                                        title,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        );
                    list = list.child(list_row(
                        IconName::GitCommitHorizontal,
                        commit.message.clone(),
                        commit_row_meta(commit),
                        actions.into_any_element(),
                        &tokens,
                    ));
                }
                list.into_any_element()
            }
        };
        card(div().flex().flex_col().child(header).child(body), cx)
    }
}

impl Render for BackupsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_versions(cx);
        let state = self.backup.state();
        let busy = state.busy();
        let subtitle = strings::page_subtitle(&self.installation.label);
        div()
            .id("backups-scroll")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(960.0))
                    .px(px(28.0))
                    .pt(px(24.0))
                    .pb(px(40.0))
                    .flex()
                    .flex_col()
                    .child(text(strings::TITLE, TextRole::Title, cx))
                    .child(div().h(px(4.0)))
                    .child(text(subtitle, TextRole::Muted, cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_zip_card(busy, state.zip_running, cx))
                    .child(div().h(px(20.0)))
                    .child(self.render_git_card(busy, state.git_running, cx)),
            )
    }
}

/// Card header row: title + optional subtitle on the left, actions right.
fn card_header(
    title: &'static str,
    subtitle: Option<String>,
    actions: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let mut left = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(text(title, TextRole::CardTitle, cx));
    if let Some(subtitle) = subtitle {
        left = left.child(text(subtitle, TextRole::Mono, cx));
    }
    let mut row = div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .px(px(20.0))
        .py(px(16.0))
        .child(left);
    if let Some(actions) = actions {
        row = row.child(actions);
    }
    row.into_any_element()
}

/// One archive/commit row: icon, title, mono meta line, trailing actions.
fn list_row(
    icon_name: IconName,
    title: String,
    meta: String,
    actions: AnyElement,
    tokens: &Tokens,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(20.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(tokens.border)
        .child(icon(icon_name, tokens.muted.into()).with_size(px(16.0)))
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
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(title),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.muted)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(meta),
                ),
        )
        .child(actions)
        .into_any_element()
}

fn list_empty(message: String, tokens: &Tokens) -> AnyElement {
    div()
        .px(px(20.0))
        .py(px(20.0))
        .border_t_1()
        .border_color(tokens.border)
        .child(
            div()
                .text_size(px(13.0))
                .text_color(tokens.muted)
                .whitespace_normal()
                .child(message),
        )
        .into_any_element()
}

fn list_loading(cx: &App) -> AnyElement {
    let tokens = current_design(cx).tokens;
    div()
        .px(px(20.0))
        .py(px(20.0))
        .border_t_1()
        .border_color(tokens.border)
        .child(progress("backups-loading", None, cx))
        .into_any_element()
}

#[derive(Clone, Debug)]
pub enum RestoreScopeEvent {
    Cancel,
    Confirm(BackupScope),
}

/// Restore scope dialog (Addons/WTF checkboxes) hosted by the gpui-component
/// dialog so it gets the focus trap and Escape policy like other modals.
pub struct RestoreScopeDialog {
    addons: bool,
    wtf: bool,
    dialog_id: Option<DialogId>,
    close_emitted: bool,
}

impl EventEmitter<RestoreScopeEvent> for RestoreScopeDialog {}

impl RestoreScopeDialog {
    fn open(window: &mut Window, cx: &mut App, title: String) -> (Entity<Self>, DialogId) {
        let entity = cx.new(|_| Self {
            addons: true,
            wtf: true,
            dialog_id: None,
            close_emitted: false,
        });
        let content = entity.clone();
        let cancel = entity.clone();
        let host_title = title.clone();
        let id = window.open_dialog(cx, move |dialog, _, _cx| {
            dialog
                .title(host_title.clone())
                .w(px(460.0))
                .centered()
                .overlay_closable(false)
                .close_button(false)
                // Enter on the shell must not confirm behind the dialog's back.
                .on_ok(|_, _, _| false)
                .on_cancel({
                    let cancel = cancel.clone();
                    move |_, _, cx| {
                        cancel
                            .clone()
                            .update(cx, |dialog, cx| dialog.emit_close(cx));
                        // The host closes itself (it is the topmost dialog).
                        true
                    }
                })
                .child(content.clone())
        });
        entity
            .clone()
            .update(cx, |dialog, _| dialog.dialog_id = Some(id));
        (entity, id)
    }

    fn emit_close(&mut self, cx: &mut Context<Self>) {
        if !self.close_emitted {
            self.close_emitted = true;
            cx.emit(RestoreScopeEvent::Cancel);
        }
    }

    fn toggle_addons(&mut self, cx: &mut Context<Self>) {
        self.addons = !self.addons;
        cx.notify();
    }

    fn toggle_wtf(&mut self, cx: &mut Context<Self>) {
        self.wtf = !self.wtf;
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.addons && !self.wtf {
            return;
        }
        if !self.close_emitted {
            self.close_emitted = true;
            cx.emit(RestoreScopeEvent::Confirm(BackupScope {
                addons: self.addons,
                wtf: self.wtf,
            }));
        }
        if let Some(id) = self.dialog_id {
            window.close_dialog_by_id(id, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emit_close(cx);
        if let Some(id) = self.dialog_id {
            window.close_dialog_by_id(id, cx);
        }
    }
}

impl Render for RestoreScopeDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = current_design(cx).tokens;
        let scope_option = |label: &'static str,
                            hint: &'static str,
                            checked: bool,
                            toggle: fn(&mut Self, &mut Context<Self>)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(8.0))
                .child(
                    checkbox(format!("scope-{label}"), checked)
                        .on_change(cx.listener(move |dialog, _, _, cx| toggle(dialog, cx))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.fg)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(tokens.muted)
                                .child(hint),
                        ),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            // The host dialog already renders `self.title` as its header.
            .child(scope_option(
                strings::SCOPE_ADDONS_LABEL,
                strings::SCOPE_ADDONS_HINT,
                self.addons,
                Self::toggle_addons,
            ))
            .child(scope_option(
                strings::SCOPE_WTF_LABEL,
                strings::SCOPE_WTF_HINT,
                self.wtf,
                Self::toggle_wtf,
            ))
            .child(div().h(px(8.0)))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(tokens.muted)
                    .whitespace_normal()
                    .child(strings::SCOPE_WARNING),
            )
            .child(div().h(px(16.0)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        small_button(
                            "scope-cancel",
                            strings::CANCEL,
                            ButtonKind::Ghost,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|dialog, _, window, cx| {
                            dialog.cancel(window, cx);
                        })),
                    )
                    .child(
                        small_button(
                            "scope-confirm",
                            strings::RESTORE,
                            ButtonKind::Blue,
                            !self.addons && !self.wtf,
                            cx,
                        )
                        .on_click(cx.listener(|dialog, _, window, cx| {
                            dialog.confirm(window, cx);
                        })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{commit_row_meta, missing_from_manifest, zip_row_meta};
    use wow_butler_core::models::{AddonSourceId, InstalledAddon};
    use wow_butler_services::{GitCommit, ZipBackup};

    fn addon(
        name: &str,
        source: Option<AddonSourceId>,
        external_id: Option<&str>,
    ) -> InstalledAddon {
        InstalledAddon {
            name: name.to_string(),
            source,
            external_id: external_id.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn missing_from_manifest_filters_unmanaged_and_installed() {
        let current = vec![addon("A", Some(AddonSourceId::CurseForge), Some("a"))];
        let manifest = vec![
            addon("A", Some(AddonSourceId::CurseForge), Some("a")),
            addon("B", Some(AddonSourceId::CurseForge), Some("b")),
            addon("Local", None, None),
        ];
        let missing = missing_from_manifest(&manifest, &current);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].name, "B");
    }

    #[test]
    fn row_meta_formats_name_size_and_hash() {
        let backup = ZipBackup {
            path: std::path::PathBuf::from("/tmp/backups/2026-12-22_10-00-00.zip"),
            created_at: chrono::NaiveDate::from_ymd_opt(2026, 12, 22)
                .unwrap()
                .and_hms_opt(10, 0, 0)
                .unwrap(),
            size_bytes: 2048,
        };
        assert_eq!(zip_row_meta(&backup), "2026-12-22_10-00-00.zip · 2.0 KB");
        let commit = GitCommit {
            hash: "abcdef0123456789".to_string(),
            date: backup.created_at,
            message: "Backup".to_string(),
        };
        assert!(commit_row_meta(&commit).ends_with("· abcdef01"));
    }
}
