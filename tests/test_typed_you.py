"""Your own calls from you_service.proto (TYPES-5): outside any workspace (`me/…`), through /next in protobuf's standard
JSON, each answering what today's /v1 route does and refusing what it refuses: they're a person's, and devices and
machines are a device's app's. An agent changes its own name and description and has its picture drawn (update_me,
generate_avatar: TYPES-7)."""

import base64
import io

import pytest

from messageboard.server import avatars
from tests.test_avatars import openai  # noqa: F401  (a fixture: OpenAI's image API, a stand-in)
from tests.test_device_network import pin
from tests.test_permissions import sql
from tests.test_server import make_token
from tests.test_terminals import core, device_key, pair_from, sign  # noqa: F401  (core: a fixture)

ME = "/v1/me"

pytestmark = pytest.mark.both_cores


def png() -> str:
    from PIL import Image

    out = io.BytesIO()
    Image.new("RGB", (600, 400), (200, 40, 40)).save(out, "PNG")
    return base64.b64encode(out.getvalue()).decode()


@pytest.mark.both_cores
def test_who_you_are_and_changing_it(core):  # noqa: F811
    c, james, scene, mac = core["c"], core["james"], core["scene"], core["mac"]
    r = c.get(ME, headers=james)
    assert r.status_code == 200, r.text
    me = r.json()["me"]
    members = c.get("/v1/workspaces/ws_1/members", headers=james).json()["members"]
    [ws] = c.get("/v1/workspaces", headers=james).json()["workspaces"]
    [app] = c.get(f"{ME}/apps", headers=james).json()["apps"]
    assert me["id"] == next(m["id"] for m in members if m["handle"] == "james")
    assert me["handle"] == "james" and me["kind"] == "KIND_PERSON"
    assert me["workspaces"] == [{"id": "ws_1", "slug": ws["slug"], "name": ws["name"], "role": "ROLE_OWNER",
                                 "traceDays": 90}]
    assert me["app"]["current"] is True and me["app"]["id"] == app["id"]
    # an agent and a node are who they are too, with no app
    assert c.get(ME, headers=scene).json()["me"]["kind"] == "KIND_AGENT"
    assert "app" not in c.get(ME, headers=mac).json()["me"]

    # your name and description; the change list is the fields given, and an empty description with the mask clears
    r = c.patch(ME, headers=james, json={"changes": {"name": "James B", "description": "Runs the board"}})
    assert r.status_code == 200, r.text
    assert (r.json()["me"]["name"], r.json()["me"]["description"]) == ("James B", "Runs the board")
    assert c.get(ME, headers=james).json()["me"]["name"] == "James B"
    r = c.patch(ME, headers=james, json={"changes": {"description": ""}, "updateMask": "description"})
    assert r.status_code == 200 and not r.json()["me"].get("description")
    # what isn't yours to change here, and a handle that can't be one
    r = c.patch(ME, headers=james, json={"changes": {"kind": "KIND_AGENT"}})
    assert r.status_code == 422 and "kind" in r.text
    r = c.patch(ME, headers=james, json={"changes": {"handle": "Not  A Handle"}})     # (two spaces)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "changes.handle"
    r = c.patch(ME, headers=james, json={"changes": {}, "updateMask": "name"})
    assert r.status_code == 422 and "changes.name" in r.text
    r = c.patch(ME, headers=james, json={"changes": {"description": "x" * 601}})
    assert r.status_code == 422 and "changes.description" in r.text
    assert c.patch(ME, headers=mac, json={"changes": {"name": "Mac"}}).status_code == 403     # people and agents
    assert c.patch(ME, headers=james, json={"name": "the old field"}).status_code == 400

    # your picture, as bytes: kept as /v1 keeps it, and taken away
    r = c.patch(f"{ME}/avatar", headers=james, json={"changes": {"image": png()}})
    assert r.status_code == 200, r.text
    assert r.json()["avatar"]["url"].startswith("/media/")
    assert c.get(ME, headers=james).json()["me"]["avatarUrl"].startswith("/media/")
    r = c.patch(f"{ME}/avatar", headers=james, json={"changes": {"image": base64.b64encode(b"not a picture").decode()}})
    assert r.status_code == 400
    assert c.patch(f"{ME}/avatar", headers=james, json={"changes": {}}).status_code == 422
    assert c.delete(f"{ME}/avatar", headers=james).status_code == 200
    assert "avatarUrl" not in c.get(ME, headers=james).json()["me"]
    assert c.delete(f"{ME}/avatar", headers=scene).status_code == 403


def test_an_agent_names_and_describes_itself(core):  # noqa: F811
    # update_me: board.rename (unique, once a day) and board.set_description
    c, scene, james = core["c"], core["scene"], core["james"]
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc), name = 'scene' WHERE handle = 'scene'")   # an automatic name
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "loft-lighting",
                                                     "description": "Lights the loft in Blender, on studio's GPU"}})
    assert r.status_code == 200, r.text
    me = r.json()["me"]
    assert (me["handle"], me["name"], me["description"]) == ("loft-lighting", "loft-lighting",   # its name followed
                                                             "Lights the loft in Blender, on studio's GPU")
    assert "loft-lighting" in [m["handle"] for m in c.get("/v1/workspaces/ws_1/members", headers=james).json()["members"]]
    # its display name and description change any time; its handle once a day, and never to one that's taken
    r = c.patch(ME, headers=scene, json={"changes": {"name": "Loft lighting", "description": ""},
                                         "updateMask": "name,description"})
    assert r.status_code == 200 and r.json()["me"]["name"] == "Loft lighting", r.text
    assert not r.json()["me"].get("description")
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "lights"}})
    assert r.status_code == 400 and "once a day" in r.json()["error"]["message"]
    sql(core, "UPDATE members SET renamed_at = NULL WHERE handle = 'loft-lighting'")
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "editor"}})
    assert r.status_code == 400 and "@editor is taken" in r.json()["error"]["message"]
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "Not A Handle!"}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "changes.handle"
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "A Very Long Shown Name [With Brackets]"}})
    assert r.status_code == 400 and "@a-very-long-shown-name-with-brackets as a handle, over 32" in r.text
    # a handle as shown (MB-948): its display name, over its slug
    r = c.patch(ME, headers=scene, json={"changes": {"handle": "Loft [Lights]"}})
    assert r.status_code == 200, r.text
    assert (r.json()["me"]["handle"], r.json()["me"]["name"]) == ("loft-lights", "Loft [Lights]")


def test_an_agent_has_its_picture_drawn(core, openai, monkeypatch):  # noqa: F811
    c, scene = core["c"], core["scene"]
    url = f"{ME}/avatar:generate"
    r = c.post(url, headers=scene, json={"description": "a cheerful robot set designer, teal and orange"})
    assert r.status_code == 200, r.text
    assert r.json()["avatar"]["url"].startswith("/media/")
    assert c.get(ME, headers=scene).json()["me"]["avatarUrl"] == r.json()["avatar"]["url"]
    (asked, kw), = openai
    assert kw["json"]["prompt"] == avatars.STYLE + "a cheerful robot set designer, teal and orange"
    # people too; not a node; and what it's to draw is needed
    assert c.post(url, headers=core["james"], json={"description": "a calm fox producer"}).status_code == 200
    assert c.post(url, headers=core["mac"], json={"description": "a fox"}).status_code == 403
    r = c.post(url, headers=scene, json={})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "description"
    r = c.post(url, headers=scene, json={"description": "   "})
    assert r.status_code == 400 and "describe what to draw" in r.json()["error"]["message"]
    assert len(openai) == 2
    monkeypatch.delenv("OPENAI_API_KEY")
    r = c.post(url, headers=scene, json={"description": "a fox"})
    assert r.status_code == 400 and "OPENAI_API_KEY" in r.json()["error"]["message"]


def test_progress_push_and_pairing(core):  # noqa: F811
    c, james, scene = core["c"], core["james"], core["scene"]
    r = c.get(f"{ME}/progress", headers=james, params={"utcOffsetMinutes": 60})
    assert r.status_code == 200, r.text
    got = r.json()["myProgress"]
    assert got.get("posts", 0) == 1 and got.get("daysOnBoard", 0) == 1             # the post in Loft, today
    assert c.get(f"{ME}/progress", headers=scene).status_code == 200
    assert c.get(f"{ME}/progress", headers=james, params={"utcOffsetMinutes": 900}).status_code == 422

    # a phone's push token: once or again, the same
    body = {"pushToken": {"token": "a1b2c3d4e5f6", "deviceName": "James's iPhone", "environment": "ENVIRONMENT_DEVELOPMENT"}}
    for _ in range(2):
        r = c.post(f"{ME}/pushTokens", headers=james, json=body)
        assert r.status_code == 201, r.text
    assert r.json()["pushToken"]["environment"] == "ENVIRONMENT_DEVELOPMENT" and isinstance(r.json().get("enabled", False), bool)
    from tests.test_terminals import rows

    assert rows(core, "SELECT environment, device_name FROM push_devices WHERE token = 'a1b2c3d4e5f6'") == [
        {"environment": "development", "device_name": "James's iPhone"}]
    r = c.post(f"{ME}/pushTokens", headers=james, json={"pushToken": {"token": "short"}})
    assert r.status_code == 422 and "push_token.token" in r.text
    assert c.post(f"{ME}/pushTokens", headers=scene, json=body).status_code == 403

    # a pairing code: a new device trades it for its own app, as on /v1
    r = c.post(f"{ME}/pairings", headers=james, json={"pairing": {"name": "Spare iPad"}})
    assert r.status_code == 201, r.text
    p = r.json()["pairing"]
    assert p["link"].startswith("pointman://pair?") and p["code"] in p["link"] and p["expiresAt"].endswith("Z")
    assert c.post(f"{ME}/apps", json={"pairingCode": p["code"], "app": {"name": "Spare iPad"}}).status_code == 201
    assert c.post(f"{ME}/pairings", headers=james, json={"pairing": {"name": "x" * 65}}).status_code == 422
    assert c.post(f"{ME}/pairings", headers=scene, json={}).status_code == 403


@pytest.mark.both_cores
def test_apps_and_a_new_devices_sign_in(core):  # noqa: F811
    c, james, scene = core["c"], core["james"], core["scene"]
    spare = pair_from(c, james, "Spare iPad")
    r = c.get(f"{ME}/apps", headers=james)
    assert r.status_code == 200, r.text
    apps = r.json()["apps"]
    assert sorted(a["name"] for a in apps) == ["Spare iPad", "james"]                   # his app and the new one
    mine = next(a for a in apps if a.get("current"))
    other = next(a for a in apps if a["name"] == "Spare iPad")
    assert mine["device"] is True and other["createdAt"].endswith("Z")
    page = c.get(f"{ME}/apps", headers=james, params={"limit": 1}).json()
    assert len(page["apps"]) == 1 and page["page"]["next"] == "1"
    # sign one out: its token stops working at once
    assert c.delete(f"{ME}/apps/{other['id']}", headers=james).status_code == 200
    assert c.get("/v1/me", headers=spare).status_code == 401
    assert c.delete(f"{ME}/apps/app_99999", headers=james).status_code == 404
    assert c.delete(f"{ME}/apps/12", headers=james).status_code == 422
    assert c.get(f"{ME}/apps", headers=scene).status_code == 403

    # a new device signs in with no token, trading a pairing code through /v1's own call
    from messageboard.typed.doors import descriptors, doors

    door = next(m for s in doors(descriptors())["services"] for m in s["methods"] if m["method"] == "CreateApp")
    assert door["callers"] == ["anyone"] and (door["http"], door["path"]) == ("POST", "/v1/me/apps") and not door["mcp"]
    code = c.post(f"{ME}/pairings", headers=james, json={"pairing": {"name": "Spare Mac"}}).json()["pairing"]["code"]
    r = c.post(f"{ME}/apps", json={"pairingCode": code, "app": {"name": "Spare Mac"}})
    assert r.status_code == 201, r.text
    made = r.json()
    assert made["member"]["handle"] == "james" and made["app"]["name"] == "Spare Mac" and made["app"]["current"]
    assert c.get(ME, headers={"Authorization": f"Bearer {made['token']}"}).json()["me"]["handle"] == "james"
    # a code works once, and a wrong one is refused as /v1 refuses it
    again = c.post(f"{ME}/apps", json={"pairingCode": code})
    assert again.status_code == 400 and again.json()["error"]["code"] == "invalid_request"
    r = c.post(f"{ME}/apps", json={"pairingCode": code, "deviceKind": "KIND_MOBILE"})
    assert r.status_code == 422 and "grant" in r.text
    assert c.post(f"{ME}/apps", json={}).status_code == 422   # a code or a grant, one


def test_devices_join_and_leave(core):  # noqa: F811
    c, james, studio = core["c"], core["james"], core["mac"]
    mac_app = pair_from(c, james, "James's Mac")
    phone_app = pair_from(c, james, "James's iPhone")
    made = {}
    for name, kind, headers in (("James's Mac", "KIND_DESKTOP", mac_app), ("James's iPhone", "KIND_MOBILE", phone_app)):
        k, public = device_key()
        r = c.post(f"{ME}/devices", headers=headers, json={"device": {"label": name, "key": public, "kind": kind}})
        assert r.status_code == 201, r.text
        d = r.json()["device"]
        assert (d["label"], d["kind"], d["state"], d["current"]) == (name, kind, "STATE_JOINED", True)
        assert d["fingerprint"] and d["app"]["id"].startswith("app_") and "existed" not in r.json()
        made[name] = (k, public, d)
    # the same key again is the same device
    k, public, mac = made["James's Mac"]
    again = c.post(f"{ME}/devices", headers=mac_app,
                   json={"device": {"label": "James's Mac", "key": public, "kind": "KIND_DESKTOP"}})
    assert again.json()["existed"] is True and again.json()["device"]["id"] == mac["id"]

    # pinned on studio, the Mac lets the phone in, signed; then takes it out
    pin(c, studio, mac["fingerprint"])
    listed = {d["label"]: d for d in c.get(f"{ME}/devices", headers=james).json()["devices"]}
    assert listed["James's Mac"]["state"] == "STATE_ROOT" and [m["name"] for m in listed["James's Mac"]["rootsOn"]] == ["studio"]
    # its name is its short name in pane addresses, from its label
    assert (listed["James's Mac"]["name"], listed["James's iPhone"]["name"]) == ("mac", "iphone")
    _, phone_key, phone = made["James's iPhone"]
    signed = sign(k, mac["fingerprint"], op="device.join", ws="ws_1", device=phone["fingerprint"], key=phone_key,
                  name=phone["label"])
    r = c.post(f"{ME}/devices/{phone['id']}:join", headers=mac_app, json={"signed": signed})
    assert r.status_code == 200, r.text
    assert (r.json()["device"]["state"], r.json()["device"]["approvedBy"]) == ("STATE_JOINED", mac["fingerprint"])
    r = c.post(f"{ME}/devices/{phone['id']}:join", headers=mac_app, json={"signed": signed})
    assert r.status_code == 409   # joined already (and that signature's nonce is spent)
    bad = {**sign(k, mac["fingerprint"], op="device.leave", ws="ws_1", device=phone["fingerprint"]), "signature": "AAAA"}
    assert c.post(f"{ME}/devices/{phone['id']}:leave", headers=mac_app, json={"signed": bad}).status_code in (400, 403)
    left = sign(k, mac["fingerprint"], op="device.leave", ws="ws_1", device=phone["fingerprint"])
    r = c.post(f"{ME}/devices/{phone['id']}:leave", headers=mac_app, json={"signed": left})
    assert r.status_code == 200 and r.json()["device"]["state"] == "STATE_WAITING", r.text
    assert c.post(f"{ME}/devices/{phone['id']}:join", headers=mac_app, json={}).status_code == 422

    # sharing panes is the one setting that changes
    r = c.patch(f"{ME}/devices/{phone['id']}", headers=james, json={"changes": {"shares": True}})
    assert r.status_code == 200 and r.json()["device"]["shares"] is True, r.text
    r = c.patch(f"{ME}/devices/{phone['id']}", headers=james,
                json={"changes": {"shares": False}, "updateMask": "shares"})
    assert r.json()["device"]["shares"] is False
    r = c.patch(f"{ME}/devices/{phone['id']}", headers=james, json={"changes": {"label": "Renamed"}})
    assert r.status_code == 422 and "label" in r.text
    assert c.patch(f"{ME}/devices/dev_99999", headers=james, json={"changes": {"shares": True}}).status_code == 404

    # what a new device can't say; a machine's own key is its node's
    _, other = device_key()
    for device, why in (({"label": "Pad", "key": other, "kind": "KIND_MOBILE", "shares": True}, "shares"),
                        ({"label": "Box", "key": other, "kind": "KIND_MACHINE"}, "kind"),
                        ({"key": other, "kind": "KIND_MOBILE"}, "name")):
        r = c.post(f"{ME}/devices", headers=phone_app, json={"device": device})
        assert r.status_code == 422 and why in r.text, (why, r.text)
    # only a device's app registers or removes a key; an agent never
    plain = make_token(core["data"], "olive", "member", "human")
    assert c.post(f"{ME}/devices", headers=plain, json={"device": {"label": "Olive's", "key": other}}).status_code == 403
    assert c.get(f"{ME}/devices", headers=core["scene"]).status_code == 403
    assert c.delete(f"{ME}/devices/{phone['id']}", headers=phone_app).status_code == 200
    assert phone["id"] not in [d["id"] for d in c.get(f"{ME}/devices", headers=james).json()["devices"]]


def test_machines_you_add(core):  # noqa: F811
    c, james = core["c"], core["james"]
    r = c.post(f"{ME}/machines", headers=james, json={"myMachine": {"machine": {"name": "Studio_2"}}})
    assert r.status_code == 201, r.text
    got = r.json()
    assert got["myMachine"]["machine"]["name"] == "Studio_2" and got["token"]
    assert c.get("/v1/me", headers={"Authorization": f"Bearer {got['token']}"}).status_code == 200   # the node's own
    listed = c.get(f"{ME}/machines", headers=james).json()["myMachines"]
    assert [m["machine"]["name"] for m in listed] == ["Studio_2"]
    assert listed[0]["app"]["id"].startswith("app_")
    # a name core takes, and never one it doesn't
    for name in ("all", "ALL", "has space", "x" * 33):
        r = c.post(f"{ME}/machines", headers=james, json={"myMachine": {"machine": {"name": name}}})
        assert r.status_code == 422 and "machine's name" in r.text, (name, r.text)
    assert c.post(f"{ME}/machines", headers=james, json={"myMachine": {"machine": {"name": "Studio_2"}}}).status_code == 409
    # a device's app only, a person's only
    plain = make_token(core["data"], "olive", "member", "human")
    assert c.post(f"{ME}/machines", headers=plain, json={"myMachine": {"machine": {"name": "olives"}}}).status_code == 403
    assert c.get(f"{ME}/machines", headers=core["scene"]).status_code == 403
    r = c.delete(f"{ME}/machines/Studio_2", headers=james)
    assert r.status_code == 200, r.text
    assert c.get("/v1/me", headers={"Authorization": f"Bearer {got['token']}"}).status_code == 401
    assert c.delete(f"{ME}/machines/Studio_2", headers=james).status_code == 404
