"""Who may use a stored secret, changed after it's stored (MB-243; James, thread 649 [3401]): spark-triage
couldn't use DEER_API_KEY because James had stored it for himself. `/secrets allow <name> @who…` in a thread
puts them on its list with a note that @mentions them, `/secrets disallow` takes them off, and
`PUT …/secrets/{name}/access/{handle}` does it with no post. Only a person who stored it, or an owner or
admin, can; a posted `/secrets add` is refused so a value is never posted."""

from messageboard.server import db
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token


def stored(env, name="DEER_API_KEY"):
    """James stores `name` from the app, for himself only, sealed to studio."""
    c, app = env["client"], app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    if not conn.execute("SELECT 1 FROM machine_keys WHERE machine = 'studio'").fetchone():
        conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                     "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    made = c.post("/v1/workspaces/ws_1/secrets", json={"name": name}, headers=app).json()
    c.put(f"/v1/workspaces/ws_1/secrets/{made['id']}/seals",
          json={"seals": [{"machine": "studio", "sealed": "SEALED"}]}, headers=app)
    return app


def thread(env, title="Spark bugs"):
    c, james = env["client"], env["james"]
    return c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": title, "body": "@scene the DEER test needs the key"}, headers=james).json()["id"]


def reply(env, root, text, who="james"):
    return env["client"].post(f"/v1/workspaces/ws_1/threads/thr_{root}/posts", json={"text": text},
                              headers=env[who])


def access(env, name="DEER_API_KEY"):
    return env["client"].get(f"/v1/workspaces/ws_1/secrets/{name}", headers=env["james"]).json()["access"]


def test_allow_in_a_thread_puts_them_on_the_list_and_mentions_them(env):
    stored(env)
    root = thread(env)
    r = reply(env, root, "/secrets allow DEER_API_KEY @scene")
    assert r.status_code == 201, r.text
    note = r.json()
    assert note["author"]["handle"] == "james"
    assert note["text"].startswith("🔑 @scene may use **DEER_API_KEY** now. `use_secret(\"DEER_API_KEY\")`")
    assert "/secrets" not in note["text"]
    assert access(env) == ["james", "scene"]
    # the note @mentions scene, which wakes it
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    assert conn.execute("SELECT 1 FROM mentions WHERE message_id = ? AND member_id = ?",
                        (int(note["id"].split("_")[1]), scene)).fetchone()
    audit = env["client"].get("/v1/workspaces/ws_1/audit", headers=env["james"]).json()["items"][0]
    assert (audit["action"], audit["target"]) == ("secret.access_given", "DEER_API_KEY")
    # and scene can use it now
    text, err = call(env["client"], env["scene"], "list_secrets")
    assert not err and "DEER_API_KEY" in text, text


def test_disallow_takes_them_off_without_waking_them(env):
    stored(env)
    root = thread(env)
    reply(env, root, "/secrets allow DEER_API_KEY @scene @editor")
    assert access(env) == ["james", "scene", "editor"]
    r = reply(env, root, "/secrets disallow DEER_API_KEY @editor")
    assert r.status_code == 201, r.text
    assert r.json()["text"] == "🔑 editor can't use **DEER_API_KEY** any more."
    assert access(env) == ["james", "scene"]
    # whoever stored it stays: revoke the item instead
    r = reply(env, root, "/secrets disallow DEER_API_KEY @james")
    assert r.status_code == 400 and "revoke it instead" in r.json()["error"]["message"]


def test_only_a_person_who_stored_it_or_an_admin(env):
    stored(env)
    root = thread(env)
    olive = make_token(env["data"], "olive", "member", "human")          # a person, neither storer nor admin
    env["client"].post(f"/v1/workspaces/ws_1/threads/thr_{root}/posts", json={"text": "hi"}, headers=olive)
    r = env["client"].post(f"/v1/workspaces/ws_1/threads/thr_{root}/posts",
                           json={"text": "/secrets allow DEER_API_KEY @scene"}, headers=olive)
    assert r.status_code == 400 and "only whoever stored" in r.json()["error"]["message"]
    # an agent over MCP is pointed at request_secret, and nothing is posted
    text, err = call(env["client"], env["scene"], "post_message", thread_id=root,
                     text="/secrets allow DEER_API_KEY @scene")
    assert err and "request_secret" in text
    assert access(env) == ["james"]
    # a member other sessions post through (the fallback @claude) is never given one
    conn = db.connect(env["data"] / "board.db")
    editor = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()["id"]
    conn.execute("INSERT INTO members (handle, name, kind, parent_id, session_id, created_at) "
                 "VALUES ('editor-ab', 'editor-ab', 'agent', ?, 'sess-ab', 0)", (editor,))
    for bad, says in (("/secrets allow NOPE @scene", "there's no NOPE"),
                      ("/secrets allow DEER_API_KEY @nobody-here", "there's no @nobody-here"),
                      ("/secrets allow DEER_API_KEY scene", "usage"),
                      ("/secrets allow DEER_API_KEY @scene @editor", "never given a secret")):
        r = reply(env, root, bad)
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)
    assert access(env) == ["james"]                     # a refusal changes nothing, scene included


def test_a_posted_secrets_add_is_refused_so_a_value_is_never_posted(env):
    root = thread(env)
    r = reply(env, root, "/secrets add DEER_API_KEY sk-live-not-for-a-post")
    said = r.json()["error"]["message"]
    assert r.status_code == 400 and said.startswith("a secret's value goes in the vault, not a post: ")
    assert "sk-live" not in said                        # never repeated back
    conn = db.connect(env["data"] / "board.db")
    assert not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%sk-live%'").fetchone()
    text, err = call(env["client"], env["scene"], "post_message", thread_id=root,
                     text="/secrets add DEER_API_KEY sk-live-not-for-a-post")
    assert err and not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%sk-live%'").fetchone()


def test_an_agents_pointer_is_posted_and_anything_else_refused(env):
    """An agent's node takes a value out of its post and stores it (store_secret), then posts the pointer in its
    place (thread 7431 [13773]): posted as written once the agent may use it; /secrets allow is still people's."""
    stored(env)
    root = thread(env)
    text = "/secrets add DEER_API_KEY pointman://secret/DEER_API_KEY"
    said, err = call(env["client"], env["scene"], "post_message", thread_id=root, text=text)
    assert err and "that you may use" in said                         # not on its list yet
    assert reply(env, root, "/secrets allow DEER_API_KEY @scene").status_code == 201
    said, err = call(env["client"], env["scene"], "post_message", thread_id=root, text=text)
    assert not err and said.startswith("Posted [")
    conn = db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT m.handle FROM messages x JOIN members m ON m.id = x.author_id WHERE x.body = ?",
                        (text,)).fetchone()["handle"] == "scene"
    said, err = call(env["client"], env["scene"], "post_message", thread_id=root,
                     text="/secrets allow DEER_API_KEY @editor")
    assert err and "/secrets is for people" in said


def test_put_access_gives_it_with_no_post(env):
    app = stored(env)
    c = env["client"]
    assert c.put("/v1/workspaces/ws_1/secrets/DEER_API_KEY/access/scene", headers=env["scene"]).status_code == 404
    assert c.put("/v1/workspaces/ws_1/secrets/DEER_API_KEY/access/nobody-here", headers=app).status_code == 404
    r = c.put("/v1/workspaces/ws_1/secrets/DEER_API_KEY/access/scene", headers=app)
    assert r.status_code == 200 and r.json()["access"] == ["james", "scene"]
    assert c.put("/v1/workspaces/ws_1/secrets/DEER_API_KEY/access/@scene", headers=app).json()["access"] == \
        ["james", "scene"]                                                  # again: no change
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.put("/v1/workspaces/ws_1/secrets/DEER_API_KEY/access/editor", headers=olive).status_code == 403
