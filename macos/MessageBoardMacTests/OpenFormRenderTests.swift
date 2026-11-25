import XCTest
import SwiftUI
@testable import Message_Board

/// The open form (MB-926) and Sign in yourself (EXT-156) as the Mac draws them in place, light and dark: `/browser add spark`
/// with its Sign-in page and rows, an agent's ask with fields, and the sign-in waiting for Save. Drawn off screen and logged
/// as PNGs (macos/Tools/render-from-log.py).
@MainActor
final class OpenFormRenderTests: XCTestCase {
    static let browser = ExtensionForm(ext: "browser", machine: "mac-m4",
                                       form: CredentialForm(id: "login", title: "Test login", item: "browser.{label}", signIn: true, open: true))

    /// Rows as James would type them: EMAIL shown, PASSWORD hidden, and one being named.
    static func typed(_ start: [CredentialField] = []) -> OpenRows {
        var rows = OpenRows(starting: start)
        if start.isEmpty {
            let first = rows.rows[0].id
            rows.rename(first, "email")
            rows.toggle(first)
            rows.set(first, value: "demo@spark.example")
            let pw = rows.add()!
            rows.rename(pw, "password")
            rows.set(pw, value: "correct horse")
        } else {
            rows.set(rows.rows[0].id, value: "https://admin.spark.example/login")
            rows.set(rows.rows[1].id, value: "demo@spark.example")
            rows.set(rows.rows[2].id, value: "correct horse")
        }
        let extra = rows.add()!
        rows.rename(extra, "otp-secret")
        return rows
    }

    static func forms() -> [(String, KeptSecretForm)] {
        var browser = SecretDraft(form: Self.browser)
        browser.label = "spark"
        browser.rows = typed()
        let first = KeptSecretForm(browser)
        first.start = "https://admin.spark.example/login"

        let ask = SecretRequest(name: "browser.spark-prod-demo", why: "to sign in to Spark's admin", by: "browserlogin", status: "open",
                                fields: [CredentialField(name: "URL", title: "Sign-in page", plain: true),
                                         CredentialField(name: "EMAIL", title: "Email", plain: true),
                                         CredentialField(name: "PASSWORD", title: "Password")])
        var askDraft = SecretRequestCard.draft(for: ask, post: 56990, thread: 40337)
        askDraft.rows = typed(ask.fields ?? [])
        let second = KeptSecretForm(askDraft)

        let third = KeptSecretForm(browser)
        third.signIn = ExtensionSignIn.State(id: "sgn_9", state: "code", prompt: "Sign in to Spark in the browser beside this form, then Save.",
                                             pane: .init(open: "signin", target: .object(["session": .string("s1")])))
        third.opened = "pane:sgn_9"                  // opened already: the render posts nothing
        return [("browser", first), ("ask", second), ("pane", third)]
    }

    func testTheOpenForm() async throws {
        let model = AppModel()
        for (name, kept) in Self.forms() {
            for scheme in [ColorScheme.light, .dark] {
                let view = SecretSheet(draft: kept.typed ?? kept.draft, kept: kept)
                    .environment(model)
                    .padding(16).frame(width: 540, height: 440)
                    .background(Color(nsColor: scheme == .dark ? .black : .white))
                    .environment(\.colorScheme, scheme)
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 540, height: 440), styleMask: [.borderless],
                                      backing: .buffered, defer: false)
                window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                let host = NSHostingView(rootView: view)
                window.contentView = host
                window.orderFront(nil)
                try await Task.sleep(for: .milliseconds(900))
                host.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: rep)
                window.orderOut(nil)
                logPNG("openform-mac-\(name)-\(scheme == .dark ? "dark" : "light")", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }
}
