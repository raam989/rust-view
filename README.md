<p align="center">
  <img src="assets/about-banner.png" alt="Rust-View" width="600">
</p>

# Rust-View

A fast image viewer and simple editor for Mac, in the spirit of IrfanView. It opens photos
in a blink, pages through a folder without waiting, and has the everyday tools at hand:
crop, rotate, resize, draw, effects, batch convert and rename. Written in Rust, with an
interface in English, Hungarian and German.

[Magyar leírás: README.hu.md](README.hu.md)

## Features

- **Fast viewing:** the first image is on screen in about 0.2 s, paging is instant
  (preloading and a GPU texture cache). Zoom and pan, full screen, EXIF orientation, ICC
  colour profiles, sorting and filtering, and the folder is watched for changes.
- **Many formats:** JPEG (libjpeg-turbo), PNG, GIF, WebP and APNG animation, BMP, TIFF, ICO,
  TGA, PNM, QOI, HDR, EXR, DDS, SVG/SVGZ, HEIC and AVIF; icons from EXE/DLL/ICL files.
  Video and audio playback with libmpv.
- **Editor:** crop (lossless for JPEG), rotate and flip, straighten, resize, multi-step undo,
  save and save as JPEG, PNG, WebP, TIFF or BMP.
- **Drawing and retouch:** brush, line, arrow, shapes, text, pixelate, blur, clone stamp,
  spot removal, eraser, colour picker, guide grid.
- **Effects:** grayscale, sepia, negative, auto levels, colour corrections, sharpen, blur,
  colour depth, text or image watermark.
- **Files:** Trash with undo, rename, copy or move to a folder, copy the image or its path,
  reveal in Finder.
- **Thumbnails and metadata:** thumbnail grid with multi-select, info panel, EXIF date
  editing, IPTC editing.
- **Batch and search:** batch convert and rename with patterns, auto-rotate by EXIF, file
  search.
- **More:** slideshow, screenshots (full screen, window, area, timer), printing, default
  image viewer setting, built-in help with every shortcut, a notice when a new version is out.

## Download and install

Get the latest version from the [Releases page](../../releases/latest).

**Mac** (Apple Silicon, macOS 11 or newer)

1. Download `Rust-View-…-Mac.dmg` and `install_mac.sh` into your Downloads folder.
2. Open Terminal and run:

   ```bash
   bash ~/Downloads/install_mac.sh
   ```

   It copies the app to Applications, removes the quarantine flag and starts it.

Why the script? The app is not notarized by Apple (that needs a paid developer account), so
macOS would block it on the first start ("cannot be opened" or "damaged"). The script tells
macOS that you trust it. If you prefer to do it by hand: open the dmg, drag Rust-View into
Applications, then run `xattr -cr /Applications/Rust-View.app` in Terminal.

**Video and audio** need libmpv: `brew install mpv` ([Homebrew](https://brew.sh)). Images
work without it.

The screenshot feature asks for the Screen Recording permission on first use; restart the
app after allowing it.

Windows and Linux builds are not available yet.

## Keyboard

The full list is in the app: **Help** menu or **F1**. The most used ones:

| Key | Action |
|---|---|
| → / ← / Space | next / previous image |
| + / − / 0 | zoom in / out / fit ↔ 1:1 |
| Enter or F | full screen |
| E or double click | editor |
| T | thumbnail grid |
| I | info panel |
| B | batch window |
| W / ⇧W | slideshow window / start at once |
| C | screenshot |
| R / L / H / V | rotate / flip |
| G (editor) | guide grid |
| Del or ⌘⌫ | move to Trash (⌘Z undoes it) |
| F2 / F7 / F8 | rename / move / copy |
| ⌘O / ⌘S / ⌘⇧S / ⌘P | open / save / save as / print |
| ⌘F | file search |
| ⌘, | settings |
| F1 or ⌘? | help |

## Privacy

Rust-View does not collect anything. Once a day it asks GitHub whether a newer release
exists (a plain request to `api.github.com`); nothing about you or your files is sent.

## Build from source

Requirements: Rust 1.95 or newer, and `brew install cmake nasm` (libjpeg-turbo is built from
source). Optionally `brew install mpv` for video.

```bash
cargo build --release

# tests: generate the test images first (needs Pillow; videos need ffmpeg)
python3 -m pip install Pillow
python3 scripts/make_test_images.py
cargo test --release

# Rust-View.app into target/bundle/, then the disk image next to it:
python3 scripts/bundle_mac.py --release
bash scripts/make_dmg.sh target/bundle/Rust-View.app
```

## Support

Rust-View is free. If you like it, you can [buy me a coffee](https://ko-fi.com/twosix989).

## License

MIT, © 2026 2six. See [LICENSE](LICENSE). The libraries built into the app keep their own
licenses: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
