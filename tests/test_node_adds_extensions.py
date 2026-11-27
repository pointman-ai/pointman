"""`pm add`, `pm remove` and `pm upgrade` with the machine's own node token, no card on anyone's device (James, thread
649 [12177]): a node of the workspace adds an extension to the catalogue, installs it everywhere or on the nodes it
names, follows the jobs it asked for, uninstalls it, takes it out, and updates another node; it sets up MCP servers
too ([12198]). Guests and other workspaces' nodes can't; agents only install and uninstall (MB-586)."""

import pytest

from messageboard.server import db, machines
from tests.fake_ext_node import stream_node
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extension_releases import gh, other_workspace  # noqa: F401  (gh is a fixture)
from tests.test_node_health import PARTS
from tests.test_v1 import app_token, machine_ref as machine

KINDS = ["extension.install", "extension.remove"]
W = "/v1/workspaces/ws_1"


@pytest.fixture(autouse=True)
def stream_on(monkeypatch):
    """Jobs reach the node as commands on its stream (set before env makes core)."""
    monkeypatch.setenv("MB_STREAM", "1")


class Machines(dict):
    """Each test's machines by name, as answers name them ({id, name}): looked up when a test first names one, so a
    machine a node token made (machines.add) is that one, and one nothing has made yet is made, as a node's report
    makes it (TYPES-19), so a request can name it (TYPES-20)."""
    env: dict | None = None

    def __missing__(self, name: str) -> dict:
        self[name] = machine(self.env, name)
        return self[name]


MACHINES = Machines()


@pytest.fixture(autouse=True)
def machines_known(stream_on, gh):  # noqa: F811
    MACHINES.clear()
    MACHINES.env = gh["env"]


def node_token(data, machine: str, workspace_id: int = 1, person: str = "james") -> dict:
    """A machine's node token as a device's app gets one (POST /v1/me/nodes): kind node, the machine's own member,
    bound to it."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            owner = conn.execute("SELECT id FROM members WHERE handle = ?", (person,)).fetchone()[0]
            token, _ = machines.add(conn, owner, workspace_id, None, machine, set(), f"the node on {machine}")
    finally:
        conn.close()
    return {"Authorization": f"Bearer {token}"}


def catalogue(c, headers) -> dict:
    """The workspace's extensions by id (ListExtensions)."""
    r = c.get(f"{W}/extensions", headers=headers)
    assert r.status_code == 200, r.text
    return {e["id"]: e for e in r.json()["extensions"]}


def machines_of(scope: dict) -> list[str] | str:
    """A scope as today's said it: "all", or the machines'."""
    return "all" if scope.get("all") else [m["name"] for m in scope.get("machines", [])]


def on(*machines) -> list[dict]:
    return [MACHINES[m] for m in machines]


def audited(data, action: str) -> list[str]:
    conn = db.connect(data / "board.db")
    try:
        return [r[0] for r in conn.execute("""SELECT m.handle FROM audit a JOIN members m ON m.id = a.member_id
                                              WHERE a.action = ? ORDER BY a.id""", (action,))]
    finally:
        conn.close()


def test_a_node_adds_installs_uninstalls_and_removes_with_its_own_token(gh):  # noqa: F811
    c, data = gh["client"], gh["env"]["data"]
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    ws = f"{W}/extensions"

    # into the catalogue, from its own repo, as `pm add rota` does
    r = c.post(ws, json={"repo": "rota"}, headers=studio)
    assert r.status_code == 201, r.text
    ext = r.json()["extension"]
    assert (ext["version"], ext["source"]["repo"]) == ("0.6.0", "pointman-ai/mb-rota")
    assert "rota" in catalogue(c, gh["james"])

    with stream_node(c, studio, node="studio", machine="studio", kinds=KINDS) as s, \
            stream_node(c, loft, node="loft", machine="loft", kinds=KINDS) as lo:
        # on the nodes it names: only those are sent it
        r = c.post(f"{ws}/rota:install", json={"nodes": on("loft")}, headers=studio)
        assert r.status_code == 200, r.text
        assert (machines_of(r.json()["scope"]), [j["machine"] for j in r.json()["jobs"]]) == (["loft"], on("loft"))
        job = r.json()["jobs"][0]["job"]["id"]
        cmd = lo.command()
        assert (cmd["id"], cmd["kind"], cmd["params"]) == \
            (int(job.removeprefix("job_")), "extension.install", {"id": "rota", "version": "0.6.0"})
        # the node follows it, as `pm add` does: in the open jobs, then by itself once it's done
        assert [j["id"] for j in c.get(f"{W}/jobs", params={"open": "true"}, headers=studio).json()["jobs"]] == [job]
        lo.report(cmd["id"], "done", "Rota 0.6.0 is running on loft")
        got = c.get(f"{W}/jobs/{job}", headers=studio)
        assert got.status_code == 200, got.text
        asker = {m["id"]: m["handle"] for m in got.json()["linked"]["members"]}[got.json()["job"]["requestedBy"]["id"]]
        assert (got.json()["job"]["state"], asker) == ("STATE_DONE", "studio")

        # everywhere: every node there now, and those that join later
        r = c.post(f"{ws}/rota:install", json={}, headers=studio)
        assert r.status_code == 200 and r.json()["scope"] == {"all": True}, r.text
        assert sorted(j["machine"]["name"] for j in r.json()["jobs"]) == ["loft", "studio"]
        assert (s.command()["kind"], lo.command()["kind"]) == ("extension.install", "extension.install")

        # off one node, then off every one
        r = c.post(f"{ws}/rota:uninstall", json={"nodes": on("studio")}, headers=loft)
        assert r.status_code == 200 and machines_of(r.json()["scope"]) == ["loft"], r.text
        assert s.command()["kind"] == "extension.remove"
        r = c.post(f"{ws}/rota:uninstall", json={}, headers=loft)
        assert r.status_code == 200 and r.json()["scope"] == {}, r.text

    # and out of the catalogue
    assert c.delete(f"{ws}/rota", headers=loft).json() == {"versions": 1}
    assert "rota" not in catalogue(c, gh["james"])
    assert c.delete(f"{ws}/rota", headers=loft).status_code == 404
    # each change is the node's, in the audit
    assert audited(data, "extension.install") == ["studio", "studio"]
    assert audited(data, "extension.remove") == ["loft", "loft"]
    assert audited(data, "extension.unlisted") == ["loft"]


def test_a_node_sees_only_the_jobs_it_asked_for(gh):  # noqa: F811
    c, data, james = gh["client"], gh["env"]["data"], gh["james"]
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    with stream_node(c, studio, node="studio", machine="studio", kinds=KINDS):
        mine = c.post(f"{W}/extensions/blender:install", json={"nodes": on("studio")},
                      headers=studio).json()["jobs"][0]["job"]["id"]
    # a render for studio, which now runs Blender (its heartbeat says so), with the file it takes (CreateJob checks both)
    beat = {"hostname": "studio", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": beat}, headers=studio).status_code == 200
    theirs = c.post(f"{W}/jobs", json={"job": {"kind": "blender.render", "machine": MACHINES["studio"],
                                               "params": {"extension": {"file": "/loft/shot.blend"}}}}, headers=james)
    assert theirs.status_code == 201, theirs.text
    theirs = theirs.json()["job"]["id"]
    ids = lambda h: [j["id"] for j in c.get(f"{W}/jobs", headers=h).json().get("jobs", [])]  # noqa: E731
    # a person sees both; the node that asked sees its own; another node neither
    assert {mine, theirs} <= set(ids(james))
    assert ids(studio) == [mine]
    assert c.get(f"{W}/jobs/{theirs}", headers=studio).status_code == 404
    assert ids(loft) == []
    assert c.get(f"{W}/jobs/{mine}", headers=loft).status_code == 404


def test_a_node_updates_another_but_never_signs_in_for_a_person(gh):  # noqa: F811
    """`pm upgrade --nodes studio` from loft: health read and an update asked, with loft's token."""
    c, data = gh["client"], gh["env"]["data"]
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=studio).status_code == 200
    health = c.get(f"{W}/health", params={"machine": "studio"}, headers=loft)
    assert health.status_code == 200 and [n["machine"] for n in health.json()["health"]] == on("studio")

    def fix(h, part, action):
        return c.post(f"{W}/health:fix", headers=h, json={"fixes": [
            {"machine": MACHINES["studio"], "part": part, "action": f"ACTION_{action.upper()}"}]})

    r = fix(loft, "harness/claude", "update")
    assert r.status_code == 200, r.text
    job = r.json()["jobs"][0]["job"]["id"]
    assert c.get(f"{W}/jobs/{job}", headers=loft).json()["job"]["kind"] == "health.fix"
    # a sign-in stays its person's
    r = fix(loft, "extension/swap/work", "auth")
    assert r.status_code == 403 and "@james's to do" in r.json()["error"]["message"]


def test_a_node_asks_another_for_a_fresh_report(gh):  # noqa: F811
    """`pm upgrade --nodes studio` from loft asks studio to check again first (ttystay, thread 9175 [13210]): a
    report from before core's last deploy says studio's node is up to date when it isn't."""
    c, data = gh["client"], gh["env"]["data"]
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=studio).status_code == 200
    r = c.post(f"{W}/health:check", json={"machine": MACHINES["studio"]}, headers=loft)
    assert r.status_code == 200, r.text
    [job] = r.json()["jobs"]
    assert (job["machine"], job["action"]) == (MACHINES["studio"], "ACTION_CHECK")
    got = c.get(f"{W}/jobs/{job['job']['id']}", headers=loft).json()["job"]
    assert (got["kind"], got["machine"]) == ("health.check", MACHINES["studio"])
    assert audited(data, "health.check") == []      # a check changes nothing, so nothing to audit
    # another workspace's node asks nothing here
    other_workspace(data)
    acme = node_token(data, "acme-mac", workspace_id=2, person="olive")
    assert c.post(f"{W}/health:check", json={"machine": MACHINES["studio"]}, headers=acme).status_code == 404


def test_guests_agents_and_other_workspaces_nodes_cant(gh):  # noqa: F811
    c, board, data, james = gh["client"], gh["env"], gh["env"]["data"], gh["james"]
    ws = f"{W}/extensions"
    assert c.post(ws, json={"repo": "rota"}, headers=james).status_code == 201
    studio = node_token(data, "studio")
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=studio)
    fix = {"fixes": [{"machine": MACHINES["studio"], "part": "harness/claude", "action": "ACTION_UPDATE"}]}

    def refused(h) -> list[int]:
        return [c.post(ws, json={"repo": "rota"}, headers=h).status_code,
                c.post(f"{ws}/rota:install", json={"nodes": on("studio")}, headers=h).status_code,
                c.post(f"{ws}/rota:uninstall", json={"nodes": on("studio")}, headers=h).status_code,
                c.delete(f"{ws}/rota", headers=h).status_code,
                c.post(f"{W}/health:fix", json=fix, headers=h).status_code]

    # an agent may install and uninstall what the catalogue has, but not bring a repo in or take one out (MB-586:
    # tests/test_agents_add_extensions.py); a member who is not an owner or admin may do none of it
    assert refused(board["scene"]) == [403, 200, 200, 403, 403]
    guest = app_token(data, "editor", "iPad")
    conn = db.connect(data / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'member' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'editor')")
        # (the test board's "editor" is an agent, which may install and uninstall)
        assert refused(guest)[:4] == [403, 200, 200, 403]
        # a guest
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'editor')")
    finally:
        conn.close()
    assert refused(guest) == [403] * 5
    # another workspace's node: this workspace isn't there for it, and nor are its jobs and health
    other_workspace(data)
    acme = node_token(data, "acme-mac", workspace_id=2, person="olive")
    assert refused(acme) == [404] * 5
    assert c.get(f"{W}/jobs", headers=acme).status_code == 404
    assert c.get(f"{W}/health", headers=acme).status_code == 404
    assert "rota" in catalogue(c, james)


def test_a_node_sets_up_mcp_servers_but_hands_out_no_secret_it_isnt_shared(gh):  # noqa: F811
    """`pm add --url` and `pm remove` of an MCP server with the node's token, no card (James, thread 649 [12198]).
    A secret it names must be shared with the node, as with a person, so a node can't hand agents a person's."""
    from tests.test_mcp_servers import store

    c, board, data, james = gh["client"], gh["env"], gh["env"]["data"], gh["james"]
    studio = node_token(data, "studio")
    ws = f"{W}/mcp-servers"
    conn = db.connect(data / "board.db")
    try:
        store(conn, "LINEAR_KEY", {"studio": "s"})                            # james's
    finally:
        conn.close()
    linear = {"transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}
    keyed = {"name": "linear", "mcpServer": {**linear, "headers": {"Authorization": "secret:LINEAR_KEY"}}}
    r = c.post(ws, json=keyed, headers=studio)
    assert r.status_code == 400 and "isn't shared with you" in r.json()["error"]["message"]

    r = c.post(ws, json={"name": "linear", "mcpServer": linear}, headers=studio)
    assert r.status_code == 201, r.text
    assert r.json()["mcpServer"]["scope"] == {"all": True}                  # on every node
    spark = {"transport": "TRANSPORT_STDIO", "command": "npx", "args": ["-y", "spark-mcp"],
             "scope": {"machines": on("studio")}}
    r = c.post(ws, json={"name": "spark", "mcpServer": spark}, headers=studio)
    assert r.status_code == 201, r.text
    listed = catalogue(c, james)
    assert {i for i, e in listed.items() if e["kind"] == "KIND_MCP"} == {"linear", "spark"}
    assert (listed["linear"]["scope"], listed["spark"]["scope"]) == ({"all": True}, {"machines": on("studio")})
    assert audited(data, "mcp_server.add") == ["studio", "studio"]

    # agents, members and guests still can't; nor can another workspace's node
    other_workspace(data)
    acme = node_token(data, "acme-mac", workspace_id=2, person="olive")
    figma = {"name": "figma", "mcpServer": {"transport": "TRANSPORT_HTTP", "url": "https://x.dev/mcp"}}
    for h, code in ((board["scene"], 403), (acme, 404)):
        assert c.post(ws, json=figma, headers=h).status_code == code
        assert c.delete(f"{ws}/linear", headers=h).status_code == code

    assert c.delete(f"{ws}/linear", headers=studio).status_code == 200
    assert c.delete(f"{ws}/spark", headers=studio).status_code == 200
    assert audited(data, "mcp_server.remove") == ["studio", "studio"]
