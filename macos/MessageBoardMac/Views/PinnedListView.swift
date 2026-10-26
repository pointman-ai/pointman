import SwiftUI

// MARK: - pinned

/// Your pinned posts and side threads, newest first (MB-624; James, thread 649 [19387]: "a new Pinned panel"): the
/// panel the sidebar's Pinned opens, and pointman://pinned. A click (or Return) opens the post in its thread, or a side
/// pin's side thread beside it; right-click, ⌫ or ⇧P unpins it, with Undo for 5 s. J/K and ↑↓ move (keys.toml's
/// pinned.*).
struct PinnedListView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    /// set true to give it the keys (the focused panel's, as you move into it)
    var asked: Binding<Bool>? = nil
    @State private var selection: Int?
    @FocusState private var listFocused: Bool

    private var pins: [PostPin] { model.pins.list ?? [] }

    var body: some View {
        let pins = pins
        List(selection: $selection) {
            ForEach(pins) { pin in
                PinnedRow(pin: pin)
                    .themedRow(pin.id, selection: selection, click: { open(pin) })
                    .refTargets("\(pin.authorName)'s post", pin.refs, live: selection == pin.id)   // ⌥⌘L (MB-660)
                    .contextMenu {
                        Button(pin.side ? "Open Side Thread" : "Open Post") { open(pin) }
                        Divider()
                        Button("Unpin") { model.unpin(pin) }
                        Section { RefMenuItems(pin.refs) }      // what it names (MB-660)
                    }
                    .accessibilityIdentifier("pinned-\(pin.post)")
            }
        }
        .listStyle(.inset)
        .focused($listFocused)
        .environment(\.listHasKeys, listFocused)
        .windowTitle("Pinned", subtitle: pins.isEmpty ? "" : "\(pins.count) pinned")   // not from a panel among others
        // the selected one unpinned (its key, its menu, another device): the selection on to the next
        .onChange(of: pins.map(\.id)) { old, new in
            guard let id = selection, !new.contains(id), let i = old.firstIndex(of: id) else { return }
            selection = new.isEmpty ? nil : new[min(i, new.count - 1)]
        }
        .onKeyPress(phases: [.down, .repeat]) { press in
            let outcome = Keys.shared.pressed(in: "pinned")
            guard case .act(let id) = outcome else { return outcome == .hold ? .handled : .ignored }
            let picked = pins.first { $0.id == selection }
            switch id {
            case "pinned.next": move(.next)
            case "pinned.previous": move(.previous)
            case "pinned.first": move(.first)
            case "pinned.last": move(.last)
            case "pinned.open": if let picked { open(picked) } else { return .ignored }
            case "pinned.unpin":
                guard let picked else { return .ignored }
                if press.phase == .down { model.unpin(picked) }
            default: return .ignored
            }
            return .handled
        }
        .onChange(of: asked?.wrappedValue == true, initial: true) { _, now in
            guard now else { return }
            asked?.wrappedValue = false
            listFocused = true
            if selection == nil { selection = pins.first?.id }
        }
        .overlay { if pins.isEmpty { PinnedEmpty() } }
        .safeAreaInset(edge: .top, spacing: 0) {
            if model.pins.list != nil, let failure = model.pins.failure { StaleBanner(failure: failure) { await model.loadPins() } }
        }
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in Task { await model.loadPins() } }
        .onChange(of: model.gaps) { _, _ in Task { await model.loadPins() } }
        .task { await model.loadPins() }
    }

    /// The next pin down the list or up it, or an end.
    private func move(_ m: ListKeys.Move) {
        let ids = pins.map(\.id)
        if let i = m.index(from: ids.firstIndex { $0 == selection }, count: ids.count) { selection = ids[i] }
    }

    /// Its post where it is (a jump, PostJump), or for a side pin its thread at the root with the side thread beside it.
    private func open(_ pin: PostPin) {
        selection = pin.id
        Task {
            guard let jump = await model.pinPlace(pin) else { return }
            model.engagements.note(.thread(jump.thread), .link)
            nav.go(jump)
        }
    }
}
