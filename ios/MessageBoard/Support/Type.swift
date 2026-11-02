import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

// Brand v2's type (MB-800): Geist for words, Geist Mono for labels, numbers, times, code and machine names
// (board-docs/brand-v2/route-a/system/tokens.json, type.styles). Both apps bundle the faces: ios/Fonts, made by
// ios/Tools/make-fonts.py, one family name per typeface so `.weight()`, `.bold()` and markdown's bold find each face.
// Shared with the Mac (SwiftUI only).
//
// SwiftUI's text styles are Geist's here. The `Font.body`, `.caption`, … below shadow SwiftUI's own (Swift prefers a
// module's declaration to an imported one of the same name and type), so every `.font(.caption)`,
// `.font(.headline.weight(.semibold))` and `Font.callout` in both apps takes the brand's face, weight and size with no
// call site changed, and new ones do too. Sizes are iOS's at the default text size, which Dynamic Type scales
// (`relativeTo:`), and the Mac's own, which AppZoom scales.
//
// - Tracking and line height aren't a font's: `.typeStyle(_:)` sets them with the font where they show most (titles,
//   names, post bodies, section labels).
// - Monospaced text is `.mono(.callout)`, never `.monospaced()`: SwiftUI's swaps Geist for SF Mono.
// - `.system(size:)` stays for SF Symbols only; text at a size of its own (an avatar's initials) is `.sans(size:)`.

enum TypeStyle: CaseIterable, Sendable {
    case largeTitle, title, title2, title3, headline, body, callout, subheadline, footnote, caption, caption2
    /// section labels: NEEDS YOU, AGENTS, MACHINES
    case label

    /// Its size at the default text size: iOS's (Dynamic Type scales it), or the Mac's (AppZoom does).
    var size: CGFloat {
        #if os(macOS)
        switch self {
        case .largeTitle: 28
        case .title: 22
        case .title2: 17
        case .title3: 15
        case .headline: 13.5
        case .body: 14
        case .callout: 13
        case .subheadline: 13
        case .footnote: 11.5
        case .caption: 11
        case .caption2, .label: 10.5
        }
        #else
        switch self {
        case .largeTitle: 34
        case .title: 28
        case .title2: 22
        case .title3: 20
        case .headline: 17
        case .body: 17
        case .callout: 16
        case .subheadline: 15
        case .footnote: 13
        case .caption: 12
        case .caption2, .label: 11
        }
        #endif
    }

    /// Geist Mono (else Geist)
    var mono: Bool {
        switch self {
        case .footnote, .caption, .caption2, .label: true
        default: false
        }
    }

    var weight: Font.Weight {
        switch self {
        case .largeTitle, .title, .title2, .title3, .headline, .caption2: .semibold
        case .callout, .footnote, .caption, .label: .medium
        case .body, .subheadline: .regular
        }
    }

    /// letter spacing, in em
    var tracking: CGFloat {
        switch self {
        case .largeTitle: -0.045
        case .title: -0.04
        case .title2: -0.03
        case .title3: -0.02
        case .headline: -0.015
        case .body, .callout: -0.01
        case .subheadline: -0.006
        case .footnote, .caption, .caption2: 0
        case .label: 0.14
        }
    }

    /// the tracking in points at the default text size, for `.tracking(_:)` on a Text that keeps its own font
    var kern: CGFloat { tracking * size }

    /// line height over the size; nil: Geist's own (`natural`)
    var lineHeight: CGFloat? { self == .body ? 1.55 : nil }

    /// Geist's line height over its size (hhea: 1005 up, 295 down, no gap, on 1000)
    static let natural: CGFloat = 1.3

    /// the system style whose Dynamic Type size it follows
    var relative: Font.TextStyle {
        switch self {
        case .largeTitle: .largeTitle
        case .title: .title
        case .title2: .title2
        case .title3: .title3
        case .headline: .headline
        case .body: .body
        case .callout: .callout
        case .subheadline: .subheadline
        case .footnote: .footnote
        case .caption: .caption
        case .caption2, .label: .caption2
        }
    }

    var font: Font { Self.font(mono ? Typeface.mono : Typeface.sans, self) }

    /// A bundled face's PostScript name, for AppKit and UIKit: `Geist` or `GeistMono` at a weight (the nearest of 400,
    /// 500, 600 and 700).
    static func face(_ family: String, _ weight: Font.Weight) -> String {
        switch weight {
        case .medium: "\(family)-Medium"
        case .semibold: "\(family)-SemiBold"
        case .bold, .heavy, .black: "\(family)-Bold"
        default: "\(family)-Regular"
        }
    }

    fileprivate static func font(_ family: String, _ style: TypeStyle) -> Font {
        let font = Font.custom(family, size: style.size, relativeTo: style.relative)
        return style.weight == .regular ? font : font.weight(style.weight)
    }
}

/// The two typefaces' family names (ios/Fonts).
enum Typeface {
    static let sans = "Geist"
    static let mono = "Geist Mono"
}

extension Font {
    static let largeTitle: Font = TypeStyle.largeTitle.font
    static let title: Font = TypeStyle.title.font
    static let title2: Font = TypeStyle.title2.font
    static let title3: Font = TypeStyle.title3.font
    static let headline: Font = TypeStyle.headline.font
    static let body: Font = TypeStyle.body.font
    static let callout: Font = TypeStyle.callout.font
    static let subheadline: Font = TypeStyle.subheadline.font
    static let footnote: Font = TypeStyle.footnote.font
    static let caption: Font = TypeStyle.caption.font
    static let caption2: Font = TypeStyle.caption2.font
    /// section labels (NEEDS YOU, AGENTS): `.typeStyle(.label)` adds the capitals and the +0.14 em
    static let label: Font = TypeStyle.label.font

    /// A style's size and weight in Geist Mono: code, paths, commands, keys, ids.
    static func mono(_ style: TypeStyle) -> Font { TypeStyle.font(Typeface.mono, style) }

    /// Geist Mono at a size of its own, which the text size doesn't change: a key cap, a viewer's own zoom.
    static func mono(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        .custom(Typeface.mono, fixedSize: size).weight(weight)
    }

    /// Geist at a size of its own, which the text size doesn't change: initials that scale with their avatar.
    static func sans(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        .custom(Typeface.sans, fixedSize: size).weight(weight)
    }
}

extension View {
    /// The style's font with its tracking and line height, and capitals for `label`: for titles, names, post bodies
    /// and section labels, where they show most.
    func typeStyle(_ style: TypeStyle) -> some View { modifier(TypeStyled(style: style)) }
}

private struct TypeStyled: ViewModifier {
    let style: TypeStyle
    /// the text size over the default, as Dynamic Type scales the style (1 on the Mac)
    @ScaledMetric private var scale: CGFloat

    init(style: TypeStyle) {
        self.style = style
        _scale = ScaledMetric(wrappedValue: 1, relativeTo: style.relative)
    }

    func body(content: Content) -> some View {
        let size = style.size * scale
        content.font(style.font)
            .tracking(style.tracking * size)
            .lineSpacing(style.lineHeight.map { ($0 - TypeStyle.natural) * size } ?? 0)
            .textCase(style == .label ? .uppercase : nil)
    }
}

#if canImport(UIKit)
extension TypeStyle {
    /// The style's face as UIKit's: for what UIKit draws or measures (navigation bars, a table's column widths),
    /// scaled for a text size.
    func uiFont(compatibleWith traits: UITraitCollection? = nil, weight: Font.Weight? = nil) -> UIFont {
        let face = Self.face(mono ? "GeistMono" : "Geist", weight ?? self.weight)
        let base = UIFont(name: face, size: size) ?? .systemFont(ofSize: size)
        return UIFontMetrics(forTextStyle: relative.uiStyle).scaledFont(for: base, compatibleWith: traits)
    }

    /// Navigation bars' titles in Geist (UIKit draws them): the large title as `largeTitle`, the inline one as
    /// `headline`, with their tracking.
    @MainActor static func styleBars() {
        let bar = UINavigationBar.appearance()
        let large = TypeStyle.largeTitle.uiFont(), inline = TypeStyle.headline.uiFont()
        bar.largeTitleTextAttributes = [.font: large, .kern: TypeStyle.largeTitle.tracking * large.pointSize]
        bar.titleTextAttributes = [.font: inline, .kern: TypeStyle.headline.tracking * inline.pointSize]
    }
}

private extension Font.TextStyle {
    var uiStyle: UIFont.TextStyle {
        switch self {
        case .largeTitle: .largeTitle
        case .title: .title1
        case .title2: .title2
        case .title3: .title3
        case .headline: .headline
        case .callout: .callout
        case .subheadline: .subheadline
        case .footnote: .footnote
        case .caption: .caption1
        case .caption2: .caption2
        default: .body
        }
    }
}
#endif
