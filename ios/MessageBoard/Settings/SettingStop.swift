import SwiftUI

// Settings' keys on the Mac (James, 5179 [5994]: never the mouse; thread 649 [9176]: the keyboard map in the
// proposal). Every row of a page is a stop: ↑ and ↓ move between a page's stops in the order they're drawn,
// Return or Space does the row's action, ← and → change its value (← with nothing to change goes back to the
// sidebar), ⌫ does its remove. The row the keys are on is drawn in the keys' highlight, as Settings › Keys draws
// its rows. The page takes the focus as one (SwiftUI's focus doesn't land on a row inside the Mac's grouped
// form, which is a list), and its rows only say where they are and what they do (SettingStops); outside a page,
// and on iOS, a stop is just the row. Its id is also what Settings' search lands on.

/// What a row does by keys. `key` is asked first, for every press: a row with keys of its own (a grid's tiles,
/// an action recording its keys) takes what it wants and leaves the rest (.ignored) to the page.
struct SettingStopActions {
    var activate: (() -> Void)?
    var change: ((Int) -> Void)?
    var delete: (() -> Void)?
    var key: ((KeyPress) -> KeyPress.Result)?
    /// a text field's row being typed in: what `key` leaves goes to the text (←→, Space, ⌫), not the page. The page
    /// is asked before the field (a form's rows are hosted apart), so a field's own onKeyPress never sees a key.
    var typing: (() -> Bool)?
}

/// A page's stops: the row the keys are on, where each is, and the way back to the sidebar.
struct SettingStops {
    /// the row the keys are on (nil: none, the keys are in the sidebar)
    let current: Binding<String?>
    let order: SettingStopOrder
    /// ← on a row with nothing to change: back to the sidebar
    let back: () -> Void
    /// the keys back on the page's rows, from a field on it being typed in (Return, ↑↓ or Esc in the field)
    var focusPage: () -> Void = {}
}

/// Where each stop of a page is drawn, so ↑ and ↓ go in reading order, and what each does. Frames are the
/// window's: a form's rows may be hosted apart, which a named space doesn't cross.
@MainActor @Observable
final class SettingStopOrder {
    private(set) var places: [String: CGPoint] = [:]
    /// set as each row draws, so they act on what it shows now; never observed
    @ObservationIgnored private var actions: [String: SettingStopActions] = [:]

    /// The stops top to bottom, then left to right.
    var ids: [String] {
        places.sorted { a, b in
            abs(a.value.y - b.value.y) > 2 ? a.value.y < b.value.y : a.value.x < b.value.x
        }.map(\.key)
    }

    func set(_ id: String, _ place: CGPoint?) {
        if places[id] != place { places[id] = place }
        if place == nil { actions[id] = nil }
    }

    func act(_ id: String, _ what: SettingStopActions) { actions[id] = what }

    func actions(_ id: String) -> SettingStopActions? { actions[id] }

    /// The stop `by` on from `id` (the first, from none), or nil past either end.
    func next(after id: String?, by: Int) -> String? {
        let all = ids
        guard let id, let i = all.firstIndex(of: id) else { return by >= 0 ? all.first : all.last }
        return all.indices.contains(i + by) ? all[i + by] : nil
    }

    /// A page's keys, for the row `current` is on: its own first, then ↑↓ through the stops, Return or Space,
    /// ← →, ⌫. Ignored: not the page's (Esc, ⌃Tab, / go to the window).
    func press(_ press: KeyPress, current: Binding<String?>, back: () -> Void) -> KeyPress.Result {
        let at = current.wrappedValue
        let row = at.flatMap { actions[$0] }
        if let key = row?.key, key(press) == .handled { return .handled }
        if row?.typing?() == true { return .ignored }
        guard press.modifiers.subtracting([.shift, .numericPad, .function]).isEmpty else { return .ignored }
        switch press.key {
        case .downArrow, .upArrow:
            if let next = next(after: at, by: press.key == .downArrow ? 1 : -1) { current.wrappedValue = next }
            return .handled
        case .leftArrow:
            if let change = row?.change { change(-1) } else { back() }
            return .handled
        case .rightArrow:
            guard let change = row?.change else { return .ignored }
            change(1)
            return .handled
        case .return, .space:
            guard let activate = row?.activate else { return .ignored }
            activate()
            return .handled
        case .delete, .deleteForward:
            guard let delete = row?.delete else { return .ignored }
            delete()
            return .handled
        default:
            return .ignored
        }
    }
}

extension EnvironmentValues {
    @Entry var settingStops: SettingStops? = nil
}

extension View {
    /// The row as a stop of its Settings page (on the Mac), `id` naming it for the keys and for search.
    /// `activate`: Return and Space (a switch flips, a button acts, a row opens). `change`: ← and →, by -1 or 1
    /// (a picker's next, a slider's step). `delete`: ⌫ (a remove that asks first). `key`: any press, asked
    /// before the rest (keys of the row's own). `typing`: a text field's row while it's typed in (the rest is the text's).
    func settingStop(_ id: String, activate: (() -> Void)? = nil, change: ((Int) -> Void)? = nil,
                     delete: (() -> Void)? = nil, key: ((KeyPress) -> KeyPress.Result)? = nil,
                     typing: (() -> Bool)? = nil) -> some View {
        modifier(SettingStopKeys(id: id, actions: SettingStopActions(activate: activate, change: change, delete: delete, key: key,
                                                                     typing: typing)))
    }
}

struct SettingStopKeys: ViewModifier {
    let id: String
    let actions: SettingStopActions
    @Environment(\.settingStops) private var stops

    func body(content: Content) -> some View {
        #if os(macOS)
        if let stops {
            let _ = stops.order.act(id, actions)        // what it does as drawn now
            let on = stops.current.wrappedValue == id
            content
                .background {
                    RoundedRectangle(cornerRadius: Radius.control)
                        .fill(on ? Tone.working.opacity(Fill.chip) : .clear)
                        .padding(.horizontal, -Space.s).padding(.vertical, -Space.xs)
                }
                .id(id)
                .onGeometryChange(for: CGPoint.self) { $0.frame(in: .global).origin } action: { stops.order.set(id, $0) }
                .onDisappear { stops.order.set(id, nil) }
                .accessibilityIdentifier("stop-\(id)")
        } else {
            content.id(id)
        }
        #else
        content.id(id)
        #endif
    }
}
