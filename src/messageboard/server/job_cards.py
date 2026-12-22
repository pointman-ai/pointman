"""The card `/add`, `/remove`, `/upgrade` and `/sign-in` leave where they're run (MB-1190 part 2; loupe, thread 649
[115959]): run in a channel or a thread, each posts one card there, In progress, and core moves that same post as its
jobs end. Run anywhere else (the CLI with no channel), each keeps today's private reply only.

- **What it follows:** the jobs the command queued, each `requests.post_id` naming the card and its words here
  (`jobs`: the job's number, what it does, its machine); `/sign-in`, the MCP sign-in (`sgn_N`) its node registers
  (`registered`), which moves as sign_in_cards' summary says.
- **Its words** say what happened, machine by machine: "Added Linear on mac-m4.", "Removed …", "Upgraded …". Failed if
  any job failed, naming which failed (and why) and which worked. No new fields: the card is an ExtensionAnswer, state
  and words. `/sign-in`'s link never goes on it: it stays in the private reply.
- **Cancel** (CancelCommand, only whoever ran it) stops only the jobs that haven't started. One already running
  finishes, and the card then says Cancelled and which machines have it.
- **Moved** in the transaction that ends each job (app.py's job update), and by core's clock (`sweep`), which catches
  a job that ended before its card named it and a sign-in that ran out of time."""

from __future__ import annotations

from . import board, db

VERBS = {"add": ("Adding", "Added", "on"), "remove": ("Removing", "Removed", "from"),
         "upgrade": ("Upgrading", "Upgraded", "on")}
ENDED = ("done", "failed", "cancelled")


def make(conn, *, channel_id: int, in_thread: int | None, member_id: int, workspace_id: int, verb: str,
         title: str, text: str, jobs: list[tuple[int, str, str]], extension: str | None = None) -> int:
    """The card for a command run in a channel (inside the caller's transaction): `jobs` (job number, what it does,
    machine) it follows, `title` what it's about (Linear), `extension` its id when it's one extension's."""
    who = board.member(conn, member_id)["handle"]
    meta = {"extension": {"id": extension or "", "name": title, "command": verb, "asked_by": who,
                          "status": "running", "text": text.strip()[:300]}}
    mid = board.post(conn, channel_id, member_id, f"{VERBS.get(verb, ('Signing in to',))[0]} {title} ({who}): "
                     "in progress.", in_thread=in_thread, meta=meta)
    conn.execute("""INSERT INTO job_cards (post_id, workspace_id, member_id, verb, name, extension, jobs, started_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                 (mid, workspace_id, member_id, verb, title, extension, db.dumps([list(j) for j in jobs]), db.now()))
    for rid, _, _ in jobs:
        conn.execute("UPDATE requests SET post_id = ? WHERE id = ?", (mid, rid))
    if verb == "sign-in" and jobs:      # its node may have registered it already, before the card was made
        got = conn.execute("""SELECT o.id FROM oauth_states o JOIN requests r ON r.id = ?
                              WHERE o.extension = ? AND o.person_id = ? AND o.created_at >= r.created_at
                              ORDER BY o.created_at DESC LIMIT 1""", (jobs[0][0], extension, member_id)).fetchone()
        if got is not None:
            conn.execute("UPDATE job_cards SET sign_in_id = ? WHERE post_id = ?", (got["id"], mid))
    check(conn, mid)       # (a job may have ended already)
    return mid


def row(conn, post_id: int):
    return conn.execute("SELECT * FROM job_cards WHERE post_id = ?", (post_id,)).fetchone()


def job_ended(conn, post_id: int) -> None:
    """One of a card's jobs ended (inside that transaction)."""
    if row(conn, post_id) is not None:
        check(conn, post_id)


def registered(conn, sign_in_id: int, extension: str, person_id: int) -> None:
    """An MCP sign-in's node registered its state (oauth.register, inside its transaction): the newest `/sign-in`
    card of that person's for that extension that has none yet follows it."""
    conn.execute("""UPDATE job_cards SET sign_in_id = ? WHERE post_id = (
                        SELECT post_id FROM job_cards WHERE verb = 'sign-in' AND extension = ? AND member_id = ?
                        AND sign_in_id IS NULL AND state = 'running' ORDER BY started_at DESC LIMIT 1)""",
                 (sign_in_id, extension, person_id))
    sign_in_moved(conn, sign_in_id)


def sign_in_moved(conn, sign_in_id: int) -> None:
    """sgn_N changed (text_refs.touch, inside the transaction that changed it): a `/sign-in` card following it."""
    c = conn.execute("SELECT post_id FROM job_cards WHERE sign_in_id = ? AND state = 'running'",
                     (sign_in_id,)).fetchone()
    if c is not None:
        check(conn, c["post_id"])


def cancel(conn, post_id: int, member_id: int) -> bool:
    """CancelCommand on a card (inside the caller's transaction): only whoever ran it. Its jobs that haven't started
    are cancelled, and a sign-in not back yet is over; one already running finishes, and the card says Cancelled once
    it has. Whether it changed."""
    c = row(conn, post_id)
    if c["member_id"] != member_id:
        raise PermissionError("only whoever ran a command cancels it")
    if c["state"] != "running" or c["cancelling"]:
        return False
    conn.execute("""UPDATE requests SET status = 'cancelled', message = 'cancelled by whoever ran it', updated_at = ?
                    WHERE post_id = ? AND status = 'queued'""", (db.now(), post_id))
    if c["sign_in_id"] is not None:          # its link goes dead: a browser coming back is refused
        conn.execute("""UPDATE oauth_states SET used_at = ?, error = 'cancelled by whoever ran it'
                        WHERE id = ? AND used_at IS NULL""", (db.now(), c["sign_in_id"]))
    conn.execute("UPDATE job_cards SET cancelling = TRUE WHERE post_id = ?", (post_id,))
    check(conn, post_id)
    return True


def sweep(conn) -> int:
    """Cards still running whose jobs or sign-in ended without their transaction seeing the card (core's clock)."""
    n = 0
    for c in conn.execute("SELECT post_id FROM job_cards WHERE state = 'running'").fetchall():
        with db.transaction(conn):
            check(conn, c["post_id"])
            n += row(conn, c["post_id"])["state"] != "running"
    return n


def check(conn, post_id: int) -> None:
    """The card as its jobs (or sign-in) are now: ended once every one has."""
    c = row(conn, post_id)
    if c is None or c["state"] != "running":
        return
    if c["verb"] == "sign-in":
        _sign_in(conn, c)
        return
    jobs = db.loads(c["jobs"], []) or []
    got = {r["id"]: r for r in conn.execute(
        f"SELECT id, status, message FROM requests WHERE id IN ({','.join('?' * len(jobs)) or 'NULL'})",
        [j[0] for j in jobs]).fetchall()}
    if any(got.get(j[0]) is None or got[j[0]]["status"] not in ENDED for j in jobs):
        if c["cancelling"]:
            conn.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (db.now(), post_id))
        return
    verbs = VERBS[c["verb"]]
    worked = [(what, m) for rid, what, m in jobs if got[rid]["status"] == "done"]
    failed = [(what, m, got[rid]["message"] or "it failed") for rid, what, m in jobs if got[rid]["status"] == "failed"]
    if c["cancelling"]:
        state = "cancelled"
        body = f"{verbs[0]} {c['name']} was cancelled. " + (
            f"{verbs[1]} {_listed(worked, verbs[2])} before it was." if worked else "Nothing was changed.")
    elif failed:
        state = "failed"
        body = f"{verbs[0]} {c['name']} didn't work " + "; ".join(
            f"{verbs[2]} {m}{'' if what == c['name'] else f' ({what})'}: {_sentence(why)}" for what, m, why in failed)
        body = body.rstrip(".") + "." + (f" {verbs[1]} {_listed(worked, verbs[2])}." if worked else "")
    elif not jobs:
        state, body = "done", f"{verbs[0]} {c['name']}: no node is there now, so each gets it when it connects."
    else:
        state, body = "done", f"{verbs[1]} {_listed(worked, verbs[2])}."
    _end(conn, c, state, body, why=failed[0][2] if failed else None)


def _sign_in(conn, c) -> None:
    from .sign_in_cards import load

    if c["sign_in_id"] is None:
        jobs = db.loads(c["jobs"], []) or []
        start = conn.execute("SELECT status, message FROM requests WHERE id = ?",
                             (jobs[0][0],)).fetchone() if jobs else None
        if start is not None and start["status"] in ("failed", "cancelled"):
            _end(conn, c, "cancelled" if c["cancelling"] else "failed",
                 f"Signing in to {c['name']} " + ("was cancelled." if c["cancelling"] else
                                                  f"didn't work: {_sentence(start['message'] or 'it failed')}"),
                 why=start["message"])
        return
    s = load(conn, c["workspace_id"], [c["sign_in_id"]]).get(str(c["sign_in_id"]))
    if s is None or s["state"] in ("waiting", "finishing"):
        conn.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (db.now(), c["post_id"]))
        return
    if s["state"] == "done":
        _end(conn, c, "done", f"Signed in to {c['name']}.")
    elif c["cancelling"]:
        _end(conn, c, "cancelled", f"Signing in to {c['name']} was cancelled.")
    elif s["state"] == "expired":
        _end(conn, c, "expired", f"Signing in to {c['name']} expired.")
    else:
        _end(conn, c, "failed", f"Signing in to {c['name']} didn't work: {s['error'] or 'it failed.'}",
             why=s["error"])


def _listed(items: list[tuple[str, str]], on: str) -> str:
    """Linear on mac-m4 and nixos; rota on nixos."""
    by: dict[str, list[str]] = {}
    for what, machine in items:
        by.setdefault(what, []).append(machine)
    return "; ".join(f"{what} {on} {_and(ms)}" for what, ms in by.items())


def _and(xs: list[str]) -> str:
    return xs[0] if len(xs) == 1 else f"{', '.join(xs[:-1])} and {xs[-1]}"


def _sentence(why: str) -> str:
    why = (why or "").strip()
    why = why[0].upper() + why[1:] if why else "It failed"
    return why if why.endswith((".", "!", "?")) else why + "."


def _end(conn, c, state: str, body: str, why: str | None = None) -> None:
    from ..typed import blockrows   # (it imports conversations, which imports this module's callers)

    conn.execute("UPDATE job_cards SET state = ? WHERE post_id = ?", (state, c["post_id"]))
    m = conn.execute("SELECT meta, deleted FROM messages WHERE id = ?", (c["post_id"],)).fetchone()
    if m is None or m["deleted"]:
        return
    meta = db.loads(m["meta"], {}) or {}
    ext = meta.get("extension") or {}
    ext["status"] = "done" if state == "done" else "failed"
    for k in ("error", "cancelled", "expired"):
        ext.pop(k, None)
    if state == "failed":
        ext["error"] = _sentence(why or "it failed")
    elif state == "cancelled":
        ext["cancelled"], ext["error"] = True, "Cancelled."
    elif state == "expired":
        ext["expired"], ext["error"] = True, "Nobody finished it in time."
    if c["sign_in_id"] is not None:
        ext["sign_in"] = c["sign_in_id"]
    meta["extension"] = ext
    conn.execute("UPDATE messages SET meta = ?, body = ?, updated_at = ? WHERE id = ?",
                 (db.dumps(meta), body, db.now(), c["post_id"]))
    blockrows.rewrite(conn, c["post_id"], [])
