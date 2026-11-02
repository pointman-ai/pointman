import CoreText
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

// Brand v2's type (MB-800): Geist for words, captions included (with tabular digits), Geist Mono for section labels and
// for data: times, durations, badges' counts, versions, sizes, machine names, #channel and post refs, code
// (board-docs/brand-v2/route-a/system/tokens.json, type.styles). Both apps bundle the faces: ios/Fonts, made by
// ios/Tools/make-fonts.py, one family name per typeface so `.weight()`, `.bold()` and markdown's bold find each face.
// Shared with the Mac (SwiftUI only).
//
// SwiftUI's text styles are Geist's here. The `Font.body`, `.caption`, … below shadow SwiftUI's own (Swift prefers a
// module's declaration to an imported one of the same name and type), so every `.font(.caption)`,
// `.font(.headline.weight(.semibold))` and `Font.callout` in both apps takes the brand's face, weight and size with no
// call site changed, and new ones do too. Sizes are iOS's at the default text size, which Dynamic Type scales
// (`relativeTo:`), and the Mac's own, which AppZoom scales. A theme that sets its own type (`font`, Hackerman's
// monospaced) still gets it: the styles follow TypeLook. Test targets import both modules' styles, so they shadow them
// once more (MessageBoardTests/TypeShadows.swift).
//
// - Tracking and line height aren't a font's: `.typeStyle(_:)` sets them with the font where they show most (titles,
//   names, post bodies, section labels).
// - Data is `.mono(.caption)`, never `.monospaced()` (SwiftUI's swaps Geist for SF Mono), on a Text that is only data
//   (a row's time, the run line, CountBadge, a machine's name, RefChip's #channel or post): a line that mixes words and
//   data stays Geist. Prose is never Mono; a missed data site falls back to Geist with aligned digits.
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
    var mono: Bool { self == .label }

    /// tabular digits, so times and counts in a caption line up though it's Geist
    var tabular: Bool {
        switch self {
        case .footnote, .caption, .caption2: true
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

    /// The tracking in points at the default text size, for `.tracking(_:)` on a Text that keeps its own font (none in
    /// a theme's own type but `label`'s: TypeLook).
    var kern: CGFloat { TypeLook.shared.tracking(self) * size }

    /// line height over the size; nil: the face's own
    var lineHeight: CGFloat? { self == .body ? 1.55 : nil }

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

    /// Its font in the theme in use's type (TypeLook): Geist, or what the theme's `font` asks for. Read in a view's
    /// body, the view redraws when that changes.
    var font: Font { TypeLook.shared.font(self) }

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

    /// The face family AppKit and UIKit measure it in: `GeistMono` for a mono style or a monospaced theme, else `Geist`.
    var faceFamily: String { mono || TypeLook.shared.design == .monospaced ? "GeistMono" : "Geist" }

    fileprivate static func font(_ family: String, _ style: TypeStyle) -> Font {
        _ = Typeface.loaded
        let custom = Font.custom(family, size: style.size, relativeTo: style.relative)
        let font = style.tabular ? custom.monospacedDigit() : custom
        return style.weight == .regular ? font : font.weight(style.weight)
    }
}

/// The two typefaces' family names (ios/Fonts).
enum Typeface {
    static let sans = "Geist"
    static let mono = "Geist Mono"

    /// The bundled faces, loaded here where the app's Info.plist didn't load them (UIAppFonts, ATSApplicationFontsPath):
    /// a harness built from the app's sources with an Info.plist of its own (keys-smoke, render-bench), whose bundle has
    /// them in a Fonts folder or at its top. True once Geist is there.
    static let loaded: Bool = {
        let probe = CTFontCreateWithName("Geist-Regular" as CFString, 12, nil)
        if CTFontCopyPostScriptName(probe) as String == "Geist-Regular" { return true }
        let inFolder = Bundle.main.urls(forResourcesWithExtension: "ttf", subdirectory: "Fonts") ?? []
        let found = inFolder.isEmpty ? Bundle.main.urls(forResourcesWithExtension: "ttf", subdirectory: nil) ?? [] : inFolder
        let urls = found.filter { $0.lastPathComponent.hasPrefix("Geist") }
        guard !urls.isEmpty else { return false }
        CTFontManagerRegisterFontURLs(urls as CFArray, .process, true, nil)
        return true
    }()
}

/// The type the theme in use asks for (its `font`): Geist when it names none, Geist Mono in every style for
/// `monospaced` (Hackerman), and for `rounded` or `serif` the system font in that design at the system's sizes, as before
/// brand v2. `lookPalette` sets it from the theme it shows, so it follows Automatic's day and night themes as the scheme
/// changes; it's observed, as ActiveLook is for Tone, so a view that reads a style's font redraws when it changes.
@Observable final class TypeLook {
    static let shared = TypeLook()

    /// nil: Geist
    private(set) var design: Font.Design?

    private init() {
        // until a theme shows: the theme in use, in the system's light or dark
        design = Self.normal(ActiveLook.shared.shown(Self.systemScheme).font)
    }

    /// Takes the type of the theme `lookPalette` shows.
    func use(_ font: Font.Design?) {
        let next = Self.normal(font)
        if next != design { design = next }
    }

    func font(_ style: TypeStyle) -> Font {
        switch design {
        case nil: Self.geist[style]!
        case .monospaced?: Self.geistMono[style]!
        case let other?: .system(style.relative, design: other)
        }
    }

    /// A style's tracking in em: brand v2's in Geist; in a theme's own type only `label`'s.
    func tracking(_ style: TypeStyle) -> CGFloat { design == nil || style == .label ? style.tracking : 0 }

    /// Its type's own line height over its size: Geist's and Geist Mono's (hhea: 1005 up, 295 down, no gap, on
    /// 1000), or about the system font's.
    var natural: CGFloat { design == nil || design == .monospaced ? 1.3 : 1.2 }

    /// every style in Geist (`label` in Geist Mono), and every style in Geist Mono
    private static let geist = Dictionary(uniqueKeysWithValues: TypeStyle.allCases.map {
        ($0, TypeStyle.font($0.mono ? Typeface.mono : Typeface.sans, $0))
    })
    static let geistMono = Dictionary(uniqueKeysWithValues: TypeStyle.allCases.map {
        ($0, TypeStyle.font(Typeface.mono, $0))
    })

    private static func normal(_ design: Font.Design?) -> Font.Design? { design == .default ? nil : design }

    private static var systemScheme: ColorScheme {
        #if os(macOS)
        NSAppearance.currentDrawing().bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? .dark : .light
        #else
        UITraitCollection.current.userInterfaceStyle == .dark ? .dark : .light
        #endif
    }
}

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
    /// section labels (NEEDS YOU, AGENTS): `.typeStyle(.label)` adds the capitals and the +0.14 em
    static var label: Font { TypeStyle.label.font }

    /// A style's size and weight in Geist Mono, in every theme: code, paths, commands, keys, ids.
    static func mono(_ style: TypeStyle) -> Font { TypeLook.geistMono[style]! }

    /// Geist Mono at a size of its own, which the text size doesn't change: a key cap, a viewer's own zoom.
    static func mono(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        _ = Typeface.loaded
        return .custom(Typeface.mono, fixedSize: size).weight(weight)
    }

    /// A small control's label (`.controlSize(.small)`), at the system's size for one: the root's default font (`.body`,
    /// so text that names no style is Geist) would otherwise draw it body-size. The Mac's 11 pt (AppZoom scales it), or
    /// iOS's subheadline (Dynamic Type does), in the theme's type.
    static var smallControl: Font {
        #if os(macOS)
        let size = NSFont.systemFontSize(for: .small)
        return switch TypeLook.shared.design {
        case nil: .sans(size: size)
        case .monospaced?: .mono(size: size)
        case let other?: .system(size: size, design: other)
        }
        #else
        return .subheadline
        #endif
    }

    /// Geist at a size of its own, which the text size doesn't change: initials that scale with their avatar.
    static func sans(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        _ = Typeface.loaded
        return .custom(Typeface.sans, fixedSize: size).weight(weight)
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
        let type = TypeLook.shared, size = style.size * scale
        content.font(style.font)
            .tracking(type.tracking(style) * size)
            .lineSpacing(style.lineHeight.map { ($0 - type.natural) * size } ?? 0)
            .textCase(style == .label ? .uppercase : nil)
    }
}

#if canImport(UIKit)
extension TypeStyle {
    /// The style's face as UIKit's: for what UIKit draws or measures (navigation bars, a table's column widths),
    /// scaled for a text size.
    func uiFont(compatibleWith traits: UITraitCollection? = nil, weight: Font.Weight? = nil) -> UIFont {
        let face = Self.face(faceFamily, weight ?? self.weight)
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
