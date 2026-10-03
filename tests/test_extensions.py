"""The extension manifest (docs/dev/extensions.md): ours load, and mistakes are caught with a reason."""

from pathlib import Path

import pytest

from messageboard.extensions.manifest import ManifestError, in_range, json_schema, load, parse

ROOT = Path(__file__).resolve().parents[1]

MINIMAL = """
[extension]
id = "demo"
name = "Demo"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "demo"]
runtime = "python3.12"

[[commands]]
kind = "demo.go"
title = "Go"
params = { type = "object", properties = { n = { type = "integer" } } }

[[tools]]
name = "demo_go"
command = "demo.go"
description = "Go."
"""


@pytest.mark.parametrize("ext", ["resolve", "blender"])
def test_ours_load(ext):
    m = load(ROOT / "extensions" / ext)
    assert m.extension.id == ext
    assert m.works_with("0.1.0") and not m.works_with("1.0.0")
    for spec in m.tool_specs():
        assert spec["name"].startswith(f"{ext}_") and spec["inputSchema"]["type"] == "object"


def test_minimal():
    m = parse(MINIMAL)
    assert m.command("demo.go").title == "Go"
    assert m.tool_specs() == [{"name": "demo_go", "description": "Go.",
                               "inputSchema": {"type": "object", "properties": {"n": {"type": "integer"}}}}]
    assert m.settings == {"type": "object", "properties": {}}


@pytest.mark.parametrize("change, reason", [
    (('kind = "demo.go"', 'kind = "other.go"'), "must be demo.<verb>"),
    (('command = "demo.go"', 'command = "demo.stop"'), "isn't one of its commands"),
    (('name = "demo_go"', 'name = "go"'), "must start with demo_"),
    (('node = ">=0.1,<1"', 'node = "about 1"'), "bad version range"),
    (('version = "0.1.0"', 'version = "1"'), "extension.version"),
    (('id = "demo"', 'id = "Demo!"'), "extension.id"),
    (('platforms = ["macos-arm64"]', 'platforms = ["amiga"]'), "extension.platforms"),
    (('runtime = "python3.12"', 'runtime = "node"'), "run.runtime"),
    (('params = { type = "object",', 'params = { type = "array",'), 'type = "object"'),
    (('title = "Go"', 'title = "Go"\noutputs = ["hologram"]'), "outputs"),
    (('title = "Go"', 'title = "Go"\nmystery = 1'), "mystery"),
])
def test_mistakes(change, reason):
    old, new = change
    assert old in MINIMAL
    with pytest.raises(ManifestError, match=reason):
        parse(MINIMAL.replace(old, new, 1))


def test_settings_defaults_fit():
    bad = MINIMAL + '\n[settings]\ntype = "object"\n[settings.properties.h]\ntype = "integer"\nenum = [1, 2]\ndefault = 3\n'
    with pytest.raises(ManifestError, match="default doesn't fit"):
        parse(bad)


def test_duplicates():
    with pytest.raises(ManifestError, match="appears twice"):
        parse(MINIMAL + '\n[[commands]]\nkind = "demo.go"\ntitle = "Again"\nparams = { type = "object" }\n')


def test_in_range():
    assert in_range("0.4.2", ">=0.1,<1")
    assert not in_range("0.0.9", ">=0.1")
    assert in_range("2.0.0", "==2")


def test_schema_for_other_languages():
    s = json_schema()
    assert set(s["required"]) == {"extension", "run"}
    assert "Command" in s["$defs"]
