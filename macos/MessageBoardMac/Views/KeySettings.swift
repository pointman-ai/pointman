import AppKit
import SwiftUI

// Settings › Keys (James, thread 5827 [6735], [6746]): every action by group, each with its keys in force,
// and all of it by keyboard. ↑↓ move between the actions; Return records a key in place of its keys, +
// records one more; ⌫ leaves it with none; D puts its defaults back; Esc stops recording. A change is
// saved to your settings (`app.keys.<id>`), so it follows you to each device and to app.toml; when core
// says no (a key another action has), its message shows under the action, as it is.

struct KeySettings: View {
    @Environment(AppModel.self) private var model
    @FocusState private var focus: String?
    /// the action a key's being recorded for, and whether as one more
    @State private var recording: (id: String, adding: Bool)?
    /// modifiers held while recording
    @State private var held: KeyTrigger.Modifiers = []
    /// why the last key pressed while recording can't be the action's
    @State private var hint: String?
    /// what core said to an action's change
    @State private var problems: [String: String] = [:]
    @State private var monitor: Any?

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
                    Text("↑↓ to move, Return to record a key in place of its keys, + to add one, ⌫ for none, D for its own, Esc to stop recording. Keys follow you to each of your devices and to ~/.config/pointman/app.toml.")
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .settingsKeys)) { _ in focus = order.first }
        .onDisappear(perform: stop)
    }

    private func row(_ action: KeyAction, _ order: [String]) -> some View {
        let keys = Keys.shared.keys(action.id)
        let on = focus == action.id
        let recordingHere = recording?.id == action.id
        return VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                Text(action.name)
                Spacer(minLength: Space.m)
                if recordingHere {
                    if recording?.adding == true { ForEach(keys, id: \.self) { cap($0.symbol) } }
                    cap(held.isEmpty ? "Press a key…" : held.symbols + "…", recording: true)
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
        .focused($focus, equals: action.id)
        .focusEffectDisabled()
        .onTapGesture(count: 2) { focus = action.id; record(action, adding: false) }
        .onTapGesture { focus = action.id }
        .onKeyPress(.downArrow) { move(action.id, 1, order) }
        .onKeyPress(.upArrow) { move(action.id, -1, order) }
        .onKeyPress(.return) { record(action, adding: false); return .handled }
        .onKeyPress(keys: [.delete, .deleteForward]) { _ in save(action, []); return .handled }
        .onKeyPress(characters: CharacterSet(charactersIn: "+dD")) { press in
            if press.characters == "+" { record(action, adding: true) } else { save(action, nil) }
            return .handled
        }
        .onChange(of: focus) { _, now in if now != recording?.id { stop() } }
    }

    private func cap(_ text: String, recording: Bool = false) -> some View {
        Text(text).font(.callout.monospaced().weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(recording ? Tone.ink : .primary)
            .background(RoundedRectangle(cornerRadius: Radius.chip).fill(recording ? Tone.working : Color.secondary.opacity(0.14)))
    }

    private func move(_ id: String, _ by: Int, _ order: [String]) -> KeyPress.Result {
        guard let i = order.firstIndex(of: id), order.indices.contains(i + by) else { return .ignored }
        focus = order[i + by]
        return .handled
    }

    /// The next key pressed is the action's (or one more of its keys): taken here before any menu sees it.
    private func record(_ action: KeyAction, adding: Bool) {
        stop()
        recording = (action.id, adding)
        held = []
        hint = nil
        problems[action.id] = nil
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            if event.type == .flagsChanged {
                held = KeyTrigger.modifiers(event.modifierFlags)
                return event
            }
            switch KeyRecord.pressed(KeyTrigger(event: event), for: action, keys: Keys.shared.keys(action.id), adding: adding) {
            case .stop: stop()
            case .keep(let why): hint = why
            case .save(let keys):
                stop()
                save(action, keys)
            }
            return nil
        }
    }

    private func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        recording = nil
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
