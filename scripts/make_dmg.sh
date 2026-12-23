#!/bin/bash
# Packs Rust-View.app into a compressed disk image with an Applications shortcut, so the app
# can be dragged into Applications, and the install notes (scripts/dmg/READ ME FIRST.txt).
# Uses the system's hdiutil (no extra tool).
#
#   bash scripts/make_dmg.sh path/to/Rust-View.app [output.dmg]
# Default output: Rust-View-<version>-Mac.dmg next to the app (version from its Info.plist).

set -euo pipefail

APP="${1:?usage: make_dmg.sh path/to/Rust-View.app [output.dmg]}"
APP="${APP%/}"
if [ ! -d "$APP/Contents/MacOS" ]; then
    echo "Not an app bundle: $APP"
    exit 1
fi

VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
NAME="$(basename "$APP" .app)"
OUT="${2:-$(dirname "$APP")/$NAME-$VERSION-Mac.dmg}"

README="$(cd "$(dirname "$0")" && pwd)/dmg/READ ME FIRST.txt"
if [ ! -f "$README" ]; then
    echo "Missing install notes: $README"
    exit 1
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

# ditto keeps the code signature and extended attributes intact.
ditto "$APP" "$STAGE/$NAME.app"
ln -s /Applications "$STAGE/Applications"
cp "$README" "$STAGE/"

rm -f "$OUT"
hdiutil create -volname "$NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$OUT" >/dev/null
hdiutil verify "$OUT" >/dev/null
echo "$OUT"
