"""Syncs' calls from syncs_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes: a folder
on a machine published into a channel (or a thread in it) whenever it changes, and the machine's watched folder to
pick one from."""

import gzip
import json

from messageboard.server import db
from tests.fake_waker import channel, post
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)

NEXT = "/v1/workspaces/ws_1"


def test_a_sync_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders/loft", "channel": {"id": f"ch_{general}"},
                                                      "includeExisting": True})
    assert r.status_code == 201, r.text
    sync = r.json()["sync"]
    assert sync["id"].startswith("sync_") and sync["path"] == "renders/loft" and sync["includeExisting"]
    assert sync["channel"] == {"id": f"ch_{general}"} and "thread" not in sync       # it makes no channel
    assert sync["createdBy"]["id"].startswith("mem_") and sync["createdAt"].endswith("Z")
    assert [(x["id"], x["name"]) for x in r.json()["linked"]["channels"]] == [(f"ch_{general}", "general")]
    # into a thread in it: replies there
    root = post(c, james, general, "Loft renders go here")["id"]
    again = c.post(f"{NEXT}/syncs", headers=scene, json={"path": "renders/b.mov", "channel": {"id": f"ch_{general}"},
                                                          "inThread": {"id": f"post_{root}"}})
    assert again.status_code == 201 and again.json()["sync"]["channel"] == sync["channel"], again.text
    conn = db.connect(env["data"] / "board.db")
    try:
        kept = dict(conn.execute("SELECT path, in_thread FROM syncs").fetchall())
    finally:
        conn.close()
    assert kept == {"renders/loft": None, "renders/b.mov": root}

    listed = c.get(f"{NEXT}/syncs", headers=james).json()
    assert [s["id"] for s in listed["syncs"]] == [again.json()["sync"]["id"], sync["id"]]   # the newest first
    first = c.get(f"{NEXT}/syncs", headers=james, params={"limit": 1}).json()
    assert first["syncs"] == [again.json()["sync"]] and first["page"]["next"] == again.json()["sync"]["id"]
    rest = c.get(f"{NEXT}/syncs", headers=james, params={"after": first["page"]["next"]}).json()
    assert rest["syncs"] == [sync] and "page" not in rest

    assert c.delete(f"{NEXT}/syncs/{sync['id']}", headers=james).status_code == 200
    assert [s["id"] for s in c.get(f"{NEXT}/syncs", headers=james).json()["syncs"]] == [again.json()["sync"]["id"]]
    assert c.delete(f"{NEXT}/syncs/{sync['id']}", headers=james).status_code == 404


def test_what_the_sync_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders"})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "channel"    # it makes none
    general = channel_id(c, james, "general")
    elsewhere = post(c, james, channel(env["data"], "Elsewhere", "james"), "a post in another channel")["id"]
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders", "channel": {"id": f"ch_{general}"},
                                                      "inThread": {"id": f"post_{elsewhere}"}})
    assert r.status_code == 422 and "isn't in this channel" in r.text
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "", "channel": {"id": "ch_1"}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "path"
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "x", "channel": {"id": "general"}})
    assert r.status_code == 422 and "channel" in r.text
    assert c.post(f"{NEXT}/syncs", headers=env["mac"],
                  json={"path": "x", "channel": {"id": f"ch_{general}"}}).status_code == 403   # a node
    assert c.delete(f"{NEXT}/syncs/sync_99999", headers=james).status_code == 404


def test_a_machines_folder(env):  # noqa: F811
    c, james = env["client"], env["james"]
    assert c.get(f"{NEXT}/folder", headers=james).json()["folder"] == {}   # nothing sent yet
    files = [{"path": "renders/loft/a.png", "size": 10, "mtime": 5, "kind": "image"},
             {"path": "renders/b.mov", "size": 20, "mtime": 9, "kind": "video"},
             {"path": "notes.txt", "size": 3, "mtime": 2, "kind": "other"}]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO file_index (member_id, updated_at, root, data) "
                 "VALUES ((SELECT id FROM members WHERE handle = 'mac'), ?, '~/Documents/youtube', ?)",
                 (db.now(), gzip.compress(json.dumps({"files": files}).encode())))
    top = c.get(f"{NEXT}/folder", headers=james)
    assert top.status_code == 200, top.text
    folder = top.json()["folder"]
    assert folder["root"] == "~/Documents/youtube" and folder["updatedAt"].endswith("Z")
    entries = {e["name"]: e for e in folder["entries"]}
    assert entries["renders"]["dir"] and entries["renders"]["count"] == 2
    assert entries["notes.txt"] == {"name": "notes.txt", "path": "notes.txt", "size": "3",
                                    "modifiedAt": "1970-01-01T00:00:02Z", "kind": "other"}
    inner = {e["name"]: e for e in c.get(f"{NEXT}/folder", headers=james, params={"path": "renders"}).json()
             ["folder"]["entries"]}
    assert inner["b.mov"]["size"] == "20" and inner["loft"]["dir"]
    assert c.get(f"{NEXT}/folder", headers=james, params={"path": "x" * 1001}).status_code == 422
