"""An extension's own slash commands and the posts it answers with (MB-276; thread 649 [3966], [3970]):
`/tally bump 3` in a thread runs its command on the machine it's on, the machine's post shows the answer's
text and blocks, and a tap on one of its buttons runs that command as the person who tapped it."""

import time
from pathlib import Path

import pytest

from messageboard.extensions import manifest
from messageboard.server import db, pane_agents
from tests.conftest import put_in_catalogue
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_charts import loss_spec
from tests.test_v1 import app_token

TALLY = """[extension]
id = "tally"
name = "Tally"
version = "0.1.0"
publisher = "aurelio"
summary = "Counts things."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "tally"]
runtime = "python3.12"

[[commands]]
kind = "tally.usage"
title = "Usage"
params = { type = "object", properties = {} }
slash = "usage"
summary = "How much each counter has used"

[[commands]]
kind = "tally.bump"
title = "Bump"
params = { type = "object", properties = { by = { type = "integer", description = "how much" } }, required = ["by"] }
slash = "bump"

[[commands]]
kind = "tally.reset"
title = "Reset"
params = { type = "object", properties = {} }

[[events]]
name = "tally.counted"
description = "A count changed."

[[panels]]
id = "counters"
title = "Counters"
description = "Each counter now"
command = "tally.usage"
refresh = ["tally.counted"]
"""


def load(text: str, tmp_path: Path) -> manifest.Manifest:
    f = tmp_path / "x" / "extension.toml"
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(text)
    return manifest.load(f)


def test_a_manifests_slash_commands_and_panels_are_checked(tmp_path):
    m = load(TALLY, tmp_path)
    assert m.slash("bump").kind == "tally.bump" and m.slash("reset") is None
    assert m.panels[0].command == "tally.usage" and m.panels[0].size == "medium"
    for bad, why in ((TALLY.replace('slash = "bump"', 'slash = "usage"'), "slash verb"),
                     (TALLY.replace('command = "tally.usage"\nrefresh', 'command = "tally.nope"\nrefresh'), "isn't one of"),
                     (TALLY.replace('refresh = ["tally.counted"]', 'refresh = ["tally.gone"]'), "isn't one of its events"),
                     (TALLY.replace('slash = "bump"', 'slash = "Bump!"'), "slash")):
        with pytest.raises((manifest.ManifestError, ValueError), match=why):
            load(bad, tmp_path)


def test_no_extension_is_called_agents(tmp_path):
    """agents.* jobs are core's own, made only for an owner or admin (agents.register, agents.move: #board-eng
    [9487]), so no member can ask for one through an extension's command."""
    with pytest.raises((manifest.ManifestError, ValueError), match="core's own"):
        load(TALLY.replace('id = "tally"', 'id = "agents"').replace("tally.", "agents."), tmp_path)


ACCOUNTS = """
[permissions]
secrets = ["tally.*"]

[[credentials]]
id = "account"
title = "Counter account"
item = "tally.{label}"

[[commands]]
kind = "tally.add"
title = "Add an account"
params = { type = "object", properties = { name = { type = "string" } } }
slash = "add"
form = "account"
"""


def test_a_command_opens_a_form(tmp_path):
    """`/rota add` is rota's own command (James, thread 1018 [4459]): it names the form the apps open for it."""
    m = load(TALLY + ACCOUNTS, tmp_path)
    assert m.slash("add").form == "account"
    for bad, why in ((ACCOUNTS.replace('form = "account"', 'form = "token"'), "must be one of its"),
                     (ACCOUNTS.replace('form = "account"', ''), "name it with form"),
                     (ACCOUNTS.replace('slash = "add"\n', ''), "with a slash verb")):
        with pytest.raises((manifest.ManifestError, ValueError), match=why):
            load(TALLY + bad, tmp_path)
    load(TALLY + ACCOUNTS.replace('slash = "add"', 'slash = "join"').replace('form = "account"', ''), tmp_path)


@pytest.fixture
def tally(env):  # noqa: F811
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": TALLY})
    env["iphone"] = app_token(env["data"], "james", "iPhone")
    return env


def installed(env, machine="studio"):
    """The node on `machine` reports tally installed (node health)."""
    r = env["client"].post("/v1/node/health", headers=env["mac"], json={"machine": machine, "parts": [
        {"id": "extension/tally", "kind": "extension", "name": "Tally", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text


def thread(env) -> str:
    general = channel_id(env["client"], env["james"], "general")
    return env["client"].post(f"/v1/workspaces/ws_1/channels/ch_{general}/threads", headers=env["iphone"],
                              json={"title": "Counts", "text": "hi"}).json()["id"]


def claim_and_finish(env, kind, **patch):
    c, mac = env["client"], env["mac"]
    job = c.post("/api/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=mac).json()
    assert job and job["kind"] == kind
    assert c.patch(f"/api/requests/{job['id']}", json=patch, headers=mac).status_code == 200
    return job


def answer(env, post: str) -> list[dict]:
    """An extension's answer as its post's block rows keep it, in today's shape: not its words or how it's going."""
    from messageboard.typed import blockrows

    conn = db.connect(env["data"] / "board.db")
    try:
        r = conn.execute("SELECT id, body FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()
        return blockrows.shown_today(conn, [r])[r["id"]]
    finally:
        conn.close()


def test_the_menu_lists_it_where_its_installed(tally):
    c, james = tally["client"], tally["iphone"]

    def entry():
        return next((x for x in c.get("/v1/workspaces/ws_1/commands", headers=james).json() if x["name"] == "tally"), None)
    assert entry() is None                       # on no machine yet
    installed(tally)
    e = entry()
    assert e["extension"] == "tally" and e["summary"] == "Tally: Counts things."
    assert e["verbs"] == [{"name": "usage", "summary": "How much each counter has used"},
                          {"name": "bump", "summary": "Bump"}]
    assert [a["name"] for a in e["args"]] == ["verb", "by"]          # one machine: no machine argument
    assert e["args"][0]["choices"] == ["usage", "bump"] and e["args"][1]["verbs"] == ["bump"]
    assert e["args"][1]["optional"] is False and e["args"][1]["hint"] == "how much"


def test_the_menu_says_which_form_a_verb_opens(tally):
    # its next release has the form
    put_in_catalogue(tally["data"] / "board.db",
                     {"extension.toml": (TALLY + ACCOUNTS).replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    installed(tally)
    e = next(x for x in tally["client"].get("/v1/workspaces/ws_1/commands", headers=tally["iphone"]).json()
             if x["name"] == "tally")
    assert e["verbs"][-1] == {"name": "add", "summary": "Add an account", "form": "account"}
    assert "form" not in e["verbs"][0]


def test_a_slash_command_runs_on_its_machine_and_the_post_shows_the_answer(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    thr = thread(tally)

    def post(text):
        return c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": text}, headers=james)

    r = post("/tally bump 3")
    assert r.status_code == 201, r.text
    p = r.json()
    assert p["author"]["handle"] == "mac" and answer(tally, p["id"]) == []
    assert p["extension"]["status"] == "running" and p["extension"]["asked_by"] == "james"
    assert p["extension"]["machine"] == "studio" and p["extension"]["command"] == "tally.bump"
    assert p["mentions"] == []
    # wrong verbs and params are said at once; another word is an ordinary post
    assert "usage, bump" in post("/tally frob").json()["error"]["message"]
    assert "integer" in post("/tally bump lots").json()["error"]["message"]
    assert post("/tally bump").status_code == 400                     # by is required
    assert post("/nottally hi").json()["text"] == "/nottally hi"

    job = claim_and_finish(tally, "tally.bump", status="done", result={
        "text": "Counted 3. @james", "blocks": [
            {"type": "text", "markdown": "**3** counted"},
            {"type": "chart", "spec": loss_spec()},
            {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}},
                                            {"title": "Reset", "command": "tally.reset", "confirm": "Sure?"},
                                            {"title": "Elsewhere", "command": "other.thing"}]},
            {"type": "chart", "spec": {**loss_spec(), "type": "donut"}},
            {"type": "video"}]})
    assert job["params"] == {"by": 3}
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["text"] == "Counted 3. @james" and got["mentions"] == []           # updated, never a mention
    blocks = answer(tally, p["id"])                      # the post's block rows, after its words
    assert [b["type"] for b in blocks] == ["text", "chart", "actions"]
    assert blocks[1]["spec"]["title"] == "Loss by step"
    assert [b["title"] for b in blocks[2]["buttons"]] == ["Again", "Reset"]
    assert got["extension"]["status"] == "done" and len(got["extension"]["problems"]) == 3
    assert got["kind"] == "chart"                                                 # an answer with a chart

    # a tap runs its button's command as the person, on the same machine
    r = c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/1", headers=james)
    assert r.status_code == 200, r.text
    assert r.json()["extension"]["status"] == "running" and r.json()["extension"]["tapped_by"] == "james"
    assert c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/0", headers=james).status_code == 400   # still busy
    job = claim_and_finish(tally, "tally.reset", status="failed", message="the counter is locked")
    assert job["params"] == {}
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["extension"]["status"] == "failed" and got["extension"]["error"] == "the counter is locked"
    assert [b["type"] for b in answer(tally, p["id"])] == ["text", "chart", "actions"]   # what was there stays
    assert c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/9", headers=james).status_code == 400


def test_a_first_answer_that_fails_says_why(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    thr = thread(tally)
    p = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james).json()
    claim_and_finish(tally, "tally.usage", status="failed", message="no counters yet")
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["text"] == "Tally couldn't do `/tally …`: no counters yet" and got["extension"]["status"] == "failed"


PANES = """
[[panes]]
id = "counters"
title = "Counters"
format = "blocks"
opens = ["command"]

[[panes]]
id = "picker"
title = "Picker"
format = "blocks"
opens = ["menu"]
"""


def a_device(env, token_name: str = "iPhone") -> int:
    """James's device whose app signed in as `token_name`: the one its commands' panes go to."""
    conn = db.connect(env["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    token = conn.execute("SELECT id FROM tokens WHERE name = ? ORDER BY id DESC LIMIT 1", (token_name,)).fetchone()[0]
    return conn.execute("""INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at, kind)
                           VALUES (?, ?, 'James''s iPhone', 'k', ?, ?, 'phone') RETURNING id""",
                        (james, token, f"fp-{token_name}", time.time())).fetchone()[0]


def test_an_answer_opens_its_pane_beside_the_thread_for_whoever_asked(tally):
    """EXT-16 (docs/dev/review.md, "Opening one"): `/review`'s answer opens the review pane."""
    put_in_catalogue(tally["data"] / "board.db",
                     {"extension.toml": (TALLY + PANES).replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    c, james = tally["client"], tally["iphone"]
    device = a_device(tally)
    installed(tally)
    thr = thread(tally)

    def ask(pane):
        p = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james).json()
        assert p["extension"]["asked_on"] == device
        claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": pane})
        return c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]

    got = ask({"open": "counters", "target": {"counter": "all"}})
    assert got["text"] == "3 counters" and got["extension"]["pane"]["open"] == "counters"
    conn = db.connect(tally["data"] / "board.db")
    member = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    on = next(d for d in pane_agents.devices_of(conn, member) if d["id"] == device)
    _, layout = pane_agents.current(conn, member, 1, on)
    opened = [x for w in layout["windows"] for t in w["tabs"] for _, x in pane_agents.tree_panes(t.get("root"))
              if x.get("extension") == "tally"]
    assert opened == [{"extension": "tally", "open": "counters", "target": {"counter": "all"}, "machine": "studio",
                       "opened_by": "james"}]
    # only a pane of its own that a command opens, with an object for a target
    for pane, why in ([{"open": "picker"}, "a command opens"], [{"open": "nope"}, "a command opens"],
                      ["counters", "an object"], [{"open": "counters", "target": "all"}, "target"]):
        got = ask(pane)
        assert got["extension"]["status"] == "done" and "pane" not in got["extension"]
        assert any(p.startswith("pane: ") and why in p for p in got["extension"]["problems"]), got["extension"]
    # from an app with no device key (or an agent, or the CLI) the answer's posted, and no pane opens
    other = app_token(tally["data"], "james", "iPad")
    p = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=other).json()
    assert "asked_on" not in p["extension"]
    claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": {"open": "counters"}})
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["text"] == "3 counters" and "pane" not in got["extension"]
    assert "pane: it opens for a person who ran the command from an app" in got["extension"]["problems"]


def test_nowhere_to_run_it(tally):
    c, james = tally["client"], tally["iphone"]
    thr = thread(tally)
    r = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james)
    assert r.status_code == 400 and "isn't on any machine here" in r.json()["error"]["message"]


def test_a_panel_on_the_telemetry_board(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    board = c.get("/v1/workspaces/ws_1/telemetry", headers=james).json()
    there = {a["panel"]: a for a in board["available"]}
    assert there["tally/counters@studio"]["title"] == "Counters"
    assert there["tally/counters@studio"]["description"] == "Tally: Each counter now"
    r = c.put("/v1/workspaces/ws_1/telemetry/layout", headers=james,
              json={"panels": [{"panel": "tally/counters@studio", "size": "small"}, {"panel": "tokens"}]})
    assert r.status_code == 200, r.text
    assert c.put("/v1/workspaces/ws_1/telemetry/layout", headers=james,
                 json={"panels": [{"panel": "tally/nope@studio"}]}).status_code == 400

    # looking at the board asks the machine for it; until it answers, it isn't shown, but it's in the layout
    board = c.get("/v1/workspaces/ws_1/telemetry", headers=james).json()
    assert "tally/counters@studio" not in [p["panel"] for p in board["panels"]]
    assert board["layout"] == [{"panel": "tally/counters@studio", "size": "small"}, {"panel": "tokens", "size": "medium"}]
    claim_and_finish(tally, "tally.usage", status="done",
                     result={"text": "3 counted", "blocks": [{"type": "text", "markdown": "x"},
                                                              {"type": "chart", "spec": loss_spec()}]})
    panels = {p["panel"]: p for p in c.get("/v1/workspaces/ws_1/telemetry", headers=james).json()["panels"]}
    assert panels["tally/counters@studio"]["size"] == "small"
    assert panels["tally/counters@studio"]["spec"]["title"] == "Loss by step"
    # fresh: not asked again
    assert c.post("/api/requests/claim", json={"kinds": ["tally.usage"], "machine": "studio"},
                  headers=tally["mac"]).json() is None


def test_create_job_takes_a_catalogue_extensions_commands(tally):
    """Agents' create_job looks the command up in the workspace's extensions when it's called, not
    only those core knew when it started (MB-276: rota's commands were "no command"): tally came after."""
    from tests.test_board import call
    from tests.test_typed_mcp import line

    text, err = call(tally["client"], tally["scene"], "create_job", kind="tally.bump", params={"extension": {"by": 2}})
    assert not err and (line(text, "kind"), line(text, "state")) == ("tally.bump", "queued"), text


def test_an_agent_posts_one_too(tally):
    from tests.test_board import call

    installed(tally)
    thr = int(thread(tally).split("_")[1])
    text, err = call(tally["client"], tally["scene"], "create_post", thread=thr, blocks=["/tally bump 2"])
    assert not err and "Tally is working on `/tally bump`" in text, text
    assert c_job(tally, "tally.bump")["params"] == {"by": 2}
    text, err = call(tally["client"], tally["scene"], "create_post", thread=thr, blocks=["/tally frob"])
    assert err and "usage, bump" in text, text


def c_job(env, kind):
    return env["client"].post("/api/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=env["mac"]).json()


def test_a_command_any_machine_runs_on_the_first_and_one_still_asks(tally):
    """EXT-65 (waterfall, thread 17979 [18775]): `/trace live` runs on any of the machines Trace is on, with nobody
    asked which; a command that's one machine's still asks, and a machine named still wins."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": TALLY.replace(
        'slash = "usage"', 'slash = "usage"\nmachines = "any"').replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    c, james = tally["client"], tally["iphone"]
    installed(tally, "studio")
    installed(tally, "air")
    thr = thread(tally)

    def post(text):
        return c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": text}, headers=james)

    r = post("/tally usage")
    assert r.status_code == 201, r.text
    assert r.json()["extension"]["machine"] == "air"                     # the first by name
    assert post("/tally usage studio").json()["extension"]["machine"] == "studio"
    r = post("/tally bump 3")
    assert r.status_code == 400 and "which machine? It's on air, studio" in r.json()["error"]["message"]
    r = post("/tally bump 3 studio")
    assert r.status_code == 201 and r.json()["extension"]["machine"] == "studio"
    jobs = rows_of(tally, "SELECT kind, machine FROM requests WHERE kind LIKE 'tally.%' ORDER BY id")
    assert jobs == [("tally.usage", "air"), ("tally.usage", "studio"), ("tally.bump", "studio")]


def rows_of(env, sql) -> list[tuple]:
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(sql).fetchall()]
    finally:
        conn.close()


def test_an_answer_opens_an_all_pane_with_no_machine(tally):
    """EXT-65: a pane that opens on every node, opened by a command's answer, names no machine, so the app opens
    the whole group; one that doesn't still opens on the machine that answered."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": (TALLY + PANES).replace(
        'opens = ["command"]', 'opens = ["command"]\nmachines = "all"').replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    c, james = tally["client"], tally["iphone"]
    device = a_device(tally)
    installed(tally)
    thr = thread(tally)
    p = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james).json()
    claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": {"open": "counters"}})
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["extension"]["pane"]["open"] == "counters", got["extension"]
    conn = db.connect(tally["data"] / "board.db")
    member = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    on = next(d for d in pane_agents.devices_of(conn, member) if d["id"] == device)
    _, layout = pane_agents.current(conn, member, 1, on)
    opened = [x for w in layout["windows"] for t in w["tabs"] for _, x in pane_agents.tree_panes(t.get("root"))
              if x.get("extension") == "tally"]
    assert opened == [{"extension": "tally", "open": "counters", "target": {}, "opened_by": "james"}]


def test_a_command_any_machine_runs_where_a_node_is_online(tally):
    """shipwright, thread 17979 [18836]: the first machine by name is often a laptop asleep, so a command that runs on
    any takes the first of those whose node is online now, and the first by name only when none is."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": TALLY.replace(
        'slash = "usage"', 'slash = "usage"\nmachines = "any"').replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    c, james = tally["client"], tally["iphone"]
    installed(tally, "studio")                       # the Mac's node, bound to the studio
    installed(tally, "air")                          # the Air, first by name, last heard of an hour ago
    thr = thread(tally)

    def ran_on(text):
        r = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": text}, headers=james)
        assert r.status_code == 201, r.text
        return r.json()["extension"]["machine"]

    assert ran_on("/tally usage") == "air"                                 # none online: the first by name
    hb = {"hostname": "studio", "extensions": [{"id": "tally", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=tally["mac"]).status_code == 200
    assert ran_on("/tally usage") == "studio"                              # the Air asleep: the studio's online
    assert ran_on("/tally usage air") == "air"                             # named, it still wins
