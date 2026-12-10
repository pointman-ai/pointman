"""One check per device (docs/dev/terminals-signing.md, "One check per device"): core's half. Since VEL-100 a device
a signed-in person registers is in at once, a node gets a device's key from core (GET /v1/node/devices/{fingerprint})
and a leave takes one device out. Joins are still kept and signed as before (a removed device let back in, a key
replaced), and nodes from before VEL-100 still get a device's chain of them back to one of their own roots."""

import base64
import json
import time
from types import SimpleNamespace

import pytest

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

from messageboard.server import db, pane_agents, pg
from tests.test_server import make_token
from tests.test_panes_per_device import channels_in, windows
from tests.test_terminals import core, device, device_key, pair_from, rows, sign  # noqa: F401  (core: a fixture)

pytestmark = pytest.mark.both_cores     # DeviceService and AppService answer from either core


def register(c, headers, name, kind="mobile", signed_in=None):
    """A device of its own: an app paired from the person's (its own sign-in, unless it's `signed_in`'s, as a
    key replaced there is) that registers a new key."""
    own = signed_in.headers if signed_in is not None else pair_from(c, headers, name)
    k, public = device_key()
    r = c.post("/v1/me/devices", headers=own, json={"device": {"label": name, "key": public, "kind": f"KIND_{kind.upper()}"}})
    assert r.status_code == 201 and not r.json().get("existed"), r.text
    d = r.json()["device"]
    return SimpleNamespace(k=k, key=public, fp=d["fingerprint"], id=d["id"], name=name, headers=own)


def pin(c, node, *fps):
    """A node's heartbeat naming the devices it has pinned: its roots."""
    assert c.post("/v1/node/agent/heartbeat", headers=node, json={"info": {"devices": list(fps)}}).status_code == 200


def join(c, headers, target, by, **over):
    fields = {"op": "device.join", "ws": "ws_1", "device": target.fp, "key": target.key, "name": target.name, **over}
    return c.post(f"/v1/me/devices/{target.id}:join", headers=headers, json={"signed": sign(by.k, by.fp, **fields)})


def leave(c, headers, target, by, **over):
    fields = {"op": "device.leave", "ws": "ws_1", "device": target.fp, **over}
    return c.post(f"/v1/me/devices/{target.id}:leave", headers=headers, json={"signed": sign(by.k, by.fp, **fields)})


def chain(c, node, fp):
    return c.get(f"/v1/node/devices/{fp}/chain", headers=node)


def vouched(c, node, fp):
    """GET /v1/node/devices/{fingerprint}: the device as a node trusts it, or None for a 404."""
    r = c.get(f"/v1/node/devices/{fp}", headers=node)
    assert r.status_code in (200, 404), r.text
    return r.json()["device"] if r.status_code == 200 else None


def write(core, sql, args=()):
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute(sql, args)
    finally:
        cx.close()


def mine(c, headers) -> list[dict]:
    """ListDevices: your devices, as people.proto's Device."""
    r = c.get("/v1/me/devices", headers=headers)
    assert r.status_code == 200, r.text
    return r.json().get("devices", [])


def said(d: dict) -> tuple:
    """A Device's state, who let it in and the machines that pinned it, in short: ("root", None, ["studio"])."""
    return (d["state"].removeprefix("STATE_").lower(), d.get("approvedBy"), [m["name"] for m in d.get("rootsOn", [])])


def states(c, headers):
    return {d["label"]: said(d) for d in mine(c, headers)}


def second_machine(core, name="nixos"):
    """Another machine's node, in the same workspace, bound to it."""
    node = make_token(core["data"], name, "agent")
    assert core["c"].post("/api/agent/resident", headers=node, json={"machine": name, "sessions": []}).status_code == 200
    return node


def verifies(key: str, link_join: dict) -> bool:
    """A link's signature checked as a node checks it: under the approver's key."""
    raw = base64.b64decode(link_join["signature"])
    try:
        ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), base64.b64decode(key)).verify(
            encode_dss_signature(int.from_bytes(raw[:32], "big"), int.from_bytes(raw[32:], "big")),
            b"pointman-sig-v1\n" + link_join["payload"].encode(), ec.ECDSA(hashes.SHA256()))
        return True
    except Exception:
        return False


def test_a_device_is_in_at_once_and_a_node_gets_its_key(core):
    """VEL-100 (James, thread 1018 [52385], [52585]): signing in is the one check. A node asks core for a device it
    hasn't pinned, and gets its key."""
    c, james, studio = core["c"], core["james"], core["mac"]
    mac = register(c, james, "James's Mac", "desktop")
    phone = register(c, james, "James's iPhone")
    assert states(c, james) == {"James's Mac": ("joined", None, []), "James's iPhone": ("joined", None, [])}
    listed = {d["name"]: d for d in c.get("/v1/node/devices", headers=studio).json()["devices"]}
    assert (listed["James's iPhone"]["state"], listed["James's iPhone"]["approved_by"]) == ("joined", None)
    want = {"fingerprint": phone.fp, "key": phone.key, "name": "James's iPhone"}
    assert vouched(c, studio, phone.fp) == want
    assert vouched(c, studio, phone.fp.lower().replace("-", "")) == want            # as a node may write it
    pin(c, studio, mac.fp)
    assert states(c, james)["James's Mac"] == ("root", None, ["studio"])
    assert vouched(c, studio, mac.fp)["key"] == mac.key                            # a root too, for other machines
    # a member who isn't an owner (a guest, a second person): no node trusts theirs, as no chain had it
    # (shipwright, thread 1018 [52845]); once they're an owner, every node does
    device(core["data"], "editor")
    theirs = register(c, core["editor"], "Editor's iPhone")
    nixos = second_machine(core)
    assert vouched(c, studio, theirs.fp) is None and vouched(c, nixos, theirs.fp) is None
    r = c.get(f"/v1/node/devices/{theirs.fp}", headers=studio)
    assert r.status_code == 404 and "owners" in r.json()["error"]["message"], r.text
    write(core, "UPDATE workspace_members SET role = 'owner' WHERE member_id = (SELECT id FROM members WHERE handle = 'editor')")
    assert vouched(c, studio, theirs.fp)["key"] == theirs.key and vouched(c, nixos, theirs.fp)
    # one that's nobody's, anything that isn't a fingerprint, a token that isn't a node's
    for fp in ("0000-0000-0000-0001", "not-a-fingerprint"):
        assert vouched(c, studio, fp) is None
    assert c.get(f"/v1/node/devices/{phone.fp}", headers=james).status_code == 403
    # an owner who left the workspace, and a node of another workspace
    write(core, "DELETE FROM workspace_members WHERE member_id = (SELECT id FROM members WHERE handle = 'editor')")
    assert vouched(c, studio, theirs.fp) is None
    write(core, "INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'other', 'Other', 0)")
    elsewhere = make_token(core["data"], "elsewhere", "agent")
    write(core, """INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
                   SELECT 2, id, 'agent', 0 FROM members WHERE handle = 'elsewhere'""")
    assert vouched(c, elsewhere, phone.fp) is None


def test_a_join_still_gives_old_nodes_a_chain(core):
    """Nodes from before VEL-100 ask for a device's chain of joins back to one of their roots, until every node is
    upgraded (nixos by hand)."""
    c, james, studio = core["c"], core["james"], core["mac"]
    mac = register(c, james, "James's Mac", "desktop")
    phone = register(c, james, "James's iPhone")
    assert chain(c, studio, phone.fp).status_code == 404                          # in, but no join for an old node
    pin(c, studio, mac.fp)
    assert states(c, james)["James's Mac"] == ("root", None, ["studio"])
    pin(c, studio, mac.fp)
    assert states(c, james)["James's Mac"] == ("root", None, ["studio"])

    signed = sign(mac.k, mac.fp, op="device.join", ws="ws_1", device=phone.fp, key=phone.key, name=phone.name)
    r = c.post(f"/v1/me/devices/{phone.id}:join", headers=james, json={"signed": signed})
    assert r.status_code == 200, r.text
    assert said(r.json()["device"]) == ("joined", mac.fp, [])
    assert states(c, james) == {"James's Mac": ("root", None, ["studio"]), "James's iPhone": ("joined", mac.fp, [])}
    kept = rows(core, "SELECT join_signed, approved_by, joined_at FROM devices WHERE fingerprint = ?", (phone.fp,))[0]
    assert json.loads(kept["join_signed"]) == signed and kept["approved_by"] == mac.fp
    assert abs(kept["joined_at"] - time.time()) < 60

    # studio's node asks for the phone's chain: one link, signed by its own root
    r = chain(c, studio, phone.fp)
    assert r.status_code == 200, r.text
    assert r.json() == {"chain": [{"device": phone.fp, "key": phone.key, "name": phone.name, "join": signed}]}
    assert verifies(mac.key, r.json()["chain"][0]["join"])
    assert chain(c, studio, phone.fp.lower().replace("-", "")).json() == r.json()     # as a node may write it
    # the node's own list says the same as the person's
    listed = {d["name"]: d for d in c.get("/v1/node/devices", headers=studio).json()["devices"]}
    assert (listed["James's Mac"]["state"], listed["James's Mac"]["roots_on"]) == ("root", ["studio"])
    assert (listed["James's iPhone"]["state"], listed["James's iPhone"]["approved_by"]) == ("joined", mac.fp)
    audited = rows(core, "SELECT action, target, detail FROM audit WHERE action = 'device.joined'")
    assert [(a["target"], json.loads(a["detail"])) for a in audited] == [
        (phone.id, {"name": phone.name, "fingerprint": phone.fp, "by": mac.fp})]
    # joined already: nothing to let in
    r = join(c, james, phone, mac)
    assert r.status_code == 409 and "joined already" in r.json()["error"]["message"]


def test_two_roots_let_each_other_in_and_either_can_be_a_machines_root(core):
    """A root on some machines that was never let in can be (shipwright, thread 8284 [8315]): the Mac pinned
    on studio and the iPhone on nixos let each other in, so each is trusted on the other's machine."""
    c, james, studio = core["c"], core["james"], core["mac"]
    nixos = second_machine(core)
    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    pin(c, studio, mac.fp)
    pin(c, nixos, phone.fp)
    assert chain(c, studio, phone.fp).status_code == 404 and chain(c, nixos, mac.fp).status_code == 404
    r = join(c, james, mac, mac)                                   # not by itself
    assert r.status_code == 403 and "not itself" in r.json()["error"]["message"]
    assert join(c, james, phone, mac).status_code == 200
    assert join(c, james, mac, phone).status_code == 200
    assert states(c, james) == {"Mac": ("root", phone.fp, ["studio"]), "iPhone": ("root", mac.fp, ["nixos"])}
    assert [x["device"] for x in chain(c, studio, phone.fp).json()["chain"]] == [phone.fp]
    assert [x["device"] for x in chain(c, nixos, mac.fp).json()["chain"]] == [mac.fp]
    # a third machine pinning neither: the two joins loop, and the chain is never followed round
    assert chain(c, second_machine(core, "spare"), mac.fp).status_code == 404
    # the iPhone leaves: only it (the Mac it let in stays in), and it's trusted only where it's pinned
    r = leave(c, james, phone, mac)
    assert r.status_code == 200, r.text
    assert states(c, james) == {"Mac": ("root", phone.fp, ["studio"]), "iPhone": ("root", None, ["nixos"])}
    assert chain(c, studio, phone.fp).status_code == 404
    assert vouched(c, studio, phone.fp) is None and vouched(c, nixos, mac.fp)["key"] == mac.key


def test_a_joined_device_lets_the_next_in_and_chains_run_back_to_a_root(core):
    c, james, studio = core["c"], core["james"], core["mac"]
    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    ipad, mini = register(c, james, "iPad"), register(c, james, "iPad mini")
    pin(c, studio, mac.fp)
    assert join(c, james, phone, mac).status_code == 200
    assert join(c, james, ipad, phone).status_code == 200          # joined, not a root: still in
    assert join(c, james, mini, ipad).status_code == 200
    assert states(c, james)["iPad mini"] == ("joined", ipad.fp, [])

    for d, links in ((phone, [phone]), (ipad, [ipad, phone]), (mini, [mini, ipad, phone])):
        r = chain(c, studio, d.fp)
        assert r.status_code == 200, r.text
        got = r.json()["chain"]
        assert [(x["device"], x["key"], x["name"]) for x in got] == [(x.fp, x.key, x.name) for x in links]
        # every link verifies under the next one's key, the last under studio's root's
        approvers = [x.key for x in links[1:]] + [mac.key]
        assert all(verifies(k, x["join"]) for k, x in zip(approvers, got))
        assert [json.loads(x["join"]["payload"])["device"] for x in got] == [x.fp for x in links]

    # a machine with no root yet: no chain ends there; once it pins the phone, the chain ends at the phone
    nixos = second_machine(core)
    r = chain(c, nixos, mini.fp)
    assert r.status_code == 404 and "nixos" in r.json()["error"]["message"]
    pin(c, nixos, phone.fp)
    assert [x["device"] for x in chain(c, nixos, mini.fp).json()["chain"]] == [mini.fp, ipad.fp]
    assert chain(c, nixos, phone.fp).status_code == 404        # a root there; its own join ends at studio
    assert states(c, james)["iPhone"] == ("root", mac.fp, ["nixos"])


def test_a_join_is_refused_unless_one_of_yours_thats_in_signs_exactly_it(core):
    c, james, studio = core["c"], core["james"], core["mac"]
    mac, phone, tablet = register(c, james, "Mac", "desktop"), register(c, james, "iPhone"), register(c, james, "iPad")
    pin(c, studio, mac.fp)

    # a signer that's out (taken out, and not let in since)
    assert leave(c, james, tablet, mac).status_code == 200
    r = join(c, james, phone, tablet)
    assert r.status_code == 403 and "isn't in" in r.json()["error"]["message"], r.text
    # another person's device, even an owner's that's in
    ada = make_token(core["data"], "ada", "member", "human")
    write(core, "UPDATE workspace_members SET role = 'owner' WHERE member_id = (SELECT id FROM members WHERE handle = 'ada')")
    device(core["data"], "ada")
    hers = register(c, ada, "Ada's iPhone")
    pin(c, studio, mac.fp, hers.fp)
    r = join(c, james, phone, hers)
    assert r.status_code == 400 and "not one of your devices" in r.json()["error"]["message"]
    r = join(c, ada, phone, hers)                                  # nor hers to let in his
    assert r.status_code == 404
    # what's signed must be exactly the waiting device, in a workspace you own
    other = device_key()[1]
    for over, status, why in (({"key": other}, 400, "key"), ({"device": tablet.fp}, 400, "device"),
                              ({"op": "device.leave"}, 400, "op"), ({"ts": int(time.time()) - 300}, 400, "ts"),
                              ({"nonce": "x"}, 400, "nonce"), ({"name": None}, 400, "name"),
                              ({"ws": "ws_2"}, 403, "owners"), ({"ws": 1}, 400, "ws")):
        r = join(c, james, phone, mac, **over)
        assert r.status_code == status and why in r.json()["error"]["message"], (over, r.text)
    sig = sign(mac.k, mac.fp, op="device.join", ws="ws_1", device=phone.fp, key=phone.key, name=phone.name)
    r = c.post(f"/v1/me/devices/{phone.id}:join", headers=james, json={"signed": {**sig, "device": tablet.fp}})
    assert r.status_code == 400 and "doesn't verify" in r.json()["error"]["message"]
    # the wrong token: a person's made over the API, an agent's, a node's
    admin = make_token(core["data"], "agent-toml", "admin", "human")
    write(core, "UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') WHERE name = 'agent-toml'")
    for who in (admin, core["scene"], studio):
        assert join(c, who, phone, mac).status_code in (403, 404)
    # a member who isn't an owner can't let devices in
    device(core["data"], "editor")
    mine, theirs = register(c, core["editor"], "Editor's Mac", "desktop"), register(c, core["editor"], "Editor's iPhone")
    pin(c, studio, mac.fp, hers.fp, mine.fp)
    r = join(c, core["editor"], theirs, mine)
    assert r.status_code == 403 and "owners" in r.json()["error"]["message"]
    assert states(c, james)["iPhone"] == ("joined", None, [])                   # in, with no join

    # a replayed nonce: the same signed join again, after a leave, within its minute
    r = c.post(f"/v1/me/devices/{phone.id}:join", headers=james, json={"signed": sig})
    assert r.status_code == 200, r.text
    assert leave(c, james, phone, mac).status_code == 200
    r = c.post(f"/v1/me/devices/{phone.id}:join", headers=james, json={"signed": sig})
    assert r.status_code == 400 and "nonce" in r.json()["error"]["message"], r.text
    assert states(c, james)["iPhone"] == ("waiting", None, [])
    assert len(rows(core, "SELECT 1 FROM audit WHERE action = 'device.joined'")) == 1


def test_a_leave_takes_only_that_device_out_until_its_let_in_or_signed_in_again(core):
    c, james, studio = core["c"], core["james"], core["mac"]
    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    ipad, laptop = register(c, james, "iPad"), register(c, james, "Laptop", "desktop")
    pin(c, studio, mac.fp)
    for target, by in ((phone, mac), (ipad, phone)):
        assert join(c, james, target, by).status_code == 200

    # the phone, lost, is taken out by another device that's in: only it, at once, for every machine
    r = leave(c, james, phone, laptop)
    assert r.status_code == 200 and r.json()["device"]["state"] == "STATE_WAITING", r.text
    assert states(c, james) == {"Mac": ("root", None, ["studio"]), "iPhone": ("waiting", None, []),
                                "iPad": ("joined", phone.fp, []), "Laptop": ("joined", None, [])}
    assert vouched(c, studio, phone.fp) is None and vouched(c, studio, ipad.fp)["key"] == ipad.key
    assert chain(c, studio, phone.fp).status_code == 404 and chain(c, studio, ipad.fp).status_code == 404
    left = rows(core, "SELECT target, detail FROM audit WHERE action = 'device.left'")
    assert [(a["target"], json.loads(a["detail"])) for a in left] == [
        (phone.id, {"name": "iPhone", "fingerprint": phone.fp, "by": laptop.fp, "left": [phone.fp]})]
    # out already; and a device that's out can't sign a leave or a join
    r = leave(c, james, phone, mac)
    assert r.status_code == 409 and "isn't in" in r.json()["error"]["message"]
    assert leave(c, james, laptop, phone).status_code == 403
    assert join(c, james, phone, phone).status_code == 403
    # its app, still signed in, registering it again: still out
    r = c.post("/v1/me/devices", headers=phone.headers, json={"device": {"label": "iPhone", "key": phone.key}})
    assert r.json().get("existed") is True and r.json()["device"]["state"] == "STATE_WAITING", r.text
    # let in again from one that's in
    assert join(c, james, phone, mac).status_code == 200
    assert states(c, james)["iPhone"] == ("joined", mac.fp, []) and vouched(c, studio, phone.fp)
    # out again, then signed in again on it (a new sign-in): in
    assert leave(c, james, phone, phone).status_code == 200                       # a device takes itself out
    again = pair_from(c, james, "iPhone, signed in again")
    r = c.post("/v1/me/devices", headers=again, json={"device": {"label": "iPhone", "key": phone.key}})
    assert r.json().get("existed") is True and r.json()["device"]["state"] == "STATE_JOINED", r.text
    assert vouched(c, studio, phone.fp)["key"] == phone.key

    # a root that leaves stays one where it's pinned, and is out on every other machine
    assert leave(c, james, mac, mac).status_code == 200
    assert states(c, james)["Mac"] == ("root", None, ["studio"]) and vouched(c, studio, mac.fp) is None
    r = leave(c, james, mac, mac)
    assert r.status_code == 409 and "pointman devices remove" in r.json()["error"]["message"]

    # forgetting a device's key here: it's out, nothing else is
    assert c.delete(f"/v1/me/devices/{ipad.id}", headers=james).status_code == 200
    assert vouched(c, studio, ipad.fp) is None and vouched(c, studio, laptop.fp)
    removed = rows(core, "SELECT detail FROM audit WHERE action = 'device.removed'")
    assert json.loads(removed[-1]["detail"]) == {"name": "iPad", "fingerprint": ipad.fp}


def test_a_removed_device_stays_out_on_its_sign_in_until_its_let_in_or_signed_in_again(core, monkeypatch):
    """DeleteDevice as a leave is, for the same sign-in (shipwright, thread 1018 [52845]): its app registers its key at
    every launch, and that brings it back out, with no "is in" push, until a device that's in lets it in or it's
    signed in again. A removal is remembered once: the key it comes back as carries it from there."""
    c, james, studio = core["c"], core["james"], core["mac"]
    sent = []
    monkeypatch.setattr(c.app.state.ctx.notifier, "send_async", lambda **kw: sent.append(kw))
    mac, ipad = register(c, james, "Mac", "desktop"), register(c, james, "iPad")
    sent.clear()

    def again(headers):
        r = c.post("/v1/me/devices", headers=headers, json={"device": {"label": "iPad", "key": ipad.key, "kind": "KIND_MOBILE"}})
        assert r.status_code in (200, 201), r.text
        return r.json()

    # removed, then its app (still signed in) registers it again at launch: a new record, out, quiet
    assert c.delete(f"/v1/me/devices/{ipad.id}", headers=james).status_code == 200
    assert rows(core, "SELECT fingerprint FROM device_removals") == [{"fingerprint": ipad.fp}]
    back = again(ipad.headers)
    assert not back.get("existed") and back["device"]["id"] != ipad.id, back
    assert back["device"]["state"] == "STATE_WAITING" and vouched(c, studio, ipad.fp) is None
    assert sent == [] and rows(core, "SELECT fingerprint FROM device_removals") == []
    assert again(ipad.headers)["device"]["state"] == "STATE_WAITING"             # every launch after: still out
    assert states(c, james)["iPad"] == ("waiting", None, [])
    # let in from one that's in
    target = SimpleNamespace(**{**vars(ipad), "id": back["device"]["id"]})
    assert join(c, james, target, mac).status_code == 200
    assert states(c, james)["iPad"] == ("joined", mac.fp, []) and vouched(c, studio, ipad.fp)["key"] == ipad.key

    # removed again, then signed in again on it (a new sign-in): in, and a push
    assert c.delete(f"/v1/me/devices/{target.id}", headers=james).status_code == 200
    signed_in = pair_from(c, james, "iPad, signed in again")
    assert again(signed_in)["device"]["state"] == "STATE_JOINED" and vouched(c, studio, ipad.fp)["key"] == ipad.key
    assert [s["title"] for s in sent] == ["iPad is in"]

    # removed, and its app signed out: nothing kept; a sign-in later is a new one, in
    gone = mine(c, james)
    now = next(d for d in gone if d["label"] == "iPad")
    assert c.delete(f"/v1/me/devices/{now['id']}", headers=james).status_code == 200
    assert len(rows(core, "SELECT 1 FROM device_removals")) == 1
    apps = {a["name"]: a["id"] for a in c.get("/v1/me/apps", headers=james).json()["apps"]}
    assert c.delete(f"/v1/me/apps/{apps['iPad, signed in again']}", headers=james).status_code == 200
    assert rows(core, "SELECT 1 FROM device_removals") == []


def test_devices_taken_out_before_stay_out_once_every_device_is_in(core):
    """The one migration (pg.py, left_at): a device a leave, a removed device or a removed machine took out before
    VEL-100, or a removed one registered again, and not let in since, stays out; one that was only waiting is in;
    it runs once."""
    c, james = core["c"], core["james"]
    gone, waited = register(c, james, "Lost iPhone"), register(c, james, "iPad")
    back, hung = register(c, james, "Mac", "desktop"), register(c, james, "iPad mini")
    readded = register(c, james, "Old iPhone")                    # removed, then its app registered it again
    for action, detail in (("device.left", {"name": "Lost iPhone", "fingerprint": gone.fp, "by": back.fp,
                                            "left": [gone.fp, back.fp]}),
                           ("node.token.revoke", {"app": "app_1", "name": "x", "left": [hung.fp]}),
                           ("device.removed", {"name": "Old iPhone", "fingerprint": readded.fp})):
        write(core, """INSERT INTO audit (at, workspace_id, member_id, action, target, detail)
                       VALUES (0, 1, 1, ?, 'x', ?)""", (action, json.dumps(detail)))
    write(core, "UPDATE devices SET join_signed = '{}', approved_by = ? WHERE fingerprint = ?", (gone.fp, back.fp))
    write(core, "ALTER TABLE devices DROP COLUMN left_at CASCADE")                 # (its trigger comes back too)
    c.__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    cx = db.connect(core["data"] / "board.db")
    try:
        pg.create_schema(cx)
        cx.execute("UPDATE devices SET left_at = NULL WHERE fingerprint = ?", (hung.fp,))     # let in since, say
        pg.create_schema(cx)                                                     # every start after: nothing more
    finally:
        cx.close()
    assert {k: v[0] for k, v in states(c, james).items()} == {"Lost iPhone": "waiting", "iPad": "joined",
                                                              "Mac": "joined", "iPad mini": "joined",
                                                              "Old iPhone": "waiting"}
    assert {waited.fp, back.fp, hung.fp} <= {d["fingerprint"] for d in mine(c, james)}


def test_a_chain_is_the_owners_and_this_workspaces_at_most_8_links_and_no_loop(core):
    c, james, studio = core["c"], core["james"], core["mac"]
    root = register(c, james, "Mac", "desktop")
    pin(c, studio, root.fp)
    line = [register(c, james, f"Device {i}") for i in range(9)]
    by = root
    for d in line:
        assert join(c, james, d, by).status_code == 200
        by = d
    assert len(chain(c, studio, line[7].fp).json()["chain"]) == 8
    r = chain(c, studio, line[8].fp)                               # 9 links: too long
    assert r.status_code == 404

    # a loop core never made, written in by hand: never followed round
    write(core, "UPDATE devices SET approved_by = ? WHERE fingerprint = ?", (line[1].fp, line[0].fp))
    assert chain(c, studio, line[1].fp).status_code == 404
    write(core, "UPDATE devices SET approved_by = ? WHERE fingerprint = ?", (root.fp, line[0].fp))
    assert chain(c, studio, line[1].fp).status_code == 200
    # a join for another workspace isn't this one's
    signed = json.loads(rows(core, "SELECT join_signed FROM devices WHERE fingerprint = ?", (line[0].fp,))[0]["join_signed"])
    payload = json.loads(signed["payload"])
    elsewhere = {**signed, "payload": json.dumps({**payload, "ws": "ws_2"}, sort_keys=True, separators=(",", ":"))}
    write(core, "UPDATE devices SET join_signed = ? WHERE fingerprint = ?", (json.dumps(elsewhere), line[0].fp))
    assert chain(c, studio, line[0].fp).status_code == 404 and chain(c, studio, line[1].fp).status_code == 404
    # a device of someone who isn't an owner: not the node's to trust
    device(core["data"], "editor")
    theirs = register(c, core["editor"], "Editor's iPhone")
    write(core, "UPDATE devices SET join_signed = ?, approved_by = ? WHERE fingerprint = ?",
          (rows(core, "SELECT join_signed FROM devices WHERE fingerprint = ?", (line[2].fp,))[0]["join_signed"],
           root.fp, theirs.fp))
    assert chain(c, studio, theirs.fp).status_code == 404
    # anything that isn't a fingerprint, one that's no device's, and a token that isn't a node's
    for fp in ("not-a-fingerprint", "0000-0000-0000-0001"):
        assert chain(c, studio, fp).status_code == 404
    assert chain(c, james, line[2].fp).status_code == 403
    unbound = make_token(core["data"], "unbound", "agent")
    assert chain(c, unbound, line[2].fp).status_code == 403


def test_a_key_replaced_on_the_same_sign_in_keeps_its_devices_panes_and_settings(core):
    """An app replacing a key that asked for Face ID (ttyapp and shipwright, thread 8284 [8339], [8342]): its old
    key lets the new one in from the same sign-in, and the new record takes the old one's layout, share_panes,
    kind and name in pane addresses and settings. The old one stays, unused."""
    c, james, studio = core["c"], core["james"], core["mac"]
    layout = "/v1/workspaces/ws_1/layout"
    old = register(c, james, "James's iPhone")
    pin(c, studio, old.fp)
    for version in (0, 1):                                       # its own layout, at version 2
        r = c.patch(layout, headers=old.headers, json={"version": version, "windows": windows(core["channel"], core["channel"])})
        assert r.status_code == 200, r.text
    new = register(c, james, "James's iPhone", "desktop", signed_in=old)
    assert "version" not in c.get(layout, headers=new.headers).json()["layout"]   # the newest key is the sign-in's: nothing yet
    assert c.patch(layout, headers=new.headers, json={"version": 0, "windows": windows(core["channel"])}).status_code == 200

    r = join(c, new.headers, new, old, replaces=old.fp)
    assert r.status_code == 200, r.text
    got = c.get(layout, headers=new.headers).json()["layout"]
    assert channels_in(got) == [core["channel"]] * 2 and got["version"] >= 2 and got["device"]["id"] == new.id
    assert {d["id"]: said(d)[0] for d in mine(c, james)} == {old.id: "root", new.id: "joined"}
    assert rows(core, "SELECT kind FROM devices WHERE id = ?", (int(new.id[4:]),))[0]["kind"] == "mobile"
    cx = db.connect(core["data"] / "board.db")
    try:
        james_id = cx.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        assert [(d["id"], d["slug"]) for d in pane_agents.devices_of(cx, james_id)] == [(int(new.id[4:]), "iphone")]
    finally:
        cx.close()
    audited = rows(core, "SELECT detail FROM audit WHERE action = 'device.joined' ORDER BY id")
    assert json.loads(audited[-1]["detail"])["replaces"] == old.fp

    # replaced again, while it shares its panes: the next one shares them too, and reads the same layout
    assert c.patch(f"/v1/me/devices/{new.id}", headers=new.headers, json={"changes": {"shares": True}}).status_code == 200
    newer = register(c, james, "James's iPhone", signed_in=old)
    assert join(c, new.headers, newer, new, replaces=new.fp).status_code == 200
    got = c.get(layout, headers=newer.headers).json()["layout"]
    assert got["device"]["shares"] is True and channels_in(got) == [core["channel"]] * 2
    # on the same sign-in but not saying it replaces the signer (James's Mac and iPhone share one): nothing moves
    mac = register(c, james, "James's Mac", "desktop", signed_in=newer)
    assert join(c, newer.headers, mac, newer).status_code == 200
    assert "replaces" not in json.loads(rows(core, "SELECT detail FROM audit WHERE action = 'device.joined' ORDER BY id")[-1]["detail"])
    assert rows(core, "SELECT replaced_by FROM devices WHERE id = ?", (int(newer.id[4:]),))[0]["replaced_by"] is None
    # a join from another sign-in replaces nothing
    ipad = register(c, james, "James's iPad")
    assert join(c, james, ipad, old).status_code == 200
    assert "replaces" not in json.loads(rows(core, "SELECT detail FROM audit WHERE action = 'device.joined' ORDER BY id")[-1]["detail"])
    assert "version" not in c.get(layout, headers=ipad.headers).json()["layout"]


def test_a_device_changing_is_an_event_for_its_person(core):
    c, james, studio, editor = core["c"], core["james"], core["mac"], core["editor"]
    start = {who: c.get("/v1/workspaces/ws_1/events", headers=h).json()["next"]["id"]
             for who, h in (("j", james), ("e", editor))}

    def seen(who, headers):
        events = c.get(f"/v1/workspaces/ws_1/events?after={start[who]}", headers=headers).json().get("events", [])
        return [e for e in events if "deviceUpdated" in e]

    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    assert len(seen("j", james)) == 2
    c.post("/v1/me/devices", headers=phone.headers, json={"device": {"label": "iPhone", "key": phone.key}})   # again: no change
    assert len(seen("j", james)) == 2
    pin(c, studio, mac.fp)                                         # the Mac became a root
    pin(c, studio, mac.fp)                                         # (the same list: not news)
    assert len(seen("j", james)) == 3
    assert join(c, james, phone, mac).status_code == 200
    assert leave(c, james, phone, mac).status_code == 200
    pin(c, studio)                                                 # unpinned
    got = seen("j", james)
    assert len(got) == 6 and all("channel" not in e and e["workspace"]["id"] == "ws_1" for e in got)
    assert seen("e", editor) == []                                 # his devices are his alone


def test_each_machines_own_device_approvals_are_gone(core):
    """D2's routes and jobs: a device joins once, for every machine."""
    c, james = core["c"], core["james"]
    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    signed = sign(mac.k, mac.fp, op="device.allow", ws="ws_1", machine="studio", device=phone.fp)
    assert c.post("/v1/workspaces/ws_1/machines/studio/devices", headers=james,
                  json={"signed": signed}).status_code in (404, 405)
    assert c.request("DELETE", f"/v1/workspaces/ws_1/machines/studio/devices/{phone.fp}", headers=james,
                     json={"signed": signed}).status_code in (404, 405)
    # nor asked for as a job, nor listed
    r = c.post("/v1/workspaces/ws_1/jobs", headers=james, json={"job": {"kind": "device.allow"}})
    assert r.status_code == 400 and "unknown kind" in r.text, r.text
    assert rows(core, "SELECT COUNT(*) AS n FROM requests WHERE kind LIKE 'device.%'")[0]["n"] == 0


def test_a_new_device_is_a_push_and_a_key_replaced_on_its_sign_in_isnt(core, monkeypatch):
    """James, thread 1018 [8594]: devices that take pushes hear when a new one comes in, so one they don't know shows.
    The push names the device and nothing else; a key an app replaces on the same sign-in is quiet."""
    c, james = core["c"], core["james"]
    sent = []
    monkeypatch.setattr(c.app.state.ctx.notifier, "send_async", lambda **kw: sent.append(kw))
    phone = register(c, james, "James's iPhone")
    assert [(s["title"], s["data"]) for s in sent] == [("James's iPhone is in", {"device": phone.id})]
    assert sent[0]["member_id"] is not None and "D8B2" not in sent[0]["body"]
    sent.clear()
    register(c, james, "James's iPhone", signed_in=phone)
    assert sent == []


# ---------------------------------------------------------------- machines in the network (James, 1018 [8588])


def register_machine(c, node, name):
    """A machine's own key, as `sudo pointman machine key` makes it, registered by its node."""
    k, public = device_key()
    r = c.post("/v1/node/devices", headers=node, json={"name": name, "key": public})
    assert r.status_code == 201, r.text
    d = r.json()
    return SimpleNamespace(k=k, key=public, fp=d["fingerprint"], id=d["id"], name=name, headers=node)


def let_in_from(c, node, target, by, **over):
    """`sudo pointman devices add` on a machine: a join signed by `by` (its machine key), sent by its node."""
    fields = {"op": "device.join", "ws": "ws_1", "device": target.fp, "key": target.key, "name": target.name, **over}
    return c.post(f"/v1/node/devices/{target.id}/join", headers=node, json={"signed": sign(by.k, by.fp, **fields)})


def error(r) -> str:
    return r.json()["error"]["message"]


def test_a_machine_registers_its_key_and_is_in_and_its_owner_gets_a_push(core, monkeypatch):
    c, james, studio = core["c"], core["james"], core["mac"]
    sent = []
    monkeypatch.setattr(c.app.state.ctx.notifier, "send_async", lambda **kw: sent.append(kw))
    # a second owner, who joined after James: the machine is still the first owner's
    ada = make_token(core["data"], "ada", "member", "human")
    write(core, "UPDATE workspace_members SET role = 'owner' WHERE member_id = (SELECT id FROM members WHERE handle = 'ada')")
    m = register_machine(c, studio, "studio")

    listed = {d["label"]: d for d in mine(c, james)}
    assert (listed["studio"]["kind"], listed["studio"]["state"]) == ("KIND_MACHINE", "STATE_JOINED")
    assert "current" not in listed["studio"]                       # not this app's: false, left out
    assert mine(c, ada) == []
    listed = c.get("/v1/node/devices", headers=studio).json()["devices"]
    assert listed == [{"id": m.id, "fingerprint": m.fp, "key": m.key, "name": "studio", "handle": "james",
                       "kind": "machine", "state": "joined", "approved_by": None, "roots_on": []}]
    # on the node's own token, so core knows which node's key it is
    kept = rows(core, "SELECT token_id, kind FROM devices WHERE fingerprint = ?", (m.fp,))[0]
    bound = rows(core, "SELECT token_id FROM node_machines WHERE machine_id = (SELECT id FROM machines WHERE name = 'studio')")[0]["token_id"]
    assert (kept["token_id"], kept["kind"]) == (bound, "machine")
    james_id = rows(core, "SELECT id FROM members WHERE handle = 'james'")[0]["id"]
    assert [(s["title"], s["data"], s["member_id"]) for s in sent] == [("studio is in", {"device": m.id}, james_id)]
    audited = rows(core, "SELECT target, detail, token_kind FROM audit WHERE action = 'device.added'")
    assert [(a["target"], json.loads(a["detail"])["kind"], a["token_kind"]) for a in audited] == [(m.id, "machine", "node")]
    # a machine has no app: no panes go to it, and settings don't list it
    cx = db.connect(core["data"] / "board.db")
    try:
        assert pane_agents.devices_of(cx, james_id) == []
    finally:
        cx.close()

    # the same key again is the same device, and no push
    sent.clear()
    r = c.post("/v1/node/devices", headers=studio, json={"name": "studio", "key": m.key})
    assert r.status_code == 200 and r.json()["id"] == m.id and sent == []
    assert len(mine(c, james)) == 1

    # refused: a name that isn't this node's machine, an app's key, another machine's, a key that isn't one,
    # and a token that isn't a node's
    phone = register(c, james, "James's iPhone")
    nixos = second_machine(core)
    for who, body, status, why in (
            (studio, {"name": "James's iPhone", "key": device_key()[1]}, 403, "speaks for studio"),
            (studio, {"name": "studio", "key": phone.key}, 409, "an app's"),
            (nixos, {"name": "nixos", "key": m.key}, 409, "registered by its node"),
            (studio, {"name": "studio", "key": base64.b64encode(b"\x04" + b"1" * 64).decode()}, 400, "P-256"),
            (studio, {"name": " ", "key": device_key()[1]}, 400, "name")):
        r = c.post("/v1/node/devices", headers=who, json=body)
        assert r.status_code == status and why in error(r), (body, r.text)
    assert c.post("/v1/node/devices", headers=james, json={"name": "studio", "key": device_key()[1]}).status_code == 403
    # nor is a machine's key an app's
    r = c.post("/v1/me/devices", headers=phone.headers, json={"device": {"label": "x", "key": m.key, "kind": "KIND_MOBILE"}})
    assert r.status_code == 409 and "a machine's" in error(r)
    assert {d["label"]: d["kind"] for d in mine(c, james)} == {"studio": "KIND_MACHINE", "James's iPhone": "KIND_MOBILE"}
    assert rows(core, "SELECT token_id FROM devices WHERE fingerprint = ?", (m.fp,))[0]["token_id"] == bound


def test_a_phone_lets_a_machine_in_and_the_machine_lets_a_new_ipad_in(core):
    """Any device or machine that's in lets a new device in, and chains run through machines as through
    devices: a node checks keys, not kinds."""
    c, james, studio = core["c"], core["james"], core["mac"]
    mac = register(c, james, "James's Mac", "desktop")
    pin(c, studio, mac.fp)                                         # the network's first device
    phone = register(c, james, "James's iPhone")
    assert join(c, james, phone, mac).status_code == 200
    nixos = second_machine(core)
    machine = register_machine(c, nixos, "nixos")

    # the phone lets nixos in, from Settings › Devices, as any device
    r = join(c, james, machine, phone)
    assert r.status_code == 200, r.text
    d = r.json()["device"]
    assert (d["kind"], d["state"], d["approvedBy"]) == ("KIND_MACHINE", "STATE_JOINED", phone.fp)

    # `sudo pointman devices add` on nixos lets a new iPad in
    ipad = register(c, james, "James's iPad")
    r = let_in_from(c, nixos, ipad, machine)
    assert r.status_code == 200, r.text
    assert r.json() == {"id": ipad.id, "fingerprint": ipad.fp, "key": ipad.key, "name": ipad.name, "handle": "james",
                        "kind": "mobile", "state": "joined", "approved_by": machine.fp, "roots_on": []}
    audited = rows(core, "SELECT target, detail, token_kind FROM audit WHERE action = 'device.joined' ORDER BY id")
    assert (audited[-1]["target"], json.loads(audited[-1]["detail"])["by"], audited[-1]["token_kind"]) == (
        ipad.id, machine.fp, "node")

    # the iPad's chain, for studio: iPad → nixos → phone → studio's root
    got = chain(c, studio, ipad.fp).json()["chain"]
    assert [x["device"] for x in got] == [ipad.fp, machine.fp, phone.fp]
    assert all(verifies(k, x["join"]) for k, x in zip([machine.key, phone.key, mac.key], got))
    assert [x["name"] for x in got] == ["James's iPad", "nixos", "James's iPhone"]

    # the machine taken out (Remove, as for any device): only it; old nodes' chains through it end
    assert leave(c, james, machine, phone).status_code == 200
    assert states(c, james)["James's iPad"] == ("joined", machine.fp, [])
    assert vouched(c, studio, machine.fp) is None and vouched(c, studio, ipad.fp)["key"] == ipad.key
    assert chain(c, studio, ipad.fp).status_code == 404


def test_a_machine_lets_in_only_with_its_own_key_and_once_its_in(core):
    c, james, studio = core["c"], core["james"], core["mac"]
    mac = register(c, james, "Mac", "desktop")
    pin(c, studio, mac.fp)
    nixos = second_machine(core)
    here, there = register_machine(c, studio, "studio"), register_machine(c, nixos, "nixos")
    ipad = register(c, james, "iPad")

    # a machine that's out: registered while the Mac was in, so waiting (MB-1109)
    r = let_in_from(c, studio, ipad, here)
    assert r.status_code == 403 and "isn't in" in error(r), r.text
    assert join(c, james, here, mac).status_code == 200 and join(c, james, there, mac).status_code == 200
    # another node's machine key, though it's in
    r = let_in_from(c, studio, ipad, there)
    assert r.status_code == 403 and "this machine's own key" in error(r), r.text
    # a phone's (here the Mac's) key on the node route, though it's in
    r = let_in_from(c, studio, ipad, mac)
    assert r.status_code == 403 and "this machine's own key" in error(r), r.text
    # a person's token on the node route
    assert let_in_from(c, james, ipad, here).status_code == 403
    # checked as the apps' route checks it: exactly the waiting device, in this node's workspace, signed now
    for over, status, why in (({"key": device_key()[1]}, 400, "key"), ({"op": "device.leave"}, 400, "op"),
                              ({"ts": int(time.time()) - 300}, 400, "ts"), ({"ws": "ws_2"}, 403, "owners")):
        r = let_in_from(c, studio, ipad, here, **over)
        assert r.status_code == status and why in error(r), (over, r.text)
    sig = sign(here.k, here.fp, op="device.join", ws="ws_1", device=ipad.fp, key=ipad.key, name=ipad.name)
    r = c.post(f"/v1/node/devices/{ipad.id}/join", headers=studio, json={"signed": {**sig, "payload": sig["payload"] + " "}})
    assert r.status_code == 400 and "doesn't verify" in error(r)
    # only the machine's owner's devices: another owner's is no device here
    ada = make_token(core["data"], "ada", "member", "human")
    write(core, "UPDATE workspace_members SET role = 'owner' WHERE member_id = (SELECT id FROM members WHERE handle = 'ada')")
    device(core["data"], "ada")
    hers = register(c, ada, "Ada's iPhone")
    assert let_in_from(c, studio, hers, here).status_code == 404
    # nor itself, once it's in
    r = let_in_from(c, studio, here, here)
    assert r.status_code == 409 and "joined already" in error(r)
    assert states(c, james)["iPad"] == ("joined", None, [])
    assert c.post(f"/v1/node/devices/{ipad.id}/join", headers=studio, json={"signed": sig}).status_code == 200
    assert states(c, james)["iPad"] == ("joined", here.fp, [])


def test_a_machine_key_registered_while_a_device_is_in_waits_until_one_lets_it_in(core, monkeypatch):
    """MB-1109: agents run as the person and can read the node's token, so the token alone mustn't make a trusted
    key. A new machine key is in at once only while its owner has no device in; else it waits for a Let in."""
    c, james, studio = core["c"], core["james"], core["mac"]
    sent = []
    monkeypatch.setattr(c.app.state.ctx.notifier, "send_async", lambda **kw: sent.append(kw))
    phone = register(c, james, "James's iPhone")
    ipad = register(c, james, "James's iPad")
    assert leave(c, james, ipad, phone).status_code == 200
    nixos = second_machine(core)
    sent.clear()
    key = register_machine(c, studio, "studio")

    # registered, waiting, and no "studio is in" push
    assert states(c, james)["studio"] == ("waiting", None, [])
    assert sent == []
    # no node trusts it, and it lets nothing in: not the iPad, not itself
    assert vouched(c, studio, key.fp) is None and vouched(c, nixos, key.fp) is None
    for target in (ipad, key):
        r = let_in_from(c, studio, target, key)
        assert r.status_code == 403 and "isn't in" in error(r), r.text
    # nor does its node's heartbeat pinning it make it a root
    pin(c, studio, key.fp)
    assert states(c, james)["studio"] == ("waiting", None, [])
    assert let_in_from(c, studio, ipad, key).status_code == 403
    assert join(c, james, ipad, key).status_code == 403          # nor on the apps' route
    # the same key again: unchanged
    r = c.post("/v1/node/devices", headers=studio, json={"name": "studio", "key": key.key})
    assert (r.status_code, r.json()["state"]) == (200, "waiting")

    # the phone lets it in: then it's trusted, and lets the iPad in
    assert join(c, james, key, phone).status_code == 200
    assert vouched(c, nixos, key.fp)["key"] == key.key
    assert let_in_from(c, studio, ipad, key).status_code == 200
    assert states(c, james)["James's iPad"] == ("joined", key.fp, [])


def test_a_machine_key_on_a_board_with_no_device_in_is_in_at_once_unless_forgotten(core):
    """A new board has nobody to ask: its first machine key is in at once. One forgotten comes back waiting."""
    c, james, studio = core["c"], core["james"], core["mac"]
    key = register_machine(c, studio, "studio")
    assert states(c, james)["studio"] == ("joined", None, [])
    assert vouched(c, studio, key.fp)["key"] == key.key

    assert c.delete(f"/v1/me/devices/{key.id}", headers=james).status_code == 200
    r = c.post("/v1/node/devices", headers=studio, json={"name": "studio", "key": key.key})
    assert (r.status_code, r.json()["state"]) == (201, "waiting")
    assert vouched(c, studio, key.fp) is None


def test_each_device_names_its_sign_in_so_remove_can_sign_it_out_too(core):
    """A device's `app` is the sign-in it registered from (ListApps), for Remove to sign it out too (loupe,
    thread 9175 [9208]). Two devices on one sign-in share it (James's Mac and iPhone did), a machine has none, and
    it's gone once that app is signed out."""
    c, james = core["c"], core["james"]
    phone = register(c, james, "James's iPhone")
    again = register(c, james, "James's iPhone, its new key", signed_in=phone)
    apps = {a["name"]: a["id"] for a in c.get("/v1/me/apps", headers=phone.headers).json()["apps"]}
    listed = {d["id"]: d.get("app", {}).get("id") for d in mine(c, phone.headers)}
    assert listed[phone.id] == listed[again.id] == apps["James's iPhone"]

    node = make_token(core["data"], "studio-key", "agent")
    resident = {"machine": "studio-key", "sessions": []}
    assert c.post("/api/agent/resident", headers=node, json=resident).status_code == 200
    _, key = device_key()
    machine = c.post("/v1/node/devices", headers=node, json={"name": "studio-key", "key": key}).json()
    assert "app" not in {d["id"]: d for d in mine(c, phone.headers)}[machine["id"]]

    ipad = register(c, james, "James's iPad")
    signed_in = apps["James's iPhone"]
    assert c.delete(f"/v1/me/apps/{signed_in}", headers=ipad.headers).status_code == 200
    after = {d["id"]: d.get("app", {}).get("id") for d in mine(c, ipad.headers)}
    assert after[phone.id] is None and after[again.id] is None
    assert after[ipad.id] is not None
