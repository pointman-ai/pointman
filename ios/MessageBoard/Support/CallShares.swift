import Foundation
import ImageIO
import SwiftUI

// Shares in a call (docs/dev/call-video.md; VOICE-35; James, #pm-voice 22556 [22557]): your camera, a screen or a
// window (the Mac), or a video pane you have open, shown to everyone in the call and to its agents. Core keeps who
// shares what (StartShare, StopShare); the frames go up this device's own call pane (direction 6, Panes/PaneCall.swift)
// and never through core. A share's source (CallShareSource: the camera, ScreenCaptureKit, a video pane's frames)
// hands over JPEGs; CallStore sends them on and stops the source every way a share can end: Stop Sharing, leaving, the
// call ending, its pane going, the node's "no frames", the Mac sleeping or locking, the iOS app going to the
// background. Shared with the Mac.

/// One share in a call (calls.proto's CallShare), in plain values.
struct CallShare: Equatable, Identifiable, Sendable {
    enum Kind: String, Equatable, Sendable, CaseIterable {
        case camera, screen, pane

        /// a title when its source has none
        var fallback: String {
            switch self {
            case .camera: "Camera"
            case .screen: "Screen"
            case .pane: "Video"
            }
        }
    }

    /// `share_N`
    let id: String
    /// its number on the wire, 1…65535, unique within the call (a share frame's `share_no`)
    let no: UInt16
    /// who shares it (`mem_N`)
    let member: String
    let kind: Kind
    /// "MacBook Pro Camera", "Display 1", "Safari: pointman.ai": 1 to 80 characters
    let title: String
    /// a pane share's video pane
    var pane: String?
    var startedAt: Date?
    /// the node's first frame of it
    var liveAt: Date?
    var endedAt: Date?

    init(id: String, no: UInt16, member: String, kind: Kind, title: String, pane: String? = nil, startedAt: Date? = nil,
         liveAt: Date? = nil, endedAt: Date? = nil) {
        self.id = id
        self.no = no
        self.member = member
        self.kind = kind
        self.title = title
        self.pane = pane
        self.startedAt = startedAt
        self.liveAt = liveAt
        self.endedAt = endedAt
    }

    var live: Bool { endedAt == nil }

    static let mostTitle = 80
}

/// One picture of a share as its source hands it over: a whole JPEG, its size, and when it was captured (Unix ms).
struct CallShareImage: Sendable {
    let jpeg: Data
    let width: Int
    let height: Int
    let capturedMs: UInt64

    init(jpeg: Data, width: Int, height: Int, capturedMs: UInt64) {
        self.jpeg = jpeg
        self.width = width
        self.height = height
        self.capturedMs = capturedMs
    }
}

/// What a share shows: the camera (CallCamera), a screen or a window (the Mac's), a video pane's frames.
@MainActor protocol CallShareSource: AnyObject {
    /// Hand over pictures from now on, at most 5 a second (a screen only when it changes), each a JPEG within the
    /// share's size (CallShareJPEG); `failed` once, in words, when it can't go on.
    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void)
    /// At once: nothing more is handed over.
    func stop()
}

/// A picture as a share frame's JPEG (call-video.md, "Size"): its long edge at most 1920 px for a screen and 1280 px for
/// a camera, and lowered in quality until it fits a frame's 256 KiB, as a dense screen may not at first. One that fits at
/// no quality (noise, a photo of gravel) is made smaller until it does, rather than never sent.
enum CallShareJPEG {
    static let mostScreen = 1920
    static let mostCamera = 1280
    /// the qualities tried, best first, and the sizes after that, each a share of the most
    static let qualities: [Double] = [0.8, 0.65, 0.5, 0.35, 0.2]
    static let smaller: [Double] = [0.75, 0.5, 0.35]

    /// a size within `most` on its long edge, its shape kept, never bigger than it was
    static func fit(width: Int, height: Int, most: Int) -> (width: Int, height: Int) {
        guard width > 0, height > 0 else { return (0, 0) }
        let scale = min(1, Double(most) / Double(max(width, height)))
        return (max(1, Int((Double(width) * scale).rounded())), max(1, Int((Double(height) * scale).rounded())))
    }

    /// `image` scaled within `most`, then JPEG at the best quality that fits; still too big at the lowest, smaller
    /// again at a middling quality. Nil only when nothing does.
    static func encode(_ image: CGImage, most: Int, fits: Int = CallFrame.mostJPEG) -> CallShareImage? {
        let size = fit(width: image.width, height: image.height, most: most)
        guard let scaled = size.width == image.width && size.height == image.height ? image : scale(image, to: size) else { return nil }
        for q in qualities {
            if let jpeg = jpeg(scaled, quality: q), jpeg.count <= fits {
                return CallShareImage(jpeg: jpeg, width: size.width, height: size.height, capturedMs: nowMs())
            }
        }
        for share in smaller {
            let less = fit(width: image.width, height: image.height, most: Int(Double(max(size.width, size.height)) * share))
            if let small = scale(image, to: less), let jpeg = jpeg(small, quality: 0.5), jpeg.count <= fits {
                return CallShareImage(jpeg: jpeg, width: less.width, height: less.height, capturedMs: nowMs())
            }
        }
        return nil
    }

    static func jpeg(_ image: CGImage, quality: Double) -> Data? {
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, "public.jpeg" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? out as Data : nil
    }

    static func scale(_ image: CGImage, to size: (width: Int, height: Int)) -> CGImage? {
        guard let ctx = CGContext(data: nil, width: size.width, height: size.height, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        ctx.interpolationQuality = .high
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: size.width, height: size.height))
        return ctx.makeImage()
    }

    /// now, in Unix ms: a frame's captured_ms
    static func nowMs() -> UInt64 { UInt64((Date().timeIntervalSince1970 * 1000).rounded()) }
}

extension CallProblem {
    static let noSharing = CallProblem("Sharing in calls isn't on this board yet.")
}

/// Stand-ins that don't share (the tests', keys-smoke's) refuse.
extension CallsAPI {
    func startShare(_ call: String, kind: CallShare.Kind, title: String, pane: String?) async throws -> CallShare {
        throw CallProblem.noSharing
    }

    func stopShare(_ call: String, share: String) async throws -> CallState { throw CallProblem.noSharing }
}

/// Show in Call for a video pane open here (call-video.md, "One way in"): the pictures its feed already gets, forwarded
/// up your call's pane at most 5 a second. One bigger than a screen's 1920 px, or than a share frame holds, is fitted.
@MainActor final class CallPaneShare: CallShareSource {
    let video: VideoFeed
    private let queue = DispatchQueue(label: "ai.aurelio.messageboard.call.pane", qos: .userInitiated)

    init(_ video: VideoFeed) { self.video = video }

    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        var last: UInt64 = 0
        let queue = queue
        video.forward = { opened, image in
            let now = CallShareJPEG.nowMs()
            guard now >= last + 200 else { return }
            last = now
            let fits = opened.width > 0 && opened.height > 0 && max(opened.width, opened.height) <= CallShareJPEG.mostScreen
                && opened.jpeg.count <= CallFrame.mostJPEG
            if fits {
                frame(CallShareImage(jpeg: opened.jpeg, width: opened.width, height: opened.height, capturedMs: opened.capturedMs))
                return
            }
            let picture = CallSharePicture(image)
            queue.async {
                guard let out = CallShareJPEG.encode(picture.image, most: CallShareJPEG.mostScreen) else { return }
                frame(CallShareImage(jpeg: out.jpeg, width: out.width, height: out.height, capturedMs: opened.capturedMs))
            }
        }
    }

    func stop() { video.forward = nil }
}

/// a decoded picture handed to another queue, never changed after
struct CallSharePicture: @unchecked Sendable {
    let image: CGImage
    init(_ image: CGImage) { self.image = image }
}

// MARK: - the store's side

extension CallStore {
    /// StartShare, then `source`'s pictures go up this device's call pane until the share ends. A camera or a screen
    /// of yours that's shared already stops first: one of each a person (core's rule), so a second pick replaces it.
    @discardableResult
    func startShare(kind: CallShare.Kind, title: String, pane: String? = nil, source: CallShareSource) async throws -> CallShare {
        guard let call = mine, call.state == .live else { throw CallProblem.notInCall }
        if kind != .pane, let same = myShares.first(where: { $0.kind == kind }) { await stopShare(same.id) }
        let trimmed = String(title.trimmingCharacters(in: .whitespacesAndNewlines).prefix(CallShare.mostTitle))
        let api = try needAPI()
        let share = try await api.startShare(call.id, kind: kind, title: trimmed.isEmpty ? kind.fallback : trimmed, pane: pane)
        guard mine?.id == call.id else {                                    // left meanwhile: it ends at once
            Task { _ = try? await api.stopShare(call.id, share: share.id) }
            throw CallProblem.notInCall
        }
        myShares.append(share)
        shareSources[share.id] = source
        let no = share.no, id = share.id
        source.start({ [weak self] image in
            Task { @MainActor in
                guard let self, self.myShares.contains(where: { $0.id == id }) else { return }
                self.feed?.sendShare(jpeg: image.jpeg, no: no, width: image.width, height: image.height, capturedMs: image.capturedMs)
            }
        }, failed: { [weak self] why in
            Task { @MainActor in
                guard let self, self.myShares.contains(where: { $0.id == id }) else { return }
                self.failure = why
                await self.stopShare(id)
            }
        })
        return share
    }

    /// Stop Sharing one: its source stops here at once, then StopShare. Core refusing leaves it stopped here: its node
    /// ends it after 15 s without a frame.
    func stopShare(_ id: String) async {
        guard let call = mine, let share = endShare(id), let api else { return }
        do { take(try await api.stopShare(call.id, share: share.id)) } catch {
            failure = LoadFailure.line("Couldn't stop sharing", error)
        }
    }

    /// Every share of yours, at once (Stop Sharing, the Mac sleeping or locking, the iOS app going to the background):
    /// stopped here before anything's asked of core.
    func stopAllShares() {
        guard let call = mine else { return }
        let gone = myShares.compactMap { endShare($0.id) }
        guard let api, !gone.isEmpty else { return }
        Task {
            for share in gone {
                do { take(try await api.stopShare(call.id, share: share.id)) } catch {
                    failure = LoadFailure.line("Couldn't stop sharing", error)
                }
            }
        }
    }

    /// The pane of this device's call, once it's open: shared frames go up it, and the node's `share {on: false}` for
    /// one of yours stops it here.
    func attach(_ feed: CallFeed) {
        self.feed = feed
        feed.shareOff = { [weak self] id in _ = self?.endShare(id) }
    }

    /// Leaving, ended, switched to another device, another board: this device's shares stop here, now. Core ends them
    /// itself as you leave or the call ends, so nothing's asked of it.
    func stopSharing(_ call: String) {
        guard mine?.id == call else { return }
        for share in myShares { endShare(share.id) }
        sharesSeen = []
    }

    /// A Call as core has it now: a share of yours it had live and has no longer (the node's "no frames", your pane
    /// closing) stops here too. One core hasn't listed yet (an answer that crossed StartShare's) stays.
    func sharesEnded(keeping shares: [CallShare]) {
        let live = Set(shares.filter(\.live).map(\.id))
        sharesSeen.formUnion(live)
        for share in myShares where sharesSeen.contains(share.id) && !live.contains(share.id) { endShare(share.id) }
    }

    @discardableResult
    private func endShare(_ id: String) -> CallShare? {
        guard let i = myShares.firstIndex(where: { $0.id == id }) else { return nil }
        let share = myShares.remove(at: i)
        shareSources.removeValue(forKey: id)?.stop()
        feed?.endShare(share.no)
        return share
    }
}

// MARK: - the pill

/// The sharer always knows (call-video.md, "Privacy"): a red pill while any share of theirs is on, saying what's
/// shared, in the call bar and the call view. Its tap stops them all.
struct CallSharingPill: View {
    let shares: [CallShare]
    var stop: (() -> Void)? = nil

    var body: some View {
        if !shares.isEmpty {
            Button { stop?() } label: {
                HStack(spacing: 4) {
                    Circle().fill(.white).frame(width: 6, height: 6)
                    Text(Self.words(shares)).lineLimit(1).truncationMode(.middle)
                    if stop != nil { Image(systemName: "xmark").font(.caption2.weight(.bold)) }
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(.white)
                .padding(.horizontal, Space.s).padding(.vertical, 3)
                .background(Color.red, in: Capsule())
                .fixedSize(horizontal: false, vertical: true)
            }
            .buttonStyle(.plain)
            .disabled(stop == nil)
            .help(stop == nil ? Self.words(shares) : "\(Self.words(shares)): click to stop")
            .accessibilityLabel(Self.words(shares))
            .accessibilityHint(stop == nil ? "" : "Stops sharing")
            .accessibilityIdentifier("call-sharing")
        }
    }

    /// "Sharing Display 1", "Sharing Display 1 and MacBook Pro Camera"
    static func words(_ shares: [CallShare]) -> String {
        let titles = shares.map(\.title)
        switch titles.count {
        case 0: return ""
        case 1: return "Sharing \(titles[0])"
        default: return "Sharing " + titles.dropLast().joined(separator: ", ") + " and " + titles[titles.count - 1]
        }
    }
}

// MARK: - core's side, by hand for now

/// StartCallShare and StopCallShare (calls_service.proto, VOICE-32) as plain requests in protobuf's JSON, at the routes
/// core's openapi.json gives them (callcore/voice-32 a1967130: `…/calls/{call}/shares:start` and `…/shares:stop`, the
/// share in the body), until the apps' client is regenerated with them. The Call they answer is read by the typed
/// client's, and its `shares` by hand.
extension BoardCalls {
    func startShare(_ call: String, kind: CallShare.Kind, title: String, pane: String?) async throws -> CallShare {
        var body: [String: Any] = ["call": ["value": call], "kind": CallShare.protoKind(kind), "title": title]
        if let pane { body["pane"] = ["value": pane] }
        let answer = try await plain("calls/\(call)/shares:start", body)
        guard let s = answer["share"] as? [String: Any], let share = CallShare(json: s) else { throw BoardV1.unread("share") }
        return share
    }

    func stopShare(_ call: String, share: String) async throws -> CallState {
        let answer = try await plain("calls/\(call)/shares:stop", ["call": ["value": call], "share": ["value": share]])
        guard let c = answer["call"] as? [String: Any], let state = CallState(json: c) else { throw BoardV1.unread("call") }
        return state
    }

    private func plain(_ path: String, _ body: [String: Any]) async throws -> [String: Any] {
        guard let api else { throw CallProblem.noSharing }
        let ws = try await v1.workspace().id
        let base = api.baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let url = URL(string: base + "\(BoardV1.typedPrefix)/v1/workspaces/\(ws)/\(path)") else { throw URLError(.badURL) }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await Wire.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw CallShare.refused(status, data) }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
    }
}

extension CallShare {
    /// calls.proto's CallShare.Kind as protobuf's JSON says it
    static func protoKind(_ kind: Kind) -> String { "KIND_" + kind.rawValue.uppercased() }

    /// protobuf's JSON CallShare, read by hand (its id `{"value": "share_N"}`, or the bare string); nil without an id,
    /// a number on the wire, or a kind this app knows.
    init?(json s: [String: Any]) {
        func ref(_ v: Any?) -> String? { (v as? String) ?? ((v as? [String: Any])?["value"] as? String) }
        func time(_ v: Any?) -> Date? { (v as? String).flatMap { try? ProtoDates().decode($0) } }
        guard let id = ref(s["id"]), !id.isEmpty, let no = (s["no"] as? NSNumber)?.intValue, (1...Int(UInt16.max)).contains(no),
              let word = s["kind"] as? String, let kind = Kind(rawValue: word.replacingOccurrences(of: "KIND_", with: "").lowercased())
        else { return nil }
        self.init(id: id, no: UInt16(no), member: ref(s["member"]) ?? "", kind: kind, title: s["title"] as? String ?? kind.fallback,
                  pane: ref(s["pane"]), startedAt: time(s["startedAt"]), liveAt: time(s["liveAt"]), endedAt: time(s["endedAt"]))
    }

    /// core's error body (`{"error": {"code", "message"}}`) as BoardV1's Failure; a route core doesn't have yet says
    /// sharing isn't there
    static func refused(_ status: Int, _ data: Data) -> Error {
        struct Envelope: Decodable { struct E: Decodable { let code: String; let message: String; let field: String? }; let error: E }
        if let e = try? JSONDecoder().decode(Envelope.self, from: data) {
            return BoardV1.Failure(status: status, code: e.error.code, message: e.error.message, field: e.error.field)
        }
        if status == 404 || status == 405 { return CallProblem.noSharing }
        return BoardV1.Failure(status: status, code: "http_\(status)", message: "Core answered \(status).")
    }
}

extension CallState {
    /// protobuf's JSON Call read by the typed client's, with its `shares` read by hand (the client has none yet)
    init?(json c: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: c),
              let typed = try? BoardV1.decode(Components.Schemas.Call.self, from: data), var state = CallState(typed) else { return nil }
        state.shares = (c["shares"] as? [Any]).map { $0.compactMap { ($0 as? [String: Any]).flatMap(CallShare.init(json:)) } }
        self = state
    }
}
