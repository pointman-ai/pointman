"""Jobs' calls from jobs_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes: asked for
by people and agents, cancelled by whoever asked or a person, read by a node only when it asked."""

import pytest

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_v1 import machine_ref as machine

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

NEXT = "/v1/workspaces/ws_1"


def ask(c, who, **more):
    return c.post(f"{NEXT}/jobs", headers=who, json={"job": {"kind": "node_ping",
                                                             "params": {"nodePing": {"delayMs": "1.500s"}},
                                                             "machine": {"name": "studio"}}, **more})


def test_a_job_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    studio = machine(env, "studio")
    r = ask(c, scene)
    assert r.status_code == 201, r.text
    job = r.json()["job"]
    assert job["id"].startswith("job_") and job["kind"] == "node_ping" and job["state"] == "STATE_QUEUED"
    assert job["params"] == {"nodePing": {"delayMs": "1.500s"}} and job["machine"] == studio
    assert job["requestedBy"]["id"].startswith("mem_") and job["requestedBy"]["name"] == "scene"
    assert job["createdAt"].endswith("Z")
    assert [(m["id"], m["handle"]) for m in r.json()["linked"]["members"]] == [(job["requestedBy"]["id"], "scene")]
    assert c.get(f"{NEXT}/jobs/{job['id']}", headers=james).json()["job"] == job
    # the same request_id makes the job once
    once = ask(c, james, requestId="retry-1").json()["job"]
    assert ask(c, james, requestId="retry-1").json()["job"]["id"] == once["id"]

    listed = c.get(f"{NEXT}/jobs", headers=james, params={"open": "true"}).json()["jobs"]
    assert [j["id"] for j in listed] == [once["id"], job["id"]]          # the newest first
    assert c.get(f"{NEXT}/jobs", headers=james, params={"state": "done"}).json() == {"linked": {}}
    assert len(c.get(f"{NEXT}/jobs", headers=james, params={"kind": "node_ping"}).json()["jobs"]) == 2
    first = c.get(f"{NEXT}/jobs", headers=james, params={"limit": 1}).json()
    assert [j["id"] for j in first["jobs"]] == [once["id"]] and first["page"]["next"]
    rest = c.get(f"{NEXT}/jobs", headers=james, params={"after": first["page"]["next"]}).json()
    assert [j["id"] for j in rest["jobs"]] == [job["id"]] and "page" not in rest

    # a node sees only what it asked for, and asks for nothing here
    assert c.get(f"{NEXT}/jobs", headers=env["mac"]).json() == {"linked": {}}
    assert c.get(f"{NEXT}/jobs/{job['id']}", headers=env["mac"]).status_code == 404
    assert ask(c, env["mac"]).status_code == 403

    # whoever asked, or a person, cancels
    r = c.post(f"{NEXT}/jobs/{once['id']}:cancel", headers=scene)
    assert r.status_code == 403 and "whoever asked" in r.text
    r = c.post(f"{NEXT}/jobs/{job['id']}:cancel", headers=scene)
    assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_CANCELLED", r.text
    assert c.post(f"{NEXT}/jobs/{once['id']}:cancel", headers=james).json()["job"]["state"] == "STATE_CANCELLED"


def test_what_the_job_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "Not A Kind"}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "job.kind"
    r = c.post(f"{NEXT}/jobs", headers=james, json={})
    assert r.status_code == 422 and "job" in r.text
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "nothing.here"}})
    assert r.status_code == 400 and "unknown kind" in r.text           # /v1's own check, through
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "node_ping", "status": "done"}})
    assert r.status_code == 400                                         # an unknown field
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "node_ping", "params": {"rescan": {}}}})
    assert r.status_code == 422 and "node_ping takes node_ping, not rescan" in r.text
    assert c.get(f"{NEXT}/jobs/job_99999", headers=james).status_code == 404
    assert c.get(f"{NEXT}/jobs/99", headers=james).status_code == 422


def test_an_extension_command_posts_its_result_in_a_channel(env):  # noqa: F811
    from tests.test_board import channel_id
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    job = {"kind": "resolve_render", "params": {"extension": {"timeline": "Cut 2"}}}
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": job, "channel": {"id": f"ch_{general}"}})
    assert r.status_code == 201, r.text
    assert r.json()["job"]["params"] == {"extension": {"timeline": "Cut 2", "channel_id": general}}
    taken = c.post("/v1/node/requests/claim", json={"kinds": ["resolve_render"]}, headers=env["mac"]).json()
    assert taken["id"] == int(r.json()["job"]["id"].removeprefix("job_"))
    assert taken["params"] == {"timeline": "Cut 2", "channel_id": general}         # as its node takes it
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": job, "channel": {"id": "ch_999999"}})
    assert r.status_code == 404
    r = c.post(f"{NEXT}/jobs", headers=james,
               json={"job": {"kind": "node_ping"}, "channel": {"id": f"ch_{general}"}})
    assert r.status_code == 422 and "own params say where it posts" in r.text


def test_a_channel_for_a_command_that_never_posts_says_so():
    """EXT-110: a command that posts its result itself takes channel_id; one whose closed params have none never posts,
    so a channel for it is refused with why, not only that channel_id wasn't expected (linear.create, before 0.7.1)."""
    from messageboard.typed.jobs import no_channel
    closed = {"type": "object", "properties": {"team": {"type": "string"}}, "additionalProperties": False}
    assert no_channel("linear.create", closed) == \
        "channel: linear.create doesn't post to a channel (its params have no channel_id): leave out channel"
    assert no_channel("resolve.render", {**closed, "properties": {"channel_id": {"type": "integer"}}}) is None
    assert no_channel("dailies.rescan", {"type": "object"}) is None           # open params: channel_id may be read


def test_a_render_split_across_machines(env):  # noqa: F811
    from tests.test_board import channel_id
    from tests.test_server import make_token
    c, james, scene = env["client"], env["james"], env["scene"]
    nixos = make_token(env["data"], "nixos", "daemon", "agent")
    for headers, host in ((env["mac"], "studio"), (nixos, "nixos")):
        hb = {"hostname": host, "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
        assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=headers).status_code == 200
    general = channel_id(c, james, "general")

    def split(who=scene, **more):
        job = {"kind": "blender.render", "params": {"extension": {"file": "messageboard://asset/5", "frames": "1-50"}},
               **more.pop("job", {})}
        return c.post(f"{NEXT}/jobs", headers=who, json={"job": job, "channel": {"id": f"ch_{general}"},
                                                         "split": True, **more})

    r = split(requestId="loft-1")
    assert r.status_code == 201, r.text
    render = r.json()["job"]
    assert render["state"] == "STATE_RUNNING" and render["message"] == "split into 10 parts for nixos, studio"
    assert render["params"]["extension"]["split"] == {"parts": 10, "frames": 50}
    rid = int(render["id"].removeprefix("job_"))
    first = c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "nixos"}, headers=nixos).json()
    assert first["params"] == {"file": "messageboard://asset/5", "frames": "1-5",       # a part, as a node claims it
                               "part": {"of": rid, "index": 1, "count": 10}}
    assert split(requestId="loft-1").json()["job"]["id"] == render["id"]           # a retry makes it once

    machine(env, "nixos")
    for more, status, why in (({"job": {"machine": {"name": "nixos"}}}, 422, "leave out job.machine"),
                              ({"job": {"params": {"extension": {"file": "/loft.blend", "frames": "1-5"}}}}, 422,
                               "share_file(as_is=True)"),
                              ({"job": {"kind": "resolve_render"}}, 422, "can be split")):
        r = split(**more)
        assert r.status_code == status and why in r.text, r.text


def test_a_part_its_node_finished_first_isnt_cancelled(env):  # noqa: F811
    """A cancel that reads a part open, whose node finishes it before the cancel's UPDATE: the part is done, so its
    render runs on and the other parts stay queued. (A trigger stands in for the node: it makes the cancel a done.)"""
    from messageboard.server import db
    from tests.test_server import make_token
    c, james = env["client"], env["james"]
    nixos = make_token(env["data"], "nixos", "daemon", "agent")
    for headers, host in ((env["mac"], "studio"), (nixos, "nixos")):
        hb = {"hostname": host, "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
        assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=headers).status_code == 200
    job = {"kind": "blender.render", "params": {"extension": {"file": "messageboard://asset/5", "frames": "1-50"}}}
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": job, "split": True})
    assert r.status_code == 201, r.text
    rid = int(r.json()["job"]["id"].removeprefix("job_"))
    conn = db.connect(env["data"] / "board.db")
    part = conn.execute("SELECT id FROM requests WHERE parent_id = ? ORDER BY id LIMIT 1", (rid,)).fetchone()[0]
    conn.execute("""CREATE FUNCTION t_finished_first() RETURNS trigger LANGUAGE plpgsql AS $$
                    BEGIN IF NEW.status = 'cancelled' THEN NEW.status := 'done'; END IF; RETURN NEW; END $$""")
    conn.execute(f"CREATE TRIGGER t_finished_first BEFORE UPDATE ON requests FOR EACH ROW "
                 f"WHEN (OLD.id = {int(part)}) EXECUTE FUNCTION t_finished_first()")
    try:
        r = c.post(f"{NEXT}/jobs/job_{part}:cancel", headers=james)
        assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_DONE", r.text
        render = conn.execute("SELECT status, message FROM requests WHERE id = ?", (rid,)).fetchone()
        assert render[0] == "running" and "was cancelled" not in (render[1] or ""), render
        left = conn.execute("SELECT COUNT(*) FROM requests WHERE parent_id = ? AND status = 'queued'", (rid,))
        assert left.fetchone()[0] == 9
    finally:
        conn.execute("DROP TRIGGER t_finished_first ON requests")
        conn.execute("DROP FUNCTION t_finished_first()")
        conn.close()


def test_an_extension_command_is_checked_before_it_queues(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    job = {"kind": "blender.render", "params": {"extension": {"file": "/loft/shot.blend"}}}

    def ask(**more):
        return c.post(f"{NEXT}/jobs", headers=james, json={"job": {**job, **more}})
    assert ask().status_code == 201                         # for no machine in particular: it waits for one
    machine(env, "nixos"), machine(env, "studio")
    r = ask(machine={"name": "nixos"})
    assert r.status_code == 422 and "nixos isn't running Blender right now. Machines that are: none" in r.text
    hb = {"hostname": "nixos", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=mac).status_code == 200
    assert ask(machine={"name": "nixos"}).status_code == 201
    r = ask(machine={"name": "studio"})
    assert r.status_code == 422 and "Machines that are: nixos" in r.text
    r = ask(params={"extension": {"frames": "1-5"}})
    assert r.status_code == 422 and "blender.render: 'file' is a required property" in r.text
    r = ask(kind="blender.explode")
    assert r.status_code == 400 and "Extensions' commands:" in r.text and "blender.render" in r.text


def test_a_job_names_only_whom_its_reader_may_see(env):  # noqa: F811
    """A job asked for by someone outside the workspace who wrote nothing here: their id, never their name or card
    (convert.member_seen)."""
    from messageboard.server import db
    from tests.test_server import make_token
    c, james = env["client"], env["james"]
    make_token(env["data"], "ghost", "member", "agent")
    conn = db.connect(env["data"] / "board.db")
    ghost = conn.execute("SELECT id FROM members WHERE handle = 'ghost'").fetchone()[0]
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (ghost,))
    jid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, workspace_id, created_at, updated_at)
                          VALUES ('node_ping', '{}', 'ghost', ?, 1, 0, 0) RETURNING id""", (ghost,)).fetchone()[0]
    conn.close()
    got = c.get(f"{NEXT}/jobs/job_{jid}", headers=james).json()
    assert got["job"]["requestedBy"] == {"id": f"mem_{ghost}"} and got["linked"] == {}


def test_a_harness_on_a_stream_node_reads_ready(tmp_path, monkeypatch):
    """An agent's harness card is ready while a node of the workspace has it installed: said only on the stream, which
    the Rust core reads from node_streams while the node's heartbeat is fresh."""
    from fastapi.testclient import TestClient

    from messageboard.server import db
    from messageboard.server.app import create_app
    from tests.test_server import make_token
    from tests.test_stream import HELLO, connect

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac, james = make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "james", "member", "human")
        make_token(tmp_path, "scene", "member", "agent")
        conn = db.connect(tmp_path / "board.db")
        conn.execute("UPDATE tokens SET kind = 'node' WHERE name = 'mac'")
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, harness, source, updated_at)
                        VALUES (?, 1, 'claude', 'test', 0)""", (scene,))
        jid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, workspace_id, created_at,
                                                    updated_at) VALUES ('node_ping', '{}', 'scene', ?, 1, 0, 0)
                              RETURNING id""", (scene,)).fetchone()[0]
        conn.close()
        assert c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio"}}, headers=mac).status_code == 200

        def card() -> dict:
            got = c.get(f"{NEXT}/jobs/job_{jid}", headers=james).json()["linked"]
            return next(e for e in got["extensions"] if e["id"] == "claude")
        assert card()["state"] == "STATE_AVAILABLE"
        with connect(c, mac, {**HELLO, "harnesses": [{"id": "claude", "version": "2.1.0", "how": "pointman"}]}):
            assert card()["state"] == "STATE_READY"
        assert card()["state"] == "STATE_AVAILABLE"


def test_a_card_only_python_makes_is_pythons(env):  # noqa: F811
    """A job naming the github extension: its card is Python's alone (v1/extensions.py `_github`), so the Rust core
    passes the request to Python's, whose answer it is."""
    from messageboard.server import db
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("""INSERT INTO requests (kind, params, created_by, workspace_id, created_at, updated_at)
                          VALUES ('extension.install', '{"id": "github", "version": "1.0.0", "want": ""}', 'james', 1,
                                  0, 0) RETURNING id""").fetchone()[0]
    conn.close()
    r = c.get(f"{NEXT}/jobs/job_{jid}", headers=james)
    assert r.status_code == 200 and r.headers["x-pointman-core"] == "python"
    assert r.json()["job"]["params"]["extensionInstall"]["extension"]["id"] == "github"



def test_a_harness_command_asked_for_is_a_harness_command_job(env):  # noqa: F811
    """AGC-99: `create_job(kind="aider.version")` is the job `/aider version` makes, a harness.command its node runs
    (ext_commands.job), on a machine whose health has the harness: never a kind no node takes. The Rust core passes it
    to Python's."""
    from tests.conftest import put_in_catalogue
    from tests.test_ext_commands import AIDER, AIDER_VERSION
    c, james = env["client"], env["james"]
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": AIDER + AIDER_VERSION})
    r = c.post("/v1/node/health", headers=env["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/aider", "kind": "harness", "name": "Aider", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": {"kind": "aider.version", "machine": {"name": "studio"}}})
    assert r.status_code == 201 and r.headers["x-pointman-core"] == "python", r.text
    job = r.json()["job"]
    assert job["kind"] == "harness.command" and job["machine"]["name"] == "studio"
    assert job["params"] == {"harnessCommand": {"harness": {"id": "aider"}, "command": "aider.version",
                                                "args": ["--version"]}}
