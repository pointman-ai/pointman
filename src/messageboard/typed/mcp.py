"""MCP tools from the .proto files (TYPES-4, TYPES-7; docs/dev/types.md): every call core implements that agents may
make (its `callers`) becomes a tool named and described by its doors (doors.py), one input for each of the door's
inputs, put where its `at` says in the request. A reference is two inputs that say which half they are (TYPES-20,
doors.py): `task`, its name as people write it (MB-12, a leading @ or # off), and `task_id`, its id as its text
(task_412) or its number; a kind with no name is its id alone (`channel`). A channel is its id alone, since names
repeat, or `@james` for your DM with them, which OpenDm opens first (docs/dev/flatter-board.md, "Agents' tools and wake
headings"). A kind is the word people type (in_review), a date YYYY-MM-DD, a post's
blocks words (each a text block) or blocks in protobuf's JSON, and any other message its JSON. The request is
checked as the route checks it (protovalidate, the method's callers), and the implementation is the route's.

Tools see the caller's own workspace; the request's `workspace` is filled from it. They're /mcp's tools from the
switch (TYPES-12), beside the few written by hand in server/mcp_tools.py: those that run on the agent's own machine or
act on its person's panes. A method marked `always_load` comes with an agent's session, not behind its harness's tool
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

from ..server import audit, board, drafts, names, sessions
from ..server.v1 import common as v1_common
from . import refs, rust, text
from .doors import descriptors, doors
from .routes import Call, from_text, kind_of, message, violations

log = logging.getLogger(__name__)

PLAIN = ("text", "integer", "number", "true or false")   # door types a JSON schema type says by itself
DURATION = re.compile(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+(?:\.\d+)?)s?)?$")   # 1h30m, 45m, 90s, 90
WORDS = {"duration": "a duration: 90s, 45m or 1h30m", "time": "a time, RFC 3339: 2026-10-24T09:00:00Z",
         "channel id": "ch_N, or @handle for your DM with them"}
CHANNEL = "pointman.v1.ChannelRef"   # by its id (ch_N), or @handle: your DM with them, opened first (OpenDm)
CHANNEL_ID = re.compile(r"(?:ch_)?[1-9]\d{0,17}")
CALLERS = {"people": 1, "agents": 2, "nodes": 3}


ALWAYS_LOAD = {"anthropic/alwaysLoad": True}


def register(server, ctx, impls: dict[str, Callable], session) -> list[str]:
    """Add a tool for each call in `impls` that agents may make to `server`; `session(context)` gives (conn, principal,
    url) as the board's own tools have it (mcp_tools.session), `ctx` is core's. Returns the tools' names."""
    services = {svc.name: svc for f in descriptors().file if f.package == "pointman.v1" for svc in f.service}
    # a channel input's @handle is your DM with them: OpenDm's, as any caller opens one
    dm = next(((message(x.input_type), impls["DmService.OpenDm"]) for x in services["DmService"].method
               if x.name == "OpenDm"), None) if "DmService.OpenDm" in impls else None
    names = []
    for s in doors(descriptors())["services"]:
        for door in s["methods"]:
            name = f"{s['service']}.{door['method']}"
            if name not in impls or not door["mcp"]:
                continue
            desc = next(x for x in services[s["service"]].method if x.name == door["method"])
            server.add_tool(tool(door, message(desc.input_type), impls[name], session, ctx, name, dm,
                                 message(desc.output_type)), name=door["mcp"],
                            description=door["doc"],
                            meta=ALWAYS_LOAD if desc.options.Extensions[options_pb2.always_load] else None)
            names.append(door["mcp"])
    return names


# reads about the caller itself: answered for a shared token's member (@claude), they'd be someone else's (ListChannels:
# the channels and DMs you're in; BrowseChannels shows only the workspace's open channels, anyone there may read them)
YOURS = {"MeService.GetMe", "MeService.GetMyProgress", "InboxService.ListInbox", "InboxService.ListUnreadMentions",
         "NeedsYouService.ListNeedsYou", "NeedsYouService.ListAsked", "FollowService.ListFollows",
         "GithubFollowService.ListGithubFollows", "MemoryService.ListMemories", "ChannelService.ListChannels"}


def reading() -> set[str]:
    """The tools that only read (their route is a GET, or they browse: BrowseChannels' POST …:browse) and aren't about
    the caller (YOURS): they speak for no one, so a session on a shared token needn't wait to be named before them
    (mcp_tools.identify)."""
    return {m["mcp"] for s in doors(descriptors())["services"] for m in s["methods"]
            if m["mcp"] and (m["http"] == "GET" or m["method"].startswith("Browse"))
            and f"{s['service']}.{m['method']}" not in YOURS}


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


# What an agent is doing in a channel, as its tools say it (board.in_channel: the apps show who's reading or posting
# where, for a while after), and the posts whose machine an MCP call's X-MB-Machine gives when its member has none
READING = {"ChannelService.GetChannel", "ThreadService.GetThread", "PostService.GetPost", "PostService.ListPosts"}
POSTING = {"PostService.CreatePost", "PostService.UpdatePost", "ChannelService.CreateChannel",
           "BlockService.CreateBlock", "BlockService.UpdateBlock", "BlockService.DeleteBlock", "BlockService.MoveBlock",
           "DecisionService.AnswerDecision"}
REACTING = {"ReactionService.CreateReaction", "ReactionService.DeleteReaction"}
MADE = {"PostService.CreatePost", "ChannelService.CreateChannel"}


def after(conn, p, context: Context, name: str, req, out) -> None:
    """What an MCP call did beside its answer: the channel it was in (presence), and a new post's machine."""
    doing = "reading" if name in READING else "posting" if name in POSTING else "reacting" if name in REACTING else None
    channel, post = touched(req, out)
    if channel is None and post is not None:
        row = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (post,)).fetchone()
        channel = row["channel_id"] if row else None
    if doing and channel:
        board.in_channel(conn, p.member_id, channel, doing)
    if name in MADE and channel and not board.member(conn, p.member_id)["machine"]:
        if machine := sessions.clean_machine((context.headers or {}).get("x-mb-machine")):
            number = names.machine_number(conn, machine, make=True)
            if name == "ChannelService.CreateChannel":     # its first post, if it was made with one
                conn.execute("UPDATE messages SET machine_id = ? WHERE channel_id = ? AND author_id = ? "
                             "AND machine_id IS NULL", (number, channel, p.member_id))
            elif post:
                conn.execute("UPDATE messages SET machine_id = ? WHERE id = ? AND machine_id IS NULL", (number, post))


def touched(req, out) -> tuple[int | None, int | None]:
    """The channel and the post a call answered with or was about, as core's numbers: a channel's own, a post's (and
    its channel, when the post says it)."""
    channel = post = None
    for msg, fields in ((out, ("post", "channel")), (req, ("channel", "post", "in_thread", "decision"))):
        for f in fields:
            fd = msg.DESCRIPTOR.fields_by_name.get(f)
            if fd is None or fd.message_type is None or fd.is_repeated or not msg.HasField(f):
                continue
            got = getattr(msg, f)
            if fd.message_type.name in ("Channel", "ChannelRef"):
                channel = channel or number(got.id)
                continue
            post = post or number(got.id)
            if fd.message_type.name == "Post" and got.HasField("channel"):
                channel = channel or number(got.channel.id)
    return channel, post


def number(ident: str) -> int | None:
    """An id's number (ch_2800: 2800), if it has one."""
    n = ident.rsplit("_", 1)[-1]
    return int(n) if n.isdigit() else None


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


def tool(door: dict, req_cls, impl: Callable, session, core, name: str = "", dm=None, out_cls=None):
    """The tool for one door: its inputs as the request, `dm` (OpenDm's request class and implementation)
    opening the DM a channel input's @handle names. A call the Rust core answers goes to it (rust.py), as `out_cls`."""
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

    channels = [(d, ref) for d, f, ref in inputs if ref is not None and ref.message_type.full_name == CHANNEL]

    async def run(fn, req, x):
        """An implementation's answer: an async one on the event loop (a long poll), a sync one in a worker thread, as
        typed/routes.py runs it: its reads never hold up the loop, and one that waits on the loop can (RunCommand's
        /config update: shipwright, thread 20439 [20921])."""
        if inspect.iscoroutinefunction(fn):
            return await refs.called(fn, req, x)
        out = await anyio.to_thread.run_sync(refs.called, fn, req, x)
        return await out if inspect.isawaitable(out) else out

    async def channel_of(name: str, given, x, ws: str):
        """A channel input as given: its id (ch_N, or its number), or @james for your DM with them, opened if it
        isn't yet (OpenDm). Never a name: names repeat."""
        written = str(given).strip()
        if written.startswith("@") and dm is not None:
            req_cls_, open_dm = dm
            req = json_format.ParseDict({"workspace": {"id": ws}, "members": [{"name": written[1:]}]}, req_cls_())
            return (await run(open_dm, req, x)).channel.id
        if not CHANNEL_ID.fullmatch(written):
            raise ToolError(f"{name}: a channel's id (ch_N), or @handle for your DM with them, not {written!r}. Names "
                            "repeat, so a channel is never found by one: list_channels and browse_channels give ids")
        return given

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
                x = Call(http_request(context, core), conn, w, p)
                for d, ref in channels:   # a channel: ch_N, or @james for your DM with them
                    if (got := given.get(d["name"])) is None:
                        continue
                    here = ws or v1_common.encode("workspace", audit.workspace_of(conn, p.member_id))
                    given[d["name"]] = ([await channel_of(d["name"], g, x, here) for g in got] if isinstance(got, list)
                                        else await channel_of(d["name"], got, x, here))
            except v1_common.ApiError as e:
                raise ToolError(said(e)) from None
            except (board.BoardError, names.NotFound) as e:
                raise ToolError(str(e)) from None
            except HTTPException as e:
                raise ToolError(str(e.detail)) from None
            req = request(given)
            if has_workspace:
                req.workspace.id = ws
            try:
                protovalidate.validate(req)
            except protovalidate.ValidationError as e:
                raise ToolError("; ".join(f"{v['field']}: {v['message']}" for v in violations(e))) from None
            # (its ToolError is said as it is, outside the try below)
            sent = await rust.send(core, context.headers or {}, door, req, out_cls, p.member_id) if out_cls else None
            # which call this is, for the draft its post was (MB-1206): Claude Code names each in its _meta
            use = ((context.request_context.params or {}).get("_meta") or {}).get("claudecode/toolUseId")
            drafting = (use, p.member_id) if door["mcp"] == "create_post" and isinstance(use, str) else None
            token = drafts.making.set(drafting)
            try:
                try:
                    out = sent if sent is not None else await run(impl, req, x)
                except BaseException:
                    if drafting and (streams := getattr(core, "streams", None)) is not None:
                        streams.drafts.made.undo(drafting)      # rolled back: it made no post
                    raise
                finally:
                    drafts.making.reset(token)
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
