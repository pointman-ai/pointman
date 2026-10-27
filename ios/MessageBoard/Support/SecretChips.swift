import CryptoKit
import SwiftUI

// Secrets in posts (James, thread 7431 [13773]): `pointman://secret/NAME` in a post's text points at a vault
// item, never its value. Agents use it with use_secret; the apps draw it as a chip, hidden, with light passing
// slowly along still dots. A tap (Return, or V on the Mac's selected post) asks core to reveal it: this device
// signs the ask with its key, a machine holding the item seals the value to a key made for this one reveal and
// kept only in memory, and the chip shows it with Copy for 30 s, or until you leave the thread. Shared with the Mac.

/// A secret's pointer in a post: what the reply box posts in its value's place, and what chips are drawn from.
enum SecretPointers {
    static let prefix = "pointman://secret/"

    static func link(_ name: String) -> String { prefix + name }

    /// What the reply box posts once a value is sealed: the only `/secrets add` core takes.
    static func command(_ name: String) -> String { "/secrets add \(name) \(link(name))" }

    /// What `/secrets share NAME` posts for one stored already (James, thread 649 [15747]): its chip again, to reveal
    /// and copy. It was `/secrets get` until the typed get took that name (TYPES-8, pm-cli 5918 [20050]).
    static func shared(_ name: String) -> String { "/secrets share \(name) \(link(name))" }

    /// A chip posted before the switch, as `/secrets get NAME pointman://secret/NAME`: still drawn as one.
    static func got(_ name: String) -> String { "/secrets get \(name) \(link(name))" }

    /// `/secrets share NAME`, as typed or as core posts it: posted, as /pin is, never run privately. (`/secrets get
    /// NAME` is the typed get now, run for you: the item and its log.)
    static func isShare(_ text: String) -> Bool {
        guard let m = text.trimmingCharacters(in: .whitespacesAndNewlines)
            .wholeMatch(of: /\/secrets\s+share\s+([A-Za-z_][A-Za-z0-9_.\-]*)(?:\s+(\S+))?/) else { return false }
        return m.2.map { String($0) == link(String(m.1)) } ?? true
    }

    private static let pointer = /pointman:\/\/secret\/([A-Za-z_][A-Za-z0-9_.\-]*)/

    enum Piece: Equatable {
        case text(String)
        case secret(String)
    }

    /// A post's text in blocks: lines with no pointer as they are, together, and each line with one in pieces.
    enum Block: Equatable {
        case text(String)
        case line([Piece])
    }

    static func has(_ text: String) -> Bool { text.contains(prefix) && text.contains(pointer) }

    /// The names a text points at, in order, each once.
    static func names(in text: String) -> [String] {
        var seen: [String] = []
        for case .secret(let name) in pieces(text) where !seen.contains(name) { seen.append(name) }
        return seen
    }

    /// A line as text and pointers. A sentence's full stop isn't the name's, and `code` or <angle brackets>
    /// around a pointer go with it.
    static func pieces(_ line: String) -> [Piece] {
        var out: [Piece] = []
        var from = line.startIndex
        for m in line.matches(of: pointer) where m.range.lowerBound >= from {
            var lo = m.range.lowerBound, hi = m.range.upperBound
            var name = String(m.1)
            while name.hasSuffix(".") {
                name.removeLast()
                hi = line.index(before: hi)
            }
            guard !name.isEmpty else { continue }
            if lo > line.startIndex, hi < line.endIndex {
                let pair = (line[line.index(before: lo)], line[hi])
                if pair == ("`", "`") || pair == ("<", ">") {
                    lo = line.index(before: lo)
                    hi = line.index(after: hi)
                }
            }
            if from < lo { out.append(.text(String(line[from..<lo]))) }
            out.append(.secret(name))
            from = hi
        }
        if from < line.endIndex { out.append(.text(String(line[from...]))) }
        return out
    }

    /// The reply box's own post (`/secrets add NAME pointman://secret/NAME`) reads "/secrets add" and the chip,
    /// the name once, as `/secrets share NAME pointman://secret/NAME` reads "/secrets share" and the chip (and one
    /// posted before the switch, `/secrets get NAME pointman://secret/NAME`, "/secrets get").
    static func blocks(_ text: String) -> [Block] {
        var out: [Block] = []
        var plain: [Substring] = []
        func flush() {
            if !plain.isEmpty { out.append(.text(plain.joined(separator: "\n"))) }
            plain = []
        }
        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let parts = pieces(String(line))
            guard parts.contains(where: { if case .secret = $0 { true } else { false } }) else {
                plain.append(line)
                continue
            }
            flush()
            let said = line.trimmingCharacters(in: .whitespaces)
            if parts.count == 2, case .secret(let name) = parts[1],
               let verb = [command(name): "add", shared(name): "share", got(name): "get"][said] {
                out.append(.line([.text("/secrets \(verb) "), .secret(name)]))
            } else {
                out.append(.line(parts))
            }
        }
        flush()
        return out
    }

    /// As plain text, for one-line previews (PostLinks): each pointer "🔒 NAME".
    static func shorten(_ text: String) -> String {
        guard has(text) else { return text }
        return blocks(text).map { block -> String in
            guard case .line(let pieces) = block else {
                if case .text(let t) = block { return t }
                return ""
            }
            return pieces.map { piece -> String in
                switch piece {
                case .text(let t): return t
                case .secret(let name): return "🔒 \(name)"
                }
            }.joined()
        }.joined(separator: "\n")
    }
}

/// Revealing a secret to the person who taps it (`POST …/secrets/{name}/reveal`). The ask is signed by this
/// device's key and names `to`, a public key made for this reveal; a machine holding the item seals the value
/// to it in the vault's v1 layout (its own HKDF info, and the name and the ask's nonce as associated data, so
/// the answer opens for this reveal only), and core passes it through. The private half never leaves memory.
enum SecretReveal {
    static let info = Data("pointman secret reveal v1".utf8)

    enum Failure: LocalizedError, Equatable {
        /// 409: no machine holding it is online
        case offline
        /// this device has no key to sign the ask with
        case cantSign(String)
        /// what came back can't be shown (not the vault's payload, or a file that isn't text)
        case unreadable(String)

        var errorDescription: String? {
            switch self {
            case .offline: return "No machine holding it is online."
            case .cantSign(let why): return why
            case .unreadable(let why): return why
            }
        }
    }

    struct Answer: Decodable {
        let sealed: String
        let machine: String?
    }

    /// What's signed: op, name and `to`, with the workspace, the time and a fresh nonce. No machine: core picks one
    /// that's online and holds it.
    static func payload(name: String, to: String, ws: String, now: Date = Date(),
                        nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: nil, ["op": "secret.reveal", "name": name, "to": to], now: now, nonce: nonce)
    }

    static func associated(name: String, nonce: String) -> Data { Data("\(name)\n\(nonce)".utf8) }

    /// The machine's answer, opened with this reveal's key: base64 of its ephemeral key ‖ nonce ‖ ciphertext ‖ tag.
    static func open(_ sealed: String, with key: Curve25519.KeyAgreement.PrivateKey, name: String, nonce: String) throws -> Data {
        guard let raw = Data(base64Encoded: sealed), raw.count >= 32 + 12 + 16 else {
            throw Failure.unreadable("The machine's answer wasn't sealed as the vault seals.")
        }
        let theirs = raw.prefix(32)
        let shared = try key.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: theirs))
        let opener = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: theirs + key.publicKey.rawRepresentation,
                                                    sharedInfo: info, outputByteCount: 32)
        return try ChaChaPoly.open(ChaChaPoly.SealedBox(combined: raw.dropFirst(32)), using: opener,
                                   authenticating: associated(name: name, nonce: nonce))
    }

    /// The value in the vault's payload: the variable named, or the only one, or each as NAME=value; a file's text.
    /// A value from a .env file loses the quotes it was written in there, as the vault's `environment()` takes them off.
    static func value(of payload: Data, name: String) throws -> String {
        guard let p = try? JSONSerialization.jsonObject(with: payload) as? [String: Any] else {
            throw Failure.unreadable("The machine's answer wasn't a value the vault keeps.")
        }
        switch p["kind"] as? String {
        case "env":
            let vars = (p["vars"] as? [String: String] ?? [:]).mapValues(unquoted)
            if let v = vars[name] { return v }
            if vars.count == 1, let v = vars.values.first { return v }
            return vars.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: "\n")
        case "file":
            guard let data = (p["data"] as? String).flatMap({ Data(base64Encoded: $0) }) else { break }
            guard let text = String(data: data, encoding: .utf8) else {
                throw Failure.unreadable("It's a file of \(Fmt.bytes(data.count)), not text: save_secret writes it to a file.")
            }
            return text
        default:
            break
        }
        throw Failure.unreadable("The machine's answer wasn't a value the vault keeps.")
    }

    /// `'…'` or `"…"` around a whole value, off.
    static func unquoted(_ v: String) -> String {
        guard v.count >= 2, let first = v.first, first == "'" || first == "\"", v.last == first else { return v }
        return String(v.dropFirst().dropLast())
    }

    /// Asks core for it, signed by this device (`sign`), and opens the answer. The key it's sealed to is made
    /// here and let go when this returns.
    static func reveal(_ name: String, api: API, ws: String,
                       sign: (String) throws -> SignedRequest = TerminalSigning.sign,
                       wire: Wire = .shared) async throws -> String {
        let key = Curve25519.KeyAgreement.PrivateKey()
        let nonce = SignedPayload.nonce()
        let asked = try payload(name: name, to: key.publicKey.rawRepresentation.base64EncodedString(), ws: ws, nonce: nonce)
        let signed: SignedRequest
        do { signed = try sign(asked) } catch { throw Failure.cantSign(LoadFailure(error).message) }
        let v1 = wire === Wire.shared ? BoardV1(api) : BoardV1(base: api.baseURL, token: api.token, transport: H3Transport(wire: wire))
        let body = Components.Schemas.RevealSecretRequest(secret: .init(name), signed: BoardV1.signed(signed))
        let sealed: String
        do {
            sealed = try await VaultWrite.said(missing: "This board can't reveal secrets yet.") {
                switch try await v1.client.revealSecret(path: .init(workspace_id: ws, secret_id: name), body: .json(body)) {
                case .ok(let ok): return try ok.body.json.sealed ?? ""
                case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
                }
            }
        } catch let p as VaultWrite.Problem where p.status == 409 {
            throw Failure.offline
        }
        return try value(of: try open(sealed, with: key, name: name, nonce: nonce), name: name)
    }
}

/// Copying a revealed value: on the phone, this device's clipboard only (not Handoff's); on the Mac, marked
/// concealed, so clipboard managers leave it out of their history.
enum SecretCopy {
    static func copy(_ value: String) {
        #if os(macOS)
        let board = NSPasteboard.general
        let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
        board.clearContents()
        board.declareTypes([.string, concealed], owner: nil)
        board.setString(value, forType: .string)
        board.setString("", forType: concealed)
        #else
        UIPasteboard.general.setItems([["public.utf8-plain-text": value]], options: [.localOnly: true])
        #endif
    }
}

extension EnvironmentValues {
    /// Renders: where each chip starts, by name (a thread's always start hidden).
    var secretPhases: [String: SecretChip.Phase] {
        get { self[SecretPhasesKey.self] }
        set { self[SecretPhasesKey.self] = newValue }
    }
}

private struct SecretPhasesKey: EnvironmentKey {
    static let defaultValue: [String: SecretChip.Phase] = [:]
}

extension Notification.Name {
    /// The Mac's selected post: V reveals (or hides) its secrets, C copies the one shown. `object` is a SecretKeyPress.
    static let secretKey = Notification.Name("secretKey")
}

/// V or C pressed on the Mac's selected post. Not `SecretKey`: that's IrohLib's, and an app type by that name
/// hides it from TerminalDirect.
struct SecretKeyPress {
    let message: Int
    let copy: Bool
}

/// A secret in a post: hidden at rest, revealed on a tap, its value with Copy, hidden again after 30 s.
struct SecretChip: View {
    enum Phase: Equatable {
        case hidden
        /// asked; progress shows once it's taken longer than `slow`
        case asking(Date)
        case shown(String, Date)
        /// refused (not on its list), can't be asked from here, or what came back can't be shown: no Retry
        case cantShow(String)
        case failed(String)
        /// this device is offline, or no machine holding it is
        case offline(String)

        var isHidden: Bool { self == .hidden }
    }

    /// shown, until this long after it was
    static let showFor: Duration = .seconds(30)
    /// the press shows at once; progress only after this
    static let slow: Duration = .milliseconds(400)

    /// What an error from a reveal means for the chip. Retry only where asking again can change the answer (offline,
    /// 409, a timeout, core failing); a refusal (403: not on its list) says core's words with no button (loupe, [14173]).
    static func phase(after error: Error) -> Phase {
        switch error as? SecretReveal.Failure {
        case .offline:
            return .offline("No machine holding it is online.")
        case .cantSign(let why), .unreadable(let why):
            return .cantShow(why)
        case nil:
            if let p = error as? VaultWrite.Problem, let status = p.status, (400..<500).contains(status), ![408, 429].contains(status) {
                return .cantShow(p.message)
            }
            let f = LoadFailure(error)
            return f.offline ? .offline(f.message) : .failed(f.message)
        }
    }

    @Environment(AppModel.self) private var model
    let name: String
    /// the post it's in, for the Mac's keys on a selected post
    var message: Int? = nil
    @State private var phase: Phase
    @State private var slow = false
    @State private var copied = false
    @ScaledMetric(relativeTo: .callout) private var dot: CGFloat = 5

    /// `phase`: where it starts (renders); a chip always starts hidden in a thread
    init(name: String, message: Int? = nil, phase: Phase = .hidden) {
        self.name = name
        self.message = message
        _phase = State(initialValue: phase)
        if case .asking = phase { _slow = State(initialValue: true) }
    }

    var body: some View {
        Group {
            switch phase {
            case .shown(let value, _): shown(value)
            default: closed
            }
        }
        .animation(.snappy(duration: 0.18), value: phase)
        // a tap reveals it; the secret itself, in the vault, from its menu (MB-660): its name only, never a value
        .contextMenu { RefMenuItems([RefTarget(name, Ref.secret(name), symbol: RefKind.secret.glyph)]) }
        .onDisappear { hide() }                                   // left the thread, or scrolled far away
        .task(id: phase) {
            switch phase {
            case .asking:
                try? await Task.sleep(for: Self.slow)
                if case .asking = phase, !Task.isCancelled { slow = true }
            case .shown:
                try? await Task.sleep(for: Self.showFor)
                if !Task.isCancelled { hide() }
            default:
                break
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .secretKey)) { note in
            guard let key = note.object as? SecretKeyPress, key.message == message else { return }
            if key.copy {
                if case .shown(let value, _) = phase { copy(value) }
            } else if case .shown = phase {
                hide()
            } else {
                reveal()
            }
        }
    }

    // MARK: hidden, asking, failed

    private var closed: some View {
        Button(action: reveal) {
            HStack(spacing: 6) {
                Image(systemName: icon).font(.caption.weight(.semibold)).foregroundStyle(tint)
                Text(name).font(.callout.monospaced().weight(.semibold)).lineLimit(1).fixedSize()   // the reason wraps, not the name
                trailing
            }
            .padding(.horizontal, 9).padding(.vertical, 4)
            #if os(iOS)
            .frame(minHeight: 32)
            #endif
            .contentShape(SecretChipStyle.shape)
        }
        .buttonStyle(SecretChipStyle(tint: tint, quiet: phase.isHidden))
        .disabled(!canAsk)
        .onKeyPress(.return) {                                     // focused (Tab, with keyboard navigation on)
            guard canAsk else { return .ignored }
            reveal()
            return .handled
        }
        .clickable()
        .help(help)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
        .accessibilityHint(canAsk ? (phase.isHidden ? "Reveals it" : "Tries again") : "")
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("secret-chip")
    }

    @ViewBuilder private var trailing: some View {
        switch phase {
        case .hidden:
            SecretDots(dot: dot, asking: false).accessibilityHidden(true)
        case .asking:
            SecretDots(dot: dot, asking: slow).accessibilityHidden(true)
        case .failed(let why), .offline(let why), .cantShow(let why):
            Text(why).font(.caption).foregroundStyle(.secondary)          // all of it: core's sentence says what to do
                .fixedSize(horizontal: false, vertical: true)
            if canAsk {
                Text("Retry").font(.caption.weight(.semibold)).foregroundStyle(Tone.new)
            }
        case .shown:
            EmptyView()
        }
    }

    private var icon: String {
        switch phase {
        case .failed: "exclamationmark.triangle.fill"
        case .offline: "bolt.horizontal.circle"
        case .cantShow: "lock.slash"
        default: "lock.fill"
        }
    }

    private var tint: Color {
        switch phase {
        case .failed: Tone.needsYou
        case .offline, .cantShow: .secondary
        default: Tone.warm
        }
    }

    private var canAsk: Bool {
        switch phase {
        case .hidden, .failed, .offline: true
        default: false
        }
    }

    private var spoken: String {
        switch phase {
        case .hidden: "secret \(name), hidden"
        case .asking: "secret \(name), revealing"
        case .failed(let why), .offline(let why), .cantShow(let why): "secret \(name), hidden. \(why)"
        case .shown: "secret \(name)"
        }
    }

    private var help: String {
        switch phase {
        case .hidden: "Reveal \(name) (Return; V on a selected post). Your device signs the ask; it's shown here for 30 seconds."
        case .asking: "Asking a machine that holds it…"
        case .failed(let why), .offline(let why), .cantShow(let why): why
        case .shown: ""
        }
    }

    // MARK: shown

    private func shown(_ value: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: "lock.open.fill").font(.caption.weight(.semibold)).foregroundStyle(Tone.warm)
                RefLink(Ref.secret(name)) {                      // the vault, at it (MB-660)
                    Text(name).font(.callout.monospaced().weight(.semibold)).lineLimit(1).truncationMode(.middle)
                }
                .help("Open \(name) in the vault")
                Spacer(minLength: 8)
                Button { copy(value) } label: {
                    Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(copied ? Tone.done : Tone.new)
                }
                .buttonStyle(.plain).clickable()
                .help("Copy the value (C on a selected post)")
                .accessibilityIdentifier("secret-copy")
                Button(action: hide) {
                    Image(systemName: "eye.slash").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                }
                .buttonStyle(.plain).clickable()
                .help("Hide it")
                .accessibilityLabel("Hide \(name)")
                .accessibilityIdentifier("secret-hide")
            }
            Text(Self.breakable(value))                           // copied with Copy, as it is
                .font(.callout.monospaced())
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityLabel("secret \(name)")
                .accessibilityValue(value)
                .accessibilityIdentifier("secret-value")
            TimelineView(.periodic(from: .now, by: 1)) { ctx in
                Text("Hides in \(left(at: ctx.date)) s").font(.caption2).foregroundStyle(.tertiary).monospacedDigit()
            }
            .accessibilityHidden(true)
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .frame(maxWidth: 520, alignment: .leading)
        .background(Tone.warm.opacity(0.08), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.control, style: .continuous).stroke(Tone.warm.opacity(0.45)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("secret-shown")
    }

    /// A value as it's shown: a line may break after any character, never with a hyphen the value doesn't have
    /// (a long key wrapped as "…LZ0a‐" over "Wn9R…"). The zero-width spaces are only drawn: Copy takes the value.
    static func breakable(_ value: String) -> String { value.map(String.init).joined(separator: "\u{200B}") }

    private func left(at now: Date) -> Int {
        guard case .shown(_, let at) = phase else { return 0 }
        return max(0, 30 - Int(now.timeIntervalSince(at)))
    }

    // MARK: acting

    private func reveal() {
        guard canAsk else { return }
        guard DeviceKey.available else {
            phase = .cantShow("This device has no key to sign the ask with: reveal it from your iPhone, iPad or Mac.")
            return
        }
        let began = Date()
        phase = .asking(began)
        slow = false
        Task {
            let next: Phase
            do {
                guard let api = model.api, let ws = try await model.workspaceID(BoardV1(api)) else {
                    phase = .failed("Not signed in to a board.")
                    return
                }
                next = .shown(try await SecretReveal.reveal(name, api: api, ws: ws), Date())
            } catch {
                next = Self.phase(after: error)
            }
            if phase == .asking(began) { phase = next }           // hidden or left meanwhile: dropped
        }
    }

    private func hide() {
        phase = .hidden
        copied = false
        slow = false
    }

    private func copy(_ value: String) {
        SecretCopy.copy(value)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.5))
            copied = false
        }
    }
}

/// The chip's press: darker and a touch smaller at once, before anything comes back.
private struct SecretChipStyle: ButtonStyle {
    let tint: Color
    let quiet: Bool

    /// a pill on one line; a reason that wraps keeps the corners, not a stretched capsule
    static let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(tint.opacity(configuration.isPressed ? 0.22 : quiet ? 0.08 : 0.12), in: Self.shape)
            .overlay(Self.shape.stroke(tint.opacity(configuration.isPressed ? 0.6 : 0.3)))
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.08), value: configuration.isPressed)
    }
}

/// Still dots for a hidden value (brand v1: the dots never move, only light does). At rest a soft light drifts
/// along them in the follower's colour; while asking, the loader's light passes along them in the lead's. With
/// Reduce Motion they stay still.
struct SecretDots: View {
    var dot: CGFloat = 5
    var asking = false
    /// a moment to hold, in seconds (renders)
    var moment: Double? = nil
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let count = 8

    var body: some View {
        Group {
            if let moment {
                canvas(at: moment)
            } else if reduceMotion {
                canvas(at: nil)
            } else {
                TimelineView(.animation(minimumInterval: 1 / 30)) { canvas(at: $0.date.timeIntervalSinceReferenceDate) }
            }
        }
        .frame(width: CGFloat(Self.count - 1) * dot * 5 / 3 + dot, height: dot)
    }

    /// How lit dot `i` is at `time`: a soft hump of light every `loop` seconds, `step` behind the dot before it.
    static func light(_ i: Int, at time: Double, loop: Double, step: Double, width: Double) -> Double {
        let raw = (time - Double(i) * step).truncatingRemainder(dividingBy: loop) / loop
        let phase = raw < 0 ? raw + 1 : raw
        guard phase < width else { return 0 }
        return 0.5 - 0.5 * cos(2 * .pi * phase / width)
    }

    private func canvas(at time: Double?) -> some View {
        let follower = Brand.follower(scheme), lead = Brand.lead(scheme)
        return Canvas { context, size in
            let r = dot / 2, step = dot * 5 / 3
            for i in 0..<Self.count {
                let at = CGRect(x: CGFloat(i) * step, y: size.height / 2 - r, width: dot, height: dot)
                context.fill(Path(ellipseIn: at), with: .color(follower.opacity(0.28)))
                guard let time else { continue }
                if asking {
                    let lit = Self.light(i, at: time, loop: Light.passing, step: Light.passStep, width: 0.4)
                    if lit > 0.01 { context.fill(Path(ellipseIn: at), with: .color(lead.opacity(lit))) }
                } else {
                    let lit = Self.light(i, at: time, loop: 2.8, step: 0.14, width: 0.6)
                    if lit > 0.01 { context.fill(Path(ellipseIn: at), with: .color(follower.opacity(0.42 * lit))) }
                }
            }
        }
    }
}

/// A post's text with its secrets as chips: lines with no pointer as the post's text, and each line with one
/// flowing its words and chips together.
struct SecretText: View {
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.secretPhases) private var phases
    let text: String
    var message: Message? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(SecretPointers.blocks(text).enumerated()), id: \.offset) { _, block in
                switch block {
                case .text(let t):
                    MessageText(text: t, attachments: message?.attachments ?? [], channel: message?.channelId)
                case .line(let pieces):
                    FlowLine {
                        ForEach(Array(pieces.enumerated()), id: \.offset) { _, piece in
                            switch piece {
                            case .text(let t):
                                ForEach(Array(Self.words(attributed(t)).enumerated()), id: \.offset) { _, w in
                                    if let w { Text(w).fixedSize() } else { FlowLine.Gap() }
                                }
                            case .secret(let name):
                                SecretChip(name: name, message: message?.id, phase: phases[name] ?? .hidden)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    /// A piece as the post's text draws it: links, mentions, `code`.
    private func attributed(_ t: String) -> AttributedString {
        MessageText.attributed(t, me: model?.me?.handle, thread: { model?.knownThread($0) }, here: message?.channelId)
    }

    /// Its words, with a gap (nil) where there was space, so a line wraps by words.
    static func words(_ attributed: AttributedString) -> [AttributedString?] {
        var out: [AttributedString?] = []
        let chars = attributed.characters
        var i = chars.startIndex
        while i < chars.endIndex {
            var j = i
            let space = chars[i].isWhitespace
            while j < chars.endIndex, chars[j].isWhitespace == space { j = chars.index(after: j) }
            out.append(space ? nil : AttributedString(attributed[i..<j]))
            i = j
        }
        return out
    }
}

/// Views in a row, on to the next line when the row is full, on their line's first text baseline (a chip's name
/// sits on the words' line, and a shown value's card hangs from it). A Gap is a word's space: none at the start or
/// end of a line.
struct FlowLine: Layout {
    var lineSpacing: CGFloat = 4

    struct Gap: View {
        @ScaledMetric(relativeTo: .body) private var width: CGFloat = 4.5
        var body: some View { Color.clear.frame(width: width, height: 1).layoutValue(key: IsGap.self, value: true) }
    }

    private struct IsGap: LayoutValueKey { static let defaultValue = false }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = self.rows(width: proposal.width ?? .infinity, subviews)
        let width = rows.map(\.width).max() ?? 0
        let height = rows.map(\.height).reduce(0, +) + lineSpacing * CGFloat(max(rows.count - 1, 0))
        return CGSize(width: proposal.width.map { min($0, width) } ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        var placed = Set<Int>()
        for row in rows(width: bounds.width, subviews) {
            var x = bounds.minX
            for (i, size, ascent) in row.items {
                subviews[i].place(at: CGPoint(x: x, y: y + row.baseline - ascent),
                                  proposal: ProposedViewSize(width: size.width, height: size.height))
                placed.insert(i)
                x += size.width
            }
            y += row.height + lineSpacing
        }
        for i in subviews.indices where !placed.contains(i) {       // gaps at a line's ends: out of sight
            subviews[i].place(at: CGPoint(x: bounds.minX, y: bounds.minY), proposal: .zero)
        }
    }

    private struct Row {
        /// each view, its size, and how far down its first text baseline is
        var items: [(Int, CGSize, CGFloat)] = []
        var width: CGFloat = 0
        var baseline: CGFloat = 0
        var descent: CGFloat = 0
        var height: CGFloat { baseline + descent }
    }

    private func rows(width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows: [Row] = [Row()]
        for (i, view) in subviews.enumerated() {
            let gap = view[IsGap.self]
            var size = view.sizeThatFits(.unspecified)
            if size.width > width { size = view.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if rows[rows.count - 1].width + size.width > width, !rows[rows.count - 1].items.isEmpty {
                if gap { continue }                                  // the space where the line breaks
                rows.append(Row())
            }
            if gap && rows[rows.count - 1].items.isEmpty { continue }
            let ascent = gap ? 0 : view.dimensions(in: ProposedViewSize(size))[VerticalAlignment.firstTextBaseline]
            rows[rows.count - 1].items.append((i, size, ascent))
            rows[rows.count - 1].width += size.width
            if !gap {
                rows[rows.count - 1].baseline = max(rows[rows.count - 1].baseline, ascent)
                rows[rows.count - 1].descent = max(rows[rows.count - 1].descent, size.height - ascent)
            }
        }
        for r in rows.indices {                                      // nor a space ending one
            while let last = rows[r].items.last, subviews[last.0][IsGap.self] {
                rows[r].items.removeLast()
                rows[r].width -= last.1.width
            }
        }
        return rows.filter { !$0.items.isEmpty }
    }
}
