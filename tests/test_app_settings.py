"""Every key the apps keep on a device (@AppStorage, UserDefaults, the environment) is in ios/settings.toml, as a
setting or as state it lists as not one, and everything it lists is read (MB-384; docs/dev/config.md, "Settings
docs come from the code"). The Swift is read as text: a key is a literal, a constant (`Look.key`, `Self.key`, a
`let` above), or a function returning one (`Backdrop.key(theme)`)."""

import re
import tomllib
from fnmatch import fnmatchcase
from functools import cache
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SWIFT = [p for d in ("ios", "macos") for p in sorted((REPO / d).rglob("*.swift"))
         if "Tests" not in p.parent.as_posix() and "/Generated/" not in p.as_posix() and "UITests" not in p.as_posix()]
SETTINGS = tomllib.loads((REPO / "ios" / "settings.toml").read_text(encoding="utf-8"))

LIT = r'"(?:[^"\\\n]|\\.)*"'
EXPR = r"(?:[A-Za-z_][\w.]*(?:\([^()\n]*\))?|" + LIT + ")"
# a type's start, at the left edge: enum Look {, private struct X, extension Y …
TYPE = re.compile(r"^(?:@\w+\s+)*(?:(?:private|fileprivate|internal|public|final|nonisolated)\s+)*"
                  r"(?:enum|struct|class|actor|extension)\s+(\w+)", re.M)
CONST = re.compile(r"\blet\s+(\w+)\s*(?::\s*String\s*)?=\s*([^\n]*)")
FUNC = re.compile(r"\bfunc\s+(\w+)\([^)]*\)\s*->\s*String\s*\{\s*(" + LIT + r")\s*\}")
READS = [
    re.compile(r"@AppStorage\(\s*(" + EXPR + ")"),
    re.compile(r"\bAppStorage\(wrappedValue:[^,]*,\s*(" + EXPR + ")"),
    re.compile(r"(?:UserDefaults\.standard|\bdefaults|\bargs)\.(?:string|bool|integer|double|float|object|data|url|"
               r"array|stringArray|dictionary|set|removeObject)\((?:[^()\n]|\([^()\n]*\))*?forKey:\s*(" + EXPR + ")"),
    re.compile(r"processInfo\.environment\[\s*(" + LIT + r")\s*\]"),
]


def text_of(lit: str) -> str:
    """A Swift string literal's text, with each interpolation as *."""
    return re.sub(r"\\\([^)]*\)+", "*", lit[1:-1])


def constants():
    """{(type, name): [(file, line, texts)]}, and each file's (line, name, texts) for a bare name."""
    typed, local = {}, {}
    for path in SWIFT:
        src = path.read_text(encoding="utf-8")
        starts = [(m.start(), m[1]) for m in TYPE.finditer(src)]
        rel = path.relative_to(REPO).as_posix()
        for rx in (CONST, FUNC):
            for m in rx.finditer(src):
                rhs = re.sub(r"\w+\(\s*" + LIT + r"\s*\)", "", m[2])   # not NSClassFromString("XCTestCase")'s
                texts = [text_of(x) for x in re.findall(LIT, rhs)]
                if not texts:
                    continue
                owner = next((name for at, name in reversed(starts) if at < m.start()), None)
                line = src.count("\n", 0, m.start()) + 1
                typed.setdefault((owner, m[1]), []).append(texts)
                local.setdefault(rel, []).append((line, m[1], texts))
    return typed, local


def resolve(expr: str, rel: str, line: int, owner: str | None, typed, local):
    if expr.startswith('"'):
        return [text_of(expr)]
    name = re.sub(r"\(.*", "", expr)
    *qual, ident = name.split(".")
    if qual and qual[0] != "Self":
        found = typed.get((qual[-1], ident))
        return found[0] if found else None
    if qual:                                   # Self.key: the enclosing type's
        found = typed.get((owner, ident))
        return found[0] if found else None
    above = [texts for at, n, texts in local.get(rel, []) if n == ident and at <= line]
    return above[-1] if above else None        # the nearest let (or func) above it in the file


@cache
def every_read():
    return list(reads())


def reads():
    typed, local = constants()
    for path in SWIFT:
        src = path.read_text(encoding="utf-8")
        rel = path.relative_to(REPO).as_posix()
        starts = [(m.start(), m[1]) for m in TYPE.finditer(src)]
        for rx in READS:
            for m in rx.finditer(src):
                line = src.count("\n", 0, m.start()) + 1
                owner = next((name for at, name in reversed(starts) if at < m.start()), None)
                yield f"{rel}:{line}", m[1], resolve(m[1], rel, line, owner, typed, local)


def pattern(key: str) -> str:
    return re.sub(r"<[^>]*>", "*", key)


def listed():
    keys = {s["key"]: s for g in SETTINGS["group"] for s in g["setting"]}
    return keys, set(SETTINGS["unlisted"])


def known(key: str, keys, unlisted) -> bool:
    every = [pattern(k) for k in [*keys, *unlisted]]
    return pattern(key) in every if "*" in key else any(fnmatchcase(key, p) for p in every)


def test_the_scan_sees_reads():
    found = {k for _, _, ks in every_read() for k in ks or []}
    assert {"look", "lookDay", "backgroundOn.*", "notify", "terminalApp", "ganttDays", "DailiesToken",
            "panels.window.v1", "MB_TESTS_USE_PAIRED_BOARD"} <= found


def test_every_key_the_apps_read_is_listed():
    keys, unlisted = listed()
    wrong = []
    for where, expr, found in every_read():
        if found is None:
            wrong.append(f"{where}: can't tell which key {expr} is (a literal, or a let of one)")
        for key in found or []:
            if not known(key, keys, unlisted):
                wrong.append(f"{where}: reads {key!r}, which ios/settings.toml doesn't list (a setting, or [unlisted])")
    assert not wrong, "\n".join(wrong)


def test_everything_listed_is_read():
    read = {k for _, _, ks in every_read() for k in ks or []}
    keys, unlisted = listed()
    unread = [k for k in [*keys, *unlisted]
              if not any(fnmatchcase(r, pattern(k)) or r == pattern(k) for r in read)]
    assert not unread, f"in ios/settings.toml but nothing reads them: {unread}"


def test_settings_are_well_formed():
    ids = [g["id"] for g in SETTINGS["group"]]
    assert len(ids) == len(set(ids))
    for g in SETTINGS["group"]:
        assert g["title"] and g["path"] and g["setting"], g["id"]
        for s in g["setting"]:
            assert set(s) <= {"key", "type", "default", "default_doc", "values", "doc", "source", "debug",
                              "platforms", "required", "hidden"}, s["key"]
            assert s["doc"].endswith(".") and (REPO / s["source"]).is_file(), s["key"]
            assert "default" not in s or not s.get("values") or s["default"] in s["values"], s["key"]
