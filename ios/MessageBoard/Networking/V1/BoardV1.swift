import Foundation
import HTTPTypes
import OpenAPIRuntime
import OpenAPIURLSession

// Core's API v1 for the apps (docs/dev/api-v1.md; how the apps use it: docs/dev/apps.md, section 12).
// The client in Generated/ is made from core's OpenAPI spec by ios/Tools/generate-v1-client.sh, so
// no shape is copied by hand. Screens go through this one type, so every call gets the same rules:
// the app's token on every request, a key on every write so a retry never posts twice, and core's
// errors ({"error": {"code", "message"}}) as BoardV1.Failure. Its method names stay put when the
// generated ones change. Shared with the Mac.

struct BoardV1 {
    typealias Me = Components.Schemas.MeOut
    typealias App = Components.Schemas.AppOut
    typealias Workspace = Components.Schemas.WorkspaceOut
    typealias Node = Components.Schemas.NodeOut
    typealias Integration = Components.Schemas.WorkspaceExtensionOut

    /// What core said went wrong: its code (`not_found`, `forbidden`…) and words for people.
    struct Failure: LocalizedError, Equatable {
        let status: Int
        let code: String
        let message: String
        var errorDescription: String? { message }
    }

    private let client: Client

    init(base: URL, token: String, transport: (any ClientTransport)? = nil) {
        client = Client(serverURL: base.appending(path: "v1"),
                        transport: transport ?? URLSessionTransport(configuration: .init(session: API.session)),
                        middlewares: [Bearer(token: token)])
    }

    init(_ api: API) { self.init(base: api.baseURL, token: api.token) }

    // MARK: you

    /// Who this app is signed in as, their workspaces, and this app.
    func me() async throws -> Me {
        switch try await client.me() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The apps signed in as you (this one is `current`).
    func apps() async throws -> [App] {
        switch try await client.listApps() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Signs an app out: its token stops working at once.
    func signOut(app id: String) async throws {
        switch try await client.signOutApp(path: .init(app: id)) {
        case .noContent: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't an app's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: a workspace

    /// The nodes in a workspace: which machine each is on, online or not, its version and disk.
    func nodes(in ws: String) async throws -> [Node] {
        switch try await client.listNodes(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The workspace's integrations (extensions), each with the nodes that have it and its state there.
    func integrations(in ws: String) async throws -> [Integration] {
        switch try await client.listWorkspaceExtensions(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: times

    /// Core's times (RFC 3339, UTC) as seconds since 1970, as the rest of the apps keep them.
    static func seconds(_ time: String?) -> Double? {
        guard let time else { return nil }
        return (fractional.date(from: time) ?? whole.date(from: time))?.timeIntervalSince1970
    }

    private static let fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    private static let whole = ISO8601DateFormatter()
}

extension BoardV1.Failure {
    /// From an answer the spec doesn't describe: core's error body when it has one.
    init(_ status: Int, _ payload: UndocumentedPayload) async {
        struct Envelope: Decodable { struct E: Decodable { let code: String; let message: String }; let error: E }
        if let body = payload.body, let data = try? await Data(collecting: body, upTo: 64 * 1024),
           let e = try? JSONDecoder().decode(Envelope.self, from: data) {
            self.init(status: status, code: e.error.code, message: e.error.message)
        } else {
            self.init(status: status, code: "http_\(status)", message: "Core answered \(status).")
        }
    }
}

/// The app's token on every request (the spec leaves `Authorization` to the client).
private struct Bearer: ClientMiddleware {
    let token: String

    func intercept(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String,
                   next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?))
        async throws -> (HTTPResponse, HTTPBody?) {
        var request = request
        request.headerFields[.authorization] = "Bearer \(token)"
        return try await next(request, body, baseURL)
    }
}

/// Answers from a closure instead of the network: for tests and previews. Gets the method, the path
/// (with its query) and the headers (names in lower case); gives back a status and a JSON body.
struct StubTransport: ClientTransport {
    let answer: @Sendable (_ method: String, _ path: String, _ headers: [String: String]) async throws -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var headers: [String: String] = [:]
        for field in request.headerFields { headers[field.name.canonicalName.lowercased()] = field.value }
        let path = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty
            ? request.path ?? "" : baseURL.path + (request.path ?? "")
        let (status, data) = try await answer(request.method.rawValue, path, headers)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}
