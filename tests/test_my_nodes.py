"""A device adds a machine (machines.py, POST /v1/me/machines, MyMachineService; platformer, thread 9927 [11657]): the
Mac app's node gets a token of its own, bound to a machine core makes for the person, never one someone else has."""

from messageboard.server import db
from tests import sealing
from tests.test_server import make_token
from tests.test_terminals import core, device, device_key, pair_from, rows  # noqa: F401  (core: a fixture)


ME = "/v1/me"
WS = "/v1/workspaces/ws_1"


def add(c, headers, name):
    return c.post(f"{ME}/machines", headers=headers, json={"myMachine": {"machine": {"name": name}}})


def mine(c, headers) -> list[str]:
    """The machines `headers`' person added, by name, oldest first."""
    r = c.get(f"{ME}/machines", headers=headers)
    assert r.status_code == 200, r.text
    return [m["machine"]["name"] for m in r.json().get("myMachines", [])]


def audited(c, headers, action) -> list[dict]:
    """The workspace's audit events of this action, each with `by` as its member's handle (from Linked)."""
    got = c.get(f"{WS}/auditEvents", headers=headers, params={"limit": 200}).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**a, "by": handles.get(a.get("by", {}).get("id"))} for a in got["auditEvents"] if a["action"] == action]


def made(c, headers, name) -> dict:
    """A new machine's node token, as headers."""
    r = add(c, headers, name)
    assert r.status_code == 201, r.text
    return {"Authorization": f"Bearer {r.json()['token']}"}


def code(r) -> tuple[int, str]:
    return r.status_code, r.json()["error"]["code"]


def write(core, sql, args=()):
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute(sql, args)
    finally:
        cx.close()


def test_a_device_adds_a_machine_bound_to_its_node_token(core):
    c, james = core["c"], core["james"]
    r = add(c, james, "james-mbp")
    assert r.status_code == 201, r.text
    out = r.json()
    assert out["myMachine"]["machine"]["name"] == "james-mbp" and out["token"].startswith("mb_")
    assert set(out) == {"token", "myMachine"}
    node = {"Authorization": f"Bearer {out['token']}"}
    # a node's token (role daemon, kind node) of the machine's own member, a robot (EXT-83), bound to it from the start
    t = rows(core, """SELECT t.id, t.role, t.kind, t.name, m.handle, m.kind AS member_kind, mc.name AS machine
                      FROM tokens t JOIN members m ON m.id = t.member_id JOIN node_machines n ON n.token_id = t.id
                      JOIN machines mc ON mc.id = n.machine_id
                      WHERE t.name = 'james-mbp'""")
    assert [(x["role"], x["kind"], x["handle"], x["member_kind"], x["machine"]) for x in t] == \
        [("daemon", "node", "james-mbp", "robot", "james-mbp")]
    me = c.get(ME, headers=node).json()["me"]
    assert me["handle"] == "james-mbp" and me["kind"] == "KIND_ROBOT" and me["workspaces"][0]["role"] == "ROLE_AGENT"
    # the machine is James's: listed with the app that added it
    app = c.get(ME, headers=james).json()["me"]["app"]["id"]
    listed = c.get(f"{ME}/machines", headers=james).json()["myMachines"]
    assert [(m["machine"]["name"], m["app"]) for m in listed] == [("james-mbp", {"id": app})] and listed[0]["createdAt"]
    assert mine(c, core["editor"]) == []
    # audited, with the app that asked
    audit = audited(c, james, "node.token.create")
    assert len(audit) == 1 and audit[0]["target"] == {"machine": out["myMachine"]["machine"]} \
        and audit[0]["app"] == {"id": app}
    assert audit[0]["by"] == "james" and audit[0]["detail"]["app"] == app
    # it does a node's work for its machine
    assert c.post("/v1/node/agent/resident", headers=node, json={"machine": "james-mbp", "sessions": []}).status_code == 200
    assert c.post("/v1/node/agent/heartbeat", headers=node, json={"info": {"hostname": "james-mbp"}}).status_code == 200


def test_its_binding_holds_whatever_node_binding_says(core, monkeypatch):
    """MB_NODE_BINDING unset (log) lets an old node token speak for another machine, audited; a device's never."""
    monkeypatch.delenv("MB_NODE_BINDING", raising=False)
    c = core["c"]
    node = made(c, core["james"], "james-mbp")
    for path, body in (("/v1/node/agent/resident", {"machine": "studio", "sessions": [{"handle": "scene", "state": "idle"}]}),
                       ("/v1/node/agent/machine-key", {"machine": "studio",
                                                       "public_key": sealing.public_key(sealing.new_key())})):
        r = c.request("POST" if path.endswith("resident") else "PUT", path, headers=node, json=body)
        assert r.status_code == 403 and "james-mbp" in r.text, (path, r.text)
    assert c.post("/v1/node/requests/claim", headers=node, json={"kinds": ["agent.wake"], "machine": "studio"}
                  ).status_code == 403
    # the old one still may (log mode), as before
    assert c.post("/v1/node/agent/resident", headers=core["mac"], json={"machine": "elsewhere", "sessions": []}
                  ).status_code == 200


def test_only_a_members_device_adds_one(core):
    c = core["c"]
    # a token made over the API isn't a device's, nor one paired from it, nor an agent's or a node's
    admin = make_token(core["data"], "agent-toml", "admin", "human")
    write(core, "UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') WHERE name = 'agent-toml'")
    laundered = pair_from(c, admin, "laundered")
    for who in (core["editor"], admin, laundered, core["scene"], core["mac"]):
        assert code(add(c, who, "sneaky")) == (403, "forbidden")
    # a guest's device neither
    guest = make_token(core["data"], "gina", "member", "human")
    device(core["data"], "gina")
    write(core, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members WHERE handle = 'gina')")
    r = add(c, guest, "gina-mbp")
    assert code(r) == (403, "forbidden") and "guest" in r.text
    # and a node token can't make another
    node = made(c, core["james"], "james-mbp")
    assert code(add(c, node, "james-mbp-2")) == (403, "forbidden")
    assert not rows(core, "SELECT 1 FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id WHERE mc.name <> 'james-mbp'")
    # a device of a member who isn't an owner may
    device(core["data"], "editor")
    assert add(c, core["editor"], "editor-pc").status_code == 201


def test_a_name_any_machine_has_is_refused(core):
    c, james = core["c"], core["james"]
    device(core["data"], "editor")
    made(c, core["editor"], "editor-pc")
    # another person's machine (any case); studio, where the fixture's node runs scene; a member's handle; a
    # token's name; a machine whose node pinned devices, or that agents ran on
    write(core, """WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('render-1', 0) RETURNING id)
                   INSERT INTO machine_devices (machine_id, devices, updated_at) SELECT id, '[]', 0 FROM mc""")
    write(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('old-mini', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET spawned_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    for name in ("editor-pc", "EDITOR-PC", "studio", "scene", "mac", "render-1", "old-mini"):
        r = add(c, james, name)
        assert code(r) == (409, "machine_exists"), (name, r.text)
    # names a node can't have
    for name in ("all", "ALL", "has space", "x" * 33, "", "café", "a/b"):
        assert code(add(c, james, name)) == (422, "invalid_request"), name
    assert mine(c, james) == []
    assert rows(core, "SELECT mc.name AS machine FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id") == [
        {"machine": "editor-pc"}]


def test_the_token_never_reads_or_posts_as_its_person(core):
    c, james = core["c"], core["james"]
    node = made(c, james, "james-mbp")
    thread = core["thread"]
    general = next(ch["id"] for ch in c.get(f"{WS}/channels", headers=james).json()["channels"]
                   if ch.get("name") == "general")
    dm = c.post(f"{WS}/dms:open", headers=james, json={"members": [{"name": "editor"}]})
    assert dm.status_code == 200, dm.text
    dm_id = dm.json()["channel"]["id"]
    secret = c.post(f"{WS}/threads", headers=james,
                    json={"channel": {"id": dm_id}, "title": "Pay", "blocks": [{"text": {"markdown": "between us"}}]})
    assert secret.status_code == 201, secret.text
    secret_id = secret.json()["thread"]["id"]
    secret_n = int(secret_id.split("_")[1])
    # the apps' routes: it reads them as its machine (MB-549), never as James, so his DM isn't there; it writes none
    chans = c.get(f"{WS}/channels", headers=node)
    assert chans.status_code == 200 and dm_id not in [ch["id"] for ch in chans.json()["channels"]]
    assert c.get(f"{WS}/posts", headers=node, params={"thread": thread}).status_code == 200
    assert c.get(f"{WS}/posts", headers=node, params={"thread": secret_id}).status_code == 404
    words = [{"text": {"markdown": "as James?"}}]
    for method, path, body in (("POST", f"{WS}/posts", {"thread": {"id": thread}, "blocks": words}),
                               ("POST", f"{WS}/threads", {"channel": {"id": general}, "title": "x", "blocks": words}),
                               ("POST", f"{ME}/pairings", {"pairing": {"name": "a phone"}}),
                               ("POST", f"{ME}/devices", {"device": {"name": "x", "key": device_key()[1],
                                                                     "kind": "KIND_DESKTOP"}}),
                               ("GET", f"{ME}/machines", None), ("GET", f"{ME}/apps", None)):
        r = c.request(method, path, headers=node, json=body)
        assert r.status_code == 403, (method, path, r.text)
    # a node's own routes answer only as its machine: James's DM isn't there, and what it posts is the machine's
    assert c.get(f"/v1/node/messages/{secret_n}", headers=node).status_code == 404
    posted = c.post(f"/v1/node/channels/{int(general.split('_')[1])}/messages", headers=node,
                    json={"body": "rendered"})
    assert posted.status_code == 200 and posted.json()["author"]["handle"] == "james-mbp"
    assert not rows(core, """SELECT 1 FROM messages m JOIN members a ON a.id = m.author_id
                             WHERE a.handle = 'james' AND m.body IN ('as James?', 'rendered')""")


def test_removing_a_machine_revokes_its_token_and_what_it_made(core):
    c, james = core["c"], core["james"]
    node = made(c, james, "james-mbp")
    # its key for secrets, its own device key (let in by James's phone), and a device it pinned
    assert c.put("/v1/node/agent/machine-key", headers=node,
                 json={"machine": "james-mbp", "public_key": sealing.public_key(sealing.new_key())}).status_code == 200
    _, key = device_key()
    r = c.post("/v1/node/devices", headers=node, json={"name": "james-mbp", "key": key})
    assert r.status_code == 201, r.text
    assert c.post("/v1/node/agent/heartbeat", headers=node, json={"info": {"devices": ["1A2B-3C4D-5E6F-7A8B"]}}
                  ).status_code == 200
    token_id = rows(core, """SELECT token_id FROM owned_machines
                             WHERE machine_id = (SELECT id FROM machines WHERE name = 'james-mbp')""")[0]["token_id"]
    for table in ("machine_keys", "machine_devices"):
        assert rows(core, f"SELECT 1 FROM {table} WHERE machine_id = (SELECT id FROM machines WHERE name = 'james-mbp')"), table
    assert rows(core, "SELECT 1 FROM devices WHERE token_id = ? AND kind = 'machine'", (token_id,))

    # only from a device's app, and only your own
    device(core["data"], "editor")
    assert c.delete(f"{ME}/machines/james-mbp", headers=core["editor"]).status_code == 404
    admin = make_token(core["data"], "agent-toml", "admin", "human")
    write(core, "UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') WHERE name = 'agent-toml'")
    assert code(c.delete(f"{ME}/machines/james-mbp", headers=admin)) == (403, "forbidden")
    assert c.get(ME, headers=node).status_code == 200

    (its,) = [m["machine"] for m in c.get(f"{ME}/machines", headers=james).json()["myMachines"]]
    r = c.delete(f"{ME}/machines/james-mbp", headers=james)
    assert r.status_code == 200 and r.json() == {}, r.text
    # the token stops at once, and what it made the machine's goes with it
    assert c.get(ME, headers=node).status_code == 401
    assert c.post("/v1/node/agent/heartbeat", headers=node, json={"info": {}}).status_code == 401
    assert not rows(core, "SELECT 1 FROM tokens WHERE id = ?", (token_id,))
    assert not rows(core, "SELECT 1 FROM node_machines WHERE token_id = ?", (token_id,))
    assert not rows(core, "SELECT 1 FROM devices WHERE kind = 'machine' AND name = 'james-mbp'")
    for table in ("machine_keys", "machine_devices"):
        assert not rows(core, f"SELECT 1 FROM {table} WHERE machine_id = (SELECT id FROM machines WHERE name = 'james-mbp')"), table
    assert mine(c, james) == []
    assert c.delete(f"{ME}/machines/james-mbp", headers=james).status_code == 404
    audit = audited(c, james, "node.token.revoke")
    assert len(audit) == 1 and audit[0]["target"] == {"machine": its} and audit[0]["by"] == "james"

    # its name stays James's: nobody else takes it, and he can add it again (the same Mac, set up again)
    assert code(add(c, core["editor"], "james-mbp")) == (409, "machine_exists")
    again = made(c, james, "james-mbp")
    assert c.post("/v1/node/agent/resident", headers=again, json={"machine": "james-mbp", "sessions": []}).status_code == 200
    assert len(rows(core, "SELECT 1 FROM members WHERE handle = 'james-mbp'")) == 1
    assert mine(c, james) == ["james-mbp"]


def test_five_machines_each_at_most(core):
    c, james = core["c"], core["james"]
    for n in range(5):
        made(c, james, f"box-{n}")
    r = add(c, james, "box-5")
    assert code(r) == (409, "machine_limit"), r.text
    # one removed makes room; someone else has their own five
    assert c.delete(f"{ME}/machines/box-0", headers=james).status_code == 200
    made(c, james, "box-5")
    device(core["data"], "editor")
    made(c, core["editor"], "editor-pc")
    assert len(mine(c, james)) == 5


def test_adding_machines_is_rate_limited(core):
    c, james = core["c"], core["james"]
    tries = [add(c, james, "studio").status_code for _ in range(11)]
    assert tries[:10] == [409] * 10 and tries[10] == 429


def test_the_routes_are_in_the_spec(core):
    paths = core["c"].get("/v1/openapi.json").json()["paths"]
    assert set(paths["/v1/me/machines"]) == {"post", "get"} and set(paths["/v1/me/machines/{machine.id}"]) == {"delete"}


def test_a_members_machine_keeps_their_settings_not_the_approvers(core):
    """shipwright's review ([11814]): a machine a member who isn't an owner added is theirs, even once an owner
    approved its key, so its node keeps their settings (person_config.owner_of)."""
    c, james = core["c"], core["james"]
    on_exit = "app.panes.terminal.on_exit"
    device(core["data"], "editor")
    node = made(c, core["editor"], "editor-pc")
    assert c.put("/v1/node/agent/machine-key", headers=node,
                 json={"machine": "editor-pc", "public_key": sealing.public_key(sealing.new_key())}).status_code == 200
    fp = next(k["fingerprint"] for k in c.get(f"{WS}/machines", headers=james).json()["machines"]
              if k["name"] == "editor-pc")
    r = c.post(f"{WS}/machines/editor-pc:approve", headers=james, json={"fingerprint": fp})
    assert r.status_code == 200, r.text
    (approver,) = r.json()["linked"]["members"]
    assert approver["handle"] == "james" \
        and r.json()["machine"]["approvedBy"] == {"id": approver["id"], "name": "james"}
    assert c.patch(f"{ME}/config", headers=core["editor"], json={"version": 0, "values": {on_exit: "retry"}}
                   ).status_code == 200
    assert c.get("/v1/node/config", headers=node).json()["values"][on_exit] == "retry"
    r = c.put("/v1/node/config", headers=node, json={"version": 1, "values": {on_exit: "close"}})
    assert r.status_code == 200 and r.json()["updated_by"] == "editor", r.text
    assert on_exit not in c.get(f"{ME}/config", headers=james).json()["config"].get("values", {})
