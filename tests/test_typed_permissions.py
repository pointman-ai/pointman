"""Permission rules' calls from permissions_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's
/v1 routes. A request is a card in its thread; an owner approves it signed by their device, or declines it, through
an app; a machine's rules are read by its node."""

from tests.test_permissions import FILE, NODE, RULE, a_device, in_background, payload, sql
from tests.test_terminals import core, next_of, sign, stream  # noqa: F401  (core: a fixture)

NEXT = "/next/v1/workspaces/ws_1"


def ask(core, who=None, **over):
    """scene (an agent on studio) asks for a rule in the thread."""
    sql(core, "UPDATE members SET wake_machine = 'studio' WHERE handle = 'scene'")
    body = {"rule": RULE, "list": "PERMISSION_LIST_ALLOW", "why": "the Mac's key stops asking",
            "thread": {"value": core["thread"]}, **over}
    return core["c"].post(f"{NEXT}/permissions", headers=who or core["scene"], json=body)


def test_a_rule_asked_approved_signed_and_declined_through_the_typed_routes(core):  # noqa: F811
    c, james, scene = core["c"], core["james"], core["scene"]
    k, fp = a_device(core)
    r = ask(core)
    assert r.status_code == 201, r.text
    perm = r.json()["permission"]
    assert perm["id"]["value"].startswith("perm_")
    asker = next(m for m in r.json()["linked"]["members"] if m["handle"] == "scene")
    assert {k_: v for k_, v in perm.items() if k_ != "id"} == {
        "rule": RULE, "list": "PERMISSION_LIST_ALLOW", "machine": {"value": "studio"}, "file": FILE,
        "why": "the Mac's key stops asking", "askedBy": asker["id"], "state": "STATE_OPEN"}
    # the same card through today's /v1, and again through /next
    assert c.get(f"/v1/workspaces/ws_1/permissions/{perm['id']['value']}", headers=scene).json()["rule"] == RULE
    assert ask(core).json()["permission"]["id"] == perm["id"]
    got = c.get(f"{NEXT}/permissions/{perm['id']['value']}", headers=scene)
    assert got.status_code == 200 and got.json()["permission"] == perm

    url = f"{NEXT}/permissions/{perm['id']['value']}:approve"
    v1_perm = c.get(f"/v1/workspaces/ws_1/permissions/{perm['id']['value']}", headers=james).json()
    with stream(c, core["mac"], NODE) as node:
        # an agent never approves (a person's), nor a person unsigned
        assert c.post(url, headers=scene, json={"signed": sign(k, fp, **payload(v1_perm))}).status_code == 403
        r = c.post(url, headers=james, json={})
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "signed"
        signed = sign(k, fp, **payload(v1_perm))
        r = c.post(url, headers=james, json={"signed": signed})
        assert r.status_code == 200, r.text
        approved = r.json()["permission"]
        me = next(m for m in r.json()["linked"]["members"] if m["handle"] == "james")
        assert approved["state"] == "STATE_APPROVED" and approved["decidedBy"] == me["id"] and approved["device"] == fp
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.add" and cmd["params"]["signed"] == signed   # unchanged
        assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(v1_perm))}).status_code == 409

    # declining: a person's, owners only
    other = ask(core, rule="Bash(ls:*)").json()["permission"]
    url = f"{NEXT}/permissions/{other['id']['value']}:decline"
    assert c.post(url, headers=scene).status_code == 403
    assert c.post(url, headers=core["editor"]).status_code == 403   # a person, not an owner
    r = c.post(url, headers=james)
    assert r.status_code == 200 and r.json()["permission"]["state"] == "STATE_DECLINED", r.text
    assert c.post(url, headers=james).status_code == 409


def test_what_a_machine_has_through_the_typed_route(core):  # noqa: F811
    c, james = core["c"], core["james"]
    url = f"{NEXT}/machines/studio/permissionRules"
    assert c.get(url, headers=james).status_code == 409                # its node isn't on the stream
    assert c.get(url, headers=core["mac"]).status_code == 403          # people and agents, not nodes
    with stream(c, core["mac"], NODE) as node:
        t, out = in_background(lambda: c.get(url, headers=james))
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.list" and cmd["machine"] == "studio"
        node.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "done", "result": {"lists": {
                            "permissions.allow": ["Bash(gh pr merge:*)"], "autoMode.allow": ["$defaults"]}}}})
        t.join(15)
        r = out["r"]
        assert r.status_code == 200, r.text
        assert r.json() == {"machine": {"value": "studio"}, "file": FILE, "permissionRules": [
            {"list": "PERMISSION_LIST_ALLOW", "rule": "Bash(gh pr merge:*)"},
            {"list": "PERMISSION_LIST_AUTO_MODE_ALLOW", "rule": "$defaults"}]}


def test_what_a_typed_permission_request_may_ask_for(core):  # noqa: F811
    for over, field in (({"rule": ""}, "rule"), ({"rule": "x" * 1001}, "rule"), ({"why": ""}, "why"),
                        ({"list": "PERMISSION_LIST_UNSPECIFIED"}, "list"), ({"thread": {"value": "868"}}, "thread"),
                        ({"machine": {"value": "x" * 129}}, "machine")):
        r = ask(core, **over)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"].startswith(field), (over, r.text)
    assert ask(core, list="permissions.allow").status_code == 400      # /v1's word isn't the enum's
    assert ask(core, thread={"value": "thr_99999"}).status_code == 404
    assert ask(core, who=core["mac"]).status_code == 403               # a node asks for nothing
    assert core["c"].get(f"{NEXT}/permissions/perm_99999", headers=core["james"]).status_code == 404
