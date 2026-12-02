"""API v1 (src/messageboard/server/v1, docs/dev/api-v1.md): the contract the apps, mb, MCP and the nodes use."""

import json
import re
import secrets
import time

import pytest

from messageboard.server import board, db, names
from messageboard.server.admin import hash_token
from tests import sealing
from tests.fake_waker import on_node, open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token


def app_token(data_dir, handle, name):
    """Another app signed in as `handle`, called `name`."""
    token = secrets.token_urlsafe(24)
    conn = db.connect(data_dir / "board.db")
    member = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()["id"]
    conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, 'member', ?, ?, ?)",
                 (name, hash_token(token), member, time.time()))
    return {"Authorization": f"Bearer {token}"}


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def machine_ref(env, name: str = "studio") -> dict:
    """A machine as an answer names it, its id and its name: made first if core hasn't heard of it yet, as a node's
    report makes it (TYPES-19), so a test naming one calls this before it does."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return {"id": f"machine_{names.machine_number(conn, name)}", "name": name}
    finally:
        conn.close()


def general_id(c, who, ws="ws_1") -> str:
    """#general's id (ch_N), the channel a new board starts with: in Browse until `who` is in it, then in their
    list."""
    browsed = ok(c.post(f"/v1/workspaces/{ws}/channels:browse", json={"query": "general"}, headers=who))
    mine = ok(c.get(f"/v1/workspaces/{ws}/channels", headers=who))
    return next(ch["id"] for ch in browsed.get("channels", []) + mine.get("channels", []) if ch.get("name") == "general")


def new_channel(c, who, name, *words, ws="ws_1", **more) -> dict:
    """A channel made with CreateChannel, named `name`, its words (if any) its first post's text blocks: the
    channel."""
    first = {"blocks": [{"text": {"markdown": w}} for w in words]} if words else {}
    return ok(c.post(f"/v1/workspaces/{ws}/channels", headers=who, json={"name": name, **first, **more}),
              201)["channel"]


def new_post(c, who, where, *words, ws="ws_1", **more) -> dict:
    """A post with CreatePost, its words as text blocks: in channel `where` (ch_N), or a reply in the thread of post
    `where` (post_N). Its post."""
    at = {"in_thread" if where.startswith("post_") else "channel": {"id": where}}
    return ok(c.post(f"/v1/workspaces/{ws}/posts", headers=who, json={
        **at, "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["post"]


def first_post(c, who, ch, ws="ws_1") -> str:
    """A channel's first post: its id."""
    return ok(c.get(f"/v1/workspaces/{ws}/posts", params={"channel": ch, "limit": 1}, headers=who))["posts"][0]["id"]


def channels_of(c, who, ws="ws_1", **params) -> dict[str, dict]:
    """The channels `who` is in (ListChannels), by id."""
    return {ch["id"]: ch for ch in ok(c.get(f"/v1/workspaces/{ws}/channels", params=params,
                                            headers=who)).get("channels", [])}


def posts_in(c, who, where, ws="ws_1", **params) -> list[dict]:
    """ListPosts: a channel's own posts (ch_N), or a post's thread (post_N), oldest first."""
    at = {"in_thread" if where.startswith("post_") else "channel": where}
    return ok(c.get(f"/v1/workspaces/{ws}/posts", params={**at, **params}, headers=who)).get("posts", [])


def text_of(post) -> str:
    """A post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def test_the_spec_is_served_and_names_every_route(env):
    spec = env["client"].get("/v1/openapi.json").json()
    assert spec["info"]["title"] == "Pointman API, from the .proto files"
    paths = set(spec["paths"])
    # a path's id is its Ref's: `{workspace.id}` (refsc-doors' rule, TYPES-20)
    for p in ("/me", "/me/apps", "/me/apps/{app.id}", "/workspaces", "/workspaces/{workspace.id}",
              "/workspaces/{workspace.id}/nodes", "/workspaces/{workspace.id}/channels",
              "/workspaces/{workspace.id}/channels/{channel.id}", "/workspaces/{workspace.id}/channels:browse",
              "/workspaces/{workspace.id}/channels/{channel.id}:join",
              "/workspaces/{workspace.id}/channels/{channel.id}/members",
              "/workspaces/{workspace.id}/threads/{post.id}", "/workspaces/{workspace.id}/groups",
              "/workspaces/{workspace.id}/follows",
              "/workspaces/{workspace.id}/posts", "/workspaces/{workspace.id}/posts:search",
              "/workspaces/{workspace.id}/members",
              "/workspaces/{workspace.id}/files", "/workspaces/{workspace.id}/files/{file.id}",
              "/workspaces/{workspace.id}/files/{file.id}/versions", "/workspaces/{workspace.id}/uploads",
              "/workspaces/{workspace.id}/uploads/{upload.id}:complete", "/workspaces/{workspace.id}/events",
              "/workspaces/{workspace.id}/available", "/workspaces/{workspace.id}/runs",
              "/workspaces/{workspace.id}/runs/{run.id}", "/workspaces/{workspace.id}/runs/{run.id}:stop",
              "/workspaces/{workspace.id}/agents", "/workspaces/{workspace.id}/agents/{agent.id}",
              "/workspaces/{workspace.id}/dms:open", "/workspaces/{workspace.id}/channels/{channel.id}/pins",
              "/workspaces/{workspace.id}/notes", "/workspaces/{workspace.id}/notes/{note.id}",
              "/workspaces/{workspace.id}/secrets", "/workspaces/{workspace.id}/secrets/{secret.id}",
              "/workspaces/{workspace.id}/secrets/{secret.id}:revoke", "/workspaces/{workspace.id}/jobs",
              "/workspaces/{workspace.id}/jobs/{job.id}", "/workspaces/{workspace.id}/jobs/{job.id}:cancel",
              "/workspaces/{workspace.id}/machines", "/workspaces/{workspace.id}/machines/{machine.id}:approve",
              "/me/devices/{device.id}:join", "/me/devices/{device.id}:leave"):
        assert f"/v1{p}" in paths, p
    # a thread is a post's replies, named by that post: no thread ids, no list of threads, no thread search (MB-822)
    assert not [p for p in paths if "{thread.id}" in p or p.endswith(("/threads", "/threads:search"))]
    # each machine's own device approvals (D2) are gone: a device joins once, for every machine
    assert not [p for p in paths if re.match(r"/v1/workspaces/\{[^}]+\}/machines/\{[^}]+\}/devices", p)]
    # two models with one name get their module's path as a name instead
    # ("messageboard__server__v1__models__AppOut"), which renames the type every generated client uses
    clashes = [n for n in spec["components"]["schemas"] if n.startswith("messageboard__")]
    assert not clashes, clashes


def test_me_workspaces_and_errors(env):
    c, james = env["client"], env["james"]
    me = c.get("/v1/me", headers=james).json()["me"]
    assert me["handle"] == "james" and me["kind"] == "KIND_PERSON" and me["id"].startswith("mem_")
    assert me["workspaces"] == [{"id": "ws_1", "slug": "james", "name": "James's board",
                                 "role": "ROLE_OWNER", "traceDays": 90}]
    assert me["app"]["current"] and me["app"]["id"].startswith("app_")
    # errors: always {"error": {"code", "message"}}
    r = c.get("/v1/me")
    assert r.status_code == 401 and r.json()["error"]["code"] == "unauthenticated"
    r = c.get("/v1/workspaces/ws_99", headers=james)
    assert r.status_code == 404 and r.json()["error"] == {"code": "not_found", "message": "no such workspace"}
    # text that isn't an id is read as a name (TYPES-20), and nothing is named `1`: a 404, not a 500
    r = c.get("/v1/workspaces/1", headers=james)
    assert r.status_code == 404 and r.json()["error"]["code"] == "not_found"
    # a malformed id is still refused in that shape (an id's pattern, on the way in): a thread is named by a post
    assert c.get("/v1/workspaces/ws_1/threads/ch_1", headers=james).json()["error"]["code"] == "invalid_request"


def test_responses_say_cores_own_time(env):
    """MB-198: every /v1 response has a Server-Timing header with core's database time (and statements) and its total,
    so a client can tell core's time from the network's. Errors have it too; other paths don't."""
    c, james = env["client"], env["james"]
    timing = c.get("/v1/me", headers=james).headers["server-timing"]
    m = re.fullmatch(r'db;dur=(\d+\.\d);desc="(\d+) statements", total;dur=(\d+\.\d)', timing)
    assert m and 0 < float(m[1]) <= float(m[3]) and int(m[2]) > 0, timing
    r = c.get("/v1/workspaces/ws_99", headers=james)
    assert r.status_code == 404 and "total;dur=" in r.headers["server-timing"]
    assert "server-timing" not in c.get("/api/health").headers


def test_apps_signed_in_as_you_and_signing_one_out(env):
    c = env["client"]
    phone = app_token(env["data"], "james", "iPhone")
    mine = c.get("/v1/me/apps", headers=phone).json()["apps"]
    names = {a["name"]: a for a in mine}
    assert "iPhone" in names and names["iPhone"]["current"]
    other = next(a for a in mine if not a.get("current"))
    assert c.delete(f"/v1/me/apps/{other['id']}", headers=phone).status_code == 200
    assert other["id"] not in [a["id"] for a in c.get("/v1/me/apps", headers=phone).json()["apps"]]
    # only your own, and only apps: an agent's token isn't yours to sign out
    assert c.delete("/v1/me/apps/app_99999", headers=phone).status_code == 404
    assert c.get("/v1/me/apps", headers=env["scene"]).json()["error"]["code"] == "forbidden"


@pytest.mark.both_cores
def test_nodes(env):
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, mac = env["client"], env["james"], env["mac"]
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "platform": "macOS-26", "version": "0.1.0",
                                                  "disk_free_gb": 412.5}}, headers=mac)
    nodes = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"]
    assert len(nodes) == 1
    n = nodes[0]
    assert n["id"].startswith("node_") and n["online"] and n["machine"] == machine_ref(env)
    assert n["diskFreeGb"] == 412.5
    # a node reads as its machine's own member (MB-549), and never posts as anyone
    assert c.get("/v1/workspaces/ws_1/channels", headers=mac).status_code == 200
    general = general_id(c, mac)
    r = c.post("/v1/workspaces/ws_1/channels", json={"name": "Hi", "blocks": [{"text": {"markdown": "hi"}}]},
               headers=mac)
    assert r.status_code == 403 and r.json()["error"] == {"code": "forbidden",
                                                         "message": "CreateChannel is for people and agents"}
    # (a node posts only as an extension it runs: EXT-83)
    r = c.post("/v1/workspaces/ws_1/posts", json={"channel": {"id": general}, "blocks": [{"text": {"markdown": "hi"}}]},
               headers=mac)
    assert r.status_code == 403 and "as_extension" in r.json()["error"]["message"], r.text


def test_channels_posts_threads_paging_and_idempotency(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    made = c.post("/v1/workspaces/ws_1/channels", json={"name": "Loft", "blocks": [{"text": {"markdown": "Too blue?"}}],
                                                         "requestId": "k1"}, headers=james)
    assert made.status_code == 201, made.text
    ch = made.json()["channel"]
    assert ch["name"] == "Loft" and ch["id"].startswith("ch_") and ch["postCount"] == 1 and ch["joined"]
    cid = ch["id"]
    # the same request id again: the same channel, not a second one
    again = ok(c.post("/v1/workspaces/ws_1/channels", json={"name": "Loft", "blocks": [
        {"text": {"markdown": "Too blue?"}}], "requestId": "k1"}, headers=james), 201)["channel"]
    assert again["id"] == cid
    assert [x["id"] for x in ok(c.get("/v1/workspaces/ws_1/channels", headers=james))["channels"]].count(cid) == 1
    for i in range(5):
        post = new_post(c, scene, cid, f"post {i} @james")
    scene_ref = {"id": ok(c.get("/v1/me", headers=scene))["me"]["id"], "name": "scene"}
    assert post["author"] == scene_ref and post["channel"]["id"] == cid and "inThread" not in post
    assert text_of(post) == "post 4 @james"
    # paging: 2 at a time, oldest first, the first post first
    page = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": cid, "limit": 2}, headers=james))
    texts = [text_of(p) for p in page["posts"]]
    while page.get("page", {}).get("next"):
        page = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": cid, "limit": 2, "after": page["page"]["next"]},
                        headers=james))
        texts += [text_of(p) for p in page["posts"]]
    assert texts == ["Too blue?"] + [f"post {i} @james" for i in range(5)]
    assert ok(c.get(f"/v1/workspaces/ws_1/channels/{cid}", headers=james))["channel"]["postCount"] == 6
    # a post's thread pages the same way: the post first, then its replies
    root = first_post(c, james, cid)
    for i in range(3):
        reply = new_post(c, scene, root, f"reply {i}")
    assert reply["inThread"] == {"id": root} and reply["channel"]["id"] == cid
    page = ok(c.get("/v1/workspaces/ws_1/posts", params={"in_thread": root, "limit": 2}, headers=james))
    texts = [text_of(p) for p in page["posts"]]
    page = ok(c.get("/v1/workspaces/ws_1/posts", params={"in_thread": root, "limit": 2, "after": page["page"]["next"]},
                    headers=james))
    assert texts + [text_of(p) for p in page["posts"]] == ["Too blue?", "reply 0", "reply 1", "reply 2"]
    assert ok(c.get(f"/v1/workspaces/ws_1/threads/{root}", headers=james))["thread"]["replies"] == 3
    # (replies aren't the channel's own posts)
    assert ok(c.get(f"/v1/workspaces/ws_1/channels/{cid}", headers=james))["channel"]["postCount"] == 6
    # an empty post is refused in the error shape
    r = c.post("/v1/workspaces/ws_1/posts", json={"channel": {"id": cid}, "blocks": [{"text": {"markdown": ""}}]},
               headers=james)
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request"


def test_search_and_the_workspace_wall(env):
    c, james = env["client"], env["james"]
    router = new_channel(c, james, "Router", "GLiNER deployed in shadow")
    found = ok(c.post("/v1/workspaces/ws_1/posts:search", json={"query": "deploys"}, headers=james))
    assert text_of(found["posts"][0]) == "GLiNER deployed in shadow" and found["posts"][0]["channel"]["id"] == router["id"]
    assert [(x["id"], x["name"]) for x in found["channels"]] == [(router["id"], "Router")]
    # a second workspace: its member can't see the first, and the first's members can't see it
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    outsider = db.ensure_member(conn, "olive", "Olive", "human", None)
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (outsider,))
    conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (outsider,))
    with db.transaction(conn):
        secret = board.create_channel(conn, 2, "acme-plans", outsider)
    olive = make_token(env["data"], "olive", "member", "human")
    assert [w["id"] for w in ok(c.get("/v1/me", headers=olive))["me"]["workspaces"]] == ["ws_2"]
    assert c.get("/v1/workspaces/ws_1/channels", headers=olive).json()["error"]["code"] == "not_found"
    assert c.post("/v1/workspaces/ws_1/posts:search", json={"query": "GLiNER"}, headers=olive).status_code == 404
    assert c.get(f"/v1/workspaces/ws_1/channels/{router['id']}", headers=olive).status_code == 404
    # nor in Browse, nor by its id
    browsed = ok(c.post("/v1/workspaces/ws_1/channels:browse", json={}, headers=james)).get("channels", [])
    assert "acme-plans" not in {ch.get("name") for ch in browsed} | {ch.get("name") for ch in channels_of(c, james).values()}
    assert c.get(f"/v1/workspaces/ws_1/channels/ch_{secret}", headers=james).status_code == 404
    assert c.get("/v1/workspaces/ws_1/posts", params={"channel": f"ch_{secret}"}, headers=james).status_code == 404


def test_editing_deleting_reactions_and_dms(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    who = {m: {"id": ok(c.get("/v1/me", headers=env[m]))["me"]["id"], "name": m} for m in ("james", "scene")}
    tid = new_channel(c, james, "T", "first")["id"]

    def mentioned(pid):
        posts = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": tid}, headers=james))
        (a,) = [a for a in posts["activity"] if a["post"]["id"] == pid]
        handles = {m["id"]: m["handle"] for m in posts["linked"]["members"]}
        return [handles[r["object"]["member"]["id"]] for r in a.get("refs", []) if "member" in r["object"]]

    post = new_post(c, james, tid, "hello @scene")
    pid = post["id"]
    assert mentioned(pid) == ["scene"]
    edited = ok(c.patch(f"/v1/workspaces/ws_1/posts/{pid}", json={"blocks": [{"text": {"markdown": "hello @editor"}}]},
                        headers=james))["post"]
    assert text_of(edited) == "hello @editor" and mentioned(pid) == ["editor"] and edited["editedAt"]
    # someone else's post: not yours to edit
    r = c.patch(f"/v1/workspaces/ws_1/posts/{pid}", json={"blocks": [{"text": {"markdown": "x"}}]}, headers=scene)
    assert r.status_code == 403
    for _ in range(2):          # twice is the same as once
        assert c.post(f"/v1/workspaces/ws_1/posts/{pid}/reactions", json={"emoji": "👍"},
                      headers=scene).status_code == 201
    activity = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": tid}, headers=james))["activity"]
    assert activity[-1]["reactions"] == [{"emoji": "👍", "by": [who["scene"]]}]
    c.delete(f"/v1/workspaces/ws_1/posts/{pid}/reactions/👍", headers=scene)
    activity = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": tid}, headers=james))["activity"]
    assert "reactions" not in activity[-1]
    assert ok(c.delete(f"/v1/workspaces/ws_1/posts/{pid}", headers=james)) == {}
    assert [text_of(p) for p in posts_in(c, james, tid)] == ["first"]
    # a DM says who it's with, and is listed once it has a post
    dm = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    assert dm["kind"] == "KIND_DM" and dm["id"] not in channels_of(c, james)
    new_post(c, james, dm["id"], "psst")
    dm = channels_of(c, james)[dm["id"]]
    assert dm["members"] == [who["scene"]] and not dm.get("name")


def test_decisions_inbox_needs_you_and_read(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_channel(c, james, "Relight", "go")
    asked = new_post(c, scene, t["id"], "@james which model?")
    pid = asked["id"]
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(pid.split("_")[1]), ["SDXL", "FLUX"], 2)
    needs = ok(c.get("/v1/workspaces/ws_1/needsYou", headers=james))["items"]
    assert [(n["kind"], n["post"]["id"]) for n in needs] == [("KIND_DECISION", asked["id"])]
    d = next(b["ask"] for b in needs[0]["post"]["blocks"] if "ask" in b)
    me = {"id": ok(c.get("/v1/me", headers=james))["me"]["id"], "name": "james"}
    assert d["choice"] == {"options": ["SDXL", "FLUX"], "pick": 2} and d["state"] == "STATE_OPEN"
    assert d["decides"] == [me]
    inbox = ok(c.get("/v1/workspaces/ws_1/inbox", headers=james))
    # a decision put to him (and @mentioning him): why says it needs him (replies.md: needs before mention)
    assert inbox["items"][0]["post"]["id"] == asked["id"] and inbox["items"][0]["why"] == "WHY_NEEDS"
    out = ok(c.post(f"/v1/workspaces/ws_1/decisions/{pid}:answer", json={"choice": 2}, headers=james))
    assert text_of(out["reply"]) == "@scene Option 2: FLUX" and out["ask"]["state"] == "STATE_ANSWERED"
    assert out["ask"]["answer"]["by"] == me and out["ask"]["answer"]["choice"] == 2
    assert ok(c.get("/v1/workspaces/ws_1/needsYou", headers=james)).get("items", []) == []
    # twice: refused, saying who answered
    again = c.post(f"/v1/workspaces/ws_1/decisions/{pid}:answer", json={"choice": 1}, headers=james)
    assert again.status_code == 400 and "already answered" in again.json()["error"]["message"]
    assert ok(c.patch(f"/v1/workspaces/ws_1/channels/{t['id']}/readState", json={}, headers=james)) == {}
    assert channels_of(c, james)[t["id"]].get("unread", 0) == 0


def test_needs_you_done_keeps_why(env):
    """MB-616: a post taken off Needs you is complete (dealt with) or dismissed (taken off without acting)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    asks = {}
    for name in ("default", "complete", "dismissed"):
        t = new_channel(c, james, name, "go")
        asks[name] = new_post(c, scene, t["id"], f"@james {name}, ok?")["id"]

    def waiting():     # asked of him: questions are Asked of you's (MB-849), cleared the same way
        return {n["post"]["id"]
                for n in ok(c.get("/v1/workspaces/ws_1/asked", headers=james)).get("items", [])}

    def done(post, **reason):
        return c.post("/v1/workspaces/ws_1/needsYou:clear", json={"post": {"id": post}, **reason}, headers=james)

    assert waiting() == set(asks.values())
    # any other reason is refused, and the post stays (an unset one, JSON's null too, is complete: the enum's default)
    for bad in ({"reason": "later"}, {"reason": 3}, {"reason": ["REASON_DISMISSED"]}):
        r = done(asks["dismissed"], **bad)
        assert r.status_code in (400, 422) and r.json()["error"]["code"] == "invalid_request", (bad, r.text)
    assert waiting() == set(asks.values())
    assert ok(done(asks["default"])) == {}
    assert ok(done(asks["complete"], reason="REASON_COMPLETE")) == {}
    assert ok(done(asks["dismissed"], reason="REASON_DISMISSED")) == {}
    assert waiting() == set()
    conn = db.connect(env["data"] / "board.db")
    try:
        kept = {f"post_{r['message_id']}": r["reason"] for r in conn.execute(
            "SELECT d.message_id, d.reason FROM needs_you_done d JOIN members m ON m.id = d.member_id "
            "WHERE m.handle = 'james'")}
    finally:
        conn.close()
    assert kept == {asks["default"]: "complete", asks["complete"]: "complete", asks["dismissed"]: "dismissed"}


def test_the_inbox_pages_newest_first_and_counts_unread(env):
    """MB-253: the inbox reads one page at a time (newest first, `next` going back) and counts unread
    in the database, so every post is counted, not only those it read."""
    c, james, scene = env["client"], env["james"], env["scene"]
    root = first_post(c, james, new_channel(c, james, "Paging", "go")["id"])
    ids = [new_post(c, scene, root, f"reply {i}", replyTo={"id": root})["id"]     # each a reply to james's post
           for i in range(5)]
    got, after = [], None
    while True:
        page = ok(c.get("/v1/workspaces/ws_1/inbox", params={"limit": 2, **({"after": after} if after else {})},
                        headers=james))
        assert page["unread"] == 5 and len(page["items"]) <= 2
        got += [i["post"]["id"] for i in page["items"]]
        after = page.get("page", {}).get("next")
        if not after:
            break
    assert got == ids[::-1]


def test_the_audit_keeps_who_edited_and_deleted(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_channel(c, james, "T", "first")
    pid = new_post(c, scene, t["id"], "the plan is A")["id"]
    c.patch(f"/v1/workspaces/ws_1/posts/{pid}", json={"blocks": [{"text": {"markdown": "the plan was always B"}}]},
            headers=scene)
    c.delete(f"/v1/workspaces/ws_1/posts/{pid}", headers=james)          # the owner may delete any post
    phone = app_token(env["data"], "james", "old phone")
    old = next(a for a in ok(c.get("/v1/me/apps", headers=phone))["apps"] if a["name"] == "old phone")
    c.delete(f"/v1/me/apps/{old['id']}", headers=james)
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))
    log = audit["auditEvents"]
    handles = {m["id"]: m["handle"] for m in audit["linked"]["members"]}
    actions = [(e["action"], handles[e["by"]["id"]]) for e in log]
    assert actions[:3] == [("app.sign_out", "james"), ("post.delete", "james"), ("post.edit", "scene")]
    # a deleted post's words leave it, its edits' too (MB-647, test_retention.py): who did what, and when, stays
    assert "was" not in log[1]["detail"] and "detail" not in log[2]
    assert log[0]["byKind"] == "TOKEN_KIND_APP" and log[0]["detail"] == {"name": "old phone"}
    # only owners and admins read it
    olive = make_token(env["data"], "olive", "member", "human")
    r = c.get("/v1/workspaces/ws_1/auditEvents", headers=olive)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"


def test_a_node_on_the_stream_says_so(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.1.0"}}, headers=mac)
    from messageboard.server import stream
    streams = env["app"].state.streams
    node = stream.Node(conn_id="conn-1", name="studio-rust", machine="studio", version="0.2.0-rust", protocol=1,
                       kinds=["publish"], token_name="mac",
                       extensions=[{"id": "resolve", "version": "0.1.0", "state": "ready"}])
    streams.nodes["conn-1"] = node
    nodes = "/v1/workspaces/ws_1/nodes"
    try:
        n = ok(c.get(nodes, headers=james))["nodes"][0]
        assert n["via"] == "VIA_STREAM" and n["kinds"] == ["publish"] and n["version"] == "0.2.0-rust" and n["online"]
        assert n["extensions"] == [{"id": "resolve", "version": "0.1.0", "state": "ready"}]
        # the stream says no more than that: an extension's forms still come from the heartbeat (1018 [4458])
        form = {"id": "account", "title": "Claude account", "help": "Sign in as the account.", "item": "resolve.{label}",
                "needed": 1, "have": 0, "sign_in": True}
        c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.1.0", "extensions": [
            {"id": "resolve", "version": "0.1.0", "state": "running", "credentials": [form]}]}}, headers=mac)
        n = ok(c.get(nodes, headers=james))["nodes"][0]
        typed_form = {"id": "account", "title": "Claude account", "help": "Sign in as the account.",
                      "secret": {"name": "resolve.{label}"}, "needed": 1, "signIn": True}   # (have 0 goes unsaid)
        assert n["extensions"] == [{"id": "resolve", "version": "0.1.0", "state": "ready",
                                    "credentials": [typed_form]}]
        assert node.extensions == [{"id": "resolve", "version": "0.1.0", "state": "ready"}]   # left as it said
    finally:
        streams.nodes.clear()
    assert ok(c.get(nodes, headers=james))["nodes"][0]["via"] == "VIA_HTTP"


def test_a_python_node_lists_the_integrations_it_runs(env):
    """`mb nodes` and the Machines page: the Python node's extensions come from its heartbeat."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, mac = env["client"], env["james"], env["mac"]
    nodes = "/v1/workspaces/ws_1/nodes"
    info = {"hostname": "studio", "version": "0.1.0", "extensions": [
        {"id": "opendesign", "version": "0.1.0", "state": "running", "events": {"opendesign.status": {"running": True}}},
        {"id": "blender", "version": "0.1.0", "state": "failed"}, "junk", {"version": "1"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    n = ok(c.get(nodes, headers=james))["nodes"][0]
    assert n["via"] == "VIA_HTTP" and n["extensions"] == [
        {"id": "opendesign", "version": "0.1.0", "state": "running"},
        {"id": "blender", "version": "0.1.0", "state": "failed"}]
    # each event kind's latest reaches the apps with the extension, so they show it without asking (2255 [3517])
    ext = {e["id"]: e for e in ok(c.get("/v1/workspaces/ws_1/extensions", headers=james))["extensions"]}
    (on,) = ext["opendesign"]["nodes"]
    assert on["events"] == {"opendesign.status": {"running": True}} and on["status"] == {"running": True}
    assert ext["blender"]["nodes"][0].get("events", {}) == {}
    # an extension's credential forms reach the apps (MB-154), only their known keys
    form = {"id": "account", "title": "Claude account", "help": "Run `claude setup-token`…", "item": "rota.{label}",
            "value": "sk-ant-oat\\d+-[A-Za-z0-9_-]{20,}", "placeholder": "sk-ant-oat01-…", "needed": 1, "have": 0}
    typed_form = {**{k: v for k, v in form.items() if k not in ("have", "item")},   # (have 0 goes unsaid)
                  "secret": {"name": "rota.{label}"}}                                # its vault item, a SecretRef
    info["extensions"] = [{"id": "rota", "version": "0.1.0", "state": "running",
                           "credentials": [{**form, "secret": "never passed on"}, "junk"]}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    rota = ok(c.get(nodes, headers=james))["nodes"][0]["extensions"][0]
    assert rota["credentials"] == [typed_form]                            # (sign_in false goes unsaid)
    # one that signs the person in itself says so, so the apps offer Sign in (MB-216; it was dropped here)
    info["extensions"][0]["credentials"] = [{**form, "sign_in": True}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    rota = ok(c.get(nodes, headers=james))["nodes"][0]["extensions"][0]
    assert rota["credentials"] == [{**typed_form, "signIn": True}]
    info["extensions"] = [{"id": "opendesign", "version": "0.1.0", "state": "running"},
                          {"id": "blender", "version": "0.1.0", "state": "failed"}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    # (the deprecated …/integrations list went at the switch: the workspace's extensions list says it)
    listed = {e["name"]: e for e in ok(c.get("/v1/workspaces/ws_1/extensions", headers=james))["extensions"]}
    (on,) = listed["Open Design"]["nodes"]
    assert (on["machine"], on["state"], on["version"], on["via"]) == (machine_ref(env), "running", "0.1.0",
                                                                      "VIA_HEARTBEAT")


def test_extensions_catalogue_workspace_view_and_request_kinds(env):
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, mac = env["client"], env["james"], env["mac"]
    cat = {e["id"]: e for e in ok(c.get("/v1/packages", headers=james))["packages"]}
    assert {"resolve", "blender"} <= set(cat)
    kinds = {cmd["kind"] for cmd in cat["resolve"]["commands"]}
    assert "resolve.render" in kinds and cat["resolve"]["settings"]["type"] == "object"
    assert all(isinstance(p, str) and "." not in p.split("-")[0] for p in cat["resolve"]["platforms"])
    # a node on the stream with Resolve ready shows under it in the workspace's list
    from messageboard.server import stream
    streams = env["app"].state.streams
    streams.nodes["c1"] = stream.Node(conn_id="c1", name="studio", machine="studio", version="0.2.0", protocol=1,
                                      kinds=["resolve.render"], token_name="mac",
                                      extensions=[{"id": "resolve", "version": "0.1.0", "state": "ready"}])
    try:
        ws = {e["id"]: e
              for e in ok(c.get("/v1/workspaces/ws_1/extensions", headers=james))["extensions"]}
        assert [(n["machine"], n["state"]) for n in ws["resolve"]["nodes"]] == [(machine_ref(env), "ready")]
        assert ws["blender"].get("nodes", []) == []
    finally:
        streams.nodes.clear()
    # an extension's command kinds are request kinds; a made-up one isn't
    assert c.post("/api/requests", json={"kind": "resolve.render", "params": {}}, headers=james).status_code == 200
    assert c.post("/api/requests", json={"kind": "nope.render", "params": {}}, headers=james).status_code == 400


def test_rate_limits(env, monkeypatch):
    from messageboard.server.v1 import common
    c, james = env["client"], env["james"]
    monkeypatch.setattr(common, "LIMITS", {"app": (0.001, 3.0), "agent": (0.001, 3.0), "node": (0.001, 3.0)})
    monkeypatch.setattr(common, "FAILED_AUTH", (0.001, 2.0))
    common._buckets.clear()
    answers = [c.get("/v1/me", headers=james) for _ in range(4)]
    assert [r.status_code for r in answers] == [200, 200, 200, 429]
    # what's left, in every answer, so a client can slow down first
    assert [r.headers.get("ratelimit-remaining") for r in answers[:3]] == ["2", "1", "0"]
    assert answers[0].headers["ratelimit-limit"] == "3"
    r = c.get("/v1/me", headers=james)
    assert r.json()["error"]["code"] == "rate_limited" and int(r.headers["retry-after"]) >= 1
    # guessing tokens: limited per address
    bad = {"Authorization": "Bearer not-a-token"}
    assert [c.get("/v1/me", headers=bad).status_code for _ in range(3)] == [401, 401, 429]
    common._buckets.clear()


def png(color=(200, 40, 40), size=(64, 48)) -> bytes:
    import io

    from PIL import Image

    out = io.BytesIO()
    Image.new("RGB", size, color).save(out, "PNG")
    return out.getvalue()


def upload(c, headers, data: bytes, ws="ws_1", mime="image/png") -> dict:
    """Bytes into a workspace through core, in two pieces (the way a resumed upload goes): CreateUpload, then the
    bytes through /v1's plain PUT. Answers with the bytes' `sha256` and `done`."""
    import hashlib

    sha = hashlib.sha256(data).hexdigest()
    up = c.post(f"/v1/workspaces/{ws}/uploads", json={"sha256": sha, "size": str(len(data)), "mime": mime},
                headers=headers).json()["upload"]
    if up.get("done"):
        return up
    assert up["via"] == "VIA_CORE" and "received" not in up and up["id"].startswith("upl_")
    upl = up["id"]
    half = len(data) // 2
    mid = c.put(f"/v1/workspaces/{ws}/uploads/{upl}", params={"offset": 0}, content=data[:half],
                headers=headers).json()
    assert mid["received"] == half and not mid["done"]
    # starting again resumes where it was
    assert c.post(f"/v1/workspaces/{ws}/uploads", json={"sha256": sha, "size": str(len(data))},
                  headers=headers).json()["upload"]["received"] == str(half)
    wrong = c.put(f"/v1/workspaces/{ws}/uploads/{upl}", params={"offset": 0}, content=data, headers=headers)
    assert wrong.status_code == 409 and f"offset={half}" in wrong.json()["error"]["message"]
    last = c.put(f"/v1/workspaces/{ws}/uploads/{upl}", params={"offset": half}, content=data[half:],
                 headers=headers).json()
    assert last["done"] and last["sha256"] == sha
    return last


def files_block(*fids) -> dict:
    """A post's files block showing these files."""
    return {"files": {"files": [{"file": {"id": f}} for f in fids]}}


def test_files_uploads_and_posting_them(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    data = png()
    up = upload(c, james, data)
    # the same bytes again: nothing to send
    assert ok(c.post("/v1/workspaces/ws_1/uploads", json={"sha256": up["sha256"], "size": str(len(data))},
                     headers=james), 201)["upload"]["done"]
    body = {"name": "loft.png", "caption": "first light", "renditions": [{"sha256": up["sha256"], "name": "loft.png"}],
            "requestId": "f1"}
    made = c.post("/v1/workspaces/ws_1/files", json=body, headers=james)
    assert made.status_code == 201
    f = made.json()["file"]
    fid = f["id"]
    me = made.json()["linked"]["members"][0]
    assert fid.startswith("file_") and "image" in f and f["name"] == "loft.png" and f["project"] == "board"
    r = f["latest"]["renditions"][0]
    assert r["role"] == "image" and r["mime"] == "image/png" and r["size"] == str(len(data))
    assert r["sha256"] == up["sha256"]
    assert f["latest"]["caption"] == "first light" and me["handle"] == "james" and f["latest"]["by"] == {"id": me["id"], "name": "james"}
    assert len(f["versions"]) == 1
    assert c.get(r["url"]).content == data
    # a retry with the same request id is the same file
    assert ok(c.post("/v1/workspaces/ws_1/files", json=body, headers=james), 201)["file"]["id"] == f["id"]
    # not posted yet: only its uploader sees it
    assert c.get(f"/v1/workspaces/ws_1/files/{fid}", headers=scene).status_code == 404
    assert f["id"] not in [x["id"] for x in ok(c.get("/v1/workspaces/ws_1/files", headers=scene)).get("files", [])]
    # in a DM, its two members see it; posted in a channel, everyone does
    dm = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    new_post(c, james, dm["id"], blocks=[files_block(fid)])
    listed = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": dm["id"]}, headers=scene))
    post = listed["posts"][0]
    assert [x["file"]["id"] for b in post["blocks"] if "files" in b for x in b["files"]["files"]] == [fid]
    assert text_of(post) == ""
    (shown,) = listed["linked"]["files"]
    assert shown["id"] == f["id"] and shown["kind"] == "image" and shown["main"]["size"] == str(len(data))
    assert shown["thumbUrl"].endswith("&w=640")
    assert shown["name"] == "loft.png" and shown["number"] == 1 and shown["main"]["url"].startswith("/media/")
    assert [(r["role"], r["sha256"], r["size"]) for r in shown["renditions"]] == [("image", up["sha256"],
                                                                                   str(len(data)))]
    assert ok(c.get(f"/v1/workspaces/ws_1/files/{fid}", headers=scene))["file"]["name"] == "loft.png"
    assert c.get(f"/v1/workspaces/ws_1/files/{fid}", headers=editor).status_code == 404
    # nobody attaches a file they can't see, in a post or a new channel's first post
    general = {"id": general_id(c, james)}
    assert c.post("/v1/workspaces/ws_1/posts", json={"channel": general, "blocks": [files_block(fid)]},
                  headers=editor).status_code == 404
    assert c.post("/v1/workspaces/ws_1/channels", json={"name": "x", "blocks": [files_block(fid)]},
                  headers=editor).status_code == 404
    new_channel(c, james, "Loft", blocks=[{"text": {"markdown": "v1"}}, files_block(fid)])
    assert c.get(f"/v1/workspaces/ws_1/files/{fid}", headers=editor).status_code == 200
    # a new version: newest first
    up2 = upload(c, james, png((40, 40, 200)))
    v2 = ok(c.post(f"/v1/workspaces/ws_1/files/{fid}/versions", json={
        "renditions": [{"sha256": up2["sha256"], "name": "loft.png"}], "caption": "bluer"}, headers=scene), 201)
    assert v2["file"]["versionCount"] == 2 and [v["number"] for v in v2["file"]["versions"]] == [2, 1]
    scene_id = ok(c.get("/v1/me", headers=scene))["me"]["id"]
    assert v2["file"]["latest"]["caption"] == "bluer" and v2["file"]["latest"]["by"] == {"id": scene_id, "name": "scene"}
    files = ok(c.get("/v1/workspaces/ws_1/files", params={"kind": "FILE_KIND_IMAGE"}, headers=editor))["files"]
    assert files[0]["id"] == f["id"] and files[0]["latest"]["number"] == 2
    # bytes that don't match their sha256 are refused, and the upload goes
    import hashlib

    bad = ok(c.post("/v1/workspaces/ws_1/uploads", json={"sha256": hashlib.sha256(b"right").hexdigest(), "size": "5"},
                    headers=james), 201)["upload"]["id"]
    r = c.put(f"/v1/workspaces/ws_1/uploads/{bad}", params={"offset": 0}, content=b"wrong", headers=james)
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request"
    assert c.put(f"/v1/workspaces/ws_1/uploads/{bad}", params={"offset": 0}, content=b"right",
                 headers=james).status_code == 404


def test_files_stay_in_their_workspace(env):
    c, james = env["client"], env["james"]
    data = png()
    up = upload(c, james, data)
    f = ok(c.post("/v1/workspaces/ws_1/files", json={"name": "plan.png", "renditions": [{"sha256": up["sha256"],
              "name": "plan.png"}]}, headers=james), 201)["file"]
    fid = f["id"]
    new_channel(c, james, "Plan", blocks=[files_block(fid)])
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    olive_id = db.ensure_member(conn, "olive", "Olive", "human", None)
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (olive_id,))
    conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (olive_id,))
    with db.transaction(conn):
        acme = f"ch_{board.create_channel(conn, 2, 'acme', olive_id)}"
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.get(f"/v1/workspaces/ws_2/files/{fid}", headers=olive).status_code == 404
    # knowing the hash isn't having the bytes: another workspace sends them itself
    again = ok(c.post("/v1/workspaces/ws_2/uploads", json={"sha256": up["sha256"], "size": str(len(data))},
                      headers=olive), 201)["upload"]
    assert not again.get("done") and again["via"] == "VIA_CORE"
    r = c.post("/v1/workspaces/ws_2/files", json={"name": "x", "renditions": [{"sha256": up["sha256"], "name": "x"}]},
               headers=olive)
    assert r.status_code == 400 and "upload" in r.json()["error"]["message"]
    # a pasted link doesn't carry a file across, and nor does its id
    new_post(c, olive, acme, f"pointman://asset/{fid[5:]}", ws="ws_2")
    (post,) = posts_in(c, olive, acme, ws="ws_2")
    assert [b for b in post["blocks"] if "files" in b] == []
    assert c.post("/v1/workspaces/ws_2/posts", json={"channel": {"id": acme}, "blocks": [files_block(fid)]},
                  headers=olive).status_code == 404
    # with the bytes sent, they're the workspace's, and its own file and project
    upload(c, olive, png(), ws="ws_2")
    mine = ok(c.post("/v1/workspaces/ws_2/files", json={"name": "ours.png", "renditions": [{"sha256": up["sha256"],
                     "name": "ours.png"}]}, headers=olive), 201)["file"]
    assert mine["project"] == "board-acme"
    assert c.get(f"/v1/workspaces/ws_1/files/{mine['id']}", headers=james).status_code == 404


class Bucket:
    """Bucket storage, in memory: multipart uploads whose parts the test puts in place of a client."""
    kind = "s3"

    def __init__(self):
        self.objects: dict[str, bytes] = {}
        self.uploads: dict[str, dict[int, bytes]] = {}

    def _key(self, sha):
        return f"blobs/{sha[:2]}/{sha}"

    def has(self, sha):
        return self._key(sha) in self.objects

    def put_file(self, sha, src, mime):
        self.objects[self._key(sha)] = src.read_bytes()

    def staging_key(self, uid):
        return f"staging/{uid}"

    def start_multipart(self, sha, mime, key=None):
        uid = f"mp{len(self.uploads)}"
        self.uploads[uid] = {"key": key or self._key(sha), "parts": {}}
        return uid

    def part_urls(self, sha, upload_id, numbers, expires, key=None):
        return {n: f"https://bucket.example/{key}?part={n}" for n in numbers}

    def uploaded_parts(self, sha, upload_id, key=None):
        return [{"PartNumber": n, "ETag": str(n), "Size": len(b)} for n, b in self.uploads[upload_id]["parts"].items()]

    def finish_multipart(self, sha, upload_id, parts, key=None):
        u = self.uploads.pop(upload_id)
        self.objects[u["key"]] = b"".join(u["parts"][n] for n in sorted(u["parts"]))

    def key_sha256(self, key):
        import hashlib

        return hashlib.sha256(self.objects[key]).hexdigest()

    def delete_key(self, key):
        self.objects.pop(key, None)

    def adopt(self, key, sha):
        if not self.has(sha):
            self.objects[self._key(sha)] = self.objects[key]
        self.delete_key(key)


def test_big_uploads_go_to_the_bucket_staged(env):
    import hashlib

    c, james = env["client"], env["james"]
    ctx = next(r.app for r in env["app"].routes if getattr(r, "path", "") == "/v1").state.ctx
    real, bucket = ctx.storage, Bucket()
    ctx.storage = bucket
    uploads = "/v1/workspaces/ws_1/uploads"
    try:
        MiB = 1 << 20
        data = bytes(range(256)) * (20 * MiB // 256)
        sha = hashlib.sha256(data).hexdigest()
        asked = {"sha256": sha, "size": str(len(data))}
        # the same bytes already stored for another workspace: an upload must not touch them
        bucket.objects[bucket._key(sha)] = data
        up = ok(c.post(uploads, json=asked, headers=james), 201)["upload"]
        assert up["via"] == "VIA_BUCKET" and not up.get("done") and up["partSize"] == str(8 * MiB)
        assert [(p["number"], p["size"]) for p in up["parts"]] == [(1, str(8 * MiB)), (2, str(8 * MiB)),
                                                                   (3, str(4 * MiB))]
        assert "staging/" in up["parts"][0]["url"]
        upl = up["id"]
        mp = next(iter(bucket.uploads))
        parts = bucket.uploads[mp]["parts"]
        parts[1], parts[2] = data[:8 * MiB], data[8 * MiB:16 * MiB]
        # starting again resumes: only the part still to send
        again = ok(c.post(uploads, json=asked, headers=james), 201)["upload"]
        assert again["id"] == up["id"] and [p["number"] for p in again["parts"]] == [3]
        assert again["received"] == str(16 * MiB)
        r = c.post(f"{uploads}/{upl}:complete", headers=james)
        assert r.status_code == 409 and "[3]" in r.json()["error"]["message"]
        # wrong bytes: refused, and the stored blob is as it was
        parts[3] = b"\0" * (4 * MiB)
        r = c.post(f"{uploads}/{upl}:complete", headers=james)
        assert r.status_code == 400 and bucket.objects[bucket._key(sha)] == data
        assert not any(k.startswith("staging/") for k in bucket.objects)
        # the right bytes: the workspace has them
        up = ok(c.post(uploads, json=asked, headers=james), 201)["upload"]
        parts = bucket.uploads[next(iter(bucket.uploads))]["parts"]
        for n, at in ((1, 0), (2, 8 * MiB), (3, 16 * MiB)):
            parts[n] = data[at:at + 8 * MiB]
        done = ok(c.post(f"{uploads}/{up['id']}:complete", headers=james))["upload"]
        assert done["done"] and bucket.objects[bucket._key(sha)] == data
        assert not any(k.startswith("staging/") for k in bucket.objects)
        assert ok(c.post(uploads, json=asked, headers=james), 201)["upload"]["done"]
    finally:
        ctx.storage = real


def kind_of(event) -> str:
    """An event's kind: its payload's JSON name (channelCreated)."""
    (k,) = set(event) - {"id", "time", "workspace", "channel", "inThread"}
    return k


def test_events_carry_your_badges(env):
    """loupe, thread 2800 [4806]: events that change a reader's badges carry them (the channel's unread and
    mentions, the inbox count), as GET …/channels and the inbox count them, so the apps needn't ask."""
    c, james, scene = env["client"], env["james"], env["scene"]
    events = "/v1/workspaces/ws_1/events"
    cid = new_channel(c, james, "Loft")["id"]          # james is in it, so its posts count for him
    start = ok(c.get(events, headers=james))["next"]["id"]
    asked = new_post(c, scene, cid, "@james too blue?")["id"]
    page = ok(c.get(events, params={"after": start}, headers=james))
    made = next(e for e in page["events"] if "postCreated" in e)["postCreated"]
    listed = channels_of(c, james)[cid]
    # scene asked him: a question is asked of him, not a badge (MB-849), so needsYou is 0 (left out)
    waiting = len(ok(c.get("/v1/workspaces/ws_1/needsYou", headers=james)).get("items", []))
    asks = len(ok(c.get("/v1/workspaces/ws_1/asked", headers=james)).get("items", []))
    assert made["counts"] == {"unread": listed["unread"], "mentions": listed["mentions"], "inbox": 1} \
        and (waiting, asks) == (0, 1)
    assert made["counts"]["unread"] == 1 and made["counts"]["mentions"] == 1
    # scene's own view of the same event: nothing new for scene
    theirs = ok(c.get(events, params={"after": start}, headers=scene))["events"]
    assert next(e for e in theirs if "postCreated" in e)["postCreated"]["counts"].get("unread", 0) == 0
    # james reads it: the channel read his other apps hear brings the badges down (0s go unsaid)
    ok(c.patch(f"/v1/workspaces/ws_1/channels/{cid}/readState", json={}, headers=james))
    after = ok(c.get(events, params={"after": page["next"]["id"]}, headers=james))["events"]
    read = next(e for e in after if "channelRead" in e)
    assert read["channel"]["id"] == cid and read["channelRead"]["readThrough"] == {"id": asked}
    assert read["channelRead"]["counts"].get("unread", 0) == 0 and read["channelRead"]["counts"].get("mentions", 0) == 0
    # other events carry none
    ok(c.post(f"/v1/workspaces/ws_1/posts/{asked}/reactions", json={"emoji": "👍"}, headers=james), 201)
    later = ok(c.get(events, params={"after": page["next"]["id"]}, headers=james))["events"]
    assert "counts" not in next(e for e in later if "reactionChanged" in e)["reactionChanged"]


def test_events_follow_what_happens(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    events = "/v1/workspaces/ws_1/events"

    def since(who, after, **params):
        return ok(c.get(events, params={"after": after["id"], **params}, headers=who))

    start = ok(c.get(events, headers=james))
    assert start.get("events", []) == [] and start["next"]["id"].startswith("evt_") and not start.get("gap")
    cid = new_channel(c, james, "Loft", "Too blue?")["id"]
    root = first_post(c, james, cid)
    # through /api too: the database writes the log, whatever made the change (a reply in root's thread)
    reply = c.post(f"/api/channels/{cid[3:]}/messages", json={"body": "warmer", "in_thread": int(root[5:])},
                   headers=scene)
    assert reply.status_code == 200, reply.text
    rid = f"post_{reply.json()['id']}"
    ok(c.post(f"/v1/workspaces/ws_1/posts/{rid}/reactions", json={"emoji": "👍"}, headers=james), 201)
    ok(c.patch(f"/v1/workspaces/ws_1/posts/{rid}", json={"blocks": [{"text": {"markdown": "warmer, please"}}]},
               headers=scene))
    ok(c.delete(f"/v1/workspaces/ws_1/posts/{rid}", headers=james))     # (only a person deletes: DeletePost)
    page = since(james, start["next"])

    def post_of(e):
        x = e[kind_of(e)]
        return (x.get("post") or x.get("activity", {}).get("post") or {})

    said = ("channelCreated", "postCreated", "reactionChanged", "postEdited", "postDeleted")
    happened = [e for e in page["events"] if kind_of(e) in said]
    assert [(kind_of(e), post_of(e).get("id")) for e in happened] == [
        ("channelCreated", root), ("postCreated", root), ("postCreated", rid), ("reactionChanged", rid),
        ("postEdited", rid), ("postDeleted", rid)]
    made, first = happened[0], happened[1]
    # a channel made with its first post carries it
    assert made["channel"]["id"] == cid and made["channelCreated"]["channel"]["name"] == "Loft"
    assert text_of(made["channelCreated"]["post"]) == "Too blue?"
    assert text_of(first["postCreated"]["post"]) == "Too blue?" and first["channel"]["id"] == cid
    assert "inThread" not in first
    # each event carries the post as it is now: deleted, it's gone; its deletion names the thread it was in
    assert all("blocks" not in post_of(e) and e["channel"]["id"] == cid for e in happened[2:])
    assert happened[-1]["inThread"] == {"id": root}
    # who joined, and the thread's line, follow too (scene's reply put scene in the channel)
    kinds = [kind_of(e) for e in page["events"]]
    assert kinds.count("channelMembers") == 2 and "threadUpdated" in kinds
    # a read is its reader's alone: james's post read the channel for him, and joining read it for scene
    reads = lambda who: [(e["channel"]["id"], e["channelRead"].get("readThrough"))  # noqa: E731
                         for e in since(who, start["next"])["events"] if "channelRead" in e]
    assert reads(james) == [(cid, {"id": root})] and reads(scene) == [(cid, {"id": root})] and reads(editor) == []
    # caught up: nothing new, and the cursor holds
    again = since(james, page["next"])
    assert again.get("events", []) == [] and again["next"] == page["next"]
    # a DM's events reach only its members
    dm = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    new_post(c, james, dm["id"], "just us")
    seen = lambda who: [kind_of(e) for e in since(who, page["next"]).get("events", [])]  # noqa: E731
    assert seen(scene) == ["channelCreated", "channelMembers", "channelMembers", "postCreated"]
    assert seen(james) == [*seen(scene), "channelRead"]
    assert seen(editor) == []
    # paging, and a long poll answers as soon as something happens
    two = since(james, start["next"], limit=2)
    assert len(two["events"]) == 2 and two["next"] == {"id": two["events"][-1]["id"]}
    import threading

    latest = since(james, start["next"], limit=500)["next"]
    timer = threading.Timer(0.5, lambda: new_post(c, scene, root, "live"))      # a reply in root's thread
    timer.start()
    began = time.monotonic()
    live = since(james, latest, wait="10s")
    assert [(text_of(e["postCreated"]["post"]), e["inThread"], e["channel"]["id"])
            for e in live["events"] if "postCreated" in e][:1] == [("live", {"id": root}, cid)]
    assert time.monotonic() - began < 5
    # far behind, or past what the log keeps: a gap, so the app reloads
    conn = db.connect(env["data"] / "board.db")
    db.prune_events(conn, days=0)
    gone = since(james, start["next"])
    assert gone["gap"] and gone.get("events", []) == [] and gone["next"] == live["next"]
    r = c.get(events, params={"after": "nope"}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request"


def handles(body) -> dict:
    """Each member a typed answer links, by id: their handle."""
    return {m["id"]: m["handle"] for m in body.get("linked", {}).get("members", [])}


def test_a_channels_screen_is_one_request(env):
    """MB-313: include_posts, _pins and _runs bring what the apps' channel screen shows in the channel's own answer,
    the same as the posts list (order newest), the pins and the active runs give separately."""
    c, james, scene = env["client"], env["james"], env["scene"]
    cid = new_channel(c, james, "Loft", "relight @scene")["id"]
    for n in range(3):
        new_post(c, scene, cid, f"note {n}")
    new_post(c, james, cid, "/pin https://example.com/docs Docs")
    rid = open_run(env["data"], "scene", int(first_post(c, james, cid)[5:]), "s1")
    base = f"/v1/workspaces/ws_1/channels/{cid}"

    one = ok(c.get(base, params={"include_posts": True, "include_pins": True, "include_runs": True, "limit": 3},
                   headers=james))
    newest = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": cid, "order": "newest", "limit": 3},
                      headers=james))
    assert [x["id"] for x in one["posts"]] == [x["id"] for x in reversed(newest["posts"])]
    assert one["earlier"] == newest["page"]["next"] and one["earlier"]
    assert one["pins"] == ok(c.get(f"{base}/pins", headers=james))["channelPins"] and one["pins"][0]["title"] == "Docs"
    assert [r["id"] for r in one["runs"]] == [f"run_{rid}"] and one["runs"][0]["state"] == "STATE_RUNNING"
    assert one["channel"].get("unread", 0) == ok(c.get(base, headers=james))["channel"].get("unread", 0)
    # the reply box's @ suggestions too (ionet, thread 7376): as …/available names them for this channel
    got = ok(c.get(base, params={"include_available": True}, headers=james))
    assert got["available"] == ok(c.get("/v1/workspaces/ws_1/available", params={"channel": cid},
                                        headers=james))["available"]
    assert handles(got)[got["available"][0]["member"]["id"]] == "scene"     # in the channel, so first

    plain = ok(c.get(base, headers=james))                          # without them, as before
    assert not {"posts", "pins", "runs", "available"} & set(plain)
    assert c.get(base, params={"include": "posts,everything"}, headers=james).status_code == 400


def test_agents_available_runs_and_stopping_one(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    tid = new_channel(c, james, "Loft", "relight @scene")["id"]
    root = first_post(c, james, tid)
    new_post(c, scene, tid, "on it")
    start = ok(c.get("/v1/workspaces/ws_1/events", headers=james))["next"]["id"]
    # the node starts a run for the mention, and reports what it's doing
    rid = open_run(env["data"], "scene", int(root[5:]), "s1")
    c.patch(f"/api/runs/{rid}", json={"activity": "Rendering frame 12", "steps": 4}, headers=mac)
    listed = ok(c.get("/v1/workspaces/ws_1/runs", params={"active": True}, headers=james))
    runs = listed["runs"]
    assert [(r["id"], handles(listed)[r["agent"]["id"]], r["state"], r["activity"]) for r in runs] == [
        (f"run_{rid}", "scene", "STATE_RUNNING", "Rendering frame 12")]
    assert runs[0]["channel"]["id"] == tid and runs[0]["trigger"]["id"] == root
    # only that channel's, when asked for one
    assert [r["id"] for r in ok(c.get("/v1/workspaces/ws_1/runs", params={"channel": tid},
                                      headers=james))["runs"]] == [f"run_{rid}"]
    # who's available: scene first (in the channel), working, and on what
    got = ok(c.get("/v1/workspaces/ws_1/available", params={"channel": tid}, headers=james))
    avail, who = got["available"], handles(got)
    assert who[avail[0]["member"]["id"]] == "scene" and avail[0]["status"] == "STATUS_WORKING"
    assert avail[0]["activity"] == "Rendering frame 12" and avail[0]["inChannelAt"]
    assert all(who[a["member"]["id"]] != "james" for a in avail)
    # only a person stops a run, and it's audited
    assert c.post(f"/v1/workspaces/ws_1/runs/run_{rid}:stop", headers=scene).status_code == 403
    stopped = ok(c.post(f"/v1/workspaces/ws_1/runs/run_{rid}:stop", headers=james))
    assert stopped["run"]["state"] == "STATE_CANCELLING"
    # and its node is told to end it (before, only the status said so, which no node reads: run 105 stayed stopping)
    from messageboard.server import db as core_db

    cx = core_db.connect(env["data"] / "board.db")
    try:
        sent = [(r[0], r[1]) for r in cx.execute("SELECT kind, params FROM requests WHERE kind = 'agent.stop'")]
    finally:
        cx.close()
    assert sent == [("agent.stop", '{"handle": "scene"}')], sent
    c.post(f"/v1/workspaces/ws_1/runs/run_{rid}:stop", headers=james)          # again: nothing more
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert audit[0]["action"] == "run.stop" and audit[0]["target"] == {"run": {"id": f"run_{rid}"}}   # an ObjectRef
    c.patch(f"/api/runs/{rid}", json={"status": "cancelled"}, headers=mac)
    assert ok(c.get(f"/v1/workspaces/ws_1/runs/run_{rid}", headers=james))["run"]["finishedAt"]
    # each change is an event, with the run as it is now
    events = ok(c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james)).get("events", [])
    runs_seen = [e for e in events if "runUpdated" in e]
    assert len(runs_seen) == 4 and all(e["runUpdated"]["run"]["id"] == f"run_{rid}" for e in runs_seen)
    assert runs_seen[-1]["runUpdated"]["run"]["state"] == "STATE_CANCELLED" and runs_seen[0]["channel"]["id"] == tid
    # a run in a DM is seen only by its members
    dm = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    d = new_post(c, james, dm["id"], "@scene x")
    private = open_run(env["data"], "scene", int(d["id"][5:]))
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{private}", headers=james).status_code == 200
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{private}", headers=env["editor"]).status_code == 404
    assert f"run_{private}" not in {r["id"] for r in ok(c.get("/v1/workspaces/ws_1/runs",
                                                                      headers=env["editor"])).get("runs", [])}


def test_a_person_sees_and_stops_a_run_in_two_agents_dm(env):
    """MB-870 (James, thread 25460 [35436]): an agent's run in two agents' DM was in no person's runs list, run page
    or Stop ("no such run"), though at-work counted it. A person sees and stops every agent's run, with its channel,
    trigger and words left out where they can't see the channel. Its activity history stays with the DM."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    dm = f"ch_{c.post('/api/dms', json={'handle': 'editor'}, headers=scene).json()['id']}"
    asked = new_post(c, scene, dm, "@editor run the size curve")
    rid = open_run(env["data"], "editor", int(asked["id"][5:]))
    c.patch(f"/v1/node/runs/{rid}", json={"activity": "Training size 4 of 5", "steps": 3}, headers=mac)

    run = ok(c.get(f"/v1/workspaces/ws_1/runs/run_{rid}", headers=james))["run"]
    assert run["state"] == "STATE_RUNNING" and run["steps"] == 3
    assert not {"channel", "trigger", "activity", "summary", "item"} & set(run), run
    listed = ok(c.get("/v1/workspaces/ws_1/runs", params={"active": True}, headers=james))["runs"]
    assert [r["id"] for r in listed] == [f"run_{rid}"] and not {"channel", "activity"} & set(listed[0])
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{rid}/activity", headers=james).status_code == 404

    stopped = ok(c.post(f"/v1/workspaces/ws_1/runs/run_{rid}:stop", headers=james))["run"]
    assert stopped["state"] == "STATE_CANCELLING" and "channel" not in stopped
    # the DM's members still see all of it
    mine = ok(c.get(f"/v1/workspaces/ws_1/runs/run_{rid}", headers=scene))["run"]
    assert mine["channel"]["id"] == dm and mine["activity"] == "Training size 4 of 5"


def test_a_channels_mention_badge_opens_each_post_it_counts(env):
    """MB-611 (refposts, thread 2141 [18755]): a channel's @N as its posts, oldest first, so the badge opens the first
    and then the next. Exactly what the count counts: a post that's read, or doesn't name you, isn't one."""
    c, james, scene = env["client"], env["james"], env["scene"]
    cid = new_channel(c, scene, "Badge", "start")["id"]
    url = f"/v1/workspaces/ws_1/channels/{cid}/mentions"
    ok(c.post(f"/v1/workspaces/ws_1/channels/{cid}:join", json={}, headers=james))     # (what's there is read)
    say = lambda text, **more: new_post(c, scene, cid, text, **more)["id"]  # noqa: E731
    first = say("@james one")
    say("nothing for james")
    reply = new_post(c, scene, first, "@james in its thread")["id"]
    second = say("@james two")
    got = ok(c.get(url, headers=james))
    assert [(m["post"]["id"], m["channel"]["id"], m.get("inThread", {}).get("id"))
            for m in got["unreadMentions"]] == [(first, cid, None), (reply, cid, first), (second, cid, None)]
    assert "next" not in got.get("page", {})
    count = lambda: channels_of(c, james)[cid].get("mentions", 0)  # noqa: E731
    assert count() == 3
    mentioned = lambda body: [m["post"]["id"] for m in body.get("unreadMentions", [])]  # noqa: E731
    # a page at a time
    page = ok(c.get(url, params={"limit": 2}, headers=james))
    assert mentioned(page) == [first, reply] and page["page"]["next"]
    rest = ok(c.get(url, params={"limit": 2, "after": page["page"]["next"]}, headers=james))
    assert mentioned(rest) == [second] and "next" not in rest.get("page", {})
    # reading a thread takes its mentions off the list as off the count, and reading the channel the channel's;
    # nobody else sees james's
    ok(c.patch(f"/v1/workspaces/ws_1/threads/{first}/readState", json={}, headers=james))
    assert mentioned(ok(c.get(url, headers=james))) == [first, second] and count() == 2
    assert mentioned(ok(c.get(url, headers=scene))) == []
    ok(c.patch(f"/v1/workspaces/ws_1/channels/{cid}/readState", json={}, headers=james))
    assert mentioned(ok(c.get(url, headers=james))) == [] and count() == 0
    assert c.get(url, params={"after": "post_1"}, headers=james).status_code == 400


def test_what_the_apps_draw(env):
    """Everything a channel list, a channel, a post's thread and the inbox show, so the apps can move."""
    c, james, scene = env["client"], env["james"], env["scene"]
    up = upload(c, james, png())
    fid = ok(c.post("/v1/workspaces/ws_1/files", json={"name": "loft-key.png", "renditions": [
        {"sha256": up["sha256"], "name": "loft-key.png"}]}, headers=james), 201)["file"]["id"]
    ch = new_channel(c, james, "Loft", blocks=[{"text": {"markdown": "**Too** blue?"}},
                                               {"files": {"files": [{"file": {"id": fid}}]}}])
    cid = ch["id"]
    root = first_post(c, james, cid)
    james_id, scene_id = ch["createdBy"]["id"], ok(c.get("/v1/me", headers=scene))["me"]["id"]
    assert ch["postCount"] == 1 and ch["lastPost"]["id"] == root and ch["joined"]
    assert ch.get("unread", 0) == 0 and ch["readThrough"]["id"] == root
    first = new_post(c, scene, cid, "warmer, @james?")["id"]
    reply = new_post(c, scene, root, "or cooler", reply_to={"id": root})["id"]       # in root's thread
    ok(c.post(f"/v1/workspaces/ws_1/posts/{first}/reactions", json={"emoji": "👍"}, headers=james), 201)
    # the channel list: what's new for james (a reply is read in its thread, not counted here), and the newest post
    chans = ok(c.get("/v1/workspaces/ws_1/channels", headers=james))
    listed, summaries = next(x for x in chans["channels"] if x["id"] == cid), {p["id"]: p for p in chans["linked"]["posts"]}
    assert listed["name"] == "Loft" and listed["unread"] == 1 and listed["mentions"] == 1 and listed["postCount"] == 2
    last = summaries[listed["lastPost"]["id"]]
    assert listed["lastPost"] == {"id": reply} and last["channel"]["id"] == cid       # MB-611: it opens
    assert last["author"]["id"] == scene_id and last["preview"] == "or cooler"
    assert listed["readThrough"]["id"] == root                   # open at the first new post
    # posts: reactions say who; a post's files; the thread under its first post
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": cid}, headers=james))
    posts, activity = got["posts"], got["activity"]
    assert [p["id"] for p in posts] == [root, first]
    assert activity[1]["reactions"] == [{"emoji": "👍", "by": [{"id": james_id, "name": "james"}]}]
    assert text_of(posts[0]) == "**Too** blue?" and [s["kind"] for s in got["linked"]["files"]] == ["image"]
    assert [b["files"]["files"][0]["file"]["id"] for b in posts[0]["blocks"] if "files" in b] == [fid]
    thread = activity[0]["thread"]
    assert (thread["post"]["id"], thread["replies"], thread["lastReply"]["id"], thread["unread"]) == (root, 1, reply, 1)
    assert [p["id"] for p in thread["people"]] == [scene_id] and thread["following"]
    assert "thread" not in activity[1]
    # a reply carries what it answers and the thread it's in (replies.md), quoted where it's shown alone: the inbox
    shown = posts_in(c, james, root)
    assert [p["id"] for p in shown] == [root, reply]
    assert shown[1]["replyTo"] == {"id": root} and shown[1]["inThread"] == {"id": root}
    assert not shown[1].get("alsoInChannel")
    # the inbox: unread per item, the channel's name, the total
    inbox = ok(c.get("/v1/workspaces/ws_1/inbox", headers=james))
    assert inbox["unread"] >= 2 and inbox["items"][0]["unread"] and inbox["items"][0]["post"]["id"] == reply
    assert {x["id"]: x.get("name") for x in inbox["linked"]["channels"]}[inbox["items"][0]["post"]["channel"]["id"]] \
        == "Loft"
    quoted = {x["id"]: x for x in inbox["linked"]["posts"]}[root]
    assert (quoted["author"]["id"], quoted["preview"]) == (james_id, "Too blue?")
    # read: nothing unread, read through the newest; the thread read too
    ok(c.patch(f"/v1/workspaces/ws_1/channels/{cid}/readState", json={}, headers=james))
    again = ok(c.get(f"/v1/workspaces/ws_1/channels/{cid}", headers=james))["channel"]
    assert again.get("unread", 0) == 0 and again.get("mentions", 0) == 0 and again["readThrough"] == {"id": reply}
    ok(c.patch(f"/v1/workspaces/ws_1/threads/{root}/readState", json={}, headers=james))
    assert ok(c.get(f"/v1/workspaces/ws_1/threads/{root}", headers=james))["thread"].get("unread", 0) == 0
    # the channel's media, in order, each version once
    media = ok(c.get(f"/v1/workspaces/ws_1/channels/{cid}/files", headers=scene))["channelFiles"]
    assert [(m["post"]["id"], m["file"]["id"]) for m in media] == [(root, fid)]

    # search finds files by name
    def files(q, **more):
        return [x["id"] for x in ok(c.post("/v1/workspaces/ws_1/posts:search", json={"query": q, **more},
                                              headers=james)).get("files", [])]
    assert files("loft key") == [fid]
    # and keeps to the search's filters: posted by james, in this channel, but no decision (macaudit, thread 9175)
    other = new_channel(c, james, "Elsewhere")
    assert files("loft key from:@james") == [fid] and files("loft key", channel={"id": cid}) == [fid]
    assert files("loft key", channel={"id": other["id"]}) == []
    assert files("loft key from:@scene") == [] and files("loft key is:decision") == []
    assert files("loft key has:file") == [fid]
    # a chart post carries its spec
    conn = db.connect(env["data"] / "board.db")
    from tests.test_charts import loss_spec

    board.chart_post(conn, int(cid[3:]), int(scene_id[4:]), loss_spec(), in_thread=int(root[5:]))
    last = posts_in(c, james, root)[-1]
    got = ok(c.get(f"/v1/workspaces/ws_1/posts/{last['id']}", headers=james))["post"]
    assert got["blocks"][1]["chart"]["title"] == "Loss by step"     # its chart is a block row (TYPES-12)


def test_the_agent_registry(env):
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    start = ok(c.get("/v1/workspaces/ws_1/events", headers=james))["next"]["id"]
    url = "/v1/workspaces/ws_1/agents/scene"
    # its machine sets it up (a /spawn): the registry is seeded from that
    on_node(env["data"], "scene", "studio", "/Users/j/Documents/youtube/scene", model="opus")
    scene_cfg = ok(c.get(url, headers=james))["agent"]
    assert scene_cfg["machine"] == machine_ref(env) and scene_cfg["folder"] == "/Users/j/Documents/youtube/scene"
    assert scene_cfg["source"] == "SOURCE_NODE" and scene_cfg["wakes"] and scene_cfg["model"] == "opus"
    assert "scene" in {a["handle"] for a in ok(c.get("/v1/workspaces/ws_1/agents", headers=james))["agents"]}
    # an owner edits it: audited with what it was, and setting it up again no longer overwrites it
    got = ok(c.patch(url, json={"changes": {"resident": True, "limits": {"maxDuration": "1800s"}}},
                     headers=james))["agent"]
    assert got["resident"] and got["limits"]["maxDuration"] == "1800s"
    assert got["source"] == "SOURCE_CORE" and got["updatedBy"] == {"id": ok(c.get("/v1/me", headers=james))["me"]["id"], "name": "james"}
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"][0]
    assert audit["action"] == "agent.settings" and audit["detail"]["before"]["resident"] == 0
    on_node(env["data"], "scene", "studio", "/elsewhere")
    assert ok(c.get(url, headers=james))["agent"]["folder"] == "/Users/j/Documents/youtube/scene"
    # checked: no relative folders, no .., known clients only; agents and nodes can't edit
    for bad in ({"folder": "relative/path"}, {"folder": "/a/../etc"}, {"harness": {"id": "bash"}},
                {"tools": "everything"}):
        r = c.patch(url, json={"changes": bad}, headers=james)
        assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", bad
    assert c.patch(url, json={"changes": {"model": "x"}}, headers=scene).status_code == 403
    assert c.patch(url, json={"changes": {"model": "x"}}, headers=mac).status_code == 403
    # a member who isn't an owner or admin can't either
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.patch(url, json={"changes": {"model": "x"}}, headers=olive).status_code == 403
    # each change is an event, for the workspace (no channel)
    events = ok(c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=olive)).get("events", [])
    agent_events = [e for e in events if "agentUpdated" in e]
    assert len(agent_events) == 2 and agent_events[-1]["agentUpdated"]["agent"]["resident"]
    assert "channel" not in agent_events[-1]
    # Retired enum input is skipped, even when its value names another client.
    before = ok(c.get(url, headers=james))["agent"]["harness"]
    assert before == {"id": "claude"}
    ignored = ok(c.patch(url, json={"changes": {"client": "CLIENT_CODEX"}}, headers=james))["agent"]
    assert ignored["harness"] == before
    assert ok(c.get(url, headers=james))["agent"]["harness"] == before


def test_behaviours_in_the_registry(env):
    """An agent's behaviours (docs/dev/behaviors.md): in the registry, from its node's wake.toml or granted (PUT
    …/extensions/{id}/agents/{handle}: test_agent_extensions), and checked. Each wake core sends carries them
    (test_behaviors), so its node adds those it has installed to the prompt."""
    import pytest

    from messageboard.server import agent_registry

    c, james = env["client"], env["james"]
    on_node(env["data"], "scene", "studio", "/Users/j/scene", behaviors=["karpathy"])
    assert ok(c.get("/v1/workspaces/ws_1/agents/scene", headers=james))["agent"]["behaviors"] == [{"id": "karpathy"}]
    # granted one by one, never set whole: the agent's PATCH doesn't take them (thread 10562 [10804])
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"updateMask": "behaviors"}, headers=james)
    assert r.status_code == 400 and "behaviors" in r.text, r.text
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"changes": {"behaviors": [{"id": "terse"}]}},
                headers=james)       # given anyway, as output only: passed over
    assert ok(r)["agent"]["behaviors"] == [{"id": "karpathy"}]
    # extension ids only (no hyphens, no paths), at most 16, once each
    for bad in (["mb-karpathy"], ["../x"], [f"b{i:02d}" for i in range(17)]):
        with pytest.raises(agent_registry.Invalid):
            agent_registry.check({"behaviors": bad})
    assert json.loads(agent_registry.check({"behaviors": ["karpathy", "terse", "karpathy"]})["behaviors"]) == \
        ["karpathy", "terse"]


def test_an_agents_voice(env):
    """VOICE-4: each agent's voice in calls, in the registry: the voice engine's id for it (Kokoro's af_heart; core
    keeps no list) and how fast it speaks. Owners and admins set and clear it with the agent's PATCH; the apps read
    it in the agent, and the voice extension through its node. One agent's in a workspace (409 naming who has it);
    another workspace may have the same."""
    import pytest

    from messageboard.server import agent_registry

    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    url = "/v1/workspaces/ws_1/agents/{}"
    voice = lambda agent: (agent.get("voice"), agent.get("voiceSpeed"))
    read = lambda handle: voice(ok(c.get(url.format(handle), headers=james))["agent"])
    change = lambda handle, changes, who=james, **more: c.patch(url.format(handle), json={"changes": changes, **more},
                                                                headers=who)
    on_node(env["data"], "scene", "studio", "/Users/j/scene")
    on_node(env["data"], "editor", "studio", "/Users/j/editor")
    assert read("scene") == (None, 1.0)
    start = ok(c.get("/v1/workspaces/ws_1/events", headers=james))["next"]["id"]
    # set: an event, audited, and the registry's source as its node seeded it (a node doesn't seed a voice)
    got = ok(change("scene", {"voice": "af_heart", "voiceSpeed": 1.2}))["agent"]
    assert (*voice(got), got["source"]) == ("af_heart", 1.2, "SOURCE_NODE")
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"][0]
    assert audit["action"] == "agent.settings" and audit["detail"]["before"]["voice"] is None
    assert (audit["detail"]["after"]["voice"], audit["detail"]["after"]["voice_speed"]) == ("af_heart", 1.2)
    events = ok(c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james)).get("events", [])
    assert [e["agentUpdated"]["agent"]["voice"] for e in events if "agentUpdated" in e] == ["af_heart"]
    # read: the agent, the list, and its node's lookup
    assert read("scene") == ("af_heart", 1.2)
    listed = {a["handle"]: a for a in ok(c.get("/v1/workspaces/ws_1/agents", headers=james))["agents"]}
    assert voice(listed["scene"]) == ("af_heart", 1.2) and voice(listed["editor"]) == (None, 1.0)
    node = c.get("/v1/node/agents/scene", params={"machine": "studio"}, headers=mac).json()
    assert (node["voice"], node["voice_speed"]) == ("af_heart", 1.2)
    # checked: a voice's id (a-z, 0-9 and _, at most 32) and a speed from 0.5 to 2, else 422 and nothing changes;
    # a value of the wrong type isn't the request's at all (400)
    for bad in ({"voice": "AF_Heart"}, {"voice": "af-heart"}, {"voice": "af heart"}, {"voice": ""},
                {"voice": "a" * 33}, {"voiceSpeed": 0.4}, {"voiceSpeed": 2.01}):
        r = change("scene", bad)
        assert r.status_code == 422, (bad, r.text)
    for bad in ({"voice": 7}, {"voiceSpeed": "fast"}):
        r = change("scene", bad)
        assert r.status_code == 400, (bad, r.text)
    assert read("scene") == ("af_heart", 1.2)
    for bad in ({"voice": "AF_Heart"}, {"voice": "../x"}, {"voice_speed": 0.4}, {"voice_speed": True},
                {"voice_speed": float("nan")}):
        with pytest.raises(agent_registry.Invalid):
            agent_registry.check(bad)
    ok(change("scene", {"voice": "a" * 32, "voiceSpeed": 2}))
    assert ok(change("scene", {"voice": "af_heart", "voiceSpeed": 0.5}))["agent"]["voiceSpeed"] == 0.5
    # the same rights as its other settings: owners and admins, through an app
    assert change("scene", {"voice": "am_adam"}, who=scene).status_code == 403
    assert change("scene", {"voice": "am_adam"}, who=mac).status_code == 403
    olive = make_token(env["data"], "olive", "member", "human")
    assert change("scene", {"voice": "am_adam"}, who=olive).status_code == 403
    # one agent's in a workspace: another's is a 409 naming who has it, and changes nothing
    r = change("editor", {"voice": "af_heart", "voiceSpeed": 1.5})
    assert r.status_code == 409 and r.json()["error"]["code"] == "conflict", r.text
    assert r.json()["error"]["message"] == "af_heart is @scene's voice already: give @scene another first, or pick " \
                                           "another"
    assert read("editor") == (None, 1.0)
    ok(change("scene", {"voice": "af_heart"}))                       # its own
    # clear: in the mask but not given, and the voice is free; the speed stays, and cleared it's back to 1
    assert voice(ok(change("scene", {}, updateMask="voice"))["agent"]) == (None, 0.5)
    node = c.get("/v1/node/agents/scene", params={"machine": "studio"}, headers=mac).json()
    assert (node["voice"], node["voice_speed"]) == (None, 0.5)
    assert ok(change("scene", {}, updateMask="voiceSpeed"))["agent"]["voiceSpeed"] == 1.0
    assert ok(change("editor", {"voice": "af_heart"}))["agent"]["voice"] == "af_heart"
    # a despawned agent's voice is free to take (its row stays, should it be brought back)
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE members SET despawned_at = 1 WHERE handle = 'editor'")
        assert ok(change("scene", {"voice": "af_heart"}))["agent"]["voice"] == "af_heart"
        assert conn.execute("""SELECT s.voice FROM agent_settings s JOIN members m ON m.id = s.member_id
                               WHERE m.handle = 'editor'""").fetchone()[0] is None
        # another workspace's agent may have the same voice; the database keeps two in one apart
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        other = db.ensure_member(conn, "acmebot", "Acmebot", "agent", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (other,))
        conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'member', 0)", (other,))
        jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        with db.transaction(conn):
            agent_registry.edit(conn, other, 2, jid, {"voice": "af_heart"})
        assert tuple(conn.execute("SELECT workspace_id, voice FROM agent_settings WHERE member_id = ?",
                                  (other,)).fetchone()) == (2, "af_heart")
        with pytest.raises(db.IntegrityError), db.transaction(conn):
            conn.execute("UPDATE agent_settings SET voice = 'af_heart', workspace_id = 1 WHERE member_id = ?",
                         (other,))
    finally:
        conn.close()


def test_agents_that_never_posted_and_are_gone_arent_listed(env):
    """MB-82 (James, thread 2484 [2585]): sessions that never posted and have ended (benches and tests
    leave many), and agents nothing wakes that never did anything, drop out of who's available and the
    member lists. A profile still finds them, and one is listed again once it posts or its session opens."""
    from messageboard.server import admin, board, sessions

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    gone = sessions.create(conn, "s-gone", jid, "agent-00", "/private/var/folders/x/agent", "studio", "closed")
    sessions.create(conn, "s-live", jid, "notes-eb", "/Users/j/notes", "studio", "idle")
    talked = sessions.create(conn, "s-talked", jid, "agent-07", "/tmp/agent", "studio", "closed")
    board.post(conn, int(general_id(c, james)[3:]), talked, "hello from a bench")
    admin.upsert_member(conn, "ka-49")                     # added two days ago, never used the board
    conn.execute("UPDATE members SET created_at = created_at - 2 * 86400 WHERE handle = 'ka-49'")
    admin.upsert_member(conn, "fresh")                     # added just now: it gets a day to connect
    admin.upsert_member(conn, "woken")
    conn.execute("UPDATE members SET wake = 1, created_at = created_at - 2 * 86400 WHERE handle = 'woken'")

    def listed():
        got = ok(c.get("/v1/workspaces/ws_1/available", headers=james))
        available = {handles(got)[a["member"]["id"]] for a in got["available"]}
        members = {m["handle"] for m in ok(c.get("/v1/workspaces/ws_1/members", headers=james))["members"]}
        assert available - {"james"} <= members
        return members

    shown = listed()
    assert {"notes-eb", "agent-07", "fresh", "woken"} <= shown and not {"agent-00", "ka-49"} & shown
    assert c.get("/v1/workspaces/ws_1/members/agent-00/profile", headers=james).status_code == 200
    conn.execute("UPDATE members SET session_status = 'busy' WHERE id = ?", (gone,))   # its session opens again
    assert "agent-00" in listed()


def test_a_node_opens_an_extensions_own_vault_items(env):
    """MB-106 (patchbay and shipwright, thread 2255 [2689]): rota's accounts as vault items named rota.<label>.
    A node gets its own machine's seal of one, only for an extension it reports installed; never other
    items, other machines' seals, or any of it as anyone but a node. Each open is logged."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from messageboard.server import vault

    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    for name in ("rota.work", "rota.personal", "OPENAI_API_KEY"):
        with db.transaction(conn):
            sid = vault.store(conn, name=name, member_id=jid, machine="studio", grant=[], hours=None, note="",
                              channel_id=None, text="")
            vault.ready(conn, sid, {"studio": f"sealed {name} for studio"}, {"kind": "token"})
    ask = {"machine": "studio"}
    assert c.get("/v1/node/vault", params={**ask, "prefix": "rota."}, headers=mac).status_code == 403   # not installed
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "extension/rota", "kind": "extension", "version": "0.1.0", "state": "ok"}]}, headers=mac)
    listed = c.get("/v1/node/vault", params={**ask, "prefix": "rota."}, headers=mac).json()
    assert [x["name"] for x in listed] == ["rota.personal", "rota.work"] and listed[0]["version"] == 1
    got = c.get("/v1/node/vault/rota.work", params=ask, headers=mac).json()
    assert got == {"name": "rota.work", "secret": got["secret"], "version": 1, "sealed": "sealed rota.work for studio",
                   "cacheable": True}
    assert conn.execute("SELECT i.name FROM secrets s JOIN vault_items i ON i.id = s.item_id WHERE s.id = ?",
                        (got["secret"],)).fetchone()[0] == "rota.work"
    # not someone else's items, not another machine's seal, not as a person, not an extension it hasn't
    assert c.get("/v1/node/vault/OPENAI_API_KEY", params=ask, headers=mac).status_code == 400
    assert c.get("/v1/node/vault", params={**ask, "prefix": "OPENAI"}, headers=mac).status_code == 400
    assert c.get("/v1/node/vault/rota.work", params={"machine": "nixos"}, headers=mac).status_code == 403
    assert c.get("/v1/node/vault/rota.work", params=ask, headers=james).status_code == 403
    assert c.get("/v1/node/vault/github.app", params=ask, headers=mac).status_code == 403
    log = ok(c.get("/v1/workspaces/ws_1/secrets/rota.work", headers=james))["secret"]["log"]
    assert any(e["action"] == "ACTION_RUN" and e["machine"] == machine_ref(env) and "rota" in e.get("detail", "")
               for e in log)


def test_a_node_opens_named_items_only_with_its_extension_robots_grant(env):
    from messageboard.server import robots, vault

    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        robot = robots.extension_robot(conn, 1, "spacesheep")
        other = robots.extension_robot(conn, 1, "rota")
        sid = vault.store(conn, name="MIXPANEL_SA_SECRET", member_id=jid, machine="studio", grant=[],
                          hours=None, note="", channel_id=None, text="")
        vault.ready(conn, sid, {"studio": "sealed test credential"}, {})
    url = "/v1/node/vault/MIXPANEL_SA_SECRET"
    ask = {"machine": "studio", "extension": "spacesheep"}
    read = lambda **q: c.get(url, params={**ask, **q}, headers=mac)  # noqa: E731
    # A grant alone isn't enough: the calling node must report the extension installed.
    with db.transaction(conn):
        vault.give(conn, "MIXPANEL_SA_SECRET", robot, jid)
    assert read().status_code == 403
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": f"extension/{ext}", "kind": "extension", "version": "0.1.0", "state": "ok"}
        for ext in ("spacesheep", "rota")]}, headers=mac)
    got = read()
    assert got.status_code == 200, got.text
    assert got.json()["sealed"] == "sealed test credential"
    log = conn.execute("""SELECT l.member_id, mc.name AS machine, l.detail FROM vault_log l
                          JOIN machines mc ON mc.id = l.machine_id WHERE l.secret_id = ? AND l.action = 'run'""",
                       (sid,)).fetchone()
    assert log["member_id"] == robot and log["machine"] == "studio" and "spacesheep" in log["detail"]
    assert read(extension="rota").status_code == 403
    assert read(machine="nixos").status_code == 403
    assert c.get(url, params=ask, headers=james).status_code == 403
    # No value is returned to a robot removed from this workspace, even if its grant remains.
    with db.transaction(conn):
        conn.execute("DELETE FROM workspace_members WHERE member_id = ? AND workspace_id = 1", (robot,))
    assert read().status_code == 403
    with db.transaction(conn):
        robots.extension_robot(conn, 1, "spacesheep")
        vault.take_away(conn, "MIXPANEL_SA_SECRET", robot, jid, "james")
    assert read().status_code == 403
    with db.transaction(conn):
        vault.give(conn, "MIXPANEL_SA_SECRET", other, jid)
    assert read().status_code == 403
    assert read(extension="rota").status_code == 200
    with db.transaction(conn):
        conn.execute("UPDATE secrets SET expires_at = 1 WHERE id = ?", (sid,))
    assert read(extension="rota").status_code == 404

def test_a_node_cannot_open_another_workspaces_named_robot_secret(env):
    from messageboard.server import robots, vault

    c, mac = env["client"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        robot = robots.extension_robot(conn, 1, "spacesheep")
        assert robots.extension_robot(conn, 2, "spacesheep") == robot
        sid = vault.store(conn, name="MIXPANEL_SA_SECRET", member_id=jid, machine="studio", grant=[robot],
                          hours=None, note="", channel_id=None, text="")
        # Even a seal for B's machine and the shared robot's grant cannot cross the workspace boundary.
        vault.ready(conn, sid, {"studio": "sealed A", "acme-node": "sealed B"}, {})
    acme = make_token(env["data"], "acme-node", "daemon", "robot")
    with db.transaction(conn):
        member = conn.execute("SELECT id FROM members WHERE handle = 'acme-node'").fetchone()[0]
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (member,))
        conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'agent', 0)", (member,))
    for who, machine in ((mac, "studio"), (acme, "acme-node")):
        assert c.post("/v1/node/health", json={"machine": machine, "parts": [
            {"id": "extension/spacesheep", "kind": "extension", "version": "0.1.0", "state": "ok"}
        ]}, headers=who).status_code == 200
    url = "/v1/node/vault/MIXPANEL_SA_SECRET"
    assert c.get(url, params={"machine": "studio", "extension": "spacesheep"}, headers=mac).status_code == 200
    assert vault.may_use_item(conn, "MIXPANEL_SA_SECRET", robot)
    refused = c.get(url, params={"machine": "acme-node", "extension": "spacesheep"}, headers=acme)
    assert refused.status_code == 404, refused.text
    assert "sealed B" not in refused.text
    assert conn.execute("""SELECT COUNT(*) FROM vault_log l JOIN machines mc ON mc.id = l.machine_id
                           WHERE l.secret_id = ? AND l.action = 'run' AND mc.name = ?""",
                        (sid, "acme-node")).fetchone()[0] == 0
    assert c.get(url, params={"machine": "studio", "extension": "spacesheep"}, headers=mac).status_code == 200


def test_a_runs_activity_history(env):
    """James, thread 2484 [2725]: behind an agent's status line, everything its run has done, with when.
    Each change in its activity is kept (a repeat isn't), seen by whoever can see the run."""
    c, james, mac = env["client"], env["james"], env["mac"]
    ch = next(x["id"] for x in c.get("/api/channels", headers=james).json() if x.get("name") == "general")
    post = c.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight"}, headers=james).json()
    run = open_run(env["data"], "scene", post["id"])
    for activity, steps in (("Reading loft.blend", 1), ("Reading loft.blend", 2), ("Rendering frame 1", 5),
                            ("Posting on the board", 9)):
        c.patch(f"/v1/node/runs/{run}", json={"activity": activity, "steps": steps}, headers=mac)
    got = ok(c.get(f"/v1/workspaces/ws_1/runs/run_{run}/activity", headers=james))["activity"]
    assert [(x["activity"], x["steps"]) for x in got] == [("Reading loft.blend", 1), ("Rendering frame 1", 5),
                                                          ("Posting on the board", 9)]
    from datetime import datetime
    when = datetime.fromisoformat   # times, not strings: one on a whole second prints without decimals (…46Z)
    assert when(got[0]["at"]) <= when(got[-1]["at"])
    assert c.get("/v1/workspaces/ws_1/runs/run_999999/activity", headers=james).status_code == 404


def test_channels_dms_renaming_pins_and_commands(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = ok(c.post("/v1/workspaces/ws_1/channels", json={"name": "lookdev", "topic": "how things look"},
                   headers=james), 201)["channel"]
    assert ch["name"] == "lookdev" and ch["kind"] == "KIND_CHANNEL" and ch["topic"] == "how things look"
    # names repeat: another lookdev is a channel of its own
    twin = ok(c.post("/v1/workspaces/ws_1/channels", json={"name": "lookdev"}, headers=james), 201)["channel"]
    assert twin["id"] != ch["id"] and twin["name"] == "lookdev"
    dm = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))
    assert dm["channel"]["kind"] == "KIND_DM"
    assert [handles(dm)[m["id"]] for m in dm["channel"]["members"]] == ["scene"]
    again = ok(c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james))
    assert again["channel"]["id"] == dm["channel"]["id"]
    assert c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "nobody"}]},
                  headers=james).status_code == 404
    tid = ch["id"]
    new_post(c, scene, tid, "warm?")
    # renaming: whoever made it, or an owner or admin (UpdateChannel); never a DM
    rename = lambda cid, who, name: c.patch(f"/v1/workspaces/ws_1/channels/{cid}",  # noqa: E731
                                            json={"name": name, "update_mask": "name"}, headers=who)
    assert rename(tid, scene, "x").status_code == 403
    assert ok(rename(tid, james, "Grade, take 2"))["channel"]["name"] == "Grade, take 2"
    assert rename(dm["channel"]["id"], james, "us").status_code == 400
    # commands work as posts, as on every surface: /pin pins, and the post says so
    pin = new_post(c, james, tid, "/pin https://example.com/lut LUT notes")
    assert "Pinned" in text_of(pin)
    pins = ok(c.get(f"/v1/workspaces/ws_1/channels/{tid}/pins", headers=scene))["channelPins"]
    assert pins == [{"url": "https://example.com/lut", "title": "LUT notes", "pinnedBy": pin["author"],
                     "pinnedAt": pins[0]["pinnedAt"]}]
    bad = c.post("/v1/workspaces/ws_1/posts", json={"channel": {"id": tid}, "blocks": [
        {"text": {"markdown": "/pin not-a-link"}}]}, headers=james)
    assert bad.status_code == 201 and text_of(bad.json()["post"]) == "/pin not-a-link"     # kept, with @board's why (MB-718)


def test_notes_on_files(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    up = upload(c, james, png())
    f = ok(c.post("/v1/workspaces/ws_1/files", json={"name": "shot.png", "renditions": [
        {"sha256": up["sha256"], "name": "shot.png"}]}, headers=james), 201)["file"]
    fid = f["id"]
    new_channel(c, james, "Shot", blocks=[{"files": {"files": [{"file": {"id": fid}}]}}])
    notes = "/v1/workspaces/ws_1/notes"
    n = ok(c.post(notes, json={"file": {"id": fid}, "text": "too dark here", "x": 0.4, "y": 0.6}, headers=scene),
           201)
    assert n["note"]["author"] == {"id": ok(c.get("/v1/me", headers=scene))["me"]["id"], "name": "scene"}
    assert n["note"]["version"] == {"id": f["latest"]["id"]}
    nid = n["note"]["id"]
    later = ok(c.post(notes, json={"file": {"id": fid}, "text": "at 2s", "timecode": "2s"}, headers=james),
               201)["note"]["id"]
    listed = lambda: [x["text"] for x in ok(c.get(notes, params={"file": fid}, headers=editor))["notes"]]
    assert listed() == ["at 2s", "too dark here"]
    # anyone resolves; only the writer changes the words; the writer or an owner deletes
    assert ok(c.patch(f"{notes}/{nid}", json={"resolved": True}, headers=james))["note"]["resolved"]
    assert c.patch(f"{notes}/{nid}", json={"text": "fine"}, headers=james).status_code == 403
    assert c.delete(f"{notes}/{later}", headers=scene).status_code == 403
    assert ok(c.delete(f"{notes}/{nid}", headers=james)) == {}
    assert listed() == ["at 2s"]


@pytest.mark.both_cores
def test_members_say_their_role_and_whether_theyre_here(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.get("/v1/me", headers=scene))
    new_channel(c, scene, "hi", "here")
    members = {m["handle"]: m for m in ok(c.get("/v1/workspaces/ws_1/members", headers=james))["members"]}
    assert members["james"]["role"] == "ROLE_OWNER" and members["scene"]["role"] == "ROLE_AGENT"
    assert members["scene"]["online"] and members["scene"]["lastSeenAt"]


def test_secrets_names_and_access_never_values(env):
    from messageboard.server import vault

    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
           for h in ("james", "scene", "editor")}
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    with db.transaction(conn):
        vault.store(conn, name="OPENAI_API_KEY", member_id=ids["james"], machine="studio", grant=[ids["scene"]],
                    hours=None, note="for transcripts", channel_id=general, text="key")
        vault.store(conn, name="HETZNER", member_id=ids["james"], machine="studio", grant=[], hours=None, note="",
                    channel_id=general, text="ssh")
    # a person sees every item; an agent only what it may use; nothing anywhere is a value
    secrets = "/v1/workspaces/ws_1/secrets"
    assert {x["name"] for x in ok(c.get(secrets, headers=james))["secrets"]} == {"OPENAI_API_KEY", "HETZNER"}
    assert [x["name"] for x in ok(c.get(secrets, headers=scene))["secrets"]] == ["OPENAI_API_KEY"]
    assert c.get(f"{secrets}/HETZNER", headers=scene).status_code == 404
    got = ok(c.get(f"{secrets}/OPENAI_API_KEY", headers=james))
    item = got["secret"]
    assert [handles(got)[m["id"]] for m in item["access"]] == ["james", "scene"]
    assert item["note"] == "for transcripts" and item["log"]
    # only whoever stored it (or an owner or admin), through an app, takes someone off or revokes
    off = {"accessRemove": [{"name": "scene"}]}
    assert c.patch(f"{secrets}/OPENAI_API_KEY", json=off, headers=scene).status_code == 403
    after = ok(c.patch(f"{secrets}/OPENAI_API_KEY", json=off, headers=james))
    assert [handles(after)[m["id"]] for m in after["secret"]["access"]] == ["james"]
    assert c.post(f"{secrets}/HETZNER:revoke", headers=editor).status_code == 404     # not its to see
    olive = make_token(env["data"], "olive", "member", "human")          # a person, not its owner nor an admin
    assert c.post(f"{secrets}/HETZNER:revoke", headers=olive).status_code == 403
    ok(c.post(f"{secrets}/HETZNER:revoke", headers=james))
    assert c.get(f"{secrets}/HETZNER", headers=james).status_code == 404
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert [a["action"] for a in audit[:2]] == ["secret.revoke", "secret.access_removed"]


@pytest.mark.both_cores
def test_machines_approved_by_their_fingerprint(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    machine_ref(env)   # core has heard of it (TYPES-19)
    public = sealing.public_key(sealing.new_key())
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": public})
    m = next(k for k in ok(c.get("/v1/workspaces/ws_1/machines", headers=james))["machines"]
             if k["name"] == "studio")
    assert m["state"] != "STATE_APPROVED" and m["fingerprint"]
    # only the key whose fingerprint the person compared
    approve = "/v1/workspaces/ws_1/machines/studio:approve"
    bad = c.post(approve, json={"fingerprint": "AAAA-BBBB"}, headers=james)
    assert bad.status_code == 400 and "don't approve" in bad.json()["error"]["message"]
    got = ok(c.post(approve, json={"fingerprint": m["fingerprint"]}, headers=james))["machine"]
    assert got["state"] == "STATE_APPROVED" and got["approvedBy"] == {"id": ok(c.get("/v1/me", headers=james))["me"]["id"], "name": "james"}
    # owners and admins, through an app: not an agent, a node, or another member
    olive = make_token(env["data"], "olive", "member", "human")
    for who in (env["scene"], mac, olive):
        r = c.post("/v1/workspaces/ws_1/machines/studio:reject", headers=who)
        assert r.status_code == 403, who
    assert ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"][0]["action"] == "machine.approve"


@pytest.mark.both_cores
def test_jobs_for_machines(env):
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene, mac, editor = env["client"], env["james"], env["scene"], env["mac"], env["editor"]
    jobs = "/v1/workspaces/ws_1/jobs"
    start = ok(c.get("/v1/workspaces/ws_1/events", headers=james))["next"]["id"]
    job = ok(c.post(jobs, json={"job": {"kind": "node_ping", "params": {"nodePing": {}},
                                        "machine": {"name": "studio"}}, "requestId": "j1"}, headers=scene), 201)["job"]
    assert job["id"].startswith("job_") and job["state"] == "STATE_QUEUED"
    assert job["requestedBy"] == {"id": ok(c.get("/v1/me", headers=scene))["me"]["id"], "name": "scene"}
    assert ok(c.post(jobs, json={"job": {"kind": "node_ping"}, "requestId": "j1"}, headers=scene),
              201)["job"]["id"] == job["id"]
    # unknown kinds, and core's own commands, can't be asked for
    for kind in ("rm_rf", "agent.wake", "secret_read"):
        assert c.post(jobs, json={"job": {"kind": kind}}, headers=james).status_code == 400, kind
    # the node takes it and reports: only a node reports progress, an app can only cancel
    jid = job["id"]
    rid = int(jid[4:])
    claimed = c.post("/api/requests/claim", json={"kinds": ["node_ping"], "machine": "studio"}, headers=mac).json()
    assert claimed["id"] == rid
    assert c.patch(f"/api/requests/{rid}", json={"status": "done"}, headers=james).status_code == 403
    c.patch(f"/api/requests/{rid}", json={"progress": 50, "message": "half way"}, headers=mac)
    assert ok(c.get(f"{jobs}/{jid}", headers=james))["job"]["message"] == "half way"
    # whoever asked, or a person, cancels; another agent can't
    assert c.post(f"{jobs}/{jid}:cancel", headers=editor).status_code == 403
    assert ok(c.post(f"{jobs}/{jid}:cancel", headers=james))["job"]["state"] == "STATE_CANCELLED"
    assert ok(c.get(jobs, params={"open": True}, headers=james)).get("jobs", []) == []
    # every change is an event; core's own commands never show
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO requests (kind, params, created_at, updated_at) VALUES ('agent.wake', '{\"prompt\": \"x\"}', 0, 0)")
    events = [e["jobUpdated"] for e in ok(c.get("/v1/workspaces/ws_1/events", params={"after": start},
                                                 headers=james)).get("events", []) if "jobUpdated" in e]
    assert len(events) == 4 and all(e["job"]["id"] == job["id"] for e in events)    # asked, taken, progress, cancelled
    assert events[-1]["job"]["state"] == "STATE_CANCELLED"
    assert all(j["kind"] != "agent.wake" for j in ok(c.get(jobs, headers=james))["jobs"])


def test_the_channel_screen_and_profiles(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    tid = new_channel(c, james, "Long", "post 0")["id"]
    ids = [new_post(c, scene, tid, f"post {i}")["id"] for i in range(1, 6)]
    posts = "/v1/workspaces/ws_1/posts"
    # newest first: a long channel opens on its latest posts, and pages back
    page = ok(c.get(posts, params={"channel": tid, "order": "newest", "limit": 2}, headers=james))
    assert [text_of(x) for x in page["posts"]] == ["post 5", "post 4"]
    back = ok(c.get(posts, params={"channel": tid, "order": "newest", "limit": 10, "after": page["page"]["next"]},
                    headers=james))
    assert [text_of(x) for x in back["posts"]] == ["post 3", "post 2", "post 1", "post 0"]
    assert "next" not in back.get("page", {})
    # one post by id, with its channel
    one = ok(c.get(f"{posts}/{ids[2]}", headers=james))
    assert text_of(one["post"]) == "post 3" and one["post"]["channel"]["id"] == tid
    assert [(x["id"], x["name"]) for x in one["linked"]["channels"]] == [(tid, "Long")]
    # who's in the channel now, kept current by events
    start = ok(c.get("/v1/workspaces/ws_1/events", headers=james))["next"]["id"]
    conn = db.connect(env["data"] / "board.db")
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    board.in_channel(conn, scene_id, int(tid[3:]), "reading")
    got = ok(c.get(f"/v1/workspaces/ws_1/channels/{tid}", headers=james))
    assert [(handles(got)[x["member"]["id"]], x["state"], x["doing"]) for x in got["present"]] == [
        ("scene", "STATE_ACTIVE", "reading")]
    ev = [e for e in ok(c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james)).get("events", [])
          if "channelPresent" in e]
    assert ev and ev[0]["channel"]["id"] == tid
    assert ev[0]["channelPresent"]["present"][0]["member"] == {"id": f"mem_{scene_id}", "name": "scene"}
    # the channel's newest post
    chans = ok(c.get("/v1/workspaces/ws_1/channels", headers=james))
    ch = next(x for x in chans["channels"] if x["id"] == tid)
    last = {x["id"]: x for x in chans["linked"]["posts"]}[ch["lastPost"]["id"]]
    assert last["preview"] == "post 5" and handles(chans)[last["author"]["id"]] == "scene"
    assert (ch["lastPost"]["id"], last["channel"]["id"]) == (ids[-1], tid)       # MB-611: it opens
    seen = ok(c.get("/v1/workspaces/ws_1/members/scene/profile", headers=james))
    assert seen["posts"][0]["channel"]["id"] == tid and seen["posts"][0]["id"] == ids[-1]
    assert tid in {x["id"] for x in seen["linked"]["channels"]}
    assert seen["profile"]["channels"][0]["channel"]["id"] == tid
    # your profile: description, name, picture
    me = ok(c.patch("/v1/me", json={"changes": {"description": "Runs the board", "name": "James B"}},
                    headers=james))["me"]
    assert me["description"] == "Runs the board" and me["name"] == "James B" and "avatarUrl" not in me
    pic = c.put("/v1/me/avatar", content=png(size=(600, 400)), headers=james).json()
    assert pic["avatar_url"].startswith("/media/")
    members = {m["handle"]: m for m in ok(c.get("/v1/workspaces/ws_1/members", headers=james))["members"]}
    assert members["james"]["avatarUrl"] and members["james"]["description"] == "Runs the board"
    listed = ok(c.get(posts, params={"channel": tid}, headers=scene))
    author = listed["posts"][0]["author"]["id"]
    assert [m["avatarUrl"] for m in listed["linked"]["members"] if m["id"] == author]   # with their picture
    assert ok(c.delete("/v1/me/avatar", headers=james)) == {}
    assert "avatarUrl" not in ok(c.get("/v1/me", headers=james))["me"]
    assert c.patch("/v1/me", json={"changes": {"description": "x"}}, headers=mac).status_code == 403   # not a node
    # the .proto's checks answer (MB-384): a description of 600, a name of 64, a handle (as shown, MB-948) of 64
    for change in ({"description": "x" * 601}, {"name": "x" * 65}, {"handle": "x" * 65}):
        r = c.patch("/v1/me", json={"changes": change}, headers=james)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == f"changes.{[*change][0]}", r.text
    # on the value as sent, as every .proto limit is (clients trim before they send): a space more is too long
    r = c.patch("/v1/me", json={"changes": {"description": "x" * 600 + " "}}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "changes.description", r.text
    me = ok(c.patch("/v1/me", json={"changes": {"description": "x" * 600, "name": "J" * 64}}, headers=james))["me"]
    assert me["description"] == "x" * 600 and me["name"] == "J" * 64


@pytest.mark.both_cores
def test_the_rest_of_what_the_apps_call(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    tid = new_channel(c, scene, "Ask", "hi")["id"]
    ok(c.post(f"/v1/workspaces/ws_1/channels/{tid}:join", json={}, headers=james))
    reply = new_post(c, scene, tid, "@james look")["id"]
    unread = lambda: channels_of(c, james)[tid].get("unread", 0)  # noqa: E731
    # a channel read, all of it; the inbox seen up to a post
    assert unread() == 1
    assert ok(c.patch(f"/v1/workspaces/ws_1/channels/{tid}/readState", json={}, headers=james)) == {}
    assert unread() == 0
    seen = ok(c.patch("/v1/workspaces/ws_1/inbox/readState", json={"through": {"id": reply}}, headers=james))
    assert seen["readState"]["through"] == {"id": reply} and seen["readState"].get("unread", 0) == 0
    # someone's profile, with their posts here
    prof = ok(c.get("/v1/workspaces/ws_1/members/scene/profile", headers=james))
    assert prof["member"]["handle"] == "scene" and prof["profile"]["posts"] == 2
    assert [text_of(x) for x in prof["posts"]] == ["@james look", "hi"]
    names_ = {x["id"]: x.get("name") for x in prof["linked"]["channels"]}
    assert names_[prof["posts"][0]["channel"]["id"]] == "Ask"
    assert c.get("/v1/workspaces/ws_1/members/nobody/profile", headers=james).status_code == 404
    # the "/" commands
    names = {cmd["name"] for cmd in ok(c.get("/v1/workspaces/ws_1/commands", headers=james))["commands"]}
    assert {"spawn", "despawn", "pin"} <= names
    # a file's posts, and deleting it (its uploader, or an owner)
    up = upload(c, scene, png())
    files = "/v1/workspaces/ws_1/files"
    fid = ok(c.post(files, json={"name": "s.png", "renditions": [{"sha256": up["sha256"], "name": "s.png"}]},
                    headers=scene), 201)["file"]["id"]
    new_post(c, scene, tid, blocks=[{"files": {"files": [{"file": {"id": fid}}]}}])
    on = ok(c.get(f"{files}/{fid}/posts", headers=james))["filePosts"]
    assert len(on) == 1 and (on[0]["channel"]["id"], on[0]["channel"]["name"]) == (tid, "Ask")
    assert c.delete(f"{files}/{fid}", headers=scene).status_code == 403    # an agent's token
    assert ok(c.delete(f"{files}/{fid}", headers=james)) == {}             # the owner
    assert c.get(f"{files}/{fid}", headers=james).status_code == 404
    # syncs, and the machine's folders to pick from
    syncs = "/v1/workspaces/ws_1/syncs"
    s = ok(c.post(syncs, json={"path": "renders/loft", "channel": {"id": tid}}, headers=james), 201)["sync"]
    assert s["path"] == "renders/loft" and s["channel"]["id"] == tid
    assert [x["path"] for x in ok(c.get(syncs, headers=james))["syncs"]] == ["renders/loft"]
    assert ok(c.delete(f"{syncs}/{s['id']}", headers=james)) == {}
    assert ok(c.get("/v1/workspaces/ws_1/folder", headers=james))["folder"].get("entries", []) == []
    # this phone, for pushes: whether core can send them (it has no APNs key here)
    pushed = ok(c.post("/v1/me/pushTokens", json={"pushToken": {"token": "a" * 64, "deviceName": "iPhone"}},
                       headers=james), 201)
    assert pushed["pushToken"]["deviceName"] == "iPhone" and not pushed.get("enabled")
    # a node's publishing, from its heartbeat
    c.post("/api/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio", "root": "/Volumes/work",
           "queue": {"waiting": 2, "published": 40, "active": [{"path": "a.mov", "stage": "upload", "progress": 0.5}]},
           "failures": [{"path": "b.mov", "error": "too big", "attempts": 3}]}})
    node = ok(c.get("/v1/workspaces/ws_1/nodes", headers=james))["nodes"][0]
    assert node["publishing"]["root"] == "/Volumes/work" and node["publishing"]["active"][0]["path"] == "a.mov"
    assert node["publishing"]["failures"][0]["error"] == "too big"
    # usage and telemetry, as /api draws them
    ok(c.get("/v1/workspaces/ws_1/usage", headers=james))
    assert "panels" in ok(c.get("/v1/workspaces/ws_1/telemetry", headers=james))["telemetry"]


@pytest.mark.both_cores
def test_pushes_go_to_the_app_id_each_phone_registered_with(env):
    """MB-119: the iPhone app moved from ai.aurelio.dailies to ai.pointman.ios, and both are installed
    for a while; each device's pushes go to the bundle id it registered with, if core knows it."""
    from messageboard.server.push import Notifier

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    push = lambda **token: c.post("/v1/me/pushTokens", json={"pushToken": token}, headers=james)
    assert push(token="a" * 64).status_code == 201
    assert push(token="b" * 64, topic="ai.pointman.ios").status_code == 201
    assert push(token="c" * 64, topic="not a bundle id").status_code == 422
    topics = dict(conn.execute("SELECT token, topic FROM push_devices").fetchall())
    assert topics == {"a" * 64: None, "b" * 64: "ai.pointman.ios"}
    n = Notifier(topic="ai.aurelio.dailies", topics=("ai.pointman.ios",))
    assert n.topic_for(None) == "ai.aurelio.dailies"
    assert n.topic_for("ai.pointman.ios") == "ai.pointman.ios"
    assert n.topic_for("com.someone.else") == "ai.aurelio.dailies"      # only ids core knows


@pytest.mark.both_cores
def test_pairing_a_new_device_from_an_app(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    made = ok(c.post("/v1/me/pairings", json={"pairing": {"name": "iPad"}}, headers=james), 201)["pairing"]
    code, link = made["code"], made["link"]
    assert link.startswith("pointman://pair?url=") and link.endswith(f"&code={code}") and "token" not in link
    # the new device trades it for its own app token, once
    paired = ok(c.post("/v1/me/apps", json={"pairingCode": code, "app": {"name": "James's iPad"}}), 201)
    assert paired["member"]["handle"] == "james" and paired["token"].startswith("mb_")
    ipad = {"Authorization": f"Bearer {paired['token']}"}
    me = ok(c.get("/v1/me", headers=ipad))["me"]
    assert me["handle"] == "james" and me["app"]["name"] == "James's iPad"
    assert "James's iPad" in {a["name"] for a in ok(c.get("/v1/me/apps", headers=james))["apps"]}
    again = c.post("/v1/me/apps", json={"pairingCode": code})
    assert again.status_code == 400 and again.json()["error"]["code"] == "invalid_request"
    assert c.post("/v1/me/apps", json={"pairingCode": "not-a-real-code"}).status_code == 400
    # audited; only a person's app asks; signing the iPad out stops it at once
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert any(a["action"] == "app.paired" for a in audit)
    assert c.post("/v1/me/pairings", json={}, headers=scene).status_code == 403
    ok(c.delete(f"/v1/me/apps/{me['app']['id']}", headers=james))
    assert c.get("/v1/me", headers=ipad).status_code == 401
    # expired codes don't work
    code2 = ok(c.post("/v1/me/pairings", json={}, headers=james), 201)["pairing"]["code"]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE pairings SET expires_at = 0")
    assert c.post("/v1/me/apps", json={"pairingCode": code2}).status_code == 400


@pytest.mark.both_cores
def test_my_progress_for_unlocking_looks(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    from messageboard.server import board
    now = db.now()
    for days_ago in (0, 1, 2, 5):            # a streak of three (today, yesterday, the day before), and an older day
        mid = board.post(conn, general, ids["james"], f"day -{days_ago}")
        conn.execute("UPDATE messages SET created_at = ? WHERE id = ?", (now - days_ago * 86400, mid))
    q = board.post(conn, general, ids["scene"], "Which look first?",
                   meta={"decision": {"options": ["Dawn", "Pulse"], "pick": 1, "asker": "scene",
                                      "for": [ids["james"]], "status": "open"}})
    decisions.answer(conn, q, ids["james"], 2, None)
    got = ok(c.get("/v1/me/progress", headers=james))["myProgress"]
    assert got["daysOnBoard"] == 4 and got["daysInARow"] == 3 and got["decisionsAnswered"] == 1
    assert got["posts"] == 5 and "inviteUrl" not in got and got.get("joined", 0) == 0


def test_the_last_fields_the_apps_show(env):
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    # a version's timeline, meta and source, and a file's path (published by the Mac)
    import hashlib
    data = png()
    sha = hashlib.sha256(data).hexdigest()
    c.put(f"/api/blobs/{sha}", content=data, headers=mac)
    pub = c.post("/api/publish", headers=mac, json={
        "project": {"slug": "loft", "name": "Loft"}, "asset": {"path": "loft/cut.png", "title": "cut", "kind": "image"},
        "files": [{"role": "image", "sha256": sha, "name": "cut.png", "mime": "image/png"}],
        "source": {"project": "Loft", "render": "v3"}, "meta": {"fps": 24, "timeline": {"markers": [{"t": 1.5}]}}}).json()
    file = f"file_{pub['asset_id']}"
    f = ok(c.get(f"/v1/workspaces/ws_1/files/{file}", headers=james))["file"]
    assert f["path"] == "loft/cut.png"
    v = f["latest"]
    assert v["timeline"] == {"markers": [{"t": 1.5}]} and v["meta"] == {"fps": 24} and v["source"]["render"] == "v3"
    # a note's post, sync time and info
    n = ok(c.post("/v1/workspaces/ws_1/notes", json={"file": {"id": file}, "text": "@scene too dark"},
                  headers=james), 201)["note"]
    assert n["post"]["id"].startswith("post_")
    c.post(f"/api/notes/{n['id'][5:]}/synced", json={"info": {"marker": "m1"}}, headers=mac)
    got = ok(c.get("/v1/workspaces/ws_1/notes", params={"file": file}, headers=james))["notes"][0]
    assert got["syncedAt"] and got["syncInfo"] == {"marker": "m1"}
    # a channel's sync says its id
    t = new_channel(c, james, "Renders", "here")
    s = ok(c.post("/v1/workspaces/ws_1/syncs", json={"path": "renders", "channel": {"id": t["id"]}}, headers=james),
           201)["sync"]
    got = ok(c.get(f"/v1/workspaces/ws_1/channels/{t['id']}", headers=james))["channel"]
    assert got["sync"]["id"] == s["id"]
    # an agent session's machine, folder and parent
    conn = db.connect(env["data"] / "board.db")
    conn.execute(f"""UPDATE members SET session_id = 's1', session_status = 'busy', cwd = '/Users/j/loft',
                    machine_id = {names.machine_number(conn, 'studio')}, parent_id = (SELECT id FROM members WHERE handle = 'james')
                    WHERE handle = 'editor'""")
    members = ok(c.get("/v1/workspaces/ws_1/members", headers=james))
    ed = next(m for m in members["members"] if m["handle"] == "editor")
    james_id = next(m["id"] for m in members["members"] if m["handle"] == "james")
    assert ed["session"] == {"machine": machine_ref(env), "folder": "/Users/j/loft", "open": True,
                             "parent": {"id": james_id, "name": "james"}, "agent": {"id": ed["id"], "name": "editor"}}
    # core's status and the workspace's counts
    st = ok(c.get("/v1/workspaces/ws_1/status", headers=james))["workspaceStatus"]
    counts = st["counts"]
    assert counts["files"] >= 1 and counts["openNotes"] == 1 and counts["bytesStored"] == str(len(data))
    assert st["storage"] == "STORAGE_LOCAL" and st["database"] in ("DATABASE_SQLITE", "DATABASE_POSTGRES")
    assert st["version"]


def test_signing_in_to_an_integration_on_v1(env, monkeypatch):
    machine_ref(env)   # core has heard of it (TYPES-19)
    from messageboard.server.v1 import extensions as routes

    monkeypatch.setattr(routes, "SIGN_IN_WAIT", 0)          # (no node makes the link here)
    c, james, scene = env["client"], env["james"], env["scene"]
    # an OAuth MCP server on studio (the packaged Spacesheep is a behaviour now, with no sign-in of its own)
    ok(c.post("/v1/workspaces/ws_1/mcp-servers", json={"name": "sheep", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://sheep.dev/mcp", "oauth": True,
        "scope": {"machines": [{"name": "studio"}]}}},
        headers=james), 201)
    start = {"extension": {"id": "sheep"}, "nodes": [{"name": "studio"}]}
    got = ok(c.post("/v1/workspaces/ws_1/signIns", json=start, headers=james), 201)["signIn"]
    assert got["state"] == "STATE_STARTING" and "url" not in got
    conn = db.connect(env["data"] / "board.db")
    job = conn.execute(f"SELECT kind, status, {names.machine_named('machine_id')} FROM requests WHERE id = ?",
                       (int(got["job"]["id"][4:]),)).fetchone()
    assert tuple(job) == ("oauth_start", "queued", "studio")       # for studio's node, which makes the link
    # a person signs in for themselves
    assert c.post("/v1/workspaces/ws_1/signIns", json=start, headers=scene).status_code == 403
    assert c.post("/v1/workspaces/ws_1/signIns", json={**start, "extension": {"id": "Not-An-Id"}},
                  headers=james).status_code == 422
    sheep = next(e for e in ok(c.get("/v1/workspaces/ws_1/extensions", headers=james))["extensions"]
                 if e["id"] == "sheep")
    assert sheep["signIn"] == {"per": "PER_PERSON"} and sheep["state"] == "STATE_NEEDS_SIGN_IN"


def test_browsing_a_machines_folders(env):
    import gzip
    import json as _json

    c, james = env["client"], env["james"]
    files = [{"path": "renders/loft/a.png", "size": 10, "mtime": 5, "kind": "image"},
             {"path": "renders/b.mov", "size": 20, "mtime": 9, "kind": "video"},
             {"path": "notes.txt", "size": 3, "mtime": 2, "kind": "other"}]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO file_index (member_id, updated_at, root, data) "
                 "VALUES ((SELECT id FROM members WHERE handle = 'mac'), ?, '~/Documents/youtube', ?)",
                 (db.now(), gzip.compress(_json.dumps({"files": files}).encode())))
    top = ok(c.get("/v1/workspaces/ws_1/folder", headers=james))["folder"]
    entries = {e["name"]: e for e in top["entries"]}
    assert entries["renders"]["dir"] and entries["renders"]["count"] == 2
    assert entries["notes.txt"].get("dir", False) is False and entries["notes.txt"]["kind"] == "other"
    inner = {e["name"]: e for e in ok(c.get("/v1/workspaces/ws_1/folder", params={"path": "renders"},
                                            headers=james))["folder"]["entries"]}
    assert inner["b.mov"].get("dir", False) is False and inner["b.mov"]["size"] == "20" and inner["loft"]["dir"]


@pytest.mark.both_cores
def test_unlocking_everything_for_testing(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    progress = lambda who: ok(c.get("/v1/me/progress", headers=who))["myProgress"]  # noqa: E731
    assert progress(james).get("unlockAll", False) is False
    # only an owner or admin, through an app, opens it for someone (themselves included); audited
    unlock = {"changes": {"unlockAll": True}}
    assert c.patch("/v1/workspaces/ws_1/members/james", json=unlock, headers=scene).status_code == 403
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.patch("/v1/workspaces/ws_1/members/olive", json=unlock, headers=olive).status_code == 403
    assert ok(c.patch("/v1/workspaces/ws_1/members/james", json=unlock, headers=james))["member"]["unlockAll"] is True
    assert progress(james)["unlockAll"] is True
    assert progress(olive).get("unlockAll", False) is False
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert audit[0]["action"] == "member.unlock_all"


def test_nodes_reach_core_through_v1(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    # the same routes as /api, under /v1/node: a heartbeat, a job claimed and finished, a publish
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.2.0"}},
                  headers=mac).status_code == 200
    job = ok(c.post("/v1/workspaces/ws_1/jobs", json={"job": {"kind": "node_ping"}}, headers=james), 201)["job"]
    claimed = c.post("/v1/node/requests/claim", json={"kinds": ["node_ping"], "machine": "studio"}, headers=mac).json()
    assert claimed["id"] == int(job["id"][4:])
    assert c.patch(f"/v1/node/requests/{claimed['id']}", json={"status": "done", "message": "pong"},
                   headers=mac).status_code == 200
    assert ok(c.get(f"/v1/workspaces/ws_1/jobs/{job['id']}", headers=james))["job"]["state"] == "STATE_DONE"
    assert c.get("/v1/node/requests", headers=mac).status_code == 200
    # still only nodes, and errors in /v1's shape
    r = c.post("/v1/node/requests/claim", json={"kinds": ["node_ping"]}, headers=james)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"
    # the node routes aren't in the apps' spec
    assert not any(p.startswith("/v1/node") for p in c.get("/v1/openapi.json").json()["paths"])



def test_numbers_in_a_body_are_finite_and_within_2_53(env):
    """iobugs' audit (thread 7376): json reads NaN, Infinity, 1e400 and whole numbers of any size. One kept in
    a job's params made every answer holding it a 500 (Starlette won't send NaN), and the apps can't decode
    one. Every /v1 body is checked once, before the route's own, and a 400 says where the number is."""
    c, james, mac = env["client"], env["james"], env["mac"]

    def raw(method, path, text, who=james):
        return c.request(method, path, content=text, headers={**who, "content-type": "application/json"})

    # (an extension's command's params are free-form, as a job's all were)
    for text, where in [('{"job": {"kind": "resolve_render", "params": {"extension": {"frames": [1, NaN]}}}}',
                         "job.params.extension.frames[1]: NaN isn't a finite number"),
                        ('{"job": {"kind": "resolve_render", "params": {"extension": {"w": 1e400}}}}',
                         "job.params.extension.w: Infinity isn't a finite number"),
                        ('{"job": {"kind": "resolve_render", "params": {"extension": {"seq": 1e20}}}}',
                         "job.params.extension.seq: 1e+20 is past ±2^53"),
                        ('{"job": {"kind": "resolve_render", "params": {"extension": {"id": 100000000000000000000}}}}',
                         "job.params.extension.id: 100000000000000000000 is past"),
                        ('{"job": {"kind": "resolve_render", "machine": NaN}}',
                         "job.machine: NaN isn't a finite number")]:   # a typed field too
        r = raw("POST", "/v1/workspaces/ws_1/jobs", text)
        assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", r.text
        assert r.json()["error"]["message"].startswith(where), r.text
    assert ok(c.get("/v1/workspaces/ws_1/jobs", headers=james)).get("jobs", []) == []     # none kept
    r = raw("POST", "/v1/workspaces/ws_1/jobs",
            '{"job": {"kind": "resolve_render", "params": {"extension": {"n": 9007199254740992, "f": 0.5}}}}')
    assert r.status_code == 201, r.text
    job = r.json()["job"]["id"]
    # a layout's windows: free-form, and checked the same
    r = raw("PATCH", "/v1/workspaces/ws_1/layout", '{"version": 0, "windows": [{"tabs": [], "w": 5e18}]}')
    assert r.status_code == 400 and r.json()["error"]["message"].startswith("windows[0].w: 5e+18 is past ±2^53"), r.text
    # a node's report: its progress is a finite percentage (as the node sends it and splits.py counts it)
    claimed = c.post("/v1/node/requests/claim", json={"kinds": ["resolve_render"], "machine": "studio"},
                     headers=mac).json()
    assert claimed["id"] == int(job[4:])
    r = raw("PATCH", f"/v1/node/requests/{claimed['id']}", '{"progress": NaN}', mac)
    assert r.status_code == 400 and r.json()["error"]["message"] == "progress: NaN isn't a finite number", r.text
    for bad in (-1, 100.5, 1e9):
        r = c.patch(f"/v1/node/requests/{claimed['id']}", json={"progress": bad}, headers=mac)
        assert r.status_code == 400 and r.json()["error"]["message"].endswith("isn't a percentage (0 to 100)"), r.text
    assert c.patch(f"/v1/node/requests/{claimed['id']}", json={"progress": 37.5}, headers=mac).status_code == 200
    assert ok(c.get(f"/v1/workspaces/ws_1/jobs/{job}", headers=james))["job"]["progress"] == 37.5
    assert c.patch(f"/api/requests/{claimed['id']}", json={"progress": 101}, headers=mac).status_code == 400   # /api too

def test_who_still_calls_api(env):
    from messageboard.server import api_usage

    c, james, mac = env["client"], env["james"], env["mac"]
    api_usage.flush(env["data"] / "board.db")
    c.get("/api/me", headers=james)
    c.get("/api/me", headers=james)
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.get("/v1/me", headers=james)                    # /v1 isn't counted
    api_usage.flush(env["data"] / "board.db")
    calls = {(x["method"], x["route"], x["caller"]): x for x in ok(c.get("/v1/workspaces/ws_1/apiCalls",
                                                                        headers=james)).get("apiCalls", [])}
    # (by this test's own token: on Postgres a flush left running by an earlier test can land here too)
    me = calls[("GET", "/api/me", "james")]
    assert me["count"] == 2 and me["kind"] == "TOKEN_KIND_APP"
    assert any(k[1] == "/api/agent/heartbeat" and v.get("kind") == "TOKEN_KIND_NODE" for k, v in calls.items())
    assert not any(k[1].startswith("/v1") for k in calls)
    assert c.get("/v1/workspaces/ws_1/apiCalls", headers=env["scene"]).status_code == 403


def test_projects_planned_and_actual_dates(env):
    """MB-79: `start` plans a Gantt bar's left end (target its right); `startedAt` and `closedAt` are
    what happened, from the moves: the first start that wasn't undone, or when it was made, if it was
    made already at work."""
    from datetime import datetime

    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    r = c.post(f"{base}/projects", json={"project": {"key": "DT", "work": {
        "title": "Dates", "start": {"year": 2026, "month": 10, "day": 5}}}}, headers=james)
    assert ok(r, 201)["project"]["work"]["start"] == {"year": 2026, "month": 10, "day": 5}
    t = ok(c.post(f"{base}/tasks", json={"project": {"name": "DT"}, "task": {"work": {
        "title": "Bars", "start": {"year": 2026, "month": 10, "day": 6},
        "target": {"year": 2026, "month": 10, "day": 9}}}}, headers=james), 201)["task"]
    bar = t["work"]
    assert (bar["start"], bar["target"], bar.get("startedAt"), bar.get("closedAt")) == (
        {"year": 2026, "month": 10, "day": 6}, {"year": 2026, "month": 10, "day": 9}, None, None)
    # (a date is a year, month and day: one written any other way is refused)
    assert c.patch(f"{base}/tasks/{t['ref']}", json={"changes": {"work": {"start": "6 Oct"}}},
                   headers=james).status_code == 400
    assert c.post(f"{base}/tasks", json={"project": {"name": "DT"}, "task": {"work": {
        "title": "x", "start": "2026-1-6"}}}, headers=james).status_code == 400
    get = lambda: ok(c.get(f"{base}/tasks/{t['ref']}", headers=james))["task"]["work"]  # noqa: E731
    move = lambda ref, to: ok(c.post(f"{base}/tasks/{ref}:transition", json={"to": to},  # noqa: E731
                                     headers=james))["move"]
    # a start that was undone doesn't count; the next one does, and closing it ends the bar
    first = move(t["ref"], "active")
    ok(c.post(f"{base}/moves/{first['id']}:undo", headers=james))
    assert "startedAt" not in get()
    again = move(t["ref"], "active")
    move(t["ref"], "review")
    move(t["ref"], "done")
    it = get()
    when = datetime.fromisoformat
    assert it["startedAt"] == again["at"] and when(it["closedAt"]) >= when(it["startedAt"])
    # made already at work: it started when it was made, and still did after it moves on
    w = ok(c.post(f"{base}/tasks", json={"project": {"name": "DT"}, "task": {"work": {"title": "Wip"}},
                                        "state": "active"}, headers=james), 201)["task"]
    assert w["work"]["startedAt"] == w["work"]["createdAt"]
    move(w["ref"], "todo")
    assert ok(c.get(f"{base}/tasks/{w['ref']}", headers=james))["task"]["work"]["startedAt"] == w["work"]["createdAt"]
    # made done (as a file loads finished work): when it was worked on isn't known
    d = ok(c.post(f"{base}/tasks", json={"project": {"name": "DT"}, "task": {"work": {"title": "Old"}},
                                        "state": "done"}, headers=james), 201)["task"]["work"]
    assert "startedAt" not in d and d["closedAt"]
    # cleared like any field
    r = c.patch(f"{base}/tasks/{t['ref']}", json={"updateMask": "work.start"}, headers=james)
    assert "start" not in ok(r)["task"]["work"]


def test_mb_talks_to_v1(env):
    """`pointman` with an admin token (members, tokens, machines, nodes) and with a node's token (post,
    sync): the calls the Rust `pointman` makes (node/src/cli/)."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from fastapi.testclient import TestClient

    c, mac, data = env["client"], env["mac"], env["data"]
    adm = TestClient(env["app"], headers=make_token(data, "james", "admin", "human"))
    r = adm.post("/v1/admin/members", json={"handle": "thumbs", "kind": "agent", "name": "Thumbs",
                                            "description": "thumbnails", "token_name": "thumbs-token"}).json()
    assert r["created"] and r["token"] and r["member"]["handle"] == "thumbs"
    assert "thumbs" in {m["handle"] for m in adm.get("/v1/admin/members").json()}
    assert adm.post("/v1/admin/tokens", json={"name": "ci", "role": "member", "member": "thumbs"}).json()["token"]
    assert "ci" in {t["name"] for t in adm.get("/v1/admin/tokens").json()}
    assert adm.delete("/v1/admin/tokens/ci").json()["revoked"] == 1
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.2"}}, headers=mac)
    assert [n["machine"] for n in ok(adm.get("/v1/workspaces/ws_1/nodes"))["nodes"]] == [machine_ref(env)]
    public = sealing.public_key(sealing.new_key())
    c.put("/api/agent/machine-key", json={"machine": "studio", "public_key": public}, headers=mac)
    fp = next(k for k in ok(adm.get("/v1/workspaces/ws_1/machines"))["machines"]
              if k["name"] == "studio")["fingerprint"]
    r = adm.post("/v1/workspaces/ws_1/machines/studio:approve", json={"fingerprint": fp})
    assert ok(r)["machine"]["state"] == "STATE_APPROVED"
    # the node's token, as mb post and mb sync use it, through /v1/node
    chans = c.get("/v1/node/channels", headers=mac).json()
    general = next(ch for ch in chans if ch.get("name") == "general")
    m = c.post(f"/v1/node/channels/{general['id']}/messages", json={"body": "from mb"}, headers=mac).json()
    assert c.get(f"/v1/node/messages/{m['id']}", headers=mac).json()["id"] == m["id"]
    s = c.post("/v1/node/syncs", json={"path": "renders", "channel_id": general["id"]}, headers=mac).json()
    assert s["channel_id"] == general["id"], s
    assert c.delete(f"/v1/node/syncs/{s['id']}", headers=mac).status_code == 200


def test_projects_items_moves_and_rank(env):
    """MB-14 (docs/dev/projects.md): items in a project get its refs; state changes only by a move,
    which is logged and undoable; one manual order; a revision keeps two edits from crossing."""
    from tests.test_typed_projects import member

    c, james, scene = env["client"], env["james"], env["scene"]
    base = "/v1/workspaces/ws_1"
    james_id, scene_id = member(env, "james"), member(env, "scene")
    mb = c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james)
    mb = ok(mb, 201)["project"]
    assert mb["key"] == "MB" and mb["work"]["state"]["name"] == "Planned" and mb["id"].startswith("project_")
    assert c.post(f"{base}/projects", json={"project": {"work": {"title": "No key"}}}, headers=james).status_code == 400
    epic = ok(c.post(f"{base}/epics", json={"project": {"name": "MB"}, "epic": {"work": {
        "title": "Projects", "owner": {"id": scene_id}}}}, headers=james), 201)["epic"]
    task = ok(c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {
        "epic": {"id": epic["id"], "name": epic["ref"]}, "priority": "PRIORITY_HIGH", "work": {
            "title": "Core model", "kind": "bug", "doers": [{"id": scene_id}], "needs": [{"id": epic["id"], "name": epic["ref"]}],
            "labels": ["core"]}}}, headers=scene), 201)["task"]
    assert (epic["ref"], task["ref"]) == ("MB-1", "MB-2")
    # each has a slug for its file, from its title and free in its project; a given one must be free
    assert (mb["work"]["slug"], epic["work"]["slug"], task["work"]["slug"]) == \
        ("message-board", "projects", "core-model")
    again = ok(c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Core model!"}}},
                      headers=james), 201)["task"]
    assert again["work"]["slug"] == "core-model-2"
    assert c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {
        "title": "x", "slug": "projects"}}}, headers=james).status_code == 400
    assert c.patch(f"{base}/tasks/{again['ref']}", json={"changes": {"work": {"slug": "core-model"}}},
                   headers=james).status_code == 400
    assert ok(c.delete(f"{base}/tasks/{again['ref']}", headers=james)) == {}
    # a project's lead and team; keys are 2-10 characters (as pm's parser has them); initiatives can be Planned
    it = ok(c.patch(f"{base}/projects/MB", json={"changes": {"lead": {"id": scene_id}, "team": "board"}},
                    headers=james))["project"]
    assert (it["lead"], it["team"], it["work"].get("owner")) == ({"id": scene_id, "name": "scene"}, "board", None)
    assert c.post(f"{base}/projects", json={"project": {"key": "X", "work": {"title": "X"}}},
                  headers=james).status_code == 400
    ini = c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "Ship"}}, "state": "Planned"},
                 headers=james)
    assert ok(ini, 201)["initiative"]["work"]["state"]["category"] == "CATEGORY_TODO"
    assert task["project"] == {"id": mb["id"], "name": "MB"} and task["epic"] == {"id": epic["id"], "name": epic["ref"]} and task["work"]["doers"] == [{"id": scene_id, "name": "scene"}]
    assert task["work"]["doneWhen"] == ["pr.merged"] and task["work"]["needs"] == [{"id": epic["id"], "name": epic["ref"]}]
    assert task["work"]["attention"] == ["ATTENTION_BLOCKED"] and not task["work"].get("ready")
    # a task can't go under nothing, an initiative isn't under a project (CreateInitiative has no project to
    # give), and a stranger isn't a doer
    r = c.post(f"{base}/tasks", json={"task": {"work": {"title": "x"}}}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "project", r.text
    assert c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "x"}}, "project": {"name": "MB"}},
                  headers=james).status_code == 400
    assert c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {
        "title": "x", "doers": [{"id": "mem_999999"}]}}}, headers=james).status_code == 400
    # another task, last in the order (a ref from a leading tool, ALA-1893, was kept here: CreateTask's ref is
    # output only, and no typed call gives one)
    spark = ok(c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Spark"}}},
                      headers=james), 201)["task"]
    assert ok(c.get(f"{base}/tasks/{spark['ref']}", headers=james))["task"]["id"] == spark["id"]

    # state changes only by a move (a state sent is passed over); a stale revision changes nothing
    r = c.patch(f"{base}/tasks/MB-2", json={"changes": {"work": {"state": {"name": "Done"}}}}, headers=james)
    assert ok(r)["task"]["work"]["revision"] == task["work"]["revision"]
    rev = task["work"]["revision"]
    r = c.patch(f"{base}/tasks/MB-2", json={"changes": {"work": {"title": "Core model and routes"}}, "revision": rev},
                headers=james)
    assert ok(r)["task"]["work"]["revision"] == rev + 1
    r = c.patch(f"{base}/tasks/MB-2", json={"changes": {"work": {"title": "again"}}, "revision": rev}, headers=james)
    assert r.status_code == 409 and r.json()["error"]["code"] == "conflict" and r.headers["ETag"] == str(rev + 1)
    r = c.patch(f"{base}/tasks/MB-2", json={"changes": {"priority": "whenever"}}, headers=james)
    assert r.status_code == 400 and "priority" in r.json()["error"]["message"]
    r = ok(c.patch(f"{base}/tasks/MB-2", json={"needsRemove": [{"id": epic["id"]}],
                                               "reviewersAdd": [{"name": "james"}], "updateMask": "work.held"},
                   headers=james))["task"]["work"]
    assert "needs" not in r and r["reviewers"] == [{"id": james_id, "name": "james"}] and r["ready"]

    mv = ok(c.post(f"{base}/tasks/MB-2:transition", json={"to": "active", "reason": "starting"}, headers=scene))["move"]
    assert (mv["fromState"]["category"], mv["toState"]["category"], mv["by"]) == \
        ("CATEGORY_BACKLOG", "CATEGORY_ACTIVE", {"id": scene_id, "name": "scene"})
    done = ok(c.post(f"{base}/tasks/MB-2:transition", json={"to": "done"}, headers=scene))["move"]
    it = ok(c.get(f"{base}/tasks/MB-2", headers=james))["task"]["work"]
    assert it["state"]["category"] == "CATEGORY_DONE" and it["outcome"] == "OUTCOME_COMPLETED" and it["closedAt"]
    assert c.post(f"{base}/tasks/MB-2:transition", json={"to": "Nowhere"}, headers=scene).status_code == 400
    # only the latest move undoes; undoing reopens it
    assert c.post(f"{base}/moves/{mv['id']}:undo", headers=james).status_code == 400
    back = ok(c.post(f"{base}/moves/{done['id']}:undo", headers=james))["move"]
    assert back["undoOf"] == {"id": done["id"]}
    it = ok(c.get(f"{base}/tasks/MB-2", headers=james))["task"]["work"]
    assert it["state"]["category"] == "CATEGORY_ACTIVE" and "outcome" not in it and "closedAt" not in it
    log = ok(c.get(f"{base}/moves", params={"task": "MB-2"}, headers=james))["moves"]   # (newest first)
    assert [m["id"] for m in log] == [back["id"], done["id"], mv["id"]] and log[1]["undoneAt"]
    assert [m["toState"]["category"] for m in log] == ["CATEGORY_ACTIVE", "CATEGORY_DONE", "CATEGORY_ACTIVE"]

    # one manual order, across the levels; a rank moves an item before or after another of its level (closed ones
    # listed too: MB-1 closed with its last open task)
    def order():
        items = [ok(c.get(f"{base}/projects/MB", headers=james))["project"]]
        items += ok(c.get(f"{base}/epics", params={"project": "MB", "closed": True}, headers=james))["epics"]
        items += ok(c.get(f"{base}/tasks", params={"project": "MB", "closed": True}, headers=james))["tasks"]
        return [i.get("ref", i.get("key")) for i in sorted(items, key=lambda i: i["rank"])]
    assert order() == ["MB", "MB-1", "MB-2", spark["ref"]]
    ok(c.post(f"{base}/tasks/{spark['ref']}:rank", json={"before": {"name": "MB-2"}}, headers=james))
    assert order() == ["MB", "MB-1", spark["ref"], "MB-2"]
    tasks = [t["ref"] for t in ok(c.get(f"{base}/tasks", params={"project": "MB"}, headers=james))["tasks"]]
    assert tasks == [spark["ref"], "MB-2"]
    page = ok(c.get(f"{base}/tasks", params={"limit": 1, "project": "MB"}, headers=james))
    rest = ok(c.get(f"{base}/tasks", params={"limit": 1, "project": "MB", "after": page["page"]["next"]},
                    headers=james))
    assert [i["ref"] for i in page["tasks"] + rest["tasks"]] == tasks and "next" not in rest.get("page", {})
    assert [i["ref"] for i in ok(c.get(f"{base}/tasks", params={"member": "@scene"}, headers=james))["tasks"]] == \
        ["MB-2"]
    assert [i["ref"] for i in ok(c.get(f"{base}/epics", params={"member": "@scene", "closed": True},
                                       headers=scene))["epics"]] == ["MB-1"]

    # sprints and milestones
    day = lambda text: dict(zip(("year", "month", "day"), map(int, text.split("-"))))  # noqa: E731
    s = c.post(f"{base}/sprints", json={"sprint": {"team": "board", "name": "S1", "start": day("2026-10-05"),
                                                   "finish": day("2026-10-18")}}, headers=james)
    s = ok(s, 201)["sprint"]
    # dates the apps can draw a burn-up for (iobugs, thread 7376): real days, within 10 years, in order
    # (a date that's no day on the calendar is its field's 422, as every typed date is)
    for start, finish, status in (("0001-01-01", "9999-12-31", 400), ("2026-10-18", "2026-10-05", 400),
                                  ("2026-02-30", "2026-03-04", 422)):
        bad = c.post(f"{base}/sprints", json={"sprint": {"team": "board", "name": "S2", "start": day(start),
                                                         "finish": day(finish)}}, headers=james)
        assert bad.status_code == status and "sprint" in bad.json()["error"]["message"], (start, finish, bad.text)
    m = c.post(f"{base}/milestones", json={"project": {"name": "MB"}, "milestone": {
        "slug": "v1", "title": "v1", "target": day("2026-11-01")}}, headers=james)
    m = ok(m, 201)["milestone"]
    assert m["project"] == {"id": mb["id"], "name": "MB"}
    # (filtered, on Postgres too: a parameter only compared with NULL has no type there)
    assert [x["name"] for x in ok(c.get(f"{base}/sprints", params={"team": "board"}, headers=james))["sprints"]] == \
        ["S1"]
    assert ok(c.get(f"{base}/sprints", params={"team": "other"}, headers=james)).get("sprints", []) == []
    assert [x["slug"] for x in ok(c.get(f"{base}/milestones", params={"project": "MB"}, headers=james))["milestones"]] \
        == ["v1"]
    assert [x["slug"] for x in ok(c.get(f"{base}/milestones", headers=james))["milestones"]] == ["v1"]
    it = ok(c.patch(f"{base}/tasks/MB-2", json={"changes": {"sprint": {"id": s["id"]}, "milestone": {"id": m["id"]}}},
                    headers=james))["task"]
    assert (it["sprint"], it["milestone"]) == ({"id": s["id"]}, {"id": m["id"]})
    assert [i["ref"] for i in ok(c.get(f"{base}/tasks", params={"milestone": m["id"]}, headers=james))[
        "tasks"]] == ["MB-2"]

    # deleting: people through an app, never something with items under it
    assert c.delete(f"{base}/epics/MB-1", headers=scene).status_code == 403
    assert c.delete(f"{base}/epics/MB-1", headers=james).status_code == 400
    assert ok(c.delete(f"{base}/tasks/{spark['ref']}", headers=james)) == {}
    assert c.get(f"{base}/tasks/{spark['ref']}", headers=james).status_code == 404


def test_projects_are_read_by_guests_and_nodes(env):
    from tests.test_typed_projects import project

    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    project(c, james)
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,))
    finally:
        conn.close()
    guest = app_token(env["data"], "scene", "x")
    assert c.get(f"{base}/projects/MB", headers=guest).status_code == 200
    task = {"project": {"name": "MB"}, "task": {"work": {"title": "x"}}}
    assert c.post(f"{base}/tasks", json=task, headers=guest).status_code == 403
    assert c.post(f"{base}/projects/MB:transition", json={"to": "active"}, headers=guest).status_code == 403
    # a node reads them as an agent does (MB-549), and changes none
    assert [p["key"] for p in ok(c.get(f"{base}/projects", headers=env["mac"]))["projects"]] == ["MB"]
    assert c.post(f"{base}/tasks", json=task, headers=env["mac"]).status_code == 403


def test_items_on_the_event_stream(env):
    from tests.test_typed_projects import project

    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    start = ok(c.get(f"{base}/events", headers=james))["next"]["id"]
    project(c, james)
    ok(c.patch(f"{base}/projects/MB", json={"changes": {"work": {"title": "MB"}}}, headers=james))
    mv = ok(c.post(f"{base}/projects/MB:transition", json={"to": "active"}, headers=james))["move"]
    events = ok(c.get(f"{base}/events", params={"after": start}, headers=james)).get("events", [])
    mine = [(k, e) for e in events for k in e if k.startswith("item")]
    # a move is one event (itemMoved, with the item and its move), not an itemUpdated as well
    assert [k for k, _ in mine] == ["itemCreated", "itemUpdated", "itemMoved"]
    assert mine[0][1]["itemCreated"]["project"]["key"] == "MB" and "channel" not in mine[0][1]
    moved = mine[-1][1]["itemMoved"]
    assert moved["move"]["id"] == mv["id"] and moved["project"]["work"]["state"]["category"] == "CATEGORY_ACTIVE"


def test_items_for_the_kanban_progress_working_and_channels(env):
    """What the apps' projects UI reads (thread 2065 [2151]): progress on epics, projects and
    initiatives; who's at work on an item now; each item's own channel."""
    from tests.test_typed_projects import member

    c, james, scene = env["client"], env["james"], env["scene"]
    base = "/v1/workspaces/ws_1"
    scene_id = member(env, "scene")
    ini = ok(c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "Engine first"}}}, headers=james),
             201)["initiative"]["id"]
    ok(c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"},
                                                    "initiative": {"id": ini}}}, headers=james), 201)
    top = ok(c.post(f"{base}/epics", json={"project": {"name": "MB"}, "epic": {"work": {"title": "Projects"}}},
                    headers=james), 201)["epic"]["id"]
    sub = ok(c.post(f"{base}/epics", json={"project": {"name": "MB"}, "epic": {"work": {"title": "Sub"},
                                                                               "parentEpic": {"id": top}}}, headers=james),
             201)["epic"]["id"]
    for title, epic in (("Core", top), ("Kanban", sub), ("Docs", None)):
        ok(c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {
            "work": {"title": title}, **({"epic": {"id": epic}} if epic else {})}}, headers=james), 201)
    ok(c.post(f"{base}/tasks/MB-3:transition", json={"to": "done"}, headers=james))
    get = lambda level, ref: ok(c.get(f"{base}/{level}s/{ref}", headers=james))[level]  # noqa: E731
    assert get("epic", "MB-1")["progress"] == {"backlog": 1, "done": 1}          # its tasks, the sub-epic's too
    assert get("epic", "MB-2")["progress"] == {"backlog": 1}
    assert get("project", "MB")["progress"] == {"backlog": 2, "done": 1}
    assert get("initiative", ini)["progress"] == {"todo": 1}           # its projects
    assert "progress" not in get("task", "MB-3")
    # never under itself
    r = c.patch(f"{base}/epics/MB-1", json={"changes": {"parentEpic": {"id": sub}}}, headers=james)
    assert r.status_code == 400 and "itself" in r.json()["error"]["message"]

    # who's at work: an agent's live run that changed the item, or a live run in its channel
    conn = db.connect(env["data"] / "board.db")
    try:
        sid = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        run = conn.execute("INSERT INTO agent_runs (member_id, status, started_at) VALUES (?, 'running', ?) RETURNING id",
                           (sid, time.time())).fetchone()[0]
    finally:
        conn.close()
    work = lambda ref: get("task", ref)["work"]  # noqa: E731
    assert "working" not in work("MB-4")
    ok(c.post(f"{base}/tasks/MB-4:transition", json={"to": "active"}, headers=scene))
    it = work("MB-4")
    assert it["working"] == [{"id": scene_id, "name": "scene"}] and "ATTENTION_WORKING" in it["attention"]
    assert "working" not in work("MB-5")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (time.time(), run))
    finally:
        conn.close()
    assert "working" not in work("MB-4") and "ATTENTION_WORKING" not in work("MB-4").get("attention", [])

    # its own channel: made once, named with its ref and title, linked to it (Channel.item), listed by its item
    own = ok(c.post(f"{base}/tasks/MB-4:discuss", headers=james))["task"]["work"]["channel"]
    assert ok(c.post(f"{base}/tasks/MB-4:discuss", headers=scene))["task"]["work"]["channel"] == own
    got = ok(c.get(f"{base}/channels/{own['id']}", headers=james))["channel"]
    task_id = get("task", "MB-4")["id"]
    assert got["name"] == "MB-4 · Kanban" and got["item"] == {"task": {"id": task_id, "name": "MB-4"}}
    assert work("MB-4")["channel"] == own and own["id"] in channels_of(c, james)          # its maker is in it
    assert [x["id"] for x in ok(c.get(f"{base}/channels", params={"item": "MB-4"},
                                      headers=scene))["channels"]] == [own["id"]]     # (in it or not)
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO agent_runs (member_id, channel_id, status, started_at) VALUES (?, ?, 'running', ?)",
                     (sid, int(own["id"][3:]), time.time()))
    finally:
        conn.close()
    assert work("MB-4")["working"] == [{"id": scene_id, "name": "scene"}]
    # another item's is its own channel
    other = ok(c.post(f"{base}/tasks/MB-5:discuss", headers=james))["task"]["work"]["channel"]
    assert other["id"] != own["id"] and ok(c.get(f"{base}/channels/{other['id']}",
                                                  headers=james))["channel"]["name"] == "MB-5 · Docs"


def test_a_name_alone_makes_a_channel(env):
    """James started #semantic-router with just a name (thread 1018 [2216]): a channel needs no first post."""
    c, james = env["client"], env["james"]
    t = new_channel(c, james, "kickoff")
    assert t["name"] == "kickoff" and not t.get("postCount") and "lastPost" not in t and t["joined"]
    assert posts_in(c, james, t["id"]) == []
    # a blank name still isn't a channel, and a post still needs something to say
    r = c.post("/v1/workspaces/ws_1/channels", json={"name": "  "}, headers=james)
    assert r.status_code in (400, 422) and r.json()["error"]["code"] == "invalid_request", r.text
    r = c.post("/v1/workspaces/ws_1/posts", json={"channel": {"id": t["id"]}, "blocks": [{"text": {"markdown": " "}}]},
               headers=james)
    assert r.status_code == 422 and "needs words" in r.json()["error"]["message"]


def test_a_person_stores_a_secret_from_an_app_sealed_on_the_device(env):
    """MB-62 (loupe, thread 2333): core makes the version and names the machines to seal it to; the app
    seals it and sends the sealed copies; the version goes live. Core never has the value, and only a
    person in an app does this."""
    machine_ref(env, "nixos")   # core has heard of it (TYPES-19)
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    r = c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app)
    assert r.status_code == 409 and "approve" in r.json()["error"]["message"]         # nowhere to seal it yet
    for machine, approved in (("studio", "age1studio"), ("nixos", "age1nixos"), ("new", None)):
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, ?, 'mac', 0, ?)", (names.machine_number(conn, machine), approved or "age1new", approved))
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={"access": [{"name": "scene"}]},
                     headers=app), 201)
    version = made["secretVersion"]
    assert version["secret"]["name"] == "GRAFANA_API_KEY" and version["id"].startswith("sec_")
    assert version["version"] == 1                                                    # the refusal made nothing
    assert made["sealTo"] == [{"machine": machine_ref(env, "nixos"), "key": "age1nixos"},
                              {"machine": machine_ref(env), "key": "age1studio"}]
    assert c.post("/v1/workspaces/ws_1/secrets/X/versions", json={}, headers=scene).status_code == 403
    seals = {"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED-studio"},
                       {"machine": {"name": "nixos"}, "sealed": "SEALED-nixos"}]}
    seal = f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{version['id']}:seal"
    assert c.post(seal, json=seals, headers=scene).status_code == 403
    sealed = ok(c.post(seal, json=seals, headers=app))
    handles = {m["id"]: m["handle"] for m in sealed["linked"]["members"]}
    assert [handles[m["id"]] for m in sealed["secret"]["access"]] == ["james", "scene"]
    assert dict(conn.execute("SELECT mc.name, x.sealed FROM secret_seals x JOIN machines mc ON mc.id = x.machine_id WHERE x.secret_id = ?", (
        int(version["id"][4:]),)).fetchall()) == {"studio": "SEALED-studio", "nixos": "SEALED-nixos"}
    assert c.post(seal, json=seals, headers=app).status_code == 409
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert any(a["action"] == "secret.store" and a["target"] == {"secret": version["secret"]} for a in audit)


def test_a_secret_added_in_a_channel_says_so_there(env):
    """James, thread 649 [2978]: `/secrets add` in a channel leaves a post there once it's sealed (its name,
    version and who may use it, never the value), from the person and no machine; without a channel, none."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james = env["client"], env["james"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    ch = new_channel(c, james, "Telemetry", "the Grafana key goes here")["id"]
    assert c.post("/v1/workspaces/ws_1/secrets/K/versions", json={"channel": {"id": "ch_999999"}},
                  headers=app).status_code == 404
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={
        "access": [{"name": "scene"}], "channel": {"id": ch}}, headers=app), 201)["secretVersion"]
    before = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))["posts"]
    assert len(before) == 1                                          # nothing until it's sealed
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']}:seal",
              json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED-studio"}]}, headers=app))
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))
    posts, handles = got["posts"], {m["id"]: m["handle"] for m in got["linked"]["members"]}
    said = posts[-1]
    assert len(posts) == 2 and handles[said["author"]["id"]] == "james" and not said.get("machine")
    assert "**GRAFANA_API_KEY** v1 is in the vault, for @james, @scene" in text_of(said)
    assert "SEALED" not in text_of(said)
    # one stored without a channel says nothing anywhere
    made = ok(c.post("/v1/workspaces/ws_1/secrets/QUIET_KEY/versions", json={}, headers=app), 201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/QUIET_KEY/versions/{made['id']}:seal",
              json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"}]}, headers=app))
    assert not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%QUIET_KEY%'").fetchone()


def test_an_agent_asks_for_a_secret_and_a_person_adds_it(env):
    """MB-67 (James [2332], loupe [2333]): ask_secret posts a request card, in the owner's Needs you;
    storing it from the app with `request` gives the agent access, marks the card stored and @mentions it."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    ch = new_channel(c, james, "Dashboards", "@scene build the Grafana board")["id"]
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="to read the dashboards", channel=ch)
    assert not err, text
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))
    ask, ids = got["posts"][-1], {m["handle"]: m["id"] for m in got["linked"]["members"]}
    [card] = [b["ask"] for b in ask["blocks"] if "ask" in b]
    assert card == {"state": "STATE_OPEN", "asker": {"id": ids["scene"], "name": "scene"},   # no answer: nobody stored it
                    "secret": {"name": "GRAFANA_API_KEY", "why": "to read the dashboards"}}
    assert "@james" in text_of(ask) and "GRAFANA_API_KEY" in text_of(ask)
    needs = lambda: ok(c.get("/v1/workspaces/ws_1/needsYou", headers=james)).get("items", [])  # noqa: E731
    # a card an agent is blocked on: Needs you's, as a decision, never Asked of you's (MB-849)
    assert ("KIND_DECISION", ask["id"]) in [(x["kind"], x["post"]["id"]) for x in needs()]
    # the name must match, and only an open request
    r = c.post("/v1/workspaces/ws_1/secrets/OTHER/versions", json={"request": {"id": ask["id"]}}, headers=app)
    assert r.status_code == 400 and "GRAFANA_API_KEY" in r.json()["error"]["message"]
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={"request": {"id": ask["id"]}},
                     headers=app), 201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']}:seal",
              json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}, headers=app))
    item = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
    assert {"id": ids["scene"], "name": "scene"} in item["secret"]["access"]
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))
    posts, handles = got["posts"], {m["id"]: m["handle"] for m in got["linked"]["members"]}
    [card] = [b["ask"] for p in posts if p["id"] == ask["id"] for b in p["blocks"] if "ask" in b]
    assert card["state"] == "STATE_ANSWERED" and card["answer"]["by"] == {"id": ids["james"], "name": "james"}    # stored, by james
    # the reply is under the card, in its thread, not in the channel itself (James, 649 [35011], MB-866)
    under = ok(c.get("/v1/workspaces/ws_1/posts", params={"in_thread": ask["id"]}, headers=james))["posts"]
    assert handles[under[-1]["author"]["id"]] == "james"
    assert text_of(under[-1]).startswith("@scene **GRAFANA_API_KEY**")
    assert under[-1]["id"] not in [p["id"] for p in posts]
    assert ask["id"] not in [x["post"]["id"] for x in needs()]
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="again", channel=ch)
    assert err and "already" in text


def test_an_agent_asks_to_use_a_secret_stored_already(env):
    """James stored GRAFANA_API_KEY from the app for shipwright, but only he could use it (thread 2318
    [2980]): ask_secret for a stored item is a decision for whoever stored it, and allowing it puts
    the agent on the item's access list (audited), with an answer that @mentions it."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from tests.test_board import call

    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app),
              201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']}:seal",
              json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}, headers=app))
    ch = new_channel(c, james, "OTel", "@scene send core's traces to Grafana")["id"]
    posts = lambda: ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))["posts"]  # noqa: E731

    def access() -> list[str]:
        got = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
        handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
        return [handles[m["id"]] for m in got["secret"]["access"]]

    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="to send core's traces to Grafana",
                     channel=ch)
    assert not err, text
    ask = posts()[-1]
    assert text_of(ask).startswith("@james may I use **GRAFANA_API_KEY**? to send core's traces to Grafana")
    [card] = [b["ask"] for b in ask["blocks"] if "ask" in b]
    assert card["choice"]["options"] == ["Let @scene use it", "Not now"] and "secret" not in card
    # not now: nothing changes; another agent can't allow it for itself
    ok(c.post(f"/v1/workspaces/ws_1/decisions/{ask['id']}:answer", json={"choice": 2}, headers=james))
    assert access() == ["james"]
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="please", channel=ch)
    assert not err, text
    again = posts()[-1]
    assert not call(c, editor, "create_post", channel=ch, blocks=["@scene Option 1"])[1]
    assert access() == ["james"]
    # James allows it: scene may use it, it's audited, and the answer @mentions scene
    r = ok(c.post(f"/v1/workspaces/ws_1/decisions/{again['id']}:answer", json={"choice": 1}, headers=james))
    assert text_of(r["reply"]).startswith("@scene Option 1: Let @scene use it")
    assert access() == ["james", "scene"]
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    given = [a["target"]["secret"] for a in audit if a["action"] == "secret.access_given"]    # an ObjectRef, both halves
    assert ("GRAFANA_API_KEY", True) in [(g["name"], g["id"].startswith("secret_")) for g in given], given
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="again", channel=ch)
    assert err and "already" in text


def test_asks_to_use_two_secrets_both_stay_open(env):
    """2318 [3175], [3176]: shipwright asked to use OTEL_EXPORTER_OTLP_ENDPOINT, then the token, and the
    second settled the first ("Asked again below"), so James couldn't allow the endpoint. An ask to use
    one secret is replaced only by asking for that secret again."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        made = ok(c.post(f"/v1/workspaces/ws_1/secrets/{name}/versions", json={}, headers=app), 201)["secretVersion"]
        ok(c.post(f"/v1/workspaces/ws_1/secrets/{name}/versions/{made['id']}:seal",
                  json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}, headers=app))
    ch = new_channel(c, james, "OTel", "@scene switch on telemetry")["id"]
    posts = lambda: ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))["posts"]  # noqa: E731
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        text, err = call(c, scene, "ask_secret", secret=name, why="to switch on telemetry", channel=ch)
        assert not err, text
    endpoint, token = [(p["id"], b["ask"]) for p in posts() for b in p["blocks"] if "choice" in b.get("ask", {})]
    assert endpoint[1]["state"] == "STATE_OPEN" and token[1]["state"] == "STATE_OPEN"
    for post, _ in (endpoint, token):
        ok(c.post(f"/v1/workspaces/ws_1/decisions/{post}:answer", json={"choice": 1}, headers=james))
    scene_id = ok(c.get("/v1/me", headers=scene))["me"]["id"]
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        assert {"id": scene_id, "name": "scene"} in ok(c.get(f"/v1/workspaces/ws_1/secrets/{name}", headers=james))["secret"]["access"]


def test_an_ask_for_a_server_or_a_rule_outlasts_a_later_question(env):
    """macaudit, thread 9175: an agent asked for an MCP server and a permission rule, then asked a plain question in
    the same thread (a channel now), and both asks showed "Asked again below", pointing at the question. An ask for one thing is
    replaced only by asking for that thing again, as asks to use a secret are."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Audit", "@scene share the audit")["id"]

    def states() -> list[str]:
        """Each ask's state in the channel, first first: what /v1's posts' decisions were."""
        posts = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))["posts"]
        return [b["ask"]["state"] for p in posts for b in p["blocks"] if "ask" in b]

    ok(c.post("/v1/workspaces/ws_1/mcp-servers", json={"name": "linear", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}, headers=james), 201)
    # scene on studio: its rule is a card for studio's settings file (MB-722)
    db.connect(env["data"] / "board.db").execute("WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    for tool, args in [("ask_mcp_server", {"server": "linear", "why": "filing the bugs"}),
                       ("create_permission", {"rule": "Bash(gh pr merge:*)", "why": "merging the PR"}),
                       ("create_post", {"blocks": ["@james which way?",
                                                   {"ask": {"choice": {"options": ["Left", "Right"], "pick": 1}}}]})]:
        text, err = call(c, scene, tool, channel=ch, **args)
        assert not err, text
    assert states() == ["STATE_OPEN", "STATE_OPEN", "STATE_OPEN"]
    # the server asked for again: only its first ask is replaced
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="still filing them", channel=ch)
    assert not err, text
    assert states() == ["STATE_SETTLED", "STATE_OPEN", "STATE_OPEN", "STATE_OPEN"]


def test_a_shared_identity_is_never_given_a_secret(env):
    """[2998]: a request sent with the board's fallback @claude token, which every unnamed session uses,
    nearly gave them all GRAFANA_API_KEY. A member other sessions post through can't ask for a secret,
    and one asked before it was shared isn't given it."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app),
              201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']}:seal",
              json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}, headers=app))
    ch = new_channel(c, james, "OTel", "@scene send core's traces to Grafana")["id"]
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="for traces", channel=ch)
    assert not err, text
    ask = ok(c.get("/v1/workspaces/ws_1/posts", params={"channel": ch}, headers=james))["posts"][-1]
    # then a session starts posting through scene's token: scene is shared now
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    conn.execute("INSERT INTO members (handle, name, kind, parent_id, session_id, created_at) "
                 "VALUES ('scene-ab', 'scene-ab', 'agent', ?, 'sess-ab', 0)", (scene_id,))
    ok(c.post(f"/v1/workspaces/ws_1/decisions/{ask['id']}:answer", json={"choice": 1}, headers=james))
    got = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
    handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    assert [handles[m["id"]] for m in got["secret"]["access"]] == ["james"]
    text, err = call(c, scene, "ask_secret", secret="OTHER_KEY", why="for traces", channel=ch)
    assert err and "other sessions share" in text


def test_the_apps_timings_are_kept_for_the_bench(env):
    """MB-245: the apps send what they timed (MB-199) and the workspace's owners and admins read it back."""
    c, james = env["client"], env["james"]
    phone = app_token(env["data"], "james", "iPhone")
    batch = {"device": "James's iPhone", "app": "TIMING_APP_IOS", "build": "1.4 (212)", "items": [
        {"name": "thread", "took": "0.072s", "origin": "cache", "detail": "50 posts", "at": "2026-10-06T14:00:00.250Z"},
        {"name": "launch", "took": "0.640400s", "detail": "inbox", "at": "2026-10-06T14:00:01Z"},
        {"name": "send", "took": "0.310s", "origin": "Not a word!", "detail": "", "at": "2026-10-06T14:00:02+00:00"},
        # dropped, not refused: an app sends a failed batch again, so one bad item mustn't block the rest
        {"name": "Thread!", "took": "0.005s", "detail": "", "at": "2026-10-06T14:00:03Z"},
        {"name": "inbox", "took": "-0.001s", "detail": "", "at": "2026-10-06T14:00:03Z"},
    ]}
    assert ok(c.post("/v1/workspaces/ws_1/timings:record", json=batch, headers=phone)) == {}
    got = ok(c.get("/v1/workspaces/ws_1/timings", headers=james))
    assert [(t["name"], t["took"], t.get("origin"), t.get("detail", "")) for t in got["timings"]] == [
        ("send", "0.310s", None, ""), ("launch", "0.640s", None, "inbox"), ("thread", "0.072s", "cache", "50 posts")]
    first = got["timings"][-1]
    assert first["device"] == "James's iPhone" and first["app"] == "TIMING_APP_IOS" and first["build"] == "1.4 (212)"
    assert [m["handle"] for m in got["linked"]["members"] if m["id"] == first["member"]["id"]] == ["james"]
    assert first["at"].startswith("2026-10-06T14:00:00") and first["id"].startswith("tim_")
    assert "page" not in got
    # one name, since a time, and a page at a time
    assert [t["name"] for t in ok(c.get("/v1/workspaces/ws_1/timings", params={"name": "thread"},
                                        headers=james))["timings"]] == ["thread"]
    assert [t["name"] for t in ok(c.get("/v1/workspaces/ws_1/timings", params={"since": "2026-10-06T14:00:01Z"},
                                        headers=james))["timings"]] == ["send", "launch"]
    page = ok(c.get("/v1/workspaces/ws_1/timings", params={"limit": 2}, headers=james))
    assert len(page["timings"]) == 2 and page["page"]["next"]
    rest = ok(c.get("/v1/workspaces/ws_1/timings", params={"limit": 2, "after": page["page"]["next"]}, headers=james))
    assert [t["name"] for t in rest["timings"]] == ["thread"] and "page" not in rest
    assert c.get("/v1/workspaces/ws_1/timings", params={"since": "soon"}, headers=james).status_code == 400
    # a batch is at most 200, and an app is an iPhone, iPad or Mac
    r = c.post("/v1/workspaces/ws_1/timings:record", json={**batch, "items": [batch["items"][0]] * 201}, headers=phone)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "items"
    assert c.post("/v1/workspaces/ws_1/timings:record", json={**batch, "app": "web"}, headers=phone).status_code == 400
    # a time that isn't one (or has no zone) isn't a Timestamp: the batch's JSON doesn't parse, so it's refused whole
    r = c.post("/v1/workspaces/ws_1/timings:record", json={**batch, "items": [{**batch["items"][0], "at": "yesterday"}]},
               headers=phone)
    assert r.status_code == 400 and "items[0].at" in r.json()["error"]["message"]


def test_the_apps_timings_are_a_persons_and_owners_read_them(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    batch = {"device": "Olive's Mac", "app": "TIMING_APP_MAC", "build": "1.4 (212)",
             "items": [{"name": "inbox", "took": "0.012s", "detail": "8 items", "at": "2026-10-06T14:00:00Z"}]}
    olive = make_token(env["data"], "olive", "member", "human")
    record = lambda who: c.post("/v1/workspaces/ws_1/timings:record", json=batch, headers=who)  # noqa: E731
    # any person's app in the workspace sends them; agents and nodes don't
    assert ok(record(olive)) == {}
    assert record(scene).status_code == 403
    assert record(mac).status_code == 403
    # owners and admins read them
    r = c.get("/v1/workspaces/ws_1/timings", headers=olive)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"
    assert c.get("/v1/workspaces/ws_1/timings", headers=scene).status_code == 403
    got = ok(c.get("/v1/workspaces/ws_1/timings", headers=james))
    handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    assert [handles[t["member"]["id"]] for t in got["timings"]] == ["olive"]
    # kept 30 days, pruned with the event log
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE app_timings SET received_at = received_at - 31 * 86400")
    db.prune_events(conn)
    assert conn.execute("SELECT count(*) FROM app_timings").fetchone()[0] == 0
    conn.close()


def test_core_answers_its_health_on_v1(env):
    """MB-160: the container's health check and deploys read /v1/health, so /api can go. No token."""
    r = env["client"].get("/v1/health")
    assert r.status_code == 200 and r.json()["ok"] is True and r.json()["version"]
