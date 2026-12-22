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
/// The full token set is ported up front; fields are read incrementally as
/// the UI is built out (milestone 7), so unused-field warnings are expected
/// until then.
#[expect(
    dead_code,
    reason = "complete token port; fields used incrementally as the UI is built"
)]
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
#[expect(
    dead_code,
    reason = "complete accent port; fields used incrementally as the UI is built"
)]
#[derive(Clone, Copy, Debug)]
pub struct Accents {
    pub orange: Rgba,
    pub blue: Rgba,
    pub green: Rgba,
    pub red: Rgba,
    pub amber: Rgba,
    pub side_hover: Rgba,
    pub side_text: Rgba,
    pub side_muted: Rgba,
    pub side_label: Rgba,
}

impl Accents {
    pub fn new() -> Self {
        Self {
            orange: fl(0xFFEA580C),
            blue: fl(0xFF2563EB),
            green: fl(0xFF16A34A),
            red: fl(0xFFDC2626),
            amber: fl(0xFFD97706),
            side_hover: fl(0xFF1E293B),
            side_text: fl(0xFFF8FAFC),
            side_muted: fl(0xFF94A3B8),
            side_label: fl(0xFF64748B),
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
#[expect(
    dead_code,
    reason = "mono font used by detail/status views in milestone 7"
)]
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
