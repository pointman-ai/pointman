"""Replies and threads (docs/dev/replies.md, docs/dev/flatter-board.md; James, #board-eng thread 649 [13026]): where a
post can go, a post's thread one level deep and its counts, following threads, the inbox's rules, waking, where
agents' answers go, get_thread's and list_posts' output, the events, and an agent's panes beside the channel."""

from messageboard.server import board, db, pane_agents, wake_prompts
from tests.fake_waker import on_node
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since
from tests.test_typed_mcp import line

W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def plain(x) -> str:
    """An id as a string, from the typed calls' {"id": "post_12"} or the string itself."""
    return x["id"] if isinstance(x, dict) else x


def general(c, h) -> str:
    """#general, the channel a new board starts with (in Browse until you're in it, then in your list): its id."""
    browsed = ok(c.post(f"{W}/channels:browse", headers=h, json={"query": "general"}))
    mine = ok(c.get(f"{W}/channels", headers=h))
    return next(ch["id"] for ch in browsed.get("channels", []) + mine.get("channels", [])
                if ch.get("name") == "general")


def start(c, h, name="Loft", text="Too blue?") -> dict:
    """A channel (CreateChannel's) named `name`, its first post `text`."""
    return ok(c.post(f"{W}/channels", headers=h, json={"name": name, "blocks": [{"text": {"markdown": text}}]}),
              201)["channel"]


def post_json(ch, text: str, reply_to=None, in_thread=None, also_in_channel=False) -> dict:
    """CreatePost's body: in channel `ch`, or (in_thread) in that post's thread; ids as strings or {"id": …}."""
    where = {"inThread": {"id": plain(in_thread)}} if in_thread else {"channel": {"id": plain(ch)}}
    return {**where, "blocks": [{"text": {"markdown": text}}],
            **({"replyTo": {"id": plain(reply_to)}} if reply_to else {}),
            **({"alsoInChannel": True} if also_in_channel else {})}


def say(c, h, ch, text: str, **kw) -> dict:
    """A post (CreatePost's) in channel `ch`; reply_to, in_thread and also_in_channel as CreatePost has them."""
    return ok(c.post(f"{W}/posts", json=post_json(ch, text, **kw), headers=h), 201)["post"]


def refused(c, h, ch, **kw) -> str:
    r = c.post(f"{W}/posts", json=post_json(ch, "x", **kw), headers=h)
    assert r.status_code == 422, r.text
    assert r.json()["error"]["code"] == "invalid_request"
    return r.json()["error"]["message"]


def first(ch: dict) -> str:
    """A channel's first post, from CreateChannel's answer (start's): its newest then."""
    return ch["lastPost"]["id"]


def n(post_id) -> int:
    return int(plain(post_id).split("_")[1])


def member_id(data, handle: str) -> int:
    conn = db.connect(data / "board.db")
    try:
        return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def inbox(c, h) -> list[tuple[str, str]]:
    return [(i["why"], i["post"]["id"]) for i in ok(c.get(f"{W}/inbox", headers=h)).get("items", [])][::-1]


def posts(c, h, ch=None, *, in_thread=None, **params) -> dict:
    """ListPosts' answer for channel `ch`, or (in_thread) a post's thread."""
    where = {"in_thread": plain(in_thread)} if in_thread else {"channel": plain(ch)}
    return ok(c.get(f"{W}/posts", params={**where, **params}, headers=h))


def ids(body) -> list[str]:
    return [p["id"] for p in body.get("posts", [])]


def threads(body) -> dict[str, dict | None]:
    """Each post's thread line, by post id, from the activity beside the posts."""
    return {a["post"]["id"]: a.get("thread") for a in body.get("activity", [])}


def handles(body, members) -> list[str]:
    by_id = {m["id"]: m["handle"] for m in body.get("linked", {}).get("members", [])}
    return [by_id[m["id"]] for m in members]


def test_where_a_post_can_go(env):
    """in_thread names a post whose thread the reply goes in (a reply's id: the thread it's in), so threads are one
    level deep; reply_to names a post in that thread, or in the channel itself for a post there; also_in_channel is
    for a reply in a thread; the rest is a 422."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "warmer?"), headers=scene), 201)
    q = made["post"]
    assert q["channel"] == {"id": t["id"]}
    assert not {"replyTo", "inThread", "alsoInChannel"} & set(q) and "posts" not in made["linked"]   # quotes nothing
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "yes", reply_to=q["id"], in_thread=q["id"]),
                     headers=james), 201)
    a = made["post"]                                                         # starts q's thread
    assert a["inThread"] == {"id": q["id"]} and a["replyTo"] == {"id": q["id"]} and a["channel"] == {"id": t["id"]}
    assert [(x["id"], x["preview"]) for x in made["linked"]["posts"]] == [(q["id"], "warmer?")]   # its quote
    b = say(c, scene, t["id"], "how warm?", reply_to=a["id"], in_thread=a["id"])   # a reply's id: its thread
    assert b["inThread"] == {"id": q["id"]} and b["replyTo"] == {"id": a["id"]}
    assert "replyTo" not in say(c, scene, t["id"], "3200K", in_thread=q["id"])     # in_thread alone answers nothing

    other = start(c, james, "Other")
    assert "isn't in this channel" in refused(c, james, other["id"], reply_to=q["id"])  # another channel's post
    assert "also_in_channel" in refused(c, james, t["id"], also_in_channel=True)        # not in a thread
    q2 = say(c, scene, t["id"], "or cooler?")
    assert "thread" in refused(c, james, t["id"], in_thread=q2["id"], reply_to=a["id"])  # two threads
    # a reply answers a post in its own thread: a post in the channel can't answer one in a thread
    assert "the channel itself" in refused(c, james, t["id"], reply_to=b["id"])

    # a post in the channel answering another there, with its quote
    made = ok(c.post(f"{W}/posts", json=post_json(t["id"], "quoting", reply_to=q2["id"]), headers=james), 201)
    m, [quote] = made["post"], made["linked"]["posts"]
    assert "inThread" not in m and m["replyTo"] == {"id": q2["id"]} and quote["id"] == q2["id"]
    assert handles(made, [quote["author"]]) == ["scene"]
    also = say(c, scene, t["id"], "also here", in_thread=q["id"], also_in_channel=True)
    assert also["inThread"] == {"id": q["id"]} and also["alsoInChannel"]
    # the channel's first post has a thread too
    assert say(c, scene, t["id"], "on the first post", in_thread=first(t))["inThread"]["id"] == first(t)


def test_a_channel_its_threads_and_counts(env):
    """GET …/posts?channel= is the channel (and replies also shown there), ?in_thread= a post's thread, its first
    post first; a post says its thread's line, with unread for whoever asks; a deleted reply leaves the count."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes", reply_to=q["id"], in_thread=q["id"])
    b = say(c, scene, t["id"], "how warm?", reply_to=a["id"], in_thread=q["id"])
    also = say(c, scene, t["id"], "3200K, posted here too", in_thread=q["id"], also_in_channel=True)
    after = say(c, scene, t["id"], "next thing")

    ch, qid = t["id"], q["id"]
    main = posts(c, james, ch)
    assert ids(main) == [first(t), qid, also["id"], after["id"]]
    line_ = threads(main)[qid]
    assert line_["replies"] == 3 and line_["lastReply"] == {"id": also["id"]}
    assert handles(main, line_["people"]) == ["scene", "james"]
    assert line_["unread"] == 2 and line_["following"] is True     # james follows it (he replied): scene's two since
    assert threads(main)[first(t)] is None and threads(main)[also["id"]] is None
    inside = posts(c, james, in_thread=qid)
    assert ids(inside) == [qid, a["id"], b["id"], also["id"]]
    newest = posts(c, james, in_thread=qid, order="ORDER_NEWEST", limit=2)
    assert ids(newest) == [also["id"], b["id"]] and newest["page"]["next"] == b["id"]
    assert ids(posts(c, james, in_thread=a["id"])) == ids(inside)     # a reply's id: the thread it's in
    thread = ok(c.get(f"{W}/threads/{qid}", headers=james))["thread"]
    assert thread["post"] == {"id": qid} and thread["channel"] == {"id": ch} and thread["replies"] == 3
    assert ok(c.get(f"{W}/threads/{b['id']}", headers=james))["thread"]["post"] == {"id": qid}

    # someone who doesn't follow it: everything in it by others is new until they've read the thread past it
    assert threads(posts(c, editor, ch))[qid]["unread"] == 3
    assert not ok(c.get(f"{W}/threads/{qid}", headers=editor))["thread"].get("following")
    # james's channel: scene's three there (q, also, after); his thread read up to b: only the thread moves
    assert ok(c.get(f"{W}/channels/{ch}", headers=james))["channel"]["unread"] == 3
    ok(c.patch(f"{W}/threads/{qid}/readState", json={"through": {"id": b["id"]}}, headers=james))
    assert threads(posts(c, james, ch))[qid]["unread"] == 1
    assert ok(c.get(f"{W}/channels/{ch}", headers=james))["channel"]["unread"] == 3
    ok(c.patch(f"{W}/threads/{qid}/readState", json={}, headers=james))             # the whole thread
    assert threads(posts(c, james, ch))[qid].get("unread", 0) == 0
    ok(c.patch(f"{W}/channels/{ch}/readState", json={"read_through": {"id": after["id"]}}, headers=james))
    assert ok(c.get(f"{W}/channels/{ch}", headers=james))["channel"].get("unread", 0) == 0

    # a reply deleted: the first post's line counts what's left (DeletePost is a person's: james, an owner)
    assert ok(c.delete(f"{W}/posts/{also['id']}", headers=james)) == {}
    line_ = threads(posts(c, james, ch))[qid]
    assert line_["replies"] == 2 and line_["lastReply"] == {"id": b["id"]}


def test_following_threads(env):
    """You follow a thread you start, reply in or are @mentioned in, or by hand; done (and read) until something new
    comes; GET …/follows lists them, the newest reply first."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    q2 = say(c, scene, t["id"], "and the rim light?")
    assert ok(c.get(f"{W}/follows", headers=scene)).get("follows", []) == []   # no thread yet: nothing followed
    a = say(c, james, t["id"], "yes, @editor see this", reply_to=q["id"], in_thread=q["id"])

    def follows(h, **params) -> list[dict]:
        return ok(c.get(f"{W}/follows", params=params, headers=h)).get("follows", [])

    def unread_done(f) -> tuple[int, bool]:
        return f.get("unread", 0), f.get("done", False)

    mine = follows(scene)
    assert [(f["post"]["id"], f["reason"], *unread_done(f)) for f in mine] == [(q["id"], "REASON_STARTED", 1, False)]
    assert mine[0]["latest"] == {"id": a["id"]} and mine[0]["channel"] == {"id": t["id"]}
    assert [(f["reason"], unread_done(f)[0]) for f in follows(james)] == [("REASON_REPLIED", 0)]
    assert [(f["reason"], unread_done(f)[0]) for f in follows(editor)] == [("REASON_MENTIONED", 1)]

    # done: off the unread ones (and read), until something new comes
    assert ok(c.post(f"{W}/follows:complete", json={"post": {"id": q["id"]}}, headers=scene)) == {}
    assert [unread_done(f) for f in follows(scene)] == [(0, True)] and follows(scene, unread="true") == []
    say(c, james, t["id"], "warmer still", in_thread=q["id"])
    assert [unread_done(f) for f in follows(scene, unread="true")] == [(1, False)]

    # by hand: one with no thread yet, then gone; a reply's id follows the thread it's in
    put = ok(c.post(f"{W}/follows", json={"post": {"id": q2["id"]}}, headers=james), 201)["follow"]
    assert put["reason"] == "REASON_MANUAL" and "latest" not in put
    again = ok(c.post(f"{W}/follows", json={"post": {"id": q2["id"]}}, headers=james), 201)["follow"]
    assert again["reason"] == "REASON_MANUAL"                                                     # twice: once
    assert [f["post"]["id"] for f in follows(james)] == [q["id"], q2["id"]]                       # newest reply first
    by_reply = ok(c.post(f"{W}/follows", json={"post": {"id": a["id"]}}, headers=james), 201)["follow"]
    assert by_reply["post"]["id"] == q["id"] and by_reply["reason"] == "REASON_REPLIED"       # (its first reason)
    assert ok(c.delete(f"{W}/follows/{q2['id']}", headers=james)) == {}
    assert [f["post"]["id"] for f in follows(james)] == [q["id"]]
    assert c.post(f"{W}/follows:complete", json={"post": {"id": q2["id"]}}, headers=james).status_code == 404   # not followed
    # unfollowed, a reply there follows it again; a started follow keeps its reason when its author replies
    ok(c.delete(f"{W}/follows/{q['id']}", headers=editor))
    say(c, editor, t["id"], "on it", in_thread=q["id"])
    assert [f["reason"] for f in follows(editor)] == ["REASON_REPLIED"]
    say(c, scene, t["id"], "thanks", in_thread=q["id"])
    assert [f["reason"] for f in follows(scene)] == ["REASON_STARTED"]


def test_the_inbox_shows_whats_for_you(env):
    """The inbox's rules, each saying why: an @mention, a DM, a reply to your post, a reply in a thread you follow,
    a post that needs you. Not every post in a channel you've posted in."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    plain_post = say(c, scene, t["id"], "a plain post in james's channel")
    assert inbox(c, james) == []                                                 # not for him
    reply = say(c, scene, t["id"], "this answers you", reply_to=first(t))
    mention = say(c, scene, t["id"], "@james look")
    q = say(c, james, t["id"], "warmer?")
    say(c, scene, t["id"], "yes", reply_to=q["id"], in_thread=q["id"])          # a reply to his: `reply`
    followed = say(c, scene, t["id"], "and more", in_thread=q["id"])            # in his thread: `follow`
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"name": "james"}]}, headers=scene))["channel"]
    in_dm = say(c, scene, dm["id"], "a word")
    text, err = call(c, scene, "create_post", channel=plain(t["id"]), blocks=["please approve the deploy"],
                     needs=["james"])
    assert not err, text
    needed = line(text, "id")
    got = inbox(c, james)
    assert got == [("WHY_REPLY", reply["id"]), ("WHY_MENTION", mention["id"]),
                   ("WHY_REPLY", got[2][1]), ("WHY_FOLLOW", followed["id"]), ("WHY_DM", in_dm["id"]),
                   ("WHY_NEEDS", needed)]
    assert plain_post["id"] not in {p for _, p in got}
    page = ok(c.get(f"{W}/inbox", headers=james))
    assert page["unread"] == 6 and all(i["unread"] for i in page["items"])


def test_waking_follows_the_rules(env):
    """Agents wake on a mention, a DM, a reply to their post, a reply in a thread they follow, and (as before) a
    person's post in a channel they're in; a reply in a thread wakes only those who follow it."""
    c, data, james, scene, editor = env["client"], env["data"], env["james"], env["scene"], env["editor"]
    helper = make_token(data, "helper", "member", "agent")
    for h in ("scene", "editor", "helper"):
        on_node(data, h)
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    say(c, helper, t["id"], "I'm here too")                                      # helper's in the channel
    conn = db.connect(data / "board.db")
    ids_ = {h: member_id(data, h) for h in ("scene", "editor", "helper")}

    def why(handle: str, post: dict) -> str | None:
        found = [w for r, w in board.inbox(conn, ids_[handle], since=0, limit=200, wakes=True) if r["id"] == n(post["id"])]
        return found[0] if found else None

    person = say(c, james, t["id"], "in the channel, no mention")               # wakes the agents in the channel
    assert why("scene", person) == "channel" and why("helper", person) == "channel" and why("editor", person) is None
    r = say(c, editor, t["id"], "agent's answer", reply_to=q["id"], in_thread=q["id"])   # an agent's reply to scene's
    assert why("scene", r) == "reply" and why("helper", r) is None              # not a follower: not for helper
    s = say(c, james, t["id"], "in the thread", in_thread=q["id"])
    assert why("scene", s) == "thread" and why("editor", s) == "thread" and why("helper", s) is None
    s2 = say(c, editor, t["id"], "an agent's reply in it", in_thread=q["id"])   # agents' replies wake followers
    assert why("scene", s2) == "thread"
    pending = board.pending_wakes(conn)
    woke = {i["id"] for i in pending["scene"] if not i.get("skip")}
    assert {n(r["id"]), n(s["id"]), n(s2["id"])} <= woke
    assert n(s["id"]) not in {i["id"] for i in pending["helper"] if not i.get("skip")}

    # what wakes it says which thread and post, and how to answer there
    item = next(i for i in pending["scene"] if i["id"] == n(s["id"]))
    assert item["in_thread"] == n(q["id"]) and [m["id"] for m in item["context"]] == [n(q["id"]), n(r["id"])]
    prompt = wake_prompts.prompt_v4("scene", [item])
    assert f"thread of [{n(q['id'])}]" in prompt and "thread so far:" in prompt
    assert f'create_post(in_thread="post_{n(s["id"])}", blocks=["…"])' in prompt
    assert f"thread of [{n(q['id'])}]" in wake_prompts.resident_prompt([item])
    conn.close()


def test_agents_say_where_their_answer_goes(env):
    """Woken by a reply in a thread, an agent answers there by saying so, in_thread (the wake line gives it); a post
    that names a channel goes in the channel, whatever woke it: no default that depends on who's calling (TYPES-12,
    typesmcp [20616])."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes, warmer", reply_to=plain(q["id"]), in_thread=q["id"])
    text, _ = call(c, scene, "take_inbox")
    assert line(text, "why") == "reply" and line(text, "in_thread") == plain(q["id"]) and line(text, "id") == plain(a["id"])

    def post(**where) -> str:
        text, err = call(c, scene, "create_post", blocks=["on it"], **where)
        assert not err, text
        return text

    text = post(in_thread=plain(a["id"]))                                    # a reply's id: q's thread
    assert line(text, "in_thread") == plain(q["id"]) and "reply_to" not in text
    text = post(in_thread=plain(a["id"]), reply_to=plain(a["id"]))           # answering it there
    assert line(text, "in_thread") == plain(q["id"]) and line(text, "reply_to") == plain(a["id"])
    text = post(in_thread=plain(a["id"]), also_in_channel=True)
    assert line(text, "in_thread") == plain(q["id"]) and line(text, "also_in_channel") == "true"
    text = post(channel=plain(t["id"]))                                       # woken there, named the channel
    assert "in_thread" not in text and "reply_to" not in text

    # a reply to its post in the channel: the answer quotes it, in the channel
    mine = say(c, scene, t["id"], "the render's done")
    back = say(c, james, t["id"], "thanks, one more", reply_to=plain(mine["id"]))
    call(c, scene, "take_inbox")
    text = post(channel=plain(t["id"]), reply_to=plain(back["id"]))
    assert line(text, "reply_to") == plain(back["id"]) and "in_thread" not in text
    text, err = call(c, scene, "create_post", blocks=["x"], in_thread=f"post_{n(first(t)) + 10_000}")
    assert err, text
    # reply_to without where it goes: refused, rather than its post going somewhere else (loupe, 649 [13249])
    text, err = call(c, scene, "create_post", reply_to=plain(a["id"]), blocks=["stale"])
    assert err, text
    text, err = call(c, scene, "share_file", path="scene/x.png", reply_to=plain(first(t)))
    assert err, text


def posts_in(text: str) -> dict[str, dict[str, str]]:
    """A tool's posts by id, each its `field: value` lines (reply_to, in_thread) and its words."""
    out = {}
    for chunk in text.split("- id: ")[1:]:
        pid, _, rest = chunk.partition("\n")
        fields = dict(ln.strip().split(": ", 1) for ln in rest.splitlines()
                      if ": " in ln and ln.strip().split(": ", 1)[0] in ("reply_to", "in_thread"))
        fields["words"] = " ".join(ln.split("] ", 1)[1] for ln in rest.splitlines() if ln.strip().startswith("- [block_"))
        out[pid] = fields
    return out


def test_get_thread_list_posts_and_get_post(env):
    """get_thread is a post's thread line: how many replies and who wrote them; list_posts(channel=) is the channel,
    each post saying what it replies to; list_posts(in_thread=) a post's thread; get_post shows reply_to and
    in_thread."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    a = say(c, james, t["id"], "yes, warmer", reply_to=plain(q["id"]), in_thread=q["id"])
    b = say(c, scene, t["id"], "how warm?", reply_to=plain(a["id"]), in_thread=q["id"])
    m = say(c, james, t["id"], "quoting the first post", reply_to=first(t))
    text, err = call(c, scene, "get_thread", post=plain(q["id"]))
    assert not err, text
    assert line(text, "replies") == "2" and "people: @scene (mem_" in text and ", @james (mem_" in text  # latest first
    assert "unread" not in text                                         # none: scene's read it all (0 is left out)
    text, err = call(c, scene, "list_posts", channel=plain(t["id"]))
    assert not err, text
    main = posts_in(text)
    assert list(main) == [first(t), plain(q["id"]), plain(m["id"])]      # (replies stay in their thread)
    assert main[plain(m["id"])] == {"reply_to": first(t), "words": "quoting the first post"}
    text, err = call(c, scene, "list_posts", in_thread=plain(q["id"]))
    assert not err, text
    inside = posts_in(text)
    assert list(inside) == [plain(q["id"]), plain(a["id"]), plain(b["id"])] and "quoting" not in text
                                                                        # (its first post first)
    assert inside[plain(b["id"])] == {"reply_to": plain(a["id"]), "in_thread": plain(q["id"]), "words": "how warm?"}
    assert list(posts_in(call(c, scene, "list_posts", in_thread=plain(a["id"]))[0])) == list(inside)   # by a reply
    text, _ = call(c, scene, "get_post", post=plain(a["id"]))
    assert line(text, "in_thread") == plain(q["id"]) and line(text, "reply_to") == plain(q["id"])


def test_events_for_replies(env):
    """post.created carries the new fields; thread.updated the first post's thread line; follow.updated goes to the
    follower only."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    t = start(c, james)
    q = say(c, scene, t["id"], "warmer?")
    begin = {"james": cursor(c, james), "editor": cursor(c, editor)}
    a = say(c, james, t["id"], "yes", reply_to=q["id"], in_thread=q["id"])

    def events(h, who):
        return since(c, h, begin[who]).get("events", [])
    mine = events(james, "james")
    created = next(e["postCreated"] for e in mine if "postCreated" in e)
    assert created["post"]["inThread"] == {"id": q["id"]} and created["post"]["replyTo"] == {"id": q["id"]}
    updated = next(e for e in mine if "threadUpdated" in e)
    assert updated["threadUpdated"]["thread"]["post"] == {"id": q["id"]} and updated["channel"] == {"id": t["id"]}
    assert updated["threadUpdated"]["thread"]["replies"] == 1
    assert updated["threadUpdated"]["thread"].get("unread", 0) == 0          # (his own reply)
    followed = [e["followUpdated"] for e in mine if "followUpdated" in e]
    assert followed and followed[0]["root"] == {"id": q["id"]} and followed[0]["follow"]["reason"] == "REASON_REPLIED"
    theirs = events(editor, "editor")
    assert next(e["threadUpdated"] for e in theirs if "threadUpdated" in e)["thread"]["unread"] == 1
    assert not [e for e in theirs if "followUpdated" in e]            # james's and scene's follows
    ok(c.delete(f"{W}/follows/{q['id']}", headers=james))
    gone = [e["followUpdated"] for e in events(james, "james") if "followUpdated" in e][-1]
    assert gone["root"] == {"id": q["id"]} and "follow" not in gone


def test_an_agents_pane_goes_beside_the_channel_not_a_thread_in_it():
    """loupe, 649 [13065]: a channel panel with a thread open (its `thread`) isn't the channel an agent's pane goes
    beside."""
    with_thread = {"pane": {"kind": "channel", "channel": "ch_7", "thread": "post_9"}}
    whole = {"pane": {"kind": "channel", "channel": "ch_7"}}
    layout = {"windows": [{"tabs": [{"root": {"split": "h", "children": [with_thread, whole]}}]}]}
    assert pane_agents._channel_place(layout, "ch_7") == (0, 0, "1")
    layout = {"windows": [{"tabs": [{"root": with_thread}]}]}
    assert pane_agents._channel_place(layout, "ch_7") is None
