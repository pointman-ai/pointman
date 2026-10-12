import Foundation

// Your settings (MB-364, MB-367; docs/dev/config.md): dotted `app.*` keys kept in core, so they're the
// same on each of your devices and in ~/.config/pointman/app.toml. Read with GET /v1/me/config, changed
// with PUT and the version read (409: another device saved first, and here's theirs), and followed by
// `config.updated`. Shared with the Mac.

struct AppConfig: Codable, Equatable {
    /// 0: nothing set yet
    var version = 0
    /// only the keys you've set: core stores them as they come and fills in nothing, so each setting's default
    /// is its accessor's below, as settings/app.toml has it (AppSettingsTests checks they're the same)
    var values: [String: JSONValue] = [:]
    var updatedBy: String?

    enum CodingKeys: String, CodingKey {
        case version, values
        case updatedBy = "updated_by"
    }

    /// The settings on a `config.updated` event, as the generated client has them.
    init?(core: Components.Schemas.ConfigOut) {
        guard let data = try? JSONEncoder().encode(core), let c = try? JSONDecoder().decode(AppConfig.self, from: data) else { return nil }
        self = c
    }

    init(version: Int = 0, values: [String: JSONValue] = [:]) {
        self.version = version
        self.values = values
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

    /// Where a web link you tap opens (James, thread 5404 [7152]).
    enum LinksOpen: String {
        /// in the app: a page panel beside the thread (GitHub's in its own pane), on the iPhone over it
        case pane
        /// in your default browser
        case browser
    }

    var linksOpen: LinksOpen { values[Self.linksKey]?.string.flatMap(LinksOpen.init) ?? .pane }

    // How see-through panes are, and whose colours a terminal has (James, thread 5827 [6494]).
    static let opacityKey = "app.panes.opacity"
    static let terminalOpacityKey = "app.panes.terminal.opacity"
    static let terminalThemeKey = "app.panes.terminal.theme"
    /// a terminal in the colours of the theme showing
    static let automaticTerminal = "auto"
    /// the most see-through a pane goes, so it's never gone
    static let leastOpacity = 0.1

    /// Every pane's own background, 0.1 to 1 (1: as it's always been): the theme's backdrop shows through
    /// it, and what's in the pane stays solid.
    var panesOpacity: Double { Self.opacity(values[Self.opacityKey]) }
    /// A terminal's background, 0.1 to 1: the sky shows behind its text.
    var terminalOpacity: Double { Self.opacity(values[Self.terminalOpacityKey]) }
    /// "auto" (the theme showing's terminal colours), or the id of the theme whose colours it has.
    var terminalTheme: String {
        guard let id = values[Self.terminalThemeKey]?.string, !id.isEmpty else { return Self.automaticTerminal }
        return id
    }

    /// Vim keys in the Mac's reply box (James, thread 649 [6925]): off unless set.
    static let vimKey = "app.compose.vim"
    var composeVim: Bool { values[Self.vimKey]?.bool ?? false }

    private static func opacity(_ value: JSONValue?) -> Double {
        guard let v = value?.double, v.isFinite else { return 1 }
        return min(1, max(leastOpacity, v))
    }

    // The background fading to black toward the window's edges, for VR and AR glasses (James, thread 649 [6942]).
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
        terminalOpacityKey: { .number($0.terminalOpacity) },
        terminalThemeKey: { .string($0.terminalTheme) },
        vignetteKey: { .number($0.vignette) },
        vimKey: { .bool($0.composeVim) },
        todayKey: { .array($0.todaySections.map(JSONValue.string)) },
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

    /// Changes some settings: shown at once, then saved with the version they were read at. `change`
    /// says what to send given the settings as they are, so a 409 (another device saved first) sends it
    /// again on top of theirs. `.null` puts a key back to its default. Put back if core says no, and what it
    /// said comes back: core's own message as it is (`quiet`: not in the notice too, the caller shows it).
    /// `change` throwing ConfigRefused (given the settings it would go on) sends nothing, and its message
    /// comes back the same way.
    @discardableResult
    func setConfig(quiet: Bool = false, _ change: @escaping (AppConfig) throws -> [String: JSONValue]) async -> String? {
        guard let api else { return nil }
        let before = config
        var base = config ?? AppConfig()
        for _ in 0..<3 {
            let values: [String: JSONValue]
            do { values = try change(base) } catch {
                // nothing shown or sent: the settings stay as they are (theirs, after a 409)
                let said = (error as? ConfigRefused)?.message ?? "\(error)"
                if !quiet { notice = "Couldn't save that: \(said)" }
                return said
            }
            var shown = base
            for (k, v) in values { shown.values[k] = v }
            config = shown
            do {
                switch try await api.saveConfig(values, version: base.version) {
                case .saved(let saved):
                    adoptConfig(saved)
                    return nil
                case .newer(let current):
                    adoptConfig(current)
                    base = current
                }
            } catch {
                config = before
                let said = if case APIError.http(_, let message) = error, !message.isEmpty { message } else { LoadFailure(error).message }
                if !quiet { notice = "Couldn't save that: \(said)" }
                return said
            }
        }
        config = before
        return "Another device kept saving first: try again"
    }
}
