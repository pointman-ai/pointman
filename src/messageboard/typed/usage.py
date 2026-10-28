"""usage_service.proto's UsageService, TelemetryService, TelemetryLayoutService, TelemetryEventService and
TimingService in core (TYPES-5): each call is today's /v1 route underneath (v1/usage.py), answered as the .proto's
messages. The usage summary and the telemetry board, free objects in /v1, are typed here; their charts are
blocks.proto's Chart (typed/blocks.py), from the same chart/v1 specs."""

from __future__ import annotations

from google.protobuf import timestamp_pb2

from pointman.v1 import common_pb2, ids_pb2, usage_pb2, usage_service_pb2

from ..server.v1 import usage as v1_usage
from .blocks import chart_pb
from .routes import Call
from .v1bits import link, checked, duration, members, page, seconds, stamp, value

Usage, Telemetry = usage_pb2.Usage, usage_pb2.Telemetry
SIZES = {"small": usage_pb2.PANEL_SIZE_SMALL, "medium": usage_pb2.PANEL_SIZE_MEDIUM, "full": usage_pb2.PANEL_SIZE_FULL}
SIZE_WORDS = {v: k for k, v in SIZES.items()}
TALLY = ("input", "output", "cache_read", "cache_write", "turns")


def tally_pb(t: dict) -> usage_pb2.UsageTally:
    return usage_pb2.UsageTally(**{k: int(t.get(k) or 0) for k in TALLY}, active=duration(t.get("active_seconds") or 0),
                                api_usd=t.get("api_usd") or 0.0)


def rows(items: list[dict], key: str) -> list[usage_pb2.Usage.Row]:
    return [Usage.Row(key=str(r[key]), tally=tally_pb(r)) for r in items]


def posts(items: list[dict], key: str) -> list[usage_pb2.Usage.Messages.Posts]:
    return [Usage.Messages.Posts(key=r[key], by={k: v for k, v in r.items() if k != key}) for r in items]


def notes_tally(t: dict) -> usage_pb2.Usage.NotesSpend.Tally:
    return Usage.NotesSpend.Tally(**{k: int(t.get(k) or 0) for k in ("batches", "spans", "input", "output",
                                                                     "cache_read", "cache_write")},
                                  usd=t.get("usd") or 0.0)


def usage_pb(c, s: dict) -> tuple[usage_pb2.Usage, common_pb2.Linked]:
    """usage.summary's answer as a Usage, with the agents its runs count."""
    tokens = s["tokens"]
    ids, summaries = members(c, [r["agent"] for r in s["runs"]])
    out = Usage(days=s["days"], since=stamp(s["since"]),
                tokens=Usage.Tokens(total=tally_pb(tokens["total"]), unpriced=tokens["unpriced"],
                                    prices_as_of=str(tokens["prices_as_of"]),
                                    **{f"by_{k}": rows(tokens.get(f"by_{k}") or [], k)
                                       for k in ("agent", "model", "machine", "tool", "day", "time")}),
                runs=[Usage.Runs(agent=ids.get(r["agent"]), runs=r["runs"], time=duration(r["seconds"] or 0),
                                 failed=r["failed"] or 0) for r in s["runs"]],
                messages=Usage.Messages(flows=s["messages"]["flows"],
                                        posts_by_day=posts(s["messages"]["posts_by_day"], "day"),
                                        posts_by_time=posts(s["messages"].get("posts_by_time") or [], "time")),
                charts=[chart_pb(spec) for spec in s.get("charts") or []])
    n = s.get("notes")
    if n:
        out.notes.CopyFrom(Usage.NotesSpend(
            total=notes_tally(n["total"]), batch_price=n["batch_price"], today_usd=n["today_usd"],
            daily_usd=n["daily_usd"], by_day=[Usage.NotesSpend.Day(day=d["day"], tally=notes_tally(d))
                                              for d in n["by_day"]]))
    return out, common_pb2.Linked(members=summaries)


def place_pb(p: dict) -> usage_pb2.PanelPlace:
    return usage_pb2.PanelPlace(panel=p["panel"], size=SIZES.get(p.get("size"), 0))


def GetUsage(req: usage_service_pb2.GetUsageRequest, x: Call) -> usage_service_pb2.GetUsageResponse:
    s = v1_usage.get_usage(req.days if req.HasField("days") else 7, req.tz if req.HasField("tz") else 0,
                           w=x.w, p=x.p, c=x.c)
    out, linked = usage_pb(x.c, s)
    return link(x, usage_service_pb2.GetUsageResponse(usage=out, linked=linked))


def GetTelemetry(req: usage_service_pb2.GetTelemetryRequest, x: Call) -> usage_service_pb2.GetTelemetryResponse:
    b = v1_usage.get_telemetry(x.request, req.days if req.HasField("days") else 7,
                               req.tz if req.HasField("tz") else 0,
                               group_by=req.group_by if req.HasField("group_by") else "agent", w=x.w, p=x.p, c=x.c)
    out = Telemetry(days=b["days"], layout=[place_pb(p) for p in b["layout"]],
                    available=[Telemetry.Available(panel=a["panel"], title=a["title"], description=a["description"],
                                                   size=SIZES.get(a.get("size"), 0)) for a in b["available"]])
    for p in b["panels"]:
        panel = out.panels.add(panel=p["panel"], size=SIZES.get(p.get("size"), 0), chart=chart_pb(p["spec"]))
        if p.get("drill"):
            panel.drill = p["drill"]["events"]
    return usage_service_pb2.GetTelemetryResponse(telemetry=out)


def UpdateTelemetryLayout(req: usage_service_pb2.UpdateTelemetryLayoutRequest, x: Call):
    body = checked(v1_usage.Layout, panels=[{"panel": p.panel, **({"size": SIZE_WORDS[p.size]} if p.size else {})}
                                            for p in req.panels])
    got = v1_usage.set_layout(body, x.request, w=x.w, p=x.p, c=x.c)
    return usage_service_pb2.UpdateTelemetryLayoutResponse(
        telemetry_layout=usage_pb2.TelemetryLayout(panels=[place_pb(p) for p in got["panels"]]))


def day(d) -> str:
    return f"{d.year:04d}-{d.month:02d}-{d.day:02d}"


def ListTelemetryEvents(req: usage_service_pb2.ListTelemetryEventsRequest, x: Call):
    got = v1_usage.telemetry_events(req.events, day(req.from_day), day(req.to_day), req.tz if req.HasField("tz") else 0,
                                    w=x.w, p=x.p, c=x.c)
    out = usage_service_pb2.ListTelemetryEventsResponse()
    for e in got:
        ev = out.telemetry_events.add(at=stamp(e.at), what=value(usage_pb2.TelemetryEvent.What, e.what, "WHAT_"),
                                      agent=e.agent)
        for name in ("by", "how", "folder", "old"):
            if getattr(e, name) is not None:
                setattr(ev, name, getattr(e, name))
        if e.machine:
            ev.machine.value = e.machine
        if e.thread:
            ev.thread.value = e.thread
    return out


def at_text(t: timestamp_pb2.Timestamp) -> str:
    return t.ToJsonString()


def RecordTimings(req: usage_service_pb2.RecordTimingsRequest, x: Call) -> usage_service_pb2.RecordTimingsResponse:
    items = [{"name": i.name, "ms": seconds(i.took) * 1000, "at": at_text(i.at),
              **({"from": i.origin} if i.HasField("origin") else {}),
              **({"detail": i.detail} if i.HasField("detail") else {})} for i in req.items]
    body = checked(v1_usage.TimingsIn, device=req.device, build=req.build, items=items,
                   app=usage_pb2.TimingApp.Name(req.app).removeprefix("TIMING_APP_").lower())
    v1_usage.add_timings(body, w=x.w, p=x.p, c=x.c)
    return usage_service_pb2.RecordTimingsResponse()


def ListTimings(req: usage_service_pb2.ListTimingsRequest, x: Call) -> usage_service_pb2.ListTimingsResponse:
    after, limit = page(req.page, 500, 5000)
    got = v1_usage.list_timings(req.name if req.HasField("name") else None,
                                at_text(req.since) if req.HasField("since") else None, after, limit,
                                w=x.w, p=x.p, c=x.c)
    ids, summaries = members(x.c, [t.member for t in got.items])
    out = usage_service_pb2.ListTimingsResponse(linked=common_pb2.Linked(members=summaries))
    for t in got.items:
        timing = out.timings.add(id=ids_pb2.TimingId(value=t.id), name=t.name, took=duration(t.ms / 1000),
                                 detail=t.detail or "", at=stamp(t.at), device=t.device, build=t.build,
                                 app=value(usage_pb2.TimingApp, t.app, "TIMING_APP_"))
        if t.from_ is not None:
            timing.origin = t.from_
        if t.member in ids:
            timing.member.CopyFrom(ids[t.member])
    if got.next:
        out.page.next = got.next
    return link(x, out)


IMPLS = {"UsageService.GetUsage": GetUsage, "TelemetryService.GetTelemetry": GetTelemetry,
         "TelemetryLayoutService.UpdateTelemetryLayout": UpdateTelemetryLayout,
         "TelemetryEventService.ListTelemetryEvents": ListTelemetryEvents,
         "TimingService.RecordTimings": RecordTimings, "TimingService.ListTimings": ListTimings}
