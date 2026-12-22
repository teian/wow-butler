//! Data-compatibility tests: parse Flutter-shaped JSON fixtures and verify
//! exact round-trips and schema behavior (task 2.1). Fixtures are synthetic but
//! mirror the real Flutter `settings.json` / `addons/<id>.json` layouts.

use wow_butler_core::models::*;

const SETTINGS: &str = include_str!("fixtures/settings.json");
const ADDONS: &str = include_str!("fixtures/addons.json");

#[test]
fn settings_fixture_parses_and_round_trips() {
    let settings: AppSettings = serde_json::from_str(SETTINGS).expect("settings fixture parses");
    assert_eq!(settings.installations.len(), 2);
    assert_eq!(settings.theme_mode, AppThemeMode::Dark);
    assert_eq!(settings.installations[1].flavor, GameFlavor::Vanilla);
    assert!(settings.is_source_enabled(AddonSourceId::Wago));
    assert!(!settings.is_source_enabled(AddonSourceId::GitHub));
    assert_eq!(
        settings.zip_backup.last_run_at.as_deref(),
        Some("2026-12-17T10:08:48.933633")
    );

    // The stored priority lists five sources; GitHub is appended (new source).
    assert_eq!(settings.source_priority.len(), 6);
    assert_eq!(
        settings.source_priority.last(),
        Some(&AddonSourceId::GitHub)
    );
    assert_eq!(settings.source_priority[0], AddonSourceId::WowUp);

    // Round-trip: serialize then re-parse yields an equal value.
    let out = serde_json::to_string_pretty(&settings).unwrap();
    let again: AppSettings = serde_json::from_str(&out).expect("re-serialize re-parses");
    assert_eq!(settings, again);
}

#[test]
fn settings_fixture_preserves_camel_case_keys() {
    let settings: AppSettings = serde_json::from_str(SETTINGS).unwrap();
    let out = serde_json::to_value(&settings).unwrap();
    for key in [
        "themeMode",
        "selectedInstallationId",
        "sourcePriority",
        "disabledSources",
        "curseforgeApiKey",
        "updateCheckMinutes",
        "parallelDownloads",
        "preferDownloadableSource",
        "downloadsDirectory",
        "autoUpdate",
        "checkOnStart",
        "defaultChannel",
        "backupBeforeUpdate",
        "minimizeToTray",
        "zipBackup",
        "gitBackup",
    ] {
        assert!(out.get(key).is_some(), "missing key {key}");
    }
    assert_eq!(
        out["installations"][0]["clientPath"],
        "/games/World of Warcraft/_retail_"
    );
    assert_eq!(out["zipBackup"]["lastRunAt"], "2026-12-17T10:08:48.933633");
}

#[test]
fn addons_fixture_parses_and_round_trips() {
    let addons: Vec<InstalledAddon> = serde_json::from_str(ADDONS).expect("addons fixture parses");
    assert_eq!(addons.len(), 3);

    // Managed CurseForge addon with alternatives + latest release.
    let managed = &addons[0];
    assert!(managed.is_managed());
    assert_eq!(managed.remote_key().as_deref(), Some("curseforge:1756654"));
    assert_eq!(managed.alternatives.len(), 1);
    assert_eq!(managed.alternatives[0].source, AddonSourceId::Wago);
    let latest = managed.latest_release.as_ref().unwrap();
    assert_eq!(latest.version, "1.9.14");
    assert_eq!(latest.interfaces, vec![110200, 110205]);
    assert_eq!(latest.dependencies, vec!["SomeLib"]);

    // Local external addon (no source).
    let local = &addons[1];
    assert!(!local.is_managed());
    assert!(local.external);
    assert_eq!(local.folders, vec!["MyLocalAddon", "MyLocalAddon_Options"]);

    // Website-only addon: downloads disallowed + empty URL -> needs website.
    let web = &addons[2];
    assert!(!web.downloads_allowed);
    assert!(web.pinned && web.ignored && web.manual_source);

    let out = serde_json::to_string_pretty(&addons).unwrap();
    let again: Vec<InstalledAddon> = serde_json::from_str(&out).expect("re-serialize re-parses");
    assert_eq!(addons, again);
}

#[test]
fn missing_fields_fall_back_to_flutter_defaults() {
    // Minimal JSON: everything optional must default like Flutter's fromJson.
    let settings: AppSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings, AppSettings::default());

    let addon: InstalledAddon =
        serde_json::from_str(r#"{"id":"x","name":"X","folders":["X"]}"#).unwrap();
    assert!(addon.auto_update && addon.downloads_allowed);
    assert!(!addon.ignored && !addon.pinned && !addon.external && !addon.manual_source);
    assert_eq!(addon.channel, ReleaseChannel::Stable);
    assert!(addon.source.is_none() && addon.latest_release.is_none());
}

/// Regression test locked to values produced by the Dart oracle
/// (`FolderFingerprint.compute` from the Flutter app) for this exact fixture
/// folder. Guards the fingerprint port (task 2.4) against behavioral drift.
#[test]
fn fingerprint_matches_dart_oracle() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/fp_addon/Details"
    );
    let fp = wow_butler_core::fingerprint::FolderFingerprint::compute(std::path::Path::new(dir));
    assert_eq!(
        fp.curse, 1219734295,
        "curse fingerprint must match Dart oracle"
    );
    assert_eq!(
        fp.md5, "f5e078677d6ffd8eb52825bda3d29238",
        "md5 fingerprint must match Dart oracle"
    );
}
