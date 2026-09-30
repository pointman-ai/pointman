import SwiftUI
import XCTest
@testable import MessageBoard

/// Charts decode exactly what the server stores (chart-specs.json is the server's own output for one
/// spec of each type) and draw. With TEST_RUNNER_CHART_SNAPSHOTS=<folder>, each is saved as a PNG to look at.
@MainActor
final class ChartTests: XCTestCase {
    private func specs() throws -> [(raw: JSONValue, spec: ChartSpec)] {
        let url = try XCTUnwrap(Bundle(for: ChartTests.self).url(forResource: "chart-specs", withExtension: "json"))
        let all = try JSONDecoder().decode([JSONValue].self, from: Data(contentsOf: url))
        return try all.map { raw in
            (raw, try JSONDecoder().decode(ChartSpec.self, from: JSONEncoder().encode(raw)))
        }
    }

    func testDecodesTheServersSpecs() throws {
        let specs = try specs().map(\.spec)
        XCTAssertEqual(specs.map(\.type), ["line", "bar", "area", "scatter", "pie", "heatmap", "stat", "table"])
        let line = specs[0]
        XCTAssertEqual(line.focused, ["b"])
        XCTAssertEqual(line.annotations.first?.y, .number(0.5))
        XCTAssertEqual(line.emphasis("a"), 0.3)
        XCTAssertEqual(specs[1].valence?["EU"], "negative")
        XCTAssertTrue(specs[1].options.grouped)
        XCTAssertEqual(specs[2].encoding.x?.timeUnit, "month")
        XCTAssertNotNil(specs[2].data.rows.first?.first?.date)
        XCTAssertEqual(ChartFormat.number(0.62, specs[6].tooltip?.fields?.last?.format), "62%")
    }

    func testAPostCarriesItsChart() throws {
        let raw = try specs()[0].raw
        let json: [String: Any] = [
            "id": 1, "channel_id": 1, "thread_id": NSNull(), "body": "Loss by step", "kind": "chart",
            "created_at": 0, "edited_at": NSNull(), "deleted": false, "reply_count": 0,
            "attachments": [], "attachment_count": 0, "reactions": [], "mentions": [],
            "meta": ["chart": try JSONSerialization.jsonObject(with: JSONEncoder().encode(raw))],
        ]
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase   // as API decodes; it leaves meta's keys alone
        let message = try decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(message.chart?.title, "Loss by step")
        XCTAssertNil(message.chartCaption)    // a body that's only the title isn't shown twice
    }

    func testEveryTypeDraws() throws {
        let folder = ProcessInfo.processInfo.environment["CHART_SNAPSHOTS"].map { URL(fileURLWithPath: $0) }
        for (i, item) in try specs().enumerated() {
            let renderer = ImageRenderer(content: ChartCard(spec: item.spec).frame(width: 360).padding(8)
                .background(Color.white).environment(\.colorScheme, .light))
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.uiImage, item.spec.type)
            XCTAssertGreaterThan(image.size.height, 100, item.spec.type)
            if let folder, let png = image.pngData() {
                try png.write(to: folder.appendingPathComponent("\(i)-\(item.spec.type).png"))
            }
        }
    }
}
