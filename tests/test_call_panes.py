"""Call panes (docs/dev/call.md; VOICE-3, thread 17032): a sixth pane format, sound both ways on a direct path only.
Core checks its open exactly as a video pane's (the sealed key, the device's signature, a paired device's token),
checks the `call {down, up}` its node's `opened` says, drops every `pane` frame for it either way, is never idle
while it's direct, and records the bytes its node's paths carried each way."""

import json
import time
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient

from messageboard.extensions.manifest import parse
from messageboard.server import db, panes
from messageboard.server.app import create_app
from tests import stream_wire
from tests.conftest import put_in_catalogue
from tests.test_panes import claim
from tests.test_server import make_token
from tests.test_terminals import device_key, eventually, next_of, rows, sealed_key, sign, stream
from tests.test_video_panes import APP, CAM_RUNNING, DIRECT, GITHUB, URL, VIDEO, made, started, video_open

VOICE = """
[extension]
id = "voice"
name = "Voice"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "pointman_voice"]
runtime = "python3.12"

[[panes]]
id = "call"
title = "Call"
format = "call"
opens = ["command"]

[[panes]]
id = "calls"
title = "Calls"
format = "blocks"
opens = ["menu"]
"""
NODE = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["pane.open"], "extensions": [CAM_RUNNING, GITHUB, {"id": "voice", "version": "0.1.0", "state": "running"}]}
CALL = {"down": {"codec": "opus", "rate": 48000, "channels": 1}, "up": {"codec": "opus", "rate": 16000, "channels": 1}}


def with_voice(c, tmp_path) -> dict:
    """made()'s phone, node and cam, with the voice extension in the catalogue too."""
    out = made(c, tmp_path)
    put_in_catalogue(tmp_path / "board.db", {"extension.toml": VOICE})
    return out


@pytest.fixture
def core(tmp_path, monkeypatch):
    started(tmp_path, monkeypatch)
    with TestClient(create_app(tmp_path)) as c:
        yield with_voice(c, tmp_path)


def call_open(core, **over) -> tuple[dict, dict]:
    """A call pane's open as the app makes it (its key sealed with kind call), and the payload it signed."""
    key, _ = sealed_key("studio", "call")
    return video_open(core, **{"extension": "voice", "open": "call", "target": {"thread": "thr_17032"}, "sealedKey": key,
                               **over})


def opened(core, node, app, **over) -> str:
    """A call pane opened, taken by its node, and said to be open, with where to reach it: its id."""
    body, asked = call_open(core, **over)
    r = core["c"].post(URL, headers=core["james"], json={**body, "signed": sign(core["k"], core["fp"], **asked)})
    assert r.status_code == 201, r.text
    pid = r.json()["pane"]["id"]["value"]
    assert next_of(node, "command")["params"]["pane"] == pid
    node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "Call", "call": CALL,
                    "direct": DIRECT})
    assert next_of(app, "pane_ctl")["op"] == "opened"
    return pid


def test_a_manifest_declares_a_call_pane():
    m = parse(VOICE)
    assert [(p.id, p.format) for p in m.panes] == [("call", "call"), ("calls", "blocks")]
    from messageboard.server.v1.extensions import extension_out
    assert extension_out(m).panes[0].format == "call"
    assert set(panes.DIRECT_ONLY) == {"video", "call"} and "call" in panes.FORMATS


def test_a_call_pane_opens_as_a_video_pane_does(core):
    """Refused without a machine, a key or an open id (422), without a device's signature that checks or from a token
    that isn't a paired device's (403), and a key on the extension's other pane (422). Allowed, the node gets the
    key, open id and signature unchanged, the record says call, and the key is kept only until the pane closes."""
    c, james, k, fp = core["c"], core["james"], core["k"], core["fp"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = call_open(core)
        signed = sign(k, fp, **asked)
        for change, status, why in (({"machine": None}, 422, "machine"),
                                    ({"sealedKey": None}, 422, "sealed_key"),
                                    ({"sealedKey": "AAAA"}, 422, "sealed_key"),
                                    ({"openId": None}, 422, "open_id"),
                                    ({"signed": None}, 403, "signed")):
            r = c.post(URL, headers=james, json={**body, "signed": signed, **change})
            assert r.status_code == status and why in r.json()["error"]["message"], (change, r.text)
            assert "a call pane" in r.json()["error"]["message"] or why == "open_id", r.text
        other, _ = device_key()
        for bad, why in ((sign(k, "0000-0000-0000-0000", **asked), "device"),
                         (sign(other, fp, **asked), "doesn't verify"),
                         (sign(k, fp, **{**asked, "op": "terminal.open"}), "op"),
                         (sign(k, fp, **{**asked, "open": "calls"}), "open"),
                         (sign(k, fp, **{**asked, "extension": "cam"}), "extension"),
                         (sign(k, fp, **{**asked, "target": {"thread": "thr_1"}}), "target"),
                         (sign(k, fp, **{**asked, "machine": "nixos"}), "machine"),
                         (sign(k, fp, **{**asked, "sealed_key_sha256": "0" * 64}), "sealed_key_sha256")):
            r = c.post(URL, headers=james, json={**body, "signed": bad})
            assert r.status_code == 403 and why in r.json()["error"]["message"], (why, r.text)
        # his token that isn't a paired device's: a signature that checks is no use from it
        cli = make_token(core["data"], "james", "admin")
        r = c.post(URL, headers=cli, json={**body, "signed": signed})
        assert r.status_code == 403 and "paired as a device" in r.json()["error"]["message"], r.text
        # the extension's blocks pane takes none of them
        for extra in ({"sealedKey": body["sealedKey"]}, {"openId": body["openId"]}, {"signed": signed}):
            r = c.post(URL, headers=james, json={"extension": "voice", "open": "calls", "machine": {"value": "studio"},
                                                 **extra})
            assert r.status_code == 422 and "a video or call pane's only" in r.json()["error"]["message"], r.text
        assert not rows(core, "SELECT 1 FROM panes")                       # nothing opened by any of those

        r = c.post(URL, headers=james, json={**body, "signed": signed})
        assert r.status_code == 201, r.text
        out = r.json()["pane"]
        pid = out["id"]["value"]
        assert (out["state"], out["format"], out["machine"]) == ("STATE_OPENING", "PANE_FORMAT_CALL", {"value": "studio"})
        assert "snapshot" not in out
        cmd = next_of(node, "command")
        assert cmd["kind"] == "pane.open" and cmd["params"] == {
            "pane": pid, "extension": "voice", "open": "call", "target": {"thread": "thr_17032"},
            "context": {"thread": "thr_11576"}, "viewer": {"person": "james"},
            "sealed_key": body["sealedKey"], "open_id": body["openId"], "signed": signed}     # unchanged
        [row] = rows(core, "SELECT *, (SELECT name FROM machines WHERE id = panes.machine_id) AS machine FROM panes")
        assert row["format"] == "call" and body["sealedKey"] not in json.dumps(row, default=str)
        [audited] = rows(core, "SELECT detail FROM audit WHERE action = 'pane.opened'")
        assert json.loads(audited["detail"]) == {"machine": "studio", "extension": "voice", "pane": "call",
                                                 "format": "call", "device": fp}
        live = c.app.state.ctx.streams.panes.live[int(pid[5:])]
        assert (live.direct_only, live.expects) == (True, "call")
        app.send_json({"t": "pane_ctl", "id": pid, "op": "close", "reason": "left"})
        assert next_of(node, "pane_ctl")["op"] == "close"
    eventually(lambda: rows(core, "SELECT close_reason FROM panes") == [{"close_reason": "left"}])
    [job] = rows(core, "SELECT params, status FROM requests WHERE kind = 'pane.open'")
    assert job["status"] == "done" and "sealed_key" not in json.loads(job["params"])


def test_a_call_panes_opened_says_its_sound_each_way(core):
    """`opened`'s `call` has `down` and `up`, each a video pane's `audio` shape, checked, only its own fields; one
    that isn't well formed drops the whole `opened`. Its `direct` passes as a video pane's."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = call_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(core["k"], core["fp"], **asked)}).json()["pane"]["id"]["value"]
        next_of(node, "command")
        opus = CALL["down"]
        frame = {"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "Call", "direct": DIRECT}
        # as they are on the wire, those no Frame holds too ("opus", a rate of 16000.5, channels true): the standard
        # JSON reads 16000.0 as 16000, so a whole rate written as a float is no bad one any more
        for bad in (None, "opus", {}, {"down": opus}, {"up": opus}, {"down": opus, "up": None},
                    {"down": opus, "up": {**opus, "codec": "OPUS!"}}, {"down": {**opus, "rate": 4000}, "up": opus},
                    {"down": opus, "up": {**opus, "rate": 96001}}, {"down": opus, "up": {**opus, "rate": 16000.5}},
                    {"down": {**opus, "channels": 3}, "up": opus}, {"down": opus, "up": {**opus, "channels": True}},
                    {"down": opus, "up": {"rate": 16000, "channels": 1}}):
            node.send_text(stream_wire.text_with(frame, "paneCtl.opened.call", bad))   # not well formed: dropped
        # a video's shape is no call's
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "Call", "video": VIDEO})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "Call in #board-eng",
                        "call": {"down": {**CALL["down"], "x": 1}, "up": CALL["up"], "secret": "dropped"},
                        "video": VIDEO, "direct": {**DIRECT, "secret": "dropped"}})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "opened", "format": "call",
                                                    "title": "Call in #board-eng", "call": CALL, "direct": DIRECT}
        listed = c.get(URL, headers=james).json()["panes"]
        assert [(p["id"]["value"], p["state"], p["format"]) for p in listed] == [(pid, "STATE_OPEN", "PANE_FORMAT_CALL")]


def test_a_call_panes_frames_never_go_through_core(core):
    """Every `pane` frame for a call pane is dropped, the node's and the apps'; its `pane_ctl` passes, `direct` as
    a video pane's; and its node's `closed` counts each way are recorded, not passed on."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": [{"name": "t", "text": {"markdown": "a caption"}}]})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "Call with loupe"})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "title", "title": "Call with loupe"}
        app.send_json({"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "mute"}})
        app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {"thread": "thr_1"}})
        assert next_of(node, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "context",
                                                     "context": {"thread": "thr_1"}}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": True}
        assert c.app.state.ctx.streams.panes.live[int(pid[5:])].direct is True

        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "no_viewer", "bytes_down": 96000,
                        "bytes_up": 32000})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "no_viewer"}
    eventually(lambda: rows(core, "SELECT bytes_down, bytes_up, close_reason FROM panes")
               == [{"bytes_down": 96000, "bytes_up": 32000, "close_reason": "no_viewer"}])
    [audited] = rows(core, "SELECT detail FROM audit WHERE action = 'pane.closed'")
    detail = json.loads(audited["detail"])
    assert (detail["bytes_down"], detail["bytes_up"]) == (96000, 32000)
    assert not rows(core, "SELECT 1 FROM pane_snapshots")                # no snapshot: core never saw a frame


def test_a_call_pane_closed_by_its_app_records_the_counts_its_node_sends_after(core):
    """As for video: core lets the pane go when its app or core closes it, then waits for the node's `closed`, whose
    counts it records once, both ways (a bad count is left out, the other kept)."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        other = opened(core, node, app)
        app.send_json({"t": "pane_ctl", "id": pid, "op": "close", "reason": "left"})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "left"}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "left", "bytes_down": 9000,
                        "bytes_up": 3000})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "left", "bytes_down": 1,
                        "bytes_up": 1})                                                      # once
        assert c.delete(f"{URL}/{other}", headers=james).status_code == 200
        assert next_of(node, "pane_ctl")["id"] == other
        closed = {"t": "pane_ctl", "id": other, "op": "closed", "reason": "closed", "bytes_up": 5}
        node.send_text(stream_wire.text_with(closed, "paneCtl.closed.bytesDown", -1))   # no Frame: dropped whole
        node.send_json({"t": "pane_ctl", "id": other, "op": "closed", "reason": "closed", "bytes_down": 1 << 62,
                        "bytes_up": 700})
        eventually(lambda: rows(core, "SELECT id, bytes_down, bytes_up FROM panes ORDER BY id")
                   == [{"id": int(pid[5:]), "bytes_down": 9000, "bytes_up": 3000},
                       {"id": int(other[5:]), "bytes_down": None, "bytes_up": 700}])


@pytest.fixture
def fast(monkeypatch):
    monkeypatch.setattr(panes, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(panes, "IDLE_SECONDS", 1.0)


def test_a_direct_call_pane_isnt_idle_here(fast, core):
    """Its sound never reaches core, so while a path is attached it's never idle; once none is, it is."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})
        assert next_of(app, "pane_ctl")["op"] == "direct"
        time.sleep(1.5)                                                  # past IDLE_SECONDS: still open
        assert int(pid[5:]) in c.app.state.ctx.streams.panes.live
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": False})
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": False}
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "idle"}
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "idle"}


def test_a_call_pane_opens_as_a_call_and_nothing_else_does(core):
    """A call pane its node opens as video or blocks closes, and so does a video pane it opens as a call, or a pane
    opened without a key that it says is a call."""
    c, james, k, fp = core["c"], core["james"], core["k"], core["fp"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        for fmt, extra in (("video", {"video": VIDEO}), ("blocks", {})):
            body, asked = call_open(core)
            pid = c.post(URL, headers=james, json={**body, "signed": sign(k, fp, **asked)}).json()["pane"]["id"]["value"]
            next_of(node, "command")
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": fmt, "title": "x", **extra})
            why = "opened as a call pane"
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}
            assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": why}

        body, asked = video_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(k, fp, **asked)}).json()["pane"]["id"]["value"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "x", "call": CALL})
        why = "opened as a video pane"
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": why}

        pid = c.post(URL, headers=james, json={"extension": "voice", "open": "calls",
                                               "machine": {"value": "studio"}}).json()["pane"]["id"]["value"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})        # not direct-only: dropped
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "x", "call": CALL})
        why = "not opened as a call pane"
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": why}


def test_a_pane_the_catalogue_doesnt_know_opens_as_its_node_says(core):
    """An extension a node runs from a folder of its own: a pane of it opened with a key is direct-only, recorded as
    video until its node's `opened` says call, which core then records, so a restart keeps it a call; one it opens as
    neither closes."""
    c, james, k, fp = core["c"], core["james"], core["k"], core["fp"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = call_open(core, extension="github", open="huddle")
        pid = c.post(URL, headers=james, json={**body, "signed": sign(k, fp, **asked)}).json()["pane"]["id"]["value"]
        assert rows(core, "SELECT format FROM panes") == [{"format": "video"}]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "call", "title": "Huddle", "call": CALL})
        assert next_of(app, "pane_ctl")["format"] == "call"
        eventually(lambda: rows(core, "SELECT format FROM panes") == [{"format": "call"}])
        assert c.app.state.ctx.streams.panes.live[int(pid[5:])].expects == "call"

        body, asked = call_open(core, extension="github", open="huddle")
        pid = c.post(URL, headers=james, json={**body, "signed": sign(k, fp, **asked)}).json()["pane"]["id"]["value"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "x"})
        why = "opened as a video or call pane"
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}


def test_a_call_pane_left_open_by_the_last_core_stays_one(tmp_path, monkeypatch):
    """After core restarts, a call pane its node claims is still a call pane: its frames still dropped, no resend
    asked of it, and direct again once its node says so."""
    started(tmp_path, monkeypatch)
    with TestClient(create_app(tmp_path)) as c:
        first = with_voice(c, tmp_path)
        with stream(c, first["mac"], NODE) as node, stream(c, first["james"], APP) as app:
            pid = opened(first, node, app)
    cx = db.connect(tmp_path / "board.db")
    try:
        cx.execute("UPDATE panes SET closed_at = NULL, close_reason = NULL")   # as a core that died would leave it
        relay = panes.Relay(SimpleNamespace(apps={}), tmp_path / "board.db")
        relay.restore(panes.left_open(cx))
        restored = relay.live[int(pid[5:])]
        assert (restored.direct_only, restored.expects, restored.format) == (True, "call", "call")
    finally:
        cx.close()
    with TestClient(create_app(tmp_path)) as c:
        james, mac = first["james"], first["mac"]
        eventually(lambda: [p["state"] for p in c.get(URL, headers=james).json().get("panes", [])] == ["STATE_AWAY"])
        with stream(c, james, APP) as app, stream(c, mac, NODE) as node:
            node.send_json({"t": "pane_ctl", "op": "resume",
                            "panes": [claim(pid, extension="voice", open="call", target={"thread": "thr_17032"})]})
            node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})
            assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": True}
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": []})
            node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "Call"})
            assert next_of(app, "pane", "pane_ctl")["op"] == "title"
            app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {}})
            assert next_of(node, "pane_ctl")["op"] == "context"                 # no resend before it
