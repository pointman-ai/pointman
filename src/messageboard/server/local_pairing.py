"""Pairing a phone, a Mac's app or another machine with a board made by `pointman up`, with no cloud (MB-1012).

1. **Open:** `sudo pointman pair` on the board's machine opens a code, signed by that machine's own key (root's), and
   shows it as a QR with core's Wi-Fi address and its certificate's pin. Its kind is `device` (a phone, a Mac's app)
   or `node` (another machine, `pointman join`).
2. **Claim:** the new device or machine sends the code from the Wi-Fi with its name and keys, and gets back a claim,
   a secret and a 4-digit match number to show. One claim per code: a second one burns it.
3. **Allow:** the person at the machine types the number the new device shows; the machine's key signs it. A wrong
   number denies the claim and burns the code. A device's key is then trusted (it can approve for its person); a
   machine gets its node's token, and its own signing and vault keys are in.
   **Joining again** (MB-1131): a machine's claim with `replace` names one of this person's machines, and the Allow
   replaces its node (its old token and keys go). It's the same proof as a first join, the number typed at the
   machine: a name alone takes nothing over. A free name joins as a first join; a name held by anything else is
   refused at the claim.
4. **Poll:** the claimant asks with its secret until it's allowed. The secret is its token from then on: core keeps
   only the secret's hash, which becomes the token's, so no token is ever held in the clear or sent back.

Nothing here works without MB_LOCAL_BOARD, and the machine's side only from the machine (v1/pairs.py).
"""

from __future__ import annotations

import hashlib
import json
import secrets

from . import audit, db, devices, machines, vault
from .admin import hash_token

CODE_MINUTES = 10
MAX_OPEN = 5                            # codes waiting at once, per person
KINDS = ("device", "node")
OPEN, PENDING, ALLOWED, DENIED, EXPIRED = "open", "pending", "allowed", "denied", "expired"


class Refused(Exception):
    def __init__(self, message: str, status: int = 400, code: str = "invalid_request", wrong_number: bool = False):
        super().__init__(message)
        self.message, self.status, self.code = message, status, code
        self.wrong_number = wrong_number        # denied and burnt: kept, unlike every other refusal


def _hash(code: str) -> str:
    return hashlib.sha256(code.encode()).hexdigest()


def state(row) -> str:
    """Its state now: an open or pending one past its time is expired."""
    s = row["state"]
    return EXPIRED if s in (OPEN, PENDING) and row["expires_at"] < db.now() else s


def get(conn, n: int, lock: bool = False) -> dict | None:
    row = conn.execute("SELECT * FROM local_pairings WHERE id = ?" + (" FOR UPDATE" if lock else ""), (n,)).fetchone()
    return dict(row) if row is not None else None


def open_code(conn, member_id: int, workspace_id: int, machine: str, opened_by: int, kind: str) -> tuple[str, dict]:
    """A new code for this machine's owner: (the code, its row)."""
    if kind not in KINDS:
        raise Refused("kind: device (a phone, a Mac's app) or node (another machine)")
    t = db.now()
    conn.execute("DELETE FROM local_pairings WHERE expires_at < ?", (t - 86400,))
    waiting = conn.execute("SELECT COUNT(*) FROM local_pairings WHERE member_id = ? AND state IN (?, ?) "
                           "AND expires_at > ?", (member_id, OPEN, PENDING, t)).fetchone()[0]
    if waiting >= MAX_OPEN:
        raise Refused(f"{waiting} pairings are waiting: finish one, or wait {CODE_MINUTES} minutes", 429, "rate_limited")
    code = secrets.token_urlsafe(18)
    row = conn.execute("""INSERT INTO local_pairings (code_hash, kind, member_id, workspace_id, machine, opened_by,
                                                      created_at, expires_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *""",
                       (_hash(code), kind, member_id, workspace_id, machine, opened_by, t, t + CODE_MINUTES * 60)
                       ).fetchone()
    return code, dict(row)


def claim(conn, code: str, name: str, address: str, *, device_key: str | None = None, device_kind: str | None = None,
          machine_key: str | None = None, vault_key: str | None = None, replace: bool = False,
          online: set[str] = frozenset()) -> tuple[dict, str]:
    """A claim on a code, from the device or machine that scanned it: (its row, its secret). A code that isn't open
    is refused; one claimed already is burnt, so a copy of the QR used first shows at the machine as two claims. A
    machine's name is checked now, before anyone types a number: free, or with `replace` this person's machine."""
    row = conn.execute("SELECT * FROM local_pairings WHERE code_hash = ? FOR UPDATE", (_hash(code or ""),)).fetchone()
    if row is None or state(row) not in (OPEN, PENDING):
        raise Refused("that pairing code isn't valid (used, expired, or mistyped): make a new one on the machine")
    if row["state"] == PENDING:
        deny(conn, dict(row), "claimed twice: someone else has this code")
        raise Refused("that pairing code was claimed already, so it's burnt: make a new one on the machine", 409,
                      "conflict")
    name = (name or "").strip()[:64]
    if not name.isprintable():          # it's shown at the machine, in root's terminal: no escape codes, no new lines
        raise Refused("a name is letters, digits, spaces and marks: no control characters")
    if row["kind"] == "device":
        if not device_key or device_kind not in devices.KINDS or machine_key or vault_key:
            raise Refused("a device's claim: device_key and device_kind (mobile or desktop)")
        devices.public_key(device_key)
        name = name or "a new device"
    else:
        if device_key or not machines.NAME.fullmatch(name) or name.lower() == machines.ALL:
            raise Refused("a machine's claim: name (letters, digits, - and _, up to 32), machine_key, vault_key")
        if machine_key:
            devices.public_key(machine_key)
        if vault_key:
            vault.fingerprint(vault_key)
    replaces = None
    if row["kind"] == "node":
        # with `replace`, this person's machine of that name is replaced; a free name (a machine set up again from
        # scratch, with nothing to replace) joins as a first join; any other name is refused
        old = machines.mine(conn, row["member_id"], name)
        if replace and old is not None:
            replaces = old["token_id"]
        else:
            try:
                machines.free(conn, row["member_id"], name, online)
            except machines.Refused as e:
                hint = " (yours: `pointman join --force` replaces it)" if old is not None else ""
                raise Refused(f"{e.message}{hint}", 409, e.code) from None
    elif replace:
        raise Refused("replace is a machine's, not a device's")
    secret = f"mb_{secrets.token_urlsafe(24)}"
    out = conn.execute("""UPDATE local_pairings SET state = ?, secret_hash = ?, claimed_at = ?, name = ?, address = ?,
                          device_key = ?, device_kind = ?, machine_key = ?, vault_key = ?, match = ?, replaces = ?
                          WHERE id = ? RETURNING *""",
                       (PENDING, hash_token(secret), db.now(), name, address[:64], device_key, device_kind,
                        machine_key, vault_key, f"{secrets.randbelow(10000):04d}", replaces, row["id"])).fetchone()
    return dict(out), secret


def claimed(conn, n: int, secret: str) -> dict | None:
    """A claim, for the one that holds its secret: else None."""
    row = get(conn, n)
    if row is None or not row["secret_hash"] or not secrets.compare_digest(row["secret_hash"], hash_token(secret or "")):
        return None
    return row


def deny(conn, row: dict, why: str, by: str | None = None) -> dict:
    out = conn.execute("UPDATE local_pairings SET state = ?, why = ?, decided_at = ?, decided_by = ? WHERE id = ? "
                       "RETURNING *", (DENIED, why, db.now(), by, row["id"])).fetchone()
    audit.record(conn, row["member_id"], "pairing.denied", f"pair_{row['id']}",
                 {"kind": row["kind"], "name": row["name"], "why": why}, workspace_id=row["workspace_id"])
    return dict(out)


def _join(conn, device: dict, signed: str, signer: str) -> None:
    """A device or machine key let in by the Allow, which the machine's key signed."""
    conn.execute("UPDATE devices SET join_signed = ?, approved_by = ?, joined_at = ?, left_at = NULL WHERE id = ?",
                 (signed, signer, db.now(), device["id"]))


def secrets_stop(conn, row: dict) -> bool:
    """Whether a machine joining again comes with another vault key than its old node's, so the secrets shared with it
    stop opening there until they're shared again. Never re-shared by itself: that would hand them to a new key on
    the strength of a name."""
    if row["replaces"] is None:
        return False
    old = conn.execute("""SELECT k.public_key FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id
                          WHERE mc.name = ?""", (row["name"],)).fetchone()
    return old is not None and old["public_key"] != row["vault_key"]


def _old_keys(conn, old: dict) -> dict:
    """The fingerprints of what a replaced machine's node had: its own signing key and its vault key."""
    key = conn.execute("SELECT fingerprint FROM devices WHERE token_id = ? AND kind = ? ORDER BY id DESC LIMIT 1",
                       (old["token_id"], devices.MACHINE)).fetchone()
    sealed = conn.execute("SELECT public_key FROM machine_keys WHERE machine_id = ?", (old["machine_id"],)).fetchone()
    return {"machine_key": key["fingerprint"] if key else None,
            "vault_key": vault.fingerprint(sealed["public_key"]) if sealed else None}


def allow(conn, row: dict, match: str, signed, signer: str, online: set[str]) -> dict:
    """The Allow typed at the machine (signed by its key, `signer`): with the number the claimant shows, it's in;
    any other number denies it and burns the code."""
    if state(row) != PENDING:
        raise Refused(f"this pairing is {state(row)}, not waiting for an Allow", 409, "conflict")
    if not secrets.compare_digest(row["match"], match or ""):
        deny(conn, row, "the number typed wasn't the one the device showed", signer)
        raise Refused("that isn't the number the device shows: it's denied, and the code is burnt", 403, "forbidden",
                      wrong_number=True)
    kept = json.dumps(signed.model_dump(), separators=(",", ":"))
    member = row["member_id"]
    if row["kind"] == "device":
        token_id = conn.execute("""INSERT INTO tokens (name, role, token_hash, member_id, created_at, paired_at)
                                   VALUES (?, 'member', ?, ?, ?, ?) RETURNING id""",
                                (row["name"], row["secret_hash"], member, db.now(), db.now())).fetchone()[0]
        try:
            device, _ = devices.add(conn, member, token_id, row["name"], row["device_key"], row["device_kind"])
        except devices.Refused as e:
            raise Refused(e.message, e.status) from None
        _join(conn, device, kept, signer)
        what = {"device": device["fingerprint"]}
    else:
        replaced = None
        if row["replaces"] is not None:
            old = machines.mine(conn, member, row["name"])
            if old is None or old["token_id"] != row["replaces"]:
                raise Refused(f"{row['name']} changed since it was claimed: make a new code", 409, "conflict")
            replaced = _old_keys(conn, old)
            machines.remove(conn, member, row["name"])
            online = online - {row["name"]}       # its old node, on the stream until it reconnects
        try:
            _, m = machines.add(conn, member, row["workspace_id"], row["opened_by"], row["name"], online,
                                f"The node on {row['name']}, let in at {row['machine']}", token_hash=row["secret_hash"])
        except machines.Refused as e:
            raise Refused(e.message, 409, e.code) from None
        token_id = m["token_id"]
        what = {"machine": m["machine"]}
        if row["machine_key"]:
            key, _ = devices.add_machine(conn, member, token_id, m["machine"], row["machine_key"])
            _join(conn, key, kept, signer)
            what["machine_key"] = key["fingerprint"]
        if row["vault_key"]:
            vault.set_machine_key(conn, m["machine"], row["vault_key"], m["machine"])
            vault.approve(conn, m["machine"], f"the Allow at {row['machine']}")
            what["vault_key"] = vault.fingerprint(row["vault_key"])
        if replaced is not None:
            audit.record(conn, member, "node.replaced", m["machine"],
                         {"allowed_at": row["machine"], "machine_key": signer, "address": row["address"],
                          "old": replaced, "new": {k: what.get(k) for k in ("machine_key", "vault_key")}},
                         workspace_id=row["workspace_id"])
    out = conn.execute("UPDATE local_pairings SET state = ?, decided_at = ?, decided_by = ?, token_id = ? WHERE id = ? "
                       "RETURNING *", (ALLOWED, db.now(), signer, token_id, row["id"])).fetchone()
    audit.record(conn, member, "app.paired" if row["kind"] == "device" else "node.token.create", f"pair_{row['id']}",
                 {"name": row["name"], "kind": row["kind"], "address": row["address"], "allowed_at": row["machine"],
                  "machine_key": signer, **what}, workspace_id=row["workspace_id"])
    return dict(out)
