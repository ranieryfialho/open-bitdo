#!/usr/bin/env bash
# Builds dist/open-bitdo-$VERSION-$ARCH.AppImage from target/release.
# Needs appimagetool on PATH, or set APPIMAGETOOL=/path/to/appimagetool.
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="${VERSION:?set VERSION}"
ARCH="${ARCH:-$(uname -m)}"
APPID=io.github.ranieryfialho.OpenBitDo
TOOL="${APPIMAGETOOL:-appimagetool}"
APPDIR=packaging/appimage/AppDir

rm -rf "$APPDIR"
install -Dm755 target/release/open-bitdo "$APPDIR/usr/bin/open-bitdo"
install -Dm755 target/release/o8          "$APPDIR/usr/bin/o8"
install -Dm644 packaging/desktop/$APPID.desktop      "$APPDIR/usr/share/applications/$APPID.desktop"
install -Dm644 packaging/desktop/$APPID.metainfo.xml "$APPDIR/usr/share/metainfo/$APPID.appdata.xml"
install -Dm644 packaging/icons/$APPID.svg            "$APPDIR/usr/share/icons/hicolor/scalable/apps/$APPID.svg"
# appimagetool wants the desktop file and icon at the AppDir root.
cp "$APPDIR/usr/share/applications/$APPID.desktop" "$APPDIR/"
cp "$APPDIR/usr/share/icons/hicolor/scalable/apps/$APPID.svg" "$APPDIR/"
# The thumbnail file managers show must be a PNG.
cp packaging/icons/$APPID.png "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/open-bitdo" "$@"
RUN
chmod +x "$APPDIR/AppRun"

mkdir -p dist
# fontconfig/xkbcommon/EGL come from the host, like any desktop app.
ARCH="$ARCH" "$TOOL" --no-appstream "$APPDIR" "dist/open-bitdo-$VERSION-$ARCH.AppImage"
