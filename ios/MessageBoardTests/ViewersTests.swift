import AVFoundation
import SceneKit
import XCTest
@testable import MessageBoard

/// The file viewers (Viewers/MediaViews.swift) read what they show away from the main actor: a big
/// USDZ or log read there froze the app (iobugs, channel 7376).
final class ViewersTests: XCTestCase {
    func testAModelAndATextFileReadOffTheMainChannel() async throws {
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
    /// channel under load), which together are the file.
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

    /// A file shared as it is (kind "other", one original with role "file": `media::as_is` on the node) shows by
    /// what it is, from its mime, or its name when the mime says nothing (James, 1018 [10831]: an mp4 was an empty box).
    func testAFileSharedAsItIsShowsByWhatItIs() {
        XCTAssertEqual(AsIs.of(mime: "video/mp4", name: "meter-test.mp4"), .video)
        XCTAssertEqual(AsIs.of(mime: "video/quicktime", name: "take.mov"), .video)
        XCTAssertEqual(AsIs.of(mime: "Video/MP4; codecs=avc1", name: "x"), .video)
        XCTAssertEqual(AsIs.of(mime: "image/png", name: "still.png"), .image)
        XCTAssertEqual(AsIs.of(mime: "image/heic", name: "photo.heic"), .image)
        XCTAssertEqual(AsIs.of(mime: "audio/mpeg", name: "mix.mp3"), .audio)
        XCTAssertEqual(AsIs.of(mime: "audio/wav", name: "mix.wav"), .audio)
        XCTAssertEqual(AsIs.of(mime: "audio/mp4", name: "mix.m4a"), .audio)
        XCTAssertEqual(AsIs.of(mime: "application/zip", name: "frames.zip"), .file)
        XCTAssertEqual(AsIs.of(mime: "application/pdf", name: "brief.pdf"), .file)
        XCTAssertEqual(AsIs.of(mime: "application/octet-stream", name: "scene.blend"), .file)
        XCTAssertEqual(AsIs.of(mime: "image/vnd.adobe.photoshop.nope", name: "x.nope"), .file, "an image this device can't draw")
        // no mime, or a generic one: its name says
        XCTAssertEqual(AsIs.of(mime: nil, name: "clip.mov"), .video)
        XCTAssertEqual(AsIs.of(mime: "application/octet-stream", name: "song.mp3"), .audio)
        XCTAssertEqual(AsIs.of(mime: "", name: "frame.jpg"), .image)
        XCTAssertEqual(AsIs.of(mime: nil, name: "README"), .file)
    }

    /// Which versions count as shared as is, and what their attachment shows as.
    func testAnAttachmentShowsByItsVersionsFile() throws {
        func attachment(kind: String, files: [[String: Any]]) throws -> Attachment {
            let version: [String: Any] = ["id": 1930, "asset_id": 1741, "number": 1, "created_at": 0, "meta": [:],
                                          "note_count": 0, "files": files]
            let json: [String: Any] = ["asset": ["id": 1741, "path": "loft-shots/angles/post/meter-test.mp4", "title": "meter-test.mp4",
                                                 "kind": kind, "project": ["slug": "loft-shots", "name": "loft-shots"],
                                                 "created_at": 0, "updated_at": 0, "version_count": 1, "open_notes": 0],
                                       "version": version]
            return try API.decoder.decode(Attachment.self, from: JSONSerialization.data(withJSONObject: json))
        }
        func file(_ role: String, _ name: String, _ mime: String) -> [String: Any] {
            ["role": role, "name": name, "mime": mime, "size": 712_000, "sha256": "\(role)\(name)", "url": "/media/\(name)"]
        }

        let mp4 = try attachment(kind: "other", files: [file("file", "meter-test.mp4", "video/mp4")])
        XCTAssertEqual(mp4.version?.original?.name, "meter-test.mp4")
        XCTAssertEqual(mp4.shows, "video")
        XCTAssertEqual(mp4.version?.videoFile?.name, "meter-test.mp4", "plays its original")
        XCTAssertNil(mp4.fileCard)
        // asset 1741: v2 came in as a video, so the asset is one now, but the v1 a post attached is still the plain file
        XCTAssertEqual(try attachment(kind: "video", files: [file("file", "meter-test.mp4", "video/mp4")]).shows, "video")

        let png = try attachment(kind: "other", files: [file("file", "still.png", "image/png")])
        XCTAssertEqual(png.shows, "image")
        XCTAssertEqual(png.version?.pictureFile?.name, "still.png")

        let wav = try attachment(kind: "other", files: [file("file", "mix.wav", "audio/wav")])
        XCTAssertEqual(wav.shows, "audio")
        XCTAssertEqual(wav.version?.audioFile?.name, "mix.wav")

        let zip = try attachment(kind: "other", files: [file("file", "frames.zip", "application/zip")])
        XCTAssertEqual(zip.shows, "other")
        XCTAssertEqual(zip.fileCard?.name, "frames.zip", "a card, never an empty box")
        XCTAssertEqual(FileCard.about(zip.fileCard!).lowercased(), "zip archive · 712 kb", "its sort as the system names it, and size")
        XCTAssertEqual(FileCard.symbol(zip.fileCard!), "doc.zipper")

        // a video made the usual way is no file shared as it is
        let video = try attachment(kind: "video", files: [file("video", "a.mp4", "video/mp4"), file("thumb", "t.jpg", "image/jpeg")])
        XCTAssertNil(video.version?.original)
        XCTAssertEqual(video.shows, "video")
        XCTAssertNil(video.fileCard)
    }

    /// A video shared as it is gets its poster here: its first frame, made once and kept like a thumb.
    func testAVideoSharedAsItIsGetsItsFirstFrameAsAPoster() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("asis-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let mp4 = dir.appendingPathComponent("meter-test.mp4")
        try await Self.makeVideo(at: mp4)
        let file = try API.decoder.decode(FileRef.self, from: JSONSerialization.data(withJSONObject: [
            "role": "file", "name": "meter-test.mp4", "mime": "video/mp4", "sha256": "asis-test-\(UUID().uuidString)", "url": "/media/x"]))
        let made = MediaCache.shared.imageDir.appendingPathComponent("\(file.sha256)-still")
        defer { try? FileManager.default.removeItem(at: made) }

        let poster = await MediaCache.shared.still(file, url: mp4, maxPixel: 320)
        let still = try XCTUnwrap(poster)
        XCTAssertEqual(max(still.size.width, still.size.height) * still.scale, 320, accuracy: 1)
        XCTAssertTrue(FileManager.default.fileExists(atPath: made.path), "kept on disk beside the thumbs")
        XCTAssertNotNil(MediaCache.shared.cached(file, maxPixel: 320, still: true), "and in memory")
        XCTAssertNil(MediaCache.shared.cached(file, maxPixel: 320), "apart from the file's own images")
        // the first frame is the red one; every later frame is blue
        let (r, g, b) = try Self.pixel(still, at: CGPoint(x: 0.5, y: 0.5))
        XCTAssertGreaterThan(r, 180); XCTAssertLessThan(g, 90); XCTAssertLessThan(b, 90)

        // made once: another size comes from the frame on disk, with the video gone
        try FileManager.default.removeItem(at: mp4)
        let smaller = await MediaCache.shared.still(file, url: mp4, maxPixel: 160)
        XCTAssertNotNil(smaller)
    }

    /// A 1 s, 320×240 H.264 clip: a meter on a red panel in its first frame, then blue frames.
    static func makeVideo(at url: URL) async throws {
        let (w, h) = (320, 240)
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [AVVideoCodecKey: AVVideoCodecType.h264,
                                                                           AVVideoWidthKey: w, AVVideoHeightKey: h])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: w, kCVPixelBufferHeightKey as String: h])
        writer.add(input)
        XCTAssertTrue(writer.startWriting())
        writer.startSession(atSourceTime: .zero)
        for i in 0..<10 {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(5)) }
            var buffer: CVPixelBuffer?
            CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA, nil, &buffer)
            let pb = try XCTUnwrap(buffer)
            CVPixelBufferLockBaseAddress(pb, [])
            let ctx = try XCTUnwrap(CGContext(data: CVPixelBufferGetBaseAddress(pb), width: w, height: h, bitsPerComponent: 8,
                                              bytesPerRow: CVPixelBufferGetBytesPerRow(pb), space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue))
            if i == 0 {
                ctx.setFillColor(red: 0.12, green: 0.12, blue: 0.14, alpha: 1); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
                ctx.setFillColor(red: 0.9, green: 0.1, blue: 0.1, alpha: 1); ctx.fill(CGRect(x: 80, y: 40, width: 160, height: 160))
                for (n, level) in [0.3, 0.55, 0.8, 0.65, 0.4].enumerated() {
                    ctx.setFillColor(red: 0.2, green: 0.85, blue: 0.3, alpha: 1)
                    ctx.fill(CGRect(x: 12 + n * 12, y: 20, width: 8, height: Int(200 * level)))
                }
            } else {
                ctx.setFillColor(red: 0.1, green: 0.2, blue: 0.9, alpha: 1); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
            }
            CVPixelBufferUnlockBaseAddress(pb, [])
            XCTAssertTrue(adaptor.append(pb, withPresentationTime: CMTime(value: Int64(i), timescale: 10)))
        }
        input.markAsFinished()
        await writer.finishWriting()
        XCTAssertEqual(writer.status, .completed, writer.error?.localizedDescription ?? "")
    }

    /// One pixel's red, green and blue (0–255), at a point in 0…1.
    static func pixel(_ image: UIImage, at p: CGPoint) throws -> (Int, Int, Int) {
        let cg = try XCTUnwrap(image.cgImage)
        var px = [UInt8](repeating: 0, count: 4)
        let ctx = try XCTUnwrap(CGContext(data: &px, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                          space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        ctx.draw(cg, in: CGRect(x: -CGFloat(cg.width) * p.x, y: -CGFloat(cg.height) * (1 - p.y), width: CGFloat(cg.width), height: CGFloat(cg.height)))
        return (Int(px[0]), Int(px[1]), Int(px[2]))
    }
}
