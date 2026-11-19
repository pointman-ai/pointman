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


def test_threads_mentions_and_inbox(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    root = c.post(f"/api/channels/{general}/messages", json={"body": "Can you re-light the set? @scene"},
                  headers=james).json()
    assert root["mentions"] == ["scene"] and root["author"]["handle"] == "james"

    inbox = c.get("/api/inbox", params={"newest_first": False}, headers=scene).json()
    assert [(i["why"], i["message"]["id"]) for i in inbox["items"]] == [("mention", root["id"])]
    assert inbox["unread"] == 1
    c.post("/api/inbox/seen", json={"message_id": root["id"]}, headers=scene)
    assert c.get("/api/inbox", headers=scene).json()["unread"] == 0

    reply = c.post(f"/api/channels/{general}/messages", json={"body": "On it", "thread_id": root["id"]},
                   headers=scene).json()
    assert reply["thread_id"] == root["id"]
    # replying to a reply stays in the same thread
    again = c.post(f"/api/channels/{general}/messages", json={"body": "thanks", "thread_id": reply["id"]},
                   headers=james).json()
    assert again["thread_id"] == root["id"]
    thread = c.get(f"{V1}/threads/thr_{root['id']}", headers=james).json()["thread"]
    posts = c.get(f"{V1}/posts", params={"thread": f"thr_{root['id']}"}, headers=james).json()["posts"]
    assert thread["replies"] == 2 and [words(m) for m in posts[1:]] == ["On it", "thanks"]
    # a plain post in james's thread isn't in his inbox any more (only replies to his posts are: replies.md); the
    # channel shows only top-level messages
    assert [i["why"] for i in c.get("/api/inbox", headers=james).json()["items"]] == []
    assert [m["id"] for m in c.get(f"/api/channels/{general}/messages", headers=james).json()["messages"]] == [root["id"]]

    # unread threads, read markers, reactions
    editor_view = next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)
    assert editor_view["unread"] == 1 and editor_view["last_message"]["author"] == "james"
    c.patch(f"{V1}/threads/thr_{root['id']}/readState", json={}, headers=env["editor"])
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 0
    # a new reply makes the thread unread again, for everyone but its author
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "one more thing"}, headers=scene)
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 1
    c.patch(f"{V1}/channels/ch_{general}/readState", json={"through": {"id": f"thr_{root['id']}"}},
            headers=env["editor"])
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 0
    r = c.post(f"{V1}/posts/post_{root['id']}/reactions", json={"emoji": "👀"}, headers=scene)
    assert r.status_code == 201 and [m["handle"] for m in r.json()["linked"]["members"]] == ["scene"]
    assert c.delete(f"{V1}/posts/post_{root['id']}/reactions/👀", headers=scene).status_code == 200
    assert "reactions" not in c.get(f"{V1}/posts/post_{root['id']}", headers=scene).json().get("activity", {})

    # only the author edits (UpdatePost, since the switch: /api's edit went with it)
    post = f"/v1/workspaces/ws_1/posts/post_{root['id']}"
    assert c.patch(post, json={"blocks": [{"text": {"markdown": "x"}}]}, headers=scene).status_code == 403
    assert c.patch(post, json={"blocks": [{"text": {"markdown": "Re-light it please"}}]}, headers=james).status_code == 200


def test_pending_wakes_looks_only_where_something_is_waiting(env):
    """pending_wakes runs on every commit, so it only reads the inboxes of agents that have
    something there (a mention, a DM, a reply in their thread), and finds the same as before."""
    from messageboard.server import board, db as _db
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    on_node(env["data"], "scene", "mac")
    on_node(env["data"], "editor", "mac")
    conn = _db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "editor")}
    assert board.pending_wakes(conn) == {"scene": [], "editor": []} and board._maybe_inbox(conn) == set()

    root = c.post(f"/api/channels/{general}/messages", json={"body": "@scene a look at the set?"}, headers=james).json()
    assert board._maybe_inbox(conn) == {ids["scene"]}
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "On it"}, headers=env["scene"])
    c.post("/api/inbox/seen", json={"message_id": root["id"]}, headers=env["scene"])
    assert board._maybe_inbox(conn) == set()
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "warmer, please"}, headers=james)   # a person's, in its thread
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
    general = channel_id(c, james, "general")
    body = "`@scene` and ``@editor`` still start fresh sessions\n```\n@editor\n```\nbut this asks @scene"
    msg = c.post(f"/api/channels/{general}/messages", json={"body": body}, headers=james).json()
    assert msg["mentions"] == ["scene"]
    # a search filter written out names a handle without mentioning it
    assert board.mentioned_handles("try from:@editor in:#general, or ask @scene") == {"scene"}
    c.patch(f"/v1/workspaces/ws_1/posts/post_{msg['id']}", json={"blocks": [{"text": {"markdown": "`@scene` only"}}]},
            headers=james)
    assert c.get("/api/inbox", headers=env["scene"]).json()["items"] == []
    assert c.get("/api/inbox", headers=env["editor"]).json()["items"] == []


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
    assert [i["why"] for i in c.get("/api/inbox", headers=agent).json()["items"]] == ["mention"]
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
    assert dm["kind"] == "dm" and dm["title"] == "Editor"
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=env["james"])
    assert c.get(f"/api/channels/{dm['id']}/messages", headers=env["scene"]).status_code == 404
    assert c.post(f"/api/channels/{dm['id']}/messages", json={"body": "hi"}, headers=env["scene"]).status_code == 400
    assert [i["why"] for i in c.get("/api/inbox", headers=env["editor"]).json()["items"]] == ["dm"]
    # the same pair gets the same DM
    assert c.post("/api/dms", json={"handle": "james"}, headers=env["editor"]).json()["id"] == dm["id"]


def test_files_are_only_posted_where_someone_asks(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    a = upload(c, mac, b"one")
    b = upload(c, mac, b"two")
    # published with no target: stored (a file page), but nothing is posted anywhere
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": a, "name": "a.png"}])
    assert [ch["name"] for ch in c.get("/api/channels", headers=james).json()] == ["general"]

    # a sync: the folder's changes go into its own thread, a burst of files shares one post
    general = channel_id(c, james, "general")
    sync = c.post("/api/syncs", json={"path": "scene/work", "channel_id": general, "title": "Work in progress"},
                  headers=james).json()
    assert sync["thread_title"] == "Work in progress" and sync["path"] == "scene/work"
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": b, "name": "a.png"}], post={"sync_id": sync["id"]})
    publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": a, "name": "b.png"}], post={"sync_id": sync["id"]})
    thread = c.get(f"/api/threads/{sync['thread_id']}", headers=james).json()
    assert thread["thread"]["sync"]["path"] == "scene/work" and thread["thread"]["title"] == "Work in progress"
    synced = [m for m in thread["posts"] if m["attachments"]]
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
    # stopping it says so in the thread
    assert c.delete(f"/api/syncs/{sync['id']}", headers=james).status_code == 200
    assert "Stopped auto-syncing" in c.get(f"/api/threads/{sync['thread_id']}", headers=james).json()["posts"][-1]["body"]
    assert c.get("/api/syncs", headers=james).json() == []

    # `mb push` straight into a new thread
    out = publish(c, mac, "scene/work/c.png", [{"role": "image", "sha256": b, "name": "c.png"}],
                  post={"channel_id": general, "title": "Look at this"})
    assert c.get(f"/api/messages/{out['message_id']}", headers=james).json()["title"] == "Look at this"

    # a Resolve preview someone asked for goes to the project's "Resolve previews" thread
    req = c.post("/api/requests", json={"kind": "resolve_render", "params": {}}, headers=james).json()
    v = publish(c, mac, "resolve/previews/edit.mp4", [{"role": "video", "sha256": a, "name": "edit.mp4"}],
                kind="timeline", post={"request_id": req["id"]})
    posted = c.get(f"/api/messages/{v['message_id']}", headers=james).json()
    root = c.get(f"/api/threads/{posted['thread_id']}", headers=james).json()["thread"]
    assert root["title"] == "Resolve previews"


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
    """A typed id's number (thr_5: 5), as /api's routes take it."""
    return int(typed_id.rsplit("_", 1)[1])


V1 = "/v1/workspaces/ws_1"


def words(post: dict) -> str:
    """A /v1 post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def members_v1(c, who) -> dict[str, dict]:
    """ListMembers, by handle."""
    return {m["handle"]: m for m in c.get(f"{V1}/members", headers=who).json()["members"]}


def suggested(c, who, **refs) -> list[dict]:
    """ListAvailable: whom the reply box suggests after "@", best first, each with its handle (`thread`, `channel`:
    where you're writing)."""
    got = c.get(f"{V1}/available", params=refs, headers=who).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**a, "handle": handles[a["member"]["id"]]} for a in got.get("available", [])]


def search(c, who, query: str) -> dict:
    """SearchPosts: posts best first, their threads, and files."""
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
    assert {"take_inbox", "create_post", "share_file", "list_threads", "get_thread"} <= tools
    # what a woken run answers with comes with the session, not behind Claude Code's tool search (MB-203)
    loaded = {t["name"] for t in listed if (t.get("_meta") or {}).get("anthropic/alwaysLoad") is True}
    assert loaded == {"take_inbox", "get_thread", "get_post", "create_post", "create_reaction"}

    text, err = call(c, scene, "get_me")
    assert not err and line(text, "handle") == "scene"

    text, err = call(c, scene, "create_thread", channel="#general", blocks=["Lighting pass done. @james take a look?"])
    assert err and "title" in text            # a new thread needs a title
    text, err = call(c, scene, "create_thread", channel="#general", title="Lighting pass",
                     blocks=["Lighting pass done. @james take a look?"])
    assert not err and line(text, "title") == "Lighting pass" and line(text, "channel").startswith("#general (ch_")
    tid = line(text, "id")
    text, _ = call(c, james, "take_inbox")
    assert line(text, "why") == "mention" and line(text, "thread") == f"“Lighting pass” ({tid})"
    assert "Lighting pass done" in text
    assert call(c, james, "take_inbox")[0] == "None."

    text, _ = call(c, scene, "list_threads", channel="#general")
    assert line(text, "id") == tid and line(text, "title") == "Lighting pass" and line(text, "started_by").startswith("@scene")
    text, err = call(c, james, "create_post", thread=tid, blocks=["Looks good"])
    assert not err and line(text, "thread") == f"“Lighting pass” ({tid})"
    text, _ = call(c, scene, "get_thread", thread=tid, include_posts=True)
    assert line(text, "title") == "Lighting pass" and "Looks good" in text
    text, err = call(c, scene, "create_thread", channel="@editor", title="Intro", blocks=["Can you cut the intro?"])
    assert not err                            # in the DM with @editor
    text, _ = call(c, env["editor"], "take_inbox")
    assert line(text, "why") == "dm" and "Can you cut the intro?" in text and line(text, "author").startswith("@scene")

    text, err = call(c, scene, "list_threads", channel="#nope")
    assert err and "no channel #nope" in text
    _, err = call(c, {"Authorization": "Bearer wrong"}, "get_me")
    assert err

    # share_file queues a publish request for the Mac, posting as the agent that asked, in a thread
    text, err = call(c, scene, "share_file", path="scene/work/v4.png", thread=tid, text="v4", wait="0")
    assert not err and line(text, "job").startswith("job_") and "post:" not in text, text   # queued for the Mac
    req = c.get("/api/requests", headers=james).json()[0]
    assert req["params"]["path"] == "scene/work/v4.png" and req["created_by"] == "scene"
    assert req["params"]["thread_id"] == num(tid)
    _, err = call(c, scene, "share_file", path="scene/work/v4.png", wait="0")
    assert err                                 # nowhere to post it

    # syncs: set up, listed, stopped
    text, err = call(c, scene, "create_sync", path="scene/renders", channel="#general", title="Renders")
    assert not err and line(text, "path") == "scene/renders" and line(text, "thread").startswith("“Renders” (thr_")
    text, _ = call(c, scene, "list_syncs")
    assert line(text, "path") == "scene/renders" and line(text, "thread").startswith("“Renders” (thr_")
    sid = line(text, "id")
    text, _ = call(c, scene, "list_threads", channel="#general")
    assert "sync:\n  id: " + sid + "\n  path: scene/renders" in text
    text, err = call(c, scene, "delete_sync", sync=sid)
    assert not err and text == "Done." and call(c, scene, "list_syncs")[0] == "None."
    _, err = call(c, scene, "share_file", path="/etc/passwd", channel="general", wait="0")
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
    item = c.get("/api/inbox", headers=scene).json()["items"][0]
    assert item["why"] == "mention" and item["message"]["kind"] == "note"
    assert "at 1:21" in item["message"]["body"] and item["message"]["attachments"][0]["asset"]["id"] == a["asset_id"]
    # never posted anywhere yet: it starts a "Notes on …" thread in the project's category
    assert item["message"]["channel_id"] == channel_id(c, james, "scene")
    assert item["message"]["title"] == "Notes on cut.mp4"
    # once it's in a thread, notes that mention someone reply there
    note2 = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james,
                   json={"body": "@scene and here", "timecode": 90}).json()
    reply = c.get(f"/api/messages/{note2['message_id']}", headers=james).json()
    assert reply["thread_id"] == item["message"]["id"]
    # a note without mentions stays on the file only
    plain = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james, json={"body": "nice"}).json()
    assert plain["message_id"] is None
    # the file lists where it came up
    where = c.get(f"/api/assets/{a['asset_id']}/messages", headers=james).json()
    assert {m["kind"] for m in where} == {"note"} and where[0]["channel_title"] == "#scene"
    # agents reading the thread see the note's place in the file
    text, _ = call(c, scene, "get_thread", thread=item["message"]["id"], include_posts=True)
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


def test_replies_need_no_channel_and_the_directory_rides_in_the_instructions(env, monkeypatch):
    c, scene, james = env["client"], env["scene"], env["james"]
    text, err = call(c, james, "create_thread", channel="#general", title="Loft render", blocks=["@scene render the loft?"])
    root = line(text, "id")
    text, err = call(c, scene, "create_post", blocks=["On it"], thread=root)
    assert not err and line(text, "thread") == f"“Loft render” ({root})"
    posts = c.get(f"{V1}/posts", params={"thread": root}, headers=james).json()["posts"]
    assert [words(m) for m in posts[1:]] == ["On it"]
    _, err = call(c, scene, "create_post", blocks=["where does this go?"])
    assert err

    # MB_MCP_VARIANT=dyn: the instructions list who's here and the channels
    from messageboard.server import mcp_tools
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    c.app.state.mcp  # built
    import types
    ctx = types.SimpleNamespace(db_path=c.app.state.data_dir / "board.db")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions()
    text = server.instructions
    assert "@scene" in text and "@james" in text and "#general" in text and "Who's here" in text


def test_the_instructions_fit_what_claude_code_keeps(env, monkeypatch):
    """Claude Code keeps the first 2048 characters of a server's instructions. The rules and the
    directory fit in that, however busy the board: channel topics go first, then the open sessions,
    then long descriptions. The Mac daemon isn't listed (a mention does nothing for it)."""
    import types

    from messageboard.server import mcp_tools
    c, james = env["client"], env["james"]
    for i in range(10):
        c.post("/api/channels", headers=james, json={
            "name": f"project-{i}", "topic": "Work in progress for a long project name: new files from the Mac land here"})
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
    assert "call list_available first (no arguments needed)" in text and text.rstrip().endswith("#project-9")
    assert "a web page (page=its https link" in text                     # thread 5404 [7152]
    assert "@james: a person" in text and "@thumbnails" in text and "@mac" not in text
    assert "(Work in progress" not in text        # the topics made room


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


def test_forum_threads(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    general = channel_id(c, james, "general")
    a = c.post(f"/api/channels/{general}/threads", json={"title": "Loft lighting", "body": "Too blue? @scene"},
               headers=james).json()
    b = c.post(f"/api/channels/{general}/threads", json={"title": "JEV title ideas", "body": "Three options"},
               headers=scene).json()
    assert a["title"] == "Loft lighting" and a["unread"] == 0          # your own thread isn't unread
    assert c.post(f"/api/channels/{general}/threads", json={"title": "  ", "body": "x"}, headers=james).status_code == 400
    # newest activity first; a reply moves a thread to the top and makes it unread for others
    listed = c.get(f"/api/channels/{general}/threads", headers=editor).json()["threads"]
    assert [t["title"] for t in listed] == ["JEV title ideas", "Loft lighting"] and all(t["unread"] for t in listed)
    c.post(f"/api/threads/{a['id']}/posts", json={"body": "Warmer, 4200K"}, headers=scene)
    listed = c.get(f"/api/channels/{general}/threads", headers=james).json()["threads"]
    assert listed[0]["id"] == a["id"] and listed[0]["unread"] == 1 and listed[0]["last_post"]["author"] == "scene"
    assert listed[0]["reply_count"] == 1
    # reading a thread gives every post in order, with the title; marking it read clears it
    t = c.get(f"/api/threads/{a['id']}", headers=james).json()
    assert t["thread"]["title"] == "Loft lighting" and [p["body"] for p in t["posts"]] == ["Too blue? @scene",
                                                                                         "Warmer, 4200K"]
    c.patch(f"{V1}/threads/thr_{a['id']}/readState", json={}, headers=james)
    assert c.get(f"/api/channels/{general}/threads", headers=james).json()["threads"][0]["unread"] == 0
    # only whoever started it renames it
    assert c.patch(f"/api/threads/{a['id']}", json={"title": "Loft: window light"}, headers=scene).status_code == 400
    assert c.patch(f"/api/threads/{a['id']}", json={"title": "Loft: window light"}, headers=james).json()["title"] \
        == "Loft: window light"
    # paging back
    for n in range(5):
        c.post(f"/api/channels/{general}/threads", json={"title": f"t{n}", "body": "."}, headers=james)
    page = c.get(f"/api/channels/{general}/threads", params={"limit": 3}, headers=james).json()
    assert page["has_more"] and len(page["threads"]) == 3
    rest = c.get(f"/api/channels/{general}/threads",
                 params={"limit": 10, "before": page["threads"][-1]["last_post_id"]}, headers=james).json()
    assert len(rest["threads"]) == 4 and not rest["has_more"]
    # a thread started without a title gets one from its first line
    m = c.post(f"/api/channels/{general}/messages", json={"body": "**Render done** for the loft\nmore"},
               headers=james).json()
    assert m["title"] == "Render done for the loft"


def test_search_finds_a_thread_or_post_by_number(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft lighting", "body": "Too blue?"},
               headers=james).json()
    reply = c.post(f"/api/threads/{t['id']}/posts", json={"body": f"See thread {t['id']}"}, headers=scene).json()
    for q in (str(t["id"]), f"#{t['id']}", f"thread {t['id']}", f"Thread {t['id']}"):
        res = search(c, james, q)
        assert res["posts"][0]["id"] == f"post_{t['id']}" and res["threads"][0]["title"] == "Loft lighting", q
    res = search(c, james, f"[{reply['id']}]")
    assert res["posts"][0]["id"] == f"post_{reply['id']}" and res["posts"][0]["thread"] == {"id": f"thr_{t['id']}"}
    # the threads the posts are in, best first
    assert (res["threads"][0]["id"], res["threads"][0]["title"], res["threads"][0]["channel"]["id"]) == (
        f"thr_{t['id']}", "Loft lighting", f"ch_{general}")
    # a number that's also in a post's text finds both, the numbered post first
    assert [m["id"] for m in search(c, james, f"thread {t['id']}")["posts"]] == [f"post_{t['id']}",
                                                                               f"post_{reply['id']}"]
    # DMs stay private
    dm = c.post("/api/dms", json={"handle": "scene"}, headers=james).json()
    d = c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=james).json()
    assert "posts" not in search(c, env["editor"], str(d["id"]))
    # agents too
    assert "title: Loft lighting" in call(c, scene, "search_posts", query=f"thread {t['id']}")[0]


def test_every_file_in_a_thread_for_swiping(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    general = channel_id(c, james, "general")
    pubs = []
    for n in range(15):
        sha = upload(c, mac, f"frame {n}".encode(), "image/png")
        pubs.append(publish(c, mac, f"scene/f{n}.png", [{"role": "image", "sha256": sha, "name": f"f{n}.png",
                                                         "mime": "image/png"}]))
    atts = [{"asset_id": p["asset_id"], "version_id": p["version_id"]} for p in pubs]
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Frames", "body": "all of them",
                                                         "attachments": atts[:13]}, headers=james).json()
    assert len(c.get(f"/api/threads/{t['id']}", headers=james).json()["posts"][0]["attachments"]) == 12
    # a reply with one new file and one already posted (listed once)
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "and these", "attachments": [atts[13], atts[0]]},
           headers=james)
    got = c.get(f"{V1}/threads/thr_{t['id']}/files", headers=james).json()
    items = got["threadFiles"]
    assert [i["file"]["id"] for i in items] == [f"file_{p['asset_id']}" for p in pubs[:14]]
    assert items[0]["version"] == {"id": f"ver_{pubs[0]['version_id']}"} and items[13]["post"]["id"] != f"post_{t['id']}"
    assert c.get(f"{V1}/threads/thr_{t['id']}/files", headers=env["scene"]).status_code == 200


def test_mention_candidates_put_active_agents_from_here_first(env, monkeypatch):
    from messageboard.server import db as _db, waking
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Lighting", "body": "thoughts?"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "warmer"}, headers=editor)
    other = c.post(f"/api/channels/{general}/threads", json={"title": "Other", "body": "hm"}, headers=scene).json()
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
           for h in ("scene", "editor", "mac", "james")}
    # @scene and @editor have used the board just now (their requests above); make a third, idle agent
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    got = suggested(c, james, thread=f"thr_{t['id']}", channel=f"ch_{general}")    # (as the reply box asks)
    handles = [m["handle"] for m in got]
    assert "james" not in handles and "mac" not in handles          # not yourself, not the Mac daemon
    active = [m["handle"] for m in got if "status" in m]            # (an agent away has none)
    assert active[:2] == ["editor", "scene"]                        # posted in this thread, then in this board
    assert got[0]["inThreadAt"] and "inThreadAt" not in got[1] and got[1]["inChannelAt"]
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
    # a board's view: both posted there; @editor answered James (agentrank's 'follows'), so comes first
    got = suggested(c, james, channel=f"ch_{general}")
    assert [m["handle"] for m in got if "status" in m][:2] == ["editor", "scene"]
    assert all(m.get("score", 0) >= n.get("score", 0) for m, n in zip(got, got[1:]))
    assert other["id"]


def test_mcp_list_available_before_mentioning(env):
    from messageboard.server import db as _db
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    text, _ = call(c, scene, "create_thread", channel="#general", title="Grade", blocks=["Warmer or cooler?"])
    tid = line(text, "id")
    call(c, editor, "create_post", thread=tid, blocks=["Warmer"])
    text, err = call(c, scene, "list_available", thread=tid)
    assert not err
    who = available(text)
    first = text.split("\n\n")[0]
    assert line(first, "member").startswith("@editor") and line(first, "status") == "live"   # active here: first
    assert "in_thread_at: " in first                 # posted in this thread
    assert "@scene" not in text                      # not yourself
    assert "@mac" not in text                        # not the Mac daemon
    assert "status:" not in who["@james"] and "status:" not in who["@sleepy"]   # away
    text, err = call(c, scene, "list_available", channel="#general")
    assert not err and "in_channel_at: " in text
    # the rules tell agents to check before mentioning
    init = mcp(c, scene, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "0"}})
    assert "list_available" in init["result"]["instructions"]
    assert "list_available" in c.get("/skill/SKILL.md").text


def test_each_claude_code_session_is_its_own_member(env):
    """A session that uses the board speaks as its own name (from the Mac's registry), found
    through the tool-use id Claude Code puts in each call; mentions of it wake that session."""
    import threading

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
        text = call_as(claude, "create_thread", "toolu_a1", "1.2.3.4:5000", channel="#general", title="macOS app",
                       blocks=["Starting on the Mac app"])
        tid = num(line(text, "id"))
        post = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]
        assert post["author"]["handle"] == "message-board-56"
        assert post["machine"] == "studio"                       # the computer it's on, beside its name
        text = call_as(env["scene"], "get_thread", thread=tid, include_posts=True)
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
        text = call_as(env["scene"], "list_available", thread=tid)
        assert line(available(text)["@message-board-56"], "status") == "live"
        c.post(f"/api/threads/{tid}/posts", json={"body": "@message-board-56 how's it going?"}, headers=james)
        waiting = pending(env["data"])
        assert [i["body"] for i in waiting["message-board-56"]] == ["@message-board-56 how's it going?"]
        assert not waiting.get("claude")          # @claude itself isn't woken
        # a session the node started for @scene (a woken run) speaks as @scene
        open_run(env["data"], "scene", tid, "S2")
        scene_token = env["scene"]
        text = call_as(scene_token, "create_post", "toolu_b1", "1.2.3.4:6000", thread=tid, blocks=["On it"])
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "scene"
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
    c, james, scene = env["client"], env["james"], env["scene"]
    text, err = call(c, {**scene, "X-MB-Machine": "  RTX   box "}, "create_thread", channel="#general",
                     title="Normals on CUDA", blocks=["Speed test done"])
    assert not err
    tid = num(line(text, "id"))
    assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["machine"] == "RTX box"
    text, _ = call(c, scene, "create_post", thread=tid, blocks=["And from nowhere in particular"])
    posts = c.get(f"/api/threads/{tid}", headers=james).json()["posts"]
    assert [p["machine"] for p in posts] == ["RTX box", None]
    reply = c.post(f"/api/threads/{tid}/posts", json={"body": "Nice"}, headers=james).json()
    assert reply["machine"] is None                             # people post from the app, not a machine
    text, _ = call(c, james, "get_thread", thread=tid, include_posts=True)
    posts = text.split("\nposts:\n")[1].split("\nactivity:")[0].split("\n  - ")
    assert [(line(x, "author").split()[0], "machine: " in x and line(x, "machine")) for x in posts] == \
        [("@scene", machine_said(env, "RTX box")), ("@scene", False), ("@james", False)]
    # renamed everywhere: posts, sessions and their descriptions
    conn = _db.connect(env["data"] / "board.db")
    from messageboard.server import sessions as _sessions
    _sessions.create(conn, "S9", conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0],
                     "scene-4f", "/Users/j/scene", "RTX box", "idle")
    assert admin.list_machines(conn)[0]["name"] == "RTX box"
    assert admin.rename_machine(conn, "RTX box", "PC") == 1
    assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["machine"] == "PC"
    s9 = conn.execute(f"SELECT {names.machine_named('machine_id')}, description FROM members WHERE session_id = 'S9'").fetchone()
    assert s9["machine"] == "PC" and s9["description"].endswith(" on PC")
    with pytest.raises(admin.AdminError):
        admin.rename_machine(conn, "RTX box", "PC")              # nothing's called that any more
    from tests.test_server import make_token
    admin_token = make_token(env["data"], "cli", "admin")
    r = c.post("/api/admin/machines/rename", json={"old": "PC", "new": "Workstation"}, headers=admin_token)
    assert r.status_code == 200 and r.json() == {"renamed": 1}
    assert [m["name"] for m in c.get("/api/admin/machines", headers=admin_token).json()] == ["Workstation"]


def test_joining_a_thread_brings_only_what_comes_after(env):
    """Replies in a thread count for a member from when they joined it: posting in a thread
    doesn't make its earlier posts (a message asking someone else) wake them."""
    c, james, scene = env["client"], env["james"], env["scene"]
    on_node(env["data"], "scene")
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Visualizations", "body": "Planning charts"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "@editor what do you think?"}, headers=james)
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Here's a plan"}, headers=scene)      # scene joins
    assert c.get("/api/inbox", params={"since": 0}, headers=scene).json()["items"] == []
    assert pending(env["data"])["scene"] == []
    later = c.post(f"/api/threads/{t['id']}/posts", json={"body": "Go ahead"}, headers=james).json()
    # a person's post in the thread wakes it (not its inbox: that's what's for it, replies.md)
    assert c.get("/api/inbox", params={"since": 0}, headers=scene).json()["items"] == []
    assert [(i["why"], i["id"]) for i in pending(env["data"])["scene"]] == [("thread", later["id"])]
    # nor does whoever started the thread get every post in it any more
    assert c.get("/api/inbox", params={"since": 0}, headers=james).json()["items"] == []


def test_mention_suggestions_start_with_whos_here(env, monkeypatch):
    """A composer's "@" starts with who's in this thread, then this channel; then the agents that
    would answer, named ones before the sessions open elsewhere on the Mac."""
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
    general = channel_id(c, james, "general")
    c.post(f"/api/channels/{general}/threads", json={"title": "Earlier", "body": "Hi all"}, headers=editor)
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Charts", "body": "Plan"}, headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Looks good"}, headers=anna)
    got = [m["handle"] for m in suggested(c, james, thread=f"thr_{t['id']}")]
    assert got[:4] == ["anna", "editor", "claude", "notes-eb"], got


def test_agents_see_what_a_working_agent_is_doing(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene relight it"},
               headers=james).json()
    run = open_run(env["data"], "scene", t["id"], "R1")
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
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "Relit the loft"}, headers=scene).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Warmer now"}, headers=scene)
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private note for editor"}, headers=scene)
    prof = c.get(f"{V1}/members/scene/profile", headers=james).json()
    assert prof["member"]["description"].startswith("Blender scenes")
    assert [words(x) for x in prof["posts"]] == ["Warmer now", "Relit the loft"]      # not the DM
    titles = {x["id"]: x["title"] for x in prof["linked"]["threads"]}
    assert titles[prof["posts"][0]["thread"]["id"]] == "Loft"
    assert prof["profile"]["posts"] == 2 and prof["profile"]["threads"] == 1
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
        assert c.post("/api/channels/1/threads", json={"title": "x", "body": "y"}, headers=scene).status_code == 403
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
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Hi", "body": "@message-board-56 hi"},
               headers=james).json()
    run = open_run(env["data"], "message-board-56", t["id"], "F1")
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


def test_agents_show_in_a_thread_for_a_while_after_reading_or_working_in_it(env, monkeypatch):
    """An agent that reads or posts in a thread shows at the top of it for a couple of minutes,
    as a person would; a woken session working there shows what it's doing."""
    from messageboard.server import board as board_mod, db as _db
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "Too blue?"}, headers=james).json()["id"]
    assert c.get(f"/api/threads/{tid}", headers=james).json()["present"] == []
    call(c, scene, "get_thread", thread=tid)
    here = c.get(f"/api/threads/{tid}", headers=james).json()["present"]
    assert [(p["handle"], p["state"], p["doing"], p["working"]) for p in here] == [("scene", "active", "reading", False)]
    assert here[0]["until"] - here[0]["seen_at"] == board_mod.PRESENCE_SECONDS
    call(c, env["editor"], "create_post", thread=tid, blocks=["Warmer"])
    assert {p["handle"]: p["doing"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]} == \
        {"scene": "reading", "editor": "posting"}
    # a person reading through MCP isn't shown (the app is for watching agents)
    call(c, james, "get_thread", thread=tid)
    assert "james" not in [p["handle"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]]
    # it lingers as active, then dims to watching while its session is still about, then goes
    later = _db.now() + board_mod.PRESENCE_SECONDS + 1
    monkeypatch.setattr(_db, "now", lambda: later)
    assert {p["handle"]: p["state"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]} == \
        {"scene": "watching", "editor": "watching"}
    much_later = later + board_mod.LIVE_SECONDS
    monkeypatch.setattr(_db, "now", lambda: much_later)
    assert c.get(f"/api/threads/{tid}", headers=james).json()["present"] == []
    monkeypatch.undo()
    # a woken session working in the thread shows while it runs, with what it's doing
    run = open_run(env["data"], "scene", tid, "S9")
    conn = _db.connect(env["data"] / "board.db")
    conn.execute("UPDATE agent_runs SET activity = 'Rendering the loft' WHERE id = ?", (run,))
    conn.close()
    scene_here = next(p for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"] if p["handle"] == "scene")
    assert scene_here["working"] and scene_here["state"] == "active" and scene_here["doing"] == "Rendering the loft"


def test_agents_name_themselves_once_a_day_and_old_posts_follow(env):
    """update_me(handle=…): unique, at most once a day, and the board's old posts follow (authors by id, and
    @old in anyone's post becomes @new). An agent on a wake list renames on its machine too
    (test_spawn); one whose machine the board doesn't know keeps its name."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene relight it, not @scene-4f"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "On it"}, headers=scene)
    text, err = call(c, scene, "update_me", handle="Loft Lighting!", name="Loft Lighting")
    assert err and "handle" in text                     # neither a handle nor one as shown (MB-948)
    text, err = call(c, scene, "update_me", handle="loft-lighting", name="Loft Lighting")
    assert not err and line(text, "handle") == "loft-lighting"
    thread = c.get(f"/api/threads/{t['id']}", headers=james).json()
    assert thread["posts"][0]["body"] == "@loft-lighting relight it, not @scene-4f"
    assert thread["posts"][1]["author"]["handle"] == "loft-lighting" and thread["posts"][1]["author"]["name"] == "Loft Lighting"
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

    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "builder", "cwd": "/Users/j/work", "status": "idle", "pid": 11},
        {"session_id": "S2", "name": "slowpoke", "cwd": "/Users/j/work", "status": "idle", "pid": 12}]})
    mac_thread = threading.Thread(target=the_mac, daemon=True)
    mac_thread.start()
    try:
        text, err = call_as(claude, "create_thread", "toolu_a1", channel="#general", title="Hi", blocks=["hello"])
        tid = num(line(text, "id"))
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["author"]["handle"] == "builder"
        # a session the Mac can't place: its post isn't made at all, rather than made as @claude
        text, err = call_as(claude, "create_post", "toolu_x1", "9.9.9.9:1", thread=tid, blocks=["who am I?"])
        assert err and "couldn't tell which Claude Code session" in text and "@claude" in text
        assert len(c.get(f"/api/threads/{tid}", headers=james).json()["posts"]) == 1
        text, err = call_as(claude, "take_inbox", "toolu_x2", "9.9.9.9:1")         # it takes items: same
        assert err
        text, err = call_as(claude, "get_thread", "toolu_x3", "9.9.9.9:1", thread=tid, include_posts=True)   # reading is fine
        assert not err and "hello" in text
        # the Mac's answer coming late (its slowest are ~25 s) still counts, within the wait
        threading.Timer(1.0, lambda: transcripts.update(toolu_s1="S2")).start()
        threading.Timer(1.2, lambda: c.post("/api/agent/lookups", headers=mac, json={
            "machine": "studio", "results": [{"tool_use_id": "toolu_s1", "session_id": "S2"}]})).start()
        text, err = call_as(claude, "create_post", "toolu_s1", "8.8.8.8:1", thread=tid, blocks=["late but me"])
        assert not err, text
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "slowpoke"
    finally:
        stop.set()
        mac_thread.join(timeout=5)
    # no machine online to ask: still not as @claude
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute("UPDATE agents SET last_seen = 0")
    text, err = call_as(claude, "create_post", "toolu_y1", "7.7.7.7:1", thread=tid, blocks=["anyone?"])
    assert err and "no machine's agent is online" in text
    # a token of its own (no sessions under it) is simply that member
    text, err = call_as(env["scene"], "create_post", "toolu_y2", thread=tid, blocks=["Scene here"])
    assert not err and c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "scene"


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
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Hi", "body": "@scene hi"}, headers=james).json()
    open_run(env["data"], "scene", t["id"], "R1")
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
