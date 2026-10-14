"""Every environment variable core's code reads is in server/settings.py's SETTINGS, with the default the code
gives it, and everything listed there is read (MB-384; docs/dev/config.md, "Settings docs come from the code")."""

import ast
import re
from pathlib import Path

import pytest

import messageboard
from messageboard.server import settings

SRC = Path(messageboard.__file__).resolve().parent
SKIP = {
    "env.py": "the reader itself",
    "server/settings.py": "on()'s reads are its callers', which the scan sees",
    "extensions/sdk": "the extension SDK runs in each extension's own process, not core's",
    "cloud": "api.pointman.ai is its own service, with its own settings (cloud/app.py Settings), not core's",
}


def literal(node, consts):
    """A string (or number) the node is, else None: a constant, or a module-level name for one."""
    if isinstance(node, ast.Constant) and isinstance(node.value, (str, int, float)):
        return str(node.value)
    if isinstance(node, ast.Name) and isinstance(consts.get(node.id), (str, int, float)):
        return str(consts[node.id])
    return None


def names(node, consts, parents):
    """The variable names a read's first argument can be: [names] or a regex (an f-string's), else None. A name
    is a module-level constant, or the variable of a loop around the read over a literal list or one of those."""
    if (one := literal(node, consts)) is not None:
        return [one]
    if isinstance(node, ast.Name):
        found = consts.get(node.id)
        up = node
        while (up := parents.get(up)) is not None:
            for gen in getattr(up, "generators", None) or ([up] if isinstance(up, ast.For) else []):
                if isinstance(gen.target, ast.Name) and gen.target.id == node.id:
                    it = gen.iter
                    found = strings(it) or (consts.get(it.id) if isinstance(it, ast.Name) else None)
                    up = None
                    break
            if up is None:
                break
        return list(found) if isinstance(found, (list, tuple)) else None
    if isinstance(node, ast.JoinedStr):
        return re.compile("".join(re.escape(v.value) if isinstance(v, ast.Constant) else ".+" for v in node.values))
    return None


def strings(node):
    if isinstance(node, (ast.Tuple, ast.List)) and all(isinstance(e, ast.Constant) and isinstance(e.value, str)
                                                       for e in node.elts):
        return tuple(e.value for e in node.elts)
    return None


def is_environ(node) -> bool:
    return isinstance(node, ast.Attribute) and node.attr == "environ" and isinstance(node.value, ast.Name) \
        and node.value.id == "os"


def reads(path: Path) -> list[tuple[int, object, bool, object]]:
    """(line, names, through env(), the default given or ...) for each read in a file."""
    tree = ast.parse(path.read_text(encoding="utf-8"))
    consts = {}
    for st in tree.body:
        if isinstance(st, ast.Assign) and len(st.targets) == 1 and isinstance(st.targets[0], ast.Name):
            v = st.value
            consts[st.targets[0].id] = v.value if isinstance(v, ast.Constant) else strings(v)
    parents = {child: node for node in ast.walk(tree) for child in ast.iter_child_nodes(node)}
    out = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Call):
            f = node.func
            prefixed = (isinstance(f, ast.Name) and f.id == "env") or (isinstance(f, ast.Attribute) and f.attr == "on"
                                                                       and isinstance(f.value, ast.Name)
                                                                       and f.value.id == "settings")
            raw = (isinstance(f, ast.Attribute) and f.attr == "get" and is_environ(f.value)) or \
                (isinstance(f, ast.Attribute) and f.attr == "getenv" and isinstance(f.value, ast.Name)
                 and f.value.id == "os")
            if (prefixed or raw) and node.args:
                default = literal(node.args[1], consts) if len(node.args) > 1 else ...
                out.append((node.lineno, names(node.args[0], consts, parents), prefixed, default))
        elif isinstance(node, ast.Subscript) and is_environ(node.value):
            out.append((node.lineno, names(node.slice, consts, parents), False, ...))
        elif isinstance(node, ast.Compare) and any(is_environ(c) for c in node.comparators):
            out.append((node.lineno, names(node.left, consts, parents), False, ...))
    return out


def every_read():
    for path in sorted(SRC.rglob("*.py")):
        rel = path.relative_to(SRC).as_posix()
        if not any(rel == s or rel.startswith(s + "/") for s in SKIP):
            for line, found, prefixed, default in reads(path):
                yield f"{rel}:{line}", found, prefixed, default


def test_the_scan_sees_reads():
    """Its own fixtures, so a scan that finds nothing can't pass."""
    found = {(n if isinstance(n, str) else n.pattern) for _, ns, _, _ in every_read()
             for n in (ns if isinstance(ns, list) else [ns])}
    assert {"DATA", "STREAM", "S3_PATH_STYLE", "OTEL_SDK_DISABLED", "PORT", "PATH"} <= found


def test_every_read_is_listed_with_its_default():
    wrong = []
    for where, found, prefixed, default in every_read():
        if found is None:
            wrong.append(f"{where}: can't tell which variable it reads (give its name as a literal)")
            continue
        if isinstance(found, re.Pattern):
            if not any(found.fullmatch(s.name) for s in settings.SETTINGS if s.raw != prefixed):
                wrong.append(f"{where}: reads {found.pattern}, and no setting's name matches it")
            continue
        for name in found:
            s = settings.BY_NAME.get(name)
            if s is None or s.raw == prefixed:
                if name not in settings.UNLISTED:
                    how = "through env()" if prefixed else "as it's written (os.environ)"
                    wrong.append(f"{where}: reads {name} {how}, which settings.SETTINGS doesn't list")
            elif default is not ... and default != s.default:
                wrong.append(f"{where}: {name}'s default here is {default!r}, settings.py says {s.default!r}")
    assert not wrong, "\n".join(wrong)


def test_everything_listed_is_read():
    read, patterns = set(), []
    for _, found, _, _ in every_read():
        if isinstance(found, re.Pattern):
            patterns.append(found)
        elif found:
            read.update(found)
    unread = [s.name for s in settings.SETTINGS if not s.reader and s.name not in read
              and not any(p.fullmatch(s.name) for p in patterns)]
    assert not unread, f"listed in settings.py but nothing reads them: {unread}"


def test_settings_are_well_formed():
    assert len(settings.BY_NAME) == len(settings.SETTINGS), "a name listed twice"
    for s in settings.SETTINGS:
        assert s.group in settings.GROUPS, s.name
        assert s.doc.endswith("."), s.name
        assert not s.values or s.default in s.values, s.name
        assert s.type in ("string", "bool", "int", "number", "path", "url", "enum", "list", "secret"), s.name
        if s.type == "bool":
            assert not s.raw and (s.default or "") in settings.OFF + settings.ON, s.name


@pytest.mark.parametrize("value,expected", [("1", True), ("true", True), ("Yes", True), (" on ", True),
                                            ("0", False), ("false", False), ("no", False), ("OFF", False),
                                            ("", False)])
def test_on_off_switches(monkeypatch, value, expected):
    monkeypatch.delenv("POINTMAN_STREAM", raising=False)
    monkeypatch.setenv("MB_STREAM", value)
    assert settings.on("STREAM") is expected


def test_a_switch_set_to_anything_else_stops_core_with_its_name(monkeypatch, tmp_path):
    monkeypatch.delenv("POINTMAN_CORE_WAKES", raising=False)
    monkeypatch.setenv("MB_CORE_WAKES", "enabled")
    with pytest.raises(settings.SettingError, match=r"^MB_CORE_WAKES='enabled': it's on or off"):
        settings.check()
    from messageboard.server.app import create_app
    with pytest.raises(settings.SettingError, match="MB_CORE_WAKES"):
        create_app(tmp_path)
    monkeypatch.delenv("MB_CORE_WAKES")
    assert settings.on("CORE_WAKES") is False        # unset: its default, off
