"""Renaming channels (James's sidebar, thread 649 [11146]; docs/dev/flatter-board.md): UpdateChannel (PATCH
/v1/workspaces/{ws}/channels/{ch}) and what it changes for the apps and for agents; channels are archived, never
deleted (test_threads_archive), and a DM can't be renamed, archived or left."""

import json

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since
from tests.test_typed_mcp import line

BASE = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def channels(c, who) -> dict[str, dict]:
    """Your channels, by id."""
    return {ch["id"]: ch for ch in ok(c.get(f"{BASE}/channels", headers=who)).get("channels", [])
            if ch["kind"] == "KIND_CHANNEL"}


def events(c, who, after) -> list[dict]:
    return since(c, who, after, limit=500).get("events", [])


def new_channel(c, who, name, text=None) -> str:
    more = {"blocks": [{"text": {"markdown": text}}]} if text else {}
    return ok(c.post(f"{BASE}/channels", json={"name": name, **more}, headers=who), 201)["channel"]["id"]


def dm_with(c, who, handle) -> str:
    return ok(c.post(f"{BASE}/dms:open", json={"members": [{"name": handle.lstrip("@")}]}, headers=who))["channel"]["id"]


def search(c, who, query, **more) -> dict:
    return ok(c.post(f"{BASE}/posts:search", json={"query": query, **more}, headers=who))


def words(post) -> str:
    return post["blocks"][0]["text"]["markdown"]


def test_renaming_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mira = make_token(env["data"], "mira", "member", "human")          # a member, not an owner or admin
    look = new_channel(c, james, "lookdev", "warmer LUT")
    hers = new_channel(c, mira, "mira-notes")
    start = cursor(c, james)

    def rename(ch, name, who=james):
        return c.patch(f"{BASE}/channels/{ch}", json={"name": name, "update_mask": "name"}, headers=who)

    # whoever made it, or the workspace's owners and admins
    r = rename(look, "look", mira)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"
    assert rename(look, "look", scene).status_code == 403
    assert ok(rename(hers, "mira", mira))["channel"]["name"] == "mira"
    # a name as it's written, repeats allowed (ids tell channels apart)
    assert ok(rename(look, "Look Dev"))["channel"]["name"] == "Look Dev"
    got = ok(rename(look, "general"))["channel"]
    assert got["name"] == "general" and got["id"] == look and got["postCount"] == 1
    assert ok(rename(look, "Look dev"))["channel"]["name"] == "Look dev"
    assert rename(look, "").status_code == 422
    r = rename(look, "ch_12")                                       # shaped like an id, it would read as one
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", r.text
    assert rename("ch_999999", "x").status_code == 404
    assert channels(c, james)[look]["name"] == "Look dev"

    # everyone who sees it hears it: a channelUpdated for each change, with the channel as their list has it when
    # they read it
    renamed = [e for e in events(c, scene, start) if "channelUpdated" in e and e["channel"]["id"] == look]
    assert [e["channelUpdated"]["channel"]["name"] for e in renamed] == ["Look dev"] * 3

    # agents name it by its id, never its name, so a rename changes nothing for them
    text, err = call(c, scene, "create_post", channel=look, blocks=["shot 12 is too blue"])
    assert not err and line(text, "channel") == f"“Look dev” ({look})", text
    text, err = call(c, scene, "create_post", channel="#lookdev", blocks=["lost?"])
    assert err, text
    found = search(c, james, "blue", channel={"id": look})
    assert [words(p) for p in found["posts"]] == ["shot 12 is too blue"]

    conn = db.connect(env["data"] / "board.db")
    assert [json.loads(r[0]) for r in conn.execute("SELECT detail FROM audit WHERE action = 'channel.rename' "
                                                   "ORDER BY id")] == [{"from": "mira-notes", "to": "mira"},
                                                                       {"from": "lookdev", "to": "Look Dev"},
                                                                       {"from": "Look Dev", "to": "general"},
                                                                       {"from": "general", "to": "Look dev"}]
    conn.close()


def test_what_a_dm_cant_do(env):
    """One DM per set of people: it can't be renamed, archived or left; and no channel is ever deleted."""
    c, james = env["client"], env["james"]
    dm = dm_with(c, james, "@scene")
    r = c.patch(f"{BASE}/channels/{dm}", json={"name": "us", "update_mask": "name"}, headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    r = c.post(f"{BASE}/channels/{dm}:archive", json={}, headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    r = c.post(f"{BASE}/channels/{dm}:leave", json={}, headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    ch = new_channel(c, james, "scratch")
    assert c.delete(f"{BASE}/channels/{ch}", headers=james).status_code in (404, 405)    # archive it instead
    assert ch in channels(c, james)


def test_the_spec_has_the_routes(env):
    spec = env["client"].get("/v1/openapi.json").json()
    one = spec["paths"]["/v1/workspaces/{workspace.id}/channels/{channel.id}"]
    assert one["patch"]["operationId"] == "updateChannel" and "delete" not in one
    assert one["patch"]["requestBody"]["content"]["application/json"]["schema"]["$ref"].endswith(
        "/UpdateChannelRequest")
    for verb in ("archive", "restore", "join", "leave", "move"):
        assert spec["paths"][f"/v1/workspaces/{{workspace.id}}/channels/{{channel.id}}:{verb}"]["post"][
            "operationId"] == f"{verb}Channel", verb
