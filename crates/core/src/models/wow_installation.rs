//! Wow installation model — ported from `lib/core/models/wow_installation.dart`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::game_flavor::{GameFlavor, WowClientType};

/// One game client (e.g. `World of Warcraft/_retail_`) the user manages.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WowInstallation {
    /// Stable identifier derived from the client path.
    pub id: String,
    pub label: String,
    /// Absolute path of the client folder (the one containing `Interface`).
    pub client_path: String,
    pub client_type: WowClientType,
    pub flavor: GameFlavor,
    /// Full client version from `.build.info`, e.g. `11.2.0.62213`.
    pub game_version: Option<String>,
}

impl WowInstallation {
    pub fn client_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.client_path)
    }

    pub fn addons_path(&self) -> PathBuf {
        self.client_path_buf().join("Interface").join("AddOns")
    }

    pub fn interface_path(&self) -> PathBuf {
        self.client_path_buf().join("Interface")
    }

    pub fn wtf_path(&self) -> PathBuf {
        self.client_path_buf().join("WTF")
    }

    /// Folder name of this client's backups: just the game variant, so backups
    /// are found again from another machine or install path.
    pub fn slug(&self) -> String {
        self.client_type.name().to_string()
    }

    /// Folder name used before backups were stored per variant only.
    pub fn legacy_slug(&self) -> String {
        format!(
            "{}-{}",
            self.client_type.name(),
            &self.id[..8.min(self.id.len())]
        )
    }

    /// Whether `name` is a backup folder of this variant in the old
    /// `<variant>-<id8>` scheme (of this or any other install path).
    pub fn is_legacy_slug(&self, name: &str) -> bool {
        let prefix = format!("{}-", self.client_type.name());
        let Some(rest) = name.strip_prefix(&prefix) else {
            return false;
        };
        rest.len() == 8
            && rest
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }
}

/// Deserialize mirroring Flutter's `fromJson`: unknown/missing `clientType`
/// falls back to Retail, and unknown/missing `flavor` falls back to the client
/// type's default flavor.
impl<'de> Deserialize<'de> for WowInstallation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            id: String,
            label: String,
            client_path: String,
            #[serde(default)]
            client_type: Option<String>,
            #[serde(default)]
            flavor: Option<String>,
            #[serde(default)]
            game_version: Option<String>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let client_type = raw
            .client_type
            .as_deref()
            .and_then(WowClientType::try_parse)
            .unwrap_or(WowClientType::Retail);
        let flavor = raw
            .flavor
            .as_deref()
            .and_then(GameFlavor::try_parse)
            .unwrap_or_else(|| client_type.default_flavor());
        Ok(Self {
            id: raw.id,
            label: raw.label,
            client_path: raw.client_path,
            client_type,
            flavor,
            game_version: raw.game_version,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_slugs() {
        let inst = WowInstallation {
            id: "b1a85dcb6a7b2a7e219d7a23e99f0e233925bbf7".into(),
            label: "Retail".into(),
            client_path: "/wow/_retail_".into(),
            client_type: WowClientType::Retail,
            flavor: GameFlavor::Retail,
            game_version: Some("12.1.5.70783".into()),
        };
        assert_eq!(
            inst.addons_path(),
            PathBuf::from("/wow/_retail_/Interface/AddOns")
        );
        assert_eq!(inst.wtf_path(), PathBuf::from("/wow/_retail_/WTF"));
        assert_eq!(inst.slug(), "retail");
        assert_eq!(inst.legacy_slug(), "retail-b1a85dcb");
        assert!(inst.is_legacy_slug("retail-b1a85dcb"));
        assert!(inst.is_legacy_slug("retail-00000000"));
        assert!(!inst.is_legacy_slug("retail-b1a85dcb9"));
        assert!(!inst.is_legacy_slug("classicEra-b1a85dcb"));
    }

    #[test]
    fn json_round_trip_and_flavor_fallback() {
        // Matches the real Flutter settings.json shape.
        let json = r#"{
            "id": "86c9d83dfbfbfb60d159575174170f1b10ba61c2",
            "label": "Forever",
            "clientPath": "/wow/_forever_",
            "clientType": "forever",
            "flavor": "forever",
            "gameVersion": "1.60.1.70790"
        }"#;
        let inst: WowInstallation = serde_json::from_str(json).unwrap();
        assert_eq!(inst.client_type, WowClientType::Forever);
        assert_eq!(inst.flavor, GameFlavor::Forever);
        let out = serde_json::to_value(&inst).unwrap();
        assert_eq!(out["clientPath"], "/wow/_forever_");
        assert_eq!(out["clientType"], "forever");
        assert_eq!(out["gameVersion"], "1.60.1.70790");

        // Missing flavor falls back to the client type's default (vanilla for era).
        let no_flavor =
            r#"{"id":"x","label":"Era","clientPath":"/w/_classic_era_","clientType":"classicEra"}"#;
        let inst2: WowInstallation = serde_json::from_str(no_flavor).unwrap();
        assert_eq!(inst2.flavor, GameFlavor::Vanilla);
        // Unknown client type falls back to Retail.
        let unknown = r#"{"id":"x","label":"?","clientPath":"/w/_retail_","clientType":"zzz"}"#;
        let inst3: WowInstallation = serde_json::from_str(unknown).unwrap();
        assert_eq!(inst3.client_type, WowClientType::Retail);
    }
}
