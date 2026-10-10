import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#endif

// Your keys (James, thread 5827 [6735], [6746]): every action the apps' keys do is in keys/keys.toml (a
// folder in the app, as themes/ is), with its keys by default. Yours lie over those: the setting
// `app.keys.<id>`, a list of keys ([]: none), kept in core with your other settings and followed on
// `config.updated`. A menu item takes an action's first key; on the Mac the key monitor (PanelKeys) takes
// the rest, and the `several` actions' keys while two or more panels are open. A place's keys (list.*,
// post.*, files.*) are its view's alone: it asks `pressed(in:)`. Shared with the Mac.

/// One key: its modifiers, then the key itself, as keys.toml writes it ("opt+cmd+up").
struct KeyTrigger: Hashable, CustomStringConvertible {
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

    /// nil unless `key` is a key
    init?(_ modifiers: Modifiers, _ key: String) {
        guard Self.isKey(key) else { return nil }
        self.modifiers = modifiers
        self.key = key
    }

    /// with ctrl, opt or cmd, as every key but a place's must be (shift on its own types a capital)
    var isCommand: Bool { !modifiers.isDisjoint(with: [.ctrl, .opt, .cmd]) }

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

    /// as core stores it: ctrl, opt, shift, cmd, then the key
    var description: String { (Modifiers.all.filter { modifiers.contains($0.0) }.map(\.1) + [key]).joined(separator: "+") }

    /// as menus show it: ⌥⌘↑
    var symbol: String { modifiers.symbols + Self.keySymbol(key) }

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
        default: key.uppercased()        // D, 1, F1, =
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
            if key.count > 1, let n = Int(key.dropFirst()), let f = Unicode.Scalar(0xF703 + n) { KeyEquivalent(Character(f)) }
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

    /// the id's first part: new, thread, view, go, focus, list, post, files, panels
    var group: String { String(id.prefix { $0 != "." }) }

    /// the place whose view alone takes its keys: list (the thread list), post (a selected post), files (a
    /// file open full size); nil for the window's keys
    var place: String? { Keys.places.contains(group) ? group : nil }

    /// whether it can have this key: a place's any, the window's only with ctrl, opt or cmd
    func takes(_ key: KeyTrigger) -> Bool { place != nil || key.isCommand }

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

    /// the most keys an action takes (core's limit too)
    static let most = 4
    /// the places whose keys only their views take
    static let places: Set<String> = ["list", "post", "files"]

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
        do { root = try TOML.parse(text) } catch { return ([], ["\(error)"]) }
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
            let triggers = keys.compactMap(KeyTrigger.init).filter(action.takes)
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

    /// The groups of this app's actions, in keys.toml's order: new, thread, view, go, panels.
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
        case "list": "In the Thread List"
        case "post": "On a Selected Post"
        case "files": "A File Open Full Size"
        default: group.prefix(1).uppercased() + group.dropFirst()
        }
    }

    /// An action's keys in force: yours, else its defaults.
    func keys(_ id: String) -> [KeyTrigger] { yours[id] ?? byID[id]?.defaults ?? [] }

    /// whether an action's keys are its defaults
    func isDefault(_ id: String) -> Bool { yours[id] == nil }

    /// The key a menu item shows and takes: the action's first. None for a `several` one whose first key
    /// a one-panel action has too: that key is the monitor's alone, so with one panel the other one's menu
    /// item has it.
    func shortcut(_ id: String) -> KeyboardShortcut? {
        guard let first = keys(id).first, byID[id]?.place == nil else { return nil }
        if byID[id]?.several == true,
           actions(on: Keys.platform).contains(where: { !$0.several && $0.place == nil && keys($0.id).contains(first) }) {
            return nil
        }
        return first.shortcut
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

    #if os(macOS)
    /// What a place's view asks in its onKeyPress: the id of its action the key being pressed does, if any
    /// (nil: let the key go on, so the list's own ↑↓ still work).
    func pressed(in place: String, _ event: NSEvent? = NSApp.currentEvent) -> String? {
        guard let event, let trigger = KeyTrigger(event: event) else { return nil }
        return action(for: trigger, in: place)?.id
    }
    #endif

    /// Takes yours from your settings: an `app.keys.*` that's a list of keys is the action's keys (one that
    /// isn't a key, or one it can't have, is left out); anything else, or no setting, is its defaults.
    func adopt(_ config: AppConfig?) {
        var got: [String: [KeyTrigger]] = [:]
        for a in actions {
            guard case .array(let list)? = config?.values[a.setting] else { continue }
            let triggers = list.compactMap { $0.string.flatMap(KeyTrigger.init) }.filter(a.takes)
            var unique: [KeyTrigger] = []
            for t in triggers where !unique.contains(t) { unique.append(t) }
            if unique != a.defaults { got[a.id] = unique }
        }
        if got != yours { yours = got }
    }

    // MARK: lines to show

    /// A run of actions that differ only by the key they end in: shown as one line while their keys allow.
    struct Run {
        let what: String
        /// the actions, each with the key it ends in by name
        let members: [(id: String, key: String)]
        /// how the keys after the modifiers are shown: "1–9", "an arrow"
        let keys: String
        let joiner: String
    }

    static let runs: [String: Run] = {
        func digits(_ prefix: String, _ what: String) -> Run {
            Run(what: what, members: (1...9).map { ("\(prefix)\($0)", "\($0)") }, keys: "1–9", joiner: "")
        }
        func arrows(_ prefix: String, _ what: String) -> Run {
            Run(what: what, members: ["left", "right", "up", "down"].map { ("\(prefix)\($0)", $0) }, keys: "and an arrow", joiner: " ")
        }
        let all = [digits("go.channel_", "Channels"), digits("panels.layout_", "Saved layouts"),
                   arrows("panels.focus_", "Move focus"), arrows("panels.resize_", "Resize"), arrows("panels.swap_", "Swap")]
        return Dictionary(uniqueKeysWithValues: all.map { ($0.members[0].id, $0) })
    }()

    /// A run's modifiers, when its members' keys are the same modifiers each with its own key: "⌥⌘", or
    /// "⌃⌘ or ⌥⇧⌘" when each has two; nil when they aren't (then each is shown on its own).
    func modifiers(_ run: Run) -> String? {
        let lists = run.members.map { keys($0.id) }
        guard let n = lists.first?.count, n > 0, lists.allSatisfy({ $0.count == n }) else { return nil }
        var mods: [String] = []
        for i in 0..<n {
            let m = lists[0][i].modifiers
            for (list, member) in zip(lists, run.members) where list[i].modifiers != m || list[i].key != member.key { return nil }
            mods.append(m.symbols)
        }
        return mods.joined(separator: " or ")
    }

    /// A run's keys as one: "⌘1–9", "⌥⌘ and an arrow", "⌃⌘ or ⌥⇧⌘ and an arrow"; nil when they aren't.
    func label(_ run: Run) -> String? { modifiers(run).map { $0 + run.joiner + run.keys } }

    /// An action's keys, short: "⌃⌘= ⌥⌘=", "" for none.
    func symbols(_ id: String) -> String { keys(id).map(\.symbol).joined(separator: " ") }

    /// A button's help: "Split right (⌘D)", or just what it does with no key.
    func hint(_ what: String, _ id: String) -> String {
        let keys = symbols(id)
        return keys.isEmpty ? what : "\(what) (\(keys))"
    }

    /// One line to show: the keys, and what they do.
    struct Line: Identifiable, Equatable {
        let id: String
        let keys: String
        let what: String
    }

    /// Lines for the actions of `group` here that have keys: one each, but a run of them (⌘1–9, the
    /// arrows) as one while it can be.
    func lines(_ group: String, on platform: String = Keys.platform) -> [Line] {
        let here = actions(on: platform).filter { $0.group == group }
        var out: [Line] = [], done: Set<String> = []
        for a in here where !done.contains(a.id) {
            if let run = Self.runs[a.id], let keys = label(run) {
                out.append(Line(id: a.id, keys: keys, what: run.what))
                done.formUnion(run.members.map(\.id))
            } else if !keys(a.id).isEmpty {
                out.append(Line(id: a.id, keys: label(a.id), what: a.name))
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
    /// Sets an action's keys (nil: back to its defaults): shown at once, then saved. What core says when it
    /// says no (a key another action has: its message names that one) comes back as it is.
    func setKeys(_ id: String, _ keys: [KeyTrigger]?) async -> String? {
        let value: JSONValue = keys.map { .array($0.map { .string($0.description) }) } ?? .null
        return await setConfig(quiet: true) { _ in [Keys.prefix + id: value] }
    }
}

/// What a key pressed while Settings › Keys records one for an action does.
enum KeyRecord: Equatable {
    /// Esc on its own: recording stops and nothing changes (so Esc alone can't be recorded)
    case stop
    /// not a key this action can have: why, and recording goes on
    case keep(String)
    /// the action's keys now
    case save([KeyTrigger])

    /// `trigger`: the key pressed (nil: one the format hasn't); `adding`: one more key, else in place of its keys.
    static func pressed(_ trigger: KeyTrigger?, for action: KeyAction, keys: [KeyTrigger], adding: Bool) -> KeyRecord {
        guard let trigger else { return .keep("That key can't be one: try a letter, a digit, an arrow or another named key") }
        if trigger.key == "escape", trigger.modifiers.isEmpty { return .stop }
        guard action.takes(trigger) else { return .keep("Hold ⌘, ⌥ or ⌃ with it: on its own it types") }
        guard adding else { return .save([trigger]) }
        if keys.contains(trigger) { return .save(keys) }
        if keys.count >= Keys.most { return .keep("An action takes \(Keys.most) keys at most") }
        return .save(keys + [trigger])
    }
}
