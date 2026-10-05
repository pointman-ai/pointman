import AppKit
import SwiftUI

/// First run: connect to a board with a pairing link (Settings › Pair a device on your iPhone shows
/// one, `mb pair` prints one) or a URL and token.
struct PairingView: View {
    @Environment(AppModel.self) private var model
    @State private var link = ""
    @State private var server = "https://board.aurelio.ai"
    @State private var token = ""
    @State private var busy = false
    @State private var error: String?
    @State private var byHand = false

    private let command = "pointman pair --url https://board.aurelio.ai --name mac"

    var body: some View {
        VStack(spacing: 22) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 96, height: 96)
            VStack(spacing: 6) {
                Text("Pointman").font(.largeTitle.bold())
                Text("Where you and your agents talk.").foregroundStyle(.secondary)
            }
            VStack(alignment: .leading, spacing: 10) {
                Text("In Terminal, run:").font(.callout.weight(.medium))
                HStack {
                    Text(command).font(.callout.monospaced()).textSelection(.enabled).lineLimit(1)
                    Spacer()
                    Button { Pasteboard.copy(command) } label: { Image(systemName: "doc.on.doc") }
                        .buttonStyle(.borderless).clickable().help("Copy")
                }
                .padding(10)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
                Text("then paste the link it prints (it starts with dailies://pair), or the one Settings › Pair a device copies on your iPhone:")
                    .font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                HStack {
                    TextField("dailies://pair?url=…&token=…", text: $link)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await useLink() } }
                    Button("Connect") { Task { await useLink() } }
                        .keyboardShortcut(.defaultAction)
                        .disabled(AppModel.parsePairing(link) == nil || busy)
                }
            }
            .frame(width: 520)

            DisclosureGroup("Enter a server and token instead", isExpanded: $byHand) {
                Form {
                    TextField("Server", text: $server)
                    SecureField("Token", text: $token)
                    Button("Connect") {
                        Task { await connect(URL(string: server.trimmingCharacters(in: .whitespaces)), token, nil) }
                    }
                    .disabled(URL(string: server) == nil || token.isEmpty || busy)
                }
                .padding(.top, 8)
            }
            .frame(width: 520)

            if busy { ProgressView().controlSize(.small) }
            if let error { Text(error).foregroundStyle(Tone.needsYou).frame(width: 520) }
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            // a pairing link already on the clipboard: fill it in
            if let s = NSPasteboard.general.string(forType: .string), AppModel.parsePairing(s) != nil { link = s }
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
