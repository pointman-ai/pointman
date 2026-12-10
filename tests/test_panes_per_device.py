"""Panes per device (panes.py, pane_agents.py, docs/dev/panes.md; James, thread 7235): each device keeps its
own layout, only the devices their person set to share use one between them (none by default), events reach
only the apps that use the layout, the one layout from before goes to the first device that reads it, and an
agent picks the device."""

import re
import secrets
import time
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, pg
from messageboard.server.app import create_app, hash_token
from tests.test_board import call, line
from tests.test_pane_agents import placed
from tests.test_server import make_token
from tests.test_terminals import device_key, event, next_of, rows
from tests.stream_wire import opened

pytestmark = pytest.mark.both_cores     # DeviceService answers from either core

APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "app", "version": "2.0"}
L = "/v1/workspaces/ws_1/layout"


def windows(*channels):
    """A layout of one window and one tab, a channel pane each (panes.proto's PaneLayout.Window)."""
    root = ({"pane": {"kind": "channel", "channel": channels[0]}} if len(channels) == 1 else
            {"split": {"axis": "AXIS_H", "children": [{"pane": {"kind": "channel", "channel": t}} for t in channels]}})
    return [{"tabs": [{"title": "Panes", "root": root}], "tab": 0}]


def channels_in(layout: dict) -> list[str]:
    """A PaneLayout's channels."""
    root = (layout.get("windows") or [{"tabs": [{"root": None}]}])[0]["tabs"][0]["root"]
    if root is None:
        return []
    if "split" not in root:
        return [root["pane"]["channel"]]
    return [k["pane"]["channel"] for k in root["split"]["children"]]


def screens(text: str) -> dict[str, str]:
    """read_pane_layout's answer: each device's screen (its `- device:` item's lines), by the device's name."""
    parts = re.split(r"^  - device: ", text, flags=re.M)[1:]
    return {part.split(" ", 1)[0]: "  device: " + part for part in parts}


def sent(e: dict) -> dict:
    """The layout a layout.updated event carries: the stream's EventFrame, as /v1 has it."""
    return e["event"]["layoutUpdated"]["layout"]


def app_token(data, member: str, name: str) -> dict:
    """Another app signed in as `member`, called `name`, paired as a device's."""
    token = secrets.token_urlsafe(24)
    conn = db.connect(data / "board.db")
    try:
        member_id = conn.execute("SELECT id FROM members WHERE handle = ?", (member,)).fetchone()[0]
        conn.execute("""INSERT INTO tokens (name, role, token_hash, member_id, created_at, paired_at)
                        VALUES (?, 'admin', ?, ?, ?, ?)""", (name, hash_token(token), member_id, time.time(), time.time()))
    finally:
        conn.close()
    return {"Authorization": f"Bearer {token}"}


@contextmanager
def stream(c, headers):
    with opened(c, headers) as ws:
        ws.send_json(APP)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def quiet(ws) -> None:
    """No layout.updated waiting for this app: a call's reply comes first."""
    ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
    assert next_of(ws, "reply", "event")["t"] == "reply"


@pytest.fixture
def core(tmp_path, monkeypatch):
    """James with a Mac and an iPhone (each an app paired as a device, its key registered), the CLI (an app
    with no device), Olive (another person) and @scene at work for James."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        cli = make_token(tmp_path, "james", "admin")
        olive = make_token(tmp_path, "olive", "member", "human")
        scene = make_token(tmp_path, "scene", "member", "agent")
        mac, phone = app_token(tmp_path, "james", "Mac"), app_token(tmp_path, "james", "iPhone")
        ids, keys = {}, {}
        for name, headers in (("James's Mac mini", mac), ("James's iPhone", phone)):
            keys[name] = device_key()[1]
            r = c.post("/v1/me/devices", headers=headers, json={"device": {
                "label": name, "key": keys[name], "kind": "KIND_MOBILE" if "iP" in name else "KIND_DESKTOP"}})
            assert r.status_code == 201, r.text
            ids[name] = r.json()["device"]["id"]
        r = c.post("/v1/workspaces/ws_1/projects", headers=cli, json={"project": {"key": "MB", "work": {
            "title": "Message Board"}}})                                         # the board an agent opens
        assert r.status_code == 201, r.text
        conn = db.connect(tmp_path / "board.db")
        who = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
        general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
        root = board.post(conn, general, who["james"], "@scene show me PR 42")
        conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at)
                        VALUES (?, ?, ?, 'running', ?)""", (who["scene"], general, root, db.now()))
        yield {"c": c, "conn": conn, "data": tmp_path, "cli": cli, "olive": olive, "scene": scene, "mac": mac,
               "phone": phone, "mac_id": ids["James's Mac mini"], "phone_id": ids["James's iPhone"],
               "phone_key": keys["James's iPhone"], "channel": f"ch_{general}"}
        conn.close()


def save(c, headers, version, *channels):
    r = c.patch(L, headers=headers, json={"version": version, "windows": windows(*channels)})
    assert r.status_code == 200, r.text
    return r.json()["layout"]


def layout(c, headers) -> dict:
    r = c.get(L, headers=headers)
    assert r.status_code == 200, r.text
    return r.json()["layout"]


def share(c, headers, device: str, on: bool):
    """UpdateDevice: whether `device` shares its panes."""
    return c.patch(f"/v1/me/devices/{device}", headers=headers, json={"changes": {"shares": on}})


def test_each_device_keeps_its_own_panes_and_a_token_with_no_device_reads_the_shared_ones(core):
    c = core["c"]
    mac = layout(c, core["mac"])
    assert "version" not in mac and mac["device"] == {"id": core["mac_id"], "name": "James's Mac mini"}
    assert save(c, core["mac"], 0, "ch_1")["device"]["id"] == core["mac_id"]   # not sharing: no `shares`
    assert save(c, core["phone"], 0, "ch_2")["version"] == 1                 # its own: from 0, no conflict
    assert channels_in(layout(c, core["mac"])) == ["ch_1"]
    phone = layout(c, core["phone"])
    assert channels_in(phone) == ["ch_2"] and phone["device"]["name"] == "James's iPhone"
    cli = layout(c, core["cli"])
    assert "version" not in cli and "device" not in cli                      # the shared one: nobody's yet
    assert "device" not in save(c, core["cli"], 0, "ch_3")
    assert channels_in(layout(c, core["mac"])) == ["ch_1"]                    # the devices' own stay theirs
    stale = c.patch(L, headers=core["mac"], json={"version": 0, "windows": windows("ch_9")})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["device"]["id"] == core["mac_id"]
    assert channels_in(stale.json()["error"]["current"]) == ["ch_1"]
    # the device list says which share (none, until their person says)
    assert [d["shares"] for d in c.get("/v1/me/devices", headers=core["mac"]).json()["devices"]] == [False, False]


def test_sharing_on_moves_a_device_onto_the_shared_layout_and_off_gives_it_a_copy(core):
    c, mac_id, phone_id = core["c"], core["mac_id"], core["phone_id"]
    save(c, core["mac"], 0, "ch_1")
    for v in range(3):
        save(c, core["phone"], v, f"ch_{2 + v}")                             # the iPhone's own, at version 3
    # the Mac shares first: there's no shared layout yet, so its own becomes it
    r = share(c, core["phone"], mac_id, True)
    assert r.status_code == 200, r.text
    d = r.json()["device"]
    assert (d["id"], d["label"], d["name"], d["shares"]) == (mac_id, "James's Mac mini", "mac-mini", True)
    mac = layout(c, core["mac"])
    assert channels_in(mac) == ["ch_1"] and mac["version"] == 1 and mac["device"]["shares"] is True
    assert channels_in(layout(c, core["cli"])) == ["ch_1"]                    # the shared one now
    # the iPhone shares too: it moves onto the Mac's, at a version past its own, and its own goes
    assert share(c, core["mac"], phone_id, True).json()["device"]["shares"]
    phone = layout(c, core["phone"])
    assert channels_in(phone) == ["ch_1"] and phone["version"] == 4
    assert rows(core, "SELECT COUNT(*) AS n FROM layouts WHERE device_id IS NOT NULL") == [{"n": 0}]
    saved = save(c, core["phone"], 4, "ch_1", "ch_7")
    assert channels_in(layout(c, core["mac"])) == ["ch_1", "ch_7"]           # one layout between them
    assert c.patch(L, headers=core["mac"], json={"version": 4, "windows": windows("ch_8")}).status_code == 409
    # the iPhone stops sharing: a copy of the shared one is its own, at the version it had
    d = share(c, core["phone"], phone_id, False).json()["device"]
    assert (d["id"], d["label"], d["name"], d["shares"]) == (phone_id, "James's iPhone", "iphone", False)
    phone = layout(c, core["phone"])
    assert channels_in(phone) == ["ch_1", "ch_7"] and phone["version"] == saved["version"]
    save(c, core["phone"], phone["version"], "ch_9")
    assert channels_in(layout(c, core["mac"])) == ["ch_1", "ch_7"]           # the Mac's stays as it was
    # saying the same again changes nothing; another person's device isn't theirs to change
    assert share(c, core["phone"], phone_id, False).status_code == 200
    assert channels_in(layout(c, core["phone"])) == ["ch_9"]
    assert share(c, core["olive"], phone_id, True).status_code == 404
    assert share(c, core["scene"], phone_id, True).status_code == 403
    assert "shares" not in layout(c, core["phone"])["device"]                # false: left out
    assert [x["action"] for x in rows(core, "SELECT action FROM audit WHERE action = 'device.share_panes'")] == \
        ["device.share_panes"] * 3
    # a device that's forgotten takes its own layout with it
    assert c.delete(f"/v1/me/devices/{phone_id}", headers=core["phone"]).status_code == 200
    assert rows(core, "SELECT COUNT(*) AS n FROM layouts WHERE device_id IS NOT NULL") == [{"n": 0}]


def test_a_layout_updated_reaches_only_the_apps_that_use_that_layout(core):
    c = core["c"]
    with stream(c, core["mac"]) as mac, stream(c, core["phone"]) as phone, stream(c, core["cli"]) as cli:
        save(c, core["mac"], 0, "ch_1")
        e = next_of(mac, "event")
        assert e["type"] == "layout.updated" and channels_in(sent(e)) == ["ch_1"]
        assert sent(e)["device"]["id"] == core["mac_id"]
        quiet(phone)
        quiet(cli)
        save(c, core["cli"], 0, "ch_2")                                       # the shared one: nobody shares yet
        assert channels_in(sent(next_of(cli, "event"))) == ["ch_2"]
        quiet(mac)
        quiet(phone)
        # the iPhone shares: it's told at once, and from then on the shared one's changes reach it
        share(c, core["phone"], core["phone_id"], True)
        e = next_of(phone, "event")
        assert channels_in(sent(e)) == ["ch_2"] and sent(e)["device"]["shares"] is True
        next_of(cli, "event")
        save(c, core["cli"], 1, "ch_3")
        assert channels_in(sent(next_of(phone, "event"))) == ["ch_3"]
        assert channels_in(sent(next_of(cli, "event"))) == ["ch_3"]
        quiet(mac)
        # it stops: its own copy comes as one more, and the shared one's no longer reach it
        share(c, core["phone"], core["phone_id"], False)
        e = next_of(phone, "event")
        assert channels_in(sent(e)) == ["ch_3"] and "shares" not in sent(e)["device"]
        save(c, core["cli"], 2, "ch_4")
        next_of(cli, "event")
        quiet(phone)
        quiet(mac)
    # the long poll gives each token the same as the stream
    first = c.get("/v1/workspaces/ws_1/events", headers=core["phone"]).json()["next"]["id"]
    save(c, core["mac"], 1, "ch_5")
    assert c.get(f"/v1/workspaces/ws_1/events?after={first}", headers=core["phone"]).json().get("events", []) == []
    got = c.get(f"/v1/workspaces/ws_1/events?after={first}", headers=core["mac"]).json()["events"]
    assert [channels_in(x["layoutUpdated"]["layout"]) for x in got if "layoutUpdated" in x] == [["ch_5"]]


def test_the_layout_from_before_goes_to_the_first_device_that_reads_it(core):
    """The deploy: each person's one layout, from before panes went per device, is nobody's (pg.SCHEMA). Every
    device still shows it until one reads it, which keeps it; the rest start empty and not sharing."""
    c, conn = core["c"], core["conn"]
    save(c, core["cli"], 0, "ch_1", "ch_2")
    save(c, core["cli"], 1, "ch_1", "ch_2", "ch_3")
    # the layouts table as it was before: no devices in it, and one row per person
    conn.execute("DROP INDEX layouts_device")
    conn.execute("ALTER TABLE layouts DROP COLUMN device_id, DROP COLUMN unclaimed")
    conn.execute("ALTER TABLE devices DROP COLUMN share_panes")
    conn.execute("ALTER TABLE layouts ADD PRIMARY KEY (member_id, workspace_id)")
    c.__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    pg.create_schema(conn)
    with TestClient(create_app(core["data"])) as c:
        assert rows(core, "SELECT device_id, unclaimed, version FROM layouts") == [
            {"device_id": None, "unclaimed": True, "version": 2}]
        # an agent looking before any device has read it sees it on each of them, as they still show it
        text, err = call(c, core["scene"], "read_pane_layout")
        assert not err and [list(placed(s)) for s in screens(text).values()] == [
            ["mac-mini:w1:t1:p1", "mac-mini:w1:t1:p2", "mac-mini:w1:t1:p3"],
            ["iphone:w1:t1:p1", "iphone:w1:t1:p2", "iphone:w1:t1:p3"]], text
        with stream(c, core["mac"]) as mac:
            got = layout(c, core["mac"])                                            # the Mac reads first: it keeps it
            assert channels_in(got) == ["ch_1", "ch_2", "ch_3"] and got["version"] == 2
            assert got["device"] == {"id": core["mac_id"], "name": "James's Mac mini"}     # not sharing
            event(mac, "layout.updated")     # the clock's channel.status can come first (MB-1005)
        phone = layout(c, core["phone"])
        assert "version" not in phone and "windows" not in phone and "shares" not in phone["device"]
        assert "version" not in layout(c, core["cli"])
        assert save(c, core["mac"], 2, "ch_1")["version"] == 3                   # the Mac saves from what it had
        assert rows(core, "SELECT device_id, unclaimed FROM layouts") == [
            {"device_id": int(core["mac_id"][4:]), "unclaimed": False}]
        # a new layout is never one from before
        save(c, core["cli"], 0, "ch_4")
        assert rows(core, "SELECT unclaimed FROM layouts WHERE device_id IS NULL") == [{"unclaimed": False}]
        assert "version" not in layout(c, core["phone"])


def test_a_device_that_saves_first_after_the_deploy_keeps_the_layout_from_before(core):
    c = core["c"]
    save(c, core["cli"], 0, "ch_1")
    core["conn"].execute("UPDATE layouts SET unclaimed = true")
    assert save(c, core["phone"], 1, "ch_1", "ch_2")["version"] == 2        # from the version it had
    assert "version" not in layout(c, core["mac"])
    # a device that shares and reads it first: it stays the shared one
    save(c, core["cli"], 0, "ch_5")
    core["conn"].execute("UPDATE layouts SET unclaimed = true WHERE device_id IS NULL")
    share(c, core["mac"], core["mac_id"], True)
    assert channels_in(layout(c, core["mac"])) == ["ch_5"]
    assert rows(core, "SELECT COUNT(*) AS n FROM layouts WHERE unclaimed") == [{"n": 0}]
    assert channels_in(layout(c, core["phone"])) == ["ch_1", "ch_2"]


def test_a_device_signed_in_again_is_still_that_device(core):
    """The iPhone paired again: its key from the new token moves the device, and its panes, onto it."""
    c = core["c"]
    save(c, core["phone"], 0, "ch_1")
    again = app_token(core["data"], "james", "iPhone again")
    r = c.post("/v1/me/devices", headers=again,
               json={"device": {"label": "James's iPhone", "key": core["phone_key"], "kind": "KIND_MOBILE"}})
    assert r.json()["existed"] and r.json()["device"]["id"] == core["phone_id"], r.text
    assert r.json()["device"]["current"]
    got = layout(c, again)
    assert got["device"]["id"] == core["phone_id"] and channels_in(got) == ["ch_1"]
    assert "device" not in layout(c, core["phone"])


def test_an_agent_picks_the_device(core):
    c, scene = core["c"], core["scene"]
    save(c, core["mac"], 0, core["channel"])
    text, err = call(c, scene, "open_pane", project="MB")
    assert err and "2 devices" in text and "mac-mini (James's Mac mini)" in text and "iphone (James's iPhone)" in text
    with stream(c, core["phone"]):
        text, err = call(c, scene, "open_pane", project="MB", device="iphone")
        assert not err and line(text, "address") == "iphone:w1:t1:p1", text
        assert line(text, "device") == f"iphone ({core['phone_id']})" and line(text, "open_now") == "true", text
        text, err = call(c, scene, "read_pane_layout")
        assert not err, text
        mac, phone = screens(text)["mac-mini"], screens(text)["iphone"]
        assert line(mac, "device") == f"mac-mini ({core['mac_id']})" and "open_now" not in mac, text  # not open
        assert line(mac, "version") == "1" and line(phone, "open_now") == "true" and line(phone, "version") == "1", text
        pane = placed(mac)["mac-mini:w1:t1:p1"]
        assert (pane["tab"], pane["front"], pane["pane"]) == ("Panes", "true", {"kind": "channel", "channel": core["channel"]})
        pane = placed(phone)["iphone:w1:t1:p1"]
        assert (pane["tab"], pane["front"], pane["pane"]) == ("Panes", "true", {"kind": "project", "project": "MB"})
        assert pane["opened_by"].startswith("@scene ("), text
    assert channels_in(layout(c, core["mac"])) == [core["channel"]]              # the Mac's own: untouched
    # beside the channel it works in, on the Mac, named by an address; then moved and closed by theirs
    text, err = call(c, scene, "open_pane", extension="github", target={"item": "MB-1"}, at="mac-mini:w1:t1:p1")
    assert not err and line(text, "address") == "mac-mini:w1:t1:p2" and "open_now" not in text, text  # not open now
    text, err = call(c, scene, "open_pane", terminal_of="scene", device="mac-mini", at="w1:t1:p1", split="v")
    assert not err and line(text, "address") == "mac-mini:w1:t1:p2", text
    text, err = call(c, scene, "move_pane", address="mac-mini:w1:t1:p3", to="mac-mini:w1:t1:p1")
    assert not err, text
    text, err = call(c, scene, "move_pane", address="mac-mini:w1:t1:p1", to="iphone:t1")
    assert err and "different devices" in text, text
    text, err = call(c, scene, "close_pane", address="w1:t1:p1")
    assert err and "say which" in text, text
    text, err = call(c, scene, "close_pane", address="ipad:w1:t1:p1")
    assert err and "isn't one of their devices" in text and "mac-mini" in text, text
    text, err = call(c, scene, "close_pane", address="iphone:w1:t1:p1")
    assert err and "no panes at all" in text, text                            # its only one
    text, err = call(c, scene, "close_pane", address="mac-mini:w1:t1:p3")
    assert not err, text
    audit = rows(core, "SELECT detail FROM audit WHERE action LIKE 'layout.%' ORDER BY id")
    assert ['"device": "iphone"' in r["detail"] or '"device":"iphone"' in r["detail"] for r in audit] == \
        [True, False, False, False, False]
    # with one device, it's that one; with none, the shared layout, by addresses that name none
    assert c.delete(f"/v1/me/devices/{core['phone_id']}", headers=core["phone"]).status_code == 200
    text, err = call(c, scene, "open_pane", project="MB")
    assert not err and line(text, "address").startswith("mac-mini:w1:t1:"), text
    assert line(text, "device") == f"mac-mini ({core['mac_id']})", text
    assert c.delete(f"/v1/me/devices/{core['mac_id']}", headers=core["mac"]).status_code == 200
    text, err = call(c, scene, "open_pane", project="MB")
    assert not err and line(text, "address") == "w1:t1:p1" and "device" not in text, text
    text, err = call(c, scene, "open_pane", project="MB", device="iphone")
    assert err and "no devices" in text, text


def test_an_agent_opens_an_extensions_pane_on_a_machine_it_names(core):
    """open_pane's machine: which node opens an extension's pane when more than one runs the extension (a
    screen on nixos rather than mac-m4: #extensions "Cam" 11576 [12332]); read_pane_layout says it."""
    c, scene = core["c"], core["scene"]
    assert c.delete(f"/v1/me/devices/{core['phone_id']}", headers=core["phone"]).status_code == 200
    nixos = make_token(core["data"], "nixos-node", "agent")                # nixos's node says hello: core knows nixos
    with opened(c, nixos) as ws:
        ws.send_json({"t": "hello", "protocol": 2, "node": "nixos-rs", "machine": "nixos", "version": "0.1.0", "kinds": []})
        assert ws.receive_json()["t"] == "welcome"
    text, err = call(c, scene, "open_pane", extension="screen", open="live", target={"app": "Blender"},
                     machine="nixos")
    assert not err, text

    def panes(node):
        if isinstance(node, dict):
            if isinstance(node.get("pane"), dict):
                yield node["pane"]
            for v in node.values():
                yield from panes(v)
        elif isinstance(node, list):
            for v in node:
                yield from panes(v)
    [shown] = [p for p in panes(layout(c, core["mac"])) if p.get("extension") == "screen"]
    assert (shown["open"], shown["target"], shown["machine"]) == ("live", {"app": "Blender"}, "nixos")
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text
    [pane] = [p["pane"] for p in placed(text).values() if p["pane"].get("extension") == "screen"]
    assert pane == {"extension": "screen", "open": "live", "target": {"app": "Blender"}, "machine": "nixos"}, text
    text, err = call(c, scene, "open_pane", extension="screen", open="live", machine="not a name!")
    assert err and "machine" in text, text
    text, err = call(c, scene, "open_pane", project="MB", machine="nixos")
    assert err and "give shell or extension too" in text, text


def test_devices_have_short_names_for_addresses():
    from messageboard.server import pane_agents

    assert [pane_agents.slug(n) for n in ("James's iPhone", "Pointman on this iPad", "James’s MacBook Pro", "mac-m4",
                                          "W1", "!!")] == ["iphone", "ipad", "macbook-pro", "mac-m4", "d-w1", "device"]
    two = [{"id": 1, "name": "iPad", "token_id": 1, "share_panes": False, "slug": "ipad"},
           {"id": 2, "name": "iPhone", "token_id": 2, "share_panes": False, "slug": "iphone"}]
    assert pane_agents.split("iphone:w1:t2:p3") == ("iphone", "w1:t2:p3")
    assert pane_agents.split("w1:t2:p3") == (None, "w1:t2:p3") and pane_agents.split("t2") == (None, "t2")
    device, places = pane_agents.on_device(two, None, "iphone:w1:t1:p1", "iphone:t2")
    assert device["id"] == 2 and places == ["w1:t1:p1", "t2"]
    assert pane_agents.on_device(two, "dev_1", None) == (two[0], [None])
    with pytest.raises(pane_agents.Refused):
        pane_agents.on_device(two, "ipad", "iphone:p1")
