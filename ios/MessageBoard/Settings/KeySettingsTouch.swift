#if os(iOS)
import SwiftUI
import UIKit

// Settings › Keys on the iPad, for a hardware keyboard (loupe, thread 649 [9176]): the iPad's actions (its
// Panels menu) with their keys in force, as the Mac's page (macos/…/Views/KeySettings.swift) has them and with
// its keys. ↑↓ move between the actions; Return records a key in place of its keys, + records one more; ⌫
// leaves it with none; D puts its defaults back; Esc stops recording. A key here is one press: the iPad runs
// no sequences (TileKeys), so ⌃W then v is drawn as the Mac's, and recording in place of the keys keeps it
// for the Mac. By touch, tapping an action opens its choices: Record, Add a Key, Default, None. A change is
// saved as the Mac saves it (`app.keys.<id>`, the app's clash check first), and what's wrong shows under the
// action, as does what core says.
//
// The keys come through a UIKit responder of the page's own (KeyCatcher), not SwiftUI's focus: in a Form on
// the iPad no row ever had the focus, so .onKeyPress saw no press (ipadkeys, thread 9175: keys typed in a UI
// test). The responder sees a press before any menu item or button with its key does, so while a key's being
// recorded ⌘D is recorded and doesn't split a panel (measured the same way). Keys iPadOS keeps (⌘E, ⌘H, ⌘Tab,
// ⌘Space) never come to the app, so they can't be recorded.

struct KeySettings: View {
    @Environment(AppModel.self) private var model
    /// the action the keys act on (↑↓ or a tap), drawn in the keys' highlight
    @State private var selected: String?
    /// bumped when the page's responder should take the keyboard back (a tap, Record)
    @State private var claim = 0
    /// the action a key's being recorded for, and whether as one more
    @State private var recording: (id: String, adding: Bool)?
    /// why the last key pressed while recording can't be the action's
    @State private var hint: String?
    /// what's wrong with an action's change (a clash, or what core said)
    @State private var problems: [String: String] = [:]
    /// the action whose choices are open (a tap)
    @State private var choosing: String?

    init() {}

    #if DEBUG
    /// As it is part way through a change, for renders: a key being recorded for `recording` (one more, with
    /// `adding`), why the last press can't be it (`hint`), what's wrong with others' (`problems`), and the
    /// action selected.
    init(recording: String?, adding: Bool = false, hint: String? = nil, problems: [String: String] = [:],
         selected: String? = nil) {
        _recording = State(initialValue: recording.map { ($0, adding) })
        _hint = State(initialValue: hint)
        _problems = State(initialValue: problems)
        _selected = State(initialValue: selected ?? recording)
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
                    Text("Tap an action for its choices. With a keyboard: ↑↓ to move, Return to record a key in place of its keys, + to add one, ⌫ for none, D for its own, Esc to stop recording. A key here is one press; keys of two, as ⌃W then v, are the Mac's and stay. Keys follow you to each of your devices and to ~/.config/pointman/app.toml, \(SettingFrom.unless(model.config?.device)).")
                }
            }
        }
        .onChange(of: selected) { _, now in if now != recording?.id { stop() } }
        .onDisappear(perform: stop)
    }

    private func row(_ action: KeyAction, _ order: [String]) -> some View {
        let keys = Keys.shared.keys(action.id)
        let on = selected == action.id
        let recordingHere = recording?.id == action.id
        return VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                Text(action.name)
                if let file = model.config?.file(action.setting) { SettingFrom(file) }
                Spacer(minLength: Space.m)
                if recordingHere {
                    // one more beside its keys; in place of the iPad's, beside the Mac's that stay
                    caps(recording?.adding == true ? keys : keys.filter { $0.single == nil })
                    cap("Press a key…", recording: true)
                } else if keys.isEmpty {
                    Text("None").foregroundStyle(.secondary)
                } else {
                    caps(keys)
                }
                if !Keys.shared.isDefault(action.id), !recordingHere {
                    Button("Default") { save(action, nil) }
                        .buttonStyle(.borderless).font(.callout)
                        .accessibilityHint(action.defaults.isEmpty ? "No key, as at first"
                                           : "Back to \(action.defaults.map(\.symbol).joined(separator: " "))")
                }
            }
            if recordingHere, let hint {
                Text(hint).font(.callout).foregroundStyle(Tone.needsYou)
            } else if let problem = problems[action.id] {
                Text(problem).font(.callout).foregroundStyle(Tone.needsYou)
            }
        }
        .background {
            RoundedRectangle(cornerRadius: Radius.control)
                .fill(on ? Tone.working.opacity(Fill.chip) : .clear)
                .padding(.horizontal, -Space.s).padding(.vertical, -Space.xs)
        }
        // the keyboard's presses, once an action's selected (a tap): not as the page appears, so they stay
        // where they were (Settings' sidebar)
        .background {
            KeyCatcher(active: selected == action.id, claim: claim) { press in pressed(press, order) }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("keys-\(action.id)")
        .accessibilityHint(action.doc)
        .accessibilityAddTraits(on ? .isSelected : [])
        .onTapGesture {
            selected = action.id
            claim += 1
            if recordingHere { stop() } else { choosing = action.id }
        }
        .confirmationDialog(action.name, isPresented: Binding(get: { choosing == action.id }, set: { if !$0 { choosing = nil } }),
                            titleVisibility: .visible) {
            Button("Record") { record(action, adding: false) }
            if keys.count < Keys.most { Button("Add a Key") { record(action, adding: true) } }
            if !Keys.shared.isDefault(action.id) { Button("Default") { save(action, nil) } }
            if !keys.isEmpty { Button("None", role: .destructive) { save(action, []) } }
        } message: {
            Text("\(action.doc). Record takes the next key you press on the keyboard.")
        }
    }

    private func caps(_ keys: [KeyTrigger]) -> some View {
        ForEach(keys, id: \.self) { key in
            // a sequence is the Mac's: the iPad runs one press
            cap(key.symbol, mac: key.single == nil)
                .accessibilityLabel(key.single == nil ? "\(key.symbol), on the Mac" : key.symbol)
        }
    }

    private func cap(_ text: String, recording: Bool = false, mac: Bool = false) -> some View {
        Text(text).font(.callout.monospaced().weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(recording ? Tone.ink : mac ? .secondary : .primary)
            .background(RoundedRectangle(cornerRadius: Radius.chip)
                .fill(recording ? Tone.working : Color.secondary.opacity(mac ? Fill.card : 0.14)))
    }

    /// A key pressed with an action selected (whichever row's responder has it): while recording, the action's
    /// next key; else the page's own keys. False: it goes on.
    private func pressed(_ press: KeyPressed, _ order: [String]) -> Bool {
        guard let action = selected.flatMap({ Keys.shared.action($0) }) else { return false }
        if recording?.id == action.id {
            recorded(KeyStroke(press), action)
            return true
        }
        guard let command = Self.command(press) else { return false }
        switch command {
        case .move(let by):
            if let i = order.firstIndex(of: action.id), order.indices.contains(i + by) { selected = order[i + by] }
        case .record: record(action, adding: false)
        case .add: record(action, adding: true)
        case .noKeys: save(action, [])
        case .defaults: save(action, nil)
        }
        return true
    }

    /// What a key does on the page while nothing's being recorded.
    enum Command: Equatable {
        case move(Int), record, add, noKeys, defaults
    }

    /// The page's key `press` is: nil for any other, and for any with ⌘, ⌥ or ⌃ (those go on to the menus).
    static func command(_ press: KeyPressed) -> Command? {
        guard press.modifiers.isDisjoint(with: [.command, .control, .option]) else { return nil }
        if press.characters == "+" { return .add }
        switch press.key {
        case .upArrow: return .move(-1)
        case .downArrow: return .move(1)
        case .return: return .record
        case .delete, .deleteForward: return .noKeys
        default: break
        }
        guard let stroke = KeyStroke(press) else { return nil }
        if stroke.key == "d" { return .defaults }
        if stroke.key == "=", stroke.modifiers == .shift { return .add }
        return nil
    }

    /// The next key pressed is the action's (or one more of its keys). One press: the iPad has no sequences.
    private func record(_ action: KeyAction, adding: Bool) {
        selected = action.id
        claim += 1
        recording = (action.id, adding)
        hint = nil
        problems[action.id] = nil
    }

    private func recorded(_ stroke: KeyStroke?, _ action: KeyAction) {
        switch KeyRecord.pressed(stroke, after: [], for: action) {
        case .stop: stop()
        case .keep(let why): hint = why
        case .more(let steps): if let key = KeyTrigger(steps) { finish(action, key) }
        case .done(let key): finish(action, key)
        case .save: break
        }
    }

    private func finish(_ action: KeyAction, _ key: KeyTrigger) {
        let adding = recording?.adding == true
        stop()
        switch Self.keys(key, adding: adding, to: Keys.shared.keys(action.id)) {
        case .save(let keys): save(action, keys)
        case .keep(let why): problems[action.id] = why
        default: break
        }
    }

    /// The action's keys with `key` recorded here: one more (`adding`), or in place of the ones the iPad runs,
    /// the Mac's sequences kept after it (four keys at most, as ever).
    static func keys(_ key: KeyTrigger, adding: Bool, to keys: [KeyTrigger]) -> KeyRecord {
        guard !adding else { return KeyRecord.keys(key, adding: true, to: keys) }
        let now = [key] + keys.filter { $0.single == nil && $0 != key }
        return now.count > Keys.most ? .keep("An action takes \(Keys.most) keys at most") : .save(now)
    }

    private func stop() {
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

/// A key pressed, as its parts: what the page's responder gets from UIKit, and what a test makes.
struct KeyPressed {
    let key: KeyEquivalent
    let characters: String
    let modifiers: EventModifiers

    init(key: KeyEquivalent, characters: String = "", modifiers: EventModifiers = []) {
        self.key = key
        self.characters = characters
        self.modifiers = modifiers
    }

    /// The press of a key the format has (nil: a modifier on its own, or one with no character).
    init?(_ key: UIKey) {
        guard let equivalent = Self.equivalent(key.keyCode, plain: key.charactersIgnoringModifiers) else { return nil }
        self.init(key: equivalent, characters: key.characters, modifiers: Self.modifiers(key.modifierFlags))
    }

    static func modifiers(_ flags: UIKeyModifierFlags) -> EventModifiers {
        var out: EventModifiers = []
        if flags.contains(.control) { out.insert(.control) }
        if flags.contains(.alternate) { out.insert(.option) }
        if flags.contains(.shift) { out.insert(.shift) }
        if flags.contains(.command) { out.insert(.command) }
        return out
    }

    /// The key a key code is, its character with no modifiers being `plain`: the named ones by code (F1 as
    /// U+F704, as the Mac's menus have it), the rest by character.
    static func equivalent(_ code: UIKeyboardHIDUsage, plain: String) -> KeyEquivalent? {
        switch code {
        case .keyboardUpArrow: return .upArrow
        case .keyboardDownArrow: return .downArrow
        case .keyboardLeftArrow: return .leftArrow
        case .keyboardRightArrow: return .rightArrow
        case .keyboardReturnOrEnter, .keypadEnter: return .return
        case .keyboardEscape: return .escape
        case .keyboardTab: return .tab
        case .keyboardSpacebar: return .space
        case .keyboardDeleteOrBackspace: return .delete
        case .keyboardDeleteForward: return .deleteForward
        case .keyboardHome: return .home
        case .keyboardEnd: return .end
        case .keyboardPageUp: return .pageUp
        case .keyboardPageDown: return .pageDown
        default: break
        }
        let f = code.rawValue - UIKeyboardHIDUsage.keyboardF1.rawValue
        if (0..<12).contains(f), let scalar = Unicode.Scalar(0xF704 + f) { return KeyEquivalent(Character(scalar)) }
        guard plain.count == 1, let c = plain.first else { return nil }
        return KeyEquivalent(c)
    }
}

extension KeyStroke {
    /// The press the page's responder saw (nil: one the format hasn't). Its key is the key's own character: a
    /// letter in lowercase, and what shift typed on another put back (US, as `shifted`: "+" is shift and =).
    init?(_ press: KeyPressed) {
        var mods: Modifiers = []
        if press.modifiers.contains(.control) { mods.insert(.ctrl) }
        if press.modifiers.contains(.option) { mods.insert(.opt) }
        if press.modifiers.contains(.shift) { mods.insert(.shift) }
        if press.modifiers.contains(.command) { mods.insert(.cmd) }
        guard let key = Self.key(press.key, shift: mods.contains(.shift)) else { return nil }
        self.init(mods, key)
    }

    static func key(_ key: KeyEquivalent, shift: Bool) -> String? {
        switch key {
        case .upArrow: return "up"
        case .downArrow: return "down"
        case .leftArrow: return "left"
        case .rightArrow: return "right"
        case .return: return "enter"
        case .escape: return "escape"
        case .tab: return "tab"
        case .space: return "space"
        case .delete: return "delete"
        case .home: return "home"
        case .end: return "end"
        case .pageUp: return "pageup"
        case .pageDown: return "pagedown"
        default: break
        }
        // F1 is U+F704 (NSF1FunctionKey), and the rest follow it
        if let v = key.character.unicodeScalars.first?.value, (0xF704...0xF70F).contains(v) { return "f\(v - 0xF703)" }
        let typed = String(key.character)
        if shift, let plain = shifted.first(where: { $0.value == typed })?.key { return String(plain) }
        let plain = typed.lowercased()
        return isKey(plain) && !names.contains(plain) ? plain : nil
    }
}

/// Settings › Keys' responder on the iPad: the first responder once its row is the selected one (and again
/// on `claim`'s change: a tap, Record), so the keyboard's presses come to `pressed` (true: taken, and nothing
/// after it sees the press). It keeps the rows beside its own on screen: a list draws only the rows it shows,
/// and the next ↑ or ↓ goes to one of them.
struct KeyCatcher: UIViewRepresentable {
    let active: Bool
    let claim: Int
    let pressed: (KeyPressed) -> Bool

    func makeUIView(context: Context) -> KeyCatcherView { KeyCatcherView() }

    func updateUIView(_ view: KeyCatcherView, context: Context) {
        view.pressed = pressed
        view.set(active: active, claim: claim)
    }

    final class KeyCatcherView: UIView {
        var pressed: (KeyPressed) -> Bool = { _ in false }
        private var active = false
        private var claim = 0
        /// presses taken, whose ends aren't passed on either
        private var taken: Set<ObjectIdentifier> = []

        override var canBecomeFirstResponder: Bool { true }

        func set(active: Bool, claim: Int) {
            let take = active && (!self.active || claim != self.claim)
            self.active = active
            self.claim = claim
            if take { self.take() }
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if active { take() }
        }

        private func take() {
            DispatchQueue.main.async { [weak self] in
                guard let self, self.active, self.window != nil else { return }
                if !self.isFirstResponder { self.becomeFirstResponder() }
                self.revealNeighbours()
            }
        }

        private func revealNeighbours() {
            var view = superview
            while let v = view, !(v is UIScrollView) { view = v.superview }
            guard let scroll = view as? UIScrollView else { return }
            scroll.scrollRectToVisible(convert(bounds, to: scroll).insetBy(dx: 0, dy: -bounds.height * 1.5), animated: true)
        }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            var rest: Set<UIPress> = []
            for press in presses {
                if let key = press.key.flatMap({ KeyPressed($0) }), pressed(key) { taken.insert(ObjectIdentifier(press)) }
                else { rest.insert(press) }
            }
            if !rest.isEmpty { super.pressesBegan(rest, with: event) }
        }

        override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            let rest = untaken(presses)
            if !rest.isEmpty { super.pressesEnded(rest, with: event) }
        }

        override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            let rest = untaken(presses)
            if !rest.isEmpty { super.pressesCancelled(rest, with: event) }
        }

        private func untaken(_ presses: Set<UIPress>) -> Set<UIPress> {
            presses.filter { taken.remove(ObjectIdentifier($0)) == nil }
        }
    }
}
#endif
