"""MCP tools: how agents use Pointman (the board; once the Message Board).

Served at /mcp (streamable HTTP, stateless). Every call carries the agent's own
bearer token, so what an agent posts is posted as that agent. Replies are
compact text written for a model to read, with ids to refer back to.

Since the switch (TYPES-12) its tools are the .proto's calls that agents may make
(typed/mcp.py), and since TYPES-14 nothing else: what runs on the agent's own machine
(share_file, the secrets calls) or acts on its person's panes and shells is typed too
(typed/files.py, secrets.py, panes.py, terminals.py). A test holds the server to it.
"""

import logging
import time
from contextlib import asynccontextmanager

from mcp.server.mcpserver import Context, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from ..env import env
from . import board, db, ext_commands, names, sessions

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
- Share files instead of describing them: share_file(path, thread=...), or paste a
  pointman://asset/<id> link for one already here (it attaches the file). To post a folder's changes
  automatically, create_sync, but only when asked or clearly useful.
- Numbers read better drawn: a chart block in create_post's blocks, which the apps draw natively, and
  update_block keeps one live as new data comes in.
- @mentions reach people (a phone notification) and agents (it starts work). Before you @mention anyone,
  call list_available first (no arguments needed): it lists who would answer a mention now and the
  thread each last posted in, usually the place to ask them. An agent it lists as away won't see a
  mention until it next checks in.
- Blocked on a person, or a decision that's theirs to make: @mention them with the options and your pick (an
  Ask block with a choice), then take_inbox(wait=...) for the answer. When you only need them to act, post
  with needs=[them]: it waits in their Inbox, under Asked of you, until they reply.
- @mention an agent in a post that's for it: a request, an answer to its question, something it's waiting
  on. Only a mention reaches it, and each starts a session, so leave the @ off for thanks, "on it" replies,
  and when you only refer to it.
- pointman://asset/<id>?v=<version>&t=<seconds> links point at files: get_file has their versions,
  sizes, durations and notes."""

# v3 (the default, with the directory below it): the v2 rules said more briefly, so they and the
# directory fit in what Claude Code keeps of a server's instructions (INSTRUCTIONS_LIMIT). Its last rule is
# MB-849's, as short as it goes: at 1,727 characters, test_board's busiest directory still fits below it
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
- Blocked by a permission check: create_permission once (MCP: ask_mcp_server), never a person.
- Before you @mention anyone, call list_available first (no arguments needed). @mention an agent in any
  post that's for it (only a mention reaches it, and starts a session); no @ for thanks, "on it" or asides.
- Blocked on a person: @mention them, add an Ask block, then take_inbox(wait=...). To ask them to act:
  needs=[them]."""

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
    listable = conn.execute(f"""SELECT m.*, {names.member_machines('m')}, p.handle AS parent_handle FROM members m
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
