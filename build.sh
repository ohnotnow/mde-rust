#!/usr/bin/env bash
#
# build.sh: compile the app and assemble an ad-hoc signed build/MDERust.app.
#
# Usage:  ./build.sh            build, then: open build/MDERust.app
#         ./build.sh install    build, then move the app into ~/Applications
#         ./build.sh clean      remove build/
#
# MDE_VERSION=1.2.3 ./build.sh makes a build that calls itself 1.2.3, in the app and
# in Finder. Without it the build calls itself "dev", and is 0.1.0 to Finder.
#
# macOS lists every copy of the app it has seen in Finder's "Open with", so a copy
# left in build/ shows up there as a second MDERust. install and clean leave none.
#
set -euo pipefail

APP_NAME="MDERust"
BIN_NAME="mde-rust"
APP="build/${APP_NAME}.app"
ICON_SRC="mde-rust-icon.png"
ICONSET="build/AppIcon.iconset"
INSTALL_DIR="$HOME/Applications"
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"

cd "$(dirname "$0")"

# Removes build/ and has macOS forget the copy of the app that was in it. Forgetting
# fails when macOS never knew about the copy, which is fine.
clean() {
    rm -rf build
    "$LSREGISTER" -u "$PWD/$APP" >/dev/null 2>&1 || true
}

case "${1:-}" in
    "" | install) ;;
    clean)
        clean
        echo "==> Removed build/"
        exit 0
        ;;
    *)
        echo "usage: ./build.sh [install|clean]" >&2
        exit 64
        ;;
esac

echo "==> Compiling (release)"
cargo build --release

echo "==> Assembling ${APP}"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

# install(1) writes a fresh file each time. Overwriting a signed binary in place
# with cp gets it killed at launch on macOS.
install -m 755 "target/release/${BIN_NAME}" "$APP/Contents/MacOS/${BIN_NAME}"
install -m 644 bundle/Info.plist "$APP/Contents/Info.plist"
# The program reads MDE_VERSION as it compiles. Finder reads the version from
# Info.plist, so it goes there too and the two always agree.
if [[ -n "${MDE_VERSION:-}" ]]; then
    plutil -replace CFBundleShortVersionString -string "$MDE_VERSION" "$APP/Contents/Info.plist"
fi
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

if [[ "${1:-}" == install ]]; then
    installed="$INSTALL_DIR/$APP_NAME.app"
    echo "==> Installing $installed"
    mkdir -p "$INSTALL_DIR"
    # The copy being replaced goes to the Trash, so it can be put back.
    if [[ -e "$installed" ]]; then
        trash "$installed"
    fi
    mv "$APP" "$installed"
    clean
    # Have macOS read the new copy now, so Finder shows its version and not the old one's.
    "$LSREGISTER" -f "$installed"
    echo "==> Done: open $installed"
else
    echo "==> Done: open $APP"
fi
