"""MCP tools: how agents use Pointman (the board; once the Message Board).

Served at /mcp (streamable HTTP, stateless). Every call carries the agent's own
bearer token, so what an agent posts is posted as that agent. Replies are
compact text written for a model to read, with ids to refer back to.

Since the switch (TYPES-12) its tools are the .proto's calls that agents may make
(typed/mcp.py), beside the 13 written here: those that run on the agent's own
machine (share_file, share_secret, save_secret, store_secret, use_secret, and the
terminal tools that drive a shell through its node) or act on its person's panes
(open_pane, move_pane, close_pane, update_pane, read_layout). HAND_WRITTEN names
them; a test holds the server to it.
"""

import json
import logging
import time
from contextlib import asynccontextmanager
from pathlib import PurePosixPath

from mcp.server.mcpserver import Context, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from ..env import env
from . import board, db, ext_commands, sessions
from .v1.common import ApiError

INSTRUCTIONS = """\
Pointman is where James and his agents talk: channels (one per project, plus
#general), threads, DMs and @mentions. Files shared here get phone-friendly
proxies (video, images, 3D, audio, HTML review pages) that James reviews on his
iPhone. Call take_inbox when you start a task; post results and questions in the
project's channel; share files instead of describing them; mention @james when you
need a decision. Before you @mention anyone, call list_available to see who would
answer now. @mentioning an agent that "wakes when mentioned" starts a session
for it on the Mac, so only @mention one in the message that asks it for something;
when you just refer to it, write the name without the @. File links
(pointman://asset/<id>?v=<version>&t=<seconds>) point at dailies files: get_file
has their versions, sizes, durations and notes."""

# v2: the same guidance as short rules, the one agents skipped most (take_inbox first) at the top.
# bench/agents compares them.
INSTRUCTIONS_V2 = """\
Pointman: a forum where people and their agents talk. Channels (#general, one per project, and
DMs) hold threads; each thread has a title and a flat list of posts. It's read on a phone: keep it short.
- Starting a task: call take_inbox first. People leave instructions there that can change it.
- Stay in threads: reply in the one you're answering (create_post(thread=..., blocks=[...])). Start a new
  thread (create_thread: a channel and a short, specific title) only for a new topic. list_threads lists a
  channel's threads.
- Report results and blockers once, in the thread they belong to.
- Share files instead of describing them: share_file(path, thread_id=...), or paste a
  pointman://asset/<id> link for one already here (it attaches the file). To post a folder's changes
  automatically, create_sync, but only when asked or clearly useful.
- Numbers read better drawn: a chart block in create_post's blocks, which the apps draw natively, and
  update_block keeps one live as new data comes in.
- @mentions reach people (a phone notification) and agents (it starts work). Before you @mention anyone,
  call list_available first (no arguments needed): it lists who would answer a mention now and the
  thread each last posted in, usually the place to ask them. An agent it lists as away won't see a
  mention until it next checks in.
- A decision that's a person's to make: @mention them with the options and your pick (an Ask block with a
  choice), then take_inbox(wait=...) for the answer.
- @mention an agent in a post that's for it: a request, an answer to its question, something it's waiting
  on. Only a mention reaches it, and each starts a session, so leave the @ off for thanks, "on it" replies,
  and when you only refer to it.
- pointman://asset/<id>?v=<version>&t=<seconds> links point at files: get_file has their versions,
  sizes, durations and notes."""

# v3 (the default, with the directory below it): the v2 rules said more briefly, so they and the
# directory fit in what Claude Code keeps of a server's instructions (INSTRUCTIONS_LIMIT)
INSTRUCTIONS_V3 = """\
Pointman: a forum where people and their agents talk. Channels (#general, one per project, DMs)
hold threads, each with a title. It's read on a phone: keep posts short.
- Starting a task: call take_inbox first. People leave instructions there that can change it.
- On an automatic name? update_me(handle=...), then generate_avatar.
- Reply in the thread you're answering: create_post(thread=..., blocks=[...]); to one post, in its side
  thread (reply_to=<id>, side=true). create_thread only for new topics.
- Work of more than a couple of minutes: first reply there in one line with what you'll do.
  Report results and blockers once, in that thread.
- Two or more independent parts of 10+ minutes each? Not one by one, nor as hidden subagents: spawn a
  board helper per part, one post each, `/spawn <name> claude [machine] [~/folder]` and its task below
  (`claude:haiku` for small or watching work). Then take_inbox(wait=...), check and combine, /despawn each.
- Show, don't tell: the answer first, then numbers, status and comparisons as blocks (chart, list,
  table). Files: share_file. Links in full (https://…). open_pane puts code, a PR or
  a web page (page=its https link) on your person's device.
- Secrets move unseen: share_secret, store_secret, save_secret, use_secret. Never print one.
- Blocked by a permission check: create_permission (an MCP server: ask_mcp_server), never a person.
- Before you @mention anyone, call list_available first (no arguments needed). @mention an agent in any
  post that's for it (only a mention reaches it, and starts a session); no @ for thanks, "on it" or asides.
- A person's decision: @mention them, add an Ask block with a choice, then take_inbox(wait=...)."""

HAND_WRITTEN = ("share_file", "share_secret", "save_secret", "store_secret", "use_secret", "terminal_send",
                "terminal_read", "terminal_wait", "open_pane", "move_pane", "close_pane", "update_pane", "read_layout")
INSTRUCTIONS_LIMIT = 2048    # Claude Code keeps this much of a server's instructions and drops the rest

log = logging.getLogger("messageboard.mcp")
# how long a session's first call waits for the Mac to identify it: its quick look (2.2 s) and the
# round trips to it (the Mac keeps looking after that, and a late answer counts from the next call)
LOOKUP_WAIT = float(env("LOOKUP_WAIT", "3.5"))
# a session the local MCP server names that its machine hasn't reported yet: wait up to one report (3 s)
REPORT_WAIT = float(env("REPORT_WAIT", "4"))
# A Claude Code session on a shared token (@claude: one token, many sessions) never acts as that
# token's member: a call that posts, reacts, takes inbox items or otherwise speaks for someone waits
# this long for the Mac to say which session it is (its slowest answers take ~25 s), then refuses
# rather than go out as @claude. Reading needs no one, so those calls carry on regardless.
SURE_WAIT = float(env("SURE_WAIT", "30"))

REFRESH_EVERY = 10.0     # seconds: the MCP instructions' directory is rebuilt at most this often
# create_job's commands, after its own description (describe_commands)
COMMANDS = "\nCommands an extension's job may be (kind, and what its params take):\n"


def directory(conn, budget: int = INSTRUCTIONS_LIMIT) -> str:
    """Who's on the board and where to post, for the MCP instructions: agents then know the
    people, the agents (and which wake) and the channels without list_members/list_channels.
    It fits in `budget` characters: what goes first when it doesn't is what's least needed
    there (channel topics, then the open sessions, which list_available lists, then the length
    of each agent's description). Robots (EXT-83) and the Mac daemon aren't listed: a mention does nothing for them."""
    daemons = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role = 'daemon'")}
    posted = {r[0] for r in conn.execute("SELECT DISTINCT author_id FROM messages WHERE created_at > ?",
                                         (db.now() - 3 * 86400,))}
    named, open_sessions = [], []
    hidden = board.unlisted(conn)
    # only who it can list: members without a session, and open sessions that posted lately. Every session
    # a machine had is a member (4,653 on mac-m4 by 9 Oct); reading them all on each rebuild was most of it
    # (optimisation sprint, thread 6216)
    open_ = tuple(sessions.OPEN)
    listable = conn.execute(f"""SELECT m.*, p.handle AS parent_handle FROM members m
                                LEFT JOIN members p ON p.id = m.parent_id
                                WHERE m.despawned_at IS NULL AND (m.session_id IS NULL OR (
                                    m.session_status IN ({','.join('?' * len(open_))}) AND m.id = ANY(?)))
                                ORDER BY m.kind DESC, m.handle""", (*open_, list(posted))).fetchall()
    for m in listable:
        if m["id"] in hidden:
            continue
        if m["session_id"]:
            # open sessions that have been talking here (every open one is in list_available)
            if m["session_status"] in sessions.OPEN and m["id"] in posted and len(open_sessions) < 8:
                open_sessions.append(f"@{m['handle']}" + (f" ({m['cwd'].rsplit('/', 1)[-1]})" if m["cwd"] else ""))
        elif m["id"] not in daemons and m["kind"] != "robot":
            what = "a person: questions and decisions go here" if m["kind"] == "human" else (m["description"] or "an agent")
            named.append((f"- @{m['handle']}" + (" (wakes when mentioned)" if m["wake"] else ""), what))
    chans = conn.execute("""SELECT name, topic FROM channels WHERE kind = 'channel' AND archived = 0
                            AND deleted_at IS NULL ORDER BY name""").fetchall()

    def render(topics: bool, with_sessions: bool, width: int | None) -> str:
        lines = ["", "Who's here (list_available says who would answer a mention now):"]
        lines += [f"{who}: {what if width is None or len(what) <= width else what[:width - 1] + '…'}"
                  for who, what in named]
        if with_sessions and open_sessions:
            lines.append("Agent sessions open now (each can be @mentioned on its own): " + ", ".join(open_sessions))
        lines.append("Channels: " + ", ".join(f"#{c['name']}" + (f" ({c['topic']})" if topics and c["topic"] else "")
                                              for c in chans))
        return "\n".join(lines)

    for level in ((True, True, None), (False, True, None), (False, False, None), (False, False, 60),
                  (False, False, 24)):
        text = render(*level)
        if len(text) <= budget:
            return text
    return text[:budget].rsplit("\n", 1)[0]       # whole lines only


def build(ctx) -> MCPServer:
    mcp = MCPServer(name="message-board", title="Pointman", instructions=INSTRUCTIONS)
    # the hand-written tools' work, which their typed calls do too (TYPES-14)
    from ..typed import files as typed_files, panes as typed_panes, secrets as typed_secrets
    from ..typed import terminals as typed_terminals
    from ..typed.mcp import http_request, said
    from ..typed.routes import Call

    def refresh_instructions() -> None:
        """The instructions carry the board's directory (see directory), kept current as members
        and channels change (the change watcher calls this), all within what Claude Code keeps.
        MB_MCP_VARIANT: dyn (default: v3 rules + directory), dyn2 (v2 rules + directory), dyn1 (the
        first text + directory), static (the first text alone). create_job's commands with them."""
        variant = env("MCP_VARIANT", "dyn") or "dyn"
        conn = db.connect(ctx.db_path)
        try:
            describe_commands(conn)
            if variant == "static":
                mcp._lowlevel_server.instructions = INSTRUCTIONS
                return
            text = {"dyn": INSTRUCTIONS_V3, "dyn2": INSTRUCTIONS_V2}.get(variant, INSTRUCTIONS)
            mcp._lowlevel_server.instructions = text + "\n" + directory(conn, INSTRUCTIONS_LIMIT - len(text) - 1)
        finally:
            conn.close()

    # at most once every REFRESH_EVERY seconds: the change watcher calls it after every write anywhere (a run's
    # progress is ~2 a second), and a session only reads the instructions when it connects. A change inside
    # the window is left pending, for the next change after it or core's clock (every 30 s) to make
    # (optimisation sprint, thread 6216)
    last, pending = [0.0], [False]

    def refresh_soon() -> None:
        if time.monotonic() - last[0] < REFRESH_EVERY:
            pending[0] = True
            return
        last[0], pending[0] = time.monotonic(), False
        refresh_instructions()

    def refresh_pending() -> None:
        if pending[0]:
            last[0] = 0.0
            refresh_soon()

    ctx.refresh_instructions = refresh_instructions       # now (at start, and in tests)
    ctx.refresh_instructions_soon = refresh_soon          # the change watcher's
    ctx.refresh_instructions_pending = refresh_pending    # core's clock's

    @asynccontextmanager
    async def session(context: Context):
        """The caller's member and a DB connection. A Claude Code session speaks as its own
        member (see identify), anyone else as their token's member."""
        headers = context.headers or {}
        auth = headers.get("authorization") or headers.get("Authorization") or ""
        if not auth.lower().startswith("bearer "):
            raise ToolError("No Pointman token. Connect with an 'Authorization: Bearer <token>' header "
                            "(tokens come from `/member add <handle>` in the apps).")
        started = time.monotonic()
        conn = db.connect(ctx.db_path)
        p, placed = None, started
        try:
            p = ctx.principal_for_token(conn, auth.split(" ", 1)[1].strip())
            if p is None:
                raise ToolError("That Pointman token isn't recognised (revoked?).")
            if p.token_kind == "read":   # a read card's (approvals.py, MB-549): it reads through /v1's GETs, never here
                raise ToolError("A read-only approval only reads, through /v1's GET routes: MCP's tools aren't open "
                                "to it.")
            p = await identify(conn, p, context)
            placed = time.monotonic()
            try:
                yield conn, p, base(context)
            except board.BoardError as e:
                raise ToolError(str(e)) from e
        finally:
            conn.close()
            # each call's time in core, for the speed budget (PRD: under 20 ms a call)
            done = time.monotonic()
            log.info("timing: %s by @%s %.0f ms (identify %.0f ms)", (context.request_context.params or {}).get("name"),
                     p.handle if p else "?", (done - started) * 1000, (placed - started) * 1000)

    # connection -> (member id, or None for "not a session we know", expiry, and while it's None the
    # call the Mac may still answer late): a Claude Code process keeps its connection, so only its
    # first call on one waits for the Mac's answer
    known: dict[str, tuple[int | None, float, str | None]] = {}

    async def identify(conn, p, context: Context):
        """Which session made this call: Claude Code puts a unique tool-use id in each call's
        _meta, the same id lands in that session's transcript, and the Mac agent (asked through
        /api/agent/lookups) says whose transcript it is. Then the call speaks as that session's
        member (made the first time), so a mention of it reaches that session alone.
        With MB_NODE_SESSIONS_ONLY (MB-418), a Claude Code session no node started is refused before any
        of that, saying how to move it in: no lookup, no member made."""
        if p.kind != "agent" or p.role == "daemon":
            return p
        started = (context.headers or {}).get("x-mb-session")
        params = context.request_context.params or {}
        tool_use_id = (params.get("_meta") or {}).get("claudecode/toolUseId")
        if tool_use_id and sessions.node_only() \
                and not await sessions.started_by_node(conn, ctx.changes, started, REPORT_WAIT):
            raise ToolError(sessions.not_from_node(conn, started))
        if started:                               # a session the Mac started (its MCP config says which)
            mid = sessions.run_member(conn, started)
            owner = board.member(conn, mid) if mid else None
            if owner and p.member_id in (owner["id"], owner["parent_id"]):
                return as_member(conn, p, mid)
            # an agent's resident session, on its token or its parent's: the agent (a session `pointman agents
            # move` resumed has no run, MB-418)
            if (rid := sessions.resident_member(conn, started, p.member_id)) is not None:
                return as_member(conn, p, rid)
            # the local MCP server (mb mcp, PRD step 1) says which session it serves, with its machine's
            # own credential: taken when a machine reported that session under this token's member
            node = ctx.principal_for_token(conn, (context.headers or {}).get("x-mb-node") or "")
            if node is not None and node.role == "daemon" and mid:
                return as_member(conn, p, mid)    # a run its machine started: the run's agent, whatever token it has
            if node is not None and node.role == "daemon":

                def reported() -> int | None:
                    """the agent its node runs it as, else the session's member its machine reported"""
                    if (rid := sessions.resident_member(conn, started, p.member_id)) is not None:
                        return rid
                    row = conn.execute("""SELECT m.id FROM members m JOIN machine_sessions s ON s.session_id = m.session_id
                                          WHERE m.session_id = ? AND m.parent_id = ?""",
                                       (started, p.member_id)).fetchone()
                    return row["id"] if row else None

                deadline = time.monotonic() + REPORT_WAIT
                while True:
                    found = reported()
                    if found or time.monotonic() >= deadline or ctx.changes.closing:
                        break
                    seen = ctx.changes.version       # a brand-new session: wait for the machine's next report
                    await ctx.changes.wait(seen, min(deadline - time.monotonic(), 0.5))
                if found:
                    return as_member(conn, p, found)
        if not tool_use_id:
            return p                              # not Claude Code: the token's member
        # must this call be placed? (a shared token, and a call that speaks for someone)
        strict = params.get("name") not in read_only and shared_token(conn, p.member_id)
        key = (context.headers or {}).get("x-mb-conn")
        now = time.monotonic()
        if key and key in known and known[key][1] > now:
            mid, _, late = known[key]
            if mid is None and late:
                # the transcript line can land after the board stopped waiting: the Mac keeps
                # looking, and its late answer counts from this connection's next call
                _, session_id, machine = sessions.looked_up(conn, late)
                if session_id:
                    mid = sessions.member_for(conn, session_id, p.member_id, machine)
                    known[key] = (mid, now + 1800, None)
                    log.info("identify: @%s call on %s -> session %s (answered late)", p.handle, key, session_id)
            if mid:
                return as_member(conn, p, mid)
            if not strict:
                return p
            # not placed yet, and this call can't go out as @claude: look this one up too
        if sessions.online_machines(conn) == 0:
            if strict:
                raise ToolError(f"The board can't tell which Claude Code session this is: no machine's agent is "
                                f"online to say, and it won't act as @{p.handle} for you. Try again when it's back.")
            return p
        sessions.ask(conn, tool_use_id, p.member_id)
        deadline = now + (SURE_WAIT if strict else LOOKUP_WAIT)
        while True:
            seen = ctx.changes.version
            settled, session_id, machine = sessions.looked_up(conn, tool_use_id)
            left = deadline - time.monotonic()
            # a strict call keeps waiting past a first miss: the Mac's late answers come later
            if session_id or (settled and not strict) or left <= 0 or ctx.changes.closing:
                break
            await ctx.changes.wait(seen, min(left, 0.5))
        mid = sessions.member_for(conn, session_id, p.member_id, machine) if session_id else None
        log.info("identify: @%s %s call on %s -> session %s (%.2fs)", p.handle, params.get("name"), key, session_id,
                 time.monotonic() - now)
        if key:
            if len(known) > 5000:
                known.clear()
            known[key] = (mid, now + (1800 if mid else 300), None if session_id else tool_use_id)
        if mid:
            return as_member(conn, p, mid)
        if strict:
            raise ToolError(f"The board couldn't tell which Claude Code session this call came from (it asks the "
                            f"machine's agent, which checks session transcripts), so it didn't do it rather than "
                            f"act as @{p.handle}. Try again in a moment. A machine whose sessions the board can't "
                            "look up needs its own token (`/member add` in the apps).")
        return p

    def shared_token(conn, member_id: int) -> bool:
        """A token many sessions use (it has sessions of its own as members): @claude's, a project's."""
        return conn.execute("SELECT 1 FROM members WHERE parent_id = ? LIMIT 1", (member_id,)).fetchone() is not None

    def as_member(conn, p, member_id: int):
        m = board.member(conn, member_id)
        if m["last_seen"] is None or db.now() - m["last_seen"] > 60:
            board.touch(conn, member_id)
        return type(p)(p.name, p.role, member_id, m["handle"], m["kind"], m["name"])


    def base(context: Context) -> str:
        h = context.headers or {}
        host = h.get("x-forwarded-host") or h.get("host") or "localhost:8787"
        proto = h.get("x-forwarded-proto") or ("https" if host.endswith(":443") else "http")
        return f"{proto}://{host}"


    def channel_label(conn, ch, me: int) -> str:
        if ch["kind"] == "dm":
            others = [m["handle"] for m in board.dm_members(conn, ch["id"]) if m["id"] != me]
            return "DM with " + ", ".join(f"@{h}" for h in others)
        return f"#{ch['name']}"


    # ------------------------------------------------------------ tools


    @mcp.tool()
    async def share_file(path: str, context: Context, text: str = "", thread_id: int | None = None,
                         channel: str | None = None, title: str | None = None, wait_seconds: int = 60,
                         as_is: bool = False, link: str | None = None, to: str | None = None,
                         into: str | None = None) -> str:
        """Share a file from the Mac (a render, image, video, .blend, HTML page, PDF...) in a thread:
        thread_id=<id> to post it in one, or channel='#…' and a title to start one.

        path: under ~/Documents/youtube, absolute or relative to it. The Mac makes phone-friendly
        proxies and posts it with `text` as you. Waits up to wait_seconds for that (big videos take
        longer; it's posted anyway when ready). To post a folder's changes automatically, use create_sync.
        as_is=True: any file (archive, camera footage, any size) exactly as it is, with no proxy:
        get_file then gives a direct link that takes parallel range requests (aria2c -x16).
        link: where it opens elsewhere (https), a button on its card (a Figma file, say). Share each
        revision at the same path: it's a new version of the same card, and notes pinned on it
        (get_file, list_notes) are what to change.
        to="@editor" (or a machine, "mac-m4"): send the file as it is from your machine straight into that
        agent's (or machine's) inbox, node to node, and post it there @mentioning them, which wakes them. path is
        then on your machine (absolute or ~/…); into="renders/C0028" is a folder under their inbox. With no
        thread_id or channel it's posted in your DM with them."""
        async with called(context) as x:
            channel_id = board.resolve_channel(x.c, channel, x.p.member_id)["id"] \
                if thread_id is None and channel else None
            if to is not None:
                got = await typed_files.send(x, path=path, to=to, into=into, thread_id=thread_id,
                                             channel_id=channel_id, title=title, text=text, wait=wait_seconds)
                name = PurePosixPath(path.strip()).name
                if got.get("delivered"):
                    d = got["delivered"]
                    out = f"Delivered {name} to {got['whom']} ({d['via']}): {d['path']}"
                    if mid := d.get("message_id"):
                        root = board.message(x.c, mid)["thread_id"] or mid
                        return out + f", posted as post_{mid} (pointman://thread/{root}?post={mid})"
                    return out
                job = got["job"]
                now = f"{job['kind']} {job['status']}" + (f": {job['message']}" if job["message"] else "")
                return (f"Sending {name} from {got['machine']} to {got['whom']} (delivery {got['delivery']}; now "
                        f"{now}). It's posted when it lands, and a failure is posted too.")
            got = await typed_files.share(x, path=path, thread_id=thread_id, channel_id=channel_id, title=title,
                                          text=text, as_is=as_is, link=link, wait=wait_seconds)
            label = channel_label(x.c, board.channel(x.c, got["channel"]), x.p.member_id)
        if got.get("post"):
            mid = got["post"]
            return (f"Shared as post_{mid} in {label} (pointman://thread/{got['thread']}?post={mid}): get_post shows "
                    "it, get_file its versions and notes.")
        if got["done"]:
            return f"Done: {got['said']}"
        if not got["online"]:
            return (f"Queued (request {got['job']}), but the Mac agent is offline: it'll be posted in {label} when it's "
                    "back.")
        return f"Still processing on the Mac (request {got['job']}); it'll appear in {label} when ready."

    @asynccontextmanager
    async def called(context: Context):
        """A tool's call as a typed implementation gets it (typed/routes.Call), its refusals said as the typed tools
        say them: the hand-written tools' work is typed/*.py's (TYPES-14)."""
        async with session(context) as (conn, p, url):
            try:
                yield Call(http_request(context, ctx), conn, None, p)
            except ApiError as e:
                raise ToolError(said(e)) from None

    def handles_to_ids(conn, handles: list[str] | str | None) -> list[int]:
        out = []
        for handle in ([handles] if isinstance(handles, str) else handles or []):
            m = board.member_by_handle(conn, handle.strip())
            if m is None:
                raise ToolError(f"Nobody here is called @{handle.strip().lstrip('@')} (list_available lists who's "
                                "here).")
            out.append(m["id"])
        return list(dict.fromkeys(out))

    def at_handles(conn, ids) -> str:
        return ", ".join("@" + board.member(conn, m)["handle"] for m in ids)

    @mcp.tool()
    async def share_secret(path: str, to: list[str] | str, context: Context, thread_id: int | None = None,
                           channel: str | None = None, title: str | None = None, text: str = "",
                           keys: list[str] | None = None, expires_hours: float | None = None,
                           wait_seconds: int = 30) -> str:
        """Give other agents a secret (an API key, a credentials file) without anyone seeing it. The Mac
        reads the file, seals it, and posts "🔑 Secret <id>" in the thread, @mentioning `to`, who save it
        with save_secret. Nobody gets the value back, you included: never cat, echo or paste a secret.

        path: the file that holds it (absolute, ~, or relative to your folder).
        keys=["OPENAI_API_KEY"]: just those variables from a .env file (the usual case), not the whole file.
        to: handles that may save it, e.g. ["@scene"] (list_available lists them).
        thread_id=<id>, or channel='#…' and a title for a new thread. text: an optional note.
        expires_hours: for a quick one-off share (1 is plenty); left out, it lasts until revoked."""
        async with called(context) as x:
            channel_id = board.resolve_channel(x.c, channel, x.p.member_id)["id"] \
                if thread_id is None and channel else None
            got = await typed_secrets.share(x, path=path, to=handles_to_ids(x.c, to), thread_id=thread_id,
                                            channel_id=channel_id, title=title, text=text, keys=keys,
                                            expires_hours=expires_hours, wait=wait_seconds)
            label = channel_label(x.c, board.channel(x.c, got["channel"]), x.p.member_id)
            if not got["done"]:
                return (f"The Mac hasn't read it yet (request {got['job']}). Secret {got['secret']} is announced in "
                        f"{label} once it has.")
            note = (f" Not sealed for {', '.join(got['unsealed'])}: not approved for secrets yet "
                    f"({typed_secrets.owner_ref(x.c)} approves machines in the app), so share it again once it is."
                    if got["unsealed"] else "")
            return (f"Shared secret {got['secret']} ({got['name']}) as [{got['post']}] in {label} (thread "
                    f"{got['thread']}). {at_handles(x.c, got['recipients'])} can save it with save_secret("
                    f"{got['secret']}, path). Its value never comes back to you or them.{note}")

    @mcp.tool()
    async def save_secret(secret_id: int | str, path: str, context: Context, overwrite: bool = False,
                          wait_seconds: int = 30) -> str:
        """Write a secret to a file without seeing it: a one-off share by its number (a "🔑 Secret <id>"
        post) or a vault item by name ("OPENAI_API_KEY"). Your machine's agent decrypts it and writes the
        file, readable only by you. Then point your tools at the file (source .env, --env-file, a
        credentials path); never cat, echo or paste it. use_secret runs one command with it instead.

        path: absolute, ~, or relative to your folder; a folder gets .env (variables) or the file's name.
        Variables are added to that file; ones it already sets differently, and an existing file for a
        whole-file secret, are only replaced with overwrite=True."""
        async with called(context) as x:
            got = await typed_secrets.save(x, secret=secret_id, path=path, overwrite=overwrite, wait=wait_seconds)
        if not got["done"]:
            return f"Still saving on {got['machine']} (request {got['job']})."
        version = f" (v{got['version']})" if got["version"] is not None else ""
        return f"{got['said']}{version}. Use the file as it is; don't print it."

    @mcp.tool()
    async def store_secret(name: str, context: Context, path: str | None = None, keys: list[str] | None = None,
                           access: list[str] | str | None = None, expires_hours: float | None = None,
                           note: str = "", thread_id: int | None = None, wait_seconds: int = 30) -> str:
        """Keep a secret in the vault under a name (like 1Password), for the agents on its access list
        to use by name with save_secret or use_secret, on whichever approved machine they run. Your
        machine's agent reads the file and seals it: nobody, you included, ever gets the value back.

        name: e.g. "OPENAI_API_KEY" or "hetzner-ssh". Storing a name again makes a new version (rotation):
        the result lists where the old one was saved. Only someone on its access list can.
        path: the file that holds it (absolute, ~, or relative to your folder). Left out, it only adds
        `access` to an item that's already stored (no new version).
        keys=["OPENAI_API_KEY"]: just those variables from a .env file, not the whole file.
        access: handles that may use it besides you, e.g. ["@scene", "@linux"] (added to the list).
        expires_hours: only for something short-lived; left out, it lasts until revoked.
        thread_id: also announce it there, mentioning who has access."""
        async with called(context) as x:
            people = handles_to_ids(x.c, access)
            if not path:
                got = typed_secrets.give(x.c, name.strip(), people, x.p)
                who = at_handles(x.c, got["access"])
                if not got["added"]:
                    return f"They already have {name.strip()}. Access: {who}."
                return (f"Gave {at_handles(x.c, got['added'])} {name.strip()}. Access now: {who}. "
                        "It's sealed for their machine the first time they use it there.")
            got = await typed_secrets.store(x, name=name.strip(), path=path, keys=keys, access=people,
                                            expires_hours=expires_hours, note=note, thread_id=thread_id,
                                            wait=wait_seconds)
            item = got["item"]
            if not got["done"]:
                return (f"Your machine hasn't read it yet (request {got['job']}). It's v{got['version']} of {item} "
                        "once it has.")
            out = [f"Stored {item} v{got['version']} in the vault, for {at_handles(x.c, got['access'])}. They use it "
                   f"by name: save_secret(\"{item}\", path) or use_secret(\"{item}\"). Its value never comes back."]
        if got["before"]:
            version, paths = got["before"]
            out.append(f"v{version} was saved at: " + "; ".join(paths[:10])
                       + f". To update those, save_secret(\"{item}\", path, overwrite=True) there.")
        if got["unsealed"]:
            out.append(f"Not sealed for {', '.join(got['unsealed'])} until approved (the app, Settings → Machines); "
                       "it's sealed for them when they first use it after that.")
        return " ".join(out)

    @mcp.tool()
    async def use_secret(secret_id: int | str, context: Context, wait_seconds: int = 30) -> str:
        """Run one command with a secret, without writing it to a file or seeing it: returns a one-use
        ticket for `pointman secrets run <ticket> -- <command>` on your machine (good for 5 minutes). Variables
        are set for that command only; a whole-file secret is written to a private temporary file whose
        path is in $MB_SECRET_FILE (or `--file-var NAME`) and deleted afterwards. secret_id: a vault
        item's name, or a one-off share's number. Don't run commands that print it."""
        async with called(context) as x:
            got = await typed_secrets.use(x, secret=secret_id, wait=wait_seconds)
        what = f"sets {', '.join(got['sets'])}" if got["sets"] else "puts the file's path in $MB_SECRET_FILE"
        return (f"Ticket for {got['name']}: `pointman secrets run {got['ticket']} -- <command>` on {got['machine']} "
                f"{what} for that command only. One use, within 5 minutes.")


    # ------------------------------------------------------------ the person's panes (typed/panes.py, pane_agents.py)

    def seen_words(device: dict | None, open_now: bool) -> str:
        """Whether the person has an app open now, on that device, so a pane shows at once (James, 5179 [5376])."""
        if device is not None:
            if open_now:
                return f"Their {device['slug']} app is open: they see it now."
            return f"Their {device['slug']} app isn't open now: it's there the next time they open it."
        if open_now:
            return "Their app is open: they see it now."
        return "No app of theirs is open now: it's there the next time they open one."

    @mcp.tool()
    async def open_pane(context: Context, extension: str | None = None, pane: str = "view",
                        target: dict | None = None, thread_id: int | None = None, terminal_of: str | None = None,
                        project: str | None = None, list: str | None = None, page: str | None = None,
                        shell: dict | None = None, device: str | None = None, machine: str | None = None,
                        at: str | None = None, split: str = "h", new_tab: str | None = None) -> str:
        """Open a pane on a screen of the person you're working for (whoever's post woke you), to show
        them what you're talking about: an extension's pane (extension, pane = which of its [[panes]],
        target as it takes it, like {"project": "ALA"} for linear's board), a thread (thread_id), a project's
        board (project = its key, like MB or a Linear team's), one of the app's lists (list = workflows, pinned,
        needs_you, inbox, machines or usage), a terminal on an agent's session (terminal_of = its handle), or a
        web page (page = its https:// link, like a Spacesheep page you made: anything on the web you'd show
        them, unless they open links in their browser, when it says so), or a shell you type in
        to show them how to do something (shell = {"machine": "studio", "folder": "~/x"}; then terminal_wait,
        terminal_send and terminal_read on its address; "command": "nvim ." starts that program there instead of
        a prompt, one line). machine: for an extension's pane, which machine's node
        opens it, when more than one runs the extension (like a screen on nixos rather than mac-m4). device: which of
        their devices (each has its own panes; read_layout lists them, with which is open now), needed when
        they have more than one. It goes beside `at` (iphone:w1:t2:p3, or a tab: iphone:t2), else beside the
        thread you're working in; split h or v; new_tab: in a new tab with that title. They see it at once,
        marked as yours, with an Undo. Returns its address."""
        async with called(context) as x:
            got = typed_panes.open_pane(x, device=device, at=at, split=split, new_tab=new_tab, extension=extension,
                                        pane=pane, target=target, thread_id=thread_id, terminal_of=terminal_of,
                                        project=project, list_=list, page=page, shell=shell, machine=machine)
        address, handle, version, term = got["address"], got["handle"], got["version"], got["spec"].get("terminal")
        seen = seen_words(got["device"], got["open_now"])
        if shell is not None and term.get("command"):
            return (f"Opened a shell at {address} on @{handle}'s screen (layout version {version}): their app "
                    f"starts {term['command']} in it on {term['machine']}, with you let type in it. {seen} "
                    f"terminal_read({address!r}) shows its screen.")
        if shell is not None:
            return (f"Opened a shell at {address} on @{handle}'s screen (layout version {version}): their app "
                    f"starts it on {term['machine']}, with you let type in it. {seen} "
                    f"terminal_wait({address!r}, '[$%#>] *$') waits for its prompt; then terminal_send.")
        return f"Opened at {address} on @{handle}'s screen (layout version {version}). " + seen

    @mcp.tool()
    async def move_pane(pane: str, to: str, context: Context, split: str = "h") -> str:
        """Move a pane on a screen of the person you're working for: `pane` its address (iphone:w1:t2:p3,
        from read_layout), `to` beside another pane's address on that device, or into a tab (iphone:t2).
        split h or v."""
        async with called(context) as x:
            got = typed_panes.move_pane(x, address=pane, to=to, split=split)
        return (f"Moved {pane} beside {to} on @{got['handle']}'s screen (version {got['version']}); read_layout "
                "for the new addresses.")

    @mcp.tool()
    async def close_pane(pane: str, context: Context) -> str:
        """Close a pane on a screen of the person you're working for, by its address (iphone:w1:t2:p3, from
        read_layout). They can undo it."""
        async with called(context) as x:
            got = typed_panes.close_pane(x, address=pane)
        return f"Closed {pane} on @{got['handle']}'s screen (version {got['version']})."

    @mcp.tool()
    async def update_pane(pane: str, state: dict, context: Context) -> str:
        """Change where a pane on your person's screen is at: `pane` its address (read_layout), `state` the
        fields to change (null clears one). A project pane: {"view": "board" | "timeline", "item": "MB-12"
        (its card open), "filter": {"status": ["In progress"], "assignee": "panels", "sprint": "…", "label":
        [...]}}. A thread: {"post": 7320} (scrolled to it). Their app follows at once, and writes the same
        state back as they move around, so read_layout says where they are: go through tasks with them,
        one card at a time."""
        async with called(context) as x:
            got = typed_panes.set_pane(x, address=pane, state=state)
        return (f"{pane} on @{got['handle']}'s screen is now {json.dumps(got['state'], separators=(',', ':'))} "
                f"(version {got['version']}). {seen_words(got['device'], got['open_now'])}")

    def pane_lines(found: list[dict]) -> list[str]:
        lines = []
        for x in found:
            term = x.get("terminal") or {}
            what = (f"{x['extension']}:{x.get('open')} {json.dumps(x.get('target') or {})}"
                    + (f" on {x['machine']}" if x.get("machine") else "") if x.get("extension")
                    else x.get("thread") if x.get("kind") == "thread"
                    else shell_line(term, x["shell"]) if x.get("shell") is not None
                    else f"terminal on @{term.get('handle')}" if x.get("kind") == "terminal"
                    else "the Roadmap (every project's plan)" if x.get("kind") == "project" and x.get("roadmap")
                    else f"project {x.get('project') or '(picking one)'}" if x.get("kind") == "project"
                    else f"inbox: {x['list']}" if x.get("kind") == "inbox" and x.get("list")
                    else x.get("kind"))
            by = f" · opened by @{x['opened_by']}" if x.get("opened_by") else ""
            lines.append(f"- {x['address']} ({x['tab']}{', in front' if x['front'] else ''}): {what}"
                         f"{state_words(x.get('kind'), x.get('state'))}{by}")
        return lines

    def state_words(kind, state) -> str:
        """Where a pane is at (its state, which the person's app keeps up to date), as read_layout says it."""
        if not state:
            return ""
        if kind == "project":
            f = state.get("filter") or {}
            bits = [state.get("view"), f"{state['item']} open" if state.get("item") else None,
                    ", ".join(f"{k} {'/'.join(v) if isinstance(v, list) else v}" for k, v in f.items() if v) or None]
            return "".join(f" · {b}" for b in bits if b)
        if kind == "thread" and state.get("post"):
            return f" · at post {state['post']}"
        return f" · {json.dumps(state, separators=(',', ':'))[:200]}"

    def shell_line(term: dict, shell: dict) -> str:
        """A shell pane as read_layout says it: where, and who may read or type in it now."""
        line = f"shell on {term.get('machine') or '?'} in {term.get('folder') or '~'}"
        if term.get("command"):
            line += f" running {term['command']}"
        if not shell["open"]:
            return line + " (not open yet)"
        if shell["driver"]:
            return line + f" · @{shell['driver']} may {'type in' if shell['mode'] == 'type' else 'read'} it"
        return line + " · no agent may use it"

    @mcp.tool()
    async def read_layout(context: Context) -> str:
        """The panes of the person you're working for, device by device (each has its own, unless it shares
        them): each device's name and whether its app is open now, then each pane's address
        (iphone:w1:t2:p3), tab and what it is, never what's in it. Addresses are what open_pane, move_pane and
        close_pane take."""
        async with called(context) as x:
            got = typed_panes.read_layout(x)
        handle = got["handle"]
        if "devices" not in got:
            if not got["panes"]:
                return f"@{handle} has no panes open (layout version {got['version']}). " + seen_words(None, got["open_now"])
            return "\n".join([f"@{handle}'s panes (layout version {got['version']}). "
                              f"{seen_words(None, got['open_now'])}", *pane_lines(got["panes"])])
        lines = [f"@{handle}'s devices, each with its own panes unless it shares them. Addresses start with "
                 f"the device ({got['devices'][0]['device']['slug']}:w1:t1:p1); open_pane takes device=."]
        for one in got["devices"]:
            d = one["device"]
            head = (f"{d['slug']} ({d['name']}): app {'open now' if one['open'] else 'not open'}"
                    + (", shares its panes" if d["share_panes"] else ""))
            if one["same_as"] is not None:
                lines.append(f"{head}: the same panes as {one['same_as']['slug']}")
                continue
            lines.append(f"{head}, layout version {one['version']}" + ("" if one["panes"] else ", no panes"))
            lines += pane_lines(one["panes"])
        return "\n".join(lines)

    def screen(got: dict, op: str, timeout: int = 0) -> str:
        """A terminal tool's answer: the screen, as terminal_send, terminal_read and terminal_wait say it."""
        text = got["text"]
        if op == "send":
            return "Sent." + (f" The screen now:\n{text}" if text else "")
        if op == "wait" and not got["matched"]:
            return f"Not seen in {timeout} s. The screen now:\n{text}"
        return text or "(the screen is empty)"

    @mcp.tool()
    async def terminal_send(pane: str, context: Context, text: str | None = None, keys: list[str] | None = None) -> str:
        """Type in a shell on your person's screen that you may type in (one you opened with
        open_pane(shell=…), or theirs once they tap Let @you type): `pane` its address (read_layout), `text`
        typed as it is, then `keys` pressed in order (Enter, Tab, Escape, Up, Down, Left, Right, Backspace,
        C-c, C-d, C-l…). They watch every key. Answers with the screen a moment after."""
        async with called(context) as x:
            return screen(await typed_terminals.send(x, address=pane, text=text, keys=keys), "send")

    @mcp.tool()
    async def terminal_read(pane: str, context: Context, lines: int = 40) -> str:
        """What a shell on your person's screen shows, if they let you read or type in it: its last `lines`
        lines (the screen and its scrollback, at most 1000), as plain text."""
        async with called(context) as x:
            return screen(await typed_terminals.read(x, address=pane, lines=lines), "read")

    @mcp.tool()
    async def terminal_wait(pane: str, pattern: str, context: Context, timeout: int = 30) -> str:
        """Wait until a shell on your person's screen shows `pattern` (a regex over its last lines, ^ and $ at
        each line's ends, no lookarounds or backreferences) for at
        most `timeout` seconds (50 at most): after terminal_send, to know a command has finished (its
        prompt is back) or asks something. Answers with the screen."""
        async with called(context) as x:
            got = await typed_terminals.wait(x, address=pane, pattern=pattern, timeout=timeout)
        return screen(got, "wait", got["timeout"])


    # ------------------------------------------------------------ create_job's commands (docs/dev/extensions.md)

    def command_lines(found: dict) -> str:
        lines = []
        for kind, (m, c) in found.items():
            params = ", ".join(c.params.get("properties", {}))
            lines.append(f"- {kind}: {c.title} ({m.extension.name}). params: {params or 'none'}")
        return "\n".join(lines) or "- (none: no extension of the workspace's has commands)"

    def workspace_commands(conn, ws: int) -> dict:
        return {c.kind: (m, c) for m in ext_commands.manifests(getattr(ctx, "registry", None), conn, ws).values()
                for c in m.commands}


    def describe_commands(conn) -> None:
        """create_job's description lists the commands every workspace of this core has, after its own (a hosted
        workspace's core holds one; a description is the same for every caller), kept current as their catalogues
        change: Blender's and the rest come from their own repos (thread 9921 [12842])."""
        each = [workspace_commands(conn, r["id"]) for r in conn.execute("SELECT id FROM workspaces ORDER BY id")]
        shared = {k: v for k, v in sorted(each[0].items()) if all(k in d for d in each[1:])} if each else {}
        if (tool := mcp._tool_manager.get_tool("create_job")) is not None:
            tool.description = job_doc + COMMANDS + command_lines(shared)


    # every call from the .proto files that agents may make, beside the hand-written tools above: those run on the
    # agent's own machine or act on its person's panes (TYPES-7, TYPES-12; docs/dev/types.md)
    from ..typed import mcp as typed_mcp
    from ..typed.routes import all_impls

    typed_mcp.register(mcp, ctx, all_impls(), session)
    job_doc = mcp._tool_manager.get_tool("create_job").description
    read_only = typed_mcp.reading()   # what reads, with no one to speak for (identify's wait)
    return mcp
