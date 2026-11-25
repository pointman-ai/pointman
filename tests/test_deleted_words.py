"""A deleted memory's or note's words go (MB-649; https://pointman.ai/privacy, "How long we keep it"): forgetting a
memory, the writer closing a channel's note and deleting a file's note each clear its words, keeping who and when, and
a file's note takes the post it made with it. Each test looks for the words in every text column of every table."""

from messageboard.server import audit, board, db, memory, notes, pg
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_memory import b  # noqa: F401  (a fixture)
from tests.test_notes import t  # noqa: F401  (a fixture)
from tests.test_v1 import ok, png, upload

WS = "/v1/workspaces/ws_1"


def anywhere(conn, word: str) -> list[str]:
    """Each table.column (text) with `word` in a row."""
    cols = conn.execute("""SELECT table_name, column_name FROM information_schema.columns
                           WHERE table_schema = current_schema() AND data_type IN ('text', 'character varying')
                           ORDER BY table_name, column_name""").fetchall()
    return [f"{t}.{c}" for t, c in cols
            if conn.execute(f'SELECT 1 FROM "{t}" WHERE "{c}" ILIKE ? LIMIT 1', (f"%{word}%",)).fetchone()]


def connect(env):
    return db.connect(env["data"] / "board.db")


def shown_in(c, who, name: str, fid: str) -> dict:
    """A new channel by that name, its first post showing the file: the channel."""
    return ok(c.post(f"{WS}/channels", json={"name": name, "blocks": [{"files": {"files": [{"file": {"id": fid}}]}}]},
                     headers=who), 201)["channel"]


def a_file(c, who) -> str:
    """A file shown in a channel of its own: its id."""
    up = upload(c, who, png())
    f = ok(c.post(f"{WS}/files", json={"name": "shot.png", "renditions": [{"sha256": up["sha256"], "name": "shot.png"}]},
                  headers=who), 201)["file"]
    shown_in(c, who, "Shot", f["id"])
    return f["id"]


def a_note(c, who, fid, text) -> str:
    return ok(c.post(f"{WS}/notes", json={"file": {"id": fid}, "text": text}, headers=who), 201)["note"]["id"]


def test_forgetting_a_memory_leaves_none_of_its_words(env):
    c, scene = env["client"], env["scene"]
    mid = ok(c.post(f"{WS}/memories", json={"text": "the zorblax budget is 40k", "kind": "KIND_FACT"}, headers=scene),
             201)["memory"]["id"]
    kept = ok(c.post(f"{WS}/memories", json={"text": "the quixotl plan stays"}, headers=scene), 201)["memory"]
    conn = connect(env)
    try:
        assert anywhere(conn, "zorblax")                                  # (the check finds it while it's there)
        assert c.delete(f"{WS}/memories/{mid}", headers=scene).status_code == 200
        assert anywhere(conn, "zorblax") == []
        row = conn.execute("SELECT * FROM memories WHERE body = '' AND deleted = 1").fetchone()
        assert row["member_id"] and row["created_at"] and row["updated_at"] >= row["created_at"]
        assert "memories.body" in anywhere(conn, "quixotl")                # another memory keeps its words
        assert [m["id"] for m in ok(c.get(f"{WS}/memories", headers=scene))["memories"]] == [kept["id"]]
    finally:
        conn.close()


def test_a_closed_channel_note_leaves_none_of_its_words(t):
    conn, i, ch, ps, now = t
    span = notes.span_input(conn, ch, now)
    done = notes.apply(conn, ch, span, [
        {"action": "add", "kind": "decision", "about": "the plinthor store", "note": "vexmor runs beside Postgres",
         "post_ids": [ps[1]]},
        {"action": "add", "kind": "fact", "about": "embedder", "note": "modernbert int8", "post_ids": [ps[3]]}])
    closing, kept = done["added"]
    assert anywhere(conn, "vexmor") and anywhere(conn, "plinthor")
    notes.apply(conn, ch, notes.span_input(conn, ch, now) or {"end": ps[-1]}, [{"action": "close",
                                                                                  "id": f"n{closing}"}])
    assert anywhere(conn, "vexmor") == [] and anywhere(conn, "plinthor") == []
    row = conn.execute("SELECT * FROM memories WHERE id = ?", (closing,)).fetchone()
    assert (row["deleted"], row["body"], row["about"], row["kind"]) == (1, "", None, "decision")
    assert [r["id"] for r in notes.kept(conn, ch)] == [kept]


def test_deleting_a_files_note_takes_its_words_and_the_post_it_made(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    fid = a_file(c, james)
    nid = a_note(c, scene, fid, "@james the glimmerock frame is too dark")      # it @mentions: a post too
    other = a_note(c, scene, fid, "the brontagle cut is fine")
    conn = connect(env)
    try:
        made = conn.execute("SELECT message_id FROM notes WHERE body LIKE '%glimmerock%'").fetchone()[0]
        assert made and "messages.body" in anywhere(conn, "glimmerock")
        assert c.delete(f"{WS}/notes/{nid}", headers=scene).status_code == 200
        assert anywhere(conn, "glimmerock") == []
        gone = conn.execute("""SELECT n.*, m.handle AS author FROM notes n LEFT JOIN members m ON m.id = n.author_id
                               WHERE n.message_id = ?""", (made,)).fetchone()
        assert (gone["deleted"], gone["body"], gone["author"]) == (1, "", "scene") and gone["created_at"]
        assert conn.execute("SELECT deleted FROM messages WHERE id = ?", (made,)).fetchone()[0] == 1
        # who deleted whose note, and when, stays in the audit
        [row] = conn.execute("SELECT * FROM audit WHERE action = 'note.delete'").fetchall()
        assert row["target"] == nid and db.loads(row["detail"]) == {"author": "scene"}
        # the Mac still hears it went, to take its marker out of Resolve
        listed = c.get("/api/notes", params={"include_deleted": True, "since": 0}, headers=env["mac"]).json()
        assert [(n["body"], n["deleted"]) for n in listed if n["id"] == gone["id"]] == [("", True)]
        # the old route clears it too
        old = conn.execute("SELECT id FROM notes WHERE body LIKE '%brontagle%'").fetchone()[0]
        assert c.delete(f"/api/notes/{old}", headers=scene).status_code == 200
        assert anywhere(conn, "brontagle") == []
        assert other
    finally:
        conn.close()


def test_a_note_whose_post_is_in_an_archived_channel_waits_as_the_post_would(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    fid = a_file(c, james)
    nid = a_note(c, scene, fid, "@james the snorfle take")
    conn = connect(env)
    try:
        made = conn.execute("SELECT message_id FROM notes WHERE body LIKE '%snorfle%'").fetchone()[0]
        ch = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (made,)).fetchone()[0]
        me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        with db.transaction(conn):
            board.archive_channel(conn, ch, me)
        r = c.delete(f"{WS}/notes/{nid}", headers=scene)
        assert r.status_code == 409 and "archived" in r.text
        assert "notes.body" in anywhere(conn, "snorfle")                    # nothing changed
        with db.transaction(conn):
            board.restore_channel(conn, ch, me)
        assert c.delete(f"{WS}/notes/{nid}", headers=scene).status_code == 200
        assert anywhere(conn, "snorfle") == []
    finally:
        conn.close()


def test_the_start_clears_the_words_of_memories_and_notes_deleted_before(env):
    """pg.SCHEMA and db.migrate, once: rows deleted before MB-649 kept their words, and a deleted note's post stayed.
    Rows not deleted keep theirs, a post in an archived channel waits until it's restored, and a second start changes
    nothing."""
    c, james, scene = env["client"], env["james"], env["scene"]
    fid = a_file(c, james)
    conn = connect(env)
    try:
        ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
        ws = conn.execute("SELECT id FROM workspaces").fetchone()[0]
        # as they were left before: a forgotten memory, a closed channel note, a deleted file note and its post
        gone_memory = memory.create(conn, ids["scene"], ws, "the wumbleton plan", "fact")
        live_memory = memory.create(conn, ids["scene"], ws, "the frobisk plan", "fact")
        conn.execute("UPDATE memories SET deleted = 1 WHERE id = ?", (gone_memory,))
        conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at, updated_at, board,
                                              about, channel_id, deleted)
                        VALUES (?, ?, 'fact', 'the drazzle fact', '[]', 1, 2, 1, 'the klaxit store', NULL, 1)""",
                     (ws, ids["james"]))
        archived = a_note(c, scene, fid, "@james the blerp frame")         # posted in the file's first channel
        shown_in(c, james, "Shot, again", fid)
        note = a_note(c, scene, fid, "@james the gromble frame")            # and this one in the second
        kept = a_note(c, scene, fid, "the yuzzle frame")
        posts = {w: conn.execute("SELECT message_id FROM notes WHERE body LIKE ?", (f"%{w}%",)).fetchone()[0]
                 for w in ("gromble", "blerp")}
        conn.execute("UPDATE notes SET deleted = 1 WHERE body LIKE '%gromble%' OR body LIKE '%blerp%'")
        audit.record(conn, ids["scene"], "note.delete", note, {"text": "the gromble frame"}, workspace_id=ws)
        audit.record(conn, ids["scene"], "note.delete", archived, {"text": "the blerp frame"}, workspace_id=ws)
        # the blerp note's post is in a channel archived since
        blerp_channel = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (posts["blerp"],)).fetchone()[0]
        with db.transaction(conn):
            board.archive_channel(conn, blerp_channel, ids["james"])
        assert all(anywhere(conn, w) for w in ("wumbleton", "drazzle", "klaxit", "gromble", "blerp"))
        c.__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
        db.migrate(conn)
        for word in ("wumbleton", "drazzle", "klaxit", "gromble"):
            assert anywhere(conn, word) == [], word
        assert "notes.body" not in anywhere(conn, "blerp")                 # its note is cleared, and its post
        assert conn.execute("SELECT deleted FROM messages WHERE id = ?", (posts["blerp"],)).fetchone()[0] == 0
        assert "memories.body" in anywhere(conn, "frobisk") and "notes.body" in anywhere(conn, "yuzzle")
        assert memory.get(conn, ids["scene"], live_memory)["body"] == "the frobisk plan"
        assert conn.execute("SELECT deleted FROM messages WHERE id = ?", (posts["gromble"],)).fetchone()[0] == 1
        assert [db.loads(r[0]) for r in conn.execute(
            "SELECT detail FROM audit WHERE action = 'note.delete' ORDER BY id")] == [None, None]
        assert kept
        with db.transaction(conn):
            board.restore_channel(conn, blerp_channel, ids["james"])
        db.migrate(conn)                                                    # the next start takes it
        assert anywhere(conn, "blerp") == []
        before = {r[0]: tuple(r) for r in conn.execute("SELECT id, body, about, deleted, updated_at FROM memories")}
        pg.create_schema(conn)
        db.migrate(conn)                                                    # and then nothing more
        assert {r[0]: tuple(r) for r in conn.execute("SELECT id, body, about, deleted, updated_at FROM memories")} \
            == before
    finally:
        conn.close()
