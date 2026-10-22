"""The CLI and slash commands mirror each other (James, thread 7431 [13755], [13773]): one table of every board
command (commands.py), which the "/" menu, the run route and docs/dev/commands.json read; POST …/commands/run runs
any of them as its caller, a thread-bound one in the thread it names; and the CLI's board commands have slash forms,
each calling what its own /v1 route does. A secret's value is never taken: only its sealed pointer."""

import json
from pathlib import Path

from messageboard.server import commands, db, secret_access
from tests.test_approvals import call, james_device, signed
from tests.test_permissions import NODE, in_background
from tests.test_terminals import core, next_of, rows, stream  # noqa: F401  (core: a fixture)

RUN = "/v1/workspaces/ws_1/commands/run"
CLI_DOC = Path(commands.__file__).resolve().parents[3] / "docs" / "dev" / "cli.md"


def run(core, text, who="james", thread=None):  # noqa: F811
    return core["c"].post(RUN, json={"text": text, **({"thread": thread} if thread is not None else {})},
                          headers=core[who])


def said(r) -> str:
    assert r.status_code == 200, r.text
    return r.json()["reply"]


def refused(r, status=400) -> str:
    assert r.status_code == status, r.text
    return r.json()["error"]["message"]


def reply(core, text, who="james"):  # noqa: F811
    """Posted in the fixture's thread, as the apps post."""
    return core["c"].post(f"/v1/workspaces/ws_1/threads/{core['thread']}/posts", json={"text": text}, headers=core[who])


# ---------------------------------------------------------------- the table


def test_commands_json_is_the_table():
    on_disk = json.loads(commands.JSON_PATH.read_text())
    assert on_disk == commands.table(), "docs/dev/commands.json is stale: uv run python -m messageboard.server.commands --json"
    assert len({c["name"] for c in on_disk["commands"]}) == len(on_disk["commands"])
    for c in on_disk["commands"]:
        assert set(c) <= {"name", "usage", "summary", "verbs", "thread", "cli", "app"} and \
            c["usage"].startswith("/" + c["name"])
    assert {c["name"] for c in on_disk["commands"] if c.get("app")} == {"member", "token", "pair"}


def test_cli_md_says_both_forms_and_what_only_a_machine_does():
    doc = CLI_DOC.read_text()
    for c in commands.COMMANDS:
        assert f"`/{c['name']}" in doc, c["name"]
    exempt = doc[doc.index("What only a machine can do for itself"):][:1500]
    for local in commands.LOCAL:
        assert f"`{local}`" in exempt or f"`{local.split()[0]} " in exempt, local


def test_the_menu_has_every_command_as_the_table_says(core):  # noqa: F811
    c = core["c"]
    mine = {x["name"]: x for x in c.get("/v1/workspaces/ws_1/commands", headers=core["james"]).json()}
    for entry in commands.COMMANDS:
        got = mine[entry["name"]]
        assert (got["usage"], got["summary"], got["private"]) == \
            (entry["usage"], entry["summary"], entry.get("private", False)), entry["name"]
    theirs = {x["name"] for x in c.get("/v1/workspaces/ws_1/commands", headers=core["scene"]).json()}
    assert {"health", "tasks", "secrets", "pin"} <= theirs and not {"member", "token", "agent"} & theirs
    # an app too old to run commands is offered only the posted ones
    old = {x["name"] for x in c.get("/api/commands", headers=core["james"]).json()["commands"]}
    assert old == {"spawn", "despawn", "pin", "unpin", "github"}


# ---------------------------------------------------------------- the run route


def test_thread_bound_ones_run_in_the_thread_named(core):  # noqa: F811
    assert "acts in a thread" in refused(run(core, "/pin https://example.com/spec Spec"))
    r = run(core, "/pin https://example.com/spec Spec", thread=core["thread"])
    assert said(r).startswith("📌 Pinned") and r.json()["post"].startswith("post_")
    pins = core["c"].get(f"/v1/workspaces/ws_1/threads/{core['thread']}", params={"include": "pins"},
                         headers=core["james"]).json()["pins"]
    assert [(p["url"], p["title"]) for p in pins] == [("https://example.com/spec", "Spec")]
    # an agent, as its own posted /unpin would; the thread by its number too
    assert said(run(core, "/unpin Spec", who="scene", thread=core["n"])).startswith("Unpinned [Spec]")
    assert run(core, "/pin https://example.com/x", thread="thr_999999").status_code == 404
    # the post is the record, as one posted is
    assert rows(core, "SELECT body FROM messages WHERE id = ?", (int(r.json()["post"][5:]),))[0]["body"] == \
        said(r)


def test_who_may_run_what(core):  # noqa: F811
    for text in ("/health", "/pin https://example.com", "/member list"):
        assert run(core, text, who="mac").status_code == 403, text           # a node never runs one
    assert run(core, "/member list", who="scene").status_code == 403         # an owner's or admin's, from an app
    assert run(core, "/member list", who="editor").status_code == 403
    assert refused(run(core, "/upgrade blender", who="scene"), 403)            # an owner's, as its route (/add and /remove: agents too, MB-586)
    assert "only the workspace's owners and admins" in refused(run(core, "/add blender --url https://x.dev/mcp", who="editor"), 403)
    assert refused(run(core, "/config list", who="scene"), 403)              # a person's own settings
    assert refused(run(core, "/devices", who="scene"), 403)
    for bad in ("/nonsense", "health", "/tasks", "/projects export MB", "/devices add phone"):
        assert run(core, bad).status_code == 400, bad


def test_a_run_command_posted_is_refused_and_nothing_is_posted(core):  # noqa: F811
    before = rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"]
    for text in ("/health", "/member list", "/ext list", "/secrets list", "/secrets remove X"):
        r = reply(core, text)
        assert r.status_code == 400 and "run, not posted" in r.json()["error"]["message"], text
    assert "`pointman core ext`" in reply(core, "/ext list").json()["error"]["message"]
    assert rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"] == before


# ---------------------------------------------------------------- /secrets: a pointer, never a value


def stored(core, name="DEER_API_KEY"):  # noqa: F811
    """James stores `name` from the app, sealed to studio."""
    c, james = core["c"], core["james"]
    cx = db.connect(core["data"] / "board.db")
    if not cx.execute("SELECT 1 FROM machine_keys WHERE machine = 'studio'").fetchone():
        cx.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                   "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    cx.close()
    made = c.post("/v1/workspaces/ws_1/secrets", json={"name": name}, headers=james).json()
    assert c.put(f"/v1/workspaces/ws_1/secrets/{made['id']}/seals", headers=james,
                 json={"seals": [{"machine": "studio", "sealed": "SEALED"}]}).status_code == 200


def test_a_value_is_refused_and_never_repeated(core):  # noqa: F811
    stored(core)
    for text in ("/secrets add DEER_API_KEY sk-live-not-for-a-post", "/secrets add sk-live-not-for-a-post",
                 "/secrets add DEER_API_KEY pointman://secret/OTHER sk-live-x"):
        for r in (run(core, text), run(core, text, thread=core["thread"]), reply(core, text)):
            message = refused(r)
            assert message == secret_access.NOT_A_POST and "sk-live" not in r.text, (text, r.text)
    assert not rows(core, "SELECT id FROM messages WHERE body LIKE '%sk-live%'")
    assert not rows(core, "SELECT id FROM audit WHERE detail::text LIKE '%sk-live%'")


def test_a_sealed_secrets_pointer_is_kept_as_the_post(core):  # noqa: F811
    stored(core)
    text = "/secrets add DEER_API_KEY pointman://secret/DEER_API_KEY"
    assert "DEER_API_KEY** v1 is in the vault" in said(run(core, text))           # no thread: nothing posted
    r = reply(core, text)                                                          # posted, as the apps do
    assert r.status_code == 201 and r.json()["text"] == text and r.json()["author"]["handle"] == "james"
    meta = rows(core, "SELECT meta FROM messages WHERE id = ?", (int(r.json()["id"][5:]),))[0]["meta"]
    assert json.loads(meta)["secret_pointer"] == {"name": "DEER_API_KEY", "version": 1}
    r = run(core, text, thread=core["thread"])                                     # the CLI's, in a thread
    assert said(r) == text and r.json()["post"]
    # a pointer to nothing there, or to one that isn't yours, is refused
    assert "no NOPE in the vault" in refused(run(core, "/secrets add NOPE pointman://secret/NOPE"))
    assert "no DEER_API_KEY in the vault that you may use" in refused(reply(core, text, who="scene"))


def test_secrets_get_posts_its_pointer_for_whoever_may_use_it(core):  # noqa: F811
    """`/secrets get NAME` (James, thread 649 [15747]): one that's stored already, its pointer posted as you in the
    thread, which the apps draw as the chip a tap reveals and copies. Refused as add is; the value is never touched."""
    stored(core)
    chip = "/secrets get DEER_API_KEY pointman://secret/DEER_API_KEY"
    r = run(core, "/secrets get DEER_API_KEY", thread=core["thread"])         # the apps' "/" menu, and the CLI's
    assert said(r) == chip and r.json()["post"]
    post = rows(core, "SELECT body, meta FROM messages WHERE id = ?", (int(r.json()["post"][5:]),))[0]
    assert post["body"] == chip
    assert json.loads(post["meta"])["secret_pointer"] == {"name": "DEER_API_KEY", "version": 1}
    for text in ("/secrets get DEER_API_KEY", chip):                           # posted, as typed or as it posts
        r = reply(core, text)
        assert r.status_code == 201 and r.json()["text"] == chip and r.json()["author"]["handle"] == "james", r.text
    before = rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"]
    assert refused(run(core, "/secrets get DEER_API_KEY")) == secret_access.IN_A_THREAD
    assert "no NOPE in the vault" in refused(run(core, "/secrets get NOPE", thread=core["thread"]))
    assert "no DEER_API_KEY in the vault that you may use" in \
        refused(run(core, "/secrets get DEER_API_KEY", who="scene", thread=core["thread"]))
    assert "no DEER_API_KEY in the vault that you may use" in refused(reply(core, "/secrets get DEER_API_KEY",
                                                                            who="scene"))
    for text in ("/secrets get", "/secrets get DEER_API_KEY sk-live-x",
                 "/secrets get DEER_API_KEY pointman://secret/OTHER"):
        message = refused(reply(core, text))
        assert message.startswith("usage: ") and "sk-live" not in message, text
    assert rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"] == before


def test_secrets_list_allow_disallow_remove(core):  # noqa: F811
    stored(core)
    assert "**DEER_API_KEY** v1 · for @james · on studio" in said(run(core, "/secrets list"))
    assert said(run(core, "/secrets allow DEER_API_KEY @scene")) == "@scene may use **DEER_API_KEY** now."
    assert "for @james, @scene" in said(run(core, "/secrets list"))
    assert "DEER_API_KEY" in said(run(core, "/secrets list", who="scene"))      # an agent sees what it may use
    assert run(core, "/secrets allow DEER_API_KEY @editor", who="scene").status_code == 403
    r = run(core, "/secrets disallow DEER_API_KEY @scene", thread=core["thread"])  # in a thread: its note
    assert said(r).startswith("🔑 scene can't use **DEER_API_KEY**") and r.json()["post"]
    assert said(run(core, "/secrets remove DEER_API_KEY")).startswith("Revoked **DEER_API_KEY**")
    assert said(run(core, "/secrets list")).startswith("The vault is empty")


# ---------------------------------------------------------------- extensions


def test_add_list_upgrade_remove_and_the_catalogue(core, monkeypatch):  # noqa: F811
    c, mac = core["c"], core["mac"]
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "studio"}}, headers=mac).status_code == 200
    out = said(run(core, "/add blender --nodes studio"))
    assert out.startswith("Adding **Blender** 0.1.1 on studio.") and "- studio: installing (job_" in out
    assert rows(core, "SELECT machine FROM requests WHERE kind = 'extension.install'") == [{"machine": "studio"}]
    assert "kept to ==0.1.1" in said(run(core, "/add blender==0.1.1 --nodes studio"))
    assert "**Blender** · extension" in said(run(core, "/list"))
    assert "- studio: upgrading blender (job_" in said(run(core, "/upgrade blender --nodes studio"))
    assert "takes names" in refused(run(core, "/upgrade blender==0.2"))
    assert "no node on nowhere" in refused(run(core, "/add blender --nodes nowhere"), 404)
    removed = said(run(core, "/remove blender --nodes studio"))
    assert removed.startswith("Removing **blender** from studio") and "removing (job_" in removed
    assert "**blender** 0.1.1 · " in said(run(core, "/ext list"))
    assert "isn't one of its options" in refused(run(core, "/add blender --everywhere"))
    # its repo, as the marketplace's install line names it: brought into the catalogue first, as `pointman add` does
    from types import SimpleNamespace

    from messageboard.server import extension_releases

    asked, catalogue = [], extension_releases.manifests

    def add(c, ws, repo, tag, p, taken, **kw):
        asked.append(repo)
        return SimpleNamespace(manifest=catalogue(None, c, workspace_id=ws)["blender"][0], source={})
    monkeypatch.setattr(extension_releases, "add", add)
    out = said(run(core, "/add someone/pointman-blender --nodes studio"))
    assert asked == ["someone/pointman-blender"] and out.startswith("Brought Blender 0.1.1 into the workspace's "
                                                                    "catalogue.\nAdding **Blender** 0.1.1 on studio.")


def test_mcp_servers_take_secrets_never_values(core):  # noqa: F811
    stored(core, "DOCS_TOKEN")
    out = said(run(core, "/add docs --url https://docs.example/mcp --header Authorization=secret:DOCS_TOKEN"))
    assert out.startswith("Added the MCP server **docs** (https://docs.example/mcp, on every node), for no agents yet")
    message = refused(run(core, "/add docs --header Authorization=Bearer-sk-live-x"))
    assert "never a value" in message and "sk-live" not in message
    assert said(run(core, "/add docs --url https://docs.example/v2/mcp")).startswith(
        "Changed the MCP server **docs** (https://docs.example/v2/mcp, on every node)")     # the header kept
    assert "Authorization" in str(rows(core, "SELECT headers FROM mcp_servers WHERE name = 'docs'"))
    assert "**docs** · mcp" in said(run(core, "/list"))
    assert "goes from every node" in refused(run(core, "/remove docs --nodes studio"))
    assert said(run(core, "/remove docs")).startswith("Removed the MCP server **docs**")


# ---------------------------------------------------------------- settings: /config /themes /permissions


def test_config_set_get_list_unset(core):  # noqa: F811
    assert said(run(core, "/config set app.panes.opacity 0.8")) == "`app.panes.opacity` = `0.8`."
    assert said(run(core, "/config get app.panes.opacity")) == "`app.panes.opacity` = `0.8` (app.toml)"
    assert said(run(core, "/config set app.links.open_in_app true --on mobile")) == \
        "`app.links.open_in_app` = `true` on mobile."
    assert "`app.panes.opacity`" in said(run(core, "/config list app.panes"))
    assert said(run(core, "/config unset app.panes.opacity")) == "`app.panes.opacity` is back to its default."
    assert "isn't set" in said(run(core, "/config get app.panes.opacity"))


def test_themes_list_and_new(core):  # noqa: F811
    listed = said(run(core, "/themes list"))
    first = listed.split("\n")[0].removeprefix("- ").removesuffix(" (built in)")
    assert said(run(core, f"/themes new my-dusk --from {first}")).startswith(f"Made **my-dusk** from {first}")
    mine = core["c"].get("/v1/me/themes", headers=core["james"]).json()["themes"]
    assert [t["id"] for t in mine] == ["my-dusk"] and 'id = "my-dusk"' in mine[0]["toml"]
    assert "- my-dusk (yours)" in said(run(core, "/themes list"))
    assert "already" in refused(run(core, "/themes new my-dusk"))
    assert said(run(core, "/themes new my-dusk --force")).startswith("Made **my-dusk**")
    assert "built-in theme's id" in refused(run(core, f"/themes new {first}"))
    assert "isn't an id" in refused(run(core, "/themes new My_Theme"))


def test_permissions_list_through_its_node_and_request_as_a_card(core):  # noqa: F811
    c = core["c"]
    assert "--machine" in refused(run(core, "/permissions list"))
    with stream(c, core["mac"], NODE) as node:
        t, out = in_background(lambda: run(core, "/permissions list --machine studio"))
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.list"
        node.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "done", "result": {"lists": {"permissions.allow": ["Bash(ls:*)"]}}}})
        t.join(15)
    assert "- permissions.allow: `Bash(ls:*)`" in said(out["r"])
    assert "puts a card in a thread" in refused(run(core, "/permissions request allow Bash(git:*) --why tests "
                                                          "--machine studio"))
    r = run(core, "/permissions request allow 'Bash(gh pr merge:*)' --why 'merge reviewed PRs' --machine studio",
            thread=core["thread"])
    assert said(r).startswith("Asked for `Bash(gh pr merge:*)` in studio's permissions.allow")
    assert rows(core, "SELECT rule, machine FROM permission_requests") == [{"rule": "Bash(gh pr merge:*)",
                                                                            "machine": "studio"}]


# ---------------------------------------------------------------- nodes and machines: /health /nodes /status /devices


PARTS = [{"id": "node", "kind": "node", "version": "0.1.0", "state": "ok"},
         {"id": "client/claude", "kind": "client", "name": "claude", "version": "2.1.2", "latest": "2.1.4",
          "state": "ok", "needs": ["update"], "why": "2.1.2 → 2.1.4"}]


def test_health_show_check_fix(core):  # noqa: F811
    c = core["c"]
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=core["mac"]).status_code == 200
    shown = said(run(core, "/health"))
    assert shown.startswith("**studio** (reported ") and "- client/claude: 2.1.2 → 2.1.4 · needs update" in shown
    assert "- node: 0.1.0" in said(run(core, "/health show studio --all"))
    assert "- studio: checking again (job_" in said(run(core, "/health check studio"))
    assert said(run(core, "/health fix studio client/claude")).startswith("- studio: update client/claude (job_")
    assert said(run(core, "/health fix studio --what restart")) == "Nothing to fix on studio."
    assert "--what: update, auth or restart" in refused(run(core, "/health fix --what nuke"))


def test_nodes_status_and_devices(core):  # noqa: F811
    with stream(core["c"], core["mac"], NODE):
        nodes = said(run(core, "/nodes"))
        assert "on studio · stream" in nodes and "takes permission.add, permission.list" in nodes
        status = said(run(core, "/status --nodes studio,nixos"))
        assert "- nixos: core doesn't know a node there" in status and "job(s) open" in status
    assert said(run(core, "/devices")) == "No devices yet."
    from tests.test_terminals import device_key

    fp = core["c"].post("/v1/me/devices", headers=core["james"],
                        json={"name": "James's iPhone", "key": device_key()[1], "kind": "mobile"}).json()["fingerprint"]
    assert said(run(core, "/devices list")) == f"- **James's iPhone** · mobile · waiting · {fp} · this one"


# ---------------------------------------------------------------- /tasks /projects


def test_tasks_and_projects(core):  # noqa: F811
    c, james = core["c"], core["james"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Mirror the CLI", "parent": "MB"}, headers=james)
    assert said(run(core, "/projects list")) == "- MB · " + rows(
        core, "SELECT state FROM items WHERE level = 'project'")[0]["state"] + " · Message Board"
    found = said(run(core, "/tasks search mirror", who="scene"))
    assert found.startswith("- MB-1 · ") and found.endswith("· Mirror the CLI")
    assert said(run(core, "/tasks search nothing-like-it")).startswith("No tasks match")
    assert "--limit: a number" in refused(run(core, "/tasks search mirror --limit lots"))


# ---------------------------------------------------------------- /workflows (FLOW-5)


def test_workflows_list_show_test_and_runs(core):  # noqa: F811
    """`edit` is `pointman`'s alone (a file there); the rest are what their routes give whoever runs them."""
    from tests.test_workflows import CANARY

    c, james = core["c"], core["james"]
    assert said(run(core, "/workflows list")) == "No workflows yet."
    url = "/v1/workspaces/ws_1/workflows/canary/toml"
    assert c.put(url, json={"text": CANARY}, headers=james).status_code == 200
    # an agent's edit of one that's on is a draft beside it: revision 1 keeps running
    assert c.put(url, json={"text": CANARY.replace("Canary fired", "Canary!")}, headers=core["scene"]).json()["draft"]
    assert said(run(core, "/workflows list")) == \
        "- **canary** · on, running revision 1; revision 2 is a draft · canary · no runs yet"
    shown = said(run(core, "/workflows show canary", who="scene"))
    assert shown.startswith("**canary** · revision 2 · saved by @scene · on, running revision 1; revision 2 is a "
                            "draft\n```toml\n")
    assert 'name = "Canary!"' in shown
    dry = said(run(core, "/workflows test canary"))
    assert dry.startswith("Dry run of **canary**, doing none of it, with this event:\n```json\n{")
    assert "1. `say` (post): post in #security › Canary: Decoy " in dry
    assert "4. `step4` (needs_you): runs if steps.ask.choice hold(s), once known" in dry
    assert said(run(core, "/workflows runs canary")) == "No runs yet."
    assert "canary has no run 7" in refused(run(core, "/workflows runs canary 7"))
    assert "`pointman workflows edit <name>`" in refused(run(core, "/workflows edit canary"))
    assert refused(run(core, "/workflows show nothing"), 404)


# ---------------------------------------------------------------- under a card: pointman acting as you


def test_a_card_runs_only_the_command_it_names(core):  # noqa: F811
    """`pointman pin` acts as James through a card (approvals.py) whose route is this one; since the route runs
    every command, a call on that card runs /pin only, never /secrets allow or a token."""
    c, mac, james = core["c"], core["mac"], core["james"]
    stored(core)
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=mac, json={
        "machine": "studio", "command": f"pointman pin https://example.com/spec Spec --thread {core['n']}",
        "summary": "Run /pin https://example.com/spec Spec",
        "routes": [{"method": "POST", "path": "/v1/workspaces/ws_1/commands/run"}], "limit": 5}).json()
    assert c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/approve", headers=james,
                  json=signed(k, fp, a)).status_code == 200
    for text in ("/secrets allow DEER_API_KEY @scene", "/token create sneaky admin", "/unpin Spec"):
        r = call(c, mac, a, "POST", "/v1/workspaces/ws_1/commands/run", {"text": text})
        assert r.json()["status"] == 403, (text, r.text)
    r = call(c, mac, a, "POST", "/v1/workspaces/ws_1/commands/run",
             {"text": "/pin https://example.com/spec Spec", "thread": core["n"]})
    assert r.json()["status"] == 200 and r.json()["body"]["reply"].startswith("📌 Pinned"), r.text
    assert c.get("/v1/workspaces/ws_1/secrets/DEER_API_KEY", headers=james).json()["access"] == ["james"]
