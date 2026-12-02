"""The move to the flatter board (docs/dev/flatter-board.md "Storage plan", MB-823; run by MB-828's release), once.

A board from before keeps its threads as root rows of `messages` (thread_id NULL), its channels as lists of threads
(`channels`, #board-eng), side threads as posts with side_of, and one DM channel per set of people holding a titled
thread per topic. After it, a thread's id is its channel's (the same N), a side thread is the thread of its first
post, the old channels have left the model (each person gets a group per old channel instead), and a DM is one
channel per set of people whose old threads are its posts, each with that thread's other posts as its replies.

pg.create_schema calls `move` before pg.SCHEMA when it finds the old shape (messages.thread_id), in the same
transaction: a board starts in the new shape or not at all, and once moved the old shape is gone, so it can't run
twice. Nothing fires while it runs (the affected tables' triggers are dropped first, and pg.SCHEMA makes them again
right after), and `events` starts empty with its ids carrying on, so an app's next long poll starts clean.

scripts/rehearse-flatter-board runs it on a copy of a board and prints `counts` before and after."""

from __future__ import annotations

import json
import logging
import re
import time

log = logging.getLogger("messageboard.flatten")

DAYS = 7                     # a person is in a channel they posted in or read in this long (Questions 1, loupe
                             # [33099]; 7, not 14: James's sidebar came to 85 channels in the rehearsal, loupe [77212])
NAME_MAX = 200               # a channel's name, at most (conversations.proto: Channel.name)
SUFFIX = " · "               # a repeated name gets its old channel's name after this: "Planning · board-eng"

# tables whose user triggers are dropped before the move: pg.SCHEMA makes every one of them again, as CREATE OR
# REPLACE TRIGGER, once the move is done (tests/test_flatten.py checks a moved board's schema against a new one's)
TRIGGERED = ("messages", "channels", "channel_members", "channel_names", "thread_reads", "side_follows",
             "thread_presence", "thread_pins", "thread_status", "note_threads", "syncs", "agent_runs", "secrets",
             "calls", "unheard", "memories", "run_events", "items", "github_watches", "github_follows", "questions",
             "terminals", "permission_requests", "post_pins", "events", "reactions", "item_runs", "engagement",
             "nav_counters", "text_refs")
# functions only the old shape had
OLD_FUNCTIONS = ("events_thread_read", "events_thread_present", "events_thread_archived", "events_side",
                 "events_thread_status")
# columns that held a thread's id and now hold its channel's: (table, old column, nullable). Their values stay,
# except a merged DM thread's, which become its DM's
THREAD_COLUMNS = (("syncs", "thread_id", False), ("agent_runs", "thread_id", True), ("secrets", "thread_id", True),
                  ("calls", "thread_id", False), ("unheard", "thread_id", False), ("memories", "thread_id", True),
                  ("run_events", "thread_id", True), ("items", "thread_id", True), ("github_watches", "thread_id", False),
                  ("questions", "thread", False), ("terminals", "thread", True), ("permission_requests", "thread", False))
# of those, the ones that also held an old channel's id, dropped once the rows are moved
OLD_CHANNEL_COLUMNS = ("syncs", "agent_runs", "secrets", "calls", "questions", "permission_requests")
# the thread tables renamed for their channels: (old, new, old key column)
RENAMED = (("thread_presence", "channel_presence", "thread_id"), ("thread_pins", "channel_pins", "thread_id"),
           ("thread_status", "channel_status", "thread_id"), ("note_threads", "note_channels", "thread_id"))
# where a channel (an old thread) is referenced by a foreign key once moved
CHANNEL_KEYS = (("messages", "channel_id"), ("channel_members", "channel_id"), ("group_channels", "channel_id"),
                ("syncs", "channel_id"), ("agent_runs", "channel_id"), ("secrets", "channel_id"),
                ("calls", "channel_id"), ("github_watches", "channel_id"), ("github_follows", "channel_id"),
                ("channel_presence", "channel_id"), ("channel_pins", "channel_id"))


def needed(raw) -> bool:
    """A board in the old shape: its posts still have thread_id."""
    return raw.execute("""SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
                          AND table_name = 'messages' AND column_name = 'thread_id'""").fetchone() is not None


def move(raw, now: float | None = None) -> dict:
    """Moves a board from the old shape to the new, in the caller's transaction (raw: a psycopg connection,
    pg.create_schema's). Returns what it moved, for the log and the rehearsal."""
    now = now or time.time()
    x = raw.execute
    moved: dict = {}

    # ---- out of the way: triggers, the old functions, and every foreign key to an old channel
    for (tbl, name) in x("""SELECT c.relname, t.tgname FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid
                             JOIN pg_namespace n ON n.oid = c.relnamespace
                             WHERE NOT t.tgisinternal AND n.nspname = current_schema()
                               AND c.relname = ANY(%s)""", (list(TRIGGERED),)).fetchall():
        x(f'DROP TRIGGER "{name}" ON "{tbl}"')
    for f in OLD_FUNCTIONS:
        x(f"DROP FUNCTION IF EXISTS {f}()")
    for (tbl, name) in x("""SELECT conrelid::regclass::text, conname FROM pg_constraint
                             WHERE contype = 'f' AND confrelid = 'channels'::regclass""").fetchall():
        x(f'ALTER TABLE {tbl} DROP CONSTRAINT "{name}"')
    x("ALTER TABLE channels RENAME TO old_channels")
    x("ALTER TABLE channel_members RENAME TO old_channel_members")
    for idx in ("channels_workspace", "channels_name_live"):
        x(f"DROP INDEX IF EXISTS {idx}")
    x("ALTER TABLE old_channels RENAME CONSTRAINT channels_pkey TO old_channels_pkey")
    x("ALTER TABLE old_channels DROP CONSTRAINT IF EXISTS channels_dm_key_key")
    x("ALTER TABLE old_channel_members RENAME CONSTRAINT channel_members_pkey TO old_channel_members_pkey")
    for tbl in ("old_channels", "old_channel_members"):      # their names are the new tables' (members, members)
        for (name,) in x("SELECT conname FROM pg_constraint WHERE conrelid = %s::regclass AND contype = 'f'",
                         (tbl,)).fetchall():
            x(f'ALTER TABLE {tbl} DROP CONSTRAINT "{name}"')
    x("DROP TABLE channel_names")

    # ---- the new tables (pg.SCHEMA's shape; its indexes come with pg.SCHEMA right after)
    x("""CREATE TABLE channels (
            id bigint PRIMARY KEY,
            workspace_id bigint NOT NULL DEFAULT 1,
            kind text NOT NULL DEFAULT 'channel',
            name text,
            topic text,
            dm_key text UNIQUE,
            item_id bigint,
            created_by bigint REFERENCES members(id),
            created_at double precision NOT NULL,
            last_post_id bigint,
            last_post_at double precision,
            post_count bigint NOT NULL DEFAULT 0,
            archived_at double precision,
            archived_by bigint REFERENCES members(id))""")
    x("""CREATE TABLE channel_members (
            channel_id bigint NOT NULL REFERENCES channels(id),
            member_id bigint NOT NULL REFERENCES members(id),
            joined_at double precision NOT NULL,
            left_at double precision,
            last_read bigint NOT NULL DEFAULT 0,
            PRIMARY KEY (channel_id, member_id))""")
    x("""CREATE TABLE groups (
            id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
            workspace_id bigint NOT NULL,
            member_id bigint NOT NULL REFERENCES members(id),
            name text NOT NULL,
            rank text COLLATE "C" NOT NULL,
            folded boolean NOT NULL DEFAULT false)""")
    x("""CREATE TABLE group_channels (
            member_id bigint NOT NULL REFERENCES members(id),
            channel_id bigint NOT NULL REFERENCES channels(id),
            group_id bigint NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
            rank text COLLATE "C" NOT NULL,
            PRIMARY KEY (member_id, channel_id))""")

    # ---- a channel for each thread outside DMs: its title its name, its old channel's workspace. One in a
    # deleted old channel is archived as that channel was deleted (shipwright [33283], [33284])
    x("""INSERT INTO channels (id, workspace_id, kind, name, created_by, created_at, archived_at, archived_by)
         SELECT r.id, oc.workspace_id, 'channel', coalesce(r.title, ''), r.author_id, r.created_at,
                coalesce(r.archived_at, oc.deleted_at),
                CASE WHEN r.archived_at IS NOT NULL THEN r.archived_by ELSE oc.deleted_by END
         FROM messages r JOIN old_channels oc ON oc.id = r.channel_id
         WHERE r.thread_id IS NULL AND oc.kind <> 'dm'""")
    moved["channels"] = x("SELECT count(*) FROM channels").fetchone()[0]
    # each channel's old channel, kept for its name's suffix, its project and its person's group
    x("""CREATE TEMP TABLE flat_old_channel ON COMMIT DROP AS
         SELECT r.id AS thread, r.channel_id AS old FROM messages r WHERE r.thread_id IS NULL""")
    x("ALTER TABLE flat_old_channel ADD PRIMARY KEY (thread)")

    # ---- one DM per set of people: its oldest thread's id, or a new one for an old DM with no threads
    dms = x("""SELECT oc.id, oc.dm_key, oc.workspace_id, oc.created_at, oc.created_by,
                      (SELECT min(r.id) FROM messages r WHERE r.channel_id = oc.id AND r.thread_id IS NULL)
               FROM old_channels oc WHERE oc.kind = 'dm' ORDER BY oc.id""").fetchall()
    x("CREATE TEMP TABLE flat_dm (old bigint PRIMARY KEY, new bigint NOT NULL) ON COMMIT DROP")
    for old, key, ws, created_at, created_by, first in dms:
        new = first or x("SELECT nextval(pg_get_serial_sequence('messages', 'id'))").fetchone()[0]
        x("""INSERT INTO channels (id, workspace_id, kind, dm_key, created_by, created_at)
             VALUES (%s, %s, 'dm', %s, %s, %s)""", (new, ws, key, created_by, created_at))
        x("INSERT INTO flat_dm (old, new) VALUES (%s, %s)", (old, new))
    moved["dms"] = len(dms)
    # every old DM thread and the DM it's in (the oldest maps to itself)
    x("""CREATE TEMP TABLE flat_merged ON COMMIT DROP AS
         SELECT r.id AS thread, d.new AS dm FROM messages r JOIN flat_dm d ON d.old = r.channel_id
         WHERE r.thread_id IS NULL""")
    x("ALTER TABLE flat_merged ADD PRIMARY KEY (thread)")
    moved["dm_threads"] = x("SELECT count(*) FROM flat_merged").fetchone()[0]

    # ---- posts: each in its channel; in a DM, an old thread's other posts and side replies are its first post's thread
    for col in ("title", "reply_count", "last_reply_at", "last_post_id", "archived_at", "archived_by"):
        x(f"ALTER TABLE messages DROP COLUMN {col} CASCADE")
    x("ALTER TABLE messages RENAME COLUMN side_of TO in_thread")
    x("ALTER TABLE messages RENAME COLUMN also_in_thread TO also_in_channel")
    x("ALTER TABLE messages RENAME COLUMN side_count TO reply_count")
    x("ALTER TABLE messages RENAME COLUMN side_last_at TO last_reply_at")
    x("ALTER TABLE messages RENAME COLUMN side_last_id TO last_reply_id")
    for idx in ("messages_side", "messages_thread", "messages_threads", "messages_author"):
        x(f"DROP INDEX IF EXISTS {idx}")
    x("""UPDATE messages m SET channel_id = d.dm,
                in_thread = CASE WHEN m.thread_id IS NULL THEN NULL ELSE m.thread_id END,
                also_in_channel = false, reply_count = 0, last_reply_at = NULL, last_reply_id = NULL
         FROM flat_merged d WHERE d.thread = coalesce(m.thread_id, m.id)""")
    x("""UPDATE messages m SET channel_id = coalesce(m.thread_id, m.id)
         WHERE NOT EXISTS (SELECT 1 FROM flat_merged d WHERE d.thread = coalesce(m.thread_id, m.id))""")
    # a merged DM thread's first post counts its replies
    x("""UPDATE messages r SET reply_count = s.n, last_reply_at = s.at, last_reply_id = s.last
         FROM (SELECT m.in_thread AS root, count(*) AS n, max(m.created_at) AS at, max(m.id) AS last
               FROM messages m JOIN flat_merged d ON d.thread = m.in_thread WHERE m.deleted = 0
               GROUP BY m.in_thread) s
         WHERE r.id = s.root""")
    x("ALTER TABLE messages DROP COLUMN thread_id CASCADE")
    x("ALTER TABLE messages ADD CONSTRAINT messages_channel_id_fkey FOREIGN KEY (channel_id) REFERENCES channels(id)")
    moved["posts"] = x("SELECT count(*) FROM messages").fetchone()[0]

    # ---- each channel's newest post and how many posts it has (replies in its threads not counted)
    x("""UPDATE channels c SET last_post_id = s.last, last_post_at = s.at, post_count = s.n
         FROM (SELECT channel_id, max(id) AS last, max(created_at) AS at,
                      count(*) FILTER (WHERE in_thread IS NULL) AS n
               FROM messages WHERE deleted = 0 GROUP BY channel_id) s
         WHERE s.channel_id = c.id""")

    _items(x, moved)
    _archive_old_ids(x, now, moved)
    _members(x, now, moved)
    _follows(x, now, moved)
    _rows(x, moved)
    _names(x, moved)
    _groups(x, moved)
    _links(x, moved)
    _settings(x, moved)

    x("DROP TABLE thread_reads")
    x("DROP TABLE old_channel_members")
    x("DROP TABLE old_channels")
    # an app's next long poll starts clean, its ids carrying on (events_head keeps the last)
    x("DELETE FROM events")
    log.info("flatter board: moved %s", json.dumps(moved))
    return moved


def _items(x, moved: dict) -> None:
    """An item's own thread is its channel (items.channel_id, Work.channel), and that channel's item is it. A
    thread with an item of its own keeps it (the thread's first post's); one in a project's old channel takes that
    project."""
    x("""UPDATE channels c SET item_id = r.item_id FROM messages r
         WHERE r.id = c.id AND r.item_id IS NOT NULL AND c.kind = 'channel'""")
    # a project's old channel (items.channel_id, projects.thread_for's): its threads with no item of their own
    x("""UPDATE channels c SET item_id = p.id FROM flat_old_channel f JOIN items p ON p.channel_id = f.old
         WHERE f.thread = c.id AND p.level = 'project' AND c.item_id IS NULL AND c.kind = 'channel'""")
    x("ALTER TABLE items DROP COLUMN channel_id")
    x("ALTER TABLE items RENAME COLUMN thread_id TO channel_id")
    x("DROP INDEX IF EXISTS items_thread")
    x("""UPDATE items i SET channel_id = m.channel_id FROM messages m
         WHERE m.id = i.channel_id AND m.channel_id <> i.channel_id""")
    x("UPDATE items SET channel_id = NULL WHERE channel_id IS NOT NULL AND channel_id NOT IN (SELECT id FROM channels)")
    x("""UPDATE channels c SET item_id = i.id FROM items i
         WHERE i.channel_id = c.id AND c.kind = 'channel'""")
    moved["channels_with_item"] = x("SELECT count(*) FROM channels WHERE item_id IS NOT NULL").fetchone()[0]


def _members(x, now: float, moved: dict) -> None:
    """Who's in each channel (Questions 1, loupe [33099]): a person who posted in it or read it in the last DAYS, an
    agent that ever posted in it, and nobody in an archived one (shipwright [33284]); a DM's members, always. Each
    keeps what they had read."""
    since = now - DAYS * 86400
    x("""CREATE TEMP TABLE flat_reads ON COMMIT DROP AS
         SELECT tr.member_id, m.channel_id, max(tr.last_read) AS last_read,
                max(p.created_at) AS read_at
         FROM thread_reads tr JOIN messages m ON m.id = tr.thread_id
         LEFT JOIN messages p ON p.id = tr.last_read
         GROUP BY tr.member_id, m.channel_id""")
    x("""INSERT INTO channel_members (channel_id, member_id, joined_at, last_read)
         SELECT c.id, w.member_id, %s, coalesce(r.last_read, 0)
         FROM channels c
         JOIN (SELECT m.channel_id, m.author_id AS member_id FROM messages m JOIN members a ON a.id = m.author_id
               WHERE m.deleted = 0 AND ((a.kind = 'human' AND m.created_at >= %s) OR a.kind = 'agent')
               UNION
               SELECT r.channel_id, r.member_id FROM flat_reads r JOIN members a ON a.id = r.member_id
               WHERE a.kind = 'human' AND r.read_at >= %s
               UNION
               SELECT e.subject_id, e.member_id FROM engagement e JOIN members a ON a.id = e.member_id
               WHERE a.kind = 'human' AND e.subject_kind = 'thread' AND e.opened_at >= %s) w ON w.channel_id = c.id
         LEFT JOIN flat_reads r ON r.channel_id = c.id AND r.member_id = w.member_id
         WHERE c.kind = 'channel' AND c.archived_at IS NULL""", (now, since, since, since))
    # a DM's members, with the furthest they'd read in it (its old threads', or the old channel's own)
    x("""INSERT INTO channel_members (channel_id, member_id, joined_at, last_read)
         SELECT d.new, ocm.member_id, ocm.joined_at,
                greatest(ocm.last_read, coalesce((SELECT max(r.last_read) FROM flat_reads r
                                                  WHERE r.channel_id = d.new AND r.member_id = ocm.member_id), 0))
         FROM old_channel_members ocm JOIN flat_dm d ON d.old = ocm.channel_id
         ON CONFLICT DO NOTHING""")
    moved["members"] = x("SELECT count(*) FROM channel_members").fetchone()[0]
    moved["members_per_person"] = {h: n for h, n in x(
        """SELECT a.handle, count(*) FROM channel_members cm JOIN members a ON a.id = cm.member_id
           JOIN channels c ON c.id = cm.channel_id
           WHERE a.kind = 'human' AND c.kind = 'channel' GROUP BY a.handle ORDER BY count(*) DESC""").fetchall()}


def _follows(x, now: float, moved: dict) -> None:
    """Side threads one follows are threads one follows, by the same first post. In a merged DM, a side thread
    inside an old thread is now part of that thread, so its follows move to the thread's first post; and whoever
    posted in an old DM thread follows it, read as far as they'd read it."""
    x("ALTER TABLE side_follows RENAME TO thread_follows")
    x("ALTER TABLE thread_follows RENAME COLUMN root_id TO post_id")
    x("ALTER TABLE thread_follows RENAME CONSTRAINT side_follows_pkey TO thread_follows_pkey")
    x("DROP INDEX IF EXISTS side_follows_root")
    for (name,) in x("""SELECT conname FROM pg_constraint WHERE conrelid = 'thread_follows'::regclass AND contype = 'f'
                         AND conname LIKE 'side_follows_%'""").fetchall():
        x(f'ALTER TABLE thread_follows RENAME CONSTRAINT "{name}" TO "{"thread_follows_" + name[len("side_follows_"):]}"')
    # a follow of a post that's now a reply in a DM thread: the thread's first post's
    # (one row a thread: someone who followed two side threads of one old DM thread, 4 such on production's copy)
    x("""INSERT INTO thread_follows (member_id, post_id, last_read_id, done_at, followed_at, reason)
         SELECT f.member_id, m.in_thread, max(f.last_read_id),
                CASE WHEN bool_and(f.done_at IS NOT NULL) THEN max(f.done_at) END, min(f.followed_at),
                (array_agg(f.reason ORDER BY f.followed_at, f.post_id))[1]
         FROM thread_follows f JOIN messages m ON m.id = f.post_id
         JOIN channels c ON c.id = m.channel_id AND c.kind = 'dm'
         WHERE m.in_thread IS NOT NULL
         GROUP BY f.member_id, m.in_thread
         ON CONFLICT (member_id, post_id) DO UPDATE SET
             last_read_id = greatest(thread_follows.last_read_id, excluded.last_read_id),
             done_at = CASE WHEN thread_follows.done_at IS NOT NULL AND excluded.done_at IS NOT NULL
                            THEN greatest(thread_follows.done_at, excluded.done_at) END""")
    x("""DELETE FROM thread_follows f USING messages m, channels c
         WHERE m.id = f.post_id AND c.id = m.channel_id AND c.kind = 'dm' AND m.in_thread IS NOT NULL""")
    x("""INSERT INTO thread_follows (member_id, post_id, last_read_id, followed_at, reason)
         SELECT p.author_id, d.thread,
                (SELECT max(tr.last_read) FROM thread_reads tr WHERE tr.member_id = p.author_id AND tr.thread_id = d.thread),
                min(p.created_at), CASE WHEN bool_or(p.id = d.thread) THEN 'started' ELSE 'replied' END
         FROM flat_merged d JOIN messages p ON (p.id = d.thread OR p.in_thread = d.thread) AND p.deleted = 0
         JOIN members a ON a.id = p.author_id AND a.kind IN ('human', 'agent')
         WHERE EXISTS (SELECT 1 FROM messages q WHERE q.in_thread = d.thread)
         GROUP BY p.author_id, d.thread
         ON CONFLICT (member_id, post_id) DO UPDATE SET
             last_read_id = greatest(thread_follows.last_read_id, excluded.last_read_id)""")
    moved["follows"] = x("SELECT count(*) FROM thread_follows").fetchone()[0]


def _rows(x, moved: dict) -> None:
    """Every row keyed by a thread is keyed by its channel: the same id, or a merged thread's DM. The tables named
    for threads are renamed for channels, and the old channels' ids go."""
    for old, new, key in RENAMED:
        x(f"ALTER TABLE {old} RENAME TO {new}")
        x(f"ALTER TABLE {new} RENAME COLUMN {key} TO channel_id")
        for (name,) in x("""SELECT conname FROM pg_constraint WHERE conrelid = %s::regclass
                            AND conname LIKE %s""", (new, old + "_%")).fetchall():
            x(f'ALTER TABLE {new} RENAME CONSTRAINT "{name}" TO "{new + name[len(old):]}"')
        _drop_keys(x, new)
    # what someone is doing in a thread now, and the status lines' fingerprints: both come again within seconds
    x("DELETE FROM channel_presence")
    x("DELETE FROM channel_status")
    for tbl in OLD_CHANNEL_COLUMNS:
        x(f"ALTER TABLE {tbl} DROP COLUMN channel_id")
    for tbl, col, nullable in THREAD_COLUMNS:
        if tbl == "items":
            continue                                    # _items
        x(f"ALTER TABLE {tbl} RENAME COLUMN {col} TO channel_id")
        _drop_keys(x, tbl)
    for tbl, col, nullable in THREAD_COLUMNS + tuple((new, "", False) for _, new, _ in RENAMED):
        if tbl == "items":
            continue
        # a merged thread's rows go to its DM; one keyed by a post that isn't a thread's first goes to that post's
        # channel. Keyed rows that would now collide keep the first
        pk = x("""SELECT array_agg(a.attname::text ORDER BY a.attnum) FROM pg_constraint con
                  JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = ANY(con.conkey)
                  WHERE con.conrelid = %s::regclass AND con.contype = 'p'""", (tbl,)).fetchone()[0] or []
        if "channel_id" in pk:
            others = [c for c in pk if c != "channel_id"]
            on = " AND ".join([f"t2.{c} = t.{c}" for c in others] + ["t2.channel_id = m.channel_id"])
            x(f"""DELETE FROM {tbl} t USING messages m WHERE m.id = t.channel_id AND m.channel_id <> t.channel_id
                  AND EXISTS (SELECT 1 FROM {tbl} t2 WHERE {on})""")
            x(f"""DELETE FROM {tbl} t WHERE ctid IN (
                    SELECT ctid FROM (SELECT t.ctid, row_number() OVER (PARTITION BY {', '.join(
                        [f't.{c}' for c in others] + ['m.channel_id'])} ORDER BY t.channel_id) AS n
                    FROM {tbl} t JOIN messages m ON m.id = t.channel_id) s WHERE s.n > 1)""")
        if tbl == "channel_pins":
            x("""DELETE FROM channel_pins WHERE ctid IN (
                   SELECT ctid FROM (SELECT t.ctid, row_number() OVER (PARTITION BY m.channel_id, t.url
                                                                       ORDER BY t.channel_id) AS n
                   FROM channel_pins t JOIN messages m ON m.id = t.channel_id) s WHERE s.n > 1)""")
        x(f"""UPDATE {tbl} t SET channel_id = m.channel_id FROM messages m
              WHERE m.id = t.channel_id AND m.channel_id <> t.channel_id""")
        gone = f"channel_id IS NOT NULL AND channel_id NOT IN (SELECT id FROM channels)"
        if nullable:
            x(f"UPDATE {tbl} SET channel_id = NULL WHERE {gone}")
        else:
            n = x(f"DELETE FROM {tbl} WHERE {gone}").rowcount
            if n:
                moved.setdefault("rows_without_a_channel", {})[tbl] = n
    x("DROP INDEX IF EXISTS github_watches_thread")
    x("DROP INDEX IF EXISTS run_events_thread")
    x("DROP INDEX IF EXISTS agent_runs_thread")
    x("DROP INDEX IF EXISTS memories_thread")
    x("ALTER TABLE github_watches ADD COLUMN in_thread bigint REFERENCES messages(id)")
    # a sync posted in its thread, which is its channel now: it posts in the channel itself
    x("ALTER TABLE syncs ADD COLUMN in_thread bigint REFERENCES messages(id)")
    # a shared secret's announcement waits for its seals: in its channel, or a post's thread; never a new thread's
    # title (fbvault, [33380])
    x("ALTER TABLE secrets ADD COLUMN in_thread bigint REFERENCES messages(id)")
    x("ALTER TABLE secrets DROP COLUMN title")
    # repos a channel followed: an old channel each, and none today (Questions 2, MB-826)
    moved["github_follows_dropped"] = x("DELETE FROM github_follows").rowcount
    for tbl, col in CHANNEL_KEYS:
        if tbl in ("messages", "channel_members", "group_channels"):
            continue
        x(f"ALTER TABLE {tbl} ADD CONSTRAINT {tbl}_{col}_fkey FOREIGN KEY ({col}) REFERENCES channels(id)")
    x("ALTER TABLE post_pins RENAME COLUMN side TO with_thread")
    # a visit to a thread is a visit to its channel
    for tbl in ("engagement", "nav_counters", "nav_votes", "search_impressions"):
        x(f"""DELETE FROM {tbl} t USING messages m WHERE t.subject_kind = 'thread' AND m.id = t.subject_id
              AND m.channel_id <> t.subject_id""" if tbl in ("nav_counters", "nav_votes") else
          f"""UPDATE {tbl} t SET subject_id = m.channel_id FROM messages m
              WHERE t.subject_kind = 'thread' AND m.id = t.subject_id AND m.channel_id <> t.subject_id""")
        x(f"UPDATE {tbl} SET subject_kind = 'channel' WHERE subject_kind = 'thread'")


def _drop_keys(x, tbl: str) -> None:
    """The foreign keys on tbl.channel_id, which held a thread's id (a post's): the channel's comes after."""
    for (name,) in x("""SELECT conname FROM pg_constraint WHERE conrelid = %s::regclass AND contype = 'f'
                        AND conkey = ARRAY[(SELECT attnum FROM pg_attribute WHERE attrelid = %s::regclass
                                            AND attname = 'channel_id')]""", (tbl, tbl)).fetchall():
        x(f'ALTER TABLE {tbl} DROP CONSTRAINT "{name}"')


def _names(x, moved: dict) -> None:
    """A name another channel in the workspace shares gets its old channel's name after it, the first one too:
    "Planning · pm-wake", "Planning · board-eng". Once, in the data; anyone may rename it later."""
    rows = x("""SELECT c.id, c.name, oc.name FROM channels c
                JOIN flat_old_channel f ON f.thread = c.id JOIN old_channels oc ON oc.id = f.old
                WHERE c.kind = 'channel' AND (c.workspace_id, c.name) IN (
                    SELECT workspace_id, name FROM channels WHERE kind = 'channel'
                    GROUP BY workspace_id, name HAVING count(*) > 1)""").fetchall()
    for cid, name, old in rows:
        suffix = SUFFIX + (old or "")
        x("UPDATE channels SET name = %s WHERE id = %s", (name[:max(0, NAME_MAX - len(suffix))] + suffix, cid))
    moved["names_suffixed"] = len(rows)


def _archive_old_ids(x, now: float, moved: dict) -> None:
    """ch_5 meant #board-eng and now means old thread 5's channel: every channel whose id was an old channel's is
    archived, so a memory, setting or workflow that still says ch_5 fails loudly rather than posting into it."""
    moved["archived_old_ids"] = x("""UPDATE channels SET archived_at = %s
                                      WHERE archived_at IS NULL AND kind = 'channel'
                                        AND id IN (SELECT id FROM old_channels)""", (now,)).rowcount


def _groups(x, moved: dict) -> None:
    """Each person's groups: one per old channel holding a channel they're in, named as it was, its channels
    newest post first. Agents get none."""
    from .projects import between

    folded = _folded_old_channels(x)
    rows = x("""SELECT cm.member_id, oc.workspace_id, oc.id, oc.name, c.id
                FROM channel_members cm JOIN members a ON a.id = cm.member_id AND a.kind = 'human'
                JOIN channels c ON c.id = cm.channel_id AND c.kind = 'channel'
                JOIN flat_old_channel f ON f.thread = c.id JOIN old_channels oc ON oc.id = f.old
                WHERE cm.left_at IS NULL
                ORDER BY cm.member_id, oc.workspace_id,
                         max(c.last_post_id) OVER (PARTITION BY cm.member_id, oc.id) DESC NULLS LAST, oc.id,
                         c.last_post_id DESC NULLS LAST, c.id DESC""").fetchall()
    group = rank = crank = None
    seen: tuple | None = None
    member_ws: tuple | None = None
    groups = 0
    for member, ws, old, name, cid in rows:
        if (member, ws) != member_ws:
            member_ws, rank = (member, ws), None
        if (member, old) != seen:
            seen, rank, crank = (member, old), between(rank, None), None
            group = x("""INSERT INTO groups (workspace_id, member_id, name, rank, folded)
                         VALUES (%s, %s, %s, %s, CAST(%s AS BIGINT) <> 0) RETURNING id""",
                      (ws, member, name or "", rank, int((member, old) in folded))).fetchone()[0]
            groups += 1
        crank = between(crank, None)
        x("INSERT INTO group_channels (member_id, channel_id, group_id, rank) VALUES (%s, %s, %s, %s)",
          (member, cid, group, crank))
    moved["groups"] = groups


def _sidebar_groups(x) -> dict[int, list[tuple[dict, str | None]]]:
    """Each person's app.sidebar.groups (groups of old channels' ids), in their settings and each of its layers:
    member → [(the layer's dict, its key in layers or None)]."""
    out: dict[int, list] = {}
    for member, config, layers in x("SELECT member_id, config, layers FROM person_config").fetchall():
        found = [(json.loads(config or "{}"), None)]
        found += [(v, k) for k, v in json.loads(layers or "{}").items() if isinstance(v, dict)]
        out[member] = found
    return out


def _folded_old_channels(x) -> set[tuple[int, int]]:
    """(person, old channel) for each old channel in one of their folded sidebar groups: its group stays folded."""
    folded = set()
    for member, layers in _sidebar_groups(x).items():
        for layer, _ in layers:
            for g in layer.get("app.sidebar.groups") or []:
                if isinstance(g, dict) and g.get("folded"):
                    for ch in g.get("channels") or []:
                        if isinstance(ch, (int, float)) and float(ch).is_integer():
                            folded.add((member, int(ch)))
    return folded


# stored text a link may be in (docs/dev/flatter-board.md "Links and refs"): (table, key, column, JSON), each rewritten
# once by board_links.rewrite_board_links (fbwords; not idempotent, so inside this transaction only)
TEXTS = (("messages", "id", "body", False), ("messages", "id", "meta", True), ("post_blocks", "id", "body", True),
         ("items", "id", "body", False), ("items", "id", "why", False), ("items", "id", "done_when", False),
         ("notes", "id", "body", False), ("memories", "id", "body", False), ("memories", "id", "about", False),
         ("channel_pins", "id", "url", False), ("channel_pins", "id", "title", False),
         ("needs_records", "ctid", "action", True), ("todos", "id", "link", False), ("item_links", "id", "url", False),
         ("pane_snapshots", "ctid", "content", True), ("workflows", "id", "text", False),
         ("workflow_revisions", "ctid", "text", False))
# a block's typed thread (a waterfall view's, a traces row's) is its channel now (waterfall.proto, traces.proto)
TYPED_THREAD = re.compile(r'"thread"(\s*):(\s*)\{(\s*)"id"(\s*):(\s*)"thr_')
LINKY = r"(pointman|messageboard)://(thread|channel)/|\mthr_[0-9]"


def _links(x, moved: dict) -> None:
    """Old links in what core stores, rewritten once: pointman://thread/N is channel N (a merged DM thread's, its
    DM's with the thread open), &side=1 the post's thread, a link to an old channel its name as plain text (#name),
    to an old DM the DM, and a bare thr_N ch_N. The posts and task bodies rewritten, or whose stored references
    name threads and old channels, are kept in flat_refind: `refind` finds their references again once the new
    shape is whole."""
    from .board_links import rewrite_board_links

    x("CREATE TEMP TABLE flat_refind (owner text, owner_id bigint, PRIMARY KEY (owner, owner_id)) ON COMMIT DROP")

    maps = {"merged": dict(x("SELECT thread, dm FROM flat_merged").fetchall()),
            "thread_of": dict(x("SELECT id, in_thread FROM messages WHERE in_thread IS NOT NULL").fetchall()),
            "old_channels": dict(x("SELECT id, coalesce(name, '') FROM old_channels WHERE kind <> 'dm'").fetchall()),
            "old_dms": dict(x("SELECT old, new FROM flat_dm").fetchall())}
    changed: dict[str, int] = {}
    for tbl, key, col, is_json in TEXTS:
        for rid, text in x(f"SELECT {key}, {col} FROM {tbl} WHERE {col} ~ %s", (LINKY,)).fetchall():
            new = rewrite_board_links(TYPED_THREAD.sub(r'"channel"\1:\2{\3"id"\4:\5"thr_', text) if is_json else text,
                                      **maps)
            if new == text:
                continue
            if is_json:
                json.loads(new)              # still JSON, or the move stops here (a rewrite must never break a block)
            x(f"UPDATE {tbl} SET {col} = %s WHERE {key} = %s{'::tid' if key == 'ctid' else ''}", (new, rid))
            changed[f"{tbl}.{col}"] = changed.get(f"{tbl}.{col}", 0) + 1
            if tbl in ("messages", "items"):
                owner = "post" if tbl == "messages" else "item"
                x("INSERT INTO flat_refind VALUES (%s, %s) ON CONFLICT DO NOTHING", (owner, rid))
    # references to threads and old channels go, and are found again as the new kinds
    x("""INSERT INTO flat_refind SELECT DISTINCT owner, owner_id FROM text_refs
         WHERE kind IN ('thread', 'channel') AND owner IN ('post', 'item') ON CONFLICT DO NOTHING""")
    x("DELETE FROM text_refs WHERE kind IN ('thread', 'channel')")
    moved["links_rewritten"] = changed


def refind(conn) -> int:
    """The references of the texts in flat_refind (`_links`), found again by text_refs.store: in the move's
    transaction, once pg.SCHEMA has made the new shape (conn: a pg.Connection on it). How many texts."""
    from . import text_refs

    texts = conn.execute("""SELECT 'post' AS owner, m.id, c.workspace_id, m.body FROM flat_refind f
                            JOIN messages m ON m.id = f.owner_id JOIN channels c ON c.id = m.channel_id
                            WHERE f.owner = 'post'
                            UNION ALL
                            SELECT 'item', i.id, i.workspace_id, i.body FROM flat_refind f
                            JOIN items i ON i.id = f.owner_id WHERE f.owner = 'item'""").fetchall()
    for t in texts:
        text_refs.store(conn, t["workspace_id"], t["owner"], t["id"], t["body"] or "")
    return len(texts)

def _settings(x, moved: dict) -> None:
    """What's stored under the old names: app.sidebar.groups goes (groups are rows now), a pane or timing named
    thread is named channel, a workflow's trigger on thread.created is on channel.created, a reminder's meta names
    its channel and thread, and a writer's batch in flight is let go (its spans name threads)."""
    merged = dict(x("SELECT thread, dm FROM flat_merged").fetchall())
    # settings: app.sidebar.groups, in app.toml's layer and each other layer
    n = 0
    for member, config, layers in x("SELECT member_id, config, layers FROM person_config").fetchall():
        c, ls = json.loads(config or "{}"), json.loads(layers or "{}")
        had = c.pop("app.sidebar.groups", None) is not None
        for v in ls.values():
            if isinstance(v, dict) and v.pop("app.sidebar.groups", None) is not None:
                had = True
        if had:
            x("""UPDATE person_config SET config = %s, layers = %s, version = version + 1 WHERE member_id = %s""",
              (json.dumps(c), json.dumps(ls), member))
            n += 1
    moved["sidebar_groups_settings_dropped"] = n

    # layouts: a thread pane is a channel pane, with its side thread's first post as the thread open beside it
    def pane(v):
        if isinstance(v, list):
            return [pane(i) for i in v]
        if not isinstance(v, dict):
            return v
        out = {}
        for k, i in v.items():
            if k == "kind" and i == "thread":
                out[k] = "channel"
            elif k == "thread" and isinstance(i, str) and i.startswith("thr_") and i[4:].isdigit():
                out["channel"] = f"ch_{merged.get(int(i[4:]), int(i[4:]))}"
            elif k == "thread" and isinstance(i, int):
                out["channel"] = merged.get(i, i)
            elif k == "root" and v.get("kind") == "thread":
                out["thread"] = i
            else:
                out[k] = pane(i)
        return out
    n = 0
    for member, ws, layout in x("SELECT member_id, workspace_id, layout FROM layouts").fetchall():
        new = json.dumps(pane(json.loads(layout)), separators=(",", ":"), sort_keys=True)
        if new != layout:
            x("UPDATE layouts SET layout = %s, version = version + 1 WHERE member_id = %s AND workspace_id = %s",
              (new, member, ws))
            n += 1
    moved["layouts_rewritten"] = n
    # timings: the old channel's screen is gone; a thread's opening is a channel's
    x("DELETE FROM app_timings WHERE name = 'channel'")
    x("UPDATE app_timings SET name = 'channel' WHERE name = 'thread'")

    # workflows: triggers and where-conditions in the new kinds and names (links and thr_N went in _links)
    for tbl, key in (("workflows", "id"), ("workflow_revisions", "ctid")):
        for rid, text in x(f"SELECT {key}, text FROM {tbl} WHERE text LIKE %s OR text LIKE %s",
                           ("%thread.created%", "%event.thread%")).fetchall():
            new = text.replace('"thread.created"', '"channel.created"').replace('"event.thread"', '"event.channel"')
            x(f"UPDATE {tbl} SET text = %s WHERE {key} = %s{'::tid' if key == 'ctid' else ''}", (new, rid))
    # a post step that names an old channel and a thread's title posts in that channel now; one that names an old
    # channel alone (a new thread each run) has nothing to post in: listed for the switchover to settle by hand
    moved["workflows_to_check"] = _workflow_posts(x)

    # @board's wake-timer reminders (thread_status.remind): {channel, post, in_thread}
    for rid, meta in x("SELECT id, meta FROM messages WHERE meta LIKE %s", ('%"reminder"%',)).fetchall():
        m = json.loads(meta)
        r = m.get("reminder")
        if not isinstance(r, dict) or "thread" not in r:
            continue
        thread = r.pop("thread")
        side_of = r.pop("side_of", None)
        channel = merged.get(thread, thread)
        r["channel"] = channel
        r["in_thread"] = side_of if side_of is not None else (thread if channel != thread else None)
        x("UPDATE messages SET meta = %s WHERE id = %s", (json.dumps(m), rid))
    # where a spawn was, in its audit row (agent_log.py reads `channel`, fbrest [33403])
    for rid, detail in x("SELECT id, detail FROM audit WHERE action = 'agent.spawn' AND detail LIKE %s",
                         ('%"thread"%',)).fetchall():
        d = json.loads(detail)
        t = d.pop("thread", None)
        if isinstance(t, int):
            d["channel"] = merged.get(t, t)
        x("UPDATE audit SET detail = %s WHERE id = %s", (json.dumps(d), rid))
    # traces' caches, keyed and spanned by threads: typed/traces.py makes them again from run_events on the next read
    # (fbitems, [33406])
    x("DELETE FROM run_turns")
    x("DELETE FROM run_summaries")
    # the notes writer's batch in flight names its spans by thread: let go, its spans are noted again
    x("""UPDATE note_batches SET ended_at = extract(epoch FROM clock_timestamp()), result = 'flatter board move'
         WHERE ended_at IS NULL""")


POST_STEP = re.compile(r'^\[\[node\]\]', re.M)


def _workflow_posts(x) -> list[str]:
    """Each workflow's post steps that name an old channel by '#name': with a thread's title, the channel that
    was that thread (its name maybe suffixed); else listed to check by hand. In its newest text and in every kept
    revision, in place: what's switched on, and a run going on (the release's own), run a revision's text
    (workflows.live_text, workflow_engine._load)."""
    check = []
    for wid, name, text in x("SELECT id, name, text FROM workflows").fetchall():
        new, left = _post_steps(x, text)
        check += [f"{name} (flow_{wid}): step {step}" for step in left]
        if new != text:
            x("UPDATE workflows SET text = %s WHERE id = %s", (new, wid))
    for wid, revision, text in x("SELECT workflow_id, revision, text FROM workflow_revisions").fetchall():
        new, _ = _post_steps(x, text)
        if new != text:
            x("UPDATE workflow_revisions SET text = %s WHERE workflow_id = %s AND revision = %s", (new, wid, revision))
    return check


def _post_steps(x, text: str) -> tuple[str, list[str]]:
    """A workflow file with its post steps in the new shape, and the steps that name a channel it can't place."""
    import tomllib

    try:
        graph = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return text, []
    parts = POST_STEP.split(text)
    nodes = graph.get("node") or []
    if len(parts) - 1 != len(nodes):
        return text, []
    left = []
    for i, node in enumerate(nodes):
        w = node.get("with") or {}
        ch = w.get("channel")
        if node.get("kind") != "post" or not isinstance(ch, str) or not ch.startswith("#"):
            continue
        title = w.get("thread")
        found = None
        if isinstance(title, str) and not title.startswith("post_"):
            found = x("""SELECT c.id FROM channels c JOIN flat_old_channel f ON f.thread = c.id
                         JOIN old_channels oc ON oc.id = f.old
                         WHERE c.kind = 'channel' AND oc.name = %s AND (c.name = %s OR c.name = %s)
                         ORDER BY c.archived_at IS NULL DESC, c.id DESC LIMIT 1""",
                      (ch[1:], title, title + SUFFIX + ch[1:])).fetchone()
        if not found:
            left.append(f"{node.get('id', i)} posts in {ch}")
            continue
        body = parts[i + 1]
        body = re.sub(r'^(\s*)channel\s*=\s*"#[^"]*"', rf'\1channel = "ch_{found[0]}"', body, count=1, flags=re.M)
        parts[i + 1] = re.sub(r'^\s*thread\s*=\s*"[^"]*"\s*\n', "", body, count=1, flags=re.M)
    return "[[node]]".join(parts), left


def unread_workflows(raw) -> list[str]:
    """What this core can't read of the workflows that run: each one's live text (newest when it's off), and the
    revision of each run going on. A run whose text can't be read stops, and its workflow's schedule is passed over."""
    from . import workflows

    out = []
    for what, text in raw.execute("""
            SELECT w.name || CASE WHEN w.enabled = 1 THEN ' (on)' ELSE ' (off)' END, coalesce(r.text, w.text)
            FROM workflows w LEFT JOIN workflow_revisions r
                ON w.enabled = 1 AND r.workflow_id = w.id AND r.revision = w.live_revision
            WHERE w.archived_at IS NULL
            UNION ALL
            SELECT w.name || ' run ' || g.id, r.text FROM workflow_runs g JOIN workflows w ON w.id = g.workflow_id
            JOIN workflow_revisions r ON r.workflow_id = g.workflow_id AND r.revision = g.revision
            WHERE g.state IN ('queued', 'running', 'waiting') ORDER BY 1""").fetchall():
        try:
            workflows.parse(text)
        except workflows.Problems as e:
            out.append(f"{what}: {e}")
    return out


def counts(raw) -> dict:
    """What the rehearsal prints before and after the move: channels, posts, members, groups, and what's left of
    the old shape (none after)."""
    x = raw.execute
    out: dict = {"posts": x("SELECT count(*) FROM messages").fetchone()[0]}
    if needed(raw):
        out["threads"] = x("SELECT count(*) FROM messages WHERE thread_id IS NULL").fetchone()[0]
        out["old_channels"] = x("SELECT count(*) FROM channels WHERE kind <> 'dm'").fetchone()[0]
        out["old_dms"] = x("SELECT count(*) FROM channels WHERE kind = 'dm'").fetchone()[0]
        out["side_replies"] = x("SELECT count(*) FROM messages WHERE side_of IS NOT NULL").fetchone()[0]
        out["dm_threads"] = x("""SELECT count(*) FROM messages m JOIN channels c ON c.id = m.channel_id
                                 WHERE m.thread_id IS NULL AND c.kind = 'dm'""").fetchone()[0]
        out["thread_reads"] = x("SELECT count(*) FROM thread_reads").fetchone()[0]
        out["side_follows"] = x("SELECT count(*) FROM side_follows").fetchone()[0]
        # what would stop the move (its foreign keys roll it all back): posts whose thread is a reply rather than a
        # first post, posts in another channel than their thread's first post, side replies in another thread than
        # their side thread's first post. All 0 on a board the code wrote (shipwright, [33417])
        out["orphans"] = {
            "in_a_reply": x("""SELECT count(*) FROM messages m JOIN messages r ON r.id = m.thread_id
                               WHERE r.thread_id IS NOT NULL""").fetchone()[0],
            "off_their_thread": x("""SELECT count(*) FROM messages m JOIN messages r ON r.id = m.thread_id
                                     WHERE r.channel_id <> m.channel_id""").fetchone()[0],
            "side_elsewhere": x("""SELECT count(*) FROM messages m JOIN messages s ON s.id = m.side_of
                                   WHERE COALESCE(s.thread_id, s.id) <> COALESCE(m.thread_id, m.id)""").fetchone()[0]}
        return out
    out["channels"] = x("SELECT count(*) FROM channels WHERE kind = 'channel'").fetchone()[0]
    out["archived_channels"] = x("SELECT count(*) FROM channels WHERE kind = 'channel' AND archived_at IS NOT NULL").fetchone()[0]
    out["dms"] = x("SELECT count(*) FROM channels WHERE kind = 'dm'").fetchone()[0]
    out["replies"] = x("SELECT count(*) FROM messages WHERE in_thread IS NOT NULL").fetchone()[0]
    out["members"] = x("SELECT count(*) FROM channel_members WHERE left_at IS NULL").fetchone()[0]
    out["groups"] = x("SELECT count(*) FROM groups").fetchone()[0]
    out["follows"] = x("SELECT count(*) FROM thread_follows").fetchone()[0]
    out["members_per_person"] = {h: n for h, n in x(
        """SELECT a.handle, count(*) FROM channel_members cm JOIN members a ON a.id = cm.member_id
           JOIN channels c ON c.id = cm.channel_id
           WHERE a.kind = 'human' AND c.kind = 'channel' AND cm.left_at IS NULL
           GROUP BY a.handle ORDER BY count(*) DESC""").fetchall()}
    return out


# every column that names a channel once moved, the ones without a foreign key among them
NAMED_BY_CHANNEL = ("messages", "channel_members", "group_channels", "syncs", "agent_runs", "secrets", "calls",
                    "github_watches", "github_follows", "channel_presence", "channel_pins", "channel_status",
                    "note_channels", "unheard", "memories", "run_events", "items", "questions", "terminals",
                    "permission_requests")
SIDEBAR_MAX = 50           # a person in more channels than this after the move: the window drops to 7 days (Q1)


def checks(raw) -> dict:
    """After the move: no old thread link left in stored text (one with a number: words about the form, as
    `pointman://thread/<n>`, stay as written), no row naming a channel that isn't there, and the workflows this core
    can't read."""
    x = raw.execute
    left = {}
    for tbl, _, col, _ in TEXTS:
        n = x(f"SELECT count(*) FROM {tbl} WHERE {col} ~ %s", (r"(pointman|messageboard)://thread/[0-9]",)).fetchone()[0]
        if n:
            left[f"{tbl}.{col}"] = n
    orphans = {}
    for tbl in NAMED_BY_CHANNEL:
        n = x(f"""SELECT count(*) FROM {tbl} WHERE channel_id IS NOT NULL
                  AND channel_id NOT IN (SELECT id FROM channels)""").fetchone()[0]
        if n:
            orphans[tbl] = n
    return {"old_thread_links": left, "rows_without_a_channel": orphans, "unread_workflows": unread_workflows(raw)}


def rehearse(url: str, log=print) -> dict:
    """The move on a copy of a board (MB-828: never the board itself): its counts before and after, and checks.
    Refuses the database core runs on (MB_DATABASE_URL)."""
    import psycopg

    from . import db, pg

    def where(u: str) -> tuple:
        d = psycopg.conninfo.conninfo_to_dict(u)
        return d.get("host"), d.get("port"), d.get("dbname")

    live = db.env("DATABASE_URL")
    if live and where(live) == where(url):
        raise SystemExit("that's the board core runs on (MB_DATABASE_URL): rehearse on a copy")
    conn = pg.connect(url)
    raw = conn._pool.get()
    try:
        if not needed(raw):
            raise SystemExit(f"{where(url)[2]} isn't in the old shape: nothing to rehearse")
        before = counts(raw)
    finally:
        conn._pool.put(raw)
    if any(before["orphans"].values()):
        log(json.dumps({"before": before}, indent=2))
        raise SystemExit("the move would roll back on these rows (orphans): fix them on the board first")
    started = time.monotonic()
    pg.create_schema(conn)
    seconds = round(time.monotonic() - started, 1)
    raw = conn._pool.get()
    try:
        after, found = counts(raw), checks(raw)
    finally:
        conn._pool.put(raw)
    found["posts_kept"] = after["posts"] == before["posts"]
    found["threads_are_channels"] = after["channels"] == before["threads"] - before["dm_threads"]
    found["over_the_sidebar"] = {h: n for h, n in after["members_per_person"].items() if n > SIDEBAR_MAX}
    out = {"before": before, "after": after, "checks": found, "seconds": seconds}
    log(json.dumps(out, indent=2))
    return out
