//! Curated browse categories — ported from `lib/core/models/addon_category.dart`.
//!
//! Each category carries a German label, a CurseForge category id (for
//! server-side filtering) and aliases that double as search tags and keyword
//! matchers for sources without their own category data.

use regex::Regex;

use super::addon::RemoteAddon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddonCategory {
    ActionBars,
    Auction,
    Bags,
    BossMods,
    Buffs,
    Chat,
    Classes,
    Combat,
    Hud,
    Maps,
    Professions,
    Pvp,
    Quests,
    RaidFrames,
    Tooltip,
    UnitFrames,
}

impl AddonCategory {
    pub const VALUES: &'static [AddonCategory] = &[
        Self::ActionBars,
        Self::Auction,
        Self::Bags,
        Self::BossMods,
        Self::Buffs,
        Self::Chat,
        Self::Classes,
        Self::Combat,
        Self::Hud,
        Self::Maps,
        Self::Professions,
        Self::Pvp,
        Self::Quests,
        Self::RaidFrames,
        Self::Tooltip,
        Self::UnitFrames,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ActionBars => "Aktionsleisten",
            Self::Auction => "Auktion & Wirtschaft",
            Self::Bags => "Taschen & Inventar",
            Self::BossMods => "Bosskämpfe",
            Self::Buffs => "Buffs & Debuffs",
            Self::Chat => "Chat",
            Self::Classes => "Klassen & Rotation",
            Self::Combat => "Kampf & Meter",
            Self::Hud => "HUDs",
            Self::Maps => "Karte & Minimap",
            Self::Professions => "Berufe",
            Self::Pvp => "PvP & Arena",
            Self::Quests => "Quests & Leveln",
            Self::RaidFrames => "Raid-Frames",
            Self::Tooltip => "Tooltips",
            Self::UnitFrames => "Einheitenfenster",
        }
    }

    pub fn curseforge_id(self) -> u32 {
        match self {
            Self::ActionBars => 1018,
            Self::Auction => 1002,
            Self::Bags => 1009,
            Self::BossMods => 1014,
            Self::Buffs => 1005,
            Self::Chat => 1001,
            Self::Classes => 1020,
            Self::Combat => 1019,
            Self::Hud => 1039,
            Self::Maps => 1011,
            Self::Professions => 1015,
            Self::Pvp => 1004,
            Self::Quests => 1013,
            Self::RaidFrames => 1037,
            Self::Tooltip => 1055,
            Self::UnitFrames => 1016,
        }
    }

    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::ActionBars => &["action bars", "actionbars", "actionbar", "bars"],
            Self::Auction => &[
                "auction",
                "auktion",
                "auktionshaus",
                "economy",
                "wirtschaft",
                "gold",
                "ah",
            ],
            Self::Bags => &["bags", "bag", "inventory", "taschen", "inventar", "bank"],
            Self::BossMods => &["boss", "boss mods", "bossmods", "encounter", "encounters"],
            Self::Buffs => &["buffs", "debuffs", "aura", "auras", "auren"],
            Self::Chat => &["chat", "communication", "kommunikation"],
            Self::Classes => &["class", "klasse", "klassen", "rotation"],
            Self::Combat => &["combat", "kampf", "damage meter", "dps", "meter", "threat"],
            Self::Hud => &["hud", "huds"],
            Self::Maps => &[
                "map",
                "maps",
                "minimap",
                "karte",
                "weltkarte",
                "coords",
                "koordinaten",
            ],
            Self::Professions => &[
                "professions",
                "profession",
                "berufe",
                "beruf",
                "crafting",
                "handwerk",
            ],
            Self::Pvp => &["pvp", "arena", "battleground", "schlachtfeld"],
            Self::Quests => &["quest", "quests", "leveling", "leveln", "guide", "guides"],
            Self::RaidFrames => &["raid frames", "raidframes", "raid frame"],
            Self::Tooltip => &["tooltip", "tooltips"],
            Self::UnitFrames => &[
                "unit frames",
                "unitframes",
                "unit frame",
                "einheitenfenster",
                "nameplates",
                "nameplate",
            ],
        }
    }

    /// Resolves a search term that names a category exactly (label or alias).
    pub fn parse(query: &str) -> Option<AddonCategory> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return None;
        }
        Self::VALUES
            .iter()
            .copied()
            .find(|c| c.label().to_lowercase() == q || c.aliases().contains(&q.as_str()))
    }

    /// Keyword heuristic for sources without category metadata: does the
    /// addon's name or summary mention this category?
    pub fn matches(&self, addon: &RemoteAddon) -> bool {
        let pattern = format!(
            r"(?i)\b(?:{})\b",
            self.aliases()
                .iter()
                .map(|a| regex::escape(a))
                .collect::<Vec<_>>()
                .join("|")
        );
        let Ok(re) = Regex::new(&pattern) else {
            return false;
        };
        let text = format!("{} {}", addon.name, addon.summary.as_deref().unwrap_or(""));
        re.is_match(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_ids_match_flutter() {
        assert_eq!(AddonCategory::ActionBars.label(), "Aktionsleisten");
        assert_eq!(AddonCategory::ActionBars.curseforge_id(), 1018);
        assert_eq!(AddonCategory::Maps.label(), "Karte & Minimap");
        assert_eq!(AddonCategory::Maps.curseforge_id(), 1011);
        assert_eq!(AddonCategory::UnitFrames.curseforge_id(), 1016);
        assert_eq!(AddonCategory::VALUES.len(), 16);
    }

    #[test]
    fn parse_matches_label_and_alias() {
        assert_eq!(AddonCategory::parse("minimap"), Some(AddonCategory::Maps));
        assert_eq!(
            AddonCategory::parse("Karte & Minimap"),
            Some(AddonCategory::Maps)
        );
        assert_eq!(AddonCategory::parse("  bags "), Some(AddonCategory::Bags));
        assert_eq!(AddonCategory::parse("inventory"), Some(AddonCategory::Bags));
        assert_eq!(AddonCategory::parse("nonexistent"), None);
        assert_eq!(AddonCategory::parse(""), None);
    }

    #[test]
    fn keyword_matching() {
        let bag_addon = RemoteAddon {
            name: "Baggins".into(),
            summary: Some("inventory management".into()),
            ..Default::default()
        };
        assert!(AddonCategory::Bags.matches(&bag_addon));
        let other = RemoteAddon {
            name: "WeakAuras".into(),
            summary: Some("aura tracking".into()),
            ..Default::default()
        };
        assert!(!AddonCategory::Bags.matches(&other));
        assert!(AddonCategory::Buffs.matches(&other));
    }
}
