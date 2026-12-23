"""The extension manifest (docs/dev/extensions.md): ours load, and mistakes are caught with a reason."""

import shutil
from pathlib import Path

import pytest

from messageboard.extensions.manifest import ManifestError, in_range, json_schema, load, parse

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests" / "fixtures" / "extensions"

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


SERVICE = """
[extension]
id = "github"
name = "GitHub"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."

[[links]]
kind = "pull"
match = "https://github.com/{owner}/{repo}/pull/{number}"
show = ["state", "number", "checks", "lines"]
"""


def test_a_service_runs_in_core_and_says_what_its_links_show():
    m = load(ROOT / "extensions" / "github")
    assert m.service and m.run is None and not m.commands
    assert [(x.kind, list(x.show)) for x in m.links] == [
        ("pull", ["state", "number", "checks", "lines"]), ("issue", ["state", "number"]),
        ("commit", ["sha", "checks", "lines"])]
    assert not load(FIXTURES / "blender").service
    for old, new, reason in (
            ('show = ["state", "number", "checks", "lines"]', 'show = ["state", "sparkles"]', "show"),
            ('show = ["state", "number", "checks", "lines"]', 'show = ["state", "state"]', "appears twice"),
            ('show = ["state", "number", "checks", "lines"]', 'show = []', "show"),
            ('match = "https://', 'match = "http://', "match"),
            ('summary = "For tests."', 'summary = "For tests."\n[[commands]]\nkind = "github.x"\ntitle = "X"\n'
                                       'params = { type = "object" }', "need a process")):
        assert old in SERVICE
        with pytest.raises(ManifestError, match=reason):
            parse(SERVICE.replace(old, new, 1))
    with pytest.raises(ManifestError, match="appears twice"):
        parse(SERVICE + SERVICE[SERVICE.index("[[links]]"):])
    # one that runs still says where
    with pytest.raises(ManifestError, match="platforms"):
        parse(MINIMAL.replace('platforms = ["macos-arm64"]\n', ""))


def test_the_registry_has_core_s_services_only(tmp_path, caplog):
    from messageboard.server.registry import Registry

    r = Registry(ROOT / "extensions")
    assert set(r.services) == {"github"} and not hasattr(r, "manifests")
    assert r.links("github", "pull") == ["state", "number", "checks", "lines"] and r.links("github", "release") is None
    # one that runs on nodes comes from its own repo: put back in the folder, it's left out and takes no id
    # (thread 9921 [12842])
    shutil.copytree(ROOT / "extensions" / "github", tmp_path / "github")
    shutil.copytree(FIXTURES / "blender", tmp_path / "blender")
    r = Registry(tmp_path)
    assert set(r.services) == {"github"}
    assert "blender/extension.toml left out: it runs on nodes, so it comes from its own repo" in caplog.text


@pytest.mark.parametrize("ext", ["resolve", "blender"])
def test_ours_load(ext):
    m = load(FIXTURES / ext)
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
    # a `machine = true` tool's machine is the node's to add (EXT-238): its command can't have one of its own
    (('properties = { n = { type = "integer" } } }\n\n[[tools]]',
      'properties = { machine = { type = "string" } } }\n\n[[tools]]\nmachine = true'), "machine param of its own"),
])
def test_mistakes(change, reason):
    old, new = change
    assert old in MINIMAL
    with pytest.raises(ManifestError, match=reason):
        parse(MINIMAL.replace(old, new, 1))


def test_a_tool_may_take_a_machine():
    """EXT-238: `machine = true` in [[tools]], off unless it says; a command with a `machine` of its own is fine for a
    tool that doesn't."""
    assert parse(MINIMAL).tools[0].machine is False
    assert parse(MINIMAL.replace('description = "Go."', 'description = "Go."\nmachine = true')).tools[0].machine is True
    parse(MINIMAL.replace("n = { type", "machine = { type"))


def test_agents_and_post_are_asked_for():
    """What it may ask its node for beyond files and secrets (thread 6914 [15581]): the node's agents
    and their sessions (`agents.sessions`), and a text post as its machine (`board.post`). Neither unless it says."""
    m = parse(MINIMAL)
    assert (m.permissions.agents, m.permissions.post) == (False, False)
    m = parse(MINIMAL + "\n[permissions]\nagents = true\npost = true\n")
    assert (m.permissions.agents, m.permissions.post) == (True, True)
    with pytest.raises(ManifestError, match="permissions.post"):
        parse(MINIMAL + '\n[permissions]\npost = "yes please"\n')


def test_an_event_may_name_its_key():
    """EXT-23: an event the node keeps per value of one of its fields, as review.changed is per review."""
    m = parse(MINIMAL + '\n[[events]]\nname = "demo.changed"\nkey = "item"\ndescription = "An item changed"\n')
    assert [(e.name, e.key) for e in m.events][-1] == ("demo.changed", "item")
    with pytest.raises(ManifestError, match="key"):
        parse(MINIMAL + '\n[[events]]\nname = "demo.changed"\nkey = "An Item"\ndescription = "x"\n')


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
    assert set(s["required"]) == {"extension"}          # run: none for a service (GitHub), which runs in core
    assert "Command" in s["$defs"] and "Link" in s["$defs"]


def test_a_settings_page_names_settings_there_are():
    """EXT-190: an extension's page in Settings, of core's app.* settings and its own."""
    own = '\n[settings]\ntype = "object"\n[settings.properties.movie]\ntype = "string"\n'
    m = parse(MINIMAL + own + '\n[settings_page]\nkeys = ["app.panes.opacity", "movie"]\n')
    assert (m.settings_page.title, m.settings_page.keys) == (None, ["app.panes.opacity", "movie"])
    for why, keys in {"not a setting": '["app.panes.nothing"]', "not its own": '["film"]',
                      "twice": '["movie", "movie"]', "none": "[]",
                      "17": "[" + ", ".join(['"movie"'] * 17) + "]"}.items():
        with pytest.raises(ManifestError):
            parse(MINIMAL + own + f"\n[settings_page]\nkeys = {keys}\n")
    with pytest.raises(ManifestError, match="'app.panes.nothing' isn't an app.* setting"):
        parse(MINIMAL + '\n[settings_page]\nkeys = ["app.panes.nothing"]\n')
