import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Settings and its MCP servers by keys (12, 12b), on their own so `KEYS_SMOKE_ONLY=settings` runs just these (MB-782: as a
// part of main.swift's long chain it ran after every set before it, and the full run's prefix took the keys before it).

@MainActor func settingsChecks(model: AppModel) async {
    // 12. Settings by keys (thread 649 [9176]): ↓ j k ↑ through the sidebar's pages, ⌃Tab to the next, → into a page and
    // ↓ through its rows, → changing one and Space flipping another, Esc back to the sidebar; / searches every setting
    // and Return lands on the page of the one found; Esc then closes the window
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    let notify = Notifier.enabled
    let settingsNav = SettingsNav.shared
    settingsNav.page = .general
    let settingsWindow = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880, height: 720),
                                     styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
    settingsWindow.identifier = NSUserInterfaceItemIdentifier("settings-smoke")   // not "main": PanelKeys leaves it alone
    settingsWindow.isReleasedWhenClosed = false
    settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(model).lookScheme())
    settingsWindow.orderFrontRegardless()
    settingsWindow.makeKey()
    await settle(1.5)
    var visited: [SettingsPage] = []
    for key in ["down", "j", "k", "up", "up"] {
        await press(key, window: settingsWindow)
        await settle(0.2)
        visited.append(settingsNav.page)
    }
    check("Settings: ↓ j k ↑ ↑ go Appearance, Keys, Appearance, General, Account & devices, showing each",
          visited == [.appearance, .keys, .appearance, .general, .account],
          "\(visited.map(\.rawValue)), first responder \(String(describing: settingsWindow.firstResponder.map { type(of: $0) }))")
    await press("ctrl+tab", window: settingsWindow)
    await settle(0.2)
    let afterTab = settingsNav.page
    await press("ctrl+shift+tab", window: settingsWindow)
    await settle(0.2)
    check("⌃Tab is the next page and ⌃⇧Tab the one before", afterTab == .general && settingsNav.page == .account,
          "\(afterTab.rawValue), then \(settingsNav.page.rawValue)")
    settingsNav.page = .general
    await settle(0.8)
    // General's rows: Open web links in, Today's sections, Zoom; then Notifications. One key at a time, each let land.
    var at: [String] = []
    for key in ["right", "down", "down"] {
        await press(key, window: settingsWindow, gap: 0.6)
        at.append(settingsNav.keysAt ?? "nowhere")
    }
    let zoomedFrom = AppZoom.current                                 // what the checks before left it at
    await press("right", window: settingsWindow, gap: 0.6)
    let zoomedTo = AppZoom.current
    await press("left", window: settingsWindow, gap: 0.6)
    let zoomedBack = AppZoom.current
    await press("down", window: settingsWindow, gap: 0.6)
    at.append(settingsNav.keysAt ?? "nowhere")
    await press("space", window: settingsWindow, gap: 0.6)
    check("→ into General, ↓ ↓ to Zoom, → a step up and ← back, ↓ to Notifications and Space turns the banners off",
          zoomedTo == AppZoom.step(1, from: zoomedFrom) && zoomedBack == zoomedFrom && Notifier.enabled == !notify
          && at == [SettingsItem.links.id, SettingsItem.today.id, SettingsItem.zoom.id, SettingsItem.notifications.id],
          "keys at \(at), zoom \(zoomedFrom) → \(zoomedTo) → \(zoomedBack), banners \(notify) → \(Notifier.enabled)")
    Notifier.enabled = notify
    await press("escape", window: settingsWindow, gap: 0.6)
    let escapedTo = settingsNav.keysAt ?? "nowhere"
    await press("down", window: settingsWindow, gap: 0.6)
    check("Esc goes back to the sidebar: ↓ is the next page again", settingsNav.page == .appearance,
          "\(settingsNav.page.rawValue), keys at \(escapedTo)")
    await press("/", window: settingsWindow, gap: 0.6)
    await press("v", "i", "g", window: settingsWindow, gap: 0.3)
    await settle(0.5)
    let typedIn = textView(settingsWindow)?.string ?? "nothing"
    settingsNav.page = .advanced
    await settle(0.3)
    await press("enter", window: settingsWindow)
    await settle(1)
    check("/ searches: \"vig\" and Return land on Appearance, where Vignette is", typedIn == "vig" && settingsNav.page == .appearance,
          "typed \(typedIn.debugDescription), page \(settingsNav.page.rawValue)")
    await press("escape", window: settingsWindow, gap: 0.6)
    await press("escape", window: settingsWindow, gap: 0.6)
    check("Esc from the row found, then Esc again, closes Settings", !settingsWindow.isVisible, "visible \(settingsWindow.isVisible)")
    // 12b. MCP servers among Settings › Extensions by keys (thread 10562 [10787]): the list loads once (a Section's
    // modifier ran once per row on the Mac), → into Agents & Extensions is GitHub, whose Return opens its sheet and
    // the sheet's Return closes it; ↓ ↓ through the servers and to Add MCP Server…, Return opens the form on its Name,
    // Return types in it and Return again goes on to Connects by, → makes it a command, ↓ is then the Command; Esc
    // cancels back to Add, and Return on a server opens its form, Esc back to it. An owner's own model, its core a
    // stub: GitHub and two servers.
    let mcpAPI = API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-mcp")
    let mcpLoaded = Locked(0)
    let mcpList = Data("""
        {"extensions": [
          {"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_AVAILABLE"},
          {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}},
          {"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true, "scope": {"machines": [{"name": "mac-m4"}]}, "signedIn": [{"name": "mac-m4"}]}}]}
        """.utf8)                                                    // as ListExtensions answers it
    BoardV1.answer(mcpAPI, with: StubTransport { _, path, _ in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if path.components(separatedBy: "?")[0].hasSuffix("/workspaces/ws_1/extensions") {
            mcpLoaded.withLock { $0 += 1 }
            return (200, mcpList)
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    let mcpModel = AppModel(api: mcpAPI)
    mcpModel.me = model.me
    mcpModel.members = model.members
    settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(mcpModel).lookScheme())
    settingsNav.page = .agents
    settingsWindow.orderFrontRegardless()
    settingsWindow.makeKey()
    await settle(1.5)
    let mcpLoads = mcpModel.mcpServers.map(\.name)
    let loadedOnce = mcpLoaded.withLock { $0 }
    await press("right", window: settingsWindow, gap: 0.6)
    let gitHubAt = settingsNav.keysAt ?? "nowhere"
    await press("enter", window: settingsWindow, gap: 1.0)
    let gitHubSheet = settingsWindow.attachedSheet
    if let gitHubSheet { await press("enter", window: gitHubSheet, gap: 1.0) }
    let gitHubClosed = settingsWindow.attachedSheet == nil
    if let left = settingsWindow.attachedSheet { settingsWindow.endSheet(left) }
    check("Extensions on the Mac: the list loads once, → is GitHub, Return opens its sheet and the sheet's Return closes it",
          loadedOnce == 1 && gitHubAt == SettingsItem.extensions.id && gitHubSheet != nil && gitHubClosed,
          "loaded \(loadedOnce) times, keys at \(gitHubAt), sheet \(gitHubSheet != nil), closed \(gitHubClosed)")
    settingsWindow.makeKey()
    await settle(0.4)
    // the GitHub row's own link is a stop after it (MB-660 D: a Settings page's named things are ↓ stops, SettingStop.swift),
    // so ↓ goes past it first; the servers follow
    await press("down", window: settingsWindow, gap: 0.6)
    let refAt = settingsNav.keysAt ?? "nowhere"
    /// one step in a direction, past any link stops (a row's machine, who and auth links come after it)
    @MainActor func step(_ key: String) async {
        await press(key, window: settingsWindow, gap: 0.6)
        for _ in 0..<4 where settingsNav.keysAt?.contains(".ref.") == true { await press(key, window: settingsWindow, gap: 0.6) }
    }
    var mcpAt: [String] = []
    for _ in 0..<3 {
        await step("down")
        mcpAt.append(settingsNav.keysAt ?? "nowhere")
    }
    await press("enter", window: settingsWindow, gap: 0.8)
    let formAt = settingsNav.keysAt ?? "nowhere"
    await press("enter", window: settingsWindow, gap: 0.6)
    let mcpTyping = settingsNav.typing
    await press("g", "i", "t", window: settingsWindow, gap: 0.3)
    let typedName = textView(settingsWindow)?.string ?? "nothing"
    await press("enter", window: settingsWindow, gap: 0.6)
    let afterName = settingsNav.keysAt ?? "nowhere"
    let afterNameAt = settingsWindow.firstResponder.map { String(describing: type(of: $0)) } ?? "none"
    await press("right", window: settingsWindow, gap: 0.6)
    await press("down", window: settingsWindow, gap: 0.6)
    let afterCommand = settingsNav.keysAt ?? "nowhere"
    check("MCP servers among Extensions: ↓ ↓ ↓ through the servers to Add MCP Server…, Return opens the form on Name, Return types \"git\" there, Return goes on, → ↓ is Command",
          mcpLoads == ["linear", "notion"] && refAt.contains(".ref.")
          && mcpAt == ["agents.extension.linear", "agents.extension.notion", SettingsItem.addMcpServer.id] && formAt == "mcp.edit.name" && mcpTyping
          && typedName == "git" && afterName == "mcp.edit.transport" && afterCommand == "mcp.edit.command",
          "servers \(mcpLoads), GitHub's link at \(refAt), keys at \(mcpAt), form at \(formAt), typing \(mcpTyping), typed \(typedName.debugDescription), then \(afterName) (\(afterNameAt)), \(afterCommand)")
    let beforeEscAt = settingsWindow.firstResponder.map { String(describing: type(of: $0)) } ?? "none"
    await press("escape", window: settingsWindow, gap: 0.8)
    let cancelledTo = settingsNav.keysAt ?? "nowhere"
    await step("up")
    await press("enter", window: settingsWindow, gap: 0.8)
    let editAt = settingsNav.keysAt ?? "nowhere"
    await press("escape", window: settingsWindow, gap: 0.8)
    let backTo = settingsNav.keysAt ?? "nowhere"
    check("MCP servers among Extensions: Esc cancels the form back to Add MCP Server…; Return on a server opens its form, Esc back to the server",
          cancelledTo == SettingsItem.addMcpServer.id && editAt == "mcp.edit.transport" && backTo == "agents.extension.notion",
          "cancelled to \(cancelledTo) (from \(beforeEscAt)), edit at \(editAt), back to \(backTo)")
    settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(model).lookScheme())
    settingsWindow.orderOut(nil)
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    UserDefaults.standard.removeObject(forKey: SettingsNav.pageKey)
}
