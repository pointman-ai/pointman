"""The vault's calls from secrets_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1 routes.
A person stores a version from an app and seals it there; who may use an item changes by adding and taking away;
an item is revealed only to the app that asks. Never a value: names, holders, machines and sealed copies only. An
agent asks for a secret, gives up access and revokes what it stored (ask_secret, revoke_secret: TYPES-7)."""

import json

from messageboard.server import db, names
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_secret_reveal import NAME, hello, in_background, signed, vault  # noqa: F401  (vault: a fixture)
from tests.test_sign_ins import claim, finish, setup
from tests.test_terminals import core, next_of, stream  # noqa: F401  (core: a fixture)
from tests.test_typed_permissions import ask_of, newest
from tests.test_v1 import app_token, text_of

NEXT = "/v1/workspaces/ws_1"


def machines(env):
    conn = db.connect(env["data"] / "board.db")
    for machine in ("studio", "nixos"):
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, ?, 'mac', 0, ?)", (names.machine_number(conn, machine), f"age1{machine}", f"age1{machine}"))
    return conn


def machine(conn, name: str) -> dict:
    """A MachineRef as an answer gives it: both halves."""
    return {"id": f"machine_{names.machine_number(conn, name, make=False)}", "name": name}


def test_a_secret_stored_sealed_shared_and_revoked_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    app = app_token(env["data"], "james", "iphone")
    conn = machines(env)
    r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY/versions", headers=app, json={"access": [{"name": "scene"}]})
    assert r.status_code == 201, r.text
    made = r.json()
    version = made["secretVersion"]
    assert version["id"].startswith("sec_") and version["secret"]["name"] == "GRAFANA_API_KEY"
    assert version["secret"]["id"].startswith("secret_")
    assert version["version"] == 1 and version["status"] == "STATUS_READING"
    assert made["sealTo"] == [{"machine": machine(conn, "nixos"), "key": "age1nixos"},
                              {"machine": machine(conn, "studio"), "key": "age1studio"}]
    assert c.post(f"{NEXT}/secrets/X/versions", headers=scene, json={}).status_code == 403    # a person's, in an app

    seals = {"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED-studio"},
                       {"machine": {"name": "nixos"}, "sealed": "SEALED-nixos"}]}
    url = f"{NEXT}/secrets/GRAFANA_API_KEY/versions/{version['id']}:seal"
    assert c.post(url, headers=scene, json=seals).status_code == 403
    assert c.post(f"{NEXT}/secrets/OTHER/versions/{version['id']}:seal", headers=app,
                  json=seals).status_code == 404                                   # the version is another item's
    r = c.post(url, headers=app, json=seals)
    assert r.status_code == 200, r.text
    secret = r.json()["secret"]
    handles = {m["id"]: m["handle"] for m in r.json()["linked"]["members"]}
    assert secret["name"] == "GRAFANA_API_KEY" and secret["kind"] == "KIND_VALUE" and secret["version"] == 1
    assert secret["id"] == version["secret"]["id"]
    assert [(handles[m["id"]], m["name"]) for m in secret["access"]] == [("james", "james"), ("scene", "scene")]
    assert secret["machines"] == [machine(conn, "nixos"), machine(conn, "studio")]
    assert secret["versions"][0]["status"] == "STATUS_READY"
    assert secret["log"][0]["action"] == "ACTION_STORED"
    assert c.post(url, headers=app, json=seals).status_code == 409                 # once
    assert "SEALED" not in json.dumps(secret)                                      # never a sealed copy back

    # read: people see every item; an agent, those it may use
    listed = c.get(f"{NEXT}/secrets", headers=james)
    assert listed.status_code == 200, listed.text
    assert [s["name"] for s in listed.json()["secrets"]] == ["GRAFANA_API_KEY"]
    got = c.get(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=scene, params={"logLimit": 1})
    assert got.status_code == 200 and len(got.json()["secret"]["log"]) == 1, got.text
    # who may use it: taken away and added back, by id or handle
    scene_id = next(k for k, h in handles.items() if h == "scene")
    r = c.patch(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=app, json={"accessRemove": [{"id": scene_id}]})
    assert r.status_code == 200, r.text
    assert [m["id"] for m in r.json()["secret"]["access"]] != [] and scene_id not in str(r.json()["secret"]["access"])
    assert c.get(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=scene).status_code == 404   # an agent off its list
    assert c.get(f"{NEXT}/secrets", headers=scene).json().get("secrets", []) == []
    r = c.patch(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=app, json={"accessAdd": [{"name": "scene"}]})
    assert scene_id in str(r.json()["secret"]["access"])
    assert c.patch(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=scene,
                   json={"accessAdd": [{"name": "editor"}]}).status_code == 403
    assert c.patch(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=app,
                   json={"accessAdd": [{"name": "nobody"}]}).status_code == 404

    # revoked: nothing can use it
    assert c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:revoke", headers=scene).status_code == 403
    r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:revoke", headers=app)
    assert r.status_code == 200 and r.json() == {}, r.text                       # saved nowhere as a file
    assert c.get(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=james).status_code == 404
    assert not conn.execute("SELECT 1 FROM secret_seals").fetchone()


def test_the_vault_listed_a_page_at_a_time(env):  # noqa: F811
    c, james = env["client"], env["james"]
    app = app_token(env["data"], "james", "iphone")
    machines(env)
    for name in ("A_KEY", "B_KEY", "C_KEY"):
        made = c.post(f"{NEXT}/secrets/{name}/versions", headers=app, json={}).json()["secretVersion"]
        c.post(f"{NEXT}/secrets/{name}/versions/{made['id']}:seal", headers=app,
               json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"}]})
    every = [s["name"] for s in c.get(f"{NEXT}/secrets", headers=james).json()["secrets"]]
    first = c.get(f"{NEXT}/secrets", headers=james, params={"limit": 2}).json()
    assert [s["name"] for s in first["secrets"]] == every[:2] and first["page"]["next"] == every[1]
    rest = c.get(f"{NEXT}/secrets", headers=james, params={"after": first["page"]["next"]}).json()
    assert [s["name"] for s in rest["secrets"]] == every[2:] and "page" not in rest
    assert c.get(f"{NEXT}/secrets", headers=james, params={"after": "NOPE"}).status_code == 422


def test_what_the_typed_vault_routes_refuse(env):  # noqa: F811
    c = env["client"]
    app = app_token(env["data"], "james", "iphone")
    machines(env)
    for path, body, field in ((f"{NEXT}/secrets/-bad/versions", {}, "secret"),
                              (f"{NEXT}/secrets/K/versions", {"note": "x" * 301}, "note"),
                              (f"{NEXT}/secrets/K/versions", {"expiresIn": "0s"}, "expires_in"),
                              (f"{NEXT}/secrets/K/versions", {"expiresIn": f"{366 * 86400}s"}, "expires_in"),
                              (f"{NEXT}/secrets/K/versions/sec_1:seal", {"seals": []}, "seals"),
                              (f"{NEXT}/secrets/K/versions/sec_1:seal", {"seals": [{"machine": {"name": "studio"}}]}, "seals")):
        r = c.post(path, headers=app, json=body)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"].startswith(field), (body, r.text)
    assert c.post(f"{NEXT}/secrets/K/versions", headers=app, json={"name": "K"}).status_code == 400   # the path names it
    r = c.post(f"{NEXT}/secrets/K/versions", headers=app, json={"expiresIn": "3600s", "thread": {"id": "thr_99999"}})
    assert r.status_code == 404                                                     # /v1's own check


def test_an_item_revealed_to_the_app_through_the_typed_route(vault):  # noqa: F811
    c, james, v = vault["c"], vault["james"], vault
    url = f"{NEXT}/secrets/{NAME}:reveal"
    assert c.post(url, headers=v["scene"], json={"signed": signed(v)}).status_code == 403   # a person's
    assert c.post(url, headers=james, json={}).status_code == 422                           # always signed
    with stream(c, v["tokens"]["laptop"], hello("laptop")) as laptop:
        body = signed(v)
        t, out = in_background(lambda: c.post(url, headers=james, json={"signed": body}))
        cmd = next_of(laptop, "command")
        assert cmd["kind"] == "secret.reveal" and cmd["params"]["signed"] == body             # unchanged
        laptop.send_json({"t": "call", "id": cmd["id"], "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                          "body": {"status": "done", "result": {"sealed": "sealed-to-the-app"}}})
        t.join(15)
        r = out["r"]
        assert r.status_code == 200 and r.json()["sealed"] == "sealed-to-the-app", r.text
        assert r.json()["machine"]["name"] == "laptop" and r.json()["machine"]["id"].startswith("machine_")


def test_a_sign_in_read_and_answered_through_the_typed_routes(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    _, app = setup(env)
    r = c.post(f"{NEXT}/signIns", json={"extension": {"id": "rota"}, "nodes": [{"name": "studio"}], "form": "claude"},
               headers=app)
    assert r.status_code == 201, r.text
    s = r.json()["signIn"]["id"]
    start = claim(c, mac, "credential.sign_in")
    finish(c, mac, start, {"url": "https://claude.ai/oauth?x=1", "prompt": "Paste the code", "item": "rota.work"})
    r = c.get(f"{NEXT}/signIns/{s}", headers=app)
    assert r.status_code == 200, r.text
    got = r.json()["signIn"]
    assert got["id"] == s and got["state"] == "STATE_CODE" and got["secret"]["name"] == "rota.work"
    assert got["url"] == "https://claude.ai/oauth?x=1" and got["job"]["id"].startswith("job_")
    url = f"{NEXT}/signIns/{s}:answer"
    assert c.post(url, headers=env["scene"], json={"code": "abc-123"}).status_code == 403    # a person's
    assert c.post(url, headers=app, json={"code": ""}).status_code == 422
    r = c.post(url, headers=app, json={"code": "abc-123"})
    assert r.status_code == 200 and r.json()["signIn"]["state"] == "STATE_STORING", r.text
    assert c.post(url, headers=app, json={"code": "again"}).status_code == 409
    assert c.get(f"{NEXT}/signIns/sgn_99999", headers=app).status_code == 404
    # its node takes the code, once, so none outlives this test (core keeps them in memory: typespeople, [19825])
    claim(c, mac, "credential.code")
    assert c.get(f"/v1/node/sign-ins/{s}/code", params={"machine": "studio"}, headers=mac).json() == {
        "code": "abc-123"}


def stored(env, name, access=()):
    """`name` stored by James from the app and sealed to studio, for him and `access`."""
    c, app = env["client"], app_token(env["data"], "james", "iphone")
    made = c.post(f"{NEXT}/secrets/{name}/versions", headers=app,
                  json={"access": [{"name": h} for h in access]}).json()["secretVersion"]
    r = c.post(f"{NEXT}/secrets/{name}/versions/{made['id']}:seal", headers=app,
               json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"}]})
    assert r.status_code == 200, r.text
    return app


def access(env, name) -> list[str]:
    r = env["client"].get(f"{NEXT}/secrets/{name}", headers=env["james"])
    handles = {m["id"]: m["handle"] for m in r.json()["linked"]["members"]}
    return [handles[m["id"]] for m in r.json()["secret"]["access"]]


def test_an_agent_gives_up_access_and_revokes_what_it_stored(env):  # noqa: F811
    c, scene, editor = env["client"], env["scene"], env["editor"]   # (both agents here)
    machines(env)
    app = stored(env, "GRAFANA_API_KEY", access=["scene", "editor"])
    url = f"{NEXT}/secrets/GRAFANA_API_KEY:revoke"
    # the whole item: only whoever stored it first
    r = c.post(url, headers=scene)
    assert r.status_code == 403 and "only @james (who stored it)" in r.json()["error"]["message"], r.text
    # one member's: anyone with access takes another's away, never the storer's; anyone gives up their own
    assert c.post(url, headers=scene, json={"member": {"name": "james"}}).json()["error"]["message"] == \
        "@james stored GRAFANA_API_KEY: revoke it instead"
    assert c.post(url, headers=scene, json={"member": {"name": "nobody"}}).status_code == 404
    r = c.post(url, headers=scene, json={"member": {"name": "editor"}})
    assert r.status_code == 200 and r.json() == {}, r.text
    assert access(env, "GRAFANA_API_KEY") == ["james", "scene"]
    assert c.post(url, headers=editor, json={"member": {"name": "scene"}}).status_code == 404   # it can't see it now
    scene_id = c.get("/v1/me", headers=scene).json()["me"]["id"]
    assert c.post(url, headers=scene, json={"member": {"id": scene_id}}).status_code == 200
    assert access(env, "GRAFANA_API_KEY") == ["james"]

    # an agent revokes all of what it stored: nothing can use it, and it says where it was saved
    stored(env, "SCENE_KEY")
    sql = db.connect(env["data"] / "board.db")
    sql.execute("UPDATE vault_items SET created_by = (SELECT id FROM members WHERE handle = 'scene') "
                "WHERE name = 'SCENE_KEY'")
    sql.execute("INSERT INTO vault_log (item_id, action, member_id, machine_id, detail, at) VALUES ((SELECT id FROM "
                "vault_items WHERE name = 'SCENE_KEY'), 'saved', NULL, ?, '~/a/.env', 0)",
                (names.machine_number(sql, "studio"),))
    r = c.post(f"{NEXT}/secrets/SCENE_KEY:revoke", headers=scene)
    assert r.status_code == 200 and r.json() == {"saved": ["~/a/.env on studio"]}, r.text
    assert c.get(f"{NEXT}/secrets/SCENE_KEY", headers=env["james"]).status_code == 404
    # a person in an app still revokes as before: whoever stored it, or an owner or admin
    assert c.post(url, headers=app).status_code == 200
    assert c.get(f"{NEXT}/secrets/GRAFANA_API_KEY", headers=env["james"]).status_code == 404


def test_an_agent_asks_for_a_secret_through_the_typed_route(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    machines(env)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Dashboards", "body": "@scene build the Grafana board"}, headers=james).json()["id"]
    ask = {"why": "to read the dashboards", "thread": {"id": f"thr_{root}"}}
    r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:ask", headers=scene, json=ask)
    assert r.status_code == 200, r.text
    post = r.json()["post"]["id"]
    assert r.json() == {"post": {"id": post}}                            # (not in the vault yet)
    card = newest(c, james, f"thr_{root}")
    assert card["id"] == post and card["author"]["id"] == c.get("/v1/me", headers=scene).json()["me"]["id"]
    assert ask_of(card)["secret"]["name"] == "GRAFANA_API_KEY" and ask_of(card)["state"] == "STATE_OPEN"
    # one in the vault already asks whoever stored it to let it use it; one it has is refused
    app = stored(env, "DEER_API_KEY")
    r = c.post(f"{NEXT}/secrets/DEER_API_KEY:ask", headers=scene, json=ask)
    assert r.status_code == 200 and r.json()["stored"] is True, r.text
    assert text_of(newest(c, james, f"thr_{root}")).startswith("@james may I use **DEER_API_KEY**?")
    c.patch(f"{NEXT}/secrets/DEER_API_KEY", headers=app, json={"accessAdd": [{"name": "scene"}]})
    r = c.post(f"{NEXT}/secrets/DEER_API_KEY:ask", headers=scene, json=ask)
    assert r.status_code == 400 and "you have DEER_API_KEY already" in r.json()["error"]["message"]
    # an agent's, not a person's
    for who in (app, james):
        r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:ask", headers=who, json=ask)
        assert r.status_code == 403 and "for agents" in r.json()["error"]["message"], r.text
    for body, field in (({**ask, "why": ""}, "why"), ({**ask, "why": "x" * 301}, "why"), ({"why": "x"}, "thread")):
        r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:ask", headers=scene, json=body)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (body, r.text)
    assert c.post(f"{NEXT}/secrets/-bad:ask", headers=scene, json=ask).status_code == 422


def test_the_answer_says_only_what_was_typed_in_its_own_form(env):  # noqa: F811
    """MB-935 (cairn, thread 649 [76910]): the stored reply is the person's post, so it says the "When to use" typed in
    the form that answered: never a note the item kept from an agent's failed store, or from a try that wasn't sealed."""
    c, james, scene = env["client"], env["james"], env["scene"]
    machines(env)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Keys", "body": "@scene add the keys"}, headers=james).json()["id"]
    app = app_token(env["data"], "james", "iphone")
    ask = {"why": "to deploy", "thread": {"id": f"thr_{root}"}}
    sql = db.connect(env["data"] / "board.db")

    def stored(name: str, tries: list[dict]) -> str:
        """The answer's reply, once the last of `tries` (each a store's note, if any) is sealed."""
        assert c.post(f"{NEXT}/secrets/{name}:ask", headers=scene, json=ask).status_code == 200
        card = newest(c, james, f"thr_{root}")["id"]
        for body in tries:
            made = c.post(f"{NEXT}/secrets/{name}/versions", headers=app,
                          json={"request": {"id": card}, **body}).json()["secretVersion"]
        r = c.post(f"{NEXT}/secrets/{name}/versions/{made['id']}:seal", headers=app,
                   json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"},
                                   {"machine": {"name": "nixos"}, "sealed": "N"}]})
        assert r.status_code == 200, r.text
        return sql.execute("SELECT body FROM messages WHERE reply_to = ? ORDER BY id DESC LIMIT 1",
                           (int(card.split("_")[1]),)).fetchone()[0]

    said = "@scene **{}** is in the vault for you: save_secret or use_secret it by name."
    assert stored("KEY_A", [{"note": "deploys only"}]) == said.format("KEY_A") + "\n\nWhen to use it: deploys only"
    # a first try that wasn't sealed, then its note cleared
    assert stored("KEY_B", [{"note": "never mind"}, {}]) == said.format("KEY_B")
    # an agent's store that failed left the item, its note and james on its list
    from messageboard.server import board, vault
    with db.transaction(sql):
        ids = {h: board.member_by_handle(sql, h)["id"] for h in ("scene", "james")}
        vault.store(sql, name="KEY_C", member_id=ids["scene"], machine="studio", grant=[ids["james"]], hours=None,
                    note="ask @editor first", channel_id=None, thread_id=None, title=None, text="")
    assert stored("KEY_C", [{}]) == said.format("KEY_C")


def test_an_agent_asks_for_a_login_by_the_values_it_needs(env):  # noqa: F811
    """MB-926 (James, thread 40337 [56910]): an agent that needs a login names its values in `fields`. They're kept on
    the card (`secret_request.fields`, and the Ask's), the form's first rows; names are a form's, each once, at most
    12, `plain` and `optional` only when said. The person's store answers it as any other's."""
    c, james, scene = env["client"], env["james"], env["scene"]
    machines(env)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Spark", "body": "@scene test the sign-in"}, headers=james).json()["id"]
    fields = [{"name": "URL", "title": "Sign-in page", "plain": True}, {"name": "EMAIL", "plain": True},
              {"name": "PASSWORD"}, {"name": "OTP_SEED", "optional": True}]
    ask = {"why": "to sign in to the demo", "thread": {"id": f"thr_{root}"}, "fields": fields}
    r = c.post(f"{NEXT}/secrets/browser.spark-prod-demo:ask", headers=scene, json={**ask, "title": "Spark demo login"})
    assert r.status_code == 200, r.text
    card = newest(c, james, f"thr_{root}")
    assert ask_of(card)["secret"] == {"name": "browser.spark-prod-demo", "why": "to sign in to the demo",
                                      "fields": fields, "title": "Spark demo login"}, \
        "hidden and required unless said (false is left out)"
    assert text_of(card).startswith("@james I need **browser.spark-prod-demo** (URL, EMAIL, PASSWORD, OTP_SEED):")
    meta = db.loads(db.connect(env["data"] / "board.db").execute(
        "SELECT meta FROM messages WHERE id = ?", (int(card["id"].split("_")[1]),)).fetchone()[0], {})
    from messageboard.server import secret_requests
    assert secret_requests.out(meta)["fields"] == [
        {"name": "URL", "title": "Sign-in page", "plain": True, "optional": False},
        {"name": "EMAIL", "plain": True, "optional": False}, {"name": "PASSWORD", "plain": False, "optional": False},
        {"name": "OTP_SEED", "plain": False, "optional": True}]
    # what the names may be: a form's, each once, at most 12
    for bad, status, said in (([{"name": "url"}], 422, None), ([{"name": "URL", "title": ""}], 422, None),
                              ([{"name": f"F{i}"} for i in range(13)], 422, None),
                              ([{"name": "URL"}, {"name": "URL"}], 400, "fields: URL appears twice")):
        r = c.post(f"{NEXT}/secrets/browser.other:ask", headers=scene, json={**ask, "fields": bad})
        assert r.status_code == status, (bad, r.text)
        assert said is None or said in r.json()["error"]["message"], r.text
    # its title is 1 to 80 characters (MB-935)
    for bad in ("", "x" * 81):
        r = c.post(f"{NEXT}/secrets/browser.other:ask", headers=scene, json={**ask, "title": bad})
        assert r.status_code == 422, r.text
    # one without fields or a title is as before: neither on its card
    r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY:ask", headers=scene, json={**ask, "fields": []})
    assert r.status_code == 200 and ask_of(newest(c, james, f"thr_{root}"))["secret"].keys() == {"name", "why"}, r.text

    # the person stores the record from the card: the asker's request is answered, as any other's
    app = app_token(env["data"], "james", "iphone")
    made = c.post(f"{NEXT}/secrets/browser.spark-prod-demo/versions", headers=app,
                  json={"request": {"id": card["id"]}, "note": "demo days only"}).json()["secretVersion"]
    r = c.post(f"{NEXT}/secrets/browser.spark-prod-demo/versions/{made['id']}:seal", headers=app,
               json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"}, {"machine": {"name": "nixos"},
                                                                                "sealed": "N"}]})
    assert r.status_code == 200, r.text
    got = c.get(f"{NEXT}/posts/{card['id']}", headers=james).json()["post"]
    assert ask_of(got)["state"] == "STATE_ANSWERED" and ask_of(got)["secret"]["fields"] == fields, got
    # a login for its extension isn't shared with the asker, as one added with /browser add isn't; the reply says so
    assert access(env, "browser.spark-prod-demo") == ["james"]
    sql = db.connect(env["data"] / "board.db")
    said = sql.execute("SELECT body FROM messages WHERE reply_to = ? ORDER BY id DESC LIMIT 1",
                       (int(card["id"].split("_")[1]),)).fetchone()[0]
    assert said == ("@scene **browser.spark-prod-demo** is in the vault for its extension: use it by its label "
                    "(browser.run's login). It isn't shared with you; ask_secret it again if you need the values "
                    "yourself.\n\nWhen to use it: demo days only"), said
    # asking again is the person's explicit yes: "Let @scene use it"
    r = c.post(f"{NEXT}/secrets/browser.spark-prod-demo:ask", headers=scene, json={**ask, "fields": []})
    assert r.status_code == 200 and r.json()["stored"] is True, r.text
    # an ask without fields still gives the asker the item
    plain = next(p for p in c.get(f"{NEXT}/posts", headers=james, params={"thread": f"thr_{root}", "limit": 20}
                                  ).json()["posts"] if "ask" in str(p.get("blocks")) and
                 ask_of(p)["secret"]["name"] == "GRAFANA_API_KEY")
    made = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY/versions", headers=app,
                  json={"request": {"id": plain["id"]}}).json()["secretVersion"]
    r = c.post(f"{NEXT}/secrets/GRAFANA_API_KEY/versions/{made['id']}:seal", headers=app,
               json={"seals": [{"machine": {"name": "studio"}, "sealed": "S"}, {"machine": {"name": "nixos"},
                                                                                "sealed": "N"}]})
    assert r.status_code == 200, r.text
    assert access(env, "GRAFANA_API_KEY") == ["james", "scene"]


def test_a_sign_in_starts_at_the_page_typed_and_may_sign_in_in_a_pane(env):  # noqa: F811
    """EXT-156: the form's Sign-in page goes to the node's `credential.sign_in` as `start` (https only), and an
    extension that answers with one of its panes gives the apps that pane, in place of a link; Save sends "save" as
    the code, and such a sign-in has 15 minutes."""
    c, mac = env["client"], env["mac"]
    _, app = setup(env)
    body = {"extension": {"id": "browser"}, "nodes": [{"name": "studio"}], "form": "login", "label": "spark",
            "start": "https://app.example/login?next=/"}
    r = c.post(f"{NEXT}/signIns", json=body, headers=app)
    assert r.status_code == 201, r.text
    s = r.json()["signIn"]["id"]
    job = claim(c, mac, "credential.sign_in")
    assert job["params"]["start"] == "https://app.example/login?next=/", job
    pane = {"open": "signin", "target": {"session": "bs-1"}}
    finish(c, mac, job, {"pane": pane, "prompt": "Sign in, then tap Save", "item": "browser.spark"})
    got = c.get(f"{NEXT}/signIns/{s}", headers=app).json()["signIn"]
    assert (got["state"], got["pane"], got["prompt"], got["secret"]["name"]) == (
        "STATE_CODE", pane, "Sign in, then tap Save", "browser.spark"), got
    assert "url" not in got
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE sign_ins SET created_at = created_at - 700 WHERE id = ?", (int(s.split("_")[1]),))
    conn.commit()
    assert c.get(f"{NEXT}/signIns/{s}", headers=app).json()["signIn"]["state"] == "STATE_CODE", "15 minutes, not 10"
    r = c.post(f"{NEXT}/signIns/{s}:answer", headers=app, json={"code": "save"})
    assert r.status_code == 200 and r.json()["signIn"]["state"] == "STATE_STORING", r.text
    code = claim(c, mac, "credential.code")
    assert c.get(f"/v1/node/sign-ins/{s}/code", params={"machine": "studio"}, headers=mac).json() == {"code": "save"}
    # done: the extension's line about what it kept goes to the apps with it
    kept = "The session was too big for the vault, so only app.example's cookies and storage were kept."
    finish(c, mac, code, {"item": "browser.spark", "version": 1, "note": kept})
    got = c.get(f"{NEXT}/signIns/{s}", headers=app).json()["signIn"]
    assert (got["state"], got["version"], got["note"]) == ("STATE_DONE", 1, kept), got
    # without a start, none goes to the node; only an https page is taken
    assert c.post(f"{NEXT}/signIns", json={**body, "start": None}, headers=app).status_code == 201
    assert "start" not in claim(c, mac, "credential.sign_in")["params"]
    for bad, status in (("http://app.example/login", 422), ("https://app.example/a b", 400), ("https:///x", 400)):
        r = c.post(f"{NEXT}/signIns", json={**body, "start": bad}, headers=app)
        assert r.status_code == status, (bad, r.text)
