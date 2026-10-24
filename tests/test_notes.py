"""The board's notes (notes.py, MB-443): threads due as they go quiet, the writer's input, its changes checked and
written, and recall leading with notes and lifting the posts they cite, for whoever may read every one."""

import itertools
import json
from types import SimpleNamespace

import pytest

from messageboard.server import board, db, memory, notes, prices, search, settings, thread_status, usage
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
    assert text.startswith('The thread "Hosting" in #board-eng.') and f"[{new}] " in text \
        and "@scene (agent)" in text
    assert f"{span['notes'][0]['id']} " in text and "decision: Qdrant runs beside Postgres on core." in text
    # what the API is sent: the fixed instructions cached, the thread, the reply held to the changes' shape
    req = notes.request(span)
    assert req["system"] == [{"type": "text", "text": notes.SYSTEM, "cache_control": {"type": "ephemeral"}}]
    assert req["messages"] == [{"role": "user", "content": text}] and "{" not in notes.SYSTEM
    assert req["output_config"] == {"format": {"type": "json_schema", "schema": notes.CHANGES}}
    assert (req["model"], req["thinking"]) == ("claude-sonnet-5-5", {"type": "between_tools"})
    assert "thinking" not in notes.request(span, "claude-haiku-4-5-20251001", "default")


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
    # as the bench's replay applies them (src/notes_api.py): a revise with no kind keeps the note's, posts that aren't
    # the thread's are dropped from what a note cites, and a note put in `about` is the note
    done = notes.apply(conn, root, span, [
        {"action": "revise", "id": f"n{first}", "kind": "", "about": "vector store", "note": "Qdrant has 1 GB now",
         "post_ids": [after, other]},
        {"action": "add", "id": "", "kind": "fact", "about": "Qdrant runs on its own box since today",
         "note": "", "post_ids": [after]},
        {"action": "add", "id": "", "kind": "", "about": "x", "note": "no kind", "post_ids": [after]}])
    assert done["revised"] == [first] and len(done["added"]) == 1 and len(done["skipped"]) == 1
    n = conn.execute("SELECT * FROM memories WHERE id = ?", (first,)).fetchone()
    assert (n["kind"], n["body"], db.loads(n["refs"])) == ("status", "Qdrant has 1 GB now", [after])
    n = conn.execute("SELECT * FROM memories WHERE id = ?", (done["added"][0],)).fetchone()
    assert (n["kind"], n["about"], n["body"]) == ("fact", None, "Qdrant runs on its own box since today")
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


def test_only_a_note_about_the_question_leads(t):
    """morpheus, thread 7286 [10347]: with few notes on the board, the meaning lane ranked the note on the notes' cost
    first for "terminal panel font fit hang", and it led. A note leads only if it cites a post a post lane ranks in
    its top 20, or its words hold two of the question's (its one, for a one-word question)."""
    conn, i, root, ps, now = t
    cost = notes.apply(conn, root, notes.span_input(conn, root, now), [
        {"action": "add", "kind": "fact", "about": "notes cap", "post_ids": [ps[1]],
         "note": "A batch takes only the spans whose worst cost fits in what's left of the daily cap"}])["added"][0]
    term = post(conn, i, "The terminal panel hangs while its font is fitted to the width", at=now - 5 * HOUR,
                title="Terminals", channel="spark")
    svc = FakeService(ranking=[term], hits=[("note", cost, 0.4)])
    ask = lambda q: memory.recall(conn, i["editor"], q, config=no_recency(), service=svc, workspace_id=i["ws"])
    found = ask("terminal panel font fit hang")
    # found by meaning, and its post lifted among the rest, but it doesn't lead: one word in common ("fits")
    assert next(h for h in found.hits if h["id"] == ps[1])["lanes"]["note_meaning"] == 0
    assert found.notes == [] and ("post", term) in keys(found)
    # two of the question's words, or its only one: it leads
    assert [n["id"] for n in ask("daily cap").notes] == [cost]
    assert [n["id"] for n in ask("cap").notes] == [cost]
    # no word in common, but it cites a post the question finds
    assert [n["id"] for n in ask("qdrant postgres").notes] == [cost]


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
    from tests.test_board import call, line, num

    c, scene = env["client"], env["scene"]
    text, _ = call(c, scene, "create_thread", channel="#general", title="Hosting",
                   blocks=["Qdrant runs beside Postgres on core, capped at 512 MB"])
    root = num(line(text, "id"))          # a thread's number is its first post's
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE messages SET created_at = created_at - 3 * 3600 WHERE id = ?", (root,))
    note = notes.apply(conn, root, notes.span_input(conn, root), [
        {"action": "add", "kind": "decision", "about": "vector store", "note": "Qdrant beside Postgres on core",
         "post_ids": [root]}])["added"][0]
    conn.close()
    got = c.post("/v1/workspaces/ws_1/memories:recall", headers=scene, json={"query": "qdrant postgres"}).json()
    titles = {t["id"]["value"]: t["title"] for t in got["linked"]["threads"]}
    assert [(n["id"]["value"], n["kind"], n["about"], titles[n["thread"]["value"]], n["posts"]) for n in got["notes"]] \
        == [(f"memo_{note}", "KIND_DECISION", "vector store", "Hosting", [{"value": f"post_{root}"}])]
    assert got["hits"][0]["post"]["id"] == {"value": f"post_{root}"} and "note_words" in got["hits"][0]["lanes"]


# ---------------------------------------------------------------- the writer, with a fake Anthropic


class NotFound(Exception):
    status_code = 404


BATCH_IDS = itertools.count(1)          # unique, as Anthropic's are


class FakeAnthropic:
    """Anthropic's Message Batches API as notes.tick calls it (client.messages.batches): the batches made, kept in
    `server` (a new client can share it, as after a restart), each in progress until the test ends it."""

    def __init__(self, server=None):
        self.server = {} if server is None else server
        self.messages = SimpleNamespace(batches=self)

    def create(self, requests):
        bid = f"msgbatch_{next(BATCH_IDS):03d}"
        self.server[bid] = {"requests": list(requests), "status": "in_progress", "results": {}}
        return SimpleNamespace(id=bid, processing_status="in_progress")

    def retrieve(self, bid):
        if bid not in self.server:
            raise NotFound(f"no batch {bid}")
        return SimpleNamespace(id=bid, processing_status=self.server[bid]["status"])

    def results(self, bid):
        return iter([SimpleNamespace(custom_id=cid, result=r) for cid, r in self.server[bid]["results"].items()])

    def end(self, bid, replies):
        self.server[bid] |= {"status": "ended", "results": replies}

    def ids(self, bid):
        return [r["custom_id"] for r in self.server[bid]["requests"]]


TOKENS = {"input_tokens": 1000, "output_tokens": 120, "cache_read_input_tokens": 1290, "cache_creation_input_tokens": 0}


def reply(changes, stop="end_turn", **tokens):
    """A reply that succeeded: the changes as the API's JSON, or a text as it is (a malformed one)."""
    text = changes if isinstance(changes, str) else json.dumps({"changes": changes})
    return SimpleNamespace(type="succeeded", message=SimpleNamespace(
        stop_reason=stop, content=[SimpleNamespace(type="text", text=text)], usage=SimpleNamespace(**TOKENS | tokens)))


def errored(message):
    return SimpleNamespace(type="errored", error=SimpleNamespace(
        type="error", error=SimpleNamespace(type="invalid_request_error", message=message)))


def test_notes_start_where_the_writer_first_ran(t):
    conn, i, root, ps, now = t
    api = FakeAnthropic()
    # the thread's posts before the writer's first pass are never noted: no backlog (morpheus, thread 7286 [10157])
    assert notes.due(conn, now) == [root]
    assert notes.tick(conn, api, now=now) == {"ended": None, "sent": None, "capped": False} and api.server == {}
    assert notes.started(conn) >= ps[-1] and notes.due(conn, now) == [] and notes.span_input(conn, root, now) is None
    first = notes.started(conn)
    new = post(conn, i, "Qdrant moved to its own box, with 1 GB", root, at=now - 3 * HOUR)
    assert notes.tick(conn, api, now=now)["sent"] and notes.started(conn) == first      # it starts once
    span = notes.span_input(conn, root, now)
    assert [p["id"] for p in span["new"]] == [new] and [p["id"] for p in span["earlier"]] == ps   # the rest, context


def test_the_writer_sends_due_spans_as_a_batch_and_applies_the_replies(t):
    conn, i, root, ps, now = t
    api = FakeAnthropic()
    notes.tick(conn, api, now=now)
    new = [post(conn, i, text, root, at=now - 3 * HOUR + n) for n, text in enumerate((
        "Qdrant moved to its own box, with 1 GB", "On it"))]
    other = post(conn, i, "The loft lights are too blue", at=now - 3 * HOUR + 5, title="Loft", channel="spark")
    bid = notes.tick(conn, api, now=now)["sent"]
    assert api.ids(bid) == [f"t{root}-{new[-1]}", f"t{other}-{other}"]                # one span a thread
    req = api.server[bid]["requests"][0]["params"]
    assert req == notes.request(notes.span_input(conn, root, now)) and f"[{new[0]}] " in req["messages"][0]["content"]
    # in flight: nothing else goes, and the threads aren't sent again
    router = post(conn, i, "Unrelated: the router is down", at=now - 3 * HOUR, title="Router")
    assert notes.tick(conn, api, now=now + 60) == {"ended": None, "sent": None, "capped": False} and len(api.server) == 1
    api.end(bid, {f"t{root}-{new[-1]}": reply([{"action": "add", "kind": "status", "about": "vector store",
                                                "note": "Qdrant moved to its own box, with 1 GB",
                                                "post_ids": [new[0]]}]),
                  f"t{other}-{other}": reply([])})
    out = notes.tick(conn, api, now=now + 120)
    assert {k: out["ended"][k] for k in ("spans", "applied", "failed", "added", "skipped")} == \
        {"spans": 2, "applied": 2, "failed": 0, "added": 1, "skipped": 0}
    assert [(n["kind"], n["body"], db.loads(n["refs"])) for n in notes.kept(conn, root)] == \
        [("status", "Qdrant moved to its own box, with 1 GB", [new[0]])]
    # and with it ended, the thread that came due meanwhile goes out
    assert api.ids(out["sent"]) == [f"t{router}-{router}"]
    row = conn.execute("SELECT * FROM note_batches WHERE id = ?", (bid,)).fetchone()
    assert (row["input"], row["output"], row["cache_read"], row["cache_write"]) == (2000, 240, 2580, 0)
    # what it cost, at the Batches API's half of the list price, in the day's usage
    spend = usage.summary(conn, days=1)["notes"]
    assert (spend["total"]["batches"], spend["total"]["spans"], spend["total"]["input"]) == (1, 2, 2000)
    assert spend["total"]["usd"] == pytest.approx(prices.api_usd("claude-sonnet-5-5", 2000, 240, 2580, 0) / 2)


def test_failed_and_malformed_replies_are_tried_again_then_given_up(t):
    conn, i, root, ps, now = t
    api = FakeAnthropic()
    notes.tick(conn, api, now=now)
    threads = [post(conn, i, f"Thread {n}: the render took {n} minutes", at=now - 3 * HOUR + n, title=f"T{n}")
               for n in range(5)]
    good = post(conn, i, "The loft render took 52 s a frame", threads[4], at=now - 3 * HOUR + 10)
    bid = notes.tick(conn, api, now=now)["sent"]
    cid = dict(zip(threads, api.ids(bid)))
    bad = {cid[threads[0]]: reply("Here are the notes: none"),                         # not JSON
           cid[threads[1]]: errored("prompt is too long"),
           cid[threads[2]]: reply([{"action": "add"}], stop="max_tokens"),             # cut short
           cid[threads[3]]: reply('{"changes": "none"}')}                             # not a list
    api.end(bid, bad | {cid[threads[4]]: reply([
        {"action": "add", "kind": "rumour", "note": "x", "post_ids": [good]},            # rejected by apply
        {"action": "add", "kind": "fact", "about": "loft render", "note": "The loft renders at 52 s a frame",
         "post_ids": [good]}])})
    out = notes.tick(conn, api, now=now + 60)
    assert {k: out["ended"][k] for k in ("applied", "failed", "added", "skipped")} == \
        {"applied": 1, "failed": 4, "added": 1, "skipped": 1}
    assert [n["body"] for n in notes.kept(conn, threads[4])] == ["The loft renders at 52 s a frame"]
    # the failed spans are due again, and go out again; at the third failure each is noted without notes
    for attempt in (2, 3):
        assert sorted(api.ids(out["sent"])) == sorted(cid[th] for th in threads[:4]), attempt
        api.end(out["sent"], {c: errored("overloaded") for c in api.ids(out["sent"])})
        out = notes.tick(conn, api, now=now + 60 * attempt)
        assert out["ended"]["failed"] == 4
    assert out["sent"] is None and notes.due(conn, now + 600) == []
    assert all(notes.kept(conn, th) == [] for th in threads[:4])
    assert {r[0] for r in conn.execute("SELECT tries FROM note_threads WHERE thread_id = ANY(?)", (threads[:4],))} \
        == {0}


def test_a_restart_mid_batch_carries_on_with_its_id(t, monkeypatch):
    conn, i, root, ps, now = t
    api = FakeAnthropic()
    notes.tick(conn, api, now=now)
    a = post(conn, i, "Qdrant moved to its own box", root, at=now - 3 * HOUR)
    b = post(conn, i, "The loft lights are warmer at 3200 K", at=now - 3 * HOUR + 1, title="Loft")
    bid = notes.tick(conn, api, now=now)["sent"]
    api.end(bid, {f"t{root}-{a}": reply([{"action": "add", "kind": "fact", "about": "vector store",
                                          "note": "Qdrant moved to its own box", "post_ids": [a]}]),
                  f"t{b}-{b}": reply([{"action": "add", "kind": "fact", "about": "loft lights",
                                       "note": "The loft lights are 3200 K now", "post_ids": [b]}])})
    # core stops part way through applying the replies: the first is in, the batch is still open
    apply = notes.apply

    def stops_on_the_loft(conn, thread, span, changes, now=None):
        if thread == b:
            raise SystemExit("core stopped")
        return apply(conn, thread, span, changes, now)
    monkeypatch.setattr(notes, "apply", stops_on_the_loft)
    with pytest.raises(SystemExit):
        notes.tick(conn, api, now=now + 60)
    assert len(notes.kept(conn, root)) == 1 and notes.kept(conn, b) == []
    monkeypatch.setattr(notes, "apply", apply)
    # started again with a new client: the batch found by the id core kept, the rest applied, nothing twice
    out = notes.tick(conn, FakeAnthropic(api.server), now=now + 120)
    assert (out["ended"]["spans"], out["ended"]["applied"]) == (2, 1)
    assert [n["body"] for n in notes.kept(conn, root)] == ["Qdrant moved to its own box"]
    assert [n["body"] for n in notes.kept(conn, b)] == ["The loft lights are 3200 K now"]
    # a batch the API no longer has (made with another key): its spans go out again in a new one
    c = post(conn, i, "Qdrant has 1 GB on its box", root, at=now - 2.5 * HOUR)
    lost = notes.tick(conn, FakeAnthropic(api.server), now=now + 180)["sent"]
    other_key = FakeAnthropic()
    out = notes.tick(conn, other_key, now=now + 240)
    assert out["ended"] is None and other_key.ids(out["sent"]) == [f"t{root}-{c}"]
    assert "lost" in db.loads(conn.execute("SELECT result FROM note_batches WHERE id = ?", (lost,)).fetchone()[0])


def test_a_day_s_spend_is_capped(t, monkeypatch, caplog):
    """No more than POINTMAN_NOTES_DAILY_USD a UTC day (shipwright, thread 7286 [10258]): a batch takes only the spans
    whose worst cost fits in what's left of today's, and once none fits nothing goes until the next UTC day."""
    conn, i, root, ps, now = t
    monkeypatch.setattr(notes, "_capped_on", None)
    noon = now - now % 86400 + 12 * HOUR
    api = FakeAnthropic()
    notes.tick(conn, api, now=noon)
    a = post(conn, i, "Qdrant moved to its own box", root, at=noon - 3 * HOUR)
    b = post(conn, i, "The loft lights are warmer at 3200 K", at=noon - 3 * HOUR + 1, title="Loft")
    span_a, span_b = notes.span_input(conn, root, noon), notes.span_input(conn, b, noon)
    cap = notes.worst(span_a) + notes.worst(span_b) / 2           # room for one span's worst, not two
    out = notes.tick(conn, api, now=noon, daily_usd=cap)
    assert api.ids(out["sent"]) == [f"t{root}-{a}"] and out["capped"]      # the loft waits
    # that batch costs more than the cap: nothing more goes out today, and the cap is logged once
    api.end(out["sent"], {f"t{root}-{a}": reply([], output_tokens=int(cap * 2 / 10 * 1e6))})
    with caplog.at_level("WARNING", logger="messageboard.notes"):
        out = notes.tick(conn, api, now=noon + 60, daily_usd=cap)
        assert out["ended"]["usd"] > cap and (out["sent"], out["capped"]) == (None, True)
        assert notes.tick(conn, api, now=noon + 120, daily_usd=cap) == {"ended": None, "sent": None, "capped": True}
    assert sum("of the $" in r.getMessage() for r in caplog.records) == 1
    assert notes.due(conn, noon + 120) == [b]                       # waiting, not dropped
    # in the admin usage: the cap and today's spend
    spent = notes.spend(conn, noon - 12 * HOUR, lambda t: "d", now=noon + 120)
    assert spent["today_usd"] == pytest.approx(out_usd := spent["total"]["usd"]) and out_usd > cap
    assert spent["daily_usd"] == 3.0 and usage.summary(conn, days=1)["notes"]["daily_usd"] == 3.0
    # the next UTC day, it goes; and a cap of 0 sends nothing
    assert notes.tick(conn, api, now=noon + 86400, daily_usd=0)["capped"]
    out = notes.tick(conn, api, now=noon + 86400, daily_usd=cap)
    assert api.ids(out["sent"]) == [f"t{b}-{b}"] and not out["capped"]


def test_no_key_no_notes(monkeypatch, env):
    assert env["app"].state.ctx.notes is None             # the writer doesn't run; recall works as it did
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-test")
    assert notes.configured() == {"key": "sk-test", "model": "claude-sonnet-5-5", "thinking": "between_tools",
                                  "daily_usd": 3.0}
    monkeypatch.setenv("MB_NOTES_DAILY_USD", "0.5")
    assert notes.configured()["daily_usd"] == 0.5
    for bad in ("-1", "lots", "nan"):
        monkeypatch.setenv("MB_NOTES_DAILY_USD", bad)
        with pytest.raises(settings.SettingError, match="MB_NOTES_DAILY_USD"):
            notes.configured()
    monkeypatch.delenv("MB_NOTES_DAILY_USD")
    monkeypatch.setenv("MB_NOTES_MODEL", "claude-unpriced-1")          # its spend couldn't be counted
    with pytest.raises(settings.SettingError, match="no price"):
        notes.configured()
    monkeypatch.setenv("MB_NOTES_MODEL", "claude-haiku-4-5-20251001")
    monkeypatch.setenv("MB_NOTES_THINKING", "default")
    assert notes.configured()["model"] == "claude-haiku-4-5-20251001" and notes.configured()["thinking"] == "default"
    monkeypatch.setenv("MB_NOTES_THINKING", "disabled")
    with pytest.raises(settings.SettingError, match="MB_NOTES_THINKING='disabled'"):
        notes.configured()
