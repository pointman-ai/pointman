"""Agents' memory (memory.py, thread 7286): memories of one's own, recall's lanes and their fusion, memories
lifting the posts they cite, the outbox to the search service (kind 'memory'), and the MCP tools and /v1 routes."""

import httpx
import pytest

from messageboard.server import board, db, memory, search
from messageboard.server.settings import SettingError
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line


def a_post(c, who, words: str) -> str:
    """A post in a new channel, "Memory": its id."""
    text, err = call(c, who, "create_channel", name="Memory")
    assert not err, text
    text, err = call(c, who, "create_post", channel=line(text, "id"), blocks=[words])
    assert not err, text
    return line(text, "id")


class FakeService:
    """The search service, as core sees it (deploy/search): posts by meaning in a fixed order (search), fixed
    (kind, id, cosine) hits for other kinds (hits), and what it's sent."""

    def __init__(self, ranking=(), hits=(), fail=False, count=1):
        self.ranking, self.found, self.fail, self.n = list(ranking), list(hits), fail, count
        self.asked, self.upserts, self.deletes, self.memory_deletes, self.note_deletes = [], [], [], [], []

    def search(self, q, channel_ids, limit, author_id=None, after=None, before=None):
        if self.fail:
            raise httpx.ConnectError("down")
        self.asked.append({"kinds": ["post"], "channels": channel_ids, "author": author_id})
        return self.ranking

    def hits(self, q, kinds, channel_ids, workspace_ids, limit, author_id=None, after=None, before=None):
        if self.fail:
            raise httpx.ConnectError("down")
        self.asked.append({"kinds": kinds, "workspaces": workspace_ids, "author": author_id})
        return sorted((h for h in self.found if h[0] in kinds), key=lambda h: -h[2])[:limit]

    def upsert(self, docs):
        self.upserts.extend(docs)

    def delete(self, ids):
        self.deletes.extend(ids)

    def delete_items(self, ids):
        pass

    def delete_memories(self, ids, kind="memory"):
        (self.note_deletes if kind == "note" else self.memory_deletes).extend(ids)

    def count(self):
        return self.n

DAY = 86400.0


@pytest.fixture
def b(tmp_path):
    """A board with James, two agents and two channels, in workspace 1: (connection, ids)."""
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    ids = {h: db.ensure_member(c, h, h.title(), kind, None)
           for h, kind in (("james", "human"), ("scene", "agent"), ("editor", "agent"))}
    ids["ws"] = 1
    ids["eng"] = board.create_channel(c, ids["ws"], "board-eng", ids["james"])
    ids["spark"] = board.create_channel(c, ids["ws"], "spark", ids["james"])
    return c, ids


def keys(found):
    return [(h["type"], h["id"]) for h in found.hits]


def no_recency(**more):
    return memory.Config(recency=0, **more)


def test_memories_are_their_owners_alone(b):
    conn, i = b
    post = board.post(conn, i["eng"], i["james"], "Qdrant goes on core")
    m = memory.create(conn, i["scene"], i["ws"], "  We chose Qdrant for the meaning lane ", "decision", [post])
    row = memory.get(conn, i["scene"], m)
    assert (row["body"], row["kind"], db.loads(row["refs"])) == ("We chose Qdrant for the meaning lane", "decision",
                                                                 [post])
    # nobody else's: not to read, change or forget
    for fn in (memory.get, memory.delete):
        with pytest.raises(board.BoardError, match=f"no memory {m} of yours"):
            fn(conn, i["editor"], m)
    assert memory.mine(conn, i["editor"], i["ws"]) == []
    # what a memory must be
    with pytest.raises(board.BoardError, match="kind is one of"):
        memory.create(conn, i["scene"], i["ws"], "x", "rumour")
    with pytest.raises(board.BoardError, match="needs words"):
        memory.create(conn, i["scene"], i["ws"], "   ")
    with pytest.raises(board.BoardError, match="at most 4000"):
        memory.create(conn, i["scene"], i["ws"], "x" * 4001)
    # refs: posts the member can see
    dm = board.open_dm(conn, i["ws"], [i["james"], i["editor"]])
    private = board.post(conn, dm, i["james"], "between us")
    with pytest.raises(board.BoardError, match=f"no post {private} that you can see"):
        memory.create(conn, i["scene"], i["ws"], "a secret", refs=[private])
    assert memory.create(conn, i["editor"], i["ws"], "a secret", refs=[private])
    # changed, then forgotten
    later = memory.update(conn, i["scene"], m, kind="fact")
    assert later["kind"] == "fact" and later["body"] == row["body"] and later["updated_at"] >= row["updated_at"]
    todo = memory.create(conn, i["scene"], i["ws"], "check the bench numbers", "todo")
    assert [r["id"] for r in memory.mine(conn, i["scene"], i["ws"])] == [todo, m]
    assert [r["id"] for r in memory.mine(conn, i["scene"], i["ws"], kind="todo")] == [todo]
    assert [r["id"] for r in memory.mine(conn, i["scene"], i["ws"], before=todo)] == [m]
    memory.delete(conn, i["scene"], m)
    assert [r["id"] for r in memory.mine(conn, i["scene"], i["ws"])] == [todo]
    with pytest.raises(board.BoardError):
        memory.delete(conn, i["scene"], m)


def test_recall_fuses_words_over_posts_and_memories(b):
    conn, i = b
    q = board.create_channel(conn, i["ws"], "Qdrant on core", i["james"])
    board.post(conn, q, i["james"], "where should vectors live?")
    before = board.post(conn, q, i["editor"], "core has 4 GB")
    answer = board.post(conn, q, i["scene"], "Qdrant runs beside Postgres")
    after = board.post(conn, q, i["james"], "good, ship it")
    board.post(conn, i["spark"], i["editor"], "the loft lights are blue")
    mine = memory.create(conn, i["scene"], i["ws"], "Qdrant on core: decided by James", "decision")
    theirs = memory.create(conn, i["editor"], i["ws"], "Qdrant is the editor's private note")
    found = memory.recall(conn, i["scene"], "qdrant", config=no_recency(), workspace_id=i["ws"])
    assert ("memory", mine) in keys(found) and ("post", answer) in keys(found) and ("memory", theirs) not in keys(found)
    hits = found.hits
    # a post comes with its channel and the posts around it there
    post = next(h for h in hits if h["id"] == answer and h["type"] == "post")
    assert post["channel"] == "Qdrant on core" and post["in_thread"] is None and post["author"] == "scene"
    assert f"[{answer}] @scene in “Qdrant on core” (channel {post['channel_id']}) · " in memory.render(found)
    assert [p["id"] for p in post["before"]] == [before] and [p["id"] for p in post["after"]] == [after]
    assert post["lanes"] == {"post_words": post["lanes"]["post_words"]}
    mem = next(h for h in hits if h["type"] == "memory")
    assert mem["refs"] == [] and mem["lanes"] == {"memory_words": 0} and post["memories"] == []
    # scope: memories alone, posts alone
    assert keys(memory.recall(conn, i["scene"], "qdrant", "mine", config=no_recency())) == [("memory", mine)]
    assert all(t == "post" for t, _ in keys(memory.recall(conn, i["scene"], "qdrant", "board", config=no_recency())))
    with pytest.raises(board.BoardError, match="scope is one of"):
        memory.recall(conn, i["scene"], "qdrant", "everything")
    # no words, mine: the newest memories
    newer = memory.create(conn, i["scene"], i["ws"], "something else", "todo")
    assert keys(memory.recall(conn, i["scene"], "", "mine", config=no_recency())) == [("memory", newer),
                                                                                      ("memory", mine)]
    # a lane weighted 0 is left out
    cfg = no_recency(weights=memory.weights("post_words=1"))
    assert all(h["type"] == "post" for h in memory.recall(conn, i["scene"], "qdrant", config=cfg).hits)
    # around=0: no posts around
    hit = memory.recall(conn, i["scene"], "beside postgres", "board", config=no_recency(around=0)).hits[0]
    assert hit["id"] == answer and hit["before"] == [] and hit["after"] == []


def test_filters_and_kinds(b):
    conn, i = b
    router = board.create_channel(conn, i["ws"], "Router", i["scene"])
    a = board.post(conn, router, i["scene"], "the router is off")
    s = board.post(conn, i["spark"], i["editor"], "the router lights")
    d = board.post(conn, router, i["james"], "Keep the router?")
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps({"decision": {"options": ["a", "b"]}}), d))
    fact = memory.create(conn, i["scene"], i["ws"], "the router used 1.9 GB", "fact")
    dec = memory.create(conn, i["scene"], i["ws"], "the router stays off", "decision")
    got = lambda q, **kw: set(keys(memory.recall(conn, i["scene"], q, config=no_recency(), **kw)))
    # has: is posts' alone; from: someone else is posts'; from: yourself keeps your memories. No in:#name: names
    # repeat (docs/dev/flatter-board.md)
    assert got("router from:@editor") == {("post", s)}
    assert ("memory", fact) in got("router from:@scene") and ("post", s) not in got("router from:@scene")
    # is:decision: decision posts and decision memories; another kind: those memories alone
    assert got("router is:decision") == {("post", d), ("memory", dec)}
    assert got("router is:fact") == {("memory", fact)}
    assert got("router", filters={"kind": "decision"}) == {("memory", dec)}
    # dates
    assert got("router before:2000-01-01") == set()
    assert got("router", filters={"after": "2000-01-01"}) >= {("post", a), ("memory", fact)}
    with pytest.raises(board.BoardError, match="YYYY-MM-DD"):
        memory.recall(conn, i["scene"], "router before:yesterday")


def test_recency_is_a_half_life(b):
    conn, i = b
    old = memory.create(conn, i["scene"], i["ws"], "deploys go through push.sh")
    new = memory.create(conn, i["scene"], i["ws"], "deploys pull an image built in Actions")
    now = db.now()
    conn.execute("UPDATE memories SET updated_at = ? WHERE id = ?", (now - 28 * DAY, new))
    conn.execute("UPDATE memories SET updated_at = ? WHERE id = ?", (now, old))
    # words alone rank them; recency lifts the one changed now
    flat = memory.recall(conn, i["scene"], "deploys", "mine", config=no_recency(), now=now)
    boosted = memory.recall(conn, i["scene"], "deploys", "mine", config=memory.Config(recency=1, half_life=14), now=now)
    assert keys(boosted)[0] == ("memory", old)
    first = {h["id"]: h["score"] for h in flat.hits}
    # 28 days at a 14-day half-life: 1 + 2^-2, against 1 + 2^0
    assert {h["id"]: h["score"] for h in boosted.hits} == {old: pytest.approx(first[old] * 2, rel=1e-4),
                                                     new: pytest.approx(first[new] * 1.25, rel=1e-4)}


def test_meaning_lanes_are_checked_again(b):
    conn, i = b
    words = board.post(conn, i["eng"], i["scene"], "the upload stalled on HTTP/2")
    meaning = board.post(conn, i["eng"], i["editor"], "pasted screenshots hung before sending")
    dm = board.open_dm(conn, i["ws"], [i["scene"], i["editor"]])
    private = board.post(conn, dm, i["scene"], "a private note about uploads")
    mine = memory.create(conn, i["scene"], i["ws"], "big pastes freeze the iPhone app")
    theirs = memory.create(conn, i["editor"], i["ws"], "the editor's own note")
    svc = FakeService(ranking=[private, meaning], hits=[("memory", theirs, 0.9), ("memory", mine, 0.8)])
    words_first = no_recency(weights=memory.weights("post_words=2,post_meaning=1,memory_words=1,memory_meaning=1"))
    found = memory.recall(conn, i["james"], "why did uploads hang", config=words_first, service=svc,
                          workspace_id=i["ws"])
    # the weights decide; what the member can't see is dropped, from either kind
    assert keys(found) == [("post", words), ("post", meaning)] and found.unanswered == []
    assert found.hits[1]["lanes"] == {"post_meaning": 0}
    flipped = memory.recall(conn, i["james"], "why did uploads hang", service=svc, workspace_id=i["ws"],
                            config=no_recency(weights=memory.weights("post_words=1,post_meaning=2")))
    assert keys(flipped) == [("post", meaning), ("post", words)]
    # memories are asked for by their owner, in the workspace
    assert {"kinds": ["memory"], "workspaces": [i["ws"]], "author": i["james"]} in svc.asked
    found = memory.recall(conn, i["scene"], "why did uploads hang", config=no_recency(), service=svc,
                          workspace_id=i["ws"])
    assert ("memory", mine) in keys(found) and ("memory", theirs) not in keys(found)
    assert f"[{private}] @scene in a DM (channel {dm}) · " in memory.render(found)
    assert next(h for h in found.hits if h["type"] == "memory")["lanes"] == {"memory_meaning": 0}
    # the service down: what words find, and it says so
    down = memory.recall(conn, i["james"], "upload", config=no_recency(), service=FakeService(fail=True),
                         workspace_id=i["ws"])
    assert keys(down) == [("post", words)] and down.unanswered == ["post_meaning", "note_meaning", "memory_meaning"]
    assert memory.render(down).startswith("(Search by meaning didn't answer, so this is by words alone: ")


def test_a_memory_lifts_the_posts_it_cites(b):
    conn, i = b
    hosting = board.create_channel(conn, i["ws"], "Hosting", i["james"])
    board.post(conn, hosting, i["james"], "where do the vectors go?")
    answer = board.post(conn, hosting, i["editor"], "Qdrant beside Postgres, capped at 512 MB")
    other = board.post(conn, hosting, i["editor"], "decided: the cx23 stays")
    dm = board.open_dm(conn, i["ws"], [i["james"], i["editor"]])
    hidden = board.post(conn, dm, i["editor"], "between us: the box is small")
    note = memory.create(conn, i["editor"], i["ws"], "decided: Qdrant on core", "decision", [answer, hidden])
    plain = memory.create(conn, i["scene"], i["ws"], "prefers short posts about Qdrant", "preference")
    # the note's rank goes to the posts it cites, which come back in its place
    found = memory.recall(conn, i["editor"], "decided qdrant", config=no_recency(), workspace_id=i["ws"])
    assert ("memory", note) not in keys(found) and ("post", answer) in keys(found)
    hit = next(h for h in found.hits if h["id"] == answer)
    assert hit["memories"] == [{"id": note, "kind": "decision", "text": "decided: Qdrant on core"}]
    assert hit["lanes"]["memory_words"] == 0
    assert f"  · cited by memory {note} · decision: decided: Qdrant on core" in memory.render(found)
    # cited and found by words too: one hit, both lanes
    assert keys(found).count(("post", answer)) == 1 and "post_words" in hit["lanes"]
    # a post the member can't see now isn't lifted: the editor sees the DM, so it is; once out of it, no
    conn.execute("DELETE FROM channel_members WHERE channel_id = ? AND member_id = ?", (dm, i["editor"]))
    found = memory.recall(conn, i["editor"], "decided qdrant", config=no_recency(), workspace_id=i["ws"])
    assert ("post", hidden) not in keys(found)
    # a memory without refs (a preference) is its own hit
    assert ("memory", plain) in keys(memory.recall(conn, i["scene"], "qdrant posts", config=no_recency()))
    # asked for memories (scope mine), every memory is itself, cites or not; with no words, the newest
    assert keys(memory.recall(conn, i["editor"], "decided qdrant", "mine", config=no_recency())) == [("memory", note)]
    assert keys(memory.recall(conn, i["editor"], "", "mine", config=no_recency())) == [("memory", note)]
    # a memory whose posts are all out of sight comes back itself
    lone = memory.create(conn, i["scene"], i["ws"], "the router plan", "note", [other])
    board.delete(conn, other, i["editor"])
    assert ("memory", lone) in keys(memory.recall(conn, i["scene"], "router plan", config=no_recency()))


def test_the_outbox_sends_memories_to_the_service(b):
    conn, i = b
    conn.execute("DELETE FROM search_outbox")
    m = memory.create(conn, i["scene"], i["ws"], "the bench sets the weights", "fact")
    svc = FakeService()
    assert search.drain(conn, svc) == 1
    at = memory.get(conn, i["scene"], m)["created_at"]
    assert svc.upserts == [{"id": m, "kind": "memory", "workspace_id": i["ws"], "author_id": i["scene"],
                            "created_at": at, "title": "fact", "text": "the bench sets the weights"}]
    memory.update(conn, i["scene"], m, text="the bench sets the weights tonight")
    memory.delete(conn, i["scene"], m)
    svc = FakeService()
    search.drain(conn, svc)
    assert svc.upserts == [] and svc.memory_deletes == [m]
    # an empty index (a new model): every memory is queued again with the posts and items
    keep = memory.create(conn, i["scene"], i["ws"], "kept")
    search.drain(conn, FakeService())
    assert search.rebuild(conn) >= 2
    svc = FakeService()
    while search.drain(conn, svc):
        pass
    assert [d["id"] for d in svc.upserts if d["kind"] == "memory"] == [keep] and svc.memory_deletes == [m]


def test_settings(monkeypatch):
    for name in ("RECALL_WEIGHTS", "RECALL_K", "RECALL_RECENCY", "RECALL_HALF_LIFE", "RECALL_DEPTH", "RECALL_AROUND"):
        monkeypatch.delenv("POINTMAN_" + name, raising=False)
        monkeypatch.delenv("MB_" + name, raising=False)
    assert memory.Config.from_env() == memory.Config()
    # MorpheusBench's, notes written online (morpheus, thread 7286 [10127], [10157]): posts 1 : 1, notes' lanes light
    assert memory.Config().weights == {"post_words": 1, "post_meaning": 1, "note_words": 0.25, "note_meaning": 0.5,
                                       "memory_words": 1, "memory_meaning": 1}
    assert memory.Config().note_weights == {"note_words": 2, "note_meaning": 3, "post_words": 2, "post_meaning": 2}
    assert (memory.Config().k, memory.Config().recency) == (10, 0)
    monkeypatch.setenv("MB_RECALL_WEIGHTS", "post_meaning=3, memory_words=0.5")
    monkeypatch.setenv("MB_RECALL_HALF_LIFE", "7")
    cfg = memory.Config.from_env()
    assert cfg.weights == {"post_words": 0, "post_meaning": 3, "note_words": 0, "note_meaning": 0,
                           "memory_words": 0.5, "memory_meaning": 0}
    assert cfg.half_life == 7
    monkeypatch.setenv("MB_RECALL_WEIGHTS", "meaning=2")
    with pytest.raises(SettingError, match="MB_RECALL_WEIGHTS='meaning=2': lane=weight"):
        memory.Config.from_env()
    monkeypatch.delenv("MB_RECALL_WEIGHTS")
    monkeypatch.setenv("POINTMAN_RECALL_K", "sixty")
    with pytest.raises(SettingError, match="POINTMAN_RECALL_K='sixty'"):
        memory.Config.from_env()
    monkeypatch.delenv("POINTMAN_RECALL_K")
    monkeypatch.setenv("MB_RECALL_HALF_LIFE", "0")
    with pytest.raises(SettingError, match="half-life"):
        memory.Config.from_env()


def test_mcp_tools(env):
    c, scene, editor = env["client"], env["scene"], env["editor"]
    post = a_post(c, scene, "We keep Qdrant on core for now")
    text, err = call(c, scene, "create_memory", text="Qdrant stays on core for now", kind="decision", posts=[post])
    assert not err and line(text, "kind") == "decision" and f"  - post: {post}\n" in text, text
    mid = line(text, "id")
    assert mid.startswith("memo_")
    # the memory cites the post: the post comes back, saying so
    text, err = call(c, scene, "recall_memories", query="qdrant core")
    assert not err, text
    hit = text.split("\n\n")[0]
    assert line(hit, "id") == post and line(hit, "author").startswith("@scene (") and \
        line(hit, "channel").startswith("“Memory” (ch_") and "thread:" not in hit, hit
    assert f"  memories:\n    - id: {mid}\n" in hit, hit
    text, _ = call(c, editor, "recall_memories", query="qdrant", scope="mine")
    assert text == "None."
    text, err = call(c, scene, "create_memory", text="x", kind="rumour")
    assert err and "'fact', 'decision', 'preference', 'todo' or 'note'" in text, text
    text, err = call(c, editor, "delete_memory", memory=mid)
    assert err and "no such memory" in text
    text, err = call(c, scene, "delete_memory", memory=mid)
    assert not err and text == "Done."
    assert mid not in call(c, scene, "recall_memories", query="qdrant core")[0]


def test_v1_routes(env):
    c, scene, editor = env["client"], env["scene"], env["editor"]
    ws = "/v1/workspaces/ws_1"
    post = a_post(c, scene, "Qdrant on core")
    r = c.post(f"{ws}/memories", headers=scene, json={"text": "Qdrant stays on core", "kind": "KIND_DECISION",
                                                      "posts": [{"id": post}]})
    assert r.status_code == 201, r.text
    m = r.json()["memory"]
    mid = m["id"]
    assert mid.startswith("memo_") and m["kind"] == "KIND_DECISION" and m["sources"][0]["post"] == {"id": post}
    source = m["sources"][0]["channel"]["id"]
    assert [x["name"] for x in r.json()["linked"]["channels"] if x["id"] == source] == ["Memory"]
    assert c.post(f"{ws}/memories", headers=scene, json={"text": "x", "kind": "rumour"}).status_code == 400
    # yours alone
    none = c.get(f"{ws}/memories", headers=editor).json()
    assert none.get("memories", []) == [] and "next" not in none.get("page", {})
    assert c.patch(f"{ws}/memories/{mid}", headers=editor, json={"kind": "KIND_FACT"}).status_code == 404
    assert c.delete(f"{ws}/memories/{mid}", headers=editor).status_code == 404
    # paged, newest first
    second = c.post(f"{ws}/memories", headers=scene, json={"text": "the bench sets the weights"}).json()["memory"]
    page = c.get(f"{ws}/memories?limit=1", headers=scene).json()
    assert [x["id"] for x in page["memories"]] == [second["id"]] and page["page"]["next"] == second["id"]
    after = c.get(f"{ws}/memories?after={page['page']['next']}", headers=scene).json()["memories"]
    assert [x["id"] for x in after] == [mid]
    assert [x["id"] for x in c.get(f"{ws}/memories?kind=KIND_DECISION", headers=scene).json()["memories"]] \
        == [mid]
    changed = c.patch(f"{ws}/memories/{mid}", headers=scene, json={"text": "Qdrant stays on core, for now"})
    assert changed.json()["memory"]["text"] == "Qdrant stays on core, for now"
    assert changed.json()["memory"]["kind"] == "KIND_DECISION"
    # recall: the memory cites the post, so the post comes back, lifted by it
    got = c.post(f"{ws}/memories:recall", headers=scene, json={"query": "qdrant core"}).json()
    hits = got["hits"]
    assert [[k for k in ("post", "memory") if k in h] for h in hits] == [["post"]]
    p = hits[0]["post"]
    assert p["id"] == post
    assert [x["name"] for x in got["linked"]["channels"] if x["id"] == p["channel"]["id"]] == ["Memory"]
    assert [a["handle"] for a in got["linked"]["members"] if a["id"] == p["author"]["id"]] == ["scene"]
    assert p["memories"] == [{"id": m["id"], "kind": "KIND_DECISION", "text": "Qdrant stays on core, for now"}]
    assert hits[0]["lanes"]["memory_words"] == 0
    # a memory without posts comes back itself
    hits = c.post(f"{ws}/memories:recall", headers=scene,
                  json={"query": "bench weights", "scope": "RECALL_SCOPE_MINE"}).json()["hits"]
    assert [h["memory"]["id"] for h in hits] == [second["id"]] and all("post" not in h for h in hits)
    assert c.post(f"{ws}/memories:recall", headers=scene, json={"query": "x", "scope": "both"}).status_code == 400
    r = c.delete(f"{ws}/memories/{mid}", headers=scene)
    assert r.status_code == 200 and r.json() == {}
    assert c.post(f"{ws}/memories:recall", headers=scene,
                  json={"query": "qdrant", "scope": "RECALL_SCOPE_MINE"}).json().get("hits", []) == []
