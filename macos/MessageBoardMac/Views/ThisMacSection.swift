import SwiftUI

/// Settings › Agents & Extensions › This Mac: whether agents work on this Mac, through the node inside the app
/// (ThisMacNode; James, thread 9927 [11581]). One switch: on, it sets the node up for this board (once) and adds it
/// to Login Items; off, it takes it out. A build without the node (Xcode's, keys-smoke) draws nothing and reads
/// nothing, so its page is as it was.
struct ThisMacSection: View {
    @Environment(AppModel.self) private var model
    @State private var node = ThisMacNode.shared
    private let name = ThisMacNode.suggestedName()
    @State private var checking: NodePin?

    private var pin: NodePin { NodePin.of(model.myDevices) }
    /// the switch: on once set up and running, or while it waits for Login Items. A job running with no agent.toml
    /// (the app quit before setting it up) reads off, and the switch finishes it (loupe, 9927 [11845])
    private var on: Bool { (node.status == .on && node.setUpFor != nil) || node.status == .needsApproval }

    var body: some View {
        if node.carried { section }
    }

    private var section: some View {
        Section {
            Toggle("Agents can work on this Mac", isOn: Binding(get: { on }, set: { switchTo($0) }))
                .disabled(node.busy || model.api == nil || wrongBoard || (node.inTheDownload && !on))
                .settingStop(SettingsItem.thisMac.id, activate: { switchTo(!on) })
                .accessibilityIdentifier("this-mac-node")
            if node.setUpFor == nil && node.status != .needsApproval {
                LabeledContent("Its name among your machines", value: name)
            }
            LabeledContent("Node", value: stateLine)
            if node.status == .needsApproval || node.problemIsLoginItems {
                Button("Open Login Items…") { node.openLoginItems() }
                    .settingStop("agents.this-mac.login-items", activate: { node.openLoginItems() })
            }
            if let problem = node.problem {
                Text(problem).foregroundStyle(Tone.warm)
            }
        } header: {
            Text("This Mac")
        } footer: {
            Text(footer)
        }
        .onAppear { node.refresh() }
        .confirmationDialog(checkTitle, isPresented: Binding(get: { checking != nil }, set: { if !$0 { checking = nil } })) {
            Button("It Matches: Turn On") { turnOn() }
            Button("Cancel", role: .cancel) { checking = nil }
        } message: {
            Text("This Mac trusts your devices through that one. Compare the fingerprint before you go on.")
        }
    }

    private var wrongBoard: Bool {
        guard let server = node.setUpFor, let api = model.api else { return false }
        return !ThisMacNode.same(server, api.baseURL)
    }

    private var stateLine: String {
        if node.busy { return "Setting up…" }
        switch node.status {
        case .on: return node.setUpFor == nil ? "Not set up yet" : "Running, at login too"
        case .needsApproval: return "Waiting for its switch in Login Items"
        case .off: return node.setUpFor == nil ? "Not set up" : "Off"
        case .notCarried: return ""
        }
    }

    private var footer: String {
        if node.status == .notCarried {
            return "Pointman from the download runs this Mac's node, so agents can work here. This build doesn't carry it."
        }
        if node.inTheDownload, !on {
            return ThisMacNode.moveFirst
        }
        if wrongBoard, let server = node.setUpFor {
            return "This Mac's node is set up for \(URL(string: server)?.host() ?? server), not this board."
        }
        if node.status == .on, node.setUpFor == nil {
            return "Its job is under Login Items, but this Mac isn't set up yet: turn it on to finish."
        }
        if node.status == .off, node.setUpFor != nil {
            return "This Mac's node is set up already (`pointman init`). Turned on here, Pointman runs it instead: the same settings, under Login Items."
        }
        if node.status == .off, case .none(let why) = pin {
            return "Agents run here as you, under Login Items. \(why)"
        }
        return "Agents run here as you, under Login Items. Off, they don't, and the node's settings stay for next time."
    }

    private var checkTitle: String {
        guard case .other(let device, let fp)? = checking else { return "" }
        return "Does \(device) show \(fp) under Settings › This device?"
    }

    private func switchTo(_ wanted: Bool) {
        guard wanted != on, !node.busy else { return }
        guard wanted else {
            Task { await node.turnOff() }
            return
        }
        // a first device that isn't this Mac is checked by you, as `pointman init` asks at a terminal
        if node.setUpFor == nil, case .other = pin {
            checking = pin
            return
        }
        turnOn()
    }

    private func turnOn() {
        let pin = checking ?? pin
        checking = nil
        guard let api = model.api else { return }
        Task { await node.turnOn(api: api, name: name, pin: pin) }
    }
}

extension View {
    /// Once, signed in on a build that carries the node and with no node set up here: whether agents should work on
    /// this Mac. Set Up opens Settings › Agents & Extensions, where This Mac's switch is.
    func asksToRunTheNode() -> some View { modifier(AsksToRunTheNode()) }
}

private struct AsksToRunTheNode: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @AppStorage("thisMacNodeAsked") private var asked = false
    @State private var asking = false

    func body(content: Content) -> some View {
        content
            .task(id: model.isPaired) {
                guard model.isPaired, !asked else { return }
                let node = ThisMacNode.shared
                node.refresh()
                asking = node.status == .off && node.setUpFor == nil
            }
            .alert("Let agents work on this Mac?", isPresented: $asking) {
                Button("Set Up…") {
                    asked = true
                    SettingsNav.shared.page = .agents
                    SettingsNav.shared.target = SettingsItem.thisMac.id
                    openSettings()
                }
                Button("Not Now", role: .cancel) { asked = true }
            } message: {
                if ThisMacNode.shared.inTheDownload {
                    Text("Pointman can run this Mac's node, so your agents work here, as you. First drag Pointman into Applications and open it from there: from its download, macOS won't let it.")
                } else {
                    Text("Pointman can run this Mac's node, so your agents work here, as you. It's one switch, under Settings › Agents & Extensions › This Mac.")
                }
            }
    }
}
