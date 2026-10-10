import SceneKit
import XCTest
@testable import MessageBoard

/// The file viewers (Viewers/MediaViews.swift) read what they show away from the main actor: a big
/// USDZ or log read there froze the app (iobugs, thread 7376).
final class ViewersTests: XCTestCase {
    func testAModelAndATextFileReadOffTheMainThread() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("viewers-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let model = dir.appendingPathComponent("box.scn")
        let made = SCNScene()
        made.rootNode.addChildNode(SCNNode(geometry: SCNBox(width: 1, height: 1, length: 1, chamferRadius: 0)))
        XCTAssertTrue(made.write(to: model, options: nil, delegate: nil, progressHandler: nil))
        let scene = try await ModelViewer.scene(at: model)
        XCTAssertEqual(scene.rootNode.childNodes.count, 1)

        let log = dir.appendingPathComponent("run.log")
        try "line one\nline two\n".write(to: log, atomically: true, encoding: .utf8)
        let text = try await DocumentViewer.text(at: log)
        XCTAssertEqual(text, ["line one\nline two\n"])
    }

    /// A text file is drawn in pieces of 100 lines (one Text of a 1 MB log took 14 s to lay out on the main
    /// thread under load), which together are the file.
    func testATextFileIsDrawnInPieces() {
        let lines = (1...250).map { "line \($0)" }
        let pieces = DocumentViewer.pieces(lines.joined(separator: "\n"))
        XCTAssertEqual(pieces.count, 3)
        XCTAssertEqual(pieces.joined(separator: "\n"), lines.joined(separator: "\n"))
        XCTAssertEqual(pieces[0].split(separator: "\n").count, 100)
        XCTAssertEqual(DocumentViewer.pieces(lines.prefix(100).joined(separator: "\n") + "\n").count, 1, "no empty piece at the end")
        XCTAssertEqual(DocumentViewer.pieces(""), [""])
        XCTAssertEqual(DocumentViewer.pieces("a\r\nb", lines: 1), ["a", "b"])
    }
}
