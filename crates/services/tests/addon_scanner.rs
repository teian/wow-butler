use std::path::Path;

use wow_butler_core::models::GameFlavor;
use wow_butler_services::addon_scanner::{
    scan_addon_folders, scan_addon_folders_sync, scan_folder_sync,
};

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[tokio::test]
async fn scans_sorts_and_selects_tocs_without_failing_on_empty_folders() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Interface/AddOns");
    write(
        &root.join("Details/Details.toc"),
        "## Title: Plain\n## Version: 1.0\ncore.lua\n",
    );
    write(
        &root.join("Details/Details-Mainline.toc"),
        "## Title: Mainline\n## Version: 2.0\ncore.lua\n",
    );
    write(&root.join("Details/core.lua"), "-- core");
    write(
        &root.join("alpha/ALPHA.TOC"),
        "## Title: Alpha\n## Version: 1.0\n",
    );
    write(
        &root.join("Beta/Beta-Mainline.toc"),
        "## Title: Beta\n## Version: 1.0\n",
    );
    write(&root.join("NoToc/readme.txt"), "not an addon");
    write(&root.join(".hidden/Hidden.toc"), "## Title: Hidden\n");
    write(&root.join("plain.txt"), "not a directory");

    let folders = scan_addon_folders(&root, GameFlavor::Retail).await.unwrap();
    let names: Vec<&str> = folders.iter().map(|folder| folder.name.as_str()).collect();
    assert_eq!(names, ["alpha", "Beta", "Details", "NoToc"]);

    let details = folders
        .iter()
        .find(|folder| folder.name == "Details")
        .unwrap();
    assert!(details.has_any_toc);
    assert!(details.fingerprint.is_some());
    assert_eq!(details.toc.as_ref().unwrap().title(), "Mainline");
    assert!(
        details
            .toc
            .as_ref()
            .unwrap()
            .path
            .ends_with("Details-Mainline.toc")
    );
    let alpha = folders
        .iter()
        .find(|folder| folder.name == "alpha")
        .unwrap();
    assert_eq!(alpha.toc.as_ref().unwrap().title(), "Alpha");
    let no_toc = folders
        .iter()
        .find(|folder| folder.name == "NoToc")
        .unwrap();
    assert!(!no_toc.has_any_toc);
    assert!(no_toc.toc.is_none());
    assert!(no_toc.fingerprint.is_none());

    let missing = temp.path().join("missing");
    assert!(
        scan_addon_folders(&missing, GameFlavor::Retail)
            .await
            .unwrap()
            .is_empty()
    );
    let unreadable = scan_folder_sync(&missing, GameFlavor::Retail);
    assert_eq!(unreadable.name, "missing");
    assert!(!unreadable.has_any_toc);
}

#[test]
fn any_toc_is_retained_when_no_flavor_specific_toc_is_loadable() {
    let temp = tempfile::tempdir().unwrap();
    let folder_path = temp.path().join("Other");
    write(
        &folder_path.join("Other-Mainline.toc"),
        "## Title: Other\n## Version: 1.0\n",
    );

    let folder = scan_folder_sync(&folder_path, GameFlavor::Vanilla);
    assert!(folder.has_any_toc);
    assert!(folder.toc.is_none());
    assert!(folder.fingerprint.is_some());

    let folders = scan_addon_folders_sync(temp.path(), GameFlavor::Vanilla).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name, "Other");
}

#[cfg(unix)]
#[tokio::test]
async fn top_level_directory_symlinks_are_followed_but_file_links_are_empty() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("AddOns");
    let external = temp.path().join("external/Linked");
    write(
        &external.join("Linked.toc"),
        "## Title: Linked\n## Version: 1.0\n",
    );
    std::fs::create_dir_all(&root).unwrap();
    symlink(&external, root.join("Linked")).unwrap();
    write(&root.join("target.txt"), "file");
    symlink(root.join("target.txt"), root.join("FileLink")).unwrap();

    let folders = scan_addon_folders(&root, GameFlavor::Retail).await.unwrap();
    let linked = folders
        .iter()
        .find(|folder| folder.name == "Linked")
        .unwrap();
    assert_eq!(linked.toc.as_ref().unwrap().title(), "Linked");
    let file_link = folders
        .iter()
        .find(|folder| folder.name == "FileLink")
        .unwrap();
    assert!(!file_link.has_any_toc);
    assert!(file_link.toc.is_none());
}
