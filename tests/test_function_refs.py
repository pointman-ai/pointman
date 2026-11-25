"""scripts/function_refs.py (MB-848): the buckets a module-level function lands in, proved by
resolving references instead of grepping names. What a name-grep cannot tell apart — a decorated
route registration from a definition nothing calls — is the point: both look like "the name appears
once"."""

import importlib.util
import json
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
_SPEC = importlib.util.spec_from_file_location(
    "function_refs", REPO / "scripts" / "function_refs.py"
)
function_refs = importlib.util.module_from_spec(_SPEC)
sys.modules["function_refs"] = function_refs  # dataclasses looks its module up here
_SPEC.loader.exec_module(function_refs)


def build(root: Path) -> None:
    (root / "pkg").mkdir()
    (root / "pkg" / "__init__.py").write_text("")
    (root / "pkg" / "mod.py").write_text(
        "def _reg(fn):\n"
        "    return fn\n"
        "\n"
        "@_reg\n"
        "def deco(): ...\n"  # reached: a decorator sits on it
        "\n"
        "__all__ = ['exported']\n"
        "\n"
        "def exported(): ...\n"  # reached: in __all__
        "\n"
        "def cross(): ...\n"  # reached: from-imported and called in another module
        "\n"
        "def chained(): ...\n"  # reached: pkg.mod.chained() through an import binding
        "\n"
        "def same_file(): ...\n"  # reached: called by another function of its own file
        "\n"
        "def caller():\n"
        "    same_file()\n"
        "\n"
        "def only_tests(): ...\n"  # test-only: tests import and call it
        "\n"
        "def stringly(): ...\n"  # string/attr: its name appears only in a string literal
        "\n"
        "def lonely(): ...\n"  # unreferenced
        "\n"
        "def recursive():\n"  # unreferenced: calling itself is not a reference from outside
        "    return recursive()\n"
        "\n"
        "def shadowed(): ...\n"  # reached: a same-named METHOD calls it (its scope is another node)
        "\n"
        "class Voice:\n"
        "    def shadowed(self):\n"
        "        shadowed()\n"
        "\n"
        "def entry(): ...\n"  # reached: a pyproject entry point names it
    )
    (root / "other.py").write_text(
        "from pkg.mod import cross\n"
        "from pkg import mod\n"
        "\n"
        "cross()\n"
        "mod.chained()\n"
        'NAME = "stringly"\n'
    )
    tests = root / "tests"
    tests.mkdir()
    (tests / "test_mod.py").write_text(
        "from pkg.mod import only_tests\n\nonly_tests()\n"
    )
    (root / "pyproject.toml").write_text(
        '[project.scripts]\nrun = "pkg.mod:entry"\n\n[tool.hatch.build.targets.wheel.force-include]\n"pkg/sdk.py" = "sdk.py"\n'
    )
    (root / "pkg" / "sdk.py").write_text(
        "def api_only(): ...\n"  # reached: the wheel ships this file; outside-tree code imports it
    )


def bucket_of(report, module: str, name: str) -> str:
    found = [d for d in report.defs if d.module == module and d.name == name]
    assert len(found) == 1, f"{module}.{name}: {found}"
    return report.bucket(found[0])


def test_buckets(tmp_path):
    build(tmp_path)
    report = function_refs.analyze(tmp_path)
    expected = {
        "deco": "reached",  # decorator
        "exported": "reached",  # __all__
        "cross": "reached",  # from-import + call in another module
        "chained": "reached",  # attribute chain through an import binding
        "same_file": "reached",  # called by another function of its own file
        "caller": "unreferenced",  # nothing calls caller itself
        "only_tests": "test-only",
        "stringly": "string/attr",
        "lonely": "unreferenced",
        "recursive": "unreferenced",  # self-recursion is not an outside reference
        "entry": "reached",  # pyproject entry point
        # a fixture name must not be a real def's name: the tool scans this repo too, and a
        # matching string literal here would push that def into string/attr
        "shadowed": "reached",  # a same-named method calling it counts: scopes key on nodes, not names
    }
    for name, bucket in expected.items():
        assert bucket_of(report, "pkg.mod", name) == bucket, name
    assert bucket_of(report, "pkg.sdk", "api_only") == "reached"  # wheel force-include


def test_cli_json(tmp_path, capsys):
    build(tmp_path)
    rc = function_refs.main(["--root", str(tmp_path), "--json"])
    out = capsys.readouterr().out
    assert rc == 0
    data = json.loads(out)
    by_name = {(d["module"], d["name"]): d for d in data["defs"]}
    assert by_name["pkg.mod", "lonely"]["bucket"] == "unreferenced"
    assert by_name["pkg.mod", "only_tests"]["bucket"] == "test-only"
    assert sum(data["counts"].values()) == len(data["defs"])


def test_root_through_a_symlink(tmp_path, capsys):
    """--root as a symlink (or `.`) must find the same tree the files resolve to: an unresolved
    root used to skip every file, because relative_to raised ValueError and was swallowed."""
    import os

    real = tmp_path / "real"
    real.mkdir()
    build(real)
    link = tmp_path / "link"
    os.symlink(real, link)
    rc = function_refs.main(["--root", str(link), "--json"])
    assert rc == 0
    data = json.loads(capsys.readouterr().out)
    assert any(d["module"] == "pkg.mod" for d in data["defs"])


def test_root_with_no_files_fails_loudly(tmp_path, capsys):
    empty = tmp_path / "empty"
    empty.mkdir()
    rc = function_refs.main(["--root", str(empty), "--json"])
    captured = capsys.readouterr()
    assert rc == 2
    assert "no hand-written Python files" in captured.err
