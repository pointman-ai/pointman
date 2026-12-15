"""A local board's pairings on /v1 (local_pairing.py, MB-1012). None of it exists without MB_LOCAL_BOARD (404).

- **The machine's** (`/v1/node/pairings…`): its node's token, from the machine itself (loopback), and for what
  changes anything, signed by that node's own machine key that's in (root's: only `sudo` signs with it), as
  `sudo pointman approve` is (approvals.py, MB-1107).
- **The claimant's** (`/v1/pair/claim…`): no token, from the Wi-Fi. A wrong code or secret counts against the
  address, as an unknown token does.
"""

from __future__ import annotations

import json
import sqlite3
from typing import Literal

from fastapi import APIRouter, Depends, Header, Request
from pydantic import BaseModel, Field

from .. import audit, devices, local_pairing, node_binding, settings, vault
from .. import db as core_db
from .common import FAILED_AUTH, ApiError, caller, conn, decode, encode, iso, limited, on_this_machine
from .models import Signed

router = APIRouter()


class PairingOpen(BaseModel):
    signed: Signed = Field(description='op "pairing.open", with kind (device or node), ws and machine')


class PairingSigned(BaseModel):
    signed: Signed = Field(description='op "pairing.allow" with id, ws, machine and match (the number typed), or '
                                       '"pairing.deny" with id, ws and machine')


class PairingClaim(BaseModel):
    code: str = Field(min_length=8, max_length=100)
    name: str = Field("", max_length=64, description="a device's name, or a machine's (its node's)")
    device_key: str | None = Field(None, max_length=200, description="a device's P-256 key, X9.63 base64")
    device_kind: Literal["mobile", "desktop"] | None = None
    machine_key: str | None = Field(None, max_length=200, description="a machine's signing key (P-256, X9.63 base64)")
    vault_key: str | None = Field(None, max_length=200, description="a machine's vault key (X25519, base64)")
    replace: bool = Field(False, description="a machine joining again: replace this person's machine of that name "
                                             "once the Allow is typed (MB-1131)")


def _gate(request: Request) -> None:
    if not settings.on("LOCAL_BOARD"):
        raise ApiError(404, "not_found", "Not Found")


def _machine(request: Request, c: sqlite3.Connection, p) -> str:
    """The machine whose node is calling, from that machine."""
    _gate(request)
    if not on_this_machine(request):
        raise ApiError(403, "forbidden", "only from this machine")
    machine = node_binding.machine_of(c, p.token_id) if node_binding.is_node(p) else None
    if machine is None:
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    return machine


def _signed(c: sqlite3.Connection, p, machine: str, signed: Signed, expected: dict) -> tuple[dict, dict]:
    """Signed by this node's own machine key that's in, for its owner's workspace: (the key, the payload)."""
    key = devices.machine_key(c, p.token_id, signed.device)
    if key is None or key["left_at"] is not None:
        raise ApiError(403, "forbidden", "signed.device: not this machine's own key that's in")
    ws = encode("workspace", audit.workspace_of(c, key["member_id"]))
    try:
        devices.check(c, key["member_id"], signed, {**expected, "ws": ws, "machine": machine})
        data = json.loads(signed.payload)
        devices.once(c, data["nonce"])
    except devices.Refused as e:
        raise ApiError(e.status, "forbidden" if e.status == 403 else "invalid_request", e.message) from None
    return key, data


def _mine(c: sqlite3.Connection, aid: str, key: dict, machine: str, lock: bool = False) -> dict:
    row = local_pairing.get(c, decode("pairing", aid), lock=lock)
    if row is None or row["machine"] != machine or row["member_id"] != key["member_id"]:
        raise ApiError(404, "not_found", "no such pairing")
    return row


def out(row: dict) -> dict:
    """A pairing as the machine sees it: never its match number, which the person types from the device."""
    fp = lambda k: devices.fingerprint(k) if k else None  # noqa: E731
    return {"id": encode("pairing", row["id"]), "kind": row["kind"], "state": local_pairing.state(row),
            "ws": encode("workspace", row["workspace_id"]), "machine": row["machine"],
            "expires_at": iso(row["expires_at"]), "name": row["name"], "address": row["address"],
            "device_kind": row["device_kind"], "device": fp(row["device_key"]), "machine_key": fp(row["machine_key"]),
            "vault_key": vault.fingerprint(row["vault_key"]) if row["vault_key"] else None, "why": row["why"],
            "replaces": row["replaces"] is not None}


def seen(c: sqlite3.Connection, row: dict) -> dict:
    """[`out`], and for a machine joining again whether its secrets stop opening there (MB-1131)."""
    return {**out(row), "secrets_stop": local_pairing.secrets_stop(c, row)}


def _refused(e: local_pairing.Refused) -> ApiError:
    return ApiError(e.status, e.code, e.message)


# ---------------------------------------------------------------- the machine's


@router.post("/node/pairings", status_code=201, include_in_schema=False)
def open_pairing(body: PairingOpen, request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """`sudo pointman pair`: a code for a new device or machine of this machine's owner, for 10 minutes. The
    answer's `code` is shown once, in the QR."""
    machine = _machine(request, c, p)
    try:
        kind = json.loads(body.signed.payload).get("kind")
    except (ValueError, AttributeError):
        kind = None
    with core_db.transaction(c):
        key, _ = _signed(c, p, machine, body.signed, {"op": "pairing.open", "kind": kind})
        try:
            code, row = local_pairing.open_code(c, key["member_id"], audit.workspace_of(c, key["member_id"]), machine,
                                                p.token_id, kind)
        except local_pairing.Refused as e:
            raise _refused(e) from None
        audit.by(c, p, "pairing.open", encode("pairing", row["id"]), {"kind": kind, "machine_key": key["fingerprint"]},
                 row["workspace_id"])
    return {**out(row), "code": code}


@router.get("/node/pairings/{aid}", include_in_schema=False)
def get_pairing(aid: str, request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """One of this machine's pairings, as `pointman pair` waits on it: who claimed it, from where, with which keys."""
    machine = _machine(request, c, p)
    row = local_pairing.get(c, decode("pairing", aid))
    if row is None or row["machine"] != machine or row["opened_by"] != p.token_id:
        raise ApiError(404, "not_found", "no such pairing")
    return seen(c, row)


@router.post("/node/pairings/{aid}/allow", include_in_schema=False)
def allow_pairing(aid: str, body: PairingSigned, request: Request, p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    """The Allow, typed at the machine: the number the new device shows (`match`), signed by the machine's key. A
    wrong number denies it and burns the code (403)."""
    machine = _machine(request, c, p)
    streams = getattr(request.app.state.ctx, "streams", None)
    online = {n.machine for n in streams.nodes.values() if n.machine} if streams is not None else set()
    denied = None
    with core_db.transaction(c):
        key, data = _signed(c, p, machine, body.signed, {"op": "pairing.allow", "id": aid})
        row = _mine(c, aid, key, machine, lock=True)
        if not isinstance(data.get("match"), str):
            raise ApiError(400, "invalid_request", "signed.payload: match, the number the device shows")
        try:
            row = local_pairing.allow(c, row, data["match"], body.signed, key["fingerprint"], online)
        except local_pairing.Refused as e:
            if not e.wrong_number:
                raise _refused(e) from None       # nothing kept (a token made before a refusal goes with it)
            denied = _refused(e)                  # a wrong number's denial is kept: raised once it's committed
    if denied is not None:
        raise denied
    return out(row)


@router.post("/node/pairings/{aid}/deny", include_in_schema=False)
def deny_pairing(aid: str, body: PairingSigned, request: Request, p=Depends(caller),
                 c: sqlite3.Connection = Depends(conn)):
    """No, at the machine: the claim is denied and the code burnt."""
    machine = _machine(request, c, p)
    with core_db.transaction(c):
        key, _ = _signed(c, p, machine, body.signed, {"op": "pairing.deny", "id": aid})
        row = _mine(c, aid, key, machine, lock=True)
        if local_pairing.state(row) not in (local_pairing.OPEN, local_pairing.PENDING):
            raise ApiError(409, "conflict", f"this pairing is {local_pairing.state(row)}")
        row = local_pairing.deny(c, row, "denied at the machine", key["fingerprint"])
    return out(row)


# ---------------------------------------------------------------- the claimant's


@router.post("/pair/claim", status_code=201, include_in_schema=False)
def claim_pairing(body: PairingClaim, request: Request, c: sqlite3.Connection = Depends(conn)):
    """A new device or machine claims the code it scanned: show `match` until the machine's person types it, and
    keep `secret`, which is its token once it's allowed (GET this claim to see)."""
    _gate(request)
    address = request.client.host if request.client else "?"
    streams = getattr(request.app.state.ctx, "streams", None)
    online = {n.machine for n in streams.nodes.values() if n.machine} if streams is not None else set()
    failed = None
    with core_db.transaction(c):
        try:
            row, secret = local_pairing.claim(c, body.code, body.name, address, device_key=body.device_key,
                                              device_kind=body.device_kind, machine_key=body.machine_key,
                                              vault_key=body.vault_key, replace=body.replace, online=online)
        except devices.Refused as e:
            raise ApiError(400, "invalid_request", e.message) from None
        except local_pairing.Refused as e:
            failed = e                    # a second claim's burning is kept: raised once it's committed
    if failed is not None:
        limited(("unauthenticated", address), *FAILED_AUTH, "pairing attempts")
        raise _refused(failed)
    return {"claim": encode("pairing", row["id"]), "secret": secret, "match": row["match"],
            "expires_at": iso(row["expires_at"]), "replaces": row["replaces"] is not None,
            "secrets_stop": local_pairing.secrets_stop(c, row)}


@router.get("/pair/claim/{claim}", include_in_schema=False)
def claim_state(claim: str, request: Request, x_claim_secret: str = Header(""),
                c: sqlite3.Connection = Depends(conn)):
    """Where a claim stands, for the one with its secret: pending, denied (with why), expired, or allowed, when
    `token` (the secret) signs in as `handle`."""
    _gate(request)
    try:
        row = local_pairing.claimed(c, decode("pairing", claim), x_claim_secret)
    except ApiError:
        row = None
    if row is None:
        limited(("unauthenticated", request.client.host if request.client else "?"), *FAILED_AUTH, "pairing attempts")
        raise ApiError(404, "not_found", "no such claim")
    s = local_pairing.state(row)
    if s == local_pairing.DENIED:
        return {"state": s, "why": row["why"]}
    if s != local_pairing.ALLOWED:
        return {"state": s}
    who = c.execute("SELECT m.handle FROM tokens t JOIN members m ON m.id = t.member_id WHERE t.id = ?",
                    (row["token_id"],)).fetchone()
    return {"state": s, "token": x_claim_secret, "handle": who["handle"] if who else None}
