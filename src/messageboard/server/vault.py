"""Secrets on the board (share_secret, save_secret): who may save each one, and the seals the
Mac made of it, one per machine (agent/vault.py reads, seals and writes). The board never holds
a value: only sealed bytes, names and sizes.

A secret starts 'reading' (the sharer's Mac has been asked to read it) and becomes 'ready' when
that Mac hands over its seals; then it's announced in the thread, @mentioning who may save it.
"""

import sqlite3

from . import board, db

MAX_HOURS = 720


def create(conn, *, shared_by: int, machine: str, recipients: list[int], channel_id: int,
           thread_id: int | None, title: str | None, text: str, hours: float) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO secrets (shared_by, machine, recipients, channel_id, thread_id, title,
                                                text, created_at, expires_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                        (shared_by, machine, db.dumps(recipients), channel_id, thread_id, title, text, t,
                         t + max(0.1, min(hours, MAX_HOURS)) * 3600)).lastrowid


def get(conn, secret_id: int) -> sqlite3.Row | None:
    return conn.execute("SELECT * FROM secrets WHERE id = ?", (secret_id,)).fetchone()


def recipients(secret) -> list[int]:
    return db.loads(secret["recipients"], []) or []


def may_save(secret, member_id: int) -> bool:
    return member_id == secret["shared_by"] or member_id in recipients(secret)


def expired(secret) -> bool:
    return secret["expires_at"] < db.now()


def machines(conn, secret) -> list[str]:
    """The machines to seal it for: where it was read, and where each recipient's session runs."""
    ids = recipients(secret)
    rows = conn.execute(f"SELECT machine FROM members WHERE id IN ({','.join('?' * len(ids))})", ids) if ids else []
    return sorted({secret["machine"], *(r["machine"] for r in rows if r["machine"])})


def set_machine_key(conn, machine: str, public_key: str, token_name: str, *, admin: bool = False) -> None:
    """A Mac's public key. Only the Mac agent that set it (or an admin) can replace it, so another
    token can't swap in a key of its own and have secrets sealed to it."""
    row = conn.execute("SELECT * FROM machine_keys WHERE machine = ?", (machine,)).fetchone()
    if row and row["token_name"] != token_name and row["public_key"] != public_key and not admin:
        raise board.BoardError(f"{machine}'s key was set by the agent token {row['token_name']!r}; "
                               "only it or an admin token can replace it")
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at) VALUES (?, ?, ?, ?)
                    ON CONFLICT (machine) DO UPDATE SET public_key = excluded.public_key,
                    token_name = excluded.token_name, updated_at = excluded.updated_at""",
                 (machine, public_key, token_name, db.now()))


def machine_keys(conn, machines: list[str]) -> dict[str, str]:
    rows = conn.execute(f"SELECT machine, public_key FROM machine_keys WHERE machine IN "
                        f"({','.join('?' * len(machines))})", machines) if machines else []
    return {r["machine"]: r["public_key"] for r in rows}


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
    hours = round((s["expires_at"] - s["created_at"]) / 3600)
    when = f"{hours} h" if hours < 48 else f"{round(hours / 24)} days"
    line = (f"🔑 Secret {s['id']}: **{name}**, for {who}. `save_secret({s['id']}, path)` writes it to a file "
            f"on your Mac without showing it to you. Expires in {when}.")
    text = (s["text"] or "").strip()
    return f"{text}\n\n{line}" if text else line


def seal_for(conn, secret_id: int, machine: str) -> str | None:
    row = conn.execute("SELECT sealed FROM secret_seals WHERE secret_id = ? AND machine = ?",
                       (secret_id, machine)).fetchone()
    return row["sealed"] if row else None


def forget_expired(conn) -> None:
    conn.execute("DELETE FROM secret_seals WHERE secret_id IN (SELECT id FROM secrets WHERE expires_at < ?)",
                 (db.now(),))
