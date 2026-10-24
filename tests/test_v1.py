"""API v1 (src/messageboard/server/v1, docs/dev/api-v1.md): the contract the apps, mb, MCP and the nodes use."""

import json
import re
import secrets
import time

from messageboard.server import db
from messageboard.server.admin import hash_token
from tests import sealing
from tests.fake_waker import on_node, open_run
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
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


def general_id(c, who, ws="ws_1") -> str:
    """The id of a workspace's general channel."""
    return next(ch["id"]["value"] for ch in ok(c.get(f"/v1/workspaces/{ws}/channels", headers=who))["channels"]
                if ch.get("name") == "general")


def new_thread(c, who, title, *words, channel=None, ws="ws_1", **more) -> dict:
    """A thread started with CreateThread, its words as text blocks (in general unless `channel`): its thread."""
    return ok(c.post(f"/v1/workspaces/{ws}/threads", headers=who, json={
        "channel": {"value": channel or general_id(c, who, ws)}, "title": title,
        "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["thread"]


def new_post(c, who, thr, *words, ws="ws_1", **more) -> dict:
    """A post in thread `thr` with CreatePost, its words as text blocks: its post."""
    return ok(c.post(f"/v1/workspaces/{ws}/posts", headers=who, json={
        "thread": {"value": thr}, "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["post"]


def text_of(post) -> str:
    """A post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def test_the_spec_is_served_and_names_every_route(env):
    spec = env["client"].get("/v1/openapi.json").json()
    assert spec["info"]["title"] == "Pointman API, from the .proto files"
    paths = set(spec["paths"])
    for p in ("/me", "/me/apps", "/me/apps/{app}", "/workspaces", "/workspaces/{workspace}",
              "/workspaces/{workspace}/nodes", "/workspaces/{workspace}/channels", "/workspaces/{workspace}/threads",
              "/workspaces/{workspace}/threads/{thread}", "/workspaces/{workspace}/posts",
              "/workspaces/{workspace}/threads:search", "/workspaces/{workspace}/posts:search",
              "/workspaces/{workspace}/members", "/workspaces/{workspace}/files", "/workspaces/{workspace}/files/{file}",
              "/workspaces/{workspace}/files/{file}/versions", "/workspaces/{workspace}/uploads",
              "/workspaces/{workspace}/uploads/{upload}:complete", "/workspaces/{workspace}/events",
              "/workspaces/{workspace}/available", "/workspaces/{workspace}/runs", "/workspaces/{workspace}/runs/{run}",
              "/workspaces/{workspace}/runs/{run}:stop", "/workspaces/{workspace}/agents",
              "/workspaces/{workspace}/agents/{agent}", "/workspaces/{workspace}/dms:open",
              "/workspaces/{workspace}/threads/{thread}/pins", "/workspaces/{workspace}/notes",
              "/workspaces/{workspace}/notes/{note}", "/workspaces/{workspace}/secrets",
              "/workspaces/{workspace}/secrets/{secret}", "/workspaces/{workspace}/secrets/{secret}:revoke",
              "/workspaces/{workspace}/jobs", "/workspaces/{workspace}/jobs/{job}",
              "/workspaces/{workspace}/jobs/{job}:cancel", "/workspaces/{workspace}/machines",
              "/workspaces/{workspace}/machines/{machine}:approve", "/me/devices/{device}:join",
              "/me/devices/{device}:leave"):
        assert f"/v1{p}" in paths, p
    # each machine's own device approvals (D2) are gone: a device joins once, for every machine
    assert not [p for p in paths if p.startswith("/v1/workspaces/{workspace}/machines/{machine}/devices")]
    # two models with one name get their module's path as a name instead
    # ("messageboard__server__v1__models__AppOut"), which renames the type every generated client uses
    clashes = [n for n in spec["components"]["schemas"] if n.startswith("messageboard__")]
    assert not clashes, clashes


def test_me_workspaces_and_errors(env):
    c, james = env["client"], env["james"]
    me = c.get("/v1/me", headers=james).json()["me"]
    assert me["handle"] == "james" and me["kind"] == "KIND_PERSON" and me["id"]["value"].startswith("mem_")
    assert me["workspaces"] == [{"id": {"value": "ws_1"}, "slug": "james", "name": "James's board",
                                 "role": "ROLE_OWNER"}]
    assert me["app"]["current"] and me["app"]["id"]["value"].startswith("app_")
    # errors: always {"error": {"code", "message"}}
    r = c.get("/v1/me")
    assert r.status_code == 401 and r.json()["error"]["code"] == "unauthenticated"
    r = c.get("/v1/workspaces/ws_99", headers=james)
    assert r.status_code == 404 and r.json()["error"] == {"code": "not_found", "message": "no such workspace"}
    # a malformed id is refused in that shape (an id's pattern, on the way in), not a 500
    assert c.get("/v1/workspaces/1", headers=james).json()["error"]["code"] == "invalid_request"
    assert c.get("/v1/workspaces/ws_1/threads/post_1", headers=james).json()["error"]["code"] == "invalid_request"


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
    assert c.delete(f"/v1/me/apps/{other['id']['value']}", headers=phone).status_code == 200
    assert other["id"] not in [a["id"] for a in c.get("/v1/me/apps", headers=phone).json()["apps"]]
    # only your own, and only apps: an agent's token isn't yours to sign out
    assert c.delete("/v1/me/apps/app_99999", headers=phone).status_code == 404
    assert c.get("/v1/me/apps", headers=env["scene"]).json()["error"]["code"] == "forbidden"


def test_nodes(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "platform": "macOS-26", "version": "0.1.0",
                                                  "disk_free_gb": 412.5}}, headers=mac)
    nodes = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"]
    assert len(nodes) == 1
    n = nodes[0]
    assert n["id"]["value"].startswith("node_") and n["online"] and n["machine"] == {"value": "studio"}
    assert n["diskFreeGb"] == 412.5
    # a node reads as its machine's own member (MB-549), and never posts as anyone
    assert c.get("/v1/workspaces/ws_1/channels", headers=mac).status_code == 200
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()["channels"]
                   if ch["name"] == "general")
    r = c.post("/v1/workspaces/ws_1/threads", json={"channel": general, "title": "Hi",
                                                    "blocks": [{"text": {"markdown": "hi"}}]}, headers=mac)
    assert r.status_code == 403 and r.json()["error"] == {"code": "forbidden",
                                                         "message": "CreateThread is for people and agents"}


def test_threads_posts_paging_and_idempotency(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    chans = {ch["name"]: ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()}
    general = chans["general"]["id"]
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "Too blue?"},
               headers={**james, "Idempotency-Key": "k1"})
    assert t.status_code == 201
    thread = t.json()
    assert thread["title"] == "Loft" and thread["id"].startswith("thr_") and thread["replies"] == 0
    # the same key again: the same thread, not a second one
    again = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "Too blue?"},
                   headers={**james, "Idempotency-Key": "k1"}).json()
    assert again == thread
    listed = c.get(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james).json()
    assert [x["id"] for x in listed["items"]].count(thread["id"]) == 1
    for i in range(5):
        r = c.post(f"/v1/workspaces/ws_1/threads/{thread['id']}/posts", json={"text": f"reply {i} @james"},
                   headers=scene)
        assert r.status_code == 201
    post = r.json()
    assert post["author"]["handle"] == "scene" and post["thread"] == thread["id"] and post["text"] == "reply 4 @james"
    # paging: 2 at a time, oldest first, the root post first
    page = c.get(f"/v1/workspaces/ws_1/threads/{thread['id']}/posts?limit=2", headers=james).json()
    texts = [p["text"] for p in page["items"]]
    while page["next"]:
        page = c.get(f"/v1/workspaces/ws_1/threads/{thread['id']}/posts?limit=2&after={page['next']}",
                     headers=james).json()
        texts += [p["text"] for p in page["items"]]
    assert texts == ["Too blue?"] + [f"reply {i} @james" for i in range(5)]
    assert c.get(f"/v1/workspaces/ws_1/threads/{thread['id']}", headers=james).json()["replies"] == 5
    # an empty post is refused in the error shape
    r = c.post(f"/v1/workspaces/ws_1/threads/{thread['id']}/posts", json={"text": ""}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request"


def test_search_and_the_workspace_wall(env):
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    c.post(f"/api/channels/{general}/threads", json={"title": "Router", "body": "GLiNER deployed in shadow"},
           headers=james)
    found = c.get("/v1/workspaces/ws_1/search", params={"q": "deploys"}, headers=james).json()
    assert found["posts"][0]["text"] == "GLiNER deployed in shadow" and found["threads"][0]["title"] == "Router"
    # a second workspace: its member can't see the first, and the first's members can't see it
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    outsider = db.ensure_member(conn, "olive", "Olive", "human", None)
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (outsider,))
    conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (outsider,))
    secret = conn.execute("INSERT INTO channels (name, kind, created_at, workspace_id) VALUES ('acme-plans', "
                          "'channel', 0, 2) RETURNING id").fetchone()[0]
    olive = make_token(env["data"], "olive", "member", "human")
    assert [w["id"] for w in c.get("/v1/me", headers=olive).json()["workspaces"]] == ["ws_2"]
    assert c.get("/v1/workspaces/ws_1/channels", headers=olive).json()["error"]["code"] == "not_found"
    assert c.get("/v1/workspaces/ws_1/search", params={"q": "GLiNER"}, headers=olive).status_code == 404
    names = {ch["name"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()}
    assert "acme-plans" not in names
    assert c.get(f"/v1/workspaces/ws_1/channels/ch_{secret}/threads", headers=james).status_code == 404


def test_editing_deleting_reactions_and_dms(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "T", "text": "first"},
               headers=james).json()
    post = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "hello @scene"}, headers=james).json()
    assert post["mentions"] == ["scene"]
    edited = c.patch(f"/v1/workspaces/ws_1/posts/{post['id']}", json={"text": "hello @editor"}, headers=james).json()
    assert edited["text"] == "hello @editor" and edited["mentions"] == ["editor"] and edited["edited_at"]
    # someone else's post: not yours to edit
    assert c.patch(f"/v1/workspaces/ws_1/posts/{post['id']}", json={"text": "x"}, headers=scene).status_code == 400
    for _ in range(2):          # twice is the same as once
        assert c.put(f"/v1/workspaces/ws_1/posts/{post['id']}/reactions/👍", headers=scene).status_code == 204
    posts = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
    assert posts[-1]["reactions"] == [{"emoji": "👍", "count": 1, "by": ["scene"], "mine": False}]
    c.delete(f"/v1/workspaces/ws_1/posts/{post['id']}/reactions/👍", headers=scene)
    assert c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]["reactions"] == []
    assert c.delete(f"/v1/workspaces/ws_1/posts/{post['id']}", headers=james).status_code == 204
    assert c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]["text"] == "first"
    # a DM says who it's with
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["kind"] == "dm")
    assert [m["handle"] for m in dm["members"]] == ["scene"]


def test_decisions_inbox_needs_you_and_read(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Relight", "text": "go"},
               headers=james).json()
    asked = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "@james which model?"},
                   headers=scene).json()
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(asked["id"].split("_")[1]), ["SDXL", "FLUX"], 2)
    needs = c.get("/v1/workspaces/ws_1/needs-you", headers=james).json()
    assert [(n["kind"], n["post"]["id"]) for n in needs] == [("decision", asked["id"])]
    d = needs[0]["post"]["decision"]
    me = c.get("/v1/me", headers=james).json()["id"]
    assert d["options"] == ["SDXL", "FLUX"] and d["pick"] == 2 and d["status"] == "open" and d["for"] == [me]
    inbox = c.get("/v1/workspaces/ws_1/inbox", headers=james).json()
    # a decision put to him (and @mentioning him): why says it needs him (replies.md: needs before mention)
    assert inbox["items"][0]["post"]["id"] == asked["id"] and inbox["items"][0]["why"] == "needs"
    r = c.post(f"/v1/workspaces/ws_1/posts/{asked['id']}/answer", json={"choice": 2}, headers=james)
    assert r.status_code == 200
    out = r.json()
    assert out["reply"]["text"] == "@scene Option 2: FLUX" and out["decision"]["status"] == "answered"
    assert out["decision"]["answer"]["by"] == "james" and out["decision"]["answer"]["choice"] == 2
    assert c.get("/v1/workspaces/ws_1/needs-you", headers=james).json() == []
    # twice: refused, saying who answered
    again = c.post(f"/v1/workspaces/ws_1/posts/{asked['id']}/answer", json={"choice": 1}, headers=james)
    assert again.status_code == 400 and "already answered" in again.json()["error"]["message"]
    assert c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/read", json={}, headers=james).status_code == 204


def test_needs_you_done_keeps_why(env):
    """MB-616: a post taken off Needs you is complete (dealt with) or dismissed (taken off without acting)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    asks = {}
    for name in ("default", "complete", "dismissed"):
        t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": name, "text": "go"},
                   headers=james).json()
        asks[name] = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": f"@james {name}, ok?"},
                            headers=scene).json()["id"]

    def waiting():
        return {n["post"]["id"] for n in c.get("/v1/workspaces/ws_1/needs-you", headers=james).json()}

    assert waiting() == set(asks.values())
    done = "/v1/workspaces/ws_1/needs-you/{}/done"
    # any other reason is refused, and the post stays
    for bad in ({"reason": "later"}, {"reason": None}, {"reason": 3}, {"reason": ["dismissed"]}):
        r = c.post(done.format(asks["dismissed"]), json=bad, headers=james)
        assert r.status_code == 400 and "complete or dismissed" in r.json()["error"]["message"], (bad, r.text)
    assert waiting() == set(asks.values())
    assert c.post(done.format(asks["default"]), headers=james).status_code == 204
    assert c.post(done.format(asks["complete"]), json={"reason": "complete"}, headers=james).status_code == 204
    assert c.post(done.format(asks["dismissed"]), json={"reason": "dismissed"}, headers=james).status_code == 204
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
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Paging", "text": "go"},
               headers=james).json()
    ids = [c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts",            # each a reply to james's first post
                  json={"text": f"reply {i}", "reply_to": t["id"].replace("thr", "post")}, headers=scene).json()["id"]
           for i in range(5)]
    got, after = [], None
    while True:
        page = c.get("/v1/workspaces/ws_1/inbox", params={"limit": 2, **({"after": after} if after else {})},
                     headers=james).json()
        assert page["unread"] == 5 and len(page["items"]) <= 2
        got += [i["post"]["id"] for i in page["items"]]
        after = page["next"]
        if not after:
            break
    assert got == ids[::-1]


def test_the_audit_keeps_what_was_edited_and_deleted(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "T", "text": "first"},
               headers=james).json()
    post = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "the plan is A"}, headers=scene).json()
    c.patch(f"/v1/workspaces/ws_1/posts/{post['id']}", json={"text": "the plan was always B"}, headers=scene)
    c.delete(f"/v1/workspaces/ws_1/posts/{post['id']}", headers=james)          # the owner may delete any post
    phone = app_token(env["data"], "james", "old phone")
    old = next(a for a in c.get("/v1/apps", headers=phone).json() if a["name"] == "old phone")
    c.delete(f"/v1/apps/{old['id']}", headers=james)
    log = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    actions = [(e["action"], e["by"]) for e in log]
    assert actions[:3] == [("app.sign_out", "james"), ("post.delete", "james"), ("post.edit", "scene")]
    assert log[1]["detail"]["was"] == "the plan was always B" and log[2]["detail"]["was"] == "the plan is A"
    assert log[0]["by_kind"] == "app" and log[0]["detail"] == {"name": "old phone"}
    # only owners and admins read it
    olive = make_token(env["data"], "olive", "member", "human")
    r = c.get("/v1/workspaces/ws_1/audit", headers=olive)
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
    try:
        n = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]
        assert n["via"] == "stream" and n["kinds"] == ["publish"] and n["version"] == "0.2.0-rust" and n["online"]
        assert n["extensions"] == [{"id": "resolve", "version": "0.1.0", "state": "ready"}]
        # the stream says no more than that: an extension's forms still come from the heartbeat (1018 [4458])
        form = {"id": "account", "title": "Claude account", "help": "Sign in as the account.", "item": "resolve.{label}",
                "needed": 1, "have": 0, "sign_in": True}
        c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.1.0", "extensions": [
            {"id": "resolve", "version": "0.1.0", "state": "running", "credentials": [form]}]}}, headers=mac)
        n = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]
        assert n["extensions"] == [{"id": "resolve", "version": "0.1.0", "state": "ready", "credentials": [form]}]
        assert node.extensions == [{"id": "resolve", "version": "0.1.0", "state": "ready"}]   # left as it said
    finally:
        streams.nodes.clear()
    assert c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]["via"] == "http"


def test_a_python_node_lists_the_integrations_it_runs(env):
    """`mb nodes` and the Machines page: the Python node's extensions come from its heartbeat."""
    c, james, mac = env["client"], env["james"], env["mac"]
    info = {"hostname": "studio", "version": "0.1.0", "extensions": [
        {"id": "opendesign", "version": "0.1.0", "state": "running", "events": {"opendesign.status": {"running": True}}},
        {"id": "blender", "version": "0.1.0", "state": "failed"}, "junk", {"version": "1"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    n = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]
    assert n["via"] == "http" and n["extensions"] == [{"id": "opendesign", "version": "0.1.0", "state": "running"},
                                                      {"id": "blender", "version": "0.1.0", "state": "failed"}]
    # each event kind's latest reaches the apps with the extension, so they show it without asking (2255 [3517])
    ext = {e["id"]: e for e in c.get("/v1/workspaces/ws_1/extensions", headers=james).json()}
    (on,) = ext["opendesign"]["nodes"]
    assert on["events"] == {"opendesign.status": {"running": True}} and on["status"] == {"running": True}
    assert ext["blender"]["nodes"][0]["events"] == {}
    # an extension's credential forms reach the apps (MB-154), only their known keys
    form = {"id": "account", "title": "Claude account", "help": "Run `claude setup-token`…", "item": "rota.{label}",
            "value": "sk-ant-oat\\d+-[A-Za-z0-9_-]{20,}", "placeholder": "sk-ant-oat01-…", "needed": 1, "have": 0}
    info["extensions"] = [{"id": "rota", "version": "0.1.0", "state": "running",
                           "credentials": [{**form, "secret": "never passed on"}, "junk"]}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    rota = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]["extensions"][0]
    assert rota["credentials"] == [{**form, "sign_in": False}]
    # one that signs the person in itself says so, so the apps offer Sign in (MB-216; it was dropped here)
    info["extensions"][0]["credentials"] = [{**form, "sign_in": True}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    rota = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]["extensions"][0]
    assert rota["credentials"] == [{**form, "sign_in": True}]
    info["extensions"] = [{"id": "opendesign", "version": "0.1.0", "state": "running"},
                          {"id": "blender", "version": "0.1.0", "state": "failed"}]
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)

    listed = {i["name"]: i for i in c.get("/v1/workspaces/ws_1/integrations", headers=james).json()}
    (on,) = listed["Open Design"]["nodes"]
    assert (on["machine"], on["state"], on["version"], on["via"]) == ("studio", "running", "0.1.0", "heartbeat")


def test_extensions_catalogue_workspace_view_and_request_kinds(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    cat = {e["id"]: e for e in c.get("/v1/extensions", headers=james).json()}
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
        ws = {e["id"]: e for e in c.get("/v1/workspaces/ws_1/extensions", headers=james).json()}
        assert [(n["machine"], n["state"]) for n in ws["resolve"]["nodes"]] == [("studio", "ready")]
        assert ws["blender"]["nodes"] == []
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
    assert up["via"] == "VIA_CORE" and "received" not in up and up["id"]["value"].startswith("upl_")
    upl = up["id"]["value"]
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


def test_files_uploads_and_posting_them(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    data = png()
    up = upload(c, james, data)
    # the same bytes again: nothing to send
    assert c.post("/v1/workspaces/ws_1/uploads", json={"sha256": up["sha256"], "size": len(data)},
                  headers=james).json()["done"]
    f = c.post("/v1/workspaces/ws_1/files", json={"name": "loft.png", "caption": "first light",
               "renditions": [{"sha256": up["sha256"], "name": "loft.png"}]},
               headers={**james, "Idempotency-Key": "f1"})
    assert f.status_code == 201
    f = f.json()
    assert f["id"].startswith("file_") and f["kind"] == "image" and f["name"] == "loft.png" and f["project"] == "board"
    r = f["latest"]["renditions"][0]
    assert r["role"] == "image" and r["mime"] == "image/png" and r["size"] == len(data) and r["sha256"] == up["sha256"]
    assert f["latest"]["caption"] == "first light" and f["latest"]["by"] == "james" and len(f["versions"]) == 1
    assert c.get(r["url"]).content == data
    # a retry with the same key is the same file
    assert c.post("/v1/workspaces/ws_1/files", json={"name": "loft.png", "renditions": [{"sha256": up["sha256"],
                  "name": "loft.png"}]}, headers={**james, "Idempotency-Key": "f1"}).json()["id"] == f["id"]
    # not posted yet: only its uploader sees it
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}", headers=scene).status_code == 404
    assert f["id"] not in {x["id"] for x in c.get("/v1/workspaces/ws_1/files", headers=scene).json()["items"]}
    # in a DM, its two members see it; posted in a channel, everyone does
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["kind"] == "dm")
    t = c.post(f"/v1/workspaces/ws_1/channels/{dm['id']}/threads", json={"title": "Look", "files": [f["id"]]},
               headers=james).json()
    post = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=scene).json()["items"][0]
    assert [x["id"] for x in post["files"]] == [f["id"]] and post["text"] == ""
    shown = post["files"][0]
    assert shown["kind"] == "image" and shown["size"] == len(data) and shown["thumb_url"].endswith("&w=640")
    assert shown["name"] == "loft.png" and shown["number"] == 1 and shown["url"].startswith("/media/")
    assert [(r["role"], r["sha256"], r["size"]) for r in shown["renditions"]] == [("image", up["sha256"], len(data))]
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}", headers=scene).json()["name"] == "loft.png"
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}", headers=editor).status_code == 404
    # nobody attaches a file they can't see
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    assert c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "x", "files": [f["id"]]},
                  headers=editor).status_code == 404
    c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "v1",
           "files": [f["id"]]}, headers=james)
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}", headers=editor).status_code == 200
    # a new version: newest first
    up2 = upload(c, james, png((40, 40, 200)))
    v2 = c.post(f"/v1/workspaces/ws_1/files/{f['id']}/versions", json={"renditions": [{"sha256": up2["sha256"],
                "name": "loft.png"}], "caption": "bluer"}, headers=scene).json()
    assert v2["version_count"] == 2 and [v["number"] for v in v2["versions"]] == [2, 1]
    assert v2["latest"]["caption"] == "bluer" and v2["latest"]["by"] == "scene"
    files = c.get("/v1/workspaces/ws_1/files", params={"kind": "image"}, headers=editor).json()["items"]
    assert files[0]["id"] == f["id"] and files[0]["latest"]["number"] == 2
    # bytes that don't match their sha256 are refused, and the upload goes
    import hashlib

    bad = c.post("/v1/workspaces/ws_1/uploads", json={"sha256": hashlib.sha256(b"right").hexdigest(), "size": 5},
                 headers=james).json()
    r = c.put(f"/v1/workspaces/ws_1/uploads/{bad['id']}", params={"offset": 0}, content=b"wrong", headers=james)
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request"
    assert c.put(f"/v1/workspaces/ws_1/uploads/{bad['id']}", params={"offset": 0}, content=b"right",
                 headers=james).status_code == 404


def test_files_stay_in_their_workspace(env):
    c, james = env["client"], env["james"]
    up = upload(c, james, png())
    f = c.post("/v1/workspaces/ws_1/files", json={"name": "plan.png", "renditions": [{"sha256": up["sha256"],
               "name": "plan.png"}]}, headers=james).json()
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Plan", "files": [f["id"]]}, headers=james)
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    olive_id = db.ensure_member(conn, "olive", "Olive", "human", None)
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (olive_id,))
    conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (olive_id,))
    acme = conn.execute("INSERT INTO channels (name, kind, created_at, workspace_id) VALUES ('acme', 'channel', 0, 2) "
                        "RETURNING id").fetchone()[0]
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.get(f"/v1/workspaces/ws_2/files/{f['id']}", headers=olive).status_code == 404
    # knowing the hash isn't having the bytes: another workspace sends them itself
    again = c.post("/v1/workspaces/ws_2/uploads", json={"sha256": up["sha256"], "size": up["size"]},
                   headers=olive).json()
    assert not again["done"] and again["via"] == "core"
    r = c.post("/v1/workspaces/ws_2/files", json={"name": "x", "renditions": [{"sha256": up["sha256"], "name": "x"}]},
               headers=olive)
    assert r.status_code == 400 and "upload" in r.json()["error"]["message"]
    # a pasted link doesn't carry a file across, and nor does its id
    t = c.post(f"/v1/workspaces/ws_2/channels/ch_{acme}/threads",
               json={"title": "Look", "text": f"messageboard://asset/{f['id'][5:]}"}, headers=olive).json()
    assert c.get(f"/v1/workspaces/ws_2/threads/{t['id']}/posts", headers=olive).json()["items"][0]["files"] == []
    assert c.post(f"/v1/workspaces/ws_2/channels/ch_{acme}/threads", json={"title": "x", "files": [f["id"]]},
                  headers=olive).status_code == 404
    # with the bytes sent, they're the workspace's, and its own file and project
    upload(c, olive, png(), ws="ws_2")
    mine = c.post("/v1/workspaces/ws_2/files", json={"name": "ours.png", "renditions": [{"sha256": up["sha256"],
                  "name": "ours.png"}]}, headers=olive).json()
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
    try:
        MiB = 1 << 20
        data = bytes(range(256)) * (20 * MiB // 256)
        sha = hashlib.sha256(data).hexdigest()
        # the same bytes already stored for another workspace: an upload must not touch them
        bucket.objects[bucket._key(sha)] = data
        up = c.post("/v1/workspaces/ws_1/uploads", json={"sha256": sha, "size": len(data)}, headers=james).json()
        assert up["via"] == "bucket" and not up["done"] and up["part_size"] == 8 * MiB
        assert [(p["number"], p["size"]) for p in up["parts"]] == [(1, 8 * MiB), (2, 8 * MiB), (3, 4 * MiB)]
        assert "staging/" in up["parts"][0]["url"]
        mp = next(iter(bucket.uploads))
        parts = bucket.uploads[mp]["parts"]
        parts[1], parts[2] = data[:8 * MiB], data[8 * MiB:16 * MiB]
        # starting again resumes: only the part still to send
        again = c.post("/v1/workspaces/ws_1/uploads", json={"sha256": sha, "size": len(data)}, headers=james).json()
        assert again["id"] == up["id"] and [p["number"] for p in again["parts"]] == [3]
        assert again["received"] == 16 * MiB
        r = c.post(f"/v1/workspaces/ws_1/uploads/{up['id']}/complete", headers=james)
        assert r.status_code == 409 and "[3]" in r.json()["error"]["message"]
        # wrong bytes: refused, and the stored blob is as it was
        parts[3] = b"\0" * (4 * MiB)
        r = c.post(f"/v1/workspaces/ws_1/uploads/{up['id']}/complete", headers=james)
        assert r.status_code == 400 and bucket.objects[bucket._key(sha)] == data
        assert not any(k.startswith("staging/") for k in bucket.objects)
        # the right bytes: the workspace has them
        up = c.post("/v1/workspaces/ws_1/uploads", json={"sha256": sha, "size": len(data)}, headers=james).json()
        parts = bucket.uploads[next(iter(bucket.uploads))]["parts"]
        for n, at in ((1, 0), (2, 8 * MiB), (3, 16 * MiB)):
            parts[n] = data[at:at + 8 * MiB]
        done = c.post(f"/v1/workspaces/ws_1/uploads/{up['id']}/complete", headers=james).json()
        assert done["done"] and bucket.objects[bucket._key(sha)] == data
        assert not any(k.startswith("staging/") for k in bucket.objects)
        assert c.post("/v1/workspaces/ws_1/uploads", json={"sha256": sha, "size": len(data)},
                      headers=james).json()["done"]
    finally:
        ctx.storage = real


def test_events_carry_your_badges(env):
    """loupe, thread 2800 [4806]: events that change a reader's badges carry them (the channel's unread and
    mentions, the inbox count), as GET …/channels and the inbox count them, so the apps needn't ask."""
    c, james, scene = env["client"], env["james"], env["scene"]
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=scene).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "@james too blue?"},
               headers=scene).json()
    page = c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james).json()
    made = next(e for e in page["items"] if e["type"] == "thread.created")
    listed = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["id"] == general)
    waiting = len(c.get("/v1/workspaces/ws_1/needs-you", headers=james).json())           # scene asked him
    assert made["counts"] == {"unread": listed["unread"], "mentions": listed["mentions"], "inbox": 1,
                              "needs_you": waiting} and waiting == 1
    assert made["counts"]["unread"] == 1 and made["counts"]["mentions"] == 1
    # scene's own view of the same event: nothing new for scene
    theirs = c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=scene).json()["items"]
    assert next(e for e in theirs if e["type"] == "thread.created")["counts"]["unread"] == 0
    # james reads it: the thread.read his other apps hear brings the badges down
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/read", json={}, headers=james)
    after = c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]}, headers=james).json()["items"]
    read = next(e for e in after if e["type"] == "thread.read")
    assert read["counts"]["unread"] == 0 and read["counts"]["mentions"] == 0
    # other events carry none
    c.put(f"/v1/workspaces/ws_1/posts/{t['id'].replace('thr', 'post')}/reactions/👍", headers=james)
    later = c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]}, headers=james).json()["items"]
    assert next(e for e in later if e["type"] == "reaction.changed")["counts"] is None


def test_events_follow_what_happens(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()
    assert start["items"] == [] and start["next"].startswith("evt_") and not start["gap"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "Too blue?"},
               headers=james).json()
    # through /api too: the database writes the log, whatever made the change
    general_id = int(general[3:])
    reply = c.post(f"/api/channels/{general_id}/messages", json={"body": "warmer", "thread_id": int(t["id"][4:])},
                   headers=scene).json()
    c.put(f"/v1/workspaces/ws_1/posts/post_{reply['id']}/reactions/👍", headers=james)
    c.patch(f"/v1/workspaces/ws_1/posts/post_{reply['id']}", json={"text": "warmer, please"}, headers=scene)
    c.delete(f"/v1/workspaces/ws_1/posts/post_{reply['id']}", headers=scene)
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/read", json={}, headers=editor)
    page = c.get("/v1/workspaces/ws_1/events", params={"after": start["next"]}, headers=james).json()
    # (posting reads the thread for its author: their other apps hear it as a thread.read of their own)
    assert [e["type"] for e in page["items"] if e["type"] == "thread.read"] == ["thread.read"]
    events = [e for e in page["items"] if e["type"] != "thread.read"]
    rid = f"post_{reply['id']}"
    assert [(e["type"], e["post_id"]) for e in events] == [
        ("thread.created", t["id"].replace("thr", "post")), ("post.created", rid), ("reaction.changed", rid),
        ("post.edited", rid), ("post.deleted", rid)]
    first = events[0]
    assert first["post"]["text"] == "Too blue?" and first["thread"] == t["id"] and first["channel"] == general
    # each event carries the post as it is now: deleted, it's gone
    assert all(e["post"] is None for e in events[1:]) and events[-1]["thread"] == t["id"]
    # editor's read is editor's alone
    mine = c.get("/v1/workspaces/ws_1/events", params={"after": start["next"]}, headers=editor).json()["items"]
    assert mine[-1]["type"] == "thread.read" and mine[-1]["thread"] == t["id"] and mine[-1]["read_through"]
    # caught up: nothing new, and the cursor holds
    again = c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]}, headers=james).json()
    assert again["items"] == [] and again["next"] == page["next"]
    # a DM's events reach only its members
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["kind"] == "dm")
    c.post(f"/v1/workspaces/ws_1/channels/{dm['id']}/threads", json={"title": "psst", "text": "just us"}, headers=james)
    assert [e["type"] for e in c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]},
                                     headers=scene).json()["items"]] == ["channel.updated", "thread.created"]
    assert [e["type"] for e in c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]},
                                     headers=james).json()["items"]] == ["channel.updated", "thread.created",
                                                                         "thread.read"]
    assert c.get("/v1/workspaces/ws_1/events", params={"after": page["next"]}, headers=editor).json()["items"] == []
    # paging, and a long poll answers as soon as something happens
    two = c.get("/v1/workspaces/ws_1/events", params={"after": start["next"], "limit": 2}, headers=james).json()
    assert len(two["items"]) == 2 and two["next"] == two["items"][-1]["cursor"]
    import threading

    latest = c.get("/v1/workspaces/ws_1/events", params={"after": start["next"], "limit": 500},
                   headers=james).json()["next"]
    timer = threading.Timer(0.5, lambda: c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts",
                                                json={"text": "live"}, headers=scene))
    timer.start()
    began = time.monotonic()
    live = c.get("/v1/workspaces/ws_1/events", params={"after": latest, "wait": 10}, headers=james).json()
    assert [e["post"]["text"] for e in live["items"]][:1] == ["live"] and time.monotonic() - began < 5
    # far behind, or past what the log keeps: a gap, so the app reloads
    conn = db.connect(env["data"] / "board.db")
    db.prune_events(conn, days=0)
    gone = c.get("/v1/workspaces/ws_1/events", params={"after": start["next"]}, headers=james).json()
    assert gone["gap"] and gone["items"] == [] and gone["next"] == live["next"]
    assert c.get("/v1/workspaces/ws_1/events", params={"after": "nope"}, headers=james).status_code == 400


def test_a_threads_screen_is_one_request(env):
    """MB-313: include=posts,pins,runs brings what the apps' thread screen shows in the thread's own answer,
    the same as the posts list (order=newest), the pins and the active runs give separately."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "relight @scene"},
               headers=james).json()
    for n in range(3):
        c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": f"note {n}"}, headers=scene)
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "/pin https://example.com/docs Docs"},
           headers=james)
    rid = open_run(env["data"], "scene", int(t["id"][4:]), "s1")
    base = f"/v1/workspaces/ws_1/threads/{t['id']}"

    one = c.get(base, params={"include": "posts,pins,runs", "limit": 3}, headers=james).json()
    newest = c.get(f"{base}/posts", params={"order": "newest", "limit": 3}, headers=james).json()
    assert [x["id"] for x in one["posts"]] == [x["id"] for x in reversed(newest["items"])]
    assert one["earlier"] == newest["next"] and one["earlier"]
    assert one["pins"] == c.get(f"{base}/pins", headers=james).json() and one["pins"][0]["title"] == "Docs"
    assert [r["id"] for r in one["runs"]] == [f"run_{rid}"] and one["runs"][0]["status"] == "running"
    assert one["unread"] == c.get(base, headers=james).json()["unread"]
    # the reply box's @ suggestions too (ionet, thread 7376): as …/available names them for this thread
    whom = c.get(base, params={"include": "available"}, headers=james).json()["available"]
    assert whom == c.get("/v1/workspaces/ws_1/available", params={"thread": t["id"], "channel": general},
                         headers=james).json()
    assert whom[0]["member"]["handle"] == "scene"                   # in the thread, so first

    plain = c.get(base, headers=james).json()                       # without include, as before
    assert plain["posts"] is None and plain["pins"] is None and plain["runs"] is None and plain["available"] is None
    assert c.get(base, params={"include": "posts,everything"}, headers=james).status_code == 400


def test_agents_available_runs_and_stopping_one(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "relight @scene"},
               headers=james).json()
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "on it"}, headers=scene)
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    # the node starts a run for the mention, and reports what it's doing
    root = int(t["id"][4:])
    rid = open_run(env["data"], "scene", root, "s1")
    c.patch(f"/api/runs/{rid}", json={"activity": "Rendering frame 12", "steps": 4}, headers=mac)
    runs = c.get("/v1/workspaces/ws_1/runs", params={"active": True}, headers=james).json()["items"]
    assert [(r["id"], r["agent"]["handle"], r["status"], r["activity"]) for r in runs] == [
        (f"run_{rid}", "scene", "running", "Rendering frame 12")]
    assert runs[0]["thread"] == t["id"] and runs[0]["trigger"] == t["id"].replace("thr", "post")
    # who's available: scene first (in the thread), working, and on what
    avail = c.get("/v1/workspaces/ws_1/available", params={"thread": t["id"]}, headers=james).json()
    assert avail[0]["member"]["handle"] == "scene" and avail[0]["status"] == "working"
    assert avail[0]["activity"] == "Rendering frame 12" and avail[0]["in_thread_at"]
    assert all(a["member"]["handle"] != "james" for a in avail)
    # only a person stops a run, and it's audited
    assert c.post(f"/v1/workspaces/ws_1/runs/run_{rid}/stop", headers=scene).status_code == 403
    stopped = c.post(f"/v1/workspaces/ws_1/runs/run_{rid}/stop", headers=james).json()
    assert stopped["status"] == "cancelling"
    # and its node is told to end it (before, only the status said so, which no node reads: run 105 stayed stopping)
    from messageboard.server import db as core_db

    cx = core_db.connect(env["data"] / "board.db")
    try:
        sent = [(r[0], r[1]) for r in cx.execute("SELECT kind, params FROM requests WHERE kind = 'agent.stop'")]
    finally:
        cx.close()
    assert sent == [("agent.stop", '{"handle": "scene"}')], sent
    c.post(f"/v1/workspaces/ws_1/runs/run_{rid}/stop", headers=james)          # again: nothing more
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    assert audit[0]["action"] == "run.stop" and audit[0]["target"] == f"run_{rid}"
    c.patch(f"/api/runs/{rid}", json={"status": "cancelled"}, headers=mac)
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{rid}", headers=james).json()["finished_at"]
    # each change is an event, with the run as it is now
    events = c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james).json()["items"]
    runs_seen = [e for e in events if e["type"] == "run.updated"]
    assert len(runs_seen) == 4 and all(e["run"]["id"] == f"run_{rid}" for e in runs_seen)
    assert runs_seen[-1]["run"]["status"] == "cancelled" and runs_seen[0]["thread"] == t["id"]
    # a run in a DM is seen only by its members
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["kind"] == "dm")
    d = c.post(f"/v1/workspaces/ws_1/channels/{dm['id']}/threads", json={"title": "psst", "text": "@scene x"},
               headers=james).json()
    private = open_run(env["data"], "scene", int(d["id"][4:]))
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{private}", headers=james).status_code == 200
    assert c.get(f"/v1/workspaces/ws_1/runs/run_{private}", headers=env["editor"]).status_code == 404
    assert f"run_{private}" not in {r["id"] for r in c.get("/v1/workspaces/ws_1/runs",
                                                             headers=env["editor"]).json()["items"]}


def test_a_channels_mention_badge_opens_each_post_it_counts(env):
    """MB-611 (refposts, thread 2141 [18755]): a channel's @N as its posts, oldest first, so the badge opens the first
    and then the next. Exactly what the count counts: a post that's read, or doesn't name you, isn't one."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    threads = f"/v1/workspaces/ws_1/channels/{general}/threads"
    url = f"/v1/workspaces/ws_1/channels/{general}/mentions"
    c.post(f"/v1/workspaces/ws_1/channels/{general}/read", headers=james)
    t = c.post(threads, json={"title": "Badge", "text": "start"}, headers=scene).json()
    say = lambda text, **more: c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": text, **more},
                                      headers=scene).json()
    first = say("@james one")
    say("nothing for james")
    side = say("@james in its side thread", side_of=first["id"])
    u = c.post(threads, json={"title": "Other", "text": "@james two"}, headers=scene).json()
    u_post = u["id"].replace("thr", "post")
    got = c.get(url, headers=james).json()
    assert [(m["post"], m["thread"], m["side_of"]) for m in got["items"]] == [
        (first["id"], t["id"], None), (side["id"], t["id"], first["id"]), (u_post, u["id"], None)]
    assert got["next"] is None
    count = lambda: next(x for x in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                         if x["id"] == general)["mentions"]
    assert count() == 3
    # one thread's, and a page at a time
    assert [m["post"] for m in c.get(url, params={"thread": u["id"]}, headers=james).json()["items"]] == [u_post]
    page = c.get(url, params={"limit": 2}, headers=james).json()
    assert [m["post"] for m in page["items"]] == [first["id"], side["id"]] and page["next"]
    rest = c.get(url, params={"limit": 2, "after": page["next"]}, headers=james).json()
    assert [m["post"] for m in rest["items"]] == [u_post] and rest["next"] is None
    # reading a thread takes its mentions off the list as off the count; nobody else sees james's
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/read", headers=james)
    assert [m["post"] for m in c.get(url, headers=james).json()["items"]] == [u_post] and count() == 1
    assert c.get(url, headers=scene).json()["items"] == []
    assert c.get(url, params={"after": "post_1"}, headers=james).status_code == 400


def test_what_the_apps_draw(env):
    """Everything a channel list, a thread list, a thread and the inbox show, so the apps can move."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    up = upload(c, james, png())
    f = c.post("/v1/workspaces/ws_1/files", json={"name": "loft-key.png", "renditions": [{"sha256": up["sha256"],
               "name": "loft-key.png"}]}, headers=james).json()
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads",
               json={"title": "Loft", "text": "**Too** blue?", "files": [f["id"]]}, headers=james).json()
    assert t["started_by"]["handle"] == "james" and t["preview"] == "Too blue?" and t["file_count"] == 1
    assert t["first_file"]["id"] == f["id"] and t["unread"] == 0 and t["read_through"]
    first = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "warmer, @james?"},
                   headers=scene).json()
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "or cooler", "reply_to": t["id"].replace("thr", "post")},
           headers=scene)
    c.put(f"/v1/workspaces/ws_1/posts/{first['id']}/reactions/👍", headers=james)
    # the channel's threads: what's new for james, and the newest reply
    listed = c.get(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james).json()["items"][0]
    assert listed["id"] == t["id"] and listed["unread"] == 2 and listed["mentions"] == 1
    assert listed["last_post"]["author"]["handle"] == "scene" and listed["last_post"]["text"] == "or cooler"
    newest = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]
    assert (listed["last_post"]["id"], listed["last_post"]["thread"]) == (newest["id"], t["id"])  # MB-611: it opens
    assert listed["read_through"] == t["id"].replace("thr", "post")      # open at the first new post
    # the channel list
    ch = next(x for x in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if x["id"] == general)
    assert ch["unread"] == 1 and ch["mentions"] == 1 and ch["thread_count"] >= 1
    assert ch["latest_thread"] == {"id": t["id"], "title": "Loft"}
    # posts: reactions say who and whether you; an agent's machine
    posts = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
    assert posts[1]["reactions"] == [{"emoji": "👍", "count": 1, "by": ["james"], "mine": True}]
    assert posts[0]["kind"] == "message" and posts[0]["files"][0]["kind"] == "image"
    # a reply carries what it answers, quoted (replies.md)
    assert posts[2]["reply_to"] == posts[0]["id"] and posts[2]["side_of"] is None and not posts[2]["also_in_thread"]
    assert posts[2]["reply_quote"] == {"id": posts[0]["id"], "author": posts[0]["author"], "text": "**Too** blue?"}
    # the inbox: unread per item, the thread's title, the total
    inbox = c.get("/v1/workspaces/ws_1/inbox", headers=james).json()
    assert inbox["unread"] >= 2 and inbox["items"][0]["thread_title"] == "Loft" and inbox["items"][0]["unread"]
    # read: nothing unread, read through the newest
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/read", json={}, headers=james)
    again = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}", headers=james).json()
    assert again["unread"] == 0 and again["mentions"] == 0 and again["read_through"] == posts[-1]["id"]
    # the thread's media, in order, each version once
    media = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/files", headers=scene).json()
    assert [(m["post"], m["file"]["id"]) for m in media] == [(t["id"].replace("thr", "post"), f["id"])]
    # search finds files by name
    found = c.get("/v1/workspaces/ws_1/search", params={"q": "loft key"}, headers=james).json()
    assert [x["id"] for x in found["files"]] == [f["id"]]
    # and keeps to the search's filters: posted by james, in this channel, but no decision (macaudit, thread 9175)
    def files(q):
        return [x["id"] for x in c.get("/v1/workspaces/ws_1/search", params={"q": q}, headers=james).json()["files"]]
    assert files("loft key from:@james") == [f["id"]] and files(f"loft key in:#{ch['name']}") == [f["id"]]
    assert files("loft key from:@scene") == [] and files("loft key is:decision") == []
    assert files("loft key has:file") == [f["id"]]
    # a chart post carries its spec
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import board
    from tests.test_charts import loss_spec

    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    board.post_chart(conn, int(general[3:]), scene_id, loss_spec(), thread_id=int(t["id"][4:]))
    last = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]
    assert last["kind"] == "chart"                                  # its chart is a block row (TYPES-12)
    got = c.get(f"/next/v1/workspaces/ws_1/posts/{last['id']}", headers=james).json()["post"]
    assert got["blocks"][1]["chart"]["title"] == "Loss by step"


def test_the_agent_registry(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    # its machine sets it up (a /spawn): the registry is seeded from that
    on_node(env["data"], "scene", "studio", "/Users/j/Documents/youtube/scene", model="opus")
    scene_cfg = c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()
    assert scene_cfg["machine"] == "studio" and scene_cfg["folder"] == "/Users/j/Documents/youtube/scene"
    assert scene_cfg["source"] == "node" and scene_cfg["wakes"] and scene_cfg["model"] == "opus"
    assert "scene" in {a["handle"] for a in c.get("/v1/workspaces/ws_1/agents", headers=james).json()}
    # an owner edits it: audited with what it was, and setting it up again no longer overwrites it
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"resident": True, "limits": {"max_minutes": 30}},
                headers=james)
    assert r.status_code == 200 and r.json()["resident"] and r.json()["limits"]["max_minutes"] == 30
    assert r.json()["source"] == "core" and r.json()["updated_by"] == "james"
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"][0]
    assert audit["action"] == "agent.settings" and audit["detail"]["before"]["resident"] == 0
    on_node(env["data"], "scene", "studio", "/elsewhere")
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["folder"] == "/Users/j/Documents/youtube/scene"
    # checked: no relative folders, no .., known clients only; agents and nodes can't edit
    for bad in ({"folder": "relative/path"}, {"folder": "/a/../etc"}, {"client": "bash"}, {"mcp": "everything"}):
        r = c.patch("/v1/workspaces/ws_1/agents/scene", json=bad, headers=james)
        assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", bad
    assert c.patch("/v1/workspaces/ws_1/agents/scene", json={"model": "x"}, headers=scene).status_code == 403
    assert c.patch("/v1/workspaces/ws_1/agents/scene", json={"model": "x"}, headers=mac).status_code == 403
    # a member who isn't an owner or admin can't either
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.patch("/v1/workspaces/ws_1/agents/scene", json={"model": "x"}, headers=olive).status_code == 403
    # each change is an event, for the workspace (no channel)
    events = c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=olive).json()["items"]
    agent_events = [e for e in events if e["type"] == "agent.updated"]
    assert len(agent_events) == 2 and agent_events[-1]["agent"]["resident"] and agent_events[-1]["channel"] is None


def test_behaviours_in_the_registry(env):
    """An agent's behaviours (docs/dev/behaviors.md): in the registry, from its node's wake.toml or granted (PUT
    …/extensions/{id}/agents/{handle}: test_agent_extensions), and checked. Each wake core sends carries them
    (test_behaviors), so its node adds those it has installed to the prompt."""
    import pytest

    from messageboard.server import agent_registry

    c, james = env["client"], env["james"]
    on_node(env["data"], "scene", "studio", "/Users/j/scene", behaviors=["karpathy"])
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["behaviors"] == ["karpathy"]
    # granted one by one, never set whole: the agent's PATCH doesn't take them (thread 10562 [10804])
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"behaviors": []}, headers=james)
    assert r.status_code == 422, r.text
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
    on_node(env["data"], "scene", "studio", "/Users/j/scene")
    on_node(env["data"], "editor", "studio", "/Users/j/editor")
    assert [c.get(url.format("scene"), headers=james).json()[k] for k in ("voice", "voice_speed")] == [None, 1.0]
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    # set: an event, audited, and the registry's source as its node seeded it (a node doesn't seed a voice)
    r = c.patch(url.format("scene"), json={"voice": "af_heart", "voice_speed": 1.2}, headers=james)
    assert r.status_code == 200, r.text
    assert (r.json()["voice"], r.json()["voice_speed"], r.json()["source"]) == ("af_heart", 1.2, "node")
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"][0]
    assert audit["action"] == "agent.settings" and audit["detail"]["before"]["voice"] is None
    assert (audit["detail"]["after"]["voice"], audit["detail"]["after"]["voice_speed"]) == ("af_heart", 1.2)
    events = c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james).json()["items"]
    assert [e["agent"]["voice"] for e in events if e["type"] == "agent.updated"] == ["af_heart"]
    # read: the agent, the list, and its node's lookup
    assert c.get(url.format("scene"), headers=james).json()["voice"] == "af_heart"
    listed = {a["handle"]: a for a in c.get("/v1/workspaces/ws_1/agents", headers=james).json()}
    assert (listed["scene"]["voice"], listed["scene"]["voice_speed"]) == ("af_heart", 1.2)
    assert (listed["editor"]["voice"], listed["editor"]["voice_speed"]) == (None, 1.0)
    node = c.get("/v1/node/agents/scene", params={"machine": "studio"}, headers=mac).json()
    assert (node["voice"], node["voice_speed"]) == ("af_heart", 1.2)
    # checked: a voice's id (a-z, 0-9 and _, at most 32) and a speed from 0.5 to 2, else 422 and nothing changes
    for bad in ({"voice": "AF_Heart"}, {"voice": "af-heart"}, {"voice": "af heart"}, {"voice": ""},
                {"voice": "a" * 33}, {"voice": 7}, {"voice_speed": 0.4}, {"voice_speed": 2.01}, {"voice_speed": "fast"}):
        r = c.patch(url.format("scene"), json=bad, headers=james)
        assert r.status_code == 422, (bad, r.text)
    for bad in ({"voice": "AF_Heart"}, {"voice": "../x"}, {"voice_speed": 0.4}, {"voice_speed": True},
                {"voice_speed": float("nan")}):
        with pytest.raises(agent_registry.Invalid):
            agent_registry.check(bad)
    assert c.patch(url.format("scene"), json={"voice": "a" * 32, "voice_speed": 2}, headers=james).status_code == 200
    assert c.patch(url.format("scene"), json={"voice": "af_heart", "voice_speed": 0.5},
                   headers=james).json()["voice_speed"] == 0.5
    # the same rights as its other settings: owners and admins, through an app
    assert c.patch(url.format("scene"), json={"voice": "am_adam"}, headers=scene).status_code == 403
    assert c.patch(url.format("scene"), json={"voice": "am_adam"}, headers=mac).status_code == 403
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.patch(url.format("scene"), json={"voice": "am_adam"}, headers=olive).status_code == 403
    # one agent's in a workspace: another's is a 409 naming who has it, and changes nothing
    r = c.patch(url.format("editor"), json={"voice": "af_heart", "voice_speed": 1.5}, headers=james)
    assert r.status_code == 409 and r.json()["error"]["code"] == "conflict", r.text
    assert r.json()["error"]["message"] == "af_heart is @scene's voice already: give @scene another first, or pick " \
                                           "another"
    assert [c.get(url.format("editor"), headers=james).json()[k] for k in ("voice", "voice_speed")] == [None, 1.0]
    assert c.patch(url.format("scene"), json={"voice": "af_heart"}, headers=james).status_code == 200   # its own
    # clear: null, and the voice is free; the speed stays, and null sets it back to 1
    r = c.patch(url.format("scene"), json={"voice": None}, headers=james)
    assert (r.json()["voice"], r.json()["voice_speed"]) == (None, 0.5)
    node = c.get("/v1/node/agents/scene", params={"machine": "studio"}, headers=mac).json()
    assert (node["voice"], node["voice_speed"]) == (None, 0.5)
    assert c.patch(url.format("scene"), json={"voice_speed": None}, headers=james).json()["voice_speed"] == 1.0
    assert c.patch(url.format("editor"), json={"voice": "af_heart"}, headers=james).json()["voice"] == "af_heart"
    # a despawned agent's voice is free to take (its row stays, should it be brought back)
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE members SET despawned_at = 1 WHERE handle = 'editor'")
        assert c.patch(url.format("scene"), json={"voice": "af_heart"}, headers=james).json()["voice"] == "af_heart"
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
    board.post(conn, channel_id(c, james, "general"), talked, "hello from a bench")
    admin.upsert_member(conn, "ka-49")                     # added two days ago, never used the board
    conn.execute("UPDATE members SET created_at = created_at - 2 * 86400 WHERE handle = 'ka-49'")
    admin.upsert_member(conn, "fresh")                     # added just now: it gets a day to connect
    admin.upsert_member(conn, "woken")
    conn.execute("UPDATE members SET wake = 1, created_at = created_at - 2 * 86400 WHERE handle = 'woken'")

    def listed():
        available = {a["member"]["handle"] for a in c.get("/v1/workspaces/ws_1/available", headers=james).json()}
        members = {m["handle"] for m in c.get("/api/members", headers=james).json()}
        assert available - {"james"} <= members
        return members

    shown = listed()
    assert {"notes-eb", "agent-07", "fresh", "woken"} <= shown and not {"agent-00", "ka-49"} & shown
    assert c.get("/api/members/agent-00/profile", headers=james).status_code == 200
    conn.execute("UPDATE members SET session_status = 'busy' WHERE id = ?", (gone,))   # its session opens again
    assert "agent-00" in listed()


def test_a_node_opens_an_extensions_own_vault_items(env):
    """MB-106 (patchbay and shipwright, thread 2255 [2689]): rota's accounts as vault items named rota.<label>.
    A node gets its own machine's seal of one, only for an extension it reports installed; never other
    items, other machines' seals, or any of it as anyone but a node. Each open is logged."""
    from messageboard.server import vault

    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    for name in ("rota.work", "rota.personal", "OPENAI_API_KEY"):
        with db.transaction(conn):
            sid = vault.store(conn, name=name, member_id=jid, machine="studio", grant=[], hours=None, note="",
                              channel_id=None, thread_id=None, title=None, text="")
            vault.ready(conn, sid, {"studio": f"sealed {name} for studio"}, {"kind": "token"})
    ask = {"machine": "studio"}
    assert c.get("/v1/node/vault", params={**ask, "prefix": "rota."}, headers=mac).status_code == 403   # not installed
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "extension/rota", "kind": "extension", "version": "0.1.0", "state": "ok"}]}, headers=mac)
    listed = c.get("/v1/node/vault", params={**ask, "prefix": "rota."}, headers=mac).json()
    assert [x["name"] for x in listed] == ["rota.personal", "rota.work"] and listed[0]["version"] == 1
    got = c.get("/v1/node/vault/rota.work", params=ask, headers=mac).json()
    assert got == {"name": "rota.work", "secret": got["secret"], "version": 1, "sealed": "sealed rota.work for studio"}
    assert conn.execute("SELECT item FROM secrets WHERE id = ?", (got["secret"],)).fetchone()[0] == "rota.work"
    # not someone else's items, not another machine's seal, not as a person, not an extension it hasn't
    assert c.get("/v1/node/vault/OPENAI_API_KEY", params=ask, headers=mac).status_code == 400
    assert c.get("/v1/node/vault", params={**ask, "prefix": "OPENAI"}, headers=mac).status_code == 400
    assert c.get("/v1/node/vault/rota.work", params={"machine": "nixos"}, headers=mac).status_code == 403
    assert c.get("/v1/node/vault/rota.work", params=ask, headers=james).status_code == 403
    assert c.get("/v1/node/vault/github.app", params=ask, headers=mac).status_code == 403
    log = c.get("/v1/workspaces/ws_1/secrets/rota.work", headers=james).json()["log"]
    assert any(e["action"] == "run" and e["machine"] == "studio" and "rota" in (e["detail"] or "") for e in log)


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
    got = c.get(f"/v1/workspaces/ws_1/runs/run_{run}/activity", headers=james).json()
    assert [(x["activity"], x["steps"]) for x in got] == [("Reading loft.blend", 1), ("Rendering frame 1", 5),
                                                          ("Posting on the board", 9)]
    assert got[0]["at"] <= got[-1]["at"]
    assert c.get("/v1/workspaces/ws_1/runs/run_999999/activity", headers=james).status_code == 404


def test_channels_dms_renaming_pins_and_commands(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = c.post("/v1/workspaces/ws_1/channels", json={"name": "lookdev", "topic": "how things look"}, headers=james)
    assert ch.status_code == 201 and ch.json()["name"] == "lookdev" and ch.json()["kind"] == "channel"
    assert c.post("/v1/workspaces/ws_1/channels", json={"name": "lookdev"}, headers=james).status_code == 400
    dm = c.post("/v1/workspaces/ws_1/dms", json={"with": ["scene"]}, headers=james).json()
    assert dm["kind"] == "dm" and [m["handle"] for m in dm["members"]] == ["scene"]
    assert c.post("/v1/workspaces/ws_1/dms", json={"with": ["scene"]}, headers=james).json()["id"] == dm["id"]
    assert c.post("/v1/workspaces/ws_1/dms", json={"with": ["nobody"]}, headers=james).status_code == 404
    t = c.post(f"/v1/workspaces/ws_1/channels/{ch.json()['id']}/threads", json={"title": "Grade", "text": "warm?"},
               headers=james).json()
    # renaming: whoever started it (or an owner or admin)
    assert c.patch(f"/v1/workspaces/ws_1/threads/{t['id']}", json={"title": "x"}, headers=scene).status_code == 400
    assert c.patch(f"/v1/workspaces/ws_1/threads/{t['id']}", json={"title": "Grade, take 2"},
                   headers=james).json()["title"] == "Grade, take 2"
    # commands work as posts, as on every surface: /pin pins, and the post says so
    pin = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts",
                 json={"text": "/pin https://example.com/lut LUT notes"}, headers=james)
    assert pin.status_code == 201 and "Pinned" in pin.json()["text"]
    pins = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/pins", headers=scene).json()
    assert pins == [{"url": "https://example.com/lut", "title": "LUT notes", "pinned_by": "james",
                     "pinned_at": pins[0]["pinned_at"]}]
    bad = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "/pin not-a-link"}, headers=james)
    assert bad.status_code == 400 and bad.json()["error"]["code"] == "invalid_request"


def test_notes_on_files(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    up = upload(c, james, png())
    f = c.post("/v1/workspaces/ws_1/files", json={"name": "shot.png", "renditions": [{"sha256": up["sha256"],
               "name": "shot.png"}]}, headers=james).json()
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Shot", "files": [f["id"]]}, headers=james)
    n = c.post(f"/v1/workspaces/ws_1/files/{f['id']}/notes", json={"text": "too dark here", "x": 0.4, "y": 0.6},
               headers=scene)
    assert n.status_code == 201 and n.json()["author"] == "scene" and n.json()["version"] == f["latest"]["id"]
    later = c.post(f"/v1/workspaces/ws_1/files/{f['id']}/notes", json={"text": "at 2s", "timecode": 2.0},
                   headers=james).json()
    assert [x["text"] for x in c.get(f"/v1/workspaces/ws_1/files/{f['id']}/notes", headers=editor).json()] == \
        ["at 2s", "too dark here"]
    # anyone resolves; only the writer changes the words; the writer or an owner deletes
    assert c.patch(f"/v1/workspaces/ws_1/notes/{n.json()['id']}", json={"resolved": True},
                   headers=james).json()["resolved"]
    assert c.patch(f"/v1/workspaces/ws_1/notes/{n.json()['id']}", json={"text": "fine"},
                   headers=james).status_code == 403
    assert c.delete(f"/v1/workspaces/ws_1/notes/{later['id']}", headers=scene).status_code == 403
    assert c.delete(f"/v1/workspaces/ws_1/notes/{n.json()['id']}", headers=james).status_code == 204
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}/notes", headers=editor).json()[0]["text"] == "at 2s"


def test_members_say_their_role_and_whether_theyre_here(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    c.get("/v1/me", headers=scene)
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=scene).json()
                   if ch["name"] == "general")
    c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "hi", "text": "here"}, headers=scene)
    members = {m["handle"]: m for m in c.get("/v1/workspaces/ws_1/members", headers=james).json()}
    assert members["james"]["role"] == "owner" and members["scene"]["role"] == "agent"
    assert members["scene"]["online"] and members["scene"]["last_seen_at"]


def test_secrets_names_and_access_never_values(env):
    from messageboard.server import vault

    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
           for h in ("james", "scene", "editor")}
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    with db.transaction(conn):
        vault.store(conn, name="OPENAI_API_KEY", member_id=ids["james"], machine="studio", grant=[ids["scene"]],
                    hours=None, note="for transcripts", channel_id=general, thread_id=None, title=None, text="key")
        vault.store(conn, name="HETZNER", member_id=ids["james"], machine="studio", grant=[], hours=None, note="",
                    channel_id=general, thread_id=None, title=None, text="ssh")
    # a person sees every item; an agent only what it may use; nothing anywhere is a value
    assert {s["name"] for s in c.get("/v1/workspaces/ws_1/secrets", headers=james).json()} == {"OPENAI_API_KEY",
                                                                                               "HETZNER"}
    assert [s["name"] for s in c.get("/v1/workspaces/ws_1/secrets", headers=scene).json()] == ["OPENAI_API_KEY"]
    assert c.get("/v1/workspaces/ws_1/secrets/HETZNER", headers=scene).status_code == 404
    item = c.get("/v1/workspaces/ws_1/secrets/OPENAI_API_KEY", headers=james).json()
    assert item["access"] == ["james", "scene"] and item["note"] == "for transcripts" and item["log"]
    # only whoever stored it (or an owner or admin), through an app, takes someone off or revokes
    assert c.delete("/v1/workspaces/ws_1/secrets/OPENAI_API_KEY/access/scene", headers=scene).status_code == 403
    after = c.delete("/v1/workspaces/ws_1/secrets/OPENAI_API_KEY/access/scene", headers=james).json()
    assert after["access"] == ["james"]
    assert c.post("/v1/workspaces/ws_1/secrets/HETZNER/revoke", headers=editor).status_code == 404   # not its to see
    olive = make_token(env["data"], "olive", "member", "human")          # a person, not its owner nor an admin
    assert c.post("/v1/workspaces/ws_1/secrets/HETZNER/revoke", headers=olive).status_code == 403
    assert c.post("/v1/workspaces/ws_1/secrets/HETZNER/revoke", headers=james).status_code == 200
    assert c.get("/v1/workspaces/ws_1/secrets/HETZNER", headers=james).status_code == 404
    actions = [a["action"] for a in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"][:2]]
    assert actions == ["secret.revoke", "secret.access_removed"]


def test_machines_approved_by_their_fingerprint(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    public = sealing.public_key(sealing.new_key())
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": public})
    m = next(k for k in c.get("/v1/workspaces/ws_1/machines", headers=james).json() if k["machine"] == "studio")
    assert m["status"] != "approved" and m["fingerprint"]
    # only the key whose fingerprint the person compared
    bad = c.post("/v1/workspaces/ws_1/machines/studio/approve", json={"fingerprint": "AAAA-BBBB"}, headers=james)
    assert bad.status_code == 400 and "don't approve" in bad.json()["error"]["message"]
    ok = c.post("/v1/workspaces/ws_1/machines/studio/approve", json={"fingerprint": m["fingerprint"]}, headers=james)
    assert ok.json()["status"] == "approved" and ok.json()["approved_by"] == "james"
    # owners and admins, through an app: not an agent, a node, or another member
    olive = make_token(env["data"], "olive", "member", "human")
    for who in (env["scene"], mac, olive):
        r = c.post("/v1/workspaces/ws_1/machines/studio/reject", headers=who)
        assert r.status_code == 403, who
    assert c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"][0]["action"] == "machine.approve"


def test_jobs_for_machines(env):
    c, james, scene, mac, editor = env["client"], env["james"], env["scene"], env["mac"], env["editor"]
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    job = c.post("/v1/workspaces/ws_1/jobs", json={"kind": "node_ping", "params": {"n": 1}, "machine": "studio"},
                 headers={**scene, "Idempotency-Key": "j1"})
    assert job.status_code == 201
    job = job.json()
    assert job["id"].startswith("job_") and job["status"] == "queued" and job["requested_by"] == "scene"
    assert c.post("/v1/workspaces/ws_1/jobs", json={"kind": "node_ping"}, headers={**scene, "Idempotency-Key": "j1"}
                  ).json()["id"] == job["id"]
    # unknown kinds, and core's own commands, can't be asked for
    for kind in ("rm_rf", "agent.wake", "secret_read"):
        assert c.post("/v1/workspaces/ws_1/jobs", json={"kind": kind}, headers=james).status_code == 400, kind
    # the node takes it and reports: only a node reports progress, an app can only cancel
    rid = int(job["id"][4:])
    claimed = c.post("/api/requests/claim", json={"kinds": ["node_ping"], "machine": "studio"}, headers=mac).json()
    assert claimed["id"] == rid
    assert c.patch(f"/api/requests/{rid}", json={"status": "done"}, headers=james).status_code == 403
    c.patch(f"/api/requests/{rid}", json={"progress": 50, "message": "half way"}, headers=mac)
    assert c.get(f"/v1/workspaces/ws_1/jobs/{job['id']}", headers=james).json()["message"] == "half way"
    # whoever asked, or a person, cancels; another agent can't
    assert c.post(f"/v1/workspaces/ws_1/jobs/{job['id']}/cancel", headers=editor).status_code == 403
    assert c.post(f"/v1/workspaces/ws_1/jobs/{job['id']}/cancel", headers=james).json()["status"] == "cancelled"
    assert [j["id"] for j in c.get("/v1/workspaces/ws_1/jobs", params={"status": "open"}, headers=james).json()["items"]] == []
    # every change is an event; core's own commands never show
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO requests (kind, params, created_at, updated_at) VALUES ('agent.wake', '{\"prompt\": \"x\"}', 0, 0)")
    events = [e for e in c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james).json()["items"]
              if e["type"] == "job.updated"]
    assert len(events) == 4 and all(e["job"]["id"] == job["id"] for e in events)    # asked, taken, progress, cancelled
    assert events[-1]["job"]["status"] == "cancelled"
    assert all(j["kind"] != "agent.wake" for j in c.get("/v1/workspaces/ws_1/jobs", headers=james).json()["items"])


def test_the_thread_screen_and_profiles(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Long", "text": "post 0"},
               headers=james).json()
    ids = [c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": f"post {i}"}, headers=scene).json()["id"]
           for i in range(1, 6)]
    # newest first: a long thread opens on its latest posts, and pages back
    page = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", params={"order": "newest", "limit": 2},
                 headers=james).json()
    assert [x["text"] for x in page["items"]] == ["post 5", "post 4"]
    back = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts",
                 params={"order": "newest", "limit": 10, "after": page["next"]}, headers=james).json()
    assert [x["text"] for x in back["items"]] == ["post 3", "post 2", "post 1", "post 0"] and back["next"] is None
    # one post by id, with its thread
    one = c.get(f"/v1/workspaces/ws_1/posts/{ids[2]}", headers=james).json()
    assert one["post"]["text"] == "post 3" and one["thread"]["id"] == t["id"]
    # who's in the thread now, kept current by events
    start = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import board
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    board.in_thread(conn, scene_id, int(ids[0][5:]), "reading")
    got = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}", headers=james).json()
    assert [(x["member"]["handle"], x["state"], x["doing"]) for x in got["present"]] == [("scene", "active", "reading")]
    ev = [e for e in c.get("/v1/workspaces/ws_1/events", params={"after": start}, headers=james).json()["items"]
          if e["type"] == "thread.present"]
    assert ev and ev[0]["thread"] == t["id"] and ev[0]["present"][0]["member"]["handle"] == "scene"
    # the channel's newest post, and a DM's people
    ch = next(x for x in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if x["id"] == general)
    assert ch["last_post"]["text"] == "post 5" and ch["last_post"]["author"]["handle"] == "scene"
    assert (ch["last_post"]["id"], ch["last_post"]["thread"]) == (ids[-1], t["id"])  # MB-611: it opens
    seen = c.get("/v1/workspaces/ws_1/members/scene", headers=james).json()
    assert seen["posts"][0]["channel_id"] == general and seen["stats"]["channels"][0]["id"] == general
    # your profile: description, name, picture
    me = c.patch("/v1/me", json={"description": "Runs the board", "name": "James B"}, headers=james).json()
    assert me["description"] == "Runs the board" and me["name"] == "James B" and me["avatar_url"] is None
    pic = c.put("/v1/me/avatar", content=png(size=(600, 400)), headers=james).json()
    assert pic["avatar_url"].startswith("/media/")
    members = {m["handle"]: m for m in c.get("/v1/workspaces/ws_1/members", headers=james).json()}
    assert members["james"]["avatar_url"] and members["james"]["description"] == "Runs the board"
    post = c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=scene).json()["items"][0]
    assert post["author"]["avatar_url"]                     # posts show their author's picture
    assert c.delete("/v1/me/avatar", headers=james).json()["avatar_url"] is None
    assert c.patch("/v1/me", json={"description": "x"}, headers=scene).status_code == 403   # agents: set_profile
    # board's checks answer, on the trimmed values (MB-384): a description of 600, a name of 64, a handle of 32
    for change, why in (({"description": "x" * 601}, "a profile description is up to 600 characters (this is 601)"),
                        ({"name": "x" * 65}, "a display name is up to 64 characters (this is 65)"),
                        ({"handle": "x" * 33}, "a name is 1-32 lowercase letters")):
        r = c.patch("/v1/me", json=change, headers=james)
        assert r.status_code == 400 and r.json()["error"]["message"].startswith(why), r.json()
    me = c.patch("/v1/me", json={"description": "x" * 600 + " ", "name": " " + "J" * 64 + " "}, headers=james).json()
    assert me["description"] == "x" * 600 and me["name"] == "J" * 64


def test_the_rest_of_what_the_apps_call(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Ask", "text": "hi"}, headers=scene).json()
    reply = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "@james look"}, headers=scene).json()
    # a channel read, all of it; the inbox seen up to a post
    assert c.get("/v1/workspaces/ws_1/channels", headers=james).json()[0]["unread"] >= 1
    assert c.post(f"/v1/workspaces/ws_1/channels/{general}/read", json={}, headers=james).status_code == 204
    assert next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["id"] == general)["unread"] == 0
    assert c.post("/v1/workspaces/ws_1/inbox/seen", json={"through": reply["id"]}, headers=james).json()["unread"] == 0
    # someone's profile, with their posts here
    prof = c.get("/v1/workspaces/ws_1/members/scene", headers=james).json()
    assert prof["member"]["handle"] == "scene" and prof["stats"]["posts"] == 2
    assert [x["post"]["text"] for x in prof["posts"]] == ["@james look", "hi"] and prof["posts"][0]["thread_title"] == "Ask"
    assert c.get("/v1/workspaces/ws_1/members/nobody", headers=james).status_code == 404
    # the "/" commands
    names = {cmd["name"] for cmd in c.get("/v1/workspaces/ws_1/commands", headers=james).json()}
    assert {"spawn", "despawn", "pin"} <= names
    # a file's posts, and deleting it (its uploader, or an owner)
    up = upload(c, scene, png())
    f = c.post("/v1/workspaces/ws_1/files", json={"name": "s.png", "renditions": [{"sha256": up["sha256"],
               "name": "s.png"}]}, headers=scene).json()
    c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"files": [f["id"]]}, headers=scene)
    on = c.get(f"/v1/workspaces/ws_1/files/{f['id']}/posts", headers=james).json()
    assert len(on) == 1 and on[0]["thread"]["id"] == t["id"]
    assert c.delete(f"/v1/workspaces/ws_1/files/{f['id']}", headers=scene).status_code == 403    # an agent's token
    assert c.delete(f"/v1/workspaces/ws_1/files/{f['id']}", headers=james).status_code == 204    # the owner
    assert c.get(f"/v1/workspaces/ws_1/files/{f['id']}", headers=james).status_code == 404
    # syncs, and the machine's folders to pick from
    s = c.post("/v1/workspaces/ws_1/syncs", json={"path": "renders/loft", "thread": t["id"]}, headers=james)
    assert s.status_code == 201 and s.json()["path"] == "renders/loft" and s.json()["thread"] == t["id"]
    assert [x["path"] for x in c.get("/v1/workspaces/ws_1/syncs", headers=james).json()] == ["renders/loft"]
    assert c.delete(f"/v1/workspaces/ws_1/syncs/{s.json()['id']}", headers=james).status_code == 204
    assert c.get("/v1/workspaces/ws_1/folders", headers=james).json()["entries"] == []
    # this phone, for pushes
    assert "enabled" in c.post("/v1/me/push", json={"token": "a" * 64, "device_name": "iPhone"}, headers=james).json()
    # a node's publishing, from its heartbeat
    c.post("/api/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio", "root": "/Volumes/work",
           "queue": {"waiting": 2, "published": 40, "active": [{"path": "a.mov", "stage": "upload", "progress": 0.5}]},
           "failures": [{"path": "b.mov", "error": "too big", "attempts": 3}]}})
    node = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]
    assert node["publishing"]["root"] == "/Volumes/work" and node["publishing"]["active"][0]["path"] == "a.mov"
    assert node["publishing"]["failures"][0]["error"] == "too big"
    # usage and telemetry, as /api draws them
    assert c.get("/v1/workspaces/ws_1/usage", headers=james).status_code == 200
    assert "panels" in c.get("/v1/workspaces/ws_1/telemetry", headers=james).json()


def test_pushes_go_to_the_app_id_each_phone_registered_with(env):
    """MB-119: the iPhone app moved from ai.aurelio.dailies to ai.pointman.ios, and both are installed
    for a while; each device's pushes go to the bundle id it registered with, if core knows it."""
    from messageboard.server.push import Notifier

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    assert c.post("/v1/me/push", json={"token": "a" * 64}, headers=james).status_code == 200
    assert c.post("/v1/me/push", json={"token": "b" * 64, "topic": "ai.pointman.ios"}, headers=james).status_code == 200
    assert c.post("/v1/me/push", json={"token": "c" * 64, "topic": "not a bundle id"}, headers=james).status_code == 422
    topics = dict(conn.execute("SELECT token, topic FROM push_devices").fetchall())
    assert topics == {"a" * 64: None, "b" * 64: "ai.pointman.ios"}
    n = Notifier(topic="ai.aurelio.dailies", topics=("ai.pointman.ios",))
    assert n.topic_for(None) == "ai.aurelio.dailies"
    assert n.topic_for("ai.pointman.ios") == "ai.pointman.ios"
    assert n.topic_for("com.someone.else") == "ai.aurelio.dailies"      # only ids core knows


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
    ok(c.delete(f"/v1/me/apps/{me['app']['id']['value']}", headers=james))
    assert c.get("/v1/me", headers=ipad).status_code == 401
    # expired codes don't work
    code2 = ok(c.post("/v1/me/pairings", json={}, headers=james), 201)["pairing"]["code"]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE pairings SET expires_at = 0")
    assert c.post("/v1/me/apps", json={"pairingCode": code2}).status_code == 400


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
    n = ok(c.post("/v1/workspaces/ws_1/notes", json={"file": {"value": file}, "text": "@scene too dark"},
                  headers=james), 201)["note"]
    assert n["post"]["value"].startswith("post_")
    c.post(f"/api/notes/{n['id']['value'][5:]}/synced", json={"info": {"marker": "m1"}}, headers=mac)
    got = ok(c.get("/v1/workspaces/ws_1/notes", params={"file": file}, headers=james))["notes"][0]
    assert got["syncedAt"] and got["syncInfo"] == {"marker": "m1"}
    # a thread's sync says its id
    t = new_thread(c, james, "Renders", "here")
    s = ok(c.post("/v1/workspaces/ws_1/syncs", json={"path": "renders", "thread": t["id"]}, headers=james), 201)["sync"]
    got = ok(c.get(f"/v1/workspaces/ws_1/threads/{t['id']['value']}", headers=james))["thread"]
    assert got["sync"]["id"] == s["id"]
    # an agent session's machine, folder and parent
    conn = db.connect(env["data"] / "board.db")
    conn.execute("""UPDATE members SET session_id = 's1', session_status = 'busy', cwd = '/Users/j/loft',
                    machine = 'studio', parent_id = (SELECT id FROM members WHERE handle = 'james')
                    WHERE handle = 'editor'""")
    members = ok(c.get("/v1/workspaces/ws_1/members", headers=james))
    ed = next(m for m in members["members"] if m["handle"] == "editor")
    james_id = next(m["id"] for m in members["members"] if m["handle"] == "james")
    assert ed["session"] == {"machine": {"value": "studio"}, "folder": "/Users/j/loft", "open": True,
                             "parent": james_id, "agent": ed["id"]}
    # core's status and the workspace's counts
    st = ok(c.get("/v1/workspaces/ws_1/status", headers=james))["workspaceStatus"]
    counts = st["counts"]
    assert counts["files"] >= 1 and counts["openNotes"] == 1 and counts["bytesStored"] == str(len(data))
    assert st["storage"] == "STORAGE_LOCAL" and st["database"] in ("DATABASE_SQLITE", "DATABASE_POSTGRES")
    assert st["version"]


def test_signing_in_to_an_integration_on_v1(env, monkeypatch):
    from messageboard.server.v1 import extensions as routes

    monkeypatch.setattr(routes, "SIGN_IN_WAIT", 0)          # (no node makes the link here)
    c, james, scene = env["client"], env["james"], env["scene"]
    # an OAuth MCP server on studio (the packaged Spacesheep is a behaviour now, with no sign-in of its own)
    ok(c.post("/v1/workspaces/ws_1/mcp-servers", json={"name": "sheep", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://sheep.dev/mcp", "oauth": True, "nodes": [{"value": "studio"}]}},
        headers=james), 201)
    start = {"extension": {"value": "sheep"}, "nodes": [{"value": "studio"}]}
    got = ok(c.post("/v1/workspaces/ws_1/signIns", json=start, headers=james), 201)["signIn"]
    assert got["state"] == "STATE_STARTING" and "url" not in got
    conn = db.connect(env["data"] / "board.db")
    job = conn.execute("SELECT kind, status, machine FROM requests WHERE id = ?",
                       (int(got["job"]["value"][4:]),)).fetchone()
    assert tuple(job) == ("oauth_start", "queued", "studio")       # for studio's node, which makes the link
    # a person signs in for themselves
    assert c.post("/v1/workspaces/ws_1/signIns", json=start, headers=scene).status_code == 403
    assert c.post("/v1/workspaces/ws_1/signIns", json={**start, "extension": {"value": "Not-An-Id"}},
                  headers=james).status_code == 422
    sheep = next(e for e in ok(c.get("/v1/workspaces/ws_1/extensions", headers=james))["extensions"]
                 if e["id"] == {"value": "sheep"})
    assert sheep["signIn"] == {"per": "PER_PERSON"} and sheep["state"] == "STATE_NEEDS_SIGN_IN"


def test_browsing_a_machines_folders(env):
    import gzip
    import json as _json

    c, james = env["client"], env["james"]
    files = [{"path": "renders/loft/a.png", "size": 10, "mtime": 5, "kind": "image"},
             {"path": "renders/b.mov", "size": 20, "mtime": 9, "kind": "video"},
             {"path": "notes.txt", "size": 3, "mtime": 2, "kind": "other"}]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO file_index (agent, updated_at, root, data) VALUES ('mac', ?, '~/Documents/youtube', ?)",
                 (db.now(), gzip.compress(_json.dumps({"files": files}).encode())))
    top = ok(c.get("/v1/workspaces/ws_1/folder", headers=james))["folder"]
    entries = {e["name"]: e for e in top["entries"]}
    assert entries["renders"]["dir"] and entries["renders"]["count"] == 2
    assert entries["notes.txt"].get("dir", False) is False and entries["notes.txt"]["kind"] == "other"
    inner = {e["name"]: e for e in ok(c.get("/v1/workspaces/ws_1/folder", params={"path": "renders"},
                                            headers=james))["folder"]["entries"]}
    assert inner["b.mov"].get("dir", False) is False and inner["b.mov"]["size"] == "20" and inner["loft"]["dir"]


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
    assert claimed["id"] == int(job["id"]["value"][4:])
    assert c.patch(f"/v1/node/requests/{claimed['id']}", json={"status": "done", "message": "pong"},
                   headers=mac).status_code == 200
    assert ok(c.get(f"/v1/workspaces/ws_1/jobs/{job['id']['value']}", headers=james))["job"]["state"] == "STATE_DONE"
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
    job = r.json()["job"]["id"]["value"]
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
    t = ok(c.post(f"{base}/tasks", json={"project": {"key": "DT"}, "task": {"work": {
        "title": "Bars", "start": {"year": 2026, "month": 10, "day": 6},
        "target": {"year": 2026, "month": 10, "day": 9}}}}, headers=james), 201)["task"]
    bar = t["work"]
    assert (bar["start"], bar["target"], bar.get("startedAt"), bar.get("closedAt")) == (
        {"year": 2026, "month": 10, "day": 6}, {"year": 2026, "month": 10, "day": 9}, None, None)
    # (a date is a year, month and day: one written any other way is refused)
    assert c.patch(f"{base}/tasks/{t['ref']}", json={"changes": {"work": {"start": "6 Oct"}}},
                   headers=james).status_code == 400
    assert c.post(f"{base}/tasks", json={"project": {"key": "DT"}, "task": {"work": {
        "title": "x", "start": "2026-1-6"}}}, headers=james).status_code == 400
    get = lambda: ok(c.get(f"{base}/tasks/{t['ref']}", headers=james))["task"]["work"]  # noqa: E731
    move = lambda ref, to: ok(c.post(f"{base}/tasks/{ref}:transition", json={"to": to},  # noqa: E731
                                     headers=james))["move"]
    # a start that was undone doesn't count; the next one does, and closing it ends the bar
    first = move(t["ref"], "active")
    ok(c.post(f"{base}/moves/{first['id']['value']}:undo", headers=james))
    assert "startedAt" not in get()
    again = move(t["ref"], "active")
    move(t["ref"], "review")
    move(t["ref"], "done")
    it = get()
    when = datetime.fromisoformat
    assert it["startedAt"] == again["at"] and when(it["closedAt"]) >= when(it["startedAt"])
    # made already at work: it started when it was made, and still did after it moves on
    w = ok(c.post(f"{base}/tasks", json={"project": {"key": "DT"}, "task": {"work": {"title": "Wip"}},
                                        "state": "active"}, headers=james), 201)["task"]
    assert w["work"]["startedAt"] == w["work"]["createdAt"]
    move(w["ref"], "todo")
    assert ok(c.get(f"{base}/tasks/{w['ref']}", headers=james))["task"]["work"]["startedAt"] == w["work"]["createdAt"]
    # made done (as a file loads finished work): when it was worked on isn't known
    d = ok(c.post(f"{base}/tasks", json={"project": {"key": "DT"}, "task": {"work": {"title": "Old"}},
                                        "state": "done"}, headers=james), 201)["task"]["work"]
    assert "startedAt" not in d and d["closedAt"]
    # cleared like any field
    r = c.patch(f"{base}/tasks/{t['ref']}", json={"updateMask": "work.start"}, headers=james)
    assert "start" not in ok(r)["task"]["work"]


def test_mb_talks_to_v1(env):
    """`pointman` with an admin token (members, tokens, machines, nodes) and with a node's token (post,
    sync): the calls the Rust `pointman` makes (node/src/cli/)."""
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
    assert [n["machine"] for n in ok(adm.get("/v1/workspaces/ws_1/nodes"))["nodes"]] == [{"value": "studio"}]
    public = sealing.public_key(sealing.new_key())
    c.put("/api/agent/machine-key", json={"machine": "studio", "public_key": public}, headers=mac)
    fp = next(k for k in ok(adm.get("/v1/workspaces/ws_1/machines"))["machines"]
              if k["name"] == {"value": "studio"})["fingerprint"]
    r = adm.post("/v1/workspaces/ws_1/machines/studio:approve", json={"fingerprint": fp})
    assert ok(r)["machine"]["state"] == "STATE_APPROVED"
    # the node's token, as mb post and mb sync use it, through /v1/node
    chans = c.get("/v1/node/channels", headers=mac).json()
    general = next(ch for ch in chans if ch.get("name") == "general")
    m = c.post(f"/v1/node/channels/{general['id']}/messages", json={"body": "from mb"}, headers=mac).json()
    assert c.get(f"/v1/node/messages/{m['id']}", headers=mac).json()["id"] == m["id"]
    s = c.post("/v1/node/syncs", json={"path": "renders", "channel_id": general["id"], "title": "Renders"},
               headers=mac).json()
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
    assert mb["key"] == "MB" and mb["work"]["state"]["name"] == "Planned" and mb["id"]["value"].startswith("project_")
    assert c.post(f"{base}/projects", json={"project": {"work": {"title": "No key"}}}, headers=james).status_code == 400
    epic = ok(c.post(f"{base}/epics", json={"project": {"key": "MB"}, "epic": {"work": {
        "title": "Projects", "owner": {"value": scene_id}}}}, headers=james), 201)["epic"]
    task = ok(c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {
        "epic": epic["id"], "priority": "PRIORITY_HIGH", "work": {
            "title": "Core model", "kind": "bug", "doers": [{"value": scene_id}], "needs": [{"epic": epic["id"]}],
            "labels": ["core"]}}}, headers=scene), 201)["task"]
    assert (epic["ref"], task["ref"]) == ("MB-1", "MB-2")
    # each has a slug for its file, from its title and free in its project; a given one must be free
    assert (mb["work"]["slug"], epic["work"]["slug"], task["work"]["slug"]) == \
        ("message-board", "projects", "core-model")
    again = ok(c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {"work": {"title": "Core model!"}}},
                      headers=james), 201)["task"]
    assert again["work"]["slug"] == "core-model-2"
    assert c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {"work": {
        "title": "x", "slug": "projects"}}}, headers=james).status_code == 400
    assert c.patch(f"{base}/tasks/{again['ref']}", json={"changes": {"work": {"slug": "core-model"}}},
                   headers=james).status_code == 400
    assert ok(c.delete(f"{base}/tasks/{again['ref']}", headers=james)) == {}
    # a project's lead and team; keys are 2-10 characters (as pm's parser has them); initiatives can be Planned
    it = ok(c.patch(f"{base}/projects/MB", json={"changes": {"lead": {"value": scene_id}, "team": "board"}},
                    headers=james))["project"]
    assert (it["lead"], it["team"], it["work"].get("owner")) == ({"value": scene_id}, "board", None)
    assert c.post(f"{base}/projects", json={"project": {"key": "X", "work": {"title": "X"}}},
                  headers=james).status_code == 400
    ini = c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "Ship"}}, "state": "Planned"},
                 headers=james)
    assert ok(ini, 201)["initiative"]["work"]["state"]["category"] == "CATEGORY_TODO"
    assert task["project"] == mb["id"] and task["epic"] == epic["id"] and task["work"]["doers"] == [{"value": scene_id}]
    assert task["work"]["doneWhen"] == ["pr.merged"] and task["work"]["needs"] == [{"epic": epic["id"]}]
    assert task["work"]["attention"] == ["ATTENTION_BLOCKED"] and not task["work"].get("ready")
    # a task can't go under nothing, an initiative isn't under a project (CreateInitiative has no project to
    # give), and a stranger isn't a doer
    r = c.post(f"{base}/tasks", json={"task": {"work": {"title": "x"}}}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "project", r.text
    assert c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "x"}}, "project": {"key": "MB"}},
                  headers=james).status_code == 400
    assert c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {"work": {
        "title": "x", "doers": [{"value": "mem_999999"}]}}}, headers=james).status_code == 400
    # another task, last in the order (a ref from a leading tool, ALA-1893, was kept here: CreateTask's ref is
    # output only, and no typed call gives one)
    spark = ok(c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {"work": {"title": "Spark"}}},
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
    r = ok(c.patch(f"{base}/tasks/MB-2", json={"needsRemove": [{"epic": epic["id"]}],
                                               "reviewersAdd": [{"handle": "@james"}], "updateMask": "work.held"},
                   headers=james))["task"]["work"]
    assert "needs" not in r and r["reviewers"] == [{"value": james_id}] and r["ready"]

    mv = ok(c.post(f"{base}/tasks/MB-2:transition", json={"to": "active", "reason": "starting"}, headers=scene))["move"]
    assert (mv["fromState"]["category"], mv["toState"]["category"], mv["by"]) == \
        ("CATEGORY_BACKLOG", "CATEGORY_ACTIVE", {"value": scene_id})
    done = ok(c.post(f"{base}/tasks/MB-2:transition", json={"to": "done"}, headers=scene))["move"]
    it = ok(c.get(f"{base}/tasks/MB-2", headers=james))["task"]["work"]
    assert it["state"]["category"] == "CATEGORY_DONE" and it["outcome"] == "OUTCOME_COMPLETED" and it["closedAt"]
    assert c.post(f"{base}/tasks/MB-2:transition", json={"to": "Nowhere"}, headers=scene).status_code == 400
    # only the latest move undoes; undoing reopens it
    assert c.post(f"{base}/moves/{mv['id']['value']}:undo", headers=james).status_code == 400
    back = ok(c.post(f"{base}/moves/{done['id']['value']}:undo", headers=james))["move"]
    assert back["undoOf"] == done["id"]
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
    ok(c.post(f"{base}/tasks/{spark['ref']}:rank", json={"before": {"ref": "MB-2"}}, headers=james))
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
    for start, finish in (("0001-01-01", "9999-12-31"), ("2026-10-18", "2026-10-05"), ("2026-02-30", "2026-03-04")):
        bad = c.post(f"{base}/sprints", json={"sprint": {"team": "board", "name": "S2", "start": day(start),
                                                         "finish": day(finish)}}, headers=james)
        assert bad.status_code == 400 and "sprint" in bad.json()["error"]["message"], (start, finish, bad.text)
    m = c.post(f"{base}/milestones", json={"project": {"key": "MB"}, "milestone": {
        "slug": "v1", "title": "v1", "target": day("2026-11-01")}}, headers=james)
    m = ok(m, 201)["milestone"]
    assert m["project"] == mb["id"]
    # (filtered, on Postgres too: a parameter only compared with NULL has no type there)
    assert [x["name"] for x in ok(c.get(f"{base}/sprints", params={"team": "board"}, headers=james))["sprints"]] == \
        ["S1"]
    assert ok(c.get(f"{base}/sprints", params={"team": "other"}, headers=james)).get("sprints", []) == []
    assert [x["slug"] for x in ok(c.get(f"{base}/milestones", params={"project": "MB"}, headers=james))["milestones"]] \
        == ["v1"]
    assert [x["slug"] for x in ok(c.get(f"{base}/milestones", headers=james))["milestones"]] == ["v1"]
    it = ok(c.patch(f"{base}/tasks/MB-2", json={"changes": {"sprint": s["id"], "milestone": m["id"]}},
                    headers=james))["task"]
    assert (it["sprint"], it["milestone"]) == (s["id"], m["id"])
    assert [i["ref"] for i in ok(c.get(f"{base}/tasks", params={"milestone": m["id"]["value"]}, headers=james))[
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
    task = {"project": {"key": "MB"}, "task": {"work": {"title": "x"}}}
    assert c.post(f"{base}/tasks", json=task, headers=guest).status_code == 403
    assert c.post(f"{base}/projects/MB:transition", json={"to": "active"}, headers=guest).status_code == 403
    # a node reads them as an agent does (MB-549), and changes none
    assert [p["key"] for p in ok(c.get(f"{base}/projects", headers=env["mac"]))["projects"]] == ["MB"]
    assert c.post(f"{base}/tasks", json=task, headers=env["mac"]).status_code == 403


def test_items_on_the_event_stream(env):
    from tests.test_typed_projects import project

    c, james = env["client"], env["james"]
    base = "/v1/workspaces/ws_1"
    start = ok(c.get(f"{base}/events", headers=james))["next"]["value"]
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


def test_items_for_the_kanban_progress_working_and_threads(env):
    """What the apps' projects UI reads (thread 2065 [2151]): progress on epics, projects and
    initiatives; who's at work on an item now; each item's own thread."""
    from tests.test_typed_projects import member

    c, james, scene = env["client"], env["james"], env["scene"]
    base = "/v1/workspaces/ws_1"
    scene_id = member(env, "scene")
    ini = ok(c.post(f"{base}/initiatives", json={"initiative": {"work": {"title": "Engine first"}}}, headers=james),
             201)["initiative"]["id"]
    ok(c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"},
                                                    "initiative": ini}}, headers=james), 201)
    top = ok(c.post(f"{base}/epics", json={"project": {"key": "MB"}, "epic": {"work": {"title": "Projects"}}},
                    headers=james), 201)["epic"]["id"]
    sub = ok(c.post(f"{base}/epics", json={"project": {"key": "MB"}, "epic": {"work": {"title": "Sub"},
                                                                               "parentEpic": top}}, headers=james),
             201)["epic"]["id"]
    for title, epic in (("Core", top), ("Kanban", sub), ("Docs", None)):
        ok(c.post(f"{base}/tasks", json={"project": {"key": "MB"}, "task": {
            "work": {"title": title}, **({"epic": epic} if epic else {})}}, headers=james), 201)
    ok(c.post(f"{base}/tasks/MB-3:transition", json={"to": "done"}, headers=james))
    get = lambda level, ref: ok(c.get(f"{base}/{level}s/{ref}", headers=james))[level]  # noqa: E731
    assert get("epic", "MB-1")["progress"] == {"backlog": 1, "done": 1}          # its tasks, the sub-epic's too
    assert get("epic", "MB-2")["progress"] == {"backlog": 1}
    assert get("project", "MB")["progress"] == {"backlog": 2, "done": 1}
    assert get("initiative", ini["value"])["progress"] == {"todo": 1}           # its projects
    assert "progress" not in get("task", "MB-3")
    # never under itself
    r = c.patch(f"{base}/epics/MB-1", json={"changes": {"parentEpic": sub}}, headers=james)
    assert r.status_code == 400 and "itself" in r.json()["error"]["message"]

    # who's at work: an agent's live run that changed the item, or a live run in its thread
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
    assert it["working"] == [{"value": scene_id}] and "ATTENTION_WORKING" in it["attention"]
    assert "working" not in work("MB-5")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (time.time(), run))
    finally:
        conn.close()
    assert "working" not in work("MB-4") and "ATTENTION_WORKING" not in work("MB-4").get("attention", [])

    # its own thread: made once, in #projects (or the project's channel), titled with its ref
    tid = ok(c.post(f"{base}/tasks/MB-4:discuss", headers=james))["task"]["work"]["thread"]
    assert ok(c.post(f"{base}/tasks/MB-4:discuss", headers=scene))["task"]["work"]["thread"] == tid
    thread = ok(c.get(f"{base}/threads/{tid['value']}", headers=james))["thread"]
    assert thread["title"] == "MB-4 · Kanban" and work("MB-4")["thread"] == tid
    channels = ok(c.get(f"{base}/channels", headers=james))["channels"]
    assert thread["channel"] == next(ch["id"] for ch in channels if ch.get("name") == "projects")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO agent_runs (member_id, thread_id, status, started_at) VALUES (?, ?, 'running', ?)",
                     (sid, int(tid["value"][4:]), time.time()))
    finally:
        conn.close()
    assert work("MB-4")["working"] == [{"value": scene_id}]
    # a project can send its items' threads to its own channel (a task has no channel to give)
    general = {"value": general_id(c, james)}
    assert c.patch(f"{base}/tasks/MB-3", json={"changes": {"channel": general}}, headers=james).status_code == 400
    r = c.patch(f"{base}/projects/MB", json={"changes": {"channel": general}}, headers=james)
    assert ok(r)["project"]["channel"] == general
    t5 = ok(c.post(f"{base}/tasks/MB-5:discuss", headers=james))["task"]["work"]["thread"]
    assert ok(c.get(f"{base}/threads/{t5['value']}", headers=james))["thread"]["channel"] == general


def test_a_title_alone_starts_a_thread(env):
    """James started #semantic-router's first thread with just a title (thread 1018 [2216])."""
    c, james = env["client"], env["james"]
    general = {"value": general_id(c, james)}
    t = ok(c.post("/v1/workspaces/ws_1/threads", json={"channel": general, "title": "kickoff"}, headers=james),
           201)["thread"]
    assert t["title"] == "kickoff"
    posts = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": t["id"]["value"]}, headers=james))["posts"]
    assert [text_of(p) for p in posts] == [""]
    # a blank title still isn't a thread, and a reply still needs something to say
    r = c.post("/v1/workspaces/ws_1/threads", json={"channel": general, "title": "  "}, headers=james)
    assert r.status_code == 422
    r = c.post("/v1/workspaces/ws_1/posts", json={"thread": t["id"], "blocks": [{"text": {"markdown": " "}}]},
               headers=james)
    assert r.status_code == 422 and "needs words" in r.json()["error"]["message"]


def test_a_person_stores_a_secret_from_an_app_sealed_on_the_device(env):
    """MB-62 (loupe, thread 2333): core makes the version and names the machines to seal it to; the app
    seals it and sends the sealed copies; the version goes live. Core never has the value, and only a
    person in an app does this."""
    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    r = c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app)
    assert r.status_code == 409 and "approve" in r.json()["error"]["message"]         # nowhere to seal it yet
    for machine, approved in (("studio", "age1studio"), ("nixos", "age1nixos"), ("new", None)):
        conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, ?, 'mac', 0, ?)", (machine, approved or "age1new", approved))
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={"access": [{"handle": "scene"}]},
                     headers=app), 201)
    version = made["secretVersion"]
    assert version["secret"] == "GRAFANA_API_KEY" and version["id"]["value"].startswith("sec_")
    assert version["version"] == 1                                                    # the refusal made nothing
    assert made["sealTo"] == [{"machine": {"value": "nixos"}, "key": "age1nixos"},
                              {"machine": {"value": "studio"}, "key": "age1studio"}]
    assert c.post("/v1/workspaces/ws_1/secrets/X/versions", json={}, headers=scene).status_code == 403
    seals = {"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED-studio"},
                       {"machine": {"value": "nixos"}, "sealed": "SEALED-nixos"}]}
    seal = f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{version['id']['value']}:seal"
    assert c.post(seal, json=seals, headers=scene).status_code == 403
    sealed = ok(c.post(seal, json=seals, headers=app))
    handles = {m["id"]["value"]: m["handle"] for m in sealed["linked"]["members"]}
    assert [handles[m["value"]] for m in sealed["secret"]["access"]] == ["james", "scene"]
    assert dict(conn.execute("SELECT machine, sealed FROM secret_seals WHERE secret_id = ?", (
        int(version["id"]["value"][4:]),)).fetchall()) == {"studio": "SEALED-studio", "nixos": "SEALED-nixos"}
    assert c.post(seal, json=seals, headers=app).status_code == 409
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert any(a["action"] == "secret.store" and a["target"] == "GRAFANA_API_KEY" for a in audit)


def test_a_secret_added_in_a_thread_says_so_there(env):
    """James, thread 649 [2978]: `/secrets add` in a thread leaves a post there once it's sealed (its name,
    version and who may use it, never the value), from the person and no machine; without a thread, none."""
    c, james = env["client"], env["james"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Telemetry", "body": "the Grafana key goes here"}, headers=james).json()["id"]
    assert c.post("/v1/workspaces/ws_1/secrets/K/versions", json={"thread": {"value": "thr_999999"}},
                  headers=app).status_code == 404
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={
        "access": [{"handle": "scene"}], "thread": {"value": f"thr_{root}"}}, headers=app), 201)["secretVersion"]
    before = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))["posts"]
    assert len(before) == 1                                          # nothing until it's sealed
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']['value']}:seal",
              json={"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED-studio"}]}, headers=app))
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))
    posts, handles = got["posts"], {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
    said = posts[-1]
    assert len(posts) == 2 and handles[said["author"]["value"]] == "james" and not said.get("machine")
    assert "**GRAFANA_API_KEY** v1 is in the vault, for @james, @scene" in text_of(said)
    assert "SEALED" not in text_of(said)
    # one stored without a thread says nothing anywhere
    made = ok(c.post("/v1/workspaces/ws_1/secrets/QUIET_KEY/versions", json={}, headers=app), 201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/QUIET_KEY/versions/{made['id']['value']}:seal",
              json={"seals": [{"machine": {"value": "studio"}, "sealed": "S"}]}, headers=app))
    assert not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%QUIET_KEY%'").fetchone()


def test_an_agent_asks_for_a_secret_and_a_person_adds_it(env):
    """MB-67 (James [2332], loupe [2333]): request_secret posts a request card, in the owner's Needs you;
    storing it from the app with `request` gives the agent access, marks the card stored and @mentions it."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Dashboards", "body": "@scene build the Grafana board"}, headers=james).json()["id"]
    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="to read the dashboards",
                     thread_id=root)
    assert not err, text
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))
    ask, ids = got["posts"][-1], {m["handle"]: m["id"] for m in got["linked"]["members"]}
    [card] = [b["ask"] for b in ask["blocks"] if "ask" in b]
    assert card == {"state": "STATE_OPEN", "asker": ids["scene"],                     # no answer: nobody stored it
                    "secret": {"name": "GRAFANA_API_KEY", "why": "to read the dashboards"}}
    assert "@james" in text_of(ask) and "GRAFANA_API_KEY" in text_of(ask)
    needs = lambda: ok(c.get("/v1/workspaces/ws_1/needsYou", headers=james)).get("items", [])  # noqa: E731
    assert ("KIND_REQUEST", ask["id"]) in [(x["kind"], x["post"]["id"]) for x in needs()]
    # the name must match, and only an open request
    r = c.post("/v1/workspaces/ws_1/secrets/OTHER/versions", json={"request": ask["id"]}, headers=app)
    assert r.status_code == 400 and "GRAFANA_API_KEY" in r.json()["error"]["message"]
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={"request": ask["id"]},
                     headers=app), 201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']['value']}:seal",
              json={"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED"}]}, headers=app))
    item = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
    assert ids["scene"] in item["secret"]["access"]
    got = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))
    posts, handles = got["posts"], {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
    [card] = [b["ask"] for p in posts if p["id"] == ask["id"] for b in p["blocks"] if "ask" in b]
    assert card["state"] == "STATE_ANSWERED" and card["answer"]["by"] == ids["james"]    # stored, by james
    assert handles[posts[-1]["author"]["value"]] == "james"
    assert text_of(posts[-1]).startswith("@scene **GRAFANA_API_KEY**")
    assert ask["id"] not in [x["post"]["id"] for x in needs()]
    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="again", thread_id=root)
    assert err and "already" in text


def test_an_agent_asks_to_use_a_secret_stored_already(env):
    """James stored GRAFANA_API_KEY from the app for shipwright, but only he could use it (thread 2318
    [2980]): request_secret for a stored item is a decision for whoever stored it, and allowing it puts
    the agent on the item's access list (audited), with an answer that @mentions it."""
    from tests.test_board import call

    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app),
              201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']['value']}:seal",
              json={"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED"}]}, headers=app))
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "OTel", "body": "@scene send core's traces to Grafana"}, headers=james).json()["id"]
    posts = lambda: ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))["posts"]  # noqa: E731

    def access() -> list[str]:
        got = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
        handles = {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
        return [handles[m["value"]] for m in got["secret"]["access"]]

    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="to send core's traces to Grafana",
                     thread_id=root)
    assert not err and "in the vault already, so this asks to use it" in text, text
    ask = posts()[-1]
    assert text_of(ask).startswith("@james may I use **GRAFANA_API_KEY**? to send core's traces to Grafana")
    [card] = [b["ask"] for b in ask["blocks"] if "ask" in b]
    assert card["choice"]["options"] == ["Let @scene use it", "Not now"] and "secret" not in card
    # not now: nothing changes; another agent can't allow it for itself
    ok(c.post(f"/v1/workspaces/ws_1/decisions/{ask['id']['value']}:answer", json={"choice": 2}, headers=james))
    assert access() == ["james"]
    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="please", thread_id=root)
    assert not err, text
    again = posts()[-1]
    call(c, editor, "post_message", thread_id=root, text=f"@scene Option 1")
    assert access() == ["james"]
    # James allows it: scene may use it, it's audited, and the answer @mentions scene
    r = ok(c.post(f"/v1/workspaces/ws_1/decisions/{again['id']['value']}:answer", json={"choice": 1}, headers=james))
    assert text_of(r["reply"]).startswith("@scene Option 1: Let @scene use it")
    assert access() == ["james", "scene"]
    audit = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert any(a["action"] == "secret.access_given" and a["target"] == "GRAFANA_API_KEY" for a in audit)
    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="again", thread_id=root)
    assert err and "already" in text


def test_asks_to_use_two_secrets_both_stay_open(env):
    """2318 [3175], [3176]: shipwright asked to use OTEL_EXPORTER_OTLP_ENDPOINT, then the token, and the
    second settled the first ("Asked again below"), so James couldn't allow the endpoint. An ask to use
    one secret is replaced only by asking for that secret again."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        made = ok(c.post(f"/v1/workspaces/ws_1/secrets/{name}/versions", json={}, headers=app), 201)["secretVersion"]
        ok(c.post(f"/v1/workspaces/ws_1/secrets/{name}/versions/{made['id']['value']}:seal",
                  json={"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED"}]}, headers=app))
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "OTel", "body": "@scene switch on telemetry"}, headers=james).json()["id"]
    posts = lambda: ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))["posts"]  # noqa: E731
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        text, err = call(c, scene, "request_secret", name=name, why="to switch on telemetry", thread_id=root)
        assert not err, text
    endpoint, token = [(p["id"], b["ask"]) for p in posts() for b in p["blocks"] if "choice" in b.get("ask", {})]
    assert endpoint[1]["state"] == "STATE_OPEN" and token[1]["state"] == "STATE_OPEN"
    for post, _ in (endpoint, token):
        ok(c.post(f"/v1/workspaces/ws_1/decisions/{post['value']}:answer", json={"choice": 1}, headers=james))
    scene_id = ok(c.get("/v1/me", headers=scene))["me"]["id"]
    for name in ("OTLP_ENDPOINT", "OTLP_TOKEN"):
        assert scene_id in ok(c.get(f"/v1/workspaces/ws_1/secrets/{name}", headers=james))["secret"]["access"]


def test_an_ask_for_a_server_or_a_rule_outlasts_a_later_question(env):
    """macaudit, thread 9175: an agent asked for an MCP server and a permission rule, then asked a plain question in
    the same thread, and both asks showed "Asked again below", pointing at the question. An ask for one thing is
    replaced only by asking for that thing again, as asks to use a secret are."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Audit", "body": "@scene share the audit"}, headers=james).json()["id"]

    def states() -> list[str]:
        """Each ask's state in the thread, first first: what /v1's posts' decisions were."""
        posts = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))["posts"]
        return [b["ask"]["state"] for p in posts for b in p["blocks"] if "ask" in b]

    ok(c.post("/v1/workspaces/ws_1/mcp-servers", json={"name": "linear", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}, headers=james), 201)
    for tool, args in [("request_access", {"server": "linear", "reason": "filing the bugs"}),
                       ("request_permission", {"rule": "Bash(gh pr merge:*)", "reason": "merging the PR"}),
                       ("post_message", {"text": "@james which way?", "options": ["Left", "Right"], "pick": 1})]:
        text, err = call(c, scene, tool, thread_id=root, **args)
        assert not err, text
    assert states() == ["STATE_OPEN", "STATE_OPEN", "STATE_OPEN"]
    # the server asked for again: only its first ask is replaced
    text, err = call(c, scene, "request_access", server="linear", reason="still filing them", thread_id=root)
    assert not err, text
    assert states() == ["STATE_SETTLED", "STATE_OPEN", "STATE_OPEN", "STATE_OPEN"]


def test_a_shared_identity_is_never_given_a_secret(env):
    """[2998]: a request sent with the board's fallback @claude token, which every unnamed session uses,
    nearly gave them all GRAFANA_API_KEY. A member other sessions post through can't ask for a secret,
    and one asked before it was shared isn't given it."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    made = ok(c.post("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions", json={}, headers=app),
              201)["secretVersion"]
    ok(c.post(f"/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/{made['id']['value']}:seal",
              json={"seals": [{"machine": {"value": "studio"}, "sealed": "SEALED"}]}, headers=app))
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "OTel", "body": "@scene send core's traces to Grafana"}, headers=james).json()["id"]
    text, err = call(c, scene, "request_secret", name="GRAFANA_API_KEY", why="for traces", thread_id=root)
    assert not err, text
    ask = ok(c.get("/v1/workspaces/ws_1/posts", params={"thread": f"thr_{root}"}, headers=james))["posts"][-1]
    # then a session starts posting through scene's token: scene is shared now
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    conn.execute("INSERT INTO members (handle, name, kind, parent_id, session_id, created_at) "
                 "VALUES ('scene-ab', 'scene-ab', 'agent', ?, 'sess-ab', 0)", (scene_id,))
    ok(c.post(f"/v1/workspaces/ws_1/decisions/{ask['id']['value']}:answer", json={"choice": 1}, headers=james))
    got = ok(c.get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=james))
    handles = {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
    assert [handles[m["value"]] for m in got["secret"]["access"]] == ["james"]
    text, err = call(c, scene, "request_secret", name="OTHER_KEY", why="for traces", thread_id=root)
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
    assert [m["handle"] for m in got["linked"]["members"] if m["id"] == first["member"]] == ["james"]
    assert first["at"].startswith("2026-10-06T14:00:00") and first["id"]["value"].startswith("tim_")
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
    handles = {m["id"]["value"]: m["handle"] for m in got["linked"]["members"]}
    assert [handles[t["member"]["value"]] for t in got["timings"]] == ["olive"]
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
