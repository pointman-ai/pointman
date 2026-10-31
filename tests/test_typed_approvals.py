"""Approvals' calls from approvals_service.proto (TYPES-5, docs/dev/types.md): a person's cards listed, read, approved
signed by one of their devices, or denied, through the routes core builds under /next. Only a person; each answers as
/v1 does, with every field the card's hash covers, and a setup or upgrade card's plan runs on /v1 as the person."""

from datetime import datetime

from messageboard.server import approvals
from tests.test_agent_profiles import say
from tests.test_approvals import ASK, ASKER, READ, james_device, machine, signed
from tests.test_dependencies import index, world  # noqa: F401  (fixtures)
from tests.test_profile_upgrades import land, loupe
from tests.test_terminals import core, sign  # noqa: F401  (core: a fixture)

V1 = "/v1/workspaces/ws_1"
NEXT = "/v1/workspaces/ws_1"
CARD = {**ASK, "routes": [{"method": "POST", "path": f"{V1}/mcp-servers"}]}    # its calls on CreateMcpServer


def ok(r, status=200):
    assert r.status_code == status, r.text
    return r.json()


def at(text: str) -> datetime:
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def test_a_card_listed_read_approved_and_denied(core):  # noqa: F811
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = ok(c.post("/v1/node/approvals", headers=mac, json=CARD), 201)
    got = ok(c.get(f"{NEXT}/approvals", params={"state": "pending"}, headers=james))
    [card] = got["approvals"]
    me = got["linked"]["members"][0]
    assert (me["handle"], me["kind"]) == ("james", "KIND_PERSON")
    assert card == {"id": a["id"], "kind": "KIND_COMMAND", "person": {"id": me["id"], "name": "james"},
                    "machines": [machine(core["data"], "studio")],
                    "askedBy": a["asked_by"], "command": "pm import-mcp", "summary": ASK["summary"],
                    "routes": CARD["routes"], "limit": 2, "requestSha256": a["request_sha256"], "state": "STATE_PENDING",
                    "createdAt": card["createdAt"], "expiresAt": card["expiresAt"]}
    assert at(card["createdAt"]) == at(a["created_at"]) and at(card["expiresAt"]) == at(a["expires_at"])
    assert ok(c.get(f"{NEXT}/approvals/{a['id']}", headers=james))["approval"] == card
    # only his: an agent isn't let in, and another person sees no such card
    r = c.get(f"{NEXT}/approvals", headers=core["scene"])
    assert r.status_code == 403 and "people" in r.text
    assert c.get(f"{NEXT}/approvals/{a['id']}", headers=core["editor"]).status_code == 404
    assert "approvals" not in ok(c.get(f"{NEXT}/approvals", headers=core["editor"]))
    # approved, signed: a signature over another card is refused, as /v1 refuses it, then his goes through once
    r = c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a, request_sha256="0" * 64))
    assert r.status_code == 400, r.text
    done = ok(c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)))["approval"]
    assert (done["state"], done["decidedByDevice"]) == ("STATE_APPROVED", fp) and done["endsAt"] and done["approvedAt"]
    assert c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)).status_code == 409
    assert ok(c.get(f"{NEXT}/approvals/{a['id']}", headers=james))["approval"]["state"] == "STATE_APPROVED"
    # its calls run as him, and show on the card
    r = c.post(f"/v1/node/approvals/{a['id']}/calls", headers=mac, json={
        "machine": "studio", "method": "POST", "path": f"{V1}/mcp-servers",
        "body": {"name": "linear", "mcpServer": {"transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}})
    assert r.status_code == 200 and r.json()["status"] == 201, r.text
    [call] = ok(c.get(f"{NEXT}/approvals/{a['id']}", headers=james))["approval"]["calls"]
    assert (call["method"], call["path"], call["status"]) == ("POST", f"{V1}/mcp-servers", 201)
    # another, denied: no signature needed
    b = ok(c.post("/v1/node/approvals", headers=mac, json=ASK), 201)
    denied = ok(c.post(f"{NEXT}/approvals/{b['id']}:deny", headers=james))["approval"]
    assert denied["state"] == "STATE_DENIED"
    assert ok(c.get(f"{NEXT}/approvals/{b['id']}", headers=james))["approval"]["state"] == "STATE_DENIED"
    assert [x["id"] for x in ok(c.get(f"{NEXT}/approvals", params={"state": "denied"}, headers=james))["approvals"]] \
        == [b["id"]]
    assert [x["id"] for x in ok(c.get(f"{NEXT}/approvals", headers=james))["approvals"]] == [b["id"], a["id"]]


def test_what_approvals_refuse(core):  # noqa: F811
    c, mac, james = core["c"], core["mac"], core["james"]
    a = ok(c.post("/v1/node/approvals", headers=mac, json=ASK), 201)
    r = c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json={})   # a signature is required
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "signed", r.text
    r = c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james,
               json={"signed": {"device": "x" * 20, "payload": "{}", "signature": "AA=="}})
    assert r.status_code == 422 and "signed.device" in r.text
    assert c.get(f"{NEXT}/approvals/post_1", headers=james).status_code == 422
    assert c.get(f"{NEXT}/approvals/apr_999999", headers=james).status_code == 404
    assert c.get(f"{NEXT}/approvals", params={"state": "maybe"}, headers=james).status_code == 400
    assert c.post(f"{NEXT}/approvals/{a['id']}:deny", headers=mac).status_code == 403   # the node asks, never decides
    assert c.post(f"{NEXT}/approvals/{a['id']}:deny", headers=core["scene"]).status_code == 403
    assert ok(c.post(f"{NEXT}/approvals/{a['id']}:deny", headers=james))["approval"]["state"] == "STATE_DENIED"
    assert c.post(f"{NEXT}/approvals/{a['id']}:deny", headers=james).status_code == 409


def test_a_read_card_keeps_what_its_hash_covers(core):  # noqa: F811
    """A read card's lasts, kind and asker, as served: the hash recomputed from the typed card is core's."""
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = ok(c.post("/v1/node/approvals", headers=mac, json={**READ, "asker": ASKER}), 201)
    card = ok(c.get(f"{NEXT}/approvals/{a['id']}", headers=james))["approval"]
    assert (card["kind"], card["lasts"], card["asker"]) == ("KIND_READ", "43200s", ASKER)
    assert "limit" not in card    # 0: a read card's calls aren't counted
    rebuilt = {"command": card["command"], "routes": card["routes"], "limit": card.get("limit", 0),
               "machine": ", ".join(m["name"] for m in card["machines"]), "expires_at": a["expires_at"], "kind": "read",
               "lasts": int(card["lasts"].rstrip("s")), "asker": card["asker"]}
    assert approvals.canonical_sha256(rebuilt) == card["requestSha256"] == a["request_sha256"]
    assert ok(c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james,
                     json=signed(k, fp, a)))["approval"]["state"] == "STATE_APPROVED"


def allow(w, card):
    fields = {"op": "approval", "id": card["id"], "request_sha256": card["requestSha256"], "ws": "ws_1",
              "machine": ", ".join(m["name"] for m in card["machines"])}
    return w.c.post(f"{NEXT}/approvals/{card['id']}:approve", headers=w.james,
                    json={"signed": sign(w.key, w.fp, **fields)})


def pending(w) -> list[dict]:
    return ok(w.c.get(f"{NEXT}/approvals", params={"state": "pending"}, headers=w.james))["approvals"]


def test_a_setup_card_approved_through_next_runs_its_plan_on_v1(world):  # noqa: F811
    """A spawn's setup card (AP4): typed whole (its needs, rules and plan), and approved through /next, core runs its
    plan as the person on /v1 before it answers."""
    w = world
    studio = machine(w.data, "studio")      # core has heard of it (its node's report makes it, TYPES-19)
    say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe\nReview the settings screen.")
    [a] = pending(w)
    got = ok(w.c.get(f"{NEXT}/approvals/{a['id']}", headers=w.james))
    card = got["approval"]
    assert card["kind"] == "KIND_SETUP"
    ux2 = next(m["id"] for m in got["linked"]["members"] if m["handle"] == "ux2")   # made by the spawn, asleep
    assert card["setup"] == {
        "profile": {"id": "loupe"}, "version": "0.3.0", "agent": {"id": ux2, "name": "ux2"}, "machine": studio,
        "needs": [{"id": "loupe", "kind": "NEED_KIND_NODE", "required": True, "why": "the profile @ux2 is made from",
                   "state": "NEED_STATE_OK", "name": "Loupe"},
                  {"id": "opendesign", "kind": "NEED_KIND_NODE", "required": True, "why": "Makes the designs.",
                   "version": ">=0.1,<1", "state": "NEED_STATE_MISSING", "action": "NEED_ACTION_INSTALL",
                   "name": "Open Design"},
                  {"id": "karpathy", "kind": "NEED_KIND_NODE", "version": ">=0.3",
                   "state": "NEED_STATE_NOT_IN_CATALOGUE", "action": "NEED_ACTION_ADD"}],
        "rules": ["Bash(xcodebuild:*)"]}
    assert card["plan"] == [{"method": "POST", "path": f"{V1}/extensions/opendesign:install",
                             "body": {"nodes": [{"name": "studio"}]}}]       # InstallExtension, typed
    got = ok(allow(w, card))["approval"]
    assert got["state"] == "STATE_DONE"
    assert [(x["method"], x["path"], x["status"]) for x in got["calls"]] == [
        ("POST", f"{V1}/extensions/opendesign:install", 200)]
    audit = ok(w.c.get(f"{NEXT}/auditEvents", headers=w.james))
    install = next(x for x in audit["auditEvents"] if x["action"] == "extension.install")
    assert next(m["handle"] for m in audit["linked"]["members"] if m["id"] == install["by"]["id"]) == "james"


def test_an_upgrade_card_approved_through_next(world):  # noqa: F811
    """A profile release asking for more (AP6): its versions and what it adds, a plan call with no body, and approving
    it through /next approves the version on /v1."""
    w = world
    land(w.data, loupe(rules='["Bash(xcodebuild:*)", "Bash(npm:*)"]'))
    a = next(x for x in pending(w) if x["kind"] == "KIND_UPGRADE")
    card = ok(w.c.get(f"{NEXT}/approvals/{a['id']}", headers=w.james))["approval"]
    assert card["kind"] == "KIND_UPGRADE"
    assert card["upgrade"] == {"profile": {"id": "loupe"}, "fromVersion": "0.3.0", "toVersion": "0.4.0",
                               "added": {"rules": ["Bash(npm:*)"]}}
    approve = f"{V1}/extensions/loupe:approve"                                  # ApproveExtension, typed
    assert card["plan"] == [{"method": "POST", "path": approve, "body": {"version": "0.4.0"}}]
    got = ok(allow(w, card))["approval"]
    assert got["state"] == "STATE_DONE" and [(x["path"], x["status"]) for x in got["calls"]] == [(approve, 200)]
    newest = ok(w.c.get("/v1/packages/loupe/versions", headers=w.mac))["versions"][0]
    assert (newest["version"], newest["state"]) == ("0.4.0", "STATE_APPROVED")


def test_the_approvals_doors():
    from messageboard.typed.doors import descriptors, doors

    got = {m["method"]: (m["http"], m["path"], m["mcp"], m["cli"], m["callers"]) for s in doors(descriptors())["services"]
           if s["file"] == "pointman/v1/approvals_service.proto" for m in s["methods"]}
    w = "/v1/workspaces/{workspace.id}/approvals"       # a path holds each reference's id (TYPES-20)
    assert got == {
        "ListApprovals": ("GET", w, None, "pointman approvals list", ["people"]),
        "GetApproval": ("GET", f"{w}/{{approval.id}}", None, "pointman approvals get", ["people"]),
        "ApproveApproval": ("POST", f"{w}/{{approval.id}}:approve", None, "pointman approvals approve", ["people"]),
        "DenyApproval": ("POST", f"{w}/{{approval.id}}:deny", None, "pointman approvals deny", ["people"]),
    }
