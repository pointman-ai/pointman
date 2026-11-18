import Foundation

// A machine's settings (MB-782): `Node.settings`, `settings_version` and `awake` as the apps hold them, and the write
// (`NodeService.UpdateNodeSettings`: PATCH …/node-settings/{machine}). Only the changed paths go, as a field mask
// (protobuf JSON's camelCase, comma-separated: `keepAwake.mode`), with the version that was read.

extension BoardV1 {
    /// A change of a machine's settings: the node's answer as written, or `.queued` when it's offline and the job waits.
    /// A file that changed since `version` is `AwakeWriteError.conflict` (core's 409), nothing written.
    func updateNodeSettings(machine: String, settings: KeepAwakeSettings, mask: [String], version: String?,
                            in ws: String) async throws -> AwakeWriteResult {
        let body = Components.Schemas.UpdateNodeSettingsRequest(
            machine: .init(machine), settings: .init(keepAwake: V1Models.keepAwake(settings)),
            updateMask: mask.map(Self.wireMask).joined(separator: ","), version: version)
        switch try await client.updateNodeSettings(path: .init(workspace_id: ws, machine_id: machine), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            let state = Self.word(got.job?.state, "STATE_")
            if let node = got.node.flatMap(Nodes.node), state == nil || state == "done" { return .written(node) }
            return .queued(job: got.job?.id)
        case .undocumented(let status, let payload):
            let failure = await Failure(status, payload)
            if status == 409 { throw AwakeWriteError.conflict }
            if status == 422 { throw Self.refusal(failure.message) }
            throw AwakeWriteError.failed(failure.message)
        }
    }

    /// Core's 422 on a settings change, by its words: the node's node.toml doesn't read ("node.toml doesn't read, so nothing
    /// was changed: {why}"), its node is too old (core's TOO_OLD), or any other failure as core said it.
    static func refusal(_ message: String) -> AwakeWriteError {
        if message.contains("too old") { return .tooOld }
        let unread = "node.toml doesn't read"
        if message.hasPrefix(unread) {
            let why = message.range(of: "nothing was changed: ").map { String(message[$0.upperBound...]) } ?? message
            return .unreadable(why)
        }
        return .failed(message)
    }

    /// `keep_awake.on_battery` as a field mask path in protobuf JSON: `keepAwake.onBattery`
    static func wireMask(_ path: String) -> String {
        path.split(separator: ".").map { part in
            let words = part.split(separator: "_")
            return words.first.map(String.init).map { $0 + words.dropFirst().map { $0.capitalized }.joined() } ?? String(part)
        }.joined(separator: ".")
    }
}

extension V1Models {
    private static let weekdays = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]

    /// A node's settings as the apps hold them
    static func nodeSettings(_ s: Components.Schemas.NodeSettings?) -> NodeSettingsValue? {
        guard let s else { return nil }
        return NodeSettingsValue(keepAwake: s.keepAwake.map(keepAwake))
    }

    static func keepAwake(_ k: Components.Schemas.KeepAwake) -> KeepAwakeSettings {
        KeepAwakeSettings(
            mode: BoardV1.word(k.mode, "MODE_").flatMap(AwakeMode.init(rawValue:)),
            linger: BoardV1.seconds(duration: k.linger),
            windows: (k.windows ?? []).map { w in
                AwakeWindow(days: w.days.compactMap { BoardV1.word($0, "WEEKDAY_").flatMap(weekdays.firstIndex(of:)).map { $0 + 1 } },
                            from: w.from ?? "", to: w.to ?? "")
            },
            onBattery: k.onBattery, stopBelowPercent: k.stopBelowPercent.map(Int.init), display: k.display,
            session: k.session.map { AwakeSession(awake: $0.awake ?? false, until: $0.until, by: $0.by?.name, why: $0.why) })
    }

    /// Settings as core takes them: only what's set (a mask names what to change)
    static func keepAwake(_ s: KeepAwakeSettings) -> Components.Schemas.KeepAwake {
        Components.Schemas.KeepAwake(
            display: s.display, linger: s.linger.map { BoardV1.duration(seconds: $0) },
            mode: s.mode.map { "MODE_" + $0.rawValue.uppercased() }, onBattery: s.onBattery,
            session: s.session.map { Components.Schemas.KeepAwakeSession(awake: $0.awake, until: $0.until, why: $0.why) },        // `by` is core's to record
            stopBelowPercent: s.stopBelowPercent.map(Int64.init),
            windows: s.windows.isEmpty ? nil : s.windows.map { w in
                Components.Schemas.KeepAwakeWindow(days: w.days.filter { (1...7).contains($0) }.map { "WEEKDAY_" + weekdays[$0 - 1].uppercased() },
                                                   from: w.from, to: w.to)
            })
    }

    static func awakeStatus(_ a: Components.Schemas.KeepAwakeStatus?) -> AwakeStatus? {
        guard let a else { return nil }
        return AwakeStatus(holding: a.holding ?? false, mode: BoardV1.word(a.mode, "MODE_").flatMap(AwakeMode.init(rawValue:)),
                           why: a.why ?? "", blocked: a.blocked, until: a.until, assertions: a.assertions ?? [], others: a.others ?? [],
                           hint: a.hint)
    }
}

extension BoardV1 {
    /// Where a queued settings change's job is: still out, done, refused as a conflict (the file changed on the machine),
    /// or failed in the job's own words. nil when core can't be read.
    func awakeJob(_ id: String, in ws: String) async -> AwakeJobState? {
        guard case .ok(let ok)? = try? await client.getJob(path: .init(workspace_id: ws, job_id: id)),
              let job = try? ok.body.json.job else { return nil }
        switch Self.word(job.state, "STATE_") ?? "" {
        case "done": return .done
        case "failed", "cancelled":
            // the node's own flag: the file was at another version, nothing was written
            if job.result?.nodeSettingsUpdate?.conflict == true { return .conflict }
            return .failed(job.message ?? "The change wasn't made.")
        default: return .running
        }
    }
}
