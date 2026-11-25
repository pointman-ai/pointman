import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a pane with every type of block draws, live and with its node away, and drawing
/// sends nothing but a `more` list's `scroll_end` (and that only while live).
@MainActor
final class PaneBlocksViewTests: XCTestCase {
    func content(selected: String) throws -> [PaneBlock] {
        var content = try PaneFixture.everyType(Bundle(for: Self.self))
        content = Self.set(content, block: "shot", "file", .string("https://example.invalid/shot.png"))  // a web image: drawing it asks no board
        content = Self.set(content, block: "tabs", "selected", .string(selected))
        let (blocks, problems) = PaneBlocks.decode(content)
        XCTAssertEqual(problems, [])
        XCTAssertEqual(blocks.count, 13)
        return blocks
    }

    /// `content` with one field of the block with that id set, wherever the block is.
    static func set(_ content: JSONValue, block id: String, _ key: String, _ value: JSONValue) -> JSONValue {
        switch content {
        case .array(let a): return .array(a.map { set($0, block: id, key, value) })
        case .object(var o):
            if o["id"] == .string(id), o["type"] != nil { o[key] = value; return .object(o) }
            return .object(o.mapValues { set($0, block: id, key, value) })
        default: return content
        }
    }

    func testEveryTypeDraws() throws {
        var sent: [PaneInput] = []
        for (tab, enabled) in [("files", true), ("talk", true), ("files", false)] {
            let before = sent.count
            let view = PaneBlocksView(blocks: try content(selected: tab), enabled: enabled, problems: ["x (stat): no value"]) {
                sent.append($0)
            }
            let png = try draw(view.environment(AppModel()), name: "pane-blocks-\(tab)-\(enabled ? "live" : "away")")
            XCTAssertGreaterThan(png.count, 10_000, "it drew something")
            if !enabled { XCTAssertEqual(sent.count, before, "nothing goes out while the node is away") }
        }
        XCTAssertTrue(sent.allSatisfy { $0 == .scrollEnd(block: "commits") }, "\(sent)")
    }

    /// What an extension can send that the node lets through (iobugs, channel 7376): a table with no columns
    /// drew -1 rows and crashed the app; a chart with a row shorter than its columns read past the row's end.
    /// The table draws (empty) and the chart is left out as a problem, as core leaves out a posted one.
    func testATableWithNoColumnsDrawsAndARaggedChartIsAProblem() throws {
        guard case .object(var spec) = try PaneFixture.chart(Bundle(for: Self.self)),
              case .object(var data)? = spec["data"], case .array(var rows)? = data["rows"],
              case .array(let first)? = rows.first else { return XCTFail("the fixture's chart has rows") }
        rows[0] = .array(Array(first.dropLast()))
        data["rows"] = .array(rows)
        spec["data"] = .object(data)
        let (blocks, problems) = PaneBlocks.decode(.array([
            PaneFixture.json(#"{"type": "table", "id": "none", "columns": [], "rows": []}"#),
            PaneFixture.json(#"{"type": "table", "id": "empty", "columns": [], "rows": [{"id": "r", "cells": [1, 2]}]}"#),
            .object(["type": .string("chart"), "id": .string("ragged"), "spec": .object(spec)]),
        ]))
        XCTAssertEqual(blocks.map(\.id), ["none", "empty"])
        XCTAssertEqual(problems, ["ragged (chart): spec isn't a chart/v1 spec"])
        let png = try draw(PaneBlocksView(blocks: blocks, enabled: true, problems: []) { _ in }.environment(AppModel()),
                           name: "pane-blocks-no-columns")
        XCTAssertGreaterThan(png.count, 0)
    }

    /// The view drawn in a window off screen, as a PNG (also left in the temporary folder, to look at).
    private func draw(_ view: some View, name: String) throws -> Data {
        #if os(macOS)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 760, height: 2600),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        window.displayIfNeeded()
        let host = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        window.orderOut(nil)
        window.contentView = nil
        #else
        let host = UIHostingController(rootView: view)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 2600))
        window.rootViewController = host
        window.isHidden = false
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        host.view.layoutIfNeeded()
        let png = UIGraphicsImageRenderer(bounds: host.view.bounds).pngData { _ in
            host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true)
        }
        window.isHidden = true
        #endif
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(name).png")
        try? png.write(to: url)
        print("drew \(url.path)")
        return png
    }
}
