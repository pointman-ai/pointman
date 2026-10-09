"""A spawn into a folder its machine's node doesn't let agents run in (James, thread 1018 [6064]): a person
is asked, and if nobody answers within a few minutes the agent starts in the node's own folder instead.

**Ask.** The node refuses the spawn with `{"folder_not_allowed": <folder>}`. Core posts a card in the
spawn's thread, by whoever spawned it, mentioning the workspace's owners: the post's `folder`. The spawn's
own card says it's waiting.

**Allow.** An owner taps Allow in an app paired as a device, which signs `folder.allow` with its key. Core
checks the signature, then sends that machine's node `folder.allow` with the signature unchanged: the
node checks it against the devices pinned there, makes the folder and adds it to its node-allow.toml.
The node's `done` spawns the agent there.

**Otherwise.** Not now, no answer within WAIT seconds, or a node that couldn't add it: the agent is
spawned in `~/agents/<name>`, in the folder every node lets agents run in, and the card says why.

Each change of state is a `folder.updated` event about the card's post (pg.SCHEMA's trigger).
"""

from __future__ import annotations

from . import audit, board, db, decisions, permissions, spawning, terminals

KIND = "folder.allow"
WAIT = 180                       # seconds a card waits for a person before the agent starts in HOME
HOME = "~/agents"                # every node's own folder for agents: made at its start, always allowed


def ref(fid: int) -> str:
    return f"fold_{fid}"


def home(handle: str) -> str:
    return f"{HOME}/{handle}"


def card_text(who: list[dict], handle: str, machine: str, folder: str) -> str:
    mention = " ".join(f"@{o['handle']}" for o in who)
    return (f"{mention} **{handle}** is to work in {permissions.code(folder)} on **{machine}**, which doesn't let "
            f"agents run there yet. Allow it? If nobody does within {WAIT // 60} minutes, it starts in "
            f"{permissions.code(home(handle))} instead.\n\n"
            "Allowing it is signed by your device: then the machine's node adds the folder, and agents can run "
            "in it from now on.")


def ask(conn, spawn_req, folder: str) -> int:
    """The node refused the spawn for its folder: the card, and the spawn's card waits. Returns its id."""
    p = db.loads(spawn_req["params"], {}) or {}
    channel = board.channel(conn, p["channel_id"])
    who = permissions.owners(conn, channel["workspace_id"])
    t = db.now()
    mid = board.post(conn, p["channel_id"], p["spawned_by"], card_text(who, p["handle"], spawn_req["machine"], folder),
                     thread_id=p["thread_id"], kind="folder", meta={"needs": sorted(o["id"] for o in who)})
    fid = conn.execute("""INSERT INTO spawn_folders (workspace_id, channel_id, message_id, thread, asked_by, machine,
                                                     folder, handle, spawn, deadline, created_at, updated_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (channel["workspace_id"], p["channel_id"], mid, p["thread_id"], p["spawned_by"],
                        spawn_req["machine"], folder, p["handle"], spawn_req["params"], t + WAIT, t, t)).fetchone()[0]
    spawning.update_card(conn, p.get("card_id"), status="waiting",
                  note=f"waiting for a person to allow {folder} on {spawn_req['machine']}")
    return fid


def _live(conn, r) -> None:
    if conn.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0", (r["message_id"],)).fetchone() is None:
        raise terminals.Refused(409, "conflict", "that card was deleted")


def _settled(conn, r) -> None:
    """Decided: out of the owners' Needs you (the card asked them)."""
    for member_id in (db.loads(board.message(conn, r["message_id"])["meta"], {}) or {}).get("needs") or []:
        decisions.mark_done(conn, member_id, r["message_id"])


def _respawn(conn, r, folder: str) -> int:
    """The agent's spawn again, in `folder`, under the same card. Returns the new spawn job's id."""
    p = {**(db.loads(r["spawn"], {}) or {}), "dir": folder}
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                          VALUES ('spawn', ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (db.dumps(p), board.member(conn, r["asked_by"])["handle"], r["asked_by"], r["machine"],
                        t, t)).fetchone()[0]
    spawning.moved(conn, p, r["machine"], folder)
    return rid


def _home_instead(conn, r, state: str, why: str) -> None:
    """Not allowed, for whatever reason: the agent starts in the node's own folder, and the card says why."""
    conn.execute("UPDATE spawn_folders SET state = ?, result = ?, updated_at = ? WHERE id = ?",
                 (state, why, db.now(), r["id"]))
    _respawn(conn, r, home(r["handle"]))


def approve(conn, r, p, workspace_id: int, signed: dict, device: str) -> int:
    """An owner's signed approval: its machine's node is sent folder.allow, with the signature unchanged.
    Returns the job's id."""
    _live(conn, r)
    t = db.now()
    with db.transaction(conn):
        if not conn.execute("""UPDATE spawn_folders SET state = 'approved', decided_by = ?, decided_at = ?, device = ?,
                               updated_at = ? WHERE id = ? AND state = 'open'""",
                            (p.member_id, t, device, t, r["id"])).rowcount:
            raise terminals.Refused(409, "conflict", "that card isn't open any more")
        rid = terminals.queue(conn, KIND, {"request": ref(r["id"]), "folder": r["folder"], "handle": r["handle"],
                                           "thread": r["thread"], "signed": signed}, r["machine"], p, workspace_id)
        conn.execute("UPDATE spawn_folders SET request_id = ? WHERE id = ?", (rid, r["id"]))
        _settled(conn, r)
        audit.by(conn, p, "folder.approved", ref(r["id"]),
                 {"machine": r["machine"], "folder": r["folder"], "for": f"@{r['handle']}", "device": device},
                 workspace_id)
    return rid


def decline(conn, r, p, workspace_id: int) -> None:
    """Not now: the agent starts in the node's own folder instead."""
    _live(conn, r)
    with db.transaction(conn):
        if conn.execute("SELECT state FROM spawn_folders WHERE id = ?", (r["id"],)).fetchone()["state"] != "open":
            raise terminals.Refused(409, "conflict", "that card isn't open any more")
        conn.execute("UPDATE spawn_folders SET decided_by = ?, decided_at = ? WHERE id = ?",
                     (p.member_id, db.now(), r["id"]))
        _settled(conn, r)
        _home_instead(conn, r, "declined", f"not allowed: it starts in {home(r['handle'])}")
        audit.by(conn, p, "folder.declined", ref(r["id"]),
                 {"machine": r["machine"], "folder": r["folder"], "for": f"@{r['handle']}"}, workspace_id)


def job_ended(conn, req, status: str, message: str | None) -> None:
    """Its node answered folder.allow: done spawns the agent in the folder; anything else in the node's own,
    with the node's words on the card."""
    r = conn.execute("SELECT * FROM spawn_folders WHERE request_id = ? AND state = 'approved'", (req["id"],)).fetchone()
    if r is None:
        return
    with db.transaction(conn):
        if status == "done":
            conn.execute("UPDATE spawn_folders SET state = 'added', updated_at = ? WHERE id = ?", (db.now(), r["id"]))
            _respawn(conn, r, r["folder"])
        else:
            said = " ".join((message or status).split())[:500]
            _home_instead(conn, r, "failed", f"{r['machine']} couldn't add it ({said}): it starts in "
                                             f"{home(r['handle'])}")


def expire(conn) -> int:
    """Cards nobody answered in time: their agents start in the node's own folder. Returns how many."""
    due = conn.execute("SELECT * FROM spawn_folders WHERE state = 'open' AND deadline <= ?", (db.now(),)).fetchall()
    for r in due:
        with db.transaction(conn):
            _settled(conn, r)
            _home_instead(conn, r, "expired", f"nobody answered within {WAIT // 60} minutes: it starts in "
                                              f"{home(r['handle'])}")
    return len(due)


def expire_due(db_path) -> int:
    """One pass of core's clock (app.py)."""
    conn = db.connect(db_path)
    try:
        return expire(conn)
    finally:
        conn.close()
