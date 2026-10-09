import Foundation

// Your settings (MB-364, MB-367; docs/dev/config.md): dotted `app.*` keys kept in core, so they're the
// same on each of your devices and in ~/.config/pointman/app.toml. Read with GET /v1/me/config, changed
// with PUT and the version read (409: another device saved first, and here's theirs), and followed by
// `config.updated`. Shared with the Mac.

struct AppConfig: Codable, Equatable {
    /// 0: nothing set yet
    var version = 0
    /// every key, core's defaults filled in where you set none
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
    /// again on top of theirs. `.null` puts a key back to its default. Put back if core says no.
    func setConfig(_ change: @escaping (AppConfig) -> [String: JSONValue]) async {
        guard let api else { return }
        let before = config
        var base = config ?? AppConfig()
        for _ in 0..<3 {
            let values = change(base)
            var shown = base
            for (k, v) in values { shown.values[k] = v }
            config = shown
            do {
                switch try await api.saveConfig(values, version: base.version) {
                case .saved(let saved):
                    adoptConfig(saved)
                    return
                case .newer(let current):
                    adoptConfig(current)
                    base = current
                }
            } catch {
                config = before
                notice = "Couldn't save that: \(LoadFailure(error).message)"
                return
            }
        }
        config = before
    }
}
