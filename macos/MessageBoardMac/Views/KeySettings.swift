import AppKit
import SwiftUI

// Settings › Keys (James, thread 5827 [6735], [6746], [6771]): every action by group, each with its keys in
// force, and all of it by keyboard. ↑↓ move between the actions; Return records a key in place of its keys,
// + records one more (a second press within a second makes a sequence, up to three: ⌃W then h); ⌫ leaves it
// with none; D puts its defaults back; Esc stops recording. A change is saved to your settings
// (`app.keys.<id>`), so it follows you to each device and to app.toml (or to the group's or device's file its
// keys come from, named beside it); a key another action has isn't sent (the app checks, as core no longer
// does), and what's wrong shows under the action, as does what core says.

struct KeySettings: View {
    @Environment(AppModel.self) private var model
    @FocusState private var focus: String?
    /// on Settings › Keys: the page's stops, so ↑ from the first action goes to the reply box's and ← to the sidebar
    @Environment(\.settingStops) private var stops
    /// the page's focus while on a page (its rows are stops in its order too), else this view's own
    private var focused: FocusState<String?>.Binding { stops?.focus ?? $focus }
    /// the action a key's being recorded for, and whether as one more
    @State private var recording: (id: String, adding: Bool)?
    /// modifiers held while recording
    @State private var held: KeyStroke.Modifiers = []
    /// the presses recorded so far, while a next one may come
    @State private var steps: [KeyStroke] = []
    @State private var finishing: Task<Void, Never>?
    /// why the last key pressed while recording can't be the action's
    @State private var hint: String?
    /// what's wrong with an action's change (a clash, or what core said)
    @State private var problems: [String: String] = [:]
    @State private var monitor: Any?
    /// renders only: the row drawn as focused (an off-screen window has no focus)
    private var shownFocus: String?

    init() {}

    #if DEBUG
    /// As it is part way through a change, for renders: a key being recorded for `recording` (its presses so
    /// far `steps`), what's wrong with others' (`problems`), and the row drawn as focused.
    init(recording: String?, steps: [KeyStroke] = [], problems: [String: String] = [:], focus: String? = nil) {
        _recording = State(initialValue: recording.map { ($0, false) })
        _steps = State(initialValue: steps)
        _problems = State(initialValue: problems)
        shownFocus = focus
    }
    #endif

    var body: some View {
        let groups = Keys.shared.groups()
        let order = groups.flatMap { $0.actions.map(\.id) }
        ForEach(Array(groups.enumerated()), id: \.element.name) { i, group in
            Section {
                ForEach(group.actions) { action in row(action, order) }
            } header: {
                Text("Keys: \(group.name)")
            } footer: {
                if i == groups.count - 1 {
                    Text("↑↓ to move, Return to record a key in place of its keys, + to add one, ⌫ for none, D for its own, Esc to stop recording. A second key within a second makes a sequence, as ⌃W then h. Keys follow you to each of your devices and to ~/.config/pointman/app.toml, \(SettingFrom.unless(model.config?.device)).")
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .settingsKeys)) { _ in focused.wrappedValue = order.first }
        .onDisappear(perform: stop)
    }

    private func row(_ action: KeyAction, _ order: [String]) -> some View {
        let keys = Keys.shared.keys(action.id)
        let on = focused.wrappedValue == action.id || shownFocus == action.id
        let recordingHere = recording?.id == action.id
        return VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                Text(action.name)
                if let file = model.config?.file(Keys.prefix + action.id) { SettingFrom(file) }
                Spacer(minLength: Space.m)
                if recordingHere {
                    if recording?.adding == true { ForEach(keys, id: \.self) { cap($0.symbol) } }
                    cap(steps.isEmpty ? (held.isEmpty ? "Press a key…" : held.symbols + "…")
                        : steps.map(\.symbol).joined(separator: " ") + " …", recording: true)
                } else if keys.isEmpty {
                    Text("None").foregroundStyle(.secondary)
                } else {
                    ForEach(keys, id: \.self) { cap($0.symbol) }
                }
                if !Keys.shared.isDefault(action.id), !recordingHere {
                    Button("Default") { save(action, nil) }
                        .buttonStyle(.link).font(.callout)
                        .help(action.defaults.isEmpty ? "No key, as at first" : "Back to \(action.defaults.map(\.symbol).joined(separator: " "))")
                }
            }
            if recordingHere, let hint {
                Text(hint).font(.callout).foregroundStyle(Tone.needsYou)
            } else if let problem = problems[action.id] {
                Text(problem).font(.callout).foregroundStyle(Tone.needsYou)
            }
        }
        .padding(.horizontal, Space.s).padding(.vertical, 3)
        .background(RoundedRectangle(cornerRadius: Radius.control).fill(on ? Tone.working.opacity(Fill.chip) : .clear))
        .contentShape(Rectangle())
        .help(action.doc)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("keys-\(action.id)")
        .focusable()
        .focused(focused, equals: action.id)
        .onGeometryChange(for: CGPoint.self) { $0.frame(in: .global).origin } action: { stops?.order.set(action.id, $0) }
        .onDisappear { stops?.order.set(action.id, nil) }
        .focusEffectDisabled()
        .onTapGesture(count: 2) { focused.wrappedValue = action.id; record(action, adding: false) }
        .onTapGesture { focused.wrappedValue = action.id }
        .onKeyPress(.downArrow) { move(action.id, 1, order) }
        .onKeyPress(.upArrow) { move(action.id, -1, order) }
        .onKeyPress(.return) { record(action, adding: false); return .handled }
        .onKeyPress(keys: [.delete, .deleteForward]) { _ in save(action, []); return .handled }
        .onKeyPress(characters: CharacterSet(charactersIn: "+dD")) { press in
            if press.characters == "+" { record(action, adding: true) } else { save(action, nil) }
            return .handled
        }
        .onKeyPress(.leftArrow) {
            guard let stops, recording == nil else { return .ignored }
            stops.back()
            return .handled
        }
        .onChange(of: focused.wrappedValue) { _, now in if now != recording?.id { stop() } }
    }

    private func cap(_ text: String, recording: Bool = false) -> some View {
        Text(text).font(.callout.monospaced().weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(recording ? Tone.ink : .primary)
            .background(RoundedRectangle(cornerRadius: Radius.chip).fill(recording ? Tone.working : Color.secondary.opacity(0.14)))
    }

    private func move(_ id: String, _ by: Int, _ order: [String]) -> KeyPress.Result {
        guard let i = order.firstIndex(of: id), order.indices.contains(i + by) else {
            // past the first or last action: the page's stop before or after, if any
            guard let stops, let next = stops.order.next(after: id, by: by) else { return .ignored }
            stops.focus.wrappedValue = next
            return .handled
        }
        focused.wrappedValue = order[i + by]
        return .handled
    }

    /// The next key pressed is the action's (or one more of its keys): taken here before any menu sees it.
    /// A press within a second of the last goes on the same key, up to three.
    private func record(_ action: KeyAction, adding: Bool) {
        stop()
        recording = (action.id, adding)
        held = []
        hint = nil
        problems[action.id] = nil
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            if event.type == .flagsChanged {
                held = KeyStroke.modifiers(event.modifierFlags)
                return event
            }
            switch KeyRecord.pressed(KeyStroke(event: event), after: steps, for: action) {
            case .stop: stop()
            case .keep(let why): hint = why
            case .more(let now):
                steps = now
                hint = nil
                finishing?.cancel()
                finishing = Task {
                    try? await Task.sleep(for: .seconds(Keys.wait))
                    if !Task.isCancelled, let key = KeyTrigger(now) { finish(action, key, adding: adding) }
                }
            case .done(let key): finish(action, key, adding: adding)
            case .save: break
            }
            return nil
        }
    }

    private func finish(_ action: KeyAction, _ key: KeyTrigger, adding: Bool) {
        stop()
        switch KeyRecord.keys(key, adding: adding, to: Keys.shared.keys(action.id)) {
        case .save(let keys): save(action, keys)
        case .keep(let why): problems[action.id] = why
        default: break
        }
    }

    private func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        finishing?.cancel()
        finishing = nil
        recording = nil
        steps = []
        hint = nil
    }

    /// nil: back to its defaults
    private func save(_ action: KeyAction, _ keys: [KeyTrigger]?) {
        problems[action.id] = nil
        Task {
            if let said = await model.setKeys(action.id, keys) { problems[action.id] = said }
        }
    }
}

extension Notification.Name {
    /// Settings › Keys takes the focus (Change Keys… in the Keyboard Shortcuts sheet)
    static let settingsKeys = Notification.Name("mb.settingsKeys")
}
