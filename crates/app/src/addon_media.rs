//! Screenshot, description and compatibility widgets shared by addon detail
//! pages. Network images use the same partial-download-safe cache as addon
//! thumbnails; no partial file is ever decoded or exposed as a cached image.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wow_butler_core::models::{AddonDetails, GameFlavor, WowInstallation};
use wow_butler_sources::ApiClient;

use crate::design::{Icon, IconName, card, current as current_design, progress};
use crate::my_addons::load_thumbnail;
use crate::theme::{Accents, FONT_MONO, Tokens, fl};

#[derive(Clone, Debug)]
pub enum GalleryEvent {
    OpenLightbox(usize),
}

#[derive(Clone, Debug)]
pub enum LightboxEvent {
    Close(usize),
}

pub fn wrapped_index(index: isize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        index.rem_euclid(len as isize) as usize
    }
}

pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(1.0, 6.0)
    } else {
        1.0
    }
}

pub fn toggled_zoom(zoom: f32) -> f32 {
    if (zoom - 1.0).abs() < 0.01 { 2.5 } else { 1.0 }
}

fn lightbox_fit(zoom: f32) -> ScreenshotFit {
    if (zoom - 1.0).abs() < 0.001 {
        ScreenshotFit::ScaleDown
    } else {
        ScreenshotFit::Contain
    }
}

fn scroll_zoom_factor(delta: ScrollDelta) -> f32 {
    // GPUI reports positive Y for wheel-up and negative Y for wheel-down.
    let factor = match delta {
        ScrollDelta::Pixels(point) => 1.0 + f32::from(point.y) / 1200.0,
        ScrollDelta::Lines(point) => 1.0 + point.y * 0.1,
    };
    factor.clamp(0.5, 2.0)
}

fn pan_limit(viewport: f32, zoom: f32) -> f32 {
    (viewport * (zoom - 1.0) / 2.0).max(0.0)
}

fn clamp_pan_value(pan: f32, viewport: f32, zoom: f32) -> f32 {
    let limit = pan_limit(viewport, zoom);
    pan.clamp(-limit, limit)
}

fn zoom_offset(viewport: f32, scaled: f32, pan: f32) -> f32 {
    (viewport - scaled) / 2.0 + pan
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScreenshotFit {
    Cover,
    ScaleDown,
    Contain,
}

impl ScreenshotFit {
    fn object_fit(self) -> ObjectFit {
        match self {
            Self::Cover => ObjectFit::Cover,
            Self::ScaleDown => ObjectFit::ScaleDown,
            Self::Contain => ObjectFit::Contain,
        }
    }
}

/// One decoded network image. The fallback label remains visible while the
/// request is in flight and when decoding fails, matching Flutter's _Shot.
pub struct Screenshot {
    label: String,
    image: Option<Arc<Image>>,
    fit: ScreenshotFit,
}

impl Screenshot {
    fn new(
        url: String,
        label: String,
        fit: ScreenshotFit,
        api: ApiClient,
        cache_dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self {
            label,
            image: None,
            fit,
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

    fn set_fit(&mut self, fit: ScreenshotFit, cx: &mut Context<Self>) {
        if self.fit != fit {
            self.fit = fit;
            cx.notify();
        }
    }
}

impl Render for Screenshot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = current_design(cx).tokens;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(if let Some(image) = &self.image {
                img(ImageSource::Image(image.clone()))
                    .size_full()
                    .object_fit(self.fit.object_fit())
                    .into_any_element()
            } else {
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(if self.fit == ScreenshotFit::Cover {
                        11.0
                    } else {
                        12.0
                    }))
                    .text_color(tokens.muted)
                    .child(self.label.clone())
                    .into_any_element()
            })
    }
}

/// Sixteen-by-nine screenshot gallery with wrapping arrows, a counter and a
/// thumbnail strip. Lightbox presentation is owned by the parent detail page
/// so it can cover the entire content area rather than only this widget.
pub struct ScreenshotGallery {
    urls: Vec<String>,
    source_label: String,
    index: usize,
    api: ApiClient,
    cache_dir: PathBuf,
}

impl EventEmitter<GalleryEvent> for ScreenshotGallery {}

impl ScreenshotGallery {
    pub fn new(
        urls: Vec<String>,
        source_label: String,
        api: ApiClient,
        cache_dir: PathBuf,
    ) -> Self {
        Self {
            urls,
            source_label,
            index: 0,
            api,
            cache_dir,
        }
    }

    pub fn set_index(&mut self, index: usize, cx: &mut Context<Self>) {
        self.index = wrapped_index(index as isize, self.urls.len());
        cx.notify();
    }

    pub(crate) fn lightbox_model(&self) -> (Vec<String>, String) {
        (self.urls.clone(), self.source_label.clone())
    }

    fn go(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.index = wrapped_index(self.index as isize + delta, self.urls.len());
        cx.notify();
    }

    fn shot(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        index: usize,
        cover: bool,
    ) -> Entity<Screenshot> {
        let url = self.urls[index].clone();
        let label = if cover {
            format!("{:02}", index + 1)
        } else {
            format!("Screenshot {} von {}", index + 1, self.source_label)
        };
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        window.use_keyed_state(
            format!("addon-screenshot-{cover}-{index}-{url}"),
            cx,
            |_, cx| {
                Screenshot::new(
                    url,
                    label,
                    if cover {
                        ScreenshotFit::Cover
                    } else {
                        ScreenshotFit::ScaleDown
                    },
                    api,
                    cache_dir,
                    cx,
                )
            },
        )
    }

    fn arrow(
        &self,
        id: &'static str,
        icon: IconName,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .w(px(36.0))
            .h(px(36.0))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(fl(0x990F172A))
            .text_color(fl(0xFFFFFFFF))
            .hover(|style| style.bg(fl(0xCC0F172A)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.go(delta, cx);
            }))
            .child(Icon::new(icon).with_size(px(18.0)))
            .into_any_element()
    }
}

impl Render for ScreenshotGallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = current_design(cx).tokens;
        let accents = Accents::new();
        let len = self.urls.len();
        if len == 0 {
            return div().into_any_element();
        }
        self.index = wrapped_index(self.index as isize, len);
        let index = self.index;
        let main = self.shot(window, cx, index, false);
        let mut content = div().flex().flex_col().w_full().gap(px(10.0)).child(
            div()
                .id("screenshot-main")
                .relative()
                .w_full()
                .max_h(px(420.0))
                .aspect_ratio(16.0 / 9.0)
                .overflow_hidden()
                .rounded(px(8.0))
                .border_1()
                .border_color(tokens.border)
                .bg(tokens.alt)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.emit(GalleryEvent::OpenLightbox(this.index));
                }))
                .child(main)
                .when(len > 1, |this| {
                    this.child(
                        div()
                            .absolute()
                            .left(px(12.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .flex()
                            .items_center()
                            .child(self.arrow(
                                "screenshot-previous",
                                IconName::ChevronLeft,
                                -1,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(12.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .flex()
                            .items_center()
                            .child(self.arrow("screenshot-next", IconName::ChevronRight, 1, cx)),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .right(px(12.0))
                        .bottom(px(12.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(fl(0x990F172A))
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(fl(0xFFFFFFFF))
                        .child(format!("{} / {len}", index + 1)),
                ),
        );
        if len > 1 {
            let mut strip = div().flex().w_full().gap(px(8.0));
            for i in 0..len {
                let shot = self.shot(window, cx, i, true);
                strip = strip.child(
                    div()
                        .id(format!("screenshot-thumb-{i}"))
                        .flex_1()
                        .max_w(px(160.0))
                        .aspect_ratio(16.0 / 9.0)
                        .overflow_hidden()
                        .rounded(px(6.0))
                        .border_2()
                        .border_color(if i == index {
                            accents.orange
                        } else {
                            tokens.border
                        })
                        .bg(tokens.alt)
                        .opacity(if i == index { 1.0 } else { 0.65 })
                        .hover(|style| style.opacity(1.0))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_index(i, cx)))
                        .child(shot),
                );
            }
            content = content.child(strip);
        }
        content.into_any_element()
    }
}

/// Full-content screenshot viewer. Scroll/pinch zooms from 100% to 600%,
/// double-click toggles 250%, dragging pans while zoomed, and arrow keys browse.
pub struct ScreenshotLightbox {
    urls: Vec<String>,
    source_label: String,
    index: usize,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    viewport_width: f32,
    viewport_height: f32,
    drag_origin: Option<(f32, f32, f32, f32)>,
    api: ApiClient,
    cache_dir: PathBuf,
    focus_handle: FocusHandle,
}

impl EventEmitter<LightboxEvent> for ScreenshotLightbox {}

impl ScreenshotLightbox {
    pub fn new(
        urls: Vec<String>,
        source_label: String,
        index: usize,
        api: ApiClient,
        cache_dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let index = wrapped_index(index as isize, urls.len());
        Self {
            urls,
            source_label,
            index,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            drag_origin: None,
            api,
            cache_dir,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn go(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.index = wrapped_index(self.index as isize + delta, self.urls.len());
        self.reset_transform();
        cx.notify();
    }

    fn reset_transform(&mut self) {
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.drag_origin = None;
    }

    fn clamp_pan(&mut self) {
        self.pan_x = clamp_pan_value(self.pan_x, self.viewport_width, self.zoom);
        self.pan_y = clamp_pan_value(self.pan_y, self.viewport_height, self.zoom);
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = clamp_zoom(zoom);
        if self.zoom == 1.0 {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
        }
        self.clamp_pan();
        cx.notify();
    }

    fn close(&self, cx: &mut Context<Self>) {
        cx.emit(LightboxEvent::Close(self.index));
    }

    fn shot(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Screenshot> {
        let url = self.urls[self.index].clone();
        let label = "Screenshot konnte nicht geladen werden".to_string();
        let api = self.api.clone();
        let cache_dir = self.cache_dir.clone();
        let fit = lightbox_fit(self.zoom);
        let shot = window.use_keyed_state(format!("lightbox-{url}"), cx, |_, cx| {
            Screenshot::new(url, label, fit, api, cache_dir, cx)
        });
        shot.update(cx, |this, cx| this.set_fit(fit, cx));
        shot
    }

    fn arrow(
        &self,
        id: &'static str,
        icon: IconName,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .w(px(44.0))
            .h(px(44.0))
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(fl(0xB30F172A))
            .text_color(fl(0xFFFFFFFF))
            .hover(|style| style.bg(fl(0xE60F172A)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.go(delta, cx);
            }))
            .child(Icon::new(icon).with_size(px(22.0)))
            .into_any_element()
    }
}

impl Render for ScreenshotLightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let len = self.urls.len();
        if len == 0 {
            return div().into_any_element();
        }
        self.index = wrapped_index(self.index as isize, len);
        self.viewport_width = (f32::from(window.viewport_size().width) - 96.0).max(1.0);
        self.viewport_height = (f32::from(window.viewport_size().height) - 96.0).max(1.0);
        self.clamp_pan();
        let shot = self.shot(window, cx);
        let zoom = self.zoom;
        let image_width = self.viewport_width * zoom;
        let image_height = self.viewport_height * zoom;
        let offset_x = zoom_offset(self.viewport_width, image_width, self.pan_x);
        let offset_y = zoom_offset(self.viewport_height, image_height, self.pan_y);
        div()
            .id("screenshot-lightbox")
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(fl(0xF20B1120))
            .text_color(fl(0xFFFFFFFF))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "left" if len > 1 => {
                        this.go(-1, cx);
                        cx.stop_propagation();
                    }
                    "right" if len > 1 => {
                        this.go(1, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.close(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                this.set_zoom(this.zoom * scroll_zoom_factor(event.delta), cx);
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                cx.stop_propagation();
                this.set_zoom(this.zoom * (1.0 + event.delta), cx);
            }))
            .child(
                div()
                    .id("lightbox-image-viewport")
                    .absolute()
                    .inset_0()
                    .m(px(48.0))
                    .overflow_hidden()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if event.click_count == 2 {
                                let zoom = toggled_zoom(this.zoom);
                                this.set_zoom(zoom, cx);
                            } else if this.zoom > 1.0 {
                                this.drag_origin = Some((
                                    f32::from(event.position.x),
                                    f32::from(event.position.y),
                                    this.pan_x,
                                    this.pan_y,
                                ));
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag_origin = None;
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if let Some((start_x, start_y, pan_x, pan_y)) = this.drag_origin {
                            if event.dragging() {
                                this.pan_x = pan_x + f32::from(event.position.x) - start_x;
                                this.pan_y = pan_y + f32::from(event.position.y) - start_y;
                                this.clamp_pan();
                                cx.notify();
                            } else {
                                this.drag_origin = None;
                            }
                        }
                    }))
                    .child(
                        div()
                            .id("lightbox-image")
                            .absolute()
                            .left(px(offset_x))
                            .top(px(offset_y))
                            .w(px(image_width))
                            .h(px(image_height))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(shot),
                    ),
            )
            .when(len > 1, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(20.0))
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .flex()
                        .items_center()
                        .child(self.arrow("lightbox-previous", IconName::ChevronLeft, -1, cx)),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(20.0))
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .flex()
                        .items_center()
                        .child(self.arrow("lightbox-next", IconName::ChevronRight, 1, cx)),
                )
            })
            .child(
                div()
                    .id("lightbox-close")
                    .absolute()
                    .right(px(16.0))
                    .top(px(16.0))
                    .w(px(36.0))
                    .h(px(36.0))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(fl(0xB30F172A))
                    .hover(|style| style.bg(fl(0xE60F172A)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close(cx);
                    }))
                    .child(Icon::new(IconName::X).with_size(px(18.0))),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(fl(0xBF0F172A))
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .child(format!(
                                "{} / {len} · {} · Scrollen zum Zoomen, Doppelklick für 250 %",
                                self.index + 1,
                                self.source_label
                            )),
                    ),
            )
            .into_any_element()
    }
}

pub fn screenshot_placeholder(loading: bool, cx: &App) -> AnyElement {
    let tokens = current_design(cx).tokens;
    div()
        .w_full()
        .max_h(px(420.0))
        .aspect_ratio(16.0 / 9.0)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(tokens.border)
        .bg(tokens.alt)
        .when(loading, |this| {
            this.child(progress("screenshot-loading", None, cx))
        })
        .into_any_element()
}

pub fn no_screenshots(source_label: &str, cx: &App) -> AnyElement {
    let tokens = current_design(cx).tokens;
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(20.0))
        .py(px(16.0))
        .rounded(px(8.0))
        .border_1()
        .border_dashed()
        .border_color(tokens.strong)
        .child(
            Icon::new(IconName::Image)
                .with_size(px(18.0))
                .text_color(tokens.muted),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(13.0))
                .text_color(tokens.muted)
                .child(format!(
                    "Für dieses Addon stellt {source_label} keine Screenshots bereit."
                )),
        )
        .into_any_element()
}

/// Description paragraphs and feature list. The installed summary is the
/// fallback (and the task's "notes" content); Flutter has no separate notes
/// model or section, so this module deliberately does not invent one.
pub fn description_body(
    details: Option<&AddonDetails>,
    loading: bool,
    fallback_summary: Option<&str>,
    cx: &App,
) -> AnyElement {
    let tokens = current_design(cx).tokens;
    let accents = Accents::new();
    let empty = Vec::new();
    let paragraphs = details
        .map(|details| &details.paragraphs)
        .filter(|paragraphs| !paragraphs.is_empty())
        .unwrap_or(&empty);
    let fallback = fallback_summary.filter(|summary| !summary.trim().is_empty());
    let mut body = div().flex().flex_col().w_full().gap(px(16.0));
    if loading && paragraphs.is_empty() && fallback.is_none() {
        body = body.child(progress("description-loading", None, cx));
    } else if paragraphs.is_empty() && fallback.is_none() {
        body = body.child(
            div()
                .text_size(px(14.0))
                .text_color(tokens.muted)
                .child("Keine Beschreibung vorhanden."),
        );
    } else if paragraphs.is_empty() {
        body = body.child(description_paragraph(fallback.unwrap_or_default(), &tokens));
    } else {
        for paragraph in paragraphs {
            body = body.child(description_paragraph(paragraph, &tokens));
        }
    }
    if let Some(features) = details
        .map(|details| &details.features)
        .filter(|f| !f.is_empty())
    {
        for feature in features {
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        Icon::new(IconName::CircleCheck)
                            .with_size(px(15.0))
                            .text_color(accents.green),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.0))
                            .line_height(relative(1.55))
                            .text_color(tokens.fg2)
                            .child(feature.clone()),
                    ),
            );
        }
    }
    body.into_any_element()
}

fn description_paragraph(text: &str, tokens: &Tokens) -> AnyElement {
    div()
        .w_full()
        .whitespace_normal()
        .text_size(px(14.0))
        .line_height(relative(1.65))
        .text_color(tokens.fg2)
        .child(text.to_string())
        .into_any_element()
}

pub fn compatibility_clients(
    installations: &[WowInstallation],
    current_flavor: GameFlavor,
    flavors: Option<&[GameFlavor]>,
) -> Vec<(WowInstallation, bool)> {
    compatibility_clients_with_support(installations, current_flavor, flavors, true)
}

pub fn compatibility_clients_with_support(
    installations: &[WowInstallation],
    current_flavor: GameFlavor,
    flavors: Option<&[GameFlavor]>,
    current_supported: bool,
) -> Vec<(WowInstallation, bool)> {
    let mut seen = HashSet::new();
    let mut clients: Vec<(WowInstallation, bool)> = installations
        .iter()
        .filter(|installation| {
            seen.insert(format!(
                "{}|{}",
                installation.label,
                installation.flavor.name()
            ))
        })
        .map(|installation| {
            let supported = flavors.map_or(
                installation.flavor == current_flavor && current_supported,
                |flavors| flavors.contains(&installation.flavor),
            );
            (installation.clone(), supported)
        })
        .collect();
    clients.sort_by_key(|(_, supported)| if *supported { 0 } else { 1 });
    clients
}

pub fn compatibility_card(
    installations: &[WowInstallation],
    current_flavor: GameFlavor,
    flavors: Option<&[GameFlavor]>,
    cx: &App,
) -> AnyElement {
    compatibility_card_with_support(installations, current_flavor, flavors, true, cx)
}

pub fn compatibility_card_with_support(
    installations: &[WowInstallation],
    current_flavor: GameFlavor,
    flavors: Option<&[GameFlavor]>,
    current_supported: bool,
    cx: &App,
) -> AnyElement {
    let tokens = current_design(cx).tokens;
    let accents = Accents::new();
    let clients = compatibility_clients_with_support(
        installations,
        current_flavor,
        flavors,
        current_supported,
    );
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for (installation, supported) in clients {
        chips = chips.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(tokens.border)
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(if supported {
                    accents.green
                } else {
                    tokens.strong
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if supported { tokens.fg } else { tokens.muted })
                        .child(installation.label),
                ),
        );
    }
    card(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(18.0))
            .py(px(14.0))
            .child(caps("KOMPATIBEL MIT", &tokens))
            .child(chips),
        cx,
    )
}

pub fn caps(label: &'static str, tokens: &Tokens) -> AnyElement {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::BOLD)
        .text_color(tokens.muted)
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    use super::{
        ScreenshotFit, clamp_pan_value, clamp_zoom, compatibility_clients,
        compatibility_clients_with_support, lightbox_fit, pan_limit, scroll_zoom_factor,
        toggled_zoom, wrapped_index, zoom_offset,
    };
    use crate::my_addons::load_thumbnail;
    use gpui_kit::{ImageFormat, ScrollDelta, point, px};
    use wow_butler_core::models::{GameFlavor, WowClientType, WowInstallation};
    use wow_butler_sources::ApiClient;

    fn installation(label: &str, flavor: GameFlavor) -> WowInstallation {
        WowInstallation {
            id: label.to_string(),
            label: label.to_string(),
            client_path: "/example.invalid".to_string(),
            client_type: WowClientType::Retail,
            flavor,
            game_version: None,
        }
    }

    #[test]
    fn gallery_indices_wrap_in_both_directions() {
        assert_eq!(wrapped_index(-1, 3), 2);
        assert_eq!(wrapped_index(3, 3), 0);
        assert_eq!(wrapped_index(4, 3), 1);
        assert_eq!(wrapped_index(2, 0), 0);
    }

    #[test]
    fn lightbox_zoom_is_finite_and_bounded() {
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
        assert_eq!(clamp_zoom(0.0), 1.0);
        assert_eq!(clamp_zoom(9.0), 6.0);
        assert_eq!(toggled_zoom(1.0), 2.5);
        assert_eq!(toggled_zoom(2.5), 1.0);
    }

    #[test]
    fn lightbox_fit_only_switches_to_contain_when_zoomed() {
        assert_eq!(lightbox_fit(1.0), ScreenshotFit::ScaleDown);
        assert_eq!(lightbox_fit(1.0001), ScreenshotFit::ScaleDown);
        assert_eq!(lightbox_fit(1.01), ScreenshotFit::Contain);
        assert_eq!(lightbox_fit(2.5), ScreenshotFit::Contain);
    }

    #[test]
    fn scroll_zoom_has_consistent_direction_step_and_clamping() {
        let up = ScrollDelta::Pixels(point(px(0.0), px(120.0)));
        let down = ScrollDelta::Lines(point(0.0, -1.0));
        assert!((scroll_zoom_factor(up) - 1.1).abs() < 0.0001);
        assert!((scroll_zoom_factor(down) - 0.9).abs() < 0.0001);
        let huge_up = ScrollDelta::Pixels(point(px(0.0), px(100_000.0)));
        let huge_down = ScrollDelta::Pixels(point(px(0.0), px(-100_000.0)));
        assert_eq!(scroll_zoom_factor(huge_up), 2.0);
        assert_eq!(scroll_zoom_factor(huge_down), 0.5);
    }

    #[test]
    fn zoom_is_centered_and_pan_is_bounded() {
        assert_eq!(pan_limit(800.0, 1.0), 0.0);
        assert_eq!(pan_limit(800.0, 2.5), 600.0);
        assert_eq!(clamp_pan_value(1000.0, 800.0, 2.5), 600.0);
        assert_eq!(clamp_pan_value(-1000.0, 800.0, 2.5), -600.0);
        let offset = zoom_offset(800.0, 2000.0, 0.0);
        assert_eq!(offset, -600.0);
        assert_eq!(offset + 2000.0 / 2.0, 400.0);
        assert_eq!(zoom_offset(800.0, 800.0, 0.0), 0.0);
    }

    #[test]
    fn compatibility_dedupes_clients_and_sorts_supported_first() {
        let installations = vec![
            installation("Classic", GameFlavor::Vanilla),
            installation("Retail", GameFlavor::Retail),
            installation("Retail", GameFlavor::Retail),
        ];
        let clients = compatibility_clients(
            &installations,
            GameFlavor::Retail,
            Some(&[GameFlavor::Retail]),
        );
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0].0.label, "Retail");
        assert!(clients[0].1);
        assert_eq!(clients[1].0.label, "Classic");
        assert!(!clients[1].1);
        let unknown = compatibility_clients(&installations, GameFlavor::Retail, None);
        assert!(unknown[0].1);
        assert!(!unknown[1].1);
        let unsupported =
            compatibility_clients_with_support(&installations, GameFlavor::Retail, None, false);
        assert!(!unsupported[0].1);
        assert!(!unsupported[1].1);
    }

    #[tokio::test]
    async fn screenshot_cache_hit_needs_no_network() {
        let temp = tempfile::tempdir().unwrap();
        let thumbnails = temp.path().join("thumbnails");
        std::fs::create_dir_all(&thumbnails).unwrap();
        let url = "https://example.invalid/screenshot.png";
        let mut hasher = DefaultHasher::new();
        url.hash(&mut hasher);
        let path = thumbnails.join(format!("{:x}.img", hasher.finish()));
        let bytes = b"\x89PNG\r\n\x1a\nfixture".to_vec();
        std::fs::write(&path, &bytes).unwrap();

        let loaded = load_thumbnail(url, &ApiClient::new(), temp.path())
            .await
            .expect("cached screenshot");
        assert!(matches!(loaded.0, ImageFormat::Png));
        assert_eq!(loaded.1, bytes);
    }
}
