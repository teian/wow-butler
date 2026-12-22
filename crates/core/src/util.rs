//! Small shared utilities — ported from `lib/core/util/` and
//! `lib/core/external_addons.dart`.

use std::sync::OnceLock;

use regex::Regex;

fn archive_suffix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\.(zip|rar|7z|tar\.gz|tgz)$").unwrap())
}

fn version_number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\d+(?:\.\d+)+(?:-[0-9A-Za-z.]+)?").unwrap())
}

/// Turns a release name that is really a file name into a version.
///
/// Some authors publish files whose display name is the archive name, e.g.
/// `ForeverDungeonJournal1.7.1.zip`; this yields `1.7.1`. Names without an
/// archive extension are returned unchanged (trimmed).
pub fn version_label(raw: &str) -> String {
    let value = raw.trim();
    if !archive_suffix_re().is_match(value) {
        return value.to_string();
    }
    let stem = archive_suffix_re().replace(value, "");
    version_number_re()
        .find(&stem)
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| stem.into_owned())
}

/// Folder-name prefixes (lower case) of addons distributed only through a
/// subscription or the vendor's own client. No source carries them.
const EXTERNAL_PREFIXES: &[&str] = &[
    "zygorguidesviewer",          // Zygor Guides (Zygor client)
    "rxpguides",                  // RestedXP Guides (RXP app)
    "tradeskillmaster_apphelper", // TSM desktop app
    "weakaurascompanion",         // WeakAuras Companion app
];

/// Whether the AddOns folder `name` belongs to a known externally distributed addon.
pub fn is_known_external_addon(name: &str) -> bool {
    let lower = name.to_lowercase();
    EXTERNAL_PREFIXES.iter().any(|p| lower.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_label_strips_archive_names() {
        assert_eq!(version_label("ForeverDungeonJournal1.7.1.zip"), "1.7.1");
        assert_eq!(version_label("Foo-1.2.3-beta.1.zip"), "1.2.3-beta.1");
        assert_eq!(version_label("Plain Name"), "Plain Name");
        assert_eq!(version_label("  1.0.0  "), "1.0.0");
        assert_eq!(version_label("NoVersion.zip"), "NoVersion");
    }

    #[test]
    fn external_prefix_detection() {
        assert!(is_known_external_addon("ZygorGuidesViewer"));
        assert!(is_known_external_addon("RXPGuides"));
        assert!(is_known_external_addon("TradeSkillMaster_AppHelper"));
        assert!(is_known_external_addon("WeakAurasCompanion"));
        assert!(!is_known_external_addon("Details"));
        assert!(!is_known_external_addon("WeakAuras"));
    }
}
