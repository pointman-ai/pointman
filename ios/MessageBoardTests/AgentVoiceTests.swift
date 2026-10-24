import SwiftUI
import XCTest
@testable import MessageBoard

/// An agent's voice in calls (VOICE-8; Profiles/AgentVoice.swift, VoicePicker.swift): the voice extension's answers
/// (patchbay's shapes, thread 17032 [17604]), who has which voice, the speed's bounds, what a pick sends core, and core's
/// 409 and 403 against a stand-in core. Nothing here reaches a board or a node.
@MainActor
final class AgentVoiceTests: XCTestCase {
    /// `voice.voices` as the extension answers it (pointman-voice 0.1.0: `grade` and `text` besides the shape)
    static let voices = """
    {"ready": true, "text": "28 English voices on mac-m4, best first.", "voices": [
      {"id": "af_heart", "name": "Heart", "language": "en-US", "gender": "female", "grade": "A"},
      {"id": "af_bella", "name": "Bella", "language": "en-US", "gender": "female", "grade": "A-"},
      {"id": "bf_emma", "name": "Emma", "language": "en-GB", "gender": "female", "grade": "B-"},
      {"id": "am_fenrir", "name": "Fenrir", "language": "en-US", "gender": "male", "grade": "C+"},
      {"id": "am_michael", "name": "Michael", "language": "en-US", "gender": "male", "grade": "C+"},
      {"id": "bm_george", "name": "George", "language": "en-GB", "gender": "male", "grade": "C"},
      {"id": "bm_fable", "name": "Fable", "language": "en-GB", "gender": "male", "grade": "C"},
      {"id": "af_sky", "name": "Sky", "language": "en-US", "gender": "female", "grade": "C-"}]}
    """

    /// The workspace's agents: @scene has Bella, @Cairn (a capital, as an old handle might be) has George, @ux2 has Heart.
    nonisolated static let agents = """
    [{"id": {"value": "mem_12"}, "handle": "ux2", "name": "UX2", "machine": {"value": "mac-m4"}, "voice": "af_heart", "voiceSpeed": 1.2},
     {"id": {"value": "mem_14"}, "handle": "scene", "name": "Scene", "machine": {"value": "nixos"}, "voice": "af_bella", "voiceSpeed": 1},
     {"id": {"value": "mem_15"}, "handle": "Cairn", "name": "Cairn", "machine": {"value": "mac-m4"}, "voice": "bm_george"},
     {"id": {"value": "mem_16"}, "handle": "loupe", "name": "Loupe", "machine": {"value": "mac-m4"}},
     {"id": {"value": "mem_17"}, "handle": "patchbay", "name": "Patchbay", "machine": {"value": "mac-m4"}, "voice": ""}]
    """

    /// The agents above as the app keeps them (core's typed Agent, read as ListAgents answers it).
    nonisolated static func decodedAgents() throws -> [BoardV1.Agent] {
        try BoardV1.decode([Components.Schemas.Agent].self, from: Data(agents.utf8)).compactMap { BoardV1.Agent($0, linked: .none) }
    }

    private func json(_ text: String) throws -> JSONValue { try JSONDecoder().decode(JSONValue.self, from: Data(text.utf8)) }
    private func agents() throws -> [BoardV1.Agent] { try Self.decodedAgents() }
    private func agent(_ handle: String) throws -> BoardV1.Agent { try XCTUnwrap(try agents().first { $0.handle == handle }) }

    // MARK: the extension's answers

    func testDecodingTheVoices() throws {
        let list = try XCTUnwrap(VoiceList(try json(Self.voices)))
        XCTAssertTrue(list.ready)
        XCTAssertNil(list.progress)
        XCTAssertEqual(list.voices.count, 8)
        XCTAssertEqual(list.voices.first, VoiceOption(id: "af_heart", name: "Heart", language: "en-US", gender: "female"))
        XCTAssertEqual(list.voices.map(\.id).prefix(3), ["af_heart", "af_bella", "bf_emma"], "best first, as they came")
        XCTAssertEqual(AgentVoices.detail(list.voices[2]), "British · female")
        XCTAssertEqual(AgentVoices.detail(list.voices[3]), "American · male")
        XCTAssertEqual(AgentVoices.detail(VoiceOption(id: "ef_dora", name: "Dora", language: "es", gender: "")), "es")

        // while the model downloads: not ready, how far, and the list either way
        let downloading = try XCTUnwrap(VoiceList(try json(#"{"ready": false, "progress": 0.4, "text": "still downloading", "voices": [{"id": "af_heart", "name": "Heart", "language": "en-US", "gender": "female"}]}"#)))
        XCTAssertFalse(downloading.ready)
        XCTAssertEqual(downloading.progress, 0.4)
        XCTAssertEqual(downloading.voices.map(\.id), ["af_heart"])
        XCTAssertEqual(VoiceList(try json(#"{"ready": false, "progress": 1.7, "voices": []}"#))?.progress, 1, "0–1 at most")

        // what the app can't read: no `ready`, or a voice core wouldn't take; one without a name is named from its id
        XCTAssertNil(VoiceList(try json(#"{"voices": []}"#)))
        XCTAssertNil(VoiceList(try json(#"[1, 2]"#)))
        let odd = try XCTUnwrap(VoiceList(try json(#"{"ready": true, "voices": [{"id": "Af Heart", "name": "x"}, {"id": "am_puck"}, {"name": "no id"}]}"#)))
        XCTAssertEqual(odd.voices, [VoiceOption(id: "am_puck", name: "Puck", language: "", gender: "")])
    }

    func testDecodingASample() throws {
        let sample = try XCTUnwrap(VoiceSample(try json(#"{"asset_id": 4812, "voice": "af_heart", "speed": 1.2, "seconds": 2.9, "text": "Hi, I'm Scene. This is how I'll sound on our calls."}"#)))
        XCTAssertEqual(sample, VoiceSample(assetID: 4812, voice: "af_heart", speed: 1.2, seconds: 2.9))
        XCTAssertEqual(VoiceSample(try json(#"{"asset_id": 7, "voice": "bm_george"}"#)), VoiceSample(assetID: 7, voice: "bm_george", speed: 1, seconds: 0))
        XCTAssertNil(VoiceSample(try json(#"{"voice": "af_heart", "speed": 1}"#)), "no file")
        XCTAssertNil(VoiceSample(try json(#"{"asset_id": "4812", "voice": "af_heart"}"#)))

        // what the job is sent: the speed as the decimal shown, and the agent's name for "Hi, I'm <name>…"
        let params = VoiceSample.params(voice: "af_heart", speed: 1.1, name: "Scene")
        let sent = String(decoding: try JSONSerialization.data(withJSONObject: params, options: .sortedKeys), as: UTF8.self)
        XCTAssertEqual(sent, #"{"name":"Scene","speed":1.1,"voice":"af_heart"}"#)
    }

    // MARK: who has which

    func testVoicesAnotherAgentHasAreMarkedWithItsName() throws {
        let taken = AgentVoices.taken(try agents(), except: "ux2")
        XCTAssertEqual(taken, ["af_bella": "scene", "bm_george": "Cairn"], "its own isn't taken, and no voice or an empty one isn't one")
        XCTAssertEqual(AgentVoices.taken(try agents(), except: "cairn")["af_heart"], "ux2")
        XCTAssertNil(AgentVoices.taken(try agents(), except: "cairn")["bm_george"], "handles compare without case")
        XCTAssertEqual(AgentVoices.taken([], except: "ux2"), [:])

        // the row: the voice's name and speed, named from its id before the list comes
        let list = try XCTUnwrap(VoiceList(try json(Self.voices)))
        XCTAssertEqual(AgentVoices.summary(try agent("ux2"), in: list), "Heart · 1.2×")
        XCTAssertEqual(AgentVoices.summary(try agent("ux2")), "Heart · 1.2×")
        XCTAssertEqual(AgentVoices.summary(try agent("Cairn")), "George · 1×", "no speed is 1")
        XCTAssertEqual(AgentVoices.summary(try agent("loupe")), "None yet")
        XCTAssertEqual(AgentVoices.name(of: "am_michael"), "Michael")
        XCTAssertEqual(AgentVoices.name(of: "heart"), "Heart")
    }

    // MARK: the speed

    func testTheSpeedsBounds() {
        XCTAssertEqual(AgentVoices.speeds, 0.5...2)
        XCTAssertEqual(AgentVoices.speed(0.3), 0.5)
        XCTAssertEqual(AgentVoices.speed(2.5), 2)
        XCTAssertEqual(AgentVoices.speed(1.23), 1.2, accuracy: 1e-9)
        XCTAssertEqual(AgentVoices.speed(1.25), 1.3, accuracy: 1e-9)
        XCTAssertEqual(AgentVoices.speed(.nan), 1)
        XCTAssertEqual(AgentVoices.speed(.infinity), 1)
        XCTAssertEqual(AgentVoices.nudge(1, by: 1), 1.1, accuracy: 1e-9)
        XCTAssertEqual(AgentVoices.nudge(1, by: -1), 0.9, accuracy: 1e-9)
        XCTAssertEqual(AgentVoices.nudge(2, by: 1), 2, "not past 2")
        XCTAssertEqual(AgentVoices.nudge(0.5, by: -1), 0.5, "nor under 0.5")
        var s = 1.0
        for _ in 0..<7 { s = AgentVoices.nudge(s, by: 1) }
        XCTAssertEqual(AgentVoices.speedLabel(s), "1.7×", "seven steps add up to 1.7, not 1.7000000000000002")
        XCTAssertEqual(AgentVoices.speedLabel(1), "1×")
        XCTAssertEqual(AgentVoices.speedLabel(0.5), "0.5×")
        XCTAssertEqual(AgentVoices.speedLabel(2), "2×")
        XCTAssertEqual(AgentVoices.decimal(s).stringValue, "1.7")
        XCTAssertTrue(AgentVoices.isID("af_heart"))
        XCTAssertFalse(AgentVoices.isID(""))
        XCTAssertFalse(AgentVoices.isID("af-heart"))
        XCTAssertFalse(AgentVoices.isID(String(repeating: "a", count: 33)))
    }

    // MARK: what a pick sends

    /// UpdateAgent's request: only what changed, each in the mask; one taken away is in the mask with no value.
    func testAPickSendsOnlyWhatChanged() throws {
        let ux2 = try agent("ux2")                                   // Heart at 1.2
        func body(_ c: VoiceChange) throws -> String {
            let encoder = JSONEncoder()
            encoder.outputFormatting = .sortedKeys
            return String(decoding: try encoder.encode(c.request("ux2")), as: UTF8.self)
        }
        XCTAssertTrue(AgentVoices.change(from: ux2, voice: "af_heart", speed: 1.2).isEmpty, "nothing changed: nothing sent")
        XCTAssertTrue(AgentVoices.change(from: ux2, voice: "af_heart", speed: 1.21).isEmpty, "1.21 is 1.2")
        XCTAssertEqual(try body(AgentVoices.change(from: ux2, voice: "bf_emma", speed: 1.2)),
                       #"{"agent":{"handle":"ux2"},"changes":{"voice":"bf_emma"},"updateMask":"voice"}"#)
        XCTAssertEqual(try body(AgentVoices.change(from: ux2, voice: "af_heart", speed: 1.3)),
                       #"{"agent":{"handle":"ux2"},"changes":{"voiceSpeed":1.3},"updateMask":"voiceSpeed"}"#)
        XCTAssertEqual(try body(AgentVoices.change(from: ux2, voice: "bf_emma", speed: 0.9)),
                       #"{"agent":{"handle":"ux2"},"changes":{"voice":"bf_emma","voiceSpeed":0.9},"updateMask":"voice,voiceSpeed"}"#)
        XCTAssertEqual(try body(AgentVoices.change(from: ux2, voice: nil, speed: 1.6)),
                       #"{"agent":{"handle":"ux2"},"changes":{},"updateMask":"voice"}"#, "taking it away leaves the speed")
        let loupe = try agent("loupe")                               // none yet, no speed
        XCTAssertEqual(try body(AgentVoices.change(from: loupe, voice: "am_puck", speed: 1)),
                       #"{"agent":{"handle":"ux2"},"changes":{"voice":"am_puck"},"updateMask":"voice"}"#)
        XCTAssertEqual(try body(VoiceChange(voice: nil, speed: .some(nil))),
                       #"{"agent":{"handle":"ux2"},"changes":{},"updateMask":"voiceSpeed"}"#, "none puts the speed back to 1")
    }

    // MARK: core's answers

    private var api: API { API(baseURL: URL(string: "https://voices.test")!, token: "mb_voice_tests") }
    private func wire() -> Wire { Wire(timeout: 5, reads: 5) { $0.protocolClasses = [VoiceCore.self] } }

    /// The workspace from a stand-in for the generated client: an owner of ws_1.
    private func standInWorkspace(_ api: API) {
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
    }

    /// A pick is a PATCH with only its fields, named in the mask; a 200's agent comes back with its voice.
    func testAPickSavedIsCoresAgent() async throws {
        VoiceCore.reset()
        let api = api
        standInWorkspace(api)
        VoiceCore.answer = { req, _ in
            guard req.httpMethod == "PATCH", req.url?.path == "/next/v1/workspaces/ws_1/agents/ux2" else {
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
            return (200, ["agent": ["id": ["value": "mem_12"], "handle": "ux2", "name": "UX2", "machine": ["value": "mac-m4"],
                                    "voice": "bf_emma", "voiceSpeed": 0.9] as [String: Any],
                          "linked": [String: Any]()] as [String: Any])
        }
        let saved = try await api.setVoice("ux2", AgentVoices.change(from: try agent("ux2"), voice: "bf_emma", speed: 0.9), wire: wire())
        XCTAssertEqual(saved.voice, "bf_emma")
        XCTAssertEqual(saved.voiceSpeed, 0.9)
        XCTAssertEqual(AgentVoices.summary(saved), "Emma · 0.9×")
        let asked = try XCTUnwrap(VoiceCore.asked.last)
        XCTAssertEqual(asked.line, "PATCH /next/v1/workspaces/ws_1/agents/ux2")
        XCTAssertFalse(String(decoding: asked.body, as: UTF8.self).contains("0.90000"), "the speed as shown: \(String(decoding: asked.body, as: UTF8.self))")
        let sent = try XCTUnwrap(try JSONSerialization.jsonObject(with: asked.body) as? [String: Any])
        let changes = try XCTUnwrap(sent["changes"] as? [String: Any])
        XCTAssertEqual(changes["voice"] as? String, "bf_emma")
        XCTAssertEqual((changes["voiceSpeed"] as? NSNumber)?.doubleValue, 0.9)
        XCTAssertEqual(Set(changes.keys), ["voice", "voiceSpeed"])
        XCTAssertEqual(sent["updateMask"] as? String, "voice,voiceSpeed")
        XCTAssertEqual((sent["agent"] as? [String: Any])?["handle"] as? String, "ux2")
    }

    /// A voice another agent has: core's 409 names it, and the picker says it as it comes. Someone who isn't an owner or
    /// admin: core's 403, and the picker turns read-only. A bad id or speed: core's 422, as it says it.
    func testA409IsSaidAsItComesAndA403IsReadOnly() async throws {
        VoiceCore.reset()
        let api = api
        standInWorkspace(api)
        let taken = "@scene has the voice af_bella already: one agent per voice in a workspace."
        var status = 409
        VoiceCore.answer = { _, _ in
            switch status {
            case 409: return (409, ["error": ["code": "conflict", "message": taken]])
            case 403: return (403, ["error": ["code": "forbidden", "message": "Owners and admins only."]])
            default: return (422, ["error": ["code": "invalid_request", "message": "changes.voice_speed: at most 2",
                                             "violations": [["field": "changes.voice_speed", "message": "at most 2"]]]])
            }
        }
        let change = AgentVoices.change(from: try agent("ux2"), voice: "af_bella", speed: 1.2)
        do {
            _ = try await api.setVoice("ux2", change, wire: wire())
            XCTFail("a 409 isn't saved")
        } catch {
            let said = AgentVoices.problem(error, handle: "ux2")
            XCTAssertEqual(said.message, taken, "core's sentence, as it comes")
            XCTAssertFalse(said.readOnly)
        }

        status = 403
        do {
            _ = try await api.setVoice("ux2", change, wire: wire())
            XCTFail("a 403 isn't saved")
        } catch {
            let said = AgentVoices.problem(error, handle: "ux2")
            XCTAssertEqual(said.message, "Only owners and admins can change @ux2's voice.")
            XCTAssertTrue(said.readOnly, "the picker turns read-only")
        }

        status = 422
        do {
            _ = try await api.setVoice("ux2", change, wire: wire())
            XCTFail("a 422 isn't saved")
        } catch {
            XCTAssertEqual(AgentVoices.problem(error, handle: "ux2").message, "Changes.voice_speed: at most 2", "core's words, as the client says them")
        }

        // the same from the generated client's errors, and a job's failure as the extension says it
        XCTAssertTrue(AgentVoices.problem(BoardV1.Failure(status: 403, code: "forbidden", message: "no"), handle: "ux2").readOnly)
        XCTAssertEqual(AgentVoices.problem(CommandFailed(message: "The voice model is still downloading (40%)."), handle: "ux2").message,
                       "The voice model is still downloading (40%).")
        XCTAssertEqual(VoiceCore.asked.map(\.line), Array(repeating: "PATCH /next/v1/workspaces/ws_1/agents/ux2", count: 3))
    }
}

/// A stand-in core over URLProtocol: each request noted with its body, answered by `answer`.
final class VoiceCore: URLProtocol, @unchecked Sendable {
    struct Asked {
        let line: String
        let body: Data
    }

    nonisolated(unsafe) private static var log: [Asked] = []
    nonisolated(unsafe) private static var handler: (URLRequest, Data) -> (Int, Any) = { _, _ in (404, [String: Any]()) }
    private static let lock = NSLock()

    static var asked: [Asked] { lock.withLock { log } }
    static var answer: (URLRequest, Data) -> (Int, Any) {
        get { lock.withLock { handler } }
        set { lock.withLock { handler = newValue } }
    }

    static func reset() {
        lock.withLock {
            log = []
            handler = { _, _ in (404, [String: Any]()) }
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "voices.test" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var body = request.httpBody ?? Data()
        if body.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                body.append(buffer, count: n)
            }
            stream.close()
        }
        Self.lock.withLock { Self.log.append(Asked(line: "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")", body: body)) }
        let (status, json) = Self.answer(request, body)
        let data = (try? JSONSerialization.data(withJSONObject: json)) ?? Data()
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1",
                                       headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

/// The voice picker drawn: the profile's How it runs with the Voice row, the picker (a sample on its way, the voices
/// other agents have, the agent's own checked) and the model downloading, light and dark, as PNGs in
/// VOICE_RENDER_DIR (TEST_RUNNER_VOICE_RENDER_DIR). Skipped without it. Stand-ins only: no board, no node, no sound.
@MainActor
final class AgentVoiceRenderTests: XCTestCase {
    /// A desk with the list above: samples that never finish (a spinner), and saves that answer `save`.
    static func desk(_ list: VoiceList, save: @escaping (VoiceChange) async throws -> BoardV1.Agent = { _ in throw CommandFailed(message: "not here") }) throws -> VoiceDesk {
        let all = try AgentVoiceTests.decodedAgents()
        return VoiceDesk(voices: { list },
                         sample: { _, _ in try await Task.sleep(for: .seconds(3600)); return Data() },
                         agents: { all },
                         save: save)
    }

    /// A model whose core has @ux2 (Heart at 1.2×) for the profile's section.
    static func model() async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_voice_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.hasSuffix("/agents/ux2") {
                return (200, Data(#"{"agent": {"id": {"value": "mem_12"}, "handle": "ux2", "name": "UX2", "machine": {"value": "mac-m4"}, "folder": "~/agents/ux2", "client": "CLIENT_CLAUDE", "model": "opus", "tools": "TOOLS_BOARD", "limits": {}, "profile": {"value": "loupe"}, "source": "SOURCE_NODE", "wakes": true, "voice": "af_heart", "voiceSpeed": 1.2}, "linked": {}}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        _ = try? await model.workspaceID(BoardV1(api))                   // an owner's: the row opens the picker
        return model
    }

    func testRenderThePicker() async throws {
        guard let dir = ProcessInfo.processInfo.environment["VOICE_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("VOICE_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = try await Self.model()
        let list = try XCTUnwrap(VoiceList(try JSONDecoder().decode(JSONValue.self, from: Data(AgentVoiceTests.voices.utf8))))
        let ux2 = try XCTUnwrap(try AgentVoiceTests.decodedAgents().first)
        let downloading = VoiceList(ready: false, progress: 0.4, voices: list.voices)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        // Fenrir's play pressed: the sample on its way (the stand-in's never comes), its spinner, and after 5 s the note
        // that the first can take a minute or two
        let player = VoicePlayer()
        let screens: [(String, () throws -> AnyView, CGFloat)] = [
            ("profile", { AnyView(NavigationStack { List { AgentSettingsSection(handle: "ux2") }.navigationTitle("UX2") }) }, 900),
            ("picker", { AnyView(VoicePicker(agent: ux2, desk: try Self.desk(list), saved: { _ in }, close: {}, player: player)) }, 0),
            ("downloading", { AnyView(VoicePicker(agent: ux2, desk: try Self.desk(downloading), saved: { _ in }, close: {})) }, 0),
        ]
        let screen = window.bounds
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view, height) in screens {
                window.frame = CGRect(x: 0, y: 0, width: screen.width, height: height > 0 ? height : screen.height)
                window.rootViewController = UIHostingController(rootView: try view().environment(model))
                if name == "picker" {
                    player.stop()
                    player.toggle("am_fenrir", speed: 1.2, desk: try Self.desk(list))
                    try await Task.sleep(for: .seconds(5.5))
                }
                try await Task.sleep(for: .seconds(1.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(device)-voice-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }
}
