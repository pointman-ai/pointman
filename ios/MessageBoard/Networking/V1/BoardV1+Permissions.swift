import Foundation
import OpenAPIRuntime

// API v1 for permission rules in a machine's ~/.claude/settings.json (MB-335/336/337,
// docs/dev/permissions.md): a request's card, approving it signed by this device, declining it, and a
// machine's five lists. Approving and declining are for owners (core answers anyone else 403);
// the lists are for anyone in the workspace. Shared with the Mac.

extension BoardV1 {
    /// A permission request as it is now (its card's state).
    func permission(_ id: String, in ws: String) async throws -> PermissionRequest {
        switch try await client.getPermission(path: .init(workspace_id: ws, permission_id: id)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.permission.flatMap { V1Models.permission($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Approves it with `permission.add` signed by this device: core queues the job for the machine's
    /// node, which checks the signature before it writes the rule. 409: decided already, or no node
    /// there takes permission rules.
    func approvePermission(_ id: String, signed: SignedRequest, in ws: String) async throws -> PermissionRequest {
        let body = Components.Schemas.ApprovePermissionRequest(permission: .init(id), signed: Self.signed(signed))
        switch try await client.approvePermission(path: .init(workspace_id: ws, permission_id: id), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.permission.flatMap { V1Models.permission($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Not now: declined, unsigned. 409 if it was decided already.
    func declinePermission(_ id: String, in ws: String) async throws -> PermissionRequest {
        switch try await client.declinePermission(path: .init(workspace_id: ws, permission_id: id), body: .json(.init(permission: .init(id)))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.permission.flatMap { V1Models.permission($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A machine's five lists, read by its node just now (a `permission.list` job), each by its settings key
    /// (`permissions.allow`…). 409: no node there takes it; 502: the node failed; 504: no answer in 10 s.
    func permissionLists(on machine: String, in ws: String) async throws -> (file: String, lists: [String: [String]]) {
        switch try await client.listPermissionRules(path: .init(workspace_id: ws, machine_id: machine)) {
        case .ok(let ok):
            let got = try ok.body.json
            var lists: [String: [String]] = [:]
            for r in got.permissionRules ?? [] {
                guard let rule = r.rule, let list = Self.permissionList(r.list) else { continue }
                lists[list, default: []].append(rule)
            }
            return (got.file ?? "", lists)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A PermissionList as the settings file's key the apps keep (`PERMISSION_LIST_AUTO_MODE_ALLOW` ->
    /// `autoMode.allow`); one a newer core adds as its word.
    static func permissionList(_ value: String?) -> String? {
        guard let word = word(value, "PERMISSION_LIST_") else { return nil }
        switch word {
        case "allow", "ask", "deny": return "permissions." + word
        case "auto_mode_allow": return "autoMode.allow"
        case "auto_mode_environment": return "autoMode.environment"
        default: return word
        }
    }
}

extension V1Models {
    /// A permission request from the typed calls: who asked and who decided by handle, its list as the file's key.
    static func permission(_ p: Components.Schemas.Permission, linked: Linked) -> PermissionRequest? {
        guard let id = p.id else { return nil }
        return PermissionRequest(id: id, rule: p.rule ?? "", list: BoardV1.permissionList(p.list) ?? "", machine: MachineNames.shared.key(p.machine) ?? "",
                                 file: p.file ?? "", why: p.why, askedBy: linked.member(p.askedBy)?.handle,
                                 state: BoardV1.word(p.state, "STATE_") ?? "", decidedBy: linked.member(p.decidedBy)?.handle,
                                 device: p.device, result: p.result)
    }
}
