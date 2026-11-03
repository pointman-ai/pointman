"""The old /api file routes answer only for files the caller can see, as /v1's do (MB-818, v1/files.py's sees_file): a
file posted in a DM only to the DM's members, a project's file only to its workspace (another workspace's: see
test_workspace_walls), and a node to its whole workspace. Any other file is a 404, as an unknown id is. Deleting one
also takes whoever uploaded it or a workspace's owner or admin (a node: any in its workspace, the dailies' stray
frames), and a post attaches, by id or by a pasted link, only a file its poster can see."""

from messageboard.server import db
from tests.test_api_notes import a_file, asset, in_a_dm
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_server import make_token, publish
from tests.test_server import upload as old_upload
from tests.test_v1 import ok, png


def outsider(env, handle="stranger"):
    """A person on this core who's in none of its workspaces: their token."""
    token = make_token(env["data"], handle, "member", "human")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("DELETE FROM workspace_members WHERE member_id = (SELECT id FROM members WHERE handle = ?)",
                     (handle,))
    finally:
        conn.close()
    return token


def project_file(c, mac, path="scene/renders/cut.png") -> int:
    """A picture the node publishes to a project, which nobody posts: its id."""
    data = png()
    sha = old_upload(c, mac, data, "image/png")
    return publish(c, mac, path, [{"role": "image", "sha256": sha, "name": path.rsplit("/", 1)[-1], "mime": "image/png",
                                   "size": len(data)}])["asset_id"]


def listed(c, who) -> set[int]:
    """The files GET /api/assets and GET /api/feed show `who`: the same, or the test says which differs."""
    assets = {a["id"] for a in ok(c.get("/api/assets", headers=who))}
    feed = {i["asset"]["id"] for i in ok(c.get("/api/feed", headers=who))["items"]}
    assert assets == feed, (assets, feed)
    return assets


def counted(c, who) -> dict[str, int]:
    """GET /api/projects' files per project, as `who` sees them."""
    return {p["slug"]: p["asset_count"] for p in ok(c.get("/api/projects", headers=who))}


def test_a_dm_file_is_not_found_by_anyone_outside_the_dm(env):
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    dm_file, open_file = asset(a_file(c, james, channel=in_a_dm(c, james))), asset(a_file(c, james))
    stranger = outsider(env)
    for who in (editor, stranger):
        for path in (f"/api/assets/{dm_file}", f"/api/assets/{dm_file}/messages"):
            r = c.get(path, headers=who)
            assert r.status_code == 404 and "no such asset" in r.text, (path, r.text)
        assert dm_file not in listed(c, who)
    assert open_file in listed(c, editor) and listed(c, stranger) == set()
    assert counted(c, editor)["board"] == 1 and counted(c, stranger) == {}
    # the apps' own reads: the DM's people see it, where it was posted too, and the node does (its whole workspace's)
    for who in (james, scene, mac):
        assert ok(c.get(f"/api/assets/{dm_file}", headers=who))["id"] == dm_file
        assert {dm_file, open_file} <= listed(c, who)
    assert ok(c.get(f"/v1/node/assets/{dm_file}", headers=mac))["id"] == dm_file
    assert counted(c, scene)["board"] == 2
    where = ok(c.get(f"/api/assets/{dm_file}/messages", headers=scene))
    assert len(where) == 1 and where[0]["channel_title"] == "a DM"
    assert c.get(f"/api/assets/{dm_file + 1000}", headers=james).status_code == 404


def test_a_project_file_is_seen_in_its_workspace_and_nowhere_else(env):
    c, editor, mac = env["client"], env["editor"], env["mac"]
    fid = project_file(c, mac)
    stranger = outsider(env)
    assert ok(c.get(f"/api/assets/{fid}", headers=editor))["id"] == fid      # never posted: its workspace's
    assert counted(c, editor)["scene"] == 1 and fid in listed(c, editor)
    for path in (f"/api/assets/{fid}", f"/v1/node/assets/{fid}", f"/api/assets/{fid}/messages"):
        assert c.get(path, headers=stranger).status_code == 404, path
    assert listed(c, stranger) == set() and counted(c, stranger) == {}


def test_only_its_uploader_or_an_owner_deletes_a_file(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    dana = make_token(env["data"], "dana", "member", "human")                 # a person in the workspace, no owner
    jamess, danas, fid = asset(a_file(c, james)), asset(a_file(c, dana)), project_file(c, mac)
    dm_file = asset(a_file(c, james, channel=in_a_dm(c, james)))
    for aid, status in ((jamess, 403), (fid, 403), (dm_file, 404), (dm_file + 1000, 404)):
        r = c.delete(f"/api/assets/{aid}", headers=dana)
        assert r.status_code == status, (aid, r.text)
    assert {jamess, fid, dm_file} <= listed(c, james)
    assert ok(c.delete(f"/api/assets/{danas}", headers=dana))["deleted"] == danas        # her own upload
    assert ok(c.delete(f"/api/assets/{jamess}", headers=james))["deleted"] == jamess     # the workspace's owner
    assert ok(c.delete(f"/v1/node/assets/{fid}", headers=mac))["deleted"] == fid         # a node, in its workspace
    assert listed(c, james) == {dm_file}
    assert c.delete(f"/api/assets/{dm_file}", headers=outsider(env)).status_code == 404


def test_a_post_attaches_only_files_its_poster_can_see(env):
    c, james, editor = env["client"], env["james"], env["editor"]
    dm_file = asset(a_file(c, james, channel=in_a_dm(c, james)))
    general = channel_id(c, james, "general")
    for path in (f"/api/channels/{general}/messages", f"/api/channels/{general}/threads"):
        r = c.post(path, headers=editor, json={"title": "Look", "body": "look", "attachments": [{"asset_id": dm_file}]})
        assert r.status_code == 400 and f"no asset {dm_file}" in r.text, r.text     # as for an unknown id
    # a pasted link to it posts, without the file
    link = {"body": f"see pointman://asset/{dm_file}"}
    m = ok(c.post(f"/api/channels/{general}/messages", headers=editor, json=link))
    assert m["attachments"] == []
    r = c.post(f"/api/threads/{m['id']}/posts", headers=editor,
               json={"body": "this", "attachments": [{"asset_id": dm_file}]})
    assert r.status_code == 400 and f"no asset {dm_file}" in r.text, r.text
    assert c.get(f"/api/assets/{dm_file}", headers=editor).status_code == 404       # still only the DM's
    # someone in the DM shares it on, by link or by id
    m = ok(c.post(f"/api/channels/{general}/messages", headers=james, json=link))
    assert [x["asset"]["id"] for x in m["attachments"]] == [dm_file]
    assert ok(c.get(f"/api/assets/{dm_file}", headers=editor))["id"] == dm_file
