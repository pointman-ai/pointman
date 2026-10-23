"""Syncs' calls from syncs_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes: a folder
on a machine published into a thread whenever it changes, and the machine's watched folder to pick one from."""

import gzip
import json

from messageboard.server import db
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)

NEXT = "/next/v1/workspaces/ws_1"


def test_a_sync_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders/loft", "channel": {"value": f"ch_{general}"},
                                                      "title": "Loft renders", "includeExisting": True})
    assert r.status_code == 201, r.text
    sync = r.json()["sync"]
    assert sync["id"]["value"].startswith("sync_") and sync["path"] == "renders/loft" and sync["includeExisting"]
    assert sync["channel"] == {"value": f"ch_{general}"} and sync["thread"]["value"].startswith("thr_")
    assert sync["createdBy"]["value"].startswith("mem_") and sync["createdAt"].endswith("Z")
    assert r.json()["linked"]["threads"] == [{"id": sync["thread"], "title": "Loft renders",
                                              "channel": {"value": f"ch_{general}"}}]
    # into a thread there is already
    again = c.post(f"{NEXT}/syncs", headers=scene, json={"path": "renders/b.mov", "thread": sync["thread"]})
    assert again.status_code == 201 and again.json()["sync"]["thread"] == sync["thread"], again.text

    listed = c.get(f"{NEXT}/syncs", headers=james).json()
    assert [s["id"] for s in listed["syncs"]] == [again.json()["sync"]["id"], sync["id"]]   # the newest first
    first = c.get(f"{NEXT}/syncs", headers=james, params={"limit": 1}).json()
    assert first["syncs"] == [again.json()["sync"]] and first["page"]["next"] == again.json()["sync"]["id"]["value"]
    rest = c.get(f"{NEXT}/syncs", headers=james, params={"after": first["page"]["next"]}).json()
    assert rest["syncs"] == [sync] and "page" not in rest
    assert [s["id"] for s in c.get("/v1/workspaces/ws_1/syncs", headers=james).json()] == \
        [s["id"]["value"] for s in listed["syncs"]]

    assert c.delete(f"{NEXT}/syncs/{sync['id']['value']}", headers=james).status_code == 200
    assert [s["id"] for s in c.get(f"{NEXT}/syncs", headers=james).json()["syncs"]] == [again.json()["sync"]["id"]]
    assert c.delete(f"{NEXT}/syncs/{sync['id']['value']}", headers=james).status_code == 404


def test_what_the_sync_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders"})
    assert r.status_code == 400 and "say where" in r.text               # /v1's: a thread or a channel
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "", "channel": {"value": "ch_1"}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "path"
    r = c.post(f"{NEXT}/syncs", headers=james, json={"path": "x", "channel": {"value": "general"}})
    assert r.status_code == 422 and "channel" in r.text
    assert c.post(f"{NEXT}/syncs", headers=env["mac"], json={"path": "x"}).status_code == 403   # a node
    assert c.delete(f"{NEXT}/syncs/sync_99999", headers=james).status_code == 404


def test_a_machines_folder(env):  # noqa: F811
    c, james = env["client"], env["james"]
    assert c.get(f"{NEXT}/folder", headers=james).json()["folder"] == {}   # nothing sent yet
    files = [{"path": "renders/loft/a.png", "size": 10, "mtime": 5, "kind": "image"},
             {"path": "renders/b.mov", "size": 20, "mtime": 9, "kind": "video"},
             {"path": "notes.txt", "size": 3, "mtime": 2, "kind": "other"}]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO file_index (agent, updated_at, root, data) VALUES ('mac', ?, '~/Documents/youtube', ?)",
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
