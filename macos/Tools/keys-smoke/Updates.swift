import AppKit
import SwiftUI

/// The Mac app updating itself (MB-548): which builds update themselves, and the prompt's keys on the main window. A
/// build that's ready waits while a reply is half typed and for a quiet moment after the last key; its keys wait a
/// moment after it shows; Esc is Later, Return is Restart Now (a stand-in install here: nothing swapped, nothing
/// opened), and the prompt closes before the (stand-in) quit, and again for Restart Pointman; ⌃⌘U checks at once. No
/// network: this build is signed ad hoc, so it never asks GitHub.
@MainActor func updateChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let put = URL(filePath: NSTemporaryDirectory()).appending(path: "keys-smoke-updates/Pointman.app")
    let adHoc = MacUpdater.whyNot(team: nil, bundle: put, running: "202610210520") ?? ""
    let other = MacUpdater.whyNot(team: "73UM3JNDJ3", bundle: put, running: "202610210520") ?? ""
    let download = MacUpdater.whyNot(team: MacUpdates.team, bundle: put, running: "202610210520")
    let fromDMG = MacUpdater.whyNot(team: MacUpdates.team, bundle: URL(filePath: "/private/var/folders/x/AppTranslocation/A/d/Pointman.app"),
                                    running: "202610210520") ?? ""
    let unnumbered = MacUpdater.whyNot(team: MacUpdates.team, bundle: put, running: "dev")
    check("only the download's build updates itself: not one signed ad hoc or by another team, one run from its download, or one with no build number",
          adHoc.contains("signed ad hoc") && other.contains("signed by team 73UM3JNDJ3") && download == nil
          && fromDMG.contains("running from its download") && unnumbered != nil && MacUpdater.shared.whyNot != nil,
          "ad hoc: \(adHoc) / other: \(other) / download: \(download ?? "updates") / dmg: \(fromDMG) / this build: \(MacUpdater.shared.whyNot ?? "updates")")

    let updater = MacUpdater.shared
    let quietWas = updater.quietFor
    final class Installed { var builds: [String] = [] }
    let installed = Installed()
    updater.quietFor = 1.0
    updater.install = { release, _ in
        installed.builds.append(release.build)
        throw MacUpdates.Problem("The stand-in didn't swap anything.")
    }
    defer {
        updater.quietFor = quietWas
        updater.install = nil
    }
    let release = MacRelease(tag: "mac-0.1.0-202610210530", marketing: "0.1.0", build: "202610210530",
                             dmgName: "Pointman-0.1.0-202610210530.dmg", dmg: URL(string: "https://example.invalid/Pointman.dmg")!,
                             sha256: URL(string: "https://example.invalid/Pointman.dmg.sha256")!, size: 55_174_075)
    let staged = URL(filePath: NSTemporaryDirectory()).appending(path: "keys-smoke-updates/202610210530/Pointman.app")
    func ready() -> Bool { if case .ready = updater.state { true } else { false } }
    func sheet() async -> NSWindow? {
        for _ in 0..<40 where window.attachedSheet == nil { await settle(0.25) }
        return window.attachedSheet
    }

    // a reply half typed: the prompt waits, past the quiet time, until it's sent or cleared and the keys are quiet
    let reply = NSTextView(frame: NSRect(x: 0, y: 0, width: 240, height: 40))
    window.contentView?.addSubview(reply, positioned: .below, relativeTo: nil)
    defer { reply.removeFromSuperview() }
    window.makeFirstResponder(reply)
    await press("h", "i", window: window)
    let typed = reply.string
    updater.offer(release, app: staged)
    await settle(updater.quietFor + 3)
    let heldWhileTyped = window.attachedSheet == nil && !updater.prompting
    await press("delete", "delete", window: window)
    let cleared = reply.string.isEmpty
    await settle(0.3)
    let heldAfterKeys = window.attachedSheet == nil
    let shown = await sheet()
    check("a build that's ready isn't offered while a reply is half typed, nor just after a key; then its prompt shows",
          typed == "hi" && heldWhileTyped && cleared && heldAfterKeys && shown != nil && updater.prompting && PanelKeys.window === window,
          "typed \(typed.debugDescription), held while typed \(heldWhileTyped), cleared \(cleared), held after keys \(heldAfterKeys), shown \(shown != nil), main window ours \(PanelKeys.window === window)")

    // its keys wait a moment after it shows; Esc is Later
    if let shown { await press("enter", window: shown, gap: 0.3) }
    let earlyIgnored = installed.builds.isEmpty && ready() && window.attachedSheet != nil
    await settle(1.4)
    await updateShot("update-ready", window.attachedSheet)
    if let s = window.attachedSheet { await press("escape", window: s, gap: 1.0) }
    let later = window.attachedSheet == nil && !updater.prompting && updater.atQuit && ready() && installed.builds.isEmpty
    check("its keys wait a moment after it shows (Return did nothing); then Esc is Later: closed, and it goes in when Pointman quits",
          earlyIgnored && later, "early ignored \(earlyIgnored), closed \(window.attachedSheet == nil), at quit \(updater.atQuit), installs \(installed.builds)")

    // Return is Restart Now; a swap that fails says why and keeps this app
    updater.offer(release, app: staged)
    let again = await sheet()
    await settle(1.4)
    if let again { await press("enter", window: again, gap: 1.0) }
    let failed = await sheet()
    let said: String? = if case .failed(let why) = updater.state { why } else { nil }
    await updateShot("update-failed", failed)
    if let failed { await press("enter", window: failed, gap: 1.0) }
    check("Return is Restart Now: the build that's ready goes in; when that fails the prompt says why, and Return closes it",
          installed.builds == ["202610210530"] && said == "The stand-in didn't swap anything." && failed != nil && window.attachedSheet == nil,
          "installs \(installed.builds), said \(said ?? "nothing"), shown \(failed != nil), closed \(window.attachedSheet == nil)")

    // one that goes in (a stand-in swap: the new build's Info.plist where this app is said to be): the prompt closes
    // before the quit (AppKit ignores terminate while a sheet is up, MB-775), and one still running after says the new
    // build is installed, rather than sitting at "Restarting…" for good
    final class Quits { var sheets: [Bool] = [] }
    let quits = Quits(), quitForWas = updater.quitFor, bundleWas = updater.bundle
    let swappedIn = URL(filePath: NSTemporaryDirectory()).appending(path: "keys-smoke-updates/swapped/Pointman.app")
    try? FileManager.default.removeItem(at: swappedIn)
    updater.bundle = swappedIn
    updater.install = { release, _ in
        installed.builds.append(release.build)
        let contents = swappedIn.appending(path: "Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        try PropertyListSerialization.data(fromPropertyList: ["CFBundleVersion": release.build], format: .xml, options: 0)
            .write(to: contents.appending(path: "Info.plist"))
    }
    updater.quit = { _ in quits.sheets.append(window.attachedSheet != nil) }
    updater.quitFor = .seconds(2)
    defer {
        updater.quit = nil
        updater.quitFor = quitForWas
        updater.bundle = bundleWas
        try? FileManager.default.removeItem(at: swappedIn)
    }
    updater.offer(release, app: staged)
    let third = await sheet()
    await settle(1.4)
    if let third { await press("enter", window: third, gap: 0.3) }
    for _ in 0..<20 where window.attachedSheet != nil { await settle(0.1) }
    let closed = window.attachedSheet == nil
    let stuck = await sheet()
    let didntQuit: String? = if case .failed(let why) = updater.state { why } else { nil }
    let words = UpdatePrompt(updater: updater)
    let title = words.title, detail = words.detail
    await settle(1.4)                                            // its keys wait a moment too
    await updateShot("update-didnt-quit", stuck)
    check("Restart Now closes the prompt before it quits (a sheet up keeps the app from quitting); one that didn't quit says the new build is installed",
          closed && quits.sheets == [false] && installed.builds == ["202610210530", "202610210530"]
          && didntQuit == "It didn't restart by itself." && title == "Pointman 202610210530 is installed"
          && detail == "It didn't restart by itself. Restart Pointman to use it." && stuck != nil,
          "closed \(closed), sheet up at quit \(quits.sheets), installs \(installed.builds), said \(title.debugDescription) / \(detail.debugDescription), shown again \(stuck != nil)")

    // Return there is Restart Pointman: the same close, then quit; Esc is Later
    if let stuck { await press("enter", window: stuck, gap: 0.3) }
    for _ in 0..<20 where window.attachedSheet != nil { await settle(0.1) }
    let closedAgain = window.attachedSheet == nil
    let fourth = await sheet()
    await settle(1.4)
    if let fourth { await press("escape", window: fourth, gap: 1.0) }
    check("Return on that prompt is Restart Pointman: it closes before the quit too; Esc is Later and closes it",
          closedAgain && quits.sheets == [false, false] && installed.builds.count == 2 && fourth != nil
          && window.attachedSheet == nil && !updater.prompting,
          "closed \(closedAgain), sheet up at quits \(quits.sheets), installs \(installed.builds), shown again \(fourth != nil), closed after \(window.attachedSheet == nil)")

    // ⌃⌘U, Check for Updates…: asked, the prompt shows at once, here why this build doesn't update itself
    window.makeFirstResponder(nil)
    await press("ctrl+cmd+u", window: window)
    let asked = await sheet()
    let notIt: Bool = if case .notTheDownload = updater.state { true } else { false }
    await updateShot("update-not-download", asked)
    if let asked { await press("enter", window: asked, gap: 1.0) }
    check("⌃⌘U (Check for Updates…) shows the prompt at once: this build, signed ad hoc, doesn't update itself; Return closes it",
          asked != nil && notIt && window.attachedSheet == nil && !updater.prompting,
          "shown \(asked != nil), state \(updater.state), closed \(window.attachedSheet == nil)")

    // drawn as the download's build sees them, day and night: the prompt for a build that's ready, and Settings ›
    // General › Updates (this build, signed ad hoc, draws its own "not the download" above)
    guard ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil else { return }
    let downloaded = MacUpdater(running: "202610210520", bundle: put, team: MacUpdates.team)
    downloaded.offer(release, app: staged)
    let looks: [(String, NSAppearance.Name)] = [("day", .aqua), ("night", .darkAqua)]
    for (look, appearance) in looks {
        for (name, size, view) in [("update-prompt", CGSize(width: 460, height: 150), AnyView(UpdatePrompt(updater: downloaded))),
                                   ("update-section", CGSize(width: 620, height: 260),
                                    AnyView(Form { UpdatesSection(updater: downloaded) }.formStyle(.grouped).environment(model)))] {
            let shown = NSWindow(contentRect: CGRect(x: -9000, y: 300, width: size.width, height: size.height),
                                 styleMask: [.titled], backing: .buffered, defer: false)
            shown.isReleasedWhenClosed = false
            shown.appearance = NSAppearance(named: appearance)
            shown.backgroundColor = .windowBackgroundColor
            shown.contentView = NSHostingView(rootView: view)
            shown.orderFrontRegardless()
            await settle(1.6)                                    // past the prompt's arming, so its buttons draw on
            await updateShot("\(name)-\(look)", shown)
            shown.orderOut(nil)
        }
    }
}

/// A window's picture in KEYS_SMOKE_SHOTS, as `<name>.png`.
@MainActor func updateShot(_ name: String, _ window: NSWindow?) async {
    guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let window, let image = capture(window),
          let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("\(name).png") as CFURL,
                                                     "public.png" as CFString, 1, nil) else { return }
    CGImageDestinationAddImage(dest, image, nil)
    CGImageDestinationFinalize(dest)
}
