"""Bounds on the numbers core takes in typed fields (iobugs and loupe, thread 7376: a card's estimate of 1e19
and an image 5e18 px wide crashed the apps). Each is refused at the edge, saying why; one copied from outside
(Linear) or measured from a file (a node's publish) is left out and logged instead."""

import logging
import math
from contextlib import contextmanager

import pytest

from messageboard.server import agent_registry, board, db, linear_mirror, vault
from messageboard.server import projects as pj
from tests.fake_waker import on_node
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_linear_mirror import again, item, spark  # noqa: F401  (spark is a fixture)
from tests.test_project_files import FILE, put
from tests.test_server import publish
from tests.test_server import upload as upload_api
from tests.test_typed_projects import ok
from tests.test_v1 import png, upload

BASE = "/v1/workspaces/ws_1"
JUNK = (math.nan, math.inf, -math.inf, True, "5")


def message(r) -> str:
    return r.json()["error"]["message"]


def violation(r) -> dict:
    """The first field a typed call's check refused: {field, message}."""
    return r.json()["error"]["violations"][0]


@contextmanager
def warned(name: str):
    """What the logger `name` (and those under it) warns of meanwhile, one line each (the suite runs with
    `-p no:logging`, so no caplog)."""
    lines, log = [], logging.getLogger(name)

    class Keep(logging.Handler):
        def emit(self, record):
            lines.append(record.getMessage())

    keep, level = Keep(logging.WARNING), log.level
    log.addHandler(keep)
    log.setLevel(logging.WARNING)
    try:
        yield lines
    finally:
        log.removeHandler(keep)
        log.setLevel(level)


def test_an_estimate_is_a_number_from_0_to_1000():
    for fine in (None, 0, 0.5, 8, 1000):
        assert pj.estimate_problem(fine) is None, fine
    for bad in (-1, 1000.5, 1e19, 10 ** 30, *JUNK):
        assert pj.estimate_problem(bad) == "estimate: a number from 0 to 1000", bad


def test_an_items_estimate_is_bounded_however_it_comes_in(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james),
       201)
    # CreateTask and UpdateTask: a 422 that names the field and says the bounds
    new = lambda estimate: c.post(f"{BASE}/tasks", headers=james, json={  # noqa: E731
        "project": {"key": "MB"}, "task": {"work": {"title": "Huge"}, "estimate": estimate}})
    made = new(1000)
    assert made.status_code == 201 and made.json()["task"]["estimate"] == 1000
    ref = made.json()["task"]["ref"]
    for bad in (1001, -1, 1000.01):
        r = new(bad)
        assert r.status_code == 422 and violation(r)["field"] == "task.estimate" and \
            "less than or equal to 1000" in violation(r)["message"], (bad, r.text)
        r = c.patch(f"{BASE}/tasks/{ref}", json={"changes": {"estimate": bad}}, headers=james)
        assert r.status_code == 422 and violation(r)["field"] == "changes.estimate", (bad, r.text)
    # JSON's 1e400 is infinity once parsed (and NaN parses too): refused, never stored
    for raw in ("1e400", "NaN"):
        r = c.patch(f"{BASE}/tasks/{ref}", content=f'{{"changes": {{"estimate": {raw}}}}}',
                    headers={**james, "Content-Type": "application/json"})
        assert r.status_code == 400 and "isn't a finite number" in message(r), r.text
    assert ok(c.get(f"{BASE}/tasks/{ref}", headers=james))["task"]["estimate"] == 1000
    # the MCP tools go the same way (in the .proto's words)
    for bad in (1e19, -1):
        text, err = call(c, scene, "update_task", task=ref, estimate=bad)
        assert err and "estimate: must be greater than or equal to 0 and less than or equal to 1000" in text, bad
    # a project file (TOML has inf and nan too): refused whole
    for bad in ("1e19", "inf", "nan", "-3"):
        r = put(c, james, FILE.replace('priority = "high"', f'priority = "high"\nestimate = {bad}'), key="MB")
        assert r.status_code == 422 and "0 to 1000" in r.text, (bad, r.text)


def test_an_estimate_out_of_bounds_from_linear_is_left_out(spark):  # noqa: F811
    spark["fake"].issues["i-1893"]["estimate"] = 1e19
    with warned(linear_mirror.__name__) as warnings:
        assert linear_mirror.sync_once(spark["db"]) == 2          # the issue still comes in
    bug = item(spark, "ALA-1893")
    assert bug["estimate"] is None and bug["title"] == "/v1/content/filter ignores title"
    assert any("ALA-1893's estimate 1e+19 left out" in w for w in warnings), warnings
    assert not [w for w in spark["fake"].writes if "estimate" in w[1]]          # and isn't sent back
    spark["fake"].issues["i-1893"]["estimate"] = 3
    spark["fake"].issues["i-1893"]["updatedAt"] = "2026-10-05T10:00:00.000Z"
    again(spark)
    assert item(spark, "ALA-1893")["estimate"] == 3


def test_a_files_width_height_and_duration(env):  # noqa: F811
    c, james = env["client"], env["james"]
    assert board.media_problem("width", 16384) is None and board.media_problem("duration", 0) is None
    for field, bad in (("width", 0), ("width", 16385), ("height", 5e18), ("width", 1.5), ("duration", 604801),
                       ("duration", -1), *(("height", j) for j in JUNK), *(("duration", j) for j in JUNK)):
        assert board.media_problem(field, bad), (field, bad)
    # an app's rendition: refused, naming the field and its bounds
    up = upload(c, james, png())
    good = {"sha256": up["sha256"], "name": "shot.png", "width": 16384, "height": 1, "duration": "604800s"}
    assert c.post(f"{BASE}/files", json={"name": "shot.png", "renditions": [good]}, headers=james).status_code == 201
    for field, bad, bound in (("width", 16385, "16384"), ("height", 16385, "16384"), ("width", 0, "1"),
                              ("duration", "604801s", "604800s"), ("duration", "-1s", "0s")):
        r = c.post(f"{BASE}/files", json={"name": "shot.png", "renditions": [{**good, field: bad}]}, headers=james)
        assert r.status_code == 422 and violation(r)["field"] == f"renditions.{field}", (field, r.text)
        assert f" {bound}" in violation(r)["message"], r.text


def test_a_nodes_publish_leaves_out_a_size_it_couldnt_measure(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    sha = upload_api(c, mac, png(), "image/png")
    with warned("messageboard.server") as warnings:
        out = publish(c, mac, "shots/wide.png", [{"role": "image", "sha256": sha, "name": "wide.png",
                                                  "width": 5e18, "height": 0, "duration": 1e300}])
    conn = db.connect(env["data"] / "board.db")
    try:
        f = conn.execute("SELECT width, height, duration FROM files WHERE version_id = ?",
                         (out["version_id"],)).fetchone()
    finally:
        conn.close()
    assert (f["width"], f["height"], f["duration"]) == (None, None, None)       # the file's in; its size isn't
    for left_out in ("width 5e+18", "height 0", "duration 1e+300"):
        assert any(f"publish: {left_out} left out" in w for w in warnings), warnings


def test_a_notes_moment_and_spot(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    up = upload(c, james, png())
    f = ok(c.post(f"{BASE}/files", json={"name": "cut.png", "renditions": [{"sha256": up["sha256"], "name": "cut.png"}]},
                  headers=james), 201)["file"]
    fid = f["id"]["value"]
    note = lambda **body: c.post(f"{BASE}/notes", json={"file": {"value": fid}, **body}, headers=james)  # noqa: E731
    made = note(text="end", timecode="604800s", x=1, y=0)
    assert made.status_code == 201, made.text
    for body in ({"timecode": "604801s"}, {"timecode": "-1s"}, {"x": 1.5}):
        r = note(text="x", **body)
        assert r.status_code == 422 and message(r).startswith(next(iter(body))), (body, r.text)
    # every way in says why: the MCP tool (the .proto's bounds), and the old /api and core itself (board.add_note)
    text, err = call(c, scene, "create_note", file=fid, text="x", timecode="10000000000000000000s")
    assert err and "Duration is not valid" in text, text
    text, err = call(c, scene, "create_note", file=fid, text="x", timecode="168h1s")
    assert err and "timecode: must be greater than or equal to 0s and less than or equal to 604800s" in text, text
    r = c.post(f"/api/assets/{int(fid[5:])}/notes", json={"body": "x", "x": 2, "y": 0.5}, headers=james)
    assert r.status_code == 400 and "x: a fraction" in r.text, r.text
    conn = db.connect(env["data"] / "board.db")
    try:
        for kw in ({"timecode": math.nan}, {"timecode": math.inf}, {"y": math.nan}, {"x": -0.1}):
            with pytest.raises(board.BoardError):
                board.add_note(conn, int(fid[5:]), 1, "james", "x", **kw)
    finally:
        conn.close()


def test_an_agents_limits_have_tops(env):  # noqa: F811
    c, james = env["client"], env["james"]
    on_node(env["data"], "scene", "studio", "/Users/j/scene")
    top = {"maxDuration": "604800s", "maxBudgetUsd": 10000, "maxRunsPerHour": 3600}   # (a week: 10080 minutes)
    over = {"maxDuration": "604860s", "maxBudgetUsd": 10001, "maxRunsPerHour": 3601}
    field = {"maxDuration": "max_duration", "maxBudgetUsd": "max_budget_usd", "maxRunsPerHour": "max_runs_per_hour"}
    r = c.patch(f"{BASE}/agents/scene", json={"changes": {"limits": top}}, headers=james)
    assert r.status_code == 200 and r.json()["agent"]["limits"] == top, r.text
    for k in top:
        r = c.patch(f"{BASE}/agents/scene", json={"changes": {"limits": {k: over[k]}}}, headers=james)
        assert r.status_code == 422 and violation(r)["field"] == f"changes.limits.{field[k]}", r.text
    # core's own check, for any way in: finite, from 0 to the top
    for bad in (math.inf, math.nan, -1, 10 ** 9, True):
        with pytest.raises(agent_registry.Invalid, match="max_minutes: a number from 0 to 10080"):
            agent_registry.check({"limits": {"max_minutes": bad}})
    # one stored before limits had tops is left out of what the apps get, rather than failing the list
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            conn.execute("UPDATE agent_settings SET limits = ? WHERE member_id = (SELECT id FROM members "
                         "WHERE handle = 'scene')", (db.dumps({"max_minutes": 1e300, "max_runs_per_hour": 6}),))
    finally:
        conn.close()
    limits = ok(c.get(f"{BASE}/agents/scene", headers=james))["agent"]["limits"]
    assert limits.get("maxDuration") is None and limits["maxRunsPerHour"] == 6, limits
    assert c.get(f"{BASE}/agents", headers=james).status_code == 200


def test_a_secrets_expiry(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for hours in (8761, 0, -1):
        r = c.post(f"{BASE}/secrets/SHORT_LIVED/versions", json={"expiresIn": f"{hours * 3600}s"}, headers=james)
        assert r.status_code == 422 and message(r).startswith("expires_in: "), (hours, r.text)
    # the MCP tools (share_secret, store_secret) and the app all make it in vault.create
    conn = db.connect(env["data"] / "board.db")
    try:
        for hours in (math.inf, math.nan, -2, 1e300, 8761):
            with pytest.raises(board.BoardError, match="expires_hours: from 0 to 8760"):
                vault.create(conn, shared_by=1, machine="mac", recipients=[], channel_id=None, thread_id=None,
                             title="x", text="", hours=hours)
    finally:
        conn.close()


def test_a_decisions_choice(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for verb in ("answer", "settle"):
        r = c.post(f"{BASE}/decisions/post_1:{verb}", json={"choice": 5}, headers=james)
        assert r.status_code == 422 and message(r).startswith("choice: "), (verb, r.text)
