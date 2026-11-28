"""Secrets on the board (share_secret, save_secret): who may save each one, and the seals the
Mac made of it, one per machine (agent/vault.py reads, seals and writes). The board never holds
a value: only sealed bytes, names and sizes.

A secret starts 'reading' (the sharer's Mac has been asked to read it) and becomes 'ready' when
that Mac hands over its seals; then it's announced in its channel, @mentioning who may save it.
It lasts until revoked, unless it was stored with an expiry (a quick share: an hour, say).

Machines: each sends its public key, but nothing is sealed to a key until a person approves it,
comparing its fingerprint with the one the machine shows (the app, or `mb machine approve`).

The vault: a secret can also be a named item (store_secret), each store a new version, with a
list of who may use it. A machine that has no seal yet for someone allowed is sealed for by one
that does (reseal), so nothing is ever opened on the board. Every store, save, run, reseal,
grant and revoke is logged, with where and by whom, never what.
"""

import base64
import hashlib
import re
import secrets as tokens
import sqlite3

from . import answer, board, db, names

ITEM_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$")
TICKET_SECONDS = 300
HOURS_MAX = 24 * 365          # an expiry is at most a year away (none: it lasts until revoked)


def fingerprint(public: str) -> str:
    """A machine's public key, short enough to compare by eye before approving it: 3F2A-91C0-77DE-1B44."""
    raw = base64.b64decode(public, validate=True)
    if len(raw) != 32:
        raise ValueError("not an X25519 public key")
    h = hashlib.sha256(raw).hexdigest()[:16].upper()
    return "-".join(h[i:i + 4] for i in range(0, 16, 4))


def create(conn, *, shared_by: int, machine: str, recipients: list[int], channel_id: int | None,
           in_thread: int | None = None, text: str, hours: float | None,
           item: str | None = None, version: int | None = None) -> int:
    """A secret waiting for `machine` to read it. channel_id: where it's announced once sealed (none: a vault item
    stored without saying so); in_thread: the post whose thread the announcement replies in (none: the channel)."""
    if hours and not board.within(hours, 0, HOURS_MAX):
        raise board.BoardError(f"expires_hours: from 0 to {HOURS_MAX} (a year), or none to last until revoked")
    t = db.now()
    return conn.execute(f"""INSERT INTO secrets (shared_by, machine_id, recipients, channel_id, in_thread,
                                                 text, created_at, expires_at, item_id, version)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?, {ITEM_ID}, ?) RETURNING id""",
                        (shared_by, machine_number(conn, machine), db.dumps(recipients), channel_id, in_thread,
                         text, t, t + max(0.05, hours) * 3600 if hours else None, item, version)).fetchone()[0]


def get(conn, secret_id: int) -> sqlite3.Row | None:
    return conn.execute(f"{SECRET} WHERE s.id = ?", (secret_id,)).fetchone()


def recipients(secret) -> list[int]:
    return db.loads(secret["recipients"], []) or []


def may_save(secret, member_id: int) -> bool:
    return member_id == secret["shared_by"] or member_id in recipients(secret)


def may_use(conn, secret, member_id: int) -> bool:
    """A one-off share: its sharer and recipients. A vault item's version: whoever the item's
    access list has now (so granting reaches old versions, and revoking ends them)."""
    if secret["item"]:
        return may_use_item(conn, secret["item"], member_id)
    return may_save(secret, member_id)


def expired(secret) -> bool:
    return secret["expires_at"] is not None and secret["expires_at"] < db.now()


APP = "(app)"     # where a secret was read when an app sealed it on the device (MB-62): no machine (machine_id NULL)
# a version as the code reads it: its item and machine by name beside their numbers (TYPES-19)
SECRET = f"""SELECT s.*, i.name AS item, COALESCE(mc.name, '{APP}') AS machine FROM secrets s
             LEFT JOIN vault_items i ON i.id = s.item_id LEFT JOIN machines mc ON mc.id = s.machine_id"""
ITEM_ID = "(SELECT id FROM vault_items WHERE name = ?)"      # an item's number, from its name


def machine_number(conn, machine: str | None) -> int | None:
    """Where a secret was read or a seal is for, as stored: an app's (APP) is no machine's."""
    return None if machine in (None, APP) else names.machine_number(conn, machine, make=True)


def machines(conn, secret) -> list[str]:
    """The machines to seal it for: where it was read, and where each recipient's session runs
    (for a vault item, everyone on its access list now). One an app sealed on the device goes to every
    approved machine, since a person has no machine of their own; its list still says who may use it."""
    if secret["machine"] == APP:
        return sorted(r[0] for r in conn.execute("""SELECT mc.name FROM machine_keys k
                                                    JOIN machines mc ON mc.id = k.machine_id
                                                    WHERE k.approved_key IS NOT NULL"""))
    ids = access(conn, secret["item"]) if secret["item"] else recipients(secret)
    rows = conn.execute(f"SELECT {names.machine_named('machine_id')} FROM members WHERE id IN ({','.join('?' * len(ids))})",
                        ids) if ids else []
    # and where the workspace's MCP servers that name it are: their nodes resolve it (mcp_servers.py), and an
    # extension's item (rota.work) where that extension runs (ext_vault.py)
    from . import ext_vault
    from .mcp_servers import machines_for_item

    servers = machines_for_item(conn, secret["item"]) if secret["item"] else set()
    running = ext_vault.machines_for_item(conn, secret["item"]) if secret["item"] else set()
    return sorted({secret["machine"], *(r["machine"] for r in rows if r["machine"]), *servers, *running})


def key_status(row) -> str:
    """approved: secrets are sealed to its key. pending: never approved. changed: it sent a new
    key, or its key with another node token than the one approved, which isn't used until approved
    (the approved one still is)."""
    if row["approved_key"] is None:
        return "pending"
    other = row["approved_token_name"] is not None and row["approved_token_name"] != row["token_name"]
    return "approved" if row["approved_key"] == row["public_key"] and not other else "changed"


def key_out(row) -> dict:
    return {"machine": row["machine"], "status": key_status(row), "fingerprint": fingerprint(row["public_key"]),
            "approved_fingerprint": fingerprint(row["approved_key"]) if row["approved_key"] else None,
            "sent_at": row["updated_at"], "approved_at": row["approved_at"], "approved_by": row["approved_by"],
            "key": row["approved_key"]}     # what to seal to (an app sealing a terminal's key, MB-259)


FORMATS = ("v1", "age")
KEY = "SELECT k.*, mc.name AS machine FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id"


def set_machine_key(conn, machine: str, public_key: str, token_name: str,
                    opens: list[str] | None = None) -> tuple[dict, bool]:
    """The key a machine's agent sent (on every start), and the sealed formats it opens (an agent
    that doesn't say opens only v1). Returns its state, and whether it's newly waiting for a
    person's approval (a new machine, or a new key for one)."""
    fingerprint(public_key)                          # a real key, or this raises
    n = names.machine_number(conn, machine, make=True)
    row = conn.execute("SELECT * FROM machine_keys WHERE machine_id = ?", (n,)).fetchone()
    newly = row is None or row["public_key"] != public_key or row["token_name"] != token_name
    formats = ",".join(f for f in FORMATS if f in (opens or []))
    conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, opens) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (machine_id) DO UPDATE SET public_key = excluded.public_key,
                    token_name = excluded.token_name, opens = excluded.opens, updated_at = CASE WHEN
                    machine_keys.public_key = excluded.public_key THEN machine_keys.updated_at
                    ELSE excluded.updated_at END""",
                 (n, public_key, token_name, db.now(), formats))
    out = key_out(conn.execute(f"{KEY} WHERE k.machine_id = ?", (n,)).fetchone())
    return out, newly and out["status"] != "approved"


def all_machine_keys(conn) -> list[dict]:
    return [key_out(r) for r in conn.execute(f"{KEY} ORDER BY mc.name")]


def approve(conn, machine: str, by: str, fingerprint_seen: str | None = None) -> dict:
    """A person approves the key a machine sent, so secrets can be sealed to it. With
    fingerprint_seen, only if it's that key (what the person compared)."""
    n = names.machine_number(conn, machine, make=False)
    row = conn.execute(f"{KEY} WHERE k.machine_id = ?", (n,)).fetchone()
    if row is None:
        raise board.BoardError(f"no machine called {machine!r} has sent a key (is its agent running?)")
    if fingerprint_seen and _plain(fingerprint_seen) != _plain(fingerprint(row["public_key"])):
        raise board.BoardError(f"{machine}'s key is {fingerprint(row['public_key'])}, not {fingerprint_seen}: "
                               "don't approve it")
    conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_token_name = token_name, "
                 "approved_at = ?, approved_by = ? WHERE machine_id = ?", (db.now(), by, n))
    return key_out(conn.execute(f"{KEY} WHERE k.machine_id = ?", (n,)).fetchone())


def reject(conn, machine: str) -> None:
    """Turn down the key a machine sent: a machine never approved is forgotten (its agent sends
    its key again when it restarts); one that was keeps its approved key."""
    n = names.machine_number(conn, machine, make=False)
    row = conn.execute("SELECT * FROM machine_keys WHERE machine_id = ?", (n,)).fetchone()
    if row is None:
        raise board.BoardError(f"no machine called {machine!r} has sent a key")
    if row["approved_key"] is None:
        conn.execute("DELETE FROM machine_keys WHERE machine_id = ?", (n,))
    else:
        conn.execute("""UPDATE machine_keys SET public_key = approved_key,
                        token_name = COALESCE(approved_token_name, token_name) WHERE machine_id = ?""", (n,))


def _plain(fp: str) -> str:
    return "".join(c for c in fp.upper() if c.isalnum())


def machine_keys(conn, machines: list[str], *, formats: bool = False) -> dict:
    """The approved keys of these machines: the only ones anything is sealed to. With formats, each
    with the sealed formats it opens: {machine: {"key": …, "opens": ["v1", "age"]}}."""
    rows = conn.execute(f"SELECT mc.name AS machine, k.approved_key, k.opens FROM machine_keys k "
                        f"JOIN machines mc ON mc.id = k.machine_id WHERE k.approved_key IS NOT NULL "
                        f"AND mc.name IN ({','.join('?' * len(machines))})", machines) if machines else []
    if formats:
        return {r["machine"]: {"key": r["approved_key"], "opens": (r["opens"] or "v1").split(",")} for r in rows}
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
    name = s["item"] or str(info.get("name") or "secret")[:200]
    for machine, sealed in kept.items():
        conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, ?) "
                     "ON CONFLICT (secret_id, machine_id) DO UPDATE SET sealed = excluded.sealed",
                     (secret_id, names.known_machine(conn, machine), sealed))
    info = {k: info[k] for k in ("kind", "bytes", "keys", "name") if k in info}
    conn.execute("UPDATE secrets SET status = 'ready', name = ?, info = ? WHERE id = ?",
                 (name, db.dumps(info), secret_id))
    if s["item"]:
        # a new version of an item MCP servers name: their nodes resolve it again (mcp_servers.py)
        from .mcp_servers import sealed
        from .oauth import stored

        sealed(conn, secret_id, sorted(kept))
        stored(conn, get(conn, secret_id))      # someone's OAuth tokens: resealed wherever the extension is
    if s["channel_id"] is None:               # a vault item stored without announcing it
        return None
    mid = board.post(conn, s["channel_id"], s["shared_by"], announcement(conn, get(conn, secret_id), name),
                     in_thread=s["in_thread"], meta={"secret": secret_id},
                     machine=None if s["machine"] == APP else s["machine"])    # an app's has no machine
    conn.execute("UPDATE secrets SET message_id = ? WHERE id = ?", (mid, secret_id))
    return mid


def announcement(conn, s, name: str) -> str:
    if s["item"]:
        who = ", ".join(f"@{board.member(conn, r)['handle']}" for r in access(conn, s["item"]))
        line = (f"🔑 **{name}** v{s['version']} is in the vault, for {who}. `save_secret(\"{name}\", path)` "
                f"writes it to a file on your machine, or `use_secret(\"{name}\")` hands it to one command, "
                "without showing it to you.")
    else:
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
    row = conn.execute("SELECT sealed FROM secret_seals WHERE secret_id = ? "
                       "AND machine_id = (SELECT id FROM machines WHERE name = ?)", (secret_id, machine)).fetchone()
    return row["sealed"] if row else None


def forget_expired(conn) -> None:
    conn.execute("DELETE FROM secret_seals WHERE secret_id IN (SELECT id FROM secrets WHERE expires_at IS NOT NULL "
                 "AND expires_at < ?)", (db.now(),))


# ---------------------------------------------------------------- the vault: named secrets


def item(conn, name: str) -> sqlite3.Row | None:
    return conn.execute("SELECT * FROM vault_items WHERE name = ?", (name,)).fetchone()


def access(conn, name: str) -> list[int]:
    """Who may use an item: whoever stored it first, and everyone granted it."""
    it = item(conn, name)
    if it is None or it["revoked_at"] is not None:
        return []
    rows = conn.execute("SELECT member_id FROM vault_access WHERE item_id = ? ORDER BY granted_at", (it["id"],))
    return list(dict.fromkeys([it["created_by"], *(r["member_id"] for r in rows)]))


def may_use_item(conn, name: str, member_id: int) -> bool:
    return member_id in access(conn, name)


def current(conn, name: str) -> sqlite3.Row | None:
    """An item's newest version that's ready (whether or not it has expired)."""
    return conn.execute(f"{SECRET} WHERE s.item_id = {ITEM_ID} AND s.status = 'ready' "
                        "ORDER BY s.version DESC NULLS LAST LIMIT 1", (name,)).fetchone()


def store(conn, *, name: str, member_id: int, machine: str, grant: list[int], hours: float | None, note: str,
          channel_id: int | None, text: str) -> int:
    """A new version of a named item (made on first store, by whoever stores it: they're on its
    access list from then on). Only someone on the list can store a new version or grant it.
    Returns the new version's secret id, still to be read by `machine`."""
    if not ITEM_NAME.match(name):
        raise board.BoardError(f"{name!r}: a name is letters, digits, _ . and - (like OPENAI_API_KEY)")
    it = item(conn, name)
    if (it is None or it["revoked_at"] is not None) and names.id_shaped(name):
        raise board.BoardError(f"{name!r} looks like an id: a name is never shaped like one (TYPES-19)")
    t = db.now()
    if it is not None and it["revoked_at"] is None and not may_use_item(conn, name, member_id):
        owner = board.member(conn, it["created_by"])["handle"]
        raise board.BoardError(f"{name} is someone else's: ask @{owner} (or anyone it's shared with) to give "
                               "you access")
    if it is None or it["revoked_at"] is not None:
        conn.execute("""INSERT INTO vault_items (name, created_by, created_at, note) VALUES (?, ?, ?, ?)
                        ON CONFLICT (name) DO UPDATE SET created_by = excluded.created_by,
                        created_at = excluded.created_at, note = excluded.note, revoked_at = NULL,
                        revoked_by = NULL""", (name, member_id, t, note or None))
    elif note:
        conn.execute("UPDATE vault_items SET note = ? WHERE name = ?", (note, name))
    for m in grant:
        give(conn, name, m, member_id)
    version = (conn.execute(f"SELECT MAX(version) FROM secrets WHERE item_id = {ITEM_ID}", (name,)).fetchone()[0]
               or 0) + 1
    return create(conn, shared_by=member_id, machine=machine, recipients=access(conn, name), channel_id=channel_id,
                  text=text, hours=hours, item=name, version=version)


def give(conn, name: str, member_id: int, by: int) -> bool:
    """Put someone on an item's access list. True if they weren't on it."""
    if member_id in access(conn, name):
        return False
    conn.execute(f"INSERT INTO vault_access (item_id, member_id, granted_by, granted_at) VALUES ({ITEM_ID}, ?, ?, ?) "
                 "ON CONFLICT DO NOTHING", (name, member_id, by, db.now()))
    log(conn, "granted", item=name, member_id=by, detail="@" + board.member(conn, member_id)["handle"])
    return True


def take_away(conn, name: str, member_id: int, by: int | None, by_label: str) -> None:
    """Take someone off an item's access list (its first storer stays: revoke the item instead)."""
    it = item(conn, name)
    if it is None or it["revoked_at"] is not None:
        raise board.BoardError(f"there's no {name} in the vault")
    if member_id == it["created_by"]:
        raise board.BoardError(f"@{board.member(conn, member_id)['handle']} stored {name}: revoke it instead")
    conn.execute("DELETE FROM vault_access WHERE item_id = ? AND member_id = ?", (it["id"], member_id))
    log(conn, "ungranted", item=name, member_id=by,
        detail=f"@{board.member(conn, member_id)['handle']} (by {by_label})")


def revoke(conn, name: str, by: int | None, by_label: str) -> list[str]:
    """Nothing can use the item any more: every version's seals are deleted and the access list
    emptied. Returns where its versions were saved, so those files can be dealt with too."""
    it = item(conn, name)
    if it is None or it["revoked_at"] is not None:
        raise board.BoardError(f"there's no {name} in the vault")
    conn.execute("DELETE FROM secret_seals WHERE secret_id IN (SELECT id FROM secrets WHERE item_id = ?)", (it["id"],))
    conn.execute("DELETE FROM vault_access WHERE item_id = ?", (it["id"],))
    conn.execute("UPDATE vault_items SET revoked_at = ?, revoked_by = ? WHERE id = ?", (db.now(), by_label, it["id"]))
    log(conn, "revoked", item=name, member_id=by, detail=f"by {by_label}")
    return saved_at(conn, item_name=name)


def saved_at(conn, *, item_name: str | None = None, secret_id: int | None = None) -> list[str]:
    """Where an item (or one version) was written: "path on machine (vN)", newest first."""
    where, args = (f"l.item_id = {ITEM_ID}", [item_name]) if item_name else ("l.secret_id = ?", [secret_id])
    rows = conn.execute(f"""SELECT l.detail, mc.name AS machine, s.version FROM vault_log l
                            LEFT JOIN secrets s ON s.id = l.secret_id LEFT JOIN machines mc ON mc.id = l.machine_id
                            WHERE {where} AND l.action = 'saved' ORDER BY l.id DESC""", args)
    out = []
    for r in rows:
        line = f"{r['detail']} on {r['machine']}" + (f" (v{r['version']})" if r["version"] else "")
        if line not in out:
            out.append(line)
    return out


# ---------------------------------------------------------------- resealing, tickets, the log


def holders(conn, secret_id: int) -> list[str]:
    return [r["machine"] for r in conn.execute("""SELECT mc.name AS machine FROM secret_seals x
                                                  JOIN machines mc ON mc.id = x.machine_id
                                                  WHERE x.secret_id = ? ORDER BY mc.name""", (secret_id,))]


# the request kinds stream nodes on a machine take now (app.py sets it to Streams.kinds_on): a machine
# whose node is on the stream sends no heartbeats, but is there to reseal (docs/dev/stream.md)
stream_kinds = lambda machine: set()  # noqa: E731


def online(conn, machine: str) -> bool:
    """There to do a job now: its node is on the stream taking reseals, or it sent a heartbeat lately."""
    if "secret_reseal" in stream_kinds(machine):
        return True
    return conn.execute(f"SELECT 1 FROM agents WHERE last_seen > ? AND {db.json_text('info', 'hostname')} = ?",
                        (db.now() - 120, machine)).fetchone() is not None


def reseal_source(conn, secret_id: int) -> str | None:
    """A machine that can seal a secret for another: it holds a seal, is approved, and is online."""
    approved = machine_keys(conn, holders(conn, secret_id))
    return next((m for m in approved if online(conn, m)), None)


def add_seals(conn, secret_id: int, seals: dict[str, str]) -> list[str]:
    """Seals a holder made for other machines: kept only for approved machines it may go to, which
    are those of the people who may use it, and any the board asked for (a reseal request, made
    only once someone allowed was shown to be working on that machine)."""
    s = get(conn, secret_id)
    if s is None or s["status"] != "ready":
        raise board.BoardError(f"secret {secret_id} isn't ready")
    asked = {m for r in conn.execute("SELECT params FROM requests WHERE kind = 'secret_reseal' AND status = 'running' "
                                     f"AND {db.json_number('params', 'secret_id')} = ?", (secret_id,))
             for m in (db.loads(r["params"], {}) or {}).get("machines") or []}
    allowed = (set(machines(conn, s)) | asked) & set(machine_keys(conn, list(seals)))
    for machine in allowed & set(seals):
        # never over a seal that's there: anyone with a machine's public key can seal to it, so a
        # reseal adds seals for machines without one and replaces none (security review, 4 October)
        conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                     (secret_id, names.known_machine(conn, machine), seals[machine]))
    return sorted(allowed & set(seals))


def ticket(conn, secret_id: int, member_id: int, machine: str) -> str:
    """A one-use pass for `pointman secrets run` on that machine, good for a few minutes: the session
    that asked for it is who gets logged, and access lists still apply."""
    t = tokens.token_urlsafe(18)
    while t.startswith("-"):         # a command line would read it as a flag (`pointman secrets run -cq…`, 6 Oct)
        t = tokens.token_urlsafe(18)
    now = db.now()
    conn.execute("""INSERT INTO vault_tickets (ticket_hash, secret_id, member_id, machine_id, created_at, expires_at)
                    VALUES (?, ?, ?, ?, ?, ?)""",
                 (_hash(t), secret_id, member_id, names.known_machine(conn, machine), now, now + TICKET_SECONDS))
    return t


def redeem(conn, ticket_: str, machine: str, command: str) -> sqlite3.Row:
    """Use a ticket (once, on its machine): the secret it opens, if it still may be."""
    row = conn.execute("""SELECT t.*, mc.name AS machine FROM vault_tickets t JOIN machines mc ON mc.id = t.machine_id
                          WHERE t.ticket_hash = ?""", (_hash(ticket_),)).fetchone()
    if row is None or row["used_at"] is not None or row["expires_at"] < db.now():
        raise board.BoardError("that ticket isn't valid (used, expired, or never issued): ask for another "
                               "with use_secret")
    if row["machine"] != machine:
        raise board.BoardError(f"that ticket is for {row['machine']}, not {machine}")
    s = get(conn, row["secret_id"])
    if s is None or expired(s) or not may_use(conn, s, row["member_id"]):
        raise board.BoardError("that secret can't be used any more (revoked or expired)")
    conn.execute("UPDATE vault_tickets SET used_at = ? WHERE ticket_hash = ?", (db.now(), _hash(ticket_)))
    log(conn, "run", secret=s, member_id=row["member_id"], machine=machine, detail=command[:200] or None)
    return s


def _hash(t: str) -> str:
    return hashlib.sha256(t.encode()).hexdigest()


def log(conn, action: str, *, secret=None, item: str | None = None, member_id: int | None = None,
        machine: str | None = None, detail: str | None = None, at: float | None = None,
        reported_at: float | None = None) -> None:
    """One line of an item's log, now; or at `at`, told at `reported_at` (a node's use of a seal it kept, MB-730)."""
    conn.execute(f"INSERT INTO vault_log (secret_id, item_id, action, member_id, machine_id, detail, at, reported_at) "
                 f"VALUES (?, {ITEM_ID}, ?, ?, ?, ?, ?, ?)",
                 (secret["id"] if secret is not None else None, item or (secret["item"] if secret is not None
                                                                          else None),
                  action, member_id, machine_number(conn, machine), detail, db.now() if at is None else at,
                  reported_at))


def on_request_done(conn, req, result: dict | None) -> None:
    """A machine finished a secrets request: log what it did (paths, never values)."""
    params = db.loads(req["params"], {}) or {}
    s = get(conn, params.get("secret_id") or 0)
    if s is None:
        return
    if req["kind"] == "secret_read":
        log(conn, "stored" if s["item"] else "shared", secret=s, member_id=req["member_id"], machine=req["machine"],
            detail=f"from {params.get('path')}")
    elif req["kind"] == "secret_save":
        log(conn, "saved", secret=s, member_id=req["member_id"], machine=req["machine"],
            detail=(result or {}).get("path") or params.get("path"))
    elif req["kind"] == "secret_reseal":
        log(conn, "resealed", secret=s, member_id=req["member_id"], machine=req["machine"],
            detail="for " + ", ".join(params.get("machines") or []))
        # sealed at last where MCP servers that name it are: their agents there get it (mcp_servers.py); and
        # someone's OAuth tokens, signed in on those machines now (oauth.py)
        from .mcp_servers import sealed
        from .oauth import resealed

        there = [m for m in params.get("machines") or [] if seal_for(conn, s["id"], m) is not None]
        sealed(conn, s["id"], there)
        resealed(conn, s, there)


# ---------------------------------------------------------------- what people and agents see


def item_out(conn, name: str, *, log_limit: int = 50) -> dict:
    """An item: its versions, who may use it, and its log (no values anywhere)."""
    out = items_out(conn, [name], log_limit=log_limit)
    if not out:
        raise board.BoardError(f"there's no {name} in the vault")
    return out[0]


def items_out(conn, names: list[str], *, log_limit: int = 50) -> list[dict]:
    """item_out for each of these items that exists, in their order, in seven statements however many
    there are. Read item by item, the vault's list ran about a dozen statements per item and took 1.3 s
    of core's time at the apps' launch (loupe, thread 2800 [5057])."""
    names = list(dict.fromkeys(names))
    if not names:
        return []
    marks = ",".join("?" * len(names))
    its = {r["name"]: r for r in conn.execute(f"SELECT * FROM vault_items WHERE name IN ({marks})", names)}
    versions: dict[str, list] = {n: [] for n in names}
    for v in conn.execute(f"{SECRET} WHERE i.name IN ({marks}) ORDER BY s.version DESC NULLS LAST", names):
        versions[v["item"]].append(v)
    logs: dict[str, list] = {n: [] for n in names}
    for e in conn.execute(f"""SELECT * FROM (
                                  SELECT l.*, i.name AS item, mc.name AS machine, s.version,
                                         ROW_NUMBER() OVER (PARTITION BY l.item_id ORDER BY l.id DESC) AS nth
                                  FROM vault_log l JOIN vault_items i ON i.id = l.item_id
                                  LEFT JOIN machines mc ON mc.id = l.machine_id
                                  LEFT JOIN secrets s ON s.id = l.secret_id WHERE i.name IN ({marks})) x
                              WHERE nth <= ? ORDER BY id DESC""", (*names, log_limit)):
        logs[e["item"]].append(e)
    granted: dict[str, list[int]] = {n: [] for n in names}
    for r in conn.execute(f"""SELECT i.name AS item, a.member_id FROM vault_access a JOIN vault_items i ON i.id = a.item_id
                              WHERE i.name IN ({marks}) ORDER BY a.granted_at""", names):
        granted[r["item"]].append(r["member_id"])
    current = {n: next((v for v in versions[n] if v["status"] == "ready"), None) for n in names}
    held: dict[int, list[str]] = {v["id"]: [] for v in current.values() if v}
    if held:
        for r in conn.execute(f"SELECT x.secret_id, mc.name AS machine FROM secret_seals x JOIN machines mc "
                              f"ON mc.id = x.machine_id WHERE x.secret_id IN ({','.join('?' * len(held))}) "
                              f"ORDER BY mc.name", list(held)):
            held[r["secret_id"]].append(r["machine"])
    who = {it["created_by"] for it in its.values()} | {m for ms in granted.values() for m in ms} | {
        v["shared_by"] for vs in versions.values() for v in vs} | {e["member_id"] for es in logs.values() for e in es}
    who.discard(None)
    # (with what a typed answer's Linked takes of them: answer.py)
    spaces = {it["workspace_id"] for it in its.values()}
    space = spaces.pop() if len(spaces) == 1 else None
    from . import agent_registry
    people = conn.execute(f"""SELECT m.id, m.handle, m.name, m.kind, m.avatar_sha,
                                     {agent_registry.member_harness_columns()},
                                     m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?) AS in_workspace
                              FROM members m {agent_registry.member_harness_joins()} WHERE m.id IN ({','.join('?' * len(who))})""", (space, *who)).fetchall() \
        if who else []
    answer.members(people, space)
    handles = {r["id"]: r["handle"] for r in people}
    handle = lambda mid: handles.get(mid) if mid else None  # noqa: E731
    out = []
    for name in names:
        it = its.get(name)
        if it is None:
            continue
        cur = current[name]
        info = db.loads(cur["info"], {}) if cur else {}
        # who may use it (access()): whoever stored it first, and everyone granted it; nobody once revoked
        may = [] if it["revoked_at"] is not None else list(dict.fromkeys([it["created_by"], *granted[name]]))
        out.append({
            "name": name, "note": it["note"], "kind": info.get("kind"), "keys": info.get("keys"),
            "created_by": handle(it["created_by"]), "created_at": it["created_at"],
            "revoked_at": it["revoked_at"], "revoked_by": it["revoked_by"],
            "version": cur["version"] if cur else None,
            "expires_at": cur["expires_at"] if cur else None, "expired": bool(cur and expired(cur)),
            "access": [handle(m) for m in may],
            "machines": held[cur["id"]] if cur else [],
            "versions": [{"version": v["version"], "stored_by": handle(v["shared_by"]), "machine": v["machine"],
                          "at": v["created_at"], "expires_at": v["expires_at"], "status": v["status"]}
                         for v in versions[name]],
            "log": [{"id": e["id"], "action": e["action"], "version": e["version"], "by": handle(e["member_id"]),
                     "machine": e["machine"], "detail": e["detail"], "at": e["at"]} for e in logs[name]],
        })
    return out


def usable(conn, names: list[str], member_id: int) -> set[str]:
    """Which of these items a member may use (may_use_item for each), in one statement."""
    if not names:
        return set()
    marks = ",".join("?" * len(names))
    return {r["name"] for r in conn.execute(
        f"""SELECT name FROM vault_items WHERE name IN ({marks}) AND revoked_at IS NULL
            AND (created_by = ? OR id IN (SELECT item_id FROM vault_access WHERE member_id = ?))""",
        (*names, member_id, member_id))}


def items(conn, member_id: int | None = None) -> list[dict]:
    """The vault's items (those a member may use, with member_id), newest activity first."""
    names = [r["name"] for r in conn.execute("SELECT name FROM vault_items WHERE revoked_at IS NULL")]
    if member_id is not None:
        mine = usable(conn, names, member_id)
        names = [n for n in names if n in mine]
    out = items_out(conn, names, log_limit=3)
    return sorted(out, key=lambda i: -(i["log"][0]["at"] if i["log"] else i["created_at"]))
