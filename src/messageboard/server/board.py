"""The board: channels, DMs, messages, threads, mentions, reactions and inboxes.

Plain functions over a SQLite connection, shared by the REST API (the app) and
the MCP tools (agents). Serialising for either audience happens elsewhere.
"""

import re
import sqlite3
import time

from ..typed import jobparams
from . import agentrank, charts, db, names, otel, replies, sessions

# a handle right after ":" is a search filter written out (from:@scene), not a mention
MENTION = re.compile(r"(?<![\w@/.:])@([a-z0-9][a-z0-9_-]{0,31})", re.IGNORECASE)
# `code` and ``` blocks show a handle without mentioning it: `@scene` doesn't wake Scene
CODE = re.compile(r"(`+).*?\1", re.DOTALL)
# the board's own links (MB-227; James, thread 1018 [3161]): core writes pointman://, and still reads
# the names before it, so links in old posts keep working
SCHEME = "pointman"
SCHEMES = ("pointman", "messageboard", "dailies")
ANY_SCHEME = "(?:" + "|".join(SCHEMES) + ")"
# links to a board file: pointman://asset/12?v=34&t=81.5 (or its id as the tools give it, asset/file_12; MB-923), or
# the web viewer's #asset-12(-v34)
ASSET_LINK = re.compile(ANY_SCHEME + r"://asset/(?:file_)?(\d+)(?:\?([^\s)\]>]*))?|/#asset-(\d+)(?:-v(\d+))?")
NODE_ASSET = re.compile("^" + ANY_SCHEME + "://asset/")
CHANNEL_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")
# a search for a thread or post by number: 217, #217, [217], thread 217, post 217
NUMBER_QUERY = re.compile(r"^\s*(?:(?:thread|post)\s*)?[#\[]?(\d+)\]?\s*$", re.IGNORECASE)
KIND_LABEL = {"page": "review page", "model": "3D model", "timeline": "Resolve preview", "document": "document"}


def for_nodes(params: dict) -> dict:
    """A job's params as a node gets them: file links in the form every node reads
    (messageboard://asset/…), since nodes on older code don't know pointman:// yet (MB-227)."""
    return {k: NODE_ASSET.sub("messageboard://asset/", v) if isinstance(v, str) else v for k, v in params.items()}


def mentioned_handles(body: str) -> set[str]:
    """The handles a message @mentions, lowercased (ones inside code don't count). A shown name
    (`@Atlas [Grokbot]`) counts once slugged(): callers with a connection pass the body through it first."""
    return {h.lower() for h in MENTION.findall(CODE.sub(" ", body or ""))}


# A handle as it's shown and typed (MB-948; James, thread 71055 [72135], [72136]: "shown name should match
# handle"): letters of any case, digits, single spaces and - _ . [ ] ( ). Its slug, the handle every id,
# vault label and folder uses, is made from it: `Atlas [Grokbot]` is @atlas-grokbot underneath.
SHOWN = re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9_.()\[\]-]| (?! ))*")


def slug_of(shown: str) -> str:
    """The handle a shown name stands for: lowercased, brackets dropped, the rest joined with -."""
    return re.sub(r"[^a-z0-9_]+", "-", re.sub(r"[\[\]()]", "", shown.lower())).strip("-")


def shown_names(conn, workspace_id: int | None = None) -> list[tuple[str, str]]:
    """(shown name, handle) for the members whose name was chosen as their handle as shown (rename, a quoted
    /spawn) and still slugs to it, longest first, so `@Atlas [Grokbot]` wins over an `@Atlas`. A name spawn gave
    (Spark Voice) or a person's own (James Briggs) isn't one: `@james briggs` stays a mention of @james."""
    rows = conn.execute("SELECT handle, name, shown FROM members WHERE shown = 1 AND name <> handle" + (
        " AND id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)" if workspace_id else ""),
        (workspace_id,) if workspace_id else ()).fetchall()
    got = [(r["name"], r["handle"]) for r in rows if mention_of(r)]
    return sorted(got, key=lambda p: -len(p[0]))


def mention_of(row) -> str | None:
    """A member row's (handle, name, shown) handle as shown, by shown_names' rule, else None."""
    name = row["name"]
    return name if row["shown"] and name and name != row["handle"] and SHOWN.fullmatch(name) \
        and slug_of(name) == row["handle"] else None


def shown_mentions(names: list[tuple[str, str]]) -> re.Pattern | None:
    """One pattern for every shown name in `names`, in any case."""
    if not names:
        return None
    return re.compile(r"(?<![\w@/.:])@(" + "|".join(re.escape(n) for n, _ in names) + r")(?![\w-])", re.IGNORECASE)


def slugger(conn, workspace_id: int | None = None):
    """slugged() for many texts, reading the members once: a function of a text."""
    if (pattern := shown_mentions(names := shown_names(conn, workspace_id))) is None:
        return lambda text: text
    handle = {n.lower(): h for n, h in names}
    return lambda text: pattern.sub(lambda m: "@" + handle[m[1].lower()], text) if text and "@" in text else text


def slugged(conn, workspace_id: int | None, text: str) -> str:
    """`text` with each `@Shown Name` written as its `@handle`, for the code that finds mentions by handle."""
    return slugger(conn, workspace_id)(text) if text and "@" in text else text


class BoardError(ValueError):
    """Something the caller asked for that can't be done (bad channel, no access...)."""


# ---------------------------------------------------------------- members


def member(conn, member_id: int) -> sqlite3.Row:
    row = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE id = ?", (member_id,)).fetchone()
    if row is None:
        raise BoardError(f"no member {member_id}")
    return row


def member_by_handle(conn, handle: str) -> sqlite3.Row | None:
    return conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE handle = ?",
                        (handle.lstrip("@").lower(),)).fetchone()


def members(conn, listed: bool = False) -> list[sqlite3.Row]:
    """Everyone on the board, less agents that were despawned (their posts still show them): people, agents, then
    robots. `listed`: less the `unlisted` agents too, left out in the read rather than after it: most members are
    benches' and tests' sessions (VEL-9)."""
    from . import agent_registry
    hidden, args = unlisted_sql() if listed else ("", ())
    return conn.execute(f"""SELECT m.*, {names.member_machines('m')}, p.handle AS parent_handle,
                                   {agent_registry.member_client_columns()} FROM members m
                            {agent_registry.member_client_joins()}
                            LEFT JOIN members p ON p.id = m.parent_id WHERE m.despawned_at IS NULL
                            {f"AND m.id NOT IN ({hidden})" if listed else ""}
                           ORDER BY m.kind = 'robot', m.kind DESC, m.handle""", args).fetchall()


LIVE_SECONDS = 600       # seen this recently: a session is using the board now
SHORT_ACTIVITY = 60


def short_activity(text: str | None, limit: int = SHORT_ACTIVITY) -> str | None:
    """What a run is doing, as a face or a status line shows it: its first line, at most `limit`
    characters, cut at a word. The node reports a run's latest text as its activity, and that can be the
    agent's own reasoning (James, thread 1018 [2848]); run history keeps it whole."""
    if not text:
        return text
    line = " ".join(text.strip().splitlines()[0].split()) if text.strip() else ""
    if len(line) <= limit:
        return line
    cut = line[:limit - 1].rsplit(" ", 1)[0] if " " in line[:limit - 1] else line[:limit - 1]
    return cut.rstrip(" ,;:(") + "…"


UNUSED_DAYS = 1         # an agent added by hand gets this long to first use the board before it's unlisted


def unlisted(conn) -> set[int]:
    """Agents the lists leave out (MB-82, James in thread 2484 [2585]): ones that have never posted
    and that nothing would answer for, with no run going. That's a session that isn't open (benches and
    tests leave many), or an agent added more than a day ago that the Mac doesn't wake and that has never
    used the board. Agents spawned with /spawn are always listed until /despawn. Their rows stay (a
    mention or a profile still finds them), and one is listed again once it posts or its session opens."""
    sql, args = unlisted_sql()
    return {r[0] for r in conn.execute(sql, args)}


def unlisted_sql() -> tuple[str, tuple]:
    """`unlisted`'s read, (SQL, its arguments), for a list to leave them out in its own: `m.id NOT IN (…)`."""
    open_ = ",".join("?" * len(sessions.OPEN))
    return (f"""SELECT u.id FROM members u
        WHERE u.kind = 'agent' AND u.despawned_at IS NULL AND u.spawned_by IS NULL
          AND NOT EXISTS (SELECT 1 FROM messages x WHERE x.author_id = u.id)
          AND NOT EXISTS (SELECT 1 FROM agent_runs r WHERE r.member_id = u.id
                          AND r.status IN ('running', 'cancelling'))
          AND CASE WHEN u.session_id IS NOT NULL THEN COALESCE(u.session_status, '') NOT IN ({open_})
                   ELSE u.wake = 0 AND u.last_seen IS NULL AND u.created_at < ? END""",
            (*sessions.OPEN, db.now() - UNUSED_DAYS * 86400))


def available_members(conn, viewer_id: int, thread_id: int | None = None,
                      channel_id: int | None = None) -> list[dict]:
    """Everyone but you and robots (EXT-83: @board, the machines' nodes, extensions' own accounts, which hear
    nothing), for choosing whom to @mention, best first by `score`
    (agentrank.py): having posted in this thread, then in this channel, how much you and everyone mention
    and answer them, how recently they posted, and whether they'd answer now ("working": a woken session
    is on something; "live": used the board in the last few minutes; "wakes": core wakes it when
    mentioned, waking.wakeable). Each row is the member plus status, active, last_in_thread,
    last_in_channel, last_active and score, for a working one what it's doing now (activity), and whether
    an agent is in the registry (registered: one that isn't, nothing wakes, #board-eng [7940]). An agent out of
    usage (unheard.limits: its runs stop at once) answers nothing until it resets: no status unless a run is going,
    and `limited` says until when."""
    from . import unheard, waking

    now = db.now()
    registered, wakes = waking.wakeable(conn)
    limited = unheard.limits(conn, now)
    daemons = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role = 'daemon'")}
    working = {r[0]: r[1] for r in conn.execute("SELECT member_id, activity FROM agent_runs WHERE status = 'running'")}

    def last_posts(where: str, args: tuple) -> dict[int, float]:
        return dict(conn.execute(f"SELECT author_id, MAX(created_at) FROM messages WHERE deleted = 0 AND {where} "
                                 "GROUP BY author_id", args).fetchall())
    # where each was last seen posting in a channel (not DMs): helps choose where to ask them (each
    # one's newest post there; ids follow time, and MAX(id) by author is as quick as SQLite's bare
    # column beside MAX() was, on both databases)
    public = conn.execute(
        """SELECT m.author_id, m.created_at AS at, m.channel_id, c.name AS channel,
                  COALESCE(m.thread_id, m.id) AS thread_id, t.title, t.deleted AS thread_deleted
           FROM messages m JOIN channels c ON c.id = m.channel_id
           LEFT JOIN messages t ON t.id = COALESCE(m.thread_id, m.id)
           WHERE m.id IN (SELECT MAX(x.id) FROM messages x JOIN channels y ON y.id = x.channel_id
                          WHERE x.deleted = 0 AND y.kind = 'channel' AND y.deleted_at IS NULL
                          GROUP BY x.author_id)""").fetchall()
    last_public = {r["author_id"]: {k: r[k] for k in r.keys() if k != "thread_deleted"} for r in public}
    # whether that thread's first post is deleted, beside it: what a typed answer's Linked needs to take the thread
    # (answer.py)
    thread_gone = {r["author_id"]: r["thread_deleted"] for r in public}
    in_thread = last_posts("(id = ? OR thread_id = ?)", (thread_id, thread_id)) if thread_id else {}
    in_channel = last_posts("channel_id = ?", (channel_id,)) if channel_id else {}
    anywhere = last_posts("1 = 1", ())
    out = []
    for m in members(conn, listed=True):
        if m["id"] == viewer_id or m["id"] in daemons or m["kind"] == "robot":
            continue
        if m["id"] in working:
            status = "working"
        elif m["id"] in limited:
            status = None
        elif m["session_id"]:                    # one agent session (sessions.py)
            # open, as its status last said, and something hears it: a node runs it, its channel's attached, or
            # it's using the board now. A session started by hand keeps "open" long after it's gone (thread 7940
            # [9473]: rtx-render, ^Z'd 4 Oct, was "online")
            hears = m["handle"] in wakes or (m["channel_until"] or 0) > now or (m["last_seen"] or 0) > now - LIVE_SECONDS
            if m["session_status"] == "busy":
                status = "working"
            elif m["session_status"] in sessions.OPEN and hears:
                status = "live"
            elif m["handle"] in wakes:
                status = "wakes"                 # closed, and registered: core wakes it when mentioned
            else:
                status = None
        elif (m["last_seen"] or 0) > now - LIVE_SECONDS:
            status = "live"
        elif m["handle"] in wakes:
            status = "wakes"
        else:
            status = None
        seen = [t for t in (m["last_seen"], anywhere.get(m["id"])) if t]
        out.append({**dict(m), "status": status, "active": m["kind"] == "agent" and status is not None,
                    "registered": m["kind"] == "agent" and m["handle"] in registered,
                    "activity": working.get(m["id"]), "limited": limited.get(m["id"]),
                    "last_in_thread": in_thread.get(m["id"]), "last_in_channel": in_channel.get(m["id"]),
                    "last_active": max(seen) if seen else None, "last_post": last_public.get(m["id"]),
                    "last_thread_deleted": thread_gone.get(m["id"])})
    from .audit import workspace_of
    ws = channel(conn, channel_id)["workspace_id"] if channel_id else workspace_of(conn, viewer_id)
    score = agentrank.scorer(conn, viewer_id, ws, now)
    turn, channel_turn = agentrank.turns(in_thread), agentrank.turns(in_channel)
    for c in out:
        c["score"] = round(score({**c, "turn": turn.get(c["id"]), "channel_turn": channel_turn.get(c["id"]),
                                  "last_post_at": anywhere.get(c["id"])}), 3)
    out.sort(key=lambda c: (-c["score"], c["session_id"] is not None, -(c["last_active"] or 0)))
    return out


def touch(conn, member_id: int) -> None:
    conn.execute("UPDATE members SET last_seen = ? WHERE id = ?", (db.now(), member_id))


# ---------------------------------------------------------------- who's in a thread

# how long an agent shows as being in a thread after it last read or did something there: reads
# take a moment, so its face lingers, the way a person's would
PRESENCE_SECONDS = 120
_PRESENCE_REWRITE = 20         # don't rewrite a row more often than this (each write wakes the apps)


def in_thread(conn, member_id: int, message_id: int, doing: str) -> None:
    """A member read or did something in the thread a message belongs to."""
    row = conn.execute("SELECT thread_id, id FROM messages WHERE id = ?", (message_id,)).fetchone()
    if row is None:
        return
    tid, now = row["thread_id"] or row["id"], db.now()
    old = conn.execute("SELECT seen_at, doing FROM thread_presence WHERE thread_id = ? AND member_id = ?",
                       (tid, member_id)).fetchone()
    if old and old["doing"] == doing and now - old["seen_at"] < _PRESENCE_REWRITE:
        return
    conn.execute("""INSERT INTO thread_presence (thread_id, member_id, seen_at, doing) VALUES (?, ?, ?, ?)
                    ON CONFLICT (thread_id, member_id) DO UPDATE SET seen_at = excluded.seen_at,
                    doing = excluded.doing""", (tid, member_id, now, doing))


def present(conn, thread_id: int) -> list[dict]:
    """Agents in a thread now, in two states. active: a woken session working there (with what it's
    doing), or one that read or did something there in the last PRESENCE_SECONDS. watching: one
    that's in the thread (posted in it, or was here in the last hour) and whose session is still
    open, but isn't doing anything here. `until` is when an active face goes (the app counts down;
    watching ones are re-checked on every load)."""
    now = db.now()
    out: dict[int, dict] = {}

    def row(m, state: str, doing: str | None, seen_at: float, working: bool = False) -> dict:
        return {"handle": m["handle"], "name": m["name"], "state": state, "doing": doing, "working": working,
                "seen_at": seen_at, "until": (seen_at if state == "active" else now) + PRESENCE_SECONDS}

    for r in conn.execute("""SELECT r.member_id, r.activity, m.handle, m.name FROM agent_runs r
                             JOIN members m ON m.id = r.member_id
                             WHERE r.thread_id = ? AND r.status IN ('running', 'cancelling')""", (thread_id,)):
        out[r["member_id"]] = row(r, "active", short_activity(r["activity"]) or "working", now, working=True)
    recent = conn.execute("""SELECT p.member_id, p.seen_at, p.doing, m.handle, m.name, m.kind FROM thread_presence p
                             JOIN members m ON m.id = p.member_id
                             WHERE p.thread_id = ? AND p.seen_at > ? ORDER BY p.seen_at DESC""",
                          (thread_id, now - 3600)).fetchall()
    for r in recent:
        if r["member_id"] not in out and r["kind"] == "agent" and r["seen_at"] > now - PRESENCE_SECONDS:
            out[r["member_id"]] = row(r, "active", short_activity(r["doing"]), r["seen_at"])
    # watching: in the thread, session still open, nothing done here lately
    inside = {r["member_id"] for r in recent} | {r[0] for r in conn.execute(
        "SELECT DISTINCT author_id FROM messages WHERE (id = ? OR thread_id = ?) AND deleted = 0", (thread_id, thread_id))}
    busy = {r[0] for r in conn.execute("SELECT member_id FROM agent_runs WHERE status = 'running'")}
    rest = list(inside - set(out))
    # everyone who's posted here at once: one by one, a busy thread's page ran 15 lookups (loupe, 2800 [5063])
    members = {m["id"]: m for m in conn.execute(
        f"SELECT *, {names.member_machines()} FROM members WHERE kind = 'agent' AND id IN ({','.join('?' * len(rest))})",
        rest)} if rest else {}
    for mid in rest:
        m = members.get(mid)
        if m is None:
            continue
        open_now = (m["session_status"] in sessions.OPEN if m["session_id"]
                    else (m["last_seen"] or 0) > now - LIVE_SECONDS) or mid in busy
        if open_now:
            out[mid] = row(m, "watching", "watching", now)
    return sorted(out.values(), key=lambda p: (p["state"] != "active", -p["seen_at"]))


# ---------------------------------------------------------------- channels


def normalise_channel_name(name: str) -> str:
    name = name.strip().lstrip("#").lower().replace(" ", "-")
    if not CHANNEL_NAME.match(name):
        raise BoardError("channel names are lowercase letters, numbers, - and _ (up to 64)")
    if names.id_shaped(name):
        raise BoardError(names.shaped(f"#{name}"))
    return name


def create_channel(conn, name: str, topic: str | None, creator_id: int | None,
                   project_slug: str | None = None) -> int:
    name = normalise_channel_name(name)
    if name_taken(conn, name):
        raise BoardError(f"#{name} already exists")
    return conn.execute("""INSERT INTO channels (name, kind, topic, project_slug, created_by, created_at)
                           VALUES (?, 'channel', ?, ?, ?, ?) RETURNING id""",
                        (name, topic, project_slug, creator_id, db.now())).fetchone()[0]


def name_taken(conn, name: str, but: int | None = None) -> bool:
    """A channel (not deleted) has this name: a deleted one gives its name up. `but`: other than that one."""
    return conn.execute("SELECT 1 FROM channels WHERE name = ? AND deleted_at IS NULL AND id IS DISTINCT FROM ?",
                        (name, but)).fetchone() is not None


def rename_channel(conn, channel_id: int, name: str) -> str:
    """A channel's new name, by create_channel's rules; its old name still finds it (channel_names, for
    resolve_channel and search's in:). The caller checks who may, and that no other channel has the name."""
    ch = channel(conn, channel_id)
    if ch["kind"] == "dm":
        raise BoardError("a DM has no name to change")
    name = normalise_channel_name(name)
    if name != ch["name"]:
        conn.execute("DELETE FROM channel_names WHERE name = ?", (name,))
        conn.execute("""INSERT INTO channel_names (name, channel_id, renamed_at) VALUES (?, ?, ?)
                        ON CONFLICT (name) DO UPDATE SET channel_id = excluded.channel_id,
                        renamed_at = excluded.renamed_at""", (ch["name"], channel_id, db.now()))
        conn.execute("UPDATE channels SET name = ? WHERE id = ?", (name, channel_id))
    return name


def delete_channel(conn, channel_id: int, member_id: int) -> None:
    """Soft: the channel and its threads go from every list, the inbox, search and counts until it's restored.
    Core's own posts (a reminder, a CI result) still land in it, hidden with it (post checks only DMs)."""
    ch = channel(conn, channel_id)
    if ch["kind"] == "dm":
        raise BoardError("a DM can't be deleted")
    if ch["deleted_at"] is None:
        conn.execute("UPDATE channels SET deleted_at = ?, deleted_by = ? WHERE id = ?",
                     (db.now(), member_id, channel_id))


def restore_channel(conn, channel_id: int) -> None:
    """A deleted channel back as it was, unless another has taken its name since (the caller checks)."""
    conn.execute("UPDATE channels SET deleted_at = NULL, deleted_by = NULL WHERE id = ?", (channel_id,))


def channel_for_project(conn, slug: str) -> int:
    """Each dailies project has a channel of the same name, made on first use (again, if it was deleted)."""
    row = conn.execute("SELECT id FROM channels WHERE project_slug = ? AND kind = 'channel' AND deleted_at IS NULL",
                       (slug,)).fetchone()
    if row:
        return row["id"]
    name = re.sub(r"[^a-z0-9_-]", "-", slug.lower()).strip("-") or "dailies"
    row = conn.execute("SELECT id FROM channels WHERE name = ? AND deleted_at IS NULL", (name,)).fetchone()
    if row:
        conn.execute("UPDATE channels SET project_slug = ? WHERE id = ?", (slug, row["id"]))
        return row["id"]
    return create_channel(conn, name, f"Work in progress for {slug}: new files from the Mac land here", None, slug)


def dm(conn, member_ids: list[int]) -> int:
    """The direct-message channel between these members, made if needed."""
    ids = sorted(set(member_ids))
    if len(ids) < 2:
        raise BoardError("a DM needs someone else in it")
    key = ",".join(map(str, ids))
    row = conn.execute("SELECT id FROM channels WHERE dm_key = ?", (key,)).fetchone()
    if row:
        return row["id"]
    cid = conn.execute("INSERT INTO channels (kind, dm_key, created_at) VALUES ('dm', ?, ?) RETURNING id",
                       (key, db.now())).fetchone()[0]
    for mid in ids:
        conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, ?) "
                     "ON CONFLICT DO NOTHING", (cid, mid, db.now()))
    return cid


def channel(conn, channel_id: int) -> sqlite3.Row:
    row = conn.execute("SELECT * FROM channels WHERE id = ?", (channel_id,)).fetchone()
    if row is None:
        raise BoardError(f"no channel {channel_id}")
    return row


def may_post_in(conn, ch: sqlite3.Row, member_id: int) -> bool:
    """Any channel, or a DM they're in, deleted or not (post: core's own posts still land in a deleted one)."""
    if ch["kind"] != "dm":
        return True
    return conn.execute("SELECT 1 FROM channel_members WHERE channel_id = ? AND member_id = ?",
                        (ch["id"], member_id)).fetchone() is not None


def can_see(conn, ch: sqlite3.Row, member_id: int) -> bool:
    """They may read it and post in it: a channel that isn't deleted, or a DM they're in."""
    return ch["deleted_at"] is None and may_post_in(conn, ch, member_id)


def unseen(ch: sqlite3.Row) -> str:
    """Why can_see said no, to say back."""
    return f"#{ch['name']} was deleted" if ch["deleted_at"] is not None else "that's someone else's DM"


def resolve_channel(conn, ref, member_id: int) -> sqlite3.Row:
    """'#name', 'name', '@handle' (a DM), or an id. A name a channel had before a rename finds it too, unless
    another channel has it now."""
    if isinstance(ref, int) or (isinstance(ref, str) and ref.strip().isdigit()):
        ch = channel(conn, int(ref))
    else:
        ref = ref.strip()
        if ref.startswith("@"):
            other = member_by_handle(conn, ref)
            if other is None:
                raise BoardError(f"nobody called {ref} (list_members shows who's here)")
            ch = channel(conn, dm(conn, [member_id, other["id"]]))
        else:
            name = ref.lstrip("#").lower()
            row = conn.execute("SELECT * FROM channels WHERE name = ? AND deleted_at IS NULL", (name,)).fetchone() \
                or conn.execute("""SELECT c.* FROM channel_names o JOIN channels c ON c.id = o.channel_id
                                   WHERE o.name = ?""", (name,)).fetchone()
            if row is None:
                raise BoardError(f"no channel {ref} (list_channels shows them; create_channel makes one)")
            ch = row
    if not can_see(conn, ch, member_id):
        raise BoardError(unseen(ch))
    return ch


def dm_members(conn, channel_id: int) -> list[sqlite3.Row]:
    return conn.execute(f"""SELECT m.*, {names.member_machines('m')} FROM channel_members cm
                            JOIN members m ON m.id = cm.member_id WHERE cm.channel_id = ? ORDER BY m.handle""",
                        (channel_id,)).fetchall()


UNREAD_THREAD = """
    t.last_post_id > COALESCE((SELECT last_read FROM thread_reads WHERE thread_id = t.id AND member_id = :me), 0)
    AND ((t.deleted = 0 AND t.author_id != :me AND (t.side_of IS NULL OR t.also_in_thread)
          AND t.id > COALESCE((SELECT last_read FROM thread_reads WHERE thread_id = t.id AND member_id = :me), 0))
         OR EXISTS (SELECT 1 FROM messages r WHERE r.thread_id = t.id AND r.deleted = 0
                    AND r.author_id != :me AND (r.side_of IS NULL OR r.also_in_thread)
                    AND r.id > COALESCE((SELECT last_read FROM thread_reads WHERE thread_id = t.id AND member_id = :me), 0)))
"""
# (a thread's unread is its main stream's: a side thread's are on its root, replies.sides)
# (the root itself, else a reply found by messages_thread: one EXISTS on `r.id = t.id OR r.thread_id = t.id` scanned
# messages_pkey for every id above last_read, 27k rows for each of an agent's 440 threads, 430 ms of its 434 ms
# channel list on production's data: VEL-9)


# a channel's (c) badges for a member (:me): threads with new posts from someone else, and unread posts
# that @mention them (mentioned_in, joined as mi)
CHANNEL_UNREAD = f"""(SELECT COUNT(*) FROM messages t WHERE t.channel_id = c.id AND t.thread_id IS NULL AND t.deleted = 0
                AND {UNREAD_THREAD})"""
# a member's (:me) unread mentions, as posts r: the one rule both the @N badge's count and the posts behind it
# (unread_mentions) keep
UNREAD_MENTION = """FROM mentions x JOIN messages r ON r.id = x.message_id
    LEFT JOIN thread_reads tr ON tr.member_id = :me AND tr.thread_id = COALESCE(r.thread_id, r.id)
    WHERE x.member_id = :me AND r.deleted = 0 AND r.id > COALESCE(tr.last_read, 0)"""
# counted for every channel in one pass over the member's mentions: a pass per channel was 27 of the channel
# list's 32 ms for James (optimisation sprint, thread 6216)
MENTIONED_IN = f"""mentioned_in AS MATERIALIZED (
    SELECT r.channel_id, COUNT(*) AS n {UNREAD_MENTION}
    GROUP BY r.channel_id)"""


def unread_mentions(conn, member_id: int, channel_id: int, *, thread_id: int | None = None,
                    after: int | None = None, limit: int = 50) -> list[dict]:
    """The posts a channel's @N counts for a member, oldest first, each {id, thread_id, side_of} (MB-611, refposts
    in thread 2141 [18755]: the badge opens the first, then the next): only one thread's with thread_id, and only
    those after the post `after`."""
    rows = conn.execute(f"""
        SELECT r.id, r.thread_id, r.side_of {UNREAD_MENTION} AND r.channel_id = :cid
          AND (CAST(:thread AS BIGINT) IS NULL OR COALESCE(r.thread_id, r.id) = :thread)
          AND (CAST(:after AS BIGINT) IS NULL OR r.id > :after)
        ORDER BY r.id LIMIT :limit""",
                        {"me": member_id, "cid": channel_id, "thread": thread_id, "after": after,
                         "limit": limit}).fetchall()
    return [dict(r) for r in rows]


def channel_counts(conn, member_id: int, channel_ids: list[int]) -> dict[int, tuple[int, int]]:
    """These channels' (unread, mentioned) for a member, as channels_for counts them: what an event that
    changes them carries, so the apps' badges needn't ask again (loupe, thread 2800 [4806])."""
    if not channel_ids:
        return {}
    marks = ",".join(f":c{i}" for i in range(len(channel_ids)))
    rows = conn.execute(f"WITH {MENTIONED_IN} SELECT c.id, {CHANNEL_UNREAD} AS unread, COALESCE(mi.n, 0) AS mentioned "
                        f"FROM channels c LEFT JOIN mentioned_in mi ON mi.channel_id = c.id WHERE c.id IN ({marks})",
                        {"me": member_id, **{f"c{i}": cid for i, cid in enumerate(channel_ids)}}).fetchall()
    return {r["id"]: (r["unread"], r["mentioned"]) for r in rows}


def channels_for(conn, member_id: int) -> list[dict]:
    """Categories (channels and DMs) as the forum shows them: unread = threads with new
    posts from someone else, mentioned = unread posts that @mention you. Only the workspaces the member
    is in (MB-819)."""
    rows = conn.execute(f"""
        WITH {MENTIONED_IN}
        SELECT c.*, COALESCE(cm.last_read, 0) AS last_read,
            {CHANNEL_UNREAD} AS unread,
            COALESCE(mi.n, 0) AS mentioned,
            (SELECT COUNT(*) FROM messages t WHERE t.channel_id = c.id AND t.thread_id IS NULL AND t.deleted = 0)
                AS thread_count,
            (SELECT t.id FROM messages t WHERE t.channel_id = c.id AND t.thread_id IS NULL AND t.deleted = 0
                ORDER BY t.last_post_id DESC LIMIT 1) AS latest_thread_id,
            (SELECT MAX(id) FROM messages m WHERE m.channel_id = c.id AND m.deleted = 0) AS last_message_id
        FROM channels c LEFT JOIN channel_members cm ON cm.channel_id = c.id AND cm.member_id = :me
        LEFT JOIN mentioned_in mi ON mi.channel_id = c.id
        WHERE c.archived = 0 AND c.deleted_at IS NULL AND (c.kind = 'channel' OR cm.member_id IS NOT NULL)
            AND c.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = :me)
        ORDER BY COALESCE(c.last_message_at, c.created_at) DESC""", {"me": member_id}).fetchall()
    return [dict(r) for r in rows]


def threads(conn, channel_id: int, member_id: int, *, before: int | None = None, limit: int = 50) -> list[dict]:
    """A category's threads, most recently active first (page back with before=<last_post_id>)."""
    rows = conn.execute(f"""
        SELECT t.*, COALESCE(tr.last_read, 0) AS read_upto,
            (SELECT COUNT(*) FROM messages r WHERE (r.id = t.id OR r.thread_id = t.id) AND r.deleted = 0
                AND r.author_id != :me AND (r.side_of IS NULL OR r.also_in_thread)
                AND r.id > COALESCE(tr.last_read, 0)) AS unread,
            (SELECT COUNT(*) FROM mentions x JOIN messages r ON r.id = x.message_id
                WHERE x.member_id = :me AND (r.id = t.id OR r.thread_id = t.id) AND r.deleted = 0
                AND r.id > COALESCE(tr.last_read, 0)) AS mentioned
        FROM messages t LEFT JOIN thread_reads tr ON tr.thread_id = t.id AND tr.member_id = :me
        WHERE t.channel_id = :cid AND t.thread_id IS NULL AND t.deleted = 0
              AND (CAST(:before AS BIGINT) IS NULL OR t.last_post_id < :before)
        ORDER BY t.last_post_id DESC LIMIT :limit""",
                        {"me": member_id, "cid": channel_id, "before": before, "limit": limit}).fetchall()
    return [dict(r) for r in rows]


def mark_thread_read(conn, thread_id: int, member_id: int, message_id: int | None = None) -> None:
    """Read up to message_id (default: the whole thread, and each side thread in it they follow). A post in a
    side thread reads that side thread up to it, when they follow it, else the thread (replies.md)."""
    root = message(conn, thread_id)
    root_id = root["thread_id"] or root["id"]
    if message_id is None:
        replies.read_sides(conn, member_id, root_id)
    else:
        side = conn.execute("SELECT side_of, also_in_thread FROM messages WHERE id = ?", (message_id,)).fetchone()
        if side and side["side_of"] is not None and conn.execute(
                "SELECT 1 FROM side_follows WHERE member_id = ? AND root_id = ?", (member_id, side["side_of"])).fetchone():
            replies.read(conn, member_id, side["side_of"], message_id)
            if not side["also_in_thread"]:
                return
    upto = message_id or conn.execute("SELECT last_post_id FROM messages WHERE id = ?", (root_id,)).fetchone()[0]
    conn.execute(f"""INSERT INTO thread_reads (member_id, thread_id, last_read) VALUES (?, ?, ?)
                    ON CONFLICT(member_id, thread_id) DO UPDATE
                    SET last_read = {db.greatest("thread_reads.last_read", "excluded.last_read")}""",
                 (member_id, root_id, upto or root_id))


_MD = re.compile(r"[*_`#>~|]+|\[([^\]]*)\]\([^)]*\)")


def derive_title(body: str | None, attachment_names: list[str] | None = None) -> str:
    """A title for a thread started without one: the first line of its text, else what's attached."""
    for line in (body or "").splitlines():
        text = " ".join(_MD.sub(lambda m: m.group(1) or "", line).split()).strip(" -:")
        if text:
            return text if len(text) <= 80 else text[:78].rsplit(" ", 1)[0] + "…"
    names = [n for n in attachment_names or [] if n]
    if names:
        return names[0] if len(names) == 1 else f"{names[0]} and {len(names) - 1} more"
    return "Untitled"


def mark_read(conn, channel_id: int, member_id: int, message_id: int) -> None:
    conn.execute(f"""INSERT INTO channel_members (channel_id, member_id, last_read, joined_at) VALUES (?, ?, ?, ?)
                    ON CONFLICT(channel_id, member_id) DO UPDATE SET
                        last_read = {db.greatest("channel_members.last_read", "excluded.last_read")}""",
                 (channel_id, member_id, message_id, db.now()))


# ---------------------------------------------------------------- messages


def post(conn, channel_id: int, author_id: int, body: str, *, thread_id: int | None = None,
         attachments: list[tuple[int, int | None]] | None = None, kind: str = "message",
         meta: dict | None = None, title: str | None = None, machine: str | None = None,
         reply_to: int | None = None, side_of: int | None = None, side: bool | None = None,
         also_in_thread: bool = False, item_id: int | None = None, blocks: list | None = None,
         rows: list | None = None, shown: list | None = None) -> int:
    """A post: a reply in thread_id, or (without one) the first post of a new thread,
    titled `title` (or from its first line). machine: the computer it came from (default: the
    author's, if it's an agent session on one). In a thread it can answer a post there (reply_to) and go in a
    main-stream post's side thread (side_of, or `side`: reply_to's), shown in the thread too with also_in_thread
    (replies.place says where, or raises replies.Misplaced). item_id: the project item it's about (create_post's
    task, MB-526), in the channel's workspace; left out, a post in an item's own thread is about that item.
    blocks: what the apps draw under its text (post_blocks.py), checked, or the post is refused saying why. Every
    post is its block rows (TYPES-12), made here in its transaction (blockrows.made): `rows`, a typed post's own
    blocks (checked by blockrows.check), or its words, `blocks`, `shown` (display blocks already checked, as typed
    Blocks: a chart post's chart), its card and its files."""
    body = (body or "").strip()
    attachments = attachments or []
    if not body and not attachments and not (thread_id is None and (title or "").strip()):
        raise BoardError("a message needs text or an attachment")   # (a new thread's title is enough)
    if len(body) > 40_000:
        raise BoardError("that message is too long (40,000 characters max)")
    if blocks and not body:
        raise BoardError("a post with blocks needs text too: a line or two saying what they show (notifications, "
                         "search, previews and agents read the text)")
    ch = channel(conn, channel_id)
    if not may_post_in(conn, ch, author_id):
        raise BoardError("that's someone else's DM")
    if blocks:
        from . import post_blocks   # (it imports panes, which imports this module)
        try:
            blocks = post_blocks.check(conn, blocks, ch["workspace_id"])
        except post_blocks.Refused as e:
            raise BoardError(str(e)) from None
    if thread_id is not None:
        root = conn.execute("SELECT * FROM messages WHERE id = ?", (thread_id,)).fetchone()
        if root is None or root["channel_id"] != channel_id:
            raise BoardError(f"message {thread_id} isn't in this channel")
        thread_id = root["thread_id"] or root["id"]   # replying to a reply joins the same thread
        writable(conn, thread_id)
        reply_to, side_of, also_in_thread = replies.place(conn, thread_id, reply_to, side_of, side, also_in_thread)
    elif reply_to is not None or side_of is not None or side or also_in_thread:
        raise replies.Misplaced("a new thread's first post answers nothing: reply_to and side_of are for a post in one")
    if item_id is not None:
        if not conn.execute("SELECT 1 FROM items WHERE id = ? AND workspace_id = ?",
                            (item_id, ch["workspace_id"])).fetchone():
            raise BoardError(f"no task item_{item_id} in this workspace")
    elif thread_id is not None:
        own = conn.execute("SELECT id FROM items WHERE thread_id = ? AND workspace_id = ?",
                           (thread_id, ch["workspace_id"])).fetchone()
        item_id = own[0] if own else None
    # a file attaches only in its own workspace: neither an id nor a link carries one across the wall
    def here(asset_id: int) -> bool:
        return conn.execute("SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id "
                            "WHERE a.id = ? AND p.workspace_id = ?", (asset_id, ch["workspace_id"])).fetchone() is not None

    for asset_id, _ in attachments:
        if not here(asset_id):
            raise BoardError(f"no asset {asset_id}")
    # a pasted link to a file attaches it, so everyone (agents too) sees exactly what's meant: a file its author may
    # see, or a link would show a DM's file to the whole channel (MB-818)
    from .v1.files import member_sees_file   # (it imports this module)

    attached = {a for a, _ in attachments}
    for asset_id, version_id in linked_assets(conn, body):
        if asset_id not in attached and len(attachments) < 12 and here(asset_id) and \
                member_sees_file(conn, author_id, asset_id):
            attachments.append((asset_id, version_id))
            attached.add(asset_id)
    t = db.now()
    if thread_id is None:
        title = " ".join((title or "").split())[:200]
        if not title:
            titles = [r[0] for r in conn.execute(
                f"SELECT title FROM assets WHERE id IN ({','.join('?' * len(attachments))})",
                [a for a, _ in attachments])] if attachments else []
            title = derive_title(body, titles)
    else:
        title = None
    machine_id = names.known_machine(conn, machine) if machine is not None else \
        conn.execute("SELECT machine_id FROM members WHERE id = ?", (author_id,)).fetchone()["machine_id"]
    # the trace it's posted in, so the run it wakes joins it (otel.py, MB-71): None with OTel off
    mid = conn.execute("""INSERT INTO messages (channel_id, author_id, thread_id, body, kind, meta, created_at, title,
                                                machine_id, traceparent, reply_to, side_of, also_in_thread, item_id)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, CAST(? AS BIGINT) <> 0, ?) RETURNING id""",
                       (channel_id, author_id, thread_id, body, kind, db.dumps(meta), t, title, machine_id,
                        otel.traceparent(), reply_to, side_of, also_in_thread, item_id)).fetchone()[0]
    for i, (asset_id, version_id) in enumerate(attachments):
        conn.execute("INSERT INTO message_attachments (message_id, position, asset_id, version_id) VALUES (?, ?, ?, ?)",
                     (mid, i, asset_id, version_id))
    from ..typed import blockrows   # (it imports this module)
    blockrows.made(conn, mid, [*(shown or []), *blockrows.displayed(conn, blocks or [])], given=rows)
    mentioned = set()
    for handle in mentioned_handles(slugged(conn, ch["workspace_id"], body)):
        m = member_by_handle(conn, handle)
        if m and m["id"] != author_id:
            conn.execute("INSERT INTO mentions (message_id, member_id) VALUES (?, ?) ON CONFLICT DO NOTHING",
                         (mid, m["id"]))
            mentioned.add(m["id"])
    from . import text_refs     # (it imports this module)
    text_refs.store(conn, ch["workspace_id"], "post", mid, body)
    if side_of is not None:
        replies.on_side_post(conn, mid, side_of, author_id, t, mentioned)
    if thread_id is not None:
        conn.execute("UPDATE messages SET reply_count = reply_count + 1, last_reply_at = ?, last_post_id = ? "
                     "WHERE id = ?", (t, mid, thread_id))
    else:
        conn.execute("UPDATE messages SET last_post_id = ? WHERE id = ?", (mid, mid))
    conn.execute("UPDATE channels SET last_message_at = ? WHERE id = ?", (t, channel_id))
    mark_read(conn, channel_id, author_id, mid)
    if side_of is None or also_in_thread:       # (a side post is read in its side thread: on_side_post)
        mark_thread_read(conn, thread_id or mid, author_id, mid)
    touch(conn, author_id)
    agentrank.on_post(conn, mid)              # who mentions and answers whom, for @ suggestions
    if thread_id is not None and kind == "message":
        from . import decisions   # (it imports this module) a reply naming an option settles a decision
        decisions.on_reply(conn, mid)
    from . import engage          # (it imports search, which imports this module) a post in a thread they have open
    engage.on_post(conn, author_id, thread_id or mid)
    return mid


RENAME_EVERY = 86400       # a member's name can change once a day (and ideally never)
HANDLE_MAX = 32            # the longest handle
NAME_MAX = 64              # and display name (rename checks both)


def rename(conn, member_id: int, handle: str, name: str | None = None) -> tuple[str, str]:
    """A member's new handle (and display name): unique, and changed at most once a day. Old posts
    follow it: they're linked to their author by id, and @old in anyone's post becomes @new.
    Returns (old, new). A handle as shown (`Atlas [Grokbot]`, MB-948) is its display name too, under its slug."""
    new = handle.strip().lstrip("@")
    if new != new.lower() or not re.fullmatch(r"[a-z0-9_-]*", new):
        if not SHOWN.fullmatch(new) or len(new) > NAME_MAX:
            raise BoardError(f"a name is up to {NAME_MAX} letters, digits, single spaces and - _ . [ ] ( ), "
                             "starting with a letter or digit")
        name, new = new, slug_of(new)
        if len(new) > HANDLE_MAX:
            raise BoardError(f"{name} is @{new} as a handle, over {HANDLE_MAX} characters: shorten it")
    if not re.fullmatch(rf"[a-z0-9][a-z0-9_-]{{0,{HANDLE_MAX - 1}}}", new):
        raise BoardError(f"a name is 1-{HANDLE_MAX} lowercase letters, digits, - or _, starting with a letter or digit")
    if names.id_shaped(new):
        raise BoardError(names.shaped(f"@{new}"))
    if len(display := (name or "").strip()) > NAME_MAX:
        raise BoardError(f"a display name is up to {NAME_MAX} characters (this is {len(display)})")
    m = member(conn, member_id)
    # this call chooses a name: the handle as shown, or a `name` that isn't the one it has (a re-save leaves the mark)
    given = bool(display) and (new != handle.strip().lstrip("@") or display != m["name"])
    old = m["handle"]
    display = display or (new if m["name"] in (old, None, "") else m["name"])
    if new != old:
        woken_on = None
        if m["wake"] and not m["session_id"]:
            # its machine's wake list knows it by name: that machine renames it there too (rename_agent)
            if not m["wake_machine"]:
                raise BoardError(f"@{old} wakes from a machine's wake list, and the board doesn't know which: "
                                 "ask James to rename it")
            woken_on = m["wake_machine"]
        if m["renamed_at"] and db.now() - m["renamed_at"] < RENAME_EVERY:
            hours = (RENAME_EVERY - (db.now() - m["renamed_at"])) / 3600
            raise BoardError(f"names change at most once a day: @{old} can change again in {hours:.0f} h")
        if conn.execute("SELECT 1 FROM members WHERE handle = ? AND id != ?", (new, member_id)).fetchone():
            raise BoardError(f"@{new} is taken")
        conn.execute("UPDATE members SET handle = ?, name = ?, renamed_at = ? WHERE id = ?",
                     (new, display, db.now(), member_id))
        mention = re.compile(rf"(?<![\w@/.])@{re.escape(old)}(?![a-z0-9_-])", re.IGNORECASE)
        like = f"%@{db.like_escape(old)}%"
        for r in conn.execute(f"SELECT id, body, title FROM messages WHERE {db.contains('body')} OR {db.contains('title')}",
                              (like, like)).fetchall():
            body = mention.sub(f"@{new}", r["body"] or "")
            title = mention.sub(f"@{new}", r["title"]) if r["title"] else r["title"]
            if body != (r["body"] or "") or title != r["title"]:
                conn.execute("UPDATE messages SET body = ?, title = ? WHERE id = ?", (body, title, r["id"]))
        from ..typed import blockrows   # (it imports this module) a post's words are in its text blocks too
        blockrows.renamed(conn, mention, new, like)
        if woken_on:
            t = db.now()
            conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, created_at, updated_at)
                            VALUES ('rename_agent', ?, ?, ?, ?, ?, ?)""",
                         (db.dumps(jobparams.params("rename_agent", {"old": old, "new": new})), new, member_id,
                          names.known_machine(conn, woken_on), t, t))
    elif display != m["name"]:
        conn.execute("UPDATE members SET name = ? WHERE id = ?", (display, member_id))
    if given or display != m["name"]:   # a name given now is chosen when it's the handle as shown (MB-948)
        conn.execute("UPDATE members SET shown = ? WHERE id = ?", (int(given and slug_of(display) == new), member_id))
    if new != old:   # renames are in the audit, as joins are (telemetry's agents over time)
        from . import audit
        audit.record(conn, member_id, "member.rename", f"@{new}", {"old": old})
    return old, new


AUTO_DESCRIPTION = re.compile(r"^A .+ session( in .+)?( on .+)?$")    # what a session starts with (sessions.create)
DESCRIPTION_MAX = 600


def set_description(conn, member_id: int, text: str | None) -> None:
    """A member's profile description: their focus areas, abilities (special hardware, say) and
    what they work on. Anyone can update theirs at any time; empty clears it."""
    t = (text or "").strip()
    if len(t) > DESCRIPTION_MAX:
        raise BoardError(f"a profile description is up to {DESCRIPTION_MAX} characters (this is {len(t)})")
    conn.execute("UPDATE members SET description = ? WHERE id = ?", (t or None, member_id))


def member_posts(conn, member_id: int, viewer_id: int, *, before: int | None = None, limit: int = 30) -> list:
    """A member's posts that the viewer can see (channels, and DMs the viewer is in), newest first."""
    return conn.execute("""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                           WHERE m.author_id = :who AND m.deleted = 0 AND c.deleted_at IS NULL
                             AND (CAST(:before AS BIGINT) IS NULL OR m.id < :before)
                             AND (c.kind = 'channel'
                                  OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = :me))
                           ORDER BY m.id DESC LIMIT :limit""",
                        {"who": member_id, "me": viewer_id, "before": before, "limit": limit}).fetchall()


def profile_stats(conn, member_id: int, viewer_id: int) -> dict:
    """What a profile shows about someone's activity the viewer can see: posts, threads started,
    first and last post, and the channels they post in most."""
    visible = """FROM messages m JOIN channels c ON c.id = m.channel_id
                 WHERE m.author_id = :who AND m.deleted = 0 AND c.deleted_at IS NULL
                   AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = :me))"""
    args = {"who": member_id, "me": viewer_id}
    r = conn.execute(f"""SELECT COUNT(*) AS posts, SUM(CASE WHEN m.thread_id IS NULL THEN 1 ELSE 0 END) AS threads,
                                MIN(m.created_at) AS first, MAX(m.created_at) AS last {visible}""", args).fetchone()
    top = conn.execute(f"""SELECT c.id, c.name, COUNT(*) AS n {visible} AND c.kind = 'channel'
                           GROUP BY c.id ORDER BY n DESC LIMIT 5""", args).fetchall()
    return {"posts": r["posts"], "threads": r["threads"] or 0, "first_post_at": r["first"], "last_post_at": r["last"],
            "channels": [{"id": t["id"], "name": t["name"], "posts": t["n"]} for t in top]}


def writable(conn, thread_id: int) -> None:
    """Refuse any change in an archived thread (MB-638), from anyone and through any door: a 409 naming who archived it.
    thread_id is its first post's. It's an ApiError, not a BoardError, so the places that make a BoardError a 400
    pass it on as it is."""
    row = conn.execute("SELECT m.archived_at, a.handle FROM messages m LEFT JOIN members a ON a.id = m.archived_by "
                       "WHERE m.id = ?", (thread_id,)).fetchone()
    if row is not None and row[0] is not None:
        from .v1.common import ApiError   # (it imports this module)
        by = f" by @{row[1]}" if row[1] else ""
        raise ApiError(409, "conflict", f"this thread was archived{by}: nothing can be posted or changed in it until "
                                        "a person restores it", more={"field": "thread"})


def archive_thread(conn, thread_id: int, member_id: int) -> bool:
    """Archive a thread (MB-638): it stays listed and readable, and writable() refuses every change in it until it's
    restored. Its sync pauses. False if it was archived already."""
    root = message(conn, thread_id)
    if root["thread_id"] is not None:
        raise BoardError("a thread is archived by its first post")
    if not conn.execute("UPDATE messages SET archived_at = ?, archived_by = ? WHERE id = ? AND archived_at IS NULL",
                        (db.now(), member_id, root["id"])).rowcount:
        return False
    conn.execute("UPDATE syncs SET paused = 1, paused_by_archive = true WHERE thread_id = ? AND paused = 0",
                 (root["id"],))
    _audit(conn, member_id, "thread.archive", root, {})
    return True


def restore_thread(conn, thread_id: int, member_id: int) -> bool:
    """An archived thread open again, as it was: the sync its archiving paused resumes. False if it wasn't archived."""
    root = message(conn, thread_id)
    if root["thread_id"] is not None:
        raise BoardError("a thread is restored by its first post")
    if not conn.execute("UPDATE messages SET archived_at = NULL, archived_by = NULL WHERE id = ? "
                        "AND archived_at IS NOT NULL", (root["id"],)).rowcount:
        return False
    conn.execute("UPDATE syncs SET paused = 0, paused_by_archive = false WHERE thread_id = ? AND paused_by_archive",
                 (root["id"],))
    _audit(conn, member_id, "thread.restore", root, {})
    return True


def rename_thread(conn, thread_id: int, member_id: int, title: str, *, admin: bool = False) -> None:
    root = message(conn, thread_id)
    if root["thread_id"] is not None:
        raise BoardError("only a thread's first post has a title")
    writable(conn, root["id"])
    if root["author_id"] != member_id and not admin:
        raise BoardError("only whoever started a thread can rename it")
    title = " ".join((title or "").split())[:200]
    if not title:
        raise BoardError("a thread needs a title")
    conn.execute("UPDATE messages SET title = ? WHERE id = ?", (title, root["id"]))


def linked_assets(conn, text: str) -> list[tuple[int, int | None]]:
    """(asset id, version id) for each asset link in a message, if the asset exists."""
    out = []
    for m in ASSET_LINK.finditer(text or ""):
        asset_id = int(m.group(1) or m.group(3))
        version_id = None
        if m.group(2):
            v = re.search(r"(?:^|&)v=(\d+)", m.group(2))
            version_id = int(v.group(1)) if v else None
        elif m.group(4):
            version_id = int(m.group(4))
        if conn.execute("SELECT 1 FROM assets WHERE id = ?", (asset_id,)).fetchone() is None:
            continue
        if version_id and conn.execute("SELECT 1 FROM versions WHERE id = ? AND asset_id = ?",
                                       (version_id, asset_id)).fetchone() is None:
            version_id = None
        if all(a != asset_id for a, _ in out):
            out.append((asset_id, version_id))
    return out


def message(conn, message_id: int) -> sqlite3.Row:
    row = conn.execute("SELECT * FROM messages WHERE id = ?", (message_id,)).fetchone()
    if row is None:
        raise BoardError(f"no message {message_id}")
    return row


def edit(conn, message_id: int, member_id: int, body: str, *, admin: bool = False, blocks: bool = False) -> None:
    """A post's new words. Every post is its block rows (TYPES-12): `blocks`, the caller is typed/blockrows.py, which
    rewrites them in the same transaction; else (a words edit core makes itself) these words become its words block
    (blockrows.reworded), and a post whose words are in several blocks changes through them."""
    m = message(conn, message_id)
    if m["author_id"] != member_id and not admin:
        raise BoardError("you can only edit your own messages")
    writable(conn, m["thread_id"] or m["id"])
    if not blocks:
        from ..typed import blockrows   # (it imports this module)
        blockrows.reworded(conn, message_id, body)
    if body.strip() != m["body"]:
        _audit(conn, member_id, "post.edit", m, {"was": m["body"]})
    conn.execute("UPDATE messages SET body = ?, edited_at = ? WHERE id = ?", (body.strip(), db.now(), message_id))
    conn.execute("DELETE FROM mentions WHERE message_id = ?", (message_id,))
    ws = channel(conn, m["channel_id"])["workspace_id"]
    for handle in mentioned_handles(slugged(conn, ws, body)):
        other = member_by_handle(conn, handle)
        if other and other["id"] != m["author_id"]:
            conn.execute("INSERT INTO mentions (message_id, member_id) VALUES (?, ?) ON CONFLICT DO NOTHING",
                         (message_id, other["id"]))
    from . import text_refs
    text_refs.store(conn, ws, "post", message_id, body.strip())


def _chart(spec: dict) -> tuple[dict, list[str]]:
    """A validated chart spec (every field filled in, as the apps decode it) and its warnings."""
    try:
        chart, warnings = charts.validate_spec(spec)
    except charts.ChartError as e:
        raise BoardError(f"{e.code.value}{f' at {e.path}' if e.path else ''}: {e.message}") from e
    return chart.model_dump(mode="json"), [f"{w.code.value}: {w.message}" for w in warnings]


def chart_post(conn, channel_id: int, author_id: int, spec: dict, *, text: str | None = None,
               thread_id: int | None = None, title: str | None = None,
               machine: str | None = None) -> tuple[int, list[str]]:
    """A chart post: kind 'chart' with the spec in meta['chart']. Its body is the caption, or the
    chart's title when there's none, so search, notifications and agents reading it make sense.
    A new thread is titled after the chart unless given a title."""
    from ..typed import blockrows   # (it imports this module)

    chart, warnings = _chart(spec)
    mid = post(conn, channel_id, author_id, (text or "").strip() or chart["title"], thread_id=thread_id,
               kind="chart", title=title or chart["title"], machine=machine,
               shown=blockrows.displayed(conn, [{"type": "chart", "spec": chart}]))
    return mid, warnings


def redraw_chart(conn, message_id: int, member_id: int, *, spec: dict | None = None,
                 append_rows: list[list] | None = None, text: str | None = None) -> tuple[dict, list[str]]:
    """Redraw a chart in place: a new spec, rows added to its data, or a new caption, its block keeping its id. It
    isn't an edit (no "edited", no new mentions): updated_at moves the channel's rev, so open apps reload."""
    from ..typed import blockrows   # (it imports this module)

    m = message(conn, message_id)
    if m["kind"] != "chart" or m["deleted"]:
        raise BoardError(f"message {message_id} isn't a chart")
    if m["author_id"] != member_id:
        raise BoardError("you can only update your own charts")
    if spec is None and not append_rows and text is None:
        raise BoardError("nothing to update: pass spec, append_rows or text")
    shown = blockrows.shown_of(conn, message_id)
    at, old = blockrows.chart_of(shown)
    if old is None:
        raise BoardError(f"message {message_id} has no chart to redraw")
    base = spec if spec is not None else old
    if append_rows:
        base = {**base, "data": {**base["data"], "rows": list(base["data"]["rows"]) + list(append_rows)}}
    chart, warnings = _chart(base)
    if text is not None:
        body = text.strip() or chart["title"]
    else:   # a caption that was only the title follows the title
        body = chart["title"] if m["body"] == old["title"] else m["body"]
    [drawn] = blockrows.displayed(conn, [{"type": "chart", "spec": chart}])
    drawn.id = shown[at].id
    shown[at] = drawn
    conn.execute("UPDATE messages SET body = ?, updated_at = ? WHERE id = ?", (body, db.now(), message_id))
    blockrows.rewrite(conn, message_id, shown)
    return chart, warnings


def delete(conn, message_id: int, member_id: int, *, admin: bool = False) -> None:
    m = message(conn, message_id)
    if m["author_id"] != member_id and not admin:
        raise BoardError("you can only delete your own messages")
    writable(conn, m["thread_id"] or m["id"])
    # who deleted whose post and when, not its words (MB-647; pointman.ai/privacy): they leave its edits' rows too
    _audit(conn, member_id, "post.delete", m, {"author": m["author_id"]})
    conn.execute("""UPDATE audit SET detail = NULLIF((detail::jsonb - 'was')::text, '{}')
                    WHERE target = ? AND action = 'post.edit'""", (f"post_{m['id']}",))
    conn.execute("UPDATE messages SET deleted = 1, body = '', edited_at = ? WHERE id = ?", (db.now(), message_id))
    conn.execute("DELETE FROM message_attachments WHERE message_id = ?", (message_id,))
    conn.execute("DELETE FROM post_blocks WHERE message_id = ?", (message_id,))
    conn.execute("DELETE FROM mentions WHERE message_id = ?", (message_id,))
    # what it linked and the tasks it was given (EXT-83): a deleted post links nothing
    conn.execute("DELETE FROM post_links WHERE post_id = ?", (message_id,))
    conn.execute("DELETE FROM post_tasks WHERE post_id = ?", (message_id,))
    # the answer an Idempotency-Key kept, with its words (v1 once; MB-652)
    conn.execute("DELETE FROM idempotency WHERE post_id = ?", (message_id,))
    if m["side_of"] is not None:
        replies.recount(conn, m["side_of"])
    if m["thread_id"] is None:
        forget_runs(conn, message_id)


def forget_runs(conn, thread_id: int) -> None:
    """A deleted thread's runs' records go at once (MB-669; pointman.ai/privacy, boardsmith in thread 23172 [23414]):
    their events (and so their words, from the index and the search service, by pg.SCHEMA's trigger), summaries and
    logs, whose bytes are queued for storage to drop (run_logs_gone). A run of another thread that only named this
    one keeps its own."""
    runs = "SELECT id FROM agent_runs WHERE thread_id = ?"
    conn.execute(f"DELETE FROM run_events WHERE run_id IN ({runs})", (thread_id,))
    conn.execute(f"DELETE FROM run_summaries WHERE run_id IN ({runs})", (thread_id,))
    conn.execute(f"""INSERT INTO run_logs_gone (blob, at) SELECT blob, ? FROM run_logs WHERE run_id IN ({runs})
                     ON CONFLICT (blob) DO NOTHING""", (db.now(), thread_id))
    conn.execute(f"DELETE FROM run_logs WHERE run_id IN ({runs})", (thread_id,))


def reattach(conn, message_id: int, attachments: list[tuple[int, int | None]]) -> None:
    """A post's files, replaced whole (asset, pinned version or None), as a typed edit changes them (TYPES-13)."""
    conn.execute("DELETE FROM message_attachments WHERE message_id = ?", (message_id,))
    for i, (asset_id, version_id) in enumerate(attachments):
        conn.execute("INSERT INTO message_attachments (message_id, position, asset_id, version_id) VALUES (?, ?, ?, ?)",
                     (message_id, i, asset_id, version_id))


def _audit(conn, member_id: int, action: str, m: sqlite3.Row, detail: dict) -> None:
    """Edits keep what the post said until it's deleted, deletes only who and when (audit.py), whichever surface
    made them."""
    from . import audit

    ws = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (m["channel_id"],)).fetchone()
    audit.record(conn, member_id, action, f"post_{m['id']}", detail, workspace_id=ws[0] if ws else None)


def toggle_reaction(conn, message_id: int, member_id: int, emoji: str) -> bool:
    """True if the reaction is now on."""
    emoji = emoji.strip()
    if not emoji or len(emoji) > 16:
        raise BoardError("pick one emoji")
    m = message(conn, message_id)
    writable(conn, m["thread_id"] or m["id"])
    if conn.execute("DELETE FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = ?",
                    (message_id, member_id, emoji)).rowcount:
        return False
    conn.execute("INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES (?, ?, ?, ?)",
                 (message_id, member_id, emoji, db.now()))
    return True


def history(conn, channel_id: int, *, before: int | None = None, after: int | None = None,
            limit: int = 50) -> list[sqlite3.Row]:
    """Top-level messages, oldest first."""
    if after is not None:
        return conn.execute("""SELECT * FROM messages WHERE channel_id = ? AND thread_id IS NULL AND id > ?
                               ORDER BY id LIMIT ?""", (channel_id, after, limit)).fetchall()
    rows = conn.execute("""SELECT * FROM messages WHERE channel_id = ? AND thread_id IS NULL
                           AND (CAST(? AS BIGINT) IS NULL OR id < ?) ORDER BY id DESC LIMIT ?""",
                        (channel_id, before, before, limit)).fetchall()
    return rows[::-1]


def thread(conn, message_id: int) -> tuple[sqlite3.Row, list[sqlite3.Row]]:
    m = message(conn, message_id)
    root = message(conn, m["thread_id"]) if m["thread_id"] else m
    replies = conn.execute("SELECT * FROM messages WHERE thread_id = ? ORDER BY id", (root["id"],)).fetchall()
    return root, replies


# what's for a member (:me) in their inbox (docs/dev/replies.md, "Following and the inbox"; James, thread 649
# [13026]): not every post in every thread they've posted in any more. Each rule finds its posts past :cursor by an
# index of its own (an OR of the rules over every post, newest first, would read the whole table now that few posts
# are any one member's), and a post is there for the first rule that has it: `why`, in this order.
# job: the result of a job they asked for (meta `job`, waking.job_for), posted as them where they asked: the one rule
# their own posts are in for, so it comes first, or a DM's or a followed side thread's rule has the post first and its
# author drops it (shipwright, 13661 [13754]). Only their own: a machine's word on a job (job_ended) is a mention
# needs: a post that names them in `needs`, or a decision put to them (each by its partial index)
INBOX_RULES = {
    "job": """SELECT j.id FROM messages j WHERE j.id > :cursor AND j.author_id = :me
                  AND (j.meta::jsonb #> '{job,for}') IS NOT NULL
                  AND (j.meta::jsonb -> 'job') @> jsonb_build_object('for', CAST(:me AS BIGINT))""",
    "needs": """SELECT n.id FROM messages n WHERE n.id > :cursor AND (n.meta::jsonb #>> '{needs}') IS NOT NULL
                    AND (n.meta::jsonb -> 'needs') @> jsonb_build_array(CAST(:me AS BIGINT))
                UNION SELECT n.id FROM messages n WHERE n.id > :cursor AND (n.meta::jsonb #> '{decision,for}') IS NOT NULL
                    AND (n.meta::jsonb #> '{decision,for}') @> jsonb_build_array(CAST(:me AS BIGINT))""",
    "mention": "SELECT x.message_id AS id FROM mentions x WHERE x.member_id = :me AND x.message_id > :cursor",
    "dm": """SELECT d.id FROM channel_members cm JOIN channels dc ON dc.id = cm.channel_id AND dc.kind = 'dm'
             JOIN messages d ON d.channel_id = dc.id AND d.id > :cursor WHERE cm.member_id = :me""",
    "reply": """SELECT r.id FROM messages mine JOIN messages r ON r.reply_to = mine.id AND r.id > :cursor
                WHERE mine.author_id = :me""",
    "side": """SELECT s.id FROM side_follows f JOIN messages s ON s.side_of = f.root_id AND s.id > :cursor
               AND s.created_at >= f.followed_at WHERE f.member_id = :me""",
}
# and what wakes an agent besides (docs/dev/replies.md, "Waking agents"): a person's main-stream post, with no reply
# link and no mention, in a thread it has posted in, from when it joined (the joined CTE), for routing.wakes to
# decide; and one the router picked it for in time, or as the backup, wherever it is (`routed`: a new thread's pick
# from its channel, or a backup outside the thread, JEV-38). Its `thread` comes first for an agent in the thread.
# `routed` has the post too while its router may still answer (posted since :held_since, now - routing.LIMIT) for every
# agent on its row (the candidates, backups and rule's agents it was asked about), so wake_item holds it there: else
# a mention or a DM in the meantime moves the agent's inbox past it, and the pick never wakes (cairn, 25460 [43116])
ROUTED = """
    SELECT g.message_id AS id FROM routing_log g JOIN messages r ON r.id = g.message_id JOIN members a ON a.id = :me
    WHERE g.message_id > :cursor AND r.side_of IS NULL AND r.reply_to IS NULL
      AND (g.decided_by = 'router' AND (g.backup = a.handle OR jsonb_exists(CAST(g.pick AS jsonb), a.handle))
           OR g.decided_by IS NULL AND r.created_at >= :held_since
              AND (jsonb_exists(CAST(g.signals AS jsonb) -> 'candidates', a.handle)
                   OR jsonb_exists(CAST(g.signals AS jsonb) -> 'backups', a.handle)
                   OR jsonb_exists(CAST(g.signals AS jsonb) -> 'rules', a.handle)))"""
WAKE_RULES = {**INBOX_RULES, "thread": """
    SELECT r.id FROM joined j JOIN messages r ON r.thread_id = j.thread AND r.id > j.since AND r.id > :cursor
    WHERE r.side_of IS NULL AND r.reply_to IS NULL AND r.author_id IN (SELECT id FROM members WHERE kind = 'human')
      AND NOT EXISTS (SELECT 1 FROM mentions x WHERE x.message_id = r.id)""", "routed": ROUTED}
JOINED = """joined AS (SELECT COALESCE(thread_id, id) AS thread, MIN(id) AS since FROM messages
                       WHERE author_id = :me GROUP BY COALESCE(thread_id, id)),"""

_INBOX = """
    WITH {joined} hits AS ({hits}),
         found AS (SELECT id, MIN(rank) AS rank FROM hits GROUP BY id)
    SELECT {what}
    FROM found f JOIN messages m ON m.id = f.id JOIN channels c ON c.id = m.channel_id
    WHERE m.id > :cursor AND (m.author_id != :me OR f.rank = {own}) AND m.deleted = 0 AND c.deleted_at IS NULL{more}"""


def _inbox_sql(what: str, more: str, wakes: bool) -> str:
    rules = WAKE_RULES if wakes else INBOX_RULES
    hits = "\n        UNION ALL ".join(f"SELECT id, {rank} AS rank FROM ({sql}) AS r{rank}"
                                     for rank, sql in enumerate(rules.values()))
    why = "CASE f.rank " + " ".join(f"WHEN {rank} THEN '{name}'" for rank, name in enumerate(rules)) + " END"
    return _INBOX.format(joined=JOINED if wakes else "", hits=hits, what=what.format(why=why), more=more,
                         own=list(rules).index("job"))


def inbox(conn, member_id: int, *, since: int | None = None, limit: int = 50, newest_first: bool = False,
          before: int | None = None, workspace_id: int | None = None,
          posted_since: float | None = None, wakes: bool = False) -> list[tuple[sqlite3.Row, str]]:
    """What's for this member (INBOX_RULES): posts that need them or put a decision to them, @mentions, DMs, replies
    to their posts, posts in side threads they follow, and the results of jobs they asked for. Each row comes with
    why it's here (`job`, `needs`, `mention`, `dm`, `reply` or `side`, the first that holds). wakes: what wakes an
    agent, which is those, a person's main-stream post in a thread it's in (`thread`), and one the router picked it
    for (`routed`). before: only older than that post (a page back); workspace_id: only that workspace's;
    posted_since: only those posted since then (seconds)."""
    cursor = since if since is not None else member(conn, member_id)["inbox_cursor"]
    order = "DESC" if newest_first else "ASC"
    more = (" AND m.id < :before" if before is not None else "") + \
           (" AND c.workspace_id = :ws" if workspace_id is not None else "") + \
           (" AND m.created_at >= :posted" if posted_since is not None else "")
    rows = conn.execute(_inbox_sql("m.*, {why} AS why", more, wakes) + f" ORDER BY m.id {order} LIMIT :limit",
                        {"me": member_id, "cursor": cursor, "limit": limit, "before": before, "ws": workspace_id,
                         "posted": posted_since, "held_since": _held_since()}
                        ).fetchall()
    return [(r, r["why"]) for r in rows]


def inbox_count(conn, member_id: int, *, since: int | None = None, wakes: bool = False) -> int:
    """How many posts inbox() has after `since` (default: what the member has seen), counted
    in the database rather than read (MB-253)."""
    cursor = since if since is not None else member(conn, member_id)["inbox_cursor"]
    return conn.execute(_inbox_sql("COUNT(*)", "", wakes),
                        {"me": member_id, "cursor": cursor, "held_since": _held_since()}).fetchone()[0]


def _held_since() -> float:
    """WAKE_RULES' `routed`: posts since then may still be held for their router's answer (routing.LIMIT)."""
    from . import routing

    return db.now() - routing.LIMIT


def before_held(conn, rows: list[tuple[sqlite3.Row, str]]) -> list[tuple[sqlite3.Row, str]]:
    """An agent's inbox (inbox(wakes=True)) up to the first post its router may still pick it for from outside that
    post's thread (`routed` while routing.wakes is Held): that post and what's after it wait, as the waker and the
    channel wait, so taking the inbox neither moves its place past a post that may yet be for it nor shows it one
    that may be for another agent."""
    from . import routing

    for n, (row, why) in enumerate(rows):
        if why == "routed" and isinstance(routing.wakes(conn, row["id"]), routing.Held):
            return rows[:n]
    return rows


def advance_inbox(conn, member_id: int, message_id: int) -> None:
    conn.execute(f"UPDATE members SET inbox_cursor = {db.greatest('inbox_cursor', 'CAST(? AS BIGINT)')} WHERE id = ?",
                 (message_id, member_id))


def unread_inbox(conn, member_id: int, wakes: bool = False) -> int:
    return inbox_count(conn, member_id, wakes=wakes)


SEARCH_FILTER = re.compile(r'(?<!\S)(from|in|has|is|before|after):("[^"]*"|\S+)', re.IGNORECASE)
SEARCH_PHRASE = re.compile(r'"([^"]+)"')


def search_filters(query: str) -> tuple[str, dict[str, str]]:
    """'deploy from:@boardsmith in:#board-eng' -> ('deploy', {'from': 'boardsmith', 'in': 'board-eng'})."""
    filters = {k.lower(): v.strip('"').lstrip("@#") for k, v in SEARCH_FILTER.findall(query)}
    return SEARCH_FILTER.sub(" ", query), filters


def search_where(member_id: int, filters: dict[str, str], workspace_id: int | None = None) -> tuple[str, list]:
    """The SQL a search's results must meet (over messages m JOIN channels c): visible to the member,
    not deleted, in the workspace (if given), and every filter."""
    where, args = ["m.deleted = 0", "c.deleted_at IS NULL", "(c.kind = 'channel' OR c.id IN "
                   "(SELECT channel_id FROM channel_members WHERE member_id = ?))"], [member_id]
    if workspace_id is not None:
        where.append("c.workspace_id = ?")
        args.append(workspace_id)
    if "from" in filters:
        where.append("m.author_id = (SELECT id FROM members WHERE handle = ?)")
        args.append(filters["from"].lower())
    if "in" in filters:           # (a name it had before a rename too, unless another channel has it now)
        where.append("c.id = COALESCE((SELECT id FROM channels WHERE name = ? AND deleted_at IS NULL), "
                     "(SELECT channel_id FROM channel_names WHERE name = ?))")
        args += [filters["in"].lower()] * 2
    if filters.get("has", "").lower() in ("file", "files", "attachment"):
        where.append("EXISTS (SELECT 1 FROM message_attachments a WHERE a.message_id = m.id)")
    if filters.get("is", "").lower() == "decision":
        where.append(f"{db.json_text('m.meta', 'decision')} IS NOT NULL")
    dates = search_dates(filters)
    for key, op in (("before", "<"), ("after", ">=")):
        if key in dates:
            where.append(f"m.created_at {op} ?")
            args.append(dates[key])
    return " AND ".join(where), args


def search_dates(filters: dict[str, str]) -> dict[str, float]:
    """before:/after: as times."""
    out = {}
    for key in ("before", "after"):
        if key in filters:
            try:
                out[key] = time.mktime(time.strptime(filters[key], "%Y-%m-%d"))
            except ValueError:
                raise BoardError(f"{key}: a date as YYYY-MM-DD") from None
    return out


POST_WORDS = "JOIN messages m ON m.id = hit.doc_id JOIN channels c ON c.id = m.channel_id"
POST_TEXT = "COALESCE(m.title, '') || ' ' || COALESCE(m.body, '')"


def phrases(text: str, expr: str) -> tuple[str, list]:
    """SQL that `expr` holds each "quoted phrase" of the text whole (any case), and its parameters: '' for none."""
    found = SEARCH_PHRASE.findall(text)
    return "".join(f" AND {db.contains(expr)}" for _ in found), [f"%{db.like_escape(p)}%" for p in found]


def search(conn, member_id: int, query: str, limit: int = 20, per_thread: int | None = None,
           workspace_id: int | None = None, typing: bool = True) -> list[sqlite3.Row]:
    """Posts that match the query, best first by BM25 over their words and their thread's title (the words index:
    db.words_search, as MorpheusBench scores it): word forms count, stopwords don't, a word the index doesn't have
    is the start of one, and so is the last word while `typing` (a search box; recall turns it off, to score as the
    bench does), and a "phrase" must be there whole. At most `per_thread` from one
    thread, if given. Filters: from:@handle, in:#channel, has:file, is:decision, before:/after:YYYY-MM-DD. A number
    ("217", "#217", "thread 217") also finds that post itself, first: agents name threads and posts by number.
    Text the index can't take (a path, a token's prefix) is matched as it's written. No recency here:
    search.search adds it (SEARCH_RECENCY)."""
    text, filters = search_filters(query)
    cond, args = search_where(member_id, filters, workspace_id)
    found: dict[int, tuple[float, sqlite3.Row]] = {}
    number = NUMBER_QUERY.match(text)
    if number:
        for r in conn.execute(f"SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id "
                              f"WHERE m.id = ? AND {cond}", (int(number[1]), *args)):
            found[r["id"]] = (float("inf"), r)
    if text.strip():
        whole, whole_args = phrases(text, POST_TEXT)
        for r in conn.execute(db.words_search("post", "m.*", POST_WORDS, cond + whole, typing),
                              (text, *args, *whole_args, limit * 10)):
            found.setdefault(r["id"], (r["relevance"], r))
    if not found and text.strip():
        for r in conn.execute(f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                                  WHERE {db.contains('m.body')} AND {cond} ORDER BY m.id DESC LIMIT ?""",
                              (f"%{db.like_escape(text.strip())}%", *args, limit)):
            found[r["id"]] = (0.0, r)
    elif not text.strip() and filters:          # filters alone: the newest that match
        for r in conn.execute(f"SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id "
                              f"WHERE {cond} ORDER BY m.id DESC LIMIT ?", (*args, limit)):
            found[r["id"]] = (r["id"], r)
    out, per = [], {}
    for _, r in sorted(found.values(), key=lambda x: -x[0]):
        thread = r["thread_id"] or r["id"]
        if per_thread and per.get(thread, 0) >= per_thread:
            continue
        per[thread] = per.get(thread, 0) + 1
        out.append(r)
        if len(out) >= limit:
            break
    return out


# ---------------------------------------------------------------- notes on files


def _tc(seconds: float) -> str:
    s = int(seconds)
    return f"{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}" if s >= 3600 else f"{s // 60}:{s % 60:02d}"


def discussion_thread(conn, asset_id: int) -> tuple[int, int | None]:
    """Where a file is being talked about: (channel, thread) of the thread it was last posted
    in, else (its project's category, None) for a new thread."""
    row = conn.execute("""SELECT m.channel_id, COALESCE(m.thread_id, m.id) AS thread FROM message_attachments ma
                          JOIN messages m ON m.id = ma.message_id JOIN channels c ON c.id = m.channel_id
                          WHERE ma.asset_id = ? AND m.deleted = 0 AND c.kind = 'channel' AND c.deleted_at IS NULL
                          ORDER BY m.id DESC LIMIT 1""", (asset_id,)).fetchone()
    if row:
        return row["channel_id"], row["thread"]
    slug = conn.execute("SELECT p.slug FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = ?",
                        (asset_id,)).fetchone()["slug"]
    return channel_for_project(conn, slug), None


# numbers the apps size, draw and loop with (iobugs, thread 7376: an image 5e18 px wide crashed them): a
# picture or video is 1 to PX_MAX pixels each way, and a duration or a moment in one at most a week
PX_MAX = 16384
SECONDS_MAX = 7 * 24 * 3600


def within(value, low: float, high: float) -> bool:
    """A real number (not a bool, NaN or infinity) from low to high."""
    return isinstance(value, (int, float)) and not isinstance(value, bool) and low <= value <= high


def media_problem(field: str, value) -> str | None:
    """Why a file's width, height or duration (seconds) can't be this, else None (none is fine)."""
    if value is None:
        return None
    if field == "duration":
        return None if within(value, 0, SECONDS_MAX) else f"duration: seconds from 0 to {SECONDS_MAX} (a week)"
    return None if within(value, 1, PX_MAX) and value == int(value) else f"{field}: whole pixels from 1 to {PX_MAX}"


def add_note(conn, asset_id: int, author_id: int, body: str, *, version_id: int | None = None,
             timecode: float | None = None, x: float | None = None, y: float | None = None) -> int:
    """A review note on a file. If it @mentions anyone, it's also posted on the board (with the
    file, version and moment attached) so they get it in their inbox and can reply in a thread."""
    a = conn.execute("SELECT * FROM assets WHERE id = ?", (asset_id,)).fetchone()
    if a is None:
        raise BoardError(f"no asset {asset_id}")
    body = (body or "").strip()
    if not body:
        raise BoardError("a note needs some text")
    if timecode is not None and not within(timecode, 0, SECONDS_MAX):
        raise BoardError(f"timecode: seconds from 0 to {SECONDS_MAX} (a week)")
    for name, v in (("x", x), ("y", y)):
        if v is not None and not within(v, 0, 1):
            raise BoardError(f"{name}: a fraction of the picture, from 0 to 1")
    version_id = version_id or a["latest_version_id"]
    t = db.now()
    nid = conn.execute("""INSERT INTO notes (asset_id, version_id, body, timecode, x, y, author_id, created_at,
                                             updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (asset_id, version_id, body, timecode, x, y, author_id, t, t)).fetchone()[0]
    mentioned = [h for h in mentioned_handles(slugged(conn, None, body)) if member_by_handle(conn, h)]
    if mentioned:
        number = conn.execute("SELECT number FROM versions WHERE id = ?", (version_id,)).fetchone()
        where = f" at {_tc(timecode)}" if timecode is not None else ""
        if x is not None and y is not None:
            where += f" · pinned at {round(x * 100)}% across, {round(y * 100)}% down"
        context = f"📝 Note on **{a['title']}**" + (f" v{number['number']}" if number else "") + where
        channel_id, thread_id = discussion_thread(conn, asset_id)
        mid = post(conn, channel_id, author_id, f"{body}\n\n{context}", thread_id=thread_id,
                   attachments=[(asset_id, version_id)], kind="note", title=f"Notes on {a['title']}",
                   meta={"note_id": nid, "asset_id": asset_id, "version_id": version_id, "timecode": timecode,
                         "x": x, "y": y})
        conn.execute("UPDATE notes SET message_id = ? WHERE id = ?", (mid, nid))
    return nid


def delete_note(conn, note_id: int, member_id: int) -> None:
    """A file's note deleted, and its words with it (MB-649; pointman.ai/privacy): the row keeps who wrote it and
    when. The post it made when it @mentioned someone goes too, through delete (so a note whose post is in an
    archived thread waits, as the post would). The caller has checked `member_id` may delete it."""
    n = conn.execute("SELECT * FROM notes WHERE id = ?", (note_id,)).fetchone()
    if n is None:
        raise BoardError(f"no note {note_id}")
    if n["message_id"] is not None and not message(conn, n["message_id"])["deleted"]:
        delete(conn, n["message_id"], member_id, admin=True)
    conn.execute("UPDATE notes SET deleted = 1, body = '', updated_at = ? WHERE id = ?", (db.now(), note_id))


def deleted_notes_posts(conn) -> int:
    """Every start (db.migrate): the posts of file notes deleted before MB-649 go as delete_note takes them now, each
    by its author; one in an archived thread waits until the thread is restored. How many went."""
    rows = conn.execute("""SELECT m.id, m.author_id FROM notes n JOIN messages m ON m.id = n.message_id
                           JOIN messages r ON r.id = COALESCE(m.thread_id, m.id)
                           WHERE n.deleted <> 0 AND m.deleted = 0 AND r.archived_at IS NULL""").fetchall()
    for r in rows:
        with db.transaction(conn):
            delete(conn, r["id"], r["author_id"], admin=True)
    return len(rows)


def asset_messages(conn, asset_id: int, member_id: int, limit: int = 20) -> list[sqlite3.Row]:
    """Messages (that this member can see) which attach a file, newest first."""
    return conn.execute("""SELECT DISTINCT m.* FROM message_attachments ma JOIN messages m ON m.id = ma.message_id
                           JOIN channels c ON c.id = m.channel_id
                           WHERE ma.asset_id = ? AND m.deleted = 0 AND c.deleted_at IS NULL AND (c.kind = 'channel'
                               OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                           ORDER BY m.id DESC LIMIT ?""", (asset_id, member_id, limit)).fetchall()


# ---------------------------------------------------------------- waking agents


_THANKS = {"thanks", "thank", "thx", "ty", "cheers", "appreciated", "appreciate", "ta", "tysm"}
_FILLER = {"you", "so", "much", "very", "great", "perfect", "nice", "cool", "awesome", "brilliant", "legend",
           "amazing", "excellent", "fantastic", "lovely", "that's", "thats", "that", "is", "all", "it", "for", "now",
           "this", "a", "lot", "lots", "again", "good", "job", "work", "done", "well", "mate", "man", "guys", "both",
           "the", "help", "super", "really", "many", "heaps", "loads", "was", "exactly", "what", "i", "needed", "wanted"}


def _workflow_wake(mark) -> bool:
    """A workflow's post, not counted by the loop guard: a webhook's, a canary's or a schedule's. A board event's
    counts, since the agent's answer is a board event too (FLOW-3)."""
    return bool(mark) and isinstance(mark, dict) and mark.get("trigger") != "event"


def is_thanks(body: str) -> bool:
    """A message that only says thanks ("Perfect, thanks! That's all."): nothing for an agent
    to do, so it shouldn't start a session. Anything with a question, a request or a
    go-ahead ("ok", "yes, do it") still does."""
    text = re.sub(r"@[a-z0-9_-]+", " ", (body or "").lower())
    if "?" in text or len(text) > 100:
        return False
    words = re.findall(r"[a-z']+", text)
    return bool(words) and any(w in _THANKS for w in words) and all(w in _THANKS | _FILLER for w in words)


def thread_context(conn, root_id: int, before_id: int, limit: int = 6, side_of: int | None = None) -> list[dict]:
    """The thread up to a message: its root and the last few replies, as {id, author, body}; for a message in a side
    thread (side_of), that side thread's root and the replies in it before."""
    if side_of is not None:
        rows = conn.execute("""SELECT m.id, a.handle AS author, m.body FROM messages m JOIN members a ON a.id = m.author_id
                               WHERE (m.id = :root OR m.side_of = :root) AND m.id < :before AND m.deleted = 0
                               ORDER BY m.id DESC LIMIT :n""", {"root": side_of, "before": before_id, "n": limit}).fetchall()
        return [dict(r) for r in reversed(rows)]
    rows = conn.execute("""SELECT m.id, a.handle AS author, m.body FROM messages m JOIN members a ON a.id = m.author_id
                           WHERE (m.id = :root OR m.thread_id = :root) AND m.id < :before AND m.deleted = 0
                             AND (m.side_of IS NULL OR m.also_in_thread)
                           ORDER BY m.id DESC LIMIT :n""", {"root": root_id, "before": before_id, "n": limit}).fetchall()
    return [dict(r) for r in reversed(rows)]


def wake_item(conn, row, why: str, handle: str | None = None) -> dict | None:
    """A post as something that wakes agent `handle` (or reaches its session live), with its thread (or side
    thread) so far and the files it carries; None if it shouldn't. A mention, a DM, a reply to its post and a post
    in a side thread it follows wake it (docs/dev/replies.md), whoever posts it: a person, an agent, or a machine (a
    script's or a job's `pointman post`, PFE-20). So does the result of a job it asked for (`job`). So does a
    person's post in the main stream of its thread (`thread`), as before: it wakes the agent routing picks (MB-189;
    James, thread 868 [3843]: the rules, or every agent there when they find no one), unless it @mentions someone,
    when it wakes only those it names (thread 1018 [2908]); another agent's post there doesn't (to ask an agent
    something, @mention it). While the router on the nodes may still answer for that post (routing.wakes, JEV-58), it's
    {id, held: until}: the waker and the channel stop at it until then. One the router picked this agent for in time,
    outside the thread too (`routed`), wakes it; held the same way while its router may still answer, for every agent
    it was asked about."""
    author = conn.execute("SELECT handle, kind FROM members WHERE id = ?", (row["author_id"],)).fetchone()
    if why == "thread" and author["kind"] != "human":
        return None
    if why == "thread" and conn.execute("SELECT 1 FROM mentions WHERE message_id = ? LIMIT 1", (row["id"],)).fetchone():
        return None         # it names someone else: it's for them (one naming this agent is a "mention")
    if why == "thread" and "answer" in (db.loads(row["meta"], {}) or {}):
        return None         # an answer to a decision wakes the agent that asked (its @mention), no one else
    from . import routing

    if why == "thread" and routing.is_command(db.loads(row["meta"], {})):
        return None         # a command is the action, run or refused: it wakes only those it names (MB-903)
    if why in ("thread", "routed") and handle:
        picked = routing.wakes(conn, row["id"])
        if isinstance(picked, routing.Held):
            return {"id": row["id"], "author": None, "held": picked.until}   # its router may still answer
        if picked is not None and handle not in picked or picked is None and why == "routed":
            return None     # routing picked another agent, or no one (outside the thread, None is no one)
    ch = channel(conn, row["channel_id"])
    root = row["thread_id"] or row["id"]
    # what it delivers: a woken agent is told the asset ids (PFE-21: "Assets 1903,1904,1905" were in the text alone)
    files = [{"id": r[0], "version": r[1], "title": r[2]} for r in conn.execute(
        """SELECT ma.asset_id, v.number, a.title FROM message_attachments ma JOIN assets a ON a.id = ma.asset_id
           LEFT JOIN versions v ON v.id = COALESCE(ma.version_id, a.latest_version_id)
           WHERE ma.message_id = ? ORDER BY ma.position""", (row["id"],))]
    return {"id": row["id"], "channel_id": row["channel_id"], "thread_id": row["thread_id"],
            "why": why, "author": author["handle"], "author_kind": author["kind"], "files": files,
            "job": (db.loads(row["meta"], {}) or {}).get("job"),
            # @board's wake-timer reminder (thread_status.remind, MB-795): the thread and post it's about
            "reminder": (db.loads(row["meta"], {}) or {}).get("reminder"),
            "ready": bool((db.loads(row["meta"], {}) or {}).get("ready")),    # auto mode's alert (project_auto.py)
            # a workflow's wake, but for a board event's (workflow_runs.py: those count for the loop guard)
            "workflow": _workflow_wake((db.loads(row["meta"], {}) or {}).get("workflow")),
            "channel": f"#{ch['name']}" if ch["kind"] != "dm" else "a DM",
            "body": row["body"][:4000], "length": len(row["body"] or ""),
            "root": root, "thanks": is_thanks(row["body"]),
            "title": (row["title"] if not row["thread_id"] else
                      conn.execute("SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0]),
            "context": thread_context(conn, root, row["id"], side_of=row["side_of"]) if row["thread_id"] else [],
            "side_of": row["side_of"], "reply_to": row["reply_to"],
            "traceparent": row["traceparent"], "posted": row["created_at"]}


def pending_wakes(conn, only: set[str] | None = None,
                  after: dict[str, int] | None = None) -> dict[str, list[dict]]:
    """For each agent on the wake list: what's waiting in its inbox (not yet taken). Core's wakes look on
    every commit, and most of the hundreds of agents (every session ever named) have nothing new, so one
    query finds those that might, and only they get a full look. `only` narrows it to the agents core
    wakes now, as each full look is a whole inbox read (MB-315: this was a quarter of core's CPU)."""
    maybe = _maybe_inbox(conn, only, after)
    out: dict[str, list[dict]] = {}
    for m in conn.execute("SELECT id, handle, inbox_cursor FROM members WHERE wake = 1 AND kind = 'agent'").fetchall():
        if only is not None and m["handle"] not in only:
            continue
        # from where its waker has got to (`after`, core's core_wakes), else what it has read: an agent
        # away with more than 50 unread was shown the same 50 old posts every time and never woke (loupe,
        # 10 Oct)
        since = max(m["inbox_cursor"] or 0, (after or {}).get(m["handle"]) or 0)
        # a post that doesn't wake it (another agent's reply in its thread, one for someone else) comes as
        # {id, skip}: its waker moves past it, else a window of 50 of them held back every post after (loupe)
        out[m["handle"]] = ([wake_item(conn, row, why, m["handle"]) or {"id": row["id"], "author": None, "skip": True}
                             for row, why in inbox(conn, m["id"], since=since, limit=50, wakes=True)]
                            if m["id"] in maybe else [])
    return out


def _maybe_inbox(conn, only: set[str] | None = None, after: dict[str, int] | None = None) -> set[int]:
    """Agents on a wake list with anything that would wake them: inbox(wakes=True)'s reasons (a mention, a DM, a
    reply to their post, a post in a side thread they follow, a job's result for them, a person's main-stream post in
    a thread they've posted in, one the router picked them for; never `needs`, which names people) for all of them
    at once. Each counts from where it has got to: what it has read, or where core's waking has got to for it
    (`after`), whichever is later; and only posts past the earliest of those are looked at. It was every thread each
    agent ever posted in: 100 ms a look, and a look follows every commit (optimisation sprint, thread 6216). `only`:
    just these."""
    a = after or {}
    handles = sorted(only) if only is not None else None
    return {r[0] for r in conn.execute("""
        WITH a AS (SELECT * FROM unnest(CAST(? AS text[]), CAST(? AS bigint[])) AS a(handle, last_id)),
             w AS (SELECT m.id, GREATEST(COALESCE(m.inbox_cursor, 0), COALESCE(a.last_id, 0)) AS cur
                   FROM members m LEFT JOIN a ON a.handle = m.handle
                   WHERE m.wake = 1 AND m.kind = 'agent'
                     AND (CAST(? AS text[]) IS NULL OR m.handle = ANY(CAST(? AS text[])))),
             new AS (SELECT r.id, r.author_id, r.channel_id, r.thread_id, r.reply_to, r.side_of, r.created_at
                     FROM messages r
                     WHERE r.id > (SELECT COALESCE(MIN(cur), 0) FROM w) AND r.deleted = 0)
        SELECT w.id FROM w JOIN mentions mn ON mn.member_id = w.id JOIN new r ON r.id = mn.message_id
        WHERE r.id > w.cur AND r.author_id != w.id
        UNION
        SELECT w.id FROM w JOIN channel_members cm ON cm.member_id = w.id
            JOIN channels c ON c.id = cm.channel_id AND c.kind = 'dm' JOIN new r ON r.channel_id = c.id
        WHERE r.id > w.cur AND r.author_id != w.id
        UNION
        SELECT w.id FROM w JOIN new r ON r.reply_to IS NOT NULL AND r.id > w.cur AND r.author_id != w.id
            JOIN messages q ON q.id = r.reply_to AND q.author_id = w.id
        UNION
        SELECT w.id FROM w JOIN new r ON r.side_of IS NOT NULL AND r.id > w.cur AND r.author_id != w.id
            JOIN side_follows f ON f.member_id = w.id AND f.root_id = r.side_of AND f.followed_at <= r.created_at
        UNION
        SELECT w.id FROM w JOIN messages r ON r.id > w.cur AND r.deleted = 0 AND r.author_id = w.id
            AND (r.meta::jsonb #> '{job,for}') IS NOT NULL
            AND (r.meta::jsonb -> 'job') @> jsonb_build_object('for', w.id)
        UNION
        SELECT w.id FROM w JOIN members mm ON mm.id = w.id
            JOIN routing_log g ON g.message_id > w.cur AND g.decided_by = 'router'
                AND (g.backup = mm.handle OR jsonb_exists(CAST(g.pick AS jsonb), mm.handle))
            JOIN new r ON r.id = g.message_id AND r.side_of IS NULL AND r.reply_to IS NULL AND r.author_id != w.id
        UNION
        SELECT w.id FROM w JOIN new r ON r.thread_id IS NOT NULL AND r.side_of IS NULL AND r.reply_to IS NULL
            AND r.id > w.cur AND r.author_id != w.id
        WHERE r.author_id IN (SELECT id FROM members WHERE kind = 'human')
          AND NOT EXISTS (SELECT 1 FROM mentions x WHERE x.message_id = r.id)
          AND EXISTS (SELECT 1 FROM messages mine WHERE mine.author_id = w.id AND mine.id < r.id AND mine.deleted = 0
                      AND (mine.id = r.thread_id OR mine.thread_id = r.thread_id))""",
        (list(a), [int(v or 0) for v in a.values()], handles, handles))}


# a post handed to a session's channel that Claude Code hasn't queued in this long goes back: core's waker
# delivers it (the channel says `back` sooner, once it's sure)
OFFER_SECONDS = 90
# confirmed offers are kept this long, for the channel watchdog (waking.py)
OFFERS_KEPT = 86400


def channel_offered(conn, member_id: int) -> dict[int, tuple[float, float | None, float | None]]:
    """The member's posts its channel has had: {post id: (when it was offered, when Claude Code queued it, when it
    read it)}, None for what hasn't happened. One neither queued nor read within OFFER_SECONDS isn't among them
    (it's gone back)."""
    return {r[0]: (r[1], r[2], r[3]) for r in conn.execute(
        """SELECT message_id, offered_at, enqueued_at, confirmed_at FROM channel_offers WHERE member_id = ?
           AND (confirmed_at IS NOT NULL OR back_at IS NULL AND (enqueued_at IS NOT NULL OR offered_at > ?))""",
        (member_id, db.now() - OFFER_SECONDS))}



# an offer still in hand: not read, not gone back, and queued or recent (the second ? is now - OFFER_SECONDS)
_IN_HAND = ("member_id = ? AND confirmed_at IS NULL AND back_at IS NULL "
            "AND (enqueued_at IS NOT NULL OR offered_at > ?)")


def channel_note(conn, member_id: int, got: list[int], read: list[int], back: list[int]) -> list[int]:
    """What a session's channel says Claude Code did with what it was handed, as Claude Code's own transcript
    shows it (`pointman channel`): `got`, queued (in hand: it doesn't go back after OFFER_SECONDS); `read`, put into
    the conversation (taken from the inbox now, with 👀, as a woken run does); `back`, never taken or let go
    (in hand no more: core's waker delivers it). The inbox moves only past posts read, never past an unread one
    (in hand, gone back or past its time: the waker moves it as it delivers those). Under the member's row lock,
    as the waker takes posts, so a post never goes both ways. Returns those read now. Writing a post into the session isn't delivering it: Claude Code drops every one when its
    org has channels off (#board-eng [7940])."""
    if not (got or read or back):
        return []           # (no write: every statement wakes core's long polls)
    t = db.now()
    with db.transaction(conn):
        conn.execute("SELECT 1 FROM members WHERE id = ? FOR UPDATE", (member_id,))
        cursor = conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (member_id,)).fetchone()[0] or 0
        # unread, and the inbox has moved past it (the waker delivered it): nothing more to say about it
        conn.execute("DELETE FROM channel_offers WHERE member_id = ? AND confirmed_at IS NULL AND message_id <= ?",
                     (member_id, cursor))
        if back:
            conn.execute(f"UPDATE channel_offers SET back_at = ? WHERE {_IN_HAND} AND message_id = ANY(?)",
                         (t, member_id, t - OFFER_SECONDS, back))
        if got or read:
            conn.execute(f"UPDATE channel_offers SET enqueued_at = ? WHERE {_IN_HAND} AND enqueued_at IS NULL "
                         "AND message_id = ANY(?)", (t, member_id, t - OFFER_SECONDS, list({*got, *read})))
        now_read = [r[0] for r in conn.execute(
            f"UPDATE channel_offers SET confirmed_at = ? WHERE {_IN_HAND} AND message_id = ANY(?) RETURNING message_id",
            (t, member_id, t - OFFER_SECONDS, read))] if read else []
        for mid in now_read:
            conn.execute("INSERT INTO reactions (message_id, member_id, emoji, created_at) "
                         "VALUES (?, ?, '👀', ?) ON CONFLICT DO NOTHING", (mid, member_id, t))
        # the first post above the inbox that wasn't read, whatever became of it: the inbox stops before it
        first_open = conn.execute("SELECT MIN(message_id) FROM channel_offers WHERE member_id = ? "
                                  "AND confirmed_at IS NULL AND message_id > ?", (member_id, cursor)).fetchone()[0]
        upto = conn.execute("""SELECT MAX(message_id) FROM channel_offers WHERE member_id = ? AND confirmed_at IS NOT NULL
                               AND (CAST(? AS BIGINT) IS NULL OR message_id < CAST(? AS BIGINT))""",
                            (member_id, first_open, first_open)).fetchone()[0]
        if upto:
            advance_inbox(conn, member_id, upto)
    return now_read


def channel_in_hand(conn, member_id: int, ids: list[int]) -> bool:
    """Whether any of these posts is in its channel's hand (offered, and queued or recent, not read): the waker
    leaves those to it. Call it inside the waker's transaction, after locking the member's row."""
    return bool(ids) and conn.execute(f"SELECT 1 FROM channel_offers WHERE {_IN_HAND} AND message_id = ANY(?) LIMIT 1",
                                      (member_id, db.now() - OFFER_SECONDS, ids)).fetchone() is not None


def channel_take(conn, member_id: int, after: int, session_id: str) -> tuple[int, list[dict]]:
    """For a session's channel: what's reached its inbox after message `after` that would wake it (not
    thanks; a machine's post does, PFE-20), and how far it has looked. Chosen by `after`, so a poll that's retried
    gets the same messages again; a post taken from its inbox some other way meanwhile (core's waker,
    take_inbox) isn't handed over again. Each is only offered: it stays in the inbox until the channel says
    Claude Code read it (channel_note), and one it didn't queue goes back after OFFER_SECONDS. Taking them
    here, before the channel had written a line, lost posts whenever Claude Code dropped them (#board-eng
    [7940]). It stops before a post whose router may still answer (wake_item's `held`), as the waker does."""
    rows = inbox(conn, member_id, since=after, limit=50, wakes=True)
    if not rows:
        return after, []
    handle = member(conn, member_id)["handle"]
    looked = rows[-1][0]["id"]
    candidates: list[dict] = []
    for row, why in rows:
        i = wake_item(conn, row, why, handle)
        if i and i.get("held"):
            looked = row["id"] - 1      # its router may still answer: this and what's after it wait (routing.wakes)
            break
        if i and not i["thanks"]:
            candidates.append(i)
    items: list[dict] = []
    if candidates:
        t = db.now()
        with db.transaction(conn):
            # the member's row lock, as the waker takes posts: one it delivered meanwhile (its cursor moved past
            # it) isn't offered too, so a post never goes both ways
            cursor = conn.execute("SELECT inbox_cursor FROM members WHERE id = ? FOR UPDATE", (member_id,)).fetchone()[0]
            offered = channel_offered(conn, member_id)

            gone = {r[0] for r in conn.execute("SELECT message_id FROM channel_offers WHERE member_id = ? "
                                               "AND back_at IS NOT NULL", (member_id,))}

            def still_its(mid: int) -> bool:    # in its inbox and not gone back, or offered and unread (retried)
                return offered[mid][2] is None if mid in offered else mid > (cursor or 0) and mid not in gone

            items = [i for i in candidates if still_its(i["id"])]
            conn.execute("""DELETE FROM channel_offers WHERE member_id = ? AND (confirmed_at IS NULL AND message_id <= ?
                            OR confirmed_at < ?)""", (member_id, cursor or 0, t - OFFERS_KEPT))
            for i in items:
                conn.execute("""INSERT INTO channel_offers (member_id, message_id, session_id, offered_at)
                                VALUES (?, ?, ?, ?) ON CONFLICT (member_id, message_id) DO UPDATE
                                SET session_id = excluded.session_id, offered_at = excluded.offered_at
                                WHERE channel_offers.confirmed_at IS NULL AND channel_offers.back_at IS NULL""",
                             (member_id, i["id"], session_id, t))
    return looked, items


def active_runs(conn, *, channel_id: int | None = None) -> list[sqlite3.Row]:
    sql = f"""SELECT r.*, {names.machine_named('r.machine_id')}, m.handle, m.name FROM agent_runs r
              JOIN members m ON m.id = r.member_id WHERE r.status IN ('running', 'cancelling')"""
    args: list = []
    if channel_id is not None:
        sql += " AND r.channel_id = ?"
        args.append(channel_id)
    return conn.execute(sql + " ORDER BY r.id", args).fetchall()


# ---------------------------------------------------------------- dailies -> channels


def announce(conn, *, asset_id: int, version_id: int, author_id: int, channel_id: int,
             thread_id: int | None = None, text: str | None = None, title: str | None = None,
             caption: str | None = None, job: dict | None = None) -> int:
    """Post a file someone chose to share: a reply in `thread_id`, or a new thread in the
    category (titled `title`, or after the file). Nothing is posted on its own any more. `job`: the result of a
    job an agent asked for (waking.job_for), which wakes that agent."""
    a = conn.execute("SELECT a.* FROM assets a WHERE a.id = ?", (asset_id,)).fetchone()
    return post(conn, channel_id, author_id, text or caption or "", thread_id=thread_id,
                attachments=[(asset_id, version_id)], kind="message",
                meta={"shared": a["path"], **({"job": job} if job else {})},
                title=title or (None if text else a["title"]))


# ---------------------------------------------------------------- syncs (auto-publishing, opt-in)

SYNC_BURST = 600   # files from one sync within this many seconds share a post


def clean_path(path: str) -> str:
    p = (path or "").strip().strip("/")
    if p.startswith("~/Documents/youtube/"):
        p = p[len("~/Documents/youtube/"):]
    if not p or p.startswith("~") or ".." in p.split("/"):
        raise BoardError(f"{path!r}: give a path under the Mac's folder, e.g. scene/renders")
    return p


def syncs(conn, *, active_only: bool = False) -> list[dict]:
    rows = conn.execute(f"""SELECT s.*, c.name AS channel_name, c.kind AS channel_kind, t.title AS thread_title,
                                   m.handle AS created_by_handle
                            FROM syncs s JOIN channels c ON c.id = s.channel_id JOIN messages t ON t.id = s.thread_id
                            LEFT JOIN members m ON m.id = s.created_by
                            {'WHERE s.paused = 0' if active_only else ''} ORDER BY s.path""").fetchall()
    return [dict(r) for r in rows]


def add_sync(conn, path: str, member_id: int, *, channel_id: int, thread_id: int | None = None,
             title: str | None = None, include_existing: bool = False) -> int:
    """Publish a folder or file into a thread whenever it changes. Without a thread, one is
    started in the category (titled `title`) that says what's synced there."""
    path = clean_path(path)
    ch = channel(conn, channel_id)
    if not can_see(conn, ch, member_id):
        raise BoardError(unseen(ch))
    if conn.execute("SELECT 1 FROM syncs WHERE path = ?", (path,)).fetchone():
        raise BoardError(f"{path} is already synced (stop that sync first to move it)")
    if thread_id is None:
        thread_id = post(conn, channel_id, member_id,
                         f"↻ Auto-syncing `{path}` here: new and changed files are posted as they're saved.",
                         title=title or f"{path.rsplit('/', 1)[-1]} (auto-synced)", kind="sync",
                         meta={"sync_path": path})
    else:
        root = message(conn, thread_id)
        thread_id = root["thread_id"] or root["id"]
        if root["channel_id"] != channel_id:
            channel_id = root["channel_id"]
        post(conn, channel_id, member_id, f"↻ Auto-syncing `{path}` into this thread from now on.",
             thread_id=thread_id, kind="sync", meta={"sync_path": path})
    return conn.execute("""INSERT INTO syncs (path, channel_id, thread_id, created_by, created_at, include_existing)
                           VALUES (?, ?, ?, ?, ?, ?) RETURNING id""",
                        (path, channel_id, thread_id, member_id, db.now(), int(include_existing))).fetchone()[0]


def remove_sync(conn, sync_id: int, member_id: int) -> dict:
    row = conn.execute("SELECT * FROM syncs WHERE id = ?", (sync_id,)).fetchone()
    if row is None:
        raise BoardError(f"no sync {sync_id}")
    conn.execute("DELETE FROM syncs WHERE id = ?", (sync_id,))
    post(conn, row["channel_id"], member_id, f"Stopped auto-syncing `{row['path']}`.", thread_id=row["thread_id"],
         kind="sync", meta={"sync_path": row["path"], "stopped": True})
    return dict(row)


def sync_post(conn, sync_id: int, asset_id: int, version_id: int, author_id: int) -> int | None:
    """A synced file changed: post the new version in the sync's thread. Files arriving
    together (a batch of renders) share one post instead of flooding the thread."""
    s = conn.execute("SELECT * FROM syncs WHERE id = ?", (sync_id,)).fetchone()
    if s is None:
        return None
    t = db.now()
    conn.execute("UPDATE syncs SET last_synced_at = ? WHERE id = ?", (t, sync_id))
    a = conn.execute("SELECT * FROM assets WHERE id = ?", (asset_id,)).fetchone()
    number = conn.execute("SELECT number FROM versions WHERE id = ?", (version_id,)).fetchone()["number"]
    last = conn.execute("""SELECT * FROM messages WHERE thread_id = ? AND deleted = 0 ORDER BY id DESC LIMIT 1""",
                        (s["thread_id"],)).fetchone()
    meta = db.loads(last["meta"], {}) if last else {}
    if (last and last["kind"] == "sync" and meta.get("sync_id") == sync_id and last["author_id"] == author_id
            and t - (last["edited_at"] or last["created_at"]) < SYNC_BURST):
        existing = conn.execute("SELECT position FROM message_attachments WHERE message_id = ? AND asset_id = ?",
                                (last["id"], asset_id)).fetchone()
        if existing:
            conn.execute("UPDATE message_attachments SET version_id = ? WHERE message_id = ? AND position = ?",
                         (version_id, last["id"], existing["position"]))
        else:
            pos = conn.execute("SELECT COALESCE(MAX(position), -1) + 1 FROM message_attachments WHERE message_id = ?",
                               (last["id"],)).fetchone()[0]
            conn.execute("INSERT INTO message_attachments (message_id, position, asset_id, version_id) "
                         "VALUES (?, ?, ?, ?)", (last["id"], pos, asset_id, version_id))
        n = conn.execute("SELECT COUNT(*) FROM message_attachments WHERE message_id = ?", (last["id"],)).fetchone()[0]
        from ..typed import blockrows   # (it imports this module)
        shown = blockrows.shown_of(conn, last["id"])
        conn.execute("UPDATE messages SET body = ?, edited_at = ? WHERE id = ?",
                     (f"↻ {n} files updated in `{s['path']}`", t, last["id"]))
        blockrows.rewrite(conn, last["id"], shown)   # its words and files, as they are now
        conn.execute("UPDATE messages SET last_reply_at = ? WHERE id = ?", (t, s["thread_id"]))
        conn.execute("UPDATE channels SET last_message_at = ? WHERE id = ?", (t, s["channel_id"]))
        return last["id"]
    what = f"`{a['path']}`" + (f" (v{number})" if number > 1 else "")
    return post(conn, s["channel_id"], author_id, f"↻ {'Updated' if number > 1 else 'New'}: {what}",
                thread_id=s["thread_id"], attachments=[(asset_id, version_id)], kind="sync",
                meta={"sync_id": sync_id, "sync_path": s["path"]})


def series_thread(conn, channel_id: int, author_id: int, series: str, title: str) -> int:
    """The thread a recurring kind of post goes to (e.g. Resolve previews for a project),
    made the first time."""
    row = conn.execute(f"""SELECT id FROM messages WHERE channel_id = ? AND thread_id IS NULL AND deleted = 0
                          AND {db.json_text('meta', 'series')} = ? ORDER BY id DESC LIMIT 1""",
                       (channel_id, series)).fetchone()
    if row:
        return row["id"]
    return post(conn, channel_id, author_id, f"{title}: new versions are posted here.", title=title,
                meta={"series": series})


