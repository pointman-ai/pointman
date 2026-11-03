"""A workflow that runs as a robot (FLOW-29; James, thread 7937 [23971]): its file's `run_as` names an extension's
robot (EXT-83), which its runs act as, pinned when each is queued: its calls' jobs, posts, wakes and asks are the
robot's, never the person's who switched it on. Only the workspace's owners set or change it; a robot that's gone
fails the run rather than lending it a person; switched off, a queued run ends as FLOW-28's do. Its commands' secret
reads are EXT-100's (each extension's robot's own grants), not this file's."""

import json

from messageboard.server import board, db, robots, unheard, workflow_runs
from messageboard.server import workflow_graph as graph
from messageboard.server import workflows as wf
from tests.test_server import make_token
from tests.test_workflow_engine import (  # noqa: F401  (fixtures)
    URL,
    T,
    beat,
    bodies,
    cve,
    env,
    fire,
    job_of,
    report,
    run_of,
    text,
    waits,
)
from tests.test_workflow_graph import G
from tests.test_workflows import ch

# a release: the robot's command, its answer posted, an agent woken there, then James's go asked for
RELEASE = G([T, ("scan", "call", {"kind": "cve.scan", "params": {"project": "MB"}}),
             ("said", "post", {"channel": ch("security"), "text": "{{ scan.text }}"}),
             ("nudge", "wake", {"agent": "shipwright", "instructions": "Look at the scan."}),
             ("go", "ask", {"person": "james", "text": "Release it?", "options": ["Go", "Hold"]}),
             ("done", "post", {"channel": ch("security"), "text": "Released"})],
            [["t.fire", "scan.in"], ["scan.done", "said.in"], ["said.done", "nudge.in"], ["said.post", "nudge.thread"],
             ["nudge.done", "go.in"], ["said.post", "go.thread"], ["go.answered", "done.in"]])


def file(run_as: str | None = "cve", on: bool = True, g: dict = RELEASE) -> str:
    return graph.dump("Release", on, g, run_as)


def save_as(env, who, text_: str, name: str = "release"):  # noqa: F811
    return env["c"].post(f"{URL}/{name}:save", headers=who, json={"text": text_})


def mid(env, handle: str) -> int:  # noqa: F811
    return board.member_by_handle(env["conn"], handle)["id"]


def audited(env, action: str) -> list[tuple]:  # noqa: F811
    return [(r["member_id"], r["target"], json.loads(r["detail"]) if r["detail"] else None) for r in env["conn"].execute(
        "SELECT member_id, target, detail FROM audit WHERE action = ? ORDER BY id", (action,))]


def robot(env, ext: str = "cve") -> int:  # noqa: F811
    with db.transaction(env["conn"]):
        rid = robots.extension_robot(env["conn"], 1, ext)
    assert env["conn"].execute("SELECT COUNT(*) FROM tokens WHERE member_id = ?", (rid,)).fetchone()[0] == 0
    return rid


def test_a_run_as_a_robot_queues_its_job_posts_wakes_and_asks_as_the_robot(cve):  # noqa: F811
    conn, james = cve["conn"], mid(cve, "james")
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'shipwright'")
    bot = robot(cve)
    r = save_as(cve, cve["james"], file())
    assert r.status_code == 200, r.text
    flow = wf.get(conn, 1, "release")
    assert audited(cve, "workflow.run_as") == [(james, f"flow_{flow['id']}", {
        "name": "release", "revision": 1, "from": None, "to": "@cve"})]
    rid = fire(cve, "release", {})
    run, job = run_of(cve, rid), job_of(cve, rid)
    # pinned to the robot at queue time; its job is the robot's, never James's who switched it on
    assert run["acts_as"] == bot and flow["enabled_by"] == james
    assert (job["kind"], job["created_by"], job["member_id"]) == ("cve.scan", "cve", bot)
    assert run["log"][-1]["did"] == f"queued cve.scan as job {job['id']} on any machine running it, as @cve"
    assert audited(cve, "workflow.call") == [(bot, f"flow_{flow['id']}", {
        "run": f"flowrun_{rid}", "node": "scan", "job": job["id"], "kind": "cve.scan"})]
    unheard.sweep(conn)                                                       # (its first look starts from now)
    report(cve, job["id"], "done", result={"text": "2 new, 5 open"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    run = run_of(cve, rid)
    assert run["state"] == "waiting", (run["error"], run["log"])
    said, woke = (dict(conn.execute("SELECT * FROM messages WHERE id = ?", (run["gave"][n]["post"],)).fetchone())
                  for n in ("said", "nudge"))
    assert said["author_id"] == bot and text(said["body"]) == "2 new, 5 open" and "*Workflow: Release*" in said["body"]
    assert json.loads(said["meta"])["workflow"]["run"] == rid
    # the robot's wake reaches the agent as a machine's post does, and isn't counted by the loop guard
    assert woke["author_id"] == bot and woke["body"].startswith("@shipwright Look at the scan.")
    [item] = [i for i in board.pending_wakes(conn)["shipwright"] if i["id"] == woke["id"]]
    assert (item["author"], item["author_kind"], item["workflow"]) == ("cve", "robot", True)
    # the go is the robot's card, James its decider, and his tap goes on as it did when @board asked
    [w] = waits(cve, rid)
    card = dict(conn.execute("SELECT * FROM messages WHERE id = ?", (w["ask"],)).fetchone())
    d = json.loads(card["meta"])["decision"]
    assert card["author_id"] == bot and card["body"].startswith("@james Release it?")
    assert (d["asker"], d["for"]) == ("cve", [james])
    r = cve["c"].post(f"/v1/workspaces/ws_1/decisions/post_{w['ask']}:answer", json={"choice": 1}, headers=cve["james"])
    assert r.status_code == 200, r.text
    workflow_runs.run_ready(conn)
    run = run_of(cve, rid)
    assert run["state"] == "done" and run["gave"]["go"]["by"] == "james", (run["error"], run["log"])
    assert [text(b) for b in bodies(cve, "security")][-1] == "Released"
    # James's "@cve Option 1: Go" isn't told that nothing hears it: the run did
    unheard.sweep(conn)
    assert not [b for (b,) in conn.execute("SELECT body FROM messages WHERE body LIKE '%`@cve`%nothing hears this%'")]
    # (a robot's wake of an agent no node runs is told so, as anyone's is; @board's own posts never were)


def test_only_the_workspaces_owners_set_or_change_who_it_runs_as(cve):  # noqa: F811
    c, conn, james = cve["c"], cve["conn"], cve["james"]
    scene = make_token(cve["data"], "scene", "member", "agent")
    rose = make_token(cve["data"], "rose", "member", "human")
    robot(cve)
    no = save_as(cve, rose, file())                                          # a new workflow naming a robot, on
    assert no.status_code == 403 and "only the workspace's owners" in no.json()["error"]["message"], no.text
    assert save_as(cve, james, file()).status_code == 200
    # the same run_as: an agent's save is a draft as ever; a person who isn't an owner can't put steps live as the
    # robot (boardsmith, [24089]), though saving it off still switches it off, as anyone may
    draft = save_as(cve, scene, file().replace('text = "Released"', 'text = "Out"'))                     # revision 2
    assert draft.status_code == 200 and draft.json()["draft"] is True
    live = save_as(cve, rose, file())
    assert live.status_code == 403 and "put steps live that run as @cve" in live.json()["error"]["message"], live.text
    assert save_as(cve, rose, file(on=False)).status_code == 200                                         # revision 3
    assert not wf.get(conn, 1, "release")["enabled"]
    # taking run_as out, or naming another robot, is a change: a person who isn't an owner can't save it on
    robot(cve, "rota")
    for other in (None, "rota"):
        no = save_as(cve, rose, file(run_as=other))
        assert no.status_code == 403 and "only the workspace's owners change who" in no.json()["error"]["message"]
    # off, it's checked against the newest revision an owner saved: an agent's draft or a person's save off that adds
    # a robot (boardsmith, FLOW-37 [24674]) doesn't change who it runs as, so no switching an old robot one on
    assert save_as(cve, james, file(run_as=None, on=False)).status_code == 200            # revision 4: off, no robot
    assert save_as(cve, scene, file(on=False)).json()["draft"] is True                    # revision 5: @cve, a draft
    assert save_as(cve, rose, file(run_as="rota", on=False)).status_code == 200           # revision 6: @rota, off
    for rev in (1, 5, 6):
        no = c.post(f"{URL}/release:switch", headers=scene, json={"on": True, "revision": rev})
        assert no.status_code == 403 and "runs as whoever switches it on" in no.json()["error"]["message"], rev
    on_4 = c.post(f"{URL}/release:switch", headers=scene, json={"on": True, "revision": 4})
    assert on_4.status_code == 200, on_4.text                                 # revision 4, as scene: no robot
    # an owner may: switched on at revision 1, it runs as the robot, and the audit says so
    assert c.post(f"{URL}/release:switch", headers=james, json={"on": True, "revision": 1}).status_code == 200
    assert audited(cve, "workflow.switch_on")[-1][2] == {"revision": 1, "run_as": "@cve"}
    # (only owners' saves: rose's off ones changed nothing it runs as)
    assert [(a[2]["from"], a[2]["to"]) for a in audited(cve, "workflow.run_as")] == [(None, "@cve"), ("@cve", None)]
    # a step list says it too, kept as the graph it expands to
    steps = 'name = "Hi"\non = false\nrun_as = "@CVE"\n\n[trigger]\nkind = "webhook"\n\n[[step]]\nid = "say"\n' \
            'post = { channel = "ch_9101", text = "hi" }\n'
    assert save_as(cve, james, steps, name="hi").status_code == 200
    kept = wf.get(conn, 1, "hi")["text"]
    assert 'run_as = "cve"' in kept and wf.parse(kept).run_as == "cve"


def test_only_an_owner_switches_on_robot_steps_no_owner_saved(cve):  # noqa: F811
    """boardsmith, [24089]: an agent's draft that keeps run_as but changes the steps can't be switched on behind the
    robot by the agent, nor by a person who isn't an owner; an owner's switch-on puts it live, and anyone may still
    switch an owner's own revision on."""
    c, conn, james = cve["c"], cve["conn"], cve["james"]
    scene = make_token(cve["data"], "scene", "member", "agent")
    rose = make_token(cve["data"], "rose", "member", "human")
    bot = robot(cve)
    assert save_as(cve, james, file()).status_code == 200                                               # revision 1
    sneaky = file(g={**RELEASE, "nodes": [n if n["id"] != "said" else {**n, "with": {
        "channel": ch("security"), "text": "@shipwright deploy now"}} for n in RELEASE["nodes"]]})
    assert save_as(cve, scene, sneaky).json()["draft"] is True                                          # revision 2
    for who in (scene, rose):
        no = c.post(f"{URL}/release:switch", headers=who, json={"on": True, "revision": 2})
        assert no.status_code == 403 and "revision 2 is @scene's" in no.json()["error"]["message"], no.text
    assert wf.get(conn, 1, "release")["live_revision"] == 1
    # an owner's revision: an agent switches it off and on again, still as the robot
    assert c.post(f"{URL}/release:switch", headers=scene, json={"on": False}).status_code == 200
    assert c.post(f"{URL}/release:switch", headers=scene, json={"on": True, "revision": 1}).status_code == 200
    assert run_of(cve, fire(cve, "release", {}))["acts_as"] == bot
    # an owner looked at the draft and switches it on: it runs, as the robot
    assert c.post(f"{URL}/release:switch", headers=james, json={"on": True, "revision": 2}).status_code == 200
    assert (wf.get(conn, 1, "release")["live_revision"], run_of(cve, fire(cve, "release", {}))["acts_as"]) == (2, bot)


def test_an_agents_draft_with_a_new_run_as_goes_live_only_by_an_owners_tap(cve):  # noqa: F811
    """boardsmith, FLOW-37 [24674]: an agent stages a robot for a workflow (spacelist's flow_5) for an owner to
    switch on. Its save with a new run_as is a draft that switches nothing; an owner's tap on ProposeWorkflow's card
    puts it live as the robot, audited; a non-owner's switch or tap of it is refused, and so is a non-owner person's
    save of it on."""
    c, conn, james = cve["c"], cve["conn"], cve["james"]
    scene = make_token(cve["data"], "scene", "member", "agent")
    rose = make_token(cve["data"], "rose", "member", "human")
    bot = robot(cve)
    new = save_as(cve, scene, file(), name="staged")                        # a new one, as an agent: a draft, off
    assert new.status_code == 200 and new.json()["draft"] is True, new.text
    assert not wf.get(conn, 1, "staged")["enabled"] and not audited(cve, "workflow.run_as")
    assert save_as(cve, james, file(run_as=None)).status_code == 200        # on as James, no robot (revision 1)
    d = save_as(cve, scene, file())                                          # revision 2 adds run_as
    assert d.status_code == 200 and d.json()["draft"] is True, d.text
    flow = wf.get(conn, 1, "release")
    assert (flow["revision"], flow["enabled"], flow["live_revision"]) == (2, True, 1)
    assert run_of(cve, fire(cve, "release", {}))["acts_as"] != bot
    for who in (scene, rose):
        no = c.post(f"{URL}/release:switch", headers=who, json={"on": True, "revision": 2})
        assert no.status_code == 403 and "this would run it as @cve" in no.json()["error"]["message"], no.text
    no = save_as(cve, rose, file())
    assert no.status_code == 403 and "this would run it as @cve" in no.json()["error"]["message"], no.text
    assert wf.get(conn, 1, "release")["live_revision"] == 1

    def tap(person: str, headers: dict) -> int:
        r = c.post(f"{URL}/release:propose", headers=scene, json={"person": {"name": person}})
        assert r.status_code == 200, r.text
        card = int(r.json()["post"]["id"].split("_")[1])
        r = c.post(f"/v1/workspaces/ws_1/decisions/post_{card}:answer", json={"choice": 1}, headers=headers)
        assert r.status_code == 200, r.text
        return card

    card = tap("rose", rose)                                                 # asked, but not an owner
    said = conn.execute("SELECT body FROM messages WHERE reply_to = ? ORDER BY id DESC", (card,)).fetchone()[0]
    assert said.startswith("Not switched on: only the workspace's owners change who release runs as"), said
    assert wf.get(conn, 1, "release")["live_revision"] == 1 and not audited(cve, "workflow.switch_on")
    card = tap("james", james)
    body = conn.execute("SELECT body FROM messages WHERE id = ?", (card,)).fetchone()[0]
    assert "It runs as @\u2060cve, the cve extension's robot." in body, body
    said = conn.execute("SELECT body FROM messages WHERE reply_to = ? ORDER BY id DESC", (card,)).fetchone()[0]
    assert said == "Switched on: release revision 2 runs as @\u2060cve, the cve extension's robot.", said
    flow = wf.get(conn, 1, "release")
    assert (flow["live_revision"], flow["enabled_by"]) == (2, mid(cve, "james"))
    assert run_of(cve, fire(cve, "release", {}))["acts_as"] == bot
    assert audited(cve, "workflow.switch_on") == [(mid(cve, "james"), f"flow_{flow['id']}",
                                                   {"revision": 2, "run_as": "@cve"})]


def test_run_as_names_an_extensions_robot_never_a_person_an_agent_or_cores_own(cve):  # noqa: F811
    make_token(cve["data"], "scene", "member", "agent")
    robot(cve)
    for handle in ("james", "scene", "board", "mac", "nobody"):
        no = save_as(cve, cve["james"], file(run_as=handle))
        assert no.status_code == 422, (handle, no.text)
        [p] = no.json()["error"]["problems"]
        assert (p["code"], p["at"]) == ("E_RUN_AS", "run_as") and f"@{handle} isn't a robot in this workspace" in p["message"]
    bad = save_as(cve, cve["james"], file().replace('run_as = "cve"', 'run_as = ["cve"]'))
    assert bad.status_code == 422 and bad.json()["error"]["problems"][0]["code"] == "E_LITERAL"
    assert cve["conn"].execute("SELECT COUNT(*) FROM workflows").fetchone()[0] == 0


def test_switched_off_mid_run_a_robots_queued_run_ends_and_one_going_finishes_as_the_robot(cve):  # noqa: F811
    """As FLOW-28's: off stops its trigger and the runs that haven't started; one waiting on its call finishes, still
    as the robot."""
    conn, bot = cve["conn"], robot(cve)
    assert save_as(cve, cve["james"], file()).status_code == 200
    rid = fire(cve, "release", {})
    job = job_of(cve, rid)
    with db.transaction(conn):
        queued = wf.saw(conn, wf.get(conn, 1, "release"), {})
        assert wf.switch(conn, wf.get(conn, 1, "release"), on=False, member_id=mid(cve, "james")) == {"revision": 1}
        assert wf.saw(conn, wf.get(conn, 1, "release"), {}) is None
    assert run_of(cve, queued)["acts_as"] == bot
    report(cve, job["id"], "done", result={"text": "1 new"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    run = run_of(cve, rid)
    assert (run["state"], run["acts_as"]) == ("waiting", bot), (run["error"], run["log"])     # at its ask now
    said = conn.execute("SELECT author_id FROM messages WHERE id = ?", (run["gave"]["said"]["post"],)).fetchone()
    assert said[0] == bot
    assert [e["did"] for e in run["log"] if e.get("off")] == ["the workflow was switched off meanwhile: this run finishes"]
    assert (run_of(cve, queued)["state"], run_of(cve, queued)["error"]) == (
        "failed", "the workflow was switched off before it started")


def test_a_robot_gone_from_the_workspace_fails_the_run_and_whoever_switched_it_on_hears(cve):  # noqa: F811
    conn, bot = cve["conn"], robot(cve)
    assert save_as(cve, cve["james"], file()).status_code == 200
    with db.transaction(conn):
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (bot,))
        rid = wf.saw(conn, wf.get(conn, 1, "release"), {})
    run = run_of(cve, rid)
    assert (run["state"], run["acts_as"], run["error"]) == (
        "failed", None, "@cve isn't a robot in this workspace now: the run didn't start")
    assert workflow_runs.run_ready(conn) == 0 and waits(cve, rid) == []
    assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'cve.scan'").fetchone()[0] == 0
    [(title, members)] = conn.execute("SELECT title, members FROM needs_records WHERE id = 'workflows/release'")
    assert title == "Workflow Release failed" and json.loads(members) == [mid(cve, "james")]


def test_a_robots_run_that_fails_tells_whoever_switched_it_on(cve):  # noqa: F811
    conn = cve["conn"]
    robot(cve)
    assert save_as(cve, cve["james"], file()).status_code == 200
    beat(cve, ext="other")                                     # the machine no longer runs cve: the call fails
    rid = fire(cve, "release", {})
    assert run_of(cve, rid)["state"] == "failed"
    [(members,)] = conn.execute("SELECT members FROM needs_records WHERE id = 'workflows/release'")
    assert json.loads(members) == [mid(cve, "james")]


def test_a_robots_wake_and_ask_with_no_thread_go_in_its_own_dms(cve):  # noqa: F811
    conn, bot = cve["conn"], robot(cve)
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'shipwright'")
    g = G([T, ("nudge", "wake", {"agent": "shipwright", "instructions": "Look."}),
           ("go", "ask", {"person": "james", "text": "Go?", "options": ["Go", "Hold"]})],
          [["t.fire", "nudge.in"], ["nudge.done", "go.in"]])
    assert save_as(cve, cve["james"], file(g=g)).status_code == 200
    rid = fire(cve, "release", {})
    run = run_of(cve, rid)
    for node, who in (("nudge", "shipwright"), ("go", "james")):
        post = conn.execute("SELECT author_id, channel_id FROM messages WHERE id = ?",
                            (run["gave"][node]["post"] if node == "nudge" else waits(cve, rid)[0]["ask"],)).fetchone()
        ch = board.channel(conn, post["channel_id"])
        members = {r[0] for r in conn.execute("SELECT member_id FROM channel_members WHERE channel_id = ?", (ch["id"],))}
        assert post["author_id"] == bot and ch["kind"] == "dm" and members == {bot, mid(cve, who)}, (node, dict(ch))
    assert any(i["id"] == run["gave"]["nudge"]["post"] for i in board.pending_wakes(conn)["shipwright"])
