import SwiftUI

// Part B's additions to the shared row menus (RefTarget, RefMenuItems: RefLink.swift, MB-660): the kinds its rows
// name beyond a person, a channel and a thread, and links that leave the sheet they're in.

extension RefTarget {
    /// a machine and its node, by name
    static func machine(_ name: String) -> RefTarget {
        RefTarget(name, Ref.machine(name), symbol: RefKind.machine.glyph)
    }

    /// a run, by its number
    static func run(_ id: Int) -> RefTarget {
        RefTarget("run_\(id)", Ref.run(String(id)), symbol: RefKind.run.glyph)
    }

    /// an extension, by its id; a publisher's "jamescalam/youtube" by its own part, as ExtensionId has it
    static func ext(_ id: String) -> RefTarget {
        let own = id.split(separator: "/").last.map(String.init) ?? id
        return RefTarget(own, Ref.ext(own), symbol: RefKind.ext.glyph)
    }
}

/// Links in a sheet or a popover go where they say with it out of the way first, rather than opening behind it: a
/// post's links (openURL) and RefLinks (closeCardSheet) alike (MB-660).
struct LinksLeaveSheet: ViewModifier {
    @Environment(\.openURL) private var openURL
    @Environment(\.dismiss) private var dismiss

    func body(content: Content) -> some View {
        content
            .environment(\.openURL, OpenURLAction { url in
                dismiss()
                openURL(url)
                return .handled
            })
            .environment(\.closeCardSheet) { dismiss() }
    }
}

extension View {
    /// its links leave the sheet or popover it's in (LinksLeaveSheet)
    func linksLeaveSheet() -> some View { modifier(LinksLeaveSheet()) }
}
