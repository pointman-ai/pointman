"""Secrets on the board (share_secret, save_secret): who may save each one, and the seals the
Mac made of it, one per machine (agent/vault.py reads, seals and writes). The board never holds
a value: only sealed bytes, names and sizes.

A secret starts 'reading' (the sharer's Mac has been asked to read it) and becomes 'ready' when
that Mac hands over its seals; then it's announced in the thread, @mentioning who may save it.
It lasts until revoked, unless it was stored with an expiry (a quick share: an hour, say).

Machines: each sends its public key, but nothing is sealed to a key until a person approves it,
comparing its fingerprint with the one the machine shows (the app, or `mb machine approve`).
"""

import sqlite3

from ..agent.vault import fingerprint
from . import board, db


def create(conn, *, shared_by: int, machine: str, recipients: list[int], channel_id: int,
           thread_id: int | None, title: str | None, text: str, hours: float | None) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO secrets (shared_by, machine, recipients, channel_id, thread_id, title,
                                                text, created_at, expires_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                        (shared_by, machine, db.dumps(recipients), channel_id, thread_id, title, text, t,
                         t + max(0.05, hours) * 3600 if hours else None)).lastrowid


def get(conn, secret_id: int) -> sqlite3.Row | None:
    return conn.execute("SELECT * FROM secrets WHERE id = ?", (secret_id,)).fetchone()


def recipients(secret) -> list[int]:
    return db.loads(secret["recipients"], []) or []


def may_save(secret, member_id: int) -> bool:
    return member_id == secret["shared_by"] or member_id in recipients(secret)


def expired(secret) -> bool:
    return secret["expires_at"] is not None and secret["expires_at"] < db.now()


def machines(conn, secret) -> list[str]:
    """The machines to seal it for: where it was read, and where each recipient's session runs."""
    ids = recipients(secret)
    rows = conn.execute(f"SELECT machine FROM members WHERE id IN ({','.join('?' * len(ids))})", ids) if ids else []
    return sorted({secret["machine"], *(r["machine"] for r in rows if r["machine"])})


def key_status(row) -> str:
    """approved: secrets are sealed to its key. pending: never approved. changed: it sent a new
    key, which isn't used until approved (the approved one still is)."""
    if row["approved_key"] is None:
        return "pending"
    return "approved" if row["approved_key"] == row["public_key"] else "changed"


def key_out(row) -> dict:
    return {"machine": row["machine"], "status": key_status(row), "fingerprint": fingerprint(row["public_key"]),
            "approved_fingerprint": fingerprint(row["approved_key"]) if row["approved_key"] else None,
            "sent_at": row["updated_at"], "approved_at": row["approved_at"], "approved_by": row["approved_by"]}


def set_machine_key(conn, machine: str, public_key: str, token_name: str) -> tuple[dict, bool]:
    """The key a machine's agent sent (on every start). Returns its state, and whether it's newly
    waiting for a person's approval (a new machine, or a new key for one)."""
    fingerprint(public_key)                          # a real key, or this raises
    row = conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone()
    newly = row is None or row["public_key"] != public_key
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at) VALUES (?, ?, ?, ?)
                    ON CONFLICT (machine) DO UPDATE SET public_key = excluded.public_key,
                    token_name = excluded.token_name, updated_at = CASE WHEN machine_keys.public_key =
                    excluded.public_key THEN machine_keys.updated_at ELSE excluded.updated_at END""",
                 (machine, public_key, token_name, db.now()))
    out = key_out(conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone())
    return out, newly and out["status"] != "approved"


def all_machine_keys(conn) -> list[dict]:
    return [key_out(r) for r in conn.execute("SELECT * FROM machine_keys ORDER BY machine")]


def approve(conn, machine: str, by: str, fingerprint_seen: str | None = None) -> dict:
    """A person approves the key a machine sent, so secrets can be sealed to it. With
    fingerprint_seen, only if it's that key (what the person compared)."""
    row = conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone()
    if row is None:
        raise board.BoardError(f"no machine called {machine!r} has sent a key (is its agent running?)")
    if fingerprint_seen and _plain(fingerprint_seen) != _plain(fingerprint(row["public_key"])):
        raise board.BoardError(f"{machine}'s key is {fingerprint(row['public_key'])}, not {fingerprint_seen}: "
                               "don't approve it")
    conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_at = ?, approved_by = ? "
                 "WHERE machine = ?", (db.now(), by, machine))
    return key_out(conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone())


def reject(conn, machine: str) -> None:
    """Turn down the key a machine sent: a machine never approved is forgotten (its agent sends
    its key again when it restarts); one that was keeps its approved key."""
    row = conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone()
    if row is None:
        raise board.BoardError(f"no machine called {machine!r} has sent a key")
    if row["approved_key"] is None:
        conn.execute("DELETE FROM machine_keys WHERE machine = ?", (machine,))
    else:
        conn.execute("UPDATE machine_keys SET public_key = approved_key WHERE machine = ?", (machine,))


def _plain(fp: str) -> str:
    return "".join(c for c in fp.upper() if c.isalnum())


def machine_keys(conn, machines: list[str]) -> dict[str, str]:
    """The approved keys of these machines: the only ones anything is sealed to."""
    rows = conn.execute(f"SELECT machine, approved_key FROM machine_keys WHERE approved_key IS NOT NULL "
                        f"AND machine IN ({','.join('?' * len(machines))})", machines) if machines else []
    return {r["machine"]: r["approved_key"] for r in rows}


def ready(conn, secret_id: int, seals: dict[str, str], info: dict) -> int:
    """The sharer's Mac read and sealed it: keep the seals (for the machines it may go to) and
    announce it. Returns the announcing post's id."""
    s = get(conn, secret_id)
    if s is None or s["status"] != "reading":
        raise board.BoardError(f"secret {secret_id} isn't waiting to be read")
    allowed = set(machines(conn, s))
    kept = {m: v for m, v in seals.items() if m in allowed}
    if not kept:
        raise board.BoardError(f"no seal for {', '.join(sorted(allowed))}")
    name = str(info.get("name") or "secret")[:200]
    for machine, sealed in kept.items():
        conn.execute("INSERT OR REPLACE INTO secret_seals (secret_id, machine, sealed) VALUES (?, ?, ?)",
                     (secret_id, machine, sealed))
    info = {k: info[k] for k in ("kind", "bytes", "keys") if k in info}
    mid = board.post(conn, s["channel_id"], s["shared_by"], announcement(conn, s, name), thread_id=s["thread_id"],
                     title=s["title"], meta={"secret": secret_id}, machine=s["machine"])
    root = board.message(conn, mid)
    conn.execute("""UPDATE secrets SET status = 'ready', name = ?, info = ?, message_id = ?, thread_id = ?
                    WHERE id = ?""", (name, db.dumps(info), mid, root["thread_id"] or mid, secret_id))
    return mid


def announcement(conn, s, name: str) -> str:
    who = ", ".join(f"@{board.member(conn, r)['handle']}" for r in recipients(s))
    line = (f"🔑 Secret {s['id']}: **{name}**, for {who}. `save_secret({s['id']}, path)` writes it to a file "
            f"on your machine without showing it to you.")
    if s["expires_at"] is not None:
        minutes = round((s["expires_at"] - s["created_at"]) / 60)
        line += " Expires in " + (f"{minutes} min" if minutes < 120 else f"{round(minutes / 60)} h" if minutes < 2880
                                  else f"{round(minutes / 1440)} days") + "."
    text = (s["text"] or "").strip()
    return f"{text}\n\n{line}" if text else line


def seal_for(conn, secret_id: int, machine: str) -> str | None:
    row = conn.execute("SELECT sealed FROM secret_seals WHERE secret_id = ? AND machine = ?",
                       (secret_id, machine)).fetchone()
    return row["sealed"] if row else None


def forget_expired(conn) -> None:
    conn.execute("DELETE FROM secret_seals WHERE secret_id IN (SELECT id FROM secrets WHERE expires_at IS NOT NULL "
                 "AND expires_at < ?)", (db.now(),))
