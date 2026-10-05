"""The vault in a workspace, for people and agents: names, versions, who may use each, the machines
that hold it, and every use. Never a value: values are sealed to approved machines' keys, and only a
node opens one (vault.py, docs/dev/vault.md).

People see every item in the workspace; an agent, only those it may use. Revoking an item, or
taking someone off its list, is for whoever stored it or the workspace's owners and admins, through
an app (a person), and both are audited.

A node opens an extension's own items for it (`/v1/node/vault`; MB-106, thread 2255 [2689]): items
named `<extension>.<label>` (like `rota.work`), only for an extension the node reports installed, and
only its own machine's seal. The node passes one on only to an extension whose manifest's `secrets`
patterns match its name.
"""

from __future__ import annotations

import json
import re
import sqlite3

from fastapi import APIRouter, Depends, Query

from .. import audit, board, node_binding, secret_requests, sessions, sign_ins, vault
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, thread_row
from .health import node
from .models import (NewSecret, NodeSecret, SealTarget, Seals, SecretLogOut, SecretMade, SecretOut,
                     SecretVersionOut, ExtensionSignInCode, ExtensionSignInOut, ExtensionSignInStart)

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
    out = [vault.item_out(c, n, log_limit=3) for n in names
           if p.kind == "human" or vault.may_use_item(c, n, p.member_id)]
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
    # where it was added (James, thread 649 [2978]): announced there once it's sealed, as an agent's share is
    root = thread_row(c, w, p, body.thread) if body.thread and not request else None
    if not c.execute("SELECT 1 FROM machine_keys WHERE approved_key IS NOT NULL").fetchone():
        raise ApiError(409, "conflict", "no machine's key is approved yet: approve one (Machines, or "
                                        "`pointman machine approve`) so there's somewhere to seal it")
    try:
        with core_db.transaction(c):
            sid = vault.store(c, name=body.name, member_id=p.member_id, machine=vault.APP, grant=grant,
                              hours=body.expires_hours, note=body.note,
                              channel_id=root["channel_id"] if root else None, thread_id=root["id"] if root else None,
                              title=None, text="")
            c.execute("UPDATE vault_items SET workspace_id = ? WHERE name = ?", (w.id, body.name))
            if request:     # the agent's request it answers (MB-67): an app's version has no announcement post
                c.execute("UPDATE secrets SET message_id = ? WHERE id = ?", (request, sid))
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
            vault.ready(c, sid, {x.machine: x.sealed for x in body.seals}, {"kind": "value", "name": s["item"]})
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


# ---------------------------------------------------------------- an extension's own items, for its node

EXTENSION_ITEM = re.compile(r"^([a-z][a-z0-9_]{1,31})\.[A-Za-z0-9_.-]{1,63}$")    # rota.work: <extension>.<label>


def _for_extension(c: sqlite3.Connection, p, machine: str, ext: str) -> tuple[str, int]:
    """The machine, checked against the node's token, and its workspace, once the node has reported
    the extension installed (node health)."""
    machine = sessions.clean_machine(machine)
    if not machine:
        raise ApiError(400, "invalid_request", "machine")
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    ws = audit.workspace_of(c, p.member_id)
    row = c.execute("SELECT parts FROM node_health WHERE workspace_id = ? AND machine = ?", (ws, machine)).fetchone()
    parts = {x.get("id") for x in json.loads(row["parts"])} if row else set()
    if f"extension/{ext}" not in parts:
        raise ApiError(403, "forbidden", f"{ext} isn't installed on {machine} (as its node last reported)")
    return machine, ws


@router.get("/node/vault", include_in_schema=False)
def node_vault(machine: str, prefix: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> list[dict]:
    """An extension's items this machine holds a seal of (`prefix`: "rota."): their names and newest
    versions, never a value."""
    ext = prefix[:-1] if prefix.endswith(".") else ""
    if not re.fullmatch(r"[a-z][a-z0-9_]{1,31}", ext):
        raise ApiError(400, "invalid_request", 'prefix: an extension\'s id and a dot, like "rota."')
    machine, ws = _for_extension(c, p, machine, ext)
    rows = c.execute("""SELECT i.name, MAX(s.version) AS version FROM vault_items i
                        JOIN secrets s ON s.item = i.name AND s.status = 'ready'
                             AND (s.expires_at IS NULL OR s.expires_at > ?)
                        JOIN secret_seals x ON x.secret_id = s.id AND x.machine = ?
                        WHERE i.workspace_id = ? AND i.revoked_at IS NULL
                        GROUP BY i.name ORDER BY i.name""", (core_db.now(), machine, ws)).fetchall()
    return [{"name": r["name"], "version": r["version"]} for r in rows if r["name"].startswith(prefix)]


@router.get("/node/vault/{name}", include_in_schema=False)
def node_vault_seal(name: str, machine: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """This machine's seal of an extension's item, newest version: only the node's key opens it, with the
    version's `secret` id (the seal is bound to it). Each open is in the item's log."""
    m = EXTENSION_ITEM.match(name)
    if m is None:
        raise ApiError(400, "invalid_request", "name: an extension's item, <extension>.<label> (like rota.work)")
    machine, ws = _for_extension(c, p, machine, m.group(1))
    it = c.execute("SELECT * FROM vault_items WHERE name = ? AND workspace_id = ? AND revoked_at IS NULL",
                   (name, ws)).fetchone()
    cur = vault.current(c, name) if it is not None else None
    sealed = vault.seal_for(c, cur["id"], machine) if cur is not None and not vault.expired(cur) else None
    if sealed is None:
        raise not_found("secret")
    with core_db.transaction(c):
        vault.log(c, "run", secret=cur, member_id=p.member_id, machine=machine, detail=f"{m.group(1)}, by its node")
    return {"name": name, "secret": cur["id"], "version": cur["version"], "sealed": sealed}


# ---------------------------------------------------------------- an extension's account, signed in (MB-216)

def _sign_in_out(c: sqlite3.Connection, s) -> ExtensionSignInOut:
    return ExtensionSignInOut(id=encode("sign_in", s["id"]), **sign_ins.state(c, s))


def _my_sign_in(c: sqlite3.Connection, w: Workspace, p, sign_in: str):
    s = sign_ins.row(c, decode("sign_in", sign_in))
    if s is None or s["workspace_id"] != w.id or s["member_id"] != p.member_id:
        raise not_found("sign-in")
    return s


def _sign_in_error(e: sign_ins.SignInError) -> ApiError:
    return ApiError(e.status, {400: "invalid_request", 403: "forbidden", 409: "conflict"}[e.status], str(e))


@router.post("/workspaces/{ws}/extensions/{ext}/sign-in", response_model=ExtensionSignInOut, status_code=201,
             tags=["secrets"])
def start_sign_in(ext: str, body: ExtensionSignInStart, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    """Sign an extension's account in (MB-216): the machine's node starts the extension's sign-in. Ask
    GET …/sign-ins/{id} until it's `code`, open `url` (on any device), then send what the page shows to
    …/sign-ins/{id}/code. The value goes into the vault as the form's item, sealed, never shown."""
    person_in_app(p)
    if not c.execute("SELECT 1 FROM machine_keys WHERE approved_key IS NOT NULL").fetchone():
        raise ApiError(409, "conflict", "no machine's key is approved yet: approve one (Machines) so the value "
                                        "has somewhere to be sealed")
    try:
        with core_db.transaction(c):
            sid = sign_ins.start(c, w.id, p.member_id, ext, body.form, body.label, sessions.clean_machine(body.machine))
    except sign_ins.SignInError as e:
        raise _sign_in_error(e) from None
    return _sign_in_out(c, sign_ins.row(c, sid))


@router.get("/workspaces/{ws}/sign-ins/{sign_in}", response_model=ExtensionSignInOut, tags=["secrets"])
def get_sign_in(sign_in: str, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Where a sign-in you started is: starting, code (open `url`), storing, done or failed."""
    return _sign_in_out(c, _my_sign_in(c, w, p, sign_in))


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
        raise _sign_in_error(e) from None
    return _sign_in_out(c, sign_ins.row(c, s["id"]))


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
        raise _sign_in_error(e) from None
    except board.BoardError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    v = vault.get(c, sid)
    keys = vault.machine_keys(c, vault.machines(c, v))
    return SecretMade(id=encode("secret", sid), item=v["item"], version=v["version"],
                      seal_to=[SealTarget(machine=m, key=k) for m, k in sorted(keys.items())])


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
