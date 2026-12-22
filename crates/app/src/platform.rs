//! Native platform integrations: file dialogs and opening URLs/folders.
//!
//! File dialogs use `rfd` with the XDG desktop-portal backend on Linux, so no
//! GTK build dependency is introduced (task 1.5). The dialog functions are
//! `async` (rfd's `tokio` backend) and are awaited on the tokio runtime, then
//! bridged back into GPUI entity updates — the foreground thread never blocks.
//! `open` hands URLs/folders to the platform handler (xdg-open / `open` /
//! ShellExecute).

use std::io;
use std::path::{Path, PathBuf};

/// Show a "pick a folder" dialog. Returns the chosen folder, or `None` if the
/// user cancelled. Await on the tokio runtime.
pub async fn pick_folder() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .pick_folder()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// Show a "pick a .zip archive" dialog. Returns the chosen file, or `None` if
/// cancelled. Await on the tokio runtime.
pub async fn pick_zip_file() -> Option<PathBuf> {
    pick_zip_file_in(None, "ZIP-Archiv auswählen").await
}

/// Pick a ZIP with an optional initial directory and a caller-supplied title.
pub async fn pick_zip_file_in(directory: Option<&Path>, title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("ZIP-Archiv", &["zip"]);
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }
    dialog
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// Open a URL in the system default browser.
pub fn open_url(url: &str) -> io::Result<()> {
    open::that(url).map_err(|e| io::Error::other(e.to_string()))
}

/// Open a folder (or file) with the system default file manager/application.
/// Creates the folder first so opening a not-yet-existing backup dir works.
pub fn open_folder(path: &Path) -> io::Result<()> {
    if !path.exists() {
        std::fs::create_dir_all(path)?;
    }
    open::that(path).map_err(|e| io::Error::other(e.to_string()))
}
