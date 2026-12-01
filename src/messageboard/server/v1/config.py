"""/v1 settings (MB-364/365; James, thread 4841 [5626]): a person's app settings as dotted keys, the same on
every device of theirs. Core stores `app.*` values as they come (James, thread 649 [7053]); what each setting
takes and its default ship with the clients (settings/app.toml, keys/keys.toml). A node keeps
~/.config/pointman/app.toml in step as the person who approved its machine's key (pm-cli's MB-366)."""

from __future__ import annotations

import asyncio
import sqlite3

from fastapi import APIRouter, Depends, Query, Request

from .. import db, node_binding, person_config
from .common import ApiError, conn, iso, person
from .health import node
from .models import ConfigIn, ConfigOut

router = APIRouter()


def config_out(cfg: dict) -> ConfigOut:
    return ConfigOut(**{**cfg, "updated_at": iso(cfg["updated_at"]) if cfg["updated_at"] else None})


def read(c, member_id: int, device: str | None, on: str | None, layers: bool) -> ConfigOut:
    try:
        return config_out(person_config.get(c, member_id, device=device, on=on, layers=layers))
    except person_config.Refused as e:
        raise ApiError(400, "invalid_request", e.message) from None


@router.get("/me/config", response_model=ConfigOut, tags=["config"])
def get_config(p=Depends(person), c: sqlite3.Connection = Depends(conn),
               on: str | None = Query(None, description="a device's or group's view (the CLI's `--on`)"),
               layers: bool = Query(False, description="every layer as kept too, and your devices")):
    """Your settings as this device ends up with them: app.toml, its kind's group, the groups that hold it and
    its own file, a later one winning, each key with the file it came from (the apps and the CLI know every
    setting's default)."""
    return read(c, p.member_id, person_config.device_of(c, p.member_id, p.token_id), on, layers)


async def save(request: Request, c, member_id: int, body: ConfigIn, by: int, device: str | None) -> ConfigOut:
    """Save on the layer `body.on`, then tell the nodes of the machines this person approved (they write the
    files). The answer is `device`'s view."""
    try:
        cfg = await asyncio.to_thread(person_config.save, c, member_id, body.version, body.values, by,
                                      on=body.on, device=device)
    except person_config.Refused as e:
        if e.status == 409:
            current = config_out(await asyncio.to_thread(person_config.get, c, member_id, device=device)
                                 ).model_dump(by_alias=True)
            raise ApiError(409, "conflict", e.message, more={"current": current}) from None
        raise ApiError(400, "invalid_request", e.message) from None
    nodes = [n for n in list(request.app.state.ctx.streams.nodes.values()) if n.send is not None and n.machine]
    theirs = await asyncio.to_thread(person_config.nodes_of, c, member_id, {(n.machine, n.token_name) for n in nodes})
    frame = {"t": "config", "version": cfg["version"]}
    for n in nodes:
        if (n.machine, n.token_name) in theirs:
            try:
                await n.send(frame)
            except Exception:  # noqa: BLE001 - a node that's gone reads them when it's back
                pass
    return config_out(cfg)


@router.put("/me/config", response_model=ConfigOut, tags=["config"])
async def put_config(body: ConfigIn, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Change some of your settings, with the version you read: 409 with `current` if another device of
    yours changed them since; 400 for a key that isn't an `app.*` name, or a value too big or of no kind
    core keeps. Core doesn't know the settings: the clients check a value before they send it. Your apps
    get `config.updated`, each with its own view."""
    device = await asyncio.to_thread(person_config.device_of, c, p.member_id, p.token_id)
    return await save(request, c, p.member_id, body, p.member_id, device)


def owner(c, p) -> int:
    """Whose settings and themes this node keeps: its machine's person (person_config.owner_of), and only for
    the node token whose key for that machine a person approved (person_config.speaker). On a core on its own
    Postgres, beside its node, a machine nobody has approved yet keeps its owner's too: approving needs a paired
    device, and a board on one machine may have none (MB-1010)."""
    machine = node_binding.machine_of(c, p.token_id)
    speaker = person_config.speaker(c, machine)
    if speaker is not None and speaker != p.name:
        raise ApiError(403, "forbidden", f"{machine}'s approved key came with another node's token, so only that "
                                         "node keeps its person's settings")
    who = person_config.owner_of(c, machine) if speaker is not None or (machine and db.embedded()) else None
    if who is None:
        raise ApiError(404, "not_found", "nobody has approved this machine's key yet, so it keeps no one's settings")
    return who


@router.get("/node/config", response_model=ConfigOut, include_in_schema=False)
def node_get_config(p=Depends(node), c: sqlite3.Connection = Depends(conn), on: str | None = None,
                    layers: bool = False):
    """The settings of the person who approved this machine's key, for its files: app.toml's view, `?on=` a
    device's or group's, `?layers=1` every layer as kept."""
    return read(c, owner(c, p), None, on, layers)


@router.put("/node/config", response_model=ConfigOut, include_in_schema=False)
async def node_put_config(body: ConfigIn, request: Request, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """An edit of app.toml, or of a group's or device's file (`on`), on this machine, as the person who
    approved its key."""
    who = await asyncio.to_thread(owner, c, p)
    return await save(request, c, who, body, who, None)
