import SwiftUI
import XCTest
@testable import Message_Board

/// Archived threads on the Mac (MB-638): the Thread menu's Archive Thread or Unarchive Thread for the open thread, its
/// key's action on only once the thread's state is known, and the bar where an archived thread's reply box was, drawn by
/// day and by night.
@MainActor
final class ThreadArchiveMacTests: XCTestCase {
    private func thread(_ id: Int, archived: ThreadArchive? = nil) throws -> ForumThread {
        var t = try API.decoder.decode(ForumThread.self, from: JSONSerialization.data(withJSONObject: [
            "id": id, "channel_id": 3, "title": "Bug reports", "created_at": 1, "kind": "message", "last_post_at": 100,
            "reply_count": 9, "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0]))
        t.archived = archived
        return t
    }

    private var james: Member { Member(id: 9, handle: "james", name: "James", kind: "person", description: nil, lastSeen: nil, wake: nil) }

    func testTheThreadMenuSaysArchiveOrUnarchive() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://archive-menu.example")!, token: "mb_menu"))
        let nav = Navigator()
        let act = MacActions(model: model, nav: nav)
        XCTAssertFalse(act.can("thread.archive"), "no open thread")
        nav.show(thread: 1018)
        XCTAssertFalse(act.can("thread.archive"), "open, but not loaded: whether it's archived isn't known")
        model.archives.saw([try thread(1018)])
        XCTAssertTrue(act.can("thread.archive"))
        XCTAssertEqual(BoardCommands.archiveTitle(model, nav), "Archive Thread")
        model.archives.hear(1018, ThreadArchive(at: 1, by: james), channel: 3)
        XCTAssertEqual(BoardCommands.archiveTitle(model, nav), "Unarchive Thread")
        XCTAssertEqual(Keys.shared.action("thread.archive")?.defaults.map(\.description), ["ctrl+cmd+e"])
        XCTAssertEqual(Keys.shared.action("thread.archive")?.name, "Archive or Unarchive Channel")
    }

    /// "Archived by James · Unarchive" in a 420 pt panel, and the fold's header, light and dark (render-chunk lines).
    func testRenderTheArchivedBar() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://archive-render.example")!, token: "mb_render"))
        model.me = Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        let fold = ArchivedFold(channel: 3)
        func shoot(_ name: String, _ view: some View, _ scheme: ColorScheme) throws {
            let framed = view.frame(width: 420).environment(model)
                .background(scheme == .dark ? Color(white: 0.12) : .white).environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: framed)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("\(name)-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
        for scheme in [ColorScheme.light, .dark] {
            try shoot("threadarchive-mac-bar", ArchivedBar(thread: 1018, channel: 3, archive: ThreadArchive(at: 1, by: james)), scheme)
            try shoot("threadarchive-mac-fold", ArchivedFoldHeader(fold: fold, count: 2).padding(12), scheme)
        }
        XCTAssertEqual(ThreadArchive(at: 1, by: james).line(me: 2), "Archived by James")
    }
}
