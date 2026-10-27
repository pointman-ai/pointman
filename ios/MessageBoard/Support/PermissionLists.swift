import SwiftUI

// A machine's permission rules (MB-337, James in thread 4841 [5142]): the five lists of its
// ~/.claude/settings.json that permission requests write to, read by its node through core
// (`list_permission_rules`, a `permission.list` job; only those lists ever leave the machine, never `env`).
// Read-only: adding one is a request and a signed Approve (PermissionCard). Anyone in the workspace
// may read them (613c6ce); only owners approve. Shared with the Mac.

/// The lists in the order they're shown, with what each does said plainly.
enum PermissionListNames {
    static let order = ["permissions.allow", "permissions.ask", "permissions.deny", "autoMode.allow", "autoMode.environment"]

    static func title(_ list: String) -> String {
        switch list {
        case "permissions.allow": return "Allow"
        case "permissions.ask": return "Ask first"
        case "permissions.deny": return "Deny"
        case "autoMode.allow": return "Auto mode: allow"
        case "autoMode.environment": return "Auto mode: trusted"
        default: return list
        }
    }

    /// what a rule says, as shown: "$defaults" is Claude Code's own list kept in place
    static func shown(_ rule: String) -> String { rule == "$defaults" ? "Claude Code's built-in rules" : rule }
}

/// The five lists, one group each, loaded when shown. An empty list says so rather than vanish.
struct MachinePermissionsList: View {
    @Environment(AppModel.self) private var model
    let machine: String
    @State private var lists: [String: [String]]?
    @State private var file = "~/.claude/settings.json"
    @State private var problem: String?

    var body: some View {
        Group {
            if let lists {
                ForEach(PermissionListNames.order, id: \.self) { name in
                    let rules = lists[name] ?? []
                    VStack(alignment: .leading, spacing: 4) {
                        Text(PermissionListNames.title(name)).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        if rules.isEmpty {
                            Text("None").font(.callout).foregroundStyle(.tertiary)
                        }
                        ForEach(Array(rules.enumerated()), id: \.offset) { _, rule in
                            Text(PermissionListNames.shown(rule))
                                .font(rule == "$defaults" ? .callout : .callout.monospaced())
                                .foregroundStyle(rule == "$defaults" ? .secondary : .primary)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(.vertical, 2)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("permissions-\(name)")
                }
                Text("From \(file) on \(MachineNames.shared.name(machine)). Agents ask for more with a card in their thread.")
                    .font(.caption).foregroundStyle(.secondary)
            } else if let problem {
                Text(problem).font(.callout).foregroundStyle(.secondary)
            } else {
                MarkLoader()
            }
        }
        .task(id: machine) { await load() }
    }

    private func load() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            let got = try await v1.permissionLists(on: machine, in: ws)
            lists = got.lists
            file = got.file
            problem = nil
        } catch let e as BoardV1.Failure where e.status == 409 || e.status == 404 {
            problem = "\(MachineNames.shared.name(machine))'s node doesn't share its permission rules yet."
        } catch let e as BoardV1.Failure where e.status == 504 {
            problem = "\(MachineNames.shared.name(machine)) didn't answer in time: try again in a moment."
        } catch is CancellationError {
            return
        } catch {
            problem = "Couldn't read \(MachineNames.shared.name(machine))'s rules: \(LoadFailure(error).message)"
        }
    }
}

/// The lists on a page of their own (iPhone and iPad), from a machine's page.
struct MachinePermissionsPage: View {
    let machine: String

    var body: some View {
        List { Section { MachinePermissionsList(machine: machine) } }
            .lookSky()
            .navigationTitle("Permissions")
    }
}
