import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A pane's frames as the tests write them: stream.proto's Frame in protobuf's JSON, as the wire has it (StreamFrames).
enum PaneFrames {
    /// A frame from its JSON; one that doesn't read as a Frame stops the test run (a test's own mistake).
    static func frame(_ json: [String: Any]) -> Frame {
        guard let data = try? JSONSerialization.data(withJSONObject: json), let frame = StreamFrames.frame(data) else {
            fatalError("not a Frame: \(json)")
        }
        return frame
    }

    /// `pane` with its op (`set`, `edit`, `refused`, `file`) as `body`; seq 0 left out, as the wire leaves it.
    static func pane(_ id: String, seq: UInt64, _ op: String, _ body: [String: Any]) -> Frame {
        var p: [String: Any] = ["id": ["value": id], op: body]
        if let seq = StreamFrames.text(seq) { p["seq"] = seq }
        return frame(["pane": p])
    }

    /// A blocks pane's whole content: each block as blocks.proto's (`{"name": "t", "text": {"markdown": …}}`).
    static func set(_ id: String, seq: UInt64, blocks: [[String: Any]]) -> Frame {
        pane(id, seq: seq, "set", blocks.isEmpty ? [:] : ["blocks": blocks])
    }

    static func set(_ id: String, seq: UInt64, board: [String: Any]) -> Frame { pane(id, seq: seq, "set", ["board": board]) }

    /// Edits, each panes.proto's PaneEdit (`{"replace": {"block": …}}`, `{"putItems": {"block": "l", "items": […]}}`).
    static func edit(_ id: String, seq: UInt64, _ edits: [[String: Any]]) -> Frame { pane(id, seq: seq, "edit", ["edits": edits]) }

    /// `paneCtl` with its op as `body`.
    static func ctl(_ id: String, _ op: String, _ body: [String: Any] = [:]) -> Frame {
        frame(["paneCtl": ["id": ["value": id], op: body]])
    }

    /// `opened` in `format` (`blocks`, `board`, `page`, `video`), with whatever else it says.
    static func opened(_ id: String, _ format: String, _ more: [String: Any] = [:]) -> Frame {
        ctl(id, "opened", more.merging(["format": "PANE_FORMAT_" + format.uppercased()]) { _, new in new })
    }

    /// A text block as blocks.proto's.
    static func text(_ name: String, _ markdown: String) -> [String: Any] { ["name": name, "text": ["markdown": markdown]] }

    /// A sent input's event as the node reads it: its fields, and its `kind`.
    static func event(_ frame: Frame) -> [String: Any]? {
        guard let input = frame.pane?.input else { return nil }
        var event = (json(frame)["pane"] as? [String: Any])?["input"].flatMap { ($0 as? [String: Any])?["fields"] as? [String: Any] } ?? [:]
        event["kind"] = input.kind
        return event
    }

    /// A sent input's event as sorted JSON text (its fields and `kind`), its numbers as the wire writes them: read back
    /// without JSONSerialization, which writes 0.9877 as 0.98770000000000002.
    static func eventText(_ frame: Frame) -> String? {
        guard let input = frame.pane?.input, let kind = input.kind else { return nil }
        var event: [String: JSONValue] = input.fields.flatMap { try? BoardV1.protoEncoder.encode($0) }
            .flatMap { try? JSONDecoder().decode([String: JSONValue].self, from: $0) } ?? [:]
        event["kind"] = .string(kind)
        let sorted = JSONEncoder()
        sorted.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return (try? sorted.encode(event)).map { String(decoding: $0, as: UTF8.self) }
    }

    /// A frame as its JSON, to look into.
    static func json(_ frame: Frame) -> [String: Any] {
        StreamFrames.data(frame).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
    }
}
