import AppKit
import Observation
import SwiftUI

// The banner on a Mac being controlled from another device (EXT-60; the design, thread 649 [18195] part 4): while a
// grant on this Mac holds (ControlledHere, from core's `pane.controlled`), a strip across the top of the screen says
// "James is controlling this Mac from James's iPad", over every app and on every Space, with Stop, which ends the
// grant at once (any of the person's apps may end one: shipwright, [18207]). It doesn't take the focus: what you're
// typing in keeps it. Core grants control only while Pointman is open here, so it's always shown.

@MainActor
final class ControlledBanner {
    static let shared = ControlledBanner()

    private var panel: NSPanel?
    private var model: () -> AppModel? = { nil }
    private var watching = false

    /// Watches ControlledHere from now on.
    func start(model: @escaping () -> AppModel?) {
        self.model = model
        guard !watching else { return }
        watching = true
        follow()
    }

    private func follow() {
        withObservationTracking {
            show(ControlledHere.shared.grants)
        } onChange: {
            Task { @MainActor [weak self] in self?.follow() }
        }
    }

    private func show(_ grants: [ControlledHere.Grant]) {
        guard let first = grants.first else {
            panel?.orderOut(nil)
            return
        }
        let panel = self.panel ?? Self.make()
        self.panel = panel
        let view = ControlledBannerView(grant: first, others: grants.count - 1, name: name(first.person)) { [weak self] in
            await self?.stop(first.pane)
        }
        let host = FirstClickHost(rootView: view)
        panel.contentView = host
        place(panel, size: host.fittingSize)
        panel.orderFrontRegardless()
    }

    private func name(_ handle: String?) -> String? {
        guard let handle else { return nil }
        return model()?.members.first { $0.handle == handle }?.name ?? Directory.shared.member(handle)?.name
    }

    /// Stop: the grant ends on core at once; the banner goes when it has, and says so when it couldn't.
    func stop(_ pane: String) async -> String? {
        guard let model = model() else { return "Pointman isn't signed in here." }
        do {
            try await model.stopControl(pane: pane)
            ControlledHere.shared.end(pane)
            return nil
        } catch {
            return "Couldn't stop it: \(LoadFailure(error).message)"
        }
    }

    static func make() -> NSPanel {
        let p = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        p.level = .statusBar
        p.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.becomesKeyOnlyIfNeeded = true
        p.isReleasedWhenClosed = false
        p.identifier = NSUserInterfaceItemIdentifier("controlled-banner")
        return p
    }

    /// where it goes: the screen with the menu bar, under it (keys-smoke's is off every screen)
    var area: () -> NSRect? = { (NSScreen.screens.first ?? NSScreen.main)?.visibleFrame }

    /// across the top of the area
    private func place(_ panel: NSPanel, size: NSSize) {
        guard let area = area() else { return }
        let width = min(max(size.width, 420), area.width - 40)
        panel.setFrame(NSRect(x: area.midX - width / 2, y: area.maxY - size.height - 8, width: width, height: size.height), display: true)
    }

    /// the panel while it shows (keys-smoke's checks)
    var shown: NSPanel? { panel?.isVisible == true ? panel : nil }
}

/// The banner's view, taking a click while another app is in front: Stop works on the first one.
final class FirstClickHost<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

/// The banner's strip: who, from where, and Stop.
struct ControlledBannerView: View {
    let grant: ControlledHere.Grant
    /// more grants on this Mac besides (two panes controlling it)
    let others: Int
    let name: String?
    let stop: () async -> String?
    @State private var stopping = false
    @State private var problem: String?

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: "cursorarrow.click.2").font(.body.weight(.semibold))
            VStack(alignment: .leading, spacing: 1) {
                Text(ControlledHere.words(grant, name: name) + (others > 0 ? " (and \(others) more)" : ""))
                    .font(.callout.weight(.semibold)).lineLimit(1)
                    .accessibilityIdentifier("controlled-banner-words")
                    .modifier(OpensProfile(person: grant.person))
                if let problem { Text(problem).font(.caption).lineLimit(2) }
            }
            Spacer(minLength: Space.s)
            Button {
                stopping = true
                Task {
                    problem = await stop()
                    stopping = false
                }
            } label: {
                Text(stopping ? "Stopping…" : "Stop").font(.callout.weight(.semibold)).padding(.horizontal, Space.m).frame(height: 26)
                    .background(Capsule().fill(.white))
                    .foregroundStyle(Color(red: 0.75, green: 0.22, blue: 0.1))
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .disabled(stopping)
            .help("End the control at once")
            .accessibilityIdentifier("controlled-stop")
        }
        .foregroundStyle(.white)
        .padding(.leading, Space.l).padding(.trailing, Space.s).padding(.vertical, Space.s)
        .background(Capsule().fill(Color(red: 0.86, green: 0.30, blue: 0.13)))
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("controlled-banner")
    }
}

/// Who's controlling this Mac opens their profile in the main window (MB-660): the banner is a panel of its own, with no
/// openURL of the app's, so it goes the way a terminal's links do.
private struct OpensProfile: ViewModifier {
    let person: String?

    func body(content: Content) -> some View {
        if let person, !person.isEmpty {
            content
                .clickable()
                .help("@\(person)'s profile")
                .onTapGesture {
                    NSApp.activate()
                    NotificationCenter.default.post(name: .openBoardLink, object: Ref.member(person))
                }
                .accessibilityAddTraits(.isLink)
        } else {
            content
        }
    }
}
