"""Remote control of a pane, core's half (docs/dev/panes.md, "Remote control"; EXT-58; loupe and patchbay, thread 649
[18195]–[18219]): a grant one of the person's devices signs goes through core to the pane's node, which says who
controls the pane; core lets the pointer, scrolling, keys and text through only while that holds (a video pane's
too), tells the person's apps on the stream and as a pane.controlled event, and forgets it when the pane closes."""

import json
import time

from messageboard.server import db
from tests.test_server import make_token
from tests.test_terminals import device_key, eventually, next_of, rows, sign, stream
from tests.test_video_panes import APP, NODE, URL, core, opened  # noqa: F401 - core: the fixture

BY = {"person": "james", "device": "iPhone"}


def grant(core, pid: str, **over) -> dict:
    asked = {"op": "pane.control", "ws": "ws_1", "machine": "studio", "extension": "cam", "pane": pid,
             "until": int(time.time()) + 600}
    asked.update(over)
    return sign(core["k"], core["fp"], **asked)


def cursor(c, headers) -> str:
    return c.get("/v1/workspaces/ws_1/events", headers=headers).json()["next"]["id"]


def controls(c, headers, after: str) -> list[dict]:
    """ListEvents' paneControlled since `after`: who controls a pane now, or why nobody does."""
    got = c.get("/v1/workspaces/ws_1/events", headers=headers, params={"after": after}).json().get("events", [])
    return [e["paneControlled"] for e in got if "paneControlled" in e]


def member(core, handle: str) -> dict:
    return {"id": f"mem_{rows(core, 'SELECT id FROM members WHERE handle = ?', (handle,))[0]['id']}", "name": handle}


def test_a_signed_grant_goes_to_the_node_and_its_word_lets_control_through(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        since = cursor(c, james)
        pointer = {"kind": "pointer", "x": 0.5, "y": 0.25, "phase": "down", "button": "left", "clicks": 1}

        signed = grant(core, pid)
        r = c.post(f"{URL}/{pid}:control", headers=james, json={"signed": signed})
        assert (r.status_code, r.json()) == (200, {})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "control", "signed": signed}
        app.send_json({"t": "pane", "id": pid, "seq": 0, "op": "input", "event": pointer})   # not yet: dropped

        until = int(time.time()) + 600
        node.send_json({"t": "pane_ctl", "id": pid, "op": "controlled", "until": until, "by": {**BY, "x": 1}})
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "controlled", "until": until, "by": BY}
        app.send_json({"t": "pane", "id": pid, "seq": 1, "op": "input", "event": {"kind": "tap", "block": "x"}})
        app.send_json({"t": "pane", "id": pid, "seq": 2, "op": "input", "event": pointer})
        # a video pane's frames still go direct, but for control's input, which comes this way
        assert next_of(node, "pane") == {"t": "pane", "id": pid, "seq": 0, "op": "input", "event": pointer}
        eventually(lambda: controls(c, james, since)[-1:] == [
            {"pane": {"id": pid}, "machine": core["studio"], "extension": {"id": "cam"},
             "by": member(core, "james"), "device": core["iphone"],         # the node's word: its label
             "until": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(until))}])

        # stopped, from any of their apps: the node hears it, and says nobody controls it now
        r = c.post(f"{URL}/{pid}:control", headers=james, json={"signed": None})
        assert (r.status_code, r.json()) == (200, {})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "control", "signed": None}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "controlled", "until": None, "by": None, "reason": "stopped"})
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "controlled", "until": None, "by": None,
                                            "reason": "stopped"}
        app.send_json({"t": "pane", "id": pid, "seq": 3, "op": "input", "event": {**pointer, "phase": "up"}})
        app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {"channel": "ch_1"}})
        assert next_of(node, "pane", "pane_ctl")["op"] == "context"            # the input after the stop: dropped
        eventually(lambda: [x.get("until") for x in controls(c, james, since)][-1:] == [None])
    [audited] = rows(core, "SELECT target, detail FROM audit WHERE action = 'pane.control'")
    assert audited["target"] == pid and json.loads(audited["detail"])["device"] == core["fp"]


def test_a_grant_is_the_persons_own_signed_for_this_pane_and_an_hour_at_most(core):
    c, james, data = core["c"], core["james"], core["data"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        said = lambda headers, body: (lambda r: (r.status_code, r.json()["error"]["message"]))(   # noqa: E731
            c.post(f"{URL}/{pid}:control", headers=headers, json=body))
        now = int(time.time())
        assert said(james, {"signed": grant(core, pid, pane="pane_999")}) == (
            403, 'signed.payload: pane isn\'t what\'s asked ("' + pid + '")')
        assert said(james, {"signed": grant(core, pid, extension="screen")})[0] == 403
        assert said(james, {"signed": grant(core, pid, op="pane.open")})[0] == 403
        assert said(james, {"signed": grant(core, pid, until=now + 3700)}) == (
            422, "signed.payload: until, in unix seconds, after now and at most 60 min after ts")
        assert said(james, {"signed": grant(core, pid, until=now - 5)})[0] == 422
        assert said(james, {"signed": grant(core, pid, until="soon")})[0] == 422
        # another device's key, not registered: refused; an app that isn't a device's, or an agent: refused
        other, _ = device_key()
        assert said(james, {"signed": sign(other, core["fp"], op="pane.control", ws="ws_1", machine="studio",
                                           extension="cam", pane=pid, until=now + 60)})[0] == 403
        plain = make_token(data, "james", "member", "human")
        assert said(plain, {"signed": grant(core, pid)}) == (403, "a pane is controlled only from an app paired as a "
                                                                  "device")
        scene = make_token(data, "scene", "member", "agent")
        assert c.post(f"{URL}/{pid}:control", headers=scene, json={"signed": None}).status_code in (403, 404)
        # nothing reached the node
        app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {"channel": "ch_1"}})
        assert next_of(node, "pane_ctl")["op"] == "context"
    assert not rows(core, "SELECT 1 FROM audit WHERE action = 'pane.control'")


def test_closing_a_controlled_pane_says_nobody_controls_it(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        since = cursor(c, james)
        node.send_json({"t": "pane_ctl", "id": pid, "op": "controlled", "until": int(time.time()) + 60, "by": BY})
        next_of(app, "pane_ctl")
        assert c.delete(f"{URL}/{pid}", headers=james).status_code == 200
        eventually(lambda: [x.get("until") for x in controls(c, james, since)][-1:] == [None])
        assert controls(c, james, since)[-1]["reason"] == "the pane closed"
        assert c.post(f"{URL}/{pid}:control", headers=james, json={"signed": None}).status_code == 409
    cx = db.connect(core["data"] / "board.db")
    try:
        assert cx.execute("SELECT control FROM panes").fetchone()[0] is not None
    finally:
        cx.close()
