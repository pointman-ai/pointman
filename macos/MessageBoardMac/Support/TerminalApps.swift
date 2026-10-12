import AppKit
import SwiftUI

// Where terminals open (P9, MB-346; docs/dev/panes.md, "Terminals: built in, or your own"; James, in
// review): in Pointman's own pane, or in the terminal app you already use, beside Pointman and linked
// to it. The app opens the terminal as always and relays it (AttachRelay); the chosen app runs
// `pointman-node attach --socket <path>` (else `pointman attach`) through a login, interactive zsh, so
// the user's own PATH finds it (pm-cli, thread 5179 [5215]: `~/.local/bin` is added in ~/.zshrc). The key never goes on
// a command line: attach gets it over the socket.

enum TerminalApp: String, CaseIterable, Identifiable {
    case pointman, ghostty, iterm2, terminal, wezterm, kitty

    var id: String { rawValue }

    static let key = "terminalApp"

    /// the one chosen in Settings › Terminals, if it's still installed
    static var chosen: TerminalApp {
        let picked = UserDefaults.standard.string(forKey: key).flatMap(TerminalApp.init) ?? .pointman
        return picked == .pointman || picked.installed != nil ? picked : .pointman
    }

    var name: String {
        switch self {
        case .pointman: "Pointman"
        case .ghostty: "Ghostty"
        case .iterm2: "iTerm2"
        case .terminal: "Terminal"
        case .wezterm: "WezTerm"
        case .kitty: "kitty"
        }
    }

    var bundleID: String? {
        switch self {
        case .pointman: nil
        case .ghostty: "com.mitchellh.ghostty"
        case .iterm2: "com.googlecode.iterm2"
        case .terminal: "com.apple.Terminal"
        case .wezterm: "com.github.wez.wezterm"
        case .kitty: "net.kovidgoyal.kitty"
        }
    }

    /// where it's installed (nil: not on this Mac, or Pointman itself)
    var installed: URL? { bundleID.flatMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) } }

    /// The shell line attach runs: `pointman` from the user's own PATH (else ~/.local/bin), the socket
    /// quoted. Nothing secret is in it.
    static func attachLine(socket: String) -> String {
        let quoted = "'" + socket.replacingOccurrences(of: "'", with: "'\\''") + "'"
        // the Rust node's binary has attach today (c9495df); `pointman` hands on to it once it's the Rust CLI
        return #"exec "${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}" attach --socket "# + quoted
    }

    /// How it starts attach: its own arguments (Ghostty, WezTerm, kitty: a new instance running the
    /// command), or a `.command` file it opens (Terminal and iTerm2, which take no command at launch).
    enum Launch: Equatable {
        case arguments([String])
        case commandFile(String)
    }

    func launch(socket: String) -> Launch? {
        let shell = ["/bin/zsh", "-lic", Self.attachLine(socket: socket)]
        switch self {
        case .pointman: return nil
        case .ghostty: return .arguments(["-e"] + shell)
        case .wezterm: return .arguments(["start", "--always-new-process", "--"] + shell)
        case .kitty: return .arguments(shell)
        case .terminal, .iterm2:
            // the file removes itself as it starts, then becomes attach
            return .commandFile("#!/bin/zsh\nrm -f -- \"$0\"\n" + shell.dropLast().joined(separator: " ")
                                + " " + "'" + Self.attachLine(socket: socket).replacingOccurrences(of: "'", with: "'\\''") + "'\n")
        }
    }

    /// Starts attach in this app, and answers with the process attach will descend from: the new
    /// instance (Ghostty, WezTerm, kitty), or the app that runs the .command (Terminal, iTerm2). Throws
    /// when the app isn't installed or won't open.
    @MainActor
    func open(socket: String) async throws -> pid_t {
        guard let url = installed, let how = launch(socket: socket) else {
            throw AttachRelay.Problem("\(name) isn't installed on this Mac.")
        }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        switch how {
        case .arguments(let args):
            config.arguments = args
            config.createsNewApplicationInstance = true
            return try await NSWorkspace.shared.openApplication(at: url, configuration: config).processIdentifier
        case .commandFile(let script):
            let file = URL(fileURLWithPath: (socket as NSString).deletingLastPathComponent).appendingPathComponent("attach.command")
            try script.write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
            return try await NSWorkspace.shared.open([file], withApplicationAt: url, configuration: config).processIdentifier
        }
    }

    /// Brings its windows forward (the placeholder pane's "In Ghostty ↗").
    func bringForward() {
        guard let id = bundleID else { return }
        NSRunningApplication.runningApplications(withBundleIdentifier: id).first?.activate()
    }
}

/// Settings › Terminals: where terminals open on this Mac.
struct TerminalAppSection: View {
    @AppStorage(TerminalApp.key) private var picked = TerminalApp.pointman.rawValue

    var body: some View {
        let apps = TerminalApp.allCases.filter { $0 == .pointman || $0.installed != nil }
        Section {
            Picker("Open terminals in", selection: $picked) {
                ForEach(apps) { app in
                    Text(app == .pointman ? "Pointman" : app.name).tag(app.rawValue)
                }
            }
            .settingStop(SettingsItem.terminalApp.id, change: { by in
                if let next = cycled(picked, in: apps.map(\.rawValue), by: by) { picked = next }
            })
            .accessibilityIdentifier("terminal-app")
        } header: {
            Text("On this Mac")
        } footer: {
            Text("In your own app, the terminal opens beside Pointman and stays linked: its pane shows where it is, and closing either closes both. It needs `pointman attach` on this Mac.")
        }
    }
}
