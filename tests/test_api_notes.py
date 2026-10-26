"""The old note routes, PATCH and DELETE /api/notes/{id}, check what /v1's do (MB-650): only someone who can see the
note's file in its workspace finds it (404), a guest changes none, only its author changes its words, and only its
author or the workspace's owners and admins delete it (403)."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_server import make_token
from tests.test_v1 import new_thread, ok, png, upload

WS = "/v1/workspaces/ws_1"


def a_note(c, who, fid, text) -> int:
    note = ok(c.post(f"{WS}/notes", json={"file": {"value": fid}, "text": text}, headers=who), 201)["note"]
    return int(note["id"]["value"].removeprefix("note_"))


def a_file(c, who, channel=None) -> str:
    """A file `who` uploads and shows in a new thread (in #general unless `channel`): its id."""
    up = upload(c, who, png())
    f = ok(c.post(f"{WS}/files", json={"name": "shot.png", "renditions": [{"sha256": up["sha256"], "name": "shot.png"}]},
                  headers=who), 201)["file"]
    new_thread(c, who, "Shot", channel=channel, blocks=[{"files": {"files": [{"file": {"value": f["id"]["value"]}}]}}])
    return f["id"]["value"]


def body_of(env, nid):
    conn = db.connect(env["data"] / "board.db")
    try:
        return tuple(conn.execute("SELECT body, resolved, deleted FROM notes WHERE id = ?", (nid,)).fetchone())
    finally:
        conn.close()


def test_only_its_author_changes_a_notes_words_and_a_guest_changes_nothing(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    nid = a_note(c, scene, a_file(c, james), "too dark here")
    r = c.patch(f"/api/notes/{nid}", json={"body": "fine"}, headers=james)        # not even the owner
    assert r.status_code == 403 and "wrote" in r.text
    guest = make_token(env["data"], "gina", "member", "human")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'gina')")
    finally:
        conn.close()
    r = c.patch(f"/api/notes/{nid}", json={"resolved": True}, headers=guest)
    assert r.status_code == 403 and "guests" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    # anyone else resolves it; its author changes its words
    assert c.patch(f"/api/notes/{nid}", json={"resolved": True}, headers=editor).json()["resolved"] is True
    assert c.patch(f"/api/notes/{nid}", json={"body": "a touch dark"}, headers=scene).json()["body"] == "a touch dark"


def test_only_its_author_or_an_owner_deletes_a_note(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    fid = a_file(c, james)
    nid, other = a_note(c, scene, fid, "too dark here"), a_note(c, scene, fid, "and here")
    r = c.delete(f"/api/notes/{nid}", headers=editor)
    assert r.status_code == 403 and "owner or admin" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    assert c.delete(f"/api/notes/{nid}", headers=scene).status_code == 200            # its author
    assert c.delete(f"/api/notes/{other}", headers=james).status_code == 200          # the workspace's owner
    assert body_of(env, nid)[2] == body_of(env, other)[2] == 1


def test_a_note_on_a_file_the_caller_cant_see_is_not_found(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch["id"]["value"] for ch in ok(c.get(f"{WS}/channels", headers=james))["channels"]
              if ch["kind"] == "KIND_DM")
    nid = a_note(c, scene, a_file(c, james, channel=dm), "too dark here")           # a file only the DM has
    for r in (c.patch(f"/api/notes/{nid}", json={"resolved": True}, headers=editor),
              c.delete(f"/api/notes/{nid}", headers=editor),
              c.patch(f"/api/notes/{nid + 1000}", json={"resolved": True}, headers=james)):
        assert r.status_code == 404 and "no such note" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    assert c.patch(f"/api/notes/{nid}", json={"resolved": True}, headers=james).status_code == 200
