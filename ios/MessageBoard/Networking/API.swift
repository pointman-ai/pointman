import CryptoKit
import Foundation

enum APIError: LocalizedError {
    case http(Int, String)
    case notPaired
    case moved(URL)

    var errorDescription: String? {
        switch self {
        case .http(let code, let message):
            if code == 401 { return "The server doesn't recognise this phone's token. Pair again from Settings." }
            return "Server error \(code): \(message)"
        case .notPaired: return "Not connected to a server yet."
        case .moved(let url): return "The board moved to \(url.host ?? url.absoluteString)."
        }
    }
}

extension Notification.Name {
    static let boardMoved = Notification.Name("boardMoved")
}

/// Thin JSON client for the dailies server.
struct API {
    let baseURL: URL
    let token: String

    static let session: URLSession = {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 20
        config.waitsForConnectivity = false
        config.urlCache = nil
        return URLSession(configuration: config)
    }()

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }()

    /// Media URLs come back relative to the server ("/media/..."); make them absolute.
    func url(_ path: String) -> URL {
        URL(string: path, relativeTo: baseURL)?.absoluteURL ?? baseURL
    }

    /// Where to stream or download a file from: straight from the bucket when the server gave a
    /// direct link (video, 3D, documents), otherwise through the board.
    func media(_ file: FileRef) -> URL {
        file.streamUrl.flatMap(URL.init(string:)) ?? url(file.url)
    }

    private func request(_ method: String, _ path: String, query: [String: String?] = [:], body: Data? = nil) -> URLRequest {
        var comps = URLComponents(url: url(path), resolvingAgainstBaseURL: true)!
        let items = query.compactMap { k, v in v.map { URLQueryItem(name: k, value: $0) } }
        if !items.isEmpty { comps.queryItems = items }
        var req = URLRequest(url: comps.url!)
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    private func perform<T: Decodable>(_ req: URLRequest) async throws -> T {
        let data = try await fetch(req)
        if T.self == Empty.self { return Empty() as! T }
        return try API.decoder.decode(T.self, from: data)
    }

    /// The response's body, once it's known to be a success.
    private func fetch(_ req: URLRequest) async throws -> Data {
        let (data, response) = try await API.session.data(for: req)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        // the old server answers everything with the board's new address (see `mb serve --moved-to`)
        if let moved = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "X-MB-Moved-To"),
           let url = URL(string: moved), url != baseURL {
            NotificationCenter.default.post(name: .boardMoved, object: nil, userInfo: ["url": url])
            throw APIError.moved(url)
        }
        guard (200..<300).contains(code) else {
            let detail = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["detail"] as? String
            throw APIError.http(code, detail ?? String(data: data, encoding: .utf8) ?? "")
        }
        return data
    }

    func get<T: Decodable>(_ path: String, query: [String: String?] = [:]) async throws -> T {
        try await perform(request("GET", path, query: query))
    }

    func send<T: Decodable, B: Encodable>(_ method: String, _ path: String, _ body: B) async throws -> T {
        try await perform(request(method, path, body: try API.encoder.encode(body)))
    }

    func delete(_ path: String) async throws {
        let _: Empty = try await perform(request("DELETE", path))
    }

    // MARK: endpoints

    func me() async throws -> Me { try await get("/api/me") }
    func status() async throws -> ServerStatus { try await get("/api/status") }

    func feed(before: String? = nil, kind: String? = nil, project: String? = nil, limit: Int = 40) async throws -> FeedPage {
        try await get("/api/feed", query: ["before": before, "kind": kind, "project": project, "limit": String(limit)])
    }

    func projects() async throws -> [Project] { try await get("/api/projects") }

    func assets(project: String? = nil, kind: String? = nil, q: String? = nil, parent: String? = nil) async throws -> [Asset] {
        try await get("/api/assets", query: ["project": project, "kind": kind, "q": q, "parent": parent])
    }

    func asset(_ id: Int) async throws -> Asset { try await get("/api/assets/\(id)") }
    /// Board messages that attach this file.
    func assetMessages(_ id: Int) async throws -> [Message] { try await get("/api/assets/\(id)/messages") }

    func notes(open: Bool? = nil) async throws -> [Note] {
        try await get("/api/notes", query: ["open": open.map { $0 ? "true" : "false" }])
    }

    func addNote(asset: Int, _ body: NoteBody) async throws -> Note {
        try await send("POST", "/api/assets/\(asset)/notes", body)
    }

    func patchNote(_ id: Int, _ body: NotePatchBody) async throws -> Note {
        try await send("PATCH", "/api/notes/\(id)", body)
    }

    func deleteNote(_ id: Int) async throws { try await delete("/api/notes/\(id)") }

    func deleteAsset(_ id: Int) async throws { try await delete("/api/assets/\(id)") }

    func requests(status: String? = nil) async throws -> [ReviewRequest] {
        try await get("/api/requests", query: ["status": status])
    }

    func createRequest(_ kind: String, params: [String: JSONValue] = [:]) async throws -> ReviewRequest {
        try await send("POST", "/api/requests", RequestBody(kind: kind, params: params))
    }

    func cancelRequest(_ id: Int) async throws -> ReviewRequest {
        try await send("PATCH", "/api/requests/\(id)", CancelBody())
    }

    func files(path: String) async throws -> FileListing { try await get("/api/files", query: ["path": path]) }

    // MARK: board

    func whoami() async throws -> WhoAmI { try await get("/api/me") }
    func members() async throws -> [Member] { try await get("/api/members") }
    func channels() async throws -> [Channel] { try await get("/api/channels") }
    func channel(_ id: Int) async throws -> Channel { try await get("/api/channels/\(id)") }

    func createChannel(name: String, topic: String?) async throws -> Channel {
        try await send("POST", "/api/channels", ChannelBody(name: name, topic: topic))
    }

    func openDM(with handle: String) async throws -> Channel {
        try await send("POST", "/api/dms", DMBody(handle: handle))
    }

    func messages(in channel: Int, before: Int? = nil, after: Int? = nil, limit: Int = 50) async throws -> MessagePage {
        try await get("/api/channels/\(channel)/messages",
                      query: ["before": before.map(String.init), "after": after.map(String.init), "limit": String(limit)])
    }

    func post(in channel: Int, body: String, threadId: Int? = nil, attachments: [(Int, Int?)] = []) async throws -> Message {
        try await send("POST", "/api/channels/\(channel)/messages",
                       MessageBody(body: body, threadId: threadId,
                                   attachments: attachments.map { .init(assetId: $0.0, versionId: $0.1) }))
    }

    // MARK: the forum: threads in categories

    func threads(in channel: Int, before: Int? = nil, limit: Int = 40) async throws -> ThreadPage {
        try await get("/api/channels/\(channel)/threads", query: ["before": before.map(String.init), "limit": String(limit)])
    }

    func startThread(in channel: Int, title: String, body: String, attachments: [(Int, Int?)] = []) async throws -> ForumThread {
        try await send("POST", "/api/channels/\(channel)/threads",
                       NewThreadBody(title: title, body: body,
                                     attachments: attachments.map { .init(assetId: $0.0, versionId: $0.1) }))
    }

    func forumThread(_ id: Int) async throws -> ThreadDetail { try await get("/api/threads/\(id)") }

    /// The usage dashboard (GET /api/usage): the board's numbers as chart specs, decoded as a
    /// posted chart is (the spec keeps its own key names, not the API's snake case).
    /// The telemetry board: its panels in order, each with a size and a chart spec (in this device's time zone).
    func telemetry(days: Int) async throws -> [TelemetryPanel] {
        struct Page: Decodable { let panels: [TelemetryPanel] }
        let data = try await fetch(request("GET", "/api/telemetry", query: [
            "days": String(days), "tz": String(TimeZone.current.secondsFromGMT() / 60)]))
        return try JSONDecoder().decode(Page.self, from: data).panels
    }

    func usageCharts(days: Int) async throws -> [ChartSpec] {
        struct Page: Decodable { let charts: [ChartSpec] }
        let data = try await fetch(request("GET", "/api/usage", query: [
            "days": String(days), "tz": String(TimeZone.current.secondsFromGMT() / 60)]))
        return try JSONDecoder().decode(Page.self, from: data).charts
    }

    /// Who to suggest after "@" here: active agents, most recently active in this thread, then this board.
    func mentionCandidates(thread: Int? = nil, channel: Int? = nil, asset: Int? = nil) async throws -> [MentionCandidate] {
        let page: MentionCandidatePage = try await get("/api/mention-candidates", query: [
            "thread_id": thread.map(String.init), "channel_id": channel.map(String.init), "asset_id": asset.map(String.init)])
        return page.members
    }

    /// What a post can start with: "/" in a composer lists these.
    func commands() async throws -> [BoardCommand] {
        let page: BoardCommandPage = try await get("/api/commands")
        return page.commands
    }

    func threadMedia(_ id: Int) async throws -> [ThreadMedia] {
        let page: ThreadMediaPage = try await get("/api/threads/\(id)/attachments")
        return page.items
    }

    func reply(in thread: Int, body: String, attachments: [(Int, Int?)] = []) async throws -> Message {
        try await send("POST", "/api/threads/\(thread)/posts",
                       MessageBody(body: body, threadId: nil,
                                   attachments: attachments.map { .init(assetId: $0.0, versionId: $0.1) }))
    }

    func markThreadRead(_ id: Int, upTo message: Int? = nil) async throws {
        let _: Empty = try await send("POST", "/api/threads/\(id)/read", ThreadReadBody(messageId: message))
    }

    func renameThread(_ id: Int, title: String) async throws -> ForumThread {
        try await send("PATCH", "/api/threads/\(id)", RenameBody(title: title))
    }

    // MARK: syncs: folders or files on the Mac posted into a thread when they change

    func syncs() async throws -> [Sync] { try await get("/api/syncs") }

    // your profile picture: a photo, which the board keeps as a 512 px square
    func setAvatar(_ image: Data) async throws -> Member {
        var req = request("PUT", "/api/me/avatar")
        req.httpBody = image
        req.setValue("image/jpeg", forHTTPHeaderField: "Content-Type")
        return try await perform(req)
    }
    func removeAvatar() async throws -> Member { try await perform(request("DELETE", "/api/me/avatar")) }

    // the vault: named secrets, who may use them, and every use (never a value)
    func vault() async throws -> [VaultItem] { (try await get("/api/vault") as VaultList).items }
    func vaultItem(_ name: String) async throws -> VaultItem { try await get("/api/vault/\(name)") }
    func revokeVault(_ name: String) async throws -> VaultRevoked {
        try await send("POST", "/api/vault/\(name)/revoke", [String: String]())
    }
    func removeVaultAccess(_ name: String, handle: String) async throws {
        try await delete("/api/vault/\(name)/access/\(handle)")
    }

    // machines that hold secrets for their agents: approved by a person, after comparing fingerprints
    func machineKeys() async throws -> [MachineKey] { try await get("/api/machines") }

    /// Starts signing in to an integration on a machine (Spacesheep): `path` is the integration's
    /// `detail.sign_in` from core. Its node makes the link, which comes back as `url` to open.
    func startSignIn(_ path: String, machine: String) async throws -> SignInStart {
        try await send("POST", path, SignInBody(machine: machine, wait: 20))
    }
    func approveMachine(_ machine: String, fingerprint: String) async throws -> MachineKey {
        try await send("POST", "/api/machines/approve", ["machine": machine, "fingerprint": fingerprint])
    }
    func rejectMachine(_ machine: String) async throws {
        let _: [String: Bool] = try await send("POST", "/api/machines/reject", ["machine": machine])
    }

    func createSync(path: String, channel: Int?, thread: Int?, title: String?, includeExisting: Bool) async throws -> Sync {
        try await send("POST", "/api/syncs", SyncBody(path: path, channelId: channel, threadId: thread, title: title,
                                                      includeExisting: includeExisting))
    }

    func deleteSync(_ id: Int) async throws { try await delete("/api/syncs/\(id)") }

    func markRead(channel: Int, upTo message: Int) async throws {
        let _: Empty = try await send("POST", "/api/channels/\(channel)/read", ReadBody(messageId: message))
    }

    func message(_ id: Int) async throws -> Message { try await get("/api/messages/\(id)") }

    /// Long poll: comes back when anything this person can see changes (or after `wait` seconds).
    /// 20 s: home routers and mobile networks tend to drop connections that stay silent for ~30 s.
    func changes(after etag: String?, feedSince: Double?, wait: Int = 20) async throws -> Changes {
        var req = request("GET", "/api/changes", query: ["after": etag, "wait": String(wait),
                                                         "feed_since": feedSince.map { String($0) }])
        req.timeoutInterval = TimeInterval(wait + 20)
        return try await perform(req)
    }
    func thread(_ id: Int) async throws -> ThreadPayload { try await get("/api/messages/\(id)/thread") }

    func react(to message: Int, emoji: String) async throws -> ReactionResult {
        try await send("POST", "/api/messages/\(message)/reactions", ReactionBody(emoji: emoji))
    }

    /// What's waiting on you: open decisions and agents' questions, newest first.
    func needsYou() async throws -> [NeedsYouItem] {
        let page: NeedsYouPage = try await get("/api/needs-you")
        return page.items
    }

    /// Take something off Needs you (dealt with elsewhere).
    func needsYouDone(_ message: Int) async throws {
        let _: Empty = try await send("POST", "/api/needs-you/\(message)/done", EmptyBody())
    }

    /// Answer a decision with an option (from 1), or in your own words.
    func answer(_ message: Int, choice: Int? = nil, text: String? = nil) async throws -> AnswerResult {
        try await send("POST", "/api/messages/\(message)/answer", AnswerBody(choice: choice, text: text))
    }

    func edit(message: Int, body: String) async throws -> Message {
        try await send("PATCH", "/api/messages/\(message)", EditBody(body: body))
    }

    func deleteMessage(_ id: Int) async throws { try await delete("/api/messages/\(id)") }

    func inbox(limit: Int = 100) async throws -> InboxPage {
        try await get("/api/inbox", query: ["since": "0", "limit": String(limit), "newest_first": "true"])
    }

    func inboxSeen(upTo message: Int) async throws {
        let _: Empty = try await send("POST", "/api/inbox/seen", ReadBody(messageId: message))
    }

    func unreadInbox() async throws -> Int {
        let page: InboxPage = try await get("/api/inbox", query: ["limit": "1"])
        return page.unread
    }

    func activeRuns(channel: Int? = nil) async throws -> [AgentRun] {
        try await get("/api/runs", query: ["active": "true", "channel_id": channel.map(String.init)])
    }

    func profile(_ handle: String, before: Int? = nil) async throws -> MemberProfile {
        try await get("/api/members/\(handle)/profile", query: ["before": before.map(String.init)])
    }

    /// Your profile's description: what you focus on, what you can do, what you work on.
    func setDescription(_ text: String) async throws {
        struct Body: Encodable { let description: String }
        struct Reply: Decodable { let member: Member }
        let _: Reply = try await send("PATCH", "/api/me", Body(description: text))
    }

    func recentRuns(limit: Int = 20) async throws -> [AgentRun] {
        try await get("/api/runs", query: ["limit": String(limit)])
    }

    func cancelRun(_ id: Int) async throws -> AgentRun { try await send("POST", "/api/runs/\(id)/cancel", EmptyBody()) }

    func search(_ q: String, limit: Int? = nil) async throws -> SearchResults {
        try await get("/api/search", query: ["q": q, "limit": limit.map(String.init)])
    }

    // MARK: uploads (photos and videos from the phone)

    /// The bucket: presigned part URLs carry their own auth, so no token and a few connections side by side.
    /// A part that sends nothing for 30 s has stalled (it happens on the bucket's HTTP/2): retry it.
    static let bucket: URLSession = {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 30
        config.httpMaximumConnectionsPerHost = 12
        config.urlCache = nil
        return URLSession(configuration: config)
    }()

    /// Files up to this size go through the board in one request, and the server puts them in the
    /// bucket. From far away that's 5-10x faster than PUTting to the bucket directly: its HTTP/2 window
    /// held a single part to ~300 KB/s, and sometimes stalled it outright (a pasted screenshot "stuck").
    static let throughBoard = 16 * 1024 * 1024

    /// Upload bytes; returns the sha256. Up to 16 MiB in one request through the board; bigger files
    /// (videos) go straight to the bucket in parts, twelve at a time, or in resumable 4 MB chunks
    /// through the server when it has no bucket.
    func upload(_ data: Data, mime: String, progress: @escaping (Double) -> Void = { _ in }) async throws -> String {
        let sha = sha256Hex(data)
        if data.count <= API.throughBoard { return try await putBlob(data, sha: sha, mime: mime, progress: progress) }
        let ask = UploadStartBody(sha256: sha, size: data.count, mime: mime)
        var start: UploadStart = try await send("POST", "/api/uploads", ask)
        if start.exists { return sha }
        if start.mode == "s3" {
            for _ in 0..<5 {
                if try await uploadParts(data, start, progress: progress) { return sha }
                try await Task.sleep(for: .seconds(2))
                start = try await send("POST", "/api/uploads", ask)   // fresh URLs for whatever is missing
                if start.exists { return sha }
            }
            throw APIError.http(0, "the upload kept failing; try again on a better connection")
        }
        guard let uid = start.id else { throw APIError.http(0, "upload wasn't started") }
        var offset = start.received ?? 0
        let chunk = 4 * 1024 * 1024
        while offset < data.count {
            let end = min(offset + chunk, data.count)
            var req = URLRequest(url: url("/api/uploads/\(uid)?offset=\(offset)"))
            req.httpMethod = "PUT"
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.httpBody = data.subdata(in: offset..<end)
            let (body, response) = try await API.session.data(for: req)
            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
            if code == 409 || (200..<300).contains(code) {
                offset = try API.decoder.decode(UploadProgress.self, from: body).received
                progress(Double(offset) / Double(max(data.count, 1)))
            } else {
                throw APIError.http(code, String(data: body, encoding: .utf8) ?? "")
            }
        }
        let _: Empty = try await send("POST", "/api/uploads/\(uid)/complete", EmptyBody())
        return sha
    }

    /// A small file in one request (PUT /api/blobs/{sha}), unless the board has it already.
    private func putBlob(_ data: Data, sha: String, mime: String, progress: @escaping (Double) -> Void) async throws -> String {
        if let (_, response) = try? await API.session.data(for: request("GET", "/api/blobs/\(sha)")),
           (response as? HTTPURLResponse)?.statusCode == 200 {
            progress(1)
            return sha
        }
        var req = request("PUT", "/api/blobs/\(sha)", query: ["mime": mime])
        req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        req.timeoutInterval = 60
        let total = Double(max(data.count, 1))
        progress(0)
        let (body, response) = try await API.session.upload(for: req, from: data,
                                                             delegate: SentBytes { progress(min(Double($0) / total, 1)) })
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(code) else { throw APIError.http(code, String(data: body, encoding: .utf8) ?? "") }
        progress(1)
        return sha
    }

    /// PUT the missing parts in parallel, then have the server stitch and verify them. False: try again.
    /// Progress counts the bytes each part has sent so far, not just finished parts: a screenshot is a
    /// single part, so counting parts left the ring at zero until the very end.
    private func uploadParts(_ data: Data, _ start: UploadStart, progress: @escaping (Double) -> Void) async throws -> Bool {
        guard let uid = start.id, let partSize = start.partSize, let parts = start.parts else { return false }
        let meter = UploadMeter(done: start.received ?? 0, total: data.count, report: progress)
        let ok = await withTaskGroup(of: Bool.self) { group -> Bool in
            var queue = parts[...]
            func next() {
                guard let part = queue.popFirst(), let url = URL(string: part.url) else { return }
                let lower = (part.number - 1) * partSize
                let body = data.subdata(in: lower..<min(lower + partSize, data.count))
                group.addTask {
                    var req = URLRequest(url: url)
                    req.httpMethod = "PUT"
                    for attempt in 0..<3 {
                        let sending = SentBytes { meter.sending(part.number, $0) }
                        if let (_, response) = try? await API.bucket.upload(for: req, from: body, delegate: sending) {
                            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
                            if code == 200 { meter.finished(part.number, body.count); return true }
                            if [400, 403, 404].contains(code) { meter.sending(part.number, 0); return false }   // expired or aborted: ask again
                        }
                        meter.sending(part.number, 0)
                        try? await Task.sleep(for: .seconds(Double(2 << attempt)))
                    }
                    return false
                }
            }
            for _ in 0..<12 { next() }
            var allOK = true
            for await done in group {
                if !done { allOK = false }
                next()
            }
            return allOK
        }
        guard ok else { return false }
        var req = request("POST", "/api/uploads/\(uid)/complete", body: Data("{}".utf8))
        req.timeoutInterval = 600
        let (body, response) = try await API.session.data(for: req)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        if code == 409 { return false }   // some parts never arrived
        guard (200..<300).contains(code) else { throw APIError.http(code, String(data: body, encoding: .utf8) ?? "") }
        return true
    }

    /// An upload's progress across its parts: finished parts plus what each part in flight has sent
    /// (a retried part starts again from zero). Called from URLSession's delegate queue.
    private final class UploadMeter: @unchecked Sendable {
        private let lock = NSLock()
        private var done: Int
        private var inFlight: [Int: Int64] = [:]
        private let total: Double
        private let report: (Double) -> Void

        init(done: Int, total: Int, report: @escaping (Double) -> Void) {
            self.done = done
            self.total = Double(max(total, 1))
            self.report = report
            report(Double(done) / self.total)
        }

        func sending(_ part: Int, _ bytes: Int64) { update { $0.inFlight[part] = bytes } }
        func finished(_ part: Int, _ bytes: Int) { update { $0.inFlight[part] = nil; $0.done += bytes } }

        private func update(_ change: (UploadMeter) -> Void) {
            lock.lock()
            change(self)
            let fraction = min((Double(done) + Double(inFlight.values.reduce(0, +))) / total, 1)
            lock.unlock()
            report(fraction)
        }
    }

    /// One part's bytes sent so far, from its own upload task.
    private final class SentBytes: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        let onSent: (Int64) -> Void
        init(_ onSent: @escaping (Int64) -> Void) { self.onSent = onSent }

        func urlSession(_ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64,
                        totalBytesSent: Int64, totalBytesExpectedToSend: Int64) {
            onSent(totalBytesSent)
        }
    }

    func createAttachment(name: String, kind: String, files: [FileBody]) async throws -> CreatedAttachment {
        try await send("POST", "/api/attachments", AttachmentUploadBody(name: name, kind: kind, files: files))
    }

    func registerPush(token: String, deviceName: String, environment: String) async throws {
        let _: Empty = try await send("POST", "/api/push/register",
                                      PushRegisterBody(token: token, deviceName: deviceName, environment: environment))
    }
}

struct Empty: Codable {}
struct EmptyBody: Encodable {}

struct WhoAmI: Codable {
    let name: String
    let role: String
    let member: Member
}

func sha256Hex(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}
