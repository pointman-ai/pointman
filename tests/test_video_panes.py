"""Video panes (docs/dev/video.md; #extensions "Cam", thread 11576): a fifth pane format, whose frames are sealed
and go on a direct path only. Core checks the open's sealed key and device signature and passes them to the
node, drops every `pane` frame for a video pane either way, relays where the node can be reached and whether a
path is attached (a direct pane is never idle here), and records the bytes the node's paths carried."""

import base64
import hashlib
import json
import os
import time
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient

from messageboard.extensions.manifest import parse
from messageboard.server import db, names, panes
from messageboard.server.app import create_app
from tests import stream_wire
from tests.conftest import put_in_catalogue
from tests.test_panes import claim
from tests.test_server import make_token
from tests.test_terminals import device, device_key, eventually, next_of, rows, sealed_key, sign, stream

CAM = """
[extension]
id = "cam"
name = "Cam"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "cam"]
runtime = "python3.12"

[[panes]]
id = "live"
title = "Camera"
format = "video"
opens = ["menu", "command"]

[[panes]]
id = "cameras"
title = "Cameras"
format = "blocks"
opens = ["menu"]
"""
CAM_RUNNING = {"id": "cam", "version": "0.1.0", "state": "running"}
GITHUB = {"id": "github", "version": "0.1.0", "state": "running"}       # a pane the catalogue doesn't know
NODE = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["pane.open"], "extensions": [CAM_RUNNING, GITHUB]}
APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "iPhone", "version": "2.0"}
VIDEO = {"codec": "mjpeg", "width": 1280, "height": 720, "fps": 15}
DIRECT = {"port": 7744, "addrs": ["192.168.1.20"], "iroh": "k3vx9q", "relay": "https://relay.pointman.ai"}
URL = "/v1/workspaces/ws_1/panes"


def started(tmp_path, monkeypatch) -> dict:
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    return {"data": tmp_path}


@pytest.fixture
def core(tmp_path, monkeypatch):
    started(tmp_path, monkeypatch)
    with TestClient(create_app(tmp_path)) as c:
        yield made(c, tmp_path)


def made(c, tmp_path) -> dict:
    """James's phone (a device's app, with its key registered), the Mac's node, and cam in the catalogue."""
    put_in_catalogue(tmp_path / "board.db", {"extension.toml": CAM})
    james = make_token(tmp_path, "james", "admin")
    device(tmp_path, "james")
    k, public = device_key()
    r = c.post("/v1/me/devices", headers=james, json={"device": {"label": "iPhone", "key": public, "kind": "KIND_MOBILE"}})
    assert r.status_code == 201, r.text
    fp = r.json()["device"]["fingerprint"]
    conn = db.connect(tmp_path / "board.db")
    try:      # the Mac's machine, as core knows it (a request names one it knows; an answer gives both halves)
        studio = {"id": f"machine_{names.machine_number(conn, 'studio')}", "name": "studio"}
    finally:
        conn.close()
    return {"c": c, "data": tmp_path, "james": james, "k": k, "fp": fp, "mac": make_token(tmp_path, "mac", "agent"),
            "studio": studio, "iphone": {"id": r.json()["device"]["id"], "name": "iphone"}}


def video_open(core, **over) -> tuple[dict, dict]:
    """A video pane's open as the app makes it (CreatePane's request), and the payload it signed."""
    key, _ = sealed_key("studio", "video")
    body = {"extension": {"id": "cam"}, "open": "live", "machine": {"name": "studio"}, "target": {"device": "0"},
            "context": {"thread": {"id": "thr_11576"}}, "sealedKey": key, "openId": "open_" + os.urandom(8).hex()}
    body.update(over)
    asked = {"op": "pane.open", "ws": "ws_1", "machine": body["machine"]["name"], "extension": body["extension"]["id"],
             "open": body["open"], "target": body["target"], "open_id": body["openId"],
             "sealed_key_sha256": hashlib.sha256(base64.b64decode(body["sealedKey"])).hexdigest()}
    return body, asked


def opened(core, node, app) -> str:
    """A video pane opened, taken by its node, and said to be open, with where to reach it: its id."""
    body, asked = video_open(core)
    r = core["c"].post(URL, headers=core["james"], json={**body, "signed": sign(core["k"], core["fp"], **asked)})
    assert r.status_code == 201, r.text
    pid = r.json()["pane"]["id"]
    assert next_of(node, "command")["params"]["pane"] == pid
    node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "Camera", "video": VIDEO,
                    "direct": DIRECT})
    assert next_of(app, "pane_ctl")["op"] == "opened"
    return pid


def test_a_manifest_declares_a_video_pane():
    m = parse(CAM)
    assert [(p.id, p.format) for p in m.panes] == [("live", "video"), ("cameras", "blocks")]
    from messageboard.server.v1.extensions import extension_out
    assert extension_out(m).panes[0].format == "video"


def test_a_video_pane_opens_with_its_key_and_a_devices_signature(core):
    """Core refuses a video pane's open without a sealed key (422) or a device's signature that checks (403), and
    a key on any other pane (422); it passes the key, open id and signature to the node, and keeps the key
    nowhere but the job, until the pane closes."""
    c, james, k, fp = core["c"], core["james"], core["k"], core["fp"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = video_open(core)
        signed = sign(k, fp, **asked)
        for change, status, why in (({"sealedKey": None}, 422, "sealed_key"),
                                    ({"sealedKey": "AAAA"}, 422, "sealed_key"),
                                    ({"machine": None}, 422, "machine"),
                                    ({"signed": None}, 403, "signed"),
                                    ({"openId": None}, 422, "open_id")):
            r = c.post(URL, headers=james, json={**body, "signed": signed, **change})
            assert r.status_code == status and why in r.json()["error"]["message"], (change, r.text)
        other, _ = device_key()
        for bad, why in ((sign(k, "0000-0000-0000-0000", **asked), "device"),
                         (sign(other, fp, **asked), "doesn't verify"),
                         (sign(k, fp, **{**asked, "op": "terminal.open"}), "op"),
                         (sign(k, fp, **{**asked, "extension": "github"}), "extension"),
                         (sign(k, fp, **{**asked, "open": "cameras"}), "open"),
                         (sign(k, fp, **{**asked, "target": {"device": "1"}}), "target"),
                         (sign(k, fp, **{**asked, "machine": "nixos"}), "machine"),
                         (sign(k, fp, **{**asked, "open_id": "open_" + "0" * 16}), "open_id"),
                         (sign(k, fp, **{**asked, "sealed_key_sha256": "0" * 64}), "sealed_key_sha256"),
                         (sign(k, fp, **{**asked, "ts": int(time.time()) - 300}), "ts"),
                         (sign(k, fp, **{x: v for x, v in asked.items() if x != "target"}), "target")):
            r = c.post(URL, headers=james, json={**body, "signed": bad})
            assert r.status_code == 403 and why in r.json()["error"]["message"], (why, r.text)
        # a token of his that isn't a device's (the admin token agents can read, B2): its signature is no use
        cli = make_token(core["data"], "james", "admin")
        assert c.post(URL, headers=cli, json={**body, "signed": signed}).status_code == 403
        # any other pane takes none of them
        blocks = {"extension": {"id": "cam"}, "open": "cameras", "machine": {"name": "studio"}}
        for extra in ({"sealedKey": body["sealedKey"]}, {"openId": body["openId"]}, {"signed": signed}):
            r = c.post(URL, headers=james, json={**blocks, **extra})
            assert r.status_code == 422 and "a video or call pane's only" in r.json()["error"]["message"], r.text
        # a pane the catalogue doesn't know is a video one when its open brings a key, so it's signed too
        assert c.post(URL, headers=james, json={"extension": {"id": "github"}, "open": "view", "machine": {"name": "studio"},
                                                "sealedKey": body["sealedKey"]}).status_code == 403
        assert c.post(URL, headers=james, json={"extension": {"id": "github"}, "open": "view",
                                                "openId": body["openId"]}).status_code == 422
        assert not rows(core, "SELECT 1 FROM panes")                       # nothing opened by any of those

        r = c.post(URL, headers=james, json={**body, "signed": signed})
        assert r.status_code == 201, r.text
        out = r.json()["pane"]
        pid = out["id"]
        assert (out["state"], out["format"], out["machine"]) == ("STATE_OPENING", "PANE_FORMAT_VIDEO", core["studio"])
        assert "snapshot" not in out
        cmd = next_of(node, "command")
        assert cmd["kind"] == "pane.open" and cmd["params"] == {
            "pane": pid, "extension": "cam", "open": "live", "target": {"device": "0"},
            "context": {"thread": "thr_11576"}, "viewer": {"person": "james"},
            "sealed_key": body["sealedKey"], "open_id": body["openId"], "signed": signed}     # unchanged
        [row] = rows(core, "SELECT *, (SELECT name FROM machines WHERE id = panes.machine_id) AS machine FROM panes")
        assert row["format"] == "video" and body["sealedKey"] not in json.dumps(row, default=str)
        [audited] = rows(core, "SELECT detail FROM audit WHERE action = 'pane.opened'")
        assert json.loads(audited["detail"]) == {"machine": "studio", "extension": "cam", "pane": "live",
                                                 "format": "video", "device": fp}
        app.send_json({"t": "pane_ctl", "id": pid, "op": "close", "reason": "done"})
        assert next_of(node, "pane_ctl")["op"] == "close"
    eventually(lambda: rows(core, "SELECT close_reason FROM panes") == [{"close_reason": "done"}])
    [job] = rows(core, "SELECT params, status FROM requests WHERE kind = 'pane.open'")
    kept = json.loads(job["params"])
    assert job["status"] == "done" and "sealed_key" not in kept and kept["open_id"] == body["openId"]
    assert not [r for r in rows(core, "SELECT detail FROM audit") if body["sealedKey"] in (r["detail"] or "")]


def test_a_video_panes_frames_never_go_through_core(core):
    """Every `pane` frame for a video pane is dropped, the node's and the apps'; its `opened` passes with what
    its frames are and where to reach the node, `direct` passes as a terminal's does, both checked, and the
    bytes its paths carried are recorded when it closes, not passed on."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = video_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(core["k"], core["fp"], **asked)}).json()["pane"]["id"]
        next_of(node, "command")
        for bad in ({"codec": "mjpeg", "width": 0, "height": 720, "fps": 15},
                    {"codec": "MJPEG!", "width": 1280, "height": 720, "fps": 15},
                    {"codec": "mjpeg", "width": 1280, "height": 70000, "fps": 15},
                    {"codec": "mjpeg", "width": 1280, "height": 720, "fps": 0}, None):
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "Camera",
                            "video": bad})                          # not well formed: dropped
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "MacBook Pro Camera",
                        "video": {**VIDEO, "x": 1}, "direct": {**DIRECT, "secret": "dropped"}})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "opened", "format": "video",
                                                    "title": "MacBook Pro Camera", "video": VIDEO, "direct": DIRECT}
        listed = c.get(URL, headers=james).json()["panes"]
        assert [(p["id"], p["state"], p["format"]) for p in listed] == [(pid, "STATE_OPEN", "PANE_FORMAT_VIDEO")]

        # frames from the node, whatever they say, never reach the apps
        node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": [{"name": "t", "text": {"markdown": "a frame"}}]})
        node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "refused", "input": 0, "reason": "x"})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "Desk camera"})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "title", "title": "Desk camera"}
        # nor the apps' to the node
        app.send_json({"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "x"}})
        app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {"thread": "thr_1"}})
        assert next_of(node, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "context",
                                                     "context": {"thread": "thr_1"}}

        # direct: a path attached or gone, where the node is now, checked as a terminal's
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct"})                        # says neither
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "direct": {"port": 0}})  # not well formed
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": True}
        moved = {"iroh": "k3vx9q", "relay": "https://eu.relay.pointman.ai"}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "direct": {**moved, "x": 1}, "on": True})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": True,
                                                    "direct": moved}
        app.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": False})            # an app can't say it
        assert c.app.state.ctx.streams.panes.live[int(pid[5:])].direct is True

        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "no_viewer", "bytes_down": 48000})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "no_viewer"}
    eventually(lambda: rows(core, "SELECT bytes_down, close_reason FROM panes")
               == [{"bytes_down": 48000, "close_reason": "no_viewer"}])
    [audited] = rows(core, "SELECT detail FROM audit WHERE action = 'pane.closed'")
    assert json.loads(audited["detail"])["bytes_down"] == 48000
    assert not rows(core, "SELECT 1 FROM pane_snapshots")                # no snapshot: core never saw a frame


def test_a_video_panes_sound_passes_in_its_opened(core):
    """A video pane with sound (video.md, "Sound"): `opened`'s `video` carries `audio`, checked, only its own
    fields; one that isn't well formed drops the whole `opened`, as a bad `video` does."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = video_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(core["k"], core["fp"], **asked)}).json()["pane"]["id"]
        next_of(node, "command")
        frame = {"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "Camera", "video": VIDEO}
        # as they are on the wire, those no Frame holds too (a rate of 48000.5, channels true, "aac"): the standard
        # JSON reads 48000.0 as 48000, so a whole rate written as a float is no bad one any more
        for bad in ({"codec": "AAC!", "rate": 48000, "channels": 1}, {"codec": "aac", "rate": 4000, "channels": 1},
                    {"codec": "aac", "rate": 48000, "channels": 3}, {"codec": "aac", "rate": 48000.5, "channels": 1},
                    {"codec": "aac", "rate": 48000, "channels": True}, "aac"):
            node.send_text(stream_wire.text_with(frame, "paneCtl.opened.video.audio", bad))   # not well formed: dropped
        sound = {"codec": "aac", "rate": 48000, "channels": 1}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "Camera",
                        "video": {**VIDEO, "audio": {**sound, "secret": "dropped"}}})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "opened", "format": "video",
                                                    "title": "Camera", "video": {**VIDEO, "audio": sound}}


def test_a_video_pane_its_extension_lets_people_control_says_so_in_its_opened(core):
    """EXT-156: an extension's `pane.open` answer with `control: true` makes the node's `opened` say `control`, and
    core passes it to the apps, which offer Control from it rather than from the extension's id. Only a true."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        body, asked = video_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(core["k"], core["fp"], **asked)}).json()["pane"]["id"]
        next_of(node, "command")
        opened = {"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "Sign in", "video": VIDEO}
        node.send_json({**opened, "control": False})
        assert next_of(app, "pane", "pane_ctl") == opened
        node.send_json({**opened, "control": True})
        assert next_of(app, "pane", "pane_ctl") == {**opened, "control": True}


def test_a_video_pane_closed_by_its_app_records_the_count_its_node_sends_after(core):
    """vidnode, 11576 [11673]: the node answers every close of a video pane with `closed` and its bytes_down,
    one core or the app asked for too, which comes after core has let the pane go."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        other = opened(core, node, app)
        app.send_json({"t": "pane_ctl", "id": pid, "op": "close", "reason": "closed"})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "closed"}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "closed", "bytes_down": 9000})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "closed", "reason": "closed", "bytes_down": 1})  # once
        assert c.delete(f"{URL}/{other}", headers=james).status_code == 200
        assert next_of(node, "pane_ctl")["id"] == other
        node.send_json({"t": "pane_ctl", "id": other, "op": "closed", "reason": "closed", "bytes_down": 700})
        eventually(lambda: rows(core, "SELECT id, bytes_down FROM panes ORDER BY id")
                   == [{"id": int(pid[5:]), "bytes_down": 9000}, {"id": int(other[5:]), "bytes_down": 700}])


@pytest.fixture
def fast(monkeypatch):
    monkeypatch.setattr(panes, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(panes, "IDLE_SECONDS", 1.0)


def test_a_direct_video_pane_isnt_idle_here(fast, core):
    """Its frames never reach core, so while a path is attached it's never idle; once none is, it is."""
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


def test_only_a_video_pane_opens_as_one(core):
    """A pane opened without a key that its node says is video closes (the node couldn't seal its frames), and
    so does a video pane its node opens as anything else; only a video pane has paths of its own."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        r = c.post(URL, headers=james, json={"extension": {"id": "github"}, "open": "view", "machine": {"name": "studio"}})
        pid = r.json()["pane"]["id"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})        # not a video pane: dropped
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "video", "title": "x", "video": VIDEO})
        why = "not opened as a video pane"
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": why}

        body, asked = video_open(core)
        pid = c.post(URL, headers=james, json={**body, "signed": sign(core["k"], core["fp"], **asked)}).json()["pane"]["id"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "x"})
        why = "opened as a video pane"
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": why}
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": why}


def test_a_video_pane_left_open_by_the_last_core_stays_one(tmp_path, monkeypatch):
    """After core restarts, a video pane its node claims is still a video pane: its frames still dropped, no
    resend asked of it (it has no content here), and direct again once its node says so (vidnode, [11673])."""
    started(tmp_path, monkeypatch)
    with TestClient(create_app(tmp_path)) as c:
        first = made(c, tmp_path)
        with stream(c, first["mac"], NODE) as node, stream(c, first["james"], APP) as app:
            pid = opened(first, node, app)
    cx = db.connect(tmp_path / "board.db")
    try:
        cx.execute("UPDATE panes SET closed_at = NULL, close_reason = NULL")   # as a core that died would leave it
        relay = panes.Relay(SimpleNamespace(apps={}), tmp_path / "board.db")
        relay.restore(panes.left_open(cx))
        assert relay.live[int(pid[5:])].direct_only and relay.live[int(pid[5:])].format == "video"
    finally:
        cx.close()
    with TestClient(create_app(tmp_path)) as c:
        james, mac = first["james"], first["mac"]
        eventually(lambda: [p["state"] for p in c.get(URL, headers=james).json().get("panes", [])] == ["STATE_AWAY"])
        with stream(c, james, APP) as app, stream(c, mac, NODE) as node:
            node.send_json({"t": "pane_ctl", "op": "resume",
                            "panes": [claim(pid, extension="cam", open="live", target={"device": "0"})]})
            node.send_json({"t": "pane_ctl", "id": pid, "op": "direct", "on": True})
            assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "direct", "on": True}
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": []})
            node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "Camera"})
            assert next_of(app, "pane", "pane_ctl")["op"] == "title"
            app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {}})
            assert next_of(node, "pane_ctl")["op"] == "context"                 # no resend before it
            assert c.app.state.ctx.streams.panes.live[int(pid[5:])].direct is True
