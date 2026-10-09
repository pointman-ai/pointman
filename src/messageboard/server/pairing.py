"""Pairing a new device from an app you're signed in on (James, thread 649 [1990]).

An app asks core for a pairing code and shows it as a QR. The new device scans it and trades the
code for its own app token, signed in as the same person: it shows in Settings › Apps and is signed
out on its own. No node is involved, since a node never acts as a person.

- **The QR carries a code, never a token:** anyone who photographs it gets nothing once it's used or
  after a few minutes.
- **A code works once,** for CODE_MINUTES, and core keeps only its hash.
- **Every pairing is audited** (`app.paired`, with the app that asked), and a person has at most
  MAX_OPEN codes waiting at once.
- **A device begets devices:** a code asked for by a device's token (one paired this way from another
  device, or marked where core runs: `pointman core token device`) pairs a device too. Only devices open
  terminals and answer sessions' questions (terminals.py; security review 2026-10-07, B2), so a token
  made over the API, like the admin token in a Mac's agent.toml, can't pair its way to being one.
"""

from __future__ import annotations

import hashlib
import secrets

from . import audit, db
from .admin import hash_token

CODE_MINUTES = 10
MAX_OPEN = 5

class PairingError(Exception):
    pass


def _hash(code: str) -> str:
    return hashlib.sha256(code.encode()).hexdigest()


def is_device(conn, token_id: int | None) -> bool:
    """A device's own token (see above)."""
    if token_id is None:
        return False
    row = conn.execute("SELECT paired_at FROM tokens WHERE id = ?", (token_id,)).fetchone()
    return row is not None and row["paired_at"] is not None


class Ambiguous(PairingError):
    """More than one app token answers to that name: pick one by its id."""

    def __init__(self, name: str, matches: list[dict]):
        super().__init__(f"{len(matches)} app tokens are called {name!r}: pick one by its id")
        self.matches = matches


def candidates(conn, which: str) -> list[dict]:
    """The person's app tokens `which` names (an id, `app_12`, or a name), with what tells them apart:
    who, when made, when last used, whether pairing made it (its audit says so) and whether it's a device."""
    n = which.removeprefix("app_")
    where, arg = ("t.id = ?", int(n)) if n.isascii() and n.isdigit() else ("t.name = ?", which)
    return [dict(r) for r in conn.execute(
        f"""SELECT t.id, t.name, m.handle, t.created_at, t.last_used, t.paired_at,
                   EXISTS (SELECT 1 FROM audit a WHERE a.action = 'app.paired' AND a.target = 'app_' || t.id) AS paired
            FROM tokens t LEFT JOIN members m ON m.id = t.member_id
            WHERE {where} AND t.kind = 'app' ORDER BY t.id""", (arg,))]


def mark_device(conn, which: str) -> dict:
    """Where core runs (`pointman core token device`), never over the API: the app token `which` names (its id,
    or a name only it has) is a device's from now on. The first device starts the chain and pairs the
    others, so it's the root of trust: a name two tokens share is refused (anyone with a person's token
    can make one called "James's iPhone"), with each to pick from by id."""
    matches = candidates(conn, which)
    if not matches:
        raise PairingError(f"no app token is {which!r} (`pointman core token list` shows them)")
    if len(matches) > 1:
        raise Ambiguous(which, matches)
    conn.execute("UPDATE tokens SET paired_at = COALESCE(paired_at, ?) WHERE id = ?", (db.now(), matches[0]["id"]))
    return matches[0]


def new_code(conn, member_id: int, asked_by: int | None, name: str | None) -> tuple[str, float]:
    """A one-time code for a new device of this person's: (code, expires_at). It pairs a device if a
    device asked for it."""
    t = db.now()
    conn.execute("DELETE FROM pairings WHERE expires_at < ?", (t - 86400,))
    waiting = conn.execute("SELECT COUNT(*) FROM pairings WHERE member_id = ? AND used_at IS NULL AND expires_at > ?",
                           (member_id, t)).fetchone()[0]
    if waiting >= MAX_OPEN:
        raise PairingError(f"you have {waiting} pairing codes waiting: use one, or wait {CODE_MINUTES} minutes")
    code = secrets.token_urlsafe(18)
    conn.execute("""INSERT INTO pairings (code_hash, member_id, name, asked_by, created_at, expires_at, device)
                    VALUES (?, ?, ?, ?, ?, ?, ?)""",
                 (_hash(code), member_id, (name or "").strip()[:64] or None, asked_by, t, t + CODE_MINUTES * 60,
                  int(is_device(conn, asked_by))))
    return code, t + CODE_MINUTES * 60


def redeem(conn, code: str, name: str | None) -> tuple[str, int]:
    """Trade a code for a new app token (once): (token, member_id). Inside a transaction."""
    row = conn.execute("SELECT * FROM pairings WHERE code_hash = ?", (_hash(code or ""),)).fetchone()
    if row is None or row["used_at"] is not None or row["expires_at"] < db.now():
        raise PairingError("that pairing code isn't valid (used, expired, or mistyped): make a new one")
    label = (name or "").strip()[:64] or row["name"] or "a new device"
    token = f"mb_{secrets.token_urlsafe(24)}"
    tid = conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at, paired_at) "
                       "VALUES (?, 'member', ?, ?, ?, ?) RETURNING id",
                       (label, hash_token(token), row["member_id"], db.now(),
                        db.now() if row["device"] else None)).fetchone()[0]
    conn.execute("UPDATE pairings SET used_at = ?, token_id = ? WHERE code_hash = ?", (db.now(), tid, row["code_hash"]))
    audit.record(conn, row["member_id"], "app.paired", f"app_{tid}", {"name": label, "asked_by": row["asked_by"],
                                                                       "device": bool(row["device"])},
                 token_id=row["asked_by"], token_kind="app")
    return token, row["member_id"]
