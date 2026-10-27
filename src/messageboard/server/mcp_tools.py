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

import asyncio
import json
import logging
import re
import sqlite3
import time
from contextlib import asynccontextmanager
from pathlib import PurePosixPath

import anyio
from mcp.server.mcpserver import Context, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from ..env import env
from ..typed import jobparams
from . import (audit, board, db, deliveries, design, ext_commands, names, node_binding, pane_agents, panes, sessions,
               terminals, vault)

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

MAX_SEND = 4096           # characters terminal_send types at once
MAX_WAIT = 50             # seconds terminal_wait waits at most (a tool call's own limit is about a minute)
OPEN_WAIT = 8.0           # seconds a terminal tool waits for a shell just put on their screen to open
DRIVE_GRACE = 5.0         # seconds beyond a drive's own wait for its node to answer
NOT_RUST_REGEX = re.compile(r"\(\?<?[=!]|\\[1-9]")
DRIVE_KEY = re.compile(r"(?:[CMS]-)*[A-Za-z0-9]{1,12}|F[0-9]{1,2}")   # tmux's key names: Enter, Tab, C-c, Up…
REFRESH_EVERY = 10.0     # seconds: the MCP instructions' directory is rebuilt at most this often
# create_job's commands, after its own description (describe_commands)
COMMANDS = "\nCommands an extension's job may be (kind, and what its params take):\n"


def seen_channel(conn, channel_id: int, p) -> sqlite3.Row:
    """A thread's channel, if the caller may read and post in it: not deleted, and not someone else's DM."""
    ch = board.channel(conn, channel_id)
    if not board.can_see(conn, ch, p.member_id):
        raise ToolError(board.unseen(ch))
    return ch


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
        if to is not None:
            return await deliver(context, path, to, into, text, thread_id, channel, title, wait_seconds)
        async with session(context) as (conn, p, url):
            if thread_id is not None:
                ch = seen_channel(conn, board.message(conn, thread_id)["channel_id"], p)
            elif channel:
                ch = board.resolve_channel(conn, channel, p.member_id)
            else:
                raise ToolError("Say where: thread_id=<id>, or channel='#…' and a title for a new thread.")
            index = conn.execute("SELECT root FROM file_index ORDER BY updated_at DESC LIMIT 1").fetchone()
            root = (index["root"] if index else "") or ""
            rel = path.strip()
            if root and rel.startswith(root.rstrip("/") + "/"):
                rel = rel[len(root.rstrip("/")) + 1:]
            elif rel.startswith("~/Documents/youtube/"):
                rel = rel[len("~/Documents/youtube/"):]
            if rel.startswith("/") or ".." in PurePosixPath(rel).parts:
                raise ToolError(f"{path} isn't under the Mac's watched folder ({root or '~/Documents/youtube'}). "
                                "Copy it somewhere under there first.")
            t = db.now()
            if thread_id is not None:
                board.in_thread(conn, p.member_id, thread_id, "sharing a file")
            try:
                opens = design.link(link)
            except design.LinkError as e:
                raise ToolError(str(e)) from None
            params = {"path": rel, "channel_id": ch["id"], "thread_id": thread_id, "text": text,
                      "title": title if thread_id is None else None, **({"as_is": True} if as_is else {}),
                      **({"link": opens} if opens else {})}
            rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, created_at, updated_at)
                                  VALUES ('publish', ?, ?, ?, ?, ?) RETURNING id""",
                               (db.dumps(jobparams.params("publish", params)), p.handle, p.member_id, t, t)).fetchone()[0]
            agent = conn.execute("SELECT last_seen FROM agents ORDER BY last_seen DESC LIMIT 1").fetchone()
            mac_online = bool(agent and db.now() - agent["last_seen"] < 90)
            label = channel_label(conn, ch, p.member_id)
        deadline = time.monotonic() + max(0, min(wait_seconds, 300))
        changes = getattr(ctx, "changes", None)
        while mac_online and time.monotonic() < deadline and not (changes and changes.closing):
            if getattr(ctx, "changes", None):      # woken as soon as the Mac updates the request
                await ctx.changes.wait(ctx.changes.version, min(deadline - time.monotonic(), 5))
            else:
                await anyio.sleep(1.5)
            async with session(context) as (conn, p, url):
                r = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
                if r["status"] == "failed":
                    raise ToolError(f"The Mac couldn't share it: {r['message']}")
                if r["status"] == "done":
                    result = db.loads(r["result"], {}) or {}
                    mid = result.get("message_id")
                    if mid:
                        root = board.message(conn, mid)["thread_id"] or mid
                        return (f"Shared as post_{mid} in {label} (pointman://thread/{root}?post={mid}): get_post shows "
                                "it, get_file its versions and notes.")
                    return f"Done: {r['message']}"
        if not mac_online:
            return f"Queued (request {rid}), but the Mac agent is offline: it'll be posted in {label} when it's back."
        return f"Still processing on the Mac (request {rid}); it'll appear in {label} when ready."

    async def deliver(context: Context, path: str, to: str, into: str | None, text: str, thread_id: int | None,
                      channel: str | None, title: str | None, wait_seconds: int) -> str:
        """share_file(to=…): a delivery from the caller's machine (deliveries.py), followed up to wait_seconds."""
        async with session(context) as (conn, p, url):
            machine = caller_machine(conn, p, context)
            if not machine:
                raise ToolError("The board can't tell which machine you're on (no session on a node, and you're not "
                                "registered on one), so there's nowhere to send from.")
            if not path.strip().startswith(("/", "~/")):
                raise ToolError(f"path: {path!r} is a file on {machine}: give it absolute or as ~/…")
            channel_id = None
            if thread_id is None and channel:
                try:
                    channel_id = board.resolve_channel(conn, channel, p.member_id)["id"]
                except board.BoardError as e:
                    raise ToolError(str(e)) from None
                if not (title or "").strip():
                    raise ToolError("A new thread needs a short title (or pass thread_id to post in one).")
            deadline = time.monotonic() + max(0, min(wait_seconds, 300))
            try:
                with db.transaction(conn):
                    started = deliveries.start(conn, ctx.streams, member_id=p.member_id, handle=p.handle,
                                               machine=machine, workspace_id=audit.workspace_of(conn, p.member_id),
                                               path=path, to=to, into=into, thread_id=thread_id,
                                               channel_id=channel_id, title=title, text=text)
                    if wait_seconds > 0:
                        deliveries.follow(conn, started["id"], True)
            except deliveries.Refused as e:
                raise ToolError(str(e)) from None
        whom = f"@{started['to_agent']} on {started['to_machine']}" if started["to_agent"] else started["to_machine"]
        name = PurePosixPath(path.strip()).name
        changes = getattr(ctx, "changes", None)
        while True:
            seen = changes.jobs if changes else None
            left = deadline - time.monotonic()
            async with session(context) as (conn, p, url):
                with db.transaction(conn):
                    d = deliveries.out(conn, conn.execute(f"{names.JOBS} WHERE id = ?",
                                                          (started["id"],)).fetchone())
                    if d["status"] not in ("done", "failed") and wait_seconds > 0:
                        # a failure while this waits is said here, not posted; once it stops waiting, it's posted
                        deliveries.follow(conn, started["id"], left > 0 and not (changes and changes.closing))
                if d["status"] == "done":
                    got = d["delivered"]
                    out = f"Delivered {name} to {whom} ({got['via']}): {got['path']}"
                    if got.get("message_id"):
                        mid = got["message_id"]
                        root = board.message(conn, mid)["thread_id"] or mid
                        return out + f", posted as post_{mid} (pointman://thread/{root}?post={mid})"
                    return out
            if d["status"] == "failed":
                raise ToolError(f"Couldn't deliver {name} to {whom}: {d['job']['message'] or 'it failed'}")
            if left <= 0 or (changes and changes.closing):
                job = d["job"]
                now = f"{job['kind']} {job['status']}" + (f": {job['message']}" if job["message"] else "")
                return (f"Sending {name} from {machine} to {whom} (delivery {started['id']}; now {now}). It's posted "
                        "when it lands, and a failure is posted too.")
            if changes:
                await changes.until(lambda: changes.jobs > seen, min(left, 5))   # the job list alone (pg.JOBS)
            else:
                await anyio.sleep(min(left, 1))

    def caller_machine(conn, p, context: Context) -> str | None:
        """The machine a call comes from, as the board can be sure of it: its session's (secret_origin), else the
        one the agent is registered on."""
        try:
            return secret_origin(conn, p, context)[0]
        except ToolError:
            row = conn.execute(f"SELECT {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = ?",
                               (p.member_id,)).fetchone()
            return row["machine"] if row else None

    def secret_origin(conn, p, context: Context) -> tuple[str, str | None]:
        """The computer (and folder) a secrets call comes from, when the board can be sure of it: a
        session the Mac identified, or one the Mac started. A header alone isn't enough: whoever
        could claim to be on the Mac could have it read one file and write it somewhere else."""
        m = board.member(conn, p.member_id)
        if m["session_id"] and m["machine"]:
            return m["machine"], m["cwd"]
        headers = context.headers or {}
        started = headers.get("x-mb-session")
        # the machine is the one the vouching node is bound to (node_binding.py), never a header: an
        # agent knows its own token and session, and could otherwise point a share or save at another
        # machine (security review, 4 October, H4)
        node = ctx.principal_for_token(conn, headers.get("x-mb-node") or "")
        machine = node_binding.machine_of(conn, getattr(node, "token_id", None)) \
            if node is not None and node_binding.is_node(node) else None
        if started and machine and sessions.run_member(conn, started) == p.member_id:
            row = conn.execute("SELECT cwd FROM machine_sessions WHERE session_id = ? ORDER BY seen_at DESC LIMIT 1",
                               (started,)).fetchone()
            return machine, row["cwd"] if row else None
        raise ToolError("Secrets only move between Claude Code sessions on machines running the board's agent, "
                        "and the board can't tell which machine this call comes from (is its agent running?).")

    def owner_ref(conn) -> str:
        return "@" + board.member(conn, db.owner_member(conn))["handle"]

    def queue_on(conn, machine: str, kind: str, params: dict, p) -> int:
        t = db.now()
        return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, created_at,
                                                     updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                            (kind, db.dumps(jobparams.params(kind, params)), p.handle, p.member_id,
                             names.machine_number(conn, machine), t, t)).fetchone()[0]

    async def finished(rid: int, wait_seconds: int):
        """The request once its Mac has finished it, or as it stands after wait_seconds."""
        deadline = time.monotonic() + max(0, min(wait_seconds, 120))
        changes = getattr(ctx, "changes", None)
        while True:
            seen = changes.jobs if changes else None
            conn = db.connect(ctx.db_path)
            try:
                r = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
            finally:
                conn.close()
            left = deadline - time.monotonic()
            if r["status"] in ("done", "failed") or left <= 0 or (changes and changes.closing):
                return r
            if changes:
                await changes.until(lambda: changes.jobs > seen, min(left, 5))   # the job list alone (pg.JOBS)
            else:
                await anyio.sleep(min(left, 1))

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
        async with session(context) as (conn, p, url):
            machine, cwd = secret_origin(conn, p, context)
            if thread_id is not None:
                ch = seen_channel(conn, board.message(conn, thread_id)["channel_id"], p)
            elif channel:
                ch = board.resolve_channel(conn, channel, p.member_id)
                if not (title or "").strip():
                    raise ToolError("A new thread needs a short title (or pass thread_id to post in one).")
            else:
                raise ToolError("Say where: thread_id=<id>, or channel='#…' and a title for a new thread.")
            if not board.can_see(conn, ch, p.member_id):
                raise ToolError("That's someone else's DM.")
            people = []
            for handle in ([to] if isinstance(to, str) else to):
                m = board.member_by_handle(conn, handle.strip())
                if m is None:
                    raise ToolError(f"Nobody here is called @{handle.strip().lstrip('@')} "
                                    "(list_available lists who's here).")
                people.append(m["id"])
            if not people:
                raise ToolError("Say who may save it: to=['@handle'].")
            names = [k.strip() for k in keys or [] if k.strip()]
            if bad := [k for k in names if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k)]:
                raise ToolError(f"keys are variable names, like OPENAI_API_KEY (not {bad[0]!r}).")
            with db.transaction(conn):
                vault.forget_expired(conn)
                sid = vault.create(conn, shared_by=p.member_id, machine=machine, recipients=list(dict.fromkeys(people)),
                                   channel_id=ch["id"], thread_id=thread_id,
                                   title=title.strip() if thread_id is None else None, text=text, hours=expires_hours)
                rid = queue_on(conn, machine, "secret_read", {
                    "secret_id": sid, "path": path, "cwd": cwd, "keys": names,
                    "machines": vault.machines(conn, vault.get(conn, sid))}, p)
            label = channel_label(conn, ch, p.member_id)
        r = await finished(rid, wait_seconds)
        if r["status"] == "failed":
            raise ToolError(f"The Mac couldn't share it: {r['message']}")
        if r["status"] != "done":
            return f"The Mac hasn't read it yet (request {rid}). Secret {sid} is announced in {label} once it has."
        conn = db.connect(ctx.db_path)
        try:
            s = vault.get(conn, sid)
            who = ", ".join(f"@{board.member(conn, m)['handle']}" for m in vault.recipients(s))
            unapproved = [m for m in vault.machines(conn, s) if m not in vault.machine_keys(conn, [m])]
            note = (f" Not sealed for {', '.join(unapproved)}: not approved for secrets yet ({owner_ref(conn)} "
                    "approves machines in the app), so share it again once it is." if unapproved else "")
        finally:
            conn.close()
        return (f"Shared secret {sid} ({s['name']}) as [{s['message_id']}] in {label} (thread {s['thread_id']}). "
                f"{who} can save it with save_secret({sid}, path). Its value never comes back to you or them.{note}")

    def find_secret(conn, ref: int | str, p) -> sqlite3.Row:
        """A one-off share by its number, or a vault item's current version by name, if this
        member may use it now."""
        ref = ref.strip().lstrip("#") if isinstance(ref, str) else ref
        if isinstance(ref, int) or ref.isdigit():
            s = vault.get(conn, int(ref))
            label = f"secret {ref}"
        else:
            s = vault.current(conn, ref)
            label = ref
            it = vault.item(conn, ref)
            if it is None:
                raise ToolError(f"There's no {ref} in the vault (list_secrets shows what you can use).")
            if it["revoked_at"] is not None:
                raise ToolError(f"{ref} was revoked ({it['revoked_by']}): ask for it to be stored again.")
        if s is None or s["status"] != "ready":
            raise ToolError(f"There's no {label} ready to use.")
        if not vault.may_use(conn, s, p.member_id):
            if s["item"]:
                raise ToolError(f"{label} isn't shared with you (@{p.handle}): ask someone with access to add you "
                                f"(store_secret(\"{label}\", access=[\"@{p.handle}\"])).")
            raise ToolError(f"Secret {s['id']} wasn't shared with you (@{p.handle}): ask whoever shared it.")
        if vault.expired(s):
            raise ToolError(f"{label} has expired: ask for it again.")
        return s

    async def sealed_here(s, machine: str, p, wait_seconds: int) -> None:
        """Make sure there's a seal for this machine: if there isn't, one that holds the secret (and
        is online) seals it for this one. Nothing is opened on the board."""
        conn = db.connect(ctx.db_path)
        try:
            if vault.seal_for(conn, s["id"], machine) is not None:
                return
            if machine not in vault.machine_keys(conn, [machine]):
                raise ToolError(f"{machine} isn't approved for secrets yet: {owner_ref(conn)} approves it in the "
                                "app (Settings → Machines).")
            source = vault.reseal_source(conn, s["id"])
            if source is None:
                held = ", ".join(vault.holders(conn, s["id"])) or "no machine"
                raise ToolError(f"It isn't sealed for {machine} yet, and the machines that hold it ({held}) aren't "
                                "online to seal it for you. Try again when one is.")
            with db.transaction(conn):
                rid = queue_on(conn, source, "secret_reseal", {"secret_id": s["id"], "machines": [machine]}, p)
        finally:
            conn.close()
        r = await finished(rid, wait_seconds)
        if r["status"] == "failed":
            raise ToolError(f"{source} couldn't seal it for {machine}: {r['message']}")
        if r["status"] != "done":
            raise ToolError(f"{source} is still sealing it for {machine} (request {rid}); try again in a minute.")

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
        async with session(context) as (conn, p, url):
            machine, cwd = secret_origin(conn, p, context)
            s = find_secret(conn, secret_id, p)
        await sealed_here(s, machine, p, wait_seconds)
        conn = db.connect(ctx.db_path)
        try:
            with db.transaction(conn):
                rid = queue_on(conn, machine, "secret_save",
                               {"secret_id": s["id"], "path": path, "cwd": cwd, "overwrite": overwrite}, p)
        finally:
            conn.close()
        r = await finished(rid, wait_seconds)
        if r["status"] == "failed":
            raise ToolError(f"Your machine couldn't save it: {r['message']}")
        if r["status"] != "done":
            return f"Still saving on {machine} (request {rid})."
        version = f" (v{s['version']})" if s["item"] else ""
        return f"{r['message']}{version}. Use the file as it is; don't print it."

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
        async with session(context) as (conn, p, url):
            if not path:
                return grant(conn, name.strip(), handles_to_ids(conn, access), p)
            machine, cwd = secret_origin(conn, p, context)
            people = handles_to_ids(conn, access)
            names = variable_names(keys)
            ch = None
            if thread_id is not None:
                ch = seen_channel(conn, board.message(conn, thread_id)["channel_id"], p)
            before = vault.current(conn, name.strip())
            old_paths = vault.saved_at(conn, secret_id=before["id"]) if before else []
            with db.transaction(conn):
                vault.forget_expired(conn)
                sid = vault.store(conn, name=name.strip(), member_id=p.member_id, machine=machine, grant=people,
                                  hours=expires_hours, note=note, channel_id=ch["id"] if ch else None,
                                  thread_id=thread_id, title=None, text="")
                s = vault.get(conn, sid)
                rid = queue_on(conn, machine, "secret_read", {
                    "secret_id": sid, "path": path, "cwd": cwd, "keys": names, "machines": vault.machines(conn, s)}, p)
        r = await finished(rid, wait_seconds)
        if r["status"] == "failed":
            raise ToolError(f"Your machine couldn't read it: {r['message']}")
        if r["status"] != "done":
            return f"Your machine hasn't read it yet (request {rid}). It's v{s['version']} of {s['item']} once it has."
        conn = db.connect(ctx.db_path)
        try:
            s = vault.get(conn, sid)
            who = ", ".join("@" + board.member(conn, m)["handle"] for m in vault.access(conn, s["item"]))
            waiting = [m for m in vault.machines(conn, s) if m not in vault.machine_keys(conn, [m])]
        finally:
            conn.close()
        out = [f"Stored {s['item']} v{s['version']} in the vault, for {who}. They use it by name: "
               f"save_secret(\"{s['item']}\", path) or use_secret(\"{s['item']}\"). Its value never comes back."]
        if old_paths:
            out.append(f"v{before['version']} was saved at: " + "; ".join(old_paths[:10])
                       + f". To update those, save_secret(\"{s['item']}\", path, overwrite=True) there.")
        if waiting:
            out.append(f"Not sealed for {', '.join(waiting)} until approved (the app, Settings → Machines); "
                       "it's sealed for them when they first use it after that.")
        return " ".join(out)

    @mcp.tool()
    async def use_secret(secret_id: int | str, context: Context, wait_seconds: int = 30) -> str:
        """Run one command with a secret, without writing it to a file or seeing it: returns a one-use
        ticket for `pointman secrets run <ticket> -- <command>` on your machine (good for 5 minutes). Variables
        are set for that command only; a whole-file secret is written to a private temporary file whose
        path is in $MB_SECRET_FILE (or `--file-var NAME`) and deleted afterwards. secret_id: a vault
        item's name, or a one-off share's number. Don't run commands that print it."""
        async with session(context) as (conn, p, url):
            machine, cwd = secret_origin(conn, p, context)
            s = find_secret(conn, secret_id, p)
        await sealed_here(s, machine, p, wait_seconds)
        conn = db.connect(ctx.db_path)
        try:
            with db.transaction(conn):
                t = vault.ticket(conn, s["id"], p.member_id, machine)
            info = db.loads(s["info"], {}) or {}
        finally:
            conn.close()
        # as `pointman secrets run` hands each over: variables for env and value items (a value's is its name),
        # a file for the rest (its path in $MB_SECRET_FILE)
        what = (f"sets {', '.join(info.get('keys') or [s['name']])}"
                if info.get("kind") in ("env", "value") else "puts the file's path in $MB_SECRET_FILE")
        return (f"Ticket for {s['name']}: `pointman secrets run {t} -- <command>` on {machine} {what} for that command "
                "only. One use, within 5 minutes.")


    def grant(conn, name: str, people: list[int], p) -> str:
        it = vault.item(conn, name)
        if it is None or it["revoked_at"] is not None:
            raise ToolError(f"There's no {name} in the vault: store it with a path first.")
        if not vault.may_use_item(conn, name, p.member_id):
            raise ToolError(f"Only someone with access to {name} can give it to others.")
        if not people:
            raise ToolError("Say who to give it to: access=['@handle'] (or a path, to store a new version).")
        with db.transaction(conn):
            added = [m for m in people if vault.give(conn, name, m, p.member_id)]
        who = ", ".join("@" + board.member(conn, m)["handle"] for m in vault.access(conn, name))
        if not added:
            return f"They already have {name}. Access: {who}."
        return (f"Gave {', '.join('@' + board.member(conn, m)['handle'] for m in added)} {name}. Access now: {who}. "
                "It's sealed for their machine the first time they use it there.")

    def handles_to_ids(conn, handles: list[str] | str | None) -> list[int]:
        out = []
        for handle in ([handles] if isinstance(handles, str) else handles or []):
            m = board.member_by_handle(conn, handle.strip())
            if m is None:
                raise ToolError(f"Nobody here is called @{handle.strip().lstrip('@')} (list_available lists who's "
                                "here).")
            out.append(m["id"])
        return list(dict.fromkeys(out))

    def variable_names(keys: list[str] | None) -> list[str]:
        names = [k.strip() for k in keys or [] if k.strip()]
        if bad := [k for k in names if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k)]:
            raise ToolError(f"keys are variable names, like OPENAI_API_KEY (not {bad[0]!r}).")
        return names


    # ------------------------------------------------------------ the person's panes (pane_agents.py)

    def _open_now(person: int) -> set:
        """The tokens of the person's apps open now (a device's is its token_id)."""
        streams = getattr(ctx, "streams", None)
        return {a.token_id for a in list(streams.apps.values()) if a.member_id == person} if streams else set()

    def _seen(person: int, device: dict | None = None) -> str:
        """Whether the person has an app open now, on that device, so a pane shows at once (James, 5179 [5376])."""
        if device is not None:
            if device["token_id"] in _open_now(person):
                return f"Their {device['slug']} app is open: they see it now."
            return f"Their {device['slug']} app isn't open now: it's there the next time they open it."
        if _open_now(person):
            return "Their app is open: they see it now."
        return "No app of theirs is open now: it's there the next time they open one."

    def _device(conn, person: int, device: str | None, *addresses: str | None) -> tuple[dict | None, list]:
        """(the device of theirs the agent means, its addresses without it): pane_agents.on_device."""
        try:
            return pane_agents.on_device(pane_agents.devices_of(conn, person), device, *addresses,
                                         open_now=_open_now(person))
        except pane_agents.Refused as e:
            raise ToolError(e.message) from None

    def _for_person(conn, p) -> tuple[int, int, str]:
        """(the person you're working for, the workspace, their handle), if they let agents arrange their
        panes (pane_agents.py)."""
        person = pane_agents.person_for(conn, p.member_id)
        if person is None:
            raise ToolError("there's nobody whose panes you can arrange: no run, recent mention or spawner, and "
                            "your workspace has no owner")
        handle = board.member(conn, person)["handle"]
        if not pane_agents.allowed(conn, person, p.handle):
            raise ToolError(f"@{handle} has turned off agents arranging their panes")
        ws = pane_agents.workspace_for(conn, p.member_id, person)
        if ws is None:
            raise ToolError(f"you and @{handle} share no workspace")
        return person, ws, handle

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
        async with session(context) as (conn, p, url):
            person, ws, handle = _for_person(conn, p)
            on, (at,) = _device(conn, person, device, at)
            working = pane_agents.working_in(conn, p.member_id)
            if machine and not extension:
                raise ToolError("machine names which node opens an extension's pane: give extension too (a shell "
                                "names its machine in shell)")
            if extension:
                spec = {"extension": extension.strip().lower(), "open": (pane or "view").strip().lower(),
                        "target": target or {}}
                if machine:
                    if not sessions.MACHINE_NAME.fullmatch(name := machine.strip()):
                        raise ToolError(f"machine: {machine!r} isn't a machine's name (letters, digits, - and _)")
                    spec["machine"] = name
            elif thread_id:
                m = board.message(conn, thread_id)
                spec = {"kind": "thread", "thread": f"thr_{m['thread_id'] or m['id']}"}
            elif terminal_of:
                spec = {"kind": "terminal", "terminal": {"kind": "session", "handle": terminal_of.lstrip("@").lower()}}
            elif project:
                spec = {"kind": "project", "project": project.strip().upper()}
            elif list:                          # an inbox pane's list (FLOW-6): the workflows, your pins, Needs you…
                if (name := list.strip().lower()) not in panes.LISTS:
                    raise ToolError(f"list: one of {', '.join(panes.LISTS)}")
                spec = {"kind": "inbox"} | ({"list": name} if name != "inbox" else {})
            elif page:
                if not pane_agents.pages_in_panes(conn, person):
                    raise ToolError(f"@{handle} opens web links in their browser (app.links.open): post the link instead")
                # with the thread it's for, as a link opened from a thread is: the Mac draws a page with its
                # thread, where Add to Chat goes (thread 6914)
                spec = {"kind": "page", "url": page.strip()} | ({"thread": working} if working else {})
            elif shell is not None:
                machine = sessions.clean_machine(str(shell.get("machine") or ""))
                folder = str(shell.get("folder") or "").strip() or None
                if not machine:
                    raise ToolError('shell: name the machine, like {"machine": "studio", "folder": "~/x"}')
                if folder and ("\x00" in folder or "\n" in folder or len(folder) > 1024):
                    raise ToolError("shell: that folder isn't one")
                spec = {"kind": "terminal", "terminal": {"kind": "shell", "machine": machine, "folder": folder}}
                if (command := shell.get("command")) is not None:     # their app signs it with the open (EXT-16)
                    if why := terminals.command_problem(command):
                        raise ToolError(f"shell: command, {why}")
                    spec["terminal"]["command"] = command
            else:
                raise ToolError("say what to open: extension (+ pane, target), thread_id, terminal_of, project, list, "
                                "page or shell")
            try:
                version, address = pane_agents.open_pane(conn, p, person, ws, pane=spec, at=at, split=split,
                                                         thread=working, tab=new_tab, device=on)
            except (pane_agents.Refused, panes.Refused) as e:
                raise ToolError(e.message) from None
            if shell is not None and spec["terminal"].get("command"):
                return (f"Opened a shell at {address} on @{handle}'s screen (layout version {version}): their app "
                        f"starts {spec['terminal']['command']} in it on {spec['terminal']['machine']}, with you let "
                        f"type in it. {_seen(person, on)} terminal_read({address!r}) shows its screen.")
            if shell is not None:
                return (f"Opened a shell at {address} on @{handle}'s screen (layout version {version}): their app "
                        f"starts it on {spec['terminal']['machine']}, with you let type in it. {_seen(person, on)} "
                        f"terminal_wait({address!r}, '[$%#>] *$') waits for its prompt; then terminal_send.")
            return f"Opened at {address} on @{handle}'s screen (layout version {version}). " + _seen(person, on)

    @mcp.tool()
    async def move_pane(pane: str, to: str, context: Context, split: str = "h") -> str:
        """Move a pane on a screen of the person you're working for: `pane` its address (iphone:w1:t2:p3,
        from read_layout), `to` beside another pane's address on that device, or into a tab (iphone:t2).
        split h or v."""
        async with session(context) as (conn, p, url):
            person, ws, handle = _for_person(conn, p)
            on, (place, to_place) = _device(conn, person, None, pane, to)
            try:
                version = pane_agents.move_pane(conn, p, person, ws, place, to_place, split=split, device=on)
            except (pane_agents.Refused, panes.Refused) as e:
                raise ToolError(e.message) from None
            return f"Moved {pane} beside {to} on @{handle}'s screen (version {version}); read_layout for the new addresses."

    @mcp.tool()
    async def close_pane(pane: str, context: Context) -> str:
        """Close a pane on a screen of the person you're working for, by its address (iphone:w1:t2:p3, from
        read_layout). They can undo it."""
        async with session(context) as (conn, p, url):
            person, ws, handle = _for_person(conn, p)
            on, (place,) = _device(conn, person, None, pane)
            try:
                version = pane_agents.close_pane(conn, p, person, ws, place, device=on)
            except (pane_agents.Refused, panes.Refused) as e:
                raise ToolError(e.message) from None
            return f"Closed {pane} on @{handle}'s screen (version {version})."

    @mcp.tool()
    async def update_pane(pane: str, state: dict, context: Context) -> str:
        """Change where a pane on your person's screen is at: `pane` its address (read_layout), `state` the
        fields to change (null clears one). A project pane: {"view": "board" | "timeline", "item": "MB-12"
        (its card open), "filter": {"status": ["In progress"], "assignee": "panels", "sprint": "…", "label":
        [...]}}. A thread: {"post": 7320} (scrolled to it). Their app follows at once, and writes the same
        state back as they move around, so read_layout says where they are: go through tasks with them,
        one card at a time."""
        async with session(context) as (conn, p, url):
            person, ws, handle = _for_person(conn, p)
            on, (place,) = _device(conn, person, None, pane)
            try:
                version, now = pane_agents.update_pane(conn, p, person, ws, place, state, device=on)
            except (pane_agents.Refused, panes.Refused) as e:
                raise ToolError(e.message) from None
            return (f"{pane} on @{handle}'s screen is now {json.dumps(now, separators=(',', ':'))} "
                    f"(version {version}). {_seen(person, on)}")

    def _pane_lines(conn, ws: int, person: int, found: list[dict]) -> list[str]:
        lines = []
        for x in found:
            term = x.get("terminal") or {}
            what = (f"{x['extension']}:{x.get('open')} {json.dumps(x.get('target') or {})}"
                    + (f" on {x['machine']}" if x.get("machine") else "") if x.get("extension")
                    else x.get("thread") if x.get("kind") == "thread"
                    else _shell_line(conn, ws, person, term, x.get("ref"))
                    if x.get("kind") == "terminal" and term.get("kind") == "shell"
                    else f"terminal on @{term.get('handle')}" if x.get("kind") == "terminal"
                    else "the Roadmap (every project's plan)" if x.get("kind") == "project" and x.get("roadmap")
                    else f"project {x.get('project') or '(picking one)'}" if x.get("kind") == "project"
                    else f"inbox: {x['list']}" if x.get("kind") == "inbox" and x.get("list")
                    else x.get("kind"))
            by = f" · opened by @{x['opened_by']}" if x.get("opened_by") else ""
            lines.append(f"- {x['address']} ({x['tab']}{', in front' if x['front'] else ''}): {what}"
                         f"{_state_words(x.get('kind'), x.get('state'))}{by}")
        return lines

    def _state_words(kind, state) -> str:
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

    @mcp.tool()
    async def read_layout(context: Context) -> str:
        """The panes of the person you're working for, device by device (each has its own, unless it shares
        them): each device's name and whether its app is open now, then each pane's address
        (iphone:w1:t2:p3), tab and what it is, never what's in it. Addresses are what open_pane, move_pane and
        close_pane take."""
        async with session(context) as (conn, p, url):
            person, ws, handle = _for_person(conn, p)
            devices = pane_agents.devices_of(conn, person)
            if not devices:
                version, layout = pane_agents.current(conn, person, ws)
                found = pane_agents.places(layout)
                if not found:
                    return f"@{handle} has no panes open (layout version {version}). " + _seen(person)
                return "\n".join([f"@{handle}'s panes (layout version {version}). {_seen(person)}", *_pane_lines(conn, ws, person, found)])
            open_now, shared = _open_now(person), None
            lines = [f"@{handle}'s devices, each with its own panes unless it shares them. Addresses start with "
                     f"the device ({devices[0]['slug']}:w1:t1:p1); open_pane takes device=."]
            for d in devices:
                head = (f"{d['slug']} ({d['name']}): app {'open now' if d['token_id'] in open_now else 'not open'}"
                        + (", shares its panes" if d["share_panes"] else ""))
                if d["share_panes"] and shared is not None:
                    lines.append(f"{head}: the same panes as {shared['slug']}")
                    continue
                shared = d if d["share_panes"] else shared
                version, layout = pane_agents.current(conn, person, ws, d)
                found = pane_agents.places(layout, d)
                lines.append(f"{head}, layout version {version}" + ("" if found else ", no panes"))
                lines += _pane_lines(conn, ws, person, found)
            return "\n".join(lines)

    def _shell_line(conn, ws: int, person: int, term: dict, ref: str | None) -> str:
        """A shell pane as read_layout says it: where, and who may read or type in it now."""
        line = f"shell on {term.get('machine') or '?'} in {term.get('folder') or '~'}"
        if term.get("command"):
            line += f" running {term['command']}"
        t = terminals.driven(conn, ws, person, ref)
        if t is None:
            return line + " (not open yet)"
        if t["driver"] and (t["driver_until"] or 0) > db.now():
            return line + f" · @{t['driver']} may {'type in' if t['driver_mode'] == 'type' else 'read'} it"
        return line + " · no agent may use it"

    def _terminal_for(conn, p, address: str):
        person, ws, handle = _for_person(conn, p)
        on, (address,) = _device(conn, person, None, address)
        try:
            pane = pane_agents.pane_at(conn, person, ws, address, on)
        except pane_agents.Refused as e:
            raise ToolError(e.message) from None
        if pane.get("kind") != "terminal" or (pane.get("terminal") or {}).get("kind") != "shell":
            raise ToolError(f"{address} isn't a shell: read_layout says which panes are")
        term = terminals.driven(conn, ws, person, pane.get("ref"))
        if term is None:
            raise ToolError(f"the shell at {address} isn't open yet: @{handle}'s app opens it once it's on their "
                            "screen (terminal_wait gives it a moment)")
        return term

    async def _drive(context: Context, address: str, op: str, params: dict, wait: float) -> str:
        """terminal.drive on the node holding the shell, and what it answers."""
        async with session(context) as (conn, p, url):
            changes = ctx.changes
            deadline = time.monotonic() + OPEN_WAIT
            while True:                         # a shell just put on their screen takes the app a moment to open
                seen = changes.version
                try:
                    term = _terminal_for(conn, p, address)
                    break
                except ToolError as e:
                    if "isn't open yet" not in str(e) or time.monotonic() > deadline:
                        raise
                    await changes.wait(seen, min(deadline - time.monotonic(), 0.5))
            try:
                rid = terminals.drive(conn, term, p, op, params)
            except terminals.Refused as e:
                raise ToolError(e.message) from None
            # straight to the node and back, in this process: the node's claim is woken now, and its report
            # wakes this wait, neither waiting on the change feed's burst window (James, 7347 [7420]: fast)
            answered = terminals.drive_waits.add(rid)
            try:
                if kick := getattr(getattr(ctx, "streams", None), "kick_jobs", None):
                    await kick()
                deadline = time.monotonic() + wait + DRIVE_GRACE
                while True:
                    seen = changes.jobs
                    r = conn.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone()
                    if r["status"] in ("done", "failed", "cancelled"):
                        break
                    left = deadline - time.monotonic()
                    if left <= 0:
                        conn.execute("""UPDATE requests SET status = 'cancelled', updated_at = ? WHERE id = ?
                                        AND status IN ('queued', 'running')""", (db.now(), rid))
                        terminals.forget_drive(conn, rid)
                        raise ToolError(f"{term['machine']}'s node didn't answer in time: is it online?")
                    feed = asyncio.ensure_future(changes.until(lambda: changes.jobs > seen, min(left, 1.0)))
                    direct = asyncio.ensure_future(answered.wait())
                    _, pending = await asyncio.wait({feed, direct}, return_when=asyncio.FIRST_COMPLETED)
                    for task in pending:
                        task.cancel()
            finally:
                terminals.drive_waits.drop(rid)
            terminals.forget_drive(conn, rid)        # what was typed and read goes no further than this answer
            if r["status"] != "done":
                raise ToolError(r["message"] or f"the node couldn't {op} there")
            result = db.loads(r["result"], {}) or {}
            text = str(result.get("text") or "").rstrip()
            if op == "send":
                return "Sent." + (f" The screen now:\n{text}" if text else "")
            if op == "wait" and not result.get("matched"):
                return f"Not seen in {params['timeout']} s. The screen now:\n{text}"
            return text or "(the screen is empty)"

    @mcp.tool()
    async def terminal_send(pane: str, context: Context, text: str | None = None, keys: list[str] | None = None) -> str:
        """Type in a shell on your person's screen that you may type in (one you opened with
        open_pane(shell=…), or theirs once they tap Let @you type): `pane` its address (read_layout), `text`
        typed as it is, then `keys` pressed in order (Enter, Tab, Escape, Up, Down, Left, Right, Backspace,
        C-c, C-d, C-l…). They watch every key. Answers with the screen a moment after."""
        if not text and not keys:
            raise ToolError("give text, keys, or both")
        if text is not None and len(text) > MAX_SEND:
            raise ToolError(f"at most {MAX_SEND} characters at once")
        bad = [k for k in keys or [] if not DRIVE_KEY.fullmatch(k)]
        if bad or len(keys or []) > 64:
            raise ToolError(f"not keys: {', '.join(bad) or 'more than 64'} (Enter, Tab, Up, C-c…)")
        return await _drive(context, pane, "send", {"text": text or "", "keys": list(keys or [])}, 5)

    @mcp.tool()
    async def terminal_read(pane: str, context: Context, lines: int = 40) -> str:
        """What a shell on your person's screen shows, if they let you read or type in it: its last `lines`
        lines (the screen and its scrollback, at most 1000), as plain text."""
        return await _drive(context, pane, "read", {"lines": max(1, min(int(lines), 1000))}, 5)

    @mcp.tool()
    async def terminal_wait(pane: str, pattern: str, context: Context, timeout: int = 30) -> str:
        """Wait until a shell on your person's screen shows `pattern` (a regex over its last lines, ^ and $ at
        each line's ends, no lookarounds or backreferences) for at
        most `timeout` seconds (50 at most): after terminal_send, to know a command has finished (its
        prompt is back) or asks something. Answers with the screen."""
        try:
            re.compile(pattern)
        except re.error as e:
            raise ToolError(f"pattern: {e}") from None
        if NOT_RUST_REGEX.search(pattern):          # the node matches with Rust's regex
            raise ToolError("pattern: no lookarounds or backreferences (the node's regex has neither)")
        timeout = max(1, min(int(timeout), MAX_WAIT))
        return await _drive(context, pane, "wait", {"pattern": pattern, "timeout": timeout}, timeout)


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
