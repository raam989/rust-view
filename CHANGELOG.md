# Changelog

## 1.1.0 (2026-12-27)

Sorting out photos, comparing them, and getting around faster.

New:

- Favourites and pictures marked for the Trash: `K` and `X` mark the picture (or the selection
  in the grid). Show only one kind, then move the marked ones to the Trash together, with undo.
  Marks are saved as a standard XMP rating, in the JPEG itself or in an `.xmp` file next to
  other formats.
- Compare two pictures side by side (`D`). Zoom and pan move them together, or separately with
  the chain button; `Tab` or a click switches sides.
- Keep zoom while paging (`Z`): the next pictures show the same spot at the same size.
- Folder slider on the info bar: jump anywhere in a big folder.
- Open a folder (menu, drag and drop, Dock icon), recent files and folders, favourite folders,
  and a File menu on the Mac. The recent list can be switched off in Settings.
- Animation bar for GIF, WebP and APNG: play, step, seek, loop, speed from 0.1x to 4x, and save
  the visible frame as a PNG. Videos and music have the speed setting too.
- Open the picture or file on the clipboard with `⌘V` (Mac).
- Always on top, from the right-click or the Window menu.
- The editor's tool panel can be on the left or across the top, with new icons, and it adapts
  to narrow windows.
- Pixelate and blur: the selection can be turned with the round handle (Shift: 15° steps), and
  the squares turn with it.

Changed:

- Full screen on the Mac hides the menu bar and the Dock, and the bottom bar disappears after
  4 seconds without mouse movement.
- Copying to a folder and moving to another disk keep the file's modification date.

Fixed:

- Paging between videos of the same resolution shows the new video's picture.
- Enter and F switch full screen at the first press.
- Save As never replaces an existing file when the app completes the name with an extension.
- An outside change to the picture the app was started with is noticed.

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
