#!/usr/bin/env bash
# Build and package the Rust desktop app for Linux.
#
# Usage: bash tool/package-linux.sh [--skip-build] [--archive-only]
#
# Produces in dist/:
#   wow-butler-<version>-linux-x64.tar.gz  (portable)
#   wow-butler-<version>-x86_64.deb        (Debian/Ubuntu)
#   wow-butler-<version>-x86_64.rpm        (Fedora)
#   wow-butler-<version>-x86_64.pkg.tar.zst (Arch)
#   SHA-256 checksums for all artifacts
#
# Requires: cargo, nfpm (pinned in mise.toml), tar, gzip, sha256sum.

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

# Read version from workspace Cargo.toml [workspace.package]
VERSION=$(grep -A5 '\[workspace.package\]' Cargo.toml | grep '^version' | head -1 | sed 's/.*= *"\(.*\)"/\1/')
if [[ -z "$VERSION" ]]; then
    echo "Could not read version from Cargo.toml" >&2
    exit 1
fi

# Validate plain SemVer (no prerelease/build metadata for package names)
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Version '$VERSION' is not plain SemVer (MAJOR.MINOR.PATCH)" >&2
    exit 1
fi

ARCH="x86_64"
DIST="$ROOT/dist"
mkdir -p "$DIST"

echo "=== WoW Butler $VERSION (linux-$ARCH) ==="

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

# Portable tar.gz
PORTABLE_NAME="wow-butler-${VERSION}-linux-x64"
PORTABLE_DIR="$DIST/$PORTABLE_NAME"
rm -rf "$PORTABLE_DIR"
mkdir -p "$PORTABLE_DIR"
cp "$BINARY" "$PORTABLE_DIR/wow_butler"
cp "$ROOT/LICENSE" "$PORTABLE_DIR/LICENSE"
cp "$ROOT/assets/fonts/LICENSE" "$PORTABLE_DIR/FONTS-LICENSE" 2>/dev/null || true

tar -czf "$DIST/${PORTABLE_NAME}.tar.gz" -C "$DIST" "$PORTABLE_NAME"
rm -rf "$PORTABLE_DIR"
echo "Created dist/${PORTABLE_NAME}.tar.gz"

if [[ "$ARCHIVE_ONLY" == "true" ]]; then
    echo "--- archive-only: skipping nfpm packages ---"
else
    # nfpm packages (deb, rpm, Arch)
    if ! command -v nfpm &>/dev/null; then
        echo "nfpm not found; install via mise or skip with --archive-only" >&2
        exit 1
    fi

    # Prepare packaging staging directory
    STAGING="$ROOT/target/packaging/linux"
    rm -rf "$STAGING"
    mkdir -p "$STAGING/usr/lib/wow-butler"
    mkdir -p "$STAGING/usr/share/applications"
    mkdir -p "$STAGING/usr/share/icons/hicolor/256x256/apps"
    mkdir -p "$STAGING/usr/share/icons/hicolor/128x128/apps"
    mkdir -p "$STAGING/usr/share/doc/wow-butler"

    cp "$BINARY" "$STAGING/usr/lib/wow-butler/wow_butler"
    cp "$ROOT/LICENSE" "$STAGING/usr/share/doc/wow-butler/LICENSE"
    cp "$ROOT/assets/icon/wow-butler-256.png" "$STAGING/usr/share/icons/hicolor/256x256/apps/wow-butler.png"
    cp "$ROOT/assets/icon/wow-butler-128.png" "$STAGING/usr/share/icons/hicolor/128x128/apps/wow-butler.png"

    # Desktop entry
    cat > "$STAGING/usr/share/applications/wow-butler.desktop" << 'DESKTOP'
[Desktop Entry]
Type=Application
Name=WoW Butler
Comment=World of Warcraft Addon Manager
Exec=wow_butler
Icon=wow-butler
Terminal=false
Categories=Game;Utility;
Keywords=wow;warcraft;addon;manager;
StartupWMClass=wow-butler
DESKTOP

    # Generate nfpm config with the actual version
    sed "s/__VERSION__/$VERSION/g; s/__ARCH__/$ARCH/g" "$ROOT/packaging/linux/nfpm.yaml" > "$STAGING/nfpm.yaml"

    cd "$STAGING"
    nfpm package --config nfpm.yaml --packager deb --target "$DIST/wow-butler-${VERSION}-${ARCH}.deb"
    nfpm package --config nfpm.yaml --packager rpm --target "$DIST/wow-butler-${VERSION}-${ARCH}.rpm"
    nfpm package --config nfpm.yaml --packager apk --target "$DIST/wow-butler-${VERSION}-${ARCH}.pkg.tar.zst" 2>/dev/null || \
        echo "Arch packaging skipped (apk packager not available)"
    cd "$ROOT"
fi

# SHA-256 checksums
cd "$DIST"
sha256sum wow-butler-${VERSION}-* > "wow-butler-${VERSION}-linux-x64-SHA256SUMS.txt" 2>/dev/null || true
cd "$ROOT"

echo "=== Done. Artifacts in dist/ ==="
ls -la "$DIST"/wow-butler-${VERSION}-*
