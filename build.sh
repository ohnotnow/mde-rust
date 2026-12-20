#!/usr/bin/env bash
#
# build.sh: compile the app and assemble an ad-hoc signed build/MDERust.app.
#
# Usage:  ./build.sh
#         open build/MDERust.app
#
set -euo pipefail

APP_NAME="MDERust"
BIN_NAME="mde-rust"
APP="build/${APP_NAME}.app"
ICON_SRC="mde-rust-icon.png"
ICONSET="build/AppIcon.iconset"

cd "$(dirname "$0")"

echo "==> Compiling (release)"
cargo build --release

echo "==> Assembling ${APP}"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

# install(1) writes a fresh file each time. Overwriting a signed binary in place
# with cp gets it killed at launch on macOS.
install -m 755 "target/release/${BIN_NAME}" "$APP/Contents/MacOS/${BIN_NAME}"
install -m 644 bundle/Info.plist "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
# The command-line helper travels inside the app, so an update brings its own copy.
install -m 755 scripts/mde "$APP/Contents/Resources/mde"
# So do the licences of the Zed themes that are built into the app.
mkdir -p "$APP/Contents/Resources/licences"
for licence in themes/zed/*/LICENSE; do
    family="$(basename "$(dirname "$licence")")"
    install -m 644 "$licence" "$APP/Contents/Resources/licences/zed-theme-${family}.txt"
done

# The app icon: macOS wants one .icns holding the image at each of these sizes.
echo "==> Building icon from ${ICON_SRC}"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

echo "==> Ad-hoc signing"
codesign --force --sign - "$APP"

# Nudge Finder and the Dock into noticing a changed icon.
touch "$APP"

echo "==> Done: open $APP"
