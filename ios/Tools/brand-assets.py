#!/usr/bin/env python3
"""The iPhone app's icon and logo images, from brand v2's system (route A, "Point"; MB-800).

    python3 ios/Tools/brand-assets.py [~/Documents/youtube/pointman/board-docs/brand-v2/route-a/system]

Writes:
- the iOS icon: app-icon-ios-1024.png, full bleed and opaque (the system rounds it);
- BrandLockup and BrandLockupStacked in its catalog: the outlined SVGs (no font needed), day in black and night in
  white as appearance variants, kept as vectors. Each file gets the clear space BrandLogo counts on (the space on
  each side over the logo's own height), as brand v1's files had it, so the screens that show it keep their size.
  v2 has no wordmark alone, so BrandWordmark goes.
"""
import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SYSTEM = Path(sys.argv[1] if len(sys.argv) > 1 else "~/Documents/youtube/pointman/board-docs/brand-v2/route-a/system").expanduser()
CATALOG = ROOT / "ios/MessageBoard/Assets.xcassets"
# imageset: (its files' stem, the system's file stem, clear space on each side over the logo's height)
LOGOS = {"BrandLockup": ("lockup-horizontal", "lockup", 0.3022), "BrandLockupStacked": ("lockup-stacked", "lockup-stacked", 0.1646)}
INFO = {"author": "xcode", "version": 1}


def padded(svg: str, clear: float) -> str:
    """The SVG with `clear` × its height of space on each side, 64 points tall."""
    x, y, w, h = map(float, re.search(r'viewBox="([^"]+)"', svg)[1].split())
    pad = h * clear
    width = round(64 * (w + 2 * pad) / (h + 2 * pad), 2)
    svg = re.sub(r'viewBox="[^"]+"', f'viewBox="{x - pad:.2f} {y - pad:.2f} {w + 2 * pad:.2f} {h + 2 * pad:.2f}"', svg, count=1)
    svg = re.sub(r' width="[^"]+"', f' width="{width:g}"', svg, count=1)
    return re.sub(r' height="[^"]+"', ' height="64"', svg, count=1)


def icons():
    shutil.copyfile(SYSTEM / "app-icon-ios-1024.png", CATALOG / "AppIcon.appiconset/icon-1024.png")


def logos():
    if (CATALOG / "BrandWordmark.imageset").exists():
        shutil.rmtree(CATALOG / "BrandWordmark.imageset")
    for name, (stem, source, clear) in LOGOS.items():
        folder = CATALOG / f"{name}.imageset"
        folder.mkdir(exist_ok=True)
        for old in folder.glob("*.svg"):
            old.unlink()
        for variant, colour in (("day", "black"), ("night", "white")):
            svg = (SYSTEM / f"{source}-{colour}.svg").read_text(encoding="utf-8")
            (folder / f"{stem}-{variant}.svg").write_text(padded(svg, clear), encoding="utf-8")
        contents = {
            "images": [
                {"filename": f"{stem}-day.svg", "idiom": "universal"},
                {"appearances": [{"appearance": "luminosity", "value": "dark"}], "filename": f"{stem}-night.svg",
                 "idiom": "universal"},
            ],
            "info": INFO,
            "properties": {"preserves-vector-representation": True},
        }
        (folder / "Contents.json").write_text(json.dumps(contents, indent=2) + "\n", encoding="utf-8")


icons()
logos()
