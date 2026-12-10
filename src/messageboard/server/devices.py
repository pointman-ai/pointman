"""Device keys (docs/dev/terminals-signing.md, MB-269; core's part MB-272): each app makes a P-256 key in
its Secure Enclave and registers the public half here. Core lists keys and can't sign with them.

Terminal opens and answers carry the device's signature over what they ask (`signed`). Core checks it
before relaying, so a mistake shows at once in the app, and passes it to the node unchanged: the node's
check is the one that counts.

A device a signed-in person registers is in at once, in every workspace they're in (VEL-100; James, thread
1018 [52385], [52585]: signing in is the one check). A node asks core for a device it hasn't pinned
(`GET /v1/node/devices/{fingerprint}`, `vouch`: the workspace owners' devices only, as chains are), checks that
the key core gives is the fingerprint's and that the signature verifies under it, so core's word is enough. Each
machine still pins its roots itself (`pointman init`), its heartbeat names them (`devices`, fingerprints only),
and they work there with core away. A `device.leave` takes one device out (`left_at`) until a device that's in
lets it in again, or it's signed in again; DeleteDevice forgets it, and it's out in the same way when its app
registers it again on that sign-in (`forget`).

Joins (`device.join`, N2) are kept as they were: signed by a device that's in, for one that's out (a removed
one, back) or for a key an app replaces on the same sign-in. Nodes from before VEL-100 still ask for a
device's chain of them (`chain`, GET /v1/node/devices/{fingerprint}/chain), until every node is upgraded.

A machine's own key (made by `sudo pointman machine key`, kept where only root reads it) is one of its owner's
devices, kind `machine`, registered by its node; `sudo pointman devices add` signs joins with it.
"""

from __future__ import annotations

import base64
import binascii
import hashlib
import json
import re
import time

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

from . import db, names, node_binding, panes

PREFIX = b"pointman-sig-v1\n"       # what every signature covers, before the payload
CLOCK_SECONDS = 60                  # a signature's `ts` within this of core's clock
MAX_DEVICES = 20                    # per person
NONCE = re.compile(r"[0-9a-f]{32}")
MAX_PINNED = 100                    # fingerprints kept from a heartbeat
JOIN = "device.join"                # a device that's in lets another of its person's in
LEAVE = "device.leave"              # and takes one out, with whatever it let in
MAX_CHAIN = 8                       # links in a chain, at most
NONCE_SECONDS = 600                 # a join's or leave's nonce kept (its ts is good for CLOCK_SECONDS)


class Refused(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.message, self.status = message, status


def public_key(key: str) -> ec.EllipticCurvePublicKey:
    """A device's key as the apps send it: base64 of the P-256 point in X9.63 form (65 bytes, 04‖X‖Y)."""
    try:
        raw = base64.b64decode(key, validate=True)
        if len(raw) != 65 or raw[0] != 4:
            raise ValueError
        return ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), raw)
    except (binascii.Error, ValueError):
        raise Refused("key: a P-256 public key, base64 of its 65-byte X9.63 form") from None


def fingerprint(key: str) -> str:
    """The first 16 hex of SHA-256 over the 65 raw bytes, grouped as machine keys are shown."""
    h = hashlib.sha256(base64.b64decode(key)).hexdigest()[:16].upper()
    return "-".join(h[i:i + 4] for i in range(0, 16, 4))


KINDS = ("mobile", "desktop")
MACHINE = "machine"                 # a machine's own key, registered by its node (add_machine)


def add(conn, member_id: int, token_id: int | None, name: str, key: str, kind: str | None = None) -> tuple[dict, bool]:
    """A person's device, in at once: (it, whether it's new). The same key again is the same device, now on
    the token that sent it (an app signed in again), since that's how core knows which device a call is from
    (its panes, panes.py); one that was taken out (`leave`) or forgotten (`forget`) is in again only from a new
    sign-in, not the one it had. Its `kind`, `mobile` (iOS, iPadOS) or `desktop` (the Mac), is the built-in group
    its settings read (person_config); a device registering again without one keeps the kind it has."""
    public_key(key)
    fp = fingerprint(key)
    if kind is not None and kind not in KINDS:
        raise Refused("kind: mobile or desktop")
    row = conn.execute("SELECT * FROM devices WHERE member_id = ? AND fingerprint = ?", (member_id, fp)).fetchone()
    if row is not None:
        if row["kind"] == MACHINE:
            raise Refused(f"key: {row['name']}'s own key, a machine's, not an app's", 409)
        if row["token_id"] != token_id or (kind is not None and row["kind"] != kind):
            row = conn.execute("""UPDATE devices SET token_id = ?, kind = COALESCE(?, kind),
                                  left_at = CASE WHEN token_id IS DISTINCT FROM ? THEN NULL ELSE left_at END
                                  WHERE id = ? RETURNING *""",
                               (token_id, kind, token_id, row["id"])).fetchone()
        return dict(row), False
    if kind is None:
        raise Refused("kind: a new device says whether it's mobile (iOS, iPadOS) or desktop (the Mac)")
    if conn.execute("SELECT COUNT(*) FROM devices WHERE member_id = ?", (member_id,)).fetchone()[0] >= MAX_DEVICES:
        raise Refused(f"at most {MAX_DEVICES} devices: remove one first", 409)
    row = conn.execute("""INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at, kind,
                                               left_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *""",
                       (member_id, token_id, name, key, fp, db.now(), kind, forgotten(conn, member_id, fp, token_id))
                       ).fetchone()
    return dict(row), True


def add_machine(conn, member_id: int, token_id: int, machine: str, key: str) -> tuple[dict, bool]:
    """A machine's own key, registered by its node: one of its owner's devices, kind machine, named after the
    machine and on the node's token, so core knows which node's key it is ((it, whether it's new). It's in at once
    only while its owner has no device that's in (a new board: nobody to ask), and not when it was forgotten on this
    token (`forget`); else it waits for one of theirs to let it in, since agents run as the person and can read the
    node's token (MB-1109). The same key again is the same device, named as the machine is now. An app's key isn't
    a machine's, and another machine's key stays that machine's: a node can read every key core lists."""
    public_key(key)
    fp = fingerprint(key)
    row = conn.execute("SELECT * FROM devices WHERE member_id = ? AND fingerprint = ?", (member_id, fp)).fetchone()
    if row is not None:
        if row["kind"] != MACHINE:
            raise Refused(f"key: {row['name']}'s, an app's, not a machine's", 409)
        if row["token_id"] != token_id and node_binding.machine_of(conn, row["token_id"]) not in (None, machine):
            raise Refused(f"key: {row['name']}'s own key, registered by its node", 409)
        if row["token_id"] != token_id or row["name"] != machine:
            row = conn.execute("UPDATE devices SET token_id = ?, name = ? WHERE id = ? RETURNING *",
                               (token_id, machine, row["id"])).fetchone()
        return dict(row), False
    if conn.execute("SELECT COUNT(*) FROM devices WHERE member_id = ?", (member_id,)).fetchone()[0] >= MAX_DEVICES:
        raise Refused(f"at most {MAX_DEVICES} devices: remove one first", 409)
    row = conn.execute("""INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at, kind,
                                               left_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *""",
                       (member_id, token_id, machine, key, fp, db.now(), MACHINE,
                        forgotten(conn, member_id, fp, token_id) or (db.now() if any_in(conn, member_id) else None))
                       ).fetchone()
    return dict(row), True


def any_in(conn, member_id: int) -> bool:
    """This person has a device that's in: any of theirs not taken out, or one pinned on a machine."""
    roots_ = roots_of(conn, member_id)
    return any(r["left_at"] is None or r["fingerprint"] in roots_
               for r in conn.execute("SELECT fingerprint, left_at FROM devices WHERE member_id = ?", (member_id,)))


def machine_key(conn, token_id: int, fp) -> dict | None:
    """This node's own machine key with that fingerprint (a node may have registered more than one, its
    machine's key made again), or None."""
    row = conn.execute("SELECT * FROM devices WHERE token_id = ? AND kind = ? AND fingerprint = ?",
                       (token_id, MACHINE, normalized(fp))).fetchone()
    return dict(row) if row is not None else None


def forget(conn, member_id: int, device_id: int) -> dict | None:
    """DeleteDevice: one of this person's devices forgotten here (its row, or None when it isn't one of theirs). It's
    out at once on every machine that didn't pin it, and nothing else leaves with it. Its sign-in is remembered: an
    app registers its key at every launch, so one forgotten comes back on that sign-in out (waiting), as one that
    left does, until it's let in or signed in again (shipwright, thread 1018 [52845]). A sign-in that's gone
    (signed out) takes its memory with it."""
    row = conn.execute("DELETE FROM devices WHERE id = ? AND member_id = ? RETURNING *", (device_id, member_id)
                       ).fetchone()
    if row is None:
        return None
    conn.execute("""INSERT INTO device_removals (member_id, fingerprint, token_id, removed_at)
                    SELECT ?, ?, id, ? FROM tokens WHERE id = ?
                    ON CONFLICT (member_id, fingerprint) DO UPDATE SET token_id = excluded.token_id,
                                                                       removed_at = excluded.removed_at""",
                 (member_id, row["fingerprint"], db.now(), row["token_id"]))
    return dict(row)


def forgotten(conn, member_id: int, fp: str, token_id: int | None) -> float | None:
    """A key registered again, as new: now (its `left_at`) when it was forgotten on this same sign-in (`forget`),
    else None (in). Taken once: from here its row says it."""
    row = conn.execute("DELETE FROM device_removals WHERE member_id = ? AND fingerprint = ? RETURNING token_id",
                       (member_id, fp)).fetchone()
    return db.now() if row is not None and token_id is not None and row["token_id"] == token_id else None


def of(conn, member_ids: list[int]) -> list[dict]:
    if not member_ids:
        return []
    return [dict(r) for r in conn.execute(
        f"""SELECT d.*, m.handle FROM devices d JOIN members m ON m.id = d.member_id
            WHERE d.member_id IN ({','.join('?' * len(member_ids))}) ORDER BY d.id""", member_ids)]


def check(conn, member_id: int, signed, expected: dict) -> str:
    """A signed request from one of this person's devices, saying exactly what it asks: its device's
    fingerprint. Refused (400) with why otherwise."""
    row = conn.execute("SELECT public_key FROM devices WHERE member_id = ? AND fingerprint = ?",
                       (member_id, signed.device.upper())).fetchone()
    if row is None:
        raise Refused("signed.device: not one of your devices (POST /v1/me/devices registers it)")
    try:
        sig = base64.b64decode(signed.signature, validate=True)
    except (binascii.Error, ValueError):
        sig = b""
    if len(sig) != 64:
        raise Refused("signed.signature: base64 of the raw r‖s, 64 bytes")
    try:
        public_key(row["public_key"]).verify(
            encode_dss_signature(int.from_bytes(sig[:32], "big"), int.from_bytes(sig[32:], "big")),
            PREFIX + signed.payload.encode(), ec.ECDSA(hashes.SHA256()))
    except InvalidSignature:
        raise Refused("signed.signature: doesn't verify against that device's key") from None
    try:
        data = json.loads(signed.payload)
    except ValueError:
        data = None
    if not isinstance(data, dict):
        raise Refused("signed.payload: a JSON object")
    for k, v in expected.items():
        # present, of the same type and equal: a null field is written out, and True isn't thread 1
        if k not in data or type(data[k]) is not type(v) or data[k] != v:
            raise Refused(f"signed.payload: {k} isn't what's asked ({json.dumps(v)})")
    ts = data.get("ts")
    if type(ts) is not int or abs(time.time() - ts) > CLOCK_SECONDS:
        raise Refused(f"signed.payload: ts, in unix seconds, within {CLOCK_SECONDS} s of now")
    if not isinstance(data.get("nonce"), str) or not NONCE.fullmatch(data["nonce"]):
        raise Refused("signed.payload: nonce, 32 hex characters")
    return signed.device.upper()


def sealed_key_sha256(sealed_key: str) -> str:
    """What a signed open names its sealed key by: SHA-256 of its 92 bytes, lowercase hex."""
    return hashlib.sha256(base64.b64decode(sealed_key)).hexdigest()


# ---------------------------------------------------------------- roots, joins and leaves (N2)


def normalized(fp) -> str | None:
    """A fingerprint as a node may write it (any case, with or without dashes or spaces), as core shows
    them; None for anything else."""
    h = fp.replace("-", "").replace(" ", "").upper() if isinstance(fp, str) else ""
    return "-".join(h[i:i + 4] for i in range(0, 16, 4)) if re.fullmatch(r"[0-9A-F]{16}", h) else None


def pinned_report(conn, machine: str, value) -> None:
    """A machine's node said which devices it has pinned, its roots: kept as its last list, written only when it
    changed (every write wakes every long poll). A heartbeat that doesn't say (the other node on the same
    token) leaves the list as it was, and so does one that isn't a list; an entry that isn't a fingerprint
    is left out."""
    if not isinstance(value, list):
        return
    pinned = json.dumps(list(dict.fromkeys(n for n in map(normalized, value) if n))[:MAX_PINNED])
    n = names.machine_number(conn, machine, make=True)
    row = conn.execute("SELECT devices FROM machine_devices WHERE machine_id = ?", (n,)).fetchone()
    if row is not None and row["devices"] == pinned:
        return
    conn.execute("""INSERT INTO machine_devices (machine_id, devices, updated_at) VALUES (?, ?, ?)
                    ON CONFLICT (machine_id) DO UPDATE SET devices = excluded.devices, updated_at = excluded.updated_at""",
                 (n, pinned, db.now()))


def pinned_on(conn, machines: list[str]) -> dict[str, list[str]]:
    """The devices each of these machines' nodes last said it has pinned (none for one that never said)."""
    if not machines:
        return {}
    return {r["machine"]: json.loads(r["devices"]) for r in conn.execute(
        f"""SELECT mc.name AS machine, d.devices FROM machine_devices d JOIN machines mc ON mc.id = d.machine_id
            WHERE mc.name IN ({','.join('?' * len(machines))})""", machines)}


def roots(conn, workspace_ids) -> dict[str, list[str]]:
    """The roots on these workspaces' machines: each one's fingerprint, and the machines that pinned it. Not a
    machine's key that's waiting: a node's token alone says what it pinned, so a pin mustn't let in a key that
    token registered (MB-1109)."""
    waiting = {r[0] for r in conn.execute("SELECT fingerprint FROM devices WHERE kind = ? AND left_at IS NOT NULL",
                                          (MACHINE,))}
    out: dict[str, list[str]] = {}
    for r in conn.execute("""SELECT mc.name AS machine, d.devices FROM machine_devices d
                             JOIN machines mc ON mc.id = d.machine_id ORDER BY mc.name"""):
        if node_binding.workspace_of_machine(conn, r["machine"]) in workspace_ids:
            for fp in json.loads(r["devices"]):
                if fp not in waiting:
                    out.setdefault(fp, []).append(r["machine"])
    return out


def roots_of(conn, member_id: int) -> dict[str, list[str]]:
    """roots(), on the machines of this person's workspaces."""
    return roots(conn, {r[0] for r in conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ?",
                                                   (member_id,))})


def state(d: dict, roots_: dict[str, list[str]]) -> str:
    """root (pinned on a machine), joined (in: every device its person registered) or waiting (taken out, `leave`,
    until it's let in or signed in again)."""
    return "root" if d["fingerprint"] in roots_ else "waiting" if d["left_at"] is not None else "joined"


def join_ws(join_signed: str | None) -> str | None:
    """The workspace a kept join is for, as its payload names it."""
    try:
        ws = json.loads(json.loads(join_signed)["payload"]).get("ws") if join_signed else None
    except (ValueError, KeyError, TypeError, AttributeError):
        return None
    return ws if isinstance(ws, str) else None


def payload_ws(signed) -> str:
    """The workspace a join or leave names, before it's checked: the caller must be one of its owners."""
    try:
        ws = json.loads(signed.payload).get("ws")
    except (ValueError, AttributeError):
        ws = None
    if not isinstance(ws, str):
        raise Refused("signed.payload: ws, the workspace it's for")
    return ws


def is_in(conn, member_id: int, fp: str, roots_: dict[str, list[str]], ws: str) -> bool:
    """This person's device is in, in this workspace: a root on one of its machines, or any of theirs not taken
    out, while they're in the workspace (`ws`, as a payload names it)."""
    if fp in roots_:
        return True
    n = ws.removeprefix("ws_") if isinstance(ws, str) else ""
    if not (n.isascii() and n.isdigit() and len(n) <= 18):
        return False
    return conn.execute("""SELECT 1 FROM devices d JOIN workspace_members wm ON wm.member_id = d.member_id
                           WHERE d.member_id = ? AND d.fingerprint = ? AND d.left_at IS NULL AND wm.workspace_id = ?""",
                        (member_id, fp, int(n))).fetchone() is not None


def once(conn, nonce: str) -> None:
    """A join's or leave's nonce, taken once: the same signature again is refused."""
    conn.execute("DELETE FROM device_nonces WHERE at < ?", (db.now() - NONCE_SECONDS,))
    if conn.execute("INSERT INTO device_nonces (nonce, at) VALUES (?, ?) ON CONFLICT DO NOTHING RETURNING nonce",
                    (nonce, db.now())).fetchone() is None:
        raise Refused("signed.payload: nonce: that one's been used (sign it again)")


def signed_in(conn, member_id: int, signed, expected: dict, roots_: dict[str, list[str]], ws: str) -> tuple[str, dict]:
    """A join or leave checked as check() checks a request, signed by one of this person's devices that's
    in: (its signer's fingerprint, its payload)."""
    signer = check(conn, member_id, signed, {**expected, "ws": ws})
    if not is_in(conn, member_id, signer, roots_, ws):
        raise Refused(f"signed.device: {signer} isn't in: let it in from one of your devices that is, or pin it on a "
                      "machine (`pointman init`)", 403)
    return signer, json.loads(signed.payload)


def join(conn, member_id: int, target: dict, signed, ws: str, ws_id: int) -> tuple[str, dict | None]:
    """Let one of this person's devices with no join yet in (one taken out, back; one that's in already, to replace
    the key it was signed by; or a root on some machines that was never let in: shipwright, thread 8284 [8315]),
    with `device.join` signed by another of theirs that's in (its `device` and `key` the target's): kept, and the
    target is in. (Its signer's fingerprint; the signer, when it's the same sign-in's old key, which the target
    replaces.)"""
    if target["join_signed"]:
        raise Refused(f"{target['name']} has joined already", 409)
    roots_ = roots(conn, {ws_id})
    signer, data = signed_in(conn, member_id, signed, {"op": JOIN, "device": target["fingerprint"],
                                                        "key": target["public_key"]}, roots_, ws)
    if signer == target["fingerprint"]:
        raise Refused("signed.device: another of your devices lets it in, not itself", 403)
    if not isinstance(data.get("name"), str):
        raise Refused("signed.payload: name, the device's name as you saw it")
    once(conn, data["nonce"])
    if conn.execute("""UPDATE devices SET join_signed = ?, approved_by = ?, joined_at = ?, left_at = NULL
                       WHERE id = ? AND join_signed IS NULL RETURNING id""",
                    (json.dumps(signed.model_dump(), separators=(",", ":")), signer, db.now(), target["id"])
                    ).fetchone() is None:
        raise Refused(f"{target['name']} has joined already", 409)          # (another join, just now)
    old = dict(conn.execute("SELECT * FROM devices WHERE member_id = ? AND fingerprint = ?", (member_id, signer)
                            ).fetchone())
    # a key replacement only when the join says so (`replaces`: the signer's own fingerprint) and both are on the
    # same sign-in: James's Mac and iPhone share one, and the Mac letting the iPhone in isn't one (ttyapp, 8284 [8683])
    if target["token_id"] is None or old["token_id"] != target["token_id"] or data.get("replaces") != signer:
        return signer, None
    replace(conn, member_id, old, target)
    return signer, old


def replace(conn, member_id: int, old: dict, new: dict) -> None:
    """A device's new key, let in by its old one on the same sign-in (an app replacing a key that asked for
    Face ID; shipwright, thread 8284 [8342]): the new record takes the old one's place, with its layouts,
    `share_panes` and kind, and its name in pane addresses and settings (pane_agents.devices_of leaves the old
    one out). The old one stays, unused."""
    if new["share_panes"] != old["share_panes"]:
        panes.share(conn, member_id, new["id"], old["share_panes"])
    if not old["share_panes"]:
        panes.carry_over(conn, member_id, old["id"], new["id"])
    conn.execute("UPDATE devices SET kind = ? WHERE id = ?", (old["kind"], new["id"]))
    conn.execute("UPDATE devices SET replaced_by = ? WHERE id = ?", (new["id"], old["id"]))


def leave(conn, member_id: int, target: dict, signed, ws: str, ws_id: int) -> tuple[str, list[dict]]:
    """Take one of this person's devices out, with `device.leave` signed by any of theirs that's in (it too): it's
    out on every machine that didn't pin it, and its join goes (old nodes' chains through it end). Nothing else
    leaves with it: a device is in by its own sign-in, not by who let it in. A root stays one where it's pinned.
    (Its signer's fingerprint, the devices that left: it.)"""
    roots_ = roots(conn, {ws_id})
    if target["left_at"] is not None:
        raise Refused(f"{target['name']} is pinned on {', '.join(roots_[target['fingerprint']])}, and only "
                      f"`pointman devices remove {target['fingerprint']}` there unpins it"
                      if target["fingerprint"] in roots_ else f"{target['name']} isn't in", 409)
    signer, data = signed_in(conn, member_id, signed, {"op": LEAVE, "device": target["fingerprint"]}, roots_, ws)
    once(conn, data["nonce"])
    conn.execute("""UPDATE devices SET join_signed = NULL, approved_by = NULL, joined_at = NULL, left_at = ?
                    WHERE id = ?""", (db.now(), target["id"]))
    return signer, [target]


def vouch(conn, member_ids: list[int], fp) -> dict | None:
    """The device with this fingerprint of one of these people (the workspace's owners, as `chain` takes them: a
    guest's or another member's device is trusted by no node; shipwright, thread 1018 [52845]), as a node trusts it
    (VEL-100): any of theirs that isn't taken out, or None. Its key is the node's to check against the
    fingerprint."""
    fp = normalized(fp)
    if not fp or not member_ids:
        return None
    row = conn.execute(f"""SELECT * FROM devices WHERE fingerprint = ? AND left_at IS NULL
                           AND member_id IN ({','.join('?' * len(member_ids))}) ORDER BY id LIMIT 1""",
                       (fp, *member_ids)).fetchone()
    return dict(row) if row else None


def chain(conn, member_ids: list[int], ws: str, fp: str, roots_here: set[str]) -> list[dict] | None:
    """A device's chain of joins for a machine whose roots are `roots_here`: its join, then its approver's,
    and so on, to one signed by a root there; None when it has none or no chain ends there (at most
    MAX_CHAIN links, no device twice). These people's devices only, joins for this workspace only. For nodes
    from before VEL-100 only (they ask for chains; newer ones ask `vouch`): remove once every node is
    upgraded."""
    if not member_ids:
        return None
    row = conn.execute(f"""SELECT * FROM devices WHERE fingerprint = ? AND member_id IN ({','.join('?' * len(member_ids))})
                           ORDER BY join_signed IS NULL, id LIMIT 1""", (fp, *member_ids)).fetchone()
    links, seen = [], set()
    while row is not None and row["fingerprint"] not in seen and len(links) < MAX_CHAIN:
        if join_ws(row["join_signed"]) != ws:
            return None
        seen.add(row["fingerprint"])
        links.append({"device": row["fingerprint"], "key": row["public_key"], "name": row["name"],
                      "join": json.loads(row["join_signed"])})
        if row["approved_by"] in roots_here:
            return links
        row = conn.execute("SELECT * FROM devices WHERE member_id = ? AND fingerprint = ?",
                           (row["member_id"], row["approved_by"])).fetchone()
    return None
