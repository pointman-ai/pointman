#!/usr/bin/env python3
"""Both apps' icons and logo images, from the brand system's outlined SVGs (route B, thread 7991).

    python3 ios/Tools/brand-assets.py [~/Documents/youtube/board-docs/brand/route-b/system]

Needs inkscape. Writes:
- the iOS icon: logo/pointman-app-icon.svg, full bleed, 1024, opaque;
- the Mac icons: the same art in the macOS shape (an 824 rounded square inset 100 on the 1024 canvas, as
  the icons before it), 16 to 1024; the 16 and 32 use mark-small's dots (README §2: below 24 px);
- BrandWordmark, BrandLockup and BrandLockupStacked in both catalogs: the outlined SVGs without their
  background, day (Ember lead, Ink) and night (First Light, Snow) as appearance variants, kept as vectors.
"""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SYSTEM = Path(sys.argv[1] if len(sys.argv) > 1 else "~/Documents/youtube/board-docs/brand/route-b/system").expanduser()
CATALOGS = [ROOT / "ios/MessageBoard/Assets.xcassets", ROOT / "macos/MessageBoardMac/Assets.xcassets"]
LOGOS = {"BrandWordmark": "wordmark", "BrandLockup": "lockup-horizontal", "BrandLockupStacked": "lockup-stacked"}
INFO = {"author": "xcode", "version": 1}

# mark-small in the icon's frame: the mark's box (top 229.61, 576.78 tall, centred) with mark-small's
# dots, radii 3.9 : 3.1 : 2.75 and light 100 / 88 / 68% (logo/pointman-mark-small-night.svg, scaled)
SMALL_DOTS = (
    '<circle cx="512" cy="317.11" r="87.5" fill="#FFD9B8"/>'
    '<circle cx="388.57" cy="530.92" r="69.56" fill="#F2F2F7" fill-opacity="0.88"/>'
    '<circle cx="635.43" cy="530.92" r="69.56" fill="#F2F2F7" fill-opacity="0.88"/>'
    '<circle cx="265.14" cy="744.67" r="61.72" fill="#F2F2F7" fill-opacity="0.68"/>'
    '<circle cx="758.86" cy="744.67" r="61.72" fill="#F2F2F7" fill-opacity="0.68"/>'
)


def render(svg: str, size: int, out: Path, opaque: bool = False):
    with tempfile.NamedTemporaryFile("w", suffix=".svg", delete=False) as f:
        f.write(svg)
    subprocess.run(["inkscape", f.name, "--export-type=png", f"--export-filename={out}",
                    f"--export-width={size}", f"--export-height={size}"], check=True, capture_output=True)
    Path(f.name).unlink()
    if opaque:   # the App Store refuses an icon with an alpha channel
        subprocess.run(["magick", out, "-background", "#03040A", "-alpha", "remove", "-alpha", "off", out], check=True)


def icons():
    art = (SYSTEM / "logo/pointman-app-icon.svg").read_text()
    render(art, 1024, CATALOGS[0] / "AppIcon.appiconset/icon-1024.png", opaque=True)

    inner = re.search(r"<svg[^>]*>(.*)</svg>", art, re.S).group(1)
    inner = re.sub(r"<title>.*?</title>", "", inner)
    small = re.sub(r"(<circle [^>]*/>)+", SMALL_DOTS, inner)
    mac = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">'
           '<clipPath id="shape"><rect x="100" y="100" width="824" height="824" rx="185.4"/></clipPath>'
           '<g clip-path="url(#shape)"><g transform="translate(100 100) scale(0.8046875)">{}</g></g></svg>')
    for size in (16, 32, 64, 128, 256, 512, 1024):
        render(mac.format(small if size <= 32 else inner), size, CATALOGS[1] / f"AppIcon.appiconset/icon-{size}.png")


def logos():
    for name, file in LOGOS.items():
        images = []
        for variant, dark in (("day", False), ("night", True)):
            svg = (SYSTEM / f"logo/pointman-{file}-{variant}.svg").read_text()
            svg, n = re.subn(r'<rect x="[-.\d]+" y="[-.\d]+" width="[.\d]+" height="[.\d]+" fill="#[0-9A-F]{6}"/>', "", svg, count=1)
            assert n == 1, f"{file}-{variant}: no background to take out"
            image = {"filename": f"{file}-{variant}.svg", "idiom": "universal"}
            if dark:
                image = {"appearances": [{"appearance": "luminosity", "value": "dark"}], **image}
            images.append((image, svg))
        for catalog in CATALOGS:
            folder = catalog / f"{name}.imageset"
            folder.mkdir(exist_ok=True)
            for old in folder.glob("*.svg"):
                old.unlink()
            for image, svg in images:
                (folder / image["filename"]).write_text(svg)
            contents = {"images": [i for i, _ in images], "info": INFO,
                        "properties": {"preserves-vector-representation": True}}
            (folder / "Contents.json").write_text(json.dumps(contents, indent=2) + "\n")


icons()
logos()
