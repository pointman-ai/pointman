"""Panes that open on every node (EXT-65; James, thread 17979 [18763]: live traces show every machine's activity): a
pane its manifest declares `machines = "all"`, opened with no machine named, opens on each machine whose node runs
its extension, and answers the first as one pane would, with `group` holding them all. Each member is an ordinary
pane, and each machine keeps its own snapshot; a machine whose node is away joins with what it last showed."""

import json
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient

from messageboard.extensions.manifest import ManifestError, parse
from messageboard.server import panes
from messageboard.server.app import create_app
from tests.conftest import put_in_catalogue
from tests.test_extensions import MINIMAL
from tests.test_server import make_token
from tests.test_terminals import eventually, next_of, rows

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
STUDIO = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
          "kinds": ["pane.open"], "extensions": RUNNING}
AIR = {**STUDIO, "node": "air-rs", "machine": "air"}
APP = {"t": "hello", "protocol": 1, "kind": "app", "app": "iPhone", "version": "2.0"}
URL = "/v1/workspaces/ws_1/panes"
LIVE = {"extension": "trace", "open": "live", "target": {}}


def blocks(machine: str) -> list[dict]:
    return [{"type": "heading", "id": "h", "text": f"Live on {machine}"}]


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        put_in_catalogue(tmp_path / "board.db", {"extension.toml": TRACE})
        yield {"c": c, "studio": make_token(tmp_path, "mac", "agent"), "air": make_token(tmp_path, "air", "agent"),
               "james": make_token(tmp_path, "james", "admin"), "data": tmp_path}


@contextmanager
def stream(c, headers, hello):
    with c.websocket_connect("/v1/stream", headers=headers) as ws:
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
        r = c.post(URL, headers=james, json={**LIVE, "context": {"thread": "thr_17979"}})
        assert r.status_code == 201, r.text
        out = r.json()
        group = out.pop("group")
        assert [(g["machine"], g["state"], g["group"]) for g in group] == [("air", "opening", None),
                                                                          ("studio", "opening", None)]
        assert {**out, "group": None} == group[0] and out["id"].startswith("pane_")   # the first, as one pane is
        a, s = group[0]["id"], group[1]["id"]
        assert a != s
        for node, pid, machine in ((air, a, "air"), (studio, s, "studio")):
            cmd = next_of(node, "command")
            assert cmd["machine"] == machine and cmd["params"] == {
                "pane": pid, "extension": "trace", "open": "live", "target": {},
                "context": {"thread": "thr_17979"}, "viewer": {"person": "james"}}
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": machine})
            assert next_of(app, "pane_ctl")["id"] == pid
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": blocks(machine)})
            assert next_of(app, "pane") == {"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": blocks(machine)}
        kept(core, "air", "studio")                                       # never over each other
        assert [(r["machine"], r["key"]) for r in rows(core, "SELECT machine, key FROM panes ORDER BY id")] == \
            [(m, panes.key_of("trace", "live", {}, m)) for m in ("air", "studio")]   # as a restart restores them

        # each is an ordinary pane: an input goes to its own node, and closing one leaves the other
        tap = {"t": "pane", "id": s, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "h"}}
        app.send_json(tap)
        assert next_of(studio, "pane") == tap
        listed = c.get(URL, headers=james).json()
        assert [(p["id"], p["machine"], p["state"], p["group"]) for p in listed] == \
            [(a, "air", "open", None), (s, "studio", "open", None)]
        assert c.delete(f"{URL}/{a}", headers=james).status_code == 204
        assert next_of(air, "pane_ctl") == {"t": "pane_ctl", "id": a, "op": "close", "reason": "closed"}
        assert [p["id"] for p in c.get(URL, headers=james).json()] == [s]
    eventually(lambda: len(rows(core, "SELECT 1 FROM audit WHERE action = 'pane.opened'")) == 2)
    opened = [json.loads(r["detail"]) for r in rows(core, "SELECT detail FROM audit WHERE action = 'pane.opened' "
                                                          "ORDER BY id")]
    assert [d["machine"] for d in opened] == ["air", "studio"]


def test_a_named_machine_opens_just_that_one(core):
    c, james = core["c"], core["james"]
    with stream(c, core["studio"], STUDIO) as studio, stream(c, core["air"], AIR) as air, \
            stream(c, james, APP) as app:
        group = c.post(URL, headers=james, json=LIVE).json()["group"]
        filled(air, app, group[0]["id"], "air")
        filled(studio, app, group[1]["id"], "studio")
        kept(core, "air", "studio")
        r = c.post(URL, headers=james, json={**LIVE, "machine": "studio"})
        assert r.status_code == 201, r.text
        out = r.json()
        assert out["machine"] == "studio" and out["state"] == "opening" and out["group"] is None
        assert out["snapshot"]["blocks"] == blocks("studio")             # that machine's own, drawn at once
        assert next_of(studio, "command")["params"]["pane"] == out["id"]
        # a pane that isn't declared all opens on one machine, as ever
        one = c.post(URL, headers=james, json={**LIVE, "open": "runs"}).json()
        assert one["machine"] == "air" and one["group"] is None
        assert next_of(air, "command")["params"]["pane"] == one["id"]
        # a machine that doesn't run it: 409, as for any pane
        assert c.post(URL, headers=james, json={**LIVE, "machine": "nixos"}).status_code == 409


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
                group = c.post(URL, headers=james, json=LIVE).json()["group"]
                filled(air, app, group[0]["id"], "air")
                filled(studio, app, group[1]["id"], "studio")
                kept(core, "air", "studio")
            # the Air asleep: studio opens, and the Air joins as away, with what it last showed
            r = c.post(URL, headers=james, json=LIVE)
            assert r.status_code == 201, r.text
            out = r.json()
            assert [(g["machine"], g["state"], bool(g["id"])) for g in out["group"]] == \
                [("studio", "opening", True), ("air", "away", False)]
            assert out["id"] == out["group"][0]["id"] and out["machine"] == "studio"
            assert out["group"][0]["snapshot"]["blocks"] == blocks("studio")
            away = out["group"][1]
            assert away["snapshot"]["blocks"] == blocks("air") and away["snapshot"]["as_of"].endswith("Z")
            assert away["format"] == "blocks" and away["title"] == "Live · air"
            assert next_of(studio, "command")["params"]["pane"] == out["id"]
            # the Air's own, named: away, as one pane is
            one = c.post(URL, headers=james, json={**LIVE, "machine": "air"}).json()
            assert one["state"] == "away" and one["snapshot"]["blocks"] == blocks("air") and one["group"] is None
        # every node away: the first away one answers, and the group is what each last showed
        out = c.post(URL, headers=james, json=LIVE).json()
        assert out["state"] == "away" and out["id"] is None and out["machine"] == "air"
        assert [(g["machine"], g["state"]) for g in out["group"]] == [("air", "away"), ("studio", "away")]


def test_a_node_back_claims_its_member_again(core):
    """A member outlives its node's stream dropping, as any pane does: its node claims it straight after its hello,
    by the same extension, pane, target and person, and it carries on."""
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app, stream(c, core["studio"], STUDIO) as studio:
        with stream(c, core["air"], AIR) as air:
            a, s = (g["id"] for g in c.post(URL, headers=james, json=LIVE).json()["group"])
            filled(air, app, a, "air")
            filled(studio, app, s, "studio")
        eventually(lambda: {p["id"]: p["state"] for p in c.get(URL, headers=james).json()} == {a: "away", s: "open"})
        with stream(c, core["air"], AIR) as air:
            air.send_json({"t": "pane_ctl", "op": "resume", "panes": [
                {"id": a, "extension": "trace", "open": "live", "target": {}, "person": "james"}]})
            assert next_of(air, "pane_ctl") == {"t": "pane_ctl", "id": a, "op": "resend"}
            air.send_json({"t": "pane", "id": a, "seq": 1, "op": "set", "blocks": blocks("air")})
            assert next_of(app, "pane")["id"] == a
            assert {p["id"]: p["state"] for p in c.get(URL, headers=james).json()} == {a: "open", s: "open"}


def test_a_group_counts_every_member_against_the_limit(core, monkeypatch):
    """At most OPEN_PER_PERSON open at once: a group opens whole or not at all."""
    monkeypatch.setattr(panes, "OPEN_PER_PERSON", 3)
    c, james = core["c"], core["james"]
    with stream(c, core["studio"], STUDIO), stream(c, core["air"], AIR):
        assert c.post(URL, headers=james, json=LIVE).status_code == 201
        assert c.post(URL, headers=james, json={**LIVE, "machine": "air"}).status_code == 201
        r = c.post(URL, headers=james, json=LIVE)
        assert r.status_code == 429 and "opens on 2 machines" in r.json()["error"]["message"]
        assert len(c.get(URL, headers=james).json()) == 3                  # none of that group opened
