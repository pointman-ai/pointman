import XCTest
@testable import MessageBoard

/// The reply box's machine picker (MachinePicks.swift, EXT-197): when it opens, what it asks, the line it sends.
final class MachinePicksTests: XCTestCase {
    private func menu(machines: [String] = ["air", "mac-m4", "nixos"], verbMachines: String? = "one") -> [BoardCommand] {
        [BoardCommand(name: "browser", usage: "/browser <add|run|test> …", summary: "Browser", args: [
            .init(name: "verb", hint: nil, choices: ["add", "run", "test"], optional: nil, rest: nil, prefixes: nil, choicesBy: nil),
            .init(name: "name", hint: "a label", choices: nil, optional: true, rest: nil, prefixes: nil, choicesBy: nil, verbs: ["add"]),
            .init(name: "url", hint: "the page", choices: nil, optional: nil, rest: nil, prefixes: nil, choicesBy: nil, verbs: ["test"]),
            .init(name: "checklist", hint: "one step a line", choices: nil, optional: nil, rest: nil, prefixes: nil, choicesBy: nil,
                  verbs: ["test"], lines: true),
            .init(name: "login", hint: "a test login", choices: nil, optional: true, rest: nil, prefixes: nil, choicesBy: nil,
                  verbs: ["test"], title: "Test login"),
            .init(name: "machine", hint: nil, choices: machines, optional: true, rest: nil, prefixes: nil, choicesBy: nil),
        ], extensionID: "browser", verbs: [
            .init(name: "add", summary: "Add a test login", form: "login", machines: "one"),
            .init(name: "run", summary: "Run it", machines: "any"),
            .init(name: "test", summary: "Test a page", machines: verbMachines, required: ["url", "checklist"]),
        ])]
    }

    private func node(_ machine: String, online: Bool = true, state: String = "running") -> NodeInfo {
        NodeInfo(node: "n-\(machine)", machine: machine, via: "stream", online: online, lastSeen: 0,
                 extensions: [NodeExtension(id: "browser", state: state)])
    }

    private var nodes: [NodeInfo] { [node("air", online: false), node("mac-m4"), node("nixos", state: "failed")] }

    func testItOpensForAMachineToChooseOrAValueMissing() {
        let m = menu()
        XCTAssertNil(MachinePick.needed("/browser add spacesheep", commands: m, nodes: nodes), "a form verb opens its form")
        XCTAssertNil(MachinePick.needed("/browser run open x", commands: m, nodes: nodes), "an any-machine verb just runs")
        XCTAssertNil(MachinePick.needed("/browser test u c nixos", commands: m, nodes: nodes), "all there, a machine named")
        XCTAssertNil(MachinePick.needed("/browser test u c", commands: menu(machines: ["mac-m4"]), nodes: nodes), "on one")
        XCTAssertNil(MachinePick.needed("/browser test u c", commands: menu(verbMachines: nil), nodes: nodes), "an older core")
        XCTAssertNil(MachinePick.needed("hello /browser test", commands: m, nodes: nodes))
        XCTAssertNotNil(MachinePick.needed("/browser test u c", commands: m, nodes: nodes))
    }

    /// `/browser test nixos` with no URL: the sheet asks for the values, with no machine list (patchbay's review).
    func testAMissingValueOpensItWithAMachineNamed() throws {
        var pick = try XCTUnwrap(MachinePick.needed("/browser test nixos", commands: menu(), nodes: nodes))
        XCTAssertTrue(pick.machines.isEmpty, "nixos was named")
        XCTAssertEqual(pick.machine, "nixos")
        XCTAssertEqual(pick.fields.map(\.value), ["", ""])
        pick.fields[0].value = "u"
        pick.fields[1].value = "c"
        XCTAssertTrue(pick.ready, "a named machine isn't checked here: core answers for it")
        XCTAssertEqual(pick.line, "/browser test url=u checklist=c nixos")
    }

    func testAMissingValueOpensItOnOneMachine() throws {
        var pick = try XCTUnwrap(MachinePick.needed("/browser test u", commands: menu(machines: ["mac-m4"]), nodes: nodes))
        XCTAssertTrue(pick.machines.isEmpty)
        XCTAssertNil(pick.machine)
        pick.fields[1].value = "c"
        XCTAssertEqual(pick.line, "/browser test url=u checklist=c")
    }

    func testOnlineMachinesFirstAndWhyTheOthersCant() throws {
        let pick = try XCTUnwrap(MachinePick.needed("/browser test u c", commands: menu(), nodes: nodes))
        XCTAssertEqual(pick.machines.map(\.name), ["mac-m4", "air", "nixos"])
        XCTAssertNil(pick.machines[0].why)
        XCTAssertTrue(pick.machines[1].why?.hasPrefix("offline") == true)
        XCTAssertEqual(pick.machines[2].why, "browser is failed there")
        XCTAssertEqual(pick.machine, "mac-m4", "the first that can")
    }

    func testTheLastUsedIsPickedWhileItCanRunIt() throws {
        let up = nodes.map { NodeInfo(node: $0.node, machine: $0.machine, via: "stream", online: true,
                                      extensions: [NodeExtension(id: "browser", state: "running")]) }
        XCTAssertEqual(MachinePick.needed("/browser test u c", commands: menu(), nodes: up, last: "nixos")?.machine, "nixos")
        XCTAssertEqual(MachinePick.needed("/browser test u c", commands: menu(), nodes: nodes, last: "air")?.machine, "mac-m4",
                       "air is offline")
        let d = try XCTUnwrap(UserDefaults(suiteName: "MachinePicksTests"))
        d.removePersistentDomain(forName: "MachinePicksTests")
        var pick = try XCTUnwrap(MachinePick.needed("/browser test u c", commands: menu(), nodes: up))
        pick.machine = "nixos"
        MachinePick.keep(pick, defaults: d)
        XCTAssertEqual(MachinePick.last("browser", "test", defaults: d), "nixos")
        XCTAssertNil(MachinePick.last("browser", "run", defaults: d))
    }

    /// `/browser add spacesheep` is a form verb: the box opens browser's open login form with the label filled in, and
    /// no picker (James's ask that started EXT-197).
    func testAFormVerbOpensItsFormWithTheLabel() throws {
        let login = CredentialForm(id: "login", title: "Test login", item: "browser.{label}", open: true)
        let forms = [ExtensionForm(ext: "browser", machine: "mac-m4", form: login)]
        let found = try XCTUnwrap(ExtensionForms.parse("/browser add spacesheep", forms: forms, commands: menu()))
        XCTAssertEqual(found.form.id, "login")
        XCTAssertTrue(found.form.isOpen)
        XCTAssertEqual(ExtensionForms.label("/browser add spacesheep", commands: menu()), "spacesheep")
        // before the "/" menu is in, the form still opens with its label, never posted (EXT-271)
        XCTAssertEqual(ExtensionForms.parse("/browser add spacesheep", forms: forms)?.form.id, "login")
        XCTAssertEqual(ExtensionForms.label("/browser add spacesheep", forms: forms, commands: []), "spacesheep")
        XCTAssertEqual(ExtensionForms.parse("/browser add login", forms: forms)?.form.id, "login")
        XCTAssertNil(ExtensionForms.label("/browser add login", forms: forms, commands: []), "it names the form")
        XCTAssertNil(MachinePick.needed("/browser add spacesheep", commands: menu(), nodes: nodes))
    }

    func testALabelledFieldForEachRequiredParamAndTheLineItSends() throws {
        var pick = try XCTUnwrap(MachinePick.needed("/browser test https://a.b", commands: menu(), nodes: nodes))
        XCTAssertEqual(pick.fields.map(\.label), ["URL", "Checklist"], "the name capitalised when the schema has no title")
        XCTAssertEqual(pick.fields.map(\.value), ["https://a.b", ""], "the typed url fills the first param")
        XCTAssertEqual(pick.fields.map(\.lines), [false, true])
        XCTAssertEqual(pick.fields[1].hint, "one step a line")
        XCTAssertFalse(pick.ready)
        pick.fields[1].value = "- open it\n- sign in"
        XCTAssertTrue(pick.ready)
        XCTAssertEqual(pick.line, "/browser test url=https://a.b checklist=\"- open it\n- sign in\" mac-m4")
        pick.machine = "nixos"
        XCTAssertFalse(pick.ready, "nixos can't run it now")

        let named = try XCTUnwrap(MachinePick.needed("/browser test checklist=go", commands: menu(), nodes: nodes))
        XCTAssertEqual(named.fields.map(\.value), ["", "go"], "a param given by name is filled")
        let quoted = try XCTUnwrap(MachinePick.needed("/browser test u \"two words\"", commands: menu(), nodes: nodes))
        XCTAssertEqual(quoted.fields.map(\.value), ["u", "two words"])
        XCTAssertEqual(MachinePick.label("page_url"), "Page URL")

        let inWord = try XCTUnwrap(MachinePick.needed("/browser test checklist=\"Open the page\" u", commands: menu(),
                                                    nodes: nodes))
        XCTAssertEqual(inWord.fields.map(\.value), ["u", "Open the page"], "a quoted run inside a word stays in it, as shlex reads it")
        XCTAssertEqual(MachinePick.words(#"/a b "c d" e k="f g""#), ["/a", "b", "\"c d\"", "e", "k=\"f g\""])
    }

    func testOptionalWordsStayAsTyped() throws {
        let loose = try XCTUnwrap(MachinePick.needed("/browser test u c mine", commands: menu(), nodes: nodes))
        XCTAssertEqual(loose.words, "mine", "the third word is the login")
        let named = try XCTUnwrap(MachinePick.needed("/browser test login=mine u", commands: menu(), nodes: nodes))
        XCTAssertEqual(named.words, "login=mine")
        XCTAssertEqual(named.fields.map(\.value), ["u", ""])
    }
}

import SwiftUI

/// Stills of the picker, light and dark, for review: the real sheet over an empty screen, as the phone draws it. PNGs
/// go to MACHINEPICK_RENDER_DIR (TEST_RUNNER_MACHINEPICK_RENDER_DIR); each path is printed ("render: …").
@MainActor
final class MachinePicksRenderTests: XCTestCase {
    func testStills() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MACHINEPICK_RENDER_DIR"].map(URL.init(fileURLWithPath:)) else {
            throw XCTSkip("MACHINEPICK_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let menu = [BoardCommand(name: "browser", usage: "", summary: "", args: [
            .init(name: "url", hint: "the page to test", choices: nil, optional: nil, rest: nil, prefixes: nil, choicesBy: nil,
                  verbs: ["test"]),
            .init(name: "checklist", hint: "Markdown: one step per `- ` line", choices: nil, optional: nil, rest: nil,
                  prefixes: nil, choicesBy: nil, verbs: ["test"], lines: true),
            .init(name: "machine", hint: nil, choices: ["jamess-macbook-air", "mac-m4", "nixos"], optional: true, rest: nil,
                  prefixes: nil, choicesBy: nil),
        ], extensionID: "browser", verbs: [.init(name: "test", summary: "", machines: "one", required: ["url", "checklist"])])]
        let nodes = [NodeInfo(node: "air", machine: "jamess-macbook-air", via: "stream", online: false,
                              lastSeen: Date().timeIntervalSince1970 - 3 * 86400),
                     NodeInfo(node: "m4", machine: "mac-m4", via: "stream", online: true,
                              extensions: [NodeExtension(id: "browser", state: "running")]),
                     NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true,
                              extensions: [NodeExtension(id: "browser", state: "running")])]
        var pick = try XCTUnwrap(MachinePick.needed("/browser test https://spacesheep.dev", commands: menu, nodes: nodes,
                                                    last: "nixos"))
        for (value, label) in [("", "empty"), ("- Open the sign-in page\n- Sign in with the test login\n- See the dashboard", "filled")] {
            pick.fields[1].value = value
            for style in [UIUserInterfaceStyle.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                let sheet = pick
                window.rootViewController = UIHostingController(rootView: Color(uiColor: .systemBackground).ignoresSafeArea()
                    .sheet(isPresented: .constant(true)) { MachinePickSheet(pick: sheet) { _ in } })
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(2.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("machinepick-\(label)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }
}
