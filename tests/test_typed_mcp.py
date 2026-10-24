"""Every typed call agents may make, as an MCP tool at /next/mcp (TYPES-7, docs/dev/types.md): the tools served and each
one's inputs come from the .proto (its doors, over descriptors.pb), calls only people may make are left out, and /mcp
keeps today's hand-written tools until the switch. A tool's answer is its response as text (typed/text.py)."""

import re

from messageboard.typed.doors import descriptors, doors, snake
from messageboard.typed.routes import all_impls, message
from tests.test_board import env, mcp  # noqa: F401  (a fixture)
from tests.test_terminals import core  # noqa: F401  (a fixture: a node and James's device, for a read card)

TIMES = ("google.protobuf.Timestamp", "google.protobuf.Duration", "google.type.Date")


def next_mcp(client, headers, method, params=None):
    r = client.post("/next/mcp", json={"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}},
                    headers={**headers, "Accept": "application/json, text/event-stream",
                             "Content-Type": "application/json", "MCP-Protocol-Version": "2025-06-18"})
    assert r.status_code == 200, r.text
    return r.json()


def call(client, headers, tool, **args) -> tuple[str, bool]:
    result = next_mcp(client, headers, "tools/call", {"name": tool, "arguments": args})["result"]
    return "\n".join(c.get("text", "") for c in result["content"]), result.get("isError", False)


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


def json_type(d: dict, f) -> dict:
    """What a tool's input schema says of a door's input, from its field's .proto type alone."""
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
    elif [x.name for x in m.fields] == ["value"] or (m.name.endswith("Ref") and m.oneofs):
        one = {"anyOf": [{"type": "string"}, {"type": "integer"}]}   # an id or ref: its text, or its number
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
    listed = {t["name"]: t for t in next_mcp(c, scene, "tools/list")["result"]["tools"]}
    every = calls()
    agents = {name for name, (_, m) in every.items() if "agents" in m["callers"]}
    assert set(listed) == agents and len(agents) > 150
    # calls only people (or nodes) make aren't tools: deleting a post, approving, your devices
    assert not {name for name, (_, m) in every.items() if "agents" not in m["callers"]} & set(listed)
    assert {"delete_post", "approve_approval", "list_devices"} & set(listed) == set()
    for name, t in listed.items():   # each described by its call's comment
        assert t["description"] == every[name][1]["doc"] and t["description"], name
    # /mcp keeps today's tools, and none of these, until the switch (TYPES-12)
    today = {t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert "post_message" in today and not {"create_post", "list_posts", "get_post", "create_block"} & today


def test_each_tools_inputs_are_its_requests(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    listed = {t["name"]: t for t in next_mcp(c, scene, "tools/list")["result"]["tools"]}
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
            assert plain(p) == json_type(d, field_at(m["method"], d["at"])), (name, d["name"], p)
            assert p["description"].startswith(d["doc"]), (name, d["name"])
            assert all(limit in p["description"] for limit in d["limits"]), (name, d["name"])


def line(text: str, field: str) -> str:
    """A field's value in a tool's answer (typed/text.py's `field: value` lines): its first, at any depth."""
    found = re.search(rf"^ *{field}: (.*)$", text, re.M)
    assert found, (field, text)
    return found.group(1)


def test_calls_through_the_tools(env):  # noqa: F811
    """Ids as text or numbers, a post's blocks as words, a task's fields inside its Work, kinds as words, dates as
    YYYY-MM-DD; the request checked as the route checks it; and the answer as text, its ids named."""
    c, james, scene = env["client"], env["james"], env["scene"]
    chans = {ch.get("name"): ch for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()["channels"]}
    text, err = call(c, scene, "create_thread", channel=chans["general"]["id"]["value"], title="Types",
                     blocks=["Step 4: every tool."])
    assert not err, text
    thread = line(text, "id")
    assert thread.startswith("thr_") and "“Types”" not in line(text, "id")
    text, err = call(c, scene, "create_post", thread=thread, blocks=["Release 51 is live.", "Both nodes too."])
    assert not err, text
    post = line(text, "id")
    assert line(text, "author").startswith("@scene (mem_") and f"“Types” ({thread})" == line(text, "thread")
    assert re.search(r"^  - \[block_\d+\] Release 51 is live\.$", text, re.M), text
    text, err = call(c, scene, "create_post", thread=thread, blocks=["On it."], expect="45m")   # a duration in words
    assert not err, text
    got, err = call(c, james, "get_post", post=int(post.removeprefix("post_")))   # an id's number is the id
    assert not err and line(got, "id") == post
    listed, err = call(c, scene, "list_posts", thread=thread, limit=1)
    assert not err and listed.splitlines()[-1].startswith("more: after="), listed
    # a task: its title and target inside its Work, its priority as the word inputs take
    made, err = call(c, james, "create_project", key="TY", title="Types")
    assert not err, made
    text, err = call(c, scene, "create_task", project="TY", title="Every tool", priority="high", target="2026-11-01")
    assert not err, text
    assert line(text, "ref") == "TY-1" and line(text, "priority") == "high"
    assert re.search(r"^  title: Every tool$", text, re.M) and re.search(r"^  target: 2026-11-01$", text, re.M)
    text, err = call(c, scene, "update_task", task="TY-1", title="Every typed tool")
    assert not err and re.search(r"^  title: Every typed tool$", text, re.M), text
    # what the route refuses, the tool refuses: no blocks, a call only people make, a missing post
    text, err = call(c, scene, "create_post", thread=thread, blocks=[])
    assert err and "blocks" in text
    text, err = call(c, scene, "delete_post", post=post)
    assert err and "delete_post" in text
    text, err = call(c, scene, "get_post", post="post_999999")
    assert err, text
    # a node's token doesn't post (node_binding.is_node), as through /next
    text, err = call(c, env["mac"], "create_post", thread=thread, blocks=["From the machine"])
    assert err and "people and agents" in text


def test_a_read_cards_token_writes_nothing(core):  # noqa: F811
    """A read card's token (PT-3) is its person's, for reading: no tool writes with it (PT-11: /mcp's session refuses
    it whole; the typed tools refuse it anything but a GET, as /next does)."""
    from messageboard.server import approvals
    from tests.test_approvals import approved_read

    a = approved_read(core)
    token = {"Authorization": f"Bearer {approvals._live[int(a['id']['value'][4:])]}"}
    text, err = call(core["c"], token, "create_post", thread=str(core["thread"]), blocks=["From a read card"])
    assert err and "only reads" in text
