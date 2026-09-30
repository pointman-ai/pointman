#if DEBUG
import AppKit

/// Debug builds only: `swift macos/Tools/snapshot.swift` posts a distributed notification and the
/// app writes each of its windows to a PNG in its container's tmp folder, so the UI can be checked
/// from a script without Screen Recording permission for the terminal.
enum DebugSnapshot {
    static let name = Notification.Name("ai.aurelio.messageboard.mac.snapshot")

    static func install() {
        DistributedNotificationCenter.default().addObserver(forName: name, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { write() }
        }
    }

    /// CGWindowListCreateImage is gone from the macOS 15 SDK but still in CoreGraphics, and an app
    /// may capture its own windows without Screen Recording permission (cacheDisplay can't draw lists).
    private typealias Capture = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
    private static let capture: Capture? = {
        guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return nil }
        return unsafeBitCast(sym, to: Capture.self)
    }()

    @MainActor
    static func write() {
        let dir = FileManager.default.temporaryDirectory
        for (i, window) in NSApp.windows.enumerated() where window.isVisible {
            // .optionIncludingWindow = 1 << 3, .boundsIgnoreFraming = 1 << 0
            guard let cg = capture?(.null, 1 << 3, UInt32(window.windowNumber), 1 << 0)?.takeRetainedValue() else { continue }
            let url = dir.appendingPathComponent("snapshot-\(i).png")
            try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: url)
            print("snapshot:", url.path)
        }
    }
}
#endif
