import SwiftUI

/// A chart post opened in a window of its own.
struct ChartWindowRef: Codable, Hashable {
    let message: Int
    let channel: Int
}

/// The chart big, with every row of its data (up to 500). It follows the post, so a chart an
/// agent keeps updating (update_block) redraws here too.
struct ChartWindowView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let ref: ChartWindowRef
    @State private var message: Message?
    @State private var error: String?

    var body: some View {
        ScrollView {
            if let message, let spec = message.chart {
                VStack(alignment: .leading, spacing: 16) {
                    if let caption = message.chartCaption {
                        MessageText(text: caption, attachments: message.attachments, channel: message.channelId)
                    }
                    ChartCard(spec: spec, height: 440)
                    if spec.type != "table" {
                        ChartTable(spec: spec, limit: 500).textSelection(.enabled)
                    }
                }
                .padding(20)
            } else if let error {
                ContentUnavailableView("Can't load the chart", systemImage: "chart.xyaxis.line", description: Text(error))
            } else if message != nil {
                ContentUnavailableView("This post has no chart", systemImage: "chart.xyaxis.line")
            } else {
                MarkLoader().padding(.top, 120)
            }
        }
        .frame(minWidth: 560, minHeight: 420)
        .navigationTitle(message?.chart?.title ?? "Chart")
        .toolbar {
            ToolbarItem {
                Button { if let spec = message?.chart { Pasteboard.copy(spec.csv) } } label: {
                    Label("Copy Data as CSV", systemImage: "tablecells")
                }
                .help("Copy the chart's data as CSV")
                .disabled(message?.chart == nil)
            }
            ToolbarItem {                               // the post it's in, in the main window (MB-660)
                Button { open(Ref.post(ref.message, thread: message?.threadId ?? ref.message)) } label: {
                    Label("Open the Post", systemImage: "text.bubble")
                }
                .help("Open the chart's post in its thread")
            }
            ToolbarItem {
                Button { Pasteboard.copy(PostActions.thread(message?.threadId ?? ref.message)) } label: {
                    Label("Copy Link", systemImage: "link")
                }
                .help("Copy a link to the chart's thread")
            }
        }
        .task { await load() }
        .onChange(of: model.channelRevs[ref.channel]) { _, _ in Task { await load() } }
        // its caption's links open in the main window, as the file window's do
        .environment(\.openURL, OpenURLAction { url in open(url) ? .handled : .systemAction })
    }

    @discardableResult private func open(_ url: URL) -> Bool {
        let handled = nav.handle(url, links: (model.config ?? AppConfig()).linksOpen)
        if handled { NSApp.windows.first { $0.identifier?.rawValue.hasPrefix("main") == true }?.makeKeyAndOrderFront(nil) }
        return handled
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let m = try await api.message(ref.message)
            if m != message { message = m }
            error = nil
        } catch { self.error = LoadFailure(error).message }
    }
}

extension ChartSpec {
    /// The chart's data as CSV: its columns, then every row, values as the spec holds them.
    var csv: String {
        func cell(_ v: JSONValue) -> String {
            let s: String
            switch v {
            case .string(let t): s = t
            case .number(let n): s = n == n.rounded() && abs(n) < 1e15 ? String(Int(n)) : String(n)
            case .bool(let b): s = b ? "true" : "false"
            case .null: s = ""
            case .array, .object:
                s = (try? String(data: JSONEncoder().encode(v), encoding: .utf8)) ?? ""
            }
            return s.contains(where: { $0 == "," || $0 == "\"" || $0 == "\n" })
                ? "\"" + s.replacingOccurrences(of: "\"", with: "\"\"") + "\"" : s
        }
        let lines = [data.columns.map { cell(.string($0)) }] + data.rows.map { $0.map(cell) }
        return lines.map { $0.joined(separator: ",") }.joined(separator: "\n") + "\n"
    }
}
