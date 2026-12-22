//! Shared WoW Butler design system for the GPUI desktop UI.
//!
//! The Flutter tokens remain the behavioral and visual oracle. [`apply_theme`]
//! maps them onto gpui-kit's global component theme and also installs a small
//! application global for tokens that gpui-kit has no equivalent field for
//! (for example `alt`, `chip`, and the dark sidebar colors). Pages should use
//! the primitives in this module instead of inventing one-off colors or sizes.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    self, Disableable as _, Sizable as _,
    button::{ButtonCustomVariant, ButtonVariant},
    theme::{Theme as ComponentTheme, ThemeMode as ComponentThemeMode},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{Accents, FONT_MONO, FONT_SANS, ThemeMode, Tokens, fl};

pub use gpui_kit::assets::IconName;
pub use gpui_kit::component::{
    Icon,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    dialog::{AlertDialog, Dialog},
    input::{Input, InputState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    popover::Popover,
    progress::Progress,
    switch::Switch,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
};

/// Spacing scale in logical pixels, matching the compact Flutter layout.
pub mod spacing {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const SECTION: f32 = 32.0;
}

/// Corner radii in logical pixels.
pub mod radii {
    pub const BADGE: f32 = 4.0;
    pub const CONTROL: f32 = 6.0;
    pub const CARD: f32 = 8.0;
    pub const LARGE: f32 = 12.0;
}

/// Type scale in logical pixels. Family names live in `theme.rs`.
pub mod type_scale {
    pub const CAPS: f32 = 10.0;
    pub const BADGE: f32 = 10.0;
    pub const MONO: f32 = 11.0;
    pub const SMALL: f32 = 12.0;
    pub const BODY: f32 = 13.0;
    pub const NOTICE: f32 = 12.5;
    pub const CARD_TITLE: f32 = 16.0;
    pub const DIALOG_TITLE: f32 = 18.0;
    pub const TITLE: f32 = 24.0;
}

pub const TITLE_BAR_HEIGHT: f32 = 40.0;
pub const STATUS_BAR_HEIGHT: f32 = 28.0;
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(400);

/// Complete application palette at one resolved brightness.
///
/// This complements, rather than replaces, gpui-kit's [`ComponentTheme`]. It
/// preserves Flutter-only roles such as `alt`, `chip`, `sel`, and `track` for
/// application-owned primitives.
#[derive(Clone, Copy, Debug)]
pub struct DesignTheme {
    pub tokens: Tokens,
    pub accents: Accents,
    pub mode: ThemeMode,
    pub dark: bool,
}

impl DesignTheme {
    pub fn resolve(mode: ThemeMode, system_dark: bool) -> Self {
        let dark = match mode {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };
        Self {
            tokens: Tokens::for_mode(mode, system_dark),
            accents: Accents::new(),
            mode,
            dark,
        }
    }
}

impl Global for DesignTheme {}

/// Return the installed palette, with a light-system fallback for isolated
/// component tests that have not run application initialization.
pub fn current(cx: &App) -> DesignTheme {
    cx.try_global::<DesignTheme>()
        .copied()
        .unwrap_or_else(|| DesignTheme::resolve(ThemeMode::System, false))
}

/// Apply the slate palette and Noto typography to every gpui-kit component.
///
/// Changing `ThemeMode` loads gpui-kit's registered theme, so mode selection
/// and custom colors deliberately happen in two separate updates. This function
/// is called on initialization and theme changes, never from `Render::render`.
pub fn apply_theme(cx: &mut App, mode: ThemeMode, system_dark: bool) {
    let design = DesignTheme::resolve(mode, system_dark);
    let component_mode = if design.dark {
        ComponentThemeMode::Dark
    } else {
        ComponentThemeMode::Light
    };

    ComponentTheme::update(cx, |theme| theme.mode = component_mode);
    cx.set_global(design);
    ComponentTheme::update(cx, |theme| apply_palette(theme, design));
    component::tooltip::TooltipDefaults::new()
        .with_show_delay(TOOLTIP_DELAY)
        .install(cx);
}

fn apply_palette(theme: &mut ComponentTheme, design: DesignTheme) {
    let t = design.tokens;
    let a = design.accents;
    let white: Hsla = fl(0xFFFFFFFF).into();
    let purple: Hsla = fl(0xFF8B5CF6).into();
    let teal: Hsla = fl(0xFF0D9488).into();
    let lime: Hsla = fl(0xFF65A30D).into();

    theme.font_family = FONT_SANS.into();
    theme.mono_font_family = FONT_MONO.into();
    theme.font_size = px(type_scale::BODY);
    theme.mono_font_size = px(type_scale::MONO);
    theme.radius = px(radii::CONTROL);
    theme.radius_lg = px(radii::CARD);
    theme.window_radius = px(0.0);
    theme.shadow = true;
    theme.transparent = transparent_white();

    // Generic semantic colors. `popover` is gpui-kit's surface role.
    theme.background = t.app.into();
    theme.foreground = t.fg.into();
    theme.border = t.border.into();
    theme.input = t.strong.into();
    theme.ring = a.blue.into();
    theme.caret = a.blue.into();
    theme.selection = Hsla::from(a.blue).opacity(0.25);
    theme.accent = t.alt.into();
    theme.accent_foreground = t.fg.into();
    theme.popover = t.surface.into();
    theme.popover_foreground = t.fg.into();
    theme.muted = t.alt.into();
    theme.muted_foreground = t.muted.into();
    theme.secondary = t.alt.into();
    theme.secondary_foreground = t.fg2.into();
    theme.secondary_hover = t.hover.into();
    theme.secondary_active = t.strong.into();

    // Fixed accents and semantic component colors.
    theme.primary = a.blue.into();
    theme.primary_hover = a.blue_hover.into();
    theme.primary_active = a.blue_hover.into();
    theme.primary_foreground = white;
    theme.danger = a.red.into();
    theme.danger_hover = a.red.into();
    theme.danger_active = a.red.into();
    theme.danger_foreground = white;
    theme.warning = a.amber.into();
    theme.warning_hover = a.amber.into();
    theme.warning_active = a.amber.into();
    theme.warning_foreground = white;
    theme.success = a.green.into();
    theme.success_hover = a.green.into();
    theme.success_active = a.green.into();
    theme.success_foreground = white;
    theme.info = a.blue.into();
    theme.info_hover = a.blue_hover.into();
    theme.info_active = a.blue_hover.into();
    theme.info_foreground = white;

    // Buttons (the shared `button` primitive adds Flutter's orange variant).
    theme.button = t.surface.into();
    theme.button_hover = t.alt.into();
    theme.button_active = t.strong.into();
    theme.button_foreground = t.fg.into();
    theme.button_primary = a.blue.into();
    theme.button_primary_hover = a.blue_hover.into();
    theme.button_primary_active = a.blue_hover.into();
    theme.button_primary_foreground = white;
    theme.button_secondary = t.surface.into();
    theme.button_secondary_hover = t.alt.into();
    theme.button_secondary_active = t.strong.into();
    theme.button_secondary_foreground = t.fg.into();
    theme.button_danger = a.red.into();
    theme.button_danger_hover = a.red.into();
    theme.button_danger_active = a.red.into();
    theme.button_danger_foreground = white;
    theme.button_warning = a.amber.into();
    theme.button_warning_hover = a.amber.into();
    theme.button_warning_active = a.amber.into();
    theme.button_warning_foreground = white;
    theme.button_success = a.green.into();
    theme.button_success_hover = a.green.into();
    theme.button_success_active = a.green.into();
    theme.button_success_foreground = white;
    theme.button_info = a.blue.into();
    theme.button_info_hover = a.blue_hover.into();
    theme.button_info_active = a.blue_hover.into();
    theme.button_info_foreground = white;

    // Lists, tables, tabs, sidebar, and window chrome.
    theme.colors.list = t.surface.into();
    theme.colors.list_active = t.sel.into();
    theme.colors.list_active_border = t.sel_fg.into();
    theme.colors.list_even = t.app.into();
    theme.colors.list_head = t.alt.into();
    theme.colors.list_hover = t.hover.into();
    theme.colors.list_highlight_foreground = a.blue_light.into();
    theme.table = t.surface.into();
    theme.table_active = t.sel.into();
    theme.table_active_border = t.sel_fg.into();
    theme.table_even = t.app.into();
    theme.table_head = t.alt.into();
    theme.table_head_foreground = t.muted.into();
    theme.table_foot = t.alt.into();
    theme.table_foot_foreground = t.fg2.into();
    theme.table_hover = t.hover.into();
    theme.table_row_border = t.border.into();
    theme.tab = t.alt.into();
    theme.tab_active = t.surface.into();
    theme.tab_active_foreground = t.fg.into();
    theme.tab_bar = t.alt.into();
    theme.tab_bar_segmented = t.alt.into();
    theme.tab_foreground = t.muted.into();
    theme.sidebar = t.side.into();
    theme.sidebar_accent = a.side_hover.into();
    theme.sidebar_accent_foreground = a.side_text.into();
    theme.sidebar_border = t.line.into();
    theme.sidebar_foreground = a.side_text.into();
    theme.sidebar_primary = a.blue.into();
    theme.sidebar_primary_foreground = white;
    theme.title_bar = t.side.into();
    theme.title_bar_border = t.line.into();
    theme.status_bar = t.surface.into();
    theme.status_bar_border = t.border.into();
    theme.window_border = t.border.into();

    // Inputs, selection, progress, menus, dialogs, and misc controls.
    theme.switch = t.strong.into();
    theme.switch_thumb = white;
    theme.progress_bar = a.blue.into();
    theme.scrollbar = t.track.into();
    theme.scrollbar_thumb = t.strong.into();
    theme.scrollbar_thumb_hover = t.muted.into();
    theme.slider_bar = t.track.into();
    theme.slider_thumb = a.blue.into();
    theme.skeleton = t.alt.into();
    theme.group_box = t.surface.into();
    theme.group_box_foreground = t.fg.into();
    theme.accordion = t.surface.into();
    theme.description_list_label = t.alt.into();
    theme.description_list_label_foreground = t.fg2.into();
    theme.drag_border = a.blue.into();
    theme.drop_target = t.sel.into();
    theme.link = a.blue.into();
    theme.link_hover = a.blue_hover.into();
    theme.link_active = a.blue_hover.into();
    theme.overlay = fl(0x8A000000).into();
    theme.notification.placement = Anchor::BottomCenter;
    theme.notification.width = px(480.0);
    theme.notification.max_items = 1;
    theme.notification.margins.bottom = px(STATUS_BAR_HEIGHT + 16.0);
    theme.notification.margins.left = px(16.0);
    theme.notification.margins.right = px(16.0);

    // Base palette entries are also used by source badges and charts.
    theme.red = a.red.into();
    theme.red_light = a.red.into();
    theme.green = a.green.into();
    theme.green_light = a.green.into();
    theme.blue = a.blue.into();
    theme.blue_light = a.blue_light.into();
    theme.yellow = a.amber.into();
    theme.yellow_light = a.amber.into();
    theme.magenta = purple;
    theme.magenta_light = purple;
    theme.cyan = teal;
    theme.cyan_light = teal;
    theme.chart_1 = a.blue.into();
    theme.chart_2 = a.orange.into();
    theme.chart_3 = a.green.into();
    theme.chart_4 = purple;
    theme.chart_5 = lime;
    theme.chart_grid = t.border.into();
}

/// Embedded fonts, application logos, and the offline gpui-kit icon catalog.
pub mod assets {
    use std::borrow::Cow;

    use super::*;

    pub const FONT_SANS_REGULAR: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");
    pub const FONT_SANS_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Medium.ttf");
    pub const FONT_SANS_SEMIBOLD: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSans-SemiBold.ttf");
    pub const FONT_SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf");
    pub const FONT_SANS_EXTRA_BOLD: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSans-ExtraBold.ttf");
    pub const FONT_MONO_REGULAR: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf");
    pub const FONT_MONO_MEDIUM: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSansMono-Medium.ttf");
    pub const FONT_MONO_SEMIBOLD: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSansMono-SemiBold.ttf");

    pub const ICON_DARK_32: &[u8] = include_bytes!("../../../assets/icon/wow-butler-32.png");
    pub const ICON_DARK_64: &[u8] = include_bytes!("../../../assets/icon/wow-butler-64.png");
    pub const ICON_DARK_128: &[u8] = include_bytes!("../../../assets/icon/wow-butler-128.png");
    pub const ICON_DARK_256: &[u8] = include_bytes!("../../../assets/icon/wow-butler-256.png");
    pub const ICON_LIGHT_32: &[u8] = include_bytes!("../../../assets/icon/wow-butler-light-32.png");
    pub const ICON_LIGHT_64: &[u8] = include_bytes!("../../../assets/icon/wow-butler-light-64.png");
    pub const ICON_LIGHT_128: &[u8] =
        include_bytes!("../../../assets/icon/wow-butler-light-128.png");
    pub const ICON_LIGHT_256: &[u8] =
        include_bytes!("../../../assets/icon/wow-butler-light-256.png");

    /// Decode the 64px title-bar logo. Larger embedded variants remain
    /// available for onboarding, about dialogs, and platform integration.
    pub fn logo(dark_background: bool) -> Arc<Image> {
        let bytes = if dark_background {
            ICON_DARK_64
        } else {
            ICON_LIGHT_64
        };
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    }

    /// Register every font weight declared by the Flutter `pubspec.yaml`.
    pub fn load_fonts(cx: &mut App) {
        let fonts: Vec<Cow<'static, [u8]>> = vec![
            Cow::Borrowed(FONT_SANS_REGULAR),
            Cow::Borrowed(FONT_SANS_MEDIUM),
            Cow::Borrowed(FONT_SANS_SEMIBOLD),
            Cow::Borrowed(FONT_SANS_BOLD),
            Cow::Borrowed(FONT_SANS_EXTRA_BOLD),
            Cow::Borrowed(FONT_MONO_REGULAR),
            Cow::Borrowed(FONT_MONO_MEDIUM),
            Cow::Borrowed(FONT_MONO_SEMIBOLD),
        ];
        if let Err(error) = cx.text_system().add_fonts(fonts) {
            eprintln!("failed to load bundled fonts: {error}");
        }
    }
}

/// Construct an offline SVG icon from the embedded gpui-kit catalog.
pub fn icon(name: IconName, color: Hsla) -> Icon {
    Icon::new(name).text_color(color)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Blue,
    Outline,
    OutlineBlue,
    Danger,
    Ghost,
}

fn custom_button_variant(
    cx: &App,
    color: Hsla,
    foreground: Hsla,
    hover: Hsla,
    hover_foreground: Hsla,
    active: Hsla,
) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(color)
        .foreground(foreground)
        .hover(hover)
        .hover_foreground(hover_foreground)
        .active(active)
}

/// Shared button styling. Callers chain `on_click`, `loading`, `icon`, and
/// `tooltip` from gpui-kit as needed. Pass `disabled` here rather than chaining
/// it so the disabled colors match Flutter as well.
///
/// Hover colors belong to the variant, not to `InteractiveElement::hover`:
/// gpui-kit installs its own hover style while rendering a Button and debug-
/// asserts if an application installed a second one first.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
    cx: &App,
) -> Button {
    button_sized(id, label, kind, disabled, false, cx)
}

/// Compact 12px-label variant used by notices, table rows, and batch bars.
pub fn small_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
    cx: &App,
) -> Button {
    button_sized(id, label, kind, disabled, true, cx)
}

fn button_sized(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
    small: bool,
    cx: &App,
) -> Button {
    let design = current(cx);
    let t = design.tokens;
    let a = design.accents;
    let white: Hsla = fl(0xFFFFFFFF).into();
    let transparent = transparent_white();
    let label = label.into();
    let font_size = if small {
        type_scale::SMALL
    } else {
        type_scale::BODY
    };
    let base = Button::new(id)
        .accessibility_label(label.clone())
        .child(
            div()
                .text_size(px(font_size))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.2))
                .child(label),
        )
        .rounded(px(radii::CONTROL))
        .when(small, |this| this.compact().h(px(28.0)).px(px(12.0)))
        .when(!small, |this| this.px(px(16.0)));

    if disabled {
        return match kind {
            ButtonKind::Primary | ButtonKind::Blue => base
                .primary()
                .bg(a.disabled)
                .text_color(white)
                .disabled(true),
            ButtonKind::Outline => base
                .primary()
                .border_1()
                .border_color(t.strong)
                .bg(t.surface)
                .text_color(t.fg)
                .opacity(0.55)
                .disabled(true),
            ButtonKind::OutlineBlue => base
                .primary()
                .border_1()
                .border_color(a.blue)
                .bg(transparent)
                .text_color(a.blue)
                .opacity(0.55)
                .disabled(true),
            ButtonKind::Danger => base
                .primary()
                .border_1()
                .border_color(t.strong)
                .bg(t.surface)
                .text_color(a.red)
                .opacity(0.55)
                .disabled(true),
            ButtonKind::Ghost => base
                .ghost()
                .bg(transparent)
                .text_color(t.muted)
                .opacity(0.55)
                .disabled(true),
        };
    }

    match kind {
        ButtonKind::Primary => base
            .custom(custom_button_variant(
                cx,
                a.orange.into(),
                white,
                a.orange_hover.into(),
                white,
                a.orange_hover.into(),
            ))
            .bg(a.orange)
            .text_color(white),
        ButtonKind::Blue => base.primary(),
        ButtonKind::Outline => base
            .custom(custom_button_variant(
                cx,
                t.strong.into(),
                t.fg.into(),
                t.alt.into(),
                t.fg.into(),
                t.alt.into(),
            ))
            .border_1()
            .border_color(t.strong)
            .bg(t.surface)
            .text_color(t.fg),
        ButtonKind::OutlineBlue => base
            .custom(custom_button_variant(
                cx,
                a.blue.into(),
                a.blue.into(),
                a.blue.into(),
                white,
                a.blue.into(),
            ))
            .border_1()
            .border_color(a.blue)
            .bg(transparent)
            .text_color(a.blue)
            .active(|style| style.text_color(white)),
        ButtonKind::Danger => base
            .custom(custom_button_variant(
                cx,
                t.strong.into(),
                a.red.into(),
                Hsla::from(a.red).opacity(0.08),
                a.red.into(),
                Hsla::from(a.red).opacity(0.08),
            ))
            .border_1()
            .border_color(t.strong)
            .bg(t.surface)
            .text_color(a.red),
        ButtonKind::Ghost => base
            .custom(custom_button_variant(
                cx,
                transparent,
                t.muted.into(),
                t.alt.into(),
                t.fg.into(),
                t.alt.into(),
            ))
            .bg(transparent)
            .text_color(t.muted)
            .active(|style| style.text_color(t.fg)),
    }
}

/// Square, chrome-less icon button with an accessible name. Pass `disabled`
/// here so its faded color is preserved by gpui-kit's disabled style layer.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    accessibility_label: impl Into<SharedString>,
    disabled: bool,
    cx: &App,
) -> Button {
    let design = current(cx);
    let base = Button::new(id)
        .icon(Icon::new(name).with_size(px(15.0)))
        .accessibility_label(accessibility_label)
        .ghost()
        .compact()
        .rounded(px(radii::CONTROL))
        .w(px(28.0))
        .h(px(28.0));
    if disabled {
        base.text_color(design.accents.disabled)
            .opacity(0.55)
            .disabled(true)
    } else {
        base.text_color(design.tokens.muted)
    }
}

/// Create controlled single-line input state. The owner reads `value()` and
/// subscribes to `InputEvent::Change` for edits.
pub fn input_state(
    window: &mut Window,
    cx: &mut App,
    value: SharedString,
    placeholder: SharedString,
    masked: bool,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(value)
            .placeholder(placeholder)
            .masked(masked)
    })
}

/// Shared text input styling.
pub fn input(state: &Entity<InputState>, cx: &App) -> Input {
    let design = current(cx);
    Input::new(state)
        .appearance(true)
        .bg(design.tokens.surface)
        .border_color(design.tokens.strong)
        .text_color(design.tokens.fg)
        .rounded(px(radii::CONTROL))
        .text_size(px(type_scale::BODY))
        .font_family(FONT_SANS)
}

pub fn search_input(state: &Entity<InputState>, cx: &App) -> Input {
    let design = current(cx);
    input(state, cx)
        .prefix(icon(IconName::Search, design.tokens.muted.into()).size_4())
        .cleanable(true)
}

pub fn mono_input(state: &Entity<InputState>, cx: &App) -> Input {
    input(state, cx)
        .font_family(FONT_MONO)
        .text_size(px(type_scale::SMALL))
}

pub fn masked_input(state: &Entity<InputState>, cx: &App) -> Input {
    input(state, cx).mask_toggle()
}

/// 34×20-like switch (gpui-kit medium is 36×20), with Flutter's blue checked
/// color and slate unchecked track from the mapped theme.
pub fn toggle(id: impl Into<ElementId>, checked: bool, cx: &App) -> Switch {
    Switch::new(id)
        .checked(checked)
        .color(current(cx).accents.blue)
}

pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Checkbox {
    Checkbox::new(id).checked(checked)
}

/// Pill segmented control. `options` must be stable for the lifetime of the
/// callback; the selected value is controlled by the caller.
pub fn segmented<T>(
    id: impl Into<ElementId>,
    options: Vec<(T, SharedString)>,
    selected: T,
    on_change: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> TabBar
where
    T: Copy + PartialEq + 'static,
{
    let design = current(cx);
    let selected_index = options.iter().position(|(value, _)| *value == selected);
    TabBar::new(id)
        .segmented()
        .when_some(selected_index, |this, index| this.selected_index(index))
        .bg(design.tokens.alt)
        .border_1()
        .border_color(design.tokens.border)
        .rounded(px(radii::CONTROL))
        .children(
            options
                .iter()
                .map(|(_, label)| Tab::new().label(label.clone())),
        )
        .on_click(move |index, window, cx| {
            if let Some((value, _)) = options.get(*index) {
                on_change(*value, window, cx);
            }
        })
}

/// Surface card with the Flutter border, radius, clipping, and 1px/3px shadow.
pub fn card(child: impl IntoElement, cx: &App) -> AnyElement {
    let tokens = current(cx).tokens;
    div()
        .flex()
        .flex_col()
        .w_full()
        .overflow_hidden()
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.border)
        .rounded(px(radii::CARD))
        .shadow(vec![BoxShadow {
            color: tokens.shadow.into(),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(3.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(child)
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Title,
    CardTitle,
    Body,
    Muted,
    Mono,
    Caps,
}

/// Shared text roles from `WText` in the Flutter design.
pub fn text(label: impl Into<SharedString>, role: TextRole, cx: &App) -> AnyElement {
    let tokens = current(cx).tokens;
    let base = div().font_family(FONT_SANS).child(label.into());
    match role {
        TextRole::Title => base
            .text_size(px(type_scale::TITLE))
            .font_weight(FontWeight::BOLD)
            .line_height(relative(1.25))
            .text_color(tokens.fg),
        TextRole::CardTitle => base
            .text_size(px(type_scale::CARD_TITLE))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tokens.fg),
        TextRole::Body => base
            .text_size(px(type_scale::BODY))
            .line_height(relative(1.4))
            .text_color(tokens.fg),
        TextRole::Muted => base
            .text_size(px(type_scale::SMALL))
            .line_height(relative(1.4))
            .text_color(tokens.muted),
        TextRole::Mono => base
            .font_family(FONT_MONO)
            .text_size(px(type_scale::MONO))
            .line_height(relative(1.4))
            .text_color(tokens.muted),
        TextRole::Caps => base
            .text_size(px(type_scale::CAPS))
            .font_weight(FontWeight::BOLD)
            .text_color(tokens.muted),
    }
    .into_any_element()
}

/// Card header with the standard 20×16 padding.
pub fn section_header(title: SharedString, subtitle: Option<SharedString>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::XXS))
        .px(px(spacing::XL))
        .py(px(spacing::LG))
        .child(text(title, TextRole::CardTitle, cx))
        .when_some(subtitle, |this, subtitle| {
            this.child(text(subtitle, TextRole::Muted, cx))
        })
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Blue,
    Orange,
    Green,
    Red,
    Amber,
}

fn badge_colors(tone: BadgeTone, design: DesignTheme) -> (Hsla, Hsla) {
    let t = design.tokens;
    let a = design.accents;
    match tone {
        BadgeTone::Neutral => (t.muted.into(), t.chip.into()),
        BadgeTone::Blue => (a.blue_light.into(), Hsla::from(a.blue_light).opacity(0.14)),
        BadgeTone::Orange => (a.orange.into(), Hsla::from(a.orange).opacity(0.12)),
        BadgeTone::Green => (a.green.into(), Hsla::from(a.green).opacity(0.14)),
        BadgeTone::Red => (a.red.into(), Hsla::from(a.red).opacity(0.14)),
        BadgeTone::Amber => (a.amber.into(), Hsla::from(a.amber).opacity(0.14)),
    }
}

/// Small rounded label with caller-supplied colors (used for source badges).
pub fn badge_with_colors(
    label: impl Into<SharedString>,
    foreground: Hsla,
    background: Hsla,
) -> AnyElement {
    div()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(radii::BADGE))
        .bg(background)
        .text_color(foreground)
        .text_size(px(type_scale::BADGE))
        .font_weight(FontWeight::BOLD)
        .line_height(relative(1.4))
        .whitespace_nowrap()
        .child(label.into())
        .into_any_element()
}

pub fn badge(label: impl Into<SharedString>, tone: BadgeTone, cx: &App) -> AnyElement {
    let (foreground, background) = badge_colors(tone, current(cx));
    badge_with_colors(label, foreground, background)
}

/// Status pill with the leading five-pixel dot used by the addon table.
pub fn status_pill(label: impl Into<SharedString>, tone: BadgeTone, cx: &App) -> AnyElement {
    let (foreground, background) = badge_colors(tone, current(cx));
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(radii::BADGE))
        .bg(background)
        .text_color(foreground)
        .child(
            div()
                .w(px(5.0))
                .h(px(5.0))
                .rounded_full()
                .bg(foreground)
                .flex_none(),
        )
        .child(
            div()
                .text_size(px(type_scale::BADGE))
                .font_weight(FontWeight::BOLD)
                .line_height(relative(1.4))
                .whitespace_nowrap()
                .child(label.into()),
        )
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Success,
    Warning,
    Error,
}

/// Inline notice with an offline icon and optional title and trailing action.
pub fn notice(
    title: Option<SharedString>,
    message: SharedString,
    action: Option<AnyElement>,
    tone: NoticeTone,
    cx: &App,
) -> AnyElement {
    let design = current(cx);
    let badge_tone = match tone {
        NoticeTone::Info => BadgeTone::Blue,
        NoticeTone::Success => BadgeTone::Green,
        NoticeTone::Warning => BadgeTone::Amber,
        NoticeTone::Error => BadgeTone::Red,
    };
    let (foreground, _) = badge_colors(badge_tone, design);
    let icon_name = match tone {
        NoticeTone::Info => IconName::Info,
        NoticeTone::Success => IconName::CircleCheck,
        NoticeTone::Warning => IconName::CircleAlert,
        NoticeTone::Error => IconName::CircleX,
    };

    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(radii::CARD))
        .bg(foreground.opacity(0.08))
        .border_1()
        .border_color(foreground.opacity(0.35))
        .child(icon(icon_name, foreground).size_4())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_x(px(8.0))
                .text_size(px(type_scale::NOTICE))
                .line_height(relative(1.4))
                .text_color(design.tokens.fg2)
                .when_some(title, |this, title| {
                    this.child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(design.tokens.fg)
                            .child(title),
                    )
                })
                .child(div().flex_1().min_w_0().whitespace_normal().child(message)),
        )
        .when_some(action, |this, action| this.child(action))
        .into_any_element()
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Linear blue progress at the default 4px height. `Some(0.0..=1.0)` is
/// determinate; `None` is indeterminate.
pub fn progress(id: impl Into<ElementId>, value: Option<f32>, cx: &App) -> AnyElement {
    let color = current(cx).accents.blue.into();
    progress_with_style(id, value, 4.0, color, cx)
}

/// Linear progress with the Flutter primitive's optional height and color.
pub fn progress_with_style(
    id: impl Into<ElementId>,
    value: Option<f32>,
    height: f32,
    color: Hsla,
    cx: &App,
) -> AnyElement {
    let design = current(cx);
    let id = id.into();
    match value {
        Some(value) => div()
            .id(id)
            .w_full()
            .h(px(height.max(1.0)))
            .overflow_hidden()
            .rounded_full()
            .bg(design.tokens.track)
            .child(
                div()
                    .h_full()
                    .w(relative(clamp_unit(value)))
                    .rounded_full()
                    .bg(color),
            )
            .into_any_element(),
        None => Progress::new(id)
            .loading(true)
            .color(color)
            .with_size(component::Size::XSmall)
            .into_any_element(),
    }
}

/// German confirmation dialog with controlled OK/cancel callbacks. Callbacks
/// return `true` to close the dialog and `false` to keep it open.
pub fn confirmation_dialog(
    cx: &mut App,
    title: SharedString,
    message: SharedString,
    confirm_label: SharedString,
    destructive: bool,
    on_ok: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
) -> AlertDialog {
    AlertDialog::new(cx)
        .confirm()
        .title(title)
        .description(message)
        .ok_text(confirm_label)
        .ok_variant(if destructive {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Primary
        })
        .cancel_text("Abbrechen")
        .width(px(420.0))
        .centered()
        .on_ok(on_ok)
        .on_cancel(on_cancel)
}

pub fn menu_item(
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(on_click)
}

/// Attach a styled gpui-kit tooltip to any interactive element.
pub fn with_tooltip<E: InteractiveElement>(mut element: E, label: impl Into<SharedString>) -> E {
    let label = label.into();
    let interactivity = element.interactivity();
    interactivity.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx));
    interactivity.tooltip_show_delay(TOOLTIP_DELAY);
    element
}

#[cfg(test)]
mod tests {
    // Do not glob-import the parent here: gpui-kit re-exports its own `test`
    // attribute macro, which would shadow Rust's built-in `#[test]`.
    use super::{DesignTheme, IconName, apply_palette, assets, clamp_unit, radii, type_scale};
    use crate::theme::{Accents, FONT_MONO, FONT_SANS, ThemeMode, Tokens};
    use gpui_kit::assets::AllAssets;
    use gpui_kit::component::theme::Theme as ComponentTheme;
    use gpui_kit::{Anchor, AssetSource, Hsla, px};

    #[test]
    fn palette_maps_flutter_tokens_to_component_theme() {
        let design = DesignTheme::resolve(ThemeMode::Dark, false);
        let mut theme = ComponentTheme::default();
        apply_palette(&mut theme, design);

        assert_eq!(theme.background, Hsla::from(Tokens::dark().app));
        assert_eq!(theme.popover, Hsla::from(Tokens::dark().surface));
        assert_eq!(theme.foreground, Hsla::from(Tokens::dark().fg));
        assert_eq!(theme.border, Hsla::from(Tokens::dark().border));
        assert_eq!(theme.sidebar, Hsla::from(Tokens::dark().side));
        assert_eq!(theme.primary, Hsla::from(Accents::new().blue));
        assert_eq!(
            theme.selection,
            Hsla::from(Accents::new().blue).opacity(0.25)
        );
        assert_eq!(theme.danger, Hsla::from(Accents::new().red));
        assert_eq!(theme.warning, Hsla::from(Accents::new().amber));
        assert_eq!(theme.font_family.as_ref(), FONT_SANS);
        assert_eq!(theme.mono_font_family.as_ref(), FONT_MONO);
        assert_eq!(theme.font_size, px(type_scale::BODY));
        assert_eq!(theme.radius, px(radii::CONTROL));
        assert_eq!(theme.radius_lg, px(radii::CARD));
        assert_eq!(theme.notification.width, px(480.0));
        assert_eq!(theme.notification.placement, Anchor::BottomCenter);
        assert_eq!(theme.notification.max_items, 1);
        assert_eq!(theme.notification.margins.bottom, px(44.0));
    }

    #[test]
    fn system_theme_resolves_against_os_appearance() {
        assert!(!DesignTheme::resolve(ThemeMode::System, false).dark);
        assert!(DesignTheme::resolve(ThemeMode::System, true).dark);
        assert!(!DesignTheme::resolve(ThemeMode::Light, true).dark);
        assert!(DesignTheme::resolve(ThemeMode::Dark, false).dark);
    }

    #[test]
    fn progress_values_are_finite_and_clamped() {
        assert_eq!(clamp_unit(-1.0), 0.0);
        assert_eq!(clamp_unit(0.25), 0.25);
        assert_eq!(clamp_unit(2.0), 1.0);
        assert_eq!(clamp_unit(f32::NAN), 0.0);
    }

    #[test]
    fn bundled_logos_and_fonts_are_nonempty() {
        for bytes in [
            assets::ICON_DARK_32,
            assets::ICON_DARK_64,
            assets::ICON_DARK_128,
            assets::ICON_DARK_256,
            assets::ICON_LIGHT_32,
            assets::ICON_LIGHT_64,
            assets::ICON_LIGHT_128,
            assets::ICON_LIGHT_256,
        ] {
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        }
        for bytes in [
            assets::FONT_SANS_REGULAR,
            assets::FONT_SANS_MEDIUM,
            assets::FONT_SANS_SEMIBOLD,
            assets::FONT_SANS_BOLD,
            assets::FONT_SANS_EXTRA_BOLD,
            assets::FONT_MONO_REGULAR,
            assets::FONT_MONO_MEDIUM,
            assets::FONT_MONO_SEMIBOLD,
        ] {
            assert!(bytes.len() > 1000);
        }
    }

    #[test]
    fn shared_icons_are_available_offline() {
        for name in [
            IconName::Info,
            IconName::CircleCheck,
            IconName::CircleAlert,
            IconName::CircleX,
            IconName::Search,
            IconName::Sun,
            IconName::Moon,
        ] {
            let path = name.path();
            let bytes = AllAssets
                .load(path.as_ref())
                .expect("load embedded icon")
                .expect("icon is present in the complete catalog");
            assert!(bytes.starts_with(b"<svg"), "invalid SVG at {path}");
        }
    }
}
