import SwiftUI

// Settings' keys on the Mac (James, 5179 [5994]: never the mouse; thread 649 [9176]: the keyboard map in the
// proposal). Every row of a page is a stop: ↑ and ↓ move between a page's stops in the order they're drawn,
// Return or Space does the row's action, ← and → change its value (← with nothing to change goes back to the
// sidebar), ⌫ does its remove. The row you're on is drawn in the keys' highlight, as Settings › Keys draws
// its rows. A page gives its stops the focus and their order (SettingStops); outside a page, and on iOS, a
// stop is just the row. Its id is also what Settings' search lands on.

/// A page's stops: which one has the focus, where each is, and the way back to the sidebar.
struct SettingStops {
    let focus: FocusState<String?>.Binding
    let order: SettingStopOrder
    /// ← on a row with nothing to change: back to the sidebar
    let back: () -> Void
}

/// Where each stop of a page is drawn, so ↑ and ↓ go in reading order. Frames are the window's: a form's rows
/// may be hosted apart, which a named space doesn't cross.
@MainActor @Observable
final class SettingStopOrder {
    private(set) var places: [String: CGPoint] = [:]

    /// The stops top to bottom, then left to right.
    var ids: [String] {
        places.sorted { a, b in
            abs(a.value.y - b.value.y) > 2 ? a.value.y < b.value.y : a.value.x < b.value.x
        }.map(\.key)
    }

    func set(_ id: String, _ place: CGPoint?) {
        if places[id] != place { places[id] = place }
    }

    /// The stop `by` on from `id` (the first, from none), or nil past either end.
    func next(after id: String?, by: Int) -> String? {
        let all = ids
        guard let id, let i = all.firstIndex(of: id) else { return by >= 0 ? all.first : all.last }
        return all.indices.contains(i + by) ? all[i + by] : nil
    }
}

extension EnvironmentValues {
    @Entry var settingStops: SettingStops? = nil
}

extension View {
    /// The row as a stop of its Settings page (on the Mac), `id` naming it for the keys and for search.
    /// `activate`: Return and Space (a switch flips, a button acts, a row opens). `change`: ← and →, by -1 or 1
    /// (a picker's next, a slider's step). `delete`: ⌫ (a remove that asks first).
    func settingStop(_ id: String, activate: (() -> Void)? = nil, change: ((Int) -> Void)? = nil,
                     delete: (() -> Void)? = nil) -> some View {
        modifier(SettingStopKeys(id: id, activate: activate, change: change, delete: delete))
    }
}

struct SettingStopKeys: ViewModifier {
    let id: String
    let activate: (() -> Void)?
    let change: ((Int) -> Void)?
    let delete: (() -> Void)?
    @Environment(\.settingStops) private var stops

    func body(content: Content) -> some View {
        #if os(macOS)
        if let stops {
            let on = stops.focus.wrappedValue == id
            content
                .background {
                    RoundedRectangle(cornerRadius: Radius.control)
                        .fill(on ? Tone.working.opacity(Fill.chip) : .clear)
                        .padding(.horizontal, -Space.s).padding(.vertical, -Space.xs)
                }
                .contentShape(Rectangle())
                .id(id)
                .focusable()
                .focused(stops.focus, equals: id)
                .focusEffectDisabled()
                .onGeometryChange(for: CGPoint.self) { $0.frame(in: .global).origin } action: { stops.order.set(id, $0) }
                .onDisappear { stops.order.set(id, nil) }
                .onKeyPress(.downArrow) { move(stops, 1) }
                .onKeyPress(.upArrow) { move(stops, -1) }
                .onKeyPress(.leftArrow) {
                    if let change { change(-1) } else { stops.back() }
                    return .handled
                }
                .onKeyPress(.rightArrow) {
                    guard let change else { return .ignored }
                    change(1)
                    return .handled
                }
                .onKeyPress(keys: [.return, .space]) { _ in
                    guard let activate else { return .ignored }
                    activate()
                    return .handled
                }
                .onKeyPress(keys: [.delete, .deleteForward]) { _ in
                    guard let delete else { return .ignored }
                    delete()
                    return .handled
                }
                .accessibilityIdentifier("stop-\(id)")
        } else {
            content.id(id)
        }
        #else
        content.id(id)
        #endif
    }

    private func move(_ stops: SettingStops, _ by: Int) -> KeyPress.Result {
        guard let next = stops.order.next(after: id, by: by) else { return .handled }   // the page's end: stay
        stops.focus.wrappedValue = next
        return .handled
    }
}
