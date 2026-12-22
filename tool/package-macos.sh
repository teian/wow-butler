#!/usr/bin/env bash
# Build and package the Rust desktop app for macOS.
#
# Usage: bash tool/package-macos.sh [--skip-build] [--archive-only]
#
# Produces in dist/:
#   wow-butler-<version>-macos-universal.zip  (portable .app zip)
#   wow-butler-<version>-macos-universal.dmg   (disk image)
#   SHA-256 checksums
#
# Requires: cargo, Xcode CLT (ditto, hdiutil, shasum).
# Artifacts are unsigned/unnotarized, matching the current Flutter builds.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_BUILD=false
ARCHIVE_ONLY=false
for arg in "$@"; do
    case "$arg" in
        --skip-build) SKIP_BUILD=true ;;
        --archive-only) ARCHIVE_ONLY=true ;;
        *) echo "Unknown argument: $arg" >&2; exit 1 ;;
    esac
done

# Read version from workspace Cargo.toml
VERSION=$(grep -A5 '\[workspace.package\]' Cargo.toml | grep '^version' | head -1 | sed 's/.*= *"\(.*\)"/\1/')
if [[ -z "$VERSION" ]]; then
    echo "Could not read version from Cargo.toml" >&2
    exit 1
fi

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Version '$VERSION' is not plain SemVer (MAJOR.MINOR.PATCH)" >&2
    exit 1
fi

ARCH="universal"
DIST="$ROOT/dist"
mkdir -p "$DIST"

echo "=== WoW Butler $VERSION (macos-$ARCH) ==="

# Build
if [[ "$SKIP_BUILD" == "false" ]]; then
    echo "--- cargo build --release ---"
    cargo build --release -p wow-butler-app --bin wow_butler
fi

BINARY="$ROOT/target/release/wow_butler"
if [[ ! -f "$BINARY" ]]; then
    echo "Binary not found at $BINARY" >&2
    exit 1
fi

STAGING="$ROOT/target/packaging/macos"
rm -rf "$STAGING"
mkdir -p "$STAGING"

# Build .app bundle
bash "$ROOT/packaging/macos/bundle.sh" "$ROOT" "$VERSION" "$BINARY" "$STAGING"

APP_DIR="$STAGING/wow_butler.app"

# Zip
ditto -c -k --keepParent "$APP_DIR" "$DIST/wow-butler-${VERSION}-macos-${ARCH}.zip"
echo "Created dist/wow-butler-${VERSION}-macos-${ARCH}.zip"

if [[ "$ARCHIVE_ONLY" == "false" ]]; then
    # DMG
    hdiutil create -volname "WoW Butler" -srcfolder "$APP_DIR" -ov -format UDZO \
        "$DIST/wow-butler-${VERSION}-macos-${ARCH}.dmg"
    echo "Created dist/wow-butler-${VERSION}-macos-${ARCH}.dmg"
fi

# SHA-256 checksums
cd "$DIST"
shasum -a 256 wow-butler-${VERSION}-macos-* > "wow-butler-${VERSION}-macos-${ARCH}-SHA256SUMS.txt" 2>/dev/null || true
cd "$ROOT"

echo "=== Done. Artifacts in dist/ ==="
ls -la "$DIST"/wow-butler-${VERSION}-macos-*
