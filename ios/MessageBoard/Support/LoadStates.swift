import SwiftUI
#if canImport(OpenAPIRuntime)
import OpenAPIRuntime
#endif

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
        let error = Self.cause(of: error)
        if let e = Self.urlError(in: error), offlineCodes.contains(e.code) {
            offline = true
            message = e.code == .notConnectedToInternet || e.code == .dataNotAllowed
                ? "This device is offline." : "The board isn't answering."
        } else {
            offline = false
            message = error.localizedDescription
        }
    }

    /// The error under API v1's wrapping: its client reports "Client encountered an error invoking
    /// the operation …, caused by Transport threw an error …" with the whole chain in it, which is
    /// what the iPad showed offline instead of "You're offline" (thread 1018).
    static func cause(of error: Error) -> Error {
        #if canImport(OpenAPIRuntime)
        if let e = error as? ClientError { return cause(of: e.underlyingError) }
        #endif
        return error
    }

    /// The connection error in an error or the ones it was caused by, if there is one.
    static func urlError(in error: Error) -> URLError? {
        if let e = error as? URLError { return e }
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain { return URLError(URLError.Code(rawValue: ns.code)) }
        if let inner = ns.userInfo[NSUnderlyingErrorKey] as? Error { return urlError(in: inner) }
        return nil
    }

    init(message: String, offline: Bool) {
        self.message = message
        self.offline = offline
    }

    var title: String { offline ? "You're offline" : "Can't load" }
    var icon: String { offline ? "wifi.slash" : "exclamationmark.triangle" }
}

/// Loading for the first time: the mark lighting (brand v1), and what it's doing.
struct LoadingView: View {
    var body: some View {
        VStack(spacing: Space.m) {
            MarkLoader().controlSize(.large)
            Text("Loading…").font(.callout).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Loading…")
        .accessibilityIdentifier("loading")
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
                if trying { MarkLoader() } else { Text("Try Again") }
            }
            .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink).clickable()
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

/// Loading one part of a list for the first time (a sidebar's channels).
struct LoadingRow: View {
    var body: some View {
        HStack(spacing: Space.s) {
            MarkLoader().controlSize(.small)
            Text("Loading…").foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("loading-row")
    }
}

/// Nothing loaded in one part of a list (a sidebar's channels): what happened and Retry, as a row
/// in that part, so the rows that don't need the board (Today, Inbox) stay clear of it.
struct LoadFailedRow: View {
    let failure: LoadFailure
    let retry: () async -> Void
    @State private var trying = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            Image(systemName: failure.icon).foregroundStyle(.secondary).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(failure.title).font(.subheadline.weight(.semibold))
                Text(failure.offline ? "It tries again by itself when you're back." : failure.message)
                    .font(.footnote).foregroundStyle(.secondary).lineLimit(3)
            }
            Spacer(minLength: Space.s)
            Button {
                Task { trying = true; await retry(); trying = false }
            } label: {
                if trying { MarkLoader().controlSize(.small) } else { Text("Retry").fontWeight(.semibold) }
            }
            .buttonStyle(.borderless).foregroundStyle(.tint).clickable()
            #if os(iOS)
            .frame(minWidth: 44, minHeight: 44)
            #endif
            .disabled(trying)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("load-failed-row")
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
                if trying { MarkLoader().controlSize(.small) } else { Text("Retry").fontWeight(.semibold) }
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
