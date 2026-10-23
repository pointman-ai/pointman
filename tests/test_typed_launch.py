"""An app's first screen in one call, from launch_service.proto (TYPES-5): through /next, each part the typed answer of
the call it replaces, for that call's callers only, the events cursor first, and a part that fails named, never
costing the others."""

from tests.test_terminals import core  # noqa: F401  (a fixture: james the owner, on a device; scene; mac, a node)

LAUNCH = "/next/v1/workspaces/ws_1/launch"


def test_the_first_screen_in_one_answer(core):  # noqa: F811
    c, james = core["c"], core["james"]
    r = c.get(LAUNCH, headers=james)
    assert r.status_code == 200, r.text
    got = r.json()["launch"]
    v1 = c.get("/v1/workspaces/ws_1/launch", headers=james).json()
    assert got["cursor"]["value"].startswith("evt_") and int(got["cursor"]["value"][4:]) >= int(v1["cursor"][4:]) - 5
    assert "errors" not in got, got.get("errors")
    # each part is its own call's answer, as that call gives it through /next
    assert got["me"] == c.get("/next/v1/me", headers=james).json()
    assert got["status"]["workspaceStatus"]["version"] == v1["status"]["version"]
    assert [m["id"]["value"] for m in got["members"]["members"]] == [m["id"] for m in v1["members"]]
    assert [ch["id"]["value"] for ch in got["channels"]["channels"]] == [ch["id"] for ch in v1["channels"]]
    assert len(got["inbox"].get("items", [])) == len(v1["inbox"]["items"])
    assert got["themesVersion"] == v1["themes"]["version"]
    for part in ("agents", "needsYou", "runs", "nodes", "machines", "config", "layout", "docs", "extensions", "projects"):
        assert part in got, part
    # what needs `since` or `tz` isn't there without them
    assert "closed" not in got and "today" not in got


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


def test_each_part_is_for_its_own_callers(core):  # noqa: F811
    """An agent's token gets the parts an agent may read; the person's own (machines' keys, settings, themes, the
    layout, Today) are named in `errors`, as each call refuses it. A node reads, but not tasks or projects."""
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
    assert {e["part"] for e in got["errors"]} == {"PART_CLOSED", "PART_PROJECTS"} and "members" in got
