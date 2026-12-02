"""Notes' walls. /v1's UpdateNote and DeleteNote (MB-650): only someone who can see the note's file in its workspace
finds it (404), a guest changes none, only its author changes its words, and only its author or the workspace's owners
and admins delete it (403). GET /api/notes and /v1's CreateNote (MB-653):
the list holds only notes on files the caller can see in their workspaces, and a note goes only on such a file (404),
never by a guest (403); a node sees every file in its workspace (test_workspace_walls: and none outside it)."""

from messageboard.server import db
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_server import make_token
from tests.test_v1 import ok, png, upload

WS = "/v1/workspaces/ws_1"


def a_note(c, who, fid, text) -> int:
    note = ok(c.post(f"{WS}/notes", json={"file": {"id": fid}, "text": text}, headers=who), 201)["note"]
    return int(note["id"].removeprefix("note_"))


def note(nid: int) -> str:
    """A note's /v1 path."""
    return f"{WS}/notes/note_{nid}"


def a_file(c, who, channel=None) -> str:
    """A file `who` uploads and posts in a channel (#general unless `channel`): its id."""
    up = upload(c, who, png())
    f = ok(c.post(f"{WS}/files", json={"name": "shot.png", "renditions": [{"sha256": up["sha256"], "name": "shot.png"}]},
                  headers=who), 201)["file"]
    ok(c.post(f"/api/channels/{channel or channel_id(c, who, 'general')}/messages", headers=who,
              json={"body": "Shot", "attachments": [{"asset_id": asset(f["id"])}]}))
    return f["id"]


def asset(fid: str) -> int:
    """A /v1 file's id as /api has it."""
    return int(fid.removeprefix("file_"))


def make_guest(env, handle):
    """A person who's a guest of the workspace: their token."""
    token = make_token(env["data"], handle, "member", "human")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = ?)", (handle,))
    finally:
        conn.close()
    return token


def in_a_dm(c, james):
    """James's DM with scene: its id."""
    return ok(c.post("/api/dms", json={"handle": "scene"}, headers=james))["id"]


def body_of(env, nid):
    conn = db.connect(env["data"] / "board.db")
    try:
        return tuple(conn.execute("SELECT body, resolved, deleted FROM notes WHERE id = ?", (nid,)).fetchone())
    finally:
        conn.close()


def test_only_its_author_changes_a_notes_words_and_a_guest_changes_nothing(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    nid = a_note(c, scene, a_file(c, james), "too dark here")
    r = c.patch(note(nid), json={"text": "fine"}, headers=james)                  # not even the owner
    assert r.status_code == 403 and "wrote" in r.text
    guest = make_guest(env, "gina")
    r = c.patch(note(nid), json={"resolved": True}, headers=guest)
    assert r.status_code == 403 and "guests" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    # anyone else resolves it; its author changes its words
    assert c.patch(note(nid), json={"resolved": True}, headers=editor).json()["note"]["resolved"] is True
    assert c.patch(note(nid), json={"text": "a touch dark"}, headers=scene).json()["note"]["text"] == "a touch dark"


def test_only_its_author_or_an_owner_deletes_a_note(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    fid = a_file(c, james)
    nid, other = a_note(c, scene, fid, "too dark here"), a_note(c, scene, fid, "and here")
    r = c.delete(note(nid), headers=editor)
    assert r.status_code == 403 and "owner or admin" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    assert c.delete(note(nid), headers=scene).status_code == 200            # its author
    assert c.delete(note(other), headers=james).status_code == 200          # the workspace's owner
    assert body_of(env, nid)[2] == body_of(env, other)[2] == 1


def test_a_note_on_a_file_the_caller_cant_see_is_not_found(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    nid = a_note(c, scene, a_file(c, james, channel=in_a_dm(c, james)), "too dark here")  # a file only the DM has
    for r in (c.patch(note(nid), json={"resolved": True}, headers=editor),
              c.delete(note(nid), headers=editor),
              c.patch(note(nid + 1000), json={"resolved": True}, headers=james)):
        assert r.status_code == 404 and "no such note" in r.text
    assert body_of(env, nid) == ("too dark here", 0, 0)
    assert c.patch(note(nid), json={"resolved": True}, headers=james).status_code == 200


def test_the_list_holds_only_notes_on_files_the_caller_can_see(env):
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    shown = a_note(c, scene, a_file(c, james), "in the open")
    dm_file = a_file(c, james, channel=in_a_dm(c, james))
    hidden = a_note(c, scene, dm_file, "in the DM")
    listed = lambda who, path="/api/notes", **q: {n["id"] for n in c.get(path, params=q, headers=who).json()}
    assert listed(james) == listed(scene) == {shown, hidden}
    assert listed(editor) == {shown}
    assert listed(editor, asset_id=asset(dm_file)) == set() and listed(scene, asset_id=asset(dm_file)) == {hidden}
    # a node reads it as /v1/node/notes (the Resolve and dailies extensions), deleted ones too: its whole workspace's,
    # the DM's file's too (its markers in Resolve)
    assert listed(mac, "/v1/node/notes") == {shown, hidden}
    assert c.delete(note(shown), headers=scene).status_code == 200
    assert listed(mac, "/v1/node/notes", since=0, include_deleted=True) == {shown, hidden}
    assert listed(mac, "/v1/node/notes") == {hidden}


def test_a_note_goes_only_on_a_file_the_caller_can_see_and_never_by_a_guest(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    open_file, dm_file = a_file(c, james), a_file(c, james, channel=in_a_dm(c, james))
    add = lambda who, fid, text: c.post(f"{WS}/notes", json={"file": {"id": fid}, "text": text}, headers=who)
    for who, fid, status in ((editor, dm_file, 404), (editor, "file_999999", 404),
                             (make_guest(env, "gina"), open_file, 403)):
        r = add(who, fid, "a guess")
        assert r.status_code == status, r.text
    assert add(editor, open_file, "fine").json()["note"]["text"] == "fine"
    assert add(scene, dm_file, "fine").json()["note"]["text"] == "fine"
    assert {n["body"] for n in c.get("/api/notes", headers=james).json()} == {"fine"}
