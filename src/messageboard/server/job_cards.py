"""The card `/add`, `/remove`, `/upgrade` and `/sign-in` leave where they're run (MB-1190 part 2; loupe, thread 649
[115959]): run in a channel or a thread, each posts one card there, In progress, and core moves that same post as its
jobs end. Run anywhere else (the CLI with no channel), each keeps today's private reply only.

- **What it follows:** the jobs the command queued, each `requests.post_id` naming the card and its words here
  (`jobs`: the job's number, what it does, its machine); `/sign-in`, the MCP sign-in (`sgn_N`) its node registers
  (`registered`), which moves as sign_in_cards' summary says.
- **Its words** say what happened, machine by machine: "Added Linear on mac-m4.", "Removed …", "Upgraded …". Failed if
  any job failed, naming which failed (and why) and which worked. No new fields: the card is an ExtensionAnswer, state
  and words. `/sign-in`'s link never goes on it: it stays in the private reply.
- **Cancel** (CancelCommand, only whoever ran it) is `/sign-in`'s alone, which waits on a person: its link goes dead
  and its start, if it hasn't started, is cancelled. `/add`, `/remove` and `/upgrade` save where an extension should
  be before their jobs run, so stopping a job wouldn't stop the change: they can't be cancelled (loupe, [116120]).
- **From the machine's member**, as other answers are (or @board, with no machine); in a DM, which only its two
  members post in, from whoever ran it. Its meta's `command_card` keeps it from waking anyone (board.wake_item): a DM,
  a thread followed and a channel alike.
- **Moved** in the transaction that ends each job (app.py's job update), and by core's clock (`sweep`), which catches
  a job that ended before its card named it and a sign-in that ran out of time.
- **Expired** (MB-1193; loupe, thread 649 [116930]): `/add`, `/remove` or `/upgrade` whose jobs no machine has taken
  UNTAKEN after the card, while every one left is still queued (one a machine has taken never expires it). The queue
  never drops a job, and a cancelled install would still count as sent (ext_scope.missing), so the job stays queued:
  the machine does it when it's back, and that late end moves the card from Expired to what happened, as do the ends
  of a job a later card (the same command run again, which reuses a queued install) follows too."""

from __future__ import annotations

from . import board, db, names
from .form_cards import UNSTARTED

VERBS = {"add": ("Adding", "Added", "on"), "remove": ("Removing", "Removed", "from"),
         "upgrade": ("Upgrading", "Upgraded", "on")}
ENDED = ("done", "failed", "cancelled")
UNTAKEN = 24 * 3600     # a card whose jobs no machine has taken expires after a day: a laptop shut overnight isn't one


def make(conn, *, channel_id: int, in_thread: int | None, member_id: int, workspace_id: int, verb: str,
         title: str, text: str, jobs: list[tuple[int, str, str]], extension: str | None = None) -> int:
    """The card for a command run in a channel (inside the caller's transaction): `jobs` (job number, what it does,
    machine) it follows, `title` what it's about (Linear), `extension` its id when it's one extension's."""
    from .ext_commands import machine_member
    from .thread_status import board_member

    who = board.member(conn, member_id)["handle"]
    machine = conn.execute(f"{names.JOBS} WHERE id = ?", (jobs[0][0],)).fetchone()["machine"] if jobs else None
    meta = {"extension": {"id": extension or "", "name": title, "command": verb, "asked_by": who,
                          "status": "running", "text": text.strip()[:300], **({"machine": machine} if machine else {})},
            "command_card": True}
    author = (machine_member(conn, machine) if machine else None) or board_member(conn)
    if not board.may_post_in(conn, board.channel(conn, channel_id), author):
        author = member_id      # a DM is its two members' alone: the card's meta keeps it from waking the other
    mid = board.post(conn, channel_id, author, f"{VERBS.get(verb, ('Signing in to',))[0]} {title} ({who}): "
                     "in progress.", in_thread=in_thread, meta=meta, machine=machine)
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
            _show_sign_in(conn, mid, got["id"])
    check(conn, mid)       # (a job may have ended already)
    return mid


def row(conn, post_id: int):
    return conn.execute("SELECT * FROM job_cards WHERE post_id = ?", (post_id,)).fetchone()


def job_ended(conn, post_id: int, job_id: int | None = None) -> None:
    """One of a card's jobs ended (inside that transaction): its card (the job's post), and any other still waiting on
    it, an expired one included (the same command run again names the queued job it reuses as its own)."""
    if row(conn, post_id) is not None:
        check(conn, post_id)
    if job_id is None:
        return
    for c in conn.execute("""SELECT post_id, jobs FROM job_cards WHERE state IN ('running', 'expired')
                             AND verb <> 'sign-in' AND post_id <> ?""", (post_id,)).fetchall():
        if any(j[0] == job_id for j in db.loads(c["jobs"], []) or []):
            check(conn, c["post_id"])


def registered(conn, sign_in_id: int, extension: str, person_id: int) -> None:
    """An MCP sign-in's node registered its state (oauth.register, inside its transaction): the newest `/sign-in`
    card of that person's for that extension that has none yet follows it."""
    got = conn.execute("""UPDATE job_cards SET sign_in_id = ? WHERE post_id = (
                              SELECT post_id FROM job_cards WHERE verb = 'sign-in' AND extension = ? AND member_id = ?
                              AND sign_in_id IS NULL AND state = 'running' ORDER BY started_at DESC LIMIT 1)
                          RETURNING post_id""", (sign_in_id, extension, person_id)).fetchone()
    if got is not None:
        _show_sign_in(conn, got["post_id"], sign_in_id)
        sign_in_moved(conn, sign_in_id)


def _show_sign_in(conn, post_id: int, sign_in_id: int) -> None:
    """The card says its sign-in as soon as there is one: the apps show its state, and Cancel, from it."""
    m = conn.execute("SELECT meta FROM messages WHERE id = ?", (post_id,)).fetchone()
    meta = db.loads(m["meta"], {}) or {}
    meta.setdefault("extension", {})["sign_in"] = sign_in_id
    conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), post_id))


def sign_in_moved(conn, sign_in_id: int) -> None:
    """sgn_N changed (text_refs.touch, inside the transaction that changed it): a `/sign-in` card following it."""
    c = conn.execute("SELECT post_id FROM job_cards WHERE sign_in_id = ? AND state = 'running'",
                     (sign_in_id,)).fetchone()
    if c is not None:
        check(conn, c["post_id"])


def cancel(conn, post_id: int, member_id: int) -> bool:
    """CancelCommand on a card (inside the caller's transaction): a `/sign-in`'s, only whoever ran it. Its link goes
    dead, so a browser coming back is refused, and its start is cancelled if it hasn't started; the card says Cancelled
    once its start has ended. Whether it changed. `/add`, `/remove` and `/upgrade` can't be cancelled (BoardError)."""
    c = row(conn, post_id)
    if c["verb"] != "sign-in":
        raise board.BoardError(f"/{c['verb']} can't be cancelled: where an extension goes is saved before its jobs run")
    if c["member_id"] != member_id:
        raise PermissionError("only whoever ran a command cancels it")
    if c["state"] != "running" or c["cancelling"]:
        return False
    conn.execute("""UPDATE requests SET status = 'cancelled', message = 'cancelled by whoever ran it', updated_at = ?
                    WHERE post_id = ? AND status = 'queued'""", (db.now(), post_id))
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
    if c is None or c["state"] not in ("running", "expired") or (c["state"] == "expired" and c["verb"] == "sign-in"):
        return
    if c["verb"] == "sign-in":
        _sign_in(conn, c)
        return
    jobs = db.loads(c["jobs"], []) or []
    got = {r["id"]: r for r in conn.execute(
        f"SELECT id, status, message FROM requests WHERE id IN ({','.join('?' * len(jobs)) or 'NULL'})",
        [j[0] for j in jobs]).fetchall()}
    verbs = VERBS[c["verb"]]
    worked = [(what, m) for rid, what, m in jobs if rid in got and got[rid]["status"] == "done"]
    failed = [(what, m, got[rid]["message"] or got[rid]["status"]) for rid, what, m in jobs
              if rid in got and got[rid]["status"] in ("failed", "cancelled")]
    if any(got.get(j[0]) is None or got[j[0]]["status"] not in ENDED for j in jobs):
        untaken = [m for rid, _, m in jobs if rid in got and got[rid]["status"] == "queued"]
        if (c["state"] == "running" and db.now() - c["started_at"] > UNTAKEN and untaken
                and all(got.get(rid) is not None and got[rid]["status"] in (*ENDED, "queued") for rid, _, _ in jobs)):
            _expire(conn, c, verbs, sorted(set(untaken)), worked, failed)
        return
    if failed:
        state = "failed"
        body = f"{verbs[0]} {c['name']} didn't work " + "; ".join(
            f"{verbs[2]} {m}{'' if what == c['name'] else f' ({what})'}: {_sentence(why)}" for what, m, why in failed)
        body = body.rstrip(".") + "." + (f" {verbs[1]} {_listed(worked, verbs[2])}." if worked else "")
    elif not jobs:
        state, body = "done", f"{verbs[0]} {c['name']}: no node is there now, so each " + (
            "drops it" if c["verb"] == "remove" else "gets it") + " when it connects."
    else:
        state, body = "done", f"{verbs[1]} {_listed(worked, verbs[2])}."
    _end(conn, c, state, body, why=failed[0][2] if failed else None)


def _expire(conn, c, verbs, untaken: list[str], worked, failed) -> None:
    """No machine has taken its jobs in UNTAKEN: Expired, saying which, and that they still run (loupe, [116930])."""
    who, one = _and(untaken), len(untaken) == 1
    body = (f"{verbs[0]} {c['name']} expired: {who} {'hasn' if one else 'haven'}'t picked it up in {UNTAKEN // 3600} h. "
            f"It will still run when {who if one else 'they'} {'is' if one else 'are'} back.")
    if worked:
        body += f" {verbs[1]} {_listed(worked, verbs[2])}."
    if failed:
        body += f" Didn't work {verbs[2]} " + "; ".join(f"{m}: {_sentence(why).rstrip('.')}" for _, m, why in failed) + "."
    _end(conn, c, "expired", body)


def _sign_in(conn, c) -> None:
    from .sign_in_cards import load

    jobs = db.loads(c["jobs"], []) or []
    start = conn.execute("SELECT status, message FROM requests WHERE id = ?", (jobs[0][0],)).fetchone() if jobs else None
    if c["cancelling"]:
        if c["sign_in_id"] is not None:      # its link goes dead: a browser coming back is refused
            conn.execute("""UPDATE oauth_states SET used_at = ?, error = 'cancelled by whoever ran it'
                            WHERE id = ? AND used_at IS NULL""", (db.now(), c["sign_in_id"]))
        if c["sign_in_id"] is not None or start is None or start["status"] in ENDED:
            _end(conn, c, "cancelled", f"Signing in to {c['name']} was cancelled.")
        return
    if c["sign_in_id"] is None:
        if start is not None and start["status"] in ("failed", "cancelled"):
            _end(conn, c, "failed", f"Signing in to {c['name']} didn't work: "
                 f"{_sentence(start['message'] or 'it failed')}", why=start["message"])
        elif db.now() - c["started_at"] > UNSTARTED:     # no sign-in ever registered: as a form's card (loupe, [116296])
            _end(conn, c, "expired", f"Signing in to {c['name']} expired.")
        return
    s = load(conn, c["workspace_id"], [c["sign_in_id"]]).get(str(c["sign_in_id"]))
    if s is None or s["state"] in ("waiting", "finishing"):
        conn.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (db.now(), c["post_id"]))
        return
    if s["state"] == "done":
        _end(conn, c, "done", f"Signed in to {c['name']}.")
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
