use std::io::Write;
use std::time::{Duration, UNIX_EPOCH};

use wow_butler_services::download_watcher::DownloadWatcher;

#[test]
fn matches_browser_duplicate_names_and_normalized_addon_mentions() {
    let expected = "Auctionator-300.1.0.zip";
    assert!(DownloadWatcher::matches(expected, expected));
    assert!(DownloadWatcher::matches(
        "Auctionator-300.1.0 (1).zip",
        expected
    ));
    assert!(DownloadWatcher::matches(
        "Auctionator-300.1.0(2).zip",
        expected
    ));
    assert!(DownloadWatcher::matches(
        "Auctionator-300.1.0-1.zip",
        expected
    ));
    assert!(!DownloadWatcher::matches(
        "Auctionator-300.1.0.zip.part",
        expected
    ));
    assert!(!DownloadWatcher::matches("Other.zip", expected));
    assert!(DownloadWatcher::matches("Other.zip", ""));
    assert!(DownloadWatcher::mentions(
        "auctionator_300_1_0.zip",
        "Auctionator"
    ));
    assert!(!DownloadWatcher::mentions("Other.zip", "Auctionator"));
    assert!(!DownloadWatcher::mentions("Auctionator.zip", ""));
}

#[tokio::test]
async fn waits_for_a_new_duplicate_and_ignores_the_old_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("Downloads");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("Auctionator-300.1.0.zip"), "old").unwrap();
    let watcher = DownloadWatcher::new(
        directory.clone(),
        "Auctionator-300.1.0.zip",
        "",
        Duration::from_millis(15),
    );
    let waiting = tokio::spawn(watcher.wait());
    tokio::time::sleep(Duration::from_millis(40)).await;
    let duplicate = directory.join("Auctionator-300.1.0 (1).zip");
    std::fs::write(&duplicate, "new").unwrap();
    // A server-provided old mtime must not hide a new path.
    std::fs::File::options()
        .write(true)
        .open(&duplicate)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_704_067_200))
        .unwrap();

    let found = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(found, duplicate);
}

#[tokio::test]
async fn accepts_a_renamed_download_that_mentions_the_addon() {
    let temp = tempfile::tempdir().unwrap();
    let watcher = DownloadWatcher::new(
        temp.path().to_path_buf(),
        "Auctionator-300.1.0.zip",
        "Auctionator",
        Duration::from_millis(15),
    );
    let waiting = tokio::spawn(watcher.wait());
    std::fs::write(temp.path().join("Other.zip"), "other").unwrap();
    let renamed = temp.path().join("auctionator_300_1_0.zip");
    std::fs::write(&renamed, "new").unwrap();

    let found = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(found, renamed);
}

#[tokio::test]
async fn exact_matches_have_priority_over_addon_name_mentions() {
    let temp = tempfile::tempdir().unwrap();
    let watcher = DownloadWatcher::new(
        temp.path().to_path_buf(),
        "Foo.zip",
        "Foo",
        Duration::from_millis(15),
    );
    let waiting = tokio::spawn(watcher.wait());
    let mentioned = temp.path().join("Foo_other.zip");
    let exact = temp.path().join("Foo-1.zip");
    std::fs::write(&mentioned, "mention").unwrap();
    std::fs::write(&exact, "exact").unwrap();

    let found = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(found, exact);
}

#[tokio::test]
async fn waits_until_the_file_size_stops_changing() {
    let temp = tempfile::tempdir().unwrap();
    let watcher = DownloadWatcher::new(
        temp.path().to_path_buf(),
        "Foo.zip",
        "",
        Duration::from_millis(50),
    );
    let waiting = tokio::spawn(watcher.wait());
    let path = temp.path().join("Foo.zip");
    std::fs::write(&path, "a").unwrap();

    // The first poll has seen size 1, but that alone is not completion.
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!waiting.is_finished());
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"bc")
        .unwrap();
    // The next poll sees the new size and must wait for another stable poll.
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!waiting.is_finished());

    let found = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(found, path);
    assert_eq!(std::fs::read_to_string(found).unwrap(), "abc");
}

#[tokio::test]
async fn cancellation_stops_an_incomplete_wait() {
    let temp = tempfile::tempdir().unwrap();
    let watcher = DownloadWatcher::new(
        temp.path().to_path_buf(),
        "Foo.zip",
        "",
        Duration::from_millis(15),
    );
    let waiting = tokio::spawn(watcher.wait());
    tokio::time::sleep(Duration::from_millis(20)).await;
    watcher.cancel();
    let result = tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .unwrap()
        .unwrap();
    assert!(result.is_none());
}
