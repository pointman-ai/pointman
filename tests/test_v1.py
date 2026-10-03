"""API v1 (src/messageboard/server/v1, docs/dev/api-v1.md): the contract the apps, mb, MCP and the nodes use."""

import secrets
import time

from messageboard.server import db
from messageboard.server.admin import hash_token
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


def test_the_spec_is_served_and_names_every_route(env):
    spec = env["client"].get("/v1/openapi.json").json()
    assert spec["info"]["title"] == "Message Board API"
    paths = set(spec["paths"])
    for p in ("/me", "/apps", "/apps/{app}", "/workspaces", "/workspaces/{ws}", "/workspaces/{ws}/nodes",
              "/workspaces/{ws}/channels", "/workspaces/{ws}/channels/{ch}/threads", "/workspaces/{ws}/threads/{thr}",
              "/workspaces/{ws}/threads/{thr}/posts", "/workspaces/{ws}/search", "/workspaces/{ws}/members"):
        assert p in paths, p


def test_me_workspaces_and_errors(env):
    c, james = env["client"], env["james"]
    me = c.get("/v1/me", headers=james).json()
    assert me["handle"] == "james" and me["kind"] == "human" and me["id"].startswith("mem_")
    assert me["workspaces"] == [{"id": "ws_1", "slug": "james", "name": "James's board", "role": "owner"}]
    assert me["app"]["current"] and me["app"]["id"].startswith("app_")
    # errors: always {"error": {"code", "message"}}
    r = c.get("/v1/me")
    assert r.status_code == 401 and r.json()["error"]["code"] == "unauthenticated"
    r = c.get("/v1/workspaces/ws_99", headers=james)
    assert r.status_code == 404 and r.json()["error"] == {"code": "not_found", "message": "no such workspace"}
    # a malformed id is a not_found, not a 500
    assert c.get("/v1/workspaces/1", headers=james).json()["error"]["code"] == "not_found"
    assert c.get("/v1/workspaces/ws_1/threads/post_1", headers=james).json()["error"]["code"] == "not_found"


def test_apps_signed_in_as_you_and_signing_one_out(env):
    c = env["client"]
    phone = app_token(env["data"], "james", "iPhone")
    mine = c.get("/v1/apps", headers=phone).json()
    names = {a["name"]: a for a in mine}
    assert "iPhone" in names and names["iPhone"]["current"]
    other = next(a for a in mine if not a["current"])
    assert c.delete(f"/v1/apps/{other['id']}", headers=phone).status_code == 204
    assert other["id"] not in {a["id"] for a in c.get("/v1/apps", headers=phone).json()}
    # only your own, and only apps: an agent's token isn't yours to sign out
    assert c.delete("/v1/apps/app_99999", headers=phone).status_code == 404
    assert c.get("/v1/apps", headers=env["scene"]).json()["error"]["code"] == "forbidden"


def test_nodes(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "platform": "macOS-26", "version": "0.1.0",
                                                  "disk_free_gb": 412.5}}, headers=mac)
    nodes = c.get("/v1/workspaces/ws_1/nodes", headers=james).json()
    assert len(nodes) == 1
    n = nodes[0]
    assert n["id"].startswith("node_") and n["online"] and n["machine"] == "studio" and n["disk_free_gb"] == 412.5
    # a node doesn't read or post as anyone
    r = c.get("/v1/workspaces/ws_1/channels", headers=mac)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"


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
                          "'channel', 0, 2)").lastrowid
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
    assert posts[-1]["reactions"] == {"👍": 1}
    c.delete(f"/v1/workspaces/ws_1/posts/{post['id']}/reactions/👍", headers=scene)
    assert c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]["reactions"] == {}
    assert c.delete(f"/v1/workspaces/ws_1/posts/{post['id']}", headers=james).status_code == 204
    assert c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"][-1]["text"] == "first"
    # a DM says who it's with
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json() if ch["kind"] == "dm")
    assert dm["members"] == ["scene"]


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
    assert inbox["items"][0]["post"]["id"] == asked["id"] and inbox["items"][0]["why"] == "mention"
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
    finally:
        streams.nodes.clear()
    assert c.get("/v1/workspaces/ws_1/nodes", headers=james).json()[0]["via"] == "http"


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
    codes = [c.get("/v1/me", headers=james).status_code for _ in range(4)]
    assert codes == [200, 200, 200, 429]
    r = c.get("/v1/me", headers=james)
    assert r.json()["error"]["code"] == "rate_limited" and int(r.headers["retry-after"]) >= 1
    # guessing tokens: limited per address
    bad = {"Authorization": "Bearer not-a-token"}
    assert [c.get("/v1/me", headers=bad).status_code for _ in range(3)] == [401, 401, 429]
    common._buckets.clear()
