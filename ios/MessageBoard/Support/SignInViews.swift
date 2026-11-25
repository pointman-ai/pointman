import AuthenticationServices
import SwiftUI

// Sign in with Pointman's screens (Support/SignIn.swift has the flow), the same in both apps: the button on the
// first screen, what went wrong and what to do about it, the workspace picker, and Settings' Switch Workspace.

extension SignInFlow {
    /// This app's flow: Info.plist's accounts, and AppModel.pair at the end. Nil where they aren't set.
    static func make(_ model: AppModel) -> SignInFlow? {
        guard let config = AccountsConfig.current else { return nil }
        let flow = SignInFlow(accounts: Accounts(config: config)) { [weak model] url, token, name in
            try await model?.pair(url: url, token: token, name: name)
            #if os(macOS)
            await model?.refreshBoard()                  // as the Mac's other ways in do: its window loads nothing itself
            #endif
        }
        flow.current = model.api?.baseURL
        return flow
    }

    /// What it's doing, for the button while it's busy: on the Mac, while AuthKit's page is in your browser, what to do there.
    var status: String? {
        #if os(macOS)
        if step == .signingIn, BrowserSignIn.shared.waiting { return "Finish signing in in your browser…" }
        #endif
        return switch step {
        case .signingIn: "Signing in…"
        case .loading: "Finding your workspaces…"
        case .joining(let workspace): "Joining \(workspace.name)…"
        default: nil
        }
    }

    /// The picker is up: there's a choice, or one was made in it and is being joined.
    var picking: Bool {
        switch step {
        case .picking: true
        case .joining: workspaces.count > 1
        default: false
        }
    }
}

extension WebAuthenticationSession {
    /// AuthKit's page in the system's web sheet, back at pointman://auth/callback. On the Mac, in your default browser
    /// instead (BrowserSignIn), where you may well be signed in already: the sheet only has Safari's cookies.
    var signIn: SignInFlow.Web {
        #if os(macOS)
        { url in try await BrowserSignIn.shared.web(url) }
        #else
        { url in try await self.authenticate(using: url, callbackURLScheme: AccountsConfig.callbackScheme) }
        #endif
    }
}

/// The first screen's way in: Sign in with Pointman, what it's doing while it works, and what went wrong.
struct SignInWithPointman: View {
    let flow: SignInFlow
    @Environment(\.webAuthenticationSession) private var session

    var body: some View {
        VStack(spacing: Space.m) {
            Button {
                Task { await flow.start(web: session.signIn) }
            } label: {
                HStack(spacing: Space.s) {
                    if flow.busy, !flow.picking { MarkLoader(height: 16, label: flow.status ?? "Signing in") }
                    Text(!flow.picking ? flow.status ?? "Sign in with Pointman" : "Sign in with Pointman")
                }
                .font(.body.weight(.semibold))
                .frame(maxWidth: .infinity)
            }
            .inkButton()
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
            .disabled(flow.busy)
            .accessibilityIdentifier("sign-in-pointman")
            #if os(macOS)
            if BrowserSignIn.shared.waiting {
                Button("Cancel") { BrowserSignIn.shared.cancel() }
                    .buttonStyle(.link)
                    .accessibilityIdentifier("sign-in-cancel")
            }
            #endif
            if let problem = flow.problem, !flow.picking {
                SignInProblemView(flow: flow, problem: problem)
            }
        }
    }
}

/// What went wrong, in words, and the way on from it.
struct SignInProblemView: View {
    let flow: SignInFlow
    let problem: SignInFlow.Problem
    @Environment(\.webAuthenticationSession) private var session

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(words).font(.callout).foregroundStyle(tone).fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("sign-in-problem")
            HStack(spacing: Space.l) {
                if problem.offersConsole {
                    Link("Open \(AccountsConfig.console.host() ?? "the console")", destination: AccountsConfig.console).tint(Tone.new)
                }
                switch problem {
                case .full, .unverified, .noWorkspaces:
                    Button("Use Another Account") { another() }
                case .notIn where !flow.picking:         // the picker has its own
                    Button("Use Another Account") { another() }
                default:
                    EmptyView()
                }
            }
            .font(.callout.weight(.medium))
            #if os(macOS)
            .buttonStyle(.link)
            #else
            .buttonStyle(.borderless)
            #endif
        }
        .padding(Space.m)
        .statusCard(tone)
    }

    private var words: String {
        switch problem {
        case .full(let email):
            "We're full for now. Ask for a workspace in the console to join the waitlist, and we'll email \(email ?? "you") when there's room."
        case .unverified(let email):
            "\(email ?? "This account") isn't verified yet. Open the verification email we sent, then sign in again."
        case .noWorkspaces(let email):
            "You're signed in as \(email), but not in a workspace yet. Make one in the console, or ask to be invited to one."
        case .notIn(let workspace, let email):
            "\(email ?? "This account") isn't in \(workspace). Sign in with the account that is, or ask whoever runs \(workspace) to invite you."
        case .expired:
            "The workspace took too long to let you in. Try again."
        case .failed(let message):
            message
        }
    }

    private var tone: Color {
        if problem.offersConsole { return Tone.warm }
        return Tone.needsYou
    }

    private func another() {
        Task { await flow.another(web: session.signIn) }
    }
}

/// Your workspaces, to pick one: each with its address and your role, one still being made greyed out, the one
/// this app's in now ticked (Settings), and a spinner on the one being joined.
struct WorkspacePicker: View {
    let flow: SignInFlow
    /// the core this app's signed in to now, in Settings
    var current: URL? = nil
    var title = "Choose a Workspace"
    @Environment(\.webAuthenticationSession) private var session

    var body: some View {
        List {
            Section {
                ForEach(flow.workspaces) { workspace in
                    Button {
                        Task { await flow.join(workspace) }
                    } label: {
                        row(workspace)
                    }
                    .tint(.primary)                          // a row, not a link: the accent is for the picked one
                    #if os(macOS)
                    .buttonStyle(.plain)                     // a row, not a bordered button, lit under the pointer
                    .hoverTarget()
                    #endif
                    .disabled(!workspace.ready || flow.busy || isCurrent(workspace))
                    .accessibilityIdentifier("workspace-\(workspace.name)")
                }
            } footer: {
                if let email = flow.user?.email { Text("Signed in as \(email)") }
            }
            if let problem = flow.problem {
                Section { SignInProblemView(flow: flow, problem: problem) }
            }
            Section {
                Button("Use Another Account") {
                    Task { await flow.another(web: session.signIn) }
                }
                #if os(macOS)
                .buttonStyle(.link)
                #endif
                .disabled(flow.busy)
            }
        }
        .navigationTitle(title)
    }

    /// james.pointman.network, with its port only if it has one
    static func address(_ url: URL) -> String {
        guard let host = url.host() else { return url.absoluteString }
        return url.port.map { "\(host):\($0)" } ?? host
    }

    private func isCurrent(_ workspace: AccountWorkspace) -> Bool { workspace.isCore(current) }

    private func row(_ workspace: AccountWorkspace) -> some View {
        HStack(spacing: Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                Text(workspace.name).font(.headline).foregroundStyle(workspace.ready ? .primary : .secondary)
                Text(workspace.ready ? Self.address(workspace.url) : "Being set up…")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer()
            if let role = workspace.role {
                Text(role.capitalized).font(.caption.weight(.medium)).foregroundStyle(.secondary)
            }
            if flow.step == .joining(workspace) {
                MarkLoader(label: "Joining \(workspace.name)")
            } else if isCurrent(workspace) {
                Image(systemName: "checkmark").foregroundStyle(Tone.done).accessibilityLabel("This app is in it")
            } else if workspace.ready {
                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
            }
        }
        .contentShape(Rectangle())
        .padding(.vertical, 2)
    }
}

/// Settings › Account & devices › Switch Workspace: your other workspaces, with the session this device kept, so
/// no web page unless it's gone. Picking one signs this app in to it, as pairing again would.
struct SwitchWorkspaceView: View {
    /// a link's workspace (WorkspaceLink): straight into it, no picker, then "You're in <name>"
    var into: String? = nil
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.webAuthenticationSession) private var session
    @State private var flow: SignInFlow?

    var body: some View {
        Group {
            switch flow?.step {
            case nil, .start where flow?.workspaces.isEmpty == true, .signingIn, .loading:
                VStack(spacing: Space.m) {
                    if let flow, let problem = flow.problem {
                        SignInProblemView(flow: flow, problem: problem)
                        Button("Try Again") { Task { await flow.reload(web: session.signIn) } }
                    } else {
                        MarkLoader(label: flow?.status ?? "Loading")
                        #if os(macOS)
                        if BrowserSignIn.shared.waiting, let status = flow?.status { Text(status).foregroundStyle(.secondary) }
                        #endif
                    }
                }
                .padding(Space.xl)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            default:
                if let flow { WorkspacePicker(flow: flow, current: model.api?.baseURL, title: "Switch Workspace") }
            }
        }
        .task {
            guard flow == nil, let made = SignInFlow.make(model) else { return }
            flow = made
            await made.reload(web: session.signIn, into: into)
        }
        .onChange(of: flow?.step) { _, step in
            guard case .signedIn(let workspace) = step else { return }
            if into != nil { model.notice = "You're in \(workspace.name)" }
            dismiss()
        }
        .navigationTitle("Switch Workspace")
    }
}

extension AppModel {
    /// A workspace's link opened (pointman://workspace/<name>, the console's Open): on its core already, just
    /// "You're in <name>", with no web page and no call to api.pointman.ai (James, channel 9927 [10914]). Otherwise,
    /// signed out, the first screen signs in straight into it (signsInFromLinks); signed in, Switch Workspace does
    /// (switchesWorkspaceFromLinks).
    func openWorkspace(_ link: WorkspaceLink) {
        if link.isCore(api?.baseURL) {
            notice = "You're in \(link.name)"
            return
        }
        guard AccountsConfig.current != nil else {
            notice = "This build can't sign in with Pointman."
            return
        }
        workspaceLink = link
    }
}

extension View {
    /// The first screen: a workspace's link (AppModel.workspaceLink) signs in with Pointman, straight into it.
    func signsInFromLinks(_ flow: SignInFlow?) -> some View { modifier(SignsInFromLinks(flow: flow)) }

    /// Signed in: a workspace's link opens Switch Workspace on it, in a sheet, which joins it, or says "You're in
    /// <name>" if this app's in it already.
    func switchesWorkspaceFromLinks() -> some View { modifier(SwitchesWorkspaceFromLinks()) }
}

/// A link comes in while the app is still coming forward, and AuthKit's web sheet started then fails
/// (presentationContextInvalid, seen on the simulator): both of these take it once the window is active.
private struct SignsInFromLinks: ViewModifier {
    let flow: SignInFlow?
    @Environment(AppModel.self) private var model
    @Environment(\.webAuthenticationSession) private var session
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content
            .onChange(of: model.workspaceLink, initial: true) { take() }
            .onChange(of: flow == nil) { take() }        // a link that opened the app, before the flow was made
            .onChange(of: phase) { take() }
    }

    private func take() {
        guard phase == .active, !model.isPaired, let flow, !flow.busy, let link = model.workspaceLink else { return }
        model.workspaceLink = nil
        Task {
            await flow.start(web: session.signIn, into: link.name)
            if case .signedIn(let workspace) = flow.step { model.notice = "You're in \(workspace.name)" }
        }
    }
}

private struct SwitchesWorkspaceFromLinks: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var phase
    /// the link Switch Workspace is open on
    @State private var shown: WorkspaceLink?

    func body(content: Content) -> some View {
        content
            .onChange(of: model.workspaceLink, initial: true) { take() }
            .onChange(of: phase) { take() }
            .sheet(item: $shown) { link in
                NavigationStack {
                    SwitchWorkspaceView(into: link.name)
                        .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { shown = nil } } }
                }
                #if os(macOS)
                .frame(width: 460, height: 420)
                #endif
            }
    }

    private func take() {
        guard phase == .active, model.isPaired, let link = model.workspaceLink else { return }
        model.workspaceLink = nil
        shown = link
    }
}

/// Settings › Account & devices: Switch Workspace, where this device signed in with Pointman.
struct SwitchWorkspaceRow: View {
    @State private var kept = AccountsConfig.current != nil && KeychainAccountStore.shared.load() != nil
    #if os(macOS)
    @State private var switching = false
    #endif

    var body: some View {
        if kept {
            #if os(macOS)
            Button("Switch Workspace…") { switching = true }
                .accessibilityIdentifier("settings-switch-workspace")
                .sheet(isPresented: $switching) {
                    NavigationStack {
                        SwitchWorkspaceView()
                            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { switching = false } } }
                    }
                    .frame(width: 460, height: 420)
                }
            #else
            NavigationLink {
                SwitchWorkspaceView()
            } label: {
                Label("Switch Workspace", systemImage: "arrow.left.arrow.right")
            }
            .accessibilityIdentifier("settings-switch-workspace")
            #endif
        }
    }
}

extension SignInFlow.Problem {
    /// The console is the way on: making a workspace there, or joining the waitlist when we're full
    var offersConsole: Bool {
        switch self {
        case .noWorkspaces, .full: true
        default: false
        }
    }
}
