import Foundation
import OpenAPIRuntime

// API v1 for permission rules in a machine's ~/.claude/settings.json (MB-335/336/337,
// docs/dev/permissions.md): a request's card, approving it signed by this device, declining it, and a
// machine's five lists. Approving and declining are for owners (core answers anyone else 403);
// the lists are for anyone in the workspace. Shared with the Mac.

extension BoardV1 {
    typealias Permission = Components.Schemas.Permission
    typealias PermissionLists = Components.Schemas.PermissionLists

    /// A permission request as it is now (its card's state).
    func permission(_ id: String, in ws: String) async throws -> PermissionRequest {
        switch try await client.getPermission(path: .init(perm: id, ws: ws)) {
        case .ok(let ok): return V1Models.permission(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that request.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Approves it with `permission.add` signed by this device: core queues the job for the machine's
    /// node, which checks the signature before it writes the rule. 409: decided already, or no node
    /// there takes permission rules.
    func approvePermission(_ id: String, signed: SignedRequest, in ws: String) async throws -> PermissionRequest {
        let body = Components.Schemas.PermissionApproval(signed: Self.signed(signed))
        switch try await client.approvePermission(path: .init(perm: id, ws: ws), body: .json(body)) {
        case .ok(let ok): return V1Models.permission(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that approval.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Not now: declined, unsigned. 409 if it was decided already.
    func declinePermission(_ id: String, in ws: String) async throws -> PermissionRequest {
        switch try await client.declinePermission(path: .init(perm: id, ws: ws)) {
        case .ok(let ok): return V1Models.permission(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't decline that request.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A machine's five lists, read by its node just now (a `permission.list` job). 409: no node
    /// there takes it; 502: the node failed; 504: no answer in 10 s.
    func permissionLists(on machine: String, in ws: String) async throws -> (file: String, lists: [String: [String]]) {
        switch try await client.listPermissions(path: .init(machine: machine, ws: ws)) {
        case .ok(let ok):
            let got = try ok.body.json
            return (got.file, got.lists.additionalProperties)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that machine's rules.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: a spawn's folder (James, 1018 [6064]; FolderCard)

    func folderCard(_ id: String, in ws: String) async throws -> SpawnFolderCard {
        switch try await client.getFolder(path: .init(fold: id, ws: ws)) {
        case .ok(let ok): return V1Models.folder(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that card.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Allows it with `folder.allow` signed by this device: the machine's node checks the signature, adds the
    /// folder and the agent starts there. 409: answered already, or its node isn't taking folders.
    func allowFolder(_ id: String, signed: SignedRequest, in ws: String) async throws -> SpawnFolderCard {
        let body = Components.Schemas.FolderApproval(signed: Self.signed(signed))
        switch try await client.allowFolder(path: .init(fold: id, ws: ws), body: .json(body)) {
        case .ok(let ok): return V1Models.folder(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Not now: the agent starts in its node's own folder. 409 if it was answered already.
    func declineFolder(_ id: String, in ws: String) async throws -> SpawnFolderCard {
        switch try await client.declineFolder(path: .init(fold: id, ws: ws)) {
        case .ok(let ok): return V1Models.folder(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}
