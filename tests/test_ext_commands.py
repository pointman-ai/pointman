"""An extension's own slash commands and the posts it answers with (MB-276; thread 649 [3966], [3970]):
`/tally bump 3` in a thread runs its command on the machine it's on, the machine's post shows the answer's
text and blocks, and a tap on one of its buttons runs that command as the person who tapped it."""

from pathlib import Path

import pytest

from messageboard.extensions import manifest
from messageboard.server.registry import Registry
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
def tally(env, tmp_path):  # noqa: F811
    folder = tmp_path / "extensions"
    (folder / "tally").mkdir(parents=True)
    (folder / "tally" / "extension.toml").write_text(TALLY)
    registry = Registry(folder)
    env["app"].state.ctx.registry = registry
    next(r.app for r in env["app"].routes if getattr(r, "path", "") == "/v1").state.ctx.registry = registry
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


def test_the_menu_says_which_form_a_verb_opens(tally, tmp_path):
    folder = tmp_path / "extensions"
    (folder / "tally" / "extension.toml").write_text(TALLY + ACCOUNTS)
    registry = Registry(folder)
    tally["app"].state.ctx.registry = registry
    next(r.app for r in tally["app"].routes if getattr(r, "path", "") == "/v1").state.ctx.registry = registry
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
    assert p["author"]["handle"] == "mac" and p["blocks_version"] == 1 and p["blocks"] is None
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
    assert [b["type"] for b in got["blocks"]] == ["text", "chart", "actions"]
    assert got["blocks"][1]["spec"]["title"] == "Loss by step"
    assert [b["title"] for b in got["blocks"][2]["buttons"]] == ["Again", "Reset"]
    assert got["extension"]["status"] == "done" and len(got["extension"]["problems"]) == 3
    assert got["kind"] == "chart" and got["chart"]["title"] == "Loss by step"     # drawn as a chart before blocks

    # a tap runs its button's command as the person, on the same machine
    r = c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/1", headers=james)
    assert r.status_code == 200, r.text
    assert r.json()["extension"]["status"] == "running" and r.json()["extension"]["tapped_by"] == "james"
    assert c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/0", headers=james).status_code == 400   # still busy
    job = claim_and_finish(tally, "tally.reset", status="failed", message="the counter is locked")
    assert job["params"] == {}
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["extension"]["status"] == "failed" and got["extension"]["error"] == "the counter is locked"
    assert [b["type"] for b in got["blocks"]] == ["text", "chart", "actions"]       # what was there stays
    assert c.post(f"/v1/workspaces/ws_1/posts/{p['id']}/actions/9", headers=james).status_code == 400


def test_a_first_answer_that_fails_says_why(tally):
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    thr = thread(tally)
    p = c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james).json()
    claim_and_finish(tally, "tally.usage", status="failed", message="no counters yet")
    got = c.get(f"/v1/workspaces/ws_1/posts/{p['id']}", headers=james).json()["post"]
    assert got["text"] == "Tally couldn't do `/tally …`: no counters yet" and got["extension"]["status"] == "failed"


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


def test_run_on_machine_takes_a_catalogue_extensions_commands(tally, monkeypatch):
    """Agents' run_on_machine looks the command up in the workspace's extensions when it's called, not
    only core's own when core started (MB-276: rota's commands were "no command")."""
    from messageboard.server import ext_commands
    from tests.test_board import call

    real = ext_commands.manifests
    registry = tally["app"].state.ctx.registry
    tally_m = registry.manifests.pop("tally")              # not core's own: only the catalogue has it
    monkeypatch.setattr(ext_commands, "manifests", lambda reg, conn, ws: {**real(reg, conn, ws), "tally": tally_m})
    text, err = call(tally["client"], tally["scene"], "run_on_machine", command="tally.bump", params={"by": 2})
    assert not err and "tally.bump queued" in text, text


def test_an_agent_posts_one_too(tally):
    from tests.test_board import call

    installed(tally)
    thr = int(thread(tally).split("_")[1])
    text, err = call(tally["client"], tally["scene"], "post_message", thread_id=thr, text="/tally bump 2")
    assert not err and "Tally is working on `/tally bump`" in text, text
    assert c_job(tally, "tally.bump")["params"] == {"by": 2}
    text, err = call(tally["client"], tally["scene"], "post_message", thread_id=thr, text="/tally frob")
    assert err and "usage, bump" in text


def c_job(env, kind):
    return env["client"].post("/api/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=env["mac"]).json()
