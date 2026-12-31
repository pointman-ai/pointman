import Foundation

// Your settings (MB-364, MB-367; docs/dev/config.md): dotted `app.*` keys kept in core, and in
// ~/.config/pointman/app.toml, with app.<group>.toml and app.<device>.toml over it for some devices ("Per
// device and per group"). Read with GetConfig as this device ends up with them, changed with UpdateConfig
// and the version read (409: another device saved first, and here's theirs) on the layer each value comes
// from, and followed by `config.updated`. Shared with the Mac.

struct AppConfig: Codable, Equatable {
    /// 0: nothing set yet
    var version = 0
    /// only the keys set for this device, in any of its files: core stores them as they come and fills in
    /// nothing, so each setting's default is its accessor's below, as settings/app.toml has it
    /// (AppSettingsTests checks they're the same)
    var values: [String: JSONValue] = [:]
    var updatedBy: String?
    /// this device's name, as in pane addresses and app.<device>.toml (nil: core didn't say)
    var device: String?
    /// the file each key in `values` comes from: app.toml, app.mobile.toml, app.work.toml, app.iphone.toml
    var from: [String: String] = [:]
    /// your own groups of devices, app.toml's [groups], in its order: a later one wins
    var groups: [Group] = []

    struct Group: Codable, Equatable {
        let name: String
        let devices: [String]
    }

    enum CodingKeys: String, CodingKey {
        case version, values, device, from, groups
        case updatedBy = "updated_by"
    }

    /// The settings as GetConfig and UpdateConfig answer them: who changed them last by handle, from `linked`.
    init(_ c: Components.Schemas.Config, linked: Linked) {
        self.init(version: Int(c.version ?? 0), values: (c.values?.additionalProperties ?? [:]).compactMapValues { BoardV1.plain($0) },
                  device: c.device.flatMap { $0.name ?? $0.id }, from: c.sources?.additionalProperties ?? [:],
                  groups: (c.groups ?? []).map { Group(name: $0.name ?? "", devices: ($0.devices ?? []).compactMap { $0.name ?? $0.id }) })
        updatedBy = linked.member(c.updatedBy)?.handle
    }

    init(version: Int = 0, values: [String: JSONValue] = [:], device: String? = nil, from: [String: String] = [:],
         groups: [Group] = []) {
        self.version = version
        self.values = values
        self.device = device
        self.from = from
        self.groups = groups
    }

    /// as core sends it, and as this device kept it before core said where values come from
    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        version = try c.decode(Int.self, forKey: .version)
        values = try c.decode([String: JSONValue].self, forKey: .values)
        updatedBy = try c.decodeIfPresent(String.self, forKey: .updatedBy)
        device = try c.decodeIfPresent(String.self, forKey: .device)
        from = try c.decodeIfPresent([String: String].self, forKey: .from) ?? [:]
        groups = try c.decodeIfPresent([Group].self, forKey: .groups) ?? []
    }

    /// The group's or device's file `key` comes from, as Settings shows it ("app.mobile.toml"); nil when
    /// it's app.toml's, or at its default.
    func file(_ key: String) -> String? {
        guard let f = from[key], Self.layer(of: f) != nil else { return nil }
        return f
    }

    /// The layer a change to `key` goes on, so it changes what this device sees: the one its value comes
    /// from ("mobile" for app.mobile.toml), or nil (every device) for app.toml's and one at its default. A
    /// setting each device keeps for itself (`ownLayer`) goes on this device's own, whatever it reads now.
    func layer(_ key: String) -> String? {
        Self.ownLayer.contains(key) ? device : from[key].flatMap(Self.layer(of:))
    }

    /// Settings a change to goes on this device's own layer (app.<device>.toml), so the others keep theirs.
    static let ownLayer: Set<String> = [macNodeKey, macUpdatesKey]

    /// "work" for app.work.toml; nil for app.toml or a name that isn't a file's
    static func layer(of file: String) -> String? {
        guard file.hasPrefix("app."), file.hasSuffix(".toml") else { return nil }
        let on = file.dropFirst("app.".count).dropLast(".toml".count)
        return on.isEmpty || on.contains(".") ? nil : String(on)
    }

    static let agentsKey = "app.panes.agents"
    static let blockedKey = "app.panes.blocked"
    static let onExitKey = "app.panes.terminal.on_exit"
    static let barKey = "app.panes.bar"

    /// agents may open, move and close your panes
    var panesAgents: Bool { values[Self.agentsKey]?.bool ?? true }
    /// handles of agents that may not, even then
    var panesBlocked: [String] {
        guard case .array(let list)? = values[Self.blockedKey] else { return [] }
        return list.compactMap(\.string)
    }

    /// What a terminal pane does when its shell exits or its agent's session ends.
    enum OnExit: String {
        /// the pane closes
        case close
        /// it goes back to Open a terminal, with no line to open the same one again
        case retry
    }

    var terminalOnExit: OnExit { values[Self.onExitKey]?.string.flatMap(OnExit.init) ?? .close }

    /// A pane's bar, its title and buttons, with several panes on screen (James, 4841 [5719], [5724]).
    enum Bar: String {
        /// on top, the pane under it
        case always
        /// over the pane's top while the pointer's in it (on a touch screen, the focused pane's)
        case hover
        /// none: the keys split, move and close
        case hidden
    }

    var panesBar: Bar { values[Self.barKey]?.string.flatMap(Bar.init) ?? .hover }

    static let linksKey = "app.links.open"

    /// Where a web link you tap opens (James, channel 5404 [7152]).
    enum LinksOpen: String {
        /// in the app: a page panel beside the channel, on the iPhone over it
        case pane
        /// in your default browser
        case browser
    }

    var linksOpen: LinksOpen { values[Self.linksKey]?.string.flatMap(LinksOpen.init) ?? .pane }

    // How see-through panes are, and whose colours a terminal has (James, channel 5827 [6494]).
    static let opacityKey = "app.panes.opacity"
    static let terminalOpacityKey = "app.panes.terminal.opacity"
    static let terminalThemeKey = "app.panes.terminal.theme"
    /// How much a movie behind the window blurs, 0 to 1 (Next's ambient backdrop; this app shows none).
    static let blurKey = "app.panes.blur"
    /// a terminal in the colours of the theme showing
    static let automaticTerminal = "auto"
    /// the most see-through a pane goes, so it's never gone
    static let leastOpacity = 0.1

    /// Every pane's own background, 0.1 to 1 (1: as it's always been): the theme's backdrop shows through
    /// it, and what's in the pane stays solid.
    var panesOpacity: Double { Self.opacity(values[Self.opacityKey]) }
    /// A terminal's background, 0.1 to 1: the sky shows behind its text.
    var terminalOpacity: Double { Self.opacity(values[Self.terminalOpacityKey]) }
    /// Pane blur, 0 (sharp, unless set) to 1.
    var panesBlur: Double {
        guard let v = values[Self.blurKey]?.double, v.isFinite else { return 0 }
        return min(1, max(0, v))
    }
    /// "auto" (the theme showing's terminal colours), or the id of the theme whose colours it has.
    var terminalTheme: String {
        guard let id = values[Self.terminalThemeKey]?.string, !id.isEmpty else { return Self.automaticTerminal }
        return id
    }

    /// Vim keys in the Mac's reply box (James, channel 649 [6925]): off unless set.
    static let vimKey = "app.compose.vim"
    var composeVim: Bool { values[Self.vimKey]?.bool ?? false }

    /// This Mac's node (James, channel 1018 [13711]): on unless set off, and turned off for one Mac on its own
    /// layer (`ownLayer`). The Mac turns it on at launch; iPad and iPhone run none.
    static let macNodeKey = "app.mac.node"
    var macNode: Bool { values[Self.macNodeKey]?.bool ?? true }

    /// The Mac app checking for a newer build of the download by itself (MB-548): on unless set off, for one Mac on
    /// its own layer (`ownLayer`). Check for Updates… asks either way.
    static let macUpdatesKey = "app.mac.updates"
    var macUpdates: Bool { values[Self.macUpdatesKey]?.bool ?? true }

    /// Agents' posts shown as they write them (MB-1206), which only Pointman Next on the Mac shows: on unless set off.
    static let livePostsKey = "app.posts.live"
    var livePosts: Bool { values[Self.livePostsKey]?.bool ?? true }
    /// the Mac app's bar of keys at the bottom of its window (MB-1242): the Mac's only, listed here as every setting is
    static let keyboardHintsKey = "app.keyboard_hints"
    var keyboardHints: Bool { values[Self.keyboardHintsKey]?.bool ?? true }

    private static func opacity(_ value: JSONValue?) -> Double {
        guard let v = value?.double, v.isFinite else { return 1 }
        return min(1, max(leastOpacity, v))
    }

    // The background fading to black toward the window's edges, for VR and AR glasses (James, channel 649 [6942]).
    static let vignetteKey = "app.vignette"

    /// How strongly the background darkens toward the window's edges, 0 (off, as it's always been) to 1
    /// (black at the edges). Panels, cards and text stay as they are.
    var vignette: Double {
        guard let v = values[Self.vignetteKey]?.double, v.isFinite else { return 0 }
        return min(1, max(0, v))
    }

    /// Today's sections in your order (docs/dev/today.md): core's (`rings`, `needs_you`, `todos`, `done`) and
    /// extensions' (`ext:<extension>/<id>`). One not listed isn't shown; each once, in the order written.
    static let todayKey = "app.today.sections"
    var todaySections: [String] {
        guard case .array(let list)? = values[Self.todayKey] else { return TodayPage.defaultOrder }
        var seen = Set<String>()
        return list.compactMap(\.string).filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    /// Every setting read above and what it reads as (with nothing set: its default). settings/app.toml lists
    /// the same ones with the same defaults and ranges (AppSettingsTests): a new setting goes in all three.
    static let reads: [String: @Sendable (AppConfig) -> JSONValue] = [
        agentsKey: { .bool($0.panesAgents) },
        blockedKey: { .array($0.panesBlocked.map(JSONValue.string)) },
        onExitKey: { .string($0.terminalOnExit.rawValue) },
        barKey: { .string($0.panesBar.rawValue) },
        linksKey: { .string($0.linksOpen.rawValue) },
        opacityKey: { .number($0.panesOpacity) },
        blurKey: { .number($0.panesBlur) },
        terminalOpacityKey: { .number($0.terminalOpacity) },
        terminalThemeKey: { .string($0.terminalTheme) },
        vignetteKey: { .number($0.vignette) },
        vimKey: { .bool($0.composeVim) },
        macNodeKey: { .bool($0.macNode) },
        macUpdatesKey: { .bool($0.macUpdates) },
        livePostsKey: { .bool($0.livePosts) },
        keyboardHintsKey: { .bool($0.keyboardHints) },
        todayKey: { .array($0.todaySections.map(JSONValue.string)) },
        SidebarLayout.itemsKey: { .array($0.sidebar.itemsList) },
        SidebarLayout.foldedKey: { .array($0.sidebar.foldedList) },
        PhoneTabs.key: { .array(PhoneTabs($0).list) },
    ]
}

/// A change the app won't send, and why (a key another action has: Keys.clash).
struct ConfigRefused: Error {
    let message: String
}

extension AppModel {
    /// Your settings, read once a board is paired and again every 10 minutes or after a gap in events;
    /// `config.updated` keeps them current in between.
    func refreshConfig(force: Bool = false) async {
        guard let api else { return }
        if !force, config != nil, let asked = configAskedAt, Date().timeIntervalSince(asked) < 600 { return }
        configAskedAt = Date()
        guard let c = try? await api.config() else { return }
        adoptConfig(c)
    }

    /// Core's settings, unless this app already has a newer version.
    func adoptConfig(_ c: AppConfig) {
        if c.version >= (config?.version ?? -1), c != config { config = c }
    }

    /// Changes some settings: shown at once, then saved with the version they were read at, each key on the
    /// layer its value comes from (AppConfig.layer), so it changes what this device sees. `change` says what
    /// to send given the settings as they are, so a 409 (another device saved first) sends it again on top of
    /// theirs. `.null` takes a key off its layer: back to its default, or to what a file under it says. Put
    /// back if core says no, and what it said comes back: core's own message as it is (`quiet`: not in the
    /// notice too, the caller shows it). `change` throwing ConfigRefused (given the settings it would go on)
    /// sends nothing, and its message comes back the same way.
    @discardableResult
    func setConfig(quiet: Bool = false, _ change: @escaping (AppConfig) throws -> [String: JSONValue]) async -> String? {
        guard let api else { return nil }
        let before = config
        var base = config ?? AppConfig()
        tries: for _ in 0..<3 {
            let values: [String: JSONValue]
            do { values = try change(base) } catch {
                // nothing shown or sent: the settings stay as they are (theirs, after a 409)
                let said = (error as? ConfigRefused)?.message ?? LoadFailure(error).message
                if !quiet { notice = "Couldn't save that: \(said)" }
                return said
            }
            var shown = base
            for (k, v) in values {
                shown.values[k] = v
                if v == .null { shown.from[k] = nil }
            }
            config = shown
            // one PUT per layer (core takes one `on` each), every device's first; each with the version the last left
            let layers = Dictionary(grouping: values.keys, by: base.layer)
                .sorted { ($0.key == nil ? 0 : 1, $0.key ?? "") < ($1.key == nil ? 0 : 1, $1.key ?? "") }
            var saved: AppConfig?
            do {
                for (on, keys) in layers {
                    switch try await api.saveConfig(values.filter { keys.contains($0.key) }, version: saved?.version ?? base.version, on: on) {
                    case .saved(let now):
                        saved = now
                    case .newer(let current):
                        adoptConfig(current)
                        base = current
                        continue tries
                    }
                }
                if let saved { adoptConfig(saved) }
                return nil
            } catch {
                // a layer core took before this one stays taken
                if let saved { adoptConfig(saved) } else { config = before }
                let said = if case APIError.http(_, let message) = error, !message.isEmpty { message } else { LoadFailure(error).message }
                if !quiet { notice = "Couldn't save that: \(said)" }
                return said
            }
        }
        config = before
        return "Another device kept saving first: try again"
    }
}
