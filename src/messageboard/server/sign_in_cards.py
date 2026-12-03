"""Sign-ins as cards in posts (MB-1056; design: the Checklist direction). A post names a sign-in by its go link
(`<board>/oauth/go/<hash>`, any host: the hash of its state is what names it) or by its id, `sgn_N`, and core stores
it as a ref of kind `sign_in` (text_refs.py). Its summary (SignInSummary, in an answer's Linked) is what the card draws.

- **Two kinds, one number:** an extension's account (sign_ins.py) or an MCP server's tokens (oauth.py's
  oauth_states), numbered from one sequence, so `sgn_N` is never two things.
- **Only this workspace's:** a go link or an id names one of the workspace's sign-ins (an MCP server's: its person is
  in the workspace), else nothing. A summary never carries the hash, the link or its key.
- **States:** waiting (its link waits for its person), finishing (it came back: storing), done, failed (with why, in a
  person's words), expired (nobody signed in in time). Expiry is a time, so the apps turn waiting into expired at
  `expires_at` themselves; every other change sets `updated_at` on the posts that name it (text_refs.touch), whose
  `post.edited` the apps refetch on, never their `edited_at`.
- **A form's sign-in started in a channel** (CreateSignIn's `channel`): once it's done, a post there, as its person,
  names it, and reads right as plain text."""

from __future__ import annotations

import re

from . import db, finishes, sign_ins, text_refs

GO = re.compile(r"https://[^/\s?#]+/oauth/go/([0-9a-f]{64})(?:[?#][^\s]*)?")
JOBS = (sign_ins.START, sign_ins.WAIT, "credential.code", "oauth_code")    # a sign-in's node jobs


def of_hash(conn, ws: int, h: str) -> int | None:
    """The sign-in a go link's hash names, if it's this workspace's."""
    row = conn.execute("SELECT id FROM sign_ins WHERE state_hash = ? AND workspace_id = ?", (h, ws)).fetchone()
    if row is None:
        row = conn.execute("""SELECT o.id FROM oauth_states o JOIN workspace_members wm ON wm.member_id = o.person_id
                              WHERE o.state_hash = ? AND wm.workspace_id = ?""", (h, ws)).fetchone()
    return row[0] if row else None


def here(conn, ws: int, n: int) -> bool:
    """Whether sgn_N is one of this workspace's."""
    return conn.execute("""SELECT 1 FROM sign_ins WHERE id = ? AND workspace_id = ?
                           UNION ALL SELECT 1 FROM oauth_states o
                           JOIN workspace_members wm ON wm.member_id = o.person_id
                           WHERE o.id = ? AND wm.workspace_id = ?""", (n, ws, n, ws)).fetchone() is not None


def _names(conn, ws: int) -> dict[str, str]:
    from .extension_releases import catalogue
    return {k: e.manifest.extension.name for k, e in catalogue(conn, workspace_id=ws).items()}


def _sentence(why: str | None, service: str) -> str | None:
    """A failure's words as one sentence a person reads: a provider's refusal is the person cancelling."""
    why = (why or "").strip()
    if not why:
        return None
    if why in ("access_denied", "user_cancelled") or re.search(r"\b(denied|cancell?ed)\b", why, re.I):
        return f"You cancelled on {service}'s page."
    why = why[0].upper() + why[1:]
    return why if why.endswith((".", "!", "?")) else why + "."


def load(conn, ws: int, numbers: list[int]) -> dict[str, dict]:
    """The workspace's sign-ins among sgn_`numbers`, each as its card's summary: {id, workspace_id, service,
    service_name, person, agent, machine, state, expires_at, done_at, account, error}, by its number as text."""
    if not numbers:
        return {}
    marks = ",".join("?" * len(numbers))
    names = None
    out: dict[str, dict] = {}
    for s in conn.execute(f"{sign_ins.ROW} WHERE s.id IN ({marks}) AND s.workspace_id = ?", (*numbers, ws)).fetchall():
        names = names if names is not None else _names(conn, ws)
        out[str(s["id"])] = _account(conn, s, names.get(s["ext"], s["ext"]))
    rest = [n for n in numbers if str(n) not in out]
    if rest:
        for o in conn.execute(f"""SELECT o.*, mc.name AS machine, r.status AS job_status, r.message AS job_message,
                                         r.updated_at AS job_at
                                  FROM oauth_states o JOIN machines mc ON mc.id = o.machine_id
                                  LEFT JOIN requests r ON r.id = o.request_id
                                  WHERE o.id IN ({",".join("?" * len(rest))}) AND EXISTS (SELECT 1
                                      FROM workspace_members wm WHERE wm.member_id = o.person_id
                                      AND wm.workspace_id = ?)""", (*rest, ws)).fetchall():
            names = names if names is not None else _names(conn, ws)
            out[str(o["id"])] = _mcp(o, ws, names.get(o["extension"], o["extension"]))
    return out


def _account(conn, s, name: str) -> dict:
    now = sign_ins.state(conn, s)
    word = {"starting": "waiting", "code": "waiting", "waiting": "waiting", "storing": "finishing",
            "done": "done"}.get(now["state"], "failed")
    if word == "waiting" and sign_ins.came_back_for(s["id"]):
        word = "finishing"          # back from the provider: held for its person's app to finish
    if word == "failed" and now.get("expired"):
        word = "expired"
    second = conn.execute("SELECT updated_at FROM requests WHERE id = ?", (s["code_request"],)).fetchone() \
        if word == "done" else None
    give_up = sign_ins.GIVE_UP_WAITING if now["waits"] or now["pane"] else sign_ins.GIVE_UP
    return {"id": s["id"], "workspace_id": s["workspace_id"], "service": s["ext"], "service_name": name,
            "person": s["member_id"], "agent": None, "machine": s["machine"], "state": word,
            "expires_at": s["created_at"] + give_up,
            "done_at": second["updated_at"] if second is not None else None,
            "account": (s["label"] or None) if word == "done" else None,
            "error": _sentence(now["error"], name) if word == "failed" else None}


def _mcp(o, ws: int, name: str) -> dict:
    if o["secret_id"] is not None:
        word = "done"
    elif o["job_status"] in ("failed", "cancelled") or o["error"]:
        word = "failed"
    elif o["used_at"] is not None:
        # back, and held for its person's app (finishes.FINISH_SECONDS), then its node's job stores the tokens
        word = "finishing" if o["request_id"] is not None or db.now() - o["used_at"] <= finishes.FINISH_SECONDS \
            else "failed"
    else:
        word = "waiting" if o["expires_at"] >= db.now() else "expired"
    why = o["error"] or (o["job_message"] or o["job_status"] if o["job_status"] in ("failed", "cancelled") else None) \
        or "It wasn't finished in Pointman in time."
    return {"id": o["id"], "workspace_id": ws, "service": o["extension"], "service_name": name,
            "person": o["person_id"],
            "agent": o["started_by"] if o["started_by"] not in (None, o["person_id"]) else None,
            "machine": o["machine"], "state": word, "expires_at": o["expires_at"],
            "done_at": (o["job_at"] or o["taken_at"]) if word == "done" else None, "account": None,
            "error": _sentence(why, name) if word == "failed" else None}


def touch(conn, n: int | None) -> None:
    """sgn_N changed: the posts that name it change too."""
    if n is not None:
        text_refs.touch(conn, "sign_in", str(n))


def job_ended(conn, rid: int) -> None:
    """One of a sign-in's node jobs ended (inside the caller's transaction): its posts change, and a form's sign-in
    that's done is posted in the channel it was started in."""
    s = conn.execute(f"{sign_ins.ROW} WHERE s.start_request = ? OR s.code_request = ?", (rid, rid)).fetchone()
    if s is None:
        o = conn.execute("SELECT id FROM oauth_states WHERE request_id = ?", (rid,)).fetchone()
        touch(conn, o[0] if o else None)
        return
    touch(conn, s["id"])
    if s["channel_id"] is not None and s["code_request"] == rid and sign_ins.state(conn, s)["state"] == "done":
        _post_done(conn, s)


def _post_done(conn, s) -> None:
    """The form's sign-in is done: a post in its channel, as its person, that names it (once)."""
    from . import board
    conn.execute("UPDATE sign_ins SET channel_id = NULL WHERE id = ?", (s["id"],))     # posted once
    ch = conn.execute("SELECT * FROM channels WHERE id = ? AND workspace_id = ?",
                      (s["channel_id"], s["workspace_id"])).fetchone()
    if ch is None or not board.may_post_in(conn, ch, s["member_id"]):
        return
    name = _names(conn, s["workspace_id"]).get(s["ext"], s["ext"])
    who = f" as {s['label']}" if s["label"] else ""
    board.post(conn, ch["id"], s["member_id"], f"Signed in to {name}{who} on {s['machine']}. sgn_{s['id']}",
               machine=s["machine"])
