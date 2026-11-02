import SwiftUI
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

// The app's text styles once more, as the test module's own (shared with the Mac's tests). Support/Type.swift's
// `Font.body`, `.caption`, … shadow SwiftUI's inside the app, where they're the module's own; a test imports both
// modules' and Swift only prefers the current module's, so `.font(.headline)` here was ambiguous. These are the app's
// styles, so renders draw in the app's fonts.
extension Font {
    static var largeTitle: Font { TypeStyle.largeTitle.font }
    static var title: Font { TypeStyle.title.font }
    static var title2: Font { TypeStyle.title2.font }
    static var title3: Font { TypeStyle.title3.font }
    static var headline: Font { TypeStyle.headline.font }
    static var body: Font { TypeStyle.body.font }
    static var callout: Font { TypeStyle.callout.font }
    static var subheadline: Font { TypeStyle.subheadline.font }
    static var footnote: Font { TypeStyle.footnote.font }
    static var caption: Font { TypeStyle.caption.font }
    static var caption2: Font { TypeStyle.caption2.font }
}
