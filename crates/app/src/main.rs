//! `wow_butler` binary entry point.
//!
//! Only this crate depends on GPUI/gpui-kit. `gpui-kit` is the umbrella crate
//! that re-exports the matching `gpui` at its root, so `use gpui_kit::*` is the
//! GPUI API. The `extern crate ... as gpui` alias lets GPUI's derive macros
//! (which spell paths as `gpui::...`) resolve through the facade.

extern crate gpui_kit as gpui;

use gpui_kit::{component::label::Label, *};

struct Hello;

impl Render for Hello {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .items_center()
            .justify_center()
            .child(Label::new("WoW Butler"))
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(1260.), px(800.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Hello),
            )
            .detach_and_log_err(cx);
        });
}
