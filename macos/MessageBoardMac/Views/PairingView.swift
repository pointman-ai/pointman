import AppKit
import SwiftUI

/// First run: Sign in with Pointman (where this build has an accounts client: Support/SignIn.swift), a pairing
/// link from another of your devices (Settings › Account & devices › Pair a Device copies one, `pointman pair`
/// prints one), or a self-hosted core by its URL and a token.
struct PairingView: View {
    @Environment(AppModel.self) private var model
    @State private var link = ""
    @State private var server = "https://james.pointman.network"
    @State private var token = ""
    @State private var busy = false
    @State private var error: String?
    @State private var byHand = false
    @State private var flow: SignInFlow?

    private let command = "pointman pair --url https://james.pointman.network --name mac"

    /// `preset`: a sign-in already under way, for renders; the app's own is made on appear
    init(preset: SignInFlow? = nil) { _flow = State(initialValue: preset) }

    var body: some View {
        VStack(spacing: 22) {
            VStack(spacing: 6) {
                BrandLogo(.stacked, height: 104)       // the brand's stacked lockup, its clear space in the file
                Text("Where you and your agents talk.").foregroundStyle(.secondary)
            }
            if let flow {
                SignInWithPointman(flow: flow)
                    .frame(width: 320)
                pasteLink(intro: "Signed in on another device? Settings › Account & devices › Pair a Device copies a link there. Paste it here:")
                    .frame(width: 520)
                DisclosureGroup("Use a self-hosted core", isExpanded: $byHand) {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("For a core you run yourself, not on pointman.ai. On it, run this and paste the link it prints above, or enter the core's address and a token:")
                            .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        commandBox
                        byHandForm
                    }
                    .padding(.top, 8)
                }
                .frame(width: 520)
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Text("In Terminal, run:").font(.callout.weight(.medium))
                    commandBox
                    pasteLink(intro: "then paste the link it prints (it starts with pointman://pair), or the one Settings › Account & devices › Pair a Device copies on your iPhone:")
                }
                .frame(width: 520)

                DisclosureGroup("Enter a server and token instead", isExpanded: $byHand) {
                    byHandForm.padding(.top, 8)
                }
                .frame(width: 520)
            }

            if busy { MarkLoader().controlSize(.small) }
            if let error { Text(error).foregroundStyle(Tone.needsYou).frame(width: 520) }
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .signsInFromLinks(flow)                           // pointman://workspace/<name>: the console's Open
        .onAppear {
            if flow == nil { flow = SignInFlow.make(model) }
            // a pairing link already on the clipboard: fill it in
            if let s = NSPasteboard.general.string(forType: .string), AppModel.parsePairing(s) != nil { link = s }
        }
        .sheet(isPresented: Binding(get: { flow?.picking ?? false }, set: { if !$0 { flow?.cancel() } })) {
            if let flow {
                NavigationStack {
                    WorkspacePicker(flow: flow)
                        .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { flow.cancel() }.disabled(flow.busy) } }
                }
                .frame(width: 460, height: 420)
            }
        }
    }

    private var commandBox: some View {
        HStack {
            Text(command).font(.callout.monospaced()).textSelection(.enabled).lineLimit(1)
            Spacer()
            Button { Pasteboard.copy(command) } label: { Image(systemName: "doc.on.doc") }
                .buttonStyle(.borderless).clickable().help("Copy")
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
    }

    private func pasteLink(intro: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(intro).font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
            HStack {
                TextField("pointman://pair?url=…&token=…", text: $link)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { Task { await useLink() } }
                Button("Connect") { Task { await useLink() } }
                    .keyboardShortcut(flow == nil ? .defaultAction : nil)
                    .disabled(AppModel.parsePairing(link) == nil || busy)
            }
        }
    }

    private var byHandForm: some View {
        Form {
            TextField("Server", text: $server)
            SecureField("Token", text: $token)
            Button("Connect") {
                Task { await connect(URL(string: server.trimmingCharacters(in: .whitespaces)), token, nil) }
            }
            .disabled(URL(string: server) == nil || token.isEmpty || busy)
        }
    }

    private func useLink() async {
        guard let pairing = AppModel.parsePairing(link) else {
            error = "That doesn't look like a pairing link."
            return
        }
        busy = true
        defer { busy = false }
        do {
            try await model.pair(pairing)
            error = nil
            await model.refreshBoard()
        } catch {
            self.error = "Couldn't connect: \(error.localizedDescription)"
        }
    }

    private func connect(_ url: URL?, _ token: String, _ name: String?) async {
        guard let url else { return }
        busy = true
        defer { busy = false }
        do {
            try await model.pair(url: url, token: token.trimmingCharacters(in: .whitespacesAndNewlines), name: name)
            error = nil
            await model.refreshBoard()
        } catch {
            self.error = "Couldn't connect: \(error.localizedDescription)"
        }
    }
}

/// A pairing link opened from elsewhere (clicked in a browser or Terminal): confirm before switching boards.
struct ConfirmPairingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let request: PairingRequest
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Connect to this board?").font(.title3.bold())
            Text(request.url.absoluteString).font(.callout.monospaced()).textSelection(.enabled)
            if model.isPaired {
                Text("This replaces the board you're connected to now.").foregroundStyle(.secondary)
            }
            if let error { Text(error).foregroundStyle(Tone.needsYou) }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Connect") {
                    Task {
                        busy = true
                        defer { busy = false }
                        do {
                            try await model.pair(request)
                            await model.refreshBoard()
                            dismiss()
                        } catch { self.error = error.localizedDescription }
                    }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(busy)
            }
        }
        .padding(20)
        .frame(width: 440)
    }
}
