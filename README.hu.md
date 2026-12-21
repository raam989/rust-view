<p align="center">
  <img src="assets/about-banner.png" alt="Rust-View" width="600">
</p>

# Rust-View

Gyors képnézegető és egyszerű képszerkesztő Macre, az IrfanView szellemében. Egy szempillantás
alatt megnyitja a fotókat, várakozás nélkül lapoz a mappában, és kéznél vannak a mindennapi
eszközök: vágás, forgatás, átméretezés, rajzolás, hatások, kötegelt konvertálás és átnevezés.
Rustban készült, a felülete angol, magyar és német.

[English description: README.md](README.md)

## Funkciók

- **Gyors nézegetés:** az első kép kb. 0,2 mp alatt a képernyőn van, a lapozás azonnali
  (előtöltés és GPU textúra-gyorsítótár). Nagyítás és mozgatás, teljes képernyő, EXIF szerinti
  felállítás, ICC színprofilok, rendezés és szűrés, és a mappa változásait is követi.
- **Sok formátum:** JPEG (libjpeg-turbo), PNG, GIF, WebP és APNG animáció, BMP, TIFF, ICO,
  TGA, PNM, QOI, HDR, EXR, DDS, SVG/SVGZ, HEIC és AVIF; ikonok EXE/DLL/ICL fájlokból.
  Videó és hang lejátszása libmpv-vel.
- **Szerkesztő:** vágás (JPEG-nél veszteségmentesen), forgatás és tükrözés, kiegyenesítés,
  átméretezés, többlépéses visszavonás, mentés és mentés másként JPEG, PNG, WebP, TIFF vagy
  BMP formátumba.
- **Rajzolás és retus:** ecset, vonal, nyíl, alakzatok, szöveg, kikockázás, elmosás, klónozó
  bélyegző, folteltávolítás, radír, színszedő, segédrács.
- **Hatások:** szürkeárnyalat, szépia, negatív, automatikus szintek, színkorrekció, élesítés,
  elmosás, színmélység, szöveges vagy képes vízjel.
- **Fájlok:** Kukába helyezés visszavonással, átnevezés, másolás vagy áthelyezés mappába, a kép
  vagy az útvonala a vágólapra, megjelenítés a Finderben.
- **Bélyegképek és metaadatok:** bélyegkép rács többes kijelöléssel, info panel, EXIF dátum
  és IPTC adatok szerkesztése.
- **Kötegek és keresés:** kötegelt konvertálás és átnevezés névmintával, automatikus forgatás
  EXIF szerint, fájlkeresés.
- **És még:** diavetítés, képernyőkép (teljes képernyő, ablak, terület, időzítő), nyomtatás,
  beállítható alapértelmezett képnézegetőnek, beépített súgó minden billentyűvel, jelzés, ha új
  verzió jelent meg.

## Letöltés és telepítés

A legfrissebb verzió a [Releases oldalon](../../releases/latest) van.

**Mac** (Apple Silicon, macOS 11 vagy újabb)

1. Töltsd le a `Rust-View-…-Mac.dmg` és az `install_mac.sh` fájlt a Letöltések mappába.
2. Nyisd meg a Terminált, és futtasd:

   ```bash
   bash ~/Downloads/install_mac.sh
   ```

   Bemásolja az appot az Alkalmazások mappába, leveszi róla a karantén jelölést, és elindítja.

Miért kell a script? Az appot az Apple nem hitelesítette (ehhez fizetős fejlesztői fiók
kell), ezért a macOS az első indításkor letiltaná ("nem nyitható meg" vagy "sérült"). A script
jelzi a macOS-nek, hogy megbízol benne. Kézzel is megy: nyisd meg a dmg-t, húzd a Rust-View-t
az Alkalmazások mappába, majd a Terminálban futtasd: `xattr -cr /Applications/Rust-View.app`.

**Videóhoz és hanghoz** libmpv kell: `brew install mpv` ([Homebrew](https://brew.sh)). A
képek nélküle is működnek.

A képernyőkép funkció első használatkor a Képernyőfelvétel engedélyt kéri; az engedélyezés
után indítsd újra az appot.

Windowsra és Linuxra még nincs kész változat.

## Billentyűk

A teljes lista az appban van: **Súgó** menü vagy **F1**. A leggyakoribbak:

| Billentyű | Művelet |
|---|---|
| → / ← / Szóköz | következő / előző kép |
| + / − / 0 | nagyítás / kicsinyítés / illesztés ↔ 1:1 |
| Enter vagy F | teljes képernyő |
| E vagy dupla kattintás | szerkesztő |
| T | bélyegkép rács |
| I | info panel |
| B | kötegablak |
| W / ⇧W | diavetítés ablak / azonnali indítás |
| C | képernyőkép |
| R / L / H / V | forgatás / tükrözés |
| G (szerkesztőben) | segédrács |
| Del vagy ⌘⌫ | Kukába (⌘Z visszavonja) |
| F2 / F7 / F8 | átnevezés / áthelyezés / másolás |
| ⌘O / ⌘S / ⌘⇧S / ⌘P | megnyitás / mentés / mentés másként / nyomtatás |
| ⌘F | fájlkeresés |
| ⌘, | beállítások |
| F1 vagy ⌘? | súgó |

## Adatvédelem

A Rust-View nem gyűjt adatot. Naponta egyszer megkérdezi a GitHubot, van-e újabb kiadás
(egy sima kérés az `api.github.com` felé); rólad és a fájljaidról semmit nem küld.

## Fordítás forrásból

Kell hozzá: Rust 1.95 vagy újabb, és `brew install cmake nasm` (a libjpeg-turbo forrásból
fordul). Videóhoz `brew install mpv`.

```bash
cargo build --release

# tesztek: előbb a tesztképek (Pillow kell hozzá, a videókhoz ffmpeg)
python3 -m pip install Pillow
python3 scripts/make_test_images.py
cargo test --release

# Rust-View.app a target/bundle/ mappába, mellé a lemezkép:
python3 scripts/bundle_mac.py --release
bash scripts/make_dmg.sh target/bundle/Rust-View.app
```

## Támogatás

A Rust-View ingyenes. Ha tetszik, [meghívhatsz egy kávéra](https://ko-fi.com/twosix989).

## Licenc

MIT, © 2026 2six. Lásd: [LICENSE](LICENSE). Az appba épített könyvtárak a saját licencüket
tartják meg: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
