import SwiftUI

// Share Camera and Stop Sharing on the iPhone and iPad (VOICE-36; docs/dev/call-video.md): the one camera this device
// shares, asked for the first time, then the share (StartCallShare) with it as the source; Stop Sharing ends it. The
// share's store (callshare's, VOICE-35) wires the camera to the call's path and stops it as the call ends or you leave;
// the camera stops itself as the app goes to the background (CallCamera). The buttons are in the call view's controls
// and the call bar. Shared with the Mac, where Share Camera is in the share picker.

@MainActor
enum CallCameraShare {
    /// the camera this device shares: one at a time, so the self view and the flip find it
    static var camera = CallCamera()
    /// whether the camera may be used, the system's prompt the first time; tests answer for it
    static var allowed: @MainActor () async -> Bool = { await CallCamera.allowed() }

    /// your camera's share in your call, while it's on
    static func share(_ model: AppModel?) -> CallShare? {
        model?.calls.myShares.first { $0.kind == .camera }
    }

    static func sharing(_ model: AppModel?) -> Bool { share(model) != nil }

    /// Share Camera: the camera's prompt the first time, then the share. Why it couldn't, on the call's line.
    static func start(_ model: AppModel?) async {
        guard let model, !sharing(model) else { return }
        guard await allowed() else {
            model.calls.failure = CallCameraProblem.refused.words
            return
        }
        do {
            _ = try await model.calls.startShare(kind: .camera, title: camera.title, source: camera)
        } catch {
            model.calls.failure = LoadFailure.line("Couldn't share your camera", error)
        }
    }

    /// Stop Sharing: your camera's share ends (StopCallShare), and the camera with it.
    static func stop(_ model: AppModel?) async {
        guard let model, let share = share(model) else { return }
        await model.calls.stopShare(share.id)
    }

    /// Share Camera, or Stop Sharing while it's on.
    static func toggle(_ model: AppModel?) {
        Task { sharing(model) ? await stop(model) : await start(model) }
    }
}
