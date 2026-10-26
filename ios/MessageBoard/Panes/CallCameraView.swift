@preconcurrency import AVFoundation
import SwiftUI

// The camera you're sharing in a call, as you see it (VOICE-36): live from the capture session, not the frames that go
// up, so it moves smoothly while they go at 5 a second. Mirrored while it faces you, as a mirror is; what goes up isn't.
// Upright as the device turns. On the iPhone and iPad a button flips it, front to back. Shared with the Mac.

/// The self view: your camera, live, in the space it's given (fitted whole, as the others see it, unless `fill`).
struct CallCameraPreview: View {
    let camera: CallCamera
    var fill = false
    /// the flip button, on the iPhone and iPad (not on a small picture)
    var flips = true

    var body: some View {
        live
            .overlay(alignment: .bottomTrailing) {
                #if os(iOS)
                if flips, camera.flipped != nil { CallCameraFlip(camera: camera).padding(Space.s) }
                #endif
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Your camera")
            .accessibilityIdentifier("call-camera-preview")
    }

    @ViewBuilder private var live: some View {
        #if DEBUG
        if let still = camera.standIn {                                  // renders and keys-smoke: there's no camera
            Image(decorative: still, scale: 1).resizable().aspectRatio(contentMode: fill ? .fill : .fit)
                .scaleEffect(x: camera.device?.facing == .front ? -1 : 1)
                .frame(maxWidth: .infinity, maxHeight: .infinity).background(.black).clipped()
        } else {
            CallCameraLayer(session: camera.session, device: camera.device?.id, fill: fill)
        }
        #else
        CallCameraLayer(session: camera.session, device: camera.device?.id, fill: fill)
        #endif
    }
}

/// Front to back and back again, the share going on (iPhone, iPad).
struct CallCameraFlip: View {
    let camera: CallCamera

    var body: some View {
        Button { camera.flip() } label: {
            Image(systemName: "arrow.triangle.2.circlepath.camera")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 36, height: 36)
                .background(.black.opacity(0.45), in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(camera.device?.facing == .back ? "Use the front camera" : "Use the back camera")
        .accessibilityIdentifier("call-camera-flip")
    }
}

#if os(iOS)
/// The capture session's own preview: a layer that turns with the device.
private struct CallCameraLayer: UIViewRepresentable {
    let session: AVCaptureSession
    let device: String?
    let fill: Bool

    func makeUIView(context: Context) -> CallCameraLayerView {
        let view = CallCameraLayerView()
        view.preview.session = session
        view.backgroundColor = .black
        return view
    }

    func updateUIView(_ view: CallCameraLayerView, context: Context) {
        view.preview.videoGravity = fill ? .resizeAspectFill : .resizeAspect
        view.follow(device)
    }

    static func dismantleUIView(_ view: CallCameraLayerView, coordinator: ()) {
        view.follow(nil)
    }
}

final class CallCameraLayerView: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
    // swiftlint:disable:next force_cast
    var preview: AVCaptureVideoPreviewLayer { layer as! AVCaptureVideoPreviewLayer }

    private var following: String?
    private var coordinator: AVCaptureDevice.RotationCoordinator?
    private var turned: NSKeyValueObservation?
    private var settling: Task<Void, Never>?

    /// Turns with `id`'s camera: upright to the horizon, as the frames that go up are.
    func follow(_ id: String?) {
        guard id != following else { return }
        following = id
        turned?.invalidate()
        turned = nil
        coordinator = nil
        settling?.cancel()
        guard let id, let device = AVCaptureDevice(uniqueID: id) else { return }
        let c = AVCaptureDevice.RotationCoordinator(device: device, previewLayer: preview)
        coordinator = c
        turned = c.observe(\.videoRotationAngleForHorizonLevelPreview, options: [.new]) { [weak self] c, _ in
            let angle = c.videoRotationAngleForHorizonLevelPreview
            Task { @MainActor in self?.turn(angle) }
        }
        // the layer's connection comes once the session has the camera in, a moment after it starts or flips
        settling = Task { [weak self] in
            for _ in 0..<20 {
                guard let self, !Task.isCancelled, let c = self.coordinator else { return }
                if self.turn(c.videoRotationAngleForHorizonLevelPreview) { return }
                try? await Task.sleep(for: .milliseconds(150))
            }
        }
    }

    @discardableResult
    private func turn(_ angle: CGFloat) -> Bool {
        guard let c = preview.connection, c.isVideoRotationAngleSupported(angle) else { return false }
        if c.videoRotationAngle != angle { c.videoRotationAngle = angle }
        return true
    }
}
#else
/// The capture session's own preview, in an NSView's layer.
private struct CallCameraLayer: NSViewRepresentable {
    let session: AVCaptureSession
    let device: String?
    let fill: Bool

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.backgroundColor = NSColor.black.cgColor
        view.layer = preview
        view.wantsLayer = true
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        (view.layer as? AVCaptureVideoPreviewLayer)?.videoGravity = fill ? .resizeAspectFill : .resizeAspect
    }
}
#endif
