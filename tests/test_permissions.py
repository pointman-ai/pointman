"""Permission rules in a machine's ~/.claude/settings.json (permissions.py, docs/dev/permissions.md; MB-335,
core's part): a request is a card in its channel; an owner approves it signed by their device, core checks
the signature and sends that machine's node permission.add with it unchanged, and the node's answer
marks the card and tells whoever asked."""

import json
import threading
import time

import pytest

from messageboard.server import board, db
from messageboard.server.v1 import permissions as v1permissions
from tests.test_approvals import machine
from tests.test_board import call
from tests.test_server import make_token
from tests.test_terminals import core, device_key, event, next_of, rows, sign, stream  # noqa: F401  (core: a fixture)
from tests.test_typed_mcp import line

NODE = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["permission.add", "permission.list"]}
APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "iPhone", "version": "2.0"}
RULE = "Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)"
FILE = "~/.claude/settings.json"
NEXT = "/v1/workspaces/ws_1"


def sql(core, statement, args=()):
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute(statement, args)
    finally:
        cx.close()


@pytest.fixture(autouse=True)
def studio(core):
    """studio, the machine every test here names, as core has heard of it (its node's report makes it, TYPES-19):
    {id, name}, as an answer names it."""
    return machine(core["data"], "studio")


def ask(core, who=None, **over):
    """scene (an agent on studio) asks for a rule in the channel: CreatePermission's answer. `over` gives fields in
    standard JSON (list=None leaves the list out: the one the rule's form says, MB-722)."""
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    body = {"rule": RULE, "list": "PERMISSION_LIST_ALLOW", "why": "the Mac's key stops asking (cc @editor)",
            "channel": {"id": core["channel"]}, **over}
    body = {k: v for k, v in body.items() if v is not None}
    return core["c"].post(f"{NEXT}/permissions", headers=who or core["scene"], json=body)


def a_device(core):
    """James's phone's key, registered (CreateDevice): (its private key, its fingerprint)."""
    k, public = device_key()
    r = core["c"].post("/v1/me/devices", headers=core["james"],
                       json={"device": {"label": "iPhone", "key": public, "kind": "KIND_MOBILE"}})
    assert r.status_code == 201, r.text
    return k, r.json()["device"]["fingerprint"]


def payload(perm, **over):
    return {"op": "permission.add", "ws": "ws_1", "machine": "studio", "request": perm["id"], "rule": perm["rule"],
            "list": perm["list"], "file": FILE, **over}


def finish(node, cmd, status, message):
    node.send_json({"t": "call", "id": cmd["id"], "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                    "body": {"status": status, "message": message}})
    assert next_of(node, "reply")["status"] == 200


LIST_WORDS = {"PERMISSION_LIST_ALLOW": "permissions.allow", "PERMISSION_LIST_ASK": "permissions.ask",
              "PERMISSION_LIST_DENY": "permissions.deny", "PERMISSION_LIST_AUTO_MODE_ALLOW": "autoMode.allow",
              "PERMISSION_LIST_AUTO_MODE_ENVIRONMENT": "autoMode.environment"}


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def signs(perm) -> dict:
    """What a device signs for a typed Permission (payload's fields): its card's words."""
    return {"id": perm["id"], "rule": perm["rule"], "list": LIST_WORDS[perm["list"]]}


def handle(answer, member) -> str:
    """A member's handle, from the summaries a typed answer links."""
    return next(m["handle"] for m in answer["linked"]["members"] if m["id"] == member["id"])


def permission(core, perm, who=None) -> dict:
    """GetPermission: the request as it is now."""
    return ok(core["c"].get(f"{NEXT}/permissions/{perm['id']}", headers=who or core["james"]))["permission"]


def posts(core, in_thread: str | None = None) -> list[dict]:
    """The channel's posts (ListPosts), oldest first, as the checks read them: the author's handle, the words and
    whom they mention, and its card's permission or choice (its ask block). `in_thread`: that post's thread instead
    (the post first, then its replies), where answers to a card go (MB-866)."""
    where = {"in_thread": in_thread} if in_thread else {"channel": core["channel"]}
    got = ok(core["c"].get(f"{NEXT}/posts", headers=core["james"], params={**where, "limit": 100}))
    out = []
    for p in got["posts"]:
        text = "\n\n".join(b["text"]["markdown"] for b in p.get("blocks", []) if "text" in b)
        asked = next((b["ask"] for b in p.get("blocks", []) if "ask" in b), {})
        out.append({"id": p["id"], "author": handle(got, p["author"]), "text": text,
                    "mentions": sorted(board.mentioned_handles(text)), "permission": asked.get("permission"),
                    "choice": asked.get("choice")})
    return out


def needs_you(core) -> list[str]:
    """The posts in James's Needs you (ListNeedsYou)."""
    return [i["post"]["id"] for i in ok(core["c"].get(f"{NEXT}/needsYou", headers=core["james"])).get("items", [])]


def test_a_request_becomes_a_card_an_owner_approves_signed_and_the_node_adds(core, studio):
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        made = ok(ask(core), 201)
        perm = made["permission"]
        assert perm["id"].startswith("perm_") and handle(made, perm["askedBy"]) == "scene"
        assert perm == {"id": perm["id"], "rule": RULE, "list": "PERMISSION_LIST_ALLOW", "machine": studio,
                        "file": FILE, "why": "the Mac's key stops asking (cc @editor)", "askedBy": perm["askedBy"],
                        "state": "STATE_OPEN"}
        created = event(app, "post.created")["event"]["postCreated"]          # the stream's EventFrame, as /v1 has it
        card, refs = created["post"], created["activity"]["refs"]
        [asked] = [b["ask"]["permission"] for b in card["blocks"]]
        assert card["author"] == perm["askedBy"] and made["post"] == {"id": card["id"]} and asked["id"] == perm["id"]
        assert "@james" in [r["written"] for r in refs] and asked["rule"] == RULE and asked["machine"] == studio
        # it asks James: in his Needs you
        assert card["id"] in needs_you(core)
        assert ok(ask(core), 201)["permission"]["id"] == perm["id"]                            # the same card
        assert [p["permission"]["id"] for p in posts(core) if p["permission"]] == [perm["id"]]
        assert permission(core, perm, core["scene"]) == perm

        url = f"{NEXT}/permissions/{perm['id']}:approve"
        signed = sign(k, fp, **payload(signs(perm)))
        r = c.post(url, headers=james, json={"signed": signed})
        assert r.status_code == 200, r.text
        approved = r.json()["permission"]
        assert approved["state"] == "STATE_APPROVED" and handle(r.json(), approved["decidedBy"]) == "james"
        assert approved["device"] == fp
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.add" and cmd["machine"] == "studio"
        assert cmd["params"] == {"request": perm["id"], "rule": RULE, "list": "permissions.allow",
                                 "file": FILE, "channel": core["n"], "handle": "scene", "signed": signed}     # unchanged
        e = event(app, "permission.updated")["event"]
        updated = e["permissionUpdated"]
        assert updated["permission"]["state"] == "STATE_APPROVED" and updated["post"]["id"] == card["id"]
        assert e["channel"] == {"id": core["channel"]}
        assert [b["ask"]["state"] for b in updated["post"]["blocks"]] == ["STATE_ANSWERED"]   # the card, as it is now
        assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(signs(perm)))}).status_code == 409   # once

        finish(node, cmd, "done", f"added `{RULE}` to permissions.allow in {FILE} on studio, approved on iPhone")
        e = event(app, "permission.updated")["event"]["permissionUpdated"]
        assert e["permission"]["state"] == "STATE_ADDED" and "approved on iPhone" in e["permission"]["result"]
    reply = posts(core, in_thread=card["id"])[-1]                     # under the card, not in the channel itself (MB-866)
    assert reply["author"] == "james" and reply["mentions"] == ["scene"] and "added" in reply["text"]
    assert reply["id"] not in [p["id"] for p in posts(core)]
    assert permission(core, perm)["state"] == "STATE_ADDED"
    approved = rows(core, "SELECT action, target, detail FROM audit WHERE action LIKE 'permission.%'")
    assert [(a["action"], a["target"]) for a in approved] == [("permission.approved", perm["id"])]
    assert json.loads(approved[0]["detail"]) == {"machine": "studio", "rule": RULE, "list": "permissions.allow",
                                                 "file": FILE, "asked_by": "@scene", "device": fp}
    # core's own job: nobody lists it, asks for it, or hears a "Mac: done" push about it
    assert all(not j["kind"].startswith("permission.")
               for j in ok(c.get(f"{NEXT}/jobs", headers=james)).get("jobs", []))
    assert not [r for r in c.get("/api/requests", headers=james).json() if r["kind"].startswith("permission.")]
    shaped = {"request": {"id": perm["id"]}, "rule": RULE, "list": "permissions.allow", "file": FILE,
              "channel": {"id": core["channel"]}, "askedBy": {"name": "scene"}, "signed": signed}  # well formed, and still no
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "permission.add", "params": {"permissionAdd": shaped}}})
    assert r.status_code == 400 and "unknown kind" in r.text, r.text
    assert c.post("/api/requests", headers=james, json={"kind": "permission.add", "params": {}}).status_code == 400


def test_an_approval_must_be_signed_by_an_owners_device_for_exactly_this(core):
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    perm = ok(ask(core), 201)["permission"]
    words = signs(perm)
    url = f"{NEXT}/permissions/{perm['id']}:approve"
    with stream(c, core["mac"], NODE) as node:
        other, _ = device_key()
        for signed, why in ((sign(k, "0000-0000-0000-0000", **payload(words)), "device"),
                            (sign(other, fp, **payload(words)), "doesn't verify"),
                            (sign(k, fp, **payload(words, op="terminal.open")), "op"),
                            (sign(k, fp, **payload(words, rule="Bash")), "rule"),
                            (sign(k, fp, **payload(words, list="permissions.deny")), "list"),
                            (sign(k, fp, **payload(words, machine="nixos")), "machine"),
                            (sign(k, fp, **payload(words, request="perm_999")), "request"),
                            (sign(k, fp, **payload(words, ws="ws_2")), "ws"),
                            (sign(k, fp, **payload(words, file="~/.zshrc")), "file"),
                            (sign(k, fp, **payload(words, ts=int(time.time()) - 300)), "ts"),
                            (sign(k, fp, **payload(words, nonce="x")), "nonce")):
            r = c.post(url, headers=james, json={"signed": signed})
            assert r.status_code == 400 and why in r.json()["error"]["message"], (why, r.text)
        assert c.post(url, headers=james, json={}).status_code == 422                       # unsigned: never
        # not an owner's device's app: an agent, another person, a node, a token made over the API
        admin = make_token(core["data"], "agent-toml", "admin", "human")
        sql(core, "UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') "
                  "WHERE name = 'agent-toml'")
        for who in (core["scene"], core["editor"], core["mac"], admin):
            r = c.post(url, headers=who, json={"signed": sign(k, fp, **payload(words))})
            assert r.status_code in (403, 404), r.text
        assert c.post(url, headers=admin, json={"signed": sign(k, fp, **payload(words))}).json()["error"]["code"] \
            == "forbidden"
        assert permission(core, perm)["state"] == "STATE_OPEN"
        assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(words))}).status_code == 200
        assert next_of(node, "command")["kind"] == "permission.add"


def test_an_approval_for_a_machine_whose_node_is_away_goes_to_it_when_it_is_back(core):
    """James, thread 1018 [13734]: his iPhone's Approve met an offline mac-m4, and core refused it six times, which
    looked like nothing happening. Core keeps it now: the card says approved, and the node gets the job, its
    signature unchanged, once it's back on the stream taking permission rules (a node that doesn't take them never
    does)."""
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    made = ok(ask(core), 201)
    perm, card = made["permission"], made["post"]                   # its card, where the answer goes (MB-866)
    url = f"{NEXT}/permissions/{perm['id']}:approve"
    signed = sign(k, fp, **payload(signs(perm)))
    r = c.post(url, headers=james, json={"signed": signed})
    assert r.status_code == 200, r.text
    assert r.json()["permission"]["state"] == "STATE_APPROVED" and r.json()["permission"]["device"] == fp
    assert rows(core, "SELECT status FROM requests WHERE kind = 'permission.add'") == [{"status": "queued"}]
    assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(signs(perm)))}).status_code == 409   # once
    terminals_only = {**NODE, "kinds": ["terminal.open"]}
    with stream(c, core["mac"], terminals_only):
        time.sleep(0.5)
    assert rows(core, "SELECT status FROM requests WHERE kind = 'permission.add'") == [{"status": "queued"}]
    with stream(c, core["mac"], NODE) as node:
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.add" and cmd["machine"] == "studio" and cmd["params"]["signed"] == signed
        finish(node, cmd, "done", f"added `{RULE}` to permissions.allow in {FILE} on studio, approved on iPhone")
    assert permission(core, perm)["state"] == "STATE_ADDED"
    reply = posts(core, in_thread=card["id"])[-1]                     # under the card, not in the channel itself (MB-866)
    assert reply["author"] == "james" and reply["mentions"] == ["scene"] and "added" in reply["text"]
    assert reply["id"] not in [p["id"] for p in posts(core)]


def test_not_now_declines_it_and_tells_whoever_asked(core):
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    made = ok(ask(core), 201)
    perm, card = made["permission"], made["post"]["id"]
    url = f"{NEXT}/permissions/{perm['id']}:decline"
    for who in (core["scene"], core["editor"], core["mac"]):
        assert c.post(url, headers=who, json={}).status_code in (403, 404)
    with stream(c, james, APP) as app:
        r = c.post(url, headers=james, json={})
        assert r.status_code == 200, r.text
        declined = r.json()["permission"]
        assert declined["state"] == "STATE_DECLINED" and handle(r.json(), declined["decidedBy"]) == "james"
        assert "device" not in declined
        assert event(app, "permission.updated")["event"]["permissionUpdated"]["permission"]["state"] == "STATE_DECLINED"
    reply = posts(core, in_thread=card)[-1]                           # under the card, not in the channel itself (MB-866)
    assert reply["author"] == "james" and reply["mentions"] == ["scene"] and "not now" in reply["text"]
    assert reply["id"] not in [p["id"] for p in posts(core)]
    assert c.post(url, headers=james, json={}).status_code == 409
    with stream(c, core["mac"], NODE):
        r = c.post(f"{NEXT}/permissions/{perm['id']}:approve", headers=james,
                   json={"signed": sign(k, fp, **payload(signs(perm)))})
        assert r.status_code == 409
    assert [a["action"] for a in rows(core, "SELECT action FROM audit WHERE action LIKE 'permission.%'")] \
        == ["permission.declined"]
    # out of his Needs you once it's decided
    card = next(p for p in posts(core) if p["permission"])
    assert card["id"] not in needs_you(core)
    # declined, the same rule may be asked for again: a new card
    again = ask(core)
    assert again.status_code == 201 and again.json()["permission"]["id"] != perm["id"]


def test_a_failed_add_says_why_and_tells_whoever_asked(core):
    c, james = core["c"], core["james"]
    k, fp = a_device(core)
    with stream(c, core["mac"], NODE) as node:
        made = ok(ask(core), 201)
        perm, card = made["permission"], made["post"]["id"]
        c.post(f"{NEXT}/permissions/{perm['id']}:approve", headers=james,
               json={"signed": sign(k, fp, **payload(signs(perm)))})
        cmd = next_of(node, "command")
        finish(node, cmd, "failed", "~/.claude/settings.json isn't JSON: not written over")
        got = permission(core, perm)
        assert got["state"] == "STATE_FAILED" and got["result"] == "~/.claude/settings.json isn't JSON: not written over"
        finish(node, cmd, "failed", "again")                                    # once
    replies = [p for p in posts(core, in_thread=card) if p["author"] == "james" and "couldn't add" in p["text"]]
    assert len(replies) == 1 and replies[0]["mentions"] == ["scene"] and "isn't JSON" in replies[0]["text"]


def test_what_a_request_may_ask_for(core):
    c, james = core["c"], core["james"]
    # (a request without a list is the agent's own session's rule since TYPES-7: test_typed_permissions'
    # test_an_agent_asks_for_its_own_sessions_rule)
    assert ask(core, list="PERMISSION_LIST_UNSPECIFIED").status_code == 422      # the list is always named
    assert ask(core, list="permissions.everything").status_code == 400
    for rule in ("", "  ", "Bash(x)\nBash(y)", "$defaults", "x" * 1001, "not a rule"):
        assert ask(core, rule=rule).status_code in (400, 422), rule
    assert ask(core, list="PERMISSION_LIST_AUTO_MODE_ENVIRONMENT",
               rule="This is a dev Mac: builds and tests are fine").status_code == 201
    assert ask(core, list="PERMISSION_LIST_DENY", rule="WebFetch").status_code == 201
    assert ask(core, channel={"id": "ch_999999"}).status_code == 404
    assert ask(core, why=" ").status_code == 400
    # a person names the machine; an agent's is where it runs unless it names one
    assert ask(core, who=james).status_code == 400
    # a machine whose node core hasn't heard from: refused, and none made (a rule is for a machine with a node,
    # shipwright, thread 24392 [25253])
    r = ask(core, who=james, machine={"name": "nixos"})
    assert (r.status_code, r.json()["error"]["message"]) == (404, "machine: no machine nixos"), r.text
    cx = db.connect(core["data"] / "board.db")
    assert cx.execute("SELECT COUNT(*) FROM machines WHERE name = 'nixos'").fetchone()[0] == 0
    cx.close()
    nixos = machine(core["data"], "nixos")                      # once its node's report has made it
    r = ask(core, who=james, machine={"name": "nixos"})
    assert r.status_code == 201 and r.json()["permission"]["machine"] == nixos, r.text
    assert handle(r.json(), r.json()["permission"]["askedBy"]) == "james"
    assert ok(ask(core, rule="Read(~/x)", machine={"name": "nixos"}), 201)["permission"]["machine"] == nixos
    # nor a node
    assert ask(core, who=core["mac"]).status_code == 403


def test_an_agent_asks_through_mcp_with_a_list(core, studio):
    c, james, scene = core["c"], core["james"], core["scene"]
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    text, err = call(c, scene, "create_permission", rule=RULE, why="the Mac's key stops asking",
                     channel=core["channel"], list="allow")
    assert not err, text
    assert line(text, "id").startswith("perm_") and line(text, "machine") == f"studio ({studio['id']})", text
    [card] = [p for p in posts(core) if p["permission"]]
    assert card["author"] == "scene" and card["permission"]["rule"] == RULE
    assert card["permission"]["machine"] == studio and card["permission"]["list"] == "permissions.allow"
    # without a list it's a card for its machine too (MB-722): the list the rule's form says
    words = "Merging a pull request another agent approved on the board"
    for rule in ("Bash(gh pr merge:*)", words):
        text, err = call(c, scene, "create_permission", rule=rule, why="merge the release PR", channel=core["channel"])
        assert not err, text
    cards = [p["permission"] for p in posts(core) if p["permission"]]
    assert [(p["rule"], p["list"], p["machine"]) for p in cards] == [
        (RULE, "permissions.allow", studio), ("Bash(gh pr merge:*)", "permissions.allow", studio),
        (words, "autoMode.allow", studio)]
    assert not [p for p in posts(core) if p["choice"]]                       # no "Allow for @scene" any more
    text, err = call(c, scene, "create_permission", rule=RULE, why="x", channel=core["channel"], list="nope")
    assert err and "list" in text, text
    # an agent the board can't place: it says so
    sql(core, "UPDATE members SET wake_machine_id = NULL, spawned_machine_id = NULL, machine_id = NULL WHERE handle = 'scene'")
    text, err = call(c, scene, "create_permission", rule="Read(~/y)", why="x", channel=core["channel"], list="allow")
    assert err and "machine" in text, text


def in_background(fn):
    out = {}
    t = threading.Thread(target=lambda: out.setdefault("r", fn()))
    t.start()
    return t, out


def test_what_a_machine_has_is_read_by_its_node(core, studio):
    c, james = core["c"], core["james"]
    url = f"{NEXT}/machines/studio/permissionRules"
    for who in (james, core["editor"], core["scene"]):                 # people and agents, not nodes
        assert c.get(url, headers=who).status_code == 409              # its node isn't on the stream
    assert c.get(url, headers=core["mac"]).status_code == 403
    with stream(c, core["mac"], NODE) as node:
        t, out = in_background(lambda: c.get(url, headers=james))
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.list" and cmd["machine"] == "studio" and cmd["params"] == {}
        node.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "done", "result": {"lists": {
                            "permissions.allow": ["Bash(gh pr merge:*)", 7], "autoMode.allow": ["$defaults"],
                            "env": ["SECRET=x"]}, "env": {"SECRET": "x"}}}})
        t.join(15)
        r = out["r"]
        assert r.status_code == 200, r.text
        assert r.json() == {"machine": studio, "file": FILE, "permissionRules": [
            {"list": "PERMISSION_LIST_ALLOW", "rule": "Bash(gh pr merge:*)"},
            {"list": "PERMISSION_LIST_AUTO_MODE_ALLOW", "rule": "$defaults"}]}
        # an agent through MCP
        sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
        t, out = in_background(lambda: call(c, core["scene"], "list_permission_rules", machine="studio"))
        cmd = next_of(node, "command")
        node.send_json({"t": "call", "id": 2, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "failed", "message": "settings.json isn't JSON"}})
        t.join(15)
        text, err = out["r"]
        assert err and "isn't JSON" in text


def test_no_answer_in_time_is_a_timeout(core, monkeypatch):
    monkeypatch.setattr(v1permissions, "LIST_WAIT", 0.5)
    with stream(core["c"], core["mac"], NODE) as node:
        r = core["c"].get(f"{NEXT}/machines/studio/permissionRules", headers=core["james"])
        assert r.status_code == 504 and r.json()["error"]["code"] == "timeout"
        next_of(node, "command")
    assert rows(core, "SELECT status FROM requests WHERE kind = 'permission.list'") == [{"status": "cancelled"}]


@pytest.mark.parametrize("kind", ["permission.add", "permission.list"])
def test_a_node_not_bound_to_the_machine_gets_none(core, kind):
    impostor = make_token(core["data"], "nixos", "agent")
    core["c"].post("/api/agent/resident", headers=impostor, json={"machine": "nixos", "sessions": []})  # bound to nixos
    with stream(core["c"], impostor, {**NODE, "kinds": [kind]}):                                       # says it's studio
        assert core["c"].get(f"{NEXT}/machines/studio/permissionRules", headers=core["james"]).status_code == 409


def test_the_spec_names_what_the_apps_generate_from(core):
    """loupe's card (MB-336) is generated from these names (thread 4841 [5136], [5148])."""
    spec = core["c"].get("/v1/openapi.json").json()
    ops = {op["operationId"]: (method, path) for path, item in spec["paths"].items() for method, op in item.items()}
    ws = "/v1/workspaces/{workspace.id}"     # a path holds each reference's id (TYPES-20)
    assert ops["createPermission"] == ("post", f"{ws}/permissions")
    assert ops["getPermission"] == ("get", f"{ws}/permissions/{{permission.id}}")
    assert ops["approvePermission"] == ("post", f"{ws}/permissions/{{permission.id}}:approve")
    assert ops["declinePermission"] == ("post", f"{ws}/permissions/{{permission.id}}:decline")
    assert ops["listPermissionRules"] == ("get", f"{ws}/machines/{{machine.id}}/permissionRules")
    schemas = spec["components"]["schemas"]
    assert {"Permission", "ListPermissionRulesResponse", "CreatePermissionRequest", "ApprovePermissionRequest"} \
        <= set(schemas)
    # (a request may leave its list out since TYPES-7, for the agent's own session's rule: test_typed_permissions)
    assert schemas["ApprovePermissionRequest"]["properties"]["signed"]["allOf"][0]["$ref"].endswith("/Signed")
    assert schemas["Ask"]["properties"]["permission"]["$ref"].endswith("/AskPermission")
    assert schemas["EventPermissionUpdated"]["properties"]["permission"]["$ref"].endswith("/Permission")
