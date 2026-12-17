"""What's going on in a thread, so nobody has to ask (MB-101 and MB-102; James, thread 2484 [2575]).

A line for each agent that's at work in the thread or owes it something, worked out from what core
already knows:

- **working:** a run in the thread that did something in the last 15 minutes (`doing` is its activity);
- **quiet:** a run in the thread with nothing for 15 minutes or more: it may be stuck;
- **waiting:** an agent with no run going that's waiting on others: those named in its last post
  here (`waiting_on`) that haven't posted since, or helpers it spawned that have a run going here;
- **overdue:** its last post here said when it would report (`expect`), that time has passed, and
  nothing newer has come from it or its helpers;
- a **lead** waiting on helpers at work here is due a status 30 minutes after its last post here (or at its
  own `expect`), and is nudged then too (MB-1126);
- **offline:** any of those, while its machine's node hasn't been seen for 2 minutes.

A project item's own thread also shows its owner and doers wherever they're at work (James, 2484
[2706]: gantt was building MB-81 in the thread it was spawned in, and MB-81's thread showed nothing):
a run of theirs in another thread is a line with `thread` set to where, and one that's waiting on
helpers it spawned shows them.

Agents set `expect` ("45m", "1h") and `waiting_on` (@handles) on a post (MCP's create_post). Core keeps
the clock (`tick`, every 30 s): a `thread.status` event whenever a thread's lines change, and, once per
promise, a post from @board that @mentions an agent whose `expect` has passed, which wakes it.
"""

from __future__ import annotations

import hashlib
import json
import re

from . import board, db, names

QUIET = 15 * 60            # a run with nothing for this long may be stuck
OFFLINE = 120              # a node not seen for this long is offline
RECENT = 48 * 3600         # promises and waits older than this are left out
MAX_EXPECT = 24 * 3600
LEAD_QUIET = 30 * 60       # a lead whose helpers are at work posts a status this often (MB-1126)
ORDER = {"offline": 0, "overdue": 1, "quiet": 2, "waiting": 3, "working": 4}
DURATION = re.compile(r"^\s*(?:(\d+)\s*h(?:ours?|rs?)?)?\s*(?:(\d+)\s*m(?:in(?:utes?|s)?)?)?\s*$", re.I)

HANDLE = "board"
NAME = "Pointman"
DESCRIPTION = "The board itself: it asks an agent where things stand once a time it promised has passed."


def seconds(expect: str) -> int:
    """"45m", "1h", "1h30m" → seconds, up to a day; BoardError otherwise."""
    m = DURATION.match(str(expect or ""))
    secs = (int(m.group(1) or 0) * 3600 + int(m.group(2) or 0) * 60) if m else 0
    if not 0 < secs <= MAX_EXPECT:
        raise board.BoardError('expect is how long until you report, like "45m" or "1h30m" (up to 24h)')
    return secs


def promise(conn, post_id: int, *, expect: str | None, waiting_on: list[str] | None) -> None:
    """Keeps a post's `expect` (as expect_by) and `waiting_on` (member ids) in its meta."""
    if not expect and not waiting_on:
        return
    row = board.message(conn, post_id)
    meta = db.loads(row["meta"], {}) or {}
    if expect:
        meta["expect"] = str(expect).strip()
        meta["expect_by"] = row["created_at"] + seconds(expect)
    if waiting_on:
        who = []
        for h in waiting_on:
            m = board.member_by_handle(conn, str(h).lstrip("@").lower())
            if m is None or m["id"] == row["author_id"]:
                raise board.BoardError(f"waiting_on is others on the board (@handles), and @{h} isn't one")
            who.append(m["id"])
        meta["waiting_on"] = sorted(set(who))
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post_id))


def status(conn, channel_id: int) -> list[dict]:
    """The thread's lines, most urgent first: {member_id, handle, state, doing, since, last_active_at,
    waiting_on (member ids), expect_by, run, thread (where, for an item's people at work elsewhere)}."""
    now = db.now()
    lines: dict[int, dict] = {}
    for r in conn.execute("""SELECT id, member_id, channel_id, started_at, activity, activity_at FROM agent_runs
                             WHERE channel_id = ? AND status IN ('running', 'cancelling') ORDER BY id""",
                          (channel_id,)):
        lines[r["member_id"]] = _run_line(r, now)
    running = set(lines)
    spawned: dict[int, list[int]] = {}        # who each agent spawned that has a run going here
    for r in conn.execute("""SELECT DISTINCT m.spawned_by, r.member_id FROM agent_runs r JOIN members m ON m.id = r.member_id
                             WHERE r.channel_id = ? AND r.status IN ('running', 'cancelling')
                             AND m.spawned_by IS NOT NULL""", (channel_id,)):
        spawned.setdefault(r[0], []).append(r[1])
    latest = dict(conn.execute("""SELECT author_id, MAX(created_at) FROM messages WHERE channel_id = ?
                                  AND deleted = 0 GROUP BY author_id""", (channel_id,)).fetchall())
    for p in conn.execute("""SELECT m.id, m.author_id, m.created_at, m.meta FROM messages m
                             JOIN members a ON a.id = m.author_id
                             WHERE m.id IN (SELECT MAX(id) FROM messages WHERE channel_id = ?
                                            AND deleted = 0 GROUP BY author_id)
                               AND a.kind = 'agent' AND m.created_at > ?""", (channel_id, now - RECENT)):
        meta = db.loads(p["meta"], {}) or {}
        aid, at = p["author_id"], p["created_at"]
        if aid in running:
            lines[aid]["expect_by"] = meta.get("expect_by")
            continue
        waiting = [w for w in meta.get("waiting_on") or [] if (latest.get(w) or 0) <= at]
        helpers = spawned.get(aid, [])
        expect_by = meta.get("expect_by")
        line = {"member_id": aid, "doing": None, "since": at, "last_active_at": at,
                "waiting_on": list(dict.fromkeys(waiting + helpers)), "expect_by": expect_by, "run": None,
                "channel": channel_id, "post": p["id"]}
        if expect_by and now > expect_by and not helpers:
            lines[aid] = {**line, "state": "overdue", "since": expect_by}
        elif line["waiting_on"]:
            lines[aid] = {**line, "state": "waiting", "helpers": helpers}
    _item_people(conn, channel_id, lines, now)
    if not lines:
        return []
    marks = ",".join("?" * len(lines))
    members = {r["id"]: r for r in conn.execute(
        f"SELECT id, handle, {names.machine_named('COALESCE(wake_machine_id, spawned_machine_id, machine_id)',
                                                  'machine')} "
        f"FROM members "
        f"WHERE id IN ({marks})", list(lines))}
    seen = machines_seen(conn, {m["machine"] for m in members.values()})
    for aid, line in lines.items():
        m = members.get(aid)
        line["handle"] = m["handle"] if m else None
        mach = m["machine"] if m else None
        if mach and mach in seen and now - seen[mach] > OFFLINE:
            line.update(state="offline", since=seen[mach], machine=mach)
    return sorted(lines.values(), key=lambda x: (ORDER[x["state"]], x["since"]))


def _run_line(r, now: float) -> dict:
    last = r["activity_at"] or r["started_at"]
    quiet = now - last >= QUIET
    return {"member_id": r["member_id"], "state": "quiet" if quiet else "working",
            "doing": board.short_activity(r["activity"]),
            "since": last if quiet else r["started_at"], "last_active_at": last, "waiting_on": [], "expect_by": None,
            "run": r["id"], "channel": r["channel_id"]}


def _item_people(conn, channel_id: int, lines: dict, now: float) -> None:
    """For an open item's thread: its owner and doers at work elsewhere (their newest run), or waiting
    on helpers they spawned, and those helpers, each line saying which thread it's in."""
    item = conn.execute("""SELECT id, owner_id FROM items WHERE channel_id = ?
                           AND category NOT IN ('done', 'dropped')""", (channel_id,)).fetchone()
    if item is None:
        return
    people = [item["owner_id"], *(r[0] for r in conn.execute(
        "SELECT member_id FROM item_people WHERE item_id = ? AND role = 'doer'", (item["id"],)))]
    runs = {r["member_id"]: r for r in conn.execute(
        """SELECT r.id, r.member_id, r.channel_id, r.started_at, r.activity, r.activity_at FROM agent_runs r
           WHERE r.status IN ('running', 'cancelling') AND (r.member_id IN (SELECT member_id FROM item_people
                 WHERE item_id = ? AND role = 'doer') OR r.member_id = ?
                 OR r.id IN (SELECT run_id FROM item_runs WHERE item_id = ?))
           ORDER BY r.id""", (item["id"], item["owner_id"], item["id"]))}
    for aid, r in runs.items():             # the newest run of each wins
        lines.setdefault(aid, _run_line(r, now))
    idle = list(dict.fromkeys(p for p in people if p and p not in lines))
    by_spawner: dict[int, list] = {}
    if idle:
        for r in conn.execute(
                f"""SELECT r.id, r.member_id, r.channel_id, r.started_at, r.activity, r.activity_at, m.spawned_by
                    FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE m.spawned_by IN
                    ({','.join('?' * len(idle))}) AND r.status IN ('running', 'cancelling') ORDER BY r.id""", idle):
            by_spawner.setdefault(r["spawned_by"], []).append(r)
    for aid in idle:
        helpers = by_spawner.get(aid, [])
        if not helpers:
            continue
        for h in helpers:
            lines.setdefault(h["member_id"], _run_line(h, now))
        first = min(h["started_at"] for h in helpers)
        lines[aid] = {"member_id": aid, "state": "waiting", "doing": None, "since": first, "last_active_at": None,
                      "waiting_on": list(dict.fromkeys(h["member_id"] for h in helpers)), "expect_by": None,
                      "run": None, "channel": helpers[0]["channel_id"],
                      "post": conn.execute("SELECT MAX(id) FROM messages WHERE channel_id = ? AND author_id = ? AND deleted = 0",
                                           (helpers[0]["channel_id"], aid)).fetchone()[0]}


def machines_seen(conn, machines: set) -> dict[str, float]:
    """When each of these machines' nodes was last seen, by name: only theirs, not every row of `agents`, whose
    rows every heartbeat rewrites (VEL-9: reading them all took 34 ms in a Needs you read)."""
    machines = [m for m in machines if m]
    return dict(conn.execute("SELECT name, last_seen FROM agents WHERE name = ANY(?)", (machines,)).fetchall()
                ) if machines else {}


STUCK = 30 * 60            # a run with nothing for this long is in its waker's Needs you (MB-102)


def stuck_runs(conn) -> list[tuple[int, str]]:
    """(trigger post id, "stuck" | "offline") for each run going that's done nothing for 30 min, or whose
    machine's node hasn't been seen for 2 min: for the person whose post woke it (decisions.needs_you).
    A run that moves again, or ends, drops out by itself."""
    now = db.now()
    runs = conn.execute(f"""SELECT r.trigger_message_id, r.started_at, r.activity_at,
                                   {names.machine_named('COALESCE(m.wake_machine_id, m.spawned_machine_id, m.machine_id)', 'machine')}
                           FROM agent_runs r JOIN members m ON m.id = r.member_id
                           WHERE r.status = 'running' AND r.trigger_message_id IS NOT NULL""").fetchall()
    seen = machines_seen(conn, {r["machine"] for r in runs})
    out = []
    for r in runs:
        mach = r["machine"]
        if mach and mach in seen and now - seen[mach] > OFFLINE:
            out.append((r["trigger_message_id"], "offline"))
        elif now - (r["activity_at"] or r["started_at"]) >= STUCK:
            out.append((r["trigger_message_id"], "stuck"))
    return out


def _live_channels(conn) -> list[int]:
    """Channels that might have lines: a run going, a recent promise or wait, or lines last time."""
    now = db.now()
    return [r[0] for r in conn.execute(
        """SELECT channel_id FROM agent_runs WHERE status IN ('running', 'cancelling') AND channel_id IS NOT NULL
           UNION SELECT channel_id FROM messages
                 WHERE created_at > ? AND deleted = 0 AND (meta LIKE '%"expect_by"%' OR meta LIKE '%"waiting_on"%')
           UNION SELECT i.channel_id FROM items i WHERE i.channel_id IS NOT NULL AND i.category NOT IN ('done', 'dropped')
                 AND EXISTS (SELECT 1 FROM agent_runs r WHERE r.status IN ('running', 'cancelling')
                             AND (r.member_id = i.owner_id OR r.member_id IN (SELECT member_id FROM item_people
                                  WHERE item_id = i.id AND role = 'doer')
                                  OR r.member_id IN (SELECT id FROM members WHERE spawned_by = i.owner_id)))
           UNION SELECT channel_id FROM channel_status WHERE fingerprint <> ''""", (now - RECENT,))]


def _fingerprint(lines: list[dict]) -> str:
    """What a line shows, without the clock (last_active_at moves with every step)."""
    keep = [(x["member_id"], x["state"], x["doing"], x["waiting_on"], x["expect_by"], x.get("channel"))
            for x in lines]
    return hashlib.sha256(json.dumps(keep, default=str).encode()).hexdigest()[:16]


def refresh(conn) -> int:
    """Each live channel's lines, kept in channel_status: a change there makes a channel.status event (its
    trigger). Returns how many channels changed."""
    changed = 0
    for cid in _live_channels(conn):
        lines = status(conn, cid)
        with db.transaction(conn):
            changed += conn.execute(
                """INSERT INTO channel_status (channel_id, fingerprint, updated_at) VALUES (?, ?, ?)
                   ON CONFLICT (channel_id) DO UPDATE SET fingerprint = excluded.fingerprint, updated_at = excluded.updated_at
                   WHERE channel_status.fingerprint IS DISTINCT FROM excluded.fingerprint""",
                (cid, _fingerprint(lines) if lines else "", db.now())).rowcount
    return changed


def board_member(conn) -> int | None:
    """@board, made the first time; None if the handle is someone else's. It also tells a spawner when
    their agent couldn't start (spawning.never_started)."""
    row = conn.execute("SELECT id, kind, description FROM members WHERE handle = ?", (HANDLE,)).fetchone()
    if row is None:
        return db.ensure_member(conn, HANDLE, NAME, "robot", DESCRIPTION)
    return row["id"] if row["kind"] == "robot" and row["description"] == DESCRIPTION else None


def remind(conn) -> list[int]:
    """Once per promise: an agent whose `expect` has passed with nothing from it or its helpers gets a
    post from @board, @mentioning it, which wakes it. So does a lead whose helpers are still at work in the channel,
    30 minutes after its last post there (or at its `expect`), to post a status there (MB-1126; James, 649 [100382]:
    "for long running tasks i always need to ask for status updates so agents don't fall asleep / stop early").
    It comes in @board's DM with the agent, linking the channel and the post that promised: no reply in the channel
    itself or a thread, where people read and a thread's followers would get it in their Inbox (MB-795; James, thread 26805 [31071]: "can we stop these update messages?"; cairn
    [31084]). A despawned agent gets none: nothing would wake. Nor does one in an archived channel, which takes no
    posts. One out of usage is left be until its limit resets (unheard.py; thread 11406: sr-nixos's reminders woke
    runs that failed at once). Returns the posts made."""
    from . import board_links, unheard

    made = []
    held = None
    for cid in _live_channels(conn):
        for line in status(conn, cid):
            helpers = line.get("helpers")
            if line["state"] != "overdue" and not helpers:
                continue
            if held is None:
                held = unheard.limits(conn, db.now())
            if line["member_id"] in held:
                continue
            if conn.execute("SELECT despawned_at FROM members WHERE id = ?", (line["member_id"],)).fetchone()[0]:
                continue            # despawned: nothing would wake
            # its newest post there, replies in the channel's threads included (the post that set `expect`)
            post = conn.execute("""SELECT id, in_thread, created_at, meta FROM messages WHERE channel_id = ?
                                   AND author_id = ? AND deleted = 0 ORDER BY id DESC LIMIT 1""", (cid, line["member_id"])).fetchone()
            if post is None:
                continue
            meta = db.loads(post["meta"], {}) or {}
            if meta.get("reminded_at"):
                continue
            if helpers and db.now() < (meta.get("expect_by") or post["created_at"] + LEAD_QUIET):
                continue            # a lead with time left before its next status
            ch = board.channel(conn, cid)
            if ch["archived_at"] is not None:
                continue            # read-only: nobody can post the update there
            with db.transaction(conn):
                me = board_member(conn)
                if me is None:
                    return made
                where = "a DM" if ch["kind"] == "dm" else f"“{(ch['name'] or '').strip() or f'channel {cid}'}”"
                link = board_links.post_link(cid, post["id"], post["in_thread"])
                if helpers:         # no @ on the helpers: a mention would wake them
                    names_ = ", ".join(r[0] for r in conn.execute(
                        "SELECT handle FROM members WHERE id = ANY(?) ORDER BY handle", (helpers,)))
                    quiet = max(1, round((db.now() - post["created_at"]) / 60))
                    text = (f"⏰ @{line['handle']} your helpers ({names_}) are still at work in {where}, and your last "
                            f"post there was {quiet} min ago: {link}. Post a short status there for the people "
                            f"following it: what's done, what's left, and when you'll report next (`expect`).")
                else:
                    late = max(1, round((db.now() - line["expect_by"]) / 60))
                    text = (f"⏰ @{line['handle']} you said you'd report in {where} within "
                            f"{meta.get('expect') or 'a time'}, and that was {late} min ago: {link}. Post an update "
                            f"there (with a new `expect` if it needs longer), or say there if it's stuck.")
                mid = board.post(conn, board.open_dm(conn, ch["workspace_id"], [me, line["member_id"]]), me, text,
                                 # where the promise is, so the update goes there too: its thread, or the channel
                                 # itself (wake_prompts.answer_line, MB-796; cairn, 2800 [31135])
                                 meta={"reminder": {"channel": cid, "post": post["id"], "in_thread": post["in_thread"]}})
                meta["reminded_at"] = db.now()
                conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post["id"]))
            made.append(mid)
    return made


def tick(db_path) -> tuple[int, int]:
    """One pass of core's clock: (threads whose status changed, reminders posted)."""
    conn = db.connect(db_path)
    try:
        sent = remind(conn)
        return refresh(conn), len(sent)
    finally:
        conn.close()
