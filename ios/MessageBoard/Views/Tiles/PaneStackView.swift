import SwiftUI

// The iPhone's panes (MB-342; docs/dev/panes.md, "Layouts"): the front tab's panes as a stack, one at a
// time in reading order, the rest a swipe away, with a strip on top saying which one you're on. It comes
// up over the tabs from the Panes button. A pane an agent opens waits behind a badge (on the button and
// its place in the strip) unless you're in that agent's thread, where it comes up at once.

struct PaneStackView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            PaneStrip()
            TabView(selection: Binding(get: { tiles.focused }, set: { id in tiles.focus(id) })) {
                ForEach(tiles.order) { p in
                    NavigationStack(path: path(p.id)) {
                        TileContent(panel: p)
                            .navigationDestination(for: Route.self) { RouteView(route: $0) }
                    }
                    .tag(p.id)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .animation(TilesView.spring, value: tiles.order.map(\.id))
        }
        .background { SkyBackground().ignoresSafeArea() }
        .overlay(alignment: .bottom) { ArrangedToast(sync: tiles.sync(model)) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pane-stack")
    }

    private func path(_ id: UUID) -> Binding<[Route]> {
        Binding(get: { tiles.paths[id] ?? [] }, set: { tiles.paths[id] = $0 })
    }
}

/// Which pane you're on: a chip per pane in reading order, the one in front lit (it slides between them
/// on a spring), a dot on those an agent opened that you haven't seen. Tap one to go to it.
private struct PaneStrip: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(\.dismiss) private var dismiss
    @Namespace private var lit

    var body: some View {
        HStack(spacing: Space.s) {
            Button { dismiss() } label: {
                Image(systemName: "chevron.down").font(.body.weight(.semibold)).frame(width: 44, height: 44)
            }
            .accessibilityLabel("Close panes")
            .accessibilityIdentifier("pane-stack-close")
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: Space.xs) {
                        ForEach(Array(tiles.order.enumerated()), id: \.element.id) { i, p in
                            chip(p, number: i + 1).id(p.id)
                        }
                    }
                    .padding(.vertical, Space.xs)
                }
                .onChange(of: tiles.focused, initial: true) { _, id in
                    withAnimation(TilesView.spring) { reader.scrollTo(id, anchor: .center) }
                }
            }
            Menu {
                if let p = tiles.focusedPanel {
                    Button(role: .destructive) { withAnimation(TilesView.spring) { tiles.close(p.id) } } label: {
                        Label("Close This Pane", systemImage: "xmark")
                    }
                    .disabled(tiles.isSingle)
                }
                if tiles.canReopen {
                    Button { withAnimation(TilesView.spring) { tiles.reopen() } } label: { Label("Reopen Closed Pane", systemImage: "arrow.uturn.backward") }
                }
            } label: {
                Image(systemName: "ellipsis.circle").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Pane actions")
        }
        .padding(.horizontal, Space.s)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
    }

    private func chip(_ p: Panel, number: Int) -> some View {
        let on = p.id == tiles.focused
        return Button {
            withAnimation(TilesView.spring) { tiles.focus(p.id) }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: p.content?.kind.symbol ?? "plus.square.dashed")
                if on { Text(TileTitles.title(p.content, model: model)).lineLimit(1).frame(maxWidth: 160) }
            }
            .font(.footnote.weight(on ? .semibold : .regular))
            .foregroundStyle(on ? Tone.ink : .secondary)
            .padding(.horizontal, Space.s).frame(minWidth: 36, minHeight: 32)
            .background {
                if on {
                    Capsule().fill(Tone.working).matchedGeometryEffect(id: "lit", in: lit)
                } else {
                    Capsule().fill(Color.primary.opacity(0.06))
                }
            }
            .overlay(alignment: .topTrailing) {
                if tiles.waiting[p.id] != nil {
                    Circle().fill(Tone.new).frame(width: 9, height: 9).offset(x: 2, y: -2)
                        .transition(.scale.combined(with: .opacity))
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Pane \(number): \(TileTitles.title(p.content, model: model))"
                            + (tiles.waiting[p.id].map { ", opened by @\($0)" } ?? ""))
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("pane-chip-\(number)")
    }
}

/// The way to the stack on the iPhone: how many panes there are, and a badge for those an agent opened
/// that you haven't seen.
struct PanesButton: View {
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        Button { tiles.stackShown = true } label: {
            Image(systemName: "square.on.square")
                .overlay(alignment: .topTrailing) {
                    if !tiles.waiting.isEmpty {
                        Text("\(tiles.waiting.count)")
                            .font(.caption2.weight(.bold)).monospacedDigit()
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4).frame(minWidth: 16, minHeight: 16)
                            .background(Capsule().fill(Tone.new))
                            .offset(x: 9, y: -8)
                            .transition(.scale.combined(with: .opacity))
                    }
                }
                .animation(.spring(duration: 0.3, bounce: 0.4), value: tiles.waiting.count)
        }
        .accessibilityLabel(tiles.waiting.isEmpty ? "Panes" : "Panes, \(tiles.waiting.count) new")
        .accessibilityIdentifier("panes-button")
    }
}
