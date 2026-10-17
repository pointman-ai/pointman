"""The theme gallery's JS (docs/dev/tools/themes): its checker passes every built-in theme and refuses
what themes/schema.toml's bounds refuse, and its draw holds numbers to those bounds, so values that once
hung or trapped the apps' draw (thread 5827 [6372]) finish at once. Runs in node, on a canvas that
records nothing; skipped where there's no node."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent
TOOLS = REPO / "docs" / "dev" / "tools" / "themes"

pytestmark = pytest.mark.skipif(shutil.which("node") is None, reason="no node")

BASE = 'format = 1\n[theme]\nscheme = "dark"\n[scene]\ncaption = "x"\nsky = ["#000000", "#000000"]\n'

# each once crashed or hung a draw, then the app crash-looped on it from the cache
BAD = {
    "grain seed and speed": '[[scene.layer]]\nkind = "grain"\nseed = 9223372036854775807\nspeed = 1e300',
    "grid x far off": '[[scene.layer]]\nkind = "grid"\nhorizon = 0.5\ncolor = "#FFFFFF"\nx = 1e300',
    "grid x 1e9": '[[scene.layer]]\nkind = "grid"\nhorizon = 0.5\ncolor = "#FFFFFF"\nx = 1e9',
    "pixels band": '[[scene.layer]]\nkind = "pixels"\ncolor = "#FFFFFF"\ntop = -1e30\nbottom = 1e30',
    "rain size 0": '[[scene.layer]]\nkind = "rain"\ncolor = "#FFFFFF"\nsize = 0',
    "skyline rise": '[[scene.layer]]\nkind = "skyline"\nbase = 1.0\nrise = 1e6\ncolor = "#000000"\nwindow = "#FFFFFF"',
    "flow nan": '[[scene.layer]]\nkind = "flow"\nx = nan\ny = 0.5\nrings = 3\ncolors = ["#FFFFFF"]',
    "marble far off": '[[scene.layer]]\nkind = "marble"\ncolors = ["#FFFFFF", "#000000"]\nx = 1e300\nscale = nan',
    "25 layers": "\n".join(['[[scene.layer]]\nkind = "stars"\ncount = 1'] * 25),
}

SCRIPT = r"""
const fs = require("fs");
const T = require(process.env.TOOLS + "/toml.js"), S = require(process.env.TOOLS + "/scene.js");
// a canvas that draws nothing: every method a no-op, gradients and patterns that take stops
const sink = () => new Proxy(function () {}, {
  get: (_, k) => (k === "getTransform" ? () => ({ a: 1 })
    : k === "getImageData" || k === "createImageData" ? () => ({ data: new Uint8ClampedArray(4) })
    : k === "canvas" ? {} : sink()),
  set: () => true,
  apply: () => sink(),
});
globalThis.OffscreenCanvas = class { constructor(w, h) { this.width = w; this.height = h; } getContext() { return sink(); } };
globalThis.DOMMatrix = class { translate() { return this; } scale() { return this; } };
const input = JSON.parse(fs.readFileSync(0, "utf8"));
S.useSchema(T.parse(input.schema));
const out = {};
for (const [name, text] of Object.entries(input.files)) {
  const theme = T.parse(text);
  const started = Date.now();
  for (const t of [0, 3.7, 1e6]) S.draw(sink(), 393, 528, theme, t);
  out[name] = { problems: S.check(theme), ms: Date.now() - started };
}
process.stdout.write(JSON.stringify(out));
"""


def run(files: dict[str, str]) -> dict:
    data = json.dumps({"schema": (REPO / "themes" / "schema.toml").read_text(), "files": files})
    done = subprocess.run(["node", "-e", SCRIPT], input=data, capture_output=True, text=True, timeout=120,
                          env={**os.environ, "TOOLS": str(TOOLS)})
    assert done.returncode == 0, done.stderr
    return json.loads(done.stdout)


def test_every_built_in_passes_and_draws():
    files = {p.name: p.read_text() for p in sorted((REPO / "themes").glob("*.toml")) if p.name != "schema.toml"}
    assert len(files) >= 23
    for name, got in run(files).items():
        assert got["problems"] == [], name


def test_out_of_bounds_values_are_refused_and_draw_at_once():
    got = run({name: BASE + text for name, text in BAD.items()})
    for name in BAD:
        assert got[name]["problems"], f"{name}: the checker let it through"
        assert got[name]["ms"] < 5000, f"{name}: three draws took {got[name]['ms']} ms"


def test_twenty_four_layers_are_fine():
    got = run({"24": BASE + "\n".join(['[[scene.layer]]\nkind = "stars"\ncount = 1'] * 24)})
    assert got["24"]["problems"] == []
