<p align="center"><b>HUN:</b> <a href="#magyar">Magyar leírás lentebb ↓</a></p>

<p align="center">
  <img src="assets/about-banner.png" alt="Rust-View" width="600">
</p>

<p align="center">
  <a href="https://github.com/raam989/rust-view/releases/latest"><img src="assets/badges/download-macos.svg" alt="Download for macOS" height="64"></a>
  &nbsp;
  <img src="assets/badges/download-windows.svg" alt="Windows: coming soon" height="64">
  &nbsp;
  <img src="assets/badges/download-linux.svg" alt="Linux: coming soon" height="64">
</p>
<!--
  When the Windows / Linux builds are out, replace the grey badges above with these:
  <a href="https://github.com/raam989/rust-view/releases/latest"><img src="assets/badges/download-windows-active.svg" alt="Download for Windows" height="64"></a>
  <a href="https://github.com/raam989/rust-view/releases/latest"><img src="assets/badges/download-linux-active.svg" alt="Download for Linux" height="64"></a>
-->

<p align="center">
  Version 1.1 · macOS 11 or newer (Apple Silicon) · Free and open source (MIT)
</p>

<p align="center">
  <a href="https://rustyard.store/apps/rust-view/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard"></a>
</p>

# Rust-View

A fast image viewer and simple editor in the spirit of IrfanView. It opens photos in a blink,
pages through a folder without waiting, and keeps the everyday tools at hand. Written in Rust,
with an English, Hungarian and German interface.

More about the app: [raam989.github.io](https://raam989.github.io/apps/rust-view/)

## Highlights

- **Instant viewing.** The first image is on screen in about 0.2 s, and paging is immediate
  thanks to preloading and a GPU texture cache. Esc closes it, the arrow keys or Space page.
- **Opens almost anything.** JPEG, PNG, HEIC, AVIF, WebP, GIF and APNG animation, TIFF, SVG,
  EXR, HDR and more. Videos and music play in the same window.
- **Editing without a second app.** Crop (lossless for JPEG), rotate, straighten, resize,
  draw, add text, pixelate faces or plates, retouch spots, with multi-step undo.
- **Sort out a shoot.** Mark favourites and rejects with one key, compare two pictures side by
  side, then move the rejects to the Trash together.
- **Built for big folders.** Thumbnail grid, batch convert and rename, file search, EXIF date
  and IPTC editing, slideshow.

## Screenshots

<table>
  <tr>
    <td width="33%" align="center"><a href="assets/screenshots/viewer.jpg"><img src="assets/screenshots/viewer.jpg" alt="Viewer with folder slider and info panel"></a><br><sub>Viewer with folder slider and info panel</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/compare.jpg"><img src="assets/screenshots/compare.jpg" alt="Two pictures side by side"></a><br><sub>Two pictures side by side</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/grid.jpg"><img src="assets/screenshots/grid.jpg" alt="Thumbnail grid with favourites and rejects"></a><br><sub>Thumbnail grid with favourites and rejects</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><a href="assets/screenshots/pixelate.jpg"><img src="assets/screenshots/pixelate.jpg" alt="Pixelate a turned area"></a><br><sub>Pixelate a turned area</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/adjust.jpg"><img src="assets/screenshots/adjust.jpg" alt="Colour corrections, tool panel on top"></a><br><sub>Colour corrections, tool panel on top</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/watermark.jpg"><img src="assets/screenshots/watermark.jpg" alt="Text watermark"></a><br><sub>Text watermark</sub></td>
  </tr>
</table>
<p align="center"><sub>Sample photos: <a href="https://www.pexels.com">pexels.com</a></sub></p>

<details>
<summary><b>All features</b></summary>

- **Viewer:** zoom and pan, full screen, EXIF orientation, ICC colour profiles, sorting and
  filtering, the folder is watched for changes, keep zoom while paging, folder slider, always
  on top.
- **Choosing pictures:** favourites and pictures marked for the Trash (saved as an XMP rating),
  showing only one kind, side by side comparison with linked zoom.
- **Animation and video:** control bar with frame stepping, seeking and looping for animations,
  save a frame as PNG, playback speed from 0.1x to 4x.
- **Formats:** JPEG (libjpeg-turbo), PNG, GIF, WebP and APNG animation, BMP, TIFF, ICO, TGA,
  PNM, QOI, HDR, EXR, DDS, SVG/SVGZ, HEIC and AVIF; icons from EXE/DLL/ICL files. Video and
  audio playback with libmpv.
- **Editor:** crop, rotate and flip, straighten, resize, multi-step undo, save and save as
  JPEG, PNG, WebP, TIFF or BMP; tool panel on the left or across the top.
- **Drawing and retouch:** brush, line, arrow, shapes, text, pixelate, blur, clone stamp, spot
  removal, eraser, colour picker, guide grid.
- **Effects:** grayscale, sepia, negative, auto levels, colour corrections, sharpen, blur,
  colour depth, text or image watermark.
- **Files:** move to Trash with undo, rename, copy or move to a folder, copy the image or its
  path, open a picture from the clipboard, reveal in Finder, recent files and folders,
  favourite folders.
- **Thumbnails and metadata:** thumbnail grid with multi-select, info panel, EXIF date
  editing, IPTC editing.
- **Batch and search:** batch convert and rename with patterns, auto-rotate by EXIF, file
  search.
- **More:** slideshow, screenshots (full screen, window, area, timer), printing, default
  image viewer setting, built-in help with every shortcut, a notice when a new version is out.

</details>

## Install on Mac

1. Download `Rust-View-…-Mac.dmg` from the
   [latest release](https://github.com/raam989/rust-view/releases/latest).
2. Open it and drag **Rust-View** into **Applications**.
3. Before the first start, open Terminal and run this once:

   ```bash
   xattr -cr /Applications/Rust-View.app
   ```

Then start Rust-View as any other app.

**Why the command?** The app is not notarized by Apple (that needs a paid developer account),
so macOS blocks it on the first start ("Apple could not verify Rust-View is free of malware…",
or "damaged"), and System Settings offers no "Open Anyway" button for it. The command removes
the download mark from Rust-View only, which tells macOS that you trust it. Repeat it after
installing a new version.

<details>
<summary><b>Install with a script instead</b></summary>

Download `install_mac.sh` from the same page too, keep both files in your Downloads folder, and
run:

```bash
bash ~/Downloads/install_mac.sh
```

It copies the app to Applications, replaces an older version, runs the command above and starts
the app.

</details>

**Video and audio** need libmpv: `brew install mpv` ([Homebrew](https://brew.sh)). Images
work without it.

**Screenshots** ask for the Screen Recording permission on first use; restart the app after
allowing it.

**Windows and Linux** versions are on the way.

<details>
<summary><b>Keyboard shortcuts</b></summary>

The full list is in the app: **Help** menu or **F1**.

| Key | Action |
|---|---|
| → / ← / Space | next / previous image |
| + / − / 0 | zoom in / out / fit ↔ 1:1 |
| Enter or F | full screen |
| Esc | close |
| E or double click | editor |
| T | thumbnail grid |
| K / X | favourite / marked for the Trash |
| D | compare two pictures (Tab switches sides) |
| Z | keep zoom while paging |
| ↑ / ↓ (animation) | faster / slower |
| P , . (animation) | pause, previous / next frame |
| I | info panel |
| B | batch window |
| W / ⇧W | slideshow window / start at once |
| C | screenshot |
| R / L / H / V | rotate / flip |
| G (editor) | guide grid |
| Del or ⌘⌫ | move to Trash (⌘Z undoes it) |
| F2 / F7 / F8 | rename / move / copy |
| ⌘O / ⌘S / ⌘⇧S / ⌘P | open / save / save as / print |
| ⌘V | open the picture or file on the clipboard |
| ⌘F | file search |
| ⌘, | settings |
| F1 or ⌘? | help |

</details>

## Privacy

Rust-View collects nothing. Once a day it asks GitHub whether a newer release exists (a plain
request to `api.github.com`); nothing about you or your files is sent.

<details>
<summary><b>Build from source</b></summary>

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

</details>

## Support

Rust-View is free. If you like it, you can [buy me a coffee](https://ko-fi.com/twosix989).

## License

MIT, © 2026 2six. See [LICENSE](LICENSE). The libraries built into the app keep their own
licenses: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

<br>

---

<br>

# Magyar

<p><b>EN:</b> <a href="#rust-view">English description above ↑</a></p>

Gyors képnézegető és egyszerű képszerkesztő az IrfanView szellemében. Egy szempillantás alatt
megnyitja a fotókat, várakozás nélkül lapoz a mappában, és kéznél vannak a mindennapi
eszközök. Rustban készült, a felülete angol, magyar és német.

Bővebben az appról: [raam989.github.io](https://raam989.github.io/hu/apps/rust-view/)

**Letöltés:** [legfrissebb Mac verzió](https://github.com/raam989/rust-view/releases/latest)
(macOS 11 vagy újabb, Apple Silicon). A Windows és Linux verzió készül.

## A legfontosabbak

- **Azonnali nézegetés.** Az első kép kb. 0,2 mp alatt a képernyőn van, a lapozás azonnali
  (előtöltés és GPU textúra-gyorsítótár). Esc bezárja, a nyilak vagy a szóköz lapoznak.
- **Szinte mindent megnyit.** JPEG, PNG, HEIC, AVIF, WebP, GIF és APNG animáció, TIFF, SVG,
  EXR, HDR és még sok más. A videók és a zene ugyanabban az ablakban szólnak.
- **Szerkesztés külön program nélkül.** Vágás (JPEG-nél veszteségmentesen), forgatás,
  kiegyenesítés, átméretezés, rajzolás, szöveg, arcok vagy rendszámok kikockázása, retus,
  többlépéses visszavonás.
- **Válogatás gyorsan.** Egy gombbal jelölhető a kedvenc és a törlésre szánt kép, két kép
  egymás mellett összehasonlítható, a törlésre jelöltek pedig együtt mennek a Kukába.
- **Nagy mappákhoz is.** Bélyegkép rács, kötegelt konvertálás és átnevezés, fájlkeresés, EXIF
  dátum és IPTC szerkesztés, diavetítés.

## Képernyőképek

<table>
  <tr>
    <td width="33%" align="center"><a href="assets/screenshots/viewer.jpg"><img src="assets/screenshots/viewer.jpg" alt="Nézegető mappa-csúszkával és info panellel"></a><br><sub>Nézegető mappa-csúszkával és info panellel</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/compare.jpg"><img src="assets/screenshots/compare.jpg" alt="Két kép egymás mellett"></a><br><sub>Két kép egymás mellett</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/grid.jpg"><img src="assets/screenshots/grid.jpg" alt="Bélyegkép rács, kedvencek és törlésre jelöltek"></a><br><sub>Bélyegkép rács, kedvencek és törlésre jelöltek</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><a href="assets/screenshots/pixelate.jpg"><img src="assets/screenshots/pixelate.jpg" alt="Elforgatott terület kikockázása"></a><br><sub>Elforgatott terület kikockázása</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/adjust.jpg"><img src="assets/screenshots/adjust.jpg" alt="Színkorrekció, felső eszközpanel"></a><br><sub>Színkorrekció, felső eszközpanel</sub></td>
    <td width="33%" align="center"><a href="assets/screenshots/watermark.jpg"><img src="assets/screenshots/watermark.jpg" alt="Szöveges vízjel"></a><br><sub>Szöveges vízjel</sub></td>
  </tr>
</table>
<p align="center"><sub>A mintafotók forrása: <a href="https://www.pexels.com">pexels.com</a></sub></p>

<details>
<summary><b>Összes funkció</b></summary>

- **Nézegető:** nagyítás és mozgatás, teljes képernyő, EXIF szerinti felállítás, ICC
  színprofilok, rendezés és szűrés, a mappa változásait is követi, nagyítás megtartása
  lapozáskor, mappa-csúszka, mindig felül.
- **Válogatás:** kedvencek és törlésre jelölt képek (XMP értékelésként mentve), szűrés
  jelölés szerint, két kép összehasonlítása együtt mozgó nagyítással.
- **Animáció és videó:** vezérlősáv kockaléptetéssel, csúszkával és ismétléssel az
  animációkhoz, kocka mentése PNG-be, lejátszási sebesség 0,1x és 4x között.
- **Formátumok:** JPEG (libjpeg-turbo), PNG, GIF, WebP és APNG animáció, BMP, TIFF, ICO, TGA,
  PNM, QOI, HDR, EXR, DDS, SVG/SVGZ, HEIC és AVIF; ikonok EXE/DLL/ICL fájlokból. Videó és hang
  lejátszása libmpv-vel.
- **Szerkesztő:** vágás, forgatás és tükrözés, kiegyenesítés, átméretezés, többlépéses
  visszavonás, mentés és mentés másként JPEG, PNG, WebP, TIFF vagy BMP formátumba;
  az eszközpanel balra vagy felülre tehető.
- **Rajzolás és retus:** ecset, vonal, nyíl, alakzatok, szöveg, kikockázás, elmosás, klónozó
  bélyegző, folteltávolítás, radír, színszedő, segédrács.
- **Hatások:** szürkeárnyalat, szépia, negatív, automatikus szintek, színkorrekció, élesítés,
  elmosás, színmélység, szöveges vagy képes vízjel.
- **Fájlok:** Kukába helyezés visszavonással, átnevezés, másolás vagy áthelyezés mappába, a kép
  vagy az útvonala a vágólapra, kép megnyitása a vágólapról, megjelenítés a Finderben,
  legutóbbi fájlok és mappák, kedvenc mappák.
- **Bélyegképek és metaadatok:** bélyegkép rács többes kijelöléssel, info panel, EXIF dátum
  és IPTC adatok szerkesztése.
- **Kötegek és keresés:** kötegelt konvertálás és átnevezés névmintával, automatikus forgatás
  EXIF szerint, fájlkeresés.
- **És még:** diavetítés, képernyőkép (teljes képernyő, ablak, terület, időzítő), nyomtatás,
  beállítható alapértelmezett képnézegetőnek, beépített súgó minden billentyűvel, jelzés, ha új
  verzió jelent meg.

</details>

## Telepítés Macre

1. Töltsd le a `Rust-View-…-Mac.dmg` fájlt a
   [legfrissebb kiadásból](https://github.com/raam989/rust-view/releases/latest).
2. Nyisd meg, és húzd a **Rust-View**-t az **Alkalmazások** (Applications) mappába.
3. Az első indítás előtt nyisd meg a Terminált, és futtasd le ezt egyszer:

   ```bash
   xattr -cr /Applications/Rust-View.app
   ```

Ezután úgy indul, mint bármelyik másik app.

**Miért kell a parancs?** Az appot nem hitelesítette az Apple (ehhez fizetős fejlesztői fiók
kell), ezért a macOS első indításkor letiltja ("Az Apple nem tudta ellenőrizni, hogy a(z)
„Rust-View” mentes…", vagy "sérült"), és a Rendszerbeállításokban sincs hozzá "Megnyitás
mindenképp" gomb. A parancs csak a Rust-View-ról veszi le a letöltés jelölését, ezzel jelzed a
macOS-nek, hogy megbízol benne. Új verzió telepítése után ismételd meg.

<details>
<summary><b>Telepítés scripttel</b></summary>

Ugyanonnan töltsd le az `install_mac.sh` fájlt is, mindkettő maradjon a Letöltések mappában, majd
futtasd:

```bash
bash ~/Downloads/install_mac.sh
```

Bemásolja az appot az Alkalmazások mappába, lecseréli a régi verziót, lefuttatja a fenti
parancsot, és elindítja az appot.

</details>

**Videóhoz és hanghoz** libmpv kell: `brew install mpv` ([Homebrew](https://brew.sh)). A
képek nélküle is működnek.

**Képernyőkép** készítésekor az első alkalommal képernyőfelvételi engedélyt kér; az engedélyezés
után indítsd újra az appot.

**Windows és Linux** verzió készül.

A billentyűparancsok teljes listája az appban van: **Súgó** menü vagy **F1**.

## Adatvédelem

A Rust-View semmit nem gyűjt. Naponta egyszer megkérdezi a GitHubot, van-e újabb kiadás (egy
egyszerű kérés az `api.github.com` felé); rólad és a fájljaidról semmi nem megy ki.

## Támogatás

A Rust-View ingyenes. Ha tetszik, [meghívhatsz egy kávéra](https://ko-fi.com/twosix989).

## Licenc

MIT, © 2026 2six. Lásd: [LICENSE](LICENSE). Az appba épített könyvtárak saját licence
érvényes: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
