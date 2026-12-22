import Foundation

// blocks.proto's Block, as the typed calls send a post's or a pane's blocks, back as today's block dicts (blocks v2,
// docs/dev/panes.md), which PaneBlocks and PostComponents read (TYPES-11). Core's typed/blocks.py `block_dict` in
// Swift, the same rules: each family to today's kind, an extension's Custom block to its own type with its fields,
// and a family today's blocks have no kind for left out (as a block type the app doesn't know is).

enum TypedBlocks {
    typealias Block = Components.Schemas.Block

    /// One block as today's dict: `{"type": "table", "id": …, …}`. nil for what today's blocks can't say.
    static func dict(_ b: Block, linked: Linked = .none) -> JSONValue? {
        var out: [String: JSONValue] = [:]
        // its id: the name a Today section or a panel gives it, else core's own (a post's blocks have only that: MB-633)
        let key = b.name ?? b.id
        func put(_ type: String, _ fields: [String: JSONValue?]) {
            out["type"] = .string(type)
            if let key { out["id"] = .string(key) }
            for (key, value) in fields { if let value { out[key] = value } }
        }
        if let c = b.custom {
            // an extension's own block, its fields kept as a Struct in the Any (`{"@type": …Struct, "value": {…}}`)
            guard let type = c._type, let any = c.value.flatMap(V1Models.json), case .object(let o) = any,
                  case .object(let fields)? = o["value"] else { return nil }
            var d = fields
            d["type"] = .string(type)
            if let key { d["id"] = .string(key) }
            return .object(d)
        } else if let s = b.layout?.stack {
            put("stack", ["children": .array((s.children ?? []).compactMap { dict($0, linked: linked) }),
                          "axis": s.horizontal == true ? .string("h") : nil, "gap": s.gap.map(JSONValue.number)])
        } else if let t = b.layout?.tabs {
            put("tabs", ["tabs": .array((t.tabs ?? []).map { tab in
                .object(["id": .string(tab.id ?? ""), "title": .string(tab.title ?? ""),
                         "children": .array((tab.children ?? []).compactMap { dict($0, linked: linked) })])
            }), "selected": t.selected.map(JSONValue.string)])
        } else if let text = b.text, let h = text.heading {
            put("heading", ["text": .string(text.markdown ?? ""), "level": h.level.flatMap { $0 == 0 ? nil : .number(Double($0)) },
                            "subtitle": h.subtitle.map(JSONValue.string)])
        } else if let text = b.text {
            put("text", ["markdown": .string(text.markdown ?? "")])
        } else if let c = b.chart {
            guard chart(c, put) else { return nil }
        } else if let l = b.list, l.style == "STYLE_TIMELINE" {
            put("timeline", ["events": .array((l.items ?? []).map { i in
                .object(compact(["id": .string(i.id ?? ""), "at": i.at.map { .string(stamp($0)) },
                                 "who": linked.member(i.who)?.handle.map(JSONValue.string), "kind": i.badge.map(JSONValue.string),
                                 "markdown": i.markdown.map(JSONValue.string)]))
            })])
        } else if let l = b.list {
            let style = BoardV1.word(l.style, "STYLE_")
            put("list", ["style": style == nil || style == "rows" ? nil : .string(style!),
                         "limit": l.limit.map { .number(Double($0)) },
                         "page": l.page.map { .number(Double($0)) }, "tap": l.tap == true ? .bool(true) : nil,
                         "more": l.more == true ? .bool(true) : nil, "items": .array((l.items ?? []).map { item($0, linked) })])
        } else if let i = b.input {
            input(i, put)
        } else if let s = b.code?.source {
            let lines: JSONValue? = s.toLine.map { .array([.number(Double(s.fromLine ?? 0)), .number(Double($0))]) }
                ?? s.fromLine.map { .array([.number(Double($0))]) }
            put("code", ["text": .string(s.text ?? ""), "language": s.language.map(JSONValue.string),
                         "path": s.path.map(JSONValue.string), "lines": lines, "start": s.firstLine.map { .number(Double($0)) }])
        } else if let d = b.code?.diff {
            put("diff", ["files": .array((d.files ?? []).map { f in
                .object(compact(["path": .string(f.path ?? ""), "previous_path": f.previousPath.map(JSONValue.string),
                                 "status": f.status.flatMap { $0.isEmpty ? nil : .string($0) },
                                 "additions": f.additions.flatMap { $0 == 0 ? nil : .number(Double($0)) },
                                 "deletions": f.deletions.flatMap { $0 == 0 ? nil : .number(Double($0)) },
                                 "patch": f.patch.flatMap { $0.isEmpty ? nil : .string($0) }]))
            })])
        } else if let files = b.files?.files {
            // an image block (one file, its size): more files are the post's attachments, not a block
            guard files.count == 1, let f = files.first, let n = f.file?.number else { return nil }
            put("image", ["file": .string("asset_\(n)"), "alt": f.alt.map(JSONValue.string),
                          "width": f.width.map(JSONValue.number), "height": f.height.map(JSONValue.number)])
        } else if let e = b.empty {
            put("empty", ["title": e.title.flatMap { $0.isEmpty ? nil : .string($0) }, "note": e.note.map(JSONValue.string)])
        } else if let v = b.view {
            if let w = v.waterfall {
                put("waterfall", waterfall(w))
            } else if let t = v.traces {
                put("traces", traces(t))
            } else if let r = v.review, case .object(let fields)? = V1Models.json(r) {
                put("review", fields)
            } else {
                return nil
            }
        } else {
            return nil   // an Ask, a Spawn or a family newer than this app: the post draws those itself, or not at all
        }
        return .object(out)
    }

    /// A view as a pane draws it: a channel's waterfall, or the traces list (GetTrace's and ListTraces', MB-1007).
    static func kind(_ v: Components.Schemas.View) -> PaneBlock.Kind? {
        dict(Block(id: "trace", view: v)).flatMap { PaneBlocks.decode($0).blocks.first?.kind }
    }

    private static func compact(_ d: [String: JSONValue?]) -> [String: JSONValue] { d.compactMapValues { $0 } }

    /// An enum's word as core's `word` writes it, `unspecified` for none.
    private static func word(_ value: String?, _ prefix: String) -> JSONValue { .string(BoardV1.word(value, prefix) ?? "unspecified") }

    /// An int64, which protobuf's JSON writes as text, as a number.
    private static func count(_ text: String?) -> JSONValue? { text.flatMap(Double.init).map(JSONValue.number) }

    /// core's `totals_dict`: every count, a zero too.
    private static func totals(_ t: Components.Schemas.WaterfallViewTotals?) -> JSONValue {
        .object(["ms": count(t?.ms) ?? .number(0), "cost_usd": .number(t?.costUsd ?? 0), "tokens": count(t?.tokens) ?? .number(0),
                 "tokens_cached": count(t?.tokensCached) ?? .number(0), "llm_calls": count(t?.llmCalls) ?? .number(0),
                 "tool_calls": count(t?.toolCalls) ?? .number(0), "errors": count(t?.errors) ?? .number(0)])
    }

    /// core's `waterfall_dict`: a run's spans as the waterfall block draws them (EXT-54, docs/dev/panes.md).
    private static func waterfall(_ v: Components.Schemas.WaterfallView) -> [String: JSONValue?] {
        let spans: [JSONValue] = (v.spans ?? []).map { sp in
            var x = compact(["id": .string(sp.id ?? ""), "parent": sp.parent.map(JSONValue.string), "kind": word(sp.kind, "KIND_"),
                             "name": .string(sp.name ?? ""), "start_ms": count(sp.startMs) ?? .number(0), "state": word(sp.state, "STATE_"),
                             "agent": sp.agent?.name.map(JSONValue.string)])
            for (key, text) in [("detail", sp.detail), ("model", sp.model), ("service", sp.service), ("input", sp.input),
                                ("output", sp.output)] {
                if let text { x[key] = .string(text) }
            }
            for (key, n) in [("end_ms", count(sp.endMs)), ("cost_usd", sp.costUsd.map(JSONValue.number)), ("tokens_in", count(sp.tokensIn)),
                             ("tokens_out", count(sp.tokensOut)), ("tokens_cached", count(sp.tokensCached))] {
                if let n { x[key] = n }
            }
            return .object(x)
        }
        return ["title": .string(v.title ?? ""), "state": word(v.state, "STATE_"), "totals": totals(v.totals),
                "started": v.started.map { JSONValue.string(stamp($0)) }, "compact": v.compact == true ? JSONValue.bool(true) : nil,
                "channel": v.channel?.number.map { JSONValue.number(Double($0)) }, "machine": MachineNames.shared.key(v.machine).map(JSONValue.string),
                "spans": .array(spans)]
    }

    /// core's `traces_dict`: the runs a machine lists, each a row the navigator draws (EXT-70).
    private static func traces(_ v: Components.Schemas.TracesView) -> [String: JSONValue?] {
        let items: [JSONValue] = (v.items ?? []).map { r in
            .object(compact(["id": .string(r.id ?? ""), "channel": .number(Double(r.channel?.number ?? 0)), "title": .string(r.title ?? ""),
                             "state": word(r.state, "STATE_"), "start": r.start.map { JSONValue.string(stamp($0)) },
                             "end": r.end.map { JSONValue.string(stamp($0)) },
                             "agents": .array((r.agents ?? []).compactMap { $0.name.map(JSONValue.string) }),
                             "machines": .array((r.machines ?? []).compactMap { MachineNames.shared.key($0).map(JSONValue.string) }),
                             "totals": totals(r.totals)]))
        }
        return ["days": .number(Double(v.days ?? 0)), "more": .bool(v.more ?? false), "loading": .bool(v.loading ?? false),
                "items": .array(items)]
    }

    private static func stamp(_ date: Date) -> String { (try? ProtoDates().encode(date)) ?? "" }

    private static func tone(_ t: String?) -> JSONValue? { BoardV1.word(t, "TONE_").map(JSONValue.string) }

    private static func item(_ i: Components.Schemas.ListItem, _ linked: Linked) -> JSONValue {
        var d: [String: JSONValue] = ["id": .string(i.id ?? ""), "title": .string(i.title ?? "")]
        for (key, value) in [("subtitle", i.subtitle), ("link", i.link), ("badge", i.badge), ("icon", i.icon),
                             ("context", i.context), ("note", i.note)] {
            if let value { d[key] = .string(value) }
        }
        d["tone"] = tone(i.tone)
        d["at"] = i.at.map { .string(stamp($0)) }
        d["avatar"] = linked.member(i.who)?.handle.map(JSONValue.string)
        if let swipe = i.swipe, !swipe.isEmpty { d["swipe"] = .array(swipe.map(button)) }
        return .object(d)
    }

    private static func button(_ b: Components.Schemas.InputActionsButton) -> JSONValue {
        .object(compact(["id": .string(b.id ?? ""), "title": .string(b.title ?? ""), "tone": tone(b.tone),
                         "confirm": b.confirm.map(JSONValue.string)]))
    }

    private static func input(_ i: Components.Schemas.Input, _ put: (String, [String: JSONValue?]) -> Void) {
        if let c = i.checklist {
            put("checklist", ["items": .array((c.items ?? []).map { x in
                .object(compact(["id": .string(x.id ?? ""), "text": .string(x.text ?? ""),
                                 "done": x.done == true ? .bool(true) : nil, "link": x.link.map(JSONValue.string)]))
            }), "add": c.add == true ? .object(compact(["placeholder": c.placeholder.map(JSONValue.string)])) : nil,
                "reorder": c.reorder == true ? .bool(true) : nil])
        } else if let a = i.actions {
            put("actions", ["buttons": .array((a.buttons ?? []).map(button))])
        } else if let f = i.form {
            put("form", ["submit": f.submit.flatMap { $0.isEmpty ? nil : .string($0) }, "fields": .array((f.fields ?? []).map { x in
                .object(compact(["id": .string(x.id ?? ""), "kind": BoardV1.word(x.kind, "KIND_").map { .string($0.replacingOccurrences(of: "_", with: "-")) },
                                 "label": x.label.flatMap { $0.isEmpty ? nil : .string($0) }, "value": x.value.map(JSONValue.string),
                                 "choices": (x.choices ?? []).isEmpty ? nil : .array(x.choices!.map(JSONValue.string))]))
            })])
        } else if let c = i.credential {
            put("credential", ["form": .string(c.form ?? ""), "title": c.title.flatMap { $0.isEmpty ? nil : .string($0) },
                               "label": c.label.flatMap { $0.isEmpty ? nil : .string($0) }])
        }
    }

    // MARK: charts

    /// A Chart as the block it was: a chart (it says its palette), a table, a ring, a meter or a stat. false for a
    /// chart today's blocks can't say (no palette, not a stat or a table).
    private static func chart(_ c: Components.Schemas.Chart, _ put: (String, [String: JSONValue?]) -> Void) -> Bool {
        let rows = (c.data?.rows ?? []).map { $0.map { V1Models.json($0) ?? .null } }
        let columns = c.data?.columns ?? []
        if c.palette != nil, c.palette != "PALETTE_UNSPECIFIED" {
            put("chart", ["spec": spec(c)])
        } else if c._type == "TYPE_TABLE" {
            let ids = c.data?.rowIds ?? []
            guard ids.count == rows.count else { return false }
            put("table", ["columns": .array(columns.map(JSONValue.string)),
                          "rows": .array(zip(ids, rows).map { .object(["id": .string($0), "cells": .array($1)]) }),
                          "tap": c.tap == true ? .bool(true) : nil])
        } else if c._type == "TYPE_STAT", rows.count == 1 {
            let row = Dictionary(zip(columns, rows[0]), uniquingKeysWith: { a, _ in a })
            let value = row["value"] ?? .null
            let shade = tone(c.tone)
            if c.options?.ring == true {
                let of = c.options?.max
                let fill = c.options?.fill ?? of.flatMap { max in value.double.map { $0 / max } }
                put("ring", ["value": value, "of": of.map(JSONValue.number), "fill": fill.map(JSONValue.number),
                             "title": .string(c.title ?? ""), "detail": row["detail"], "tone": shade, "link": c.link.map(JSONValue.string)])
            } else if let max = c.options?.max {
                put("meter", ["label": .string(c.title ?? ""), "value": value, "max": .number(max), "note": row["note"], "tone": shade])
            } else {
                put("stat", ["label": .string(c.title ?? ""), "value": value, "delta": row["delta"], "tone": shade])
            }
        } else {
            return false
        }
        return true
    }

    /// A Chart as its chart/v1 spec, every field filled as core keeps a posted chart's (charts.py's defaults).
    static func spec(_ c: Components.Schemas.Chart) -> JSONValue {
        func word(_ v: String?, _ prefix: String, or fallback: String? = nil) -> JSONValue {
            (BoardV1.word(v, prefix) ?? fallback).map(JSONValue.string) ?? .null
        }
        func format(_ f: Components.Schemas.ChartNumberFormat?) -> JSONValue {
            guard let f else { return .null }
            return .object(["style": word(f.style, "STYLE_", or: "decimal"), "currency": f.currency.map(JSONValue.string) ?? .null,
                            "notation": word(f.notation, "NOTATION_", or: "standard"),
                            "minimum_fraction_digits": f.minimumFractionDigits.map { .number(Double($0)) } ?? .null,
                            "maximum_fraction_digits": f.maximumFractionDigits.map { .number(Double($0)) } ?? .null,
                            "unit": f.unit.map(JSONValue.string) ?? .null])
        }
        let o = c.options
        var s: [String: JSONValue] = [
            "spec_version": .number(1), "type": word(c._type, "TYPE_"), "title": .string(c.title ?? ""),
            "description": c.description.map(JSONValue.string) ?? .null,
            "data": .object(["columns": .array((c.data?.columns ?? []).map(JSONValue.string)),
                             "rows": .array((c.data?.rows ?? []).map { .array($0.map { V1Models.json($0) ?? .null }) })]),
            "palette": word(c.palette, "PALETTE_", or: "categorical"),
            "options": .object(["stacked": .bool(o?.stacked ?? false), "normalized": .bool(o?.normalized ?? false),
                                "grouped": .bool(o?.grouped ?? false), "legend": .bool(o?.legend ?? false),
                                "sorted_by": o?.sortedBy.map(JSONValue.string) ?? .null,
                                "sort_direction": .string(o?.descending == true ? "desc" : "asc")]),
            "annotations": .array((c.annotations ?? []).map { a in
                .object(["label": a.label.map(JSONValue.string) ?? .null, "x": a.x.flatMap(V1Models.json) ?? .null,
                         "y": a.y.flatMap(V1Models.json) ?? .null, "series": a.series.map(JSONValue.string) ?? .null,
                         "valence": BoardV1.word(a.valence, "VALENCE_").map(JSONValue.string) ?? .null])
            })]
        var encoding: [String: JSONValue] = [:]
        let e = c.encoding
        for (name, channel) in [("x", e?.x), ("y", e?.y), ("series", e?.series), ("size", e?.size), ("label", e?.label),
                                ("x2", e?.x2), ("z", e?.z)] {
            guard let ch = channel else { continue }
            encoding[name] = .object(["field": .string(ch.field ?? ""), "type": word(ch._type, "FIELD_TYPE_"),
                                      "label": ch.label.map(JSONValue.string) ?? .null, "format": format(ch.format),
                                      "timezone": ch.timezone.map(JSONValue.string) ?? .null,
                                      "time_unit": word(ch.timeUnit, "TIME_UNIT_")])
        }
        s["encoding"] = .object(encoding)
        if let t = c.tooltip {
            s["tooltip"] = .object(["enabled": .bool(t.enabled ?? true), "mode": word(t.mode, "MODE_"),
                                    "fields": (t.fields ?? []).isEmpty ? .null : .array(t.fields!.map { f in
                                        .object(["field": .string(f.field ?? ""), "label": f.label.map(JSONValue.string) ?? .null,
                                                 "format": format(f.format)])
                                    }), "title": t.title.map(JSONValue.string) ?? .null])
        }
        if let focus = c.focus, !focus.isEmpty { s["focus"] = .array(focus.map(JSONValue.string)) }
        if let valence = c.valence.flatMap(V1Models.json), case .object(let v) = valence, !v.isEmpty {
            s["valence"] = .object(v.mapValues { BoardV1.word($0.string, "VALENCE_").map(JSONValue.string) ?? $0 })
        }
        return .object(s)
    }
}
