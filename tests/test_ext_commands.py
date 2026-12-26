"""An extension's own slash commands and the posts it answers with (MB-276; thread 649 [3966], [3970]):
`/tally bump 3` in a channel runs its command on the machine it's on, the machine's post shows the answer's
text and blocks, and a tap on one of its buttons runs that command as the person who tapped it."""

import time
from pathlib import Path

import pytest

from messageboard.extensions import manifest
from messageboard.server import db, ext_commands, pane_agents
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_charts import loss_spec
from tests.fake_waker import channel
from tests.test_server import make_token
from tests.test_v1 import app_token, ok

WS = "/v1/workspaces/ws_1"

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
params = { type = "object", properties = { by = { type = "integer", title = "Amount", description = "how much" } }, required = ["by"] }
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


def test_no_extension_takes_the_name_of_one_of_cores_own_kinds(tmp_path):
    """Core's own commands to a node are <family>.<verb> jobs, as an extension's are: an extension called secret or
    pane would have them among its commands, and its slash verbs and buttons would send them, as whoever used them
    (EXT-96). Each family POST /jobs hides, each a node runs itself, and the node's own (calls, files, health, sign-ins,
    installs)."""
    from messageboard.server import terminals
    from messageboard.server.v1.jobs import HIDDEN

    for family in (*HIDDEN, *terminals.CORE_KINDS, "call.", "harness.", "credential.", "docs.", "extension.", "file.",
                   "health.", "mcp."):
        ext = family.removesuffix(".") if family.endswith(".") else f"{family}x"
        with pytest.raises((manifest.ManifestError, ValueError), match="core's own"):
            load(TALLY.replace('id = "tally"', f'id = "{ext}"').replace("tally.", f"{ext}."), tmp_path)
    assert load(TALLY.replace('id = "tally"', 'id = "secretary"').replace("tally.", "secretary."), tmp_path)


ACCOUNTS = """
[permissions]
secrets = ["tally.*"]

[[credentials]]
id = "account"
title = "Counter account"
help = "Copy its key from the counter's settings."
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


def counts(env) -> str:
    """A new channel of James's to run commands in: its id, ch_N."""
    return f"ch_{channel(env['data'], 'Counts', 'james', 'hi')}"


def say(env, ch: str, text: str, who=None):
    """`text` posted in channel `ch` (CreatePost), as James's iPhone unless `who`."""
    return env["client"].post(f"{WS}/posts", json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": text}}]},
                              headers=who or env["iphone"])


def didnt_run(env, r) -> str:
    """A refused command stays in the channel as written, with @board's "Didn't run: …" in its thread (MB-718): the
    refusal's words."""
    assert r.status_code == 201, r.text
    side = ok(env["client"].get(f"{WS}/posts", headers=env["iphone"],
                                params={"in_thread": r.json()["post"]["id"]}))["posts"][1:]
    assert len(side) == 1 and side[0]["author"]["name"].lower() == "board", side
    return words(side[0]).removeprefix("Didn't run: ")


def got(env, pid: str) -> dict:
    return ok(env["client"].get(f"{WS}/posts/{pid}", headers=env["iphone"]))     # GetPost


def ran(post: dict) -> dict:
    """How the command a post runs is going: its extensionAnswer block."""
    return next(b["extensionAnswer"] for b in post["blocks"] if "extensionAnswer" in b)


def words(post: dict) -> str:
    """The post's words: its first block, before the extension's answer's own."""
    return post["blocks"][0]["text"]["markdown"]


def handles(answer: dict) -> dict[str, str]:
    return {m["id"]: m["handle"] for m in answer["linked"]["members"]}


def commands(c, who) -> list[dict]:
    return ok(c.get(f"{WS}/commands", headers=who))["commands"]                  # ListCommands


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
        return next((x for x in commands(c, james) if x["name"] == "tally"), None)
    assert entry() is None                       # on no machine yet
    installed(tally)
    e = entry()
    assert e["extension"] == {"id": "tally"} and e["summary"] == "Tally: Counts things."
    assert e["verbs"] == [{"name": "usage", "summary": "How much each counter has used", "machines": "one"},
                          {"name": "bump", "summary": "Bump", "machines": "one", "required": ["by"]}]
    assert [a["name"] for a in e["args"]] == ["verb", "by"]          # one machine: no machine argument
    assert e["args"][0]["choices"] == ["usage", "bump"] and e["args"][1]["verbs"] == ["bump"]
    assert "omittable" not in e["args"][1] and e["args"][1]["hint"] == "how much"
    assert e["args"][1]["title"] == "Amount" and "lines" not in e["args"][1]       # the apps' label for it (EXT-197)


def test_the_menu_says_which_form_a_verb_opens(tally):
    # its next release has the form
    put_in_catalogue(tally["data"] / "board.db",
                     {"extension.toml": (TALLY + ACCOUNTS).replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    installed(tally)
    e = next(x for x in commands(tally["client"], tally["iphone"]) if x["name"] == "tally")
    assert e["verbs"][-1] == {"name": "add", "summary": "Add an account", "form": "account", "machines": "one"}
    assert "form" not in e["verbs"][0]
    # posted anyway (an agent, an older app), it starts no job: the form is the app's (EXT-197)
    assert didnt_run(tally, say(tally, counts(tally), "/tally add work")) == \
        "Open /tally add in the app to fill in its Counter account. Copy its key from the counter's settings."
    assert rows_of(tally, "SELECT kind FROM requests WHERE kind = 'tally.add'") == []


def test_a_slash_command_runs_on_its_machine_and_the_post_shows_the_answer(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    ch = counts(tally)

    def post(text):
        return say(tally, ch, text)

    def mentioned() -> dict:
        """James's unread mentions in the channel the commands run in (ListUnreadMentions)."""
        return ok(c.get(f"{WS}/channels/{ch}/mentions", headers=james))

    r = post("/tally bump 3")
    assert r.status_code == 201, r.text
    p, who = r.json()["post"], handles(r.json())
    pid = p["id"]
    assert who[p["author"]["id"]] == "mac" and answer(tally, pid) == []
    assert ran(p)["state"] == "STATE_RUNNING" and who[ran(p)["askedBy"]["id"]] == "james"
    assert ran(p)["machine"]["name"] == "studio" and ran(p)["command"] == "tally.bump"
    assert mentioned() == {}
    # wrong verbs and params are said at once; another word is an ordinary post
    assert "usage, bump" in didnt_run(tally, post("/tally frob"))
    assert "integer" in didnt_run(tally, post("/tally bump lots"))
    didnt_run(tally, post("/tally bump"))                         # by is required
    assert words(post("/nottally hi").json()["post"]) == "/nottally hi"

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
    now = got(tally, pid)["post"]
    assert words(now) == "Counted 3. @james" and mentioned() == {}              # updated, never a mention
    blocks = answer(tally, pid)                          # the post's block rows, after its words
    assert [b["type"] for b in blocks] == ["text", "chart", "actions"]
    assert blocks[1]["spec"]["title"] == "Loss by step"
    assert [b["title"] for b in blocks[2]["buttons"]] == ["Again", "Reset"]
    assert ran(now)["state"] == "STATE_DONE" and len(ran(now)["problems"]) == 3
    assert any("chart" in b for b in now["blocks"])                              # an answer with a chart

    # a tap runs its button's command as the person, on the same machine (TapAction)
    r = c.post(f"{WS}/posts/{pid}/actions/1:tap", headers=james)
    assert r.status_code == 200, r.text
    tapped = ran(r.json()["post"])
    assert tapped["state"] == "STATE_RUNNING" and handles(r.json())[tapped["tappedBy"]["id"]] == "james"
    assert c.post(f"{WS}/posts/{pid}/actions/0:tap", headers=james).status_code == 400   # still busy
    job = claim_and_finish(tally, "tally.reset", status="failed", message="the counter is locked")
    assert job["params"] == {}
    now = got(tally, pid)["post"]
    assert ran(now)["state"] == "STATE_FAILED" and ran(now)["error"] == "the counter is locked"
    assert [b["type"] for b in answer(tally, pid)] == ["text", "chart", "actions"]   # what was there stays
    assert c.post(f"{WS}/posts/{pid}/actions/9:tap", headers=james).status_code == 400


def test_a_first_answer_that_fails_says_why(tally):
    installed(tally)
    ch = counts(tally)
    p = ok(say(tally, ch, "/tally usage"), 201)["post"]
    claim_and_finish(tally, "tally.usage", status="failed", message="no counters yet")
    now = got(tally, p["id"])["post"]
    assert words(now) == "Tally couldn't do `/tally …`: no counters yet" and ran(now)["state"] == "STATE_FAILED"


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


def test_an_answer_opens_its_pane_beside_the_channel_for_whoever_asked(tally):
    """EXT-16 (docs/dev/review.md, "Opening one"): `/review`'s answer opens the review pane."""
    put_in_catalogue(tally["data"] / "board.db",
                     {"extension.toml": (TALLY + PANES).replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    device = a_device(tally)
    installed(tally)
    ch = counts(tally)

    def ask(pane):
        p = ok(say(tally, ch, "/tally usage"), 201)["post"]
        assert ran(p)["askedOn"] == {"id": f"dev_{device}", "name": "iphone"}
        claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": pane})
        return got(tally, p["id"])["post"]

    now = ask({"open": "counters", "target": {"counter": "all"}})
    assert words(now) == "3 counters" and ran(now)["pane"]["open"] == "counters"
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
        now = ran(ask(pane))
        assert now["state"] == "STATE_DONE" and "pane" not in now
        assert any(p.startswith("pane: ") and why in p for p in now["problems"]), now
    # from an app with no device key (or an agent, or the CLI) the answer's posted, and no pane opens
    other = app_token(tally["data"], "james", "iPad")
    p = ok(say(tally, ch, "/tally usage", other), 201)["post"]
    assert "askedOn" not in ran(p)
    claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": {"open": "counters"}})
    now = got(tally, p["id"])["post"]
    assert words(now) == "3 counters" and "pane" not in ran(now)
    assert "pane: it opens for a person who ran the command from an app" in ran(now)["problems"]


def test_nowhere_to_run_it(tally):
    ch = counts(tally)
    r = say(tally, ch, "/tally usage")
    assert "isn't on any machine here" in didnt_run(tally, r)


def test_a_panel_on_the_telemetry_board(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    def board() -> dict:
        return ok(c.get(f"{WS}/telemetry", headers=james))["telemetry"]          # GetTelemetry

    there = {a["panel"]: a for a in board()["available"]}
    assert there["tally/counters@studio"]["title"] == "Counters"
    assert there["tally/counters@studio"]["description"] == "Tally: Each counter now"
    r = c.patch(f"{WS}/telemetry/layout", headers=james, json={"panels": [            # UpdateTelemetryLayout
        {"panel": "tally/counters@studio", "size": "PANEL_SIZE_SMALL"}, {"panel": "tokens"}]})
    assert r.status_code == 200, r.text
    assert c.patch(f"{WS}/telemetry/layout", headers=james,
                   json={"panels": [{"panel": "tally/nope@studio"}]}).status_code == 400

    # looking at the board asks the machine for it; until it answers, it isn't shown, but it's in the layout
    now = board()
    assert "tally/counters@studio" not in [p["panel"] for p in now["panels"]]
    assert now["layout"] == [{"panel": "tally/counters@studio", "size": "PANEL_SIZE_SMALL"},
                             {"panel": "tokens", "size": "PANEL_SIZE_MEDIUM"}]
    claim_and_finish(tally, "tally.usage", status="done",
                     result={"text": "3 counted", "blocks": [{"type": "text", "markdown": "x"},
                                                              {"type": "chart", "spec": loss_spec()}]})
    panels = {p["panel"]: p for p in board()["panels"]}
    assert panels["tally/counters@studio"]["size"] == "PANEL_SIZE_SMALL"
    assert panels["tally/counters@studio"]["chart"]["title"] == "Loss by step"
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
    ch = counts(tally)
    text, err = call(tally["client"], tally["scene"], "create_post", channel=ch, blocks=["/tally bump 2"])
    assert not err and "Tally is working on `/tally bump`" in text, text
    assert c_job(tally, "tally.bump")["params"] == {"by": 2}
    text, err = call(tally["client"], tally["scene"], "create_post", channel=ch, blocks=["/tally frob"])
    assert not err and "/tally frob" in text and "refused: " in text and "usage, bump" in text, text          # posted as written; @board says why it didn't run


def c_job(env, kind):
    return env["client"].post("/api/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=env["mac"]).json()


def test_a_command_any_machine_runs_on_the_first_and_one_still_asks(tally):
    """EXT-65 (waterfall, thread 17979 [18775]): `/trace live` runs on any of the machines Trace is on, with nobody
    asked which; a command that's one machine's still asks, and a machine named still wins."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": TALLY.replace(
        'slash = "usage"', 'slash = "usage"\nmachines = "any"').replace('version = "0.1.0"', 'version = "0.2.0"', 1)})
    installed(tally, "studio")
    installed(tally, "air")
    ch = counts(tally)

    def post(text):
        return say(tally, ch, text)

    r = post("/tally usage")
    assert r.status_code == 201, r.text
    assert ran(r.json()["post"])["machine"]["name"] == "air"                 # the first by name
    assert ran(post("/tally usage studio").json()["post"])["machine"]["name"] == "studio"
    r = post("/tally bump 3")
    # from an agent or the CLI, the line to run, on the first online (EXT-197: the apps ask with a picker)
    assert didnt_run(tally, r) == "/tally bump: which machine? It's on air, studio. Run it with one: /tally bump 3 air"
    r = post("/tally bump 3 studio")
    assert r.status_code == 201 and ran(r.json()["post"])["machine"]["name"] == "studio"
    jobs = rows_of(tally, "SELECT kind, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind LIKE 'tally.%' ORDER BY id")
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
    device = a_device(tally)
    installed(tally)
    ch = counts(tally)
    p = ok(say(tally, ch, "/tally usage"), 201)["post"]
    claim_and_finish(tally, "tally.usage", status="done", result={"text": "3 counters", "pane": {"open": "counters"}})
    now = ran(got(tally, p["id"])["post"])
    assert now["pane"]["open"] == "counters", now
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
    c = tally["client"]
    installed(tally, "studio")                       # the Mac's node, bound to the studio
    installed(tally, "air")                          # the Air, first by name, last heard of an hour ago
    ch = counts(tally)

    def ran_on(text):
        r = say(tally, ch, text)
        assert r.status_code == 201, r.text
        return ran(r.json()["post"])["machine"]["name"]

    assert ran_on("/tally usage") == "air"                                 # none online: the first by name
    hb = {"hostname": "studio", "extensions": [{"id": "tally", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=tally["mac"]).status_code == 200
    assert ran_on("/tally usage") == "studio"                              # the Air asleep: the studio's online
    assert ran_on("/tally usage air") == "air"                             # named, it still wins


AIDER = """[extension]
id = "aider"
name = "Aider"
version = "0.1.0"
publisher = "aurelio"
summary = "s"

[harness]
binaries = ["aider"]
protocol = "text"

[harness.install]
from = "npm"
package = "aider-chat"

[harness.sign_in]
how = "aider, in a terminal on the machine"
args = []
again = "type /logout, then /login"
"""


def test_a_harness_add_opens_a_terminal_on_its_machine_running_its_sign_in(tally):
    """AGC-65: `/aider add` signs a harness in as `/oura add` signs in an extension: a terminal on the asker's device,
    on the machine, running `pointman aider add`, the harness's own sign-in there."""
    c, james = tally["client"], tally["iphone"]
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": AIDER})
    device = a_device(tally)
    r = c.post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/aider", "kind": "harness", "name": "Aider", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    e = next(x for x in commands(c, james) if x["name"] == "aider")
    assert e["verbs"][0] == {"name": "add", "summary": "Sign Aider in on a machine, in a terminal there", "machines": "one"}
    assert e["usage"] == "/aider <add|migrate> …" and e["args"][0] == {"name": "verb", "choices": ["add", "migrate"]}
    ch = counts(tally)
    conn = db.connect(tally["data"] / "board.db")
    member = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    on = next(d for d in pane_agents.devices_of(conn, member) if d["id"] == device)

    def terminals():
        _, layout = pane_agents.current(conn, member, 1, on)
        return [x["terminal"] for w in layout["windows"] for t in w["tabs"]
                for _, x in pane_agents.tree_panes(t.get("root")) if x.get("kind") == "terminal"]
    for typed, line in (("/aider add", "pointman aider add"), ("/aider add studio --again", "pointman aider add --again")):
        p = ok(say(tally, ch, typed), 201)["post"]
        assert words(p) == f"Signing Aider in on studio: a terminal there opens beside this channel, running `{line}`."
        assert ran(got(tally, p["id"])["post"])["pane"]["open"] == "terminal"
        assert terminals()[-1] == {"kind": "shell", "machine": "studio", "folder": None, "command": line,
                                   "driver": "james"}
    assert len(terminals()) == 2
    # a machine it isn't on; and from an app with no device key (an agent, the CLI): the line to run there
    assert "it's on studio" in didnt_run(tally, say(tally, ch, "/aider add nixos"))
    assert didnt_run(tally, say(tally, ch, "/aider add", app_token(tally["data"], "james", "iPad"))) == \
        "/aider add opens a terminal on studio in the app: run it there, or `pointman aider add` in a terminal on studio"
    assert len(terminals()) == 2


def test_a_harness_add_by_device_code_posts_its_link_and_code_then_signed_in(tally):
    """AGC-104: a harness that signs in by a device code (`device`, Codex's `login --device-auth`) needs no terminal:
    `/aider add` is a harness.command job on its machine, the post shows its link and code as the node says them, then
    its answer. From an agent or the CLI too, which have no screen."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": AIDER + 'device = ["login", "--device-auth"]\n'})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/aider", "kind": "harness", "name": "Aider", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    e = next(x for x in commands(tally["client"], tally["iphone"]) if x["name"] == "aider")
    assert e["verbs"][0]["summary"] == "Sign Aider in on a machine, by a link and code here"
    ch = counts(tally)
    p = ok(say(tally, ch, "/aider add", app_token(tally["data"], "james", "iPad")), 201)["post"]
    assert words(p) == "Signing Aider in on studio: its link and code come here."
    c, mac = tally["client"], tally["mac"]
    job = c.post("/api/requests/claim", json={"kinds": ["harness.command"], "machine": "studio"}, headers=mac).json()
    assert job["params"] == {"harness": "aider", "command": "aider.add", "args": ["login", "--device-auth"]}
    code = "1. Open\nhttps://auth.example/device\nABCD-1234"
    assert c.patch(f"/api/requests/{job['id']}", json={"message": code}, headers=mac).status_code == 200
    assert words(got(tally, p["id"])["post"]) == code
    done = {"status": "done", "result": {"text": "Aider is signed in on studio"}}
    assert c.patch(f"/api/requests/{job['id']}", json=done, headers=mac).status_code == 200
    assert words(got(tally, p["id"])["post"]) == "Aider is signed in on studio"
    # a late word from the node never takes the answer back
    assert c.patch(f"/api/requests/{job['id']}", json={"message": code}, headers=mac).status_code == 200
    assert words(got(tally, p["id"])["post"]) == "Aider is signed in on studio"


def test_a_harness_migrate_moves_its_agents_on_one_model_to_another(tally):
    """AGC-106: `/aider migrate <old> <new>` sets every Aider agent here whose model is exactly <old> to <new>, as an
    edit of its settings (core's now: a spawn report doesn't put <old> back), lists each without waking it, and says
    the line that undoes it. Anyone here may, an agent too; two different models."""
    from messageboard.server import agent_registry, spawning
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": AIDER})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/aider", "kind": "harness", "name": "Aider", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    e = next(x for x in commands(tally["client"], tally["iphone"]) if x["name"] == "aider")
    assert e["verbs"][1] == {"name": "migrate", "summary": "Move every Aider agent on one model to another",
                             "machines": "any", "required": ["old", "new"]}
    assert [a["name"] for a in e["args"]] == ["verb", "old", "new"]
    make_token(tally["data"], "drift", "member", "agent")
    conn = db.connect(tally["data"] / "board.db")

    def models() -> dict:
        return dict(conn.execute("SELECT m.handle, s.model || ' ' || s.source FROM agent_settings s "
                                 "JOIN members m ON m.id = s.member_id ORDER BY m.handle").fetchall())
    with db.transaction(conn):
        for handle, harness, model in (("scene", "aider", "a-1"), ("editor", "aider", "a-1"),
                                       ("drift", "aider", "a-10"), ("mac", "claude", "a-1")):
            conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, folder, harness, model, source,
                            updated_at) SELECT id, 1, '/w', ?, ?, 'node', ? FROM members WHERE handle = ?""",
                         (harness, model, db.now(), handle))
    # its inputs suggest models (James, 84733 [115410]): <old> what its agents are on, most first; <new> /spawn's
    e = next(x for x in commands(tally["client"], tally["iphone"]) if x["name"] == "aider")
    assert [a.get("choices", []) for a in e["args"][1:3]] == [["a-1", "a-10"], spawning.models(conn)["aider"]]
    ch = counts(tally)
    # alone, it counts them by model (James, 84733 [115414]): the table `pointman agents count --by model --harness
    # aider` and the count_agents tool print (AGC-107)
    assert words(ok(say(tally, ch, "/aider migrate"), 201)["post"]) == (
        "Aider agents here by model (`default`: none saved, on its own):\n\n| value | agents |\n|---|---|\n"
        "| a-1 | 2 |\n| a-10 | 1 |\n\nMove them: `/aider migrate <old model> <new model>`")
    p = ok(say(tally, ch, "/aider migrate a-1 a-2"), 201)["post"]
    assert words(p) == ("Moved 2 Aider agents to `a-2`:\n- @\u2060editor: a-1 → a-2\n- @\u2060scene: a-1 → a-2\n\n"
                        "Undo: `/aider migrate a-2 a-1`")
    assert models() == {"drift": "a-10 node", "editor": "a-2 core", "mac": "a-1 node", "scene": "a-2 core"}
    with db.transaction(conn):     # its node's spawn report after: core's edit stands
        agent_registry.from_spawn(conn, conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0],
                                  "studio", "/w", "aider", "a-1")
    assert models()["scene"] == "a-2 core"
    assert conn.execute("SELECT count(*) FROM audit WHERE action = 'agent.settings'").fetchone()[0] == 2
    assert words(ok(say(tally, ch, "/aider migrate a-1 a-2"), 201)["post"]) == \
        "No Aider agent here is on `a-1`: nothing changed."
    usage = "/aider migrate <old model> <new model>: two different models"
    assert didnt_run(tally, say(tally, ch, "/aider migrate a-1")) == usage
    assert didnt_run(tally, say(tally, ch, "/aider migrate a-2 a-2")) == usage
    # an agent moves them back (James, 84733 [115403]): no owner needed
    assert words(ok(say(tally, ch, "/aider migrate a-2 a-1", tally["scene"]), 201)["post"]).startswith(
        "Moved 2 Aider agents to `a-1`:")
    assert models()["editor"] == "a-1 core"
    conn.close()


AIDER_VERSION = """
[[commands]]
kind = "aider.version"
title = "Version"
params = { type = "object" }
slash = "version"
summary = "Which Aider this machine has"
args = ["--version"]
"""


def test_a_harness_command_runs_its_program_on_its_machine(tally):
    """AGC-99: a harness has no process, so its own command (`args`) is a harness.command job: its node runs the
    harness's program with those words (`aider --version`), and the post shows what it printed."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": AIDER + AIDER_VERSION})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/aider", "kind": "harness", "name": "Aider", "version": "0.1.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    e = next(x for x in commands(tally["client"], tally["iphone"]) if x["name"] == "aider")
    assert [v["name"] for v in e["verbs"]] == ["add", "version", "migrate"]
    p = ok(say(tally, counts(tally), "/aider version"), 201)["post"]
    assert words(p) == "Aider is working on `/aider version` (asked by james)."
    job = claim_and_finish(tally, "harness.command", status="done", result={"text": "aider 0.86.1"})
    assert job["params"] == {"harness": "aider", "command": "aider.version", "args": ["--version"]}
    assert words(got(tally, p["id"])["post"]) == "aider 0.86.1"
    assert rows_of(tally, "SELECT kind FROM requests WHERE kind = 'aider.version'") == []


CODEX_IMAGE = """
[extension]
id = "codex"
name = "Codex CLI"
version = "0.5.0"
publisher = "aurelio"
summary = "OpenAI's coding agent."
[harness]
binaries = ["codex"]
protocol = "codex-exec"
[harness.install]
from = "release"
repo = "openai/codex"
asset = "codex-{triple}.tar.gz"
[[commands]]
kind = "codex.image"
title = "Make or edit an image"
slash = "image"
makes = "image"
outputs = ["image"]
[commands.params]
type = "object"
required = ["prompt"]
additionalProperties = false
[commands.params.properties]
file = { type = "string" }
shape = { type = "string", enum = ["auto", "square"] }
prompt = { type = "string", format = "pointman-words" }
"""


def test_a_harness_command_makes_a_picture_and_its_post_has_it(tally):
    """EXT-274: `/codex image <prompt>` is a harness.command its node does itself: every word is the prompt but a named
    param, and the picture its job published is on the answer's post. A version another job published never is."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": CODEX_IMAGE})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/codex", "kind": "harness", "name": "Codex CLI", "version": "0.180.0", "state": "ok"}]})
    assert r.status_code < 300, r.text

    def ask(own: bool) -> dict:
        p = ok(say(tally, counts(tally), "/codex image a fox asleep shape=square in snow"), 201)["post"]
        c = tally["client"]
        job = c.post("/api/requests/claim", json={"kinds": ["harness.command"], "machine": "studio"},
                     headers=tally["mac"]).json()
        assert job["params"] == {"harness": "codex", "command": "codex.image", "makes": "image",
                                 "params": {"shape": "square", "prompt": "a fox asleep in snow"}}
        conn = db.connect(tally["data"] / "board.db")
        try:
            with db.transaction(conn):
                ws = conn.execute("SELECT workspace_id FROM requests WHERE id = ?", (job["id"],)).fetchone()[0]
                project = conn.execute("""INSERT INTO projects (slug, name, created_at, updated_at, workspace_id)
                                          VALUES (?, 'Codex', 1, 1, ?) RETURNING id""", (f"c{job['id']}", ws)).fetchone()[0]
                asset = conn.execute("""INSERT INTO assets (project_id, path, title, kind, created_at, updated_at)
                                        VALUES (?, 'fox.png', 'fox.png', 'image', 1, 1) RETURNING id""",
                                     (project,)).fetchone()[0]
                version = conn.execute("""INSERT INTO versions (asset_id, number, created_at, source, meta, fingerprint)
                                          VALUES (?, 1, 1, ?, '{}', 'x') RETURNING id""",
                                       (asset, db.dumps({"request": job["id"] if own else 0}))).fetchone()[0]
        finally:
            conn.close()
        done = {"status": "done", "result": {"text": "Made.", "asset_id": asset, "version_id": version}}
        assert c.patch(f"/api/requests/{job['id']}", json=done, headers=tally["mac"]).status_code == 200
        assert words(got(tally, p["id"])["post"]) == "Made."
        return rows_of(tally, f"SELECT asset_id FROM message_attachments WHERE message_id = {p['id'].split('_')[1]}"), asset

    rows, asset = ask(own=True)
    assert [r[0] for r in rows] == [asset]
    assert ask(own=False)[0] == []


def test_a_prompt_is_kept_as_typed(tally):
    """loupe's review of EXT-274 [125731]: quotes, apostrophes and lines stay in a `pointman-words` param; a named
    param is still taken out, with the quotes around its value."""
    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": CODEX_IMAGE})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/codex", "kind": "harness", "name": "Codex CLI", "version": "0.180.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    for typed, params in (
            ('a sign that says "Open late"', {"prompt": 'a sign that says "Open late"'}),
            ("the dog's and cat's bed", {"prompt": "the dog's and cat's bed"}),
            ("a dog's bed\n\nin  snow studio", {"prompt": "a dog's bed\n\nin  snow"}),
            ('shape="square" a "red" fox', {"shape": "square", "prompt": 'a "red" fox'}),
            ('prompt="a red fox" shape=square', {"prompt": "a red fox", "shape": "square"})):
        ok(say(tally, counts(tally), f"/codex image {typed}"), 201)
        job = tally["client"].post("/api/requests/claim", json={"kinds": ["harness.command"], "machine": "studio"},
                                   headers=tally["mac"]).json()
        assert job["params"]["params"] == params, typed


def test_an_agent_is_told_its_picture_is_ready(tally):
    """loupe's review of EXT-274 [125731]: create_job(kind="codex.image") is a harness.command job, whose end is said
    to the agent that asked, as any other command's is."""
    from tests.test_board import call

    put_in_catalogue(tally["data"] / "board.db", {"extension.toml": CODEX_IMAGE})
    r = tally["client"].post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "harness/codex", "kind": "harness", "name": "Codex CLI", "version": "0.180.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    text, err = call(tally["client"], tally["scene"], "create_job", kind="codex.image", machine="studio",
                     params={"extension": {"prompt": "a fox"}})
    assert not err, text
    job = claim_and_finish(tally, "harness.command", status="done", result={"text": "Made."})
    told = [r[0] for r in rows_of(tally, "SELECT body FROM messages WHERE body LIKE '@scene harness.command%'")]
    assert len(told) == 1 and f"(job {job['id']}) is done" in told[0] and "Made." in told[0], told


def test_a_harness_makes_only_what_its_node_has_code_for(tmp_path):
    for bad, why in ((CODEX_IMAGE.replace('makes = "image"', 'makes = "video"'), "makes"),
                     (CODEX_IMAGE.replace("prompt", "words"), "makes takes a prompt param"),
                     (AIDER + CODEX_IMAGE[CODEX_IMAGE.index("[[commands]]"):].replace("codex.", "aider."), "Codex CLI only")):
        with pytest.raises((manifest.ManifestError, ValueError), match=why):
            load(bad, tmp_path)


def test_only_a_harness_command_has_args(tmp_path):
    """`args` runs a harness's program, which has no process of its own: an extension's commands are its process's,
    and a harness's command takes no params or form, so nothing typed reaches its program."""
    assert load(AIDER + AIDER_VERSION, tmp_path).slash("version").args == ["--version"]
    for bad, why in ((TALLY + AIDER_VERSION.replace("aider.", "tally."), "args is a harness's command"),
                     (AIDER + AIDER_VERSION.replace('{ type = "object" }', '{ type = "object", properties = { x = '
                                                                          '{ type = "string" } } }'), "no form or params"),
                     (AIDER + AIDER_VERSION.replace('args = ["--version"]', ''), "need a process")):
        with pytest.raises((manifest.ManifestError, ValueError), match=why):
            load(bad, tmp_path)


def test_trace_opens_cores_trace_panes_once_the_extension_is_gone(tally):
    """MB-1007: with Trace on no machine, `/trace [channel [ch_N]]` opens a channel's waterfall and `/trace live` the
    traces list, core's own panes, beside the channel on the asker's device; with Trace on one, its own /trace runs."""
    c, james = tally["client"], tally["iphone"]
    device, ch = a_device(tally), counts(tally)
    other = f"ch_{channel(tally['data'], 'Other', 'james', 'hi')}"
    assert next(x for x in commands(c, james) if x["name"] == "trace")["usage"] == ext_commands.TRACE_USAGE
    conn = db.connect(tally["data"] / "board.db")
    member = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    on = next(d for d in pane_agents.devices_of(conn, member) if d["id"] == device)

    def last():
        _, layout = pane_agents.current(conn, member, 1, on)
        return [x for w in layout["windows"] for t in w["tabs"] for _, x in pane_agents.tree_panes(t.get("root"))][-1]
    for typed, pane, said in (("/trace", {"kind": "trace", "channel": ch}, f"{ch}'s trace"),
                              (f"/trace channel {other}", {"kind": "trace", "channel": other}, f"{other}'s trace"),
                              ("/trace live", {"kind": "traces"}, "the traces list")):
        p = ok(say(tally, ch, typed), 201)["post"]
        assert words(p) == f"Opening {said} beside this channel."
        assert ran(got(tally, p["id"])["post"])["pane"]["open"] == pane["kind"]
        assert last() == {**pane, "opened_by": "james"}
    assert didnt_run(tally, say(tally, ch, "/trace thread 3")) == "/trace [channel [ch_N]] · /trace live"
    assert didnt_run(tally, say(tally, ch, "/trace live", app_token(tally["data"], "james", "iPad"))) == \
        "/trace opens the traces list in the app: run it there, or read it with `pointman traces`"
    r = c.post("/v1/node/health", headers=tally["mac"], json={"machine": "studio", "parts": [
        {"id": "extension/trace", "kind": "extension", "name": "Trace", "version": "0.2.1", "state": "ok"}]})
    assert r.status_code < 300, r.text
    assert not any(x["name"] == "trace" for x in commands(c, james))          # (Trace isn't in this catalogue)
    assert ok(say(tally, ch, "/trace live"), 201)["post"]["blocks"][0]["text"]["markdown"] == "/trace live"


def test_a_markdown_param_is_written_over_several_lines():
    """The apps give it a field of several lines (a checklist, EXT-197): by its format or its description's first word."""
    assert ext_commands._lines({"type": "string", "description": "Markdown: one step per `- ` line"})
    assert ext_commands._lines({"type": "string", "format": "markdown"})
    assert not ext_commands._lines({"type": "string", "description": "The page"})
