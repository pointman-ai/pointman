"""The Settings page (docs/dev/tools/settings.py, MB-384): built from every source, linking only files that exist,
and the same bytes when nothing changed, so publishing on each push redeploys it only when a setting changed."""

import importlib.util
import json
import tomllib
from pathlib import Path

from messageboard.projects import model as projects_model
from messageboard.server import settings as core_settings

REPO = Path(__file__).resolve().parent.parent
TOOLS = REPO / "docs" / "dev" / "tools"


def generator():
    spec = importlib.util.spec_from_file_location("settings_page", TOOLS / "settings.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_every_source_is_on_the_page():
    page = generator()
    groups = page.groups()
    keys = {k["key"] for g in groups for k in g["keys"]}
    assert {s['key'] for s in tomllib.loads((REPO / 'settings/app.toml').read_text())['setting']} <= keys
    assert {f"app.keys.{a['id']}" for a in tomllib.loads((REPO / 'keys/keys.toml').read_text())['action']} <= keys
    assert {s.env_name for s in core_settings.SETTINGS} <= keys
    for rel in ("ios/settings.toml", "node/settings.toml"):
        listed = tomllib.loads((REPO / rel).read_text(encoding="utf-8"))
        assert {s["key"] for g in listed["group"] for s in g["setting"]} <= keys, rel
    for manifest in (REPO / "extensions").glob("*/extension.toml"):
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        props = (data.get("settings") or {}).get("properties") or {}
        assert {f"node.extensions.{data['extension']['id']}.{p}" for p in props} <= keys, manifest
    assert {f"[project].{f}" for f in projects_model.FIELD_DOCS["project"]} <= keys
    assert {f"[kind.<name>].{f}" for f in projects_model.FIELD_DOCS["kind"]} <= keys
    assert "[hues].accent" in keys
    ids = [g["id"] for g in groups]
    assert len(ids) == len(set(ids)), "two groups with one id"


def test_it_links_only_files_that_are_there():
    for g in generator().groups():
        for k in g["keys"]:
            for path, line in k["source"]:
                assert (REPO / path).is_file(), f"{k['key']}: {path}"
                if line:
                    assert line <= len((REPO / path).read_text(encoding="utf-8").splitlines()), f"{k['key']}: {path}"


def test_the_same_code_builds_the_same_page(tmp_path):
    page = generator()
    entry = page.build(tmp_path / "a", "https://example.test/docs")
    page.build(tmp_path / "b", "https://example.test/docs")
    a = (tmp_path / "a" / "settings" / "index.html").read_bytes()
    assert a == (tmp_path / "b" / "settings" / "index.html").read_bytes()
    assert entry["name"] == "settings" and entry["title"] and entry["emoji"]
    assert b"POINTMAN_STREAM" in a and b"app.panes.bar" in a and b'href="https://example.test/docs"' in a


def test_it_publishes_to_its_space():
    spaces = json.loads((TOOLS / "spaces.json").read_text(encoding="utf-8"))
    assert spaces["settings"] == {"url": "https://spacesheep.dev/@james/pointman-settings",
                                  "space": "fa4f1c98-f04e-4d39-a965-588c4e5b96fc"}
