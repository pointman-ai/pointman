"""A form verb's card (MB-1190; James, thread 649 [115671], [115676]): `/gdrive add aurelio`, run from a person's app,
leaves one post where it was typed, from the moment they press Return, and core moves that same post as the form
goes: In progress, then Signed in or Added, Failed (with why), Cancelled or Expired. Never a second post.

- **Made by RunCommand** (ext_commands.run, `card`): an ExtensionAnswer from the machine's member, as other answers
  are, its meta's `extension` with `form`, `label` and `text`, and a row here that says whose it is and what it's
  following. Agents, the CLI and nodes keep the error that says to open the form in the app.
- **The app passes it on** as `post` to CreateSignIn (a sign-in) or CreateSecretVersion (a typed key): `claim` checks
  it's this workspace's, the caller's, the same extension's and not done, and the card follows that one from then on.
  Try again is the same: the card goes back to In progress, and an earlier sign-in still running is stopped.
- **Core moves it** in the transactions that move what it follows: a sign-in's jobs ending (sign_in_cards.job_ended),
  ending it (sign_ins._end), finishing it (sign_ins.finish), a key being sealed (`sealed`). The apps never write it.
- **Cancelled** (CancelCommand, only whoever ran it): its sign-in's jobs are cancelled, so a late callback stores
  nothing, and a key not sealed yet can't be.
- **Expired:** `sweep`, on core's clock, at the sign-in's own give-up time, or UNSTARTED after the card when nothing
  was started (a form left open, a key never sealed).
- **Its words** say the same as the card, for agents and search, and never hold a value, a link, a code or a token.

The card's state is its meta's `status` (running, done, failed: what apps from before this draw) with `cancelled` or
`expired` beside a failed one."""

from __future__ import annotations

from . import board, db, sign_ins, vault

UNSTARTED = 1800        # a card whose form never started anything expires after 30 minutes
ENDED = ("done", "failed", "cancelled", "expired")


class CardError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def make(conn, *, post_id: int, workspace_id: int, member_id: int, ext: str, form: str, label: str) -> None:
    """The row for a card ext_commands.run just posted (inside its transaction)."""
    conn.execute("""INSERT INTO form_cards (post_id, workspace_id, member_id, ext, form, label, started_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?)""", (post_id, workspace_id, member_id, ext, form, label, db.now()))


def sentence(name: str, label: str, handle: str, state: str, *, sign_in: bool = False, why: str | None = None) -> str:
    """The card's words, as the apps' card says them."""
    what = f"{label} to {name}" if label else name
    if state == "done":
        if sign_in:
            return f"{name} is signed in as {label}." if label else f"{name} is signed in."
        return f"Added {what}."
    if state == "failed":
        return f"Adding {what} didn't work: {why or 'it failed.'}"
    if state == "cancelled":
        return f"Adding {what} was cancelled."
    if state == "expired":
        return f"Adding {what} expired."
    return f"Adding {what} ({handle}): in progress."


def row(conn, post_id: int):
    return conn.execute("SELECT * FROM form_cards WHERE post_id = ?", (post_id,)).fetchone()


def claim(conn, workspace_id: int, member_id: int, post_id: int, ext: str):
    """The card `post` names on a CreateSignIn or CreateSecretVersion, checked: this workspace's, a form card, run by
    the caller, for this extension, and not done. Raises CardError saying which."""
    c = row(conn, post_id)
    m = conn.execute("""SELECT m.id FROM messages m JOIN channels ch ON ch.id = m.channel_id
                        WHERE m.id = ? AND m.deleted = 0 AND ch.workspace_id = ?""",
                     (post_id, workspace_id)).fetchone()
    if c is None or m is None or c["workspace_id"] != workspace_id:
        raise CardError(404, "post: a form command's card in this workspace")
    if c["member_id"] != member_id:
        raise CardError(403, "post: someone else ran that command, so only they can use its card")
    if c["ext"] != ext:
        raise CardError(400, f"post: that card is {c['ext']}'s, not {ext}'s")
    if c["state"] == "done":
        raise CardError(409, "post: that command is done already: run it again for a new one")
    return c


def started_sign_in(conn, post_id: int, sign_in_id: int) -> None:
    """The card now follows this sign-in (inside the transaction that started it): In progress again, and an earlier
    sign-in of its that's still going is stopped."""
    c = row(conn, post_id)
    if c["sign_in_id"] is not None and c["sign_in_id"] != sign_in_id:
        if (old := sign_ins.row(conn, c["sign_in_id"])) is not None:
            sign_ins.cancel(conn, old)
    s = sign_ins.row(conn, sign_in_id)
    conn.execute("""UPDATE form_cards SET sign_in_id = ?, secret_id = NULL, state = 'running', started_at = ?,
                    label = ? WHERE post_id = ?""", (sign_in_id, db.now(), s["label"] or "", post_id))
    _move(conn, post_id, "running")


def started_key(conn, post_id: int, secret_id: int) -> None:
    """The card now follows this typed key's version (inside the transaction that made it): In progress again."""
    c = row(conn, post_id)
    if c["sign_in_id"] is not None and (old := sign_ins.row(conn, c["sign_in_id"])) is not None:
        sign_ins.cancel(conn, old)
    item = vault.get(conn, secret_id)["item"]
    conn.execute("""UPDATE form_cards SET secret_id = ?, sign_in_id = NULL, state = 'running', started_at = ?,
                    label = ? WHERE post_id = ?""", (secret_id, db.now(), label_of(conn, c, item or ""), post_id))
    _move(conn, post_id, "running")


def label_of(conn, c, item: str) -> str:
    """The label a typed key's item says, as its form names items (MB-1190): rota.{label}'s rota.work, or a fixed
    grok.key's grok.key.work; the card's own when the form doesn't say."""
    from .extension_releases import catalogue

    e = catalogue(conn, workspace_id=c["workspace_id"]).get(c["ext"])
    cred = next((f for f in e.manifest.credentials if f.id == c["form"]), None) if e is not None else None
    if cred is None or not cred.matches(item):
        return c["label"]
    prefix = cred.item[: -len("{label}")] if cred.labelled else f"{cred.item}."
    return item[len(prefix):].lower() if item.startswith(prefix) else ""


def sealable(conn, secret_id: int) -> bool:
    """Whether a version may be sealed: not one whose card was cancelled or expired before it was."""
    c = conn.execute("SELECT state FROM form_cards WHERE secret_id = ?", (secret_id,)).fetchone()
    return c is None or c["state"] not in ("cancelled", "expired")


def sealed(conn, secret_id: int) -> None:
    """A typed key's version was sealed (inside that transaction): its card is Added."""
    c = conn.execute("SELECT post_id FROM form_cards WHERE secret_id = ? AND state = 'running'",
                     (secret_id,)).fetchone()
    if c is not None:
        _end(conn, c["post_id"], "done")


def touch(conn, sign_in_id: int) -> None:
    """Its sign-in moved on but isn't over (waiting to finishing): the card gets a new `updated_at`, so the apps
    refetch it with its sign-in's summary, as text_refs.touch does for posts that name it."""
    conn.execute("""UPDATE messages SET updated_at = ? WHERE id IN (SELECT post_id FROM form_cards
                    WHERE sign_in_id = ? AND state = 'running')""", (db.now(), sign_in_id))


def sign_in_moved(conn, s, touched: bool = True) -> None:
    """A sign-in changed (inside the transaction that changed it): its card shows where it is now, done or failed
    (or expired) once it's over, and is touched while it's going (`touched`), so the apps refetch its summary."""
    c = conn.execute("SELECT post_id, state FROM form_cards WHERE sign_in_id = ?", (s["id"],)).fetchone()
    if c is None or c["state"] != "running":
        return
    now = sign_ins.state(conn, s)
    if now["state"] == "done":
        _end(conn, c["post_id"], "done")
    elif now["state"] == "failed":
        if now.get("expired"):
            _end(conn, c["post_id"], "expired")
        else:
            _end(conn, c["post_id"], "failed", why=_why(conn, s, now["error"]))
    elif touched:
        touch(conn, s["id"])


def _why(conn, s, error: str | None) -> str | None:
    from .sign_in_cards import _names, _sentence

    return _sentence(error, _names(conn, s["workspace_id"]).get(s["ext"], s["ext"]))


def cancel(conn, post_id: int, member_id: int) -> bool:
    """CancelCommand on a form card (inside the caller's transaction): only whoever ran it. Its sign-in's jobs are
    cancelled and the card is Cancelled; one that has ended is left as it is. Whether it changed."""
    c = row(conn, post_id)
    if c["member_id"] != member_id:
        raise CardError(403, "only whoever ran a command cancels it")
    if c["state"] != "running":
        return False
    if c["sign_in_id"] is not None and (s := sign_ins.row(conn, c["sign_in_id"])) is not None:
        if sign_ins.state(conn, s)["state"] == "done":       # it finished first: the card says so
            _end(conn, post_id, "done")
            return True
        sign_ins.cancel(conn, s)
    _end(conn, post_id, "cancelled")
    return True


def sweep(conn) -> int:
    """Cards whose time is up (core's clock, every 30 s): a sign-in past its give-up time, or a form that never
    started one, or a key never sealed, UNSTARTED after the card. How many ended."""
    n = 0
    for c in conn.execute("SELECT * FROM form_cards WHERE state = 'running'").fetchall():
        if c["sign_in_id"] is not None:
            s = sign_ins.row(conn, c["sign_in_id"])
            if s is not None:
                with db.transaction(conn):
                    sign_in_moved(conn, s, touched=False)
                n += row(conn, c["post_id"])["state"] != "running"
                continue
        if db.now() - c["started_at"] > UNSTARTED:
            with db.transaction(conn):
                if row(conn, c["post_id"])["state"] == "running":
                    _end(conn, c["post_id"], "expired")
                    n += 1
    return n


def _end(conn, post_id: int, state: str, why: str | None = None) -> None:
    conn.execute("UPDATE form_cards SET state = ? WHERE post_id = ?", (state, post_id))
    _move(conn, post_id, state, why=why)


def _move(conn, post_id: int, state: str, why: str | None = None) -> None:
    """The card's post as `state` says: its meta's `extension` and its words, and its rows made again."""
    from ..typed import blockrows   # (it imports conversations, which imports ext_commands, which imports this)

    m = conn.execute("SELECT meta, deleted FROM messages WHERE id = ?", (post_id,)).fetchone()
    if m is None or m["deleted"]:
        return
    c = row(conn, post_id)
    meta = db.loads(m["meta"], {}) or {}
    ext = meta.get("extension") or {}
    for k in ("error", "cancelled", "expired", "sign_in"):
        ext.pop(k, None)
    if c["sign_in_id"] is not None:
        ext["sign_in"] = c["sign_in_id"]
        if (s := sign_ins.row(conn, c["sign_in_id"])) is not None:
            ext["machine"] = s["machine"]       # the form's machine, where it signs in
    ext.pop("label", None)
    if c["label"]:
        ext["label"] = c["label"]           # the form's, once it's filled in
    ext["status"] = {"running": "running", "done": "done"}.get(state, "failed")
    if state == "failed":
        ext["error"] = why or "It didn't work."
    elif state == "cancelled":
        ext["cancelled"], ext["error"] = True, "Cancelled."
    elif state == "expired":
        ext["expired"], ext["error"] = True, "Nobody finished it in time."
    meta["extension"] = ext
    who = board.member(conn, c["member_id"])["handle"]
    body = sentence(ext.get("name") or c["ext"], c["label"], who, state, sign_in=c["sign_in_id"] is not None, why=why)
    conn.execute("UPDATE messages SET meta = ?, body = ?, updated_at = ? WHERE id = ?",
                 (db.dumps(meta), body, db.now(), post_id))
    blockrows.rewrite(conn, post_id, [])
