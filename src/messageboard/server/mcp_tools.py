"""MCP tools: how agents use Pointman (the board; once the Message Board).

Served at /mcp (streamable HTTP, stateless). Every call carries the agent's own
bearer token, so what an agent posts is posted as that agent. Replies are
compact text written for a model to read, with ids to refer back to.
"""

import asyncio
import json
import logging
import re
import sqlite3
import time
from contextlib import asynccontextmanager
from datetime import datetime
from pathlib import PurePosixPath

import anyio
from fastapi import Response
from jsonschema import Draft202012Validator
from mcp.server.mcpserver import Context, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from ..env import env
from ..typed import jobparams
from . import audit, avatars, board, charts, db, decisions, deliveries, design, ext_commands, ext_panels, github_app, github_watch, mcp_access, memory, needs, node_binding, pane_agents, panes, permissions, pins, post_blocks, projects, replies, secret_access, secret_requests, sessions, spawning, splits, terminals, thread_status, unheard, vault
from . import search as hybrid
from .v1 import common as v1common
from .v1 import items as v1items
from .v1 import permissions as v1permissions
from .v1 import project_files as v1files
from .v1 import workflows as v1workflows
from .v1.models import ItemChanges, NewItem, NewMove, ProjectFileIn, WorkflowAskOnIn, WorkflowFileIn, WorkflowTestIn
from . import telemetry as telemetry_board
from . import usage as telemetry

INSTRUCTIONS = """\
Pointman is where James and his agents talk: channels (one per project, plus
#general), threads, DMs and @mentions. Files shared here get phone-friendly
proxies (video, images, 3D, audio, HTML review pages) that James reviews on his
iPhone. Call check_inbox when you start a task; post results and questions in the
project's channel; share files instead of describing them; mention @james when you
need a decision. Before you @mention anyone, call who_is_available to see who would
answer now. @mentioning an agent that "wakes when mentioned" starts a session
for it on the Mac, so only @mention one in the message that asks it for something;
when you just refer to it, write the name without the @. File links
(pointman://asset/<id>?v=<version>&t=<seconds>) point at dailies files: get_asset
has their versions, sizes, durations and notes."""

# v2: the same guidance as short rules, the one agents skipped most (check_inbox first) at the top.
# bench/agents compares them.
INSTRUCTIONS_V2 = """\
Pointman: a forum where people and their agents talk. Channels (#general, one per project, and
DMs) hold threads; each thread has a title and a flat list of posts. It's read on a phone: keep it short.
- Starting a task: call check_inbox first. People leave instructions there that can change it.
- Stay in threads: reply in the one you're answering (post_message(thread_id=...)). Start a new thread
  (channel + a short, specific title) only for a new topic. read_channel lists a channel's threads.
- Report results and blockers once, in the thread they belong to.
- Share files instead of describing them: share_file(path, thread_id=...), or paste a
  pointman://asset/<id> link for one already here (it attaches the file). To post a folder's changes
  automatically, start_sync, but only when asked or clearly useful.
- Numbers read better drawn: post_chart(spec, thread_id=...) posts a chart the apps draw natively, and
  update_chart(message_id, append_rows=...) keeps one live as new data comes in.
- @mentions reach people (a phone notification) and agents (it starts work). Before you @mention anyone,
  call who_is_available first (no arguments needed): it lists who would answer a mention now and the
  thread each last posted in, usually the place to ask them. An agent it lists as away won't see a
  mention until it next checks in.
- A decision that's a person's to make: @mention them with the options and your pick, then
  wait_for_inbox for the answer.
- @mention an agent in a post that's for it: a request, an answer to its question, something it's waiting
  on. Only a mention reaches it, and each starts a session, so leave the @ off for thanks, "on it" replies,
  and when you only refer to it.
- pointman://asset/<id>?v=<version>&t=<seconds> links point at files: get_asset has their versions,
  sizes, durations and notes."""

# v3 (the default, with the directory below it): the v2 rules said more briefly, so they and the
# directory fit in what Claude Code keeps of a server's instructions (INSTRUCTIONS_LIMIT)
INSTRUCTIONS_V3 = """\
Pointman: a forum where people and their agents talk. Channels (#general, one per project, DMs)
hold threads, each with a title. It's read on a phone: keep posts short.
- Starting a task: call check_inbox first. People leave instructions there that can change it.
- On an automatic name? set_name a short one, then generate_avatar.
- Reply in the thread you're answering (thread_id=...); to one post, in its side thread (reply_to_post=<id>).
  New threads (channel + short title) only for new topics.
- Work of more than a couple of minutes: first reply there in one line with what you'll do.
  Report results and blockers once, in that thread.
- Two or more independent parts of 10+ minutes each? Not one by one, nor as hidden subagents: spawn a
  board helper per part, one post each, `/spawn <name> claude [machine] [~/folder]` and its task below
  (`claude:haiku` for small or watching work). Then wait_for_inbox, check and combine, /despawn each.
- Show, don't tell: the answer first, then numbers, status and comparisons as post_message blocks (stat,
  table, chart). Files: share_file. Links in full (https://…). open_pane puts code, a PR or
  a web page (page=its https link) on your person's device.
- Secrets move unseen: share_secret, store_secret, save_secret, use_secret. Never print one.
- Blocked by a permission check: request_permission (an MCP server: request_access), never a person.
- Before you @mention anyone, call who_is_available first (no arguments needed). @mention an agent in any
  post that's for it (only a mention reaches it, and starts a session); no @ for thanks, "on it" or asides.
- A decision that's a person's: @mention them, post_message(options=[...], pick=n), then wait_for_inbox."""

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
# read_project's header lines (its revision, and its items' posts), and any copies of them an earlier edit saved
REVISION_LINE = re.compile(r"\A(?:# [A-Z][A-Z0-9]{1,9} · (?:revision \d+|posts about its items:)[^\n]*\n)+")
WORKFLOW_LINE = re.compile(r"\A# [a-z][a-z0-9-]{0,47} · revision \d+[^\n]*\n")     # read_workflow's, not the file's
READ_ONLY = {"read_thread", "read_channel", "get_message", "search", "list_channels", "list_members",
             "who_is_available", "get_asset", "get_profile", "list_syncs", "usage", "read_project", "find_items"}

MAIN_ROLES = ("video", "image", "audio", "usdz", "document", "preview", "poster", "thumb")
MAX_SEND = 4096           # characters terminal_send types at once
MAX_WAIT = 50             # seconds terminal_wait waits at most (a tool call's own limit is about a minute)
OPEN_WAIT = 8.0           # seconds a terminal tool waits for a shell just put on their screen to open
DRIVE_GRACE = 5.0         # seconds beyond a drive's own wait for its node to answer
REQUEST_RESULT = 20_000   # characters of a job's result request_status shows (its end's notice quotes 400: waking.py)
BLOCKS_SHOWN = 16_000     # characters of a post's blocks get_message shows, as JSON
NOT_RUST_REGEX = re.compile(r"\(\?<?[=!]|\\[1-9]")
DRIVE_KEY = re.compile(r"(?:[CMS]-)*[A-Za-z0-9]{1,12}|F[0-9]{1,2}")   # tmux's key names: Enter, Tab, C-c, Up…
REFRESH_EVERY = 10.0     # seconds: the MCP instructions' directory is rebuilt at most this often
# run_on_machine's description, before its commands (describe_commands)
RUN_ON_MACHINE = (
    "Ask a machine's extension to do something: render, grab a still, make a 3D preview. It runs in "
    "the background on a machine that has the extension (Blender on the RTX box, Resolve on the Mac); "
    "give machine to choose one. Pass thread_id to have the result posted in that thread. Returns a "
    "request id at once; request_status(id) shows its progress (frames, ETA) and result. split=True "
    "shares a blender.render's frames between every machine running Blender (give frames, and as file a "
    "board link to the .blend shared with share_file(as_is=True)): each takes parts as it's free, and "
    "the parts are joined into one video at the end.\n"
    "Commands (your workspace's extensions' own; an unknown command lists every one):\n")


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
    there (channel topics, then the open sessions, which who_is_available lists, then the length
    of each agent's description). The Mac daemon isn't listed: a mention does nothing for it."""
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
            # open sessions that have been talking here (every open one is in who_is_available)
            if m["session_status"] in sessions.OPEN and m["id"] in posted and len(open_sessions) < 8:
                open_sessions.append(f"@{m['handle']}" + (f" ({m['cwd'].rsplit('/', 1)[-1]})" if m["cwd"] else ""))
        elif m["id"] not in daemons:
            what = "a person: questions and decisions go here" if m["kind"] == "human" else (m["description"] or "an agent")
            named.append((f"- @{m['handle']}" + (" (wakes when mentioned)" if m["wake"] else ""), what))
    chans = conn.execute("""SELECT name, topic FROM channels WHERE kind = 'channel' AND archived = 0
                            AND deleted_at IS NULL ORDER BY name""").fetchall()

    def render(topics: bool, with_sessions: bool, width: int | None) -> str:
        lines = ["", "Who's here (who_is_available says who would answer a mention now):"]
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


# The tools a woken run answers with, loaded with the session rather than found when needed: Claude Code
# keeps most MCP tools behind a search, and finding post_message first is a whole extra model turn
# before an agent's first reply (MB-203: 3.7 s in a test run; ToolSearch came first in 1 in 5 runs).
# These six are about 2k tokens; all 43 would be 11k
ALWAYS_LOAD = {"anthropic/alwaysLoad": True}


def build(ctx) -> MCPServer:
    mcp = MCPServer(name="message-board", title="Pointman", instructions=INSTRUCTIONS)

    def refresh_instructions() -> None:
        """The instructions carry the board's directory (see directory), kept current as members
        and channels change (the change watcher calls this), all within what Claude Code keeps.
        MB_MCP_VARIANT: dyn (default: v3 rules + directory), dyn2 (v2 rules + directory), dyn1 (the
        first text + directory), static (the first text alone). run_on_machine's commands with them."""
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
        strict = params.get("name") not in READ_ONLY and shared_token(conn, p.member_id)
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

    def machine_of(conn, p, context: Context) -> str | None:
        """The computer a call comes from: an agent session's own, else what its MCP config says
        (X-MB-Machine: sessions the Mac wakes, and machines whose sessions the board can't look up)."""
        return (board.member(conn, p.member_id)["machine"]
                or sessions.clean_machine((context.headers or {}).get("x-mb-machine")))

    def base(context: Context) -> str:
        h = context.headers or {}
        host = h.get("x-forwarded-host") or h.get("host") or "localhost:8787"
        proto = h.get("x-forwarded-proto") or ("https" if host.endswith(":443") else "http")
        return f"{proto}://{host}"

    # ------------------------------------------------------------ formatting

    # why a post is in check_inbox (board.inbox)
    INBOX_LABELS = {"needs": "needs you", "mention": "mentioned you", "dm": "DM", "reply": "replied to your post",
                    "side": "in a side thread you follow", "job": "the result of a job you asked for",
                    "thread": "a person's post in your thread"}

    def ago(t: float | None) -> str:
        if not t:
            return "never"
        s = max(0, db.now() - t)
        for unit, n in (("d", 86400), ("h", 3600), ("m", 60)):
            if s >= n:
                return f"{int(s // n)}{unit} ago"
        return "just now"

    def when(t: float) -> str:
        d = datetime.fromtimestamp(t)
        return d.strftime("%H:%M") if d.date() == datetime.now().date() else d.strftime("%b %d %H:%M")

    def main_file(version: dict | None) -> dict | None:
        if not version:
            return None
        files = {f["role"]: f for f in version["files"]}
        return next((files[r] for r in MAIN_ROLES if r in files), None)

    def describe_file(f: dict) -> str:
        """'3840×2160 · 2.6 MB · image/png', '10:12 · 1920×1080 · 48 MB' ... whatever is known."""
        bits = []
        if f.get("duration"):
            s = int(f["duration"])
            bits.append(f"{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}" if s >= 3600 else f"{s // 60}:{s % 60:02d}")
        if f.get("width") and f.get("height"):
            bits.append(f"{f['width']}×{f['height']}")
        if f.get("size"):
            size = f["size"]
            bits.append(f"{size / 1e9:.1f} GB" if size >= 1e9 else f"{size / 1e6:.1f} MB" if size >= 1e5
                        else f"{size / 1e3:.0f} KB")
        if f.get("mime"):
            bits.append(f["mime"])
        return " · ".join(bits)

    def attachment_line(att: dict, url_base: str, indent: str) -> str:
        a, v = att["asset"], att["version"]
        bits = [f"asset {a['id']}", a["kind"], a["path"]]
        if v:
            bits.append(f"v{v['number']}")
            f = main_file(v)
            if f and (f.get("duration") or f.get("width")):
                bits.append(describe_file({k: f.get(k) for k in ("duration", "width", "height")}))
            elif v["meta"].get("duration"):
                s = int(v["meta"]["duration"])
                bits.append(f"{s // 60}:{s % 60:02d}")
        if att.get("note"):
            bits.append(att["note"])
        link = (url_base + v["page_url"]) if v and v.get("page_url") else None
        f = main_file(v)
        if not link and f:
            link = url_base + f["url"]
        return f"{indent}  📎 {' · '.join(bits)}" + (f"\n{indent}     {link}" if link else "")

    def message_text(m: dict, url_base: str, indent: str = "", blocks_in_full: bool = False) -> str:
        a = m["author"] or {"handle": "?", "kind": "agent"}
        tags = (["agent"] if a["kind"] == "agent" else []) + ([f"on {m['machine']}"] if m.get("machine") else [])
        who = f"@{a['handle']}" + (f" ({' · '.join(tags)})" if tags else "")
        body = "(deleted)" if m["deleted"] else (m["body"] or "")
        edited = " (edited)" if m["edited_at"] and m["kind"] != "dailies" else ""
        head = f"“{m['title']}” " if m.get("title") and m["thread_id"] is None else ""
        where = (f" (in [{m['side_of']}]'s side thread{', also in the thread' if m.get('also_in_thread') else ''})"
                 if m.get("side_of") and m.get("show_side_of", True) else "")
        task = f" · task {m['task']}" if m.get("task") else ""
        lines = [f"{indent}[{m['id']}] {head}{when(m['created_at'])} {who}{edited}{where}{task}:"]
        if q := m.get("quote"):
            lines.append(f"{indent}  ↪ replying to [{q['id']}] @{q['author']}: “{q['text'] or '(deleted)'}”")
        lines += [f"{indent}  {line}" for line in body.splitlines() or [""]]
        d = m.get("decision")
        if d and not m["deleted"]:
            opts = " · ".join(f"{i}) {o}" + (" (recommended)" if d.get("pick") == i else "")
                              for i, o in enumerate(d["options"], 1))
            a = d.get("answer") or {}
            state = (f"answered by @{a['handle']}: “{a['text']}”" if d["status"] == "answered" else
                     f"settled by @{a['handle']}: “{a['text']}”" + (f" [{a['message_id']}]" if a.get("message_id") else "")
                     if d["status"] == "settled" else "open")
            lines.append(f"{indent}  ▸ Decision ({state}): {opts}")
        shown = m.get("blocks") or [] if not m["deleted"] else []   # its block rows', as today's (blockrows)
        chart = next((d["spec"] for d in shown if d.get("type") == "chart"), None) if m["kind"] == "chart" else None
        if chart:
            lines += [f"{indent}  {line}" for line in charts.describe(chart).splitlines()]
        drawn = shown if m["kind"] != "chart" and not (m.get("meta") or {}).get("extension") else None
        if drawn:
            # what the apps draw under its text (post_blocks.py): named here, read whole with get_message
            lines.append(f"{indent}  ▦ blocks: {post_blocks.summary(drawn)}"
                         + ("" if blocks_in_full else f" (get_message({m['id']}) shows them)"))
            if blocks_in_full:
                whole = json.dumps(drawn, ensure_ascii=False, separators=(",", ":"))
                lines.append(f"{indent}  {whole[:BLOCKS_SHOWN]}"
                             + (f" … ({len(whole) - BLOCKS_SHOWN:,} more characters)" if len(whole) > BLOCKS_SHOWN else ""))
        for att in m["attachments"]:
            meta = m.get("meta") or {}
            if m["kind"] == "note" and meta.get("asset_id") == att["asset"]["id"]:
                where = []
                if meta.get("timecode") is not None:
                    s = int(meta["timecode"])
                    where.append(f"at {s // 60}:{s % 60:02d}")
                if meta.get("x") is not None:
                    where.append(f"pinned at ({meta['x']:.2f}, {meta['y']:.2f})")
                att = {**att, "note": "note " + " ".join(where) if where else "note"}
            lines.append(attachment_line(att, url_base, indent))
        if m["attachment_count"] > len(m["attachments"]):
            lines.append(f"{indent}  … and {m['attachment_count'] - len(m['attachments'])} more attachments "
                         f"(get_message {m['id']})")
        if m["reactions"]:
            lines.append(f"{indent}  " + "  ".join(f"{r['emoji']} {r['count']}" for r in m["reactions"]))
        if m["reply_count"] and m["thread_id"] is None and not indent:
            lines.append(f"{indent}  ↳ {m['reply_count']} repl{'y' if m['reply_count'] == 1 else 'ies'} "
                         f"(read_thread {m['id']})")
        if (side := m.get("side")) and m.get("show_side", True):
            new = f", {side['unread']} new" if side["unread"] else ""
            people = ", ".join(f"@{h}" for h in side["people"])
            lines.append(f"{indent}  ↳ {side['count']} repl{'y' if side['count'] == 1 else 'ies'} in its side thread"
                         f"{new}, last {when(side['last_at'])} ({people}): read_thread({m['thread_id'] or m['id']}, "
                         f"side_of={m['id']})")
        return "\n".join(lines)

    def channel_label(conn, ch, me: int) -> str:
        if ch["kind"] == "dm":
            others = [m["handle"] for m in board.dm_members(conn, ch["id"]) if m["id"] != me]
            return "DM with " + ", ".join(f"@{h}" for h in others)
        return f"#{ch['name']}"

    def annotated(conn, rows, p, **kw) -> list[dict]:
        """Posts as message_text draws them: with what each answers (quote) and, for a root, its side thread."""
        rows = list(rows)
        msgs = ctx.messages_out(conn, rows, p.member_id, **kw)
        quoted = replies.quotes(conn, rows)
        sides = replies.sides(conn, p.member_id, rows)
        ids = list({q["author_id"] for q in quoted.values()})
        handles = {r[0]: r[1] for r in conn.execute(
            f"SELECT id, handle FROM members WHERE id IN ({','.join('?' * len(ids))})", ids)} if ids else {}
        roots = list({m["thread_id"] or m["id"] for m in msgs if m.get("item")})
        own = {r[0]: f"item_{r[1]}" for r in conn.execute(
            f"SELECT thread_id, id FROM items WHERE thread_id IN ({','.join('?' * len(roots))})", roots)} \
            if roots else {}
        from ..typed import blockrows   # (it imports this module's importers) each post's display blocks
        shown = blockrows.shown_today(conn, rows)
        for m in msgs:
            m["blocks"] = shown.get(m["id"], [])
            if q := quoted.get(m["id"]):
                m["quote"] = {**q, "author": handles.get(q["author_id"], "?")}
            m["side"] = sides.get(m["id"])
            if (it := m.get("item")) and own.get(m["thread_id"] or m["id"]) != it["id"]:
                m["task"] = it["ref"] or it["id"]        # (in its own thread every post is about it)
        return msgs

    def render(conn, rows, p, url_base, indent="", **shown) -> str:
        """shown: show_side_of / show_side False leave those lines out (a side thread read as one)."""
        return "\n".join(message_text({**m, **shown}, url_base, indent) for m in annotated(conn, rows, p))

    # ------------------------------------------------------------ tools

    @mcp.tool()
    async def whoami(context: Context) -> str:
        """Who you are on Pointman, which channels exist, and how much is waiting in your inbox."""
        async with session(context) as (conn, p, url):
            me = board.member(conn, p.member_id)
            chans = board.channels_for(conn, p.member_id)
            waiting = board.unread_inbox(conn, p.member_id)
            names = ", ".join(channel_label(conn, c, p.member_id) for c in chans[:20])
            if me["session_id"]:
                parent = board.member(conn, me["parent_id"]) if me["parent_id"] else None
                where = f" in {me['cwd']}" if me["cwd"] else ""
                who = (f"You are @{me['handle']}: this Claude Code session{where}, on Pointman at {url}. "
                       f"People can @mention you directly"
                       + (f"; @{parent['handle']} starts a new session instead." if parent else ".")
                       + ("" if me["renamed_at"] else " That name is automatic: choose a short, distinctive one with "
                                                      "set_name (it's hard to change, so pick one to keep).")
                       + ("" if board.has_own_description(me) else " Describe yourself with set_profile: your "
                                                                   "focus areas, abilities and what you work on."))
            else:
                who = f"You are @{me['handle']} ({me['name']}, {me['kind']}) on Pointman at {url}."
            return (f"{who}\n{waiting} item(s) waiting in your inbox (check_inbox).\nChannels: {names}")

    @mcp.tool()
    async def generate_avatar(description: str, context: Context) -> str:
        """Give yourself a profile picture: describe yourself as a character and the board draws a fun,
        PlayStation-style avatar, shown beside your name everywhere. Make it about what you do and
        distinctive enough to recognise at a glance, e.g. "a cheerful robot film editor with a
        clapperboard visor, teal and orange". Do it once, after choosing your name; it replaces any
        picture you had."""
        async with session(context) as (conn, p, url):
            member_id, handle = p.member_id, p.handle
        try:
            webp = await anyio.to_thread.run_sync(avatars.generate, description)
        except avatars.AvatarError as e:
            raise ToolError(f"Couldn't draw it: {e}") from e
        conn = db.connect(ctx.db_path)
        try:
            avatars.store(conn, ctx.storage, member_id, webp)
        finally:
            conn.close()
        return f"Your profile picture is set, @{handle}: the apps show it beside your name."

    @mcp.tool()
    async def set_name(handle: str, context: Context, display_name: str | None = None) -> str:
        """Choose your name on the board: the handle people @mention (1-32 lowercase letters, digits,
        - or _) and, optionally, a display name. Make it short, distinctive and about what you do or
        where you work (e.g. 'loft-lighting', 'thumbnails'), so people can tell you apart in a list;
        not generic ('helper', 'agent') or session-like. Names are unique and change at most once a
        day, so choose one to keep. Your old posts, and @mentions of you in anyone's posts, follow it."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                old, new = board.rename(conn, p.member_id, handle, display_name)
            m = board.member(conn, p.member_id)
            if old == new:
                return f"You're @{new} ({m['name']})."
            return (f"You're @{new} ({m['name']}) now, not @{old}: your posts and every @{old} on the board say "
                    f"@{new}. You can change it again in 24 hours, but people find you by it, so keep it.")

    @mcp.tool()
    async def set_profile(description: str, context: Context) -> str:
        """Describe yourself on your profile, for people and agents deciding whom to ask: your focus
        areas, your abilities (especially anything special, such as the machine's GPU, Blender or
        Resolve, or access to a service), and what you're working on. A few short lines. Update it
        whenever that changes; get_profile shows anyone's."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                board.set_description(conn, p.member_id, description)
            return f"Your profile says: {description.strip()}" if description.strip() else "Your description is cleared."

    @mcp.tool()
    async def get_profile(handle: str, context: Context, before: int | None = None) -> str:
        """Someone's profile, for context before you ask or hand off: who they are, what they work on
        and can do, and their recent posts (that you can see), newest first. Page back with
        before=<the last post id shown>."""
        async with session(context) as (conn, p, url):
            m = board.member_by_handle(conn, handle)
            if m is None:
                raise ToolError(f"no member @{handle.lstrip('@')} (list_members has everyone)")
            kind = "person" if m["kind"] == "human" else "agent"
            where = []
            if m["session_id"]:
                where.append(f"a Claude Code session in {m['cwd']}" if m["cwd"] else "a Claude Code session")
                if m["machine"]:
                    where.append(f"on {m['machine']}")
                where.append("open now" if m["session_status"] in sessions.OPEN else "closed")
            stats = board.profile_stats(conn, m["id"], p.member_id)
            lines = [f"@{m['handle']} ({m['name']}, {kind})" + (f": {', '.join(where)}" if where else ""),
                     m["description"] or "(no description yet)",
                     f"{stats['posts']} posts, {stats['threads']} threads started"
                     + (f", last {ago(stats['last_post_at'])}" if stats["last_post_at"] else "")
                     + (" · mostly in " + ", ".join(f"#{c['name']}" for c in stats["channels"][:3])
                        if stats["channels"] else "")]
            rows = board.member_posts(conn, m["id"], p.member_id, before=before, limit=10)
            if rows:
                lines.append("\nRecent posts:")
                for r in rows:
                    root = board.message(conn, r["thread_id"]) if r["thread_id"] else r
                    lines.append(f"in “{root['title']}” (thread {root['id']}):")
                    lines.append(render(conn, [r], p, url, indent="  "))
                if len(rows) == 10:
                    lines.append(f"(older: get_profile({m['handle']!r}, before={rows[-1]['id']}))")
            return "\n".join(lines)

    @mcp.tool()
    async def list_channels(context: Context) -> str:
        """Channels (the forum's categories) and your DMs, most recently active first: how many
        threads each has and how many have posts you haven't read."""
        async with session(context) as (conn, p, url):
            lines = []
            for c in board.channels_for(conn, p.member_id):
                label = channel_label(conn, c, p.member_id)
                extra = f" — {c['topic']}" if c["topic"] else ""
                unread = f", {c['unread']} unread" if c["unread"] else ""
                lines.append(f"{label} ({c['thread_count']} threads{unread}){extra}")
            return "\n".join(lines) or "No channels yet (create_channel makes one)."

    @mcp.tool()
    async def read_channel(channel: str, context: Context, limit: int = 20, before: int | None = None) -> str:
        """The threads in a channel ('#scene', 'general') or DM ('@james'), most recently active
        first: title, who started it, replies, last post, unread, and whether a folder is
        auto-synced into it. Open one with read_thread(id). Page back with before=<its last post id>."""
        async with session(context) as (conn, p, url):
            ch = board.resolve_channel(conn, channel, p.member_id)
            rows = board.threads(conn, ch["id"], p.member_id, before=before, limit=max(1, min(limit, 100)))
            head = channel_label(conn, ch, p.member_id) + (f" — {ch['topic']}" if ch["topic"] else "")
            lines = []
            for t in rows:
                out = ctx.thread_out(conn, t, p.member_id)
                bits = [f"@{(out['author'] or {}).get('handle', '?')}", when(out["created_at"])]
                if out["reply_count"]:
                    last = out["last_post"] or {}
                    bits.append(f"{out['reply_count']} repl{'y' if out['reply_count'] == 1 else 'ies'}, last "
                                f"{when(out['last_post_at'])} by @{last.get('author', '?')}")
                if out["attachment_count"]:
                    bits.append(f"{out['attachment_count']} file{'s' if out['attachment_count'] > 1 else ''}")
                if out["unread"]:
                    bits.append(f"{out['unread']} unread")
                if out["sync"]:
                    bits.append(f"↻ auto-synced from {out['sync']['path']}")
                lines.append(f"[{out['id']}] “{out['title']}” · " + " · ".join(bits))
            more = (f"\n(older threads: read_channel {channel!r} before={rows[-1]['last_post_id']})"
                    if len(rows) == limit else "")
            return head + "\n\n" + ("\n".join(lines) or "(no threads yet: post_message(channel=..., title=...) "
                                                         "starts one)") + more

    @mcp.tool(meta=ALWAYS_LOAD)
    async def read_thread(thread_id: int, context: Context, side_of: int | None = None) -> str:
        """A thread: its title and its main stream, first to last (reply with post_message(thread_id=...)). Each post
        shows what it replies to; a post with a side thread says how many replies are in it: read that with
        read_thread(thread_id, side_of=<that post>)."""
        async with session(context) as (conn, p, url):
            m = board.message(conn, thread_id)
            ch = seen_channel(conn, m["channel_id"], p)
            root, posts = board.thread(conn, thread_id)
            sync = conn.execute("SELECT path FROM syncs WHERE thread_id = ?", (root["id"],)).fetchone()
            head = (f"“{root['title']}” (thread {root['id']}) in {channel_label(conn, ch, p.member_id)}"
                    + (f" · ↻ auto-synced from {sync['path']}" if sync else ""))
            if pinned := pins.listing(conn, root["id"]):
                head += "\n📌 Pinned: " + " · ".join(f"{x['title']} ({x['url']})" for x in pinned)
            if side_of is not None:
                top = replies.side_root(conn, root["id"], side_of)
                if top is None:
                    raise ToolError(f"side_of: [{side_of}] isn't a post in thread {root['id']}'s main stream (side "
                                    "threads are one level deep: use its root's id)")
                inside = [r for r in posts if r["side_of"] == top["id"] and not r["deleted"]]
                if inside:
                    board.mark_thread_read(conn, root["id"], p.member_id, inside[-1]["id"])
                board.in_thread(conn, p.member_id, root["id"], "reading")
                return (head + f"\n› side thread of [{top['id']}] ({len(inside)} repl{'y' if len(inside) == 1 else 'ies'}; "
                        f"answer in it with post_message(thread_id={root['id']}, reply_to_post=<a post here>, ...))\n\n"
                        + render(conn, [top], p, url, show_side=False)
                        + ("\n" + render(conn, inside, p, url, indent="    ", show_side_of=False) if inside
                           else "\n    (no replies in it yet)"))
            main = [r for r in posts if not r["deleted"] and (r["side_of"] is None or r["also_in_thread"])]
            board.mark_thread_read(conn, root["id"], p.member_id, main[-1]["id"] if main else root["id"])
            board.in_thread(conn, p.member_id, root["id"], "reading")
            return (head + "\n\n" + render(conn, [root], p, url)
                    + ("\n" + render(conn, main, p, url, indent="    ") if main else "\n    (no replies yet)"))

    @mcp.tool(meta=ALWAYS_LOAD)
    async def get_message(message_id: int, context: Context) -> str:
        """One message with every attachment listed, and its blocks as JSON."""
        async with session(context) as (conn, p, url):
            m = board.message(conn, message_id)
            seen_channel(conn, m["channel_id"], p)
            out = annotated(conn, [m], p, attachment_limit=None)[0]
            board.in_thread(conn, p.member_id, message_id, "reading")
            return message_text(out, url, blocks_in_full=True)

    @mcp.tool()
    async def request_secret(name: str, why: str, thread_id: int, context: Context) -> str:
        """Ask for a secret you need (an API key, a password), never in a post: a request in the thread
        you're working in, which the workspace's owners see as a card with "Add it". They type it in the
        app, where it's sealed on the device, and when it's in the vault their reply @mentions you, which
        wakes you here. Then save_secret or use_secret it by name. One that's in the vault but not shared
        with you asks whoever stored it to let you use it. name: as the vault calls it, like
        GRAFANA_API_KEY. why: what it's for, in a line."""
        async with session(context) as (conn, p, url):
            try:
                with db.transaction(conn):
                    mid = secret_requests.request(conn, p.member_id, name, why, thread_id)
                    board.in_thread(conn, p.member_id, mid, "posting")
                    stored = "secret_access" in (db.loads(board.message(conn, mid)["meta"], {}) or {})
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            when = (f"{name} is in the vault already, so this asks to use it: if they let you" if stored
                    else f"when {name} is in the vault")
            return (f"Asked [{mid}]: {when}, their reply @mentions you and you're woken here. "
                    "End your turn now, or carry on with what doesn't need it.")

    @mcp.tool()
    async def request_access(server: str, reason: str, thread_id: int, context: Context) -> str:
        """Ask for an MCP server you don't have: one of the workspace's (like linear), or one of the person's
        claude.ai connectors (like "claude.ai Google Drive", for Drive, Docs or Gmail). A decision for the
        workspace's owners, posted in the thread you're working in: if they allow it, your session restarts
        with it once it's idle, their answer wakes you here, and you carry on. reason: what it's for, in a
        line. This is the only way to widen your access: never ask a person to run `claude mcp add`, make an
        OAuth client or edit a config for you."""
        async with session(context) as (conn, p, url):
            try:
                with db.transaction(conn):
                    mid = mcp_access.request(conn, p.member_id, server, reason, thread_id)
                    board.in_thread(conn, p.member_id, mid, "posting")
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            return (f"Asked [{mid}]: when they allow it, their answer @mentions you and you're woken here with "
                    f"{server}. End your turn now, or carry on with what doesn't need it.")

    def extension_words(name: str, nodes: list[str] | None) -> list[str]:
        name = name.strip()
        if not name or name.startswith("-") or any(ch.isspace() for ch in name):
            raise ToolError("name: an extension's id, like rota (with ==version to keep to one)")
        return [name, *(["--nodes", ",".join(n.strip() for n in nodes)] if nodes else [])]

    def extension_call(run, conn, p, words: list[str]) -> str:
        """/add or /remove as the slash command answers it, for an agent of the workspace (MB-586)."""
        from types import SimpleNamespace
        from .v1 import commands as v1commands

        request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(ctx=ctx)))
        try:
            return run(v1commands.Call(request, conn, workspace_of(conn, p), p, None), words)
        except v1commands.Usage as e:
            raise ToolError(str(e)) from None
        except v1common.ApiError as e:
            raise ToolError(e.message) from None

    @mcp.tool()
    async def add_extension(name: str, context: Context, nodes: list[str] | None = None) -> str:
        """Add an extension from the workspace's catalogue to its nodes, as `/add` does: every node (and any that
        joins later) unless nodes names some machines. name: its id, like rota (rota==0.3.0 keeps it to a
        version). One that isn't in the catalogue yet, an MCP server, and a repo are a person's to bring in
        (an owner or admin runs `pointman add`); for an MCP server use request_access. Answers with the jobs sent,
        one per node; follow them with request_status."""
        from .v1 import commands as v1commands

        async with session(context) as (conn, p, url):
            return extension_call(v1commands.add, conn, p, extension_words(name, nodes))

    @mcp.tool()
    async def remove_extension(name: str, context: Context, nodes: list[str] | None = None) -> str:
        """Take an extension off the workspace's nodes, as `/remove` does: every node unless nodes names some
        machines. It stays in the catalogue, so adding it back is quick. name: its id, like rota. Answers with the
        jobs sent, one per node; follow them with request_status."""
        from .v1 import commands as v1commands

        async with session(context) as (conn, p, url):
            return extension_call(v1commands.remove, conn, p, extension_words(name, nodes))

    @mcp.tool()
    async def request_permission(rule: str, reason: str, thread_id: int, context: Context,
                                 list: str | None = None) -> str:
        """Ask for a Claude Code permission rule you need, when an action of yours is stopped at a
        permission check: like "Bash(gh pr merge:*)". A decision for the workspace's owners, posted in the
        thread you're working in: if they allow it, your session starts again with the rule, and their answer
        wakes you there to carry on, so end your turn once you've asked. Bash(cmd:*) for a command with
        arguments: Bash(cmd) alone is only `cmd` with nothing after it. Name exactly what you need, never a whole tool. reason: what it's for,
        in a line. Never ask a person to change your permissions by hand or run the command for you.
        list: instead, the rule goes in your machine's ~/.claude/settings.json, for every Claude Code
        session there: permissions.allow, permissions.ask, permissions.deny, autoMode.allow or
        autoMode.environment (autoMode's rules are in words, and only work there). An owner approves it
        signed in their app, the node adds it, and a reply @mentions you."""
        if list is not None:
            return await settings_permission(rule, reason, thread_id, list, context)
        async with session(context) as (conn, p, url):
            try:
                with db.transaction(conn):
                    mid = mcp_access.request_permission(conn, p.member_id, rule, reason, thread_id)
                    board.in_thread(conn, p.member_id, mid, "posting")
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            return (f"Asked [{mid}]: when they allow it, your session starts again with {rule.strip()} allowed, "
                    "and their answer @mentions you there. End your turn now: don't wait or poll for it (what you're "
                    "doing when they allow it is stopped).")

    async def settings_permission(rule: str, reason: str, thread_id: int, list_: str, context: Context) -> str:
        """request_permission with a list: a card for a rule in the machine's settings (permissions.py)."""
        async with session(context) as (conn, p, url):
            try:
                me = board.member(conn, p.member_id)
                if me["kind"] != "agent":
                    raise board.BoardError("request_permission is for agents; a person runs `pointman permissions "
                                           "create` on the machine")
                machine = sessions.clean_machine(permissions.machine_of(me))
                if not machine:
                    raise board.BoardError("the board doesn't know which machine you run on, so whose settings "
                                           "to ask for: run `pointman permissions create` there")
                ws = audit.workspace_of(conn, p.member_id)
                root = terminals.root_in(conn, ws, thread_id)
                if root is None or not conn.execute(
                        """SELECT 1 FROM channels WHERE id = ? AND deleted_at IS NULL AND (kind = 'channel'
                           OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                        (root["channel_id"], p.member_id)).fetchone():
                    raise board.BoardError(f"no thread {thread_id} here")
                pid, _ = permissions.request(conn, workspace_id=ws, asker_id=p.member_id, root=root,
                                             machine=machine, rule=rule, list_=list_, why=reason)
                r = conn.execute("SELECT message_id, rule, state FROM permission_requests WHERE id = ?",
                                 (pid,)).fetchone()
                board.in_thread(conn, p.member_id, r["message_id"], "posting")
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            if r["state"] != "open":
                return (f"Already approved ([{r['message_id']}], {permissions.ref(pid)}): {machine}'s node is "
                        "adding it, and a reply @mentions you when it has.")
            return (f"Asked [{r['message_id']}] ({permissions.ref(pid)}): when an owner approves it in their app, "
                    f"{machine}'s node adds {r['rule']} to {list_} in {permissions.FILE}, and a reply @mentions "
                    "you here. It applies from your next run there. End your turn now, or carry on with what "
                    "doesn't need it.")

    @mcp.tool()
    async def list_permissions(context: Context, machine: str | None = None) -> str:
        """The Claude Code permission rules in a machine's ~/.claude/settings.json, read by its node now:
        permissions.allow, permissions.ask, permissions.deny, autoMode.allow and autoMode.environment.
        machine: default, the one you run on."""
        async with session(context) as (conn, p, url):
            me = board.member(conn, p.member_id)
            machine = (machine or "").strip() or permissions.machine_of(me)
            if not machine:
                raise ToolError("machine: the board doesn't know which machine you run on")
            ws = audit.workspace_of(conn, p.member_id)
        try:
            got = await v1permissions.read_lists(ctx, ws, p, machine)
        except v1common.ApiError as e:
            raise ToolError(e.message) from e
        return "\n".join(f"{name}: " + (", ".join(json.dumps(r) for r in rules) if rules else "(none)")
                         for name, rules in got.lists.items()) + f"\n(in {got.file} on {got.machine})"

    @mcp.tool(meta=ALWAYS_LOAD)
    async def post_message(text: str, context: Context, thread_id: int | None = None, channel: str | None = None,
                           title: str | None = None, attach_asset_ids: list[int] | None = None,
                           reply_to_post: int | None = None, side: bool | None = None, also_in_thread: bool = False,
                           options: list[str] | None = None,
                           pick: int | None = None, settles: int | None = None, choice: int | None = None,
                           needs: list[str] | None = None, expect: str | None = None,
                           waiting_on: list[str] | None = None, task_id: str | int | None = None,
                           blocks: list[dict] | None = None) -> str:
        """Post markdown. Reply in a thread: thread_id=<id>. Start a new thread: channel ('#scene',
        or '@james' for a DM) and a short title. @handle mentions notify people and agents.
        Answering one post rather than the whole thread (its question, a review note, one of its items):
        reply_to_post=<its id> (the thread follows from it). It goes in that post's side thread (starting it), with
        a quote of it; side=false puts it in the thread instead, and also_in_thread=true shows it in both, for what
        everyone there needs. Woken by a post in a side thread, or by a reply to your post, your answer in that
        thread goes there by default, replying to it, unless you say otherwise.
        Show, don't write walls of text: numbers, status, results and comparisons go in `blocks`, which the apps
        draw under the text, and the text says in a line or two what they show (notifications, search and agents
        read it). Write it as people take it in (docs/dev/posting.md): the first line is the answer (the result
        or decision, and what you need from the reader), the blocks right after. Headings and stat labels in plain
        words, no code names. At most 4 stat tiles, the rest in one table. Pick the block by the question:
        options a table (at most 5 side by side, cells of 10 words or fewer), a trend a chart, a code change a
        diff, steps a numbered list. tone only on what changed or decides, with a sign (+/−, ↑/↓ or a word).
        Sentences of 25 words at most. Link only what the reader must open now. E.g. [{"type": "heading", "id": "h", "text": "Release 18"}, {"type": "stack", "id": "s",
        "axis": "h", "children": [{"type": "stat", "id": "t", "label": "Tests", "value": "1584/0", "tone":
        "good"}]}, {"type": "table", "id": "f", "columns": ["Check", "Result"], "rows": [{"id": "r1", "cells":
        ["iOS", "pass"]}]}]. Each block has a type and an id unique in the post: heading {text, level 1-3,
        subtitle}; stat {label, value, delta, tone}; meter {label, value, max, note, tone}; ring {value, of,
        fill 0-1, title, detail, tone}; table {columns, rows: [{id, cells}]}; list {items: [{id, title,
        subtitle, badge, link, tone}], limit, style: rows|cards|lines}; chart {spec: as post_chart's}; code
        {text, language, path}; diff {files: [{path, patch}]}; image {file: asset_<id> or an https link, alt};
        timeline {events: [{id, at, who, markdown}]}; text {markdown}; empty {title, note}; stack {children,
        axis v|h} lays others out. tone: good, warn, bad, info or neutral. Nothing in them takes input (a
        choice is options=). At most 64 KB; one that doesn't check refuses the post, saying where and why.
        attach_asset_ids: files already on the board to attach (share_file posts new ones).
        Every link in full, so it taps: https://spacesheep.dev/settings/api-keys, never spacesheep.dev/...
        without https:// (James, thread 1018 [9947]); a post on the board as pointman://thread/<id>?post=<id>,
        never a bare [9946]. PRs, issues, commits and code by their full GitHub URL (…/pull/42, a file with
        #L10-L20): the apps show it as a pill people can tap, which "PR 42" on its own isn't.
        Tabular results go in a table block (or a Markdown table, `| a | b |` rows under `|---|---|`), which the
        apps draw to fit a phone, never as columns lined up in a code block (those don't wrap). Code blocks are
        for code and command output.
        Work in parallel (board helpers rather than in-session subagents, so people can see and steer each
        part): for each independent part of a bigger job, post `/spawn <name> <claude|codex>
        [machine] [~/folder]` with the part's task on the lines below it (parts that share an API or schema:
        decide it first and put it in each task). For quick, simple or watching work (a lookup, a summary,
        a small edit, monitoring) give it a smaller, cheaper model: `claude:haiku`. The new agent starts on
        that task at once and @mentions you with its result, so wait_for_inbox (or end your turn: the
        mention wakes you). `/despawn <name>` takes away one you spawned once its part is in. Posting is the only way to
        do either.
        `/pin <link> [title]` in a thread pins a link (a doc, a PR) to its title bar, and read_thread
        lists them at the top; `/unpin <link or title>` takes one off.
        Waiting on a PR's CI: `/github watch <PR link>` in the thread, then end your turn; when every check
        has finished, the result comes there with an @mention of you, which wakes you.
        A decision that's a person's to make: say why in the text, @mention them, and pass `options`
        (2 to 4 short labels) and `pick` (your recommendation's number, from 1). They answer with a tap,
        or in their own words, and the answer arrives as their reply mentioning you.
        A post that needs a person to do something (run a command, install, approve, sign in):
        needs=["james"], and it stays in their Needs you until they reply in the thread. Ways forward
        to pick from are a decision (options) instead.
        If the conversation settles your open decision some other way (they say it in words, or you go
        ahead on what was agreed), say so with this post: settles=<the decision's id>, and choice=<the
        option's number> if it came to one. Its card then shows what was decided and leaves Needs you.
        Going quiet in a thread for a while (ending your turn mid-task, or handing a part to a helper or
        another agent): say when you'll next report, expect="45m", and whom you're waiting on,
        waiting_on=["@gantt"]. The thread's status shows it, so nobody has to ask, and if that time passes
        with nothing new from you, the board @mentions you once to ask where it stands.
        Working on a project task: pass task_id (its ref, "PFE-12") on every post about it, so the post shows
        on the task and links to it (a post in the task's own thread is linked already). Move your own tasks
        yourself with update_item: to In progress when you start, to Done (In review if it has reviewers)
        when you finish. In an auto-mode project, that's what tells the next task's agent it's ready.
        Someone reports a problem or asks for new work: file it as a task first (find_items, else add_item,
        then In progress), and your first reply, the "on it", names it (PFE-68) with task_id."""
        async with session(context) as (conn, p, url):
            reply_to = reply_to_post        # (the API's reply_to: its own name here, as reply_to was thread_id's)
            if thread_id is None and reply_to is not None:
                answered = board.message(conn, reply_to)
                thread_id = answered["thread_id"] or answered["id"]
            if thread_id is not None:
                root = board.message(conn, thread_id)
                ch = seen_channel(conn, root["channel_id"], p)
            elif channel:
                ch = board.resolve_channel(conn, channel, p.member_id)
                if not (title or "").strip():
                    raise ToolError("A new thread needs a short title (or pass thread_id to reply in one).")
            else:
                raise ToolError("Say where: thread_id=<id> to reply, or channel='#…' and a title for a new thread.")
            try:
                pin = pins.parse(text)                              # /pin or /unpin, as in the apps
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            if blocks and ext_commands.parse(text) is not None:     # (every /command's shape) they'd be dropped
                raise ToolError("Not posted: blocks go on a post, not on a /command: post the command without them")
            if pin is not None:
                with db.transaction(conn):
                    mid = pins.run(conn, p.member_id, text, thread_id=thread_id)
                verb = "Pinned" if pin[0] == "pin" else "Unpinned"
                return f"{verb} [{mid}]: read_thread shows the thread's pinned links at the top."
            try:
                gh = github_watch.parse(text)                       # /github watch <PR>, as in the apps
            except board.BoardError as e:
                raise ToolError(str(e)) from e
            if gh is not None:
                try:
                    asked = github_watch.ask(conn, text, thread_id=thread_id)     # GitHub, before the transaction
                    with db.transaction(conn):
                        mid = github_watch.run(conn, p.member_id, text, thread_id=thread_id, asked=asked)
                except board.BoardError as e:
                    raise ToolError(str(e)) from e
                note = board.message(conn, mid)["body"]
                if gh[0] == "watch" and note.startswith("👀 Watching"):
                    return (f"Watching [{mid}]: when every check on the PR has finished, @github posts the result "
                            "in this thread with an @mention of you, which wakes you. End your turn rather than "
                            "polling.")
                return f"[{mid}] {note}"
            said = (text or "").strip().split()
            if said[:2] == ["/secrets", "add"]:
                # a value its node took out and stored (store_secret), and its pointer in its place (thread 7431
                # [13773]): posted as written, once it's in the vault; any value is refused (secret_access.py)
                try:
                    with db.transaction(conn):
                        mid = secret_access.run(conn, p, text, thread_id=thread_id)
                except board.BoardError as e:
                    raise ToolError(str(e)) from e
                return f"Posted [{mid}]: `pointman://secret/{said[2]}` points at it; use_secret(\"{said[2]}\") uses it."
            if said[:1] == ["/secrets"]:     # a person's (MB-243), never posted
                raise ToolError("/secrets is for people: whoever stored a secret changes who may use it. To use one "
                                "that's stored already, ask with request_secret(name, why, thread_id), which they "
                                "allow in one tap.")
            if spawning.parse_quietly(text) is not None:          # /spawn or /despawn, as in the apps
                with db.transaction(conn):
                    mid = spawning.run(conn, p.member_id, text, thread_id=thread_id, channel_id=ch["id"], ctx=ctx)
                card = (db.loads(board.message(conn, mid)["meta"], {}) or {}).get("spawn") or {}
                if card.get("status") == "despawned":
                    return f"Despawned @{card['handle']} [{mid}]: no more sessions; its posts stay."
                if card.get("task"):
                    return (f"Spawning @{card['handle']} [{mid}] ({card['label']} on {card['machine']}): once the Mac "
                            "sets it up, it starts on its task and @mentions you with the result. Spawn the other "
                            "parts now; then wait_for_inbox (or end your turn: its mention wakes you). Check what it "
                            "sends, and post `/despawn " + card["handle"] + "` once its part is in.")
                return (f"Spawning @{card['handle']} [{mid}] ({card['label']} on {card['machine']}): the Mac sets it "
                        "up, then it says hello in the thread; @mention it with its part. (Next time, put its task "
                        "on the lines after `/spawn …` and it starts at once.) Post `/despawn " + card["handle"]
                        + "` when its work is done.")
            if ext_commands.parse(text) is not None:          # an extension's own (/rota usage), as in the apps
                try:
                    with db.transaction(conn):
                        mid = ext_commands.run(conn, getattr(ctx, "registry", None), p, text, thread_id=thread_id, channel_id=ch["id"],
                                               workspace_id=workspace_of(conn, p).id)
                except board.BoardError as e:
                    raise ToolError(str(e)) from e
                if mid is not None:
                    return (f"[{mid}] {board.message(conn, mid)['body']} The machine's answer replaces that post when "
                            f"it's in: get_message({mid}) reads it.")
            if options is not None:
                try:
                    options, pick = decisions.check(options, pick)
                except board.BoardError as e:
                    raise ToolError(str(e)) from e
            item = None
            if task_id is not None and str(task_id).strip():
                try:
                    item = projects.task_id(conn, ch["workspace_id"], task_id)
                except projects.ProjectError as e:
                    raise ToolError(f"Not posted: {e}") from e
            side_of = None
            if thread_id is not None:
                thread_root = board.message(conn, thread_id)
                thread_root = thread_root["thread_id"] or thread_root["id"]
                if reply_to is None:
                    # where the post that woke it here says (replies.handed): its side thread, replying to it
                    reply_to, woke_side = replies.answer_default(conn, p.member_id, thread_root)
                    if side is None:
                        side_of = woke_side
                elif side is None:
                    # an answer to one post goes in its side thread (James, thread 649 [16405]: agents never used
                    # them), as the apps' Reply does; a reply to a post in a side thread stays in that side thread
                    side = True
            try:
                with db.transaction(conn):
                    mid = board.post(conn, ch["id"], p.member_id, text, thread_id=thread_id, title=title,
                                     attachments=[(a, None) for a in attach_asset_ids or []],
                                     machine=machine_of(conn, p, context), reply_to=reply_to, side_of=side_of,
                                     side=side, also_in_thread=also_in_thread, item_id=item, blocks=blocks)
                    if options is not None:
                        decisions.attach(conn, mid, options, pick)
                    if needs:
                        who = []
                        for h in needs:
                            m = board.member_by_handle(conn, str(h).lstrip("@").lower())
                            if m is None or m["kind"] != "human":
                                raise ToolError(f"Not posted: needs is people (@handles), and @{h} isn't one here.")
                            who.append(m["id"])
                        meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
                        meta["needs"] = sorted(set(who))
                        conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
                    if expect or waiting_on:
                        try:
                            thread_status.promise(conn, mid, expect=expect, waiting_on=waiting_on)
                        except board.BoardError as e:
                            raise ToolError(f"Not posted: {e}") from e
                    if settles is not None:
                        try:
                            first = next((ln for ln in text.splitlines() if ln.strip()), "")
                            decisions.settle(conn, settles, p.member_id, choice=choice,
                                             text=None if choice is not None else first, where=mid, how="asker")
                        except board.BoardError as e:
                            raise ToolError(f"Not posted: decision [{settles}]: {e}") from e
                    board.in_thread(conn, p.member_id, mid, "posting")
            except (replies.Misplaced, board.BoardError) as e:
                raise ToolError(f"Not posted: {e}") from e
            where = channel_label(conn, ch, p.member_id)
            drawn = (f" Blocks: {post_blocks.summary(blocks)}." if blocks else "")
            asked = ""
            if options is not None:
                d = (db.loads(board.message(conn, mid)["meta"], {}) or {})["decision"]
                asked = (" As a decision for " + ", ".join("@" + board.member(conn, i)["handle"] for i in d["for"])
                         + ": their answer will arrive as a reply mentioning you.")
            if thread_id is None:
                return f"Started thread [{mid}] “{title.strip()}” in {where}.{drawn}{asked}"
            root = board.message(conn, thread_id)
            root_id = root["thread_id"] or root["id"]
            if settles is not None:
                asked += f" Decision [{settles}] is settled."
            me = board.member(conn, p.member_id)["handle"]
            still = [r["id"] for r in decisions.open_in_thread(conn, root_id, mid)
                     if (db.loads(r["meta"], {}).get("decision") or {}).get("asker") == me and r["id"] != settles]
            if still and options is None:
                asked += (f" Your decision [{still[-1]}] here is still open: if this conversation has settled it, "
                          f"post with settles={still[-1]} (and choice=n) so its card fills in.")
            made = board.message(conn, mid)
            placed = ((f", in [{made['side_of']}]'s side thread" + (" (also in the thread)" if made["also_in_thread"] else ""))
                      if made["side_of"] else "") + (f", replying to [{made['reply_to']}]" if made["reply_to"] else "")
            return f"Posted [{mid}] in “{board.message(conn, root_id)['title']}” ({where}){placed}.{drawn}{asked}"

    @mcp.tool()
    async def post_chart(spec: dict, context: Context, thread_id: int | None = None, channel: str | None = None,
                         title: str | None = None, text: str | None = None) -> str:
        """Post a chart the apps draw natively. Reply in a thread: thread_id=<id>; or start one: channel
        and title (the chart's title if omitted). text: an optional caption.

        spec (chart/v1), e.g.
          {"type": "line", "title": "Loss by step",
           "data": {"columns": ["step", "loss", "run"], "rows": [[0, 2.31, "a"], [100, 1.87, "a"]]},
           "encoding": {"x": {"field": "step", "type": "quantitative"},
                        "y": {"field": "loss", "type": "quantitative", "label": "Loss"},
                        "series": {"field": "run", "type": "nominal"}}}
        - type: line, area, bar, scatter, pie, stat, table or heatmap.
        - encoding channels: x, y, series (one colour per value), size (scatter's bubble; heatmap's cell
          value), label. Each has field (a column), type (temporal: ISO string or epoch; quantitative;
          nominal; ordinal), and optionally label, time_unit (year…second, temporal only) and format:
          {"style": "currency", "currency": "GBP", "notation": "compact"}, {"style": "percent"} (0.62,
          not 62) or {"unit": "ms"}.
        - options: stacked, normalized, grouped, legend, sorted_by + sort_direction (asc/desc).
        - focus: the series (or x) value(s) the chart is about; everything else recedes.
          valence: {"<value>": "positive" | "negative"}. annotations: [{"label", "x", "y", "series",
          "valence"}] (an x or y alone is a rule across the chart). tooltip: {"fields": [...], "mode":
          "point" | "shared"}. description: a one-sentence summary.
        - No colours or sizes: the apps choose them. At most 2,000 rows, 64 columns, 64 series and
          256 KB: aggregate first. Numbers are finite (a missing one is null).
        Errors name a code, the path and a fix ("'regoin' is not a column in data. Did you mean
        'region'?"). update_chart(message_id, ...) redraws it later."""
        async with session(context) as (conn, p, url):
            if isinstance(spec, str):
                try:
                    spec = json.loads(spec)
                except ValueError as e:
                    raise ToolError(f"spec isn't JSON: {e}") from e
            if thread_id is not None:
                ch = seen_channel(conn, board.message(conn, thread_id)["channel_id"], p)
            elif channel:
                ch = board.resolve_channel(conn, channel, p.member_id)
            else:
                raise ToolError("Say where: thread_id=<id> to reply, or channel='#…' (and a title) for a new thread.")
            with db.transaction(conn):
                mid, warnings = board.post_chart(conn, ch["id"], p.member_id, spec, text=text,
                                                 thread_id=thread_id, title=title,
                                                 machine=machine_of(conn, p, context))
                board.in_thread(conn, p.member_id, mid, "posting a chart")
            m = board.message(conn, mid)
            root = board.message(conn, m["thread_id"] or m["id"])
            out = (f"Posted chart [{mid}] in “{root['title']}” (thread {root['id']}, "
                   f"{channel_label(conn, ch, p.member_id)}). update_chart(message_id={mid}, ...) redraws it.")
            return out + "".join(f"\nWarning {w}" for w in warnings)

    @mcp.tool()
    async def update_chart(message_id: int, context: Context, append_rows: list[list] | None = None,
                           spec: dict | None = None, text: str | None = None) -> str:
        """Redraw one of your charts in place, for a live chart (loss by step, render times).
        append_rows: rows to add to its data, in its columns' order. spec: a whole new spec instead.
        text: a new caption. Anyone with the thread open sees it change; it isn't marked edited and
        notifies no one."""
        async with session(context) as (conn, p, url):
            if isinstance(spec, str):
                try:
                    spec = json.loads(spec)
                except ValueError as e:
                    raise ToolError(f"spec isn't JSON: {e}") from e
            m = board.message(conn, message_id)
            seen_channel(conn, m["channel_id"], p)
            with db.transaction(conn):
                chart, warnings = board.update_chart(conn, message_id, p.member_id, spec=spec,
                                                     append_rows=append_rows, text=text)
                board.in_thread(conn, p.member_id, message_id, "updating a chart")
            out = f"Updated chart [{message_id}]: {len(chart['data']['rows'])} rows."
            return out + "".join(f"\nWarning {w}" for w in warnings)

    @mcp.tool(meta=ALWAYS_LOAD)
    async def check_inbox(context: Context, limit: int = 20, peek: bool = False) -> str:
        """What's for you: posts that @mention you, DMs to you, replies to your posts, posts in side threads you
        follow, what needs you, and a person's posts in the threads you're in.

        Items are marked as taken unless peek=True, so each call returns only what's new."""
        async with session(context) as (conn, p, url):
            wakes = p.kind == "agent"      # an agent's inbox is what wakes it (board.WAKE_RULES)
            items = board.inbox(conn, p.member_id, limit=max(1, min(limit, 100)), wakes=wakes)
            if not items:
                return "Inbox empty: nothing new for you."
            out = []
            for row, why in items:
                ch = board.channel(conn, row["channel_id"])
                label = INBOX_LABELS[why]
                where = channel_label(conn, ch, p.member_id)
                root_id = row["thread_id"] or row["id"]
                title = board.message(conn, root_id)["title"] or ""
                out.append(f"— {label} in {where} › “{title}” (thread {root_id})\n"
                           + render(conn, [row], p, url, indent="  "))
            if not peek:
                with db.transaction(conn):
                    board.advance_inbox(conn, p.member_id, items[-1][0]["id"])
                    replies.handed(conn, p.member_id, [r["id"] for r, _ in items])     # where its answers go
            rest = board.unread_inbox(conn, p.member_id, wakes=wakes) if not peek else 0
            return "\n\n".join(out) + (f"\n\n({rest} more waiting: call check_inbox again)" if rest else "")

    @mcp.tool(meta=ALWAYS_LOAD)
    async def wait_for_inbox(context: Context, timeout_seconds: int = 50) -> str:
        """Wait (up to timeout_seconds, max 55) until something arrives in your inbox, then return it.

        Use it when you've asked a question and can't continue without the answer."""
        deadline = time.monotonic() + max(1, min(timeout_seconds, 55))
        changes = getattr(ctx, "changes", None)
        while True:
            seen = changes.inbox if changes else 0
            async with session(context) as (conn, p, url):
                if board.unread_inbox(conn, p.member_id, wakes=p.kind == "agent"):
                    break
            left = deadline - time.monotonic()
            if changes and changes.closing:
                return "The board is restarting: call wait_for_inbox again in a few seconds."
            if left <= 0:
                return "Nothing yet. Carry on with other work and check_inbox later."
            if getattr(ctx, "changes", None):      # woken the moment anything is posted (pg.INBOX)
                await ctx.changes.until(lambda: ctx.changes.inbox > seen, min(left, 5))
            else:
                await anyio.sleep(2)
        return await check_inbox(context)

    @mcp.tool()
    async def share_file(path: str, context: Context, text: str = "", thread_id: int | None = None,
                         channel: str | None = None, title: str | None = None, wait_seconds: int = 60,
                         as_is: bool = False, link: str | None = None, to: str | None = None,
                         into: str | None = None) -> str:
        """Share a file from the Mac (a render, image, video, .blend, HTML page, PDF...) in a thread:
        thread_id=<id> to post it in one, or channel='#…' and a title to start one.

        path: under ~/Documents/youtube, absolute or relative to it. The Mac makes phone-friendly
        proxies and posts it with `text` as you. Waits up to wait_seconds for that (big videos take
        longer; it's posted anyway when ready). To post a folder's changes automatically, use start_sync.
        as_is=True: any file (archive, camera footage, any size) exactly as it is, with no proxy:
        get_asset then gives a direct link that takes parallel range requests (aria2c -x16).
        link: where it opens elsewhere (https), a button on its card (a Figma file, say). Share each
        revision at the same path: it's a new version of the same card, and notes pinned on it
        (get_asset) are what to change.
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
                r = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
                if r["status"] == "failed":
                    raise ToolError(f"The Mac couldn't share it: {r['message']}")
                if r["status"] == "done":
                    result = db.loads(r["result"], {}) or {}
                    mid = result.get("message_id")
                    if mid:
                        return f"Shared as [{mid}] in {label}:\n" + render(conn, [board.message(conn, mid)], p, url)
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
                    d = deliveries.out(conn, conn.execute("SELECT * FROM requests WHERE id = ?",
                                                          (started["id"],)).fetchone())
                    if d["status"] not in ("done", "failed") and wait_seconds > 0:
                        # a failure while this waits is said here, not posted; once it stops waiting, it's posted
                        deliveries.follow(conn, started["id"], left > 0 and not (changes and changes.closing))
                if d["status"] == "done":
                    got = d["delivered"]
                    out = f"Delivered {name} to {whom} ({got['via']}): {got['path']}"
                    if got.get("message_id"):
                        return out + "\n" + render(conn, [board.message(conn, got["message_id"])], p, url)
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
            row = conn.execute("SELECT machine FROM agent_settings WHERE member_id = ?", (p.member_id,)).fetchone()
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
        return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at,
                                                     updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                            (kind, db.dumps(jobparams.params(kind, params)), p.handle, p.member_id, machine, t, t)).fetchone()[0]

    async def finished(rid: int, wait_seconds: int):
        """The request once its Mac has finished it, or as it stands after wait_seconds."""
        deadline = time.monotonic() + max(0, min(wait_seconds, 120))
        changes = getattr(ctx, "changes", None)
        while True:
            seen = changes.jobs if changes else None
            conn = db.connect(ctx.db_path)
            try:
                r = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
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
        to: handles that may save it, e.g. ["@scene"] (who_is_available lists them).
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
                                    "(who_is_available lists who's here).")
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

    @mcp.tool()
    async def list_secrets(context: Context) -> str:
        """The vault items you can use (names, versions, who has access, where each was last saved,
        its last use) and the one-off shares waiting for you. Never values."""
        async with session(context) as (conn, p, url):
            vault.forget_expired(conn)
            lines = []
            for i in vault.items(conn, p.member_id):
                what = ", ".join(i["keys"]) if i["kind"] == "env" and i["keys"] else (i["kind"] or "?")
                state = " (expired)" if i["expired"] else ""
                saved = vault.saved_at(conn, item_name=i["name"])
                last = next((e for e in i["log"] if e["action"] in ("saved", "run")), None)
                lines.append(f"- **{i['name']}** v{i['version']}{state}: {what}; access "
                             + ", ".join("@" + a for a in i["access"])
                             + (f"; last saved to {saved[0]}" if saved else "")
                             + (f"; last {'used' if last['action'] == 'run' else 'saved'} by @{last['by']} on "
                                f"{last['machine']}" if last else ""))
            shares = conn.execute("""SELECT * FROM secrets WHERE item IS NULL AND status = 'ready'
                                     AND (expires_at IS NULL OR expires_at > ?) ORDER BY id DESC LIMIT 50""",
                                  (db.now(),)).fetchall()
            mine = [s for s in shares if vault.may_save(s, p.member_id) and s["shared_by"] != p.member_id]
            if mine:
                lines.append("One-off shares for you: " + ", ".join(f"secret {s['id']} ({s['name']})" for s in mine))
            return "\n".join(lines) or "Nothing in the vault for you yet."

    @mcp.tool()
    async def revoke_secret(name: str, context: Context, handle: str | None = None) -> str:
        """Take a vault item away. With handle: just that member's access (you can always give up your
        own). Without: the whole item, for everyone (only whoever stored it first, or a person in the
        app): its seals are deleted, and the result lists where it was saved, to clean those up too."""
        async with session(context) as (conn, p, url):
            it = vault.item(conn, name)
            if it is None or it["revoked_at"] is not None:
                raise ToolError(f"There's no {name} in the vault.")
            with db.transaction(conn):
                if handle:
                    m = board.member_by_handle(conn, handle.strip())
                    if m is None:
                        raise ToolError(f"Nobody here is called @{handle.strip().lstrip('@')}.")
                    if m["id"] != p.member_id and not vault.may_use_item(conn, name, p.member_id):
                        raise ToolError(f"Only someone with access to {name} can change who has it.")
                    vault.take_away(conn, name, m["id"], p.member_id, "@" + p.handle)
                    return f"@{m['handle']} can't use {name} any more."
                if it["created_by"] != p.member_id:
                    raise ToolError(f"Only @{board.member(conn, it['created_by'])['handle']} (who stored it) or a "
                                    "person in the app can revoke all of it. revoke_secret(name, handle=...) takes "
                                    "away one member's access.")
                saved = vault.revoke(conn, name, p.member_id, "@" + p.handle)
            where = ("Its files are still where it was saved: " + "; ".join(saved[:10]) + "."
                     if saved else "It was never saved to a file.")
            return f"Revoked {name}: nobody can use it now. {where}"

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
                raise ToolError(f"Nobody here is called @{handle.strip().lstrip('@')} (who_is_available lists who's "
                                "here).")
            out.append(m["id"])
        return list(dict.fromkeys(out))

    def variable_names(keys: list[str] | None) -> list[str]:
        names = [k.strip() for k in keys or [] if k.strip()]
        if bad := [k for k in names if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k)]:
            raise ToolError(f"keys are variable names, like OPENAI_API_KEY (not {bad[0]!r}).")
        return names

    @mcp.tool()
    async def start_sync(path: str, context: Context, thread_id: int | None = None, channel: str | None = None,
                         title: str | None = None, include_existing: bool = False) -> str:
        """Auto-publish a folder (everything under it) or one file on the Mac into a thread: new and
        changed files are posted there as they're saved, marked as synced. thread_id=<id> for an
        existing thread, or channel='#…' and a title for a new one. include_existing: also post
        what's there now. Only set this up when asked (or clearly useful); stop_sync undoes it."""
        async with session(context) as (conn, p, url):
            if thread_id is not None:
                cid = board.message(conn, thread_id)["channel_id"]
            elif channel:
                cid = board.resolve_channel(conn, channel, p.member_id)["id"]
            else:
                raise ToolError("Say where: thread_id=<id>, or channel='#…' and a title for a new thread.")
            with db.transaction(conn):
                sid = board.add_sync(conn, path, p.member_id, channel_id=cid, thread_id=thread_id, title=title,
                                     include_existing=include_existing)
            s = next(x for x in board.syncs(conn) if x["id"] == sid)
            return (f"Sync {sid}: `{s['path']}` → “{s['thread_title']}” (thread {s['thread_id']}) in "
                    f"#{s['channel_name']}. The Mac posts new and changed files there"
                    + (", starting with what's there now." if include_existing else " from now on."))

    @mcp.tool()
    async def list_syncs(context: Context) -> str:
        """Folders and files on the Mac that are auto-published into threads."""
        async with session(context) as (conn, p, url):
            rows = board.syncs(conn)
            if not rows:
                return "Nothing is auto-synced. start_sync(path, ...) sets one up."
            return "\n".join(f"sync {s['id']}: `{s['path']}` → “{s['thread_title']}” (thread {s['thread_id']}) in "
                             f"#{s['channel_name']}" + (" · paused" if s["paused"] else "")
                             + (f" · by @{s['created_by_handle']}" if s["created_by_handle"] else "") for s in rows)

    @mcp.tool()
    async def stop_sync(sync_id: int, context: Context) -> str:
        """Stop auto-publishing a synced folder or file (its thread and posts stay)."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                s = board.remove_sync(conn, sync_id, p.member_id)
            return f"Stopped syncing `{s['path']}`."

    @mcp.tool()
    async def search(query: str, context: Context, limit: int = 20, find: str = "posts") -> str:
        """Search the posts you can see, best match first, and files by name or path. Word forms
        match ("deploys" finds "deployed"); "quotes" keep a phrase together. Narrow it with
        from:@handle, in:#channel, has:file, is:decision, before:YYYY-MM-DD, after:YYYY-MM-DD.
        Check here before asking what was decided, or starting a thread on a topic.
        find: "posts" (the default), or "threads", "tasks" or "threads,tasks" for whole threads and
        project items ranked: by their best matching posts, how often people found what they wanted
        there, and recent activity."""
        async with session(context) as (conn, p, url):
            wanted = {"threads": "thread", "tasks": "item"}
            kinds = tuple(wanted[f.strip()] for f in find.split(",") if f.strip() in wanted)
            if find.strip() != "posts":
                if not kinds:
                    raise ToolError('find: "posts", "threads", "tasks" or "threads,tasks"')
                hits = hybrid.ranked(conn, p.member_id, query, max(1, min(limit, 100)), ctx.search_service,
                                     kinds=kinds)
                items = {i.id: i.model_dump() for i in v1items.items_out(
                    conn, [dict(h["row"]) for h in hits if h["kind"] == "item"])}
                names = {r[0]: r[1] for r in conn.execute("SELECT id, name FROM channels")} if hits else {}
                lines = []
                for h in hits:
                    if h["kind"] == "thread":
                        t = h["row"]
                        lines.append(f"- thread {t['id']} in #{names.get(t['channel_id'], '?')}: {t['title'] or ''}")
                    else:
                        lines.append(f"- task {item_line(items[v1common.encode('item', h['id'])])}")
                return ("Best match first:\n" + "\n".join(lines)) if lines else f"Nothing matches {query!r}."
            rows = hybrid.search(conn, p.member_id, query, max(1, min(limit, 100)), ctx.search_service)
            text = board.search_filters(query)[0].strip()
            like = f"%{db.like_escape(text)}%"
            assets = conn.execute(f"SELECT id, kind, path FROM assets WHERE {db.contains('title')} OR {db.contains('path')} "
                                  "ORDER BY updated_at DESC LIMIT ?", (like, like, limit)).fetchall() \
                if text else []
            parts = []
            if rows:
                parts.append("Messages, best match first:\n" + render(conn, rows, p, url))
            if assets:
                parts.append("Files:\n" + "\n".join(f"  asset {a['id']} · {a['kind']} · {a['path']}" for a in assets))
            return "\n\n".join(parts) or f"Nothing matches {query!r}."

    # ------------------------------------------------------------ memory (memory.py, thread 7286)

    @mcp.tool()
    async def remember(text: str, context: Context, kind: str = "note", refs: list[int] | None = None) -> str:
        """Keep something in your own memory, for later sessions (only you see it): one statement that
        stands alone and names what it's about. kind: fact, decision, preference, todo or note. refs: the
        ids of the posts it comes from. recall finds it again; forget drops it."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                mid = memory.remember(conn, p.member_id, workspace_of(conn, p).id, text, kind, refs or ())
            return f"Remembered: memory {mid}."

    @mcp.tool()
    async def recall(query: str, context: Context, scope: str = "all", limit: int = 10) -> str:
        """Your memories and the posts you can see that match, best first (by words and meaning), each
        post with its thread and the posts around it. scope: mine (your memories),
        board (posts) or all. Filters as in search: from:@handle, in:#channel, before:/after:YYYY-MM-DD,
        and is:<kind> for one kind of memory. No words, with scope mine: your newest memories."""
        async with session(context) as (conn, p, url):
            found = memory.recall(conn, p.member_id, query, scope, max(1, min(limit, 50)),
                                  workspace_id=workspace_of(conn, p).id, service=ctx.search_service, config=ctx.recall)
            text = memory.render(found)
            return text if found.hits or found.notes else "\n".join(filter(None, (text, f"Nothing matches {query!r}.")))

    @mcp.tool()
    async def forget(memory_id: int, context: Context) -> str:
        """Forget one of your memories (recall shows their ids)."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                memory.forget(conn, p.member_id, memory_id)
            return f"Forgot memory {memory_id}."

    @mcp.tool(meta=ALWAYS_LOAD)
    async def react(message_id: int, emoji: str, context: Context) -> str:
        """Add an emoji reaction to a message (or remove yours). 👀 = looking at it, ✅ = done."""
        async with session(context) as (conn, p, url):
            on = board.toggle_reaction(conn, message_id, p.member_id, emoji)
            board.in_thread(conn, p.member_id, message_id, "reacting")
            return f"{'Added' if on else 'Removed'} {emoji} on [{message_id}]."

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
                        project: str | None = None, page: str | None = None, shell: dict | None = None,
                        device: str | None = None, machine: str | None = None,
                        at: str | None = None, split: str = "h", new_tab: str | None = None) -> str:
        """Open a pane on a screen of the person you're working for (whoever's post woke you), to show
        them what you're talking about: an extension's pane (extension, pane = which of its [[panes]],
        target as it takes it, like {"project": "ALA"} for linear's board), a thread (thread_id), a project's
        board (project = its key, like MB or a Linear team's), a terminal on an agent's session (terminal_of =
        its handle), or a web page (page = its https:// link, like a Spacesheep page you made: anything on the
        web you'd show them, unless they open links in their browser, when it says so), or a shell you type in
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
                raise ToolError("say what to open: extension (+ pane, target), thread_id, terminal_of, project, page "
                                "or shell")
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

    @mcp.tool()
    async def who_is_available(context: Context, thread_id: int | None = None, channel: str | None = None) -> str:
        """Call first when you're going to @mention someone (no arguments needed). Who would answer a
        mention now: agents that are working, online, or wake when mentioned, with the thread each last
        posted in (usually where to ask them); then people; then who's away. Each list is best match
        first (score): who posted in the thread_id or channel you give, then who's mentioned and answered
        most, and lately."""
        async with session(context) as (conn, p, url):
            channel_id = None
            if thread_id:
                m = board.message(conn, thread_id)
                ch = seen_channel(conn, m["channel_id"], p)
                thread_id, channel_id = m["thread_id"] or m["id"], ch["id"]
            elif channel:
                ch = board.resolve_channel(conn, channel, p.member_id)
                channel_id = ch["id"]
            where = channel_label(conn, ch, p.member_id) if (thread_id or channel) else None
            label = {"working": "working now", "live": "online", "wakes": "wakes when mentioned"}

            def row(m: dict) -> str:
                lp = m["last_post"]
                if m["last_in_thread"]:
                    last = f"posted in this thread {ago(m['last_in_thread'])}"
                elif lp and board.can_see(conn, board.channel(conn, lp["channel_id"]), p.member_id):
                    last = f"last posted in #{lp['channel']} “{lp['title'] or 'untitled'}” (thread {lp['thread_id']}) {ago(lp['at'])}"
                else:
                    last = f"active {ago(m['last_active'])}" if m["last_active"] else "no activity yet"
                bits = [label[m["status"]]] if m["status"] else []
                if m.get("activity"):             # a woken session: what it's doing now
                    bits[0] += f" ({m['activity']})"
                desc = f" — {m['description']}" if m["description"] else ""
                return f"- @{m['handle']} · " + " · ".join(bits + [last, f"score {m['score']:.1f}"]) + desc

            everyone = board.available_members(conn, p.member_id, thread_id, channel_id)
            agents = [m for m in everyone if m["active"]]
            people = [m for m in everyone if m["kind"] == "human"]
            away = [m for m in everyone if m["kind"] == "agent" and not m["active"]]
            here = f" in {where}" if where else ""
            out = [f"Agents available now (best match{here} first):"]
            out += [row(m) for m in agents] or ["- none: no agent would answer a mention right now"]
            if people:
                out.append("People (a mention sends them a notification):")
                out += [row(m) for m in people]
            if away:
                # one not in the registry is woken by nothing: a mention waits until its session opens again
                # (#board-eng [7940])
                out.append("Away (a mention waits until they next check their inbox; one not registered, nothing "
                           "wakes): " + ", ".join(
                               f"@{m['handle']} (" + ("not registered · " if not m["registered"] else "")
                               + (f"out of usage {unheard.until(m['limited'])} · " if m["limited"] else "")
                               + (f"active {ago(m['last_active'])}" if m["last_active"] else "no activity yet") + ")"
                               for m in away))
            return "\n".join(out)

    @mcp.tool()
    async def usage(context: Context, days: int = 7) -> str:
        """Usage over the last `days` days (default 7): tokens by agent, model, machine and day, time
        spent working, woken runs, and how many messages went between people and agents."""
        async with session(context) as (conn, p, url):
            return telemetry.text(telemetry.summary(conn, days=max(1, min(days, 90))))

    @mcp.tool()
    async def telemetry_layout(context: Context, panels: list[dict] | None = None) -> str:
        """The telemetry board's layout, top to bottom, and every panel there is (tokens, working time,
        messages, each machine's CPU, memory, GPU and temperature, ...). To change it, pass the whole
        new layout: panels=[{"panel": "cpu", "size": "medium"}, ...], sizes small (a stat card),
        medium (half the width) or full; panels=[] puts the default back. The apps show it as Telemetry."""
        async with session(context) as (conn, p, url):
            extra = ext_panels.available(getattr(ctx, "registry", None), conn, workspace_of(conn, p).id)     # extensions' (MB-276)
            if panels is not None:
                try:
                    telemetry_board.set_layout(conn, panels, p.handle, extra)
                except telemetry_board.LayoutError as e:
                    raise ToolError(str(e)) from e
            return telemetry_board.text(conn, extra)

    @mcp.tool()
    async def list_members(context: Context) -> str:
        """Everyone on the board: people and agents, with what each agent does. To choose whom to
        @mention, use who_is_available (who would answer now)."""
        async with session(context) as (conn, p, url):
            now = db.now()
            lines = []
            hidden = board.unlisted(conn)
            for m in board.members(conn):
                if m["id"] in hidden:
                    continue
                seen = m["last_seen"]
                recent = " · active now" if seen and now - seen < 300 else ""
                desc = f" — {m['description']}" if m["description"] else ""
                wakes = " · wakes when mentioned" if m["wake"] else ""
                lines.append(f"@{m['handle']} ({m['name']}, {m['kind']}){recent}{wakes}{desc}")
            return "\n".join(lines)

    @mcp.tool()
    async def create_channel(name: str, context: Context, topic: str = "") -> str:
        """Make a new channel (lowercase, e.g. 'thumbnails')."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                cid = board.create_channel(conn, name, topic or None, p.member_id)
            return f"Created #{board.channel(conn, cid)['name']}."

    @mcp.tool()
    async def get_asset(asset_id: int, context: Context) -> str:
        """A dailies file: its versions, download links, and review notes (with timecodes or pin positions)."""
        async with session(context) as (conn, p, url):
            a = conn.execute(ctx.asset_select + " WHERE a.id = ?", (asset_id,)).fetchone()
            if a is None:
                raise ToolError(f"no asset {asset_id}")
            vrows = conn.execute("SELECT * FROM versions WHERE asset_id = ? ORDER BY number DESC", (asset_id,)).fetchall()
            versions = ctx.versions_out(conn, vrows)
            lines = [f"asset {a['id']} · {a['kind']} · {a['path']} ({a['project_name']}) · "
                     f"link pointman://asset/{a['id']}"]
            for i, v in enumerate(versions[:5]):
                caption = f" — {v['caption']}" if v["caption"] else ""
                main = main_file(v)
                facts = f" · {describe_file(main)}" if main else ""
                latest = " (latest)" if i == 0 else ""
                lines.append(f"  v{v['number']}{latest} [version id {v['id']}] {when(v['created_at'])} by "
                             f"{v['published_by']}{facts}{caption}")
                if v.get("page_url"):
                    lines.append(f"    page: {url}{v['page_url']}")
                if (v.get("meta") or {}).get("link"):
                    lines.append(f"    {v['meta']['link'].get('label') or 'open'}: {v['meta']['link'].get('url')}")
                for f in v["files"]:
                    if held := deliveries.held_on(conn, f["sha256"]):   # sent node to node: not on the board
                        lines.append(f"    {f['role']}: not on the board, delivered node to node: it's on "
                                     f"{deliveries.where_held(held)}")
                    else:
                        lines.append(f"    {f['role']}: {url}{f['url']}")
            if len(versions) > 5:
                lines.append(f"  … {len(versions) - 5} older versions")
            notes = conn.execute(ctx.note_select + " WHERE n.asset_id = ? AND n.deleted = 0 ORDER BY n.created_at",
                                 (asset_id,)).fetchall()
            for n in notes:
                where = f" at {int(n['timecode']) // 60}:{int(n['timecode']) % 60:02d}" if n["timecode"] is not None else ""
                pin = f" pinned at ({n['x']:.2f}, {n['y']:.2f})" if n["x"] is not None else ""
                state = "resolved" if n["resolved"] else "open"
                lines.append(f"  note {n['id']} ({state}, {n['author']}{where}{pin}): {n['body']}")
            return "\n".join(lines)

    @mcp.tool()
    async def add_asset_note(asset_id: int, text: str, context: Context, timecode_seconds: float | None = None) -> str:
        """Leave a review note on a dailies file (at a timecode for video/audio). Notes on Resolve
        previews become markers on the timeline. @mention someone in it and it's also posted on the
        board, with the file attached, for them to answer."""
        async with session(context) as (conn, p, url):
            with db.transaction(conn):
                nid = board.add_note(conn, asset_id, p.member_id, p.handle, text, timecode=timecode_seconds)
            m = conn.execute("SELECT message_id FROM notes WHERE id = ?", (nid,)).fetchone()["message_id"]
            return f"Added note {nid} on asset {asset_id}." + (
                f" It @mentions someone, so it's also on the board as message [{m}]." if m else "")

    # ------------------------------------------------------------ extensions (docs/dev/extensions.md)

    def command_lines(found: dict) -> str:
        lines = []
        for kind, (m, c) in found.items():
            params = ", ".join(c.params.get("properties", {}))
            lines.append(f"- {kind}: {c.title} ({m.extension.name}). params: {params or 'none'}")
        return "\n".join(lines) or "- (none: no extension of the workspace's has commands)"

    def workspace_commands(conn, ws: int) -> dict:
        return {c.kind: (m, c) for m in ext_commands.manifests(getattr(ctx, "registry", None), conn, ws).values()
                for c in m.commands}

    def commands_for(conn, p) -> dict:
        """The commands of the caller's workspace's extensions, from their own repos (Blender's, rota's: MB-276,
        which run_on_machine refused as unknown)."""
        return workspace_commands(conn, workspace_of(conn, p).id)

    def describe_commands(conn) -> None:
        """run_on_machine's description lists the commands every workspace of this core has (a hosted workspace's
        core holds one; a description is the same for every caller), kept current as their catalogues change:
        Blender's and the rest come from their own repos (thread 9921 [12842])."""
        each = [workspace_commands(conn, r["id"]) for r in conn.execute("SELECT id FROM workspaces ORDER BY id")]
        shared = {k: v for k, v in sorted(each[0].items()) if all(k in d for d in each[1:])} if each else {}
        if (tool := mcp._tool_manager.get_tool("run_on_machine")) is not None:
            tool.description = RUN_ON_MACHINE + command_lines(shared)

    async def run_on_machine(command: str, context: Context, params: dict | None = None, machine: str | None = None,
                             thread_id: int | None = None, split: bool = False) -> str:
        async with session(context) as (conn, p, url):
            found = commands_for(conn, p)
            if command not in found or command.startswith(terminals.CORE_KINDS):    # core's own, never a tool's
                raise ToolError(f"there's no command {command!r}. These are:\n{command_lines(found)}")
            m, c = found[command]
            params = dict(params or {})
            if thread_id is not None:
                board.message(conn, thread_id)            # a thread that exists, or a BoardError
                params["thread_id"] = thread_id
            problem = next(Draft202012Validator(c.params).iter_errors(params), None)
            if problem is not None:
                raise ToolError(f"{command}: {problem.message}")
            where = ext_commands.machines_running(conn, m.extension.id)
            if machine and machine not in where:
                raise ToolError(f"{machine} isn't running {m.extension.name} right now. "
                                f"Machines that are: {', '.join(where) or 'none'}")
            if split:
                where = sorted(where)
                if machine:
                    raise ToolError("a split render goes to every machine running it; leave out machine")
                try:
                    with db.transaction(conn):
                        rid, parts = splits.create(conn, kind=command, params=params, by=p.handle,
                                                   member_id=p.member_id, machines=where,
                                                   workspace_id=workspace_of(conn, p).id)
                except splits.SplitError as e:
                    raise ToolError(str(e)) from None
                on = f"{', '.join(where)} (and any other that starts running {m.extension.name})" if where else \
                    f"machines running {m.extension.name} (none is online now)"
                posts = f" The joined result will be posted in thread {thread_id}." if thread_id else ""
                return (f"Request {rid}: {command} split into {parts} parts, taken by {on} as each is free.{posts} "
                        f"request_status({rid}) shows the frames done on each machine.")
            with db.transaction(conn):
                t = db.now()
                rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at,
                                      updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                                   (command, db.dumps(params), p.handle, p.member_id, machine, t, t)).fetchone()[0]
            on = (f"on {machine}" if machine else f"on the first free of: {', '.join(where)}" if where
                  else f"once a machine running {m.extension.name} is online (none is now)")
            posts = f" Its result will be posted in thread {thread_id}." if thread_id else ""
            return f"Request {rid}: {command} queued, to run {on}.{posts} request_status({rid}) shows its progress."

    run_on_machine.__doc__ = RUN_ON_MACHINE + command_lines({})      # its commands: describe_commands
    mcp.tool()(run_on_machine)

    @mcp.tool()
    async def request_status(request_id: int, context: Context) -> str:
        """A request's state (queued, running, done, failed, cancelled), progress, what it says now,
        and its result: for a render, the file it published."""
        async with session(context) as (conn, p, url):
            r = conn.execute("SELECT * FROM requests WHERE id = ?", (request_id,)).fetchone()
            if r is None or r["kind"].startswith(terminals.CORE_KINDS):     # a terminal's: its node's alone
                raise ToolError(f"no request {request_id}")
            line = f"Request {r['id']} · {r['kind']} · {r['status']}"
            if r["progress"] is not None and r["status"] == "running":
                line += f" · {r['progress']:.0f}%"
            if r["claimed_by"]:
                line += f" · on {r['claimed_by']}"
            out = [line]
            if r["message"]:
                out.append(r["message"])
            result = db.loads(r["result"])
            if isinstance(result, dict) and result.get("asset_id"):
                out.append(f"published: pointman://asset/{result['asset_id']} (get_asset({result['asset_id']}))")
            elif result:
                # all of it, as a job's end says it has (waking.job_quote, PFE-31): it was cut at 800 characters
                whole = json.dumps(result)
                cut = (f" … (cut at {REQUEST_RESULT:,} of {len(whole):,} characters)"
                       if len(whole) > REQUEST_RESULT else "")
                out.append(f"result: {whole[:REQUEST_RESULT]}{cut}")
            return "\n".join(out)

    # ------------------------------------------------------------ Needs you records (docs/dev/needs-you.md)

    def need_id(p, rid: str) -> tuple[str, str]:
        prefix = f"agents/{p.handle}"
        return prefix, f"{prefix}/{rid.strip('/')}" if rid else prefix

    @mcp.tool()
    async def raise_need(id: str, title: str, context: Context, state: str = "blocked", msg: str | None = None,
                         kind: str | None = None, people: list[str] | None = None, link: str | None = None,
                         label: str | None = None) -> str:
        """Put something on people's Needs you that waits on them, beside their decisions and questions: you're
        blocked on them, something failed, or something they asked for is done. `id` is yours to choose
        (`deploy`, `deploy/creds`) and raising it again replaces it whole. state: blocked | error | done (done
        shows until they've seen it). kind, with blocked: permission | question | auth | setup | decision.
        people: handles (default: the workspace's owners). link: a https:// or pointman:// link for its button,
        with label. clear_need(id) takes it off once it's dealt with; a post is still how you ask a question."""
        async with session(context) as (conn, p, url):
            if p.kind != "agent":
                raise ToolError("raise_need is for agents: a person's own asks are posts")
            ws = audit.workspace_of(conn, p.member_id)
            prefix, rid = need_id(p, id)
            if people is None:
                handles = {v: k for k, v in needs.people_of(conn, ws).items()}
                people = [handles[m] for m in terminals.owners(conn, ws) if m in handles]
            raw = {"id": rid, "state": state, "kind": kind, "app": "pointman", "title": title, "msg": msg, "for": people}
            if link:
                raw["action"] = {"label": label or "Open", "open": link}
            elif label:
                raise ToolError("label goes with link, what its button opens")
            try:
                with db.transaction(conn):
                    touched = needs.put_one(conn, ws, prefix, raw, f"agent:{p.handle}")
                    decisions.refresh(conn, sorted(touched))
            except needs.Refused as e:
                raise ToolError(e.message) from None
            return f"{rid}: {state} on Needs you for {', '.join('@' + h.removeprefix('@') for h in people)}. clear_need({id!r}) takes it off."

    @mcp.tool()
    async def clear_need(id: str, context: Context) -> str:
        """Take one of your Needs you records off, and every one under its id (clear_need("deploy") takes
        deploy/creds too). An empty id clears all of yours."""
        async with session(context) as (conn, p, url):
            ws = audit.workspace_of(conn, p.member_id)
            prefix, rid = need_id(p, id)
            try:
                with db.transaction(conn):
                    touched = needs.clear(conn, ws, rid, prefix)
                    decisions.refresh(conn, sorted(touched))
            except needs.Refused as e:
                raise ToolError(e.message) from None
            return f"{rid}: cleared" if touched else f"{rid}: nothing there"

    # ------------------------------------------------------------ projects (docs/dev/projects.md)
    # Thin over /v1's item routes (v1/items.py), so an agent and an app take the same path.

    def workspace_of(conn, p) -> v1common.Workspace:
        """The caller's own workspace (audit.workspace_of: their first)."""
        row = conn.execute("""SELECT w.id, w.slug, w.name, m.role FROM workspaces w JOIN workspace_members m
                              ON m.workspace_id = w.id AND m.member_id = ? WHERE w.id = ?""",
                           (p.member_id, audit.workspace_of(conn, p.member_id))).fetchone()
        if row is None:
            raise ToolError("you're not a member of this workspace")
        return v1common.Workspace(row["id"], row["slug"], row["name"], row["role"])

    def v1call(fn, **args):
        try:
            return fn(**args)
        except v1common.ApiError as e:
            more = getattr(e, "more", None) or {}
            lines = [e.message]
            for prob in more.get("problems") or ():
                lines.append(f"- line {prob['line']}, column {prob['column']}: {prob['message']}")
            for c in more.get("conflicts") or ():
                lines.append(f"- {c.get('ref')} {c.get('field')}: you wrote {c.get('file')!r}, the board now has "
                             f"{c.get('current')!r} (was {c.get('base')!r})")
            if more.get("revision") is not None:
                lines.append(f"Read the project again (revision {more['revision']}) and redo your change.")
            raise ToolError("\n".join(lines)) from None
        except ValueError as e:                  # a model that didn't validate
            raise ToolError(str(e)) from None

    def item_line(i: dict) -> str:
        bits = [f"{i['ref'] or i['id']} · {i['state']} · {i['title']}"]
        if i["kind"] not in (i["level"],):
            bits[0] += f" [{i['kind']}]"
        if i.get("archived_at"):
            bits.append(f"archived {i['archived_at'][:10]}")
        if i.get("owner"):
            bits.append(f"owner @{i['owner']}")
        if i.get("doers"):
            bits.append("doers " + ", ".join("@" + d for d in i["doers"]))
        if i.get("needs"):
            bits.append("needs " + ", ".join(i["needs"]))
        if i.get("start"):
            bits.append(f"start {i['start']}")
        if i.get("deadline"):
            bits.append(f"deadline {i['deadline']}" + (f" ({i['why']})" if i.get("why") else ""))
        elif i.get("target"):
            bits.append(f"target {i['target']}")
        if i.get("sprint"):
            bits.append(i["sprint"])
        if i.get("attention"):
            bits.append(", ".join(i["attention"]))
        if i.get("post_count"):
            bits.append(f"{i['post_count']} post{'s' if i['post_count'] != 1 else ''} about it elsewhere")
        return " · ".join(bits)

    @mcp.tool()
    async def my_work(context: Context, project: str | None = None) -> str:
        """Open project items you own or do (initiatives, projects, epics, tasks), ready ones first.
        project: a key (MB) to see only that one. Change one with update_item."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            page = v1call(v1items.list_items, project=project, level=None, kind=None, category=None, owner=None,
                          doer=None, sprint=None, milestone=None, parent=None, ready=None, mine=True, open=False,
                          q=None, closed_since=None, after=None, limit=200, w=w, p=p, c=conn)
            items = [i.model_dump() for i in page.items if i.category not in ("done", "dropped")]
            if not items:
                return "Nothing open is yours" + (f" in {project}." if project else ".")
            ready = [i for i in items if i["ready"]]
            rest = [i for i in items if not i["ready"]]
            out = []
            if ready:
                out += ["Ready:"] + [f"- {item_line(i)}" for i in ready]
            if rest:
                out += ["Waiting, blocked or held:"] + [f"- {item_line(i)}" for i in rest]
            return "\n".join(out)

    @mcp.tool()
    async def find_items(query: str, context: Context, project: str | None = None, closed: bool = False,
                         limit: int = 20) -> str:
        """Find project items (tasks, epics) without reading a whole project: the same search as
        `pointman tasks list --query` and the apps' task menu. query: a number or ref as typed (286, MB-28: that
        one, then MB-280...) or words in titles, refs, labels and bodies. Open ones only, unless closed is
        true. project: a key (MB) to look only there. Best match first."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            page = v1call(v1items.list_items, project=project, level=None, kind=None, category=None, owner=None,
                          doer=None, sprint=None, milestone=None, parent=None, ready=None, mine=False,
                          open=not closed, q=query, closed_since=None, after=None, limit=max(1, min(limit, 100)),
                          w=w, p=p, c=conn)
            items = [i.model_dump() for i in page.items]
            if not items:
                return (f"Nothing matches {query!r}" +
                        ("." if closed else " among open items (closed=true looks in done ones too)."))
            return "\n".join(f"- {item_line(i)}" for i in items)

    @mcp.tool()
    async def add_item(project: str, title: str, context: Context, level: str = "task", kind: str | None = None,
                       parent: str | None = None, owner: str | None = None, doers: list[str] | None = None,
                       reviewers: list[str] | None = None, needs: list[str] | None = None,
                       sprint: str | None = None, milestone: str | None = None, priority: str | None = None,
                       start: str | None = None, target: str | None = None, deadline: str | None = None,
                       why: str | None = None, body: str | None = None, labels: list[str] | None = None) -> str:
        """Add an epic or task to a project. project: its key (MB). parent: the epic or task it goes
        under (a ref like MB-12), else the project. kind: task, bug or feature for tasks. owner and
        doers: handles; an agent can own work. Dates are YYYY-MM-DD: start is when work is planned to
        begin, target when it should finish (deadline is hard: say why).
        A problem someone reports or new work they ask for is filed here before your first reply (check
        find_items first): why in their words with a link to their post, what done means in body, then
        update_item to In progress, and your reply names the new ref and passes task_id."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            new = v1call(NewItem, level=level, title=title, kind=kind, parent=parent or project, owner=owner,
                         doers=doers or [], reviewers=reviewers or [], needs=needs or [], sprint=sprint,
                         milestone=milestone, priority=priority, start=start, target=target, deadline=deadline, why=why,
                         body=body, labels=labels or [])
            made = v1call(v1items.new_item, body=new, idempotency_key=None, w=w, p=p, c=conn)
            return f"Added {item_line(made)}"

    @mcp.tool()
    async def update_item(ref: str, context: Context, changes: dict | None = None, state: str | None = None,
                          reason: str | None = None, outcome: str | None = None,
                          duplicate_of: str | None = None) -> str:
        """Change a project item. ref: MB-14 (or its id). changes: fields to set, e.g. {"owner": "pm",
        "doers": ["shipwright"], "priority": "high", "start": "2026-10-20", "target": "2026-10-31",
        "needs": ["MB-12"]}; null
        clears one. Adding a link (a page about it) to the ones it has: {"links_add": ["https://…"]}
        ("links" replaces them all). state: move it to a state of its kind ("In review") or a category ("done"), with a
        reason; when closing, outcome is completed, not_planned or duplicate, and a duplicate names its original:
        duplicate_of="MB-12". Every move is logged.
        Move your own tasks yourself: to In progress when you start, to Done (In review if it has
        reviewers) when you finish. In a project with auto mode on ({"auto": true} on the project), that
        tells the agent of each task waiting on it that it's ready. {"archived": true} on a project (its
        key) archives it: out of the project lists, task search and auto mode, still read by its key;
        false restores it. An agent archives only a project it owns."""
        if not changes and not state:
            raise ToolError("nothing to change: give changes, a state, or both")
        changes = dict(changes or {})
        archived = changes.pop("archived", None)
        if archived is not None and not isinstance(archived, bool):
            raise ToolError("archived: true archives a project, false restores it")
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            if archived is not None:
                fn = v1files.archive_project if archived else v1files.restore_project
                v1call(fn, key=ref, w=w, p=p, c=conn)
            if changes:
                body = v1call(ItemChanges.model_validate, obj=changes)
                v1call(v1items.edit_item, item=ref, body=body, if_match=None, w=w, p=p, c=conn)
            moved = ""
            if state:
                move = v1call(NewMove, to=state, reason=reason, outcome=outcome, duplicate_of=duplicate_of)
                m = v1call(v1items.move_item, item=ref, body=move, idempotency_key=None, w=w, p=p, c=conn)
                moved = (f" (moved {m['from_state']} → {m['to_state']}; undo: "
                         f"POST /v1/workspaces/{v1common.encode('workspace', w.id)}/moves/{m['id']}/undo)")
            now = v1call(v1items.get_item, item=ref, w=w, p=p, c=conn).model_dump()
            return f"{item_line(now)}{moved}"

    @mcp.tool()
    async def read_project(key: str, context: Context) -> str:
        """A whole project as its TOML file (docs/dev/projects.md): the project, its milestones, epics
        and tasks with their states, owners, doers, needs and refs. key: MB. Change it with
        edit_project, passing back the revision on the first line."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            f = v1call(v1files.get_project_file, key=key, response=Response(), w=w, p=p, c=conn)
            # posts about its items outside their own threads (task_id): edit_project drops this line too
            counts = projects.post_counts(conn, [r[0] for r in conn.execute(
                "SELECT id FROM items WHERE project_id = (SELECT id FROM items WHERE workspace_id = ? AND ref = ?)",
                (w.id, f.project))])
            refs = dict(conn.execute(f"SELECT id, ref FROM items WHERE id IN ({','.join('?' * len(counts))}) "
                                     "ORDER BY rank", list(counts)).fetchall()) if counts else {}
            posts = (f"# {f.project} · posts about its items: " + ", ".join(f"{refs[i]} {counts[i]}" for i in refs)
                     + "\n") if refs else ""
            gone = conn.execute("SELECT archived_at FROM items WHERE workspace_id = ? AND ref = ?",
                                (w.id, f.project)).fetchone()
            archived = f" · archived {v1common.iso(gone[0])[:10]}" if gone and gone[0] is not None else ""
            return f"# {f.project} · revision {f.revision}{archived}\n{posts}{f.text}"

    @mcp.tool()
    async def edit_project(key: str, text: str, context: Context, revision: int | None = None) -> str:
        """Change a project by sending back its whole TOML file, edited (read it with read_project).
        revision: the one read_project gave, so what changed on the board since is kept rather than
        overwritten (leave it out only for a new project: then the file wins and nothing is dropped).
        Add items as new [task.<slug>] tables, change fields, set a state to move one, or take an item
        out to drop it. A new key makes a new project. Answers with the file as applied, new refs
        filled in."""
        # read_project's first line ("# MB · revision 2") is ours, not the file's: an edit sent back
        # whole would otherwise keep it as a comment, one more each round
        text = REVISION_LINE.sub("", text)
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            body = v1call(ProjectFileIn, text=text)
            out = v1call(v1files.put_project_file, key=key, body=body, response=Response(),
                         if_match=None if revision is None else str(revision), w=w, p=p, c=conn)
            out = out if isinstance(out, dict) else out.model_dump()
            ops = out.get("operations") or []
            done = ", ".join(sorted({o.get("op", "?") for o in ops})) or "nothing to change"
            made = ", ".join(f"{r} ({s})" for s, r in (out.get("created") or {}).items() if r)
            return (f"Applied to {out['project']}: {len(ops)} change(s) ({done})"
                    + (f"; new: {made}" if made else "") + f". Revision {out['revision']}:\n{out['text']}")

    # ------------------------------------------------------------ workflows (docs/dev/workflows.md; FLOW-3)

    def wf_call(fn, **args):
        try:
            return fn(**args)
        except v1common.ApiError as e:
            problems = (getattr(e, "more", None) or {}).get("problems") or ()
            raise ToolError("\n".join([e.message] + [f"- {x.get('at') or 'the file'}: {x['message']}" for x in problems])
                            if problems else e.message) from None

    @mcp.tool()
    async def list_workflows(context: Context) -> str:
        """The workspace's workflows (docs/dev/workflows.md): each one's name, whether it's on, its trigger and its
        last run. read_workflow shows one's file."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            rows = wf_call(v1workflows.list_workflows, w=w, p=p, c=conn)
            if not rows:
                return "No workflows yet: save_workflow makes one."
            return "\n".join(f"- {r.name} ({r.title}): {'on' if r.on else 'off'}, {r.trigger or '?'} trigger, revision "
                             f"{r.revision}" + (f", last run {r.last_run} at {r.last_run_at}" if r.last_run else "")
                             for r in rows)

    @mcp.tool()
    async def read_workflow(name: str, context: Context) -> str:
        """A workflow's TOML file, its revision on the first line. Change it with save_workflow."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            f = wf_call(v1workflows.get_workflow_file, name=name, response=Response(), w=w, p=p, c=conn)
            runs = (f" · revision {f.live_revision} runs; this is a draft"
                    if f.on and f.live_revision and f.live_revision != f.revision else "")
            return f"# {f.name} · revision {f.revision} · {'on' if f.on else 'off'}{runs}\n{f.text}"

    @mcp.tool()
    async def save_workflow(name: str, text: str, context: Context, revision: int | None = None,
                            ask: str | None = None) -> str:
        """Save a workflow's whole file (a new name makes one): `name`, `on`, a [trigger] (webhook, canary, schedule
        with cron and zone, or a board event, with `where` conditions), then [[step]]s (post, wake, panel, needs_you,
        ask, wait, stop, each with an optional `if`). Fields read the event and earlier steps as {{ event.memo }}
        and {{ steps.ask.choice }}. It's checked whole, and every problem says where. Yours is a draft: it switches
        nothing. One that's off stays off, and one that's on keeps running the revision a person saved, until a
        person saves yours. revision: the one read_workflow gave. ask: a person's handle, to send them a card asking
        to switch this revision on (the file says `on = true`): their tap switches it on, as them."""
        text = WORKFLOW_LINE.sub("", text)
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            out = wf_call(v1workflows.put_workflow_file, name=name, body=WorkflowFileIn(text=text), response=Response(),
                          if_match=None if revision is None else str(revision), dry_run=False, w=w, p=p, c=conn)
            if out.draft and out.on:
                state = f"a draft; revision {out.live_revision} still runs until a person saves yours"
            elif out.draft:
                state = "a draft, off until a person saves it on"
            else:
                state = "on" if out.on else "off"
            said = f"Saved {out.name}, revision {out.revision}: {state}."
            if ask and out.draft:
                got = wf_call(v1workflows.ask_on, name=name, body=WorkflowAskOnIn(person=ask), w=w, p=p, c=conn)
                said += f" Asked @{ask.removeprefix('@')} to switch it on (post {got['post']})."
            return said

    @mcp.tool()
    async def test_workflow(name: str, context: Context, event: dict | None = None, text: str | None = None) -> str:
        """A dry run: what each step of a workflow would do with `event` (else the last event its trigger saw, else
        a sample), doing none of it. text: try an unsaved file instead."""
        async with session(context) as (conn, p, url):
            w = workspace_of(conn, p)
            got = wf_call(v1workflows.test_workflow, name=name, body=WorkflowTestIn(event=event, text=text), w=w, p=p,
                          c=conn)
            return "With " + json.dumps(got["event"])[:500] + ":\n" + "\n".join(
                f"{n}. {x['id']} ({x['kind']}): {x['would']}" for n, x in enumerate(got["steps"], 1))

    # ------------------------------------------------------------ GitHub (github_app.py)

    @mcp.tool()
    async def connect_github(context: Context, org: str | None = None) -> str:
        """Connect GitHub through the board's GitHub App. Before the App exists, this asks the board's
        owner to make it (only they get the one-time link, in a DM). org: the GitHub organisation that
        will own the App; leave it out for the owner's own account. Once it exists, it gives an install
        link to post to a person: they pick an account or organisation and its repos on GitHub, and
        then a channel can follow those repos."""
        async with session(context) as (conn, p, url):
            role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = 1 AND member_id = ?",
                                (p.member_id,)).fetchone()
            if role is None or role["role"] == "guest":
                raise ToolError("only the workspace's members can connect GitHub")
            try:
                if github_app.app() is None:
                    with db.transaction(conn):
                        mid = github_app.offer_creation(conn, url, 1, org, "Pointman")
                    return (f"There's no GitHub App yet, so the owner has a one-time link to make it, in a DM "
                            f"(message [{mid}]). Once they've made it, call this again for an install link.")
                with db.transaction(conn):
                    link = github_app.install_url(conn, 1, p.member_id)
                return (f"Install link (works once, for an hour; open it on GitHub, pick the account and repos): "
                        f"{link}\nAfter that, a channel follows a repo with POST /v1/workspaces/ws_1/github/follows.")
            except github_app.GitHubError as e:
                raise ToolError(str(e)) from None

    # the calls from the .proto files that agents may make, as tools of their own server (TYPES-7, docs/dev/types.md),
    # served at /next/mcp until the switch: /mcp keeps today's (shipwright, 5918 [19885])
    from ..typed import mcp as typed_mcp
    mcp.typed = typed_mcp.server(ctx, session)
    return mcp
