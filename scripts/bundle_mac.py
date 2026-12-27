#!/usr/bin/env python3
"""Builds Rust-View.app from the release binary.

Usage: python3 scripts/bundle_mac.py [--out DIR] [--no-build] [--release]
Default output: tesztelni/build/Rust-View Dev.app in the development repository,
target/bundle/ in the public one (a local test build with its own name and bundle id, so it
is not mixed up with an installed Rust-View).
--release builds the real Rust-View.app (used for releases), without the developer options;
the local test build has them (cargo feature dev-tools, for the automated checks).
"""

import argparse
import plistlib
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The development repository keeps the Rust project in dev/; the public one at the top.
IS_DEV_REPO = (ROOT / "dev" / "Cargo.toml").exists()
DEV = ROOT / "dev" if IS_DEV_REPO else ROOT
DEFAULT_OUT = ROOT / "tesztelni" / "build" if IS_DEV_REPO else ROOT / "target" / "bundle"
BUNDLE_ID = "com.2six.rustview"
APP_NAME = "Rust-View"
DEV_BUNDLE_ID = BUNDLE_ID + ".dev"
DEV_APP_NAME = APP_NAME + " Dev"
ICON = ROOT / "assets" / "icon" / "Rust-View.icns"
# Only a binary built with the dev-tools feature contains this (src/main.rs).
DEV_TOOLS_MARKER = b"RUSTVIEW-DEV-TOOLS-BUILD-1"


def cargo_version() -> str:
    text = (DEV / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    return match.group(1) if match else "0.0.0"


def info_plist(version: str, name: str, bundle_id: str) -> dict:
    return {
        "CFBundleName": name,
        "CFBundleDisplayName": name,
        "CFBundleIdentifier": bundle_id,
        "CFBundleExecutable": "rust-view",
        "CFBundlePackageType": "APPL",
        "CFBundleIconFile": "Rust-View.icns",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "CFBundleInfoDictionaryVersion": "6.0",
        "LSMinimumSystemVersion": "11.0",
        "NSHighResolutionCapable": True,
        "LSApplicationCategoryType": "public.app-category.photography",
        "CFBundleDocumentTypes": [
            {
                "CFBundleTypeName": "Image",
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                "LSItemContentTypes": ["public.image"],
            },
            {
                "CFBundleTypeName": "Movie",
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                "LSItemContentTypes": ["public.movie", "public.audio"],
            },
            # A folder can be opened with Rust-View ("Open With", the Dock icon); the
            # Finder stays the default for folders.
            {
                "CFBundleTypeName": "Folder",
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                "LSItemContentTypes": ["public.folder"],
            },
        ],
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--release", action="store_true", help="real name and bundle id")
    args = parser.parse_args()
    name = APP_NAME if args.release else DEV_APP_NAME
    bundle_id = BUNDLE_ID if args.release else DEV_BUNDLE_ID

    if not args.no_build:
        cmd = ["cargo", "build", "--release", "--locked"]
        if not args.release:
            cmd += ["--features", "dev-tools"]
        subprocess.run(cmd, cwd=DEV, check=True)

    binary = DEV / "target" / "release" / "rust-view"
    if not binary.exists():
        print(f"Missing binary: {binary}", file=sys.stderr)
        return 1
    has_dev_tools = DEV_TOOLS_MARKER in binary.read_bytes()
    if args.release and has_dev_tools:
        print("The binary has the developer options (dev-tools): "
              "build it without them, or leave out --no-build.", file=sys.stderr)
        return 1
    if not args.release and not has_dev_tools:
        print("Warning: the binary has no developer options; "
              "the automated checks will not work with it.", file=sys.stderr)

    args.out.mkdir(parents=True, exist_ok=True)
    app = args.out / f"{name}.app"
    if app.exists():
        shutil.rmtree(app)
    macos_dir = app / "Contents" / "MacOS"
    macos_dir.mkdir(parents=True)
    (app / "Contents" / "Resources").mkdir()
    if ICON.exists():
        shutil.copy2(ICON, app / "Contents" / "Resources" / ICON.name)
    else:
        print(f"Warning: no icon at {ICON}", file=sys.stderr)
    shutil.copy2(binary, macos_dir / "rust-view")
    with open(app / "Contents" / "Info.plist", "wb") as f:
        plistlib.dump(info_plist(cargo_version(), name, bundle_id), f)

    subprocess.run(["codesign", "--force", "--deep", "--sign", "-", str(app)], check=True)
    lsregister = (
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/"
        "LaunchServices.framework/Support/lsregister"
    )
    subprocess.run([lsregister, "-f", str(app)], check=False)
    print(app)
    return 0


if __name__ == "__main__":
    sys.exit(main())
