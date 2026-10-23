import SwiftUI

// Everything the apps show that stands for something on the board opens it (MB-610; James, thread 2141
// [18715]: "every reference item (in general everywhere) should be clickable to open that referenced
// object", and [18717]). `Ref` gives each kind its pointman:// link, the ones AppModel.route(for:) reads,
// and RefLink opens one as the app opens any link: through openURL, so a task, a person, a post, a
// thread or a file goes where a post's link to it goes, on every device. Shared with the Mac.

/// The board's links to its objects, as AppModel.route(for:) reads them.
enum Ref {
    /// pointman://item/MB-123: a task. It opens when it's done or gone too, and the task says so.
    static func item(_ ref: String) -> URL { link("item", ref) }

    /// pointman://member/shipwright: someone's profile, by handle ("@shipwright" works too).
    static func member(_ handle: String) -> URL {
        link("member", (handle.hasPrefix("@") ? String(handle.dropFirst()) : handle).lowercased())
    }

    /// pointman://thread/40?post=1170: a post, in its thread.
    static func post(_ id: Int, thread: Int) -> URL { link("thread", String(thread), post: id) }

    /// pointman://thread/40
    static func thread(_ id: Int) -> URL { link("thread", String(id)) }

    /// pointman://asset/12: a file, at its latest version.
    static func asset(_ id: Int) -> URL { link("asset", String(id)) }

    /// one path segment's characters: a space or a "/" in an id is escaped, so it stays one segment
    private static let segment = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))

    private static func link(_ kind: String, _ id: String, post: Int? = nil) -> URL {
        var c = URLComponents()
        c.scheme = "pointman"
        c.host = kind
        c.percentEncodedPath = "/" + (id.addingPercentEncoding(withAllowedCharacters: segment) ?? id)
        if let post { c.queryItems = [URLQueryItem(name: "post", value: String(post))] }
        return c.url ?? URL(string: "pointman://\(kind)")!
    }
}

/// A reference that opens its object: a plain button around its label, which opens the link as the app
/// opens a post's links (openURL), says it's a link to VoiceOver, and shows the pointing hand on the Mac.
struct RefLink<Label: View>: View {
    @Environment(\.openURL) private var openURL
    /// in a card's sheet on iOS (CardSheet): it goes first, so what's opened isn't behind it
    @Environment(\.closeCardSheet) private var closeCardSheet
    let url: URL
    let label: Label

    init(_ url: URL, @ViewBuilder label: () -> Label) {
        self.url = url
        self.label = label()
    }

    var body: some View {
        Button {
            closeCardSheet?()
            openURL(url)
        } label: { label }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isLink)
            .clickable()
    }
}

extension RefLink where Label == Text {
    /// A reference as text ("MB-576", "@shipwright"), tinted as a post's links are: the theme's accent.
    init(_ title: some StringProtocol, _ url: URL) {
        self.init(url) { Text(title).foregroundColor(Tone.new) }
    }
}
