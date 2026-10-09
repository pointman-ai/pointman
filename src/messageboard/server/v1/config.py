"""/v1 settings (MB-364/365; James, thread 4841 [5626]): a person's app settings as dotted keys, the same on
every device of theirs, and the schema that says what each key takes. A node keeps ~/.config/pointman/app.toml
in step as the person who approved its machine's key (pm-cli's MB-366)."""

from __future__ import annotations

import asyncio
import sqlite3

from fastapi import APIRouter, Depends, Request

from .. import node_binding, person_config
from .common import ApiError, caller, conn, iso, person
from .health import node
from .models import ConfigIn, ConfigOut, ConfigSchemaOut

router = APIRouter()


def config_out(cfg: dict) -> ConfigOut:
    return ConfigOut(**{**cfg, "updated_at": iso(cfg["updated_at"]) if cfg["updated_at"] else None})


@router.get("/config/schema", response_model=ConfigSchemaOut, tags=["config"])
def config_schema(p=Depends(caller)):
    """Every setting: what it takes, its default, and what it does. Any token: a node renders app.toml
    from it, the CLI checks `set` against it."""
    return ConfigSchemaOut(keys=person_config.schema())


@router.get("/me/config", response_model=ConfigOut, tags=["config"])
def get_config(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your settings, every key with its default filled in where you set none."""
    return config_out(person_config.get(c, p.member_id))


async def save(request: Request, c, member_id: int, body: ConfigIn, by: int) -> ConfigOut:
    """Save, then tell the nodes of the machines this person approved (they write app.toml)."""
    try:
        cfg = await asyncio.to_thread(person_config.save, c, member_id, body.version, body.values, by)
    except person_config.Refused as e:
        if e.status == 409:
            current = config_out(await asyncio.to_thread(person_config.get, c, member_id)).model_dump()
            raise ApiError(409, "conflict", e.message, more={"current": current}) from None
        raise ApiError(400, "invalid_request", e.message) from None
    machines = set(await asyncio.to_thread(person_config.machines_of, c, member_id))
    frame = {"t": "config", "version": cfg["version"]}
    for n in list(request.app.state.ctx.streams.nodes.values()):
        if n.machine in machines and n.send is not None:
            try:
                await n.send(frame)
            except Exception:  # noqa: BLE001 - a node that's gone reads them when it's back
                pass
    return config_out(cfg)


@router.put("/me/config", response_model=ConfigOut, tags=["config"])
async def put_config(body: ConfigIn, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Change some of your settings, with the version you read: 409 with `current` if another device of
    yours changed them since; 400 for a key there's no such setting for, or a value it doesn't take. Your
    apps get `config.updated`."""
    return await save(request, c, p.member_id, body, p.member_id)


def owner(c, p) -> int:
    """Whose settings and themes this node keeps: its machine's person (person_config.owner_of), and only for
    the node token that sent that machine's key. A token binds to whichever machine name it says first, so
    another one saying the same name speaks for nobody (MB-382's review, thread 5827 [6370])."""
    machine = node_binding.machine_of(c, p.token_id)
    key = c.execute("SELECT token_name FROM machine_keys WHERE machine = ?", (machine,)).fetchone() if machine else None
    if key is not None and key["token_name"] != p.name:
        raise ApiError(403, "forbidden", f"{machine}'s key came with another node's token, so only that node "
                                         "keeps its person's settings")
    who = person_config.owner_of(c, machine) if key is not None else None
    if who is None:
        raise ApiError(404, "not_found", "nobody has approved this machine's key yet, so it keeps no one's settings")
    return who


@router.get("/node/config", response_model=ConfigOut, include_in_schema=False)
def node_get_config(p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """The settings of the person who approved this machine's key, for its app.toml."""
    return config_out(person_config.get(c, owner(c, p)))


@router.put("/node/config", response_model=ConfigOut, include_in_schema=False)
async def node_put_config(body: ConfigIn, request: Request, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """An edit of app.toml on this machine, as the person who approved its key."""
    who = await asyncio.to_thread(owner, c, p)
    return await save(request, c, who, body, who)
