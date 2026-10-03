import SwiftUI

// Settings › Integrations (James, 868 [1760]; the shape in [1763]): what the workspace's nodes can
// add (Blender, Resolve…), where each is, and whether it's working there, from API v1
// (GET /v1/workspaces/{ws}/extensions). Viewing what an integration makes needs nothing on this
// device: its results are kinds the apps already draw. What needs you is a sign-in on a node, so
// that's what stands out. No pop-ups: integrations are suggested here and when you open a file that
// needs one. Shared with the Mac.

struct IntegrationsSection: View {
    @Environment(AppModel.self) private var model
    @State private var integrations: [BoardV1.Integration] = []
    @State private var failure: String?
    @State private var missing = false

    var body: some View {
        if !missing {
            Section {
                ForEach(Integrations.ordered(integrations), id: \.id) { IntegrationRow(integration: $0) }
                if integrations.isEmpty && failure == nil {
                    Text("None yet.").foregroundStyle(.secondary)
                }
                if let failure {
                    Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                    Button("Try Again") { Task { await load() } }
                }
            } header: {
                Text("Integrations")
            } footer: {
                Text("Added on a machine's node, and used by its agents. What they make shows here with nothing to install.")
            }
            .task { await load() }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            integrations = try await v1.integrations(in: ws)
            failure = nil
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true                              // a core from before API v1
        } catch {
            failure = "Can't load them: \(error.localizedDescription)"
        }
    }
}

enum Integrations {
    /// Ones that need you first, then ones on a machine, then the rest, each by name.
    static func ordered(_ list: [BoardV1.Integration]) -> [BoardV1.Integration] {
        func rank(_ i: BoardV1.Integration) -> Int { needsYou(i) ? 0 : (i.nodes ?? []).isEmpty ? 2 : 1 }
        return list.sorted { (rank($0), $0.name) < (rank($1), $1.name) }
    }

    /// A sign-in or a failure on any node.
    static func needsYou(_ i: BoardV1.Integration) -> Bool {
        (i.nodes ?? []).contains { ["needs_signin", "failed"].contains($0.state ?? "") }
    }

    /// Where it is: "On studio and nixos", or "Not on a machine yet".
    static func place(_ i: BoardV1.Integration) -> String {
        let at = (i.nodes ?? []).map { $0.machine ?? $0.node }
        switch at.count {
        case 0: return "Not on a machine yet"
        case 1: return "On \(at[0])"
        default: return "On " + at.dropLast().joined(separator: ", ") + " and " + at.last!
        }
    }

    /// What needs you, if anything: "Sign in on nixos", "Not working on studio", or both.
    static func problem(_ i: BoardV1.Integration) -> String? {
        let nodes = i.nodes ?? []
        func on(_ state: String) -> [String] { nodes.filter { $0.state == state }.map { $0.machine ?? $0.node } }
        let lines = [("Sign in on", on("needs_signin")), ("Not working on", on("failed"))]
            .filter { !$0.1.isEmpty }.map { "\($0.0) \($0.1.joined(separator: ", "))" }
        return lines.isEmpty ? nil : lines.joined(separator: " · ")
    }

    /// A symbol for a known integration.
    static func icon(_ id: String) -> String {
        switch id {
        case "blender": "cube"
        case "resolve": "film"
        case "github": "chevron.left.forwardslash.chevron.right"
        case "spacesheep": "doc.richtext"
        case "claude-design", "design": "paintpalette"
        default: "puzzlepiece.extension"
        }
    }
}

struct IntegrationRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let integration: BoardV1.Integration

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: Integrations.icon(integration.id)).foregroundStyle(.secondary).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(integration.name)
                if let summary = integration.summary {
                    Text(summary).font(.caption).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                }
                Text(Integrations.place(integration)).font(.caption).foregroundStyle(.secondary)
                if let problem = Integrations.problem(integration) {
                    Text(problem).font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}
