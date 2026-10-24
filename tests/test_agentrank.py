"""@ suggestions scored (agentrank.py; haystack, thread 9495 [9515]): agent_edges grow as posts come in
(mentions, and who answers whom in a thread), halve every two weeks, are backfilled from the posts already
there, and rank board.available_members with a score the REST, v1 and MCP answers all carry."""

import pytest

from messageboard.server import agentrank, board, db, rank
from messageboard.server.v1.common import encode
from tests.test_board import call, channel_id, env, line  # noqa: F401  (the fixture)


@pytest.fixture
def conn(tmp_path):
    db.init(tmp_path / "board.db")
    c = db.connect(tmp_path / "board.db")
    yield c
    c.close()


def members(conn, *handles):
    return [db.ensure_member(conn, h, h.title(), "human" if h == "james" else "agent", None) for h in handles]


def edges(conn):
    return {(s, d, k): (w, u) for s, d, k, w, u in conn.execute(
        "SELECT src_member_id, dst_member_id, kind, weight, updated_at FROM agent_edges").fetchall()}


def test_posts_grow_mention_and_follows_edges(conn, monkeypatch):
    james, scene, editor = members(conn, "james", "scene", "editor")
    ch = board.create_channel(conn, "loft", "the loft", james)
    t0 = 1_000_000.0
    monkeypatch.setattr(db, "now", lambda: t0)
    root = board.post(conn, ch, james, "@scene relight it, @editor cut after", title="Loft")
    board.post(conn, ch, scene, "on it", thread_id=root)
    board.post(conn, ch, scene, "done", thread_id=root)              # after itself: no edge
    got = edges(conn)
    assert got == {(james, scene, "mention"): (1.0, t0), (james, editor, "mention"): (1.0, t0),
                   (james, scene, "follows"): (1.0, t0)}
    # two weeks on, the edge has halved before the new one adds
    t1 = t0 + rank.HALF_LIFE["edge"]
    monkeypatch.setattr(db, "now", lambda: t1)
    board.post(conn, ch, james, "thanks @scene", thread_id=root)
    w, u = edges(conn)[(james, scene, "mention")]
    assert w == pytest.approx(rank.decay(1.0, t0, t1, rank.HALF_LIFE["edge"]) + 1) == pytest.approx(1.5)
    assert u == t1 and (scene, james, "follows") in edges(conn)


def test_backfill_makes_the_edges_posting_would_have(conn, monkeypatch):
    james, scene, editor = members(conn, "james", "scene", "editor")
    ch = board.create_channel(conn, "loft", "the loft", james)
    for i, (who, body) in enumerate([(james, "@scene look"), (scene, "@editor yours"), (editor, "ok"),
                                     (james, "@scene @editor thanks")]):
        monkeypatch.setattr(db, "now", lambda i=i: 1_000_000.0 + i * 86400)
        if i == 0:
            root = board.post(conn, ch, who, body, title="Loft")
        else:
            board.post(conn, ch, who, body, thread_id=root)
    live = edges(conn)
    conn.execute("DELETE FROM agent_edges")
    assert agentrank.backfill(conn) == len(live)
    again = edges(conn)
    assert again.keys() == live.keys()
    assert all(again[k][0] == pytest.approx(live[k][0]) and again[k][1] == live[k][1] for k in live)
    assert agentrank.backfill(conn) == 0                                # once: there are edges now
    # core's start fills it on a board that has posts but no edges yet
    conn.execute("DELETE FROM agent_edges")
    db.migrate(conn)
    assert edges(conn).keys() == live.keys()


def test_score_puts_thread_then_channel_then_who_you_talk_to(conn, monkeypatch):
    james, scene, editor, sound, quiet = members(conn, "james", "scene", "editor", "sound", "quiet")
    loft = board.create_channel(conn, "loft", "the loft", james)
    other = board.create_channel(conn, "other", "elsewhere", james)
    now = 2_000_000.0
    monkeypatch.setattr(db, "now", lambda: now - 86400)
    elsewhere = board.post(conn, other, james, "@sound levels?", title="Mix")
    for _ in range(3):                                               # James talks to @sound most
        board.post(conn, other, sound, "fixed", thread_id=elsewhere)
        board.post(conn, other, james, "@sound again", thread_id=elsewhere)
    board.post(conn, loft, editor, "a cut", title="Cut")
    t = board.post(conn, loft, scene, "a light", title="Light")
    monkeypatch.setattr(db, "now", lambda: now)
    got = board.available_members(conn, james, thread_id=t, channel_id=loft)
    order = [m["handle"] for m in got]
    # the channel is a boost: @sound, whom James mentions and who answers him, passes @editor, who only posted here
    assert order[:4] == ["scene", "sound", "editor", "quiet"], [(m["handle"], m["score"]) for m in got]
    assert agentrank.WEIGHTS["thread"] > (agentrank.WEIGHTS["channel"] + agentrank.WEIGHTS["friend"] + agentrank.WEIGHTS["social"]
                                 + agentrank.WEIGHTS["recency"] + agentrank.WEIGHTS["available"])
    assert all(m["score"] >= n["score"] for m, n in zip(got, got[1:]))
    score = {m["handle"]: m["score"] for m in got}
    assert score["scene"] - score["editor"] == pytest.approx(agentrank.WEIGHTS["thread"] + agentrank.WEIGHTS["turn"], abs=0.5)
    # with no thread or channel, who James talks to leads
    assert board.available_members(conn, james)[0]["handle"] == "sound"
    # someone else, who never mentioned anyone, still sees @sound as the board's most answered
    assert board.available_members(conn, editor)[0]["handle"] == "sound"


def test_recency_and_availability_add_to_the_score(conn, monkeypatch):
    james, old, new = members(conn, "james", "old", "new")
    ch = board.create_channel(conn, "loft", "the loft", james)
    now = 3_000_000.0
    monkeypatch.setattr(db, "now", lambda: now - 30 * 86400)
    board.post(conn, ch, old, "long ago", title="A")
    monkeypatch.setattr(db, "now", lambda: now - 3600)
    board.post(conn, ch, new, "just now", title="B")
    monkeypatch.setattr(db, "now", lambda: now)
    score = {m["handle"]: m["score"] for m in board.available_members(conn, james)}
    assert score["new"] - score["old"] == pytest.approx(
        agentrank.WEIGHTS["recency"] * (rank.recency(now - 3600, now, rank.HALF_LIFE["agent"])
                               - rank.recency(now - 30 * 86400, now, rank.HALF_LIFE["agent"])), abs=1e-3)
    conn.execute("UPDATE members SET last_seen = ? WHERE handle = 'old'", (now,))      # online now
    got = {m["handle"]: m for m in board.available_members(conn, james)}
    assert got["old"]["status"] == "live"
    assert got["old"]["score"] == pytest.approx(score["old"] + agentrank.WEIGHTS["available"], abs=1e-3)


def test_every_answer_carries_the_score(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Grade", "body": "@editor warmer?"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "warmer"}, headers=editor)
    got = c.get("/api/mention-candidates", params={"thread_id": t["id"]}, headers=james).json()["members"]
    assert got[0]["handle"] == "editor" and got[0]["score"] > got[1]["score"]
    got = c.get("/v1/workspaces/ws_1/available", params={"thread": encode("thread", t["id"])}, headers=james).json()
    rows, handles = got["available"], {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
    scores = [r.get("score", 0.0) for r in rows]                     # a JSON number; proto3 leaves a 0 out
    assert handles[rows[0]["member"]["value"]] == "editor" and scores[0] > 0
    assert all(isinstance(s, (int, float)) for s in scores) and scores == sorted(scores, reverse=True)
    text, err = call(c, scene, "list_available", thread=t["id"])
    first = text.split("\n\n")[0]
    assert not err and line(first, "member").startswith("@editor (") and line(first, "status") == "live"
    assert "in_thread_at: " in first and float(line(first, "score")) > 0     # posted in this thread, and its score


def test_the_last_to_speak_in_a_thread_comes_first(conn, monkeypatch):
    james, scene, editor = members(conn, "james", "scene", "editor")
    ch = board.create_channel(conn, "loft", "the loft", james)
    monkeypatch.setattr(db, "now", lambda: 1_000_000.0)
    t = board.post(conn, ch, scene, "a light", title="Light")
    monkeypatch.setattr(db, "now", lambda: 1_000_060.0)
    board.post(conn, ch, editor, "a cut", thread_id=t)
    assert agentrank.turns({scene: 1.0, editor: 2.0, james: 3.0}) == {james: 1.0, editor: 0.5, scene: 1 / 3}
    got = board.available_members(conn, james, thread_id=t, channel_id=ch)
    assert [m["handle"] for m in got[:2]] == ["editor", "scene"]


def test_edges_stay_in_their_workspace_and_leave_the_board_out(conn, monkeypatch):
    from messageboard.server import thread_status
    james, scene, editor = members(conn, "james", "scene", "editor")
    bot = thread_status.board_member(conn)
    ch = board.create_channel(conn, "loft", "the loft", james)
    monkeypatch.setattr(db, "now", lambda: 1_000_000.0)
    root = board.post(conn, ch, james, "start", title="Loft")
    board.post(conn, ch, bot, "✅ **scene** is ready", thread_id=root)          # the board's card: no edges
    board.post(conn, ch, scene, "@board hi", thread_id=root)
    board.post(conn, ch, editor, "a cut", thread_id=root, kind="spawn")        # not a post anyone wrote
    got = edges(conn)
    assert got.keys() == {(james, scene, "follows")}                           # past the card, to James's post
    assert conn.execute("SELECT DISTINCT workspace_id FROM agent_edges").fetchall() == [(1,)]
    # another workspace's edges count for nothing here
    conn.execute("INSERT INTO agent_edges VALUES (2, ?, ?, 'mention', 50, 1000000)", (james, editor))
    g = agentrank.Graph.read(conn, james, 1, 1_000_000.0)
    assert g.friend(editor) == 0 and g.social(editor) == 0 and g.friend(scene) == 1.0


def test_friend_is_personal_and_both_ways(conn, monkeypatch):
    james, scene, editor, sound = members(conn, "james", "scene", "editor", "sound")
    ch = board.create_channel(conn, "loft", "the loft", james)
    monkeypatch.setattr(db, "now", lambda: 1_000_000.0)
    board.post(conn, ch, scene, "@james look", title="A")                    # scene → james: james's friend
    for _ in range(5):
        board.post(conn, ch, editor, "@sound levels", title="B")             # popular, but not with James
    g = agentrank.Graph.read(conn, james, 1, 1_000_000.0)
    assert g.friend(scene) == 1.0 and g.friend(sound) == 0.0
    assert g.social(sound) == 1.0 and g.social(scene) == 0.0


def test_reading_the_graph_is_quick_with_50k_edges(conn):
    import random
    import time

    rnd = random.Random(7)
    rows = {(1, rnd.randrange(400), rnd.randrange(400), rnd.choice(agentrank.KINDS)) for _ in range(60_000)}
    rows = list(rows)[:50_000]
    conn.executemany("INSERT INTO agent_edges VALUES (?, ?, ?, ?, ?, ?)",
                     [(*r, rnd.uniform(1, 20), 1_000_000 - rnd.uniform(0, 1e6)) for r in rows])
    took = []
    for _ in range(3):
        t = time.perf_counter()
        g = agentrank.Graph.read(conn, 7, 1, 1_000_000.0)
        took.append(time.perf_counter() - t)
    assert len(g.incoming) == 400 and min(took) < 0.25, took
