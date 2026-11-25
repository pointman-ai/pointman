"""Panes that open on every node (EXT-65; James, thread 17979 [18763]: live traces show every machine's activity): a
pane its manifest declares `machines = "all"`, opened with no machine named, opens on each machine whose node runs
its extension, and answers the first as one pane would, with `group` holding them all. Each member is an ordinary
pane, and each machine keeps its own snapshot; a machine whose node is away joins with what it last showed."""

import json
from contextlib import contextmanager
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient

from messageboard.extensions.manifest import ManifestError, parse
from messageboard.server import db, names, panes
from messageboard.server.app import create_app
from tests.conftest import put_in_catalogue
from tests.test_extensions import MINIMAL
from tests.test_server import make_token
from tests.test_terminals import eventually, next_of, rows
from tests.stream_wire import opened

TRACE = """
[extension]
id = "trace"
name = "Trace"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "pointman_trace"]
runtime = "python3.12"

[[panes]]
id = "live"
title = "Live"
format = "blocks"
opens = ["menu", "command"]
machines = "all"

[[panes]]
id = "runs"
title = "Runs"
format = "blocks"
opens = ["menu"]
"""
RUNNING = [{"id": "trace", "version": "0.1.0", "state": "running"}]
STUDIO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
          "kinds": ["pane.open"], "extensions": RUNNING}
AIR = {**STUDIO, "node": "air-rs", "machine": "air"}
APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "iPhone", "version": "2.0"}
URL = "/v1/workspaces/ws_1/panes"
LIVE = {"extension": {"id": "trace"}, "open": "live", "target": {}}


def blocks(machine: str) -> list[dict]:
    """A member's content, blocks.proto's as a set has them: a heading is a Text."""
    return [{"name": "h", "text": {"markdown": f"Live on {machine}", "heading": {}}}]


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        put_in_catalogue(tmp_path / "board.db", {"extension.toml": TRACE})
        conn = db.connect(tmp_path / "board.db")
        try:      # the machines core knows (a request names one it knows; an answer gives both halves)
            machines = {m: {"id": f"machine_{names.machine_number(conn, m)}", "name": m} for m in ("studio", "air", "nixos")}
        finally:
            conn.close()
        yield {"c": c, "studio": make_token(tmp_path, "mac", "agent"), "air": make_token(tmp_path, "air", "agent"),
               "james": make_token(tmp_path, "james", "admin"), "data": tmp_path, "machines": machines}


@contextmanager
def stream(c, headers, hello):
    with opened(c, headers) as ws:
        ws.send_json(hello)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def installed(core, machine: str) -> None:
    """The node on `machine` reports Trace installed (node health): where an away member may be."""
    r = core["c"].post("/v1/node/health", headers=core[machine], json={"machine": machine, "parts": [
        {"id": "extension/trace", "kind": "extension", "name": "Trace", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text


def filled(node, app, pid: str, machine: str) -> None:
    """A member taken by its node and filled with that machine's own content."""
    assert next_of(node, "command")["params"]["pane"] == pid
    node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": f"Live · {machine}"})
    assert next_of(app, "pane_ctl")["id"] == pid
    node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": blocks(machine)})
    got = next_of(app, "pane")
    assert got["id"] == pid and got["blocks"] == blocks(machine)


def kept(core, *machines) -> None:
    """Each machine's snapshot saved, under its own key."""
    want = {panes.key_of("trace", "live", {}, m): blocks(m) for m in machines}
    eventually(lambda: {r["key"]: json.loads(r["content"])["blocks"]
                        for r in rows(core, "SELECT key, content FROM pane_snapshots")} == want)


def test_a_manifest_says_which_machines():
    """`[[panes]] machines` is one (the default) or all, `[[commands]] machines` one (the default) or any; anything
    else is refused, saying what it may be."""
    pane = '\n[[panes]]\nid = "live"\ntitle = "Live"\nformat = "blocks"\n'
    command = '\n[[commands]]\nkind = "demo.live"\ntitle = "Live"\nparams = { type = "object" }\n'
    m = parse(MINIMAL + pane + command)
    assert m.panes[0].machines == "one" and m.commands[1].machines == "one"
    m = parse(MINIMAL + pane + 'machines = "all"\n' + command + 'machines = "any"\n')
    assert m.panes[0].machines == "all" and m.commands[1].machines == "any"
    for bad, why in ((pane + 'machines = "every"\n', "panes.0.machines: Input should be 'one' or 'all'"),
                     (pane + 'machines = "any"\n', "panes.0.machines"),
                     (pane + "machines = 2\n", "panes.0.machines"),
                     (command + 'machines = "all"\n', "commands.1.machines: Input should be 'one' or 'any'"),
                     (pane.replace('"blocks"', '"video"') + 'machines = "all"\n', "sealed to"),
                     (pane.replace('"blocks"', '"call"') + 'machines = "all"\n', "sealed to")):
        with pytest.raises(ManifestError, match=why):
            parse(MINIMAL + bad)


def test_a_group_opens_on_every_node_that_runs_it(core):
    c, james = core["c"], core["james"]
    with stream(c, core["studio"], STUDIO) as studio, stream(c, core["air"], AIR) as air, \
            stream(c, james, APP) as app:
        r = c.post(URL, headers=james, json={**LIVE, "context": {"channel": {"id": "ch_17979"}}})
        assert r.status_code == 201, r.text
        out = r.json()["pane"]
        group = out.pop("group")
        assert [(g["machine"]["name"], g["state"], g.get("group")) for g in group] == [
            ("air", "STATE_OPENING", None), ("studio", "STATE_OPENING", None)]
        assert out == group[0] and out["id"].startswith("pane_")              # the first, as one pane is
        a, s = group[0]["id"], group[1]["id"]
        assert a != s
        for node, pid, machine in ((air, a, "air"), (studio, s, "studio")):
            cmd = next_of(node, "command")
            assert cmd["machine"] == machine and cmd["params"] == {
                "pane": pid, "extension": "trace", "open": "live", "target": {},
                "context": {"channel": "ch_17979"}, "viewer": {"person": "james"}}
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": machine})
            assert next_of(app, "pane_ctl")["id"] == pid
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": blocks(machine)})
            assert next_of(app, "pane") == {"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": blocks(machine)}
        kept(core, "air", "studio")                                       # never over each other
        assert [(r["machine"], r["key"]) for r in rows(core, "SELECT (SELECT name FROM machines WHERE id = panes.machine_id) AS machine, key FROM panes ORDER BY id")] == \
            [(m, panes.key_of("trace", "live", {}, m)) for m in ("air", "studio")]   # as a restart restores them

        # each is an ordinary pane: an input goes to its own node, and closing a member leaves the first
        tap = {"t": "pane", "id": s, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "h"}}
        app.send_json(tap)
        assert next_of(studio, "pane") == tap
        listed = c.get(URL, headers=james).json()["panes"]
        assert [(p["id"], p["machine"]["name"], p["state"], p.get("group")) for p in listed] == \
            [(a, "air", "STATE_OPEN", None), (s, "studio", "STATE_OPEN", None)]
        assert c.delete(f"{URL}/{s}", headers=james).status_code == 200
        assert next_of(studio, "pane_ctl") == {"t": "pane_ctl", "id": s, "op": "close", "reason": "closed"}
        assert [p["id"] for p in c.get(URL, headers=james).json()["panes"]] == [a]
    eventually(lambda: len(rows(core, "SELECT 1 FROM audit WHERE action = 'pane.opened'")) == 2)
    opened = [json.loads(r["detail"]) for r in rows(core, "SELECT detail FROM audit WHERE action = 'pane.opened' "
                                                          "ORDER BY id")]
    assert [d["machine"] for d in opened] == ["air", "studio"]


def test_a_named_machine_opens_just_that_one(core):
    c, james = core["c"], core["james"]
    with stream(c, core["studio"], STUDIO) as studio, stream(c, core["air"], AIR) as air, \
            stream(c, james, APP) as app:
        group = c.post(URL, headers=james, json=LIVE).json()["pane"]["group"]
        filled(air, app, group[0]["id"], "air")
        filled(studio, app, group[1]["id"], "studio")
        kept(core, "air", "studio")
        r = c.post(URL, headers=james, json={**LIVE, "machine": {"name": "studio"}})
        assert r.status_code == 201, r.text
        out = r.json()["pane"]
        assert out["machine"] == core["machines"]["studio"] and out["state"] == "STATE_OPENING" and "group" not in out
        assert out["snapshot"]["blocks"] == blocks("studio")              # that machine's own, drawn at once
        assert next_of(studio, "command")["params"]["pane"] == out["id"]
        # a pane that isn't declared all opens on one machine, as ever
        one = c.post(URL, headers=james, json={**LIVE, "open": "runs"}).json()["pane"]
        assert one["machine"] == core["machines"]["air"] and "group" not in one
        assert next_of(air, "command")["params"]["pane"] == one["id"]
        # a machine that doesn't run it: 409, as for any pane
        assert c.post(URL, headers=james, json={**LIVE, "machine": {"name": "nixos"}}).status_code == 409


@pytest.fixture
def soon(monkeypatch):
    """A node's panes wait half a second for its claim, not a minute."""
    monkeypatch.setattr(panes, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(panes, "RESUME_SECONDS", 0.5)


def test_an_away_node_with_a_snapshot_joins_as_away(soon, core):
    c, james = core["c"], core["james"]
    core["nixos"] = make_token(core["data"], "nixos", "agent")
    for machine in ("air", "studio", "nixos"):                      # nixos has Trace, and never showed this
        installed(core, machine)
    with stream(c, james, APP) as app:
        assert c.post(URL, headers=james, json=LIVE).status_code == 409     # no node on, nothing kept
        with stream(c, core["studio"], STUDIO) as studio:
            with stream(c, core["air"], AIR) as air:
                group = c.post(URL, headers=james, json=LIVE).json()["pane"]["group"]
                filled(air, app, group[0]["id"], "air")
                filled(studio, app, group[1]["id"], "studio")
                kept(core, "air", "studio")
            # the Air asleep: studio opens, and the Air joins as away, with what it last showed
            r = c.post(URL, headers=james, json=LIVE)
            assert r.status_code == 201, r.text
            out = r.json()["pane"]
            assert [(g["machine"]["name"], g["state"], "id" in g) for g in out["group"]] == \
                [("studio", "STATE_OPENING", True), ("air", "STATE_AWAY", False)]
            assert out["id"] == out["group"][0]["id"] and out["machine"] == core["machines"]["studio"]
            assert out["group"][0]["snapshot"]["blocks"] == blocks("studio")
            away = out["group"][1]
            assert away["snapshot"]["blocks"] == blocks("air") and away["snapshot"]["asOf"].endswith("Z")
            assert away["format"] == "PANE_FORMAT_BLOCKS" and away["title"] == "Live · air"
            assert next_of(studio, "command")["params"]["pane"] == out["id"]
            # the Air's own, named: away, as one pane is
            one = c.post(URL, headers=james, json={**LIVE, "machine": {"name": "air"}}).json()["pane"]
            assert one["state"] == "STATE_AWAY" and one["snapshot"]["blocks"] == blocks("air") and "group" not in one
        # every node away: the first away one answers, and the group is what each last showed
        out = c.post(URL, headers=james, json=LIVE).json()["pane"]
        assert out["state"] == "STATE_AWAY" and "id" not in out and out["machine"] == core["machines"]["air"]
        assert [(g["machine"]["name"], g["state"]) for g in out["group"]] == [("air", "STATE_AWAY"),
                                                                              ("studio", "STATE_AWAY")]


def test_a_node_back_claims_its_member_again(core):
    """A member outlives its node's stream dropping, as any pane does: its node claims it straight after its hello,
    by the same extension, pane, target and person, and it carries on."""
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app, stream(c, core["studio"], STUDIO) as studio:
        with stream(c, core["air"], AIR) as air:
            a, s = (g["id"] for g in c.post(URL, headers=james, json=LIVE).json()["pane"]["group"])
            filled(air, app, a, "air")
            filled(studio, app, s, "studio")
        eventually(lambda: states(core) == {a: "STATE_AWAY", s: "STATE_OPEN"})
        with stream(c, core["air"], AIR) as air:
            air.send_json({"t": "pane_ctl", "op": "resume", "panes": [
                {"id": a, "extension": "trace", "open": "live", "target": {}, "person": "james"}]})
            assert next_of(air, "pane_ctl") == {"t": "pane_ctl", "id": a, "op": "resend"}
            air.send_json({"t": "pane", "id": a, "seq": 1, "op": "set", "blocks": blocks("air")})
            assert next_of(app, "pane")["id"] == a
            assert states(core) == {a: "STATE_OPEN", s: "STATE_OPEN"}


def test_a_group_counts_every_member_against_the_limit(core, monkeypatch):
    """At most OPEN_PER_PERSON open at once: a group opens whole or not at all."""
    monkeypatch.setattr(panes, "OPEN_PER_PERSON", 3)
    c, james = core["c"], core["james"]
    with stream(c, core["studio"], STUDIO), stream(c, core["air"], AIR):
        assert c.post(URL, headers=james, json=LIVE).status_code == 201
        assert c.post(URL, headers=james, json={**LIVE, "machine": {"name": "air"}}).status_code == 201
        r = c.post(URL, headers=james, json=LIVE)
        assert r.status_code == 429 and "opens on 2 machines" in r.json()["error"]["message"]
        assert len(listed(core)) == 3                                      # none of that group opened


NIXOS = {**STUDIO, "node": "nixos-rs", "machine": "nixos"}


@contextmanager
def three(core):
    """The Air, nixos and the studio running Trace, James's app, and a group open on all three: (nodes, app, ids)."""
    c, james = core["c"], core["james"]
    core.setdefault("nixos", make_token(core["data"], "nixos", "agent"))
    with stream(c, core["air"], AIR) as air, stream(c, core["nixos"], NIXOS) as nixos, \
            stream(c, core["studio"], STUDIO) as studio, stream(c, james, APP) as app:
        nodes = (air, nixos, studio)
        ids = opened_group(core, nodes, app)
        yield nodes, app, ids


def opened_group(core, nodes, app) -> list[str]:
    """A group opened on each of `nodes` (by name) and filled: its ids, the first first."""
    group = core["c"].post(URL, headers=core["james"], json=LIVE).json()["pane"]["group"]
    ids = [g["id"] for g in group]
    for node, g in zip(nodes, group):
        filled(node, app, g["id"], g["machine"]["name"])
    return ids


def states(core) -> dict[str, str]:
    """ListPanes: James's panes open now, by id, and their states."""
    return {p["id"]: p["state"] for p in core["c"].get(URL, headers=core["james"]).json().get("panes", [])}


def listed(core) -> set[str]:
    return set(states(core))


def closes(node, pid: str, reason: str) -> None:
    assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": reason}


def test_closing_a_groups_first_closes_its_members(core):
    """loupe, thread 17979 [18911]: today's apps know only a group's first pane, so its person closing that one
    (DELETE, or the app's pane_ctl close) closes the rest, each told to its node and the apps as one close is."""
    with three(core) as ((air, nixos, studio), app, (a, n, s)):
        got = {r["id"]: r["group_of"] for r in rows(core, "SELECT id, group_of FROM panes")}
        assert got == {int(a[5:]): None, int(n[5:]): int(a[5:]), int(s[5:]): int(a[5:])}
        relay = panes.Relay(SimpleNamespace(apps={}), core["data"] / "board.db")    # as a restarted core has them
        cx = db.connect(core["data"] / "board.db")
        try:
            relay.restore(panes.left_open(cx))
        finally:
            cx.close()
        assert [relay.live[int(x[5:])].group_of for x in (a, n, s)] == [None, int(a[5:]), int(a[5:])]

        assert core["c"].delete(f"{URL}/{a}", headers=core["james"]).status_code == 200
        closes(air, a, "closed")
        closes(nixos, n, "closed")
        closes(studio, s, "closed")
        told = [next_of(app, "pane_ctl") for _ in range(3)]
        assert [(t["id"], t["op"], t["reason"]) for t in told] == [(x, "closed", "closed") for x in (a, n, s)]
        eventually(lambda: listed(core) == set())     # the record follows the nodes' and apps' word
        assert core["c"].delete(f"{URL}/{n}", headers=core["james"]).status_code == 200   # an EXT-65 app's own, after

        a, n, s = opened_group(core, (air, nixos, studio), app)              # again, closed in the app
        app.send_json({"t": "pane_ctl", "id": a, "op": "close", "reason": "tab closed"})
        closes(air, a, "tab closed")
        closes(nixos, n, "tab closed")
        closes(studio, s, "tab closed")
        told = [next_of(app, "pane_ctl") for _ in range(3)]
        assert [(t["id"], t["op"], t["reason"]) for t in told] == [(x, "closed", "tab closed") for x in (a, n, s)]
        eventually(lambda: listed(core) == set())
    eventually(lambda: {r["close_reason"] for r in rows(core, "SELECT close_reason FROM panes")} == {"closed",
                                                                                                   "tab closed"})


def test_closing_a_member_closes_only_it(core):
    with three(core) as ((air, nixos, studio), app, (a, n, s)):
        assert core["c"].delete(f"{URL}/{n}", headers=core["james"]).status_code == 200
        closes(nixos, n, "closed")
        eventually(lambda: listed(core) == {a, s})
        app.send_json({"t": "pane_ctl", "id": s, "op": "close", "reason": "done"})
        closes(studio, s, "done")
        eventually(lambda: listed(core) == {a})       # a close from the app is recorded just after it's said


def test_a_groups_first_left_out_of_panes_held_closes_its_members(core, monkeypatch):
    """waterfall, [18915]: an app leaving the first out of its panes_held closed it, so its members close too. One
    that lists only the first (an app from before groups) keeps it, and its members close as any it lost do."""
    monkeypatch.setattr(panes, "HELD_GRACE", 0)
    with three(core) as ((air, nixos, studio), app, (a, n, s)):
        app.send_json({"t": "panes_held", "ids": [n, s]})
        closes(air, a, "app let go")
        closes(nixos, n, "app let go")
        closes(studio, s, "app let go")
        told = [next_of(app, "pane_ctl") for _ in range(2)]                  # the members, as any close is told
        assert [(t["id"], t["op"]) for t in told] == [(n, "closed"), (s, "closed")]
        eventually(lambda: listed(core) == set())
        a, n, s = opened_group(core, (air, nixos, studio), app)
        app.send_json({"t": "panes_held", "ids": [a]})
        closes(nixos, n, "app let go")
        closes(studio, s, "app let go")
        eventually(lambda: listed(core) == {a})


def test_a_groups_first_losing_its_node_closes_nothing_else(soon, core):
    """waterfall, [18915]: the apps go on showing the other machines while the first's node is away, so its going
    closes only the first. Its person closing it after (already gone) still closes the rest."""
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app, stream(c, core["studio"], STUDIO) as studio:
        for close in ("pane_ctl", "DELETE"):
            with stream(c, core["air"], AIR) as air:
                a, s = opened_group(core, (air, studio), app)
            closed = next_of(app, "pane_ctl")                           # unclaimed: closed, as its node's gone
            assert (closed["id"], closed["reason"]) == (a, "node_gone")
            eventually(lambda: listed(core) == {s})
            app.send_json({"t": "pane", "id": s, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "h"}})
            assert next_of(studio, "pane")["event"]["block"] == "h"     # the studio's carries on
            if close == "pane_ctl":
                app.send_json({"t": "pane_ctl", "id": a, "op": "close", "reason": "tab closed"})
            else:
                assert c.delete(f"{URL}/{a}", headers=james).status_code == 200
            why = "tab closed" if close == "pane_ctl" else "closed"
            closes(studio, s, why)
            assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": s, "op": "closed", "reason": why}
            eventually(lambda: listed(core) == set())
