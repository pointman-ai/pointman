"""Every typed call agents may make, as an MCP tool at /mcp (TYPES-7, TYPES-12; docs/dev/types.md): the tools served and
each one's inputs come from the .proto (its doors, over descriptors.pb), calls only people may make are left out, and
none is written by hand: what runs on the agent's own machine and what acts on its person's panes are typed calls too,
and the node's own tools come from its .proto (TYPES-14). A tool's answer is its response as text (typed/text.py)."""

import json
import re
from pathlib import Path

from pointman.v1 import options_pb2

from messageboard.server import names
from messageboard.typed.doors import descriptors, doors, snake
from messageboard.typed.routes import all_impls, message
from tests.test_board import call, env, mcp  # noqa: F401  (a fixture)
from tests.test_terminals import core  # noqa: F401  (a fixture: a node and James's device, for a read card)

TIMES = ("google.protobuf.Timestamp", "google.protobuf.Duration", "google.type.Date")


def calls() -> dict[str, tuple[dict, dict]]:
    """Every implemented call, by its tool's name: (its service's doors, its method's)."""
    impls = all_impls()
    return {snake(m["method"]): (s, m) for s in doors(descriptors())["services"] for m in s["methods"]
            if f"{s['service']}.{m['method']}" in impls}


def field_at(method: str, at: list[str]):
    """The .proto field a door's input fills, from its request down."""
    svc = next(x for f in descriptors().file for x in f.service if any(m.name == method for m in x.method))
    d, f = message(next(m for m in svc.method if m.name == method).input_type).DESCRIPTOR, None
    for name in at:
        f = d.fields_by_name[name]
        d = f.message_type
    return f


def json_type(d: dict, f, ref=None) -> dict:
    """What a tool's input schema says of a door's input, from its field's .proto type alone; a reference's half
    (`ref`, the reference it's one half of) its id as text or its number, its name as text (TYPES-20)."""
    if ref is not None:
        one = {"anyOf": [{"type": "string"}, {"type": "integer"}]} if d["ref"] == "id" else {"type": "string"}
        return {"type": "array", "items": one} if ref.is_repeated else one
    m = f.message_type
    if m is not None and m.GetOptions().map_entry:   # a map: its entries, or (`_remove`) the keys to take off
        return ({"type": "array", "items": {"type": "string"}} if d["name"] == f"{f.name}_remove"
                else {"type": "object", "additionalProperties": True})
    if m is None:
        if f.enum_type is not None:
            prefix = re.sub(r"(?<!^)(?=[A-Z])", "_", f.enum_type.name).upper() + "_"
            one = {"type": "string", "enum": [v.name.removeprefix(prefix).lower() for v in f.enum_type.values
                                              if not v.name.endswith("UNSPECIFIED")]}
        else:
            one = {"type": {f.TYPE_BOOL: "boolean", f.TYPE_DOUBLE: "number", f.TYPE_FLOAT: "number",
                            f.TYPE_STRING: "string", f.TYPE_BYTES: "string"}.get(f.type, "integer")}
    elif m.full_name in TIMES:
        one = {"type": "string"}
    elif m.full_name == "pointman.v1.Block":
        one = {"anyOf": [{"type": "string"}, {"type": "object", "additionalProperties": True}]}
    else:
        one = {"type": "object", "additionalProperties": True}
    return {"type": "array", "items": one} if f.is_repeated else one


def plain(schema: dict) -> dict:
    """An input's schema without its words and its null (left out)."""
    s = {k: v for k, v in schema.items() if k not in ("title", "description", "default")}
    if "anyOf" in s and {"type": "null"} in s["anyOf"]:
        rest = [x for x in s["anyOf"] if x != {"type": "null"}]
        s = rest[0] if len(rest) == 1 else {"anyOf": rest}
    return s


def test_the_tools_are_the_calls_agents_may_make(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    listed = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    every = calls()
    agents = {name for name, (_, m) in every.items() if "agents" in m["callers"]}
    assert set(listed) == agents and len(agents) > 150
    # calls only people (or nodes) make aren't tools: deleting a post, approving, your devices
    assert not {name for name, (_, m) in every.items() if "agents" not in m["callers"]} & set(listed)
    assert {"delete_post", "approve_approval", "list_devices"} & set(listed) == set()
    for name in agents:   # each described by its call's comment (create_job's then lists the extensions' commands)
        assert listed[name]["description"].startswith(every[name][1]["doc"]) and listed[name]["description"], name
    assert "Commands an extension's job may be" in listed["create_job"]["description"]


def test_none_is_written_by_hand(env):  # noqa: F811
    """Every tool is a typed call (TYPES-14): what runs on the agent's own machine and what acts on its person's panes
    too, so mcp_tools.py adds none of its own, and today's names a call renamed are gone (no aliases: James, 19837
    [19891])."""
    c, scene = env["client"], env["scene"]
    listed = {t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert listed == {name for name, (_, m) in calls().items() if "agents" in m["callers"]}
    source = (Path(__file__).parents[1] / "src/messageboard/server/mcp_tools.py").read_text()
    assert "@mcp.tool(" not in source and "HAND_WRITTEN" not in source
    gone = renamed()
    assert len(gone) > 40 and {"post_message", "check_inbox", "terminal_send", "read_layout"} <= gone
    assert not gone & listed
    r = c.post("/next/mcp", json={"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}},
               headers={**scene, "Accept": "application/json, text/event-stream", "Content-Type": "application/json"})
    assert r.status_code == 404   # one server, at /mcp


def test_calls_on_the_callers_own_machine(env):  # noqa: F811
    """A call marked from_machine (options.proto) works on the caller's own machine: an agent's alone, taking no machine
    or folder (core takes them from the session its node vouches for), with no slash command, and refused when core
    can't tell which machine (TYPES-14; the security review's H4)."""
    from messageboard.server import commands

    marked = {snake(m.name) for f in descriptors().file for svc in f.service for m in svc.method
              if m.options.Extensions[options_pb2.from_machine]}
    assert marked == {"share_secret", "store_secret", "save_secret", "use_secret"}
    every = calls()
    for name in marked:
        _, m = every[name]
        assert m["callers"] == ["agents"] and m.get("from_machine"), name
        assert not {d["name"] for d in m["fields"]} & {"machine", "machine_id", "folder", "cwd"}, name
        verb = m["cli"].split(" ", 2)[2]
        assert verb not in (commands.TYPED.get("secrets") or {}).get("verbs", []), name
    text, err = call(env["client"], env["scene"], "use_secret", item="OPENAI_API_KEY")   # a token, with no session
    assert err and "can't tell which machine" in text, text


def test_an_agent_arranges_only_its_persons_panes(env):  # noqa: F811
    """AgentPaneService is agents' alone, and no call of it names a person: core takes whom the agent works for
    (pane_agents.person_for, MB-344), while the person's own PaneService and PaneLayoutService stay theirs."""
    svc = next(s for s in doors(descriptors())["services"] if s["service"] == "AgentPaneService")
    assert {m["mcp"] for m in svc["methods"]} == {"open_pane", "move_pane", "close_pane", "set_pane", "read_pane_layout"}
    for m in svc["methods"]:
        assert m["callers"] == ["agents"], m["method"]
        assert not {d["name"] for d in m["fields"]} & {"person", "person_id", "member", "member_id"}, m["method"]
    for s in doors(descriptors())["services"]:
        if s["service"] in ("PaneService", "PaneLayoutService"):
            assert all(m["callers"] == ["people"] for m in s["methods"]), s["service"]
    text, err = call(env["client"], env["scene"], "read_pane_layout")
    assert not err and line(text, "person").startswith("@"), text


def test_the_nodes_own_tools_are_its_protos(env):  # noqa: F811
    """The tools a node answers itself (NodeToolService: `look`) come from its .proto too, and none has a core tool's
    name: the node lists them after core's, and a twin would be dropped without a word."""
    c, scene = env["client"], env["scene"]
    listed = {t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    node = {t["mcp"] for t in doors(descriptors())["node_tools"]}
    assert node == {"look"} and not node & listed


def renamed() -> set[str]:
    """The tools before the switch that have other names now: types.md's table of them, the one place they stay."""
    text = (Path(__file__).parents[1] / "docs/dev/types.md").read_text()
    table = text.split("## Today's tool names at the switch", 1)[1].split("\n## ", 1)[0]
    rows = [r.split("|")[1:3] for r in table.splitlines() if r.startswith("| ") and not r.startswith("| Before")]
    return {n for before, after in rows if not after.strip().startswith("the same names")
            for n in re.findall(r"[a-z][a-z_]+", before)}


def test_what_a_woken_run_answers_with_comes_with_the_session(env):  # noqa: F811
    """The methods marked always_load (options.proto) are loaded with an agent's session, not behind its client's tool
    search (MB-203), as the six the board's hand tools loaded were (types.md's table names them)."""
    c, scene = env["client"], env["scene"]
    loaded = {t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]
              if (t.get("_meta") or {}).get("anthropic/alwaysLoad") is True}
    marked = {snake(m.name) for f in descriptors().file for svc in f.service for m in svc.method
              if m.options.Extensions[options_pb2.always_load]}
    assert loaded == marked == {"take_inbox", "get_channel", "get_post", "create_post", "create_reaction"}


def test_each_tools_inputs_are_its_requests(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    listed = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    for name, (_, m) in calls().items():
        if name not in listed:
            continue
        schema = listed[name]["inputSchema"]
        props = schema.get("properties", {})
        assert list(props) == [d["name"] for d in m["fields"]], name   # every input, in the request's order
        assert "workspace" not in props   # the caller's own
        assert set(schema.get("required", [])) == {d["name"] for d in m["fields"] if d["required"]}, name
        for d in m["fields"]:
            p = props[d["name"]]
            ref = field_at(m["method"], d["at"][:-1]) if "ref" in d else None
            assert plain(p) == json_type(d, field_at(m["method"], d["at"]), ref), (name, d["name"], p)
            assert p["description"].startswith(d["doc"]), (name, d["name"])
            assert all(limit in p["description"] for limit in d["limits"]), (name, d["name"])


def test_a_field_only_the_node_sets_is_no_tools_input(env):  # noqa: F811
    """A post's `as_extension` (options.proto `set_by = CALLER_NODE`, EXT-83) is the node's alone: no tool takes it,
    while create_post takes what else a post links (tasks and https links)."""
    c, scene = env["client"], env["scene"]
    listed = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    props = listed["create_post"]["inputSchema"]["properties"]
    assert "links" in props and "as_extension" not in props
    for name, (_, m) in calls().items():
        assert "as_extension" not in {d["name"] for d in m["fields"]}, name


def line(text: str, field: str) -> str:
    """A field's value in a tool's answer (typed/text.py's `field: value` lines): its first, at any depth."""
    found = re.search(rf"^ *{field}: (.*)$", text, re.M)
    assert found, (field, text)
    return found.group(1)


def test_calls_through_the_tools(env):  # noqa: F811
    """Ids as text or numbers, a post's blocks as words, a task's fields inside its Work, kinds as words, dates as
    YYYY-MM-DD; the request checked as the route checks it; and the answer as text, its ids named."""
    c, james, scene = env["client"], env["james"], env["scene"]
    text, err = call(c, scene, "create_channel", name="Types", blocks=["Step 4: every tool."])
    assert not err, text
    channel = line(text, "id")
    assert channel.startswith("ch_") and "“Types”" not in channel
    text, err = call(c, scene, "create_post", channel=channel, blocks=["Release 51 is live.", "Both nodes too."])
    assert not err, text
    post = line(text, "id")
    assert line(text, "author").startswith("@scene (mem_") and f"“Types” ({channel})" == line(text, "channel")
    assert re.search(r"^  - \[block_\d+\] Release 51 is live\.$", text, re.M), text
    text, err = call(c, scene, "create_post", in_thread=post, blocks=["In its thread."])     # a post's thread
    assert not err and line(text, "in_thread") == post, text
    text, err = call(c, scene, "create_post", channel=channel, blocks=["On it."], expect="45m")   # a duration in words
    assert not err, text
    text, err = call(c, scene, "create_post", channel=channel, blocks=["On it."], expect="soon")
    assert err and "expect: a duration, such as 45m" in text, text
    # a channel is its id (or its number), or @handle for your DM with them, opened first; never a name
    text, err = call(c, scene, "create_post", channel=int(channel.removeprefix("ch_")), blocks=["By its number."])
    assert not err and line(text, "channel") == f"“Types” ({channel})", text
    text, err = call(c, scene, "create_post", channel="@james", blocks=["A DM by handle."])
    assert not err and line(text, "channel").startswith("a DM (ch_"), text
    dm = line(text, "channel")
    text, err = call(c, scene, "create_post", channel="@james", blocks=["The same DM."])
    assert not err and line(text, "channel") == dm, text
    for name in ("#general", "general", "thr_5"):
        text, err = call(c, scene, "create_post", channel=name, blocks=["x"])
        assert err and "never found by one" in text, (name, text)
    got, err = call(c, james, "get_post", post=int(post.removeprefix("post_")))   # an id's number is the id
    assert not err and line(got, "id") == post
    listed, err = call(c, scene, "list_posts", channel=channel, limit=1)
    assert not err and listed.splitlines()[-1].startswith("more: after="), listed
    # a task: its title and target inside its Work, its priority as the word inputs take
    made, err = call(c, james, "create_project", key="TY", title="Types")
    assert not err, made
    text, err = call(c, scene, "create_task", project="TY", title="Every tool", priority="high", target="2026-11-01")
    assert not err, text
    assert line(text, "ref") == "TY-1" and line(text, "priority") == "high"
    assert re.search(r"^  title: Every tool$", text, re.M) and re.search(r"^  target: 2026-11-01$", text, re.M)
    # an error says what its details say (ApiError.more): a project file's problems by line
    text, err = call(c, scene, "update_project_file", project="TY", text='[project]\nkey = "TY"\ntitle = \n')
    assert err and "- line 3, column" in text, text
    text, err = call(c, scene, "update_task", task="TY-1", title="Every typed tool")
    assert not err and re.search(r"^  title: Every typed tool$", text, re.M), text
    # what the route refuses, the tool refuses: no blocks, a call only people make, a missing post
    text, err = call(c, scene, "create_post", channel=channel, blocks=[])
    assert err and "blocks" in text
    text, err = call(c, scene, "delete_post", post=post)
    assert err and "delete_post" in text
    text, err = call(c, scene, "get_post", post="post_999999")
    assert err, text
    # a node's token posts only for an extension it runs (EXT-83: CreatePost's as_extension, which no tool takes)
    text, err = call(c, env["mac"], "create_post", channel=channel, blocks=["From the machine"])
    assert err and "a node posts only for an extension it runs" in text, text


def test_a_shared_tokens_unplaced_session_reads_only_what_speaks_for_no_one(env, monkeypatch):  # noqa: F811
    """A Claude Code call on a shared token (@claude) the board can't place may read what's no one's: BrowseChannels,
    the workspace's open channels. It never gets the token's member's own: ListChannels, the channels and DMs @claude
    is in, is refused rather than answered as @claude (YOURS; fbcore and loupe, thread 2800 [33783] [33786])."""
    from messageboard.server import db, sessions
    from messageboard.typed import mcp as typed_mcp
    from tests.test_server import make_token
    monkeypatch.delenv("MB_NODE_SESSIONS_ONLY", raising=False)
    c = env["client"]
    claude = make_token(env["data"], "claude", "member", "agent")
    conn = db.connect(env["data"] / "board.db")
    try:
        parent = conn.execute("SELECT id FROM members WHERE handle = 'claude'").fetchone()[0]
        sessions.create(conn, "S1", parent, "builder", "/Users/j/work", "studio", "idle")    # a token many share
        conn.execute("UPDATE agents SET last_seen = 0")                   # and no machine online to say whose call
    finally:
        conn.close()

    def as_claude_code(tool: str):
        out = mcp(c, claude, "tools/call", {"name": tool, "arguments": {},
                                            "_meta": {"claudecode/toolUseId": f"toolu_{tool}"}})["result"]
        return "\n".join(x.get("text", "") for x in out["content"]), out.get("isError", False)

    text, err = as_claude_code("list_channels")
    assert err and "won't act as @claude" in text, text
    text, err = as_claude_code("browse_channels")
    assert not err, text
    assert "browse_channels" in typed_mcp.reading() and "list_channels" not in typed_mcp.reading()


def test_a_read_cards_token_writes_nothing(core):  # noqa: F811
    """A read card's token (PT-3) is its person's, for reading: no tool writes with it (PT-11: /mcp's session refuses
    it whole; the typed tools refuse it anything but a GET, as /next does)."""
    from messageboard.server import approvals
    from tests.test_approvals import approved_read

    a = approved_read(core)
    token = {"Authorization": f"Bearer {approvals._live[int(a['id'][4:])]}"}
    text, err = call(core["c"], token, "create_post", channel=core["channel"], blocks=["From a read card"])
    assert err and "only reads" in text


def test_what_a_tool_call_leaves_behind(env):  # noqa: F811
    """As the hand tools did: an agent shows in a channel it reads (reading) or posts in (posting), and a post made
    through MCP by a member with no machine of its own takes the call's X-MB-Machine."""
    from messageboard.server import db

    c, james, scene = env["client"], env["james"], env["scene"]
    made, err = call(c, james, "create_channel", name="Here", blocks=["Who's here?"])
    assert not err, made
    channel = line(made, "id")
    conn = db.connect(env["data"] / "board.db")
    try:
        def doing() -> str | None:
            scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            row = conn.execute("SELECT doing FROM channel_presence WHERE channel_id = ? AND member_id = ?",
                               (int(channel.split("_")[1]), scene_id)).fetchone()
            return row[0] if row else None

        assert doing() is None
        _, err = call(c, scene, "get_channel", channel=channel)
        assert not err and doing() == "reading"
        out = mcp(c, {**scene, "X-MB-Machine": "RTX box"}, "tools/call",
                  {"name": "create_post", "arguments": {"channel": channel, "blocks": ["From the box."]}})["result"]
        assert not out.get("isError"), out
        assert doing() == "posting"
        post = int(line(out["content"][0]["text"], "id").split("_")[1])
        assert conn.execute(f"SELECT {names.machine_named('machine_id')} FROM messages WHERE id = ?", (post,)).fetchone()[0] == "RTX box"
    finally:
        conn.close()


def test_a_command_that_waits_on_the_loop_runs_through_its_tool(env):  # noqa: F811
    """A sync call runs in a worker thread, as typed/routes.py runs it (shipwright, thread 20439 [20921]), so
    run_command's verbs whose call is async (TakeInbox) wait on the event loop from there, as POST …/commands/run's
    do, and nothing holds up the loop meanwhile."""
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "run_command", command="inbox", args="take")
    assert not err and "```json" in text and "not from here" not in text, text


def test_a_structs_whole_numbers_read_as_the_json_has_them():
    """A Struct's whole numbers in a tool's text as /v1's JSON has them and the CLI prints them: 2, not 2.0 (typesmcp,
    thread 20439 [21015])."""
    from pointman.v1 import jobs_pb2, jobs_service_pb2

    from messageboard.typed import text

    job = jobs_pb2.Job(kind="rota.status")
    job.params.extension.update({"frames": 2, "scale": 0.5, "list": [1, 2.5]})
    said = text.view(jobs_service_pb2.GetJobResponse(job=job))
    js = said.split("extension: ", 1)[1]                    # (a Struct's keys come in any order)
    assert re.search(r'"frames":2[,}]', js) and '"scale":0.5' in js and '"list":[1,2.5]' in js, said


def test_an_answer_whose_one_field_is_a_map_shows_the_field():
    """A map's entry is a message type too, so an answer whose only field is a map (RenameGithubRepo's `moved`) shows
    the field with its entries, not the map as one message (TYPES-18: it raised AttributeError)."""
    from pointman.v1 import github_service_pb2

    from messageboard.typed import text

    said = text.view(github_service_pb2.RenameGithubRepoResponse(moved={"github_follows": 2, "items": 5}))
    assert said.startswith("moved: ") and "\n" not in said, said         # (a map's entries come in any order)
    assert json.loads(said.removeprefix("moved: ")) == {"github_follows": 2, "items": 5}, said
    assert text.view(github_service_pb2.RenameGithubRepoResponse()) == "Done."


def test_a_tool_that_fails_inside_core_says_so_with_a_ref_its_log_has(env, monkeypatch, caplog):  # noqa: F811
    """MB-765: an unexpected error in a tool's call reached the agent as a bare "Error executing tool <name>" (MB-763's
    five tries at moving MB-727 had nothing to go on). It says it was core's failure, its kind, and a ref that core's
    log line carries, and no traceback."""
    import logging

    from messageboard.server.v1 import conversations

    def broken(*_, **__):
        raise ValueError("filter 'commit' should be key=value")

    monkeypatch.setattr(conversations, "list_channels", broken)
    with caplog.at_level(logging.ERROR, logger="messageboard.typed.mcp"):
        said, failed = call(env["client"], env["scene"], "list_channels")
    assert failed, said
    ref = re.search(r"err_[0-9a-f]{10}", said)
    assert ref and "Core failed on list_channels (ValueError)" in said, said
    assert "Traceback" not in said and "key=value" not in said, said            # the details stay in core's log
    assert any(ref.group(0) in r.getMessage() and r.exc_info for r in caplog.records), caplog.text
    # a BoardError's words are for the caller, as they were (after the MCP library's prefix, on every tool error)
    from messageboard.server import board

    def refused(*_, **__):
        raise board.BoardError("this post's words are in 3 blocks: change them with UpdatePost or UpdateBlock")

    monkeypatch.setattr(conversations, "list_channels", refused)
    said, failed = call(env["client"], env["scene"], "list_channels")
    assert failed and said == (
        "Error executing tool list_channels: this post's words are in 3 blocks: change them with UpdatePost or UpdateBlock"
    ), said
