"""Jobs' calls from jobs_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes: asked for
by people and agents, cancelled by whoever asked or a person, read by a node only when it asked."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_v1 import machine_ref as machine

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


def test_an_extension_command_posts_its_result_in_a_thread(env):  # noqa: F811
    from tests.test_board import channel_id
    c, james = env["client"], env["james"]
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages", json={"body": "Render it"},
                  headers=james).json()
    job = {"kind": "resolve_render", "params": {"extension": {"timeline": "Cut 2"}}}
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": job, "thread": {"id": f"thr_{root['id']}"}})
    assert r.status_code == 201, r.text
    assert r.json()["job"]["params"] == {"extension": {"timeline": "Cut 2", "thread_id": root["id"]}}
    taken = c.post("/v1/node/requests/claim", json={"kinds": ["resolve_render"]}, headers=env["mac"]).json()
    assert taken["id"] == int(r.json()["job"]["id"].removeprefix("job_"))
    assert taken["params"] == {"timeline": "Cut 2", "thread_id": root["id"]}         # as its node takes it
    r = c.post(f"{NEXT}/jobs", headers=james, json={"job": job, "thread": {"id": "thr_999999"}})
    assert r.status_code == 404
    r = c.post(f"{NEXT}/jobs", headers=james,
               json={"job": {"kind": "node_ping"}, "thread": {"id": f"thr_{root['id']}"}})
    assert r.status_code == 422 and "own params say where it posts" in r.text


def test_a_thread_for_a_command_that_never_posts_says_so():
    """EXT-110: a command that posts its result itself takes thread_id; one whose closed params have none never posts,
    so a thread for it is refused with why, not only that thread_id wasn't expected (linear.create, before 0.7.1)."""
    from messageboard.typed.jobs import no_thread
    closed = {"type": "object", "properties": {"team": {"type": "string"}}, "additionalProperties": False}
    assert no_thread("linear.create", closed) == \
        "thread: linear.create doesn't post to a thread (its params have no thread_id): leave out thread"
    assert no_thread("resolve.render", {**closed, "properties": {"thread_id": {"type": "integer"}}}) is None
    assert no_thread("dailies.rescan", {"type": "object"}) is None           # open params: thread_id may be read


def test_a_render_split_across_machines(env):  # noqa: F811
    from tests.test_board import channel_id
    from tests.test_server import make_token
    c, james, scene = env["client"], env["james"], env["scene"]
    nixos = make_token(env["data"], "nixos", "daemon", "agent")
    for headers, host in ((env["mac"], "studio"), (nixos, "nixos")):
        hb = {"hostname": host, "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
        assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=headers).status_code == 200
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages", json={"body": "Loft"},
                  headers=james).json()

    def split(who=scene, **more):
        job = {"kind": "blender.render", "params": {"extension": {"file": "messageboard://asset/5", "frames": "1-50"}},
               **more.pop("job", {})}
        return c.post(f"{NEXT}/jobs", headers=who, json={"job": job, "thread": {"id": f"thr_{root['id']}"},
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
