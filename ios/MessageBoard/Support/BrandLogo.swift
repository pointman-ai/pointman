import SwiftUI

/// The name as the brand draws it (route B, thread 7991): the outlined SVGs in the asset catalog, day
/// (Ember lead, Ink) and night (First Light, Snow) as appearance variants, from ios/Tools/brand-assets.py.
/// Inter Display lives only inside the art; the UI's own text stays SF.
struct BrandLogo: View {
    enum Kind: String {
        case wordmark = "BrandWordmark", lockup = "BrandLockup", stacked = "BrandLockupStacked"

        /// Each file carries its clear space (README §2): the file's height over the logo's own
        var withClearSpace: CGFloat {
            switch self {
            case .wordmark: 3055.28 / 1565.28
            case .lockup: 2868.53 / 1788
            case .stacked: 6921.48 / 5207.4
            }
        }
    }

    let kind: Kind
    /// The logo's own height, clear space not counted, as README's minimums are (16 pt, the stacked 32)
    let height: CGFloat

    init(_ kind: Kind, height: CGFloat) {
        self.kind = kind
        self.height = height
    }

    var body: some View {
        Image(kind.rawValue)
            .resizable()
            .scaledToFit()
            .frame(height: height * kind.withClearSpace)
            .accessibilityLabel("Pointman")
    }
}

/// Settings' header in both apps: the horizontal lockup, growing with the text size, and the version.
struct AboutHeader: View {
    @ScaledMetric(relativeTo: .title2) private var height: CGFloat = 20

    var body: some View {
        VStack(spacing: 2) {
            BrandLogo(.lockup, height: height)
                .accessibilityAddTraits(.isHeader)
            if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                Text("Version \(version)").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity)
    }
}
