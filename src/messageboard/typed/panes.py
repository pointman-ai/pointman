"""panes_service.proto's PaneService and PaneLayoutService in core (TYPES-5): each call is today's /v1 route underneath
(v1/panes.py), answered as the .proto's messages. A snapshot's blocks are blocks.proto's (typed/blocks.py), a layout's
windows, tabs and splits typed, and each pane in it how to open it, as the apps keep it."""

from __future__ import annotations

from google.protobuf import json_format, struct_pb2

from pointman.v1 import blocks_pb2, common_pb2, refs_pb2, panes_pb2, panes_service_pb2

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
    out = Pane(open=q.open, state=value(Pane.State, q.state, "STATE_"),
               format=value(panes_pb2.PaneFormat, q.format, "PANE_FORMAT_"),
               group=[pane_pb(g, ids) for g in q.group or []])
    if q.extension:          # (a call's pane has none)
        out.extension.id = q.extension
    if q.id:
        out.id = q.id
    if q.machine:
        out.machine.name = q.machine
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
        out.device.CopyFrom(panes_pb2.PaneDevice(id=q.device.id, name=q.device.name,
                                                 shares=q.device.shares))
    return out, common_pb2.Linked(members=summaries)


def context_dict(c, ctx: panes_pb2.PaneContext) -> dict:
    out = {}
    for name in ("thread", "post", "file"):
        if ctx.HasField(name):
            out[name] = getattr(ctx, name).id
    if ctx.HasField("agent"):
        h = handle_of(c, ctx.agent)
        if h is None:
            raise ApiError(404, "not_found", "no such member")
        out["agent"] = "@" + h
    if ctx.HasField("item"):        # its ref (MB-12), key or slug, as people write it
        out["item"] = ctx.item.name or ctx.item.id
    for name in ("path", "line", "end"):
        if ctx.HasField(name):
            out[name] = getattr(ctx, name)
    return out


def CreatePane(req: panes_service_pb2.CreatePaneRequest, x: Call) -> panes_service_pb2.CreatePaneResponse:
    if req.HasField("call"):   # a call's pane (VOICE-16): its own checks (typed/calls.py)
        from .calls import open_pane

        (pane,), linked = panes_pb(x.c, [open_pane(req, x)])
        return link(x, panes_service_pb2.CreatePaneResponse(pane=pane, linked=linked))
    one = lambda name: getattr(req, name) if req.HasField(name) else None   # noqa: E731
    body = checked(NewPane, extension=req.extension.id, open=req.open, target=plain(req.target),
                   machine=req.machine.name if req.HasField("machine") else None,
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
    (pane,), linked = panes_pb(x.c, [v1_panes.get_pane(req.pane.id, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, panes_service_pb2.GetPaneResponse(pane=pane, linked=linked))


async def DeletePane(req: panes_service_pb2.DeletePaneRequest, x: Call) -> panes_service_pb2.DeletePaneResponse:
    await v1_panes.close_pane(req.pane.id, x.request, w=x.w, p=x.p, c=x.c)
    return panes_service_pb2.DeletePaneResponse()


async def ControlPane(req: panes_service_pb2.ControlPaneRequest, x: Call) -> panes_service_pb2.ControlPaneResponse:
    body = PaneControlIn(signed=signed(req.signed) if req.HasField("signed") else None)
    await v1_panes.control_pane(req.pane.id, body, x.request, w=x.w, p=x.p, c=x.c)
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


IMPLS = {**{f"PaneService.{fn.__name__}": fn for fn in (CreatePane, ListPanes, GetPane, DeletePane, ControlPane)},
         **{f"PaneLayoutService.{fn.__name__}": fn for fn in (GetPaneLayout, UpdatePaneLayout)}}
