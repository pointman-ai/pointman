"""Panes and layouts on /v1 (panes.py, docs/dev/panes.md; MB-339): a person opens an extension's pane,
which a node fills, and keeps a layout per workspace on each device (or one shared by the devices that share). A pane's frames go on the
stream (stream.py), never here. Agents drive a person's panes through their own tools (MB-344)."""

from __future__ import annotations

import json
import sqlite3
import time

from fastapi import APIRouter, Depends, Request, Response

from .. import answer, audit, devices, ext_commands, extension_releases, names, pairing, pane_agents, panes, terminals
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, not_found, person, workspace
from .models import LayoutIn, LayoutOut, NewPane, PaneControlIn, PaneDevice, PaneOut, PaneSnapshot

router = APIRouter()


def refused(e: panes.Refused) -> ApiError:
    return ApiError(e.status, e.code, e.message)


def snapshot_out(snap: dict | None) -> PaneSnapshot | None:
    if snap is None:
        return None
    content = snap["content"] or {}
    return PaneSnapshot(format=snap["format"], title=snap["title"], as_of=iso(snap["as_of"]),
                        blocks=content.get("blocks"), board=content.get("board"))


def pane_out(r, live: panes.Live | None, snap: dict | None = None, opened_by: str | None = None) -> PaneOut:
    if r["closed_at"] is not None:
        state = "closed"
    else:
        state = "away" if live is not None and live.away is not None else \
            "open" if live is not None and live.format else "opening"     # away: its node is to claim it again
    return PaneOut(id=encode("pane", r["id"]), extension=r["extension"], open=r["pane"], machine=r["machine"],
                   state=state, format=(live.format if live else None) or r["format"],
                   title=(live.title if live else None) or r["title"], opened_by=opened_by,
                   opened_at=iso(r["opened_at"]), closed_at=iso(r["closed_at"]), close_reason=r["close_reason"],
                   snapshot=snapshot_out(snap))


def mine(c: sqlite3.Connection, w: Workspace, p, pane: str):
    row = c.execute(f"{names.PANES} WHERE id = ? AND workspace_id = ? AND member_id = ?",
                    (decode("pane", pane), w.id, p.member_id)).fetchone()
    if row is None:
        raise not_found("pane")
    return row


def declared(request: Request, c: sqlite3.Connection, w: Workspace, extension: str, pane: str):
    """A pane as its manifest in the workspace's catalogue declares it (its format, its machines); None when core
    doesn't know that pane (an extension a node runs from a folder of its own)."""
    got = extension_releases.manifests(getattr(request.app.state.ctx, "registry", None), c, workspace_id=w.id)
    m = got.get(extension)
    return next((x for x in m[0].panes if x.id == pane), None) if m else None


def direct_open(c: sqlite3.Connection, w: Workspace, p, body: NewPane, target: dict, decl) -> dict | None:
    """A video or call pane's key, open id and signature (docs/dev/video.md, call.md), checked as a terminal open's
    are: what pane.open passes on, with the device that signed for the audit and the format its catalogue says.
    None for any other pane, which takes none of them. A pane the catalogue doesn't know is a direct-only one
    when its open brings a key (format None: its node's `opened` says which)."""
    fmt = decl.format if decl else None
    if fmt not in panes.DIRECT_ONLY and (fmt is not None or body.sealed_key is None):
        if body.sealed_key is not None or body.open_id is not None or body.signed is not None:
            why = f"{body.extension}'s {body.open} is a {fmt} pane" if fmt else "which opens with its sealed_key"
            raise ApiError(422, "invalid_request", f"sealed_key, open_id and signed: a video or call pane's only ({why})")
        return None
    kind = f"a {fmt or 'video or call'} pane"
    if not body.machine:
        raise ApiError(422, "invalid_request", f"machine: {kind}'s key is sealed to one machine: name it")
    if body.sealed_key is None or not terminals.sealed_key_ok(body.sealed_key):
        raise ApiError(422, "invalid_request", f"sealed_key: {kind}'s key, 32 bytes sealed to the machine's key "
                                               "(base64 of 92 bytes)")
    if body.signed is None or not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", f"{kind} opens only from an app paired as a device, signed by its "
                                         "device key (signed)")
    if body.open_id is None:
        raise ApiError(422, "invalid_request", "open_id: a signed open names one")
    expected = {"op": panes.OPEN_KIND, "ws": encode("workspace", w.id), "machine": body.machine,
                "extension": body.extension, "open": body.open, "target": target, "open_id": body.open_id,
                "sealed_key_sha256": devices.sealed_key_sha256(body.sealed_key)}
    try:
        device = devices.check(c, p.member_id, body.signed, expected)
    except devices.Refused as e:
        raise ApiError(403, "forbidden", e.message) from None
    return {"sealed_key": body.sealed_key, "open_id": body.open_id, "signed": body.signed.model_dump(),
            "device": device, "format": fmt}


@router.post("/workspaces/{ws}/panes", response_model=PaneOut, status_code=201, tags=["panes"])
def open_pane(body: NewPane, request: Request, w: Workspace = Depends(workspace), p=Depends(person),
              c: sqlite3.Connection = Depends(conn)):
    """Open an extension's pane on a machine whose node runs it. Its frames then go on the stream with the
    id this answers. `snapshot` is what it last showed you, so the app draws it at once while the node
    sends the live content. With no node running the extension now: `away`, with that snapshot and no id
    (409 when there's none either). A video or call pane (docs/dev/video.md, call.md) has no snapshot: it opens
    from a device's app on the machine it names, with `sealed_key` (422 without), `open_id` and `signed` (403
    without a signature that checks); any other pane with a `sealed_key` is 422. A pane its manifest says opens on
    every node (`machines = "all"`, EXT-65) opens on each when no machine is named, as a group (open_group); naming
    one opens just that one."""
    streams = request.app.state.ctx.streams
    try:
        target, context = panes.checked_target(body.target), panes.clean_context(body.context)
    except panes.Refused as e:
        raise refused(e) from None
    decl = declared(request, c, w, body.extension, body.open)
    sealed = direct_open(c, w, p, body, target, decl)
    each = decl is not None and decl.machines == "all"      # a view of each machine's, its snapshot that machine's
    if each and not body.machine:
        return open_group(request, c, w, p, body, target, context)
    key = panes.key_of(body.extension, body.open, target, body.machine if each else None)
    snap = None if sealed else panes.snapshot(c, p.member_id, key)
    machine = panes.pick_machine(streams, w.id, body.extension, body.machine)
    if machine is None:
        if snap is None:
            where = f"{body.machine}'s node doesn't" if body.machine else "no node on the stream"
            raise ApiError(409, "conflict", f"{where} run {body.extension} with panes now")
        return PaneOut(extension=body.extension, open=body.open, machine=body.machine, state="away",
                       format=snap["format"], title=snap["title"], snapshot=snapshot_out(snap))
    try:
        pid, rid, at = panes.open_pane(c, p=p, workspace_id=w.id, machine=machine, extension=body.extension,
                                       pane=body.open, target=target, context=context, sealed=sealed, each=each)
    except panes.Refused as e:
        raise refused(e) from None
    streams.panes.add(pid, p.member_id, machine, rid, key, token_id=p.token_id, extension=body.extension,
                      pane=body.open, person=p.handle, direct_only=sealed is not None,
                      expects=sealed["format"] if sealed else None)
    return PaneOut(id=encode("pane", pid), extension=body.extension, open=body.open, machine=machine, state="opening",
                   format=(sealed["format"] or panes.VIDEO) if sealed else snap["format"] if snap else None,
                   title=snap["title"] if snap else None, opened_at=iso(at), snapshot=snapshot_out(snap))


def open_group(request: Request, c: sqlite3.Connection, w: Workspace, p, body: NewPane, target: dict,
               context: dict) -> PaneOut:
    """A pane that opens on every node (EXT-65), opened with no machine named: on each machine whose node runs the
    extension now, by name, then as `away` on each other one last reported with it (node health) that has a
    snapshot of it. Each is an ordinary pane, with its own frames, inputs and close. The first answers as one pane
    would, and `group` has them all, the first too; 409 when there's none to show."""
    streams = request.app.state.ctx.streams
    live = panes.running(streams, w.id, body.extension)
    keys = {m: panes.key_of(body.extension, body.open, target, m)
            for m in [*live, *ext_commands.machines_with(c, w.id, body.extension)]}
    snaps = {m: panes.snapshot(c, p.member_id, key) for m, key in keys.items()}
    group = []
    if live:
        try:
            opened = panes.open_panes(c, p=p, workspace_id=w.id, machines=live, extension=body.extension,
                                      pane=body.open, target=target, context=context, each=True)
        except panes.Refused as e:
            raise refused(e) from None
        for n, (machine, (pid, rid, at)) in enumerate(zip(live, opened)):
            streams.panes.add(pid, p.member_id, machine, rid, keys[machine], token_id=p.token_id,
                              extension=body.extension, pane=body.open, person=p.handle,
                              group_of=opened[0][0] if n else None)
            snap = snaps[machine]
            group.append(PaneOut(id=encode("pane", pid), extension=body.extension, open=body.open, machine=machine,
                                 state="opening", format=snap["format"] if snap else None,
                                 title=snap["title"] if snap else None, opened_at=iso(at), snapshot=snapshot_out(snap)))
    group += [PaneOut(extension=body.extension, open=body.open, machine=m, state="away", format=snap["format"],
                      title=snap["title"], snapshot=snapshot_out(snap))
              for m, snap in sorted(snaps.items()) if m not in live and snap is not None]
    if not group:
        raise ApiError(409, "conflict", f"no node on the stream runs {body.extension} with panes now")
    return group[0].model_copy(update={"group": group})


@router.get("/workspaces/{ws}/panes", response_model=list[PaneOut], tags=["panes"])
def list_panes(request: Request, w: Workspace = Depends(workspace), p=Depends(person),
               c: sqlite3.Connection = Depends(conn)):
    """Your panes open now, oldest first."""
    live = request.app.state.ctx.streams.panes.live
    rows = c.execute(f"""{names.PANES} WHERE workspace_id = ? AND member_id = ? AND closed_at IS NULL
                        ORDER BY id""", (w.id, p.member_id)).fetchall()
    return [pane_out(r, live.get(r["id"])) for r in rows]


@router.get("/workspaces/{ws}/panes/{pane}", response_model=PaneOut, tags=["panes"])
def get_pane(pane: str, request: Request, w: Workspace = Depends(workspace), p=Depends(person),
             c: sqlite3.Connection = Depends(conn)):
    """One of your panes, with what it last showed."""
    row = mine(c, w, p, pane)
    return pane_out(row, request.app.state.ctx.streams.panes.live.get(row["id"]),
                    panes.snapshot(c, p.member_id, row["key"]))


@router.delete("/workspaces/{ws}/panes/{pane}", status_code=204, tags=["panes"])
async def close_pane(pane: str, request: Request, w: Workspace = Depends(workspace), p=Depends(person),
                     c: sqlite3.Connection = Depends(conn)):
    """Close one of your panes: its node and your apps are told (the same as `pane_ctl close` on the
    stream). A group's first (EXT-65) closes its members still open with it, even when it had closed already."""
    import asyncio

    row = await asyncio.to_thread(mine, c, w, p, pane)
    relay = request.app.state.ctx.streams.panes
    live = relay.live.get(row["id"])
    if live is not None:
        ctl = {"t": "pane_ctl", "id": f"pane_{row['id']}", "op": "close", "reason": "closed"}
        await relay.close(live, "closed", node=ctl, apps={**ctl, "op": "closed"})
    elif row["closed_at"] is None:
        await asyncio.to_thread(panes.record_close, c, row["id"], "closed")
    await relay.close_group(row["id"], p.member_id, "closed")
    return Response(status_code=204)


@router.post("/workspaces/{ws}/panes/{pane}/control", tags=["panes"])
async def control_pane(pane: str, body: PaneControlIn, request: Request, w: Workspace = Depends(workspace),
                       p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Control one of your panes from this device (docs/dev/panes.md, "Remote control"; EXT-58): `signed`, a grant
    one of your devices signed for this pane, for at most an hour; or stop (`signed: null`), from any of your apps.
    Only from an app paired as a device; an agent can't. Its node checks the grant again, and refuses it unless
    Pointman is open on that machine. Then `pane_ctl controlled` tells your apps who controls it, and a
    pane.controlled lets the Mac being controlled show it. Answers `{}` once the node has it."""
    import asyncio

    if not await asyncio.to_thread(pairing.is_device, c, p.token_id):
        raise ApiError(403, "forbidden", "a pane is controlled only from an app paired as a device")
    row = await asyncio.to_thread(mine, c, w, p, pane)
    relay = request.app.state.ctx.streams.panes
    live = relay.live.get(row["id"])
    if live is None:
        raise ApiError(409, "conflict", "that pane isn't open")
    signed = None
    if body.signed is not None:
        expected = {"op": "pane.control", "ws": encode("workspace", w.id), "machine": row["machine"],
                    "extension": row["extension"], "pane": encode("pane", row["id"])}
        try:
            device = await asyncio.to_thread(devices.check, c, p.member_id, body.signed, expected)
        except devices.Refused as e:
            raise ApiError(403, "forbidden", e.message) from None
        data = json.loads(body.signed.payload)
        until = data.get("until")
        if type(until) is not int or not time.time() < until <= data["ts"] + panes.CONTROL_SECONDS:
            raise ApiError(422, "invalid_request", "signed.payload: until, in unix seconds, after now and at most "
                                                   f"{panes.CONTROL_SECONDS // 60} min after ts")
        signed = body.signed.model_dump()
        await asyncio.to_thread(audit.by, c, p, "pane.control", encode("pane", row["id"]),
                                {"machine": row["machine"], "extension": row["extension"], "until": until,
                                 "device": device}, w.id)
    if not await relay.control(live, signed):
        raise ApiError(409, "conflict", f"{row['machine']}'s node isn't holding the pane now")
    return {}


def device_out(d: dict | None) -> PaneDevice | None:
    return PaneDevice(id=encode("device", d["id"]), name=d["name"], shares=d["share_panes"]) if d else None


def layout_out(c: sqlite3.Connection, row, device: dict | None = None) -> LayoutOut:
    if row is None:
        return LayoutOut(version=0, device=device_out(device))
    # (with what a typed answer's Linked takes of them: answer.py)
    from .. import agent_registry
    by = c.execute(f"""SELECT m.id, m.handle, m.name, m.kind, m.avatar_sha,
                             {agent_registry.member_client_columns()},
                             m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?) AS in_workspace
                      FROM members m {agent_registry.member_client_joins()} WHERE m.id = ?""", (row["workspace_id"], row["updated_by"])).fetchone() \
        if row["updated_by"] else None
    answer.members([by] if by else [], row["workspace_id"])
    return LayoutOut(version=row["version"], windows=(core_db.loads(row["layout"], None) or {}).get("windows"),
                     updated_at=iso(row["updated_at"]), updated_by=by["handle"] if by else None,
                     device=device_out(device))


@router.get("/workspaces/{ws}/layout", response_model=LayoutOut, tags=["panes"])
def get_layout(w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """This device's layout in this workspace: which panes, where. Its own, unless it shares (PUT
    /v1/me/devices/{id}); a token with no device reads the shared one."""
    d = panes.device_of(c, p.member_id, p.token_id)
    return layout_out(c, panes.layout_of(c, p.member_id, w.id, d, claim=True), d)


@router.put("/workspaces/{ws}/layout", response_model=LayoutOut, tags=["panes"])
def put_layout(body: LayoutIn, w: Workspace = Depends(workspace), p=Depends(person),
               c: sqlite3.Connection = Depends(conn)):
    """Save this device's layout, with the version you read (0 for none): 409 with the newer one when
    another device sharing it (or an agent of yours) saved since. The other apps that use it get
    `layout.updated`."""
    d = panes.device_of(c, p.member_id, p.token_id)
    try:
        version, at = panes.save_layout(c, member_id=p.member_id, workspace_id=w.id, version=body.version,
                                        layout={"windows": body.windows}, by=p.member_id, device=d)
    except panes.Refused as e:
        if e.status == 409:
            current = layout_out(c, panes.layout_of(c, p.member_id, w.id, d), d).model_dump()
            raise ApiError(409, "conflict", e.message, more={"current": current}) from None
        raise refused(e) from None
    return LayoutOut(version=version, windows=body.windows, updated_at=iso(at), updated_by=p.handle,
                     device=device_out(d))
