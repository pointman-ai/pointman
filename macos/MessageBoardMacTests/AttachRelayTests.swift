import CryptoKit
import Darwin
import XCTest
@testable import Message_Board

/// P9 (MB-346): a terminal in your own terminal app. The app relays: the node's frames go unopened to
/// `pointman attach` (kept until it connects), attach's go to the stream, and the handoff is one line on a
/// socket only this user's process that says hello can take.
@MainActor
final class AttachRelayTests: XCTestCase {
    final class Outside: OutsideLink {
        var handed: [String: Any]?
        var sent: [Frame] = []
        var closed = false
        func handoff(_ line: [String: Any]) { handed = line }
        func send(_ frame: Frame) { sent.append(frame) }
        func close() { closed = true }
    }

    private func waitFor(_ done: @MainActor () -> Bool, seconds: Double = 2) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }

    func testTheSessionRelaysAndHandsOverItsKey() async throws {
        let wire = FakeStream()
        let key = SymmetricKey(data: Data(0..<32))
        let session = TerminalSession(.session("scene", on: "mac-m4"), cipher: TermCipher(key: key), signed: true)
        session.outsideApp = "Ghostty"
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        // the node answers before attach connects: kept, unopened
        let sealed = try TermCipher(key: key).seal(Data("hello".utf8), seq: 0, direction: TermCipher.fromNode)
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 120, rows: 40))))
        wire.push(TermFrame.term("term_7", seq: 0, data: sealed))
        try await waitFor { session.isLive }
        XCTAssertTrue(session.isLive)

        let outside = Outside()
        session.link(outside, cols: 100, rows: 30)
        XCTAssertTrue(session.outsideLinked)
        let first = try XCTUnwrap(outside.handed)
        XCTAssertEqual(first["v"] as? Int, 2, "an attach from before the switch turns it down")
        XCTAssertEqual(first["terminal"] as? String, "term_7")
        XCTAssertEqual(first["key"] as? String, Data(0..<32).base64EncodedString())
        XCTAssertEqual(first["signed"] as? Bool, true)
        XCTAssertEqual(first["seq_up"] as? UInt64, 0)
        XCTAssertEqual(first["cols"] as? Int, 100)
        XCTAssertEqual(first["kind"] as? String, "session")
        XCTAssertEqual(first["machine"] as? String, "mac-m4")
        XCTAssertEqual(first["handle"] as? String, "scene")
        try await waitFor { outside.sent.count == 2 }
        XCTAssertEqual(outside.sent[0].termCtl?.opened?.cols, 120)
        XCTAssertEqual(outside.sent[1], TermFrame.term("term_7", seq: 0, data: sealed), "the node's frame as it came")

        // attach's frames go to the stream as they are; another terminal's don't
        let before = wire.sent.count
        session.fromOutside(TermFrame.term("term_7", seq: 0, data: "abc"))
        session.fromOutside(TermFrame.term("term_7", seq: 1, data: "def"))
        session.fromOutside(TermFrame.term("term_99", seq: 2, data: "nope"))
        XCTAssertEqual(wire.sent.count, before + 2)

        // attach went: the app's close goes after attach's last seq, sealed for the node
        session.outsideGone()
        let close = try XCTUnwrap(wire.sent.last { $0.term != nil })
        XCTAssertEqual(StreamFrames.number(close.term?.seq), 2)
        let plain = try TermCipher(key: key).open(close.term!.data!, seq: 2, direction: TermCipher.fromApp)
        XCTAssertEqual(plain.first, TerminalSession.controlTag)
        XCTAssertTrue(String(decoding: plain.dropFirst(), as: UTF8.self).contains("\"op\":\"close\""))
        XCTAssertEqual(session.phase, .closed("Closed in Ghostty."))
    }

    func testTheNodeClosingClosesAttach() async throws {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: SymmetricKey(data: Data(0..<32))))
        session.outsideApp = "kitty"
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_8" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        let outside = Outside()
        session.link(outside)
        wire.push(TermFrame.control("term_8", .init(closed: .init(reason: "exited"))))
        try await waitFor { !session.isOpen }
        XCTAssertTrue(outside.closed)
        XCTAssertEqual(outside.sent.last?.termCtl?.closed?.reason, "exited", "attach hears it, then exits")
    }

    /// The socket: one connection, from this user and the pid its hello names; gone once taken.
    func testTheSocketTakesOneHelloThenFrames() async throws {
        let relay = try AttachRelay.listen()
        XCTAssertTrue(FileManager.default.fileExists(atPath: relay.path))
        let mode = try FileManager.default.attributesOfItem(atPath: (relay.path as NSString).deletingLastPathComponent)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o700)
        let path = relay.path
        let client = Task.detached { () -> [String] in
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: path.utf8.prefix($0.count - 1)) }
            let ok = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
            }
            guard ok == 0 else { return ["connect failed \(errno)"] }
            let hello = "{\"v\":2,\"pid\":\(getpid()),\"tty\":\"/dev/ttys009\"}\n{\"term\":{\"terminal\":{\"id\":\"term_7\"},\"data\":\"eA==\"}}\n"
            _ = hello.withCString { write(fd, $0, strlen($0)) }
            var got = Data()
            var buf = [UInt8](repeating: 0, count: 4096)
            while !(String(decoding: got, as: UTF8.self).filter { $0 == "\n" }.count >= 2) {
                let n = read(fd, &buf, buf.count)
                if n <= 0 { break }
                got.append(contentsOf: buf[0..<n])
            }
            Darwin.close(fd)
            return String(decoding: got, as: UTF8.self).split(separator: "\n").map(String.init)
        }
        let hello = try await relay.accept(timeout: 5, from: getpid())   // the client is this process
        XCTAssertEqual(hello, AttachRelay.Hello(pid: getpid(), tty: "/dev/ttys009"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: path), "the socket goes once it's taken")
        var frames: [Frame] = []
        var ended = false
        relay.start({ frames.append($0) }, ended: { ended = true })
        relay.handoff(["v": 2, "terminal": "term_7", "key": "k"])
        relay.send(TermFrame.term("term_7", seq: 3, data: "eQ=="))
        let lines = await client.value
        XCTAssertEqual(lines.count, 2, "\(lines)")
        XCTAssertTrue(lines[0].contains("\"terminal\":\"term_7\""))
        XCTAssertEqual(StreamFrames.frame(Data(lines[1].utf8)), TermFrame.term("term_7", seq: 3, data: "eQ=="), "a Frame, as on the stream")
        try await waitFor { ended }
        XCTAssertEqual(frames, [TermFrame.term("term_7", seq: 0, data: "eA==")])
        XCTAssertTrue(ended, "attach going is noticed")
        relay.close()
    }

    func testAHelloFromAnotherPidIsTurnedAway() async throws {
        let relay = try AttachRelay.listen()
        let path = relay.path
        Task.detached {
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: path.utf8.prefix($0.count - 1)) }
            _ = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
            }
            let hello = "{\"v\":2,\"pid\":1}\n"
            _ = hello.withCString { write(fd, $0, strlen($0)) }
            try? await Task.sleep(for: .milliseconds(500))
            Darwin.close(fd)
        }
        do {
            _ = try await relay.accept(timeout: 5)
            XCTFail("a hello naming another process is refused")
        } catch {}
    }

    /// An attach from before the switch says `v: 1` and reads today's frames: turned away, as it turns down this app's.
    func testAnAttachFromBeforeTheSwitchIsTurnedAway() async throws {
        let relay = try AttachRelay.listen()
        let path = relay.path
        Task.detached {
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: path.utf8.prefix($0.count - 1)) }
            _ = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
            }
            let hello = "{\"v\":1,\"pid\":\(getpid())}\n"
            _ = hello.withCString { write(fd, $0, strlen($0)) }
            try? await Task.sleep(for: .milliseconds(500))
            Darwin.close(fd)
        }
        do {
            _ = try await relay.accept(timeout: 5, from: getpid())
            XCTFail("a hello at v 1 is refused")
        } catch {}
    }

    func testTheLaunchLines() {
        let sock = "/Users/x/Library/Containers/ai.aurelio.messageboard.mac/Data/tmp/pm-ab12cd34/a"
        XCTAssertEqual(TerminalApp.attachLine(socket: sock),
                       #"exec "${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}" attach --socket '"# + sock + "'")
        XCTAssertEqual(TerminalApp.attachLine(socket: "/tmp/it's"), #"exec "${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}" attach --socket '/tmp/it'\''s'"#)
        guard case .arguments(let g)? = TerminalApp.ghostty.launch(socket: sock) else { return XCTFail("ghostty") }
        XCTAssertEqual(Array(g.prefix(3)), ["-e", "/bin/zsh", "-lic"])
        guard case .commandFile(let script)? = TerminalApp.terminal.launch(socket: sock) else { return XCTFail("terminal") }
        XCTAssertTrue(script.hasPrefix("#!/bin/zsh\nrm -f -- \"$0\"\n/bin/zsh -lic '"))
        XCTAssertFalse(script.contains("key"), "nothing secret in what a terminal app is handed")
        XCTAssertNil(TerminalApp.pointman.launch(socket: sock))
    }

    /// Only a process the launched terminal app is an ancestor of gets the key.
    func testOnlyTheTerminalAppsDescendantsGetIn() async throws {
        XCTAssertTrue(AttachRelay.descends(getpid(), from: getpid()))
        XCTAssertTrue(AttachRelay.descends(getpid(), from: 1), "everything descends from launchd")
        XCTAssertFalse(AttachRelay.descends(getpid(), from: 999_999))
        XCTAssertNotNil(AttachRelay.parent(of: getpid()))

        let relay = try AttachRelay.listen()
        let path = relay.path
        Task.detached {
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: path.utf8.prefix($0.count - 1)) }
            _ = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
            }
            let hello = "{\"v\":2,\"pid\":\(getpid())}\n"
            _ = hello.withCString { write(fd, $0, strlen($0)) }
            try? await Task.sleep(for: .milliseconds(500))
            Darwin.close(fd)
        }
        do {
            _ = try await relay.accept(timeout: 5, from: 999_999)            // not the app we started
            XCTFail("a process outside the terminal app is refused")
        } catch {}
    }
}
