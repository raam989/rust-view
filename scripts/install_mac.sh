#!/bin/bash
# Rust-View installer for macOS / Rust-View telepítő Macre.
#
# Finds the newest Rust-View download (Rust-View-...-Mac.dmg, Rust-View-...-Mac.zip, the
# Actions artifact zip, or an unpacked Rust-View.app) in Downloads, copies the app to
# /Applications and removes the quarantine flag, so Gatekeeper does not block the app
# (it is not notarized by Apple).
#
# Run in Terminal with "bash" (a downloaded file has no execute permission):
#   bash ~/Downloads/install_mac.sh
# Another folder / másik mappa:
#   bash install_mac.sh /path/to/folder

set -eo pipefail

APP_NAME="Rust-View"
DEST="/Applications"
SRC_DIR="${1:-$HOME/Downloads}"

if [ ! -d "$SRC_DIR" ]; then
    echo "No such folder / Nincs ilyen mappa: $SRC_DIR"
    exit 1
fi

TMP="$(mktemp -d)"
MOUNT=""
cleanup() {
    if [ -n "$MOUNT" ]; then
        hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || hdiutil detach "$MOUNT" -force -quiet >/dev/null 2>&1 || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

# Candidates: unpacked .app, the Mac disk image or zip, or the GitHub artifact zip (which holds
# the Mac zip).
cands=()
while IFS= read -r -d '' f; do cands+=("$f"); done < <(
    find "$SRC_DIR" -maxdepth 3 \( \
        \( -type d -name "$APP_NAME.app" \) -o \
        \( -type f -name "$APP_NAME-[0-9]*-Mac.dmg" \) -o \
        \( -type f -name "$APP_NAME-[0-9]*-Mac.zip" \) -o \
        \( -type f -name "$APP_NAME-[0-9]*-macOS*.zip" \) \
    \) -not -path '*/__MACOSX/*' -not -path "$DEST/*" -print0 2>/dev/null)

TARGET="$DEST/$APP_NAME.app"
SUDO=""
if [ ! -w "$DEST" ]; then
    SUDO="sudo"
fi

if [ ${#cands[@]} -eq 0 ]; then
    if [ -d "$TARGET" ]; then
        echo "Already installed, removing the quarantine flag / Már telepítve, karantén jelölés le..."
        $SUDO xattr -cr "$TARGET"
        echo "Done / Kész: $TARGET"
        open "$TARGET"
        exit 0
    fi
    echo "Rust-View not found in / Nem találom itt: $SRC_DIR"
    echo "Download Rust-View-...-Mac.dmg from the Releases page and run this again."
    echo "Töltsd le a Releases oldalról a Rust-View-...-Mac.dmg fájlt, és futtasd újra."
    exit 1
fi

# Newest by modification time.
SRC="$(ls -td -- "${cands[@]}" | head -1)"
echo "Source / Forrás: $SRC"

case "$(basename "$SRC")" in
    *.app) APP_SRC="$SRC" ;;
    *.dmg)
        MOUNT="$TMP/mount"
        mkdir -p "$MOUNT"
        hdiutil attach "$SRC" -nobrowse -readonly -noautoopen -mountpoint "$MOUNT" -quiet
        APP_SRC="$MOUNT/$APP_NAME.app" ;;
    *-macOS*.zip)
        ditto -x -k "$SRC" "$TMP/outer"
        inner="$(find "$TMP/outer" -name "$APP_NAME-[0-9]*-Mac.zip" -type f | head -1)"
        if [ -z "$inner" ]; then echo "No Mac zip inside the artifact zip."; exit 1; fi
        ditto -x -k "$inner" "$TMP/app"
        APP_SRC="$TMP/app/$APP_NAME.app" ;;
    *.zip)
        ditto -x -k "$SRC" "$TMP/app"
        APP_SRC="$TMP/app/$APP_NAME.app" ;;
esac

if [ ! -d "$APP_SRC" ]; then
    echo "Could not unpack the app / Nem sikerült kicsomagolni az appot."
    exit 1
fi

if [ "$(osascript -e "application \"$APP_NAME\" is running" 2>/dev/null)" = "true" ]; then
    echo "Closing the running app / A futó app bezárása..."
    osascript -e "quit app \"$APP_NAME\"" >/dev/null 2>&1 || true
    sleep 2
fi

if [ -n "$SUDO" ]; then
    echo "Your password is needed to write to /Applications / Az íráshoz kell a jelszavad."
fi

if [ -d "$TARGET" ]; then
    echo "Replacing the old version / Régi verzió cseréje..."
    $SUDO rm -rf "$TARGET"
fi

$SUDO ditto "$APP_SRC" "$TARGET"
$SUDO xattr -cr "$TARGET"

if ! command -v mpv >/dev/null 2>&1 && [ ! -e /opt/homebrew/lib/libmpv.dylib ] && [ ! -e /usr/local/lib/libmpv.dylib ] && [ ! -e /opt/local/lib/libmpv.dylib ]; then
    echo "Note: video playback needs libmpv:  brew install mpv"
    echo "Megjegyzés: a videóhoz libmpv kell:  brew install mpv"
fi

echo "Done / Kész: $TARGET"
open "$TARGET"
