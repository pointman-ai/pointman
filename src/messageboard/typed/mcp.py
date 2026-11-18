"""MCP tools from the .proto files (TYPES-4, TYPES-7; docs/dev/types.md): every call core implements that agents may
make (its `callers`) becomes a tool named and described by its doors (doors.py), one input for each of the door's
inputs, put where its `at` says in the request. A reference is two inputs that say which half they are (TYPES-20,
doors.py): `task`, its name as people write it (MB-12, a leading @ or # off), and `task_id`, its id as its text
(task_412) or its number; a kind with no name is its id alone (`thread`). A channel's name is found in the caller's
workspace, and `@james` is your DM with them. A kind is the word people type (in_review), a date YYYY-MM-DD, a post's
blocks words (each a text block) or blocks in protobuf's JSON, and any other message its JSON. The request is
checked as the route checks it (protovalidate, the method's callers), and the implementation is the route's.

Tools see the caller's own workspace; the request's `workspace` is filled from it. They're /mcp's tools from the
switch (TYPES-12), beside the few written by hand in server/mcp_tools.py: those that run on the agent's own machine or
act on its person's panes. A method marked `always_load` comes with an agent's session, not behind its client's tool
search (the Anthropic `alwaysLoad` meta)."""

from __future__ import annotations

import inspect
import json
import logging
import re
import uuid
from types import SimpleNamespace
from typing import Annotated, Any, Callable, Literal

import anyio
import protovalidate
from google.protobuf import json_format
from mcp.server.mcpserver import Context
from mcp.server.mcpserver.exceptions import ToolError
from pydantic import Field, ValidationError
from starlette.exceptions import HTTPException
from starlette.requests import Request

from pointman.v1 import options_pb2

from ..server import audit, board, names, sessions
from ..server.v1 import common as v1_common, conversations as v1_conv
from ..server.v1.models import NewDM
from . import refs, text
from .doors import descriptors, doors
from .routes import Call, from_text, kind_of, message, violations

log = logging.getLogger(__name__)

PLAIN = ("text", "integer", "number", "true or false")   # door types a JSON schema type says by itself
DURATION = re.compile(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+(?:\.\d+)?)s?)?$")   # 1h30m, 45m, 90s, 90
WORDS = {"duration": "a duration: 90s, 45m or 1h30m", "time": "a time, RFC 3339: 2026-10-24T09:00:00Z",
         "channel name": "channel name, or @handle for your DM with them"}
CHANNEL = "pointman.v1.ChannelRef"   # its name found in the caller's workspace (channel_named), or @handle: a DM
CALLERS = {"people": 1, "agents": 2, "nodes": 3}


ALWAYS_LOAD = {"anthropic/alwaysLoad": True}


def register(server, ctx, impls: dict[str, Callable], session) -> list[str]:
    """Add a tool for each call in `impls` that agents may make to `server`; `session(context)` gives (conn, principal,
    url) as the board's own tools have it (mcp_tools.session), `ctx` is core's. Returns the tools' names."""
    services = {svc.name: svc for f in descriptors().file if f.package == "pointman.v1" for svc in f.service}
    names = []
    for s in doors(descriptors())["services"]:
        for door in s["methods"]:
            name = f"{s['service']}.{door['method']}"
            if name not in impls or not door["mcp"]:
                continue
            desc = next(x for x in services[s["service"]].method if x.name == door["method"])
            server.add_tool(tool(door, message(desc.input_type), impls[name], session, ctx, name), name=door["mcp"],
                            description=door["doc"],
                            meta=ALWAYS_LOAD if desc.options.Extensions[options_pb2.always_load] else None)
            names.append(door["mcp"])
    return names


# reads about the caller itself: answered for a shared token's member (@claude), they'd be someone else's
YOURS = {"MeService.GetMe", "MeService.GetMyProgress", "InboxService.ListInbox", "InboxService.ListUnreadMentions",
         "NeedsYouService.ListNeedsYou", "NeedsYouService.ListAsked", "FollowService.ListFollows",
         "GithubFollowService.ListGithubFollows", "MemoryService.ListMemories"}


def reading() -> set[str]:
    """The tools that only read (their route is a GET) and aren't about the caller (YOURS): they speak for no one,
    so a session on a shared token needn't wait to be named before them (mcp_tools.identify)."""
    return {m["mcp"] for s in doors(descriptors())["services"] for m in s["methods"]
            if m["mcp"] and m["http"] == "GET" and f"{s['service']}.{m['method']}" not in YOURS}


def leaf(req_cls, at: list[str]):
    """The field a door's input fills: `at`'s names from the request down."""
    d, f = req_cls.DESCRIPTOR, None
    for name in at:
        f = d.fields_by_name[name]
        d = f.message_type
    return f


def ref_field(req_cls, d: dict):
    """The reference a door's input is one half of (doors.ref_docs: `at` ends in its `id` or `name`), else None."""
    return leaf(req_cls, d["at"][:-1]) if "ref" in d else None


def half(m, which: str, given) -> str:
    """A reference's half as given: a name without a leading @ or #; an id's number with its kind's prefix (412 in
    `task_id`: task_412)."""
    text = str(given).strip()
    if which == "name":
        return text[1:] if text[:1] in ("@", "#") else text
    prefix = m.GetOptions().Extensions[options_pb2.id_prefix]
    return f"{prefix}_{text}" if text.isdigit() and prefix else text


def words(enum) -> list[str]:
    """An enum's values as people type them (doors.words): normal, not PRIORITY_NORMAL."""
    prefix = re.sub(r"(?<!^)(?=[A-Z])", "_", enum.name).upper() + "_"
    return [v.name.removeprefix(prefix).lower() for v in enum.values if not v.name.endswith("UNSPECIFIED")]


def is_map(f) -> bool:
    return f.message_type is not None and f.message_type.GetOptions().map_entry


def removes(d: dict, f) -> bool:
    """A map's `<map>_remove` input (doors.removal): keys to take off, each sent as null."""
    return is_map(f) and d["name"] == f"{f.name}_remove"


def annotation(d: dict, f, ref=None):
    """A door input's type as a tool input, from its field (a reference's half: its id as text or its number, its
    name as text; a list's as a list)."""
    if ref is not None:
        one = str | int if d["ref"] == "id" else str
        return list[one] if ref.is_repeated else one
    if removes(d, f):
        return list[str]
    if is_map(f):
        return dict[str, Any]
    one = one_annotation(f)
    return list[one] if f.is_repeated else one


def one_annotation(f):
    m = f.message_type
    if m is None:
        if f.enum_type is not None:
            return Literal[tuple(words(f.enum_type))]
        return {f.CPPTYPE_BOOL: bool, f.CPPTYPE_DOUBLE: float, f.CPPTYPE_FLOAT: float}.get(
            f.cpp_type, int if f.cpp_type in (f.CPPTYPE_INT32, f.CPPTYPE_INT64, f.CPPTYPE_UINT32, f.CPPTYPE_UINT64)
            else str)
    if m.full_name in ("google.protobuf.Timestamp", "google.protobuf.Duration", "google.type.Date"):
        return str
    if m.full_name == "pointman.v1.Block":
        return str | dict[str, Any]   # words, or a block's JSON
    if m.full_name == "google.protobuf.Value":
        return Any
    if m.full_name == "google.protobuf.ListValue":
        return list[Any]
    return dict[str, Any]


def described(d: dict) -> str:
    """An input's description: its comment, then what its door type and limits say that its JSON type doesn't."""
    more = ([] if d["type"].removeprefix("list of ") in PLAIN or d["type"].startswith(("one of", "list of one of"))
            else [WORDS.get(d["type"], d["type"])]) + d["limits"]
    return (d["doc"] + (f" ({'; '.join(more)})" if more else "")).strip()


def value(f, given):
    """One input as the request's JSON, for its field."""
    if is_map(f):
        return given
    if f.is_repeated:
        return [value_one(f, g) for g in (given if isinstance(given, list) else [given])]
    return value_one(f, given)


def value_one(f, given):
    m = f.message_type
    if isinstance(given, (dict, list)) or (m is None and not isinstance(given, str)):
        return given
    text = str(given)
    if m is not None:
        if m.full_name == "pointman.v1.Block":
            return {"text": {"markdown": text}}
        if m.full_name == "google.protobuf.Duration":
            return duration(f.name, text)
        if m.full_name == "google.protobuf.Timestamp":
            return text
        if not (m.name.endswith("Ref") or m.full_name == "google.type.Date"):   # (ObjectRef: by its id's prefix)
            try:
                return json.loads(text)   # a message given as its JSON, in words
            except ValueError:
                raise ToolError(f"{f.name}: a {m.name}, as JSON") from None
    return from_text(f, text)


def duration(name: str, text: str) -> str:
    """A duration as people write it (45m, 1h30m, 90s, or a number of seconds), as its JSON: 2700s."""
    found = DURATION.match(text.strip())
    if not found or not any(found.groups()):
        raise ToolError(f"{name}: a duration, such as 45m, 1h30m, 90s or 90 (seconds), not {text!r}")
    h, m, s = (float(g) if g else 0 for g in found.groups())
    seconds = h * 3600 + m * 60 + s
    return f"{int(seconds) if seconds.is_integer() else seconds}s"


# What an agent is doing in a thread, as its tools say it (board.in_thread: the apps show who's reading or posting
# where, for a while after), and the posts whose machine an MCP call's X-MB-Machine gives when its member has none
READING = {"ThreadService.GetThread", "PostService.GetPost", "PostService.ListPosts"}
POSTING = {"PostService.CreatePost", "PostService.UpdatePost", "ThreadService.CreateThread", "BlockService.CreateBlock",
           "BlockService.UpdateBlock", "BlockService.DeleteBlock", "BlockService.MoveBlock",
           "DecisionService.AnswerDecision"}
REACTING = {"ReactionService.CreateReaction", "ReactionService.DeleteReaction"}
MADE = {"PostService.CreatePost", "ThreadService.CreateThread"}


def after(conn, p, context: Context, name: str, req, out) -> None:
    """What an MCP call did beside its answer: the thread it was in (presence), and a new post's machine."""
    doing = "reading" if name in READING else "posting" if name in POSTING else "reacting" if name in REACTING else None
    mid = touched(req, out)
    if doing and mid:
        board.in_thread(conn, p.member_id, mid, doing)
    if name in MADE and mid and not board.member(conn, p.member_id)["machine"]:
        if machine := sessions.clean_machine((context.headers or {}).get("x-mb-machine")):
            conn.execute("UPDATE messages SET machine_id = ? WHERE id = ? AND machine_id IS NULL",
                         (names.machine_number(conn, machine, make=True), mid))


def touched(req, out) -> int | None:
    """The post or thread a call answered with or was about: core's number of it."""
    for msg, fields in ((out, ("post", "reply", "thread")), (req, ("post", "thread", "decision"))):
        for f in fields:
            fd = msg.DESCRIPTOR.fields_by_name.get(f)
            if fd is not None and fd.message_type is not None and msg.HasField(f):   # (a message: a post, its id)
                number = getattr(msg, f).id.rsplit("_", 1)[-1]   # (a Ref's id, or a post's or thread's own)
                if number.isdigit():
                    return int(number)
    return None


def said(e: v1_common.ApiError) -> str:
    """An error as an agent can act on it: its message, then what its `more` says (a file's problems by line, a
    project's conflicts by field, the revision to read again), as the hand tools said them."""
    more = getattr(e, "more", None) or {}
    lines = [e.message]
    for x in more.get("problems") or ():
        where = f"line {x['line']}, column {x.get('column', '?')}" if "line" in x else x.get("at") or "the file"
        code = f" ({x['code']})" if x.get("code") else ""       # a workflow's: its code and how to fix it
        lines.append(f"- {where}: {x.get('message', '')}{code}" + (f" Fix: {x['fix']}" if x.get("fix") else ""))
    for x in more.get("conflicts") or ():
        lines.append(f"- {x.get('ref')} {x.get('field')}: you wrote {x.get('file')!r}, the board now has "
                     f"{x.get('current')!r} (was {x.get('base')!r})")
    if more.get("revision") is not None:
        lines.append(f"Read it again (revision {more['revision']}) and redo your change.")
    return "\n".join(lines)


def http_request(context: Context, core) -> Request:
    """The MCP call's own HTTP request, as the routes' implementations read it (its headers, its client, core's
    context at app.state.ctx)."""
    r = getattr(context.request_context, "request", None)
    scope = dict(r.scope) if isinstance(r, Request) else {
        "type": "http", "method": "POST", "path": "/mcp", "headers": [], "query_string": b"", "client": None,
        "server": ("localhost", 80), "scheme": "http"}
    scope["app"] = SimpleNamespace(state=SimpleNamespace(ctx=core))
    return Request(scope)


def tool(door: dict, req_cls, impl: Callable, session, core, name: str = ""):
    inputs = [(d, leaf(req_cls, d["at"]), ref_field(req_cls, d)) for d in door["fields"]]
    has_workspace = "workspace" in req_cls.DESCRIPTOR.fields_by_name
    allowed = {CALLERS[c] for c in door["callers"] if c in CALLERS}

    def request(given: dict):
        body: dict = {}
        for d, f, ref in inputs:
            if given.get(d["name"]) is None:
                continue
            at = body
            for i in range(1, len(d["at"]) - (ref is not None)):   # into the messages above it (a task's `work`)
                at = at.setdefault(leaf(req_cls, d["at"][:i]).json_name, {})
            if ref is not None:   # a reference's half: its name or its id (a list's each one of the list)
                got = given[d["name"]]
                halves = [{d["ref"]: half(ref.message_type, d["ref"], g)}
                          for g in (got if isinstance(got, list) else [got])]
                if ref.is_repeated:
                    at.setdefault(ref.json_name, []).extend(halves)
                else:
                    at.setdefault(ref.json_name, {}).update(halves[0])
                continue
            got = {k: None for k in given[d["name"]]} if removes(d, f) else value(f, given[d["name"]])
            if isinstance(at.get(f.json_name), dict) and isinstance(got, dict):   # a map's entries and its removals
                at[f.json_name].update(got)
            else:
                at[f.json_name] = got
        try:
            return json_format.ParseDict(body, req_cls())
        except json_format.ParseError as e:
            raise ToolError(str(e)) from None

    def channel_named(conn, w, p, ref: str) -> str:
        """#scene (or a name it had before a rename), or @james for your DM with them (opened if it isn't yet), in
        the caller's workspace: its id."""
        if ref.startswith("@"):
            return v1_conv.open_dm(NewDM(with_=[ref]), w=w, p=p, c=conn, x=core).id
        name = ref.lstrip("#").strip().lower()
        row = conn.execute("SELECT id FROM channels WHERE name = ? AND workspace_id = ? AND deleted_at IS NULL",
                           (name, w.id)).fetchone() or \
            conn.execute("""SELECT c.id FROM channel_names o JOIN channels c ON c.id = o.channel_id
                            WHERE o.name = ? AND c.workspace_id = ? AND c.deleted_at IS NULL""", (name, w.id)).fetchone()
        if row is None:
            raise ToolError(f"no channel {ref} (list_channels shows them; create_channel makes one)")
        return v1_common.encode("channel", row["id"])

    async def call(context: Context, **given):
        request(given)   # (what doesn't parse is said before anything else)
        async with session(context) as (conn, p, _):
            if kind_of(p) not in allowed:
                raise ToolError(f"{door['mcp']} is for {' and '.join(door['callers'])}")
            if p.token_kind == "read" and door["http"] != "GET":   # a read card's token reads, as /next's caller says
                raise ToolError("a read-only approval only reads")
            try:
                # (a call outside one, `me/…`, has none)
                ws = v1_common.encode("workspace", audit.workspace_of(conn, p.member_id)) if has_workspace else None
                w = v1_common.workspace(ws, p=p, c=conn) if has_workspace else None
                for d, f, ref in inputs:   # a channel by its name: #scene, or @james for your DM with them
                    if ref is not None and d["ref"] == "name" and not ref.is_repeated and \
                            ref.message_type.full_name == CHANNEL and isinstance(given.get(d["name"]), str):
                        ident = next(i["name"] for i, _, r in inputs
                                     if r is not None and r.full_name == ref.full_name and i["ref"] == "id")
                        found = channel_named(conn, w, p, given.pop(d["name"]))
                        if given.get(ident) is not None and half(ref.message_type, "id", given[ident]) != found:
                            raise ToolError(f"{d['name']}: it's {found}, not {given[ident]}")
                        given[ident] = found
            except v1_common.ApiError as e:
                raise ToolError(said(e)) from None
            except board.BoardError as e:
                raise ToolError(str(e)) from None
            req = request(given)
            if has_workspace:
                req.workspace.id = ws
            try:
                protovalidate.validate(req)
            except protovalidate.ValidationError as e:
                raise ToolError("; ".join(f"{v['field']}: {v['message']}" for v in violations(e))) from None
            try:
                x = Call(http_request(context, core), conn, w, p)
                if inspect.iscoroutinefunction(impl):   # an async implementation (a long poll), on the event loop
                    out = await refs.called(impl, req, x)
                else:
                    # a sync one in a worker thread, as typed/routes.py runs it: its reads never hold up the loop, and
                    # one that waits on the loop can (RunCommand's /config update: shipwright, thread 20439 [20921])
                    out = await anyio.to_thread.run_sync(refs.called, impl, req, x)
                    if inspect.isawaitable(out):
                        out = await out
                after(conn, p, context, name, req, out)
            except v1_common.ApiError as e:
                raise ToolError(said(e)) from None
            except names.NotFound as e:            # a name a store was given that nothing has: "no machine called X"
                raise ToolError(str(e)) from None
            except HTTPException as e:
                raise ToolError(str(e.detail)) from None
            except ValidationError as e:
                raise ToolError(str(e)) from None
            except board.BoardError as e:          # words for the caller ("this post's words are in 3 blocks: …")
                raise ToolError(str(e)) from None
            except Exception as e:  # noqa: BLE001 - anything else is core's own failure: said in words, with a ref
                # MB-765: MCP answered only "Error executing tool <name>", and the caller had nothing to go on (MB-763)
                ref = f"err_{uuid.uuid4().hex[:10]}"
                log.exception("%s failed (%s)", door["mcp"], ref)
                raise ToolError(f"Core failed on {door['mcp']} ({type(e).__name__}): its log has the details under "
                                f"{ref}. Retrying won't help until it's fixed: give the ref to whoever runs this Pointman.") from None
            return text.view(out)

    params = [inspect.Parameter("context", inspect.Parameter.POSITIONAL_OR_KEYWORD, annotation=Context)]
    for d, f, ref in inputs:
        t = annotation(d, f, ref)
        params.append(inspect.Parameter(
            d["name"], inspect.Parameter.KEYWORD_ONLY,
            annotation=Annotated[t if d["required"] else t | None, Field(description=described(d))],
            default=inspect.Parameter.empty if d["required"] else None))
    call.__signature__ = inspect.Signature(params)
    call.__annotations__ = {p.name: p.annotation for p in params}
    call.__name__ = door["mcp"]
    return call
