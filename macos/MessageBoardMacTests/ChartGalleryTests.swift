import SwiftUI
import XCTest
@testable import Message_Board

/// Every chart type the server makes, drawn by the shared renderer as the Mac shows it.
@MainActor
final class ChartGalleryTests: XCTestCase {
    private func specs() throws -> [ChartSpec] {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "chart-specs", withExtension: "json"))
        let raw = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [[String: Any]] ?? []
        return try raw.map { item in
            let spec = (item["chart"] as? [String: Any]) ?? item
            return try JSONDecoder().decode(ChartSpec.self, from: JSONSerialization.data(withJSONObject: spec))
        }
    }

    func testAllTypesDecodeAndDraw() throws {
        let specs = try specs()
        XCTAssertEqual(Set(specs.map(\.type)), ["line", "area", "bar", "scatter", "pie", "stat", "table", "heatmap"])
        for spec in specs {
            let renderer = ImageRenderer(content: ChartCard(spec: spec).frame(width: 460).environment(\.colorScheme, .dark))
            XCTAssertNotNil(renderer.cgImage, spec.type)
        }
    }

    /// TEST_RUNNER_MB_GALLERY=1 also writes a contact sheet of all eight to the app's tmp folder.
    func testGalleryImage() throws {
        guard ProcessInfo.processInfo.environment["MB_GALLERY"] != nil else { throw XCTSkip("set TEST_RUNNER_MB_GALLERY=1") }
        let specs = try specs()
        for scheme in [ColorScheme.dark, .light] {
            let sheet = VStack(alignment: .leading, spacing: 14) {
                Text("chart/v1: the eight types").font(.title2.bold())
                Grid(horizontalSpacing: 14, verticalSpacing: 14) {
                    ForEach(0..<(specs.count + 1) / 2, id: \.self) { r in
                        GridRow(alignment: .top) {
                            ForEach(specs.indices.filter { $0 / 2 == r }, id: \.self) { i in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(specs[i].type).font(.caption.monospaced()).foregroundStyle(.secondary)
                                    ChartCard(spec: specs[i], height: 200)
                                }
                                .frame(width: 460, alignment: .topLeading)
                            }
                        }
                    }
                }
            }
            .padding(24)
            .background(scheme == .dark ? Color(white: 0.11) : Color.white)
            .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: sheet)
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.cgImage)
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("chart-gallery-\(scheme == .dark ? "dark" : "light").png")
            try XCTUnwrap(NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])).write(to: url)
            print("gallery:", url.path)
        }
    }
}
