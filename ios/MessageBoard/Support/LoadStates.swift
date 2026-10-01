import SwiftUI

// Every screen has its loading, error and offline state, each with one next step (ui-rules.md,
// rule 9): a spinner the first time, "Can't load" or "You're offline" with Try Again when there's
// nothing to show, and a slim banner with Retry when what's on screen is older than the board.
// Shared with the Mac (SwiftUI only).

/// Why a load failed, in words for a person, and whether it's the connection.
struct LoadFailure: Equatable {
    let message: String
    let offline: Bool

    init(_ error: Error) {
        let offlineCodes: Set<URLError.Code> = [.notConnectedToInternet, .networkConnectionLost, .timedOut,
                                                .cannotConnectToHost, .cannotFindHost, .dnsLookupFailed,
                                                .internationalRoamingOff, .dataNotAllowed]
        if let e = error as? URLError, offlineCodes.contains(e.code) {
            offline = true
            message = e.code == .notConnectedToInternet || e.code == .dataNotAllowed
                ? "This device is offline." : "The board isn't answering."
        } else {
            offline = false
            message = error.localizedDescription
        }
    }

    init(message: String, offline: Bool) {
        self.message = message
        self.offline = offline
    }

    var title: String { offline ? "You're offline" : "Can't load" }
    var icon: String { offline ? "wifi.slash" : "exclamationmark.triangle" }
}

/// Loading for the first time.
struct LoadingView: View {
    var body: some View {
        ProgressView("Loading…").controlSize(.large).accessibilityIdentifier("loading")
    }
}

/// Nothing to show because loading failed: what happened, and Try Again. (Drawn like
/// ContentUnavailableView, in plain SwiftUI, so it renders the same everywhere.)
struct LoadFailedView: View {
    let failure: LoadFailure
    let retry: () async -> Void
    @State private var trying = false

    var body: some View {
        VStack(spacing: Space.m) {
            Image(systemName: failure.icon).font(.system(size: 44, weight: .regular)).foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(failure.title).font(.title2.bold())
            Text(failure.offline ? "\(failure.message) It tries again by itself when you're back." : failure.message)
                .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button {
                Task { trying = true; await retry(); trying = false }
            } label: {
                if trying { ProgressView() } else { Text("Try Again") }
            }
            .buttonStyle(.borderedProminent).clickable()
            .disabled(trying)
            .padding(.top, Space.xs)
        }
        .padding(Space.xl)
        .frame(maxWidth: 420)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("load-failed")
    }
}

/// What's on screen may be out of date: the last refresh failed. Slim, at the top, with Retry.
struct StaleBanner: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let failure: LoadFailure
    let retry: () async -> Void
    @State private var trying = false

    var body: some View {
        HStack(spacing: Space.s) {
            Image(systemName: failure.icon).foregroundStyle(Tone.needsYou)
            Text(failure.offline ? "Offline: this may be out of date" : "Couldn't refresh: \(failure.message)")
                .lineLimit(typeSize.isAccessibilitySize ? 5 : 2)
            Spacer(minLength: Space.s)
            Button {
                Task { trying = true; await retry(); trying = false }
            } label: {
                if trying { ProgressView().controlSize(.small) } else { Text("Retry").fontWeight(.semibold) }
            }
            .buttonStyle(.plain).foregroundStyle(.tint).clickable()
            #if os(iOS)
            .frame(minWidth: 44, minHeight: 44)
            #endif
            .disabled(trying)
        }
        .font(.footnote)
        .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Retry") { Task { await retry() } }
        .accessibilityIdentifier("stale-banner")
    }
}
