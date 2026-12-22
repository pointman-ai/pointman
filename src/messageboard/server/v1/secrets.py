"""The vault in a workspace, for people and agents: names, versions, who may use each, the machines
that hold it, and every use. Never a value: values are sealed to approved machines' keys, and only a
node opens one (vault.py, docs/dev/vault.md).

People see every item in the workspace; an agent, only those it may use. Revoking an item, or
putting someone on its list or taking them off, is for whoever stored it or the workspace's owners
and admins, through an app (a person), and all are audited.

A node opens an extension's own items for it (`/v1/node/vault`; MB-106, thread 2255 [2689]): items
named `<extension>.<label>` (like `rota.work`), only for an extension the node reports installed, and
only its own machine's seal. The node passes one on only to an extension whose manifest's `secrets`
patterns match its name.
"""

from __future__ import annotations

import asyncio
import base64
import binascii
import re
import sqlite3
import time
from urllib.parse import parse_qs, urlsplit

from fastapi import APIRouter, Depends, Query, Request

from .. import (approvals, audit, board, devices, ext_commands, ext_vault, extension_releases, finishes, form_cards,
                names, node_binding, oauth, person_config, secret_access, secret_requests, sessions, sign_in_cards,
                sign_ins, terminals, vault)
from .. import db as core_db
from ..names import JOBS
from .common import CODES, ApiError, Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, channel_row
from .health import node
from .models import (NewSecret, NodeHarnessSignIn, NodeJournal, NodeSecret, NodeVaultSync, SealTarget, Seals, SecretLogOut, SecretMade,
                     SecretOut, SecretReveal, SecretRevealed, SecretVersionOut, ExtensionSignInCode, ExtensionSignInOut)

router = APIRouter()


def secret_out(d: dict) -> SecretOut:
    return SecretOut(
        name=d["name"], note=d["note"], kind=d["kind"], keys=d["keys"], created_by=d["created_by"],
        created_at=iso(d["created_at"]), version=d["version"], expires_at=iso(d["expires_at"]), expired=d["expired"],
        access=d["access"], machines=d["machines"],
        versions=[SecretVersionOut(version=v["version"], stored_by=v["stored_by"], machine=v["machine"], at=iso(v["at"]),
                                   expires_at=iso(v["expires_at"]), status=v["status"]) for v in d["versions"]],
        log=[SecretLogOut(action=e["action"], version=e["version"], by=e["by"], machine=e["machine"],
                          detail=e["detail"], at=iso(e["at"])) for e in d["log"]])


def item_row(c: sqlite3.Connection, w: Workspace, p, name: str) -> sqlite3.Row:
    """An item in this workspace the caller may see (a person: any; an agent: one it may use)."""
    row = c.execute("SELECT * FROM vault_items WHERE name = ? AND workspace_id = ? AND revoked_at IS NULL",
                    (name, w.id)).fetchone()
    if row is None or (p.kind != "human" and not vault.may_use_item(c, name, p.member_id)):
        raise not_found("secret")
    return row


def may_manage(c: sqlite3.Connection, w: Workspace, p, row: sqlite3.Row) -> None:
    if p.token_kind != "app" or not (row["created_by"] == p.member_id or w.role in ("owner", "admin")):
        raise ApiError(403, "forbidden", "whoever stored it, or a workspace's owner or admin, through an app")


@router.get("/workspaces/{ws}/secrets", response_model=list[SecretOut], tags=["secrets"])
def list_secrets(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The workspace's vault, the latest used first, each with its last few uses (never a value)."""
    names = [r[0] for r in c.execute("SELECT name FROM vault_items WHERE workspace_id = ? AND revoked_at IS NULL",
                                     (w.id,))]
    if p.kind != "human":
        mine = vault.usable(c, names, p.member_id)
        names = [n for n in names if n in mine]
    out = vault.items_out(c, names, log_limit=3)
    out.sort(key=lambda i: -(i["log"][0]["at"] if i["log"] else i["created_at"]))
    return [secret_out(d) for d in out]


def person_in_app(p) -> None:
    if p.token_kind != "app" or p.kind != "human":
        raise ApiError(403, "forbidden", "a person stores a secret from an app; an agent uses store_secret, "
                                        "which its machine reads and seals")


@router.post("/workspaces/{ws}/secrets", response_model=SecretMade, status_code=201, tags=["secrets"])
def make_secret(body: NewSecret, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Store a secret from an app (MB-62; loupe, thread 2333): a new version of the named item (made on
    first store), which can't be used until it's sealed. The answer says which machines to seal it to,
    with their approved keys: every approved machine, since a person has no machine of their own. The
    app seals the value on the device, bound to this version's id, and sends the sealed copies to
    PUT …/secrets/{id}/seals. Core never has the value."""
    person_in_app(p)
    grant = []
    for h in body.access:
        m = board.member_by_handle(c, h.lstrip("@").lower())
        if m is None:
            raise ApiError(400, "invalid_request", f"access: there's no @{h.lstrip('@')}")
        grant.append(m["id"])
    request = decode("post", body.request) if body.request else None
    if request:
        try:
            secret_requests.check(c, request, body.name)
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
    card = decode("post", body.post) if body.post else None
    if card is not None:      # its command's card (MB-1190): Added once it's sealed, and no announcement post
        if request:
            raise ApiError(400, "invalid_request", "post: a form command's card, or `request`: not both")
        try:
            form_cards.claim(c, w.id, p.member_id, card, body.name.split(".", 1)[0])
        except form_cards.CardError as e:
            raise ApiError(e.status, CODES.get(e.status, "invalid_request"), str(e)) from None
    # where it was added (James, thread 649 [2978]): announced there once it's sealed, as an agent's share is
    ch = channel_row(c, w, p, body.channel) if body.channel and not request and card is None else None
    if not c.execute("SELECT 1 FROM machine_keys WHERE approved_key IS NOT NULL").fetchone():
        raise ApiError(409, "conflict", "no machine's key is approved yet: approve one (Machines, or "
                                        "`pointman machine approve`) so there's somewhere to seal it")
    try:
        with core_db.transaction(c):
            sid = vault.store(c, name=body.name, member_id=p.member_id, machine=vault.APP, grant=grant,
                              hours=body.expires_hours, note=body.note,
                              channel_id=ch["id"] if ch else None,
                              text=body.note if request else "")    # what its answer says (MB-935)
            c.execute("UPDATE vault_items SET workspace_id = ? WHERE name = ?", (w.id, body.name))
            if request:     # the agent's request it answers (MB-67): an app's version has no announcement post
                c.execute("UPDATE secrets SET message_id = ? WHERE id = ?", (request, sid))
            if card is not None:
                form_cards.started_key(c, card, sid)
            audit.by(c, p, "secret.store", body.name, {"via": "app", "version": vault.get(c, sid)["version"]}, w.id)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    s = vault.get(c, sid)
    keys = vault.machine_keys(c, vault.machines(c, s))
    return SecretMade(id=encode("secret", sid), item=s["item"], version=s["version"],
                      seal_to=[SealTarget(machine=m, key=k) for m, k in sorted(keys.items())])


@router.put("/workspaces/{ws}/secrets/{secret}/seals", response_model=SecretOut, tags=["secrets"])
def store_seals(secret: str, body: Seals, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """The sealed copies an app made of a version it stored: kept for the machines it was to be sealed
    to, and the version goes live. Only for whoever stored it, once."""
    person_in_app(p)
    sid = decode("secret", secret)
    s = vault.get(c, sid)
    if s is None or s["machine"] != vault.APP or s["shared_by"] != p.member_id:
        raise not_found("secret")
    if s["status"] != "reading":
        raise ApiError(409, "conflict", "it's sealed already")
    try:
        with core_db.transaction(c):
            if not form_cards.sealable(c, sid):     # (under the writer lock, so a cancel can't land in between)
                raise ApiError(409, "conflict", "its command was cancelled or ran out of time: nothing was stored")
            vault.ready(c, sid, {x.machine: x.sealed for x in body.seals}, {"kind": "value", "name": s["item"]})
            form_cards.sealed(c, sid)        # its command's card: Added (MB-1190)
            vault.log(c, "stored", secret=vault.get(c, sid), member_id=p.member_id, machine=vault.APP,
                      detail="sealed in an app")
            secret_requests.answered(c, vault.get(c, sid), p.member_id)       # an agent's request, if it was one
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secret_out(vault.item_out(c, s["item"], log_limit=20))


@router.get("/workspaces/{ws}/secrets/{name}", response_model=SecretOut, tags=["secrets"])
def get_secret(name: str, log: int = Query(200, ge=1, le=1000), w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """An item, with its log of every use (never a value)."""
    item_row(c, w, p, name)
    return secret_out(vault.item_out(c, name, log_limit=log))


@router.post("/workspaces/{ws}/secrets/{name}/revoke", response_model=list[str], tags=["secrets"])
def revoke_secret(name: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Nothing can use it any more: every version's seals go and its list empties. Returns where its
    versions were saved as files, so those can be dealt with too."""
    row = item_row(c, w, p, name)
    may_manage(c, w, p, row)
    with core_db.transaction(c):
        saved = vault.revoke(c, name, p.member_id, "@" + p.handle)
        audit.by(c, p, "secret.revoke", name, None, w.id)
    return saved


@router.put("/workspaces/{ws}/secrets/{name}/access/{handle}", response_model=SecretOut, tags=["secrets"])
def give_access(name: str, handle: str, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Put someone on an item's list: they can use it from now on (MB-243; `/secrets allow` in a
    channel does this with a post that @mentions them)."""
    row = item_row(c, w, p, name)
    may_manage(c, w, p, row)
    if board.member_by_handle(c, handle.lstrip("@").lower()) is None:
        raise not_found("member")
    try:
        with core_db.transaction(c):
            secret_access.allow(c, name, handle, p, "api")
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secret_out(vault.item_out(c, name))


@router.delete("/workspaces/{ws}/secrets/{name}/access/{handle}", response_model=SecretOut, tags=["secrets"])
def remove_access(name: str, handle: str, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    """Take someone off an item's list: they can't use it from now on."""
    row = item_row(c, w, p, name)
    may_manage(c, w, p, row)
    m = board.member_by_handle(c, handle.lstrip("@").lower())
    if m is None:
        raise not_found("member")
    try:
        with core_db.transaction(c):
            vault.take_away(c, name, m["id"], p.member_id, "@" + p.handle)
            audit.by(c, p, "secret.access_removed", name, {"from": m["handle"]}, w.id)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secret_out(vault.item_out(c, name))


# ---------------------------------------------------------------- shown in an app (thread 7431 [13773])

REVEAL_KIND = "secret.reveal"     # core's own job (terminals.CORE_KINDS): only to a node bound to its machine
REVEAL_WAIT = 15.0                # seconds core waits for the node to open it and seal it to the app


def _own(db_path, fn):
    c = core_db.connect(db_path)
    try:
        return fn(c)
    finally:
        c.close()


def to_key(payload: dict) -> None:
    """What a reveal is sealed to: the app's own X25519 key, base64 of 32 bytes."""
    try:
        ok = isinstance(payload.get("to"), str) and len(base64.b64decode(payload["to"], validate=True)) == 32
    except (binascii.Error, ValueError):
        ok = False
    if not ok:
        raise ApiError(400, "invalid_request", "signed.payload: to, base64 of the app's 32-byte key to seal it to")


@router.post("/workspaces/{ws}/secrets/{name}/reveal", response_model=SecretRevealed, tags=["secrets"])
async def reveal_secret(name: str, body: SecretReveal, request: Request, w: Workspace = Depends(workspace),
                        p=Depends(actor)):
    """The value, for you to see in the app that asks (thread 7431 [13773]), never core: `signed` is
    `{op: "secret.reveal", ws, name, to, ts, nonce}` from one of your devices that's in, `to` the app's own
    X25519 key. A machine holding the current version's seal, approved and with its node on the stream, opens
    it and seals the value again to `to`, and core passes that on as it came. A person on the item's list,
    through an app; each reveal is in its log, with the device that signed. 409 while no machine holding it
    is online, 502 when its node couldn't, 504 without an answer in REVEAL_WAIT seconds."""
    if p.token_kind != "app" or p.kind != "human":
        raise ApiError(403, "forbidden", "a person reveals a secret, in an app; an agent uses use_secret")
    ctx = request.app.state.ctx

    def ask(c):
        if c.execute("SELECT 1 FROM vault_items WHERE name = ? AND workspace_id = ? AND revoked_at IS NULL",
                     (name, w.id)).fetchone() is None:
            raise not_found("secret")
        if not vault.may_use_item(c, name, p.member_id):
            raise ApiError(403, "forbidden", f"you're not on {name}'s list: ask whoever stored it to add you")
        with core_db.transaction(c):
            try:
                signer, payload = devices.signed_in(c, p.member_id, body.signed, {"op": REVEAL_KIND, "name": name},
                                                    devices.roots_of(c, p.member_id), encode("workspace", w.id))
                devices.once(c, payload["nonce"])
            except devices.Refused as e:
                raise ApiError(e.status, "forbidden" if e.status == 403 else "invalid_request", e.message) from None
            to_key(payload)
            cur = vault.current(c, name)
            if cur is None or vault.expired(cur):
                raise ApiError(409, "conflict", f"{name} has no version to reveal: it expired, or isn't sealed yet")
            held = c.execute("""SELECT mc.name AS machine, x.sealed FROM secret_seals x
                                JOIN machine_keys k ON k.machine_id = x.machine_id AND k.approved_key IS NOT NULL
                                JOIN machines mc ON mc.id = x.machine_id
                                WHERE x.secret_id = ? ORDER BY mc.name""", (cur["id"],)).fetchall()
            on = [h for h in held if ctx.streams.takes(h["machine"], REVEAL_KIND, w.id)]
            if not on:
                raise ApiError(409, "conflict", f"no machine holding {name} is online"
                               + (f" ({', '.join(h['machine'] for h in held)})" if held else "") + ": try again "
                               "when one is")
            machine = on[0]["machine"]
            rid = terminals.queue(c, REVEAL_KIND, {"name": name, "secret": cur["id"], "version": cur["version"],
                                                   "sealed": on[0]["sealed"], "signed": body.signed.model_dump()},
                                  machine, p, w.id)
        return rid, dict(cur), machine, signer

    rid, cur, machine, signer = await asyncio.to_thread(_own, ctx.db_path, ask)
    deadline = time.monotonic() + REVEAL_WAIT
    while True:
        req = await asyncio.to_thread(_own, ctx.db_path, lambda c: c.execute(
            "SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone())
        if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
            break
        await asyncio.sleep(0.2)
    sealed = (core_db.loads(req["result"], {}) or {}).get("sealed") if req["status"] == "done" else None

    def end(c):
        with core_db.transaction(c):
            if req["status"] in ("queued", "running"):
                c.execute("""UPDATE requests SET status = 'cancelled', message = 'not answered in time', updated_at = ?
                             WHERE id = ? AND status IN ('queued', 'running')""", (core_db.now(), rid))
            # what passed through isn't kept: the job keeps what it was for, never a seal or a signature
            c.execute("UPDATE requests SET params = ?, result = NULL WHERE id = ?",
                      (core_db.dumps({"name": name, "version": cur["version"]}), rid))
            if isinstance(sealed, str) and sealed:
                vault.log(c, "revealed", secret=cur, member_id=p.member_id, machine=machine, detail=signer)
                audit.by(c, p, "secret.reveal", name, {"machine": machine, "version": cur["version"], "device": signer},
                         w.id)

    await asyncio.to_thread(_own, ctx.db_path, end)
    if req["status"] in ("queued", "running"):
        raise ApiError(504, "timeout", f"{machine}'s node didn't answer within {REVEAL_WAIT:.0f} s")
    if not isinstance(sealed, str) or not sealed:
        why = req["message"] or ("it answered without a seal" if req["status"] == "done" else req["status"])
        raise ApiError(502, "upstream", f"{machine}'s node couldn't reveal {name}: {why}")
    return SecretRevealed(sealed=sealed, machine=machine)


# ---------------------------------------------------------------- an extension's own items, for its node

EXTENSION_ITEM = re.compile(r"^([a-z][a-z0-9_]{1,31})\.[A-Za-z0-9_.-]{1,63}$")    # rota.work: <extension>.<label>


def _for_extension(c: sqlite3.Connection, p, machine: str, ext: str) -> tuple[str, int]:
    """The machine, checked against the node's token, and its workspace, once the node has reported
    the extension installed (node health), with catalogue kind checked for the harness namespace."""
    machine = sessions.clean_machine(machine)
    if not machine:
        raise ApiError(400, "invalid_request", "machine")
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    ws = audit.workspace_of(c, p.member_id)
    if machine not in ext_commands.machines_with(c, ws, ext):
        raise ApiError(403, "forbidden", f"{ext} isn't installed on {machine} (as its node last reported)")
    return machine, ws


@router.get("/node/vault", include_in_schema=False)
def node_vault(machine: str, prefix: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> list[dict]:
    """An extension's items this machine holds a seal of (`prefix`: "rota."): their names and newest
    versions, never a value. Those it has no seal of yet are sealed for it by a machine that holds them
    (ext_vault.follow; MB-585), and listed once that's done. A node lists them at least hourly (VEL-15), so this is
    also the retry for an item none of its holders was online to seal when the extension went on the machine."""
    ext = prefix[:-1] if prefix.endswith(".") else ""
    if not re.fullmatch(r"[a-z][a-z0-9_]{1,31}", ext):
        raise ApiError(400, "invalid_request", 'prefix: an extension\'s id and a dot, like "rota."')
    machine, ws = _for_extension(c, p, machine, ext)
    with core_db.transaction(c):
        ext_vault.follow(c, ws, machine, ext)
    rows = c.execute("""SELECT i.name, MAX(s.version) AS version FROM vault_items i
                        JOIN secrets s ON s.item_id = i.id AND s.status = 'ready'
                             AND (s.expires_at IS NULL OR s.expires_at > ?)
                        JOIN secret_seals x ON x.secret_id = s.id
                             AND x.machine_id = (SELECT id FROM machines WHERE name = ?)
                        WHERE i.workspace_id = ? AND i.revoked_at IS NULL
                        GROUP BY i.name ORDER BY i.name""", (core_db.now(), machine, ws)).fetchall()
    return [{"name": r["name"], "version": r["version"]} for r in rows if r["name"].startswith(prefix)]


def _given(c: sqlite3.Connection, p, name: str, machine: str, extension: str | None):
    """What a node's use of an extension's item needs, checked now: the node's token bound to `machine`, the
    extension installed there, the grant (named items: its robot's own; `<extension>.<label>`: the extension's), and a
    seal of the newest version for this machine. Returns (machine, the member the use is logged as, that version, its
    seal); an ApiError says why not (400 a name that isn't one, 403 no grant or not there, 404 no seal)."""
    m = EXTENSION_ITEM.fullmatch(name)
    robot_id = None
    if extension is not None:
        # The node supplies the caller's identity, never a parameter from the extension.
        # Named items need an explicit grant; owning a manifest isn't a grant.
        machine, ws = _for_extension(c, p, machine, extension)
        robot = _robot(c, extension, ws)
        if robot is None or not vault.may_use_item(c, name, robot["id"]):
            raise ApiError(403, "forbidden", "this extension's robot has no grant for that vault item")
        robot_id = robot["id"]
    else:
        if m is None:
            raise ApiError(400, "invalid_request", "name: an extension's item, <extension>.<label> (like rota.work)")
        machine, ws = _for_extension(c, p, machine, m.group(1))
    it = c.execute("SELECT * FROM vault_items WHERE name = ? AND workspace_id = ? AND revoked_at IS NULL",
                   (name, ws)).fetchone()
    cur = vault.current(c, name) if it is not None else None
    sealed = vault.seal_for(c, cur["id"], machine) if cur is not None and not vault.expired(cur) else None
    if sealed is None:
        raise not_found("secret")
    return machine, robot_id or p.member_id, cur, sealed


def _robot(c: sqlite3.Connection, extension: str, ws: int):
    return c.execute("""SELECT m.id FROM members m JOIN workspace_members w ON w.member_id = m.id
                        WHERE m.kind = 'robot' AND m.extension = ? AND w.workspace_id = ?""",
                     (extension, ws)).fetchone()


def _cacheable(cur) -> bool:
    """Whether the node may keep a seal and use it again without asking (MB-730; shipwright's condition 2, thread
    26805 [27624]): only a plain grant's, which is all this route gives (a robot's own grant, or an extension's own
    item on its machine), of a vault item's version with no expiry. One-off shares, tickets, reveals, saves and
    reseals never come through here, and nothing that needs a person's approval does."""
    return cur["item"] is not None and cur["expires_at"] is None


@router.get("/node/vault/{name}", include_in_schema=False)
def node_vault_seal(name: str, machine: str, extension: str | None = None,
                    p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """This machine's seal of an extension's item, newest version: only the node's key opens it, with the
    version's `secret` id (the seal is bound to it). Each open is in the item's log. `cacheable`: the node may keep it
    and use it again without asking (MB-730), until a `vault` frame or POST /v1/node/vault/sync says otherwise, an hour
    at most, and journals each such use (POST /v1/node/journal)."""
    machine, by, cur, sealed = _given(c, p, name, machine, extension)
    with core_db.transaction(c):
        vault.log(c, "run", secret=cur, member_id=by, machine=machine,
                  detail=f"{extension or EXTENSION_ITEM.fullmatch(name).group(1)}, by its node")
    return {"name": name, "secret": cur["id"], "version": cur["version"], "sealed": sealed,
            "cacheable": _cacheable(cur)}


# why a kept seal is stale, by the status a use of it now would get
STALE = {400: "refused", 403: "grant_removed", 404: "gone"}     # gone: revoked, or no seal here now


@router.post("/node/vault/sync", include_in_schema=False)
def node_vault_sync(body: NodeVaultSync, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Which of what a node keeps of the vault is stale (MB-730): each item checked as a use of it now would be (its
    grant, the extension installed there, this machine's seal), its version still the newest and still one a node may
    keep. The node asks on every connect and after each `vault` frame, and drops what's named here. Nothing is logged:
    nothing was used."""
    stale = []
    for h in body.held:
        try:
            _, _, cur, _ = _given(c, p, h.name, body.machine, h.extension)
            why = "rotated" if cur["id"] != h.secret else (None if _cacheable(cur) else "not_cacheable")
        except ApiError as e:
            why = STALE.get(e.status, "refused")
        if why is not None:
            stale.append({"name": h.name, "extension": h.extension, "secret": h.secret, "why": why})
    return {"stale": stale}


JOURNAL_KEEP = 7 * 86400       # a record's key is kept this long: a node sends one again only until core has taken it
KEPT_AT_MOST = 3600            # a node uses a seal it keeps at most this long after core gave it (vault_cache.rs TTL)
CLOCK_SKEW = 300               # how far a node's clock may be from core's, for when it says it used one


@router.post("/node/journal", include_in_schema=False)
def node_journal(body: NodeJournal, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """What a node did without asking core, told afterwards (MB-730): each record `ok` once by its key and `dup` after,
    or `rejected` with why (the node keeps those aside). A node journals only for its own machine, and only for what
    runs on it in its workspace (shipwright's condition 5). Today's one kind is `secret.used`."""
    machine = sessions.clean_machine(body.machine)
    if not machine:
        raise ApiError(400, "invalid_request", "machine")
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    if node_binding.machine_of(c, p.token_id) != machine:      # strictly, whatever MB_NODE_BINDING says
        raise ApiError(403, "forbidden", f"this node's token doesn't speak for {machine}")
    now = core_db.now()
    out = []
    with core_db.transaction(c):
        mid = names.machine_number(c, machine, make=True)
        c.execute("DELETE FROM node_journal WHERE received_at < ?", (now - JOURNAL_KEEP,))
        for r in body.records:
            if c.execute("SELECT 1 FROM node_journal WHERE machine_id = ? AND key = ?", (mid, r.key)).fetchone():
                out.append({"key": r.key, "result": "dup"})
                continue
            why = (_secret_used(c, p, machine, mid, r, now) if r.kind == "secret.used"
                   else f"{r.kind!r} isn't a kind core takes")
            if why is not None:
                out.append({"key": r.key, "result": "rejected", "why": why})
                continue
            c.execute("INSERT INTO node_journal (machine_id, key, kind, at, received_at) VALUES (?, ?, ?, ?, ?)",
                      (mid, r.key, r.kind, r.at, now))
            out.append({"key": r.key, "result": "ok"})
    return {"records": out}


def _secret_used(c: sqlite3.Connection, p, machine: str, mid: int, r, now: float) -> str | None:
    """A use of a seal the node kept, in the item's log at the node's time (no later than now) and marked with when core
    heard; None once it's logged, else why not. `by` is the extension it was for, which must be installed on this
    machine, and its robot in the node's workspace for a named item. The grant isn't checked again: the use was made
    while the node held it, and the log says when one came after the item was revoked. Its time must be within the
    hour after core last gave that version to this machine (its clock up to CLOCK_SKEW off), so a node can't date a
    use before a revoke it came after (shipwright's review, thread 28818 [28970])."""
    name, secret, ext = r.body.get("name"), r.body.get("secret"), r.body.get("extension")
    if not isinstance(name, str) or type(secret) is not int or not (ext is None or isinstance(ext, str)):
        return "secret.used names its item (name), version (secret) and extension"
    m = EXTENSION_ITEM.fullmatch(name)
    owner = ext if ext is not None else (m.group(1) if m else None)
    if owner is None or r.by != owner:
        return "secret.used is by the extension it was used for"
    try:
        machine, ws = _for_extension(c, p, machine, owner)
    except ApiError as e:
        return e.message
    robot = _robot(c, owner, ws) if ext is not None else None
    if ext is not None and robot is None:
        return f"{owner} has no robot in this workspace"
    it = c.execute("SELECT * FROM vault_items WHERE name = ? AND workspace_id = ?", (name, ws)).fetchone()
    s = vault.get(c, secret) if it is not None else None
    if s is None or s["item_id"] != it["id"]:
        return f"no version {secret} of {name} here"
    given = c.execute("""SELECT MAX(at) FROM vault_log WHERE secret_id = ? AND machine_id = ? AND action = 'run'
                         AND reported_at IS NULL AND at <= ?""", (s["id"], mid, r.at + CLOCK_SKEW)).fetchone()[0]
    if given is None or r.at > given + KEPT_AT_MOST + CLOCK_SKEW:
        return (f"secret.used at {r.at:.0f}: core didn't give {machine} version {secret} of {name} in the hour before "
                "(a kept seal is used an hour at most)")
    at = min(r.at, now)
    after = " after it was revoked" if it["revoked_at"] is not None and it["revoked_at"] < at else ""
    vault.log(c, "run", secret=s, member_id=robot["id"] if robot else p.member_id, machine=machine,
              detail=f"{owner}, by its node, from the seal it keeps{after}", at=at, reported_at=now)
    return None


@router.get("/node/jobs/{job}/secrets", include_in_schema=False)
def node_job_secrets(job: int, machine: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """A workflow's run step's secrets, for its job alone (FLOW-37): this machine's seal of each item the job names,
    newest version, in the job's order; only the node's key opens them, each with its version's `secret` id. All of it
    is checked again now, not only when the job was queued: the node's token is bound to `machine`, the job is a
    workflow.run for this machine, running and taken by this node, a run still open waits on it, and the robot that run
    acts as may use each item here (workflow_runs.script_seals: a grant revoked since fails it). One refusal is a 403
    naming it, and the node never starts the script. Each open is in the item's log as the robot's."""
    from .. import vault, workflow_runs

    machine = sessions.clean_machine(machine)
    if not machine:
        raise ApiError(400, "invalid_request", "machine")
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    ws = audit.workspace_of(c, p.member_id)
    r = c.execute(f"{JOBS} WHERE id = ? AND workspace_id = ?", (job, ws)).fetchone()   # machine by name
    if r is None or r["kind"] != workflow_runs.RUN_KIND:
        raise not_found("job")
    if r["machine"] != machine or node_binding.machine_of(c, p.token_id) != machine:
        raise ApiError(403, "forbidden", f"job {job} is for {r['machine']}'s node, not this one")
    if r["status"] != "running" or r["claimed_by"] != p.name:
        raise ApiError(409, "conflict", f"job {job} isn't running on this node")
    run = c.execute("""SELECT r.* FROM workflow_waits w JOIN workflow_runs r ON r.id = w.run_id
                       JOIN workflows f ON f.id = r.workflow_id
                       WHERE w.job = ? AND f.workspace_id = ? AND r.state IN ('queued', 'running', 'waiting')""",
                    (job, ws)).fetchone()
    if run is None or run["acts_as"] != r["member_id"]:
        raise ApiError(403, "forbidden", f"no run of a workflow is waiting on job {job}")
    params = core_db.loads(r["params"], {}) or {}
    names = [n for n in params.get("secrets") or [] if isinstance(n, str)]
    seals = workflow_runs.script_seals(c, ws, r["member_id"], machine, names)
    if isinstance(seals, str):
        raise ApiError(403, "forbidden", seals)
    with core_db.transaction(c):
        for s in seals:
            vault.log(c, "run", secret=vault.get(c, s["secret"]), member_id=r["member_id"], machine=machine,
                      detail=f"{params.get('workflow')}'s run step {params.get('node')} (job {job}), by its node")
    return {"secrets": seals}


# ---------------------------------------------------------------- an extension's account, signed in (MB-216)

def sign_in_out(c: sqlite3.Connection, s) -> ExtensionSignInOut:
    """An account's sign-in (MB-216), as POST …/extensions/{ext}/sign-in (extensions.py) and the routes
    below answer."""
    return ExtensionSignInOut(id=encode("sign_in", s["id"]), job=encode("job", s["start_request"]),
                              **sign_ins.state(c, s))


def _my_sign_in(c: sqlite3.Connection, w: Workspace, p, sign_in: str):
    s = sign_ins.row(c, decode("sign_in", sign_in))
    if s is None or s["workspace_id"] != w.id or s["member_id"] != p.member_id:
        raise not_found("sign-in")
    return s


def sign_in_error(e: sign_ins.SignInError) -> ApiError:
    return ApiError(e.status, {400: "invalid_request", 403: "forbidden", 409: "conflict"}[e.status], str(e))


@router.get("/workspaces/{ws}/sign-ins/{sign_in}", response_model=ExtensionSignInOut, tags=["secrets"])
def get_sign_in(sign_in: str, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Where a sign-in you started is: starting, code (open `url`), storing, done or failed. An MCP server's (MB-1056:
    sgn_N names either kind) is waiting, storing, done or failed."""
    n = decode("sign_in", sign_in)
    if sign_ins.row(c, n) is None and (got := sign_in_cards.load(c, w.id, [n]).get(str(n))) is not None \
            and got["person"] == p.member_id:
        job = c.execute("SELECT request_id FROM oauth_states WHERE id = ?", (n,)).fetchone()[0]
        return ExtensionSignInOut(id=encode("sign_in", n), job=encode("job", job) if job else None,
                                  state={"finishing": "storing", "expired": "failed"}.get(got["state"], got["state"]),
                                  waits=got["state"] == "waiting",
                                  error=got["error"] or ("It expired." if got["state"] == "expired" else None))
    return sign_in_out(c, _my_sign_in(c, w, p, sign_in))


@router.post("/workspaces/{ws}/sign-ins/{sign_in}/code", response_model=ExtensionSignInOut, tags=["secrets"])
def sign_in_code(sign_in: str, body: ExtensionSignInCode, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn)):
    """The code the sign-in page showed. Core keeps it in memory for 5 minutes, for that machine's node
    only, which turns it into the value and stores it."""
    person_in_app(p)
    s = _my_sign_in(c, w, p, sign_in)
    try:
        with core_db.transaction(c):
            sign_ins.give_code(c, s, body.code)
    except sign_ins.SignInError as e:
        raise sign_in_error(e) from None
    return sign_in_out(c, sign_ins.row(c, s["id"]))


def finish_sign_in(token: str, w: Workspace, p, c: sqlite3.Connection) -> tuple[int, int | None]:
    """A sign-in that came back by redirect, finished by its person in their app (MB-820): the token the callback page
    gave that browser, once. (the node's job that finishes it, the account sign-in's number or None for an MCP
    server's). Anyone but the sign-in's person is refused, and the code is dropped either way."""
    if p.token_kind != "app" or p.kind != "human":
        raise ApiError(403, "forbidden", "a person finishes a sign-in in the Pointman app")
    held = finishes.take(token)
    if held is None:
        raise ApiError(404, "not_found", "This sign-in link has been used or has expired. Start it again from Pointman.")
    refused = None
    with core_db.transaction(c):
        if held.kind == finishes.ACCOUNT:
            s = sign_ins.row(c, held.key)
            if s is None or s["workspace_id"] != w.id:
                raise not_found("sign-in")
            rid, refused = sign_ins.finish(c, s, held.code, p.member_id)
            sid, what = s["id"], f"sgn_{s['id']}"
        else:
            sid, what = None, oauth.item_name(held.extension, held.person)
            try:
                rid = oauth.finish(c, held.key, held.code, held.iss, p.member_id)["request_id"]
            except oauth.OAuthError as e:
                refused = str(e)
        if refused and held.person != p.handle:
            # someone consented to another person's sign-in link: the attack MB-820 stops, for James to see
            audit.by(c, p, "sign_in.finish_refused", what, {"whose": held.person, "tried": p.handle,
                                                            "extension": held.extension, "label": held.label},
                     workspace_id=w.id)
    if refused:
        raise ApiError(403 if held.person != p.handle else 409, "forbidden" if held.person != p.handle else "conflict",
                       refused)
    return rid, sid


def check_sign_in(h: str, w: Workspace, p, c: sqlite3.Connection) -> None:
    """A go link the app is about to open (MB-832): one of the caller's own waiting sign-ins, else one 404 that never
    says whose or why, so a hash tells nobody whose sign-in it is."""
    if p.token_kind != "app" or p.kind != "human":
        raise ApiError(403, "forbidden", "a person opens a sign-in in the Pointman app")
    if not (sign_ins.waiting_for(c, h, p.member_id, w.id) or oauth.waiting_for(c, h, p.member_id)):
        raise ApiError(404, "not_found", "You can't open this sign-in link. It may be someone else's, or used, or "
                                         "expired. Start your own sign-in from Pointman.")


def open_sign_in(h: str, w: Workspace, p, c: sqlite3.Connection) -> tuple[str, str | None]:
    """A one-time key for one of the caller's own waiting sign-ins (MB-1051), for its go link opened in their own
    browser: the same 404 as CheckSignIn for any other. And the address its callback comes to (the provider page's
    redirect_uri), so go's cookie is set where the callback reads it; None through Pointman's shared client, whose
    callback sends the browser on to this core's own address."""
    check_sign_in(h, w, p, c)
    back = parse_qs(urlsplit(sign_ins.page(c, h) or oauth.page(c, h) or "").query).get("redirect_uri", [""])[0]
    ours = back.endswith("/oauth/callback") and urlsplit(back).scheme in ("https", "http")
    return finishes.open_key(h), back.removesuffix("/oauth/callback") if ours else None


def finish_in_browser(c: sqlite3.Connection, held: finishes.Held) -> dict:
    """A sign-in that came back to the browser its go key was used in (MB-1051), finished as its own person, inside the
    caller's transaction: what FinishSignIn does, with no one else to refuse. {job, extension, label, machine, agent}"""
    if held.kind == finishes.ACCOUNT:
        s = sign_ins.row(c, held.key)
        rid, refused = sign_ins.finish(c, s, held.code, s["member_id"])
        if refused:
            raise sign_ins.SignInError(409, refused)
        return {"job": rid, "extension": s["ext"], "label": s["label"] or None, "machine": s["machine"], "agent": None}
    got = oauth.finish(c, held.key, held.code, held.iss, oauth.person_id(c, held.key))
    return {"job": got["request_id"], "extension": got["extension"], "label": None, "machine": got["machine"],
            "agent": got.get("agent")}


def finished_sign_in(c: sqlite3.Connection, rid: int, sid: int | None) -> ExtensionSignInOut:
    """Where a finished sign-in is: an account's from its jobs; an MCP server's from its node's job alone."""
    if sid is not None:
        return sign_in_out(c, sign_ins.row(c, sid))
    r = c.execute("SELECT status, message FROM requests WHERE id = ?", (rid,)).fetchone()
    word = {"done": "done", "failed": "failed", "cancelled": "failed"}.get(r["status"], "storing")
    return ExtensionSignInOut(state=word, job=encode("job", rid),
                              error=(r["message"] or r["status"])[:300] if word == "failed" else None)


def _node_sign_in(c: sqlite3.Connection, p, sign_in: str, machine: str | None = None):
    """A sign-in on the machine this node's token speaks for."""
    s = sign_ins.row(c, decode("sign_in", sign_in))
    if s is None:
        raise not_found("sign-in")
    try:
        node_binding.check(c, p, s["machine"])
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    if machine is not None and sessions.clean_machine(machine) != s["machine"]:
        raise ApiError(403, "forbidden", f"that sign-in is {s['machine']}'s")
    return s


@router.get("/node/sign-ins/{sign_in}/code", include_in_schema=False)
def node_sign_in_code(sign_in: str, machine: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """The pasted code, once, to the sign-in's own node, within 5 minutes of the person sending it."""
    s = _node_sign_in(c, p, sign_in, machine)
    code = sign_ins.take_code(s)
    if code is None:
        raise not_found("code")
    return {"code": code}


@router.post("/node/secrets", response_model=SecretMade, status_code=201, include_in_schema=False)
def node_store_secret(body: NodeSecret, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """The sign-in's one new version of its item (MB-216), made by its node while it stores the value:
    the person's, sealed to every approved machine; the node seals it and sends the copies to PUT
    …/node/secrets/{id}/seals."""
    s = _node_sign_in(c, p, body.sign_in)
    try:
        with core_db.transaction(c):
            sid = sign_ins.store(c, s, body.name, s["machine"])
    except sign_ins.SignInError as e:
        raise sign_in_error(e) from None
    except board.BoardError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    v = vault.get(c, sid)
    keys = vault.machine_keys(c, vault.machines(c, v))
    return SecretMade(id=encode("secret", sid), item=v["item"], version=v["version"],
                      seal_to=[SealTarget(machine=m, key=k) for m, k in sorted(keys.items())])


SIGNIN_ITEM = re.compile(r"^[a-z][a-z0-9_]{1,31}\.signin(\.[1-9][0-9]?)?$")     # antigravity.signin, a 2nd file's .signin.1


def _signin_machine(c: sqlite3.Connection, p, machine: str) -> str:
    """The machine this node's token speaks for, strictly: a node shares only its own machine's sign-in."""
    machine = sessions.clean_machine(machine)
    if not machine or node_binding.machine_of(c, p.token_id) != machine:
        raise ApiError(403, "forbidden", f"this node's token doesn't speak for {machine or 'that machine'}")
    return machine


@router.post("/node/signins", response_model=SecretMade, status_code=201, include_in_schema=False)
def node_store_signin(body: NodeHarnessSignIn, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """A harness's sign-in file, changed in its machine's home, as the next version of `<harness>.signin` (AGC-93):
    so a person signs in once, on any machine, and every node the harness is on uses it. The name is made here, never
    given: a node stores only a harness's sign-in item, of a harness its manifest says has that file, installed on the
    node's own machine. It's the machine owner's item, as if they had stored it, sealed to this machine and every
    other the harness is on; the node seals it and sends the copies to PUT …/node/signins/{id}/seals."""
    machine = _signin_machine(c, p, body.machine)
    machine, ws = _for_extension(c, p, machine, body.harness)
    entry = extension_releases.catalogue(c, workspace_id=ws).get(body.harness)
    harness = entry.manifest.harness if entry is not None else None
    if harness is None or harness.sign_in is None or body.file >= len(harness.sign_in.files):
        raise ApiError(403, "forbidden", f"{body.harness} has no sign-in file {body.file} to share")
    owner = person_config.owner_of(c, machine)
    if owner is None or owner not in approvals.owners(c, ws):
        raise ApiError(403, "forbidden", f"{machine} has no owner core knows, to store it as")
    name = f"{body.harness}.signin" + (f".{body.file}" if body.file else "")
    it = vault.item(c, name)
    if it is not None and it["revoked_at"] is not None and it["created_by"] == owner:
        # their no holds: a node storing it again would undo the revoke. They share it again themselves:
        raise ApiError(403, "forbidden", f"{name} was revoked by its owner: they share it again with "
                       f"`pointman secrets add {name} --file <the file>`")
    try:
        with core_db.transaction(c):
            sid = vault.store(c, name=name, member_id=owner, machine=machine, grant=[], hours=None,
                              note=f"{body.harness}'s sign-in, shared by its nodes", channel_id=None, text="")
            c.execute("UPDATE vault_items SET workspace_id = ? WHERE name = ?", (ws, name))
            v = vault.get(c, sid)
            audit.record(c, owner, "secret.store", name, {"via": f"node {machine}", "harness": body.harness,
                                                          "version": v["version"]}, workspace_id=ws)
    except board.BoardError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    keys = vault.machine_keys(c, vault.machines(c, v))
    return SecretMade(id=encode("secret", sid), item=name, version=v["version"],
                      seal_to=[SealTarget(machine=m, key=k) for m, k in sorted(keys.items())])


def _signin_info(c: sqlite3.Connection, item: str) -> dict:
    """What a sign-in item holds: its harness's file, named as in its manifest (the node seals the whole file)."""
    harness, _, n = item.partition(".signin")
    it = vault.item(c, item)
    entry = extension_releases.catalogue(c, workspace_id=it["workspace_id"] if it else None).get(harness)
    sign_in = entry.manifest.harness.sign_in if entry and entry.manifest.harness else None
    files = sign_in.files if sign_in else []
    i = int(n[1:]) if n else 0
    return {"kind": "file", "name": files[i].rsplit("/", 1)[-1] if i < len(files) else item}


@router.put("/node/signins/{secret}/seals", include_in_schema=False)
def node_store_signin_seals(secret: str, body: Seals, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """The sealed copies of a harness's sign-in version, from the node that stored it: kept, and it goes live. Once."""
    v = vault.get(c, decode("secret", secret))
    if v is None or not v["item"] or not SIGNIN_ITEM.fullmatch(v["item"]):
        raise not_found("secret")
    machine = _signin_machine(c, p, v["machine"] or "")
    if v["status"] != "reading":
        raise ApiError(409, "conflict", "it's sealed already")
    try:
        with core_db.transaction(c):
            vault.ready(c, v["id"], {x.machine: x.sealed for x in body.seals}, _signin_info(c, v["item"]))
            vault.log(c, "stored", secret=vault.get(c, v["id"]), member_id=v["shared_by"], machine=machine,
                      detail=f"{machine}'s sign-in, sealed by its node")
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return {"item": v["item"], "version": v["version"]}


@router.put("/node/secrets/{secret}/seals", include_in_schema=False)
def node_store_seals(secret: str, body: Seals, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """The sealed copies of a sign-in's version, from its node: kept, and the version goes live. Once."""
    sid = decode("secret", secret)
    s = sign_ins.made_by(c, sid)
    v = vault.get(c, sid)
    if s is None or v is None:
        raise not_found("secret")
    _node_sign_in(c, p, encode("sign_in", s["id"]))
    if v["status"] != "reading":
        raise ApiError(409, "conflict", "it's sealed already")
    try:
        with core_db.transaction(c):
            vault.ready(c, sid, {x.machine: x.sealed for x in body.seals}, {"kind": "value", "name": v["item"]})
            vault.log(c, "stored", secret=vault.get(c, sid), member_id=s["member_id"], machine=s["machine"],
                      detail=f"sealed by {s['machine']}'s node, signed in (sgn_{s['id']})")
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return {"item": v["item"], "version": v["version"]}
