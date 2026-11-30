import SwiftUI

// Traces from core (MB-1007; docs/dev/traces.md): core's `traces` pane is the trace navigator's list (ListTraces) and its
// `trace` pane a channel's waterfall (GetTrace), drawn as the Trace extension's `live` and `trace` panes were, with no
// extension on any node. A layout's old Trace pane opens as one of these (PanelLayoutBridge). Live through the stream:
// PaneHub names the channels shown in `traces_held`, and a channel whose runs did more is read again, at most once a
// second. Shared with the Mac.

enum CoreTrace: Hashable {
    case list
    case channel(Int)

    /// `{"kind": "traces"}` or `{"kind": "trace", "channel": "ch_N"}`; nil for any other pane.
    init?(_ spec: PaneLayout.Spec?) {
        switch spec?.kind {
        case "traces": self = .list
        case "trace": guard let n = TraceNavigator.channel(spec?.raw["channel"]?.string) else { return nil }; self = .channel(n)
        default: return nil
        }
    }

    /// A Trace extension's pane as core's: `live` the list, `trace` a channel's waterfall.
    init?(extension raw: [String: JSONValue]) {
        guard raw["extension"]?.string == "trace" else { return nil }
        guard case .object(let t)? = raw["target"], raw["open"]?.string == "trace" else { self = .list; return }
        guard let n = t["channel"]?.int ?? TraceNavigator.channel(t["channel"]?.string) else { return nil }
        self = .channel(n)
    }

    var spec: PaneLayout.Spec {
        switch self {
        case .list: PaneLayout.Spec(["kind": .string("traces")])
        case .channel(let n): PaneLayout.Spec(["kind": .string("trace"), "channel": .string("ch_\(n)")])
        }
    }

    @MainActor func title(_ model: AppModel) -> String {
        switch self {
        case .list: "Traces"
        case .channel(let n): "Trace · " + (model.knownChannel(n)?.title ?? "Channel \(n)")
        }
    }

    @MainActor @ViewBuilder var view: some View {
        switch self {
        case .list: CoreTracesView()
        case .channel(let n): CoreTraceView(channel: n)
        }
    }

    /// GetTrace and ListTraces as the views ask them (renders and keys-smoke put their own)
    @MainActor static var getTrace: (AppModel?, Int, Bool) async throws -> PaneTrace? = { model, n, compact in
        try await model?.api?.trace(channel: n, compact: compact)
    }
    @MainActor static var listTraces: (AppModel?, String?, Int) async throws -> (list: PaneTraceSummaries, next: String?)? = { model, after, limit in
        try await model?.api?.traces(after: after, limit: limit)
    }

    /// Follows the stream for `channels` while the calling task runs: `read` once, then again when their runs did more,
    /// at most once every `gap`. With no stream, once.
    @MainActor static func follow(_ channels: () -> Set<String>, model: AppModel?, gap: Duration = .seconds(1),
                                  read: (Set<String>?) async -> Void) async {
        let hub = model?.paneHub
        var held: Set<String> = []
        defer { held.forEach { hub?.release(trace: $0) } }
        var heard: [String: Int]?
        while !Task.isCancelled {
            let now = hub?.traced ?? [:]
            if now != heard {
                await read(heard.map { was in Set(now.keys.filter { now[$0] != was[$0] }) })      // nil: all of it
                heard = now
                let want = channels()
                want.subtracting(held).forEach { hub?.hold(trace: $0) }
                held.subtracting(want).forEach { hub?.release(trace: $0) }
                held = want
            }
            guard hub != nil else { return }
            try? await Task.sleep(for: gap)
        }
    }
}

/// A channel's waterfall from core, live while it shows.
struct CoreTraceView: View {
    let channel: Int
    @Environment(AppModel.self) private var model: AppModel?
    @State private var trace: PaneTrace?
    @State private var problem: String?
    @State private var tries = 0

    var body: some View {
        Group {
            if let trace {
                PaneTraceView(id: "ch_\(channel)", trace: trace, fills: true, asks: false)
            } else if let problem {
                TraceProblem(title: "Couldn't read this trace", problem: problem) { self.problem = nil; tries += 1 }
            } else {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: [channel, tries]) {
            await CoreTrace.follow({ ["ch_\(channel)"] }, model: model) { _ in
                do {
                    trace = try await CoreTrace.getTrace(model, channel, false) ?? PaneTrace(title: "", state: .done, totals: .init(), spans: [])
                    problem = nil
                } catch {
                    if trace == nil, !(error is CancellationError) { problem = LoadFailure(error).message }
                }
            }
        }
    }
}

/// The trace navigator on core's list: running first, then the last 7 days, older pages as it's scrolled to its end. A
/// running row draws its agents' bars from its channel's compact trace.
struct CoreTracesView: View {
    @Environment(AppModel.self) private var model: AppModel?
    @State private var list: PaneTraceSummaries?
    @State private var next: String?
    @State private var pages = 1
    @State private var bars: [Int: PaneTrace] = [:]
    @State private var problem: String?
    @State private var tries = 0

    /// the running rows whose bars show
    private var running: [Int] { (list?.items ?? []).filter { $0.state == .live }.compactMap(\.channel).prefix(8).map { $0 } }

    var body: some View {
        Group {
            if let list {
                TraceNavigator(summaries: list, live: running.compactMap { n in bars[n].map { (id: "ch_\(n)", trace: $0) } }) { _ in
                    Task { await older() }
                }
            } else if let problem {
                TraceProblem(title: "Couldn't read traces", problem: problem) { self.problem = nil; tries += 1 }
            } else {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: tries) {
            await CoreTrace.follow({ Set(running.map { "ch_\($0)" }) }, model: model, gap: .seconds(2)) { changed in
                do {
                    guard let got = try await CoreTrace.listTraces(model, nil, pages * 200) else { return }
                    list = got.list
                    next = got.next
                    problem = nil
                } catch {
                    if list == nil, !(error is CancellationError) { problem = LoadFailure(error).message }      // a failed refresh keeps the list
                    return
                }
                for n in running where changed?.contains("ch_\(n)") ?? true || bars[n] == nil {
                    bars[n] = try? await CoreTrace.getTrace(model, n, true)
                }
            }
        }
    }

    private func older() async {
        guard let after = next, let got = try? await CoreTrace.listTraces(model, after, 200) else { return }
        list?.items += got.list.items
        list?.more = got.next != nil
        next = got.next
        pages += 1
    }
}

/// A read that failed with nothing to show: why, and Retry.
private struct TraceProblem: View {
    let title: String
    let problem: String
    let retry: () -> Void

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: "exclamationmark.triangle")
        } description: {
            Text(problem)
        } actions: {
            Button("Retry", action: retry).accessibilityIdentifier("trace-retry")
        }
    }
}
