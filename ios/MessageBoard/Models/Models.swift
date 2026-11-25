import AVFoundation
import Foundation
import ImageIO
import UniformTypeIdentifiers

// Mirrors the server's JSON (snake_case keys are converted by the decoder).

struct ProjectRef: Codable, Hashable {
    let slug: String
    let name: String
}

struct FileRef: Codable, Hashable, Identifiable {
    let role: String
    let name: String
    let path: String?
    let mime: String?
    let size: Int?
    let width: Int?
    let height: Int?
    let duration: Double?
    let sha256: String
    let url: String
    /// Big files in the bucket: a direct presigned link (no redirect through the board per request).
    var streamUrl: String? = nil

    var id: String { role + sha256 }
    var aspect: CGFloat? {
        guard let w = width, let h = height, w > 0, h > 0 else { return nil }
        return CGFloat(w) / CGFloat(h)
    }
    var fileExtension: String { (name as NSString).pathExtension.lowercased() }
}

struct Version: Codable, Hashable, Identifiable {
    let id: Int
    let assetId: Int
    let number: Int
    let createdAt: Double
    let caption: String?
    let publishedBy: String?
    let source: [String: JSONValue]?
    let meta: [String: JSONValue]
    let timeline: TimelineMeta?
    let noteCount: Int
    let files: [FileRef]
    let pageUrl: String?

    func file(_ role: String) -> FileRef? { files.first { $0.role == role } }
    /// A PDF, however it was shared (James, 649 [4352]): a document's, or a file shared as it is
    /// (kind "other", its original), which the file page previews the same way.
    var pdf: FileRef? { files.first { $0.mime == "application/pdf" || $0.fileExtension == "pdf" } }
    /// Where the work lives, for a design (`meta.link`: its claude.ai or Figma link, and the label
    /// to show: "Open in Claude"); nil for anything else.
    var link: (url: URL, label: String)? {
        guard case .object(let l)? = meta["link"], let s = l["url"]?.string, let url = URL(string: s),
              url.scheme == "https" else { return nil }
        return (url, l["label"]?.string ?? "Open link")
    }
    var thumb: FileRef? { file("thumb") ?? file("poster") ?? file("preview") ?? file("image") }
    var date: Date { Date(timeIntervalSince1970: createdAt) }
    var duration: Double? {
        meta["duration"]?.double ?? file("video")?.duration ?? file("audio")?.duration
    }

    /// A file shared as it is (`share_file(as_is=True)`, `pointman share --as-is`): its one original,
    /// role "file", in its real mime, with no thumb or player copy made from it. nil for anything else.
    var original: FileRef? {
        thumb == nil && file("video") == nil && file("audio") == nil ? file("file") : nil
    }
    /// How a file shared as it is shows (James, 1018 [10831]: an mp4 so shared was an empty box).
    var asIs: AsIs? { original.map { AsIs.of(mime: $0.mime, name: $0.name) } }
    /// What plays: the player's copy, or a video or sound shared as it is.
    var videoFile: FileRef? { file("video") ?? (asIs == .video ? original : nil) }
    var audioFile: FileRef? { file("audio") ?? (asIs == .audio ? original : nil) }
    /// The picture to view: an image's, or one shared as it is.
    var pictureFile: FileRef? { file("image") ?? (asIs == .image ? original : nil) }
}

/// What a file shared as it is shows as, from its mime (its name's extension when that's missing or
/// generic): a video or sound only when this device plays that type, an image only when it draws it,
/// and a file card for anything else (a .webm, a .zip), never an empty box.
enum AsIs: Equatable {
    /// a poster from its first frame, made here (MediaCache.still), and the video player
    case video
    /// the picture itself
    case image
    /// the audio player
    case audio
    /// its icon, name and size, and Open (Quick Look)
    case file

    static func of(mime: String?, name: String) -> AsIs {
        var m = (mime ?? "").lowercased().split(separator: ";").first.map { $0.trimmingCharacters(in: .whitespaces) } ?? ""
        if m.isEmpty || m == "application/octet-stream",
           let byName = UTType(filenameExtension: (name as NSString).pathExtension)?.preferredMIMEType {
            m = byName
        }
        if m.hasPrefix("video/") { return AVURLAsset.isPlayableExtendedMIMEType(m) ? .video : .file }
        if m.hasPrefix("audio/") { return AVURLAsset.isPlayableExtendedMIMEType(m) ? .audio : .file }
        if m.hasPrefix("image/"), let type = UTType(mimeType: m),
           (CGImageSourceCopyTypeIdentifiers() as? [String] ?? []).contains(type.identifier) {
            return .image
        }
        return .file
    }

    /// as an asset's kind: what the views draw it as
    var kind: String {
        switch self {
        case .video: "video"
        case .image: "image"
        case .audio: "audio"
        case .file: "other"
        }
    }
}

struct Asset: Codable, Hashable, Identifiable {
    let id: Int
    let path: String
    let title: String
    let kind: String
    let project: ProjectRef
    let createdAt: Double
    let updatedAt: Double
    let versionCount: Int
    let openNotes: Int
    let latest: Version?
    var versions: [Version]?
    var notes: [Note]?

    var folder: String {
        let parts = path.split(separator: "/").dropFirst().dropLast()
        return parts.joined(separator: "/")
    }
    var updated: Date { Date(timeIntervalSince1970: updatedAt) }
    /// the directory the file sits in, e.g. "scene/work/anim"
    var parentPath: String { path.split(separator: "/").dropLast().joined(separator: "/") }
}

struct NoteAsset: Codable, Hashable {
    let title: String
    let kind: String
    let path: String
    let project: ProjectRef
}

struct Note: Codable, Hashable, Identifiable {
    let id: Int
    let assetId: Int
    let versionId: Int?
    let body: String
    let timecode: Double?
    let x: Double?
    let y: Double?
    let author: String?
    let createdAt: Double
    let updatedAt: Double
    let syncedAt: Double?
    let messageId: Int?
    let resolved: Bool
    let deleted: Bool
    let syncInfo: [String: JSONValue]?
    let asset: NoteAsset?
    let versionNumber: Int?

    var created: Date { Date(timeIntervalSince1970: createdAt) }
    var markerFrame: Int? { syncInfo?["frame"]?.int }
}

struct ReviewRequest: Codable, Hashable, Identifiable {
    let id: Int
    let kind: String
    let params: [String: JSONValue]
    let status: String
    let progress: Double?
    let message: String?
    let result: [String: JSONValue]?
    let createdBy: String?
    let claimedBy: String?
    let createdAt: Double
    let updatedAt: Double

    var isOpen: Bool { status == "queued" || status == "running" }
    // the decoder camel-cases dictionary keys too, so "asset_id" arrives as "assetId"
    var resultAssetId: Int? { result?["assetId"]?.int }
    var title: String {
        switch kind {
        case "resolve_render": return "Render " + (params["timeline"]?.string ?? "current timeline")
        case "resolve_still": return "Grab current frame"
        case "publish": return "Publish " + ((params["path"]?.string ?? "").split(separator: "/").last.map(String.init) ?? "")
        case "rescan": return "Rescan the Mac"
        case "secret_read": return "Seal a secret for sharing"
        case "secret_save": return "Save a secret"
        // extensions' jobs (extensions/*/extension.toml)
        case "blender.render": return "Render " + file
        case "blender.preview": return "Preview " + file
        case "resolve.render": return "Render " + (params["timeline"]?.string ?? "current timeline")
        case "resolve.still": return "Grab current frame"
        case "resolve.marker": return "Add a marker"
        case "node_ping": return "Ping"
        default:
            // "comfy.run" -> "Comfy: run"
            let parts = kind.split(separator: ".", maxSplits: 1).map { $0.replacingOccurrences(of: "_", with: " ") }
            return parts.count == 2 ? parts[0].capitalized + ": " + parts[1] : kind
        }
    }

    /// The file a job works on, by name: a path's last part, or "a file" for a file id.
    private var file: String {
        guard let f = params["file"]?.string, !f.isEmpty else { return "a file" }
        if f.hasPrefix("file_") || Int(f) != nil { return "a file" }
        return String(f.split(separator: "/").last ?? Substring(f))
    }
}

/// Core and the machines (GET /v1/workspaces/{ws}/status and …/nodes; V1Models.status): core's
/// version and storage, the workspace's counts, each Python node's heartbeat as `agents`
/// (publishing, disk), and every node.
struct ServerStatus: Codable {
    struct Server: Codable { let version: String; let storage: String; let time: Double }
    struct Counts: Codable {
        let assets: Int
        let versions: Int
        let openNotes: Int
        let openRequests: Int
        let storedBytes: Int
    }
    let server: Server
    let agents: [AgentStatus]
    let counts: Counts
    var nodes: [NodeInfo]? = nil
}

struct AgentStatus: Codable, Identifiable {
    let name: String
    let lastSeen: Double
    let online: Bool
    let info: AgentInfo
    var id: String { name }
}

struct AgentInfo: Codable {
    struct Queue: Codable {
        let waiting: Int?
        let queued: Int?
        let active: [ActiveJob]?
        let published: Int?
        let failed: Int?
    }
    struct ActiveJob: Codable, Hashable {
        let path: String?
        let stage: String?
        let progress: Double?
        let started: Double?
    }
    struct Failure: Codable, Hashable {
        let path: String
        let error: String?
        let attempts: Int?
    }
    let hostname: String?
    let version: String?
    let root: String?
    let diskFreeGb: Double?
    let queue: Queue?
    let failures: [Failure]?
}

/// What Resolve is doing on a machine: the latest status its node sent, from the integrations list
/// (API.resolve(on:)).
struct ResolveStatus: Codable {
    struct Timeline: Codable {
        let name: String
        let fps: Double?
        let duration: Double?
        let timecode: String?
        let startTimecode: String?
        let videoTracks: Int?
        let audioTracks: Int?
        let markers: Int?
    }
    let connected: Bool
    let reason: String?
    let version: String?
    let page: String?
    let project: String?
    let rendering: Bool?
    let timelines: [String]?
    let timeline: Timeline?
}

struct TimelineMeta: Codable, Hashable {
    struct Track: Codable, Hashable {
        let type: String
        let index: Int
        let name: String?
        let clips: [Clip]
    }
    struct Clip: Codable, Hashable {
        let name: String
        let start: Double
        let end: Double
    }
    struct Marker: Codable, Hashable {
        let frame: Int
        let color: String?
        let name: String?
        let note: String?
        let duration: Double?
        let custom: String?
    }
    let name: String
    let project: String?
    let fps: Double
    let startFrame: Int?
    let durationFrames: Int
    let startTimecode: String?
    let width: Int?
    let height: Int?
    let tracks: [Track]
    let markers: [Marker]

    var duration: Double { Double(durationFrames) / max(fps, 1) }
}

struct FileListing: Codable {
    let updatedAt: Double?
    let root: String?
    let path: String
    let entries: [FileEntry]
}

struct FileEntry: Codable, Hashable, Identifiable {
    let name: String
    let path: String
    let dir: Bool
    let size: Int?
    let mtime: Double?
    let kind: String?
    let count: Int?
    let assetId: Int?
    var sync: SyncRef? = nil          // auto-published into a channel (it, or a folder above it)
    var containsSync: Bool? = nil     // a folder with a synced folder or file somewhere inside
    var id: String { path }
}

struct Me: Codable {
    let name: String
    let role: String
}

// MARK: - request bodies

struct NoteBody: Encodable {
    let body: String
    let versionId: Int?
    let timecode: Double?
    let x: Double?
    let y: Double?
}

struct NotePatchBody: Encodable {
    var body: String? = nil
    var resolved: Bool? = nil
}

// MARK: - JSON values of unknown shape (meta, params, results)

enum JSONValue: Codable, Hashable {
    case string(String)
    case number(Double)
    case bool(Bool)
    case object([String: JSONValue])
    case array([JSONValue])
    case null

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let n = try? c.decode(Double.self) { self = .number(n) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let a = try? c.decode([JSONValue].self) { self = .array(a) }
        else { self = .object(try c.decode([String: JSONValue].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .string(let s): try c.encode(s)
        case .number(let n): try c.encode(n)
        case .bool(let b): try c.encode(b)
        case .object(let o): try c.encode(o)
        case .array(let a): try c.encode(a)
        case .null: try c.encodeNil()
        }
    }

    var string: String? { if case .string(let s) = self { return s }; return nil }
    var double: Double? { if case .number(let n) = self { return n }; return nil }
    /// a number as a whole one, towards zero; nil past what an Int holds (Int(1e19) trapped on what a pane's
    /// extension sent: a board's ids, iobugs, channel 7376)
    var int: Int? { double.flatMap { Int(exactly: $0.rounded(.towardZero)) } }
    var bool: Bool? { if case .bool(let b) = self { return b }; return nil }
    var object: [String: JSONValue]? { if case .object(let o) = self { return o }; return nil }

    var display: String {
        switch self {
        case .string(let s): return s
        case .number(let n): return n == n.rounded() && abs(n) < 1e15 ? String(Int(n)) : String(format: "%.2f", n)
        case .bool(let b): return b ? "yes" : "no"
        case .array(let a): return a.map(\.display).joined(separator: ", ")
        case .object: return "…"
        case .null: return "–"
        }
    }
}
