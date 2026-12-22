//! Design tokens ported from the Flutter app (`lib/ui/tokens.dart`).
//!
//! Flutter colors are `Color(0xAARRGGBB)`; [`fl`] converts such a value to a
//! GPUI color preserving the alpha byte, so the hex constants below can be
//! copied verbatim from the Dart source.

use gpui::Rgba;

/// Convert a Flutter `Color(0xAARRGGBB)` to a GPUI [`Rgba`].
pub fn fl(argb: u32) -> Rgba {
    Rgba {
        a: ((argb >> 24) & 0xFF) as f32 / 255.0,
        r: ((argb >> 16) & 0xFF) as f32 / 255.0,
        g: ((argb >> 8) & 0xFF) as f32 / 255.0,
        b: (argb & 0xFF) as f32 / 255.0,
    }
}

/// Theme mode. `System` follows the OS appearance; the prototype toggles
/// explicitly between `Light` and `Dark`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            _ => Self::Light,
        }
    }
}

/// Slate design tokens for one brightness (`WTokens` in Flutter).
///
/// The complete token set is ported up front and mapped by `design.rs`; pages
/// should consume these values rather than introducing parallel colors.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub app: Rgba,
    pub surface: Rgba,
    pub alt: Rgba,
    pub border: Rgba,
    pub strong: Rgba,
    pub fg: Rgba,
    pub fg2: Rgba,
    pub muted: Rgba,
    pub hover: Rgba,
    pub chip: Rgba,
    pub sel: Rgba,
    pub sel_fg: Rgba,
    pub shadow: Rgba,
    pub side: Rgba,
    pub line: Rgba,
    pub track: Rgba,
}

impl Tokens {
    pub fn light() -> Self {
        Self {
            app: fl(0xFFF8FAFC),
            surface: fl(0xFFFFFFFF),
            alt: fl(0xFFF1F5F9),
            border: fl(0xFFE2E8F0),
            strong: fl(0xFFCBD5E1),
            fg: fl(0xFF0F172A),
            fg2: fl(0xFF334155),
            muted: fl(0xFF64748B),
            hover: fl(0xFFF8FAFC),
            chip: fl(0xFFF1F5F9),
            sel: fl(0xFFEFF6FF),
            sel_fg: fl(0xFF1D4ED8),
            shadow: fl(0x1A0F172A),
            side: fl(0xFF0F172A),
            line: fl(0xFF1E293B),
            track: fl(0xFFE2E8F0),
        }
    }

    pub fn dark() -> Self {
        Self {
            app: fl(0xFF0F172A),
            surface: fl(0xFF1E293B),
            alt: fl(0xFF162033),
            border: fl(0xFF334155),
            strong: fl(0xFF475569),
            fg: fl(0xFFF1F5F9),
            fg2: fl(0xFFCBD5E1),
            muted: fl(0xFF94A3B8),
            hover: fl(0xFF243044),
            chip: fl(0xFF334155),
            sel: fl(0x332563EB),
            sel_fg: fl(0xFF93C5FD),
            shadow: fl(0x80020617),
            side: fl(0xFF020617),
            line: fl(0xFF1E293B),
            track: fl(0xFF334155),
        }
    }

    pub fn for_mode(mode: ThemeMode, system_dark: bool) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        };
        if dark { Self::dark() } else { Self::light() }
    }
}

/// Fixed accent colors shared by both themes (`WColors` in Flutter). The
/// sidebar/title bar stays dark in both themes.
#[derive(Clone, Copy, Debug)]
pub struct Accents {
    pub orange: Rgba,
    pub orange_hover: Rgba,
    pub blue: Rgba,
    pub blue_hover: Rgba,
    pub blue_light: Rgba,
    pub green: Rgba,
    pub red: Rgba,
    pub amber: Rgba,
    pub disabled: Rgba,
    pub side_hover: Rgba,
    pub side_text: Rgba,
    pub side_muted: Rgba,
    pub side_label: Rgba,
    pub side_dot_border: Rgba,
}

impl Accents {
    pub fn new() -> Self {
        Self {
            orange: fl(0xFFEA580C),
            orange_hover: fl(0xFFC2410C),
            blue: fl(0xFF2563EB),
            blue_hover: fl(0xFF1D4ED8),
            blue_light: fl(0xFF3B82F6),
            green: fl(0xFF16A34A),
            red: fl(0xFFDC2626),
            amber: fl(0xFFD97706),
            disabled: fl(0xFF94A3B8),
            side_hover: fl(0xFF1E293B),
            side_text: fl(0xFFF8FAFC),
            side_muted: fl(0xFF94A3B8),
            side_label: fl(0xFF64748B),
            side_dot_border: fl(0xFF475569),
        }
    }
}

impl Default for Accents {
    fn default() -> Self {
        Self::new()
    }
}

/// Bundled font family names (`WFonts` in Flutter).
pub const FONT_SANS: &str = "Noto Sans";
pub const FONT_MONO: &str = "Noto Sans Mono";

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(c: Rgba) -> u32 {
        // Back to 0xAARRGGBB for comparison with the Flutter constants.
        let b = |v: f32| (v * 255.0).round() as u32;
        (b(c.a) << 24) | (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
    }

    #[test]
    fn toggled_flips_between_light_and_dark() {
        assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.toggled(), ThemeMode::Light);
        assert_eq!(ThemeMode::System.toggled(), ThemeMode::Light);
    }

    #[test]
    fn light_tokens_match_flutter() {
        let t = Tokens::light();
        assert_eq!(hex(t.app), 0xFFF8FAFC);
        assert_eq!(hex(t.surface), 0xFFFFFFFF);
        assert_eq!(hex(t.fg), 0xFF0F172A);
        assert_eq!(hex(t.side), 0xFF0F172A);
        assert_eq!(hex(t.line), 0xFF1E293B);
        assert_eq!(hex(t.shadow), 0x1A0F172A);
    }

    #[test]
    fn dark_tokens_match_flutter() {
        let t = Tokens::dark();
        assert_eq!(hex(t.app), 0xFF0F172A);
        assert_eq!(hex(t.surface), 0xFF1E293B);
        assert_eq!(hex(t.fg), 0xFFF1F5F9);
        assert_eq!(hex(t.side), 0xFF020617);
        // Translucent selection keeps its alpha byte.
        assert_eq!(hex(t.sel), 0x332563EB);
        assert_eq!(hex(t.shadow), 0x80020617);
    }

    #[test]
    fn fixed_accents_match_flutter() {
        let a = Accents::new();
        assert_eq!(hex(a.orange), 0xFFEA580C);
        assert_eq!(hex(a.orange_hover), 0xFFC2410C);
        assert_eq!(hex(a.blue), 0xFF2563EB);
        assert_eq!(hex(a.blue_hover), 0xFF1D4ED8);
        assert_eq!(hex(a.blue_light), 0xFF3B82F6);
        assert_eq!(hex(a.disabled), 0xFF94A3B8);
        assert_eq!(hex(a.side_dot_border), 0xFF475569);
    }

    #[test]
    fn for_mode_resolves_system_against_os_appearance() {
        assert_eq!(
            hex(Tokens::for_mode(ThemeMode::Light, true).app),
            0xFFF8FAFC
        );
        assert_eq!(
            hex(Tokens::for_mode(ThemeMode::Dark, false).app),
            0xFF0F172A
        );
        assert_eq!(
            hex(Tokens::for_mode(ThemeMode::System, true).app),
            0xFF0F172A
        );
        assert_eq!(
            hex(Tokens::for_mode(ThemeMode::System, false).app),
            0xFFF8FAFC
        );
    }

    #[test]
    fn fl_preserves_alpha_and_channels() {
        assert_eq!(hex(fl(0xFFEA580C)), 0xFFEA580C);
        assert_eq!(hex(fl(0x332563EB)), 0x332563EB);
        assert_eq!(hex(fl(0x00000000)), 0x00000000);
    }
}
