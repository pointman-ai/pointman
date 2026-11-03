"""Today's blocks (blocks v2, docs/dev/panes.md: a post's display blocks and a pane's) as blocks.proto's families, and
back (TYPES-5; shipwright, 5918 [19780]). Panes' snapshots use it now, posts' blocks at TYPES-13.

Each kind goes to its family: stack and tabs a Layout, text and heading a Text, stat, meter, ring, table and chart a
Chart, list and timeline a List, checklist, actions, form and credential an Input, code and diff a Code, image a
Files, empty an Empty, review, waterfall and traces a View. Nothing is ever dropped: a block is converted, then
converted back, and kept whole as a Custom block (its type, and its fields as a Struct) unless it comes back the
same. So a kind with no family yet, a field a family has no place for, or a shape that isn't the usual one stays as
it was.

The same, here, is what the apps read the same: a field left out and one that's null or empty are alike, a number
is its value (2 and 2.0), a time its instant, and a chart's spec its checked form (charts.validate_spec, as a post
keeps it). Which Chart a block was: a chart block's spec always says its palette, and the others never do; then a
ring is a stat drawn as a ring, a meter a stat with a max, a table a table. A line, bar or any other chart sent
without a palette is a chart block in the categorical one.

A block's `id` (its name in the post or pane) is the Block's `name`; core's own BlockId comes with TYPES-13. A list
item's avatar and a timeline event's `who` are handles in /v1 and MemberRefs here: `who` maps one to the other, and
`handles()` says which to look up."""

from __future__ import annotations

import math

from google.protobuf import any_pb2, json_format, struct_pb2, timestamp_pb2

from pointman.v1 import blocks_pb2, refs_pb2, traces_pb2, waterfall_pb2

from ..server import charts
from .jsonout import as_json

B = blocks_pb2
TONES = {"good": B.TONE_GOOD, "warn": B.TONE_WARN, "bad": B.TONE_BAD, "info": B.TONE_INFO, "neutral": B.TONE_NEUTRAL}
TONE_WORDS = {v: k for k, v in TONES.items()}
STYLES = {"rows": B.List.STYLE_ROWS, "cards": B.List.STYLE_CARDS, "lines": B.List.STYLE_LINES}
STYLE_WORDS = {v: k for k, v in STYLES.items()}
FIELD_KINDS = {"text": B.Input.Form.Field.KIND_TEXT, "secret-ref": B.Input.Form.Field.KIND_SECRET_REF,
               "select": B.Input.Form.Field.KIND_SELECT, "toggle": B.Input.Form.Field.KIND_TOGGLE,
               "number": B.Input.Form.Field.KIND_NUMBER}
FIELD_WORDS = {v: k for k, v in FIELD_KINDS.items()}
VIEWS = ("review", "waterfall", "traces")
W = waterfall_pb2.WaterfallView
TOTALS = ("ms", "cost_usd", "tokens", "tokens_cached", "llm_calls", "tool_calls", "errors")
SPAN_TEXTS = ("detail", "model", "service", "input", "output")
SPAN_NUMBERS = ("end_ms", "cost_usd", "tokens_in", "tokens_out", "tokens_cached")
CHANNELS = ("x", "y", "series", "size", "label", "x2", "z")


class NoHome(Exception):
    """The family has no place for something the block says."""


# ---------------------------------------------------------------- the way in


def block_pb(d: dict, who: dict[str, refs_pb2.MemberRef] | None = None) -> blocks_pb2.Block:
    """One of today's blocks as a Block: its family's when that holds all of it, else Custom, whole."""
    who = who or {}
    try:
        out = typed(d, who)
        if same(block_dict(out, {v.id: k for k, v in who.items()}), canonical(d)):
            return out
    except (NoHome, KeyError, TypeError, ValueError, AttributeError, charts.ChartError):
        pass
    return custom(d)


def custom(d: dict) -> blocks_pb2.Block:
    """A block kept as it came: its type, and the rest of its fields as a Struct."""
    out = B.Block()
    if isinstance(d.get("id"), str):
        out.name = d["id"]
    rest = struct_pb2.Struct()
    rest.update({k: v for k, v in d.items() if k not in ("type", "id")})
    out.custom.type = str(d.get("type") or "")
    out.custom.value.Pack(rest)
    return out


def text_of(v, what: str) -> str:
    if not isinstance(v, str):
        raise NoHome(f"{what} isn't text")
    return v


def number(v) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def stamp(at: str) -> timestamp_pb2.Timestamp:
    t = timestamp_pb2.Timestamp()
    t.FromJsonString(text_of(at, "at"))
    return t


def cells(row: list) -> struct_pb2.ListValue:
    return json_format.ParseDict(row, struct_pb2.ListValue())


def typed(d: dict, who: dict) -> blocks_pb2.Block:
    kind, out = d.get("type"), B.Block()
    if isinstance(d.get("id"), str):
        out.name = d["id"]
    if kind == "stack":
        s = out.layout.stack
        s.children.extend(block_pb(c, who) for c in d["children"])
        s.horizontal = d.get("axis") == "h"
        if d.get("gap") is not None:
            s.gap = d["gap"]
    elif kind == "tabs":
        t = out.layout.tabs
        for tab in d["tabs"]:
            t.tabs.add(id=tab["id"], title=tab.get("title") or "", children=[block_pb(c, who) for c in tab["children"]])
        if d.get("selected") is not None:
            t.selected = d["selected"]
    elif kind == "text":
        out.text.markdown = text_of(d["markdown"], "markdown")
    elif kind == "heading":
        out.text.markdown = text_of(d["text"], "text")
        out.text.heading.level = d.get("level") or 0
        if d.get("subtitle") is not None:
            out.text.heading.subtitle = d["subtitle"]
    elif kind in ("stat", "meter", "ring"):
        stat_pb(kind, d, out.chart)
    elif kind == "table":
        table_pb(d, out.chart)
    elif kind == "chart":
        chart_pb(d["spec"], out.chart)
    elif kind == "list":
        list_pb(d, who, out.list)
    elif kind == "timeline":
        out.list.style = B.List.STYLE_TIMELINE
        for e in d["events"]:
            item = out.list.items.add(id=e["id"])
            if e.get("at"):
                item.at.CopyFrom(stamp(e["at"]))
            if e.get("who"):
                item.who.CopyFrom(who[e["who"]])
            if e.get("kind") is not None:
                item.badge = e["kind"]
            if e.get("markdown") is not None:
                item.markdown = e["markdown"]
    elif kind == "checklist":
        c = out.input.checklist
        c.add = d.get("add") is not None
        if (d.get("add") or {}).get("placeholder") is not None:
            c.placeholder = d["add"]["placeholder"]
        c.reorder = bool(d.get("reorder"))
        for i in d["items"]:
            row = c.items.add(id=i["id"], text=i["text"], done=bool(i.get("done")))
            if i.get("link") is not None:
                row.link = i["link"]
    elif kind == "actions":
        out.input.actions.buttons.extend(button_pb(b) for b in d["buttons"])
    elif kind == "form":
        f = out.input.form
        f.submit = d.get("submit") or ""
        for x in d["fields"]:
            field = f.fields.add(id=x["id"], kind=FIELD_KINDS[x["kind"]], label=x.get("label") or "",
                                 choices=x.get("choices") or [])
            if x.get("value") is not None:
                field.value = text_of(x["value"], "value")
    elif kind == "credential":
        out.input.credential.CopyFrom(B.Input.Credential(form=d["form"], title=d.get("title") or "",
                                                         label=d.get("label") or ""))
    elif kind == "code":
        src = out.code.source
        src.text = text_of(d["text"], "text")
        for k in ("language", "path"):
            if d.get(k) is not None:
                setattr(src, k, d[k])
        if d.get("start") is not None:
            src.first_line = d["start"]
        lines = d.get("lines")
        if lines:
            src.from_line = lines[0]
            if len(lines) > 1:
                src.to_line = lines[1]
    elif kind == "diff":
        if d.get("lines"):
            raise NoHome("a diff's lines")
        for f in d["files"]:
            fd = out.code.diff.files.add(path=f["path"], status=f.get("status") or "", patch=f.get("patch") or "")
            for count in ("additions", "deletions"):
                if f.get(count) is not None:
                    setattr(fd, count, f[count])
            if f.get("previous_path") is not None:
                fd.previous_path = f["previous_path"]
    elif kind == "image":
        file = text_of(d["file"], "file")
        if not file.startswith("asset_"):
            raise NoHome("an image by its link")
        ref = out.files.files.add(file=refs_pb2.FileRef(id="file_" + file.removeprefix("asset_")))
        for k in ("alt", "width", "height"):
            if d.get(k) is not None:
                setattr(ref, k, d[k])
    elif kind == "empty":
        out.empty.title = d.get("title") or ""
        if d.get("note") is not None:
            out.empty.note = d["note"]
    elif kind == "waterfall":
        waterfall_pb(d, out.view.waterfall)
    elif kind == "traces":
        traces_pb(d, out.view.traces)
    elif kind in VIEWS:
        getattr(out.view, kind).update({k: v for k, v in d.items() if k not in ("type", "id")})
    else:
        raise NoHome(f"no family for {kind!r} yet")
    return out


def channel_pb(n) -> refs_pb2.ChannelRef:
    if not isinstance(n, int) or isinstance(n, bool) or n < 1:
        raise NoHome("a channel that isn't a channel's number")
    return refs_pb2.ChannelRef(id=f"ch_{n}")


def totals_pb(d: dict, out: waterfall_pb2.WaterfallView.Totals) -> None:
    for k, v in d.items():
        if k not in TOTALS or not number(v):
            raise NoHome(f"totals' {k}")
        setattr(out, k, v if k == "cost_usd" else int(v))


def waterfall_pb(d: dict, out: waterfall_pb2.WaterfallView) -> None:
    """A waterfall block (docs/dev/panes.md) as its view: its channel a ChannelRef, its agents' handles MemberRefs."""
    out.title = text_of(d.get("title"), "a waterfall's title")
    out.state = W.State.Value("STATE_" + text_of(d.get("state"), "a waterfall's state").upper())
    if d.get("started") is not None:
        out.started.CopyFrom(stamp(d["started"]))
    totals_pb(d.get("totals") or {}, out.totals)
    out.compact = bool(d.get("compact"))
    if d.get("channel") is not None:
        out.channel.CopyFrom(channel_pb(d["channel"]))
    if d.get("machine") is not None:
        out.machine.name = text_of(d["machine"], "a waterfall's machine")
    for x in d.get("spans") or []:
        sp = out.spans.add(id=text_of(x.get("id"), "a span's id"), name=text_of(x.get("name"), "a span's name"),
                           start_ms=int(x["start_ms"]))
        sp.kind = W.Span.Kind.Value("KIND_" + text_of(x.get("kind"), "a span's kind").upper())
        sp.state = W.Span.State.Value("STATE_" + text_of(x.get("state"), "a span's state").upper())
        if x.get("parent") is not None:
            sp.parent = text_of(x["parent"], "a span's parent")
        if x.get("agent") is not None:
            sp.agent.name = text_of(x["agent"], "a span's agent")
        for k in SPAN_TEXTS:
            if x.get(k) is not None:
                setattr(sp, k, text_of(x[k], f"a span's {k}"))
        for k in SPAN_NUMBERS:
            if x.get(k) is not None:
                setattr(sp, k, x[k] if k == "cost_usd" else int(x[k]))


def traces_pb(d: dict, out: traces_pb2.TracesView) -> None:
    """A traces block (docs/dev/panes.md) as its view."""
    out.days, out.more, out.loading = int(d.get("days") or 0), bool(d.get("more")), bool(d.get("loading"))
    for r in d.get("items") or []:
        row = out.items.add(id=text_of(r.get("id"), "a row's id"), title=r.get("title") or "")
        row.channel.CopyFrom(channel_pb(r.get("channel")))
        row.state = W.State.Value("STATE_" + text_of(r.get("state"), "a row's state").upper())
        if r.get("start") is not None:
            row.start.CopyFrom(stamp(r["start"]))
        if r.get("end") is not None:
            row.end.CopyFrom(stamp(r["end"]))
        for a in r.get("agents") or []:
            row.agents.add(name=text_of(a, "an agent"))
        for m in r.get("machines") or []:
            row.machines.add(name=text_of(m, "a machine"))
        totals_pb(r.get("totals") or {}, row.totals)


def button_pb(b: dict) -> blocks_pb2.Input.Actions.Button:
    out = B.Input.Actions.Button(id=b["id"], title=b["title"], tone=TONES[b["tone"]] if b.get("tone") else 0)
    if b.get("confirm") is not None:
        out.confirm = b["confirm"]
    return out


def stat_pb(kind: str, d: dict, out: blocks_pb2.Chart) -> None:
    """A stat, a meter or a ring as a Chart's stat: its value in the one row, with what's beside it (a stat's delta, a
    meter's note, a ring's detail), a meter drawn as a bar against its max, a ring as a ring (typestoday's)."""
    out.type = B.Chart.TYPE_STAT
    value = d["value"]
    if not (number(value) or isinstance(value, str)):
        raise NoHome("a value that's neither a number nor text")
    out.encoding.y.field = "value"
    out.encoding.y.type = B.Chart.FIELD_TYPE_QUANTITATIVE if number(value) else B.Chart.FIELD_TYPE_NOMINAL
    beside = {"stat": "delta", "meter": "note", "ring": "detail"}[kind]
    out.data.columns.append("value")
    row = [value]
    if d.get(beside) is not None:
        out.data.columns.append(beside)
        row.append(d[beside])
        if kind != "stat":
            out.encoding.label.field, out.encoding.label.type = beside, B.Chart.FIELD_TYPE_NOMINAL
    out.data.rows.append(cells(row))
    out.title = text_of(d["title" if kind == "ring" else "label"], "its label")
    if d.get("tone"):
        out.tone = TONES[d["tone"]]
    if kind == "meter":
        if not number(d.get("max")):
            raise NoHome("a meter without a max")
        out.options.max = d["max"]
    elif kind == "ring":
        out.options.ring = True
        of = d.get("of")
        if of is not None:
            if not number(of):
                raise NoHome("a ring of something that isn't a number")
            out.options.max = of
        if not (number(value) and number(of) and of and math.isclose(d["fill"], value / of, abs_tol=1e-12)):
            out.options.fill = d["fill"]
        if d.get("link") is not None:
            out.link = d["link"]


def table_pb(d: dict, out: blocks_pb2.Chart) -> None:
    out.type = B.Chart.TYPE_TABLE
    out.data.columns.extend(text_of(c, "a column") for c in d["columns"])
    for r in d["rows"]:
        if set(r) != {"id", "cells"}:
            raise NoHome("a row by its columns")
        out.data.row_ids.append(r["id"])
        out.data.rows.append(cells(r["cells"]))
    out.tap = bool(d.get("tap"))


def list_pb(d: dict, who: dict, out: blocks_pb2.List) -> None:
    out.style = STYLES[d.get("style", "rows")]
    if d.get("limit") is not None:
        out.limit = d["limit"]
    out.tap, out.more = bool(d.get("tap")), bool(d.get("more"))
    for i in d["items"]:
        item = out.items.add(id=i["id"], title=text_of(i["title"], "title"), tone=TONES[i["tone"]] if i.get("tone") else 0)
        for k in ("subtitle", "link", "badge", "icon", "context", "note"):
            if i.get(k) is not None:
                setattr(item, k, text_of(i[k], k))
        if i.get("at"):
            item.at.CopyFrom(stamp(i["at"]))
        if i.get("avatar"):
            item.who.CopyFrom(who[i["avatar"]])
        item.swipe.extend(button_pb(s) for s in i.get("swipe") or [])


def number_format_pb(f: dict) -> blocks_pb2.Chart.NumberFormat:
    out = B.Chart.NumberFormat(style=B.Chart.NumberFormat.Style.Value("STYLE_" + f["style"].upper()),
                               notation=B.Chart.NumberFormat.Notation.Value("NOTATION_" + f["notation"].upper()))
    for k in ("currency", "minimum_fraction_digits", "maximum_fraction_digits", "unit"):
        if f.get(k) is not None:
            setattr(out, k, f[k])
    return out


def chart_pb(spec: dict, out: blocks_pb2.Chart | None = None) -> blocks_pb2.Chart:
    """A chart/v1 spec as a Chart, from its checked form."""
    out = out if out is not None else B.Chart()
    s = charts.validate_spec(spec)[0].model_dump(mode="json")
    out.type = B.Chart.Type.Value("TYPE_" + s["type"].upper())
    out.title = s["title"]
    if s["description"] is not None:
        out.description = s["description"]
    out.data.columns.extend(s["data"]["columns"])
    out.data.rows.extend(cells(r) for r in s["data"]["rows"])
    for name in CHANNELS:
        c = s["encoding"].get(name)
        if c is None:
            continue
        ch = getattr(out.encoding, name)
        ch.field, ch.type = c["field"], B.Chart.FieldType.Value("FIELD_TYPE_" + c["type"].upper())
        for k in ("label", "timezone"):
            if c.get(k) is not None:
                setattr(ch, k, c[k])
        if c.get("format") is not None:
            ch.format.CopyFrom(number_format_pb(c["format"]))
        if c.get("time_unit") is not None:
            ch.time_unit = B.Chart.TimeUnit.Value("TIME_UNIT_" + c["time_unit"].upper())
    if (t := s.get("tooltip")) is not None:
        tip = out.tooltip
        tip.SetInParent()
        if not t["enabled"]:
            tip.enabled = False
        if t.get("mode"):
            tip.mode = B.Chart.Tooltip.Mode.Value("MODE_" + t["mode"].upper())
        for f in t.get("fields") or []:
            field = tip.fields.add(field=f["field"])
            if f.get("label") is not None:
                field.label = f["label"]
            if f.get("format") is not None:
                field.format.CopyFrom(number_format_pb(f["format"]))
        if t.get("title") is not None:
            tip.title = t["title"]
    out.palette = B.Chart.Palette.Value("PALETTE_" + s["palette"].upper())
    o = s["options"]
    out.options.stacked, out.options.normalized, out.options.grouped = o["stacked"], o["normalized"], o["grouped"]
    out.options.legend, out.options.descending = o["legend"], o["sort_direction"] == "desc"
    if o.get("sorted_by") is not None:
        out.options.sorted_by = o["sorted_by"]
    focus = s.get("focus")
    out.focus.extend([focus] if isinstance(focus, str) else focus or [])
    for k, v in (s.get("valence") or {}).items():
        out.valence[k] = B.Chart.Valence.Value("VALENCE_" + v.upper())
    for a in s.get("annotations") or []:
        ann = out.annotations.add(x=json_format.ParseDict(a.get("x"), struct_pb2.Value()),
                                  y=json_format.ParseDict(a.get("y"), struct_pb2.Value()))
        for k in ("label", "series"):
            if a.get(k) is not None:
                setattr(ann, k, a[k])
        if a.get("valence"):
            ann.valence = B.Chart.Valence.Value("VALENCE_" + a["valence"].upper())
    return out


# ---------------------------------------------------------------- the way out


def plain(m):
    """A Struct, ListValue or Value as plain JSON, a whole number as an int (jsonout.py)."""
    return as_json(m)


def word(enum, value: int, prefix: str) -> str:
    return enum.Name(value).removeprefix(prefix).lower()


def block_dict(b: blocks_pb2.Block, handles: dict[str, str] | None = None) -> dict:
    """A Block as today's block dict (blocks v2): what the apps and extensions read until the switch."""
    handles = handles or {}
    family = b.WhichOneof("family")
    out: dict = {}
    if family == "custom":
        rest = struct_pb2.Struct()
        if not b.custom.value.Unpack(rest):
            raise NoHome(f"a {b.custom.value.TypeName()} kept for {b.custom.type}")
        return {"type": b.custom.type, **({"id": b.name} if b.HasField("name") else {}), **plain(rest)}

    def put(kind: str, **fields):
        out.update({"type": kind, **({"id": b.name} if b.HasField("name") else {}),
                    **{k: v for k, v in fields.items() if v is not None}})

    if family == "layout" and b.layout.WhichOneof("kind") == "stack":
        s = b.layout.stack
        put("stack", children=[block_dict(c, handles) for c in s.children], axis="h" if s.horizontal else None,
            gap=s.gap if s.HasField("gap") else None)
    elif family == "layout":
        t = b.layout.tabs
        put("tabs", tabs=[{"id": x.id, "title": x.title, "children": [block_dict(c, handles) for c in x.children]}
                          for x in t.tabs], selected=t.selected if t.HasField("selected") else None)
    elif family == "text" and b.text.HasField("heading"):
        h = b.text.heading
        put("heading", text=b.text.markdown, level=h.level or None,
            subtitle=h.subtitle if h.HasField("subtitle") else None)
    elif family == "text":
        put("text", markdown=b.text.markdown)
    elif family == "chart":
        chart_dict(b.chart, put)
    elif family == "list" and b.list.style == B.List.STYLE_TIMELINE:
        put("timeline", events=[{k: v for k, v in {
            "id": i.id, "at": i.at.ToJsonString() if i.HasField("at") else None,
            "who": handle(i.who, handles) if i.HasField("who") else None,
            "kind": i.badge if i.HasField("badge") else None,
            "markdown": i.markdown if i.HasField("markdown") else None}.items() if v is not None}
            for i in b.list.items])
    elif family == "list":
        lst = b.list
        put("list", style=STYLE_WORDS[lst.style] if lst.style not in (B.List.STYLE_ROWS, B.List.STYLE_UNSPECIFIED)
            else None,   # unset is rows, the apps' own default
            limit=lst.limit if lst.HasField("limit") else None, tap=lst.tap or None, more=lst.more or None,
            items=[item_dict(i, handles) for i in lst.items])
    elif family == "input":
        input_dict(b.input, put)
    elif family == "code" and b.code.WhichOneof("kind") == "source":
        s = b.code.source
        lines = [s.from_line, s.to_line] if s.HasField("to_line") else [s.from_line] if s.HasField("from_line") else None
        put("code", text=s.text, language=s.language if s.HasField("language") else None,
            path=s.path if s.HasField("path") else None, lines=lines,
            start=s.first_line if s.HasField("first_line") else None)
    elif family == "code":
        put("diff", files=[{k: v for k, v in {
            "path": f.path, "previous_path": f.previous_path if f.HasField("previous_path") else None,
            "status": f.status or None, "additions": f.additions if f.HasField("additions") else None,
            "deletions": f.deletions if f.HasField("deletions") else None,
            "patch": f.patch or None}.items() if v is not None} for f in b.code.diff.files])
    elif family == "files":
        if len(b.files.files) != 1:
            raise NoHome("files other than one image")
        f = b.files.files[0]
        put("image", file="asset_" + f.file.id.removeprefix("file_"), alt=f.alt if f.HasField("alt") else None,
            width=f.width if f.HasField("width") else None, height=f.height if f.HasField("height") else None)
    elif family == "empty":
        put("empty", title=b.empty.title or None, note=b.empty.note if b.empty.HasField("note") else None)
    elif family == "view":
        kind = b.view.WhichOneof("kind")
        if kind == "waterfall":
            put(kind, **waterfall_dict(b.view.waterfall))
        elif kind == "traces":
            put(kind, **traces_dict(b.view.traces))
        else:
            put(kind, **plain(getattr(b.view, kind)))
    else:
        raise NoHome(f"no block in today's blocks for {family}")
    return out


def totals_dict(t: waterfall_pb2.WaterfallView.Totals) -> dict:
    return {k: getattr(t, k) for k in TOTALS}


def waterfall_dict(v: waterfall_pb2.WaterfallView) -> dict:
    out = {"title": v.title, "state": word(W.State, v.state, "STATE_"), "totals": totals_dict(v.totals)}
    if v.HasField("started"):
        out["started"] = v.started.ToJsonString()
    if v.compact:
        out["compact"] = True
    if v.HasField("channel"):
        out["channel"] = int(v.channel.id.removeprefix("ch_"))
    if v.HasField("machine"):
        out["machine"] = v.machine.name
    spans = []
    for sp in v.spans:
        x = {"id": sp.id, "parent": sp.parent if sp.HasField("parent") else None,
             "kind": word(W.Span.Kind, sp.kind, "KIND_"), "name": sp.name, "start_ms": sp.start_ms,
             "state": word(W.Span.State, sp.state, "STATE_")}
        if sp.HasField("agent"):
            x["agent"] = sp.agent.name
        for k in SPAN_TEXTS + SPAN_NUMBERS:
            if sp.HasField(k):
                x[k] = getattr(sp, k)
        spans.append(x)
    out["spans"] = spans
    return out


def traces_dict(v: traces_pb2.TracesView) -> dict:
    items = []
    for r in v.items:
        items.append({"id": r.id, "channel": int(r.channel.id.removeprefix("ch_")), "title": r.title,
                      "state": word(W.State, r.state, "STATE_"),
                      "start": r.start.ToJsonString() if r.HasField("start") else None,
                      "end": r.end.ToJsonString() if r.HasField("end") else None,
                      "agents": [a.name for a in r.agents], "machines": [m.name for m in r.machines],
                      "totals": totals_dict(r.totals)})
    return {"days": v.days, "more": v.more, "loading": v.loading, "items": items}


def handle(who: refs_pb2.MemberRef, handles: dict) -> str:
    """A MemberRef as today's blocks name a member: its handle, its name (a request's and an answer's have it) or its
    id's in `handles`."""
    return who.name or handles[who.id]


def item_dict(i: blocks_pb2.List.Item, handles: dict) -> dict:
    out = {"id": i.id, "title": i.title}
    for k in ("subtitle", "link", "badge", "icon", "context", "note"):
        if i.HasField(k):
            out[k] = getattr(i, k)
    if i.tone:
        out["tone"] = TONE_WORDS[i.tone]
    if i.HasField("at"):
        out["at"] = i.at.ToJsonString()
    if i.HasField("who"):
        out["avatar"] = handle(i.who, handles)
    if i.swipe:
        out["swipe"] = [button_dict(s) for s in i.swipe]
    return out


def button_dict(b) -> dict:
    out = {"id": b.id, "title": b.title}
    if b.tone:
        out["tone"] = TONE_WORDS[b.tone]
    if b.HasField("confirm"):
        out["confirm"] = b.confirm
    return out


def input_dict(i: blocks_pb2.Input, put) -> None:
    kind = i.WhichOneof("kind")
    if kind == "checklist":
        c = i.checklist
        put("checklist", items=[{"id": x.id, "text": x.text, **({"done": True} if x.done else {}),
                                 **({"link": x.link} if x.HasField("link") else {})} for x in c.items],
            add=({"placeholder": c.placeholder} if c.HasField("placeholder") else {}) if c.add else None,
            reorder=c.reorder or None)
    elif kind == "actions":
        put("actions", buttons=[button_dict(b) for b in i.actions.buttons])
    elif kind == "form":
        put("form", submit=i.form.submit or None, fields=[{k: v for k, v in {
            "id": f.id, "kind": FIELD_WORDS[f.kind], "label": f.label or None,
            "value": f.value if f.HasField("value") else None, "choices": list(f.choices) or None}.items()
            if v is not None} for f in i.form.fields])
    else:
        c = i.credential
        put("credential", form=c.form, title=c.title or None, label=c.label or None)


def number_format_dict(f) -> dict:
    return {"style": word(B.Chart.NumberFormat.Style, f.style, "STYLE_") if f.style else "decimal",
            "currency": f.currency if f.HasField("currency") else None,
            "notation": word(B.Chart.NumberFormat.Notation, f.notation, "NOTATION_") if f.notation else "standard",
            "minimum_fraction_digits": f.minimum_fraction_digits if f.HasField("minimum_fraction_digits") else None,
            "maximum_fraction_digits": f.maximum_fraction_digits if f.HasField("maximum_fraction_digits") else None,
            "unit": f.unit if f.HasField("unit") else None}


def chart_spec(c: blocks_pb2.Chart) -> dict:
    """A Chart as its chart/v1 spec, checked as a post keeps it."""
    s: dict = {"spec_version": charts.SPEC_VERSION, "type": word(B.Chart.Type, c.type, "TYPE_"), "title": c.title,
               "data": {"columns": list(c.data.columns), "rows": [plain(r) for r in c.data.rows]},
               "palette": word(B.Chart.Palette, c.palette, "PALETTE_") if c.palette else "categorical",
               "options": {"stacked": c.options.stacked, "normalized": c.options.normalized,
                           "grouped": c.options.grouped, "legend": c.options.legend,
                           "sorted_by": c.options.sorted_by if c.options.HasField("sorted_by") else None,
                           "sort_direction": "desc" if c.options.descending else "asc"},
               "encoding": {}}
    if c.HasField("description"):
        s["description"] = c.description
    for name in CHANNELS:
        if not c.encoding.HasField(name):
            continue
        ch = getattr(c.encoding, name)
        s["encoding"][name] = {"field": ch.field, "type": word(B.Chart.FieldType, ch.type, "FIELD_TYPE_"),
                               "label": ch.label if ch.HasField("label") else None,
                               "format": number_format_dict(ch.format) if ch.HasField("format") else None,
                               "timezone": ch.timezone if ch.HasField("timezone") else None,
                               "time_unit": word(B.Chart.TimeUnit, ch.time_unit, "TIME_UNIT_")
                               if ch.HasField("time_unit") else None}
    if c.HasField("tooltip"):
        t = c.tooltip
        s["tooltip"] = {"enabled": t.enabled if t.HasField("enabled") else True,
                        "mode": word(B.Chart.Tooltip.Mode, t.mode, "MODE_") if t.mode else None,
                        "fields": [{"field": f.field, "label": f.label if f.HasField("label") else None,
                                    "format": number_format_dict(f.format) if f.HasField("format") else None}
                                   for f in t.fields] or None,
                        "title": t.title if t.HasField("title") else None}
    if c.focus:
        s["focus"] = list(c.focus)
    if c.valence:
        s["valence"] = {k: word(B.Chart.Valence, v, "VALENCE_") for k, v in c.valence.items()}
    s["annotations"] = [{"label": a.label if a.HasField("label") else None, "x": plain(a.x) if a.HasField("x") else None,
                         "y": plain(a.y) if a.HasField("y") else None,
                         "series": a.series if a.HasField("series") else None,
                         "valence": word(B.Chart.Valence, a.valence, "VALENCE_") if a.valence else None}
                        for a in c.annotations]
    return charts.validate_spec(s)[0].model_dump(mode="json")


def chart_dict(c: blocks_pb2.Chart, put) -> None:
    tone = TONE_WORDS.get(c.tone)
    rows = [plain(r) for r in c.data.rows]
    if c.palette or c.type not in (B.Chart.TYPE_TABLE, B.Chart.TYPE_STAT):   # (a chart/v1 one, categorical unset)
        put("chart", spec=chart_spec(c))
    elif c.type == B.Chart.TYPE_TABLE:
        if len(c.data.row_ids) != len(rows):
            raise NoHome("a table's rows without their ids")
        put("table", columns=list(c.data.columns), rows=[{"id": i, "cells": r} for i, r in zip(c.data.row_ids, rows)],
            tap=c.tap or None)
    elif c.type == B.Chart.TYPE_STAT and len(rows) == 1:
        row = dict(zip(c.data.columns, rows[0]))
        if c.options.ring:
            of = c.options.max if c.options.HasField("max") else None
            fill = c.options.fill if c.options.HasField("fill") else row["value"] / of
            put("ring", value=row["value"], of=of, fill=fill, title=c.title, detail=row.get("detail"), tone=tone,
                link=c.link if c.HasField("link") else None)
        elif c.options.HasField("max"):
            put("meter", label=c.title, value=row["value"], max=c.options.max, note=row.get("note"), tone=tone)
        else:
            put("stat", label=c.title, value=row["value"], delta=row.get("delta"), tone=tone)
    else:
        raise NoHome("a chart with no palette that's no stat or table")


# ---------------------------------------------------------------- the same


def canonical(d):
    """A block dict as it's compared: a chart block's spec in its checked form, inside stacks and tabs too."""
    if not isinstance(d, dict):
        return d
    out = dict(d)
    if d.get("type") == "chart" and isinstance(d.get("spec"), dict):
        try:
            out["spec"] = charts.validate_spec(d["spec"])[0].model_dump(mode="json")
        except charts.ChartError:
            pass
    if isinstance(d.get("children"), list):
        out["children"] = [canonical(c) for c in d["children"]]
    if isinstance(d.get("tabs"), list):
        out["tabs"] = [{**t, "children": [canonical(c) for c in t.get("children") or []]} if isinstance(t, dict) else t
                       for t in d["tabs"]]
    return out


def empty(v) -> bool:
    return v is None or v == [] or v == {}


def same(a, b, key: str | None = None) -> bool:
    """a and b say the same to the apps (see the module): missing, null and empty alike, numbers by value, times by
    instant, a focus of one mark as a list of it."""
    if key == "focus":
        a, b, key = ([a] if isinstance(a, str) else a), ([b] if isinstance(b, str) else b), None
    if isinstance(a, dict) and isinstance(b, dict):
        keys = set(a) | set(b)
        return all(same(a.get(k), b.get(k), k) for k in keys if not (empty(a.get(k)) and empty(b.get(k))))
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(same(x, y, key) for x, y in zip(a, b))
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if number(a) and number(b):
        return a == b
    if key == "at" and isinstance(a, str) and isinstance(b, str) and a != b:
        try:
            return stamp(a) == stamp(b)
        except ValueError:
            return False
    return a == b and not (empty(a) != empty(b))


def handles(blocks) -> set[str]:
    """The handles today's blocks name (a list item's avatar, a timeline event's who), to look up once."""
    out: set[str] = set()
    todo = list(blocks if isinstance(blocks, list) else [])
    while todo:
        b = todo.pop()
        if not isinstance(b, dict):
            continue
        for i in b.get("items") or []:
            if isinstance(i, dict) and isinstance(i.get("avatar"), str):
                out.add(i["avatar"])
        for e in b.get("events") or []:
            if isinstance(e, dict) and isinstance(e.get("who"), str):
                out.add(e["who"])
        todo.extend(b.get("children") or [])
        for t in b.get("tabs") or []:
            if isinstance(t, dict):
                todo.extend(t.get("children") or [])
    return out
