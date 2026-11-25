import SwiftUI

/// The name as the brand draws it (brand v2, route A "Point": channel 31330, MB-800): the outlined SVGs in the asset
/// catalog, day in black and night in white as appearance variants, from ios/Tools/brand-assets.py. The wordmark's Geist
/// lives inside the art, outlined.
struct BrandLogo: View {
    enum Kind: String {
        case lockup = "BrandLockup", stacked = "BrandLockupStacked"

        /// Each file carries its clear space: the file's height over the logo's own
        var withClearSpace: CGFloat {
            switch self {
            case .lockup: 149.21 / 93
            case .stacked: 328.13 / 246.86
            }
        }
    }

    let kind: Kind
    /// The logo's own height, clear space not counted (the brand's minimums: the lockup 24 px, the mark 16)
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
                (Text("Version ").font(.footnote) + Text(version).font(.mono(.footnote))).foregroundStyle(.secondary)   // a version is data: Mono
            }
        }
        .frame(maxWidth: .infinity)
    }
}
