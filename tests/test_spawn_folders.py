"""A spawn into a folder its node doesn't let agents run in (spawn_folders.py; James, thread 1018 [6064]): the
node refuses it with the folder, core asks the workspace's owners on a card, and an owner's signed Allow has
the node add the folder and the agent start there. Not now, or nobody within a few minutes, starts it in
~/agents/<name> instead."""

import pytest

from messageboard.server import db, spawn_folders
from tests.fake_waker import KINDS, FakeNode
from tests.test_terminals import core, device_key, sign  # noqa: F401  (core: a fixture)

FOLDER = "~/Documents/sheepbench"
REFUSED = f"the folder {FOLDER} isn't inside a folder this node allows: allow it on this machine with …"


def a_device(core):
    k, public = device_key()
    fp = core["c"].post("/v1/me/devices", headers=core["james"], json={"name": "iPhone", "key": public, "kind": "mobile"}).json()
    return k, fp["fingerprint"]


def posts(core):
    return core["c"].get(f"/v1/workspaces/ws_1/threads/{core['thread']}/posts", headers=core["james"]).json()["items"]


def spawn_refused(core, node):
    """James spawns synth on studio in FOLDER; the node refuses it for the folder. The folder card and the spawn's."""
    r = core["c"].post(f"/v1/workspaces/ws_1/threads/{core['thread']}/posts", headers=core["james"],
                       json={"text": f"/spawn synth claude studio {FOLDER}"})
    assert r.status_code in (200, 201), r.text
    node.take("spawn", fail=REFUSED, result={"folder_not_allowed": FOLDER})
    card = next(p for p in posts(core) if p["kind"] == "folder")
    spawn = next(p for p in posts(core) if p["kind"] == "spawn")
    return card, spawn


def payload(card, **over):
    return {"op": "folder.allow", "ws": "ws_1", "machine": "studio", "request": card["folder"]["id"],
            "folder": FOLDER, **over}


@pytest.fixture
def node(core):
    # studio's node has said which sessions it has, so /spawn knows the machine
    assert core["c"].post("/api/agent/sessions", headers=core["mac"], json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]}).status_code == 200
    with FakeNode(core["c"], core["mac"], core["data"], kinds=[*KINDS, spawn_folders.KIND]) as n:
        yield n


def test_an_owner_allows_the_folder_signed_and_the_agent_starts_there(core, node):
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    card, spawn = spawn_refused(core, node)
    f = card["folder"]
    assert f["state"] == "open" and f["machine"] == "studio" and f["folder"] == FOLDER and f["agent"] == "synth"
    assert f["asked_by"] == "james" and f["instead"] == "~/agents/synth" and f["deadline"]
    assert card["text"].startswith("@james **synth**") and FOLDER in card["text"] and "~/agents/synth" in card["text"]
    assert "synth" not in card["mentions"]               # named, never mentioned: it isn't woken by its own card
    assert spawn["text"].startswith("⏳ Spawning **synth**")
    # wrong op, folder or another device: refused, and still open
    url = f"/v1/workspaces/ws_1/folders/{f['id']}/allow"
    for bad in (payload(card, op="permission.add"), payload(card, folder="~")):
        assert c.post(url, headers=james, json={"signed": sign(k, fp, **bad)}).status_code in (400, 403)
    assert c.post(url, headers=core["editor"], json={"signed": sign(k, fp, **payload(card))}).status_code == 403
    signed = sign(k, fp, **payload(card))
    r = c.post(url, headers=james, json={"signed": signed})
    assert r.status_code == 200, r.text
    assert r.json()["state"] == "approved" and r.json()["decided_by"] == "james" and r.json()["device"] == fp
    assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(card))}).status_code == 409   # once
    cmd = node.take(spawn_folders.KIND)                 # the node adds it (the fake says done)
    assert cmd["machine"] == "studio" and cmd["params"] == {"request": f["id"], "folder": FOLDER, "handle": "synth",
                                                            "thread": int(core["thread"][4:]), "signed": signed}
    again = node.take("spawn")                          # and the agent's spawn goes again, in that folder
    assert again["params"]["dir"] == FOLDER and again["params"]["handle"] == "synth"
    assert c.get(f"/v1/workspaces/ws_1/folders/{f['id']}", headers=james).json()["state"] == "added"


def test_nobody_answering_starts_the_agent_in_its_nodes_own_folder(core, node):
    card, _ = spawn_refused(core, node)
    cx = db.connect(core["data"] / "board.db")
    try:
        assert spawn_folders.expire(cx) == 0                                  # not yet
        cx.execute("UPDATE spawn_folders SET deadline = 0")
        assert spawn_folders.expire(cx) == 1
        assert spawn_folders.expire(cx) == 0                                  # once
    finally:
        cx.close()
    again = node.take("spawn")
    assert again["params"]["dir"] == "~/agents/synth"
    f = core["c"].get(f"/v1/workspaces/ws_1/folders/{card['folder']['id']}", headers=core["james"]).json()
    assert f["state"] == "expired" and "~/agents/synth" in f["result"]
    member = core["c"].get("/v1/workspaces/ws_1/members/synth", headers=core["james"]).json()["member"]
    assert "in ~/agents/synth" in member["description"]                     # where it works now


def test_not_now_starts_it_in_its_nodes_own_folder_and_only_owners_say_so(core, node):
    c = core["c"]
    card, _ = spawn_refused(core, node)
    url = f"/v1/workspaces/ws_1/folders/{card['folder']['id']}/decline"
    assert c.post(url, headers=core["editor"]).status_code == 403
    r = c.post(url, headers=core["james"])
    assert r.status_code == 200, r.text
    assert r.json()["state"] == "declined" and r.json()["decided_by"] == "james"
    assert node.take("spawn")["params"]["dir"] == "~/agents/synth"
    assert c.post(url, headers=core["james"]).status_code == 409


def test_a_node_that_couldnt_add_it_starts_the_agent_in_its_own_folder(core, node):
    k, fp = a_device(core)
    card, _ = spawn_refused(core, node)
    url = f"/v1/workspaces/ws_1/folders/{card['folder']['id']}/allow"
    assert core["c"].post(url, headers=core["james"], json={"signed": sign(k, fp, **payload(card))}).status_code == 200
    node.take(spawn_folders.KIND, fail="that device isn't trusted on studio")
    assert node.take("spawn")["params"]["dir"] == "~/agents/synth"
    f = core["c"].get(f"/v1/workspaces/ws_1/folders/{card['folder']['id']}", headers=core["james"]).json()
    assert f["state"] == "failed" and "isn't trusted" in f["result"]
