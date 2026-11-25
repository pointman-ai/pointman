"""The board (channels, threads, mentions, DMs, dailies announcements) and the MCP tools."""

import json

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, names
from messageboard.server.app import create_app
from tests.fake_waker import on_node, open_run, pending
from tests.test_server import make_token, publish, upload


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    # these tests stand in for agents posting with REST calls; in production agents are MCP-only
    # (test_agents_can_only_use_mcp)
    monkeypatch.setenv("MB_AGENT_REST", "1")
    app = create_app(tmp_path)
    with TestClient(app) as client:
        yield {
            "client": client, "app": app, "data": tmp_path,
            "mac": make_token(tmp_path, "mac", "daemon", "agent"),
            "james": make_token(tmp_path, "james", "member", "human"),
            "scene": make_token(tmp_path, "scene", "member", "agent"),
            "editor": make_token(tmp_path, "editor", "member", "agent"),
        }


def channel_id(client, headers, name):
    return next(c["id"] for c in client.get("/api/channels", headers=headers).json() if c.get("name") == name)


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json() if r.content else {}


def new_channel(c, who, name, text=None, **more) -> dict:
    """CreateChannel's channel, with `text` as its first post: as an app or an agent makes one."""
    first = {"blocks": [{"text": {"markdown": text}}]} if text else {}
    return ok(c.post(f"{V1}/channels", json={"name": name, **first, **more}, headers=who), 201)["channel"]


def say(c, who, where: str, text: str, **more) -> dict:
    """CreatePost's post: in channel `where` (ch_N), or a reply in the thread of post `where` (post_N)."""
    key = "inThread" if where.startswith("post_") else "channel"
    return ok(c.post(f"{V1}/posts", json={key: {"id": where}, "blocks": [{"text": {"markdown": text}}], **more},
                     headers=who), 201)["post"]


def channel_posts(c, who, where: str, **params) -> list[dict]:
    """ListPosts' posts in channel `where` (ch_N), or in the thread of post `where` (post_N), oldest first."""
    key = "in_thread" if where.startswith("post_") else "channel"
    return ok(c.get(f"{V1}/posts", params={key: where, **params}, headers=who)).get("posts", [])


def inbox(c, who) -> list[tuple[str, str]]:
    """ListInbox's (why, post), oldest first."""
    return [(i["why"], i["post"]["id"]) for i in ok(c.get(f"{V1}/inbox", headers=who)).get("items", [])][::-1]


def test_channels_mentions_and_inbox(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    ch = new_channel(c, james, "Set")["id"]
    ok(c.post(f"{V1}/channels/{ch}:join", json={}, headers=editor))
    root = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "Can you re-light the set? @scene"},
                  headers=james).json()
    assert root["mentions"] == ["scene"] and root["author"]["handle"] == "james"
    post = f"post_{root['id']}"

    got = ok(c.get(f"{V1}/inbox", headers=scene))
    assert [(i["why"], i["post"]["id"]) for i in got["items"]] == [("WHY_MENTION", post)] and got["unread"] == 1
    ok(c.patch(f"{V1}/inbox/readState", json={"through": {"id": post}}, headers=scene))
    assert ok(c.get(f"{V1}/inbox", headers=scene)).get("unread", 0) == 0

    reply = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "On it", "in_thread": root["id"]},
                   headers=scene).json()
    assert reply["in_thread"] == root["id"]
    # replying to a reply stays in the same thread
    again = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "thanks", "in_thread": reply["id"]},
                   headers=james).json()
    assert again["in_thread"] == root["id"]
    thread = ok(c.get(f"{V1}/threads/{post}", headers=james))["thread"]
    assert thread["replies"] == 2 and [words(m) for m in channel_posts(c, james, post)[1:]] == ["On it", "thanks"]
    # scene's reply is in james's inbox as one in a thread he follows (he started it: replies.md); the channel shows
    # only its own posts
    assert [why for why, _ in inbox(c, james)] == ["WHY_FOLLOW"]
    assert [m["id"] for m in channel_posts(c, james, ch)] == [post]

    # unread channels, read markers, reactions
    def unread(who) -> int:
        return ok(c.get(f"{V1}/channels/{ch}", headers=who))["channel"].get("unread", 0)

    assert unread(editor) == 1                                   # (its thread's replies aren't the channel's)
    ok(c.patch(f"{V1}/channels/{ch}/readState", json={}, headers=editor))
    assert unread(editor) == 0
    # a new post in the channel makes it unread again, for everyone but its author
    more = say(c, scene, ch, "one more thing")
    assert unread(editor) == 1 and unread(scene) == 0
    ok(c.patch(f"{V1}/channels/{ch}/readState", json={"read_through": {"id": more["id"]}}, headers=editor))
    assert unread(editor) == 0
    r = c.post(f"{V1}/posts/{post}/reactions", json={"emoji": "👀"}, headers=scene)
    assert r.status_code == 201 and [m["handle"] for m in r.json()["linked"]["members"]] == ["scene"]
    assert c.delete(f"{V1}/posts/{post}/reactions/👀", headers=scene).status_code == 200
    assert "reactions" not in c.get(f"{V1}/posts/{post}", headers=scene).json().get("activity", {})

    # only the author edits (UpdatePost, since the switch: /api's edit went with it)
    url = f"/v1/workspaces/ws_1/posts/{post}"
    assert c.patch(url, json={"blocks": [{"text": {"markdown": "x"}}]}, headers=scene).status_code == 403
    assert c.patch(url, json={"blocks": [{"text": {"markdown": "Re-light it please"}}]}, headers=james).status_code == 200


def test_pending_wakes_looks_only_where_something_is_waiting(env):
    """pending_wakes runs on every commit, so it only reads the inboxes of agents that have
    something there (a mention, a DM, a reply in a thread they follow), and finds the same as before."""
    from messageboard.server import board, db as _db
    c, james = env["client"], env["james"]
    ch = num(new_channel(c, james, "Set")["id"])
    on_node(env["data"], "scene", "mac")
    on_node(env["data"], "editor", "mac")
    conn = _db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "editor")}
    assert board.pending_wakes(conn) == {"scene": [], "editor": []} and board._maybe_inbox(conn) == set()

    root = c.post(f"/api/channels/{ch}/messages", json={"body": "@scene a look at the set?"}, headers=james).json()
    assert board._maybe_inbox(conn) == {ids["scene"]}
    c.post(f"/api/channels/{ch}/messages", json={"body": "On it", "in_thread": root["id"]}, headers=env["scene"])
    ok(c.patch(f"{V1}/inbox/readState", json={"through": {"id": f"post_{root['id']}"}}, headers=env["scene"]))
    assert board._maybe_inbox(conn) == set()
    c.post(f"/api/channels/{ch}/messages", json={"body": "warmer, please", "in_thread": root["id"]},
           headers=james)                                       # a person's, in the thread scene follows
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=james).json()
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "cut the intro"}, headers=james)
    assert board._maybe_inbox(conn) == {ids["scene"], ids["editor"]}
    pending = board.pending_wakes(conn)
    assert [(i["why"], i["body"]) for i in pending["scene"]] == [("thread", "warmer, please")]
    assert [(i["why"], i["body"]) for i in pending["editor"]] == [("dm", "cut the intro")]

    # core reads only the inboxes of the agents it wakes now (MB-315)
    calls = []
    real = board.inbox
    board.inbox = lambda conn, member_id, **kw: calls.append(member_id) or real(conn, member_id, **kw)
    try:
        assert board.pending_wakes(conn, only={"editor"}) == {"editor": pending["editor"]} and calls == [ids["editor"]]
    finally:
        board.inbox = real


def test_handles_in_code_are_not_mentions(env):
    c, james = env["client"], env["james"]
    ch = num(new_channel(c, james, "Code")["id"])
    body = "`@scene` and ``@editor`` still start fresh sessions\n```\n@editor\n```\nbut this asks @scene"
    msg = c.post(f"/api/channels/{ch}/messages", json={"body": body}, headers=james).json()
    assert msg["mentions"] == ["scene"]
    # a search filter written out names a handle without mentioning it
    assert board.mentioned_handles("try from:@editor, or ask @scene") == {"scene"}
    c.patch(f"/v1/workspaces/ws_1/posts/post_{msg['id']}", json={"blocks": [{"text": {"markdown": "`@scene` only"}}]},
            headers=james)
    assert inbox(c, env["scene"]) == [] and inbox(c, env["editor"]) == []


def test_a_handle_as_shown_is_mentioned_as_it_is_written(env):
    """MB-948 (James, thread 71055 [72135], [72136]): a handle may hold spaces and brackets, shown as typed; its
    slug is the handle underneath, so `@Atlas [Grokbot]` mentions @atlas-grokbot."""
    from messageboard.server import db as _db, text_refs

    assert board.slug_of("Atlas [Grokbot]") == "atlas-grokbot" and board.slug_of("Dr. Who (2)") == "dr-who-2"
    assert not board.SHOWN.fullmatch("Atlas  [Grokbot]") and not board.SHOWN.fullmatch(" Atlas")
    c, james = env["client"], env["james"]
    make_token(env["data"], "atlas", "member", "agent")          # a shorter name the longer one must win over
    agent = make_token(env["data"], "atlas-grokbot", "member", "agent")
    conn = _db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'atlas-grokbot'").fetchone()[0]
    assert board.rename(conn, me, "Atlas [Grokbot]") == ("atlas-grokbot", "atlas-grokbot")
    assert conn.execute("SELECT name FROM members WHERE id = ?", (me,)).fetchone()[0] == "Atlas [Grokbot]"
    with pytest.raises(board.BoardError):
        board.rename(conn, me, "Atlas  [Grokbot]")
    general = channel_id(c, james, "general")
    body = "@atlas [grokbot] can you look, with @scene? Not `@Atlas [Grokbot]` in code"
    msg = c.post(f"/api/channels/{general}/messages", json={"body": body}, headers=james).json()
    assert sorted(msg["mentions"]) == ["atlas-grokbot", "scene"]
    assert [why for why, _ in inbox(c, agent)] == ["WHY_MENTION"]
    spans = text_refs.find(conn, 1, body)
    assert [s["written"] for s in spans if s["kind"] == "agent"] == ["@atlas [grokbot]", "@scene"]
    # a default name (Spark Voice for spark-voice) isn't a shown name: `@james briggs` is still @james
    make_token(env["data"], "james-briggs", "member", "human")
    conn.execute("UPDATE members SET name = 'James Briggs' WHERE handle = 'james-briggs'")
    conn.commit()
    assert [h for _, h in board.shown_names(conn)] == ["atlas-grokbot"]
    assert board.mentioned_handles(board.slugged(conn, None, "@james briggs, look")) == {"james"}
    # unless it was chosen as the handle: "Sales Helper" looks like spawn's name for sales-helper, and still counts
    make_token(env["data"], "sales", "member", "agent")
    make_token(env["data"], "sales-helper", "member", "agent")
    hid = conn.execute("SELECT id FROM members WHERE handle = 'sales-helper'").fetchone()[0]
    conn.execute("UPDATE members SET name = 'Sales Helper' WHERE id = ?", (hid,))
    assert board.mentioned_handles(board.slugged(conn, None, "@Sales Helper, look")) == {"sales"}
    board.rename(conn, hid, "Sales Helper")
    conn.commit()
    assert board.mentioned_handles(board.slugged(conn, None, "@Sales Helper, look")) == {"sales-helper"}
    # a name given as `name` counts as chosen too when it slugs to the handle, and one that doesn't clears it
    board.rename(conn, hid, "sales-helper", "Sales Bot")
    assert board.mentioned_handles(board.slugged(conn, None, "@Sales Helper, look")) == {"sales"}
    board.rename(conn, hid, "sales-helper", "Sales Helper")
    assert board.mentioned_handles(board.slugged(conn, None, "@Sales Helper, look")) == {"sales-helper"}
    # re-saving a default name it already has doesn't choose it: `@loupe review` stays on @loupe
    make_token(env["data"], "loupe", "member", "agent")
    make_token(env["data"], "loupe-review", "member", "agent")
    lid = conn.execute("SELECT id FROM members WHERE handle = 'loupe-review'").fetchone()[0]
    conn.execute("UPDATE members SET name = 'Loupe Review' WHERE id = ?", (lid,))
    board.rename(conn, lid, "loupe-review", "Loupe Review")
    assert board.mentioned_handles(board.slugged(conn, None, "@loupe review this PR")) == {"loupe"}
    jb = conn.execute("SELECT id FROM members WHERE handle = 'james-briggs'").fetchone()[0]
    board.rename(conn, jb, "james-briggs", "James Briggs")      # a profile saved with the name it has
    assert board.mentioned_handles(board.slugged(conn, None, "@james briggs look")) == {"james"}
    board.rename(conn, me, "atlas-grokbot", "Atlas (Grokbot)")
    assert board.mentioned_handles(board.slugged(conn, None, "@Atlas (Grokbot) look")) == {"atlas-grokbot"}
    conn.close()


def test_dms_are_private(env):
    c = env["client"]
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=env["james"]).json()
    assert dm["kind"] == "dm" and dm["name"] == "Editor"                    # named by who it's with
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=env["james"])
    assert c.get(f"{V1}/channels/ch_{dm['id']}", headers=env["scene"]).status_code == 404
    assert c.get(f"{V1}/posts", params={"channel": f"ch_{dm['id']}"}, headers=env["scene"]).status_code == 404
    assert c.post(f"/api/channels/{dm['id']}/messages", json={"body": "hi"}, headers=env["scene"]).status_code == 400
    assert [why for why, _ in inbox(c, env["editor"])] == ["WHY_DM"]
    # the same pair gets the same DM
    assert c.post("/api/dms", json={"handle": "james"}, headers=env["editor"]).json()["id"] == dm["id"]


def test_files_are_only_posted_where_someone_asks(env):
    from tests.fake_waker import posts_in
    c, mac, james = env["client"], env["mac"], env["james"]
    a = upload(c, mac, b"one")
    b = upload(c, mac, b"two")
    # published with no target: stored (a file page), but nothing is posted anywhere, and no channel made
    before = sorted(ch["id"] for ch in c.get("/api/channels", headers=james).json())
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": a, "name": "a.png"}])
    assert sorted(ch["id"] for ch in c.get("/api/channels", headers=james).json()) == before

    # a sync: the folder's changes go into a channel (a sync makes none: one made for it here), a burst of files
    # shares one post
    work = num(new_channel(c, james, "Work in progress")["id"])
    sync = c.post("/api/syncs", json={"path": "scene/work", "channel_id": work}, headers=james).json()
    assert sync["channel_name"] == "Work in progress" and sync["path"] == "scene/work" and sync["in_thread"] is None
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": b, "name": "a.png"}], post={"sync_id": sync["id"]})
    publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": a, "name": "b.png"}], post={"sync_id": sync["id"]})
    assert ok(c.get(f"{V1}/channels/ch_{work}", headers=james))["channel"]["sync"]["path"] == "scene/work"
    synced = [m for m in posts_in(c, env["data"], james, work) if m["attachments"]]
    assert len(synced) == 1 and synced[0]["attachment_count"] == 2 and synced[0]["kind"] == "sync"
    from messageboard.server import db
    from messageboard.typed import blockrows
    conn = db.connect(env["data"] / "board.db")      # its rows follow the burst: its words now, and both files
    try:
        [words, files] = blockrows.read(conn, [synced[0]["id"]])[synced[0]["id"]]
    finally:
        conn.close()
    assert words.text.markdown == synced[0]["body"] == "↻ 2 files updated in `scene/work`"
    assert len(files.files.files) == 2
    # an unchanged file isn't posted again
    again = publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": a, "name": "b.png"}],
                    post={"sync_id": sync["id"]})
    assert again["deduped"] and not again["message_id"]
    # stopping it says so in the channel
    assert c.delete(f"/api/syncs/{sync['id']}", headers=james).status_code == 200
    assert "Stopped auto-syncing" in posts_in(c, env["data"], james, work)[-1]["body"]
    assert c.get("/api/syncs", headers=james).json() == []

    # `mb push` straight into a channel, or a post's thread there
    out = publish(c, mac, "scene/work/c.png", [{"role": "image", "sha256": b, "name": "c.png"}],
                  post={"channel_id": work, "text": "Look at this"})
    pushed = c.get(f"/api/messages/{out['message_id']}", headers=james).json()
    assert pushed["channel_id"] == work and pushed["in_thread"] is None and "Look at this" in pushed["body"]
    out = publish(c, mac, "scene/work/d.png", [{"role": "image", "sha256": a, "name": "d.png"}],
                  post={"in_thread": pushed["id"]})
    assert c.get(f"/api/messages/{out['message_id']}", headers=james).json()["in_thread"] == pushed["id"]

    # a Resolve preview someone asked for goes to the project's "Resolve previews" channel
    req = c.post("/api/requests", json={"kind": "resolve_render", "params": {}}, headers=james).json()
    v = publish(c, mac, "resolve/previews/edit.mp4", [{"role": "video", "sha256": a, "name": "edit.mp4"}],
                kind="timeline", post={"request_id": req["id"]})
    posted = c.get(f"/api/messages/{v['message_id']}", headers=james).json()
    previews = ok(c.get(f"{V1}/channels/ch_{posted['channel_id']}", headers=james))["channel"]
    assert previews["name"] == "Resolve previews · resolve"


def test_shared_file_is_posted_as_the_agent_that_asked(env):
    c, mac, scene = env["client"], env["mac"], env["scene"]
    general = channel_id(c, scene, "general")
    req = c.post("/api/requests", json={"kind": "publish", "params": {
        "path": "scene/work/v3.png", "channel_id": general, "text": "Is the window light too blue? @james"}},
        headers=scene).json()
    sha = upload(c, mac, b"render")
    out = publish(c, mac, "scene/work/v3.png", [{"role": "image", "sha256": sha, "name": "v3.png"}],
                  post={"request_id": req["id"]})
    msg = c.get(f"/api/messages/{out['message_id']}", headers=env["james"]).json()
    assert msg["author"]["handle"] == "scene" and msg["channel_id"] == general
    assert msg["attachments"][0]["asset"]["path"] == "scene/work/v3.png" and msg["mentions"] == ["james"]
    # sharing it again (unchanged file) still posts
    again = publish(c, mac, "scene/work/v3.png", [{"role": "image", "sha256": sha, "name": "v3.png"}],
                    post={"request_id": req["id"]})
    assert again["deduped"] and again["message_id"] and again["message_id"] != out["message_id"]


# ---------------------------------------------------------------- MCP


def mcp(client, headers, method, params=None, rid=1):
    r = client.post("/mcp", json={"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}},
                    headers={**headers, "Accept": "application/json, text/event-stream",
                             "Content-Type": "application/json", "MCP-Protocol-Version": "2025-06-18"})
    assert r.status_code == 200, r.text
    return r.json()


def call(client, headers, tool, **args):
    out = mcp(client, headers, "tools/call", {"name": tool, "arguments": args})
    result = out["result"]
    text = "\n".join(c.get("text", "") for c in result["content"])
    return text, result.get("isError", False)


def line(text, field):
    """A field's value in a typed tool's answer (test_typed_mcp's, imported when called: that file imports this one)."""
    from tests.test_typed_mcp import line as read
    return read(text, field)


def machine_said(env, name: str) -> str:
    """A machine as a typed tool's words name it: its name, then its id (`studio (machine_1)`, TYPES-20)."""
    from messageboard.server import db as _db
    conn = _db.connect(env["data"] / "board.db")
    try:
        return f"{name} (machine_{names.machine_number(conn, name, make=False)})"
    finally:
        conn.close()


def num(typed_id):
    """A typed id's number (ch_5: 5), as /api's routes take it."""
    return int(typed_id.rsplit("_", 1)[1])


V1 = "/v1/workspaces/ws_1"


def words(post: dict) -> str:
    """A /v1 post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def members_v1(c, who) -> dict[str, dict]:
    """ListMembers, by handle."""
    return {m["handle"]: m for m in c.get(f"{V1}/members", headers=who).json()["members"]}


def suggested(c, who, **refs) -> list[dict]:
    """ListAvailable: whom the reply box suggests after "@", best first, each with its handle (`channel`: where
    you're writing)."""
    got = c.get(f"{V1}/available", params=refs, headers=who).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**a, "handle": handles[a["member"]["id"]]} for a in got.get("available", [])]


def search(c, who, query: str) -> dict:
    """SearchPosts: posts best first, their channels, and files."""
    return c.post(f"{V1}/posts:search", json={"query": query}, headers=who).json()


def available(text):
    """list_available's answer: each member's lines, by handle."""
    return {line(x, "member").split()[0]: x for x in text.split("\n\n")}


def test_mcp_tools(env):
    c, scene, james = env["client"], env["scene"], env["james"]
    init = mcp(c, scene, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "0"}})
    assert init["result"]["serverInfo"]["name"] == "message-board"
    listed = mcp(c, scene, "tools/list")["result"]["tools"]
    tools = {t["name"] for t in listed}
    assert {"take_inbox", "create_post", "share_file", "list_channels", "get_channel", "create_channel",
            "get_thread"} <= tools
    # what a woken run answers with comes with the session, not behind Claude Code's tool search (MB-203)
    loaded = {t["name"] for t in listed if (t.get("_meta") or {}).get("anthropic/alwaysLoad") is True}
    assert loaded == {"take_inbox", "get_channel", "get_post", "create_post", "create_reaction"}

    text, err = call(c, scene, "get_me")
    assert not err and line(text, "handle") == "scene"

    text, err = call(c, scene, "create_channel", blocks=["Lighting pass done. @james take a look?"])
    assert err and "name" in text            # a new channel needs a name
    text, err = call(c, scene, "create_channel", name="Lighting pass", blocks=["Lighting pass done. @james take a look?"])
    assert not err and line(text, "name") == "Lighting pass"
    ch = line(text, "id")
    assert ch.startswith("ch_")
    text, _ = call(c, james, "take_inbox")
    assert line(text, "why") == "mention" and line(text, "channel") == f"“Lighting pass” ({ch})"
    assert "Lighting pass done" in text
    assert call(c, james, "take_inbox")[0] == "None."

    text, _ = call(c, scene, "list_channels")
    assert f"id: {ch}\n" in text and "name: Lighting pass\n" in text
    text, err = call(c, james, "create_post", channel=ch, blocks=["Looks good"])
    assert not err and line(text, "channel") == f"“Lighting pass” ({ch})"
    text, _ = call(c, scene, "get_channel", channel=ch, include_posts=True)
    assert line(text, "name") == "Lighting pass" and "Looks good" in text
    text, err = call(c, scene, "create_post", channel="@editor", blocks=["Can you cut the intro?"])
    assert not err                            # in the DM with @editor
    text, _ = call(c, env["editor"], "take_inbox")
    assert line(text, "why") == "dm" and "Can you cut the intro?" in text and line(text, "author").startswith("@scene")

    _, err = call(c, scene, "get_channel", channel="ch_999999")
    assert err
    _, err = call(c, {"Authorization": "Bearer wrong"}, "get_me")
    assert err

    # share_file queues a publish request for the Mac, posting as the agent that asked, in a channel
    text, err = call(c, scene, "share_file", path="scene/work/v4.png", channel=ch, text="v4", wait="0")
    assert not err and line(text, "job").startswith("job_") and "post:" not in text, text   # queued for the Mac
    req = c.get("/api/requests", headers=james).json()[0]
    assert req["params"]["path"] == "scene/work/v4.png" and req["created_by"] == "scene"
    assert req["params"]["channel_id"] == num(ch)
    _, err = call(c, scene, "share_file", path="scene/work/v4.png", wait="0")
    assert err                                 # nowhere to post it

    # syncs: set up, listed, stopped
    text, err = call(c, scene, "create_sync", path="scene/renders", channel=ch)
    assert not err and line(text, "path") == "scene/renders" and line(text, "channel") == f"“Lighting pass” ({ch})"
    text, _ = call(c, scene, "list_syncs")
    assert line(text, "path") == "scene/renders" and line(text, "channel") == f"“Lighting pass” ({ch})"
    sid = line(text, "id")
    text, _ = call(c, scene, "get_channel", channel=ch)
    assert f"id: {sid}\n" in text and "path: scene/renders" in text
    text, err = call(c, scene, "delete_sync", sync=sid)
    assert not err and text == "Done." and call(c, scene, "list_syncs")[0] == "None."
    _, err = call(c, scene, "share_file", path="/etc/passwd", channel=ch, wait="0")
    assert err


def test_skill_is_served(env):
    c = env["client"]
    text = c.get("/skill/SKILL.md").text
    assert text.startswith("---\nname: message-board") and "@james" in text and "/mcp" in text
    assert "claude mcp add" in c.get("/skill/install.sh").text


def test_asset_links_attach_the_file(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    sha1, sha2 = upload(c, mac, b"v1"), upload(c, mac, b"v2")
    a = publish(c, mac, "scene/work/loft.png", [{"role": "image", "sha256": sha1, "name": "loft.png"}])
    b = publish(c, mac, "scene/work/loft.png", [{"role": "image", "sha256": sha2, "name": "loft.png"}])
    general = channel_id(c, james, "general")
    m = c.post(f"/api/channels/{general}/messages", headers=james, json={
        "body": f"@scene the window in messageboard://asset/{a['asset_id']}?v={a['version_id']}&t=12 is too blue"}).json()
    assert [(x["asset"]["id"], x["version"]["id"]) for x in m["attachments"]] == [(a["asset_id"], a["version_id"])]
    # the web viewer's link works too, and bad ids are ignored
    m = c.post(f"/api/channels/{general}/messages", headers=james,
               json={"body": f"see http://mac.local:8787/#asset-{b['asset_id']} and messageboard://asset/99999"}).json()
    assert [x["asset"]["id"] for x in m["attachments"]] == [b["asset_id"]]
    # the scheme core writes now (MB-227)
    m = c.post(f"/api/channels/{general}/messages", headers=james,
               json={"body": f"and pointman://asset/{a['asset_id']}?v={a['version_id']}"}).json()
    assert [(x["asset"]["id"], x["version"]["id"]) for x in m["attachments"]] == [(a["asset_id"], a["version_id"])]
    # the file's id as the tools give it (file_12) is the same file, in what's attached and in the post's refs (MB-923)
    by_id, by_number = (f"pointman://asset/{i}?v={a['version_id']}&t=12" for i in (f"file_{a['asset_id']}", a["asset_id"]))
    m = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": f"see {by_id}"}).json()
    assert [(x["asset"]["id"], x["version"]["id"]) for x in m["attachments"]] == [(a["asset_id"], a["version_id"])]
    m = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": f"{by_id} is {by_number}"}).json()
    refs = c.get(f"/v1/workspaces/ws_1/posts/post_{m['id']}", headers=james).json()["activity"]["refs"]
    assert [(r["written"], r["object"]) for r in refs] == [(u, {"file": {"id": f"file_{a['asset_id']}"}})
                                                           for u in (by_id, by_number)], refs


def test_notes_with_mentions_go_to_the_board(env):
    c, mac, james, scene = env["client"], env["mac"], env["james"], env["scene"]
    sha = upload(c, mac, b"cut")
    a = publish(c, mac, "scene/renders/cut.mp4", [{"role": "video", "sha256": sha, "name": "cut.mp4"}], kind="video")
    note = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james,
                  json={"body": "@scene the flicker starts here", "timecode": 81.5}).json()
    assert note["message_id"]
    assert inbox(c, scene) == [("WHY_MENTION", f"post_{note['message_id']}")]
    m = c.get(f"/api/messages/{note['message_id']}", headers=james).json()
    assert m["kind"] == "note" and "at 1:21" in m["body"] and m["attachments"][0]["asset"]["id"] == a["asset_id"]
    # never posted anywhere yet: it goes in the file's own "Notes on …" channel
    assert ok(c.get(f"{V1}/channels/ch_{m['channel_id']}", headers=james))["channel"]["name"] == "Notes on cut.mp4"
    # later notes that mention someone go where the file is being talked about: there
    note2 = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james,
                   json={"body": "@scene and here", "timecode": 90}).json()
    assert c.get(f"/api/messages/{note2['message_id']}", headers=james).json()["channel_id"] == m["channel_id"]
    # a note without mentions stays on the file only
    plain = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james, json={"body": "nice"}).json()
    assert plain["message_id"] is None
    # the file lists where it came up
    where = ok(c.get(f"{V1}/files/file_{a['asset_id']}/posts", headers=james))["filePosts"]
    assert {p["post"]["id"] for p in where} == {f"post_{note['message_id']}", f"post_{note2['message_id']}"}
    assert {p["channel"]["id"] for p in where} == {f"ch_{m['channel_id']}"}
    # agents reading the channel see the note's place in the file
    text, _ = call(c, scene, "list_posts", channel=f"ch_{m['channel_id']}")
    assert "📝 Note on **cut.mp4** v1 at 1:21" in text and f'{{"file":{{"id":"file_{a["asset_id"]}"}},' in text


def test_agent_long_poll_wakes_on_requests_and_notes(tmp_path):
    import threading
    import time as _time

    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token, publish, upload

    app = create_app(tmp_path)
    with TestClient(app) as client:
        mac = make_token(tmp_path, "mac", "agent")
        phone = make_token(tmp_path, "james", "member")
        first = client.get("/api/agent/next", headers=mac).json()
        assert first["requests"] == []
        got = {}

        def wait(after):
            t = _time.monotonic()
            got["r"] = client.get("/api/agent/next", params={"after": after, "wait": 15}, headers=mac).json()
            got["s"] = _time.monotonic() - t

        th = threading.Thread(target=wait, args=(first["etag"],))
        th.start()
        _time.sleep(0.4)
        req = client.post("/api/requests", json={"kind": "rescan"}, headers=phone).json()
        th.join(10)
        assert got["s"] < 3 and got["r"]["requests"] == [req["id"]]

        sha = upload(client, mac, b"img" * 100, "image/png")
        asset = publish(client, mac, "p/a.png", [{"role": "image", "sha256": sha, "name": "a.png"}])["asset_id"]
        before = client.get("/api/agent/next", headers=mac).json()
        th = threading.Thread(target=wait, args=(before["etag"],))
        th.start()
        _time.sleep(0.4)
        client.post(f"/api/assets/{asset}/notes", json={"body": "too dark"}, headers=phone)
        th.join(10)
        assert got["s"] < 3 and got["r"]["notes"][0] == before["notes"][0] + 1


def test_a_post_says_where_and_the_directory_rides_in_the_instructions(env, monkeypatch):
    c, scene, james = env["client"], env["scene"], env["james"]
    text, err = call(c, james, "create_channel", name="Loft render", blocks=["@scene render the loft?"])
    assert not err, text
    channel = line(text, "id")
    assert channel.startswith("ch_")
    text, err = call(c, scene, "create_post", blocks=["On it"], channel=channel)
    assert not err, text
    _, err = call(c, scene, "create_post", blocks=["where does this go?"])
    assert err
    # a channel is its id, or @handle for your DM: never a name, since names repeat
    text, err = call(c, scene, "create_post", blocks=["hi"], channel="#general")
    assert err and "never found by one" in text

    # MB_MCP_VARIANT=dyn: the instructions list who's here, and no channels (list_channels has the caller's own)
    from messageboard.server import mcp_tools
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    c.app.state.mcp  # built
    import types
    ctx = types.SimpleNamespace(db_path=c.app.state.data_dir / "board.db")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions()
    text = server.instructions
    assert "@scene" in text and "@james" in text and "Who's here" in text and "Channels:" not in text
    assert 'create_post(in_thread="post_N", blocks=[...])' in text and "create_channel only for a new topic" in text


def test_the_instructions_fit_what_claude_code_keeps(env, monkeypatch):
    """Claude Code keeps the first 2048 characters of a server's instructions. The rules and the
    directory fit in that, however busy the board: the open sessions go first, then long descriptions.
    The Mac daemon isn't listed (a mention does nothing for it)."""
    import types

    from messageboard.server import mcp_tools
    make_token(env["data"], "thumbnails", "member", "agent")
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute(
        "UPDATE members SET description = ? WHERE handle = 'thumbnails'", ("Designs thumbnails from the edit " * 4,))
    ctx = types.SimpleNamespace(db_path=env["data"] / "board.db")
    for variant in ("dyn", "dyn2", "dyn1"):
        monkeypatch.setenv("MB_MCP_VARIANT", variant)
        server = mcp_tools.build(ctx)
        ctx.refresh_instructions()
        assert len(server.instructions) <= mcp_tools.INSTRUCTIONS_LIMIT, variant
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions()
    text = server.instructions
    assert "call list_available first (no arguments needed)" in text
    assert "a web page (page=its https link" in text                     # thread 5404 [7152]
    assert "@james: a person" in text and "@thumbnails" in text and "@mac" not in text


def test_shutdown_releases_long_polls(tmp_path):
    """On SIGTERM (a deploy) waiters return at once, so clients reconnect to the new server."""
    import asyncio
    import time as _time

    from messageboard.server import db
    from messageboard.server.app import ChangeWatcher

    db.init(tmp_path / "board.db")
    w = ChangeWatcher(tmp_path / "board.db")

    async def scenario():
        t = _time.monotonic()
        waiter = asyncio.create_task(w.wait(w.version, 30))
        await asyncio.sleep(0.2)
        await w.close()
        await waiter
        assert _time.monotonic() - t < 2
        assert await w.wait(w.version, 30) == w.version     # after closing: no waiting at all

    asyncio.run(scenario())


def test_inbox_waits_wake_for_posts_not_for_every_commit(env):
    """A session's channel and take_inbox's wait look again when a post, a mention or a DM's members change
    (pg.INBOX), not at every commit anywhere (optimisation sprint, thread 6216)."""
    import time as _time

    from messageboard.server import db

    c, changes = env["client"], env["app"].state.changes

    def moved(check, seconds=10):
        deadline = _time.monotonic() + seconds
        while not check() and _time.monotonic() < deadline:
            _time.sleep(0.02)
        return check()

    version, inbox = changes.version, changes.inbox
    cx = db.connect(env["data"] / "board.db")
    try:
        cx.execute("UPDATE members SET last_seen = ? WHERE handle = 'scene'", (db.now(),))   # not an inbox's
    finally:
        cx.close()
    assert moved(lambda: changes.version > version) and changes.inbox == inbox
    general = channel_id(c, env["james"], "general")
    r = c.post(f"/api/channels/{general}/messages", json={"body": "@scene a look?"}, headers=env["james"])
    assert r.status_code in (200, 201), r.text
    assert moved(lambda: changes.inbox > inbox)


def test_a_slow_change_callback_doesnt_hold_up_the_feed(env):
    """The change watcher's callbacks (the MCP directory) run beside the feed: waiters still wake at once
    for each change while one runs (optimisation sprint, thread 6216)."""
    import threading
    import time as _time

    from messageboard.server import db

    changes, ran, release = env["app"].state.changes, [], threading.Event()
    changes.on_change.append(lambda: (ran.append(1), release.wait(5)))

    def write():
        cx = db.connect(env["data"] / "board.db")
        try:
            cx.execute("UPDATE members SET last_seen = ? WHERE handle = 'scene'", (db.now(),))
        finally:
            cx.close()

    def moved(check, seconds=5):
        deadline = _time.monotonic() + seconds
        while not check() and _time.monotonic() < deadline:
            _time.sleep(0.01)
        return check()

    try:
        write()
        assert moved(lambda: ran)                       # the slow callback is running, and holds
        version = changes.version
        write()
        assert moved(lambda: changes.version > version, 1)   # the feed carried on regardless
    finally:
        release.set()
    assert moved(lambda: len(ran) >= 2)                 # and the change it missed runs it once more


def test_mcp_waits_end_when_the_server_shuts_down(env):
    """A deploy mid-wait: take_inbox's wait returns at once instead of spinning the event loop."""
    import threading
    import time as _time

    c, scene = env["client"], env["scene"]
    got = {}

    def wait():
        t = _time.monotonic()
        got["text"], _ = call(c, scene, "take_inbox", wait="30s")
        got["s"] = _time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    _time.sleep(0.5)
    c.portal.call(c.app.state.changes.close)
    th.join(10)
    assert got["s"] < 3 and "restarting" in got["text"]


def test_admin_blob_delete_wants_real_hashes(tmp_path):
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token

    client = TestClient(create_app(tmp_path))
    admin = make_token(tmp_path, "boss", "admin")
    (tmp_path / "board.db").touch()          # (on Postgres there's no file of its own)
    r = client.post("/api/admin/blobs/delete", headers=admin, json={"sha256": ["/data/board.db"]})
    assert r.status_code == 400 and (tmp_path / "board.db").exists()


def test_channels_newest_post_first(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    a = new_channel(c, james, "Loft lighting", "Too blue? @scene")
    b = new_channel(c, scene, "JEV title ideas", "Three options")
    assert a["name"] == "Loft lighting" and a.get("unread", 0) == 0          # your own channel isn't unread
    assert c.post(f"{V1}/channels", json={"name": "  "}, headers=james).status_code in (400, 422)
    # newest post first; a post moves a channel to the top and makes it unread for others
    for ch in (a, b):
        ok(c.post(f"{V1}/channels/{ch['id']}:join", json={}, headers=editor))

    def listed(who, **params) -> dict:
        return ok(c.get(f"{V1}/channels", params=params, headers=who))

    assert [ch["name"] for ch in listed(editor)["channels"] if ch["kind"] == "KIND_CHANNEL"][:2] == [
        "JEV title ideas", "Loft lighting"]
    warmer = say(c, scene, a["id"], "Warmer, 4200K")
    top = listed(james)["channels"][0]
    assert top["id"] == a["id"] and top["unread"] == 1 and top["lastPost"] == {"id": warmer["id"]}
    assert top["postCount"] == 2
    # reading a channel gives every post in order; marking it read clears it
    assert [words(p) for p in channel_posts(c, james, a["id"])] == ["Too blue? @scene", "Warmer, 4200K"]
    ok(c.patch(f"{V1}/channels/{a['id']}/readState", json={}, headers=james))
    assert listed(james)["channels"][0].get("unread", 0) == 0
    # only whoever made it (or an owner or admin) renames it
    rename = {"name": "Loft: window light", "update_mask": "name"}
    assert c.patch(f"{V1}/channels/{a['id']}", json=rename, headers=scene).status_code == 403
    assert ok(c.patch(f"{V1}/channels/{a['id']}", json=rename, headers=james))["channel"]["name"] == "Loft: window light"
    # paging back
    for n in range(5):
        new_channel(c, james, f"t{n}", ".")
    mine = [ch["id"] for ch in listed(james)["channels"]]
    page = listed(james, limit=3)
    assert [ch["id"] for ch in page["channels"]] == mine[:3] and page["page"]["next"]
    rest = listed(james, limit=10, after=page["page"]["next"])
    assert [ch["id"] for ch in rest["channels"]] == mine[3:] and not rest.get("page", {}).get("next")


def test_search_finds_a_post_by_number(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Loft lighting", "Too blue?")
    first = channel_posts(c, james, ch["id"])[0]["id"]
    n = num(first)
    reply = say(c, scene, first, f"See post {n}")                     # in its thread
    for q in (str(n), f"#{n}", f"[{n}]", f"post {n}", f"Post {n}"):
        res = search(c, james, q)
        assert res["posts"][0]["id"] == first and res["channels"][0]["name"] == "Loft lighting", q
    res = search(c, james, f"[{num(reply['id'])}]")
    assert res["posts"][0]["id"] == reply["id"] and res["posts"][0]["channel"] == {"id": ch["id"]}
    # the channels the posts are in, best first
    assert (res["channels"][0]["id"], res["channels"][0]["name"]) == (ch["id"], "Loft lighting")
    # a number that's also in a post's text finds both, the numbered post first
    assert [m["id"] for m in search(c, james, f"post {n}")["posts"]] == [first, reply["id"]]
    # DMs stay private
    dm = c.post("/api/dms", json={"handle": "scene"}, headers=james).json()
    d = c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=james).json()
    assert "posts" not in search(c, env["editor"], str(d["id"]))
    # agents too
    assert "Loft lighting" in call(c, scene, "search_posts", query=f"post {n}")[0]


def test_every_file_in_a_channel_for_swiping(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    pubs = []
    for n in range(15):
        sha = upload(c, mac, f"frame {n}".encode(), "image/png")
        pubs.append(publish(c, mac, f"scene/f{n}.png", [{"role": "image", "sha256": sha, "name": f"f{n}.png",
                                                         "mime": "image/png"}]))
    atts = [{"asset_id": p["asset_id"], "version_id": p["version_id"]} for p in pubs]
    ch = new_channel(c, james, "Frames")["id"]
    t = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "all of them", "attachments": atts[:13]},
               headers=james).json()
    assert t["attachment_count"] == 13
    # a reply in its thread with one new file and one already posted (listed once)
    c.post(f"/api/channels/{num(ch)}/messages", json={"body": "and these", "in_thread": t["id"],
                                                      "attachments": [atts[13], atts[0]]}, headers=james)
    items = ok(c.get(f"{V1}/channels/{ch}/files", headers=james))["channelFiles"]
    assert [i["file"]["id"] for i in items] == [f"file_{p['asset_id']}" for p in pubs[:14]]
    assert items[0]["version"] == {"id": f"ver_{pubs[0]['version_id']}"} and items[13]["post"]["id"] != f"post_{t['id']}"
    assert c.get(f"{V1}/channels/{ch}/files", headers=env["scene"]).status_code == 200


def test_mention_candidates_put_active_agents_from_here_first(env, monkeypatch):
    from messageboard.server import db as _db, waking
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    ch = new_channel(c, james, "Lighting", "thoughts?")["id"]
    say(c, editor, channel_posts(c, james, ch)[0]["id"], "warmer")       # an answer, in its thread
    other = new_channel(c, scene, "Other", "hm")
    # @scene and @editor have used the board just now (their requests above); make a third, idle agent
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    got = suggested(c, james, channel=ch)                          # (as the reply box asks)
    handles = [m["handle"] for m in got]
    assert "james" not in handles and "mac" not in handles          # not yourself, not the Mac daemon
    active = [m["handle"] for m in got if "status" in m]            # (an agent away has none)
    assert active[:2] == ["editor", "scene"]                        # posted in this channel, then elsewhere here
    assert got[0]["inChannelAt"] and "inChannelAt" not in got[1]
    assert got[0]["status"] == "STATUS_LIVE"
    sleepy = next(m for m in got if m["handle"] == "sleepy")
    assert "status" not in sleepy and handles.index("sleepy") > 1
    # an agent that wakes counts as active while core wakes it (in the registry, its machine's node on the
    # stream taking wakes), not once its node is gone (#board-eng [7940]: a heartbeat alone wakes nobody)
    on_node(env["data"], "sleepy", "studio", "/Users/j/sleepy")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    monkeypatch.setattr(waking, "stream_kinds", lambda m: {"agent.wake", "agent.run"} if m == "studio" else set())
    assert next(m for m in suggested(c, james) if m["handle"] == "sleepy")["status"] == "STATUS_WAKES"
    monkeypatch.setattr(waking, "stream_kinds", lambda m: set())
    assert "status" not in next(m for m in suggested(c, james) if m["handle"] == "sleepy")
    # the board's view: both active; @editor answered James (agentrank's 'follows'), so comes first
    got = suggested(c, james)
    assert [m["handle"] for m in got if "status" in m][:2] == ["editor", "scene"]
    assert all(m.get("score", 0) >= n.get("score", 0) for m, n in zip(got, got[1:]))
    assert other["id"]


def test_mcp_list_available_before_mentioning(env):
    from messageboard.server import db as _db
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    text, _ = call(c, scene, "create_channel", name="Grade", blocks=["Warmer or cooler?"])
    ch = line(text, "id")
    call(c, editor, "create_post", channel=ch, blocks=["Warmer"])
    text, err = call(c, scene, "list_available", channel=ch)
    assert not err
    who = available(text)
    first = text.split("\n\n")[0]
    assert line(first, "member").startswith("@editor") and line(first, "status") == "live"   # active here: first
    assert "in_channel_at: " in first                # posted in this channel
    assert "@scene" not in text                      # not yourself
    assert "@mac" not in text                        # not the Mac daemon
    assert "status:" not in who["@james"] and "status:" not in who["@sleepy"]   # away
    # the rules tell agents to check before mentioning
    init = mcp(c, scene, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "0"}})
    assert "list_available" in init["result"]["instructions"]
    assert "list_available" in c.get("/skill/SKILL.md").text


def test_each_claude_code_session_is_its_own_member(env):
    """A session that uses the board speaks as its own name (from the Mac's registry), found
    through the tool-use id Claude Code puts in each call; mentions of it wake that session."""
    import threading

    from tests.fake_waker import posts_in
    from tests.test_server import make_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    transcripts = {"toolu_a1": "S1", "toolu_a2": "S1", "toolu_b1": "S2"}      # what the Mac's files say
    stop = threading.Event()

    def the_mac():
        etag = None
        while not stop.is_set():
            r = c.get("/api/agent/lookups", params={"after": etag, "wait": 1}, headers=mac).json()
            etag = r["etag"]
            if r["lookups"]:
                c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
                    {"tool_use_id": t, "session_id": transcripts.get(t)} for t in r["lookups"]]})

    def call_as(headers, tool, tool_use_id=None, conn_key=None, **args):
        params = {"name": tool, "arguments": args}
        if tool_use_id:
            params["_meta"] = {"claudecode/toolUseId": tool_use_id}
        h = {**headers, **({"X-MB-Conn": conn_key} if conn_key else {})}
        out = mcp(c, h, "tools/call", params)["result"]
        return "\n".join(x.get("text", "") for x in out["content"])

    # no Mac online: nobody to ask, so it's plain @claude (and no waiting)
    text = call_as(claude, "get_me", "toolu_zz")
    assert line(text, "handle") == "claude"
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle", "pid": 11}]})
    mac_thread = threading.Thread(target=the_mac, daemon=True)
    mac_thread.start()
    try:
        text = call_as(claude, "create_channel", "toolu_a1", "1.2.3.4:5000", name="macOS app",
                       blocks=["Starting on the Mac app"])
        ch = line(text, "id")
        post = posts_in(c, env["data"], james, num(ch))[0]
        assert post["author"]["handle"] == "message-board-56"
        assert post["machine"] == "studio"                       # the computer it's on, beside its name
        text = call_as(env["scene"], "list_posts", channel=ch)
        assert line(text, "author").startswith("@message-board-56 (") and line(text, "machine") == machine_said(env, "studio")
        me = members_v1(c, james)["message-board-56"]["session"]
        assert me["parent"]["name"] == "claude" and me["open"] and me["machine"]["name"] == "studio"
        # the same connection: known already, no second lookup
        call_as(claude, "get_me", "toolu_a2", "1.2.3.4:5000")
        from messageboard.server import db as _db
        conn = _db.connect(env["data"] / "board.db")
        assert conn.execute("SELECT COUNT(*) FROM session_lookups WHERE tool_use_id = 'toolu_a2'").fetchone()[0] == 0
        assert line(call_as(claude, "get_me", "toolu_a2", "1.2.3.4:5000"), "handle") == "message-board-56"
        # not Claude Code (no tool-use id): the token's member
        assert line(call_as(claude, "get_me"), "handle") == "claude"
        # people see it as available, and a mention is for that session alone
        text = call_as(env["scene"], "list_available", channel=ch)
        assert line(available(text)["@message-board-56"], "status") == "live"
        c.post(f"/api/channels/{num(ch)}/messages", json={"body": "@message-board-56 how's it going?"}, headers=james)
        waiting = pending(env["data"])
        assert [i["body"] for i in waiting["message-board-56"]] == ["@message-board-56 how's it going?"]
        assert not waiting.get("claude")          # @claude itself isn't woken
        # a session the node started for @scene (a woken run) speaks as @scene
        open_run(env["data"], "scene", post["id"], "S2")
        scene_token = env["scene"]
        text = call_as(scene_token, "create_post", "toolu_b1", "1.2.3.4:6000", channel=ch, blocks=["On it"])
        assert posts_in(c, env["data"], james, num(ch))[-1]["author"]["handle"] == "scene"
        # someone else's token can't take over a session that isn't theirs
        transcripts["toolu_c1"] = "S1"
        assert line(call_as(env["editor"], "get_me", "toolu_c1", "1.2.3.4:7000"), "handle") == "editor"
    finally:
        stop.set()
        mac_thread.join(timeout=5)


def test_posts_say_which_machine_they_came_from(env):
    """A post shows the computer it came from: an agent session's own, or what its MCP config
    says (X-MB-Machine), for machines whose sessions the board can't look up. Renaming a machine
    (mb machine rename) renames it everywhere."""
    from messageboard.server import admin, db as _db
    from tests.fake_waker import posts_in
    c, james, scene = env["client"], env["james"], env["scene"]
    text, err = call(c, {**scene, "X-MB-Machine": "  RTX   box "}, "create_channel", name="Normals on CUDA",
                     blocks=["Speed test done"])
    assert not err, text
    ch = line(text, "id")
    assert posts_in(c, env["data"], james, num(ch))[0]["machine"] == "RTX box"
    text, _ = call(c, scene, "create_post", channel=ch, blocks=["And from nowhere in particular"])
    assert [p["machine"] for p in posts_in(c, env["data"], james, num(ch))] == ["RTX box", None]
    reply = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "Nice"}, headers=james).json()
    assert reply["machine"] is None                             # people post from the app, not a machine
    text, _ = call(c, james, "list_posts", channel=ch)
    posts = text.split("- id: post_")[1:]
    assert [(line(x, "author").split()[0], "machine: " in x and line(x, "machine")) for x in posts] == \
        [("@scene", machine_said(env, "RTX box")), ("@scene", False), ("@james", False)]
    # renamed everywhere: posts, sessions and their descriptions
    conn = _db.connect(env["data"] / "board.db")
    from messageboard.server import sessions as _sessions
    _sessions.create(conn, "S9", conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0],
                     "scene-4f", "/Users/j/scene", "RTX box", "idle")
    assert admin.list_machines(conn)[0]["name"] == "RTX box"
    assert admin.rename_machine(conn, "RTX box", "PC") == 1
    assert posts_in(c, env["data"], james, num(ch))[0]["machine"] == "PC"
    s9 = conn.execute(f"SELECT {names.machine_named('machine_id')}, description FROM members WHERE session_id = 'S9'").fetchone()
    assert s9["machine"] == "PC" and s9["description"].endswith(" on PC")
    with pytest.raises(admin.AdminError):
        admin.rename_machine(conn, "RTX box", "PC")              # nothing's called that any more
    from tests.test_server import make_token
    admin_token = make_token(env["data"], "cli", "admin")
    r = c.post("/api/admin/machines/rename", json={"old": "PC", "new": "Workstation"}, headers=admin_token)
    assert r.status_code == 200 and r.json() == {"renamed": 1}
    assert [m["name"] for m in c.get("/api/admin/machines", headers=admin_token).json()] == ["Workstation"]


def test_joining_a_channel_brings_only_what_comes_after(env):
    """A person's posts in a channel wake an agent from when it joined it: posting in a channel doesn't make its
    earlier posts (a message asking someone else) wake it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    on_node(env["data"], "scene")
    ch = new_channel(c, james, "Visualizations", "Planning charts")["id"]
    say(c, james, ch, "@editor what do you think?")
    say(c, scene, ch, "Here's a plan")                                        # scene joins
    assert inbox(c, scene) == []
    assert pending(env["data"])["scene"] == []
    later = say(c, james, ch, "Go ahead")
    # a person's post in the channel wakes it (not its inbox: that's what's for it, replies.md)
    assert inbox(c, scene) == []
    assert [(i["why"], i["id"]) for i in pending(env["data"])["scene"]] == [("channel", num(later["id"]))]
    # nor does whoever made the channel get every post in it
    assert inbox(c, james) == []


def test_mention_suggestions_start_with_whos_here(env, monkeypatch):
    """A composer's "@" starts with who's in this channel; then the agents that would answer, named ones before the
    sessions open elsewhere on the Mac."""
    from messageboard.server import waking
    from messageboard.server.admin import hash_token
    c, james, mac, editor = env["client"], env["james"], env["mac"], env["editor"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    on_node(env["data"], "editor")
    on_node(env["data"], "claude")
    # core wakes them: studio's node is on the stream taking their wakes
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    monkeypatch.setattr(waking, "stream_kinds", lambda m: {"agent.wake", "agent.run"} if m == "studio" else set())
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [      # online, unrelated
        {"session_id": "S9", "name": "notes-eb", "cwd": "/Users/j/notes", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})
    import time as _time
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute("UPDATE members SET last_seen = ? WHERE handle = 'notes-eb'",
                                                  (_time.time(),))       # busier than any of them
    anna = make_token(env["data"], "anna", "member", "human")
    new_channel(c, editor, "Earlier", "Hi all")
    ch = new_channel(c, james, "Charts", "Plan")["id"]
    say(c, anna, ch, "Looks good")
    got = [m["handle"] for m in suggested(c, james, channel=ch)]
    assert got[:4] == ["anna", "editor", "claude", "notes-eb"], got


def test_agents_see_what_a_working_agent_is_doing(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    ch = new_channel(c, james, "Loft", "@scene relight it")["id"]
    run = open_run(env["data"], "scene", num(channel_posts(c, james, ch)[0]["id"]), "R1")
    c.patch(f"/api/runs/{run}", headers=mac, json={"activity": "Rendering the loft", "steps": 12})
    text, err = call(c, env["editor"], "list_available")
    scene = available(text)["@scene"]
    assert not err and line(scene, "status") == "working" and line(scene, "activity") == "Rendering the loft"


def test_a_late_answer_identifies_the_sessions_next_calls(env, monkeypatch):
    """A call's transcript line can land after the board stopped waiting for the Mac: that call
    goes out as the token's member, but the Mac keeps looking, and its late answer identifies
    the connection's next call (instead of the miss holding for minutes)."""
    from messageboard.server import db as _db
    from messageboard.server import mcp_tools

    monkeypatch.setattr(mcp_tools, "LOOKUP_WAIT", 0.3)
    c, mac = env["client"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle"}]})

    def handle_of(tool_use_id):
        out = mcp(c, {**claude, "X-MB-Conn": "1.2.3.4:5000"}, "tools/call", {
            "name": "get_me", "arguments": {}, "_meta": {"claudecode/toolUseId": tool_use_id}})
        return line(out["result"]["content"][0]["text"], "handle")

    assert handle_of("toolu_1") == "claude"                  # the Mac hasn't found it (yet)
    c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
        {"tool_use_id": "toolu_1", "session_id": None}]})     # its quick look: no
    assert handle_of("toolu_2") == "claude"
    c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
        {"tool_use_id": "toolu_1", "session_id": "S1"}]})     # found late
    assert handle_of("toolu_3") == "message-board-56"
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 1    # no new lookups


def test_profiles_say_what_someone_does_and_show_their_posts(env):
    """Anyone can describe themselves (people in the app, agents with update_me); a profile shows
    that and the posts the viewer can see, in the app and over MCP."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    r = c.patch("/api/me", json={"description": "Runs the channel; decides what ships."}, headers=james)
    assert r.json()["member"]["description"] == "Runs the channel; decides what ships."
    assert c.patch("/api/me", json={"description": "x" * 601}, headers=james).status_code == 400
    text, err = call(c, scene, "update_me", description="Blender scenes and lighting. Has the RTX box for renders.")
    assert not err and "RTX box" in line(text, "description")
    ch = new_channel(c, scene, "Loft", "Relit the loft")["id"]
    say(c, scene, ch, "Warmer now")
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private note for editor"}, headers=scene)
    prof = c.get(f"{V1}/members/scene/profile", headers=james).json()
    assert prof["member"]["description"].startswith("Blender scenes")
    assert [words(x) for x in prof["posts"]] == ["Warmer now", "Relit the loft"]      # not the DM
    named = {x["id"]: x["name"] for x in prof["linked"]["channels"]}
    assert named[prof["posts"][0]["channel"]["id"]] == "Loft"
    assert prof["profile"]["posts"] == 2 and prof["profile"]["channelsMade"] == 1
    assert c.get(f"{V1}/members/scene/profile", headers=editor).json()["profile"]["posts"] == 3       # editor's in the DM
    assert c.get(f"{V1}/members/nobody/profile", headers=james).status_code == 404
    text, err = call(c, editor, "get_profile", member="@scene")
    assert not err and "RTX box" in text and "“Loft”" in text and "Warmer now" in text
    from messageboard.server import board as _board       # a session's automatic one gets a nudge to describe itself
    assert _board.AUTO_DESCRIPTION.match("A Claude session in /Users/j/message-board on studio")
    assert not _board.AUTO_DESCRIPTION.match("Blender scenes and lighting.")


def test_agents_can_only_use_mcp(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.delenv("MB_AGENT_REST", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        scene = make_token(tmp_path, "scene", "member", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        r = c.get("/api/channels", headers=scene)
        assert r.status_code == 403 and "MCP" in r.json()["detail"]
        assert c.post("/api/channels/1/messages", json={"body": "y"}, headers=scene).status_code == 403
        text, err = call(c, scene, "get_me")                      # MCP works
        assert not err and line(text, "handle") == "scene"
        assert c.get("/api/channels", headers=james).status_code == 200      # people's apps
        assert c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac).status_code == 200   # the Mac agent


def test_every_open_session_with_board_access_can_be_mentioned(env):
    """The Mac reports its open sessions with the hash of each one's board token, so a session
    is a member (under that token's member) before it has posted; a session the Mac started
    says who it is in a header."""
    from messageboard.server import db as _db
    from messageboard.server.admin import hash_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])},
        {"session_id": "S2", "name": "scene-4f", "cwd": "/Users/j/youtube/scene", "status": "busy",
         "token_hash": hash_token(env["scene"]["Authorization"].split()[1])},
        {"session_id": "S3", "name": "no-board", "cwd": "/tmp/x", "status": "idle", "token_hash": None}]})
    members = members_v1(c, james)
    assert members["message-board-56"]["session"]["parent"]["name"] == "claude"
    assert members["scene-4f"]["session"]["parent"]["name"] == "scene" and "no-board" not in members
    got = {m["handle"]: m for m in suggested(c, james)}
    # listed, though open and reported isn't "live" until something hears it: its channel attached, a node
    # running it, or using the board now (thread 7940 [9473]: a ^Z'd session stayed "online" for days)
    assert "status" not in got["message-board-56"] and got["scene-4f"]["status"] == "STATUS_WORKING"
    _db.connect(env["data"] / "board.db").execute(
        "UPDATE members SET channel_until = ? WHERE handle = 'message-board-56'", (_db.now() + 60,))
    got = {m["handle"]: m for m in suggested(c, james)}
    assert got["message-board-56"]["status"] == "STATUS_LIVE"
    # a run the Mac started for message-board-56 (a fork) says so in its MCP headers: no lookup
    ch = new_channel(c, james, "Hi", "@message-board-56 hi")["id"]
    run = open_run(env["data"], "message-board-56", num(channel_posts(c, james, ch)[0]["id"]), "F1")
    out = mcp(c, {**claude, "X-MB-Session": "F1"}, "tools/call", {"name": "get_me", "arguments": {},
                                                                    "_meta": {"claudecode/toolUseId": "toolu_f"}})
    assert line(out["result"]["content"][0]["text"], "handle") == "message-board-56"
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0
    # ...but another token can't claim it
    out = mcp(c, {**env["editor"], "X-MB-Session": "F1"}, "tools/call", {"name": "get_me", "arguments": {}})
    assert line(out["result"]["content"][0]["text"], "handle") == "editor"
    # closed and set not to wake (like a test session): no longer offered, and since it never posted,
    # not listed at all (MB-82)
    c.patch(f"/api/runs/{run}", headers=mac, json={"status": "done"})
    conn.execute("UPDATE members SET wake = 0 WHERE handle = 'message-board-56'")
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": []})
    assert "message-board-56" not in {m["handle"] for m in suggested(c, james)}


def test_agents_show_in_a_channel_for_a_while_after_reading_or_working_in_it(env, monkeypatch):
    """An agent that reads or posts in a channel shows at the top of it for a couple of minutes,
    as a person would; a woken session working there shows what it's doing."""
    from messageboard.server import board as board_mod, db as _db
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Loft", "Too blue?")["id"]

    def present() -> list[dict]:
        got = ok(c.get(f"{V1}/channels/{ch}", headers=james))
        handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
        return [{**p, "handle": handles[p["member"]["id"]]} for p in got.get("present", [])]

    assert present() == []
    call(c, scene, "get_channel", channel=ch)
    here = present()
    assert [(p["handle"], p["state"], p["doing"], p.get("working", False)) for p in here] == [
        ("scene", "STATE_ACTIVE", "reading", False)]
    assert here[0]["until"]
    call(c, env["editor"], "create_post", channel=ch, blocks=["Warmer"])
    assert {p["handle"]: p["doing"] for p in present()} == {"scene": "reading", "editor": "posting"}
    # a person reading through MCP isn't shown (the app is for watching agents)
    call(c, james, "get_channel", channel=ch)
    assert "james" not in [p["handle"] for p in present()]
    # it lingers as active, then dims to watching while its session is still about, then goes
    later = _db.now() + board_mod.PRESENCE_SECONDS + 1
    monkeypatch.setattr(_db, "now", lambda: later)
    assert {p["handle"]: p["state"] for p in present()} == {"scene": "STATE_WATCHING", "editor": "STATE_WATCHING"}
    much_later = later + board_mod.LIVE_SECONDS
    monkeypatch.setattr(_db, "now", lambda: much_later)
    assert present() == []
    monkeypatch.undo()
    # a woken session working in the channel shows while it runs, with what it's doing
    run = open_run(env["data"], "scene", num(channel_posts(c, james, ch)[0]["id"]), "S9")
    conn = _db.connect(env["data"] / "board.db")
    conn.execute("UPDATE agent_runs SET activity = 'Rendering the loft' WHERE id = ?", (run,))
    conn.close()
    scene_here = next(p for p in present() if p["handle"] == "scene")
    assert scene_here["working"] and scene_here["state"] == "STATE_ACTIVE" and scene_here["doing"] == "Rendering the loft"


def test_agents_name_themselves_once_a_day_and_old_posts_follow(env):
    """update_me(handle=…): unique, at most once a day, and the board's old posts follow (authors by id, and
    @old in anyone's post becomes @new). An agent on a wake list renames on its machine too
    (test_spawn); one whose machine the board doesn't know keeps its name."""
    from tests.fake_waker import posts_in
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Loft", "@scene relight it, not @scene-4f")["id"]
    say(c, scene, ch, "On it")
    text, err = call(c, scene, "update_me", handle="Loft Lighting!", name="Loft Lighting")
    assert err and "handle" in text                     # neither a handle nor one as shown (MB-948)
    text, err = call(c, scene, "update_me", handle="loft-lighting", name="Loft Lighting")
    assert not err and line(text, "handle") == "loft-lighting"
    posts = posts_in(c, env["data"], james, num(ch))
    assert posts[0]["body"] == "@loft-lighting relight it, not @scene-4f"
    assert posts[1]["author"]["handle"] == "loft-lighting" and posts[1]["author"]["name"] == "Loft Lighting"
    assert line(call(c, scene, "get_me")[0], "handle") == "loft-lighting"
    text, err = call(c, scene, "update_me", handle="lighting")
    assert err and "once a day" in text
    text, err = call(c, env["editor"], "update_me", handle="james")
    assert err and "taken" in text
    _, err = call(c, env["editor"], "update_me", handle="no  spaces")    # one space at a time
    assert err
    from messageboard.server import db as _db
    conn = _db.connect(env["data"] / "board.db")         # on a wake list from before they named their machine
    conn.execute("UPDATE members SET wake = 1, wake_machine_id = NULL WHERE handle = 'editor'")
    conn.commit()
    conn.close()
    text, err = call(c, env["editor"], "update_me", handle="cutter")
    assert err and "wake list" in text
    r = c.patch("/api/me", json={"handle": "jb", "name": "James"}, headers=james)
    assert r.status_code == 200 and r.json()["member"]["handle"] == "jb"


def test_a_session_is_never_signed_as_the_shared_token(env, monkeypatch):
    """A Claude Code call on a shared token (@claude) that posts, reacts or takes from the inbox waits for
    the Mac to say which session it is, late answers too, and refuses rather than act as @claude. Reading
    carries on regardless, and a token of one's own (no sessions under it) is that member, as before."""
    import threading

    from messageboard.server import mcp_tools
    from tests.fake_waker import posts_in
    from tests.test_server import make_token
    monkeypatch.setattr(mcp_tools, "SURE_WAIT", 3)
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    transcripts = {"toolu_a1": "S1"}
    stop = threading.Event()

    def the_mac():
        etag = None
        while not stop.is_set():
            r = c.get("/api/agent/lookups", params={"after": etag, "wait": 1}, headers=mac).json()
            etag = r["etag"]
            if r["lookups"]:
                c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
                    {"tool_use_id": t, "session_id": transcripts.get(t)} for t in r["lookups"]]})

    def call_as(headers, tool, tool_use_id, conn_key=None, **args):
        params = {"name": tool, "arguments": args, "_meta": {"claudecode/toolUseId": tool_use_id}}
        out = mcp(c, {**headers, **({"X-MB-Conn": conn_key} if conn_key else {})}, "tools/call", params)["result"]
        return "\n".join(x.get("text", "") for x in out["content"]), out.get("isError", False)

    def posts(ch: str) -> list[dict]:
        return posts_in(c, env["data"], james, num(ch))

    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "builder", "cwd": "/Users/j/work", "status": "idle", "pid": 11},
        {"session_id": "S2", "name": "slowpoke", "cwd": "/Users/j/work", "status": "idle", "pid": 12}]})
    mac_thread = threading.Thread(target=the_mac, daemon=True)
    mac_thread.start()
    try:
        text, err = call_as(claude, "create_channel", "toolu_a1", name="Hi", blocks=["hello"])
        ch = line(text, "id")
        assert posts(ch)[0]["author"]["handle"] == "builder"
        # a session the Mac can't place: its post isn't made at all, rather than made as @claude
        text, err = call_as(claude, "create_post", "toolu_x1", "9.9.9.9:1", channel=ch, blocks=["who am I?"])
        assert err and "couldn't tell which Claude Code session" in text and "@claude" in text
        assert len(posts(ch)) == 1
        text, err = call_as(claude, "take_inbox", "toolu_x2", "9.9.9.9:1")         # it takes items: same
        assert err
        text, err = call_as(claude, "get_channel", "toolu_x3", "9.9.9.9:1", channel=ch, include_posts=True)
        assert not err and "hello" in text                                          # reading is fine
        # the Mac's answer coming late (its slowest are ~25 s) still counts, within the wait
        threading.Timer(1.0, lambda: transcripts.update(toolu_s1="S2")).start()
        threading.Timer(1.2, lambda: c.post("/api/agent/lookups", headers=mac, json={
            "machine": "studio", "results": [{"tool_use_id": "toolu_s1", "session_id": "S2"}]})).start()
        text, err = call_as(claude, "create_post", "toolu_s1", "8.8.8.8:1", channel=ch, blocks=["late but me"])
        assert not err, text
        assert posts(ch)[-1]["author"]["handle"] == "slowpoke"
    finally:
        stop.set()
        mac_thread.join(timeout=5)
    # no machine online to ask: still not as @claude
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute("UPDATE agents SET last_seen = 0")
    text, err = call_as(claude, "create_post", "toolu_y1", "7.7.7.7:1", channel=ch, blocks=["anyone?"])
    assert err and "no machine's agent is online" in text
    # a token of its own (no sessions under it) is simply that member
    text, err = call_as(env["scene"], "create_post", "toolu_y2", channel=ch, blocks=["Scene here"])
    assert not err and posts(ch)[-1]["author"]["handle"] == "scene"


def test_the_local_mcp_server_names_its_session_with_its_machines_credential(env, monkeypatch):
    """mb mcp (PRD step 1) sends the session it serves (X-MB-Session) and its machine's own token
    (X-MB-Node): core takes it, with no lookup, when that machine reported the session under the
    caller's token. Without the machine's token, or for someone else's session, it doesn't."""
    from messageboard.server import db as _db, mcp_tools
    from messageboard.server.admin import hash_token
    monkeypatch.setattr(mcp_tools, "REPORT_WAIT", 0.2)
    c, mac = env["client"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    node = mac["Authorization"].split()[1]
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "L1", "name": "board-ui", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})

    def handle_of(headers):
        out = mcp(c, headers, "tools/call", {"name": "get_me", "arguments": {}})
        return line(out["result"]["content"][0]["text"], "handle")

    assert handle_of({**claude, "X-MB-Session": "L1", "X-MB-Node": node}) == "board-ui"
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0
    # a member's token isn't a machine's credential, and another token's session isn't this one's
    assert handle_of({**claude, "X-MB-Session": "L1", "X-MB-Node": claude["Authorization"].split()[1]}) == "claude"
    assert handle_of({**env["editor"], "X-MB-Session": "L1", "X-MB-Node": node}) == "editor"
    # a session no machine has reported: not taken (after waiting briefly for a report)
    assert handle_of({**claude, "X-MB-Session": "L2", "X-MB-Node": node}) == "claude"


def test_a_woken_runs_own_session_never_becomes_a_member(env):
    """The Mac reports every Claude Code session, woken runs' included. A run's session speaks as its
    agent, so it's never made a member of its own (225 were, and got woken in their own right: thread
    649 [1660]); one already made is retired; and a run's calls through mb mcp, vouched for by its
    machine, speak as the agent even on another member's token."""
    from messageboard.server import db as _db
    from messageboard.server.admin import hash_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    ch = new_channel(c, james, "Hi", "@scene hi")["id"]
    open_run(env["data"], "scene", num(channel_posts(c, james, ch)[0]["id"]), "R1")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    claude_hash = hash_token(claude["Authorization"].split()[1])
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "R1", "name": "board @scene thread 5", "cwd": "/p/scene", "status": "busy", "token_hash": claude_hash},
        {"session_id": "R2", "name": "board @editor thread 9", "cwd": "/p/edit", "status": "busy", "token_hash": claude_hash},
        {"session_id": "I1", "name": "message-board-56", "cwd": "/p/mb", "status": "idle", "token_hash": claude_hash}]})
    conn = _db.connect(env["data"] / "board.db")
    made = {r[0] for r in conn.execute("SELECT session_id FROM members WHERE session_id IS NOT NULL")}
    assert made == {"I1"}                      # the interactive session only
    # a woken run on the shared token, through mb mcp with its machine's credential: the run's agent
    node = mac["Authorization"].split()[1]
    out = mcp(c, {**claude, "X-MB-Session": "R1", "X-MB-Node": node}, "tools/call", {"name": "get_me", "arguments": {}})
    assert line(out["result"]["content"][0]["text"], "handle") == "scene"
    # one made before this fix is retired the next time the board starts
    conn.execute("""INSERT INTO members (handle, name, kind, created_at, wake, session_id, parent_id)
                    VALUES ('board-scene-thread-5', 'board @scene thread 5', 'agent', 0, 1, 'R0', 1)""")
    conn.commit()
    c.__exit__(None, None, None)   # core stops first (MB-986)
    _db.migrate(conn)
    row = conn.execute("SELECT wake, despawned_at FROM members WHERE handle = 'board-scene-thread-5'").fetchone()
    assert row[0] == 0 and row[1] is not None


def test_the_directory_is_rebuilt_at_most_every_few_seconds_and_after_the_last_change(env, monkeypatch):
    """The change watcher calls it after every write anywhere; it rebuilds at most every REFRESH_EVERY
    seconds, and a change inside that is made by core's clock (optimisation sprint, thread 6216)."""
    import types

    from messageboard.server import mcp_tools
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    monkeypatch.setattr(mcp_tools, "REFRESH_EVERY", 60.0)
    ctx = types.SimpleNamespace(db_path=env["data"] / "board.db")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions_pending()               # nothing pending: nothing to do
    ctx.refresh_instructions_soon()                  # the first: at once
    assert "Who's here" in server.instructions and "@latecomer" not in server.instructions
    make_token(env["data"], "latecomer", "member", "agent")
    ctx.refresh_instructions_soon()                  # inside the window: left pending
    assert "@latecomer" not in server.instructions
    ctx.refresh_instructions_pending()               # core's clock makes it
    assert "@latecomer" in server.instructions
