"""The vault in a workspace, for people and agents: names, versions, who may use each, the machines
that hold it, and every use. Never a value: values are sealed to approved machines' keys, and only a
node opens one (vault.py, docs/dev/vault.md).

People see every item in the workspace; an agent, only those it may use. Revoking an item, or
taking someone off its list, is for whoever stored it or the workspace's owners and admins, through
an app (a person), and both are audited.
"""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query

from .. import audit, board, vault
from .. import db as core_db
from .common import ApiError, Workspace, conn, iso, not_found, workspace
from .conversations import actor
from .models import SecretLogOut, SecretOut, SecretVersionOut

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
