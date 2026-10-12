"""Device keys (docs/dev/terminals-signing.md, MB-269; core's part MB-272): each app makes a P-256 key in
its Secure Enclave that signs only after Face ID or Touch ID, and registers the public half here. A node
pins the devices allowed to drive it, by fingerprint, on the machine itself (`pointman-node allow
--device`); core lists keys for that and can't pin one, nor sign.

Terminal opens and answers carry the device's signature over what they ask (`signed`). Core checks it
before relaying, so a mistake shows at once in the app, and passes it to the node unchanged: the node's
check is the one that counts.

A device a machine trusts approves the next one there (terminals-signing.md, D2): its app signs
`device.allow` or `device.remove` with the other device's fingerprint, and core sends the machine's node
that job with `signed` unchanged. Each node's heartbeat says which devices it has pinned (`devices`,
fingerprints only), so the apps know where to offer **Trust on …**.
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

from . import db

PREFIX = b"pointman-sig-v1\n"       # what every signature covers, before the payload
CLOCK_SECONDS = 60                  # a signature's `ts` within this of core's clock
MAX_DEVICES = 20                    # per person
NONCE = re.compile(r"[0-9a-f]{32}")
FINGERPRINT = re.compile(r"[0-9A-F]{4}(?:-[0-9A-F]{4}){3}")
ALLOW_KIND = "device.allow"         # a machine's node: pin this device (by fingerprint), as a pinned one signed
REMOVE_KIND = "device.remove"       # and unpin it
MAX_PINNED = 100                    # fingerprints kept from a heartbeat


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


def add(conn, member_id: int, token_id: int | None, name: str, key: str, kind: str | None = None) -> tuple[dict, bool]:
    """A person's device: (it, whether it's new). The same key again is the same device, now on the token
    that sent it (an app signed in again), since that's how core knows which device a call is from (its
    panes, panes.py). Its `kind`, `mobile` (iOS, iPadOS) or `desktop` (the Mac), is the built-in group its
    settings read (person_config); a device registering again without one keeps the kind it has."""
    public_key(key)
    fp = fingerprint(key)
    if kind is not None and kind not in KINDS:
        raise Refused("kind: mobile or desktop")
    row = conn.execute("SELECT * FROM devices WHERE member_id = ? AND fingerprint = ?", (member_id, fp)).fetchone()
    if row is not None:
        if row["token_id"] != token_id or (kind is not None and row["kind"] != kind):
            row = conn.execute("UPDATE devices SET token_id = ?, kind = COALESCE(?, kind) WHERE id = ? RETURNING *",
                               (token_id, kind, row["id"])).fetchone()
        return dict(row), False
    if kind is None:
        raise Refused("kind: a new device says whether it's mobile (iOS, iPadOS) or desktop (the Mac)")
    if conn.execute("SELECT COUNT(*) FROM devices WHERE member_id = ?", (member_id,)).fetchone()[0] >= MAX_DEVICES:
        raise Refused(f"at most {MAX_DEVICES} devices: remove one first", 409)
    row = conn.execute("""INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at, kind)
                          VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING *""",
                       (member_id, token_id, name, key, fp, db.now(), kind)).fetchone()
    return dict(row), True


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


# ---------------------------------------------------------------- where each device is trusted (D2)


def normalized(fp) -> str | None:
    """A fingerprint as a node may write it (any case, with or without dashes or spaces), as core shows
    them; None for anything else."""
    h = fp.replace("-", "").replace(" ", "").upper() if isinstance(fp, str) else ""
    return "-".join(h[i:i + 4] for i in range(0, 16, 4)) if re.fullmatch(r"[0-9A-F]{16}", h) else None


def pinned_report(conn, machine: str, value) -> None:
    """A machine's node said which devices it has pinned: kept as its last list, written only when it
    changed (every write wakes every long poll). A heartbeat that doesn't say (the other node on the same
    token) leaves the list as it was, and so does one that isn't a list; an entry that isn't a fingerprint
    is left out."""
    if not isinstance(value, list):
        return
    pinned = json.dumps(list(dict.fromkeys(n for n in map(normalized, value) if n))[:MAX_PINNED])
    row = conn.execute("SELECT devices FROM machine_devices WHERE machine = ?", (machine,)).fetchone()
    if row is not None and row["devices"] == pinned:
        return
    conn.execute("""INSERT INTO machine_devices (machine, devices, updated_at) VALUES (?, ?, ?)
                    ON CONFLICT (machine) DO UPDATE SET devices = excluded.devices, updated_at = excluded.updated_at""",
                 (machine, pinned, db.now()))


def pinned_on(conn, machines: list[str]) -> dict[str, list[str]]:
    """The devices each of these machines' nodes last said it has pinned (none for one that never said)."""
    if not machines:
        return {}
    return {r["machine"]: json.loads(r["devices"]) for r in conn.execute(
        f"SELECT machine, devices FROM machine_devices WHERE machine IN ({','.join('?' * len(machines))})", machines)}
