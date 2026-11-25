import SwiftUI
#if os(iOS)
import UIKit
#endif

// Settings' pages (James, channel 649 [9157]: "massively improve the settings tab and structure"; the proposal,
// [9171]–[9173], and loupe's picks, [9176]): an account card and the pages, the same names in the same order on
// the Mac (a sidebar, as System Settings) and on the iPhone and iPad (a list, most used first). Each setting is
// an item on one page, with words to find it by: the search on both, and its row's stop on the Mac. MCP servers
// are among the extensions (channel 10562 [10780]), with their form in place of the list on the Mac.

enum SettingsPage: String, CaseIterable, Identifiable, Hashable {
    case account, general, appearance, keys, terminals, agents, machines, security, advanced

    var id: String { rawValue }

    var title: String {
        switch self {
        case .account: "Account & devices"
        case .general: "General"
        case .appearance: "Appearance"
        case .keys: "Keys"
        case .terminals: "Terminals"
        case .agents: "Agents & Extensions"
        case .machines: "Machines"
        case .security: "Privacy & Security"
        case .advanced: "Advanced"
        }
    }

    var symbol: String {
        switch self {
        case .account: "person.crop.circle"
        case .general: "gearshape"
        case .appearance: "circle.lefthalf.filled"
        case .keys: "keyboard"
        case .terminals: "apple.terminal"
        case .agents: "puzzlepiece.extension"
        case .machines: "desktopcomputer"
        case .security: "lock"
        case .advanced: "slider.horizontal.3"
        }
    }

    /// The sidebar's and the list's groups, after the account card: what you change, what runs, the rest.
    static let groups: [[SettingsPage]] = [[.general, .appearance, .keys], [.terminals, .agents, .machines, .security], [.advanced]]

    /// Whether this device shows the page: Keys needs a keyboard's keys (the Mac, and the iPad's hardware one).
    var shown: Bool {
        guard self == .keys else { return true }
        #if os(iOS)
        return UIDevice.current.userInterfaceIdiom == .pad
        #else
        return true
        #endif
    }

    /// The pages this device shows, in order: the account's first.
    static var all: [SettingsPage] { [.account] + groups.flatMap { $0 }.filter(\.shown) }

    /// The page for a link's path (`messageboard://settings/<page>`), by its id or a word of its title.
    init?(path: String) {
        let p = path.lowercased()
        if let page = SettingsPage(rawValue: p) { self = page; return }
        switch p {
        case "devices", "profile", "pair": self = .account
        case "machines", "keep-awake", "awake": self = .machines
        case "privacy", "vault": self = .security
        case "extensions": self = .agents
        case "notifications": self = .general
        default: return nil
        }
    }
}

/// One setting (or one list of them), the page it's on, and the words that find it.
struct SettingsItem: Identifiable, Hashable {
    /// its row's stop and search id: `<page>.<name>`
    let id: String
    let title: String
    let page: SettingsPage
    /// more words to find it by: what it's also called, its app.toml key
    let words: String
    var macOnly = false

    var shown: Bool {
        guard page.shown else { return false }
        #if os(iOS)
        return !macOnly
        #else
        return id != SettingsItem.thisMac.id || ThisMacNode.inThisBuild     // drawn only by a build with the node
        #endif
    }
}

extension SettingsItem {
    static let photo = SettingsItem(id: "account.photo", title: "Profile picture", page: .account, words: "photo avatar picture image face name handle")
    static let board = SettingsItem(id: "account.board", title: "Board", page: .account, words: "server address url signed in")
    static let pair = SettingsItem(id: "account.pair", title: "Pair a Device", page: .account, words: "qr code pairing phone ipad add connect")
    static let thisDevice = SettingsItem(id: "account.this-device", title: "This device", page: .account, words: "fingerprint key secure enclave")
    static let devices = SettingsItem(id: "account.devices", title: "Devices", page: .account, words: "let in remove trust iphone ipad mac")
    static let signIns = SettingsItem(id: "account.sign-ins", title: "Apps signed in as you", page: .account, words: "sign-ins tokens cli pointman sign out lost phone")
    static let signOut = SettingsItem(id: "account.sign-out", title: "Sign Out", page: .account, words: "disconnect unpair log out leave different server")

    static let links = SettingsItem(id: "general.links", title: "Open web links in", page: .general, words: "browser pane safari app.links.open")
    static let today = SettingsItem(id: "general.today", title: "Today's sections", page: .general, words: "today rings needs you todos done order edit app.today.sections")
    static let notifications = SettingsItem(id: "general.notifications", title: "Notifications", page: .general, words: "banners alerts mentions dms replies badge")
    static let sharePanes = SettingsItem(id: "general.share-panes", title: "Share panes with my other devices", page: .general, words: "panes same sync devices layout")
    static let zoom = SettingsItem(id: "general.zoom", title: "Zoom", page: .general, words: "size bigger smaller actual size text scale", macOnly: true)
    static let updates = SettingsItem(id: "general.updates", title: "Updates", page: .general, words: "update check new download restart automatically app.mac.updates", macOnly: true)

    static let theme = SettingsItem(id: "appearance.theme", title: "Theme", page: .appearance, words: "look automatic dark light colours colors night day dusk aurora")
    static let background = SettingsItem(id: "appearance.background", title: "Background", page: .appearance, words: "scene sky backdrop lattice")
    static let motion = SettingsItem(id: "appearance.motion", title: "Motion", page: .appearance, words: "animation moving reduce battery")
    static let vignette = SettingsItem(id: "appearance.vignette", title: "Vignette", page: .appearance, words: "edges dark glasses vr ar app.vignette")
    static let paneBar = SettingsItem(id: "appearance.pane-bar", title: "Pane bar", page: .appearance, words: "panes title buttons hover hidden app.panes.bar")
    static let paneOpacity = SettingsItem(id: "appearance.pane-opacity", title: "Pane opacity", page: .appearance, words: "transparent see-through glass app.panes.opacity")

    static let vim = SettingsItem(id: "keys.vim", title: "Vim keys in the reply box", page: .keys, words: "vim normal mode reply composer app.compose.vim", macOnly: true)
    static let shortcuts = SettingsItem(id: "keys.actions", title: "Keyboard shortcuts", page: .keys, words: "keys bindings shortcuts rebind hotkeys app.keys")

    static let terminalApp = SettingsItem(id: "terminals.app", title: "Open terminals in", page: .terminals, words: "ghostty iterm wezterm kitty terminal app attach", macOnly: true)
    static let onExit = SettingsItem(id: "terminals.on-exit", title: "When a terminal ends", page: .terminals, words: "exit close retry app.panes.terminal.on_exit")
    static let terminalTheme = SettingsItem(id: "terminals.theme", title: "Terminal theme", page: .terminals, words: "colours colors terminal app.panes.terminal.theme")
    static let terminalOpacity = SettingsItem(id: "terminals.opacity", title: "Terminal opacity", page: .terminals, words: "transparent see-through app.panes.terminal.opacity")

    static let thisMac = SettingsItem(id: "agents.this-mac", title: "Agents on this Mac", page: .agents, words: "node this mac login items background run agents here machine launch at login app.mac.node", macOnly: true)
    static let agentPanes = SettingsItem(id: "agents.panes", title: "Let agents arrange my panes", page: .agents, words: "agents panes open move close permission app.panes.agents app.panes.blocked block")
    static let extensions = SettingsItem(id: "agents.extensions", title: "Extensions", page: .agents, words: "integrations plugins mcp servers tools connectors github linear notion oauth sign in headers secrets machines nodes add remove edit accounts")
    static let addMcpServer = SettingsItem(id: "agents.mcp-add", title: "Add MCP Server", page: .agents, words: "mcp server new url command stdio http connect")
    static let browseExtensions = SettingsItem(id: "agents.browse-extensions", title: "Browse Extensions", page: .agents, words: "marketplace store find search install update new extensions plugins official verified community")

    static let machines = SettingsItem(id: "machines.list", title: "Keep awake", page: .machines, words: "machines awake sleep session schedule battery display lid node.toml keep_awake caffeinate")
    static let machineKeys = SettingsItem(id: "security.machines", title: "Machine keys", page: .security, words: "machines approve fingerprint nodes keys secrets")
    static let vault = SettingsItem(id: "security.vault", title: "Vault", page: .security, words: "secrets passwords tokens api keys revoke")
    static let traces = SettingsItem(id: "security.traces", title: "Traces kept for", page: .security, words: "workspace agents runs records words logs retention delete days year forever privacy trace_days")

    static let connection = SettingsItem(id: "advanced.connection", title: "Connection", page: .advanced, words: "server version live updates polling mac agent node status")
    static let storage = SettingsItem(id: "advanced.storage", title: "Storage", page: .advanced, words: "cache clear images offline downloaded space")
    static let files = SettingsItem(id: "advanced.files", title: "Settings files", page: .advanced, words: "app.toml config layers group device file")
    static let about = SettingsItem(id: "advanced.about", title: "About Pointman", page: .advanced, words: "version build")

    /// Every item, page by page, in the order its page shows them.
    static let all: [SettingsItem] = [
        photo, board, pair, thisDevice, devices, signIns, signOut,
        links, today, notifications, sharePanes, zoom, updates,
        theme, background, motion, vignette, paneBar, paneOpacity,
        vim, shortcuts,
        terminalApp, onExit, terminalTheme, terminalOpacity,
        thisMac, agentPanes, extensions, addMcpServer, browseExtensions,
        machines, machineKeys, vault, traces,
        connection, storage, files, about,
    ]

    /// The items this device shows that match `query`: each of its words starts a word of the item's title,
    /// page or words. The title's own matches first.
    static func search(_ query: String) -> [SettingsItem] {
        let asked = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !asked.isEmpty else { return [] }
        func words(_ s: String) -> [String] {
            s.lowercased().split(whereSeparator: { !$0.isLetter && !$0.isNumber && $0 != "." && $0 != "_" }).map(String.init)
        }
        func matches(_ have: [String]) -> Bool {
            asked.allSatisfy { a in have.contains { $0.hasPrefix(a) || ($0.contains(".") && $0.contains(a)) } }
        }
        let shown = all.filter(\.shown)
        let byTitle = shown.filter { matches(words($0.title)) }
        let rest = shown.filter { !byTitle.contains($0) && matches(words($0.title + " " + $0.page.title + " " + $0.words)) }
        return byTitle + rest
    }
}
