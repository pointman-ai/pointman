"""/v1 themes (MB-382; James, thread 5827 [6198]; docs/dev/themes.md § Sync): a person's own theme files, the
same on every device of theirs. A node keeps ~/.config/pointman/themes/ in step as the person who approved its
machine's key, as it does app.toml (v1/config.py)."""

from __future__ import annotations

import asyncio
import sqlite3

from fastapi import APIRouter, Depends, Request

from .. import person_config, themes
from .common import ApiError, conn, iso, person
from .config import owner
from .health import node
from .models import ThemeDeleteIn, ThemeIn, ThemeOut, ThemesOut

router = APIRouter()


def themes_out(t: dict) -> ThemesOut:
    return ThemesOut(person=t["person"], version=t["version"], updated_by=t["updated_by"],
                     updated_at=iso(t["updated_at"]) if t["updated_at"] else None,
                     themes=[ThemeOut(id=x["id"], toml=x["toml"], updated_at=iso(x["updated_at"])) for x in t["themes"]])


async def save(request: Request, c, member_id: int, theme_id: str, version: int, text: str | None,
               by: int) -> ThemesOut:
    """Save (text None: delete), then tell the nodes whose machines keep this person's themes."""
    try:
        got = await asyncio.to_thread(themes.save, c, member_id, version, theme_id, text, by)
    except themes.Refused as e:
        if e.status == 409:
            current = themes_out(await asyncio.to_thread(themes.get, c, member_id)).model_dump()
            raise ApiError(409, "conflict", e.message, more={"current": current}) from None
        if e.status == 404:
            raise ApiError(404, "not_found", e.message) from None
        raise ApiError(400, "invalid_request", e.message,
                       more={"problems": [p.out() for p in e.problems]} if e.problems else None) from None
    if got["version"] != version:       # the same file again changes nothing
        nodes = [n for n in list(request.app.state.ctx.streams.nodes.values()) if n.send is not None]
        theirs = await asyncio.to_thread(person_config.nodes_of, c, member_id,
                                         {(n.machine, n.token_name) for n in nodes if n.machine})
        frame = {"t": "themes", "version": got["version"]}
        for n in nodes:
            if (n.machine, n.token_name) in theirs:
                try:
                    await n.send(frame)
                except Exception:  # noqa: BLE001 - a node that's gone reads them when it's back
                    pass
    return themes_out(got)


@router.get("/me/themes", response_model=ThemesOut, tags=["themes"])
def get_themes(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your own themes, each its whole file. The built-in ones are in the apps (the repo's themes/)."""
    return themes_out(themes.get(c, p.member_id))


@router.put("/me/themes/{theme_id}", response_model=ThemesOut, tags=["themes"])
async def put_theme(theme_id: str, body: ThemeIn, request: Request, p=Depends(person),
                    c: sqlite3.Connection = Depends(conn)):
    """Add or change one of your themes, with the version you read: 409 with `current` if it moved on; 400 for
    a file that isn't a theme (each problem with its key and line), one whose [theme] id isn't `theme_id`, or a
    built-in's id. Your apps get `themes.updated`."""
    return await save(request, c, p.member_id, theme_id, body.version, body.toml, p.member_id)


@router.delete("/me/themes/{theme_id}", response_model=ThemesOut, tags=["themes"])
async def delete_theme(theme_id: str, body: ThemeDeleteIn, request: Request, p=Depends(person),
                       c: sqlite3.Connection = Depends(conn)):
    """Delete one of your themes, with the version you read: 409 with `current` if it moved on."""
    return await save(request, c, p.member_id, theme_id, body.version, None, p.member_id)


@router.get("/node/themes", response_model=ThemesOut, include_in_schema=False)
def node_get_themes(p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """The themes of the person who approved this machine's key, for its ~/.config/pointman/themes/."""
    return themes_out(themes.get(c, owner(c, p)))


@router.put("/node/themes/{theme_id}", response_model=ThemesOut, include_in_schema=False)
async def node_put_theme(theme_id: str, body: ThemeIn, request: Request, p=Depends(node),
                         c: sqlite3.Connection = Depends(conn)):
    """A theme file saved in this machine's folder, as the person who approved its key."""
    who = await asyncio.to_thread(owner, c, p)
    return await save(request, c, who, theme_id, body.version, body.toml, who)


@router.delete("/node/themes/{theme_id}", response_model=ThemesOut, include_in_schema=False)
async def node_delete_theme(theme_id: str, body: ThemeDeleteIn, request: Request, p=Depends(node),
                            c: sqlite3.Connection = Depends(conn)):
    """A theme file taken out of this machine's folder, as the person who approved its key."""
    who = await asyncio.to_thread(owner, c, p)
    return await save(request, c, who, theme_id, body.version, None, who)
