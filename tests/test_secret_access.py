"""Who may use a stored secret, changed after it's stored (MB-243; James, thread 649 [3401]): spark-triage
couldn't use DEER_API_KEY because James had stored it for himself. `/secrets update <name> --access-add @who`
(the .proto's UpdateSecret, TYPES-8) puts them on its list, `--access-remove` takes them off, and
UpdateSecret's `accessAdd` does it too; a posted `/secrets allow|disallow` is gone. Only a person who
stored it, or an owner or admin, can; a posted `/secrets add` is refused so a value is never posted."""

import json

from messageboard.server import db, names
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_v1 import app_token

W = "/v1/workspaces/ws_1"


def stored(env, name="DEER_API_KEY"):
    """James stores `name` from the app, for himself only, sealed to studio."""
    c, app = env["client"], app_token(env["data"], "james", "iphone")
    conn = db.connect(env["data"] / "board.db")
    if not conn.execute("SELECT 1 FROM machine_keys WHERE machine_id = ?", (names.machine_number(conn, "studio"),)).fetchone():
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(conn, "studio"),))
    made = c.post(f"{W}/secrets/{name}/versions", json={}, headers=app).json()["secretVersion"]
    c.post(f"{W}/secrets/{name}/versions/{made['id']}:seal",
           json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}, headers=app)
    return app


def thread(env, title="Spark bugs"):
    c, james = env["client"], env["james"]
    return c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": title, "body": "@scene the DEER test needs the key"}, headers=james).json()["id"]


def reply(env, root, text, who="james", headers=None):
    return env["client"].post(f"{W}/posts", json={"thread": {"id": f"thr_{root}"},
                                                  "blocks": [{"text": {"markdown": text}}]},
                              headers=headers or env[who])


def handles(got: dict, ids: list[dict]) -> list[str]:
    """The handles of `ids` (MemberIds), from the answer's linked members."""
    by_id = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    return [by_id[m["id"]] for m in ids]


def access(env, name="DEER_API_KEY"):
    got = env["client"].get(f"{W}/secrets/{name}", headers=env["james"]).json()
    return handles(got, got["secret"].get("access", []))


def run(env, text, who="james", headers=None):
    """A slash command run as `who`, as the apps run one (RunCommand)."""
    command, _, args = text.removeprefix("/").partition(" ")
    return env["client"].post(f"{W}/commands/{command}:run", json={"args": args}, headers=headers or env[who])


def give(env, handle, headers):
    """UpdateSecret adding `handle` to DEER_API_KEY's list."""
    return env["client"].patch(f"{W}/secrets/DEER_API_KEY", json={"accessAdd": [{"name": handle}]},
                               headers=headers)


def test_update_puts_them_on_the_list_and_takes_them_off(env):
    stored(env)
    r = run(env, "/secrets update DEER_API_KEY --access-add @scene --access-add @editor")
    assert r.status_code == 200, r.text
    assert access(env) == ["james", "scene", "editor"]
    audit = env["client"].get(f"{W}/auditEvents", headers=env["james"]).json()["auditEvents"][0]
    assert (audit["action"], audit["target"]["secret"]["name"]) == ("secret.access_given", "DEER_API_KEY")
    assert audit["target"]["secret"]["id"].startswith("secret_")
    text, err = call(env["client"], env["scene"], "list_secrets")        # and scene can use it now
    assert not err and line(text, "name") == "DEER_API_KEY", text
    assert run(env, "/secrets update DEER_API_KEY --access-remove @editor").status_code == 200
    assert access(env) == ["james", "scene"]
    # whoever stored it stays: revoke the item instead
    r = run(env, "/secrets update DEER_API_KEY --access-remove @james")
    assert r.status_code == 400 and "revoke it instead" in r.json()["error"]["message"], r.text


def test_a_posted_allow_or_disallow_is_refused_and_changes_nothing(env):
    stored(env)
    root = thread(env)
    for text in ("/secrets allow DEER_API_KEY @scene", "/secrets disallow DEER_API_KEY @james"):
        r = reply(env, root, text)
        assert r.status_code == 400 and "/secrets update <name> --access-" in r.json()["error"]["message"], r.text
    assert access(env) == ["james"]


def test_only_a_person_who_stored_it_or_an_admin(env):
    stored(env)
    root = thread(env)
    olive = make_token(env["data"], "olive", "member", "human")          # a person, neither storer nor admin
    reply(env, root, "hi", headers=olive)
    r = run(env, "/secrets update DEER_API_KEY --access-add @scene", headers=olive)
    assert r.status_code == 403 and "whoever stored it, or a workspace's owner or admin" in r.json()["error"]["message"]
    assert run(env, "/secrets update DEER_API_KEY --access-add @scene", who="scene").status_code == 403
    # an agent over MCP is refused too, and nothing is posted
    text, err = call(env["client"], env["scene"], "create_post", thread=root,
                     blocks=["/secrets allow DEER_API_KEY @scene"])
    assert err and "ask_secret" in text, text
    assert access(env) == ["james"]
    # a member other sessions post through (the fallback @claude) is never given one
    conn = db.connect(env["data"] / "board.db")
    editor = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()["id"]
    conn.execute("INSERT INTO members (handle, name, kind, parent_id, session_id, created_at) "
                 "VALUES ('editor-ab', 'editor-ab', 'agent', ?, 'sess-ab', 0)", (editor,))
    for bad, says in (("/secrets update NOPE --access-add @scene", "no secret NOPE"),       # (refs.resolve's 404)
                      ("/secrets update DEER_API_KEY --access-add @nobody-here", "no member nobody-here"),
                      ("/secrets update DEER_API_KEY --access-add @editor", "never given a secret")):
        r = run(env, bad)
        assert r.status_code in (400, 404) and says in json.dumps(r.json()), (bad, r.text)
    assert access(env) == ["james"]                     # a refusal changes nothing, scene included


def test_a_posted_secrets_add_is_refused_so_a_value_is_never_posted(env):
    root = thread(env)
    r = reply(env, root, "/secrets add DEER_API_KEY sk-live-not-for-a-post")
    said = r.json()["error"]["message"]
    assert r.status_code == 400 and said.startswith("a secret's value goes in the vault, not a post: ")
    assert "sk-live" not in said                        # never repeated back
    conn = db.connect(env["data"] / "board.db")
    assert not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%sk-live%'").fetchone()
    text, err = call(env["client"], env["scene"], "create_post", thread=root,
                     blocks=["/secrets add DEER_API_KEY sk-live-not-for-a-post"])
    assert err and not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%sk-live%'").fetchone()
    # however its name is cased, a refused one keeps no post: its words may hold the value (MB-718)
    for name in ("/Secrets", "/SECRETS"):
        r = reply(env, root, f"{name} add DEER_API_KEY sk-live-not-for-a-post")
        assert r.status_code == 400 and "sk-live" not in r.text, (name, r.text)
    assert not conn.execute("SELECT 1 FROM messages WHERE body LIKE '%sk-live%'").fetchone()


def test_an_agents_pointer_is_posted_and_anything_else_refused(env):
    """An agent's node takes a value out of its post and stores it (store_secret), then posts the pointer in its
    place (thread 7431 [13773]): posted as written once the agent may use it; changing who may is still people's."""
    app = stored(env)
    root = thread(env)
    text = "/secrets add DEER_API_KEY pointman://secret/DEER_API_KEY"
    said, err = call(env["client"], env["scene"], "create_post", thread=root, blocks=[text])
    assert err and "that you may use" in said                         # not on its list yet
    assert give(env, "scene", app).status_code == 200
    said, err = call(env["client"], env["scene"], "create_post", thread=root, blocks=[text])
    assert not err and line(said, "id").startswith("post_"), said
    conn = db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT m.handle FROM messages x JOIN members m ON m.id = x.author_id WHERE x.body = ?",
                        (text,)).fetchone()["handle"] == "scene"
    said, err = call(env["client"], env["scene"], "create_post", thread=root,
                     blocks=["/secrets allow DEER_API_KEY @editor"])
    assert err and "a person's" in said and "ask_secret" in said, said


def test_update_secret_gives_it_with_no_post(env):
    app = stored(env)
    r = give(env, "scene", env["scene"])                                   # people's alone: an agent asks instead
    assert r.status_code == 403 and "for people" in r.json()["error"]["message"], r.text
    assert give(env, "nobody-here", app).status_code == 404
    r = give(env, "scene", app)
    assert r.status_code == 200 and handles(r.json(), r.json()["secret"]["access"]) == ["james", "scene"]
    r = give(env, "scene", app)                                             # again: no change
    assert handles(r.json(), r.json()["secret"]["access"]) == ["james", "scene"]
    olive = make_token(env["data"], "olive", "member", "human")
    assert give(env, "editor", olive).status_code == 403
