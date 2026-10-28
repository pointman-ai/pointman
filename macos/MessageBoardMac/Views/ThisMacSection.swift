import SwiftUI

/// Settings › Agents & Extensions › This Mac: whether agents work on this Mac, through the node inside the app
/// (ThisMacNode; James, thread 9927 [11581]). One switch: on, it sets the node up for this board (once) and adds it
/// to Login Items; off, it takes it out. Either way it's `app.mac.node` for this Mac alone, which launch reads (on by
/// default: TurnsOnTheNode). A build without the node (Xcode's, keys-smoke) draws nothing and reads nothing, so its
/// page is as it was.
struct ThisMacSection: View {
    @Environment(AppModel.self) private var model
    @State private var node: ThisMacNode
    private let name = ThisMacNode.suggestedName()
    @State private var checking: NodePin?
    /// the switch's setting on its way to core
    @State private var saving = false
    /// what this Mac is among your machines once it's set up (agent.toml's name): its row opens it (MB-660)
    @State private var machine: String?

    @MainActor init(node: ThisMacNode = .shared) {
        _node = State(initialValue: node)
    }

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
                .disabled(node.busy || saving || model.api == nil || wrongBoard || (!node.inApplications && !on))
                .settingStop(SettingsItem.thisMac.id, activate: { switchTo(!on) })
                .accessibilityIdentifier("this-mac-node")
            if node.setUpFor == nil && node.status != .needsApproval {
                LabeledContent("Its name among your machines", value: name)      // not one yet: nothing to open
            } else if let machine, !wrongBoard {
                LabeledContent("Among your machines") {
                    RefChip(model.look(machine: machine), url: Ref.machine(machine))
                        .settingRef("agents.this-mac", Ref.machine(machine))
                }
                .accessibilityIdentifier("this-mac-machine")
            }
            LabeledContent("Node", value: stateLine)
            if node.status == .needsApproval || node.problemIsLoginItems {
                Button("Open Login Items…") { node.openLoginItems() }
                    .settingStop("agents.this-mac.login-items", activate: { node.openLoginItems() })
            }
            if let problem = node.problem {
                Text(problem).foregroundStyle(Tone.warm)
            }
            if node.stopped && node.status == .on {                 // MB-557: registered again, and still not running
                Text(node.otherCopy.map { ThisMacNode.otherCopyText($0) } ?? ThisMacNode.stoppedText).foregroundStyle(Tone.warm)
                Button("Start It Again") { Task { await node.startAgain() } }
                    .disabled(node.busy)
                    .settingStop("agents.this-mac.start-again", activate: { Task { await node.startAgain() } })
            }
        } header: {
            Text("This Mac")
        } footer: {
            Text(footer)
        }
        .onAppear { node.refresh() }
        .task(id: node.setUpFor) {                      // its hostname in app.toml, kept as its id once core names it (TYPES-20)
            machine = ThisMacNode.machine(in: try? String(contentsOf: node.toml, encoding: .utf8)).map(MachineNames.shared.key(stored:))
        }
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
        case .on: return node.setUpFor == nil ? "Not set up yet" : node.stopped ? "Not running" : "Running, at login too"
        case .needsApproval: return "Waiting for its switch in Login Items"
        case .off: return node.setUpFor == nil ? "Not set up" : "Off"
        case .notCarried: return ""
        }
    }

    private var footer: String {
        if node.status == .notCarried {
            return "Pointman from the download runs this Mac's node, so agents can work here. This build doesn't carry it."
        }
        if !node.inApplications {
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
        if node.status == .off, node.setUpFor == nil, !(model.config ?? AppConfig()).macNode {
            let own = model.config?.device.map { " (app.\($0).toml)" } ?? ""
            return "Off for this Mac\(own), so Pointman doesn't turn it on at launch. Your other Macs keep theirs."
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
        guard wanted != on, !node.busy, !saving else { return }
        guard wanted else {
            Task { if await saved(false) { await node.turnOff() } }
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
        Task { if await saved(true) { await node.turnOn(api: api, name: name, pin: pin) } }
    }

    /// `app.mac.node` for this Mac alone, as the switch is set, for launch to read. Not saved, nothing else happens,
    /// and the switch says why.
    private func saved(_ wanted: Bool) async -> Bool {
        saving = true
        defer { saving = false }
        guard let said = await model.setMacNode(wanted) else { return true }
        node.problem = "Couldn't save that for this Mac: \(said)"
        return false
    }
}

extension AppModel {
    /// `app.mac.node` for this Mac alone (its own layer: AppConfig.ownLayer), unless it reads that already: nil once
    /// saved, or why not. With no name for this device from core nothing is sent, since it would go to every device.
    func setMacNode(_ on: Bool) async -> String? {
        guard (config ?? AppConfig()).macNode != on else { return nil }
        return await setConfig(quiet: true) { c in
            guard c.device != nil else { throw ConfigRefused(message: "core hasn't said this Mac's name yet") }
            return [AppConfig.macNodeKey: .bool(on)]
        }
    }
}

extension View {
    /// This Mac's node, on by default (James, thread 1018 [13711]): once a launch, signed in, with your settings and
    /// devices read, it's turned on as the switch does it, when ThisMacNode.atLaunch says so. Then Login Items is
    /// asked for when macOS needs your OK there.
    func turnsOnTheNode() -> some View { modifier(TurnsOnTheNode()) }
}

private struct TurnsOnTheNode: ViewModifier {
    @Environment(AppModel.self) private var model
    @State private var node = ThisMacNode.shared
    /// your first device is another, so its fingerprint is compared first, as the switch asks
    @State private var checking = false
    @State private var pin: NodePin = .none("")
    @State private var moveFirst = false
    @State private var loginItems = false

    /// signed in, with app.mac.node and your devices (the pin) read
    private var ready: Bool { model.isPaired && model.api != nil && model.config != nil && model.myDevices != nil }

    func body(content: Content) -> some View {
        content
            .task(id: ready) {
                guard ready, node.carried, node.firstAtLaunch() else { return }
                await node.healing?.value                   // the launch's look at the job first (MB-557)
                switch node.atLaunch(wanted: (model.config ?? AppConfig()).macNode) {
                case .nothing:
                    loginItems = node.healAsksForLoginItems     // registered again, and macOS wants your OK
                case .moveFirst:
                    moveFirst = true
                case .turnOn, .waitForLoginItems:
                    pin = NodePin.of(model.myDevices)
                    if case .other = pin { checking = true } else { await start() }
                }
            }
            .alert("Let agents work on this Mac?", isPresented: $checking) {
                Button("It Matches: Turn On") { Task { await start() } }
                Button("Not Now", role: .cancel) {}
            } message: {
                Text(checkText)
            }
            .alert("Let agents work on this Mac?", isPresented: $moveFirst) {
                Button("OK", role: .cancel) {}
            } message: {
                Text("Pointman runs this Mac's node, so your agents work here, as you. \(ThisMacNode.moveFirst)")
            }
            .sheet(isPresented: $loginItems) {
                LoginItemsPrompt(node: node) { loginItems = false }
            }
    }

    private var checkText: String {
        guard case .other(let device, let fp) = pin else { return "" }
        return "Pointman runs this Mac's node, so your agents work here, as you. It trusts your devices through \(device): "
            + "does \(device) show \(fp) under Settings › This device?"
    }

    private func start() async {
        guard let api = model.api else { return }
        await node.startAtLaunch(api: api, name: ThisMacNode.suggestedName(), pin: pin,
                                 wanted: (model.config ?? AppConfig()).macNode)
        loginItems = node.asksForLoginItems
    }
}

/// At launch, when this Mac's node needs your OK under System Settings › General › Login Items & Extensions (James,
/// thread 1018 [13711]), or macOS refused to add it there. Return opens Login Items, Esc leaves it for later (Settings
/// › Agents & Extensions › This Mac has the same button). It closes itself once the node's allowed.
struct LoginItemsPrompt: View {
    let node: ThisMacNode
    let done: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(alignment: .top, spacing: 16) {
                Image(nsImage: NSApp.applicationIconImage)
                    .resizable()
                    .frame(width: 56, height: 56)
                VStack(alignment: .leading, spacing: 8) {
                    Text(node.problemIsLoginItems ? "macOS didn't add this Mac's node" : "Allow Pointman under Login Items")
                        .font(.headline)
                    Text(node.problemIsLoginItems ? node.problem ?? "" : Self.allow)
                        .fixedSize(horizontal: false, vertical: true)
                        .foregroundStyle(.secondary)
                }
            }
            HStack {
                Spacer()
                Button("Later", action: done)
                    .keyboardShortcut(.cancelAction)
                Button("Open Login Items…") {
                    node.openLoginItems()
                    done()
                }
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("node-open-login-items")
            }
        }
        .padding(22)
        .frame(width: 460)
        .onChange(of: node.asksForLoginItems) { _, asks in
            if !asks { done() }
        }
    }

    static let allow = "Pointman runs this Mac's node, so your agents can work here, as you. macOS asks you once: turn "
        + "Pointman on under System Settings › General › Login Items & Extensions, and Pointman finishes setting it up."
}
