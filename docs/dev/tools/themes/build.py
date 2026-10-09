"""Build the theme gallery: every built-in theme's scene, drawn as the apps draw it, on one page with
nothing to fetch (for Spacesheep, or to open from disk):

    python docs/dev/tools/themes/build.py [--out DIR]

It inlines toml.js, scene.js, themes/schema.toml and every themes/<id>.toml into gallery.html and
writes DIR/themes/index.html (DIR defaults to docs/dev/tools/out, as the dev docs' build.py).
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent.parent.parent


def page() -> str:
    themes = sorted(p for p in (REPO / "themes").glob("*.toml") if p.name != "schema.toml")
    # inlined into a <script>: a "</" in a file would end it
    files = json.dumps([[p.name, p.read_text()] for p in themes], ensure_ascii=False).replace("</", "<\\/")
    schema = json.dumps((REPO / "themes" / "schema.toml").read_text(), ensure_ascii=False).replace("</", "<\\/")
    html = (HERE / "gallery.html").read_text()
    for marker, value in [("/*TOML_JS*/", (HERE / "toml.js").read_text()), ("/*SCENE_JS*/", (HERE / "scene.js").read_text()),
                          ("/*THEMES_JSON*/", files), ("/*SCHEMA_TEXT*/", schema)]:
        assert marker in html, marker
        html = html.replace(marker, value, 1)
    return html


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", type=Path, default=HERE.parent / "out")
    args = ap.parse_args()
    out = args.out / "themes" / "index.html"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(page())
    print(out)


if __name__ == "__main__":
    main()
