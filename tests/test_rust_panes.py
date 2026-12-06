"""ListPanes on both cores, and what Python's relay holds of each open pane copied for the Rust core (pane_live.py):
with MB_TEST_CORE=rust each answer is checked against Python's for the same request, byte for byte as JSON. An open
pane's state, format and title are the relay's, in Python's memory: the Rust core reads them from pane_live."""

import pytest

from messageboard.server import db, pane_live
from tests import both_cores
from tests.test_panes import APP, BODY, GITHUB, NODE, PR, core, stream  # noqa: F401  (core: a fixture)
from tests.test_panes_per_device import app_token
from tests.test_rust_work_reads import same
from tests.test_terminals import device_key, eventually, next_of, rows
from tests.test_today import heartbeat

pytestmark = pytest.mark.both_cores

DEMO = {"id": "demo", "version": "0.1.0", "state": "running"}
NODES = {**NODE, "extensions": [GITHUB, DEMO]}


def demo(n: int) -> dict:
    return {"extension": {"id": "demo"}, "open": "view", "target": {"url": f"{PR['url']}{n}"}}


def live(core) -> dict:  # noqa: F811
    return {r["pane_id"]: (r["away"], r["format"], r["title"])
            for r in rows(core, "SELECT * FROM pane_live ORDER BY pane_id")}


def sql(core, q: str, args=()) -> None:  # noqa: F811
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute(q, args)
    finally:
        cx.close()


def opening(core, node, body) -> int:  # noqa: F811
    r = core["c"].post("/v1/workspaces/ws_1/panes", headers=core["james"], json=body)
    assert r.status_code == 201, r.text
    pid = r.json()["pane"]["id"]
    assert next_of(node, "command")["params"]["pane"] == pid
    return int(pid[5:])


def listed(core, who, **params) -> list:  # noqa: F811
    return [(p["id"], p["state"], p.get("format"), p.get("title"))
            for p in same(core["c"], who, "panes", **params).get("panes", [])]


def test_each_state_of_an_open_pane_reads_the_same_on_both_cores(core):  # noqa: F811
    c, james = core["c"], core["james"]
    device = app_token(core["data"], "james", "Mac")       # an app paired as a device, and James's CLI with none
    assert c.post("/v1/me/devices", headers=device, json={"device": {
        "label": "James's Mac", "key": device_key()[1], "kind": "KIND_DESKTOP"}}).status_code == 201
    callers = (james, device)
    for who in callers:
        assert listed(core, who) == []
    assert same(c, core["scene"], "panes")["error"]["code"] == "forbidden"     # a person's alone
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODES) as node:
            heartbeat(c, core["mac"])                       # a node's machine is online in both cores' cards
            g = opening(core, node, BODY)
            same(c, james, "panes", core="python")          # github's card is Python's alone: a list with it too
            assert c.delete(f"/v1/workspaces/ws_1/panes/pane_{g}", headers=james).status_code == 200
            assert next_of(app, "pane_ctl")["op"] == "closed"
            a, b = opening(core, node, demo(1)), opening(core, node, demo(2))
            # opening: no copy yet, the row's own format and title
            assert live(core) == {}
            for who in callers:
                assert listed(core, who) == [(f"pane_{n}", "STATE_OPENING", None, None) for n in (a, b)]
            # open, with its title, then a new title; the other says opened with no format: still opening
            node.send_json({"t": "pane_ctl", "id": f"pane_{a}", "op": "opened", "format": "blocks", "title": "PR 1"})
            assert next_of(app, "pane_ctl")["op"] == "opened"
            node.send_json({"t": "pane_ctl", "id": f"pane_{a}", "op": "title", "title": "PR 1, merged"})
            node.send_json({"t": "pane_ctl", "id": f"pane_{b}", "op": "title", "title": "Two"})   # not opened yet
            eventually(lambda: live(core) == {a: (False, "blocks", "PR 1, merged"), b: (False, None, "Two")})
            for who in callers:
                assert listed(core, who, limit=2) == [(f"pane_{a}", "STATE_OPEN", "PANE_FORMAT_BLOCKS", "PR 1, merged"),
                                                      (f"pane_{b}", "STATE_OPENING", None, "Two")]
        # its node gone: away, keeping what it said
        eventually(lambda: live(core) == {a: (True, "blocks", "PR 1, merged"), b: (True, None, "Two")})
        for who in callers:
            assert [p[:2] for p in listed(core, who, limit=1, after=f"pane_{a - 1}")] == [(f"pane_{a}", "STATE_AWAY")]
        # claimed again: open
        with stream(c, core["mac"], NODES) as node:
            node.send_json({"t": "pane_ctl", "op": "resume", "panes": [
                {"id": f"pane_{a}", "extension": "demo", "open": "view", "target": demo(1)["target"],
                 "person": "james"}]})
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": f"pane_{a}", "op": "resend"}
            eventually(lambda: list(live(core)) == [a] and live(core)[a][0] is False)   # the others closed
            for who in callers:
                assert listed(core, who) == [(f"pane_{a}", "STATE_OPEN", "PANE_FORMAT_BLOCKS", "PR 1, merged")]
            # closed: gone from the list, and every core's copy of it with it
            sql(core, "INSERT INTO pane_live (core, pane_id, n, away, format, title, at) "
                      "VALUES ('dead', ?, 1, true, 'page', 'old', 1)", (a,))
            assert listed(core, james)[0][1:] == ("STATE_OPEN", "PANE_FORMAT_BLOCKS", "PR 1, merged")  # newest wins
            assert c.delete(f"/v1/workspaces/ws_1/panes/pane_{a}", headers=james).status_code == 200
            eventually(lambda: live(core) == {})
            for who in callers:
                assert listed(core, who) == []


def test_pages_of_panes_read_the_same_on_both_cores(core):  # noqa: F811
    c, james = core["c"], core["james"]
    with stream(c, james, APP), stream(c, core["mac"], NODES) as node:
        heartbeat(c, core["mac"])
        ids = [opening(core, node, demo(n)) for n in range(5)]
        first = same(c, james, "panes", limit=2)
        assert [p["id"] for p in first["panes"]] == [f"pane_{n}" for n in ids[:2]]
        assert first["page"] == {"next": f"pane_{ids[1]}"}
        last = same(c, james, "panes", limit=3, after=first["page"]["next"])
        assert [p["id"] for p in last["panes"]] == [f"pane_{n}" for n in ids[2:]] and "page" not in last
        # Python's int() of what follows the last `_`: spaces, a sign, any prefix
        for after in (f"x_ {ids[2]}\t", f"pane_+{ids[2]}", f"a_b_{ids[2]}", "pane_-3", "pane_0", "pane_" + "9" * 50,
                      "pane_-" + "9" * 50):
            same(c, james, "panes", after=after)
        for after in ("pane_x", str(ids[0]), "pane_", "pane_1 2", "pane_--1"):
            assert same(c, james, "panes", after=after)["error"]["code"] == "invalid_request", after
        same(c, james, "panes", after="")
        for limit in (0, 201, -1):
            assert same(c, james, "panes", limit=limit)["error"]["code"] == "invalid_request", limit
        assert len(same(c, james, "panes", limit=200)["panes"]) == 5
        same(c, james, "panes", after="pane_٣", core="python")     # int() reads other digits too: Python's


def test_the_copy_follows_the_relay_and_a_late_write_never_undoes_a_newer_one(core):  # noqa: F811
    with stream(core["c"], core["james"], APP), stream(core["c"], core["mac"], NODES) as node:
        pid = opening(core, node, demo(1))
    eventually(lambda: live(core) == {pid: (True, None, None)})
    cx = db.connect(core["data"] / "board.db")
    try:
        n = cx.execute("SELECT n FROM pane_live").fetchone()[0]
        pane_live.put(cx, pid, n - 1, False, "board", "late")              # an older copy landing after: kept out
        assert live(core) == {pid: (True, None, None)}
        pane_live.put(cx, pid, n + 1, False, "board", "newer")
        assert live(core) == {pid: (False, "board", "newer")}
        cx.execute("UPDATE panes SET closed_at = 1 WHERE id = ?", (pid,))
        pane_live.drop(cx, pid)
        pane_live.put(cx, pid, n + 2, False, "board", "after its close")   # never brought back
        assert live(core) == {}
        cx.execute("INSERT INTO pane_live (core, pane_id, n, away, at) VALUES (?, 7, 1, true, 1), ('other', 7, 1, "
                   "true, 1)", (pane_live.CORE,))
        pane_live.started(cx)                                                # a starting core clears its own only
        assert [r["core"] for r in rows(core, "SELECT core FROM pane_live")] == ["other"]
    finally:
        cx.close()


def test_a_restarted_core_copies_the_panes_it_holds_again_as_away(core):  # noqa: F811
    """The panes a core before this one left open wait for their nodes (Relay.restore): away, as the core that
    restored them holds them (no format or title until a snapshot or its close keeps one)."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    c, james = core["c"], core["james"]
    with stream(c, james, APP), stream(c, core["mac"], NODES) as node:
        pid = opening(core, node, demo(1))
        node.send_json({"t": "pane_ctl", "id": f"pane_{pid}", "op": "opened", "format": "board", "title": "B"})
        eventually(lambda: live(core) == {pid: (False, "board", "B")})
    eventually(lambda: live(core)[pid][0] is True)
    sql(core, "UPDATE pane_live SET away = false")                      # as a core that died would leave it
    with TestClient(create_app(core["data"])) as again:                  # its own rows cleared, then copied
        eventually(lambda: live(core) == {pid: (True, None, None)})
        # (the suite's Python twin is the first app, whose relay still holds it as its node left it: not compared)
        r = again.get("/v1/workspaces/ws_1/panes", headers=james)
        assert r.headers["x-pointman-core"] == both_cores.CORE
        assert [(p["id"], p["state"], p.get("format"), p.get("title")) for p in r.json()["panes"]] == \
            [(f"pane_{pid}", "STATE_AWAY", None, None)]
