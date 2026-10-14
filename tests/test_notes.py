"""The board's notes (notes.py, MB-443): threads due as they go quiet, the writer's input, its changes checked and
written, and recall leading with notes and lifting the posts they cite, for whoever may read every one."""

import pytest

from messageboard.server import board, db, memory, notes, search, thread_status
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_memory import FakeService, b, keys, no_recency  # noqa: F401  (b is a fixture)

HOUR = 3600.0


def post(conn, i, text, thread=None, by="scene", at=None, title=None, channel="eng"):
    pid = board.post(conn, i[channel], i[by], text, thread_id=thread, title=title)
    if at is not None:
        conn.execute("UPDATE messages SET created_at = ? WHERE id = ?", (at, pid))
    return pid


@pytest.fixture
def t(b):
    """A thread, its posts an hour apart from three days ago: (conn, ids, thread, posts, now)."""
    conn, i = b
    now = db.now()
    start = now - 72 * HOUR
    root = post(conn, i, "Where should the vectors live? Core has 4 GB.", by="james", at=start, title="Hosting")
    ps = [root] + [post(conn, i, text, root, at=start + (n + 1) * 600) for n, text in enumerate((
        "Qdrant beside Postgres on core, capped at 512 MB",
        "On it",
        "modernbert-embed-base int8 runs in the search service, 768 MB at most"))]
    return conn, i, root, ps, now


def test_a_thread_is_due_when_quiet_or_full(t):
    conn, i, root, ps, now = t
    assert notes.due(conn, now) == [root]
    span = notes.span_input(conn, root, now)
    assert [p["id"] for p in span["new"]] == ps and span["end"] == ps[-1] and span["earlier"] == [] \
        and span["notes"] == []
    assert span["title"] == "Hosting" and span["channel"] == "#board-eng"
    # a span is cut at the first 2-hour gap: what came after waits for the next
    later = post(conn, i, "The re-embed takes 40-60 minutes on the box", root, at=now - 30 * 60)
    assert notes.span_input(conn, root, now)["end"] == ps[-1]
    notes.apply(conn, root, notes.span_input(conn, root, now), [])
    # still talking (30 minutes ago): not due
    assert notes.due(conn, now) == [] and notes.span_input(conn, root, now) is None
    # quiet for 2 hours: due
    assert notes.due(conn, now + 2 * HOUR) == [root]
    assert [p["id"] for p in notes.span_input(conn, root, now + 2 * HOUR)["new"]] == [later]
    notes.apply(conn, root, notes.span_input(conn, root, now + 2 * HOUR), [])
    # 40 new posts are a span however busy the thread is
    many = [post(conn, i, f"pass {n}: the loft render took {n} minutes", root, at=now - 60 + n) for n in range(45)]
    assert notes.due(conn, now) == [root]
    assert [p["id"] for p in notes.span_input(conn, root, now)["new"]] == many[:40]


def test_chatter_alone_needs_no_writer(t):
    conn, i, root, ps, now = t
    notes.apply(conn, root, notes.span_input(conn, root, now), [])
    for text in ("On it", "thanks @scene!", "👀", "Looking into it now, about 20 minutes"):
        post(conn, i, text, root, at=now - 3 * HOUR)
    assert notes.chatter("On it: rebasing, then the full suite")
    assert not notes.chatter("The full suite passed: 1,103 tests, 0 failed, 4 skipped")
    assert notes.due(conn, now) == []            # noted on the way, nothing for the writer
    assert conn.execute("SELECT noted_upto FROM note_threads WHERE thread_id = ?", (root,)).fetchone()[0] > ps[-1]


def test_the_writer_sees_the_span_its_context_and_the_kept_notes(t):
    conn, i, root, ps, now = t
    earlier_ones = [post(conn, i, f"context {n}", root, at=now - 70 * HOUR + n) for n in range(12)]
    notes.apply(conn, root, notes.span_input(conn, root, now), [
        {"action": "add", "kind": "decision", "about": "vector store", "note": "Qdrant runs beside Postgres on core.",
         "post_ids": [ps[1]]}])
    new = post(conn, i, "Qdrant moved to its own box", root, at=now - 3 * HOUR)
    span = notes.span_input(conn, root, now)
    assert [p["id"] for p in span["new"]] == [new]
    assert [p["id"] for p in span["earlier"]] == earlier_ones[-10:]
    assert [(n["kind"], n["about"], n["post_ids"]) for n in span["notes"]] == [("decision", "vector store", [ps[1]])]
    text = notes.prompt(span)
    assert 'the thread "Hosting"\nin #board-eng' in text and f"[{new}] " in text and "@scene (agent)" in text
    assert f"{span['notes'][0]['id']} " in text and "decision: Qdrant runs beside Postgres on core." in text
    with pytest.raises(NotImplementedError):
        notes.ask(text)


def test_changes_are_checked_then_written(t):
    conn, i, root, ps, now = t
    other = post(conn, i, "Unrelated: the loft lights", at=now - 5 * HOUR, title="Loft", channel="spark")
    span = notes.span_input(conn, root, now)
    done = notes.apply(conn, root, span, [
        {"action": "add", "kind": "decision", "about": "vector store", "note": "  Qdrant runs beside Postgres  ",
         "post_ids": [ps[1]]},
        {"action": "add", "kind": "fact", "about": "embedder", "note": "modernbert int8, 768 MB at most",
         "post_ids": [ps[3], str(ps[3])]},
        {"action": "add", "kind": "rumour", "note": "x", "post_ids": [ps[1]]},              # not a kind
        {"action": "add", "kind": "fact", "note": "", "post_ids": [ps[1]]},                 # no words
        {"action": "add", "kind": "fact", "note": "the loft", "post_ids": [other]},          # another thread's post
        {"action": "add", "kind": "fact", "note": "nothing cited", "post_ids": []},
        {"action": "revise", "id": "n999999", "kind": "fact", "note": "x", "post_ids": [ps[1]]},
        {"action": "close", "id": "n999999"}])
    assert len(done["added"]) == 2 and len(done["skipped"]) == 6
    assert notes.due(conn, now) == []                                   # noted to the span's end
    first, second = done["added"]
    n = conn.execute("SELECT * FROM memories WHERE id = ?", (first,)).fetchone()
    assert (n["board"], n["kind"], n["about"], n["body"], n["thread_id"], db.loads(n["refs"])) == \
        (1, "decision", "vector store", "Qdrant runs beside Postgres", root, [ps[1]])
    assert n["member_id"] == thread_status.board_member(conn)
    # a post after the span's end can't be cited yet; a revise and a close by the writer's ids
    after = post(conn, i, "Qdrant is on its own box now", root, at=now - 3 * HOUR)
    span = notes.span_input(conn, root, now)
    done = notes.apply(conn, root, {**span, "end": ps[-1]}, [
        {"action": "revise", "id": f"n{first}", "kind": "status", "note": "Qdrant moved", "post_ids": [after]}])
    assert done["skipped"] and not done["revised"]
    done = notes.apply(conn, root, span, [
        {"action": "revise", "id": f"n{first}", "kind": "status", "about": "vector store",
         "note": "Qdrant moved to its own box", "post_ids": [ps[1], after]},
        {"action": "close", "id": f"n{second}"}])
    assert done["revised"] == [first] and done["closed"] == [second]
    assert [r["id"] for r in notes.kept(conn, root)] == [first]
    # notes aren't anyone's memories
    assert memory.mine(conn, thread_status.board_member(conn), n["workspace_id"]) == []


def test_recall_leads_with_notes_and_they_lift_their_posts(t):
    conn, i, root, ps, now = t
    unrelated = post(conn, i, "The loft lights are too blue", at=now - 5 * HOUR, title="Loft", channel="spark")
    done = notes.apply(conn, root, notes.span_input(conn, root, now), [
        {"action": "add", "kind": "decision", "about": "vector store",
         "note": "@james decided Qdrant runs beside Postgres on core, capped at 512 MB", "post_ids": [ps[0], ps[1]]}])
    note = done["added"][0]
    assert conn.execute("SELECT len FROM words_docs WHERE kind = 'note' AND doc_id = ?", (note,)).fetchone()[0] > 0
    found = memory.recall(conn, i["editor"], "qdrant vectors", config=no_recency(), workspace_id=i["ws"])
    # the note leads, with its thread and posts; the posts it cites are lifted by it
    assert [n["id"] for n in found.notes] == [note]
    lead = found.notes[0]
    assert (lead["kind"], lead["about"], lead["thread_title"], lead["posts"]) == \
        ("decision", "vector store", "Hosting", [ps[0], ps[1]])
    hit = next(h for h in found.hits if h["id"] == ps[1])
    assert hit["lanes"]["note_words"] == 0
    assert ("post", unrelated) not in keys(found)
    text = memory.render(found)
    assert text.startswith("The board's notes:\n  note ") and f"from [{ps[0]}], [{ps[1]}] in “Hosting”" in text
    # filtered, or asked for memories alone: no notes
    assert memory.recall(conn, i["editor"], "vectors from:@scene", config=no_recency()).notes == []
    assert memory.recall(conn, i["editor"], "vectors", "mine", config=no_recency()).notes == []


def test_a_note_is_read_only_by_who_can_see_every_post_it_cites(t):
    conn, i, root, ps, now = t
    dm = board.dm(conn, [i["james"], i["scene"]])
    private = post(conn, i, "between us: the box is tiny", at=now - 5 * HOUR)
    conn.execute("UPDATE messages SET channel_id = ? WHERE id = ?", (dm, private))
    # a note about a DM thread, citing its post
    span = notes.span_input(conn, private, now)
    note = notes.apply(conn, private, span, [{"action": "add", "kind": "fact", "about": "the box",
                                              "note": "The core box is tiny", "post_ids": [private]}])["added"][0]
    asked = lambda who: memory.recall(conn, i[who], "how big is the core box", config=no_recency(),
                                      workspace_id=i["ws"])
    assert [n["id"] for n in asked("scene").notes] == [note] and ("post", private) in keys(asked("scene"))
    found = asked("editor")
    assert found.notes == [] and ("post", private) not in keys(found)
    # and by meaning too: the service names it, core drops it
    svc = FakeService(hits=[("note", note, 0.9)])
    found = memory.recall(conn, i["editor"], "how big is the core box", config=no_recency(), service=svc,
                          workspace_id=i["ws"])
    assert found.notes == [] and ("post", private) not in keys(found)
    assert {"kinds": ["note"], "workspaces": [i["ws"]], "author": None} in svc.asked


def test_notes_go_to_the_service_as_notes(t):
    conn, i, root, ps, now = t
    conn.execute("DELETE FROM memory_outbox")
    note = notes.apply(conn, root, notes.span_input(conn, root, now), [
        {"action": "add", "kind": "fact", "about": "embedder", "note": "modernbert int8 in the search service",
         "post_ids": [ps[3]]}])["added"][0]
    svc = FakeService()
    while search.drain(conn, svc):
        pass
    doc = next(d for d in svc.upserts if d["id"] == note and d["kind"] == "note")     # a post can have its id
    day = conn.execute("SELECT to_char(to_timestamp(created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD') FROM messages "
                       "WHERE id = ?", (ps[3],)).fetchone()[0]
    assert doc["text"] == f"#board-eng › Hosting\n{day}: modernbert int8 in the search service"
    notes.apply(conn, root, notes.span_input(conn, root, now) or {"end": ps[-1]}, [{"action": "close", "id": note}])
    svc = FakeService()
    while search.drain(conn, svc):
        pass
    assert svc.note_deletes == [note] and svc.memory_deletes == []


def test_v1_recall_leads_with_notes(env):
    from tests.test_board import call

    c, scene = env["client"], env["scene"]
    text, _ = call(c, scene, "post_message", channel="#general", title="Hosting",
                   text="Qdrant runs beside Postgres on core, capped at 512 MB")
    root = int(text.split("[")[1].split("]")[0])
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE messages SET created_at = created_at - 3 * 3600 WHERE id = ?", (root,))
    note = notes.apply(conn, root, notes.span_input(conn, root), [
        {"action": "add", "kind": "decision", "about": "vector store", "note": "Qdrant beside Postgres on core",
         "post_ids": [root]}])["added"][0]
    conn.close()
    got = c.get("/v1/workspaces/ws_1/recall", headers=scene, params={"q": "qdrant postgres"}).json()
    assert [(n["id"], n["kind"], n["about"], n["thread_title"], n["posts"]) for n in got["notes"]] == \
        [(f"memo_{note}", "decision", "vector store", "Hosting", [f"post_{root}"])]
    assert got["hits"][0]["post"] == f"post_{root}" and "note_words" in got["hits"][0]["lanes"]
