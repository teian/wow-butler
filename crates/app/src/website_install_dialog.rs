//! GPUI adapter for the headless `WebsiteInstallFlow`. Browser/download/install
//! work stays on Tokio; mismatch confirmation returns through the window handle.
//! The visible dialog is hosted by gpui-component's `Dialog` (focus trap,
//! backdrop occlusion, Escape policy); this entity keeps the flow state and
//! renders only the content.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui_kit::component::{Sizable as _, WindowExt as _, dialog::DialogId, spinner::Spinner};
use gpui_kit::*;
use wow_butler_core::models::{AddonRelease, ReleaseChannel, RemoteAddon};
use wow_butler_services::{AddonsController, WebsiteInstallFlow, WebsitePhase};
use wow_butler_sources::SourceRegistry;

use crate::activity::ActivityLog;
use crate::design::{
    ButtonKind, Icon, IconName, confirmation_dialog, current as current_design, small_button,
};
use crate::theme::Tokens;

#[derive(Clone)]
pub(crate) struct WebsiteInstallContext {
    pub controller: AddonsController,
    pub registry: SourceRegistry,
    pub remote: RemoteAddon,
    pub release: AddonRelease,
    pub channel: Option<ReleaseChannel>,
    pub downloads_directory: Option<PathBuf>,
    pub activity: ActivityLog,
}

#[derive(Clone, Copy, Debug)]
pub enum WebsiteDialogEvent {
    Closed,
}

type ConfirmSender = Arc<Mutex<Option<tokio::sync::oneshot::Sender<bool>>>>;

struct ConfirmRequest {
    message: String,
    respond: ConfirmSender,
}

fn send_confirmation(respond: &ConfirmSender, value: bool) {
    if let Some(sender) = respond.lock().unwrap().take() {
        let _ = sender.send(value);
    }
}

pub struct WebsiteInstallDialog {
    flow: WebsiteInstallFlow,
    remote: RemoteAddon,
    release: AddonRelease,
    close_emitted: bool,
}

impl EventEmitter<WebsiteDialogEvent> for WebsiteInstallDialog {}

impl WebsiteInstallDialog {
    pub fn new(
        window: AnyWindowHandle,
        context: WebsiteInstallContext,
        cx: &mut Context<Self>,
    ) -> Self {
        let WebsiteInstallContext {
            controller,
            registry,
            remote,
            release,
            channel,
            downloads_directory,
            activity,
        } = context;
        let (confirm_tx, mut confirm_rx) = tokio::sync::mpsc::unbounded_channel::<ConfirmRequest>();
        let (phase_tx, mut phase_rx) = tokio::sync::mpsc::unbounded_channel::<WebsitePhase>();
        let picker_title = format!("{}: heruntergeladene Datei wählen", remote.name);
        let flow = WebsiteInstallFlow::new(
            controller,
            registry,
            remote.clone(),
            release.clone(),
            channel,
            downloads_directory,
        )
        .with_opener(move |url| {
            if let Err(error) = crate::platform::open_url(&url) {
                activity.error(format!("Website konnte nicht geöffnet werden: {error}"));
            }
        })
        .with_file_picker(move |directory| {
            let title = picker_title.clone();
            async move { crate::platform::pick_zip_file_in(directory.as_deref(), &title).await }
        })
        .with_confirmer(move |message| {
            let confirm_tx = confirm_tx.clone();
            async move {
                let (response_tx, response_rx) = tokio::sync::oneshot::channel();
                let respond = Arc::new(Mutex::new(Some(response_tx)));
                if confirm_tx
                    .send(ConfirmRequest {
                        message,
                        respond: respond.clone(),
                    })
                    .is_err()
                {
                    return false;
                }
                response_rx.await.unwrap_or(false)
            }
        })
        .with_phase_hook(move |phase| {
            let _ = phase_tx.send(phase);
        });
        // Phase transitions arrive from the Tokio runtime (watcher installs)
        // or the UI thread (cancel); repaint on each so the hosted content
        // never relies on an unrelated frame to notice them.
        cx.spawn(async move |weak, cx| {
            while phase_rx.recv().await.is_some() {
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            while let Some(request) = confirm_rx.recv().await {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |dialog, cx| {
                        dialog.show_confirmation(request, window, cx);
                    });
                });
            }
        })
        .detach();
        Self {
            flow,
            remote,
            release,
            close_emitted: false,
        }
    }

    fn show_confirmation(&self, request: ConfirmRequest, window: &mut Window, cx: &mut App) {
        let ConfirmRequest { message, respond } = request;
        let on_ok = respond.clone();
        let on_cancel = respond.clone();
        window.open_alert_dialog(cx, move |_, _, cx| {
            confirmation_dialog(
                cx,
                "Andere Datei installieren?".into(),
                message.clone().into(),
                "Installieren".into(),
                false,
                {
                    let respond = on_ok.clone();
                    move |_, _, _| {
                        send_confirmation(&respond, true);
                        true
                    }
                },
                {
                    let respond = on_cancel.clone();
                    move |_, _, _| {
                        send_confirmation(&respond, false);
                        true
                    }
                },
            )
        });
    }

    fn title(&self) -> String {
        format!(
            "{} {} über {} laden",
            self.remote.name,
            self.release.version,
            self.remote.source.label()
        )
    }

    /// Open the gpui-component dialog host for this flow and return its id.
    /// The host owns the focus trap, backdrop occlusion and Escape policy;
    /// the entity keeps the flow state and renders the content. The host
    /// never closes itself: Root closes the dialog by id, so an alert
    /// stacked above it is never disturbed.
    pub(crate) fn open_host(entity: &Entity<Self>, window: &mut Window, cx: &mut App) -> DialogId {
        let title = entity.read(cx).title();
        let content = entity.clone();
        let cancel = entity.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let tokens = current_design(cx).tokens;
            dialog
                .title(title.clone())
                .w(px(540.0))
                .p(px(20.0))
                .bg(tokens.surface)
                .border_color(tokens.border)
                .centered()
                // Flutter parity (barrierDismissible: false): the backdrop
                // blocks the mouse but never dismisses the flow.
                .overlay_closable(false)
                .close_button(false)
                // Enter on the dialog shell must not close the host behind
                // the flow's back; only Root closes the dialog, by id.
                .on_ok(|_, _, _| false)
                // Escape is the keyboard equivalent of "Abbrechen": cancel
                // the flow, then let Root close this dialog by id. Returning
                // false keeps the host from closing whatever is on top.
                .on_cancel({
                    let cancel = cancel.clone();
                    move |_, _, cx| {
                        cancel.clone().update(cx, |dialog, cx| dialog.cancel(cx));
                        false
                    }
                })
                .child(content.clone())
        })
    }

    pub fn start(&self, cx: &mut Context<Self>) {
        let flow = self.flow.clone();
        crate::app::runtime().spawn(async move {
            flow.start();
        });
        cx.notify();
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

    fn pick_file(&self, cx: &mut Context<Self>) {
        let flow = self.flow.clone();
        self.spawn_task(cx, async move {
            flow.pick_file().await;
        });
    }

    fn open_download_page(&self, cx: &mut Context<Self>) {
        self.flow.open_download_page();
        cx.notify();
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        self.flow.cancel();
        if !self.close_emitted {
            self.close_emitted = true;
            cx.emit(WebsiteDialogEvent::Closed);
        }
    }

    fn render_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.flow.snapshot();
        if snapshot.phase == WebsitePhase::Closed {
            if !self.close_emitted {
                self.close_emitted = true;
                cx.emit(WebsiteDialogEvent::Closed);
            }
            return div().into_any_element();
        }
        let installing = snapshot.phase == WebsitePhase::Installing;
        let tokens = current_design(cx).tokens;
        let file_name = self.release.file_name.clone().unwrap_or_default();
        let directory = snapshot
            .watched_directory
            .as_ref()
            .map(|path| path.display().to_string());
        let page_url = self.flow.page_url();
        let reopen = small_button(
            "website-reopen",
            "Downloadseite erneut öffnen",
            ButtonKind::Outline,
            installing || page_url.is_none(),
            cx,
        )
        .icon(Icon::new(IconName::ExternalLink).with_size(px(14.0)))
        .on_click(cx.listener(|dialog, _, _, cx| dialog.open_download_page(cx)));
        let pick = small_button(
            "website-pick",
            "Datei auswählen …",
            ButtonKind::Outline,
            installing,
            cx,
        )
        .icon(Icon::new(IconName::Folder).with_size(px(14.0)))
        .tooltip("Falls der Browser woanders speichert")
        .on_click(cx.listener(|dialog, _, _, cx| dialog.pick_file(cx)));
        let cancel = small_button(
            "website-cancel",
            "Abbrechen",
            ButtonKind::Ghost,
            installing,
            cx,
        )
        .on_click(cx.listener(|dialog, _, _, cx| dialog.cancel(cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.muted)
                    .child("Der Autor erlaubt keine direkten Downloads über Drittanbieter-Programme. Die Downloadseite wurde im Browser geöffnet; der Download startet dort nach wenigen Sekunden. WoW Butler installiert die Datei dann und hält das Addon wie gewohnt aktuell."),
            )
            .child(step(
                1,
                "Im Browser herunterladen",
                div()
                    .flex()
                    .justify_start()
                    .child(reopen)
                    .into_any_element(),
                &tokens,
            ))
            .child(step(
                2,
                if installing {
                    "Wird installiert …"
                } else {
                    "Auf den Download warten"
                },
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        Spinner::new()
                            .with_size(px(14.0))
                            .color(tokens.muted.into()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_size(px(12.0))
                            .text_color(tokens.muted)
                            .child(waiting_text(
                                installing,
                                &file_name,
                                directory.as_deref(),
                            )),
                    )
                    .into_any_element(),
                &tokens,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .pt(px(6.0))
                    .child(pick)
                    .child(div().flex_1())
                    .child(cancel),
            )
            .into_any_element()
    }
}

impl Render for WebsiteInstallDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

fn step(number: u8, title: &str, body: AnyElement, tokens: &Tokens) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .pt(px(14.0))
        .child(
            div()
                .w(px(22.0))
                .h(px(22.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(tokens.strong)
                .bg(tokens.alt)
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(tokens.fg)
                .child(number.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg)
                        .child(title.to_string()),
                )
                .child(body),
        )
        .into_any_element()
}

fn waiting_text(installing: bool, file_name: &str, directory: Option<&str>) -> String {
    if installing {
        return "Die Datei wird entpackt und installiert.".to_string();
    }
    let Some(directory) = directory else {
        return "Kein Download-Ordner bekannt. Lege ihn in den Einstellungen fest oder wähle die Datei aus.".to_string();
    };
    let file = if file_name.is_empty() {
        "die ZIP-Datei".to_string()
    } else {
        format!("„{file_name}“")
    };
    format!("Sobald {file} in {directory} liegt, startet die Installation automatisch.")
}

#[cfg(test)]
mod tests {
    use super::{ConfirmSender, send_confirmation, waiting_text};
    use std::sync::{Arc, Mutex};

    #[test]
    fn waiting_text_covers_installing_missing_directory_and_file_names() {
        assert_eq!(
            waiting_text(true, "", None),
            "Die Datei wird entpackt und installiert."
        );
        assert_eq!(
            waiting_text(false, "", None),
            "Kein Download-Ordner bekannt. Lege ihn in den Einstellungen fest oder wähle die Datei aus."
        );
        assert_eq!(
            waiting_text(false, "", Some("/tmp")),
            "Sobald die ZIP-Datei in /tmp liegt, startet die Installation automatisch."
        );
        assert_eq!(
            waiting_text(false, "Details-1.0.zip", Some("/tmp")),
            "Sobald „Details-1.0.zip“ in /tmp liegt, startet die Installation automatisch."
        );
    }

    #[tokio::test]
    async fn confirmation_sender_responds_once() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let respond: ConfirmSender = Arc::new(Mutex::new(Some(tx)));
        send_confirmation(&respond, true);
        send_confirmation(&respond, false);
        assert!(rx.await.unwrap());
    }
}
