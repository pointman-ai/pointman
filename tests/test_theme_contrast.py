"""Every theme file reads (MB-381, thread 5827): the scheme's text, the accent and the highlight on each of
the sky's stops and on a card (the surface over each stop), code on a card, a terminal's colours on its
background and a badge's text on the accent, at WCAG's 4.5:1 (comments 3:1); a pinned post's pin and edge on the
sky, a card and its own tint at 3:1, and text on that tint at 4.5:1 (MB-624). Each check takes its worst
stop. Today's themes that fall short are listed in KNOWN with their ratios and kept as they are."""

import tomllib
from pathlib import Path

import pytest

THEMES = Path(__file__).resolve().parent.parent / "themes"
FILES = sorted(p for p in THEMES.glob("*.toml") if p.name != "schema.toml")

AA = 4.5
COMMENT = 3.0
# a pinned post's pin and edge (MB-624): marks, not text, so WCAG's 3:1 for parts of the interface; over its tint,
# the theme's pinned at Tokens.swift's Fill.pinned
MARK = 3.0
PINNED_TINT = 0.10

# Apple's system colours, (light, dark), for files that use "system.<name>" (docs/dev/themes.md)
SYSTEM = {
    "red": ("#FF3B30", "#FF453A"), "orange": ("#FF9500", "#FF9F0A"), "yellow": ("#FFCC00", "#FFD60A"),
    "green": ("#34C759", "#30D158"), "mint": ("#00C7BE", "#63E6E2"), "teal": ("#30B0C7", "#40C8E0"),
    "cyan": ("#32ADE6", "#64D2FF"), "blue": ("#007AFF", "#0A84FF"), "indigo": ("#5856D6", "#5E5CE6"),
    "purple": ("#AF52DE", "#BF5AF2"), "pink": ("#FF2D55", "#FF375F"), "brown": ("#A2845E", "#AC8E68"),
    "gray": ("#8E8E93", "#8E8E93"),
}

# Today's themes (MB-380's files, from Looks.swift and Syntax.swift) below the line, kept as they are:
# (theme, check) and its ratio. A new shortfall, or one that gets worse, fails; one that passes now comes
# off the list.
KNOWN = {
    ("dusk", "accent on sky"): 4.34,
    ("dusk", "accent on surface"): 3.66,
    ("dusk", "highlight on sky"): 4.01,
    ("dusk", "highlight on surface"): 3.38,
    ("dusk", "syntax.keyword on surface"): 3.66,
    ("dusk", "syntax.string on surface"): 4.34,
    ("dusk", "syntax.number on surface"): 3.72,
    ("dusk", "syntax.comment on surface"): 2.27,
    ("dusk", "syntax.function on surface"): 3.38,
    ("dusk", "syntax.key on surface"): 3.55,
    ("dusk", "syntax.added on surface"): 4.34,
    ("dusk", "syntax.removed on surface"): 2.80,
    ("aurora", "syntax.removed on surface"): 4.15,
    ("loft", "accent on surface"): 3.78,
    ("loft", "highlight on sky"): 4.36,
    ("loft", "highlight on surface"): 3.50,
    ("loft", "syntax.keyword on surface"): 3.78,
    ("loft", "syntax.string on surface"): 4.06,
    ("loft", "syntax.number on surface"): 3.36,
    ("loft", "syntax.comment on surface"): 1.98,
    ("loft", "syntax.type on surface"): 3.50,
    ("loft", "syntax.function on surface"): 3.46,
    ("loft", "syntax.key on surface"): 2.79,
    ("loft", "syntax.added on surface"): 4.06,
    ("loft", "syntax.removed on surface"): 2.56,
    ("catppuccin-latte", "accent on sky"): 4.09,
    ("catppuccin-latte", "accent on surface"): 4.45,
    ("catppuccin-latte", "highlight on sky"): 2.40,
    ("catppuccin-latte", "highlight on surface"): 2.62,
    ("catppuccin-latte", "syntax.keyword on surface"): 4.45,
    ("catppuccin-latte", "syntax.string on surface"): 2.75,
    ("catppuccin-latte", "syntax.number on surface"): 2.45,
    ("catppuccin-latte", "syntax.type on surface"): 2.15,
    ("catppuccin-latte", "syntax.function on surface"): 4.04,
    ("catppuccin-latte", "syntax.key on surface"): 2.62,
    ("catppuccin-latte", "syntax.added on surface"): 2.75,
    ("catppuccin-latte", "syntax.removed on surface"): 4.46,
    ("catppuccin-frappe", "accent on surface"): 4.30,
    ("catppuccin-frappe", "syntax.keyword on surface"): 4.30,
    ("catppuccin-frappe", "syntax.number on surface"): 4.45,
    ("catppuccin-frappe", "syntax.function on surface"): 4.10,
    ("catppuccin-frappe", "syntax.removed on surface"): 3.57,
    # brand v2's Night (MB-800): white on its blue is 4.5 for the badges and the pill, and no blue can also reach 4.5 on a
    # card over black (#0F0F0F: the two ratios multiply to at most 19.2). Blue text on a night card is only ever a link.
    ("night", "accent on surface"): 4.26,
}


def rgba(value: str, dark: bool) -> tuple[float, float, float, float]:
    """A theme colour as 0–1 channels with alpha."""
    if value.startswith("system."):
        value = SYSTEM[value.removeprefix("system.")][dark]
    h = value.removeprefix("#")
    alpha = int(h[6:8], 16) / 255 if len(h) == 8 else 1.0
    return int(h[0:2], 16) / 255, int(h[2:4], 16) / 255, int(h[4:6], 16) / 255, alpha


def over(top: tuple, under: tuple) -> tuple[float, float, float, float]:
    """`top` drawn over an opaque `under`."""
    a = top[3]
    return tuple(top[i] * a + under[i] * (1 - a) for i in range(3)) + (1.0,)


def luminance(c: tuple) -> float:
    def lin(v: float) -> float:
        return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4
    return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])


def ratio(fg: tuple, bg: tuple) -> float:
    """WCAG's contrast ratio of `fg` (alpha drawn over `bg`) on an opaque `bg`."""
    a, b = luminance(over(fg, bg)), luminance(bg)
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


def checks(theme: dict) -> list[tuple[str, float, float]]:
    """(what, its worst ratio, the least it may be) for every check that applies to a theme."""
    dark = theme["theme"]["scheme"] == "dark"
    col = lambda v: rgba(v, dark)  # noqa: E731
    sky, hues = theme["sky"], theme["hues"]
    stops = [over(col(s["color"]), (0.0, 0.0, 0.0, 1.0) if dark else (1.0, 1.0, 1.0, 1.0)) for s in sky["stops"]]
    cards = [over(col(sky["surface"]), s) for s in stops]
    out = []

    def worst(what: str, fg: str, grounds: list, least: float = AA) -> None:
        out.append((what, min(ratio(col(fg), g) for g in grounds), least))

    text = "#FFFFFF" if dark else "#000000"
    for name, value in (("text", text), ("accent", hues["accent"]), ("highlight", hues["highlight"])):
        worst(f"{name} on sky", value, stops)
        worst(f"{name} on surface", value, cards)
    for key, value in theme.get("syntax", {}).items():
        worst(f"syntax.{key} on surface", value, cards, COMMENT if key == "comment" else AA)
    if terminal := theme.get("terminal"):
        ground = [col(terminal["background"])]
        worst("terminal foreground", terminal["foreground"], ground)
        for i, value in enumerate(terminal.get("palette", [])):
            if i in (1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14):
                worst(f"terminal palette {i}", value, ground)
    worst("ink on accent", hues.get("ink", "#FFFFFF"), [over(col(hues["accent"]), s) for s in stops])
    pinned = hues.get("pinned", hues.get("warm", "system.orange"))
    tinted = [over(col(pinned)[:3] + (PINNED_TINT,), g) for g in stops + cards]
    worst("pinned on sky", pinned, stops, MARK)
    worst("pinned on surface", pinned, cards, MARK)
    worst("pinned on its tint", pinned, tinted, MARK)
    worst("text on the pinned tint", text, tinted)
    return out


def load(path: Path) -> dict:
    with path.open("rb") as f:
        return tomllib.load(f)


def test_there_are_themes():
    assert FILES, f"no theme files in {THEMES}"


@pytest.mark.parametrize("path", FILES, ids=[p.stem for p in FILES])
def test_theme_reads(path: Path):
    theme = load(path)
    tid = theme["theme"]["id"]
    short = []
    for what, got, least in checks(theme):
        known = KNOWN.get((tid, what))
        if got >= least:
            assert known is None, f"{tid}: {what} passes now ({got:.2f}:1): take it off KNOWN"
        elif known is None or got < known - 0.02:
            short.append(f'    ("{tid}", "{what}"): {got:.2f},  # needs {least}')
    assert not short, f"{path.name} falls short:\n" + "\n".join(short)


def test_known_themes_are_there():
    """Each KNOWN entry names a theme file there is (once MB-380's are in) and a check it has."""
    ids = {load(p)["theme"]["id"]: p for p in FILES}
    for tid, what in KNOWN:
        if tid in ids:
            assert what in {c[0] for c in checks(load(ids[tid]))}, f"KNOWN has ({tid!r}, {what!r}): no such check"
