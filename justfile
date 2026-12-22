# WoW Butler — developer and release tasks.
#
# Packaging lives outside the Cargo workspace: `just package` dispatches to the
# host-OS script under `tool/` (created in the packaging milestone). Windows
# recipes run under the built-in Windows PowerShell (no extra install).

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Format + lint the whole workspace.
check:
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings

# Headless crate tests (no GPUI/display) plus the app crate tests.
test:
    cargo test -p wow-butler-core -p wow-butler-sources -p wow-butler-services
    cargo test -p wow-butler-app

# Run the desktop app.
run *args:
    cargo run -p wow-butler-app --bin wow_butler -- {{ args }}

# Host-OS packaging. Forwards flags such as --skip-build / --archive-only to
# the platform script. Dispatches per host OS; only the matching script runs.
package *args:
    {{ if os() == "windows" {
        "powershell.exe -NoProfile -ExecutionPolicy Bypass -File tool/package-windows.ps1"
    } else if os() == "macos" {
        "bash tool/package-macos.sh"
    } else {
        "bash tool/package-linux.sh"
    } }} {{ args }}
