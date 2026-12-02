"""Workspaces' and members' calls from workspaces_service.proto and people_service.proto (TYPES-5): through /next, in
protobuf's standard JSON, each answering what today's /v1 route does, and refusing what it refuses (who may call,
owners' and admins' calls, the values protovalidate checks)."""

import pytest

from messageboard import __version__
from messageboard.server.v1 import API_VERSION
from tests.fake_waker import channel
from tests.test_server import make_token
from tests.test_terminals import core  # noqa: F401  (a fixture: james the owner, on a device; editor; scene; mac)
from tests.test_v1 import ok

NEXT = "/v1"
WS = f"{NEXT}/workspaces/ws_1"


def ids(rows, key="id"):
    return [r[key] for r in rows]


def test_workspaces_and_their_status(core):  # noqa: F811
    c, james, scene, mac = core["c"], core["james"], core["scene"], core["mac"]
    r = c.get(f"{NEXT}/workspaces", headers=james)
    assert r.status_code == 200, r.text
    assert r.json()["workspaces"] == [{"id": "ws_1", "slug": "james", "name": "James's board",
                                       "role": "ROLE_OWNER", "traceDays": 90}]
    got = c.get(f"{WS}", headers=scene)
    assert got.status_code == 200 and got.json()["workspace"]["id"] == "ws_1"
    assert got.json()["workspace"]["role"] != "ROLE_OWNER"
    # a node reads them too, as on /v1
    assert c.get(f"{NEXT}/workspaces", headers=mac).status_code == 200
    # one you're not in, or no workspace at all, isn't found; nor is a name none has (1 is a slug's shape, not an id's)
    olive = make_token(core["data"], "olive", "member", "human")
    assert c.get(f"{NEXT}/workspaces/ws_99", headers=olive).status_code == 404
    assert c.get(f"{NEXT}/workspaces/1", headers=james).status_code == 404

    s = c.get(f"{WS}/status", headers=james)
    assert s.status_code == 200, s.text
    status = s.json()["workspaceStatus"]
    assert status["version"] == __version__ and status["api"] == API_VERSION
    assert status["storage"] == "STORAGE_LOCAL" and status["database"] in ("DATABASE_SQLITE", "DATABASE_POSTGRES")
    assert status["time"].endswith("Z") and status["counts"].get("files", 0) == 0          # none uploaded yet


@pytest.mark.both_cores
def test_members_one_member_and_unlocking(core):  # noqa: F811
    c, james, scene, editor, mac = core["c"], core["james"], core["scene"], core["editor"], core["mac"]
    r = c.get(f"{WS}/members", headers=james)
    assert r.status_code == 200, r.text
    members = r.json()["members"]
    kinds = [m["kind"] for m in members]                               # people first
    assert kinds == sorted(kinds, key=lambda k: k != "KIND_PERSON") and "KIND_AGENT" in kinds
    by = {m["handle"]: m for m in members}
    assert by["james"]["kind"] == "KIND_PERSON" and by["james"]["role"] == "ROLE_OWNER"
    assert by["scene"]["kind"] == "KIND_AGENT" and by["scene"]["unlockAll"] is False
    # only agents, a page at a time
    agents = c.get(f"{WS}/members", headers=james, params={"kind": "agent"}).json()["members"]
    assert agents and {m["kind"] for m in agents} == {"KIND_AGENT"}
    first = c.get(f"{WS}/members", headers=james, params={"limit": 1}).json()
    assert ids(first["members"]) == ids(members)[:1] and first["page"]["next"] == "1"
    rest = c.get(f"{WS}/members", headers=james, params={"after": first["page"]["next"]}).json()
    assert ids(rest["members"]) == ids(members)[1:] and "next" not in rest.get("page", {})
    assert c.get(f"{WS}/members", headers=james, params={"after": "mem_1"}).status_code == 422
    assert c.get(f"{WS}/members", headers=mac).status_code == 200

    # one member, by handle (with its @ or without) or by id
    for who in ("scene", "@scene", by["scene"]["id"]):
        one = c.get(f"{WS}/members/{who}", headers=james)
        assert one.status_code == 200, (who, one.text)
        assert one.json()["member"] == by["scene"]
    assert c.get(f"{WS}/members/nobody", headers=james).status_code == 404
    assert c.get(f"{WS}/members/mem_99999", headers=james).status_code == 404

    # an owner opens everything up for scene, audited; the change list is the fields given
    r = c.patch(f"{WS}/members/scene", headers=james, json={"changes": {"unlockAll": True}})
    assert r.status_code == 200, r.text
    assert r.json()["member"]["unlockAll"] is True
    assert ok(c.get("/v1/me/progress", headers=scene))["myProgress"]["unlockAll"] is True
    assert c.get(f"{WS}/members/scene", headers=james).json()["member"]["unlockAll"] is True
    r = c.patch(f"{WS}/members/scene", headers=james, json={"changes": {"unlockAll": False}, "updateMask": "unlockAll"})
    assert r.status_code == 200 and r.json()["member"]["unlockAll"] is False
    # only unlock_all changes here; a member's own name is theirs (UpdateMe)
    r = c.patch(f"{WS}/members/scene", headers=james, json={"changes": {"unlockAll": True}, "updateMask": "handle"})
    assert r.status_code == 422 and "handle" in r.text
    r = c.patch(f"{WS}/members/scene", headers=james, json={"changes": {"handle": "other"}})
    assert r.status_code == 422 and "only unlock_all" in r.text
    # owners and admins only, and people only
    assert c.patch(f"{WS}/members/scene", headers=editor, json={"changes": {"unlockAll": True}}).status_code == 403
    r = c.patch(f"{WS}/members/scene", headers=scene, json={"changes": {"unlockAll": True}})
    assert r.status_code == 403 and "people" in r.text


def test_a_profile_and_its_posts(core):  # noqa: F811
    c, james, scene = core["c"], core["james"], core["scene"]
    ch = f"ch_{channel(core['data'], 'Profiles', 'scene', 'post 0')}"
    made = [ok(c.post(f"{WS}/posts", headers=scene, json={"channel": {"id": ch}, "blocks": [
        {"text": {"markdown": f"post {i}"}}]}), 201)["post"]["id"] for i in (1, 2)]
    r = c.get(f"{WS}/members/scene/profile", headers=james, params={"limit": 2})
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["member"]["handle"] == "scene" and got["profile"]["member"] == {"id": got["member"]["id"], "name": "scene"}
    assert (got["profile"]["posts"], got["profile"]["channelsMade"]) == (3, 1)
    assert got["profile"]["channels"][0] == {"channel": {"id": ch}, "posts": 3}
    # newest first, each a Post; the channels and author they name come once, beside them
    assert ids(got["posts"]) == made[::-1]
    assert [b["text"]["markdown"] for p in got["posts"] for b in p["blocks"]] == ["post 2", "post 1"]
    assert [a["post"] for a in got["activity"]] == [{"id": p["id"]} for p in got["posts"]]
    assert "threads" not in got["linked"]
    assert got["linked"]["channels"] == [{"id": ch, "kind": "KIND_CHANNEL", "name": "Profiles"}]
    assert [m["handle"] for m in got["linked"]["members"]] == ["scene"]
    older = c.get(f"{WS}/members/scene/profile", headers=james, params={"after": got["page"]["next"]}).json()
    assert older["posts"][0]["blocks"][0]["text"]["markdown"] == "post 0"
    assert c.get(f"{WS}/members/scene/profile", headers=james, params={"limit": 101}).status_code == 422
    assert c.get(f"{WS}/members/nobody/profile", headers=james).status_code == 404


def test_api_calls_and_the_audit_are_owners_and_admins(core):  # noqa: F811
    c, james, editor, scene = core["c"], core["james"], core["editor"], core["scene"]
    from messageboard.server import api_usage

    api_usage.flush(core["data"] / "board.db")
    assert c.get("/api/channels", headers=james).status_code == 200   # who still calls /api
    api_usage.flush(core["data"] / "board.db")
    r = c.get(f"{WS}/apiCalls", headers=james, params={"days": 7})
    assert r.status_code == 200, r.text
    # by route and caller (this test's own token: a flush left running by an earlier test can land here too)
    calls = {(a["method"], a["route"], a["caller"]): a for a in r.json()["apiCalls"]}
    mine = calls[("GET", "/api/channels", "james")]
    assert (mine["count"], mine["kind"]) == (1, "TOKEN_KIND_APP") and mine["lastAt"].endswith("Z")
    assert not any(route.startswith("/v1") for _, route, _ in calls)    # /v1 isn't counted
    assert c.get(f"{WS}/apiCalls", headers=james, params={"days": 31}).status_code == 422
    assert c.get(f"{WS}/apiCalls", headers=editor).status_code == 403

    # something audited: an app signed out
    from tests.test_terminals import pair_from

    other = pair_from(c, james, "Spare iPad")
    gone = next(a for a in ok(c.get("/v1/me/apps", headers=other))["apps"] if a.get("current"))["id"]
    assert ok(c.delete(f"/v1/me/apps/{gone}", headers=james)) == {}
    r = c.get(f"{WS}/auditEvents", headers=james, params={"limit": 1})
    assert r.status_code == 200, r.text
    got = r.json()
    e = got["auditEvents"][0]
    james_id = ok(c.get("/v1/me", headers=james))["me"]["id"]
    assert (e["action"], e["target"], e["by"], e["byKind"]) == ("app.sign_out", {"app": {"id": gone}}, {"id": james_id, "name": "james"},
                                                                "TOKEN_KIND_APP")
    assert e["detail"] == {"name": "Spare iPad"} and e["at"].endswith("Z") and e["app"]["id"].startswith("app_")
    assert [m["handle"] for m in got["linked"]["members"]] == ["james"]
    more = c.get(f"{WS}/auditEvents", headers=james, params={"after": got["page"]["next"]}).json()
    assert more["auditEvents"][0] != e
    assert c.get(f"{WS}/auditEvents", headers=james, params={"limit": 0}).status_code == 422
    assert c.get(f"{WS}/auditEvents", headers=editor).status_code == 403
    assert c.get(f"{WS}/auditEvents", headers=scene).status_code == 403
    # someone no longer in the workspace is named by id, never by a summary of theirs
    from messageboard.server import audit, db

    olive = make_token(core["data"], "olive", "member", "human")
    olive_id = ok(c.get("/v1/me", headers=olive))["me"]["id"]
    cx = db.connect(core["data"] / "board.db")
    try:
        audit.record(cx, int(olive_id[4:]), "test.left", "post_1", workspace_id=1)
        cx.execute("DELETE FROM workspace_members WHERE member_id = ?", (int(olive_id[4:]),))
    finally:
        cx.close()
    got = c.get(f"{WS}/auditEvents", headers=james, params={"limit": 1}).json()
    assert got["auditEvents"][0]["by"] == {"id": olive_id} and got["auditEvents"][0]["target"] == {
        "post": {"id": "post_1"}}
    # (Linked has the post its target names, and that post's author: olive is in neither)
    assert "olive" not in [m["handle"] for m in got.get("linked", {}).get("members", [])]
