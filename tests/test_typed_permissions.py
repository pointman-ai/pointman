"""Permission rules' calls from permissions_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's
/v1 routes. A request is a card in its channel; an owner approves it signed by their device, or declines it, through
an app; a machine's rules are read by its node. Without a list, the rule's form says which list (MB-722)."""

from tests.test_permissions import FILE, NODE, RULE, a_device, in_background, payload, sql
from tests.test_permissions import studio  # noqa: F401  (a fixture)
from tests.test_terminals import core, next_of, sign, stream  # noqa: F401  (core: a fixture)

NEXT = "/v1/workspaces/ws_1"


def newest(c, who, channel) -> dict:
    """A channel's newest post (ListPosts, newest first)."""
    r = c.get(f"{NEXT}/posts", headers=who, params={"channel": channel, "order": "ORDER_NEWEST", "limit": 1})
    assert r.status_code == 200, r.text
    return r.json()["posts"][0]


def ask_of(post) -> dict:
    """A card's ask block."""
    return next(b["ask"] for b in post["blocks"] if "ask" in b)


def ask(core, who=None, **over):
    """scene (an agent on studio) asks for a rule in the channel."""
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    body = {"rule": RULE, "list": "PERMISSION_LIST_ALLOW", "why": "the Mac's key stops asking",
            "channel": {"id": core["channel"]}, **over}
    body = {k: v for k, v in body.items() if v is not None}   # (list=None: the list the rule's form says)
    return core["c"].post(f"{NEXT}/permissions", headers=who or core["scene"], json=body)


def test_a_rule_asked_approved_signed_and_declined_through_the_typed_routes(core, studio):  # noqa: F811
    c, james, scene = core["c"], core["james"], core["scene"]
    k, fp = a_device(core)
    r = ask(core)
    assert r.status_code == 201, r.text
    perm = r.json()["permission"]
    card = newest(c, james, core["channel"])
    assert r.json()["post"] == {"id": card["id"]} and ask_of(card)["permission"]["id"] == perm["id"]
    assert perm["id"].startswith("perm_")
    asker = next(m for m in r.json()["linked"]["members"] if m["handle"] == "scene")
    assert {k_: v for k_, v in perm.items() if k_ != "id"} == {
        "rule": RULE, "list": "PERMISSION_LIST_ALLOW", "machine": studio, "file": FILE,
        "why": "the Mac's key stops asking", "askedBy": {"id": asker["id"], "name": "scene"}, "state": "STATE_OPEN"}
    # the same card asked again, and read
    assert ask(core).json()["permission"]["id"] == perm["id"]
    got = c.get(f"{NEXT}/permissions/{perm['id']}", headers=scene)
    assert got.status_code == 200 and got.json()["permission"] == perm

    url = f"{NEXT}/permissions/{perm['id']}:approve"
    v1_perm = {**ask_of(card)["permission"], "id": perm["id"]}   # what the device signs: the card's words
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
        assert approved["state"] == "STATE_APPROVED" and approved["decidedBy"] == {"id": me["id"], "name": "james"} and approved["device"] == fp
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.add" and cmd["params"]["signed"] == signed   # unchanged
        assert c.post(url, headers=james, json={"signed": sign(k, fp, **payload(v1_perm))}).status_code == 409

    # declining: a person's, owners only
    other = ask(core, rule="Bash(ls:*)").json()["permission"]
    url = f"{NEXT}/permissions/{other['id']}:decline"
    assert c.post(url, headers=scene).status_code == 403
    assert c.post(url, headers=core["editor"]).status_code == 403   # a person, not an owner
    r = c.post(url, headers=james)
    assert r.status_code == 200 and r.json()["permission"]["state"] == "STATE_DECLINED", r.text
    assert c.post(url, headers=james).status_code == 409


def test_what_a_machine_has_through_the_typed_route(core, studio):  # noqa: F811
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
        assert r.json() == {"machine": studio, "file": FILE, "permissionRules": [
            {"list": "PERMISSION_LIST_ALLOW", "rule": "Bash(gh pr merge:*)"},
            {"list": "PERMISSION_LIST_AUTO_MODE_ALLOW", "rule": "$defaults"}]}


def test_what_a_typed_permission_request_may_ask_for(core):  # noqa: F811
    for over, field in (({"rule": ""}, "rule"), ({"rule": "x" * 1001}, "rule"), ({"why": ""}, "why"),
                        ({"list": "PERMISSION_LIST_UNSPECIFIED"}, "list"), ({"channel": {"id": "868"}}, "channel"),
                        ({"machine": {"name": "x" * 129}}, "machine")):
        r = ask(core, **over)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"].startswith(field), (over, r.text)
    assert ask(core, list="permissions.allow").status_code == 400      # /v1's word isn't the enum's
    assert ask(core, channel={"id": "ch_99999"}).status_code == 404
    assert ask(core, who=core["mac"]).status_code == 403               # a node asks for nothing
    assert core["c"].get(f"{NEXT}/permissions/perm_99999", headers=core["james"]).status_code == 404


def test_without_a_list_a_rule_goes_in_the_list_its_form_says(core, studio):  # noqa: F811
    """James, 649 [27159]: "ask once and that permission is given to agents on that node" (MB-722). An agent's ask
    is always for its machine's settings file: a Claude Code rule in permissions.allow, checked as an agent's rule
    always was, and one in words in autoMode.allow."""
    c, james, scene = core["c"], core["james"], core["scene"]
    r = ask(core, rule="Bash(gh pr view:*)", list=None, why="to read the PR's checks")
    assert r.status_code == 201, r.text
    perm = r.json()["permission"]
    asker = next(m for m in r.json()["linked"]["members"] if m["handle"] == "scene")
    assert {k: v for k, v in perm.items() if k != "id"} == {
        "rule": "Bash(gh pr view:*)", "list": "PERMISSION_LIST_ALLOW", "machine": studio, "file": FILE,
        "why": "to read the PR's checks", "askedBy": {"id": asker["id"], "name": "scene"}, "state": "STATE_OPEN"}
    card = newest(c, james, core["channel"])
    assert r.json()["post"] == {"id": card["id"]} and ask_of(card)["permission"]["id"] == perm["id"]
    words = "Reading a pull request's checks on any of James's repos"
    r = ask(core, rule=words, list=None)
    assert r.status_code == 201 and r.json()["permission"]["list"] == "PERMISSION_LIST_AUTO_MODE_ALLOW", r.text
    assert ask(core, rule=f"  {words} ", list=None).json()["permission"]["id"] == r.json()["permission"]["id"]
    # a Claude Code rule's checks, with permissions.allow named or not (boardsmith, 649 [27192]): a bare command,
    # a whole tool, Pointman's own commands, sudo; and a tool with a space before its bracket isn't words
    r = ask(core, rule="Bash(ffmpeg)", list=None)
    assert r.status_code == 400 and "Bash(ffmpeg:*)" in r.json()["error"]["message"]
    for rule in ("Bash", "Bash(pointman token create x:*)", "Bash(sudo:*)", "Write"):
        for named in (None, "PERMISSION_LIST_ALLOW"):
            assert ask(core, rule=rule, list=named).status_code == 400, (rule, named)
    r = ask(core, rule="Bash (gh pr merge:*)", list=None)
    assert r.status_code == 400 and "no space before its bracket" in r.json()["error"]["message"], r.text
    assert ask(core, who=james, rule="Bash(sudo:*)", list="PERMISSION_LIST_DENY", machine={"name": "studio"}).status_code == 201
    # a machine named, and a person's ask: the same lists
    assert ask(core, rule="Bash(ls:*)", list=None, machine={"name": "studio"}).status_code == 201
    r = ask(core, who=james, rule="Bash(ls -la:*)", list=None, machine={"name": "studio"})
    assert r.status_code == 201 and r.json()["permission"]["list"] == "PERMISSION_LIST_ALLOW", r.text
    assert ask(core, who=scene, rule="Bash(ls:*)", list=None, channel={"id": "ch_99999"}).status_code == 404
