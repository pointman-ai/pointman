import SwiftUI

// A machine's Claude accounts in the apps (MB-44; rota's summary, patchbay's shape in thread 2255
// [3477]): each account's 5-hour and 7-day windows as bars, with when each resets; which one new
// runs start on; Start runs here (`rota.swap {to}`), Swap now (`rota.swap`, the one with the most
// room) and Keep runs off it (`rota.hold {account, held}`). It's all data: what rota last sent (its
// `rota.accounts` event, in core's extensions list) or its own commands, run as jobs on that
// machine. An extension never ships app code. Shared with the Mac.

/// What rota says about a machine's accounts (`rota.status`, and every swap's and hold's answer).
struct RotaSummary: Decodable, Equatable {
    struct Window: Decodable, Equatable {
        /// how full, 0–100
        var used: Double?
        /// when it starts over (epoch seconds)
        var resets: Double?
    }

    struct Account: Decodable, Equatable, Identifiable {
        let label: String
        var ownLogin: Bool?
        /// the fuller window, 0–100; nil: not known yet
        var used: Double?
        var fiveHour: Window?
        var sevenDay: Window?
        var status: String?
        var needsAuth: Bool?
        var checkedAt: Double?
        /// rota's own words for it
        var line: String?
        /// runs are kept off it until it's put back
        var held: Bool?
        var id: String { label }

        enum CodingKeys: String, CodingKey {
            case label, used, status, line, held
            case ownLogin = "own_login", fiveHour = "five_hour", sevenDay = "seven_day", needsAuth = "needs_auth",
                 checkedAt = "checked_at"
        }
    }

    struct Move: Decodable, Equatable {
        var at: Double?
        var from: String?
        var to: String?
        var why: String?
    }

    /// the account new runs start on
    var current: String?
    /// a window this full (%) moves runs off it
    var threshold: Double?
    var accounts: [Account] = []
    var moves: [Move]?
    /// a swap's or a hold's own words
    var message: String?

    /// The one runs start on first, then by label.
    var ordered: [Account] {
        accounts.sorted { ($0.label == current ? 0 : 1, $0.label) < ($1.label == current ? 0 : 1, $1.label) }
    }

    /// The newest move, in words: "Moved to work at 14:02: default was at 92%".
    var lastMove: String? {
        guard let m = moves?.last, let to = m.to else { return nil }
        let when = m.at.map { " at " + Fmt.time(Date(timeIntervalSince1970: $0)) } ?? ""
        return "Moved to \(to)\(when)" + (m.why.map { ": \($0)" } ?? "")
    }
}

enum Rota {
    /// The summary rota last sent from a machine (its `rota.accounts` event, in core's extensions
    /// list since 75328ad): no job needed, as rota sends it after every run, swap and hold.
    static func lastSent(on machine: String, api: API, ws: String) async throws -> RotaSummary? {
        let rota = try await BoardV1(api).extensions(in: ws).first { $0.id == "rota" }
        for node in rota?.nodes ?? [] where node.machine == machine {
            if let sent = node.events?.additionalProperties["rota.accounts"],
               let summary = V1Models.decoded(sent, as: RotaSummary.self) { return summary }
        }
        return nil
    }

    /// rota's command on a machine, as a job; its answer once the node has run it (at most 30 s).
    static func run(_ kind: String, params: [String: JSONValue] = [:], on machine: String,
                    api: API, ws: String) async throws -> RotaSummary {
        let v1 = BoardV1(api)
        let job = try await v1.newJob(kind, params: params, machine: machine, in: ws)
        for _ in 0..<60 {
            let now = try await v1.job(job.id, in: ws)
            switch now.status {
            case "done":
                guard let result = now.result, let summary = V1Models.decoded(result, as: RotaSummary.self) else {
                    throw VaultWrite.Problem("\(machine) answered, but not with its accounts.")
                }
                return summary
            case "failed", "cancelled":
                throw VaultWrite.Problem(now.message ?? "\(machine) couldn't do that.")
            default:
                try await Task.sleep(for: .milliseconds(500))
            }
        }
        throw VaultWrite.Problem("\(machine) hasn't answered yet. Is its node running?")
    }

    /// How a window's bar is drawn: calm, nearly full (within 10 of the threshold), or full.
    static func tone(_ used: Double?, threshold: Double?) -> Color {
        guard let used else { return .secondary }
        let full = threshold ?? 90
        if used >= full { return Tone.needsYou }
        if used >= full - 10 { return Tone.warm }
        return Tone.working
    }

    /// "resets 14:30", or "resets Thu 09:00" on another day.
    static func resets(_ t: Double?) -> String? {
        guard let t else { return nil }
        let d = Date(timeIntervalSince1970: t)
        let when = Calendar.current.isDateInToday(d) ? Fmt.time(d)
            : d.formatted(.dateTime.weekday(.abbreviated)) + " " + Fmt.time(d)
        return "resets " + when
    }
}

private extension Optional {
    func asyncOr(_ make: () async throws -> Wrapped) async throws -> Wrapped {
        if let self { return self }
        return try await make()
    }
}

/// A machine's Claude accounts, under what it runs (MachinePartsList), while rota runs there.
struct RotaAccountsSection: View {
    @Environment(AppModel.self) private var model
    let machine: String
    @State private var summary: RotaSummary?
    @State private var problem: String?
    @State private var working: String?
    @State private var account: SecretDraft?

    var body: some View {
        Section {
            if let summary {
                ForEach(summary.ordered) { a in
                    RotaAccountRow(account: a, current: a.label == summary.current, threshold: summary.threshold,
                                   busy: working != nil, signIn: { signIn() },
                                   startHere: { Task { await act("rota.swap", ["to": .string(a.label)], "Moving runs to \(a.label)…") } },
                                   hold: { held in
                                       Task { await act("rota.hold", ["account": .string(a.label), "held": .bool(held)],
                                                        held ? "Keeping runs off \(a.label)…" : "Putting \(a.label) back…") }
                                   })
                }
                if summary.accounts.isEmpty {
                    Text("No accounts yet.").foregroundStyle(.secondary)
                }
            } else if problem == nil {
                HStack(spacing: Space.s) {
                    ProgressView().controlSize(.small)
                    Text("Asking \(machine)…").foregroundStyle(.secondary)
                }
            }
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou).font(.callout)
            }
        } header: {
            HStack {
                Text("Claude accounts")
                Spacer()
                if let working {
                    Text(working).font(.caption).textCase(nil).foregroundStyle(.secondary)
                } else if (summary?.accounts.count ?? 0) > 1 {
                    Button("Swap Now") { Task { await act("rota.swap", [:], "Moving runs to the one with most room…") } }
                        .font(.subheadline.weight(.semibold)).textCase(nil)
                        .hoverTarget()
                        .accessibilityHint("Moves new runs to the account with the most room")
                }
                if model.extensionForms.contains(where: { $0.ext == "rota" }) {
                    Button { signIn() } label: { Image(systemName: "plus") }
                        .textCase(nil)
                        .hoverTarget()
                        .accessibilityLabel("Add an account")
                }
            }
        } footer: {
            if let move = summary?.lastMove { Text(move) }
        }
        .task(id: machine) {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .sheet(item: $account) { d in SecretSheet(draft: d) }
    }

    private func signIn() {
        if let form = model.extensionForms.first(where: { $0.ext == "rota" && $0.machine == machine })
            ?? model.extensionForms.first(where: { $0.ext == "rota" }) {
            account = SecretDraft(form: form)
        }
    }

    /// What rota last sent, from core's list; asked of the machine only when there's none.
    private func load() async {
        guard working == nil, let (api, ws) = await session() else { return }
        do {
            let sent = try? await Rota.lastSent(on: machine, api: api, ws: ws)
            let got = try await sent.asyncOr { try await Rota.run("rota.status", on: self.machine, api: api, ws: ws) }
            if got != summary { summary = got }
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func act(_ kind: String, _ params: [String: JSONValue], _ words: String) async {
        guard let (api, ws) = await session() else { return }
        working = words
        defer { working = nil }
        do {
            let got = try await Rota.run(kind, params: params, on: machine, api: api, ws: ws)
            summary = got
            problem = nil
            if let message = got.message { model.notice = message.prefix(1).uppercased() + message.dropFirst() }
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func session() async -> (API, String)? {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return nil }
        return (api, ws)
    }
}

/// One account: its name, whether runs start on it, and its two windows as bars.
struct RotaAccountRow: View {
    let account: RotaSummary.Account
    let current: Bool
    let threshold: Double?
    var busy = false
    var signIn: () -> Void = {}
    var startHere: () -> Void = {}
    var hold: (Bool) -> Void = { _ in }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                Text(account.label).font(.body.weight(.semibold))
                if account.ownLogin == true {
                    Text("this machine's login").font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: Space.s)
                if current {
                    tag("Runs start here", Tone.working)
                } else if account.held == true {
                    tag("Held", .secondary)
                }
                if !busy { menu }
            }
            if account.needsAuth == true {
                HStack {
                    Text("Its token was refused: sign it in again").font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                    Button("Sign In", action: signIn).buttonStyle(.borderless).font(.caption.weight(.semibold))
                }
            }
            RotaWindowBar(title: "5 hours", window: account.fiveHour, threshold: threshold)
            RotaWindowBar(title: "7 days", window: account.sevenDay, threshold: threshold)
            if account.fiveHour == nil && account.sevenDay == nil && account.needsAuth != true {
                Text(account.line ?? "Not known yet: it shows after its next run.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("rota-account-\(account.label)")
    }

    private func tag(_ words: String, _ color: Color) -> some View {
        Text(words).font(.caption.weight(.semibold)).foregroundStyle(color)
            .padding(.horizontal, 8).padding(.vertical, 2)
            .background(color.opacity(Fill.chip), in: Capsule())
    }

    @ViewBuilder private var menu: some View {
        let canHold = account.ownLogin != true
        if !current || canHold {
            Menu {
                if !current, account.held != true, account.needsAuth != true {
                    Button("Start Runs Here", action: startHere)
                }
                if canHold {
                    if account.held == true {
                        Button("Put It Back in Turn") { hold(false) }
                    } else {
                        Button("Keep Runs Off It") { hold(true) }
                    }
                }
            } label: {
                Image(systemName: "ellipsis.circle").foregroundStyle(.secondary)
            }
            .menuStyle(.button).buttonStyle(.borderless).fixedSize()
            .accessibilityLabel("\(account.label)'s actions")
        }
    }
}

/// "5 hours ▮▮▮▯▯ 42% · resets 14:30": one window, calm, nearly full or full.
struct RotaWindowBar: View {
    let title: String
    let window: RotaSummary.Window?
    let threshold: Double?

    var body: some View {
        if let window {
            let used = min(max(window.used ?? 0, 0), 100)
            let tone = Rota.tone(window.used, threshold: threshold)
            HStack(spacing: Space.s) {
                Text(title).font(.caption).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(LookTrack())
                        Capsule().fill(tone).frame(width: max(geo.size.width * used / 100, used > 0 ? 4 : 0))
                    }
                }
                .frame(height: 6)
                Text("\(Int(used.rounded()))%").font(.caption.monospacedDigit().weight(.medium)).foregroundStyle(tone)
                    .frame(width: 38, alignment: .trailing)
                Text(Rota.resets(window.resets) ?? "").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    .frame(width: 124, alignment: .leading)       // a column, so every bar is as long
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(title): \(Int(used.rounded())) percent used" + (Rota.resets(window.resets).map { ", \($0)" } ?? ""))
        }
    }
}
