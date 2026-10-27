"""panes_service.proto's PaneService and PaneLayoutService in core (TYPES-5): each call is today's /v1 route underneath
(v1/panes.py), answered as the .proto's messages. A snapshot's blocks are blocks.proto's (typed/blocks.py), a layout's
windows, tabs and splits typed, and each pane in it how to open it, as the apps keep it."""

from __future__ import annotations

from google.protobuf import json_format, struct_pb2

from pointman.v1 import blocks_pb2, common_pb2, ids_pb2, panes_pb2, panes_service_pb2

from ..server import board, db, pane_agents, sessions, terminals
from ..server import panes as relay
from ..server.v1 import panes as v1_panes
from ..server.v1.common import ApiError
from ..server.v1.models import LayoutIn, LayoutOut, NewPane, PaneControlIn
from .blocks import block_pb, handles, plain
from .permissions import signed
from .routes import Call
from .v1bits import checked, handle_of, link, members, paged, stamp, value

Pane, Layout = panes_pb2.Pane, panes_pb2.PaneLayout


def struct(d) -> struct_pb2.Struct:
    return json_format.ParseDict(d, struct_pb2.Struct())


def pane_pb(q, ids) -> panes_pb2.Pane:
    """/v1's PaneOut as a Pane, its snapshot's blocks as Blocks."""
    out = Pane(extension=q.extension, open=q.open, state=value(Pane.State, q.state, "STATE_"),
               format=value(panes_pb2.PaneFormat, q.format, "PANE_FORMAT_"),
               group=[pane_pb(g, ids) for g in q.group or []])
    if q.id:
        out.id.value = q.id
    if q.machine:
        out.machine.value = q.machine
    for name in ("title", "close_reason"):
        if getattr(q, name) is not None:
            setattr(out, name, getattr(q, name))
    for name in ("opened_at", "closed_at"):
        if getattr(q, name):
            getattr(out, name).CopyFrom(stamp(getattr(q, name)))
    if q.opened_by in ids:
        out.opened_by.CopyFrom(ids[q.opened_by])
    if (s := q.snapshot) is not None:
        snap = out.snapshot
        snap.format = value(panes_pb2.PaneFormat, s.format, "PANE_FORMAT_")
        snap.as_of.CopyFrom(stamp(s.as_of))
        if s.title is not None:
            snap.title = s.title
        if relay.typed(s.blocks or []):         # an extension on the typed protocol keeps blocks.proto's (TYPES-9)
            snap.blocks.extend(json_format.ParseDict(b, blocks_pb2.Block(), ignore_unknown_fields=True)
                               for b in s.blocks)
        else:
            snap.blocks.extend(block_pb(b, ids) for b in s.blocks or [])
        if s.board is not None:
            snap.board.CopyFrom(struct(s.board))
    return out


def named(c, panes) -> set[str]:
    """Every handle these panes name: who opened them, and who their snapshots' blocks show."""
    out = set()
    for q in panes:
        out.add(q.opened_by)
        out |= handles(q.snapshot.blocks or []) if q.snapshot else set()
        out |= named(c, q.group or [])
    out.discard(None)
    return out


def panes_pb(c, panes) -> tuple[list[panes_pb2.Pane], common_pb2.Linked]:
    ids, summaries = members(c, named(c, panes))
    return [pane_pb(q, ids) for q in panes], common_pb2.Linked(members=summaries)


def node_pb(n: dict) -> panes_pb2.PaneLayout.Node:
    if "split" in n:
        return Layout.Node(split=Layout.Split(
            axis=Layout.Split.AXIS_H if n["split"] == "h" else Layout.Split.AXIS_V,
            children=[node_pb(k) for k in n.get("children") or []], **({"ratio": n["ratio"]} if n.get("ratio")
                                                                        is not None else {})))
    return Layout.Node(pane=struct(n["pane"]))


def node_dict(n: panes_pb2.PaneLayout.Node) -> dict:
    if n.WhichOneof("kind") == "split":
        s = n.split
        return {"split": "h" if s.axis == Layout.Split.AXIS_H else "v", **({"ratio": s.ratio} if s.HasField("ratio")
                                                                          else {}),
                "children": [node_dict(k) for k in s.children]}
    return {"pane": plain(n.pane)}


def windows_pb(windows) -> list[panes_pb2.PaneLayout.Window]:
    return [Layout.Window(tab=w.get("tab", 0), tabs=[Layout.Tab(root=node_pb(t["root"]),
                                                                **({"title": t["title"]} if t.get("title") is not None
                                                                   else {}))
                                                     for t in w["tabs"]]) for w in windows or []]


def windows_dict(windows) -> list[dict]:
    return [{"tab": w.tab, "tabs": [{**({"title": t.title} if t.HasField("title") else {}), "root": node_dict(t.root)}
                                    for t in w.tabs]} for w in windows]


def layout_pb(c, q: LayoutOut) -> tuple[panes_pb2.PaneLayout, common_pb2.Linked]:
    ids, summaries = members(c, [q.updated_by])
    out = Layout(version=q.version, windows=windows_pb(q.windows))
    if q.updated_at:
        out.updated_at.CopyFrom(stamp(q.updated_at))
    if q.updated_by in ids:
        out.updated_by.CopyFrom(ids[q.updated_by])
    if q.device is not None:
        out.device.CopyFrom(panes_pb2.PaneDevice(id=ids_pb2.DeviceId(value=q.device.id), name=q.device.name,
                                                 shares=q.device.shares))
    return out, common_pb2.Linked(members=summaries)


def context_dict(c, ctx: panes_pb2.PaneContext) -> dict:
    out = {}
    for name in ("thread", "post", "file"):
        if ctx.HasField(name):
            out[name] = getattr(ctx, name).value
    if ctx.HasField("agent"):
        h = handle_of(c, ctx.agent)
        if h is None:
            raise ApiError(404, "not_found", "no such member")
        out["agent"] = "@" + h
    for name in ("item", "path", "line", "end"):
        if ctx.HasField(name):
            out[name] = getattr(ctx, name)
    return out


def CreatePane(req: panes_service_pb2.CreatePaneRequest, x: Call) -> panes_service_pb2.CreatePaneResponse:
    if req.HasField("call"):   # a call's pane (VOICE-16): its own checks (typed/calls.py)
        from .calls import open_pane

        (pane,), linked = panes_pb(x.c, [open_pane(req, x)])
        return link(x, panes_service_pb2.CreatePaneResponse(pane=pane, linked=linked))
    one = lambda name: getattr(req, name) if req.HasField(name) else None   # noqa: E731
    body = checked(NewPane, extension=req.extension, open=req.open, target=plain(req.target),
                   machine=req.machine.value if req.HasField("machine") else None,
                   context=context_dict(x.c, req.context) if req.HasField("context") else None,
                   sealed_key=one("sealed_key"), open_id=one("open_id"),
                   signed=signed(req.signed) if req.HasField("signed") else None)
    (pane,), linked = panes_pb(x.c, [v1_panes.open_pane(body, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, panes_service_pb2.CreatePaneResponse(pane=pane, linked=linked))


def ListPanes(req: panes_service_pb2.ListPanesRequest, x: Call) -> panes_service_pb2.ListPanesResponse:
    some, more = paged(v1_panes.list_panes(x.request, w=x.w, p=x.p, c=x.c), lambda q: q.id, req.page, 50, 200)
    panes, linked = panes_pb(x.c, some)
    out = panes_service_pb2.ListPanesResponse(panes=panes, linked=linked)
    if more:
        out.page.next = more
    return link(x, out)


def GetPane(req: panes_service_pb2.GetPaneRequest, x: Call) -> panes_service_pb2.GetPaneResponse:
    (pane,), linked = panes_pb(x.c, [v1_panes.get_pane(req.pane.value, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, panes_service_pb2.GetPaneResponse(pane=pane, linked=linked))


async def DeletePane(req: panes_service_pb2.DeletePaneRequest, x: Call) -> panes_service_pb2.DeletePaneResponse:
    await v1_panes.close_pane(req.pane.value, x.request, w=x.w, p=x.p, c=x.c)
    return panes_service_pb2.DeletePaneResponse()


async def ControlPane(req: panes_service_pb2.ControlPaneRequest, x: Call) -> panes_service_pb2.ControlPaneResponse:
    body = PaneControlIn(signed=signed(req.signed) if req.HasField("signed") else None)
    await v1_panes.control_pane(req.pane.value, body, x.request, w=x.w, p=x.p, c=x.c)
    return panes_service_pb2.ControlPaneResponse()


def GetPaneLayout(req: panes_service_pb2.GetPaneLayoutRequest, x: Call) -> panes_service_pb2.GetPaneLayoutResponse:
    layout, linked = layout_pb(x.c, v1_panes.get_layout(w=x.w, p=x.p, c=x.c))
    return link(x, panes_service_pb2.GetPaneLayoutResponse(layout=layout, linked=linked))


def UpdatePaneLayout(req: panes_service_pb2.UpdatePaneLayoutRequest, x: Call):
    body = checked(LayoutIn, version=req.version, windows=windows_dict(req.windows))
    try:
        q = v1_panes.put_layout(body, w=x.w, p=x.p, c=x.c)
    except ApiError as e:
        if e.status == 409 and e.more and "current" in e.more:   # the newer one, as the type says it
            current, _ = layout_pb(x.c, LayoutOut.model_validate(e.more["current"]))
            e.more = {"current": json_format.MessageToDict(current)}
        raise
    layout, linked = layout_pb(x.c, q)
    return link(x, panes_service_pb2.UpdatePaneLayoutResponse(layout=layout, linked=linked))


# ---------------------------------------------------------------- an agent's person's panes (TYPES-14, MB-344)
# The pane tools' work (open_pane, move_pane, close_pane, update_pane, read_layout), moved here from
# server/mcp_tools.py as it was: the tools call these until AgentPaneService is typed, whose implementations they then
# are. An agent arranges only the panes of the person it works for (pane_agents.person_for), never one it names, and
# only while they let it; it sees kinds, titles and places, never what's in a pane.


def refused(e) -> ApiError:
    return ApiError(409, "refused", e.message)


def open_now(x: Call, person: int) -> set:
    """The tokens of the person's apps open now (a device's is its token_id)."""
    streams = getattr(x.ctx, "streams", None)
    return {a.token_id for a in list(streams.apps.values()) if a.member_id == person} if streams else set()


def for_person(x: Call) -> tuple[int, int, str]:
    """(the person the caller works for, the workspace, their handle), if they let agents arrange their panes."""
    person = pane_agents.person_for(x.c, x.p.member_id)
    if person is None:
        raise ApiError(409, "conflict", "there's nobody whose panes you can arrange: no run, recent mention or spawner, "
                                        "and your workspace has no owner")
    handle = board.member(x.c, person)["handle"]
    if not pane_agents.allowed(x.c, person, x.p.handle):
        raise ApiError(403, "forbidden", f"@{handle} has turned off agents arranging their panes")
    ws = pane_agents.workspace_for(x.c, x.p.member_id, person)
    if ws is None:
        raise ApiError(403, "forbidden", f"you and @{handle} share no workspace")
    return person, ws, handle


def on_device(x: Call, person: int, device: str | None, *addresses: str | None) -> tuple[dict | None, list]:
    """(the device of theirs the agent means, its addresses without it): pane_agents.on_device."""
    try:
        return pane_agents.on_device(pane_agents.devices_of(x.c, person), device, *addresses,
                                     open_now=open_now(x, person))
    except pane_agents.Refused as e:
        raise refused(e) from None


def seen(x: Call, person: int, device: dict | None) -> bool:
    """Whether they have an app open now (on that device), so a pane shows at once (James, 5179 [5376])."""
    now = open_now(x, person)
    return device["token_id"] in now if device is not None else bool(now)


def spec_of(x: Call, person: int, handle: str, working: str | None, *, extension=None, pane="view", target=None,
            thread_id=None, terminal_of=None, project=None, list_=None, page=None, shell=None, machine=None) -> dict:
    """How to open what the agent asks for, as a layout keeps it."""
    if machine and not extension:
        raise ApiError(422, "invalid_request", "machine names which node opens an extension's pane: give extension too "
                                               "(a shell names its machine in shell)")
    if extension:
        spec = {"extension": extension.strip().lower(), "open": (pane or "view").strip().lower(), "target": target or {}}
        if machine:
            if not sessions.MACHINE_NAME.fullmatch(name := machine.strip()):
                raise ApiError(422, "invalid_request", f"machine: {machine!r} isn't a machine's name (letters, digits, "
                                                       "- and _)")
            spec["machine"] = name
        return spec
    if thread_id:
        m = board.message(x.c, thread_id)
        return {"kind": "thread", "thread": f"thr_{m['thread_id'] or m['id']}"}
    if terminal_of:
        return {"kind": "terminal", "terminal": {"kind": "session", "handle": terminal_of.lstrip("@").lower()}}
    if project:
        return {"kind": "project", "project": project.strip().upper()}
    if list_:                          # an inbox pane's list (FLOW-6): the workflows, your pins, Needs you…
        if (name := list_.strip().lower()) not in relay.LISTS:
            raise ApiError(422, "invalid_request", f"list: one of {', '.join(relay.LISTS)}")
        return {"kind": "inbox"} | ({"list": name} if name != "inbox" else {})
    if page:
        if not pane_agents.pages_in_panes(x.c, person):
            raise ApiError(409, "conflict", f"@{handle} opens web links in their browser (app.links.open): post the "
                                            "link instead")
        # with the thread it's for, as a link opened from a thread is: the Mac draws a page with its thread, where Add to
        # Chat goes (thread 6914)
        return {"kind": "page", "url": page.strip()} | ({"thread": working} if working else {})
    if shell is not None:
        on = sessions.clean_machine(str(shell.get("machine") or ""))
        folder = str(shell.get("folder") or "").strip() or None
        if not on:
            raise ApiError(422, "invalid_request", 'shell: name the machine, like {"machine": "studio", "folder": "~/x"}')
        if folder and ("\x00" in folder or "\n" in folder or len(folder) > 1024):
            raise ApiError(422, "invalid_request", "shell: that folder isn't one")
        spec = {"kind": "terminal", "terminal": {"kind": "shell", "machine": on, "folder": folder}}
        if (command := shell.get("command")) is not None:     # their app signs it with the open (EXT-16)
            if why := terminals.command_problem(command):
                raise ApiError(422, "invalid_request", f"shell: command, {why}")
            spec["terminal"]["command"] = command
        return spec
    raise ApiError(422, "invalid_request", "say what to open: extension (+ pane, target), thread_id, terminal_of, "
                                           "project, list, page or shell")


def open_pane(x: Call, *, device: str | None = None, at: str | None = None, split: str = "h",
              new_tab: str | None = None, **what) -> dict:
    """open_pane: a pane on a screen of the person the agent works for, beside `at` or the thread it's working in.
    {address, version, handle, device, open_now, spec}."""
    person, ws, handle = for_person(x)
    on, (at,) = on_device(x, person, device, at)
    working = pane_agents.working_in(x.c, x.p.member_id)
    spec = spec_of(x, person, handle, working, **what)
    try:
        version, address = pane_agents.open_pane(x.c, x.p, person, ws, pane=spec, at=at, split=split, thread=working,
                                                 tab=new_tab, device=on)
    except (pane_agents.Refused, relay.Refused) as e:
        raise refused(e) from None
    return {"address": address, "version": version, "handle": handle, "device": on, "open_now": seen(x, person, on),
            "spec": spec}


def move_pane(x: Call, *, address: str, to: str, split: str = "h") -> dict:
    """move_pane: a pane beside another on that device, or into a tab. {version, handle}."""
    person, ws, handle = for_person(x)
    on, (place, to_place) = on_device(x, person, None, address, to)
    try:
        version = pane_agents.move_pane(x.c, x.p, person, ws, place, to_place, split=split, device=on)
    except (pane_agents.Refused, relay.Refused) as e:
        raise refused(e) from None
    return {"version": version, "handle": handle}


def close_pane(x: Call, *, address: str) -> dict:
    """close_pane: one of the person's panes, which they can undo. {version, handle}."""
    person, ws, handle = for_person(x)
    on, (place,) = on_device(x, person, None, address)
    try:
        version = pane_agents.close_pane(x.c, x.p, person, ws, place, device=on)
    except (pane_agents.Refused, relay.Refused) as e:
        raise refused(e) from None
    return {"version": version, "handle": handle}


def set_pane(x: Call, *, address: str, state: dict) -> dict:
    """update_pane: where a pane is at (a project's view, filter and open card; a thread's post), which their app
    follows. {version, state: now, handle, device, open_now}."""
    person, ws, handle = for_person(x)
    on, (place,) = on_device(x, person, None, address)
    try:
        version, now = pane_agents.update_pane(x.c, x.p, person, ws, place, state, device=on)
    except (pane_agents.Refused, relay.Refused) as e:
        raise refused(e) from None
    return {"version": version, "state": now, "handle": handle, "device": on, "open_now": seen(x, person, on)}


def shell_of(x: Call, ws: int, person: int, place: dict) -> dict | None:
    """A shell pane's terminal now, as read_layout says it: {open, driver, mode}; None for any other pane."""
    term = place.get("terminal") or {}
    if place.get("kind") != "terminal" or term.get("kind") != "shell":
        return None
    t = terminals.driven(x.c, ws, person, place.get("ref"))
    if t is None:
        return {"open": False, "driver": None, "mode": None}
    if t["driver"] and (t["driver_until"] or 0) > db.now():
        return {"open": True, "driver": t["driver"], "mode": t["driver_mode"]}
    return {"open": True, "driver": None, "mode": None}


def read_layout(x: Call) -> dict:
    """read_layout: the person's panes, device by device (each has its own, unless it shares them), each pane's address,
    tab and what it is, never what's in it. {handle, devices: [{device, open, version, panes, same_as}]}, or with no
    device yet {handle, version, panes, open_now}; each pane a pane_agents.places entry with its `shell`."""
    person, ws, handle = for_person(x)

    def panes_of(found):
        return [dict(place, shell=shell_of(x, ws, person, place)) for place in found]

    devices = pane_agents.devices_of(x.c, person)
    if not devices:
        version, layout = pane_agents.current(x.c, person, ws)
        return {"handle": handle, "version": version, "panes": panes_of(pane_agents.places(layout)),
                "open_now": seen(x, person, None)}
    now, shared, out = open_now(x, person), None, []
    for d in devices:
        one = {"device": d, "open": d["token_id"] in now}
        if d["share_panes"] and shared is not None:
            out.append(one | {"same_as": shared})
            continue
        shared = d if d["share_panes"] else shared
        version, layout = pane_agents.current(x.c, person, ws, d)
        out.append(one | {"version": version, "panes": panes_of(pane_agents.places(layout, d)), "same_as": None})
    return {"handle": handle, "devices": out}


IMPLS = {**{f"PaneService.{fn.__name__}": fn for fn in (CreatePane, ListPanes, GetPane, DeletePane, ControlPane)},
         **{f"PaneLayoutService.{fn.__name__}": fn for fn in (GetPaneLayout, UpdatePaneLayout)}}
