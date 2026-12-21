#!/usr/bin/env python3
"""Generates the test images into tesztelni/kepek/ (public repository: test-images/kepek/).
Needs Pillow; HEIC/AVIF/colour profiles need macOS (sips), videos need ffmpeg.

Usage: python3 scripts/make_test_images.py [--only SET[,SET]] [--force]
Sets: koteg, foto, foto-sor, formatumok, nagy, exif-forgatas, atlatszo, animalt, heic, szinprofil, videok, hibas, sok-fajl, unicode-nevek, foto
Existing files are kept unless --force is given.
"""

import argparse
import random
import sys
from pathlib import Path

try:
    from PIL import Image, ImageDraw, ImageFilter
except ImportError:
    print("Pillow is required: python3 -m pip install Pillow", file=sys.stderr)
    sys.exit(1)

ROOT = Path(__file__).resolve().parent.parent
# The development repository keeps test material in tesztelni/, the public one in test-images/.
DATA = ROOT / "tesztelni" if (ROOT / "dev" / "Cargo.toml").exists() else ROOT / "test-images"
OUT = DATA / "kepek"
SEED = 1234


def photo_like(width: int, height: int, seed: int = SEED) -> Image.Image:
    """Smooth gradients + shapes + fine noise: compresses like a real photo."""
    rng = random.Random(seed)
    small = Image.new("RGB", (32, 24))
    small.putdata([(rng.randrange(256), rng.randrange(256), rng.randrange(256)) for _ in range(32 * 24)])
    img = small.resize((width, height), Image.BICUBIC)
    draw = ImageDraw.Draw(img)
    for _ in range(60):
        x, y = rng.randrange(width), rng.randrange(height)
        r = rng.randrange(width // 40, width // 8)
        color = (rng.randrange(256), rng.randrange(256), rng.randrange(256))
        draw.ellipse((x - r, y - r, x + r, y + r), outline=color, width=max(2, width // 400))
    noise = Image.effect_noise((width, height), 24).convert("RGB")
    return Image.blend(img, noise, 0.12).filter(ImageFilter.SMOOTH)


def save(img: Image.Image, path: Path, force: bool, **kwargs) -> None:
    if path.exists() and not force:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path, **kwargs)
    print(f"  {path.relative_to(ROOT)}  ({path.stat().st_size / 1e6:.1f} MB)")


def make_foto(force: bool) -> None:
    # About 5 MB JPEG, like a typical camera photo: the startup benchmark image.
    save(photo_like(6000, 4000), OUT / "foto" / "foto-6000x4000.jpg", force, quality=96)
    save(photo_like(4032, 3024, SEED + 1), OUT / "foto" / "foto-4032x3024.jpg", force, quality=90)


def make_foto_sor(force: bool) -> None:
    # 30 camera-sized photos (12 MP): the paging benchmark folder.
    d = OUT / "foto-sor"
    if d.exists() and len(list(d.glob("*.jpg"))) >= 30 and not force:
        return
    for i in range(1, 31):
        save(photo_like(4032, 3024, SEED + 100 + i), d / f"IMG_{i:04d}.jpg", True, quality=90)


def make_formatumok(force: bool) -> None:
    base = photo_like(1200, 800)
    rgba = base.convert("RGBA")
    d = OUT / "formatumok"
    save(base, d / "kep.jpg", force, quality=90)
    save(base, d / "kep-progressive.jpg", force, quality=90, progressive=True)
    save(rgba, d / "kep.png", force)
    save(base.convert("P", palette=Image.ADAPTIVE), d / "kep.gif", force)
    save(base, d / "kep.bmp", force)
    save(rgba, d / "kep.webp", force, quality=85)
    save(rgba, d / "kep-lossless.webp", force, lossless=True)
    save(base, d / "kep.tiff", force, compression="tiff_lzw")
    # Real icons hold 32-bit RGBA images (an RGB PNG inside an ICO is non-standard).
    save(rgba.resize((256, 256)), d / "kep.ico", force)
    save(base, d / "kep.tga", force)
    save(base, d / "kep.ppm", force)
    save(base.convert("L"), d / "kep-szurke.png", force)
    save(base.convert("L"), d / "kep-szurke.jpg", force)
    save(base.convert("CMYK"), d / "kep-cmyk.jpg", force, quality=90)
    save(base, d / "kep.qoi", force)
    save(rgba, d / "kep.dds", force, pixel_format="DXT5")  # image crate: DXT1/3/5 only
    save(base.convert("L"), d / "kep.pgm", force)
    make_hdr(base, d / "kep.hdr", force)
    make_exr(d / "kep.png", d / "kep.exr", force)
    make_svgs(d, force)


def make_hdr(img: Image.Image, path: Path, force: bool) -> None:
    """Radiance HDR, flat (uncompressed) RGBE scanlines, from sRGB pixels made linear."""
    if path.exists() and not force:
        return
    import math

    w, h = img.size
    out = bytearray(f"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {h} +X {w}\n".encode())
    for r, g, b in getattr(img, "get_flattened_data", img.getdata)():
        lin = [((c / 255 + 0.055) / 1.055) ** 2.4 if c > 10 else c / 255 / 12.92 for c in (r, g, b)]
        top = max(lin)
        if top < 1e-32:
            out += bytes(4)
            continue
        mant, exp = math.frexp(top)
        scale = mant * 256 / top
        out += bytes([int(c * scale) for c in lin] + [exp + 128])
    path.write_bytes(bytes(out))
    print(f"  {path.relative_to(ROOT)}")


def sips(args: list, src: Path, path: Path) -> bool:
    """One conversion with macOS sips. Some machines (e.g. CI virtual machines) lack an
    encoder (AVIF): then the file is skipped, and the tests that need it skip on CI."""
    import subprocess

    try:
        subprocess.run(["sips", *args, str(src), "--out", str(path)], check=True, capture_output=True)
    except subprocess.CalledProcessError:
        print(f"  (sips could not make {path.name}: skipped)")
        return False
    print(f"  {path.relative_to(ROOT)}")
    return True


def make_exr(src: Path, path: Path, force: bool) -> None:
    """OpenEXR through macOS sips (skipped on other systems)."""
    if path.exists() and not force:
        return
    import shutil
    import subprocess

    if shutil.which("sips") is None:
        print("  (no sips: kep.exr skipped)")
        return
    sips(["-s", "format", "exr"], src, path)
    return
    print(f"  {path.relative_to(ROOT)}")


def make_heic(force: bool) -> None:
    """HEIC and AVIF through macOS sips (skipped elsewhere): plain, EXIF-rotated, Display P3."""
    import shutil
    import subprocess

    if shutil.which("sips") is None:
        print("  (no sips: heic set skipped)")
        return
    d = OUT / "heic"
    d.mkdir(parents=True, exist_ok=True)
    p3 = "/System/Library/ColorSync/Profiles/Display P3.icc"
    jobs = (
        ("kep.heic", OUT / "formatumok" / "kep.png", ["-s", "format", "heic"]),
        ("kep.avif", OUT / "formatumok" / "kep.png", ["-s", "format", "avif"]),
        ("orientacio-6.heic", OUT / "exif-forgatas" / "orientacio-6.jpg", ["-s", "format", "heic"]),
        ("kep-p3.heic", OUT / "formatumok" / "kep.png", ["-m", p3, "-s", "format", "heic"]),
    )
    for name, src, args in jobs:
        path = d / name
        if path.exists() and not force:
            continue
        sips(args, src, path)


def make_szinprofil(force: bool) -> None:
    """The same picture converted to other color spaces, profile embedded (macOS sips)."""
    import shutil
    import subprocess

    if shutil.which("sips") is None:
        print("  (no sips: szinprofil set skipped)")
        return
    d = OUT / "szinprofil"
    d.mkdir(parents=True, exist_ok=True)
    profiles = Path("/System/Library/ColorSync/Profiles")
    jobs = (
        ("p3.jpg", "formatumok/kep.jpg", "Display P3.icc"),
        ("adobe-rgb.jpg", "formatumok/kep.jpg", "AdobeRGB1998.icc"),
        ("p3.png", "formatumok/kep.png", "Display P3.icc"),
        ("adobe-rgb.tiff", "formatumok/kep.tiff", "AdobeRGB1998.icc"),
        ("srgb-profillal.jpg", "formatumok/kep.jpg", "sRGB Profile.icc"),
    )
    for name, src, profile in jobs:
        path = d / name
        if path.exists() and not force:
            continue
        sips(["-m", str(profiles / profile)], OUT / src, path)


def make_videok(force: bool) -> None:
    """Short test videos and sounds (ffmpeg's test pattern with a running clock)."""
    import shutil
    import subprocess

    if shutil.which("ffmpeg") is None:
        print("  (no ffmpeg: videok set skipped)")
        return
    d = DATA / "videok"
    d.mkdir(parents=True, exist_ok=True)
    src = ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=12",
           "-f", "lavfi", "-i", "sine=frequency=440:duration=12"]
    jobs = (
        ("klip.mp4", src + ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]),
        ("klip.mov", src + ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]),
        ("klip.mkv", src + ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "flac"]),
        ("klip.webm", src + ["-c:v", "libvpx-vp9", "-b:v", "1M", "-c:a", "libopus"]),
        ("klip.avi", src + ["-c:v", "mpeg4", "-q:v", "5", "-c:a", "mp3"]),
        ("klip.m4v", src + ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]),
        # A phone video held upright: stored landscape, rotation in the metadata.
        # (-display_rotation is an input option: copy klip.mp4 with the rotation added.)
        ("allo-telefon.mp4", ["-display_rotation", "90", "-i", str(d / "klip.mp4"), "-t", "5",
                               "-c", "copy"]),
        ("hang.mp3", ["-f", "lavfi", "-i", "sine=frequency=330:duration=10", "-c:a", "libmp3lame"]),
        ("hang.flac", ["-f", "lavfi", "-i", "sine=frequency=330:duration=10"]),
        ("hang.wav", ["-f", "lavfi", "-i", "sine=frequency=330:duration=10"]),
        ("hang.m4a", ["-f", "lavfi", "-i", "sine=frequency=330:duration=10", "-c:a", "aac"]),
        ("hibas.mp4", None),
    )
    for name, args in jobs:
        path = d / name
        if path.exists() and not force:
            continue
        if args is None:
            path.write_bytes(b"\x00\x00\x00\x18ftypmp42" + bytes(200))  # header only
        else:
            subprocess.run(["ffmpeg", "-y", "-loglevel", "error", *args, str(path)], check=True)
        print(f"  {path.relative_to(ROOT)}")


SVG_SHAPES = """<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300" viewBox="0 0 400 300">
  <defs><linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#ff7a00"/><stop offset="1" stop-color="#7a3cff"/></linearGradient></defs>
  <rect x="10" y="10" width="380" height="280" rx="24" fill="url(#g)"/>
  <circle cx="200" cy="150" r="90" fill="#ffffff" fill-opacity="0.6"/>
  <path d="M120 220 L200 70 L280 220 Z" fill="none" stroke="#202020" stroke-width="6"/>
</svg>
"""

SVG_TEXT = """<svg xmlns="http://www.w3.org/2000/svg" width="500" height="160">
  <rect width="500" height="160" fill="#f4f4f4"/>
  <text x="250" y="95" font-family="Helvetica, Arial, sans-serif" font-size="44" text-anchor="middle" fill="#c03030">Árvíztűrő SVG</text> <!-- unicode sample -->
</svg>
"""


def make_svgs(d: Path, force: bool) -> None:
    import gzip

    for name, data in (
        ("kep.svg", SVG_SHAPES.encode()),
        ("kep-szoveg.svg", SVG_TEXT.encode()),
        ("kep.svgz", gzip.compress(SVG_SHAPES.encode())),
        ("ikon-24.svg", SVG_SHAPES.replace('width="400" height="300"', 'width="24" height="18"').encode()),
    ):
        path = d / name
        if path.exists() and not force:
            continue
        path.write_bytes(data)
        print(f"  {path.relative_to(ROOT)}")


def make_nagy(force: bool) -> None:
    save(photo_like(12000, 8000, SEED + 2), OUT / "nagy" / "nagy-12000x8000.jpg", force, quality=90)
    save(photo_like(20000, 2000, SEED + 3), OUT / "nagy" / "panorama-20000x2000.jpg", force, quality=90)


def make_exif(force: bool) -> None:
    base = Image.new("RGB", (600, 400), (240, 240, 240))
    draw = ImageDraw.Draw(base)
    draw.rectangle((200, 60, 260, 340), fill=(30, 30, 30))
    draw.rectangle((200, 60, 420, 120), fill=(30, 30, 30))
    draw.rectangle((200, 170, 360, 230), fill=(30, 30, 30))
    # The pixel data is transformed so that applying the EXIF orientation shows an upright "F".
    inverse = {
        1: [],
        2: [Image.FLIP_LEFT_RIGHT],
        3: [Image.ROTATE_180],
        4: [Image.FLIP_TOP_BOTTOM],
        5: [Image.TRANSPOSE],
        6: [Image.ROTATE_90],
        7: [Image.TRANSVERSE],
        8: [Image.ROTATE_270],
    }
    for orientation, ops in inverse.items():
        img = base
        for op in ops:
            img = img.transpose(op)
        exif = Image.Exif()
        exif[0x0112] = orientation
        save(img, OUT / "exif-forgatas" / f"orientacio-{orientation}.jpg", force, quality=90, exif=exif)


def make_atlatszo(force: bool) -> None:
    img = Image.new("RGBA", (800, 600), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    draw.ellipse((100, 100, 500, 500), fill=(255, 80, 40, 255))
    draw.rectangle((350, 200, 750, 550), fill=(40, 120, 255, 128))
    d = OUT / "atlatszo"
    save(img, d / "alfa.png", force)
    save(img, d / "alfa.webp", force, lossless=True)
    save(img.convert("P"), d / "atlatszo.gif", force, transparency=0)


def make_animalt(force: bool) -> None:
    frames = []
    for i in range(24):
        frame = Image.new("RGB", (320, 240), (20, 20, 30))
        ImageDraw.Draw(frame).ellipse((10 + i * 12, 90, 70 + i * 12, 150), fill=(255, 200, 0))
        frames.append(frame)
    d = OUT / "animalt"
    for name, kwargs in (("anim.gif", {}), ("anim.webp", {}), ("anim.png", {})):
        path = d / name
        if path.exists() and not force:
            continue
        d.mkdir(parents=True, exist_ok=True)
        frames[0].save(path, save_all=True, append_images=frames[1:], duration=40, loop=0, **kwargs)
        print(f"  {path.relative_to(ROOT)}")


def make_hibas(force: bool) -> None:
    d = OUT / "hibas"
    d.mkdir(parents=True, exist_ok=True)
    good = OUT / "formatumok" / "kep.jpg"
    if not good.exists():
        make_formatumok(force)
    data = good.read_bytes()
    files = {
        "ures.jpg": b"",
        "csonka.jpg": data[: len(data) // 3],
        "csak-fejlec.png": b"\x89PNG\r\n\x1a\n",
        "szoveg.jpg": b"this is not an image\n",
        "rossz-kiterjesztes.png": data,  # a JPEG with a .png name: should still open
    }
    for name, content in files.items():
        path = d / name
        if force or not path.exists():
            path.write_bytes(content)
            print(f"  {path.relative_to(ROOT)}")


def make_sok_fajl(force: bool) -> None:
    d = OUT / "sok-fajl"
    if d.exists() and any(d.iterdir()) and not force:
        return
    d.mkdir(parents=True, exist_ok=True)
    base = photo_like(400, 300)
    for i in range(1, 2001):
        img = base.rotate(i % 360)
        img.save(d / f"kep{i}.jpg", quality=70)
    print(f"  {d.relative_to(ROOT)}/  (2000 files)")


def make_unicode(force: bool) -> None:
    base = photo_like(640, 480)
    d = OUT / "unicode-nevek"
    for name in ("árvíztűrő tükörfúrógép.jpg", "Größe.jpg", "日本語の写真.jpg", "emoji 😀🌄.jpg", "szóköz  dupla.jpg"):  # unicode sample
        save(base, d / name, force, quality=85)


def make_fajlmuveletek(force: bool) -> None:
    import os
    import shutil
    import time

    d = OUT / "fajlmuveletek"
    if d.exists() and not force:
        return
    shutil.rmtree(d, ignore_errors=True)
    (d / "cel").mkdir(parents=True)
    now = time.time()
    # Names, dates and sizes in different orders, to check sorting.
    for i, (size, age_days) in enumerate([(1600, 3), (2400, 1), (1200, 5), (2000, 2), (1800, 4)], start=1):
        path = d / f"foto-{i:02d}.jpg"
        save(photo_like(size, size * 3 // 4, SEED + 300 + i), path, True, quality=88)
        os.utime(path, (now - age_days * 86400, now - age_days * 86400))
    # 1001 x 751: not a multiple of 16, lossless rotation asks what to do.
    save(photo_like(1001, 751, SEED + 400), d / "ferde-meret.jpg", True, quality=90)
    shutil.copy(OUT / "exif-forgatas" / "orientacio-6.jpg", d / "allo-exif6.jpg")
    shutil.copy(OUT / "atlatszo" / sorted(os.listdir(OUT / "atlatszo"))[0], d / "atlatszo.png")
    clip = ROOT / "tesztelni" / "videok" / "klip.mp4"
    if clip.exists():
        shutil.copy(clip, d / "klip.mp4")
    print(f"  {d.relative_to(ROOT)} ready")


def make_szerkesztes(force: bool) -> None:
    import os
    import shutil

    d = OUT / "szerkesztes"
    if d.exists() and not force:
        return
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    # Camera data in EXIF, to check that saving keeps it (Finder: Get Info).
    exif = Image.Exif()
    exif[0x010F] = "Rust-View Test"  # Make
    exif[0x0110] = "Camera M5"  # Model
    exif[0x0132] = "2024:06:01 12:00:00"  # DateTime
    save(photo_like(4000, 3000, SEED + 500), d / "foto.jpg", True, quality=92, exif=exif)
    # 1001 x 751: not a multiple of 16, a lossless turn asks (trim or re-encode).
    save(photo_like(1001, 751, SEED + 501), d / "ferde-meret.jpg", True, quality=90)
    shutil.copy(OUT / "exif-forgatas" / "orientacio-6.jpg", d / "allo-exif6.jpg")
    shutil.copy(OUT / "atlatszo" / sorted(os.listdir(OUT / "atlatszo"))[0], d / "atlatszo.png")
    shutil.copy(OUT / "nagy" / "nagy-12000x8000.jpg", d / "nagy.jpg")
    heic = OUT / "heic"
    if heic.exists():
        first = sorted(p for p in os.listdir(heic) if p.lower().endswith(".heic"))
        if first:
            shutil.copy(heic / first[0], d / "telefon.heic")
    print(f"  {d.relative_to(ROOT)} ready")


def make_rajzolas(force: bool) -> None:
    import random
    import shutil

    from PIL import ImageDraw, ImageFilter

    d = OUT / "rajzolas"
    if d.exists() and not force:
        return
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    save(photo_like(4000, 3000, SEED + 600), d / "foto.jpg", True, quality=92)
    # Smooth skin-like gradient with dark spots: for the spot healing brush.
    rnd = random.Random(SEED + 601)
    spots = Image.linear_gradient("L").resize((2000, 1500)).convert("RGB")
    spots = Image.merge(
        "RGB",
        [c.point(lambda v, k=k: int(150 + v * k)) for c, k in zip(spots.split(), (0.35, 0.25, 0.2))],
    )
    draw = ImageDraw.Draw(spots)
    for _ in range(14):
        x, y, r = rnd.randint(150, 1850), rnd.randint(150, 1350), rnd.randint(5, 18)
        draw.ellipse((x - r, y - r, x + r, y + r), fill=(60, 40, 35))
    spots = spots.filter(ImageFilter.GaussianBlur(1.5))
    save(spots, d / "foltok.jpg", True, quality=92)
    # Grey JPEG: colours painted on it must stay colours after saving.
    save(photo_like(1600, 1200, SEED + 602).convert("L"), d / "szurke.jpg", True, quality=90)
    # 16-bit PNG: saving gives a notice (written with 8 bits per channel).
    deep = Image.linear_gradient("L").resize((1024, 768)).convert("I")
    deep = deep.point(lambda v: v * 257).convert("I;16")
    save(deep, d / "melyseg-16bit.png", True)
    # A very long name (250 bytes): saving and the .orig copy must still work.
    long_name = "hosszu-" + "é" * 119 + ".jpg"  # unicode sample
    save(photo_like(800, 600, SEED + 603), d / long_name, True, quality=90)
    print(f"  {d.relative_to(ROOT)} ready")


def make_hatasok(force: bool) -> None:
    import shutil

    from PIL import ImageDraw, ImageFilter

    d = OUT / "hatasok"
    if d.exists() and not force:
        return
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    # Photo-like, 4000x3000: every effect, and the watermark's position.
    save(photo_like(4000, 3000, SEED + 700), d / "foto.jpg", True, quality=92)
    # Dull, low contrast photo: auto levels and contrast have something to do.
    dull = photo_like(2400, 1600, SEED + 701).point(lambda v: 90 + v // 3)
    save(dull, d / "szurke-fako.jpg", True, quality=92)
    # Slightly soft photo with a sharp edge pattern: sharpen shows well on it.
    soft = photo_like(2400, 1600, SEED + 702).filter(ImageFilter.GaussianBlur(2.5))
    ImageDraw.Draw(soft).rectangle((300, 300, 900, 700), outline=(255, 255, 255), width=4)
    save(soft, d / "puha.jpg", True, quality=92)
    # Smooth gradients: colour depth with and without dithering (banding, seams).
    w, h = 1600, 900
    grad = Image.new("RGB", (w, h))
    row = Image.linear_gradient("L").rotate(90, expand=True).resize((w, 1))
    colors = [(255, 0, 0), (0, 160, 255), (255, 220, 0)]
    for i in range(3):
        band = Image.merge("RGB", [row.point(lambda v, c=c: v * c // 255) for c in colors[i]])
        grad.paste(band.resize((w, h // 3)), (0, i * (h // 3)))
    save(grad, d / "atmenet.png", True)
    gray = Image.linear_gradient("L").rotate(90, expand=True).resize((1200, 700))
    save(gray, d / "szurke-atmenet.png", True)
    # Transparent PNG: the effects must leave the alpha alone.
    alpha = Image.new("RGBA", (1200, 800), (0, 0, 0, 0))
    ad = ImageDraw.Draw(alpha)
    ad.ellipse((150, 100, 750, 700), fill=(255, 90, 40, 255))
    ad.rectangle((500, 300, 1050, 700), fill=(40, 120, 255, 160))
    save(alpha, d / "atlatszo.png", True)
    # A small logo with a soft transparent edge: the image watermark.
    logo = Image.new("RGBA", (400, 160), (0, 0, 0, 0))
    ld = ImageDraw.Draw(logo)
    ld.rounded_rectangle((4, 4, 395, 155), radius=40, fill=(20, 20, 20, 200), outline=(255, 255, 255, 255), width=6)
    ld.ellipse((40, 40, 120, 120), fill=(255, 200, 0, 255))
    ld.rectangle((150, 60, 360, 100), fill=(255, 255, 255, 230))
    save(logo, d / "logo.png", True)
    print(f"  {d.relative_to(ROOT)} ready")


def make_koteg(force: bool) -> None:
    import shutil
    import time
    import os

    d = OUT / "koteg"
    if d.exists() and not force:
        return
    shutil.rmtree(d, ignore_errors=True)
    for sub in ("nyar/tenger", "nyar/hegy", "tel", "forgatott", "vegyes", ".rejtett"):
        (d / sub).mkdir(parents=True)
    now = time.time()
    n = 0
    for sub, count in (("", 4), ("nyar/tenger", 4), ("nyar/hegy", 4), ("tel", 4)):
        for i in range(1, count + 1):
            n += 1
            path = d / sub / f"nyaralas_{i:02d}.jpg"
            save(photo_like(1600, 1200, SEED + 500 + n), path, True, quality=88)
            os.utime(path, (now - n * 86400 * 20, now - n * 86400 * 20))
    # The same file name in two subfolders (clash on rename and on search).
    save(photo_like(1200, 900, SEED + 600), d / "nyar" / "tenger" / "IMG_0001.jpg", True, quality=88)
    save(photo_like(1200, 900, SEED + 601), d / "nyar" / "hegy" / "IMG_0001.jpg", True, quality=88)
    # A file in a hidden folder: the search must skip it.
    save(photo_like(800, 600, SEED + 602), d / ".rejtett" / "nyaralas_rejtett.jpg", True, quality=88)
    for o in (3, 6, 8):
        shutil.copy(OUT / "exif-forgatas" / f"orientacio-{o}.jpg", d / "forgatott" / f"forgatott-{o}.jpg")
    img = Image.new("RGBA", (400, 300), (0, 0, 0, 0))
    ImageDraw.Draw(img).ellipse((50, 50, 350, 250), fill=(255, 80, 40, 200))
    save(img, d / "vegyes" / "alfa.png", True)
    frames = []
    for i in range(12):
        frame = Image.new("RGB", (240, 160), (20, 20, 30))
        ImageDraw.Draw(frame).ellipse((8 + i * 14, 50, 48 + i * 14, 90), fill=(255, 200, 0))
        frames.append(frame)
    frames[0].save(d / "vegyes" / "anim.gif", save_all=True, append_images=frames[1:], duration=60, loop=0)
    print(f"  {(d / 'vegyes' / 'anim.gif').relative_to(ROOT)}")
    for clip in sorted((ROOT / "tesztelni" / "videok").glob("*.mp4"))[:1]:
        shutil.copy(clip, d / "vegyes" / clip.name)
    print(f"  {d.relative_to(ROOT)} ready")


SETS = {
    "foto": make_foto,
    "foto-sor": make_foto_sor,
    "formatumok": make_formatumok,
    "nagy": make_nagy,
    "exif-forgatas": make_exif,
    "atlatszo": make_atlatszo,
    "animalt": make_animalt,
    "heic": make_heic,
    "szinprofil": make_szinprofil,
    "videok": make_videok,
    "hibas": make_hibas,
    "sok-fajl": make_sok_fajl,
    "unicode-nevek": make_unicode,
    "fajlmuveletek": make_fajlmuveletek,  # after exif-forgatas and atlatszo (copies from them)
    "szerkesztes": make_szerkesztes,  # after exif-forgatas, atlatszo, nagy, heic
    "rajzolas": make_rajzolas,
    "hatasok": make_hatasok,
    "koteg": make_koteg,  # after exif-forgatas and videok (copies from them)
}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", help="comma separated set names")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()
    names = args.only.split(",") if args.only else list(SETS)
    for name in names:
        if name not in SETS:
            print(f"Unknown set: {name}", file=sys.stderr)
            return 1
        print(name)
        SETS[name](args.force)
    return 0


if __name__ == "__main__":
    sys.exit(main())
