import XCTest
import SwiftUI
@testable import Message_Board

/// The Project pane against a real core (MB-377 on core's MB-376), as a person: the projects core lists,
/// connecting a new native one, and each of the pane's states drawn off screen (logged as PNGs for
/// macos/Tools/render-from-log.py). Never production: run it with MB_PROJECTS_SERVER and MB_PROJECTS_TOKEN
/// set to a throwaway local core (node/scripts/local_core.py) holding a native MB with tasks and a
/// Linear-served ALA.
@MainActor
final class ProjectPaneLiveTests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment

    private func render<V: View>(_ name: String, _ view: V, model: AppModel, size: CGSize, wait: Double) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: view.environment(model)
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: size.width, height: size.height))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .seconds(wait))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG(name, try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    func testProjectPaneOnARealCore() async throws {
        guard let server = env["MB_PROJECTS_SERVER"].flatMap(URL.init(string:)), let token = env["MB_PROJECTS_TOKEN"] else {
            throw XCTSkip("MB_PROJECTS_SERVER and MB_PROJECTS_TOKEN not set")
        }
        let api = API(baseURL: server, token: token)
        let model = AppModel(api: api)
        await model.connectedProjects.load(api)
        let connected = model.connectedProjects
        XCTAssertNil(connected.failure)
        XCTAssertTrue(Set(connected.list.map(\.key)).isSuperset(of: ["ALA", "MB"]), "\(connected.list.map(\.key))")   // and any made by an earlier run
        XCTAssertEqual(connected.project("mb")?.source, .native)
        XCTAssertEqual(connected.project("ALA")?.request,
                       PaneRequest(ext: "linear", open: "board", target: .object(["team": .string("ALA")])))

        // a new native project, and a key that's taken
        let key = "N" + String(Int(Date().timeIntervalSince1970) % 100_000)
        let made = try await api.connectProject(key: key, name: "Made here", source: .native)
        XCTAssertEqual(made, ConnectedProject(key: key, name: "Made here", source: .native))
        do {
            _ = try await api.connectProject(key: "MB", name: "again", source: .native)
            XCTFail("MB is taken")
        } catch APIError.http(let status, let message) {
            XCTAssertEqual(status, 409)
            XCTAssertTrue(message.contains("taken"), message)
        }
        await connected.load(api)
        XCTAssertTrue(connected.list.contains(made))

        // no node runs linear here: Add offers nothing of it, and its project says so
        let offers = ProjectOffer.offers(in: try await api.extensionsListed())
        XCTAssertTrue(offers.isEmpty, "\(offers)")

        let slot = UUID()
        try await render("project-chooser", ProjectPane(slot: slot, key: nil, pick: { _ in }), model: model,
                         size: CGSize(width: 520, height: 420), wait: 1)
        try await render("project-native", ProjectPane(slot: slot, key: "MB", pick: { _ in }), model: model,
                         size: CGSize(width: 1100, height: 560), wait: 3)
        try await render("project-linear-no-node", ProjectPane(slot: UUID(), key: "ALA", pick: { _ in }), model: model,
                         size: CGSize(width: 520, height: 300), wait: 3)
        try await render("project-add", AddProjectSheet(added: { _ in }), model: model,
                         size: CGSize(width: 460, height: 420), wait: 2)
        try await render("project-unknown", ProjectPane(slot: UUID(), key: "ZZ", pick: { _ in }), model: model,
                         size: CGSize(width: 520, height: 260), wait: 1)
    }
}
