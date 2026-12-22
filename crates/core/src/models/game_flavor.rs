//! Game flavor, client type and release channel — ported from
//! `lib/core/models/game_flavor.dart` and `wow_installation.dart`.

use super::flutter_enum;

flutter_enum! {
    GameFlavor {
        Retail => "retail",
        Mists => "mists",
        Cata => "cata",
        Wrath => "wrath",
        Tbc => "tbc",
        Vanilla => "vanilla",
        Forever => "forever",
    },
    default = Retail
}

impl GameFlavor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Retail => "Retail",
            Self::Mists => "Mists Classic",
            Self::Cata => "Cataclysm Classic",
            Self::Wrath => "Wrath Classic",
            Self::Tbc => "TBC Classic",
            Self::Vanilla => "Classic Era",
            Self::Forever => "Forever",
        }
    }

    /// Maps a game version (e.g. `11.2` from `11.2.0.62213`) to its flavor.
    /// Classic Era and Forever share major 1: Era is 1.1x, Forever 1.60+.
    pub fn from_version(major: u32, minor: u32) -> Self {
        match major {
            1 => {
                if minor >= 60 {
                    Self::Forever
                } else {
                    Self::Vanilla
                }
            }
            2 => Self::Tbc,
            3 => Self::Wrath,
            4 => Self::Cata,
            5 => Self::Mists,
            _ => Self::Retail,
        }
    }

    /// Maps a TOC interface number (e.g. `110200`, `50500`, `11507`, `16001`).
    pub fn from_interface(interface: u32) -> Self {
        Self::from_version(interface / 10000, (interface % 10000) / 100)
    }
}

flutter_enum! {
    WowClientType {
        Retail => "retail",
        Ptr => "ptr",
        Xptr => "xptr",
        Beta => "beta",
        Classic => "classic",
        ClassicPtr => "classicPtr",
        ClassicBeta => "classicBeta",
        ClassicEra => "classicEra",
        ClassicEraPtr => "classicEraPtr",
        Anniversary => "anniversary",
        Forever => "forever",
    },
    default = Retail
}

impl WowClientType {
    /// The client folder name inside a WoW installation root.
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Retail => "_retail_",
            Self::Ptr => "_ptr_",
            Self::Xptr => "_xptr_",
            Self::Beta => "_beta_",
            Self::Classic => "_classic_",
            Self::ClassicPtr => "_classic_ptr_",
            Self::ClassicBeta => "_classic_beta_",
            Self::ClassicEra => "_classic_era_",
            Self::ClassicEraPtr => "_classic_era_ptr_",
            Self::Anniversary => "_anniversary_",
            Self::Forever => "_forever_",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Retail => "Retail",
            Self::Ptr => "Retail PTR",
            Self::Xptr => "Retail XPTR",
            Self::Beta => "Retail Beta",
            Self::Classic => "Classic",
            Self::ClassicPtr => "Classic PTR",
            Self::ClassicBeta => "Classic Beta",
            Self::ClassicEra => "Classic Era",
            Self::ClassicEraPtr => "Classic Era PTR",
            Self::Anniversary => "Anniversary",
            Self::Forever => "Forever",
        }
    }

    /// Used when the client's real version cannot be read from `.build.info`.
    pub fn default_flavor(self) -> GameFlavor {
        match self {
            Self::Retail | Self::Ptr | Self::Xptr | Self::Beta => GameFlavor::Retail,
            Self::Classic | Self::ClassicPtr | Self::ClassicBeta => GameFlavor::Mists,
            Self::ClassicEra | Self::ClassicEraPtr => GameFlavor::Vanilla,
            Self::Anniversary => GameFlavor::Tbc,
            Self::Forever => GameFlavor::Forever,
        }
    }

    /// Case-insensitive match on the client folder name.
    pub fn from_folder_name(name: &str) -> Option<Self> {
        let lower = name.to_lowercase();
        Self::VALUES
            .iter()
            .copied()
            .find(|c| c.folder_name() == lower)
    }
}

flutter_enum! {
    ReleaseChannel {
        Stable => "stable",
        Beta => "beta",
        Alpha => "alpha",
    },
    default = Stable
}

impl ReleaseChannel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
            Self::Alpha => "Alpha",
        }
    }

    /// A channel accepts every release at most as mature as itself (declaration
    /// order Stable < Beta < Alpha): Stable accepts Stable, Beta accepts
    /// Stable/Beta, Alpha accepts all.
    pub fn accepts(self, release: ReleaseChannel) -> bool {
        release <= self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flavor_from_version() {
        assert_eq!(GameFlavor::from_version(1, 15), GameFlavor::Vanilla);
        assert_eq!(GameFlavor::from_version(1, 60), GameFlavor::Forever);
        assert_eq!(GameFlavor::from_version(2, 5), GameFlavor::Tbc);
        assert_eq!(GameFlavor::from_version(3, 4), GameFlavor::Wrath);
        assert_eq!(GameFlavor::from_version(4, 0), GameFlavor::Cata);
        assert_eq!(GameFlavor::from_version(5, 5), GameFlavor::Mists);
        assert_eq!(GameFlavor::from_version(11, 2), GameFlavor::Retail);
    }

    #[test]
    fn flavor_from_interface() {
        assert_eq!(GameFlavor::from_interface(110200), GameFlavor::Retail);
        assert_eq!(GameFlavor::from_interface(11507), GameFlavor::Vanilla);
        assert_eq!(GameFlavor::from_interface(16001), GameFlavor::Forever);
        assert_eq!(GameFlavor::from_interface(50504), GameFlavor::Mists);
    }

    #[test]
    fn channel_acceptance() {
        assert!(ReleaseChannel::Stable.accepts(ReleaseChannel::Stable));
        assert!(!ReleaseChannel::Stable.accepts(ReleaseChannel::Beta));
        assert!(ReleaseChannel::Beta.accepts(ReleaseChannel::Stable));
        assert!(ReleaseChannel::Beta.accepts(ReleaseChannel::Beta));
        assert!(!ReleaseChannel::Beta.accepts(ReleaseChannel::Alpha));
        assert!(ReleaseChannel::Alpha.accepts(ReleaseChannel::Alpha));
    }

    #[test]
    fn client_type_folder_roundtrip() {
        assert_eq!(
            WowClientType::from_folder_name("_classic_era_"),
            Some(WowClientType::ClassicEra)
        );
        assert_eq!(
            WowClientType::from_folder_name("_RETAIL_"),
            Some(WowClientType::Retail)
        );
        assert_eq!(WowClientType::from_folder_name("_nope_"), None);
        assert_eq!(WowClientType::ClassicEraPtr.name(), "classicEraPtr");
        assert_eq!(WowClientType::Forever.default_flavor(), GameFlavor::Forever);
    }

    #[test]
    fn enum_json_names_match_flutter() {
        assert_eq!(
            serde_json::to_string(&GameFlavor::Vanilla).unwrap(),
            "\"vanilla\""
        );
        assert_eq!(
            serde_json::to_string(&WowClientType::ClassicEra).unwrap(),
            "\"classicEra\""
        );
        assert_eq!(
            serde_json::to_string(&ReleaseChannel::Stable).unwrap(),
            "\"stable\""
        );
        // Lenient: unknown names fall back to the default instead of erroring.
        assert_eq!(
            serde_json::from_str::<ReleaseChannel>("\"beta\"").unwrap(),
            ReleaseChannel::Beta
        );
        assert_eq!(
            serde_json::from_str::<ReleaseChannel>("\"unknown\"").unwrap(),
            ReleaseChannel::Stable
        );
    }
}
