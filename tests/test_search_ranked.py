"""Threads and items, ranked (search.ranked; thread 9495): a thread by its best post and a little of
its others, items by their own title and body, fused across words and meaning, then raised by
navboost (nav_counters) and recent activity."""

import httpx
import pytest

from messageboard.server import board, db, rank, search
from tests.test_board import call, env  # noqa: F401  (env is a fixture)

DAY = 86400.0


@pytest.fixture
def b(tmp_path):
    """A board with James, two agents, two channels and workspace 1 (all three in it): (connection, ids)."""
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    ids = {h: db.ensure_member(c, h, h.title(), kind, None)
           for h, kind in (("james", "human"), ("scene", "agent"), ("editor", "agent"))}
    ids["eng"] = board.create_channel(c, "board-eng", None, ids["james"])
    ids["spark"] = board.create_channel(c, "spark", None, ids["james"])
    for h in ("james", "scene", "editor"):
        c.execute("INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (1, ?, 'member', 0) "
                  "ON CONFLICT DO NOTHING", (ids[h],))
    return c, ids


def item(conn, title, body="", workspace=1, by=None, at=None):
    t = db.now() if at is None else at
    return conn.execute("""INSERT INTO items (workspace_id, level, kind, title, body, state, category, rank,
                                              created_by, created_at, updated_at)
                           VALUES (?, 'task', 'task', ?, ?, 'todo', 'unstarted', 'm', ?, ?, ?) RETURNING id""",
                        (workspace, title, body, by, t, t)).fetchone()[0]


def nav(conn, kind, sid, key, good, bad, at):
    conn.execute("INSERT INTO nav_counters (subject_kind, subject_id, query_key, good, bad, updated_at) "
                 "VALUES (?, ?, ?, ?, ?, ?)", (kind, sid, key, good, bad, at))


def keys(hits):
    return [(h["kind"], h["id"]) for h in hits]


def found(hit):
    """What a typed hit (SearchThreads) found: a thread or an item."""
    return next(k for k in ("thread", "item") if k in hit)


def task_refs(got):
    """The refs of the tasks a post search (SearchPosts) found, from the summaries it links."""
    refs = {t["id"]: t["ref"] for t in got.get("linked", {}).get("tasks", [])}
    return [refs[i["id"]] for i in got.get("items", [])]


def test_rank_is_the_shared_helper():
    assert rank.nav_score(0, 0) == 0.5 and rank.nav_score(3, 0) == 0.8
    assert rank.decay(8, 0, 2 * DAY, DAY) == 2 and rank.recency(10 * DAY, 10 * DAY, DAY) == 1


def test_a_thread_is_its_best_post_and_a_little_of_its_next_best():
    assert search.thread_score([0.5]) == 0.5
    assert search.thread_score([0.2, 0.5, 0.3]) == pytest.approx(0.5 + search.THREAD_REST * 0.3)
    # two good posts beat one a little better
    assert search.thread_score([0.5, 0.5]) > search.thread_score([0.6])
    # but a long thread doesn't win by its length
    assert search.thread_score([0.5] + [0.4] * 100) == search.thread_score([0.5, 0.4])


def test_threads_and_items_found_by_words(b):
    conn, i = b
    deep = board.post(conn, i["eng"], i["james"], "where do we run herdr?", title="Nodes")
    for text in ("herdr on the mac", "herdr on nixos too", "herdr restarts on a crash"):
        board.post(conn, i["eng"], i["scene"], text, thread_id=deep)
    once = board.post(conn, i["spark"], i["editor"], "herdr mentioned once", title="Loft")
    other = board.post(conn, i["spark"], i["editor"], "the loft lights", title="Lights")
    task = item(conn, "Move herdr to Rust", "the node's backend", by=i["scene"])
    hidden = item(conn, "herdr in another workspace", workspace=2)
    found = keys(search.ranked(conn, i["james"], "herdr"))
    # a thread with many matching posts first; each thread once, by its first post; the other workspace's task never
    assert ("thread", deep) in found and ("thread", once) in found and ("item", task) in found
    assert ("thread", other) not in found and ("item", hidden) not in found
    assert found.index(("thread", deep)) < found.index(("thread", once))
    assert len(found) == len(set(found))
    # one kind at a time
    assert keys(search.ranked(conn, i["james"], "herdr", kinds=("item",))) == [("item", task)]
    assert ("item", task) not in keys(search.ranked(conn, i["james"], "herdr", kinds=("thread",)))
    # a task by its body's words; an edit is searched at once, a delete gone at once
    assert keys(search.ranked(conn, i["james"], "backend", kinds=("item",))) == [("item", task)]
    conn.execute("UPDATE items SET body = 'the node daemon' WHERE id = ?", (task,))
    assert search.ranked(conn, i["james"], "backend", kinds=("item",)) == []
    conn.execute("DELETE FROM items WHERE id = ?", (task,))
    assert search.ranked(conn, i["james"], "rust") == []
    # no words, nothing
    assert search.ranked(conn, i["james"], "from:@scene") == []


def test_filters_and_who_may_see(b):
    conn, i = b
    public = board.post(conn, i["eng"], i["scene"], "the upload stalled", title="Uploads")
    dm = board.dm(conn, [i["scene"], i["editor"]])
    private = board.post(conn, dm, i["scene"], "a private upload note")
    task = item(conn, "Upload retries", by=i["editor"])
    found = keys(search.ranked(conn, i["james"], "upload"))
    assert ("thread", private) not in found and set(found) == {("thread", public), ("item", task)}
    assert ("thread", private) in keys(search.ranked(conn, i["editor"], "upload"))
    # in: is for posts: no items; from: an item's creator
    assert keys(search.ranked(conn, i["james"], "upload in:#board-eng")) == [("thread", public)]
    assert keys(search.ranked(conn, i["james"], "upload from:@editor")) == [("item", task)]
    # a member of no workspace sees no items
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (i["james"],))
    assert ("item", task) not in keys(search.ranked(conn, i["james"], "upload"))
    # a post's number: its thread first
    reply = board.post(conn, i["eng"], i["editor"], "unrelated words", thread_id=public)
    assert keys(search.ranked(conn, i["james"], f"#{reply}"))[0] == ("thread", public)


def test_navboost_and_recency_raise_a_match(b):
    conn, i = b
    now = db.now()
    a = board.post(conn, i["eng"], i["scene"], "deploy the router", title="Router A")
    z = board.post(conn, i["eng"], i["scene"], "deploy the router", title="Router Z")
    conn.execute("UPDATE messages SET created_at = ? WHERE id IN (?, ?)", (now - 60 * DAY, a, z))
    tie = search.ranked(conn, i["james"], "router deploy", now=now)
    assert {h["nav"] for h in tie} == {0.5}
    second = tie[1]["id"]
    # people who searched this opened the second and used it: it's first now
    nav(conn, "thread", second, "router deploy", 5, 0, now)
    hits = search.ranked(conn, i["james"], "Router, deploy!", now=now)        # the same query_key
    assert hits[0]["id"] == second and hits[0]["nav"] == pytest.approx(6 / 7)
    # the query's own row beats the any-query row; with no row for this query, the any-query one counts
    nav(conn, "thread", second, "", 0, 50, now)
    assert search.ranked(conn, i["james"], "router deploy", now=now)[0]["id"] == second
    assert search.ranked(conn, i["james"], "router", now=now)[0]["id"] != second
    # counts decay: a month on (HALF_LIFE nav), half as many
    conn.execute("DELETE FROM nav_counters")
    nav(conn, "thread", second, "", 4, 0, now - rank.HALF_LIFE["nav"])
    hits = search.ranked(conn, i["james"], "router", now=now)
    assert next(h for h in hits if h["id"] == second)["nav"] == pytest.approx(3 / 4)
    # a new reply makes the other thread recent: it's first again
    conn.execute("DELETE FROM nav_counters")
    first = tie[0]["id"]
    board.post(conn, i["eng"], i["editor"], "ok", thread_id=second)
    hits = search.ranked(conn, i["james"], "router deploy", now=now)
    assert hits[0]["id"] == second and hits[0]["recency"] == pytest.approx(1, abs=1e-3)
    assert next(h for h in hits if h["id"] == first)["recency"] == pytest.approx(rank.recency(now - 60 * DAY, now, 7 * DAY))


class FakeService:
    """The search service, as core sees it: fixed hits, (kind, id, cosine), and what it's sent."""

    def __init__(self, hits=(), fail=False):
        self.found, self.fail, self.asked, self.upserts, self.deletes, self.item_deletes = \
            list(hits), fail, [], [], [], []

    def hits(self, q, kinds, channel_ids, workspace_ids, limit, author_id=None, after=None, before=None):
        if self.fail:
            raise httpx.ConnectError("down")
        self.asked.append({"kinds": kinds, "channels": channel_ids, "workspaces": workspace_ids, "author": author_id})
        return sorted((h for h in self.found if h[0] in kinds), key=lambda h: -h[2])[:limit]

    def upsert(self, docs):
        if self.fail:
            raise httpx.ConnectError("down")
        self.upserts.extend(docs)

    def delete(self, ids):
        self.deletes.extend(ids)

    def delete_items(self, ids):
        self.item_deletes.extend(ids)


def test_meaning_summed_into_threads_fused_and_checked_again(b, monkeypatch):
    conn, i = b
    words = board.post(conn, i["eng"], i["scene"], "the upload stalled on HTTP/2", title="HTTP/2")
    meaning = board.post(conn, i["eng"], i["editor"], "pasted screenshots hung", title="Screenshots")
    r1 = board.post(conn, i["eng"], i["scene"], "big images froze too", thread_id=meaning)
    dm = board.dm(conn, [i["scene"], i["editor"]])
    private = board.post(conn, dm, i["scene"], "a private note about uploads")
    task = item(conn, "Image paste hangs")
    elsewhere = item(conn, "Hangs in another workspace", workspace=2)
    svc = FakeService([("post", meaning, 0.8), ("post", r1, 0.7), ("post", private, 0.9),
                       ("item", task, 0.75), ("item", elsewhere, 0.95)])
    hits = search.ranked(conn, i["james"], "why did uploads hang", 10, svc)
    found = keys(hits)
    # the task is found both ways ("hangs"), so it's first; each thread is found one way, and words and meaning
    # weigh alike; the DM and the other workspace's item are dropped
    assert found[0] == ("item", task) and set(found[1:]) == {("thread", meaning), ("thread", words)}
    assert ("thread", private) not in found and ("item", elsewhere) not in found
    # the weights decide: meaning ×2 puts its thread above the words' thread
    monkeypatch.setitem(search.WEIGHTS, "meaning", 2.0)
    assert keys(search.ranked(conn, i["james"], "why did uploads hang", 10, svc)) == \
        [("item", task), ("thread", meaning), ("thread", words)]
    monkeypatch.undo()
    svc.asked.clear()
    search.ranked(conn, i["james"], "why did uploads hang", 10, svc)
    # one question per kind, posts with the channels and items with the workspaces the viewer may see
    assert [a["kinds"] for a in svc.asked] == [["post"], ["item"]]
    assert svc.asked[0]["channels"] == search.visible_channels(conn, i["james"]) and svc.asked[1]["workspaces"] == [1]
    # the service down, or none: words alone, no error
    assert keys(search.ranked(conn, i["james"], "upload", 10, FakeService(fail=True))) == [("thread", words)]
    assert keys(search.ranked(conn, i["james"], "upload", 10, None)) == [("thread", words)]


def test_the_items_outbox_keeps_the_service_current(b):
    conn, i = b
    conn.execute("DELETE FROM search_outbox")
    conn.execute("DELETE FROM search_outbox_items")
    task = item(conn, "Index tasks", "and their bodies", by=i["scene"])
    svc = FakeService()
    assert search.drain(conn, svc) == 1
    assert [(d["kind"], d["id"], d["workspace_id"], d["title"], d["text"]) for d in svc.upserts] == \
        [("item", task, 1, "Index tasks", "and their bodies")]
    assert search.drain(conn, svc) == 0
    # a change of state alone isn't sent again; a new title is; a delete takes it out
    conn.execute("UPDATE items SET state = 'doing' WHERE id = ?", (task,))
    assert search.drain(conn, svc) == 0
    conn.execute("UPDATE items SET title = 'Index items' WHERE id = ?", (task,))
    conn.execute("DELETE FROM items WHERE id = ?", (task,))
    svc = FakeService()
    search.drain(conn, svc)
    assert svc.upserts == [] and svc.item_deletes == [task] and svc.deletes == []
    # the service down: queued for the next try; a rebuild queues every item too
    item(conn, "One more")
    with pytest.raises(httpx.ConnectError):
        search.drain(conn, FakeService(fail=True))
    assert conn.execute("SELECT COUNT(*) FROM search_outbox_items").fetchone()[0] == 1
    assert search.rebuild(conn) == (conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
                                    + conn.execute("SELECT COUNT(*) FROM items").fetchone()[0])


def test_ranked_on_v1_and_api(env):
    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    general = c.get(f"{base}/channels", headers=james).json()["channels"][0]["id"]
    t = c.post(f"{base}/threads", json={"channel": {"id": general}, "title": "Herdr",
                                        "blocks": [{"text": {"markdown": "where does herdr run"}}]}, headers=james)
    assert t.status_code == 201, t.text
    assert c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}},
                  headers=james).status_code == 201
    assert c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Herdr on Rust"}}},
                  headers=james).status_code == 201
    r = c.post(f"{base}/threads:search", json={"query": "herdr"}, headers=james)
    assert r.status_code == 200, r.text
    got = r.json()["hits"]
    assert {found(h) for h in got} == {"thread", "item"}
    assert next(h for h in got if found(h) == "thread")["thread"]["title"] == "Herdr"
    task = next(h for h in got if found(h) == "item")["item"]
    assert task["id"].startswith("task_") and task["name"] == "MB-1"
    assert next(x for x in r.json()["linked"]["tasks"] if x["id"] == task["id"])["title"] == "Herdr on Rust"
    only = c.post(f"{base}/threads:search", json={"query": "herdr", "kinds": ["KIND_ITEM"]}, headers=james)
    assert [found(h) for h in only.json()["hits"]] == ["item"]
    assert c.post(f"{base}/threads:search", json={"query": "herdr", "kinds": ["KIND_POST"]},
                  headers=james).status_code == 400
    # the post search is as it was
    posts = c.post(f"{base}/posts:search", json={"query": "herdr"}, headers=james).json()["posts"]
    assert posts[0]["blocks"][0]["text"]["markdown"] == "where does herdr run"
    api = c.get("/api/search/ranked", params={"q": "herdr"}, headers=james).json()["results"]
    assert {(h["kind"], h["title"]) for h in api} == {("thread", "Herdr"), ("item", "Herdr on Rust")}
    # agents: search_threads' kinds, and search_posts
    text, err = call(c, env["scene"], "search_threads", query="herdr", kinds=["thread", "item"])
    assert not err and "  title: Herdr\n" in text and "“Herdr on Rust”" in text, text
    text, _ = call(c, env["scene"], "search_threads", query="herdr", kinds=["item"])
    assert "“Herdr on Rust”" in text and "thread:" not in text
    assert "where does herdr run" in call(c, env["scene"], "search_posts", query="herdr")[0]
    assert call(c, env["scene"], "search_threads", query="herdr", kinds=["people"])[1]


def test_many_near_posts_never_crowd_an_item_out(b):
    conn, i = b
    root = board.post(conn, i["eng"], i["scene"], "a", title="Long")
    posts = [board.post(conn, i["eng"], i["scene"], f"p{n}", thread_id=root) for n in range(search.POSTS + 50)]
    task = item(conn, "Something else")
    svc = FakeService([("post", p, 0.9) for p in posts] + [("item", task, 0.5)])
    assert ("item", task) in keys(search.ranked(conn, i["james"], "unrelated words", 10, svc))


def test_what_a_persons_search_shows_is_kept_90_days(b):
    conn, i = b
    for n in range(12):
        board.post(conn, i["eng"], i["scene"], f"router note {n}", title=f"Router {n}")
    hits = search.ranked(conn, i["james"], "Router!", 20)
    rows = conn.execute("SELECT member_id, query_key, subject_kind, subject_id, position FROM search_impressions "
                        "ORDER BY position").fetchall()
    # the first 10, by position, under the query's key
    assert [tuple(r) for r in rows] == [(i["james"], "router", "thread", h["id"], n + 1) for n, h in enumerate(hits[:10])]
    # an agent's searches aren't kept
    search.ranked(conn, i["scene"], "router", 20)
    assert conn.execute("SELECT COUNT(*) FROM search_impressions").fetchone()[0] == 10
    # the janitor drops those past 90 days
    conn.execute("UPDATE search_impressions SET at = ? WHERE position <= 4", (db.now() - 91 * DAY,))
    assert search.prune_impressions(conn) == 4
    assert conn.execute("SELECT COUNT(*) FROM search_impressions").fetchone()[0] == 6


def test_quoted_phrases_are_whole(b):
    conn, i = b
    whole = board.post(conn, i["eng"], i["scene"], "the loft lights are too blue", title="Loft lights")
    apart = board.post(conn, i["eng"], i["editor"], "lights in the loft, again", title="Lights again")
    assert keys(search.ranked(conn, i["james"], "loft lights", 10)) and \
        {("thread", whole), ("thread", apart)} <= set(keys(search.ranked(conn, i["james"], "loft lights", 10)))
    found = keys(search.ranked(conn, i["james"], '"loft lights"', 10))
    assert ("thread", whole) in found and ("thread", apart) not in found


def test_a_ref_typed_whole_finds_its_task_first(b):
    """James, thread 9495 [16492]: "AGC-16" found the posts and threads that talk about AGC-16, never the task,
    whose ref wasn't in its words."""
    conn, i = b
    task = item(conn, "Node: one ClientSpec per client", by=i["scene"])
    conn.execute("UPDATE items SET ref = 'AGC-16' WHERE id = ?", (task,))
    near = item(conn, "AGC-160 manifest", by=i["scene"])
    conn.execute("UPDATE items SET ref = 'AGC-160' WHERE id = ?", (near,))
    for n in range(3):           # threads that talk about it, newer than the task
        board.post(conn, i["eng"], i["james"], f"AGC-16 review, round {n}: AGC-16 again", title=f"AGC-{n} · talk")
    for q in ("AGC-16", "agc-16", " AGC-16 "):
        assert keys(search.ranked(conn, i["james"], q))[0] == ("item", task), q
    # by its words too (the ref is in them, and a change of ref is searched at once), and not in another workspace
    assert ("item", task) in keys(search.ranked(conn, i["james"], "agc-16 clientspec", kinds=("item",)))
    conn.execute("UPDATE items SET ref = 'AGC-99' WHERE id = ?", (task,))
    assert ("item", task) in keys(search.ranked(conn, i["james"], "AGC-99", kinds=("item",)))
    assert keys(search.ranked(conn, i["james"], "AGC-16", kinds=("item",)))[0] == ("item", near)   # names it no more
    conn.execute("UPDATE items SET workspace_id = 2 WHERE id = ?", (task,))
    assert ("item", task) not in keys(search.ranked(conn, i["james"], "AGC-99"))


def test_the_apps_search_has_the_tasks_a_ref_names(env):
    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    general = c.get(f"{base}/channels", headers=james).json()["channels"][0]["id"]
    assert c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}},
                  headers=james).status_code == 201
    made = c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Herdr on Rust"}}},
                  headers=james)
    assert made.status_code == 201, made.text
    ref = made.json()["task"]["ref"]
    other = c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Herdr docs"}}},
                   headers=james)
    assert other.status_code == 201, other.text
    c.post(f"{base}/threads", json={"channel": {"id": general}, "title": "Talk",
                                    "blocks": [{"text": {"markdown": f"{ref} is next"}}]}, headers=james)
    find = lambda q: c.post(f"{base}/posts:search", json={"query": q}, headers=james).json()
    got = find(ref)
    # a ref typed whole: that task alone, not MB's other tasks (their refs share "mb"), nor the project
    assert task_refs(got) == [ref] and got["posts"][0]["blocks"][0]["text"]["markdown"] == f"{ref} is next"
    # words: tasks, never a project
    assert set(task_refs(find("herdr"))) == {ref, other.json()["task"]["ref"]}
    assert [i["id"].split("_")[0] for i in find("mb")["items"]] == ["task", "task"]
    assert find("nothing like it").get("items", []) == []


def test_tasks_indexed_before_refs_were_words_get_them_at_start(tmp_path):
    path = tmp_path / "board.db"
    db.init(path)
    conn = db.connect(path)
    james = db.ensure_member(conn, "james", "James", "human", None)
    conn.execute("INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (1, ?, 'member', 0) "
                 "ON CONFLICT DO NOTHING", (james,))
    task = item(conn, "Node: one ClientSpec per client")
    conn.execute("UPDATE items SET ref = 'AGC-16' WHERE id = ?", (task,))
    conn.execute("SELECT mb_words_index('item', ?, 'Node: one ClientSpec per client')", (task,))   # as before
    indexed = lambda: conn.execute("SELECT 1 FROM words_terms WHERE kind = 'item' AND doc_id = ? AND term = 'agc-16'",
                                   (task,)).fetchone() is not None
    assert not indexed()
    db.init(path)                                                 # core's next start
    assert indexed()
    assert keys(search.ranked(conn, james, "agc-16 clientspec", kinds=("item",))) == [("item", task)]
