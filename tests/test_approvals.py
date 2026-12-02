"""A command on a machine acting as a person, approved from their device (approvals.py; thread 10562 [11205],
[11215], [11217]): a node asks with its own token, the person's device signs the card, and the node's calls on the
card's routes run as the person, up to its limit, for two minutes. Never routes that make new trust."""

import base64
import json
from datetime import datetime
from pathlib import Path

import pytest

from messageboard.server import approvals, db, devices, names
from tests.test_board import call as mcp_call, channel_id
from tests.test_device_network import pin
from tests.test_server import make_token
from tests.test_terminals import core, device_key, sign  # noqa: F401  (core: a fixture)

V1 = "/v1/workspaces/ws_1"
MCP = f"{V1}/mcp-servers"           # CreateMcpServer: what pm import-mcp's calls take
VECTOR = json.loads((Path(__file__).parent / "fixtures" / "approval_vector.json").read_text())
ASK = {"machine": "studio", "command": "pm import-mcp", "summary": "Bring in 1 MCP server from ~/.claude.json",
       "routes": [{"method": "POST", "path": "/v1/workspaces/ws_1/mcp-servers"}], "limit": 2}    # CreateMcpServer


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def at(text: str) -> float:
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def text_of(post) -> str:
    """A post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def server(name: str, url: str) -> dict:
    """CreateMcpServer's body for an http server."""
    return {"name": name, "mcpServer": {"transport": "TRANSPORT_HTTP", "url": url}}


def audit(c, who) -> list[dict]:
    """The workspace's audit (ListAuditEvents), each with `by` as its member's handle."""
    got = ok(c.get(f"{V1}/auditEvents", headers=who, params={"limit": 200}))
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**e, "by": handles.get(e.get("by", {}).get("id"))} for e in got.get("auditEvents", [])]


def test_the_apps_shared_vector():
    """approveapps' card, made and signed in Swift (thread 10562 [11232]): core hashes it the same, a non-ASCII
    command included, and its signature verifies as core checks one."""
    card = VECTOR["card"]
    assert approvals.canonical_sha256(card) == VECTOR["request_sha256"]
    expires = datetime.fromisoformat(card["expires_at"].replace("Z", "+00:00")).timestamp()
    row = {"command": card["command"], "routes": card["routes"], "lim": card["limit"], "machine": card["machine"],
           "expires_at": expires}
    assert approvals.card_sha256(row) == VECTOR["request_sha256"]
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

    sig = base64.b64decode(VECTOR["signature"])
    devices.public_key(VECTOR["device_public_x963_b64"]).verify(
        encode_dss_signature(int.from_bytes(sig[:32], "big"), int.from_bytes(sig[32:], "big")),
        devices.PREFIX + VECTOR["payload"].encode(), ec.ECDSA(hashes.SHA256()))
    assert devices.fingerprint(VECTOR["device_public_x963_b64"]) == VECTOR["device"]


def machine(data, name: str) -> dict:
    """A machine core has heard of, as an answer names it: {id, name} (TYPES-19's machines table; made here when its
    node hasn't reported it yet, as its report would)."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            return {"id": f"machine_{names.machine_number(conn, name)}", "name": name}
    finally:
        conn.close()


def james_device(core):
    """James's phone's key, registered (CreateDevice) and pinned on studio (in): (its key, its fingerprint)."""
    k, public = device_key()
    r = core["c"].post("/v1/me/devices", headers=core["james"],
                       json={"device": {"label": "iPhone", "key": public, "kind": "KIND_MOBILE"}})
    assert r.status_code == 201, r.text
    fp = r.json()["device"]["fingerprint"]
    pin(core["c"], core["mac"], fp)
    return k, fp


def signed(k, fp, a, **over):
    fields = {"op": "approval", "id": a["id"], "request_sha256": a["request_sha256"], "ws": "ws_1",
              "machine": a["machine"], **over}
    return {"signed": sign(k, fp, **fields)}


def call(c, mac, a, method, path, body=None):
    return c.post(f"/v1/node/approvals/{a['id']}/calls", headers=mac,
                  json={"machine": "studio", "method": method, "path": path, **({"body": body} if body else {})})


@pytest.mark.both_cores
def test_a_node_asks_james_approves_and_its_calls_run_as_him(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    cursor = ok(c.get(f"{V1}/events", headers=james))["next"]["id"]
    r = c.post("/v1/node/approvals", headers=mac, json=ASK)
    assert r.status_code == 201, r.text
    a = r.json()
    assert (a["state"], a["person"], a["machine"], a["limit"], a["calls"]) == ("pending", "james", "studio", 2, [])
    assert a["request_sha256"] == approvals.canonical_sha256(
        {"command": a["command"], "routes": a["routes"], "limit": 2, "machine": "studio", "expires_at": a["expires_at"]})
    # his card, live; nobody else's
    pending = ok(c.get(f"{V1}/approvals", params={"state": "STATE_PENDING"}, headers=james))["approvals"]
    assert [x["id"] for x in pending] == [a["id"]]
    events = ok(c.get(f"{V1}/events", params={"after": cursor}, headers=james)).get("events", [])
    assert [(kind, e[kind]["approval"]["id"]) for e in events for kind in e if kind.startswith("approval")] \
        == [("approvalCreated", a["id"])]
    editor = core["editor"]
    assert c.get(f"{V1}/approvals/{a['id']}", headers=editor).status_code in (403, 404)
    # nothing runs before it's approved
    assert call(c, mac, a, "POST", MCP, server("linear", "https://mcp.linear.app/mcp")).json()["error"]["code"] \
        == "not_approved"
    # a signature over another card, or from a device that isn't his, is refused
    assert c.post(f"{V1}/approvals/{a['id']}:approve", headers=james,
                  json=signed(k, fp, a, request_sha256="0" * 64)).status_code == 400
    card = ok(c.post(f"{V1}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)))["approval"]
    assert (card["state"], card["decidedByDevice"]) == ("STATE_APPROVED", fp) and card["endsAt"]
    assert c.post(f"{V1}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)).status_code == 409
    # its calls run as James: on the card, up to its limit
    r = call(c, mac, a, "POST", MCP, server("linear", "https://mcp.linear.app/mcp"))
    assert r.status_code == 200 and r.json()["status"] == 201, r.text
    assert r.json()["body"]["mcpServer"]["name"] == {"id": "linear"}
    added = next(x for x in audit(c, james) if x["action"] == "mcp_server.add")
    assert added["by"] == "james", added
    r = call(c, mac, a, "GET", f"{V1}/extensions")
    assert r.status_code == 403 and r.json()["error"]["code"] == "not_on_card"
    assert call(c, mac, a, "POST", MCP, server("notes", "https://notes.dev/mcp")).json()["status"] == 201
    r = call(c, mac, a, "POST", MCP, server("third", "https://x.dev/mcp"))
    assert r.status_code == 403 and r.json()["error"]["code"] == "limit_reached"
    got = ok(c.get(f"{V1}/approvals/{a['id']}", headers=james))["approval"]
    assert [(x["method"], x["path"], x["status"]) for x in got["calls"]] == [("POST", MCP, 201), ("POST", MCP, 201)]
    # done: no more calls, and its token is gone
    assert c.post(f"/v1/node/approvals/{a['id']}/done?machine=studio", headers=mac).status_code == 204
    assert call(c, mac, a, "POST", MCP, server("linear", "https://mcp.linear.app/mcp")).json()["error"]["code"] \
        == "expired"
    cx = db.connect(core["data"] / "board.db")
    try:
        assert cx.execute("SELECT count(*) FROM tokens WHERE name LIKE 'approval:%'").fetchone()[0] == 0
    finally:
        cx.close()
    assert c.get(f"/v1/node/approvals/{a['id']}?machine=studio", headers=mac).json()["state"] == "done"
    actions = {x["action"] for x in audit(c, james)}
    assert {"approval.asked", "approval.approved", "approval.call"} <= actions


@pytest.mark.parametrize("method,path", [
    ("POST", "/v1/me/devices"), ("POST", "/v1/me/devices/{device}/join"), ("POST", "/v1/me/devices/{device}:join"),
    ("POST", "/v1/me/pairings"),
    ("POST", "/v1/me/tokens"), ("POST", "/v1/me/nodes"), ("DELETE", "/v1/me/nodes/studio"),
    ("POST", "/v1/workspaces/ws_1/tokens"), ("POST", "/v1/admin/tokens"),
    ("GET", "/v1/admin/members"), ("POST", "/v1/node/approvals"), ("PUT", "/v1/me/*"),
    ("POST", "/v1/workspaces/{ws}/approvals/{id}/approve"), ("GET", "/v1/*/ws_1/extensions"), ("GET", "/api/me"),
    ("GET", "/v1/auth/grant"), ("POST", "/v1/me/%74okens"), ("POST", "/v1/%6De/devices"),
    ("PUT", "/v1/workspaces/ws_1/extensions/%2e%2e"),
    # a typed call's verb is its segment's: `pairings:redeem` is the pairings' (pm-cli, 20439 [20457])
    ("POST", "/v1/me/pairings:redeem"), ("POST", "/v1/me/tokens:mint"), ("POST", "/v1/me/{x}:redeem"),
    ("POST", "/v1/workspaces/ws_1/approvals/{approval}:approve"), ("POST", "/v1/workspaces/ws_1/commands/{c}:Run!")])
def test_a_card_never_carries_new_trust(core, method, path):
    r = core["c"].post("/v1/node/approvals", headers=core["mac"], json={**ASK, "routes": [{"method": method, "path": path}]})
    assert r.status_code == 400, (method, path, r.text)


def test_denied_expired_and_other_nodes(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=mac, json=ASK).json()
    assert ok(c.post(f"{V1}/approvals/{a['id']}:deny", headers=james))["approval"]["state"] == "STATE_DENIED"
    assert call(c, mac, a, "POST", MCP, server("x", "https://x.dev")).json()["error"]["code"] == "not_approved"
    assert c.post(f"{V1}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)).status_code == 409
    # one nobody decides in time expires
    b = c.post("/v1/node/approvals", headers=mac, json=ASK).json()
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute("UPDATE approvals SET expires_at = ? WHERE id = ?", (db.now() - 1, int(b["id"][4:])))
    finally:
        cx.close()
    assert c.get(f"/v1/node/approvals/{b['id']}?machine=studio", headers=mac).json()["state"] == "expired"
    assert c.post(f"{V1}/approvals/{b['id']}:approve", headers=james, json=signed(k, fp, b)).status_code == 409
    # another node can't see it, nor call on it; a person can't ask as a node
    other = make_token(core["data"], "laptop", "agent")
    assert c.get(f"/v1/node/approvals/{a['id']}?machine=laptop", headers=other).status_code in (403, 404)
    assert c.post("/v1/node/approvals", headers=james, json=ASK).status_code == 403
    # a card names an owner, never anyone else
    assert c.post("/v1/node/approvals", headers=mac, json={**ASK, "person": "editor"}).status_code == 400


def test_a_call_never_climbs_out_of_its_route():
    routes = [{"method": "GET", "path": "/v1/workspaces/ws_1/extensions/{name}"}]
    assert approvals.on_card(routes, "GET", "/v1/workspaces/ws_1/extensions/linear")
    assert approvals.on_card(routes, "GET", "/v1/workspaces/ws_1/extensions/linear?nodes=all")
    for path in ("/v1/workspaces/ws_1/extensions/..", "/v1/workspaces/ws_1/extensions/%2e%2e",
                 "/v1/workspaces/ws_1/extensions/%74okens",
                 "/v1/workspaces/ws_1/extensions/a%2Fb", "/v1/workspaces/ws_1/extensions/", "/v1/workspaces/ws_1/extensions",
                 "/v1/workspaces/ws_1/extensions/a/b", "/v1/workspaces/ws_1/extensions/{name}"):
        assert not approvals.on_card(routes, "GET", path), path
    assert not approvals.on_card(routes, "PUT", "/v1/workspaces/ws_1/extensions/linear")
    # a connector's name has a space: `%20` alone, inside a segment (pm-cli and irohnix, [11307], [11308])
    grants = [{"method": "DELETE", "path": "/v1/workspaces/ws_1/extensions/{name}/agents/{handle}"}]
    assert approvals.on_card(grants, "DELETE", "/v1/workspaces/ws_1/extensions/claude.ai%20Gmail/agents/scene")
    for path in ("/v1/workspaces/ws_1/extensions/%2074okens/agents/scene",
                 "/v1/workspaces/ws_1/extensions/%2520/agents/scene",
                 "/v1/workspaces/ws_1/extensions/claude.ai%20%2e/agents/scene",
                 "/v1/workspaces/ws_1/extensions/%20/agents/scene",
                 "/v1/workspaces/ws_1/extensions/linear%20/agents/scene"):
        assert not approvals.on_card(grants, "DELETE", path), path
    assert not approvals.on_card([{"method": "POST", "path": "/v1/me/{x}"}], "POST", "/v1/me/%20tokens")
    # a typed call's custom verb: `{command}:run` is any command, then `:run` (pm-cli, 20439 [20457])
    runs = [{"method": "POST", "path": "/v1/workspaces/ws_1/commands/{command}:run"}]
    assert approvals.check_routes(runs) == runs
    assert approvals.on_card(runs, "POST", "/v1/workspaces/ws_1/commands/spawn:run")
    for path in ("/v1/workspaces/ws_1/commands/:run", "/v1/workspaces/ws_1/commands/spawn",
                 "/v1/workspaces/ws_1/commands/spawn:revoke", "/v1/workspaces/ws_1/commands/spawn:runs",
                 "/v1/workspaces/ws_1/commands/{command}:run", "/v1/workspaces/ws_1/commands/spawn:run/x"):
        assert not approvals.on_card(runs, "POST", path), path
    assert not approvals.on_card(runs, "GET", "/v1/workspaces/ws_1/commands/spawn:run")


def test_the_push_keeps_its_alert_with_a_category():
    """approveapps, [11254]: an approval's push has its title, body and sound, and the category the apps' Deny
    action hangs off, all under `aps`."""
    from messageboard.server.push import Notifier

    got = json.loads(Notifier.payload("mac-m4 asks to act as you", "Bring in 6 MCP servers", {"approval": "apr_3"},
                                      "approval"))
    assert got == {"approval": "apr_3", "aps": {"alert": {"title": "mac-m4 asks to act as you",
                                                          "body": "Bring in 6 MCP servers"},
                                                "sound": "default", "thread-id": "board", "category": "approval"}}
    assert "category" not in json.loads(Notifier.payload("t", "b", {}))["aps"]


# ---------------------------------------------------------------- read cards (MB-549)

READ = {"machine": "studio", "command": "pm", "kind": "read",
        "summary": "Let pm on studio read your Needs you and DMs until you quit (read-only, 12 h at most)",
        "routes": [{"method": "GET", "path": "/v1/workspaces/ws_1/needsYou"},        # ListNeedsYou
                   {"method": "GET", "path": "/v1/workspaces/ws_1/events"},          # ListEvents
                   {"method": "GET", "path": "/v1/workspaces/ws_1/posts"}]}          # ListPosts, a thread's


def approved_read(core, **ask) -> dict:
    """A read card studio asks for, approved by James's phone (ApproveApproval): the typed card."""
    c, james = core["c"], core["james"]
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=core["mac"], json={**READ, **ask}).json()
    r = c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a))
    assert r.status_code == 200, r.text
    return r.json()["approval"]


def test_a_read_card_reads_his_needs_you_and_dms_and_writes_nothing(core):
    """pm's view (MB-552) asks to read James's Needs you and DMs: a card of GET routes he signs with how long it
    lasts. Its calls read as him and write nothing: no calls kept on it, no audit row for each, no read mark, and
    he isn't stamped seen. It never writes, on the card or with its token, and done ends it at once."""
    c, mac, james = core["c"], core["mac"], core["james"]
    from messageboard.server import decisions
    dm = ok(c.post(f"{V1}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    ok(c.post(f"{V1}/posts", headers=james, json={
        "channel": {"id": dm["id"]}, "blocks": [{"text": {"markdown": "between us"}}]}), 201)
    ch = dm["id"]
    asked = ok(c.post(f"{V1}/posts", headers=core["scene"], json={
        "channel": {"id": core["channel"]}, "blocks": [{"text": {"markdown": "@james which model?"}}]}), 201)["post"]
    asked_id = asked["id"]
    cx = db.connect(core["data"] / "board.db")
    decisions.attach(cx, int(asked_id[5:]), ["SDXL", "FLUX"], 2)
    # the node's own token reads neither (test_node_reads)
    assert ok(c.get(f"{V1}/needsYou", headers=mac)).get("items", []) == []
    assert c.get(f"{V1}/posts", params={"channel": ch}, headers=mac).status_code == 404

    k, fp = james_device(core)
    r = c.post("/v1/node/approvals", headers=mac, json=READ)
    assert r.status_code == 201, r.text
    a = r.json()
    assert (a["kind"], a["lasts"], a["limit"], a["state"], a["calls"]) == ("read", 43200, 0, "pending", [])
    card = {"command": "pm", "routes": a["routes"], "limit": 0, "machine": "studio", "expires_at": a["expires_at"]}
    assert a["request_sha256"] == approvals.canonical_sha256({**card, "kind": "read", "lasts": 43200})
    # an app that doesn't know read cards hashes it without `kind` and `lasts`: what it signs is refused
    approve = f"{V1}/approvals/{a['id']}:approve"
    assert c.post(approve, headers=james,
                  json=signed(k, fp, a, request_sha256=approvals.canonical_sha256(card))).status_code == 400
    assert ok(c.get(f"{V1}/approvals/{a['id']}", headers=james))["approval"]["state"] == "STATE_PENDING"
    got = ok(c.post(approve, headers=james, json=signed(k, fp, a)))["approval"]
    assert (got["state"], got["lasts"]) == ("STATE_APPROVED", "43200s")
    assert at(got["endsAt"]) - at(got["approvedAt"]) == pytest.approx(43200, abs=1)

    def as_written():
        return {"seen": cx.execute("SELECT last_seen FROM members WHERE handle = 'james'").fetchone()[0],
                "reads": cx.execute("SELECT coalesce(sum(last_read), 0) FROM channel_members").fetchone()[0],
                "here": cx.execute("SELECT count(*) FROM channel_presence").fetchone()[0],
                "audit": cx.execute("SELECT count(*) FROM audit").fetchone()[0],
                "card": cx.execute("SELECT calls FROM approvals WHERE id = ?", (int(a["id"][4:]),)).fetchone()[0]}
    before = as_written()
    got = call(c, mac, a, "GET", f"{V1}/needsYou").json()
    assert got["status"] == 200 and [x["post"]["id"] for x in got["body"]["items"]] == [asked_id], got
    got = call(c, mac, a, "GET", f"{V1}/posts?channel={ch}").json()
    assert got["status"] == 200 and [text_of(p) for p in got["body"]["posts"]] == ["between us"], got
    cursor = call(c, mac, a, "GET", f"{V1}/events").json()["body"]["next"]["id"]
    assert call(c, mac, a, "GET", f"{V1}/events?after={cursor}").json()["status"] == 200
    assert as_written() == before
    assert ok(c.get(f"{V1}/approvals/{a['id']}", headers=james))["approval"].get("calls", []) == []
    # it only reads, its routes
    r = call(c, mac, a, "POST", f"{V1}/posts", {"channel": {"id": ch}, "blocks": [{"text": {"markdown": "hi"}}]})
    assert r.status_code == 403 and r.json()["error"]["code"] == "not_on_card"
    assert call(c, mac, a, "GET", f"{V1}/channels").json()["error"]["code"] == "not_on_card"
    # and its token of his only reads, wherever it's sent
    token = {"Authorization": f"Bearer {approvals._live[int(a['id'][4:])]}"}
    assert c.get(f"{V1}/needsYou", headers=token).status_code == 200
    for method, path, body in (
            ("POST", f"{V1}/posts", {"channel": {"id": ch}, "blocks": [{"text": {"markdown": "hi"}}]}),
            ("PATCH", f"{V1}/channels/{ch}/readState", {}), ("PATCH", "/v1/me/config", {"values": {}}),
            ("POST", f"{V1}/needsYou:clear", {"post": {"id": asked_id}})):
        r = c.request(method, path, headers=token, json=body)
        assert (r.status_code, r.json()["error"]["message"]) == (403, "a read-only approval only reads"), (method, path)
    # nor through /api, nor MCP's tools (PT-11: they once posted as him)
    general = channel_id(c, james, "general")
    r = c.post(f"/api/channels/{general}/messages", json={"body": "as James"}, headers=token)
    assert r.status_code == 403 and "only reads" in r.text
    text, err = mcp_call(c, token, "create_post", channel=ch, blocks=["as James"])
    assert err and "only reads" in text, text
    text, err = mcp_call(c, token, "take_inbox")
    assert err and "only reads" in text, text
    assert as_written() == before
    # done: refused at once, its token gone
    assert c.post(f"/v1/node/approvals/{a['id']}/done?machine=studio", headers=mac).status_code == 204
    assert call(c, mac, a, "GET", f"{V1}/needsYou").json()["error"]["code"] == "expired"
    assert c.get(f"{V1}/needsYou", headers=token).status_code == 401
    actions = [x["action"] for x in audit(c, james)]
    assert "approval.asked" in actions and "approval.approved" in actions and "approval.call" not in actions
    cx.close()


def test_a_read_card_ends_after_lasts(core):
    c, mac = core["c"], core["mac"]
    got = approved_read(core, lasts=600)
    assert got["lasts"] == "600s"
    assert at(got["endsAt"]) - at(got["approvedAt"]) == pytest.approx(600, abs=1)
    a = {"id": got["id"]}         # as its node names it
    assert call(c, mac, a, "GET", f"{V1}/needsYou").json()["status"] == 200
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute("UPDATE approvals SET ends_at = ? WHERE id = ?", (db.now() - 1, int(a["id"][4:])))
    finally:
        cx.close()
    assert call(c, mac, a, "GET", f"{V1}/needsYou").json()["error"]["code"] == "expired"
    assert c.get(f"/v1/node/approvals/{a['id']}?machine=studio", headers=mac).json()["state"] == "done"


@pytest.mark.parametrize("change,why", [
    ({"routes": [*READ["routes"], {"method": "POST", "path": "/v1/workspaces/ws_1/posts"}]}, "GET only"),
    ({"limit": 5}, "leave it out"), ({"lasts": 43201}, "60 to 43200"), ({"lasts": 59}, "60 to 43200"),
    ({"kind": "command", "lasts": 600, "limit": 5}, "only a read card's")])
def test_what_a_read_card_cant_ask_for(core, change, why):
    r = core["c"].post("/v1/node/approvals", headers=core["mac"], json={**READ, **change})
    assert r.status_code == 400 and why in r.json()["error"]["message"], r.text


ASKER = {"command": "pm", "tty": "ttys004", "pid": 4242, "at": "2026-10-21T10:02:11Z"}


def test_a_read_card_says_what_asked_one_is_live_per_machine_and_each_step_is_on_needs_you(core):
    """PT-10 (shipwright, thread 2800 [17302]): an agent can step outside its process tree, so James's approval is
    the wall. The card carries what asked, signed with it; one read card is live per machine; and each approval and
    ending is on his Needs you, quietly (done), so one he didn't mean to approve stands out."""
    c, mac, james = core["c"], core["mac"], core["james"]
    records = lambda: [r for r in ok(c.get(f"{V1}/needRecords", headers=james)).get("needRecords", [])  # noqa: E731
                       if r["id"].startswith("core/read-cards/")]
    k, fp = james_device(core)
    r = c.post("/v1/node/approvals", headers=mac, json={**READ, "asker": ASKER})
    assert r.status_code == 201, r.text
    a = r.json()
    assert a["asker"] == ASKER
    card = {"command": "pm", "routes": a["routes"], "limit": 0, "machine": "studio", "expires_at": a["expires_at"],
            "kind": "read", "lasts": 43200}
    assert a["request_sha256"] == approvals.canonical_sha256({**card, "asker": ASKER}), "what asked is signed"
    # one at a time per machine: a second ask, pending or approved, is refused, not stacked
    r = c.post("/v1/node/approvals", headers=mac, json={**READ, "asker": ASKER})
    assert r.status_code == 409 and "live already" in r.json()["error"]["message"], r.text
    assert records() == [], "nothing on Needs you before it's decided"
    assert ok(c.post(f"{V1}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)))["approval"]["state"] \
        == "STATE_APPROVED"
    assert c.post("/v1/node/approvals", headers=mac, json=READ).status_code == 409
    [rec] = records()
    assert (rec["id"], rec["state"], rec.get("alert", False)) == ("core/read-cards/studio", "STATE_DONE", False)
    assert rec["title"] == "pm on ttys004 (pid 4242) on studio reads your Needs you and DMs", rec
    assert "read-only until" in rec["msg"], rec
    # done: the same record says so, and another card may be asked for
    assert c.post(f"/v1/node/approvals/{a['id']}/done?machine=studio", headers=mac).status_code == 204
    [rec] = records()
    assert rec["title"] == "pm on ttys004 (pid 4242) on studio stopped reading your Needs you and DMs", rec
    b = c.post("/v1/node/approvals", headers=mac, json={**READ, "asker": ASKER}).json()
    assert b["state"] == "pending"
    assert c.post(f"{V1}/approvals/{b['id']}:deny", headers=james).status_code == 200
    [rec] = records()
    assert rec["title"].startswith("You denied pm on ttys004"), rec


@pytest.mark.parametrize("asker,why", [
    ({**ASKER, "tty": "not a tty!"}, "controlling terminal"), ({**ASKER, "at": "yesterday"}, "ISO-8601"),
    ({**ASKER, "at": "2026-10-21T12:02:11+02:00"}, "in UTC"), ({**ASKER, "command": " "}, "command line")])
def test_a_read_cards_asker_is_checked(core, asker, why):
    r = core["c"].post("/v1/node/approvals", headers=core["mac"], json={**READ, "asker": asker})
    assert r.status_code == 400 and why in r.json()["error"]["message"], r.text


def test_only_a_read_card_has_an_asker(core):
    command = {"machine": "studio", "command": "pm config", "summary": "set it", "limit": 1,
               "routes": [{"method": "PUT", "path": "/v1/me/config"}], "asker": ASKER}
    r = core["c"].post("/v1/node/approvals", headers=core["mac"], json=command)
    assert r.status_code == 400 and "only a read card's" in r.json()["error"]["message"], r.text
