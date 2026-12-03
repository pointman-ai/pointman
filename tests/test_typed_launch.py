"""An app's first screen in one call, from launch_service.proto (TYPES-5): through /next, each part the typed answer of
the call it replaces, for that call's callers only, the events cursor first, and a part that fails named, never
costing the others."""

import pytest

from messageboard.typed import launch
from pointman.v1.launch_pb2 import Launch
from pointman.v1.launch_service_pb2 import GetLaunchRequest
from tests import both_cores
from tests.test_terminals import core  # noqa: F401  (a fixture: james the owner, on a device; scene; mac, a node)
from tests.test_v1 import ok

WS = "/v1/workspaces/ws_1"
LAUNCH = f"{WS}/launch"


@pytest.mark.both_cores
def test_the_first_screen_in_one_answer(core):  # noqa: F811
    c, james = core["c"], core["james"]
    r = c.get(LAUNCH, headers=james)
    assert r.status_code == 200, r.text
    got = r.json()["launch"]
    assert got["cursor"]["id"].startswith("evt_") and int(got["cursor"]["id"][4:]) > 0
    assert "errors" not in got, got.get("errors")
    # each part is its own call's answer, as that call gives it
    assert got["me"] == ok(c.get("/v1/me", headers=james))
    assert got["status"]["workspaceStatus"]["version"] == \
        ok(c.get(f"{WS}/status", headers=james))["workspaceStatus"]["version"]
    assert got["members"]["members"] == ok(c.get(f"{WS}/members", headers=james))["members"]
    assert got["channels"]["channels"] == ok(c.get(f"{WS}/channels", headers=james))["channels"]
    assert got["inbox"].get("items", []) == ok(c.get(f"{WS}/inbox", headers=james)).get("items", [])
    assert got.get("themesVersion", 0) == ok(c.get("/v1/me/themes", headers=james)).get("version", 0)
    for part in ("agents", "needsYou", "asked", "runs", "nodes", "machines", "config", "layout", "docs", "extensions", "projects"):
        assert part in got, part
    # what needs `since` or `tz` isn't there without them
    assert "closed" not in got and "today" not in got


@pytest.mark.both_cores
def test_since_tz_and_only(core):  # noqa: F811
    c, james = core["c"], core["james"]
    r = c.get(LAUNCH, headers=james, params={"since": "2026-10-23T00:00:00Z", "tz": "Europe/London"})
    assert r.status_code == 200, r.text
    got = r.json()["launch"]
    assert "closed" in got and "today" in got and "errors" not in got, got.get("errors")
    # just these parts, in any order, once each
    r = c.get(LAUNCH, headers=james, params=[("only", "status"), ("only", "me"), ("only", "status")])
    assert r.status_code == 200, r.text
    assert set(r.json()["launch"]) == {"cursor", "status", "me"}
    assert c.get(LAUNCH, headers=james, params={"only": "everything"}).status_code == 400
    assert c.get(LAUNCH, headers=james, params={"tz": "x" * 65}).status_code == 422
    assert c.get(LAUNCH, headers=james, params={"since": "yesterday"}).status_code == 400


@pytest.mark.both_cores
def test_each_part_is_for_its_own_callers(core):  # noqa: F811
    """An agent's token gets the parts an agent may read; the person's own (machines' keys, settings, themes, the
    layout, Today) are named in `errors`, as each call refuses it. A node reads what an agent reads, tasks and projects
    too (MB-549, as 294a09cb gave the typed reads)."""
    c, scene, mac = core["c"], core["scene"], core["mac"]
    r = c.get(LAUNCH, headers=scene, params={"since": "2026-10-23T00:00:00Z", "tz": "Europe/London"})
    assert r.status_code == 200, r.text
    got = r.json()["launch"]
    failed = {e["part"]: e["message"] for e in got["errors"]}
    assert set(failed) == {"PART_MACHINES", "PART_CONFIG", "PART_THEMES", "PART_LAYOUT", "PART_TODAY"}
    assert all("people" in m for m in failed.values())
    assert got["me"]["me"]["handle"] == "scene" and "machines" not in got and "closed" in got
    r = c.get(LAUNCH, headers=mac, params={"only": ["me", "members", "closed", "projects"],
                                           "since": "2026-10-23T00:00:00Z"})
    assert r.status_code == 200, r.text
    got = r.json()["launch"]
    assert "errors" not in got, got["errors"]
    assert {"me", "members", "closed", "projects"} <= set(got)


@pytest.mark.both_cores
def test_parts_python_couldnt_give_are_named(core):  # noqa: F811
    """On the Rust core, the parts it hands to Python's core are named in `errors` when Python's is out of reach; its
    own still draw."""
    if both_cores.CORE != "rust":
        pytest.skip("the Rust core's hand-off to Python's")
    c, james = core["c"], core["james"]
    ok(c.get(LAUNCH, headers=james, params={"only": "me"}))
    (rust,) = both_cores.LIVE.values()
    calls = {Launch.Part.Name(p): name for p, (name, _) in launch.calls(GetLaunchRequest()).items()}
    if not (python := [p for p, name in calls.items() if f"pointman.v1.{name}" not in rust.calls]):
        pytest.skip("every part is the Rust core's")
    rust.python.stop()
    got = ok(c.get(LAUNCH, headers=james, params=[("only", "me"), ("only", python[0])]))["launch"]
    assert "me" in got and [e["part"] for e in got["errors"]] == [python[0]], got
