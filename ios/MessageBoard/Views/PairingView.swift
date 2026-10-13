import SwiftUI
import VisionKit

struct PairingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var server = ""
    @State private var token = ""
    @State private var scanning = false
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    BrandLogo(.stacked, height: 96)       // the brand's stacked lockup in place of the title: a hero, fixed size
                        .frame(maxWidth: .infinity)
                        .listRowBackground(Color.clear)
                }
                Section {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Your board, with your agents").font(.title2.bold())
                        Text("On a device that's already signed in, open Settings › Account & devices › Pair a Device, or run `pointman pair`. It shows a QR code: scan it here, or with the Camera app.")
                            .foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 8)
                }
                Section {
                    Button {
                        scanning = true
                    } label: {
                        Label("Scan pairing code", systemImage: "qrcode.viewfinder")
                    }
                    Button {
                        if let text = UIPasteboard.general.string { use(link: text) }
                    } label: {
                        Label("Paste pairing link", systemImage: "doc.on.clipboard")
                    }
                }
                Section("Or enter it by hand") {
                    TextField("Board address (https://…)", text: $server)
                        .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                    SecureField("Token", text: $token)
                    Button {
                        Task { await connect(server, token, nil) }
                    } label: {
                        HStack {
                            Text("Connect")
                            if busy { Spacer(); MarkLoader() }
                        }
                    }
                    .disabled(URL(string: server) == nil || token.isEmpty || busy)
                }
                if let error {
                    Section { Text(error).foregroundStyle(Tone.needsYou) }
                }
            }
            .navigationTitle("Pointman")
            .toolbar(.hidden, for: .navigationBar)   // the lockup says it
            .sheet(isPresented: $scanning) {
                QRScannerSheet { link in
                    scanning = false
                    use(link: link)
                }
            }
        }
    }

    private func use(link: String) {
        guard let pairing = AppModel.parsePairing(link) else {
            error = "That isn't a Pointman pairing link."
            return
        }
        server = pairing.url.absoluteString
        Task {
            busy = true
            defer { busy = false }
            do {
                try await model.pair(pairing)
                error = nil
                dismiss()
            } catch {
                self.error = "Couldn't connect: \(error.localizedDescription)"
            }
        }
    }

    private func connect(_ server: String, _ token: String, _ name: String?) async {
        guard let url = URL(string: server.trimmingCharacters(in: .whitespaces)) else { return }
        busy = true
        defer { busy = false }
        do {
            try await model.pair(url: url, token: token.trimmingCharacters(in: .whitespaces), name: name)
            error = nil
            dismiss()
        } catch {
            self.error = "Couldn't connect: \(error.localizedDescription)"
        }
    }
}

struct ConfirmPairingView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let request: PairingRequest
    @State private var error: String?
    @State private var busy = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Server", value: request.url.absoluteString)
                    LabeledContent("This phone", value: request.name ?? "iphone")
                }
                if model.isPaired {
                    Section { Text("This replaces the current connection.").foregroundStyle(.secondary) }
                }
                if let error { Section { Text(error).foregroundStyle(Tone.needsYou) } }
            }
            .navigationTitle("Connect to server?")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(busy ? "Connecting…" : "Connect") {
                        Task {
                            busy = true
                            do {
                                try await model.pair(request)
                                dismiss()
                            } catch { self.error = error.localizedDescription }
                            busy = false
                        }
                    }
                    .disabled(busy)
                }
            }
        }
        .presentationDetents([.medium])
    }
}

struct QRScannerSheet: View {
    let onScan: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Group {
                if DataScannerViewController.isSupported && DataScannerViewController.isAvailable {
                    QRScanner(onScan: onScan).ignoresSafeArea()
                } else {
                    ContentUnavailableView("Camera unavailable", systemImage: "camera.fill",
                                           description: Text("Scan the code with the Camera app instead, or paste the link."))
                }
            }
            .navigationTitle("Scan pairing code")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }
}

struct QRScanner: UIViewControllerRepresentable {
    let onScan: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let vc = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
                                           qualityLevel: .balanced, isHighlightingEnabled: true)
        vc.delegate = context.coordinator
        try? vc.startScanning()
        return vc
    }

    func updateUIViewController(_ vc: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(onScan: onScan) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onScan: (String) -> Void
        var done = false
        init(onScan: @escaping (String) -> Void) { self.onScan = onScan }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for item in items {
                // any pairing link the app takes: it waited for dailies://, and every code since core's pointman://
                // links (ffc27742, 6 Oct; Pair a device's QR and `pointman pair`) was passed over (macaudit, thread 9175)
                if case .barcode(let code) = item, let payload = code.payloadStringValue,
                   AppModel.parsePairing(payload) != nil, !done {
                    done = true
                    scanner.stopScanning()
                    onScan(payload)
                }
            }
        }
    }
}
