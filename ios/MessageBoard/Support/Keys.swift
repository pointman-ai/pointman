import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#endif

// Your keys (James, channel 5827 [6735], [6746], [6771]): every action the apps' keys do is in
// keys/keys.toml (a folder in the app, as themes/ is), with its keys by default. Yours lie over those: the
// setting `app.keys.<id>`, a list of keys ([]: none), kept in core with your other settings and followed on
// `config.updated`. A key is one press or up to three one after the other ("ctrl+w>h", "g>g"), each within a
// second of the last. A menu item shows an action's first one-press key; on the Mac the key monitor
// (PanelKeys) does every key of the window's actions, and a place's view (list.*, post.*, sidebar.*,
// files.*) asks `pressed(in:)` for its own. Shared with the Mac.

/// One press: its modifiers, then the key itself, as keys.toml writes it ("opt+cmd+up").
struct KeyStroke: Hashable, CustomStringConvertible {
    struct Modifiers: OptionSet, Hashable {
        let rawValue: Int
        static let ctrl = Modifiers(rawValue: 1)
        static let opt = Modifiers(rawValue: 2)
        static let shift = Modifiers(rawValue: 4)
        static let cmd = Modifiers(rawValue: 8)

        /// each with its name and symbol, in the order they're written and shown
        static let all: [(Modifiers, String, String)] = [(.ctrl, "ctrl", "⌃"), (.opt, "opt", "⌥"), (.shift, "shift", "⇧"),
                                                          (.cmd, "cmd", "⌘")]
        var symbols: String { Self.all.filter { contains($0.0) }.map(\.2).joined() }
    }

    let modifiers: Modifiers
    /// a lowercase letter, a digit, one of ` - = [ ] \ ; ' , . / or a name (up, enter, f1…)
    let key: String

    static let punctuation: Set<Character> = ["`", "-", "=", "[", "]", "\\", ";", "'", ",", ".", "/"]
    static let names: Set<String> = Set(["up", "down", "left", "right", "enter", "escape", "tab", "space", "delete",
                                         "home", "end", "pageup", "pagedown"] + (1...12).map { "f\($0)" })
    /// what shift types on each key that isn't a letter, as a US keyboard has it (shown for a key with shift alone)
    static let shifted: [Character: String] = ["`": "~", "-": "_", "=": "+", "[": "{", "]": "}", "\\": "|", ";": ":", "'": "\"",
                                               ",": "<", ".": ">", "/": "?", "1": "!", "2": "@", "3": "#", "4": "$", "5": "%",
                                               "6": "^", "7": "&", "8": "*", "9": "(", "0": ")"]

    /// nil unless `key` is a key
    init?(_ modifiers: Modifiers, _ key: String) {
        guard Self.isKey(key) else { return nil }
        self.modifiers = modifiers
        self.key = key
    }

    /// "opt+cmd+up": the modifiers (in any order, each once), then the key, in any case; nil if it isn't one.
    init?(_ text: String) {
        var parts = text.lowercased().split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        guard let key = parts.popLast() else { return nil }
        var mods: Modifiers = []
        for part in parts {
            guard let m = Modifiers.all.first(where: { $0.1 == part })?.0, !mods.contains(m) else { return nil }
            mods.insert(m)
        }
        self.init(mods, key)
    }

    static func isKey(_ key: String) -> Bool {
        if names.contains(key) { return true }
        guard key.count == 1, let c = key.first, c.isASCII else { return false }
        return c.isLowercase || c.isNumber || punctuation.contains(c)
    }

    /// with ctrl, opt or cmd, so it never takes what you type
    var isCommand: Bool { !modifiers.isDisjoint(with: [.ctrl, .opt, .cmd]) }
    /// f1 to f12, which work on their own
    var isFunction: Bool { key.count > 1 && key.hasPrefix("f") && Int(key.dropFirst()) != nil }

    /// as it's saved: ctrl, opt, shift, cmd, then the key
    var description: String { (Modifiers.all.filter { modifiers.contains($0.0) }.map(\.1) + [key]).joined(separator: "+") }

    /// As menus and Settings show it: ⌥⌘↑ and ⌘D with ctrl, opt or cmd; G and ? with shift alone; j, / and ↩
    /// on their own.
    var symbol: String {
        if !isCommand, modifiers == .shift, let c = key.first, key.count == 1 {
            return c.isLetter ? key.uppercased() : Self.shifted[c] ?? "⇧" + key
        }
        let name = Self.keySymbol(key)
        return modifiers.symbols + (isCommand && key.count == 1 ? name.uppercased() : name)
    }

    static func keySymbol(_ key: String) -> String {
        switch key {
        case "up": "↑"
        case "down": "↓"
        case "left": "←"
        case "right": "→"
        case "enter": "↩"
        case "escape": "⎋"
        case "tab": "⇥"
        case "space": "Space"
        case "delete": "⌫"
        case "home": "↖"
        case "end": "↘"
        case "pageup": "⇞"
        case "pagedown": "⇟"
        default: key.count > 1 ? key.uppercased() : key        // F2; d, 1, =
        }
    }

    var equivalent: KeyEquivalent {
        switch key {
        case "up": .upArrow
        case "down": .downArrow
        case "left": .leftArrow
        case "right": .rightArrow
        case "enter": .return
        case "escape": .escape
        case "tab": .tab
        case "space": .space
        case "delete": .delete
        case "home": .home
        case "end": .end
        case "pageup": .pageUp
        case "pagedown": .pageDown
        default:
            // F1 is AppKit's NSF1FunctionKey, U+F704, and the rest follow it
            if isFunction, let n = Int(key.dropFirst()), let f = Unicode.Scalar(0xF703 + n) { KeyEquivalent(Character(f)) }
            else { KeyEquivalent(Character(key)) }
        }
    }

    var eventModifiers: EventModifiers {
        var out: EventModifiers = []
        if modifiers.contains(.ctrl) { out.insert(.control) }
        if modifiers.contains(.opt) { out.insert(.option) }
        if modifiers.contains(.shift) { out.insert(.shift) }
        if modifiers.contains(.cmd) { out.insert(.command) }
        return out
    }

    var shortcut: KeyboardShortcut { KeyboardShortcut(equivalent, modifiers: eventModifiers) }

    /// The key a Mac key code is, its character with no modifiers being `plain` (the layout's own): nil
    /// for one the format has no name for.
    static func key(code: UInt16, plain: String?) -> String? {
        let named: [UInt16: String] = [126: "up", 125: "down", 123: "left", 124: "right", 36: "enter", 76: "enter",
                                       53: "escape", 48: "tab", 49: "space", 51: "delete", 115: "home", 119: "end",
                                       116: "pageup", 121: "pagedown", 122: "f1", 120: "f2", 99: "f3", 118: "f4",
                                       96: "f5", 97: "f6", 98: "f7", 100: "f8", 101: "f9", 109: "f10", 103: "f11", 111: "f12"]
        if let name = named[code] { return name }
        guard let plain = plain?.lowercased(), isKey(plain), !names.contains(plain) else { return nil }
        return plain
    }

    #if os(macOS)
    static func modifiers(_ flags: NSEvent.ModifierFlags) -> Modifiers {
        var out: Modifiers = []
        if flags.contains(.control) { out.insert(.ctrl) }
        if flags.contains(.option) { out.insert(.opt) }
        if flags.contains(.shift) { out.insert(.shift) }
        if flags.contains(.command) { out.insert(.cmd) }
        return out
    }

    /// The key pressed (nil: one the format hasn't).
    init?(event: NSEvent) {
        guard event.type == .keyDown,
              let key = Self.key(code: event.keyCode, plain: event.characters(byApplyingModifiers: [])) else { return nil }
        self.init(Self.modifiers(event.modifierFlags), key)
    }
    #endif
}

/// A key as an action has it: one press, or two or three one after the other ("ctrl+w>h").
struct KeyTrigger: Hashable, CustomStringConvertible {
    /// the most presses in one key
    static let longest = 3
    let steps: [KeyStroke]

    init?(_ steps: [KeyStroke]) {
        guard (1...Self.longest).contains(steps.count) else { return nil }
        self.steps = steps
    }

    /// "ctrl+w>h": its presses joined by ">"; nil if one isn't a key, or there are more than three.
    init?(_ text: String) {
        let steps = text.split(separator: ">", omittingEmptySubsequences: false).map { KeyStroke(String($0)) }
        guard steps.allSatisfy({ $0 != nil }) else { return nil }
        self.init(steps.compactMap { $0 })
    }

    var first: KeyStroke { steps[0] }
    /// the press it is when it's one
    var single: KeyStroke? { steps.count == 1 ? steps[0] : nil }

    /// as it's saved: "ctrl+w>h"
    var description: String { steps.map(\.description).joined(separator: ">") }
    /// as shown: "⌃W h", "g g", "⌥⌘↑"
    var symbol: String { steps.map(\.symbol).joined(separator: " ") }

    /// whether `steps` are where it starts, and it has more
    func continues(_ steps: [KeyStroke]) -> Bool { self.steps.count > steps.count && Array(self.steps.prefix(steps.count)) == steps }
}

/// What a key pressed does: an action, a key spent on a sequence (it waits for the next, or it's the Esc
/// that dropped one), or nothing here (the key goes on).
enum KeyOutcome: Equatable {
    case act(String)
    case hold
    case pass
}

/// What one key does: keys.toml's `[[action]]`.
struct KeyAction: Identifiable, Equatable {
    let id: String
    let name: String
    /// its keys by default
    let defaults: [KeyTrigger]
    let doc: String
    /// where it is: mac, ipad
    let on: Set<String>
    /// acts only with two or more panels open, so it may share a key with one that doesn't
    let several: Bool

    /// the id's first part: new, channel, view, go, focus, sidebar, list, post, files, extensions, panels
    var group: String { String(id.prefix { $0 != "." }) }

    /// the place whose view alone takes its keys: sidebar, list (the channel list), post (a selected post),
    /// files (a file open full size); nil for the window's keys
    var place: String? { Keys.places.contains(group) ? group : nil }

    /// Whether it can have this key: a place's any; the window's only if it starts with ctrl, opt or cmd,
    /// or with f1–f12, so it never takes what you type (the presses after the first can be any).
    func takes(_ key: KeyTrigger) -> Bool { place != nil || key.first.isCommand || key.first.isFunction }

    /// its setting in your settings
    var setting: String { Keys.prefix + id }
}

/// Every action and its keys in force: keys.toml's, with yours over them. Views and menus that read it
/// redraw when yours change (it's observed).
@Observable final class Keys {
    static let shared = Keys()
    /// the setting of an action is this and its id
    static let prefix = "app.keys."
    /// where this app's actions are
    #if os(macOS)
    static let platform = "mac"
    #else
    static let platform = "ipad"
    #endif

    /// the most keys an action takes
    static let most = 4
    /// the places whose keys only their views take
    static let places: Set<String> = ["sidebar", "list", "needs", "post", "files", "extensions", "trace", "workflows", "graph", "instructions", "voice", "pinned", "call", "form"]
    /// how long a sequence waits for its next press
    static let wait: TimeInterval = 1

    /// The keys/ folder the app comes with.
    static let folder: URL? = Bundle.main.url(forResource: "keys", withExtension: nil)

    /// every action keys.toml has, in its order
    let actions: [KeyAction]
    /// what's wrong with keys.toml, if anything (the tests check there's nothing)
    let problems: [String]
    @ObservationIgnored private let byID: [String: KeyAction]
    /// yours: only the actions whose keys aren't their defaults
    private(set) var yours: [String: [KeyTrigger]] = [:]

    init(text: String? = Keys.folder.flatMap { try? String(contentsOf: $0.appending(path: "keys.toml"), encoding: .utf8) }) {
        let (actions, problems) = Self.load(text ?? "")
        self.actions = actions
        self.problems = text == nil ? ["no keys/keys.toml in the app"] : problems
        byID = Dictionary(actions.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
    }

    /// keys.toml's actions, and what's wrong with any left out.
    static func load(_ text: String) -> ([KeyAction], [String]) {
        let root: TOMLTable
        do { root = try TOML.parse(text) } catch { return ([], [(error as? TOMLError)?.description ?? LoadFailure(error).message]) }
        var problems: [String] = []
        if case .int(let f)? = root["format"], f != 1 { problems.append("format \(f): this app reads format 1") }
        guard case .array(let list)? = root["action"] else { return ([], problems + ["no [[action]]"]) }
        var actions: [KeyAction] = [], seen: Set<String> = []
        for case .table(let t) in list {
            func string(_ k: String) -> String? { if case .string(let s)? = t[k] { s } else { nil } }
            func strings(_ k: String) -> [String]? {
                guard case .array(let a)? = t[k] else { return nil }
                let out = a.compactMap { if case .string(let s) = $0 { s } else { nil } }
                return out.count == a.count ? out : nil
            }
            guard let id = string("id"), let name = string("name"), let keys = strings("keys"), let on = strings("on") else {
                problems.append("line \(t.line): an action needs id, name, keys and on")
                continue
            }
            let several = if case .bool(let b)? = t["several"] { b } else { false }
            var action = KeyAction(id: id, name: name, defaults: [], doc: string("doc") ?? "", on: Set(on), several: several)
            let triggers = keys.compactMap { KeyTrigger($0) }.filter(action.takes)
            if triggers.count != keys.count { problems.append("line \(t.line): \(id) has a key that isn't one: \(keys)") }
            if !seen.insert(id).inserted { problems.append("line \(t.line): \(id) twice") }
            action = KeyAction(id: id, name: name, defaults: triggers, doc: action.doc, on: action.on, several: several)
            actions.append(action)
        }
        return (actions, problems)
    }

    func action(_ id: String) -> KeyAction? { byID[id] }

    /// This app's actions, in keys.toml's order.
    func actions(on platform: String = Keys.platform) -> [KeyAction] { actions.filter { $0.on.contains(platform) } }

    /// The groups of this app's actions, in keys.toml's order: new, channel, view, go, panels.
    func groups(on platform: String = Keys.platform) -> [(name: String, actions: [KeyAction])] {
        var out: [(name: String, actions: [KeyAction])] = []
        for a in actions(on: platform) {
            if let i = out.firstIndex(where: { $0.name == Self.groupName(a.group) }) { out[i].actions.append(a) }
            else { out.append((Self.groupName(a.group), [a])) }
        }
        return out
    }

    static func groupName(_ group: String) -> String {
        switch group {
        case "sidebar": "In the Sidebar"
        case "list": "In the Channel List"
        case "needs": "In Needs You"                         // its selected row's Mark Complete and Dismiss (MB-616)
        case "post": "On a Selected Post"
        case "pinned": "In Pinned"                           // its selected row's keys (MB-624)
        case "files": "A File Open Full Size"
        case "extensions": "In the Extensions Manager"
        case "trace": "In a Trace"
        case "workflows": "In Workflows"
        case "graph": "In a Workflow's Graph"              // the canvas in a workflow's editor (FLOW-12)
        case "instructions": "A Pane's Instructions"
        case "profile": "An Agent's Profile"                // its voice in calls (VOICE-8)
        case "voice": "In the Voice Picker"
        case "call": "In a Call"                             // a call pane's mute, hand and leave (VOICE-10)
        case "screen": "A Screen Pane"                      // a screen pane's Mac controlled from the app (EXT-60)
        case "form": "In a Credential Form"                  // an open form's values and Sign in yourself's Save (MB-926)
        default: group.prefix(1).uppercased() + group.dropFirst()
        }
    }

    /// An action's keys in force: yours, else its defaults.
    func keys(_ id: String) -> [KeyTrigger] { yours[id] ?? byID[id]?.defaults ?? [] }

    /// whether an action's keys are its defaults
    func isDefault(_ id: String) -> Bool { yours[id] == nil }

    /// The key a menu item shows and takes: the action's first that's one press (a menu can't take a
    /// sequence). None for a `several` one whose key a one-panel action has too: with one panel the other
    /// one's menu item has it.
    func shortcut(_ id: String, on platform: String = Keys.platform) -> KeyboardShortcut? { menuKey(id, on: platform)?.shortcut }

    func menuKey(_ id: String, on platform: String = Keys.platform) -> KeyStroke? {
        guard byID[id]?.place == nil, let first = keys(id).lazy.compactMap(\.single).first else { return nil }
        if byID[id]?.several == true, actions(on: platform).contains(where: {
            !$0.several && $0.place == nil && keys($0.id).contains { $0.single == first }
        }) { return nil }
        return first
    }

    /// An action's keys as shown: "⌃⌘= or ⌥⌘=", or "" for none.
    func label(_ id: String) -> String { keys(id).map(\.symbol).joined(separator: " or ") }

    /// The window's action `trigger` does here (a place's aren't): one of the `several` ones while `several`
    /// panels are open, else one that acts with any number.
    func action(for trigger: KeyTrigger, several: Bool, on platform: String = Keys.platform) -> KeyAction? {
        let here = actions(on: platform).filter { $0.place == nil && keys($0.id).contains(trigger) }
        return (several ? here.first(where: \.several) : nil) ?? here.first(where: { !$0.several })
    }

    /// The action of `place` (list, post, files) `trigger` does there.
    func action(for trigger: KeyTrigger, in place: String, on platform: String = Keys.platform) -> KeyAction? {
        actions(on: platform).first { $0.place == place && keys($0.id).contains(trigger) }
    }

    // MARK: presses, one after the other

    /// The presses so far of a key that has more, where ("window" or a place), and when the last came:
    /// shown while it waits (observed), dropped after a second.
    struct Pending: Equatable {
        let scope: String
        let steps: [KeyStroke]
        let at: Date
    }

    private(set) var pending: Pending?

    /// One press toward the keys of `scope`'s actions ("window": the window's, else a place's): `several`
    /// panels open lets the several-panels ones act (and they come first); in a terminal only keys that
    /// start with ⌘ are the window's, and keys you set yourself, as Ghostty's keybinds (James, channel 1018
    /// [7106]). A press that goes on a waiting sequence of the same scope is its next.
    func feed(_ stroke: KeyStroke, scope: String, several: Bool = false, terminal: Bool = false,
              on platform: String = Keys.platform, now: Date = Date()) -> KeyOutcome {
        let waiting = pending.flatMap { $0.scope == scope && now.timeIntervalSince($0.at) < Self.wait ? $0 : nil }
        let steps = (waiting?.steps ?? []) + [stroke]
        let here = actions(on: platform).filter { a in
            scope == "window" ? a.place == nil && (several || !a.several) : a.place == scope
        }
        var exact: KeyAction?, more = false
        for a in here {
            for key in keys(a.id) where !terminal || key.first.modifiers.contains(.cmd) || !a.defaults.contains(key) {
                if key.steps == steps, exact == nil || (a.several && exact?.several == false) { exact = a }
                if key.continues(steps) { more = true }
            }
        }
        if more {
            let p = Pending(scope: scope, steps: steps, at: now)
            pending = p
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.wait) { [weak self] in
                if self?.pending == p { self?.pending = nil }
            }
            return .hold
        }
        if let exact {
            pending = nil
            return .act(exact.id)
        }
        if waiting != nil {
            // a press that isn't the next of any drops the sequence: Esc only that, any other then does what
            // it does on its own (⌃W then a letter types the letter)
            pending = nil
            if stroke.key == "escape", stroke.modifiers.isEmpty { return .hold }
            return feed(stroke, scope: scope, several: several, terminal: terminal, on: platform, now: now)
        }
        return .pass                            // another scope's waiting sequence stays
    }

    /// Drops a waiting sequence (the app went to the back).
    func dropPending() { if pending != nil { pending = nil } }

    /// whether a sequence of `scope` is waiting for its next press now
    func waiting(in scope: String, now: Date = Date()) -> Bool {
        pending.map { $0.scope == scope && now.timeIntervalSince($0.at) < Self.wait } ?? false
    }

    #if os(macOS)
    /// What a place's view asks in its onKeyPress, for the key being pressed: its action there to do, a
    /// press spent on a sequence (.handled either way), or .pass (.ignored, so the list's own ↑↓ still work).
    func pressed(in place: String, _ event: NSEvent? = NSApp.currentEvent) -> KeyOutcome {
        guard let event, let stroke = KeyStroke(event: event) else { return .pass }
        return feed(stroke, scope: place)
    }
    #endif

    /// Takes yours from your settings: an `app.keys.*` that's a list of keys is the action's keys (one that
    /// isn't a key, or one it can't have, is left out); anything else, or no setting, is its defaults.
    func adopt(_ config: AppConfig?) {
        var got: [String: [KeyTrigger]] = [:]
        for a in actions {
            if let keys = Self.keys(config?.values[a.setting], for: a), keys != a.defaults { got[a.id] = keys }
        }
        guard got != yours else { return }
        yours = got
        // which keys the app has now, for "I set it and nothing happens" (channel 1018 [7133])
        let line = "KEYS yours: " + got.sorted { $0.key < $1.key }.map { "\($0.key) \($0.value.map(\.description))" }.joined(separator: ", ")
        Task { @MainActor in Perf.mark(line) }
    }

    /// The keys an action's setting gives it: a list's keys it can have, each once; nil if it isn't a list.
    static func keys(_ value: JSONValue?, for a: KeyAction) -> [KeyTrigger]? {
        guard case .array(let list)? = value else { return nil }
        var unique: [KeyTrigger] = []
        for t in list.compactMap({ $0.string.flatMap { KeyTrigger($0) } }) where a.takes(t) && !unique.contains(t) {
            unique.append(t)
        }
        return unique
    }

    /// What's wrong with the keys these settings give every action (keys.toml's, on either app, yours over
    /// the defaults), if two actions have one key or one's key starts another's ("g" and "g>g": the longer could
    /// never be pressed): but for one of the `several` ones and one that isn't, and for two places' (list.*,
    /// post.*, sidebar.*, files.*), which act at different times. Core's rule and wording, from before core
    /// stopped checking (James, channel 649 [7053]).
    func clash(_ values: [String: JSONValue]) -> String? {
        func kind(_ a: KeyAction) -> String { a.several ? "several" : a.place ?? "anywhere" }
        func share(_ x: String, _ y: String) -> Bool {
            Set([x, y]) == ["several", "anywhere"] || (x != y && Self.places.contains(x) && Self.places.contains(y))
        }
        var seen: [(key: KeyTrigger, action: KeyAction)] = []
        for a in actions {
            for k in Self.keys(values[a.setting], for: a) ?? a.defaults {
                if case let (j, other)? = seen.first(where: { j, other in
                    other.id != a.id && !share(kind(a), kind(other)) && (k.steps.starts(with: j.steps) || j.steps.starts(with: k.steps))
                }) {
                    if k == j {
                        return "\(k) would be the key of both \(other.id) and \(a.id): a key does one thing, so give one of them "
                            + "another (both can change at once)"
                    }
                    return "\(j) for \(other.id) and \(k) for \(a.id) would overlap: one starts the other, so the longer could "
                        + "never be pressed; give one of them another (both can change at once)"
                }
                seen.append((k, a))
            }
        }
        return nil
    }

    // MARK: lines to show

    /// A run of actions that differ only by the key they end in: shown as one line while their keys allow.
    struct Run {
        let what: String
        /// the actions, each with the key it ends in by name
        let members: [(id: String, key: String)]
        /// how the keys after the modifiers are said ("1–9", "and an arrow") and shown short ("1–9", "←→↑↓")
        let keys: String
        let short: String
        let joiner: String
    }

    static let runs: [String: Run] = {
        func digits(_ prefix: String, _ what: String) -> Run {
            Run(what: what, members: (1...9).map { ("\(prefix)\($0)", "\($0)") }, keys: "1–9", short: "1–9", joiner: "")
        }
        func arrows(_ prefix: String, _ what: String) -> Run {
            Run(what: what, members: ["left", "right", "up", "down"].map { ("\(prefix)\($0)", $0) }, keys: "and an arrow",
                short: "←→↑↓", joiner: " ")
        }
        let all = [digits("go.channel_", "Channels"), digits("panels.layout_", "Saved layouts"),
                   arrows("panels.focus_", "Move focus"), arrows("panels.resize_", "Resize"), arrows("panels.swap_", "Swap")]
        return Dictionary(uniqueKeysWithValues: all.map { ($0.members[0].id, $0) })
    }()

    /// A run's first keys' modifiers, when each is one press of the same modifiers and its own key: "⌥⌘";
    /// nil when they aren't.
    func modifiers(_ run: Run) -> String? { runLists(run).flatMap { sameKeys(run, $0, 0) } }

    /// A run's keys as one: "⌘1–9", "⌥⌘ and an arrow", "⌃⌘ and an arrow or ⌃W then < > - +"; nil when its
    /// members' keys aren't alike (then each is shown on its own).
    func label(_ run: Run) -> String? { parts(run)?.joined(separator: " or ") }

    /// A run's keys as one, each way of pressing them: ["⌥⌘ and an arrow", "⌃W then h l k j"], or short
    /// ["⌥⌘ ←→↑↓", "⌃W h l k j"]; nil when they aren't alike.
    func parts(_ run: Run, short: Bool = false) -> [String]? {
        guard let lists = runLists(run) else { return nil }
        var parts: [String] = []
        for i in lists[0].indices {
            if let mods = sameKeys(run, lists, i) { parts.append(mods + run.joiner + (short ? run.short : run.keys)) }
            else if let start = sameStart(lists, i, short: short) { parts.append(start) }
            else { return nil }
        }
        return parts
    }

    /// each member's keys, when they have as many each
    private func runLists(_ run: Run) -> [[KeyTrigger]]? {
        let lists = run.members.map { keys($0.id) }
        guard let n = lists.first?.count, n > 0, lists.allSatisfy({ $0.count == n }) else { return nil }
        return lists
    }

    /// "⌥⌘" when the members' keys at `i` are each one press, of the same modifiers and the member's own key
    private func sameKeys(_ run: Run, _ lists: [[KeyTrigger]], _ i: Int) -> String? {
        guard let mods = lists[0][i].single?.modifiers else { return nil }
        for (list, member) in zip(lists, run.members) {
            guard let s = list[i].single, s.modifiers == mods, s.key == member.key else { return nil }
        }
        return mods.symbols
    }

    /// "⌃W then h l k j" (short: "⌃W h l k j") when the members' keys at `i` are sequences alike but for
    /// their last presses
    private func sameStart(_ lists: [[KeyTrigger]], _ i: Int, short: Bool) -> String? {
        let keys = lists.map { $0[i] }
        let start = keys[0].steps.dropLast()
        guard !start.isEmpty, keys.allSatisfy({ $0.steps.count == start.count + 1 && $0.steps.dropLast() == start }) else { return nil }
        return start.map(\.symbol).joined(separator: " ") + (short ? " " : " then ")
            + keys.compactMap { $0.steps.last?.symbol }.joined(separator: " ")
    }

    /// An action's keys, short: "⌃⌘= ⌥⌘=", "" for none.
    func symbols(_ id: String) -> String { keys(id).map(\.symbol).joined(separator: " ") }

    /// A button's help: "Split right (⌘D)", or just what it does with no key.
    func hint(_ what: String, _ id: String) -> String {
        let keys = symbols(id)
        return keys.isEmpty ? what : "\(what) (\(keys))"
    }

    /// One line to show: the keys, each way of pressing them, and what they do.
    struct Line: Identifiable, Equatable {
        let id: String
        let keys: [String]
        let what: String
    }

    /// Lines for the actions of `group` here that have keys: one each, but a run of them (⌘1–9, the
    /// arrows) as one while it can be.
    func lines(_ group: String, on platform: String = Keys.platform) -> [Line] {
        let here = actions(on: platform).filter { $0.group == group }
        var out: [Line] = [], done: Set<String> = []
        for a in here where !done.contains(a.id) {
            if let run = Self.runs[a.id], let keys = parts(run, short: true) {
                out.append(Line(id: a.id, keys: keys, what: run.what))
                done.formUnion(run.members.map(\.id))
            } else if !keys(a.id).isEmpty {
                out.append(Line(id: a.id, keys: keys(a.id).map(\.symbol), what: a.name))
            }
        }
        return out
    }
}

extension PanelDirection {
    /// .left for "panels.focus_left": the way an action's id ends
    init?(action id: String) {
        switch id.split(separator: "_").last {
        case "left": self = .left
        case "right": self = .right
        case "up": self = .up
        case "down": self = .down
        default: return nil
        }
    }
}

extension View {
    /// The action's key in force as this menu item's (or button's) shortcut, following your settings.
    func keys(_ id: String) -> some View { keyboardShortcut(Keys.shared.shortcut(id)) }
}

extension AppModel {
    /// Sets an action's keys (nil: back to its defaults): shown at once, then saved. Keys that clash with
    /// another action's aren't sent (core stores them as they come), and what's wrong comes back, naming that
    /// one; so does what core says when it says no.
    func setKeys(_ id: String, _ keys: [KeyTrigger]?) async -> String? {
        let value: JSONValue = keys.map { .array($0.map { .string($0.description) }) } ?? .null
        return await setConfig(quiet: true) { config in
            var values = config.values
            values[Keys.prefix + id] = value
            if let clash = Keys.shared.clash(values) { throw ConfigRefused(message: clash) }
            return [Keys.prefix + id: value]
        }
    }
}

/// What a press while Settings › Keys records a key for an action does.
enum KeyRecord: Equatable {
    /// Esc on its own: recording stops and nothing changes (so Esc alone can't be recorded)
    case stop
    /// not one this action can have: why, and recording goes on
    case keep(String)
    /// the presses so far: a next one within a second makes a sequence
    case more([KeyStroke])
    /// the key recorded (three presses: no more can follow)
    case done(KeyTrigger)
    /// the action's keys with it
    case save([KeyTrigger])

    /// `stroke`: the press (nil: one the format hasn't), after `steps` already recorded.
    static func pressed(_ stroke: KeyStroke?, after steps: [KeyStroke], for action: KeyAction) -> KeyRecord {
        guard let stroke else { return .keep("That key can't be one: try a letter, a digit, an arrow or another named key") }
        if stroke.key == "escape", stroke.modifiers.isEmpty { return .stop }
        guard let key = KeyTrigger(steps + [stroke]) else { return .keep("A key is three presses at most") }
        if steps.isEmpty, !action.takes(key) { return .keep("Start it with ⌘, ⌥ or ⌃, or an F key: on its own it types") }
        return key.steps.count == KeyTrigger.longest ? .done(key) : .more(key.steps)
    }

    /// The action's keys with `key`: in place of them, or one more (`adding`, four at most).
    static func keys(_ key: KeyTrigger, adding: Bool, to keys: [KeyTrigger]) -> KeyRecord {
        guard adding else { return .save([key]) }
        if keys.contains(key) { return .save(keys) }
        if keys.count >= Keys.most { return .keep("An action takes \(Keys.most) keys at most") }
        return .save(keys + [key])
    }
}
