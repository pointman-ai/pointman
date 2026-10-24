import Darwin
import Foundation

// A terminal open in your own terminal app (P9, MB-346; docs/dev/panes.md, "Terminals: built in, or
// your own"; the handoff agreed with pm-cli in thread 5179 [5194], [5206], [5215]). The app keeps the
// terminal on its stream and relays: it listens on a Unix socket in a 0700 folder of its own container,
// takes one connection only, from this user (getpeereid) and from the process that says hello
// (LOCAL_PEERPID), deletes the socket, and from then on passes NDJSON both ways: attach's hello
// {v, pid, tty} in, the key line out, then a terminal's `term` and `termCtl` Frames exactly as on the stream
// (stream.proto, from TYPES-12: both lines' `v` is 2, so an attach from before is turned down, and turns this down).

final class AttachRelay: OutsideLink, @unchecked Sendable {
    /// What attach says first: who it is, and where its window is (for bringing it forward).
    struct Hello: Equatable {
        let pid: Int32
        let tty: String?
    }

    struct Problem: Error, LocalizedError {
        let errorDescription: String?
        init(_ text: String) { errorDescription = text }
    }

    /// the socket attach connects to (gone once it has)
    let path: String
    private let folder: String
    private var listener: Int32
    private var peer: Int32 = -1
    private var buffer = Data()
    private let reads = DispatchQueue(label: "ai.pointman.attach.read")
    private let writes = DispatchQueue(label: "ai.pointman.attach.write")
    private let lock = NSLock()
    private var shut = false

    private init(path: String, folder: String, listener: Int32) {
        self.path = path
        self.folder = folder
        self.listener = listener
    }

    deinit { close() }

    /// A socket for one attach, in a folder only this user can enter, in the app's own container.
    static func listen(in base: String = NSTemporaryDirectory()) throws -> AttachRelay {
        let folder = (base as NSString).appendingPathComponent("pm-" + UUID().uuidString.prefix(8).lowercased())
        guard mkdir(folder, 0o700) == 0 else { throw Problem("Couldn't make the socket's folder (\(errno)).") }
        let path = folder + "/a"
        guard path.utf8.count < MemoryLayout.size(ofValue: sockaddr_un().sun_path) else {
            rmdir(folder)
            throw Problem("The socket's path is too long for a Unix socket.")
        }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { rmdir(folder); throw Problem("Couldn't make a socket (\(errno)).") }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            raw.copyBytes(from: path.utf8.prefix(raw.count - 1))
        }
        let mask = umask(0o177)                              // the socket is 0600 from the start
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        umask(mask)
        guard bound == 0, Darwin.listen(fd, 1) == 0 else {
            Darwin.close(fd)
            unlink(path)
            rmdir(folder)
            throw Problem("Couldn't listen on the socket (\(errno)).")
        }
        return AttachRelay(path: path, folder: folder, listener: fd)
    }

    /// Waits for attach: one connection, from this user and the process its hello names, and (given
    /// `from`) a process the terminal app the app started is an ancestor of: anyone can read the socket's
    /// path with `ps`, but an agent the node runs doesn't descend from Ghostty (pm-cli, 5179 [5344]). The
    /// socket and its folder go as soon as it's taken, so nothing else can connect after.
    func accept(timeout: TimeInterval = 30, from ancestor: pid_t? = nil) async throws -> Hello {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Hello, Error>) in
            reads.async { [self] in
                var p = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
                let ready = poll(&p, 1, Int32(timeout * 1000))
                guard ready > 0 else {
                    removeSocket()
                    return done.resume(throwing: Problem("Your terminal app didn't connect within \(Int(timeout)) s."))
                }
                let fd = Darwin.accept(listener, nil, nil)
                removeSocket()
                guard fd >= 0 else { return done.resume(throwing: Problem("The connection failed (\(errno)).")) }
                var uid: uid_t = 0, gid: gid_t = 0
                guard getpeereid(fd, &uid, &gid) == 0, uid == getuid() else {
                    Darwin.close(fd)
                    return done.resume(throwing: Problem("Something that isn't you connected, so it was turned away."))
                }
                var pid: pid_t = 0
                var len = socklen_t(MemoryLayout<pid_t>.size)
                let known = getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &pid, &len) == 0
                if let ancestor, !(known && Self.descends(pid, from: ancestor)) {
                    Darwin.close(fd)
                    return done.resume(throwing: Problem("Something other than your terminal app connected, so it was turned away."))
                }
                lock.withLock { peer = fd }
                guard let line = readLine(deadline: Date().addingTimeInterval(5)),
                      let hello = Self.hello(line), hello.v == 2, !known || hello.pid == pid else {
                    close()
                    return done.resume(throwing: Problem("pointman attach didn't say hello as expected."))
                }
                done.resume(returning: Hello(pid: hello.pid, tty: hello.tty))
            }
        }
    }

    /// Whether `pid` is `ancestor` or one of its descendants, by walking parent pids (KERN_PROC_PID).
    static func descends(_ pid: pid_t, from ancestor: pid_t) -> Bool {
        var at = pid
        for _ in 0..<64 {
            if at == ancestor { return true }
            guard at > 1, let parent = parent(of: at), parent != at else { return false }
            at = parent
        }
        return false
    }

    static func parent(of pid: pid_t) -> pid_t? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0, size > 0 else { return nil }
        return info.kp_eproc.e_ppid
    }

    /// attach's first line: {v, pid, tty}
    static func hello(_ line: Data) -> (v: Int, pid: Int32, tty: String?)? {
        guard let o = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any],
              let v = o["v"] as? Int, let pid = o["pid"] as? Int else { return nil }
        return (v, Int32(pid), o["tty"] as? String)
    }

    /// Reads attach's frames, one a line, handing each over on the main actor; `ended` once it's gone.
    func start(_ frame: @escaping @MainActor (Frame) -> Void, ended: @escaping @MainActor () -> Void) {
        reads.async { [self] in
            while let line = readLine(deadline: nil) {
                guard let f = StreamFrames.frame(line) else { continue }
                Task { @MainActor in frame(f) }
            }
            Task { @MainActor in ended() }
        }
    }

    func handoff(_ line: [String: Any]) {
        guard let body = try? JSONSerialization.data(withJSONObject: line) else { return }
        sendLine(body)
    }

    func send(_ frame: Frame) {
        guard let body = StreamFrames.data(frame) else { return }
        sendLine(body)
    }

    /// One line to attach, after what's already on its way.
    private func sendLine(_ body: Data) {
        let bytes = body + Data([0x0A])
        writes.async { [self] in
            let fd = lock.withLock { peer }
            guard fd >= 0 else { return }
            bytes.withUnsafeBytes { raw in
                var off = 0
                while off < raw.count {
                    let n = write(fd, raw.baseAddress! + off, raw.count - off)
                    if n <= 0 { if errno == EINTR { continue }; return }
                    off += n
                }
            }
        }
    }

    func close() {
        let fd: Int32 = lock.withLock {
            if shut { return -1 }
            shut = true
            let fd = peer
            peer = -1
            return fd
        }
        if fd >= 0 {
            shutdown(fd, SHUT_RDWR)
            Darwin.close(fd)
        }
        removeSocket()
    }

    // MARK: -

    /// One line from attach (without its newline), or nil once it's gone (or past the deadline).
    private func readLine(deadline: Date?) -> Data? {
        while true {
            if let nl = buffer.firstIndex(of: 0x0A) {
                let line = buffer[buffer.startIndex..<nl]
                buffer.removeSubrange(buffer.startIndex...nl)
                return Data(line)
            }
            let fd = lock.withLock { peer }
            guard fd >= 0, buffer.count < 4 << 20 else { return nil }      // a line over 4 MiB isn't a frame
            if let deadline {
                var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let left = Int32(max(0, deadline.timeIntervalSinceNow) * 1000)
                guard poll(&p, 1, left) > 0 else { return nil }
            }
            var chunk = [UInt8](repeating: 0, count: 64 << 10)
            let n = read(fd, &chunk, chunk.count)
            if n < 0, errno == EINTR { continue }
            guard n > 0 else { return nil }
            buffer.append(contentsOf: chunk[0..<n])
        }
    }

    private func removeSocket() {
        lock.withLock {
            if listener >= 0 {
                Darwin.close(listener)
                listener = -1
            }
        }
        unlink(path)
        rmdir(folder)
    }
}

extension AppModel {
    /// Once core has opened the terminal, starts `pointman attach` in your terminal app and relays to it.
    /// Anything that fails closes the terminal and says why.
    func relayOutside(_ session: TerminalSession, to app: TerminalApp) async {
        for _ in 0..<400 where session.terminalID == nil && session.isOpen { try? await Task.sleep(for: .milliseconds(50)) }
        guard session.isOpen, session.terminalID != nil else { return }
        do {
            let relay = try AttachRelay.listen()
            let started = try await app.open(socket: relay.path)
            _ = try await relay.accept(from: started)
            relay.start({ [weak session] in session?.fromOutside($0) }, ended: { [weak session] in session?.outsideGone() })
            session.link(relay)
        } catch {
            notice = LoadFailure.line("Couldn't open it in \(app.name)", error)
            session.close()
        }
    }
}
