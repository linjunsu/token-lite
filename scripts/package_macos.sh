#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 3 ]; then
  echo "Usage: $0 <target-triple> <arch-label> <version>" >&2
  exit 1
fi

TARGET="$1"
ARCH="$2"
VERSION="$3"

BIN="target/${TARGET}/release/token-lite"
if [ ! -f "$BIN" ]; then
  echo "Missing built binary: $BIN" >&2
  exit 1
fi

STAGE_ROOT="dist/macos-${ARCH}"
APP_DIR="${STAGE_ROOT}/Token Lite.app"
DMG_SRC="dist/dmg-src-${ARCH}"
ICONSET="dist/AppIcon-${ARCH}.iconset"

rm -rf "$STAGE_ROOT" "$DMG_SRC" "$ICONSET"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources" "$DMG_SRC" "$ICONSET"

# Build crisp multi-resolution macOS AppIcon.icns from assets/icon.png
for sz in 16 32 128 256 512; do
  sips -z "$sz" "$sz" assets/icon.png --out "${ICONSET}/icon_${sz}x${sz}.png" >/dev/null
  dbl=$((sz * 2))
  sips -z "$dbl" "$dbl" assets/icon.png --out "${ICONSET}/icon_${sz}x${sz}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "${APP_DIR}/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

cp "$BIN" "${APP_DIR}/Contents/MacOS/token-lite"
chmod 755 "${APP_DIR}/Contents/MacOS/token-lite"

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>Token Lite</string>
  <key>CFBundleExecutable</key>
  <string>token-lite</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.linjunsu.token-lite</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Token Lite</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsLocalNetworking</key>
    <true/>
  </dict>
</dict>
</plist>
EOF

# Ad-hoc signature required for Apple Silicon execution
codesign --force --deep --sign - "$APP_DIR"

# Archive used by Token Lite's built-in macOS self-updater
TAR_PATH="dist/token-lite-macos-${ARCH}.tar.gz"
rm -f "$TAR_PATH"
tar -C "$STAGE_ROOT" -czf "$TAR_PATH" "Token Lite.app"

# Drag-to-Applications DMG installer
cp -R "$APP_DIR" "${DMG_SRC}/Token Lite.app"
ln -s /Applications "${DMG_SRC}/Applications"
DMG_PATH="dist/Token-Lite-macos-${ARCH}.dmg"
rm -f "$DMG_PATH"
hdiutil create -volname "Token Lite" -srcfolder "$DMG_SRC" -ov -format UDZO "$DMG_PATH" >/dev/null
rm -rf "$DMG_SRC"

ls -lh "$TAR_PATH" "$DMG_PATH"
