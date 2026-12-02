"""A job's board files (MB-817): the node running a job fetches each file its params name through
GET /v1/node/requests/{id}/assets/{asset}, which answers only for a file the member who asked for the job can see, in
the node's own workspace (MB-818's sees_file), never with the node's own access. A job with no member (a panel's, an MCP
server's) fetches none; another node's job, or one that isn't running, is a 404, as an unknown one is."""

from messageboard.server import db
from tests.test_api_assets import project_file
from tests.test_api_notes import a_file, asset, in_a_dm
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_server import make_token
from tests.test_v1 import ok


def queue(c, who) -> int:
    return int(ok(c.post("/v1/workspaces/ws_1/jobs", headers=who, json={"job": {"kind": "node_ping"}}), 201)["job"]["id"][4:])


def a_job(c, who, node) -> int:
    """A job `who` asks for, which `node` takes: its id."""
    rid = queue(c, who)
    assert ok(c.post("/api/requests/claim", headers=node, json={"kinds": ["node_ping"]}))["id"] == rid
    return rid


def sql(env, query, args=()):
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute(query, args)
    finally:
        conn.close()


def fetched(c, node, rid, fid):
    return c.get(f"/v1/node/requests/{rid}/assets/{fid}", headers=node)


def test_a_job_gets_only_the_files_its_member_can_see(env):
    c, james, editor, mac = env["client"], env["james"], env["editor"], env["mac"]
    dm_file, open_file = asset(a_file(c, james, channel=in_a_dm(c, james))), asset(a_file(c, james))
    # the node itself sees its whole workspace's files, the DM's too: a job never fetches with that
    assert ok(c.get(f"/v1/node/assets/{dm_file}", headers=mac))["id"] == dm_file

    theirs = a_job(c, editor, mac)                 # @editor isn't in james's DM with scene
    r = fetched(c, mac, theirs, dm_file)
    assert r.status_code == 404 and "can see" in r.text, r.text
    got, seen = ok(fetched(c, mac, theirs, open_file)), ok(c.get(f"/api/assets/{open_file}", headers=editor))
    shas = [[f["sha256"] for f in v["files"]] for v in got["versions"]]
    assert got["id"] == open_file and shas == [[f["sha256"] for f in v["files"]] for v in seen["versions"]], \
        "the file as GET /api/assets/{id} gives it"
    assert shas[0][0]
    assert fetched(c, mac, theirs, open_file + 1000).status_code == 404

    james_job = a_job(c, james, mac)              # the DM's own person
    assert ok(fetched(c, mac, james_job, dm_file))["id"] == dm_file


def test_a_job_with_no_member_gets_no_file(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    fid = asset(a_file(c, james))
    rid = a_job(c, james, mac)
    sql(env, "UPDATE requests SET member_id = NULL WHERE id = ?", (rid,))      # a panel's or an MCP server's job
    r = fetched(c, mac, rid, fid)
    assert r.status_code == 403 and "no member" in r.text, r.text


def test_only_the_node_running_the_job_gets_its_files(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    fid = asset(a_file(c, james))
    rid = a_job(c, james, mac)
    other = make_token(env["data"], "studio", "daemon", "agent")
    assert fetched(c, other, rid, fid).status_code == 404, "another node's job"
    assert fetched(c, james, rid, fid).status_code == 403, "an app's token: nodes only"
    assert ok(fetched(c, mac, rid, fid))["id"] == fid
    ok(c.patch(f"/api/requests/{rid}", headers=mac, json={"status": "done"}))
    assert fetched(c, mac, rid, fid).status_code == 404, "a job that has ended"
    queued = queue(c, james)
    assert fetched(c, mac, queued, fid).status_code == 404, "a job nobody has taken"


def test_a_job_gets_files_in_its_nodes_workspace_only(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    fid = project_file(c, mac)                    # workspace 1's, which james sees
    rid = a_job(c, james, mac)
    assert ok(fetched(c, mac, rid, fid))["id"] == fid
    # the file's project moves to a workspace james is in too, and the node isn't
    sql(env, "INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'other', 'Other', 0)")
    sql(env, """INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
                SELECT 2, id, 'member', 0 FROM members WHERE handle = 'james'""")
    sql(env, "UPDATE projects SET workspace_id = 2 WHERE id = (SELECT project_id FROM assets WHERE id = ?)", (fid,))
    assert ok(c.get(f"/api/assets/{fid}", headers=james))["id"] == fid, "james sees it, in workspace 2"
    assert fetched(c, mac, rid, fid).status_code == 404, "a file outside the node's workspace"
