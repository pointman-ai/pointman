"""The CLI and slash commands mirror each other (James, thread 7431 [13755], [13773]): one table of every board
command (commands.py), which the "/" menu, the run route and docs/dev/commands.json read; POST …/commands/run runs
any of them as its caller, a channel-bound one in the channel it names; and the CLI's board commands have slash forms,
each calling what its own /v1 route does. The .proto's groups are commands too (TYPES-8: typed/slash.py), each verb
run as its /next route runs it. A secret's value is never taken: only its sealed pointer."""

import json
from pathlib import Path

from messageboard.server import commands, db, ext_commands, names, secret_access
from tests.test_approvals import call, james_device, signed
from tests.test_permissions import NODE, in_background
from tests.test_terminals import core, next_of, rows, stream  # noqa: F401  (core: a fixture)

NEXT = "/v1/workspaces/ws_1"
RUN_ROUTE = "/v1/workspaces/ws_1/commands/{command}:run"     # RunCommand, as a card names it: any command
CLI_DOC = Path(commands.__file__).resolve().parents[3] / "docs" / "dev" / "cli.md"


def run(core, text, who="james", channel=None):  # noqa: F811
    """RunCommand: `/name args…` as `who`, in `channel` (its id) when given."""
    name, _, args = text.removeprefix("/").partition(" ")
    return core["c"].post(f"{NEXT}/commands/{name}:run", headers=core[who], json={
        "args": args, **({"channel": {"id": channel}} if channel is not None else {})})


def post_n(r) -> int:
    """The number of the post a typed answer names (its `post`)."""
    return int(r.json()["post"]["id"][5:])


def said(r) -> str:
    assert r.status_code == 200, r.text
    return r.json()["reply"]


def refused(r, status=400) -> str:
    assert r.status_code == status, r.text
    return r.json()["error"]["message"]


def typed(r) -> dict:
    """A typed command's reply: its response's standard JSON, in a code block."""
    text = said(r)
    assert text.startswith("```json\n") and text.endswith("\n```"), text
    return json.loads(text.removeprefix("```json\n").removesuffix("\n```"))


def reply(core, text, who="james"):  # noqa: F811
    """Posted in the fixture's channel, as the apps post (CreatePost, its words a text block)."""
    return core["c"].post(f"{NEXT}/posts", headers=core[who], json={
        "channel": {"id": core["channel"]}, "blocks": [{"text": {"markdown": text}}]})


def posted(r) -> tuple[str, str]:
    """CreatePost's post as the checks read it: (its words, its author's handle)."""
    assert r.status_code == 201, r.text
    post = r.json()["post"]
    handles = {m["id"]: m["handle"] for m in r.json()["linked"]["members"]}
    return "\n\n".join(b["text"]["markdown"] for b in post["blocks"] if "text" in b), handles[post["author"]["id"]]


# ---------------------------------------------------------------- the table


def test_commands_json_is_the_table():
    on_disk = json.loads(commands.JSON_PATH.read_text())
    assert on_disk == commands.table(), "docs/dev/commands.json is stale: uv run python -m messageboard.server.commands --json"
    assert len({c["name"] for c in on_disk["commands"]}) == len(on_disk["commands"])
    for c in on_disk["commands"]:
        assert set(c) <= {"name", "usage", "summary", "verbs", "channel", "cli", "app", "typed"} and \
            c["usage"].startswith("/" + c["name"])
    assert {c["name"] for c in on_disk["commands"] if c.get("app")} == {"member", "token", "pair",
                                                                         "approvals", "pairings", "devices",
                                                                         "my-machines"}


def test_a_typed_group_is_the_apps_when_each_verb_is():
    """A person's verb on a route no card may carry (approvals.NEVER) only an app runs; a group of them is `app`,
    as /pair is, and a group with some of them and some not is refused (the table marks whole commands)."""
    from messageboard.typed.doors import descriptors, doors

    every = {f"{s['service']}.{d['method']}": d for s in doors(descriptors())["services"] for d in s["methods"]}
    assert sorted(d["cli"].removeprefix("pointman ") for d in every.values() if commands.apps_only(d)) == sorted(
        ["approvals list", "approvals get", "approvals approve", "approvals deny", "pairings create", "devices list",
         "devices create", "devices update", "devices delete", "devices join", "devices leave",
         # your machines, as /v1/me/nodes was (thread 20439 [20776]): never a card's
         "my-machines list", "my-machines create", "my-machines delete"])
    assert {n for n, t in commands.TYPED.items() if t.get("app")} == {"approvals", "pairings", "devices", "my-machines"}
    mixed = [{"service": "DeviceService", "doc": "", "methods": [every["DeviceService.ListDevices"],
                                                                 {**every["DeviceService.ListDevices"],
                                                                  "cli": "pointman devices peek", "callers": ["people", "agents"]}]}]
    try:
        commands.typed_commands(mixed)
    except ValueError as e:
        assert str(e) == "/devices: list only an app runs, but not peek: a command is the apps' whole or not at all"
    else:
        raise AssertionError("a mixed group was let through")


def test_every_door_is_a_slash_verb_in_the_table():
    """Each call of the .proto's is `/group verb` as the CLI's `pointman group verb` (TYPES-8), its usage the door's.
    A group that shares a hand-written command's name is one entry: the typed verbs, then the hand-written ones left.
    A call on the caller's own machine (`from_machine`, TYPES-14) has no command."""
    from messageboard.typed.doors import descriptors, doors

    seen = 0
    for s in doors(descriptors())["services"]:
        for d in s["methods"]:
            if d["from_machine"]:
                continue
            _, group, verb = d["cli"].split(" ", 2)
            c = commands.BY_NAME[group]
            assert c.get("typed") and verb in c["verbs"], d["cli"]
            assert "/" + d["usage"].removeprefix("pointman ") in c["usage"].split(" · "), d["cli"]
            seen += 1
    assert seen == sum(len(t["verbs"]) for t in commands.TYPED.values()) > 250
    assert all(t["private"] for t in commands.TYPED.values())
    assert commands.BY_NAME["secrets"]["verbs"] == ["list", "get", "update", "revoke", "reveal", "ask", "add", "share"]
    assert commands.BY_NAME["themes"]["verbs"] == ["list", "update", "delete", "new"]
    # /github is the API's get, and its watches are GithubWatchService's; the github extension's verbs join it in the
    # menu (ext_commands.CORE_VERBS: core's own under its name)
    assert commands.BY_NAME["github"]["verbs"] == ["get"] and "github" not in commands.HAND
    assert commands.BY_NAME["github-watches"]["verbs"] == ["create", "list", "delete"]
    assert list(ext_commands.CORE_VERBS["github"]) == commands.TYPED["github"]["verbs"]
    assert commands.BY_NAME["tasks"]["summary"].startswith("tasks: list, get, create")     # (no service doc)
    assert commands.BY_NAME["reactions"]["summary"] == "Reactions: one emoji at a time, yours"
    for gone in ("posts", "health", "nodes", "tasks", "projects", "workflows", "config", "devices", "permissions",
                 "github"):
        assert gone not in commands.HAND, gone            # all typed now
    assert "agents" not in commands.LOCAL and {"agents restart", "config set"} <= set(commands.LOCAL)


def test_cli_md_says_both_forms_and_what_only_a_machine_does():
    """The hand-written commands each; the typed ones' reference is their calls' (one line says where)."""
    doc = CLI_DOC.read_text()
    assert "Commands from the .proto" in doc
    for c in commands.COMMANDS:
        if c.get("typed") and c["name"] not in commands.HAND:
            continue
        assert f"`/{c['name']}" in doc, c["name"]
    exempt = doc[doc.index("What only a machine can do for itself"):][:1500]
    for local in commands.LOCAL:
        assert f"`{local}`" in exempt or f"`{local.split()[0]} " in exempt, local


def test_the_menu_has_every_command_as_the_table_says(core):  # noqa: F811
    c = core["c"]
    mine = {x["name"]: x for x in c.get(f"{NEXT}/commands", headers=core["james"]).json()["commands"]}
    for entry in commands.COMMANDS:
        got = mine[entry["name"]]
        assert (got["usage"], got["summary"], got.get("private", False)) == \
            (entry["usage"], entry["summary"], entry.get("private", False)), entry["name"]
    theirs = {x["name"] for x in c.get(f"{NEXT}/commands", headers=core["scene"]).json()["commands"]}
    assert {"health", "tasks", "secrets", "pin"} <= theirs and not {"member", "token", "agent"} & theirs
    # an app too old to run commands is offered only the posted ones
    old = {x["name"] for x in c.get("/api/commands", headers=core["james"]).json()["commands"]}
    assert old == {"spawn", "despawn", "pin", "unpin"}


# ---------------------------------------------------------------- the run route


def test_channel_bound_ones_run_in_the_channel_named(core):  # noqa: F811
    assert "acts in a channel" in refused(run(core, "/pin https://example.com/spec Spec"))
    r = run(core, "/pin https://example.com/spec Spec", channel=core["channel"])
    assert said(r).startswith("📌 Pinned") and r.json()["post"]["id"].startswith("post_")
    pins = core["c"].get(f"{NEXT}/channels/{core['channel']}/pins", headers=core["james"]).json()["channelPins"]
    assert [(p["url"], p["title"]) for p in pins] == [("https://example.com/spec", "Spec")]
    # an agent, as its own posted /unpin would (a channel is its id: ch_12, never its bare number)
    assert said(run(core, "/unpin Spec", who="scene", channel=core["channel"])).startswith("Unpinned [Spec]")
    assert run(core, "/pin https://example.com/x", channel="ch_999999").status_code == 404
    # the post is the record, as one posted is
    assert rows(core, "SELECT body FROM messages WHERE id = ?", (post_n(r),))[0]["body"] == said(r)


def test_who_may_run_what(core):  # noqa: F811
    for text in ("/health", "/pin https://example.com", "/member list"):
        assert run(core, text, who="mac").status_code == 403, text           # a node never runs one
    assert run(core, "/member list", who="scene").status_code == 403         # an owner's or admin's, from an app
    assert run(core, "/member list", who="editor").status_code == 403
    assert refused(run(core, "/upgrade blender", who="scene"), 403)            # an owner's, as its route (/add and /remove: agents too, MB-586)
    assert "only the workspace's owners and admins" in refused(run(core, "/add blender --url https://x.dev/mcp", who="editor"), 403)
    assert refused(run(core, "/config get", who="scene"), 403) == "/config get is for people"   # a person's own
    assert refused(run(core, "/devices list", who="scene"), 403)
    # (a command is named apart from its words now, so there's no text without its slash to refuse)
    for bad in ("/nonsense", "/tasks", "/tasks search mirror", "/projects export MB", "/devices add phone",
                "/config set app.theme dusk", "/secrets allow X @scene"):
        assert run(core, bad).status_code == 400, bad


def test_a_run_command_posted_is_refused_and_nothing_is_posted(core):  # noqa: F811
    before = rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"]
    for text in ("/health", "/member list", "/ext list", "/secrets list", "/secrets revoke X", "/github get"):
        r = reply(core, text)
        assert r.status_code == 400 and "run, not posted" in r.json()["error"]["message"], text
    assert "`pointman core ext`" in reply(core, "/ext list").json()["error"]["message"]
    assert rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"] == before


# ---------------------------------------------------------------- /secrets: a pointer, never a value


def stored(core, name="DEER_API_KEY"):  # noqa: F811
    """James stores `name` from the app, sealed to studio."""
    c, james = core["c"], core["james"]
    cx = db.connect(core["data"] / "board.db")
    if not cx.execute("SELECT 1 FROM machine_keys WHERE machine_id = ?", (names.machine_number(cx, "studio"),)).fetchone():
        cx.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                   "VALUES (?, 'age1studio', 'mac', 0, 'age1studio')", (names.machine_number(cx, "studio"),))
    cx.close()
    made = c.post(f"{NEXT}/secrets/{name}/versions", headers=james, json={})
    assert made.status_code == 201, made.text
    version = made.json()["secretVersion"]["id"]
    assert c.post(f"{NEXT}/secrets/{name}/versions/{version}:seal", headers=james,
                  json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}).status_code == 200


def test_a_value_is_refused_and_never_repeated(core):  # noqa: F811
    stored(core)
    for text in ("/secrets add DEER_API_KEY sk-live-not-for-a-post", "/secrets add sk-live-not-for-a-post",
                 "/secrets add DEER_API_KEY pointman://secret/OTHER sk-live-x"):
        for r in (run(core, text), run(core, text, channel=core["channel"]), reply(core, text)):
            message = refused(r)
            assert message == secret_access.NOT_A_POST and "sk-live" not in r.text, (text, r.text)
    assert not rows(core, "SELECT id FROM messages WHERE body LIKE '%sk-live%'")
    assert not rows(core, "SELECT id FROM audit WHERE detail::text LIKE '%sk-live%'")


def test_a_sealed_secrets_pointer_is_kept_as_the_post(core):  # noqa: F811
    stored(core)
    text = "/secrets add DEER_API_KEY pointman://secret/DEER_API_KEY"
    assert "DEER_API_KEY** v1 is in the vault" in said(run(core, text))           # no channel: nothing posted
    r = reply(core, text)                                                          # posted, as the apps do
    assert posted(r) == (text, "james")
    meta = rows(core, "SELECT meta FROM messages WHERE id = ?", (int(r.json()["post"]["id"][5:]),))[0]["meta"]
    assert json.loads(meta)["secret_pointer"] == {"name": "DEER_API_KEY", "version": 1}
    r = run(core, text, channel=core["channel"])                                   # the CLI's, in a channel
    assert said(r) == text and r.json()["post"]
    # a pointer to nothing there, or to one that isn't yours, is refused
    assert "no NOPE in the vault" in refused(run(core, "/secrets add NOPE pointman://secret/NOPE"))
    assert "no DEER_API_KEY in the vault that you may use" in refused(reply(core, text, who="scene"))


def test_secrets_share_posts_its_pointer_for_whoever_may_use_it(core):  # noqa: F811
    """`/secrets share NAME` (James, thread 649 [15747]; `/secrets get` until the typed get took the name, TYPES-8):
    one that's stored already, its pointer posted as you in the channel, which the apps draw as the chip a tap reveals
    and copies. Refused as add is; the value is never touched."""
    stored(core)
    chip = "/secrets share DEER_API_KEY pointman://secret/DEER_API_KEY"
    r = run(core, "/secrets share DEER_API_KEY", channel=core["channel"])     # the apps' "/" menu, and the CLI's
    assert said(r) == chip and r.json()["post"]
    post = rows(core, "SELECT body, meta FROM messages WHERE id = ?", (post_n(r),))[0]
    assert post["body"] == chip
    assert json.loads(post["meta"])["secret_pointer"] == {"name": "DEER_API_KEY", "version": 1}
    for text in ("/secrets share DEER_API_KEY", chip):                         # posted, as typed or as it posts
        assert posted(reply(core, text)) == (chip, "james"), text
    before = rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"]
    assert refused(run(core, "/secrets share DEER_API_KEY")) == secret_access.IN_A_CHANNEL
    assert "no NOPE in the vault" in refused(run(core, "/secrets share NOPE", channel=core["channel"]))
    assert "no DEER_API_KEY in the vault that you may use" in \
        refused(run(core, "/secrets share DEER_API_KEY", who="scene", channel=core["channel"]))
    assert "no DEER_API_KEY in the vault that you may use" in refused(reply(core, "/secrets share DEER_API_KEY",
                                                                            who="scene"))
    for text in ("/secrets share", "/secrets share DEER_API_KEY sk-live-x",
                 "/secrets share DEER_API_KEY pointman://secret/OTHER"):
        message = refused(reply(core, text))
        assert message.startswith("usage: ") and "sk-live" not in message, text
    assert rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"] == before
    # `/secrets get` is the typed get: the item and its log, run and never posted
    assert "run, not posted" in refused(reply(core, "/secrets get DEER_API_KEY"))
    got = typed(run(core, "/secrets get DEER_API_KEY", channel=core["channel"]))
    assert got["secret"]["name"] == "DEER_API_KEY" and "pointman://" not in json.dumps(got)
    assert rows(core, "SELECT COUNT(*) AS n FROM messages")[0]["n"] == before


def test_secrets_list_update_and_revoke_are_the_typed_calls(core):  # noqa: F811
    """What /secrets list, allow, disallow and remove did, as the .proto's list, update and revoke (TYPES-8): each
    answers its response's JSON, and changing who may use one is a person's."""
    stored(core)
    member = {r["handle"]: r["id"] for r in rows(core, "SELECT id, handle FROM members")}
    names = [s["name"] for s in typed(run(core, "/secrets list"))["secrets"]]
    assert names == ["DEER_API_KEY"]
    james, scene = (f'{{"id": "mem_{member[h]}", "name": "{h}"}}' for h in ("james", "scene"))
    out = said(run(core, "/secrets update DEER_API_KEY --access-add @scene"))   # what changed (MB-959)
    assert out == f"**DEER_API_KEY: updated.**\n```diff\n- access: [{james}]\n+ access: [{james}, {scene}]\n```", out
    assert [s["name"] for s in typed(run(core, "/secrets list", who="scene"))["secrets"]] == ["DEER_API_KEY"]
    assert refused(run(core, "/secrets update DEER_API_KEY --access-add @editor", who="scene"), 403) == \
        "/secrets update is for people"
    out = said(run(core, "/secrets update DEER_API_KEY --access-remove @scene"))
    assert out == f"**DEER_API_KEY: updated.**\n```diff\n- access: [{james}, {scene}]\n+ access: [{james}]\n```", out
    typed(run(core, "/secrets revoke DEER_API_KEY"))
    assert typed(run(core, "/secrets list")).get("secrets", []) == []


# ---------------------------------------------------------------- extensions


def test_add_list_upgrade_remove_and_the_catalogue(core, monkeypatch):  # noqa: F811
    c, mac = core["c"], core["mac"]
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "studio"}}, headers=mac).status_code == 200
    out = said(run(core, "/add blender --nodes studio"))
    assert out.startswith("Adding **Blender** 0.1.1 on studio.") and "- studio: installing (job_" in out
    assert rows(core, "SELECT (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind = 'extension.install'") == [{"machine": "studio"}]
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


# ---------------------------------------------------------------- the .proto's verbs (TYPES-8: typed/slash.py)


def test_words_become_the_request_at_each_fields_place():
    """Positionals in door order (a list one takes the rest), `--kebab value` (each time, for a list), `key=value`
    for a map, a true-or-false flag alone as true, each value read as its field's text is, put at its place."""
    from messageboard.typed import slash

    def request(group, verb, *words):
        d, cls, _ = slash.table()[(group, verb)]
        return slash.request_of(d, cls.DESCRIPTOR, list(words))

    assert request("posts", "create", "Relit", "take two", "--reply-to", "post_7", "--also-in-channel") == {
        "blocks": [{"text": {"markdown": "Relit"}}, {"text": {"markdown": "take two"}}],
        "reply_to": {"id": "post_7"}, "also_in_channel": True}
    assert request("posts", "list", "--channel=ch_3", "--limit", "5", "--order", "newest", "--elsewhere", "false") == {
        "channel": {"id": "ch_3"}, "page": {"limit": 5}, "order": "ORDER_NEWEST", "elsewhere": False}
    assert request("config", "update", "--values", "app.panes.opacity=0.8", "--values", "app.theme=dusk",
                   "--values", "app.links.open_in_app=true", "--version", "3") == {
        "values": {"app.panes.opacity": 0.8, "app.theme": "dusk", "app.links.open_in_app": True}, "version": 3}
    # a reference by its name (a leading @ off) or, with `-id`, its id; each of a list's one of the list (TYPES-20)
    assert request("tasks", "update", "MB-12", "--title", "Mirror it", "--doers-add", "@scene", "--doers-add-ids",
                   "mem_4", "--priority", "high") == {
        "task": {"name": "MB-12"}, "changes": {"work": {"title": "Mirror it"}, "priority": "PRIORITY_HIGH"},
        "doers_add": [{"name": "scene"}, {"id": "mem_4"}]}
    assert request("tasks", "get", "--task-id", "task_412") == {"task": {"id": "task_412"}}


def test_posts_create_list_and_get(core):  # noqa: F811
    """`/posts …` as PostService has them (it was hand-written, TYPES-4): create in the channel it's run in (or
    --channel's), each word a text block; list a channel's; get one."""
    made = typed(run(core, f"/posts create 'Relit, take two' --reply-to post_{core['post']}", who="scene",
                     channel=core["channel"]))
    post = made["post"]
    assert post["channel"]["id"] == core["channel"] and [b["text"]["markdown"] for b in post["blocks"]] == \
        ["Relit, take two"]
    assert {m["id"]: m["handle"] for m in made["linked"]["members"]}[post["author"]["id"]] == "scene"
    assert rows(core, "SELECT body FROM messages WHERE id = ?", (int(post["id"][5:]),))[0]["body"] == \
        "Relit, take two"
    listed = typed(run(core, f"/posts list --channel {core['channel']}"))["posts"]
    assert [q["id"] for q in listed][-1] == post["id"]
    got = typed(run(core, f"/posts get {post['id']}"))["post"]
    assert got["id"] == post["id"] and got["blocks"][0]["text"]["markdown"] == "Relit, take two"
    assert typed(run(core, "/posts create elsewhere", channel=core["channel"]))["post"]["channel"]["id"] == \
        core["channel"]
    # what the door takes, else its usage (400); what the .proto's rules refuse, their words (422)
    r = run(core, "/posts create hello")                                 # neither a channel nor a thread
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "where", r.text
    assert refused(run(core, "/posts list --nope")) == "--nope isn't one of its flags: usage: /posts list [flags]"
    assert refused(run(core, "/posts get post_1 post_2")) == "'post_2' is more than it takes: usage: /posts get <post>"
    assert refused(run(core, "/posts list --limit")) == "--limit takes a value: usage: /posts list [flags]"
    assert refused(run(core, "/posts list --limit 9999", channel=core["channel"]), 422) == "page.limit: 1 to 200"
    r = run(core, "/posts list")                                         # neither a channel, a thread nor a task
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "where", r.text
    # posted, a typed verb is refused as any run command is
    r = reply(core, "/posts list")
    assert r.status_code == 400 and "run, not posted" in r.json()["error"]["message"]


def test_tasks_and_projects(core):  # noqa: F811
    c, james = core["c"], core["james"]
    assert c.post(f"{NEXT}/projects", headers=james,
                  json={"project": {"key": "MB", "work": {"title": "Message Board"}}}).status_code == 201
    assert c.post(f"{NEXT}/tasks", headers=james,
                  json={"project": {"name": "MB"}, "task": {"work": {"title": "Mirror the CLI"}}}).status_code == 201
    assert [p["key"] for p in typed(run(core, "/projects list"))["projects"]] == ["MB"]
    found = typed(run(core, "/tasks list --query mirror", who="scene"))["tasks"]
    assert [(t["ref"], t["work"]["title"]) for t in found] == [("MB-1", "Mirror the CLI")]
    assert typed(run(core, "/tasks list --query nothing-like-it")).get("tasks", []) == []
    assert refused(run(core, "/tasks delete MB-1", who="scene"), 403) == "/tasks delete is for people"


def test_config_is_a_persons_and_its_update_waits_for_core(core):  # noqa: F811
    """UpdateConfig is async: run here, it's awaited on core's loop, as its route awaits it."""
    out = said(run(core, "/config update --values app.panes.opacity=0.8"))   # what changed (MB-959)
    assert out.startswith("**config: updated.**\n```diff\n") and '+ values: {"app.panes.opacity": 0.8}' in out, out
    assert typed(run(core, "/config get"))["config"]["version"] == 1
    said(run(core, "/config update --values app.links.open_in_app=true --on mobile --version 1"))
    assert typed(run(core, "/config get --on mobile"))["config"]["values"]["app.links.open_in_app"] is True
    assert refused(run(core, "/config update --values app.theme=dusk"), 409)            # version 0: it's moved on
    assert refused(run(core, "/config update --values novalue")) == \
        "--values takes key=value: usage: /config update [flags]"


def test_themes_list_and_new(core):  # noqa: F811
    from messageboard.server import themes as core_themes

    first = sorted(core_themes.builtin_ids())[0]
    assert said(run(core, f"/themes new my-dusk --from {first}")).startswith(f"Made **my-dusk** from {first}")
    mine = core["c"].get("/v1/me/themes", headers=core["james"]).json()["themes"]
    assert [t["id"] for t in mine] == ["my-dusk"] and 'id = "my-dusk"' in mine[0]["toml"]
    assert [t["id"] for t in typed(run(core, "/themes list"))["themes"]] == ["my-dusk"]
    assert "already" in refused(run(core, "/themes new my-dusk"))
    assert said(run(core, "/themes new my-dusk --force")).startswith("Made **my-dusk**")
    assert "built-in theme's id" in refused(run(core, f"/themes new {first}"))
    assert "isn't an id" in refused(run(core, "/themes new My_Theme"))


def test_permission_rules_through_its_node_and_a_request_as_a_card(core):  # noqa: F811
    c = core["c"]
    cx = db.connect(core["data"] / "board.db")
    names.machine_number(cx, "studio")        # (a machine core knows, as its node's report makes it: TYPES-19)
    cx.close()
    assert refused(run(core, "/permission-rules list")) == ("--machine or --machine-id is missing: usage: "
                                                            "/permission-rules list (--machine <machine name> | "
                                                            "--machine-id <machine id>)")
    with stream(c, core["mac"], NODE) as node:
        t, out = in_background(lambda: run(core, "/permission-rules list --machine studio"))
        t.join(1)                                         # an answer before the node is asked is a refusal: say it
        assert "r" not in out, out["r"].text
        cmd = next_of(node, "command")
        assert cmd["kind"] == "permission.list"
        node.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "done", "result": {"lists": {"permissions.allow": ["Bash(ls:*)"]}}}})
        t.join(15)
    assert "Bash(ls:*)" in said(out["r"])
    r = run(core, "/permissions create 'Bash(gh pr merge:*)' --list allow --why 'merge reviewed PRs' --machine studio",
            channel=core["channel"])
    assert typed(r)["permission"]["rule"] == "Bash(gh pr merge:*)"
    assert rows(core, "SELECT r.rule, mc.name AS machine FROM permission_requests r JOIN machines mc ON mc.id = r.machine_id") == [{"rule": "Bash(gh pr merge:*)",
                                                                            "machine": "studio"}]


# ---------------------------------------------------------------- nodes and machines: /health /nodes /status /devices


PARTS = [{"id": "node", "kind": "node", "version": "0.1.0", "state": "ok"},
         {"id": "harness/claude", "kind": "harness", "name": "claude", "version": "2.1.2", "latest": "2.1.4",
          "state": "ok", "needs": ["update"], "why": "2.1.2 → 2.1.4"}]


def test_health_nodes_status_and_devices(core):  # noqa: F811
    c = core["c"]
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=core["mac"]).status_code == 200
    assert "studio" in json.dumps(typed(run(core, "/health list --all")))
    with stream(c, core["mac"], NODE):
        assert "studio" in json.dumps(typed(run(core, "/nodes list")))
        status = said(run(core, "/status --nodes studio,nixos"))          # this node's, hand-written
        assert "- nixos: core doesn't know a node there" in status and "job(s) open" in status
    assert typed(run(core, "/devices list")).get("devices", []) == []


# ---------------------------------------------------------------- /workflows (FLOW-5)


def test_workflows_list_get_and_test(core):  # noqa: F811
    """`edit` is `pointman`'s alone (a file there); the rest are the .proto's WorkflowService."""
    from tests.test_workflows import CANARY

    c, james = core["c"], core["james"]
    assert typed(run(core, "/workflows list")).get("workflows", []) == []
    assert c.post(f"{NEXT}/workflows/canary:save", json={"text": CANARY}, headers=james).status_code == 200
    assert [f["name"] for f in typed(run(core, "/workflows list"))["workflows"]] == ["canary"]
    assert "Canary fired" in json.dumps(typed(run(core, "/workflows get canary", who="scene")))
    dry = typed(run(core, "/workflows test canary"))                       # a dry run, doing none of it
    assert "post in ch_9101: Decoy " in json.dumps(dry, ensure_ascii=False), dry
    assert typed(run(core, "/workflow-runs list --workflow canary")).get("runs", []) == []
    assert refused(run(core, "/workflows edit canary")).startswith("usage: /workflows list")


# ---------------------------------------------------------------- under a card: pointman acting as you


def test_a_card_runs_only_the_command_it_names(core):  # noqa: F811
    """`pointman pin` acts as James through a card (approvals.py) whose route is this one; since the route runs
    every command, a call on that card runs /pin only, never /secrets allow or a token."""
    c, mac, james = core["c"], core["mac"], core["james"]
    stored(core)
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=mac, json={
        "machine": "studio", "command": f"pointman pin https://example.com/spec Spec --channel {core['channel']}",
        "summary": "Run /pin https://example.com/spec Spec",
        "routes": [{"method": "POST", "path": RUN_ROUTE}], "limit": 5}).json()
    assert c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)).status_code == 200
    for text in ("/secrets allow DEER_API_KEY @scene", "/token create sneaky admin", "/unpin Spec"):
        name, _, args = text.removeprefix("/").partition(" ")
        r = call(c, mac, a, "POST", f"{NEXT}/commands/{name}:run", {"args": args})
        assert r.json()["status"] == 403, (text, r.text)
    r = call(c, mac, a, "POST", f"{NEXT}/commands/pin:run",
             {"args": "https://example.com/spec Spec", "channel": {"id": core["channel"]}})
    assert r.json()["status"] == 200 and r.json()["body"]["reply"].startswith("📌 Pinned"), r.text
    james_id = f"mem_{rows(core, 'SELECT id FROM members WHERE handle = ?', ('james',))[0]['id']}"
    assert c.get(f"{NEXT}/secrets/DEER_API_KEY", headers=james).json()["secret"]["access"] == [
        {"id": james_id, "name": "james"}]


def test_a_card_never_runs_a_typed_verb_whose_route_it_couldnt_carry(core, monkeypatch):  # noqa: F811
    """A card can't carry a route that makes a pairing, a device or a token (approvals.NEVER), so this route, which
    runs every command, never runs the typed verb of one either, even on a card that names it: its group is the
    apps' (`app`, as /pair is), and the runner checks the route itself too."""
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=mac, json={
        "machine": "studio", "command": "pointman pairings create", "summary": "Run /pairings create",
        "routes": [{"method": "POST", "path": RUN_ROUTE}], "limit": 5}).json()
    assert c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=james, json=signed(k, fp, a)).status_code == 200
    r = call(c, mac, a, "POST", f"{NEXT}/commands/pairings:run", {"args": "create"})
    assert r.json()["status"] == 403 and "needs a card of its own" in r.text, r.text      # the apps' command
    monkeypatch.delitem(commands.BY_NAME["pairings"], "app")                                # were it not marked
    r = call(c, mac, a, "POST", f"{NEXT}/commands/pairings:run", {"args": "create"})
    assert r.json()["status"] == 403 and "an approval never runs it" in r.text, r.text      # the route's own check
    assert rows(core, "SELECT COUNT(*) AS n FROM pairings") == [{"n": 0}]
