# Changelog

## 1.0.1 (2026-12-23)

Security and release fixes, no new features.

- Verified build: the Mac release is built and attested on GitHub Actions. Check a download
  with `gh attestation verify Rust-View-1.0.1-Mac.dmg --repo raam989/rust-view`.
- The disk image has install notes (READ ME FIRST.txt) next to the app.
- Developer options used by automated checks are no longer part of released builds (some of
  them could change files).
- Video: libmpv is loaded only from the Homebrew and MacPorts folders (/opt/homebrew/lib,
  /usr/local/lib, /opt/local/lib); the log shows which one was used.
- Command line: `--help` and `--version`, errors for unknown options, `--` before file names
  that start with a dash.

## 1.0.0 (2026-12-21)

First public release, for Mac (Apple Silicon, macOS 11 or newer).

- Viewer: fast start and paging (preloading, GPU texture cache), zoom and pan, full screen,
  EXIF orientation, ICC colour profiles, sorting, filtering, folder watching.
- Formats: JPEG, PNG, GIF/WebP/APNG animation, BMP, TIFF, ICO, TGA, PNM, QOI, HDR, EXR, DDS,
  SVG/SVGZ, HEIC/AVIF, icons from EXE/DLL/ICL; video and audio with libmpv.
- Editor: crop (lossless for JPEG), rotate, flip, straighten, resize, multi-step undo, save
  and save as (JPEG, PNG, WebP, TIFF, BMP).
- Drawing and retouch tools, effects, text and image watermark, guide grid.
- File operations with undo, thumbnail grid, info panel, EXIF date and IPTC editing.
- Batch convert and rename, auto-rotate, file search, slideshow, screenshots, printing.
- Default image viewer setting, built-in help, new version notice, About window.
- English, Hungarian and German interface.
