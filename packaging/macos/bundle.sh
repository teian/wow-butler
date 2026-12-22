#!/usr/bin/env bash
# Build the wow_butler.app bundle for macOS.
# Called by tool/package-macos.sh. Requires Xcode CLT (ditto, hdiutil, shasum).

set -euo pipefail

ROOT="$1"
VERSION="$2"
BINARY="$3"
STAGING="$4"

APP_NAME="wow_butler.app"
APP_DIR="$STAGING/$APP_NAME"
CONTENTS="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS/MacOS"
RESOURCES_DIR="$CONTENTS/Resources"

rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR"
mkdir -p "$RESOURCES_DIR"

# Binary
cp "$BINARY" "$MACOS_DIR/wow_butler"
chmod +x "$MACOS_DIR/wow_butler"

# Info.plist
cat > "$CONTENTS/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>WoW Butler</string>
    <key>CFBundleDisplayName</key>
    <string>WoW Butler</string>
    <key>CFBundleIdentifier</key>
    <string>wow-butler</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleExecutable</key>
    <string>wow_butler</string>
    <key>CFBundleIconFile</key>
    <string>wow-butler</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSRequiresAquaSystemAppearance</key>
    <false/>
</dict>
</plist>
PLIST

# Icon (icns would be ideal; use png for now)
cp "$ROOT/assets/icon/wow-butler-256.png" "$RESOURCES_DIR/wow-butler.png"

# License
cp "$ROOT/LICENSE" "$RESOURCES_DIR/LICENSE"

echo "Created $APP_DIR"
