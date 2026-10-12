import SwiftUI
import XCTest
@testable import MessageBoard

/// Brand v1 (thread 7991): where the app shows its name, the pairing screen and Settings' header, light,
/// dark and at AX3, as PNGs in BRAND_PROOF_DIR (TEST_RUNNER_BRAND_PROOF_DIR). Skipped without it.
@MainActor
final class BrandLogoRenderTests: XCTestCase {
    func testRenderPairing() async throws { try await shoot("pairing") { PairingView() } }

    func testRenderSettingsHeader() async throws { try await shoot("settings") { SettingsView() } }

    /// The three logos, day and night, from the catalog (the art itself is checked by eye in the renders)
    func testLogosAreInTheCatalog() {
        for kind in [BrandLogo.Kind.wordmark, .lockup, .stacked] {
            for style in [UIUserInterfaceStyle.light, .dark] {
                let image = UIImage(named: kind.rawValue, in: nil, compatibleWith: UITraitCollection(userInterfaceStyle: style))
                XCTAssertNotNil(image, "\(kind.rawValue) (\(style == .dark ? "night" : "day")) missing")
                if let image { XCTAssertGreaterThan(image.size.width, image.size.height) }   // every lockup is wider than tall
            }
        }
    }

    private func shoot(_ name: String, _ make: () -> some View) async throws {
        guard let dir = ProcessInfo.processInfo.environment["BRAND_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("BRAND_PROOF_DIR not set")
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let looks: [(String, UIUserInterfaceStyle, DynamicTypeSize, UIContentSizeCategory)] = [
            ("light", .light, .large, .large), ("dark", .dark, .large, .large),
            ("light-ax3", .light, .accessibility3, .accessibilityExtraLarge),
        ]
        for (look, style, size, category) in looks {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            let host = UIHostingController(rootView: make().environment(AppModel()).dynamicTypeSize(size))
            host.traitOverrides.preferredContentSizeCategory = category
            window.rootViewController = host
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(1.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("ios-\(name)-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}
