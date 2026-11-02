"""The apps' Geist and Geist Mono (ios/Fonts): static TTFs cut from the variable fonts at 400, 500, 600 and 700.

    uv run --no-project --with fonttools --with brotli python -I ios/Tools/make-fonts.py <folder with the woff2s>

Each weight keeps its family's one name (typographic family "Geist" or "Geist Mono", the weight as its style), so
SwiftUI's `.weight()`, `.bold()` and markdown's bold find the face in the family. The variable fonts are Geist 1.401
from vercel/geist-font (OFL 1.1, no reserved font name: ios/Fonts/OFL.txt).
"""

import sys
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

FAMILIES = {"Geist-Variable.woff2": "Geist", "GeistMono-Variable.woff2": "Geist Mono"}
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold", 700: "Bold"}


def cut(source: Path, family: str, weight: int, style: str, out: Path) -> Path:
    font = instancer.instantiateVariableFont(TTFont(source), {"wght": weight})
    font.flavor = None
    ps_family = family.replace(" ", "")
    ribbi = style in ("Regular", "Bold")
    version = font["name"].getDebugName(5).removeprefix("Version ")
    names = {
        1: family if ribbi else f"{family} {style}",
        2: style if ribbi else "Regular",
        3: f"{version};VRCL;{ps_family}-{style}",
        4: f"{family} {style}",
        6: f"{ps_family}-{style}",
        16: family,
        17: style,
    }
    table = font["name"]
    table.removeNames(nameID=25)  # the variations' PostScript prefix: these aren't variable
    for name_id, text in names.items():
        table.removeNames(nameID=name_id)
        table.setName(text, name_id, 3, 1, 0x409)
        table.setName(text, name_id, 1, 0, 0)
    os2 = font["OS/2"]
    os2.usWeightClass = weight
    # fsSelection: regular (bit 6) or bold (bit 5), never both; italic is never set
    os2.fsSelection = (os2.fsSelection & ~0b1100001) | (1 << 6 if style == "Regular" else 1 << 5 if style == "Bold" else 0)
    font["head"].macStyle = 1 if style == "Bold" else 0
    path = out / f"{ps_family}-{style}.ttf"
    font.save(path)
    return path


def main() -> None:
    source = Path(sys.argv[1])
    out = Path(__file__).resolve().parents[1] / "Fonts"
    out.mkdir(exist_ok=True)
    for file, family in FAMILIES.items():
        for weight, style in WEIGHTS.items():
            path = cut(source / file, family, weight, style, out)
            print(f"{path.name}: {path.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
