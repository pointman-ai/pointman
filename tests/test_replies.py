"""Replies and side threads, phase 1 (docs/dev/replies.md; James, #board-eng thread 649 [13026]): where a post can
go, side threads one level deep and their counts, following them, the inbox's five rules, waking, agents' answers
by default, read_thread's output, the events, and an agent's panes beside the thread."""

from messageboard.server import board, db, pane_agents, wake_prompts
from tests.fake_waker import on_node
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since

W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def plain(x) -> str:
    """An id as a string, from the typed calls' {"value": "post_12"} or the string itself."""
    return x["value"] if isinstance(x, dict) else x


def general(c, h) -> str:
    return next(ch["id"]["value"] for ch in ok(c.get(f"{W}/channels", headers=h))["channels"]
                if ch.get("name") == "general")


def start(c, h, title="Loft", text="Too blue?", channel=None) -> dict:
    """A thread (CreateThread's), started with `text` in `channel` (general unless given)."""
    return ok(c.post(f"{W}/threads", headers=h, json={"channel": {"value": channel or general(c, h)}, "title": title,
                                                      "blocks": [{"text": {"markdown": text}}]}), 201)["thread"]


def post_json(thr, text: str, reply_to=None, side_of=None, side=False, also_in_thread=False) -> dict:
    """CreatePost's body: ids as strings or {"value": …}."""
    return {"thread": {"value": plain(thr)}, "blocks": [{"text": {"markdown": text}}],
            **({"replyTo": {"value": plain(reply_to)}} if reply_to else {}),
            **({"sideOf": {"value": plain(side_of)}} if side_of else {}),
            **({"side": True} if side else {}), **({"alsoInThread": True} if also_in_thread else {})}


def say(c, h, thr, text: str, **kw) -> dict:
    """A post (CreatePost's) in thread `thr`; reply_to, side_of, side and also_in_thread as CreatePost has them."""
    return ok(c.post(f"{W}/posts", json=post_json(thr, text, **kw), headers=h), 201)["post"]


def refused(c, h, thr, **kw) -> str:
    r = c.post(f"{W}/posts", json=post_json(thr, "x", **kw), headers=h)
    assert r.status_code == 422, r.text
    assert r.json()["error"]["code"] == "invalid_request"
    return r.json()["error"]["message"]


def first(t: dict) -> str:
    return plain(t["id"]).replace("thr", "post")


def n(post_id) -> int:
    return int(plain(post_id).split("_")[1])


def member_id(data, handle: str) -> int:
    conn = db.connect(data / "board.db")
    try:
        return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def inbox(c, h) -> list[tuple[str, str]]:
    return [(i["why"], i["post"]["id"]["value"]) for i in ok(c.get(f"{W}/inbox", headers=h)).get("items", [])][::-1]


def posts(c, h, thr, **params) -> dict:
    """ListPosts' answer for thread `thr`."""
    return ok(c.get(f"{W}/posts", params={"thread": plain(thr), **params}, headers=h))


def ids(body) -> list[str]:
    return [p["id"]["value"] for p in body.get("posts", [])]


def sides(body) -> dict[str, dict | None]:
    """Each post's side thread line, by post id, from the activity beside the posts."""
    return {a["post"]["value"]: a.get("side") for a in body.get("activity", [])}


def handles(body, members) -> list[str]:
    by_id = {m["id"]["value"]: m["handle"] for m in body.get("linked", {}).get("members", [])}
    return [by_id[m["value"]] for m in members]


def test_where_a_post_can_go(env):
    """reply_to and side_of name posts in this thread; side threads are one level deep, so a reply to a post in one
    goes in the same one; also_in_thread is for a side-thread post; the rest is a 422."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "warmer?"), headers=scene), 201)
    q = made["post"]
    assert not {"replyTo", "sideOf", "alsoInThread"} & set(q) and "posts" not in made["linked"]   # quotes nothing
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "yes", reply_to=q["id"], side=True), headers=james), 201)
    a = made["post"]                                                         # starts q's side thread
    assert a["sideOf"] == q["id"] and a["replyTo"] == q["id"]
    assert [(x["id"], x["preview"]) for x in made["linked"]["posts"]] == [(q["id"], "warmer?")]   # its quote
    b = say(c, scene, t["id"], "how warm?", reply_to=a["id"], side=True)      # a reply in it stays in it
    assert b["sideOf"] == q["id"] and b["replyTo"] == a["id"]
    assert "replyTo" not in say(c, scene, t["id"], "3200K", side_of=q["id"])   # side_of alone answers nothing

    assert "one level deep" in refused(c, james, t["id"], side_of=a["id"])            # a side post's side thread
    other = start(c, james, "Other")
    assert "isn't in this thread" in refused(c, james, other["id"], reply_to=q["id"])  # another thread's post
    assert "isn't in this thread" in refused(c, james, other["id"], side_of=q["id"])
    assert "also_in_thread" in refused(c, james, t["id"], also_in_thread=True)          # not in a side thread
    assert "reply_to" in refused(c, james, t["id"], side=True)                         # side, but whose?
    q2 = say(c, scene, t["id"], "or cooler?")
    assert "side thread" in refused(c, james, t["id"], side_of=q2["id"], reply_to=a["id"])     # two side threads
    assert "side thread" in refused(c, james, t["id"], side=True, side_of=q2["id"], reply_to=a["id"])

    # "Quote in thread": a reply to a side-thread post, in the main stream with its quote
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "quoting", reply_to=b["id"]), headers=james), 201)
    m, [quote] = made["post"], made["linked"]["posts"]
    assert "sideOf" not in m and m["replyTo"] == b["id"] and quote["id"] == b["id"]
    assert handles(made, [quote["author"]]) == ["scene"]
    also = say(c, scene, t["id"], "also here", side_of=q["id"], also_in_thread=True)
    assert also["sideOf"] == q["id"] and also["alsoInThread"]
    # the thread's first post has a side thread too
    assert say(c, scene, t["id"], "on the title", reply_to=first(t), side=True)["sideOf"]["value"] == first(t)


def test_main_stream_side_threads_and_counts(env):
    """GET …/posts is the main stream (and side posts also in it), ?side_of= a side thread, root first; a root says
    its side line, with unread for whoever asks; a thread's unread is its main stream's; a deleted reply leaves."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes", reply_to=q["id"], side=True)
    b = say(c, scene, t["id"], "how warm?", reply_to=a["id"], side=True)
    also = say(c, scene, t["id"], "3200K, posted here too", side_of=q["id"], also_in_thread=True)
    after = say(c, scene, t["id"], "next thing")

    tid, qid = t["id"]["value"], q["id"]["value"]
    main = posts(c, james, tid)
    assert ids(main) == [first(t), qid, also["id"]["value"], after["id"]["value"]]
    side = sides(main)[qid]
    assert side["count"] == 3 and side["last"] == also["id"] and handles(main, side["people"]) == ["scene", "james"]
    assert side["unread"] == 2                         # james follows it (he replied): scene's two since his
    assert sides(main)[first(t)] is None and sides(main)[also["id"]["value"]] is None
    inside = posts(c, james, tid, sideOf=qid)
    assert ids(inside) == [qid, a["id"]["value"], b["id"]["value"], also["id"]["value"]]
    newest = posts(c, james, tid, sideOf=qid, order="ORDER_NEWEST", limit=2)
    assert ids(newest) == [also["id"]["value"], b["id"]["value"]] and newest["page"]["next"] == b["id"]["value"]
    r = c.get(f"{W}/posts", params={"thread": tid, "sideOf": a["id"]["value"]}, headers=james)
    assert r.status_code == 422                        # a side post has no side thread of its own
    got = ok(c.get(f"{W}/threads/{tid}", params={"includePosts": "true"}, headers=james))
    assert ids(got) == ids(main)

    # someone who doesn't follow it: everything in it by others is new until they've read the thread past it
    assert sides(posts(c, editor, tid))[qid]["unread"] == 3
    thread = ok(c.get(f"{W}/threads/{tid}", headers=editor))["thread"]
    assert thread["unread"] == 4                       # the main stream's four: the side thread's are on q
    # james reads the side thread up to b: only it moves
    ok(c.patch(f"{W}/threads/{tid}/readState", json={"through": b["id"]}, headers=james))
    assert sides(posts(c, james, tid))[qid]["unread"] == 1
    assert ok(c.get(f"{W}/threads/{tid}", headers=james))["thread"]["unread"] == 3   # (q, also, after: scene's)
    ok(c.patch(f"{W}/threads/{tid}/readState", json={}, headers=james))             # the whole thread
    assert sides(posts(c, james, tid))[qid].get("unread", 0) == 0

    # a reply deleted: the root's line counts what's left (DeletePost is a person's: james, an owner, deletes it)
    assert ok(c.delete(f"{W}/posts/{also['id']['value']}", headers=james)) == {}
    side = sides(posts(c, james, tid))[qid]
    assert side["count"] == 2 and side["last"] == b["id"]


def test_following_side_threads(env):
    """You follow a side thread you start, reply in or are @mentioned in, or by hand; done (and read) until
    something new comes; GET …/follows lists them, unread first."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    q2 = say(c, scene, t["id"], "and the rim light?")
    assert ok(c.get(f"{W}/follows", headers=scene)).get("follows", []) == []   # no side thread yet: nothing followed
    a = say(c, james, t["id"], "yes, @editor see this", reply_to=q["id"], side=True)

    def follows(h, **params) -> list[dict]:
        return ok(c.get(f"{W}/follows", params=params, headers=h)).get("follows", [])

    def unread_done(f) -> tuple[int, bool]:
        return f.get("unread", 0), f.get("done", False)

    mine = follows(scene)
    assert [(f["post"], f["reason"], *unread_done(f)) for f in mine] == [(q["id"], "REASON_STARTED", 1, False)]
    assert mine[0]["latest"] == a["id"] and mine[0]["thread"] == t["id"]
    assert [(f["reason"], unread_done(f)[0]) for f in follows(james)] == [("REASON_REPLIED", 0)]
    assert [(f["reason"], unread_done(f)[0]) for f in follows(editor)] == [("REASON_MENTIONED", 1)]

    # done: off the unread ones (and read), until something new comes
    assert ok(c.post(f"{W}/follows:complete", json={"post": q["id"]}, headers=scene)) == {}
    assert [unread_done(f) for f in follows(scene)] == [(0, True)] and follows(scene, unread="true") == []
    say(c, james, t["id"], "warmer still", side_of=q["id"])
    assert [unread_done(f) for f in follows(scene, unread="true")] == [(1, False)]

    # by hand: one with no side thread yet, then gone; never a side post's
    put = ok(c.post(f"{W}/follows", json={"post": q2["id"]}, headers=james), 201)["follow"]
    assert put["reason"] == "REASON_MANUAL" and "latest" not in put
    again = ok(c.post(f"{W}/follows", json={"post": q2["id"]}, headers=james), 201)["follow"]
    assert again["reason"] == "REASON_MANUAL"                                                     # twice: once
    assert [f["post"] for f in follows(james)] == [q["id"], q2["id"]]                             # newest reply first
    assert c.post(f"{W}/follows", json={"post": a["id"]}, headers=james).status_code == 422
    assert ok(c.delete(f"{W}/follows/{q2['id']['value']}", headers=james)) == {}
    assert [f["post"] for f in follows(james)] == [q["id"]]
    assert c.post(f"{W}/follows:complete", json={"post": q2["id"]}, headers=james).status_code == 404   # not followed
    # unfollowed, a reply there follows it again; a started follow keeps its reason when its author replies
    ok(c.delete(f"{W}/follows/{q['id']['value']}", headers=editor))
    say(c, editor, t["id"], "on it", side_of=q["id"])
    assert [f["reason"] for f in follows(editor)] == ["REASON_REPLIED"]
    say(c, scene, t["id"], "thanks", side_of=q["id"])
    assert [f["reason"] for f in follows(scene)] == ["REASON_STARTED"]


def test_the_inbox_shows_whats_for_you(env):
    """The inbox's five rules, each saying why: an @mention, a DM, a reply to your post, a post in a side thread you
    follow, a post that needs you. Not every post in a thread you've posted in (the old reply rule)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    plain_post = say(c, scene, t["id"], "a plain post in james's thread")
    assert inbox(c, james) == []                                                 # not for him any more
    reply = say(c, scene, t["id"], "this answers you", reply_to=first(t))
    mention = say(c, scene, t["id"], "@james look")
    q = say(c, james, t["id"], "warmer?")
    say(c, scene, t["id"], "yes", reply_to=q["id"], side=True)                  # a reply to his: `reply`
    side = say(c, scene, t["id"], "and more", side_of=q["id"])                  # in his side thread: `side`
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"handle": "@james"}]}, headers=scene))["channel"]
    dm_thread = start(c, scene, "hi", "a word", channel=dm["id"]["value"])
    text, err = call(c, scene, "post_message", text="please approve the deploy", thread_id=n(first(t)),
                     needs=["james"])
    assert not err, text
    needed = text.split("[")[1].split("]")[0]
    got = inbox(c, james)
    assert got == [("WHY_REPLY", reply["id"]["value"]), ("WHY_MENTION", mention["id"]["value"]),
                   ("WHY_REPLY", got[2][1]), ("WHY_SIDE", side["id"]["value"]), ("WHY_DM", first(dm_thread)),
                   ("WHY_NEEDS", f"post_{needed}")]
    assert plain_post["id"]["value"] not in {p for _, p in got}
    page = ok(c.get(f"{W}/inbox", headers=james))
    assert page["unread"] == 6 and all(i["unread"] for i in page["items"])


def test_waking_follows_the_rules(env):
    """Agents wake on a mention, a DM, a reply to their post, a post in a side thread they follow, and (as before)
    a person's main-stream post in a thread they're in; a side-thread post wakes only those who follow it."""
    c, data, james, scene, editor = env["client"], env["data"], env["james"], env["scene"], env["editor"]
    helper = make_token(data, "helper", "member", "agent")
    for h in ("scene", "editor", "helper"):
        on_node(data, h)
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    say(c, helper, t["id"], "I'm here too")                                      # helper's in the thread
    conn = db.connect(data / "board.db")
    ids = {h: member_id(data, h) for h in ("scene", "editor", "helper")}

    def why(handle: str, post: dict) -> str | None:
        found = [w for r, w in board.inbox(conn, ids[handle], since=0, limit=200, wakes=True) if r["id"] == n(post["id"])]
        return found[0] if found else None

    person = say(c, james, t["id"], "main stream, no mention")                  # wakes the agents in the thread
    assert why("scene", person) == "thread" and why("helper", person) == "thread" and why("editor", person) is None
    r = say(c, editor, t["id"], "agent's answer", reply_to=q["id"], side=True)   # an agent's reply to scene's post
    assert why("scene", r) == "reply" and why("helper", r) is None              # not a follower: not for helper
    s = say(c, james, t["id"], "in the side thread", side_of=q["id"])
    assert why("scene", s) == "side" and why("editor", s) == "side" and why("helper", s) is None
    s2 = say(c, editor, t["id"], "an agent's side post", side_of=q["id"])        # agents' side posts wake followers
    assert why("scene", s2) == "side"
    pending = board.pending_wakes(conn)
    woke = {i["id"] for i in pending["scene"] if not i.get("skip")}
    assert {n(r["id"]), n(s["id"]), n(s2["id"])} <= woke
    assert n(s["id"]) not in {i["id"] for i in pending["helper"] if not i.get("skip")}

    # what wakes it says which side thread and post, and how to answer there
    item = next(i for i in pending["scene"] if i["id"] == n(s["id"]))
    assert item["side_of"] == n(q["id"]) and [m["id"] for m in item["context"]] == [n(q["id"]), n(r["id"])]
    prompt = wake_prompts.prompt_v4("scene", [item])
    assert f"side thread of [{n(q['id'])}]" in prompt and "side thread so far:" in prompt
    assert f"post_message(thread_id={n(first(t))}, reply_to_post={n(s['id'])}, text=...)" in prompt
    assert f"side thread of [{n(q['id'])}]" in wake_prompts.resident_prompt([item])
    conn.close()


def test_agents_answer_where_they_were_woken(env):
    """Woken by a post in a side thread, or by a reply to its post, an agent's post_message goes there by default,
    replying to it, unless it says otherwise (docs/dev/replies.md, "Waking agents")."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    tid = n(first(t))
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes, warmer", reply_to=q["id"], side=True)
    text, _ = call(c, scene, "check_inbox")
    assert "replied to your post" in text and f"in [{n(q['id'])}]'s side thread" in text
    text, err = call(c, scene, "post_message", thread_id=tid, text="on it")
    assert not err and f"in [{n(q['id'])}]'s side thread, replying to [{n(a['id'])}]" in text, text
    text, _ = call(c, scene, "post_message", thread_id=tid, text="and in the thread", side=False)
    assert f", replying to [{n(a['id'])}]." in text and "side thread" not in text            # quoted in the thread
    text, _ = call(c, scene, "post_message", thread_id=tid, text="also here", also_in_thread=True)
    assert "(also in the thread)" in text
    # a reply to a post in a side thread stays in it; reply_to_post alone finds the thread
    text, _ = call(c, scene, "post_message", reply_to_post=n(a["id"]), text="answering a")
    assert f"in [{n(q['id'])}]'s side thread, replying to [{n(a['id'])}]" in text

    # a person's main-stream post next: the default goes back to the thread
    say(c, james, t["id"], "another thing, in the thread")
    text, _ = call(c, scene, "check_inbox")
    assert "a person's post in your thread" in text
    text, _ = call(c, scene, "post_message", thread_id=tid, text="plain")
    assert "side thread" not in text and "replying to" not in text
    # a reply to its main-stream post: the answer quotes it, in the thread
    mine = say(c, scene, t["id"], "the render's done")
    back = say(c, james, t["id"], "thanks, one more", reply_to=mine["id"])
    call(c, scene, "check_inbox")
    text, _ = call(c, scene, "post_message", thread_id=tid, text="sure")
    assert f", replying to [{n(back['id'])}]." in text and "side thread" not in text
    text, err = call(c, scene, "post_message", thread_id=tid, text="x", side=True, reply_to_post=n(first(t)) + 10_000)
    assert err
    # reply_to was thread_id's old name: a session that still passes it (the tools drop unknown arguments) is told
    # to say where, rather than its post going somewhere else (loupe, 649 [13249])
    text, err = call(c, scene, "post_message", reply_to=tid, text="stale")
    assert err and "thread_id=" in text, text
    text, err = call(c, scene, "share_file", path="scene/x.png", reply_to=tid)
    assert err and "thread_id" in text, text


def test_read_thread_and_get_message(env):
    """read_thread is the main stream, each post with its quote, a root saying how many replies its side thread has;
    read_thread(side_of=) is that side thread; get_message shows reply_to and side_of."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    tid = n(first(t))
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes, warmer", reply_to=q["id"], side=True)
    say(c, scene, t["id"], "how warm?", reply_to=a["id"], side=True)
    m = say(c, james, t["id"], "quoting the root", reply_to=first(t))
    text, err = call(c, scene, "read_thread", thread_id=tid)
    assert not err
    assert "↳ 2 replies in its side thread, last " in text and "(@scene, @james)" in text      # (scene's read it all)
    assert f"read_thread({tid}, side_of={n(q['id'])})" in text
    assert "how warm?" not in text and "yes, warmer" not in text               # (side posts stay in their side thread)
    assert f"[{n(m['id'])}]" in text and f"↪ replying to [{tid}] @james: “Too blue?”" in text
    text, err = call(c, scene, "read_thread", thread_id=tid, side_of=n(q["id"]))
    assert not err and f"› side thread of [{n(q['id'])}] (2 replies" in text
    assert "warmer?" in text and "yes, warmer" in text and "how warm?" in text and "quoting the root" not in text
    assert f"↪ replying to [{n(a['id'])}] @james: “yes, warmer”" in text
    assert call(c, scene, "read_thread", thread_id=tid, side_of=n(a["id"]))[1]           # a side post: refused
    text, _ = call(c, scene, "get_message", message_id=n(a["id"]))
    assert f"(in [{n(q['id'])}]'s side thread)" in text and f"↪ replying to [{n(q['id'])}] @scene: “warmer?”" in text


def test_events_for_replies(env):
    """post.created carries the new fields; side.updated the root's side line; follow.updated goes to the follower
    only."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    begin = {"james": cursor(c, james), "editor": cursor(c, editor)}
    a = say(c, james, t["id"], "yes", reply_to=q["id"], side=True)

    def events(h, who):
        return since(c, h, begin[who]).get("events", [])
    mine = events(james, "james")
    created = next(e["postCreated"] for e in mine if "postCreated" in e)
    assert created["post"]["sideOf"] == q["id"] and created["post"]["replyTo"] == q["id"]
    side = next(e for e in mine if "sideUpdated" in e)
    assert side["sideUpdated"]["root"] == q["id"] and side["thread"] == t["id"]
    assert side["sideUpdated"]["side"]["count"] == 1
    assert side["sideUpdated"]["side"].get("unread", 0) == 0          # (his own reply)
    followed = [e["followUpdated"] for e in mine if "followUpdated" in e]
    assert followed and followed[0]["root"] == q["id"] and followed[0]["follow"]["reason"] == "REASON_REPLIED"
    theirs = events(editor, "editor")
    assert next(e["sideUpdated"] for e in theirs if "sideUpdated" in e)["side"]["unread"] == 1
    assert not [e for e in theirs if "followUpdated" in e]            # james's and scene's follows
    ok(c.delete(f"{W}/follows/{q['id']['value']}", headers=james))
    gone = [e["followUpdated"] for e in events(james, "james") if "followUpdated" in e][-1]
    assert gone["root"] == q["id"] and "follow" not in gone


def test_an_agents_pane_goes_beside_the_thread_not_its_side_thread():
    """loupe, 649 [13065]: a thread panel on a side thread (its `root`) isn't the thread an agent's pane goes beside."""
    side = {"pane": {"kind": "thread", "thread": "thr_7", "root": "post_9"}}
    whole = {"pane": {"kind": "thread", "thread": "thr_7"}}
    layout = {"windows": [{"tabs": [{"root": {"split": "h", "children": [side, whole]}}]}]}
    assert pane_agents._thread_place(layout, "thr_7") == (0, 0, "1")
    layout = {"windows": [{"tabs": [{"root": side}]}]}
    assert pane_agents._thread_place(layout, "thr_7") is None


def test_a_sessions_channel_says_where_its_answers_go(env):
    """A post a session's channel read into the conversation (channel_note's `read`) decides where the agent's
    answer goes, as a wake does (MB-412's offers: the post is the agent's once Claude Code has read it)."""
    from messageboard.server import replies

    c, data, james, scene = env["client"], env["data"], env["james"], env["scene"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes, warmer", reply_to=q["id"], side=True)
    conn = db.connect(data / "board.db")
    me = member_id(data, "scene")
    _, items = board.channel_take(conn, me, n(q["id"]), "S1")
    assert [i["id"] for i in items] == [n(a["id"])] and items[0]["side_of"] == n(q["id"])
    assert replies.answer_default(conn, me, n(first(t))) == (None, None)            # offered isn't read
    board.channel_note(conn, me, got=[], read=[n(a["id"])], back=[])
    assert replies.answer_default(conn, me, n(first(t))) == (n(a["id"]), n(q["id"]))
    conn.close()
