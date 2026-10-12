import SwiftUI

// Settings › Apps signed in as you (James's words, thread 1777 [1798]): each app that acts as you
// (the iPhone, iPad and Mac apps, `pointman`), when it was last used, and Sign Out for the others, from
// core's API v1 (GET /v1/apps, DELETE /v1/apps/{id}). A lost phone is signed out from here. This
// app signs out with Disconnect / Sign Out further down, as before. Shared with the Mac.

struct SignedInAppsSection: View {
    @Environment(AppModel.self) private var model
    @State private var apps: [BoardV1.App] = []
    @State private var failure: String?
    @State private var missing = false
    @State private var signingOut: String?

    var body: some View {
        if !missing {
            Section {
                ForEach(SignedInApps.ordered(apps), id: \.id) { app in
                    SignedInAppRow(app: app, busy: signingOut == app.id,
                                   stop: app.current ? SettingsItem.signIns.id : "account.sign-in.\(app.id)") { Task { await signOut(app) } }
                }
                if let failure {
                    Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                    Button("Try Again") { Task { await load() } }
                }
            } header: {
                Text("Apps signed in as you")
            } footer: {
                Text("Each acts as you. Signing one out stops it at once; it needs a new pairing link to come back.")
            }
            .task { await load() }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            apps = try await BoardV1(api).apps()
            failure = nil
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true                              // a core from before API v1
        } catch {
            failure = "Can't load them: \(error.localizedDescription)"
        }
    }

    private func signOut(_ app: BoardV1.App) async {
        guard let api = model.api else { return }
        signingOut = app.id
        defer { signingOut = nil }
        do {
            try await BoardV1(api).signOut(app: app.id)
            apps.removeAll { $0.id == app.id }
            failure = nil
        } catch {
            failure = "\(app.name) wasn't signed out: \(error.localizedDescription)"
        }
    }
}

enum SignedInApps {
    /// This app first, then the rest by when they were last used, newest first.
    static func ordered(_ apps: [BoardV1.App]) -> [BoardV1.App] {
        apps.sorted {
            if $0.current != $1.current { return $0.current }
            return (BoardV1.seconds($0.lastUsedAt) ?? 0) > (BoardV1.seconds($1.lastUsedAt) ?? 0)
        }
    }

    /// A symbol for the app, from its name: a phone, a Mac, a terminal for the CLI (`pointman`, once `mb`).
    static func icon(_ name: String) -> String {
        let n = name.lowercased()
        if n.contains("ipad") { return "ipad" }
        if n.contains("iphone") || n.contains("phone") { return "iphone" }
        if n.contains("mac") || n.contains("laptop") { return "laptopcomputer" }
        if n.hasPrefix("pointman") || n.hasPrefix("mb") || n.contains("cli") || n.contains("terminal") { return "terminal" }
        return "app.badge"
    }

    /// "This app · used just now", "Last used 2 h ago", "Never used".
    static func detail(_ app: BoardV1.App) -> String {
        let used = BoardV1.seconds(app.lastUsedAt).map { "used \(Fmt.ago($0))" }
        if app.current { return ["This app", used].compactMap { $0 }.joined(separator: " · ") }
        return used.map { "Last \($0)" } ?? "Never used"
    }
}

/// One app; Sign Out asks first, from the row itself (a dialog hung on a List section never shows).
struct SignedInAppRow: View {
    let app: BoardV1.App
    var busy = false
    /// its stop on the Mac's page: ⌫ signs it out (asking first)
    var stop: String? = nil
    let signOut: () -> Void
    @State private var confirming = false

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: SignedInApps.icon(app.name)).foregroundStyle(.secondary).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(app.name)
                Text(SignedInApps.detail(app)).font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: Space.s)
            if busy {
                MarkLoader().controlSize(.small)
            } else if !app.current {
                Button("Sign Out", role: .destructive) { confirming = true }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Sign out \(app.name)")
                    .confirmationDialog("Sign out \(app.name)?", isPresented: $confirming, titleVisibility: .visible) {
                        Button("Sign Out", role: .destructive, action: signOut)
                    } message: {
                        Text("It stops working at once, and needs a new pairing link to connect again.")
                    }
            }
        }
        .settingStop(stop ?? "account.sign-in.\(app.id)", delete: app.current || busy ? nil : { confirming = true })
        .accessibilityElement(children: .contain)
    }
}
