"""Pairing a new device from an app you're signed in on (James, thread 649 [1990]).

An app asks core for a pairing code and shows it as a QR. The new device scans it and trades the
code for its own app token, signed in as the same person: it shows in Settings › Apps and is signed
out on its own. No node is involved, since a node never acts as a person.

- **The QR carries a code, never a token:** anyone who photographs it gets nothing once it's used or
  after a few minutes.
- **A code works once,** for CODE_MINUTES, and core keeps only its hash.
- **Every pairing is audited** (`app.paired`, with the app that asked), and a person has at most
  MAX_OPEN codes waiting at once.
"""

from __future__ import annotations

import hashlib
import secrets

from . import audit, db
from .admin import hash_token

CODE_MINUTES = 10
MAX_OPEN = 5

SCHEMA = """
CREATE TABLE IF NOT EXISTS pairings (            -- pairing codes waiting to be used (pairing.py)
    code_hash TEXT PRIMARY KEY,
    member_id INTEGER NOT NULL REFERENCES members(id),
    name TEXT,                                   -- what the new device will be called
    asked_by INTEGER,                            -- the token (an app) that asked for the code
    created_at REAL NOT NULL,
    expires_at REAL NOT NULL,
    used_at REAL,
    token_id INTEGER                             -- the app token it became
);
"""


class PairingError(Exception):
    pass


def migrate(db_path) -> None:
    conn = db.connect(db_path)
    try:
        conn.executescript(SCHEMA)
    finally:
        conn.close()


def _hash(code: str) -> str:
    return hashlib.sha256(code.encode()).hexdigest()


def new_code(conn, member_id: int, asked_by: int | None, name: str | None) -> tuple[str, float]:
    """A one-time code for a new device of this person's: (code, expires_at)."""
    t = db.now()
    conn.execute("DELETE FROM pairings WHERE expires_at < ?", (t - 86400,))
    waiting = conn.execute("SELECT COUNT(*) FROM pairings WHERE member_id = ? AND used_at IS NULL AND expires_at > ?",
                           (member_id, t)).fetchone()[0]
    if waiting >= MAX_OPEN:
        raise PairingError(f"you have {waiting} pairing codes waiting: use one, or wait {CODE_MINUTES} minutes")
    code = secrets.token_urlsafe(18)
    conn.execute("""INSERT INTO pairings (code_hash, member_id, name, asked_by, created_at, expires_at)
                    VALUES (?, ?, ?, ?, ?, ?)""",
                 (_hash(code), member_id, (name or "").strip()[:64] or None, asked_by, t, t + CODE_MINUTES * 60))
    return code, t + CODE_MINUTES * 60


def redeem(conn, code: str, name: str | None) -> tuple[str, int]:
    """Trade a code for a new app token (once): (token, member_id). Inside a transaction."""
    row = conn.execute("SELECT * FROM pairings WHERE code_hash = ?", (_hash(code or ""),)).fetchone()
    if row is None or row["used_at"] is not None or row["expires_at"] < db.now():
        raise PairingError("that pairing code isn't valid (used, expired, or mistyped): make a new one")
    label = (name or "").strip()[:64] or row["name"] or "a new device"
    token = f"mb_{secrets.token_urlsafe(24)}"
    tid = conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, 'member', ?, ?, ?) "
                       "RETURNING id", (label, hash_token(token), row["member_id"], db.now())).fetchone()[0]
    conn.execute("UPDATE pairings SET used_at = ?, token_id = ? WHERE code_hash = ?", (db.now(), tid, row["code_hash"]))
    audit.record(conn, row["member_id"], "app.paired", f"app_{tid}", {"name": label, "asked_by": row["asked_by"]},
                 token_id=row["asked_by"], token_kind="app")
    return token, row["member_id"]
