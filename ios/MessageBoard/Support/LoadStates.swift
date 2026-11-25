import SwiftUI
#if canImport(OpenAPIRuntime)
import OpenAPIRuntime
#endif

// Every screen has its loading, error and offline state, each with one next step (ui-rules.md,
// rule 9): a spinner the first time, "Can't load" or "You're offline" with Try Again when there's
// nothing to show, and a slim banner with Retry when what's on screen is older than the board.
// Shared with the Mac (SwiftUI only).

/// Why something failed, in words for a person, and whether it's the connection. The apps' one way to
/// say an error (James, channel 1018 [14080]): every error a person sees goes through it, `message` alone
/// or `line("Couldn't answer", error)`, never `error.localizedDescription` or `"\(error)"`, which put an
/// OpenAPI client's whole chain in a toast (tests/test_app_errors.py). Logs may keep the full error.
struct LoadFailure: Equatable {
    let message: String
    let offline: Bool

    init(_ error: Error) {
        let error = Self.cause(of: error)
        if let e = Self.urlError(in: error), let words = Self.connection[e.code] {
            offline = true
            message = words
        } else {
            offline = false
            message = Self.words(error)
        }
    }

    /// What failed, then why: "Couldn't answer: Lost the connection."
    static func line(_ failed: String, _ error: Error) -> String {
        "\(failed): \(LoadFailure(error).message)"
    }

    /// The connection's errors: this device offline, a connection that went (iOS sent on one that had
    /// gone, -1005), or a board that doesn't answer.
    static let connection: [URLError.Code: String] = [
        .networkConnectionLost: "Lost the connection.",
        .notConnectedToInternet: "This device is offline.", .dataNotAllowed: "This device is offline.",
        .internationalRoamingOff: "This device is offline.",
        .timedOut: "The board isn't answering.", .cannotConnectToHost: "The board isn't answering.",
        .cannotFindHost: "The board isn't answering.", .dnsLookupFailed: "The board isn't answering.",
    ]

    /// Anything but the connection: an error made to be read (core's refusal as BoardV1.Failure or
    /// APIError, the app's own) in its own words; any other error's description to its first sentence.
    /// Never a debug chain (`Error Domain=… UserInfo=…`).
    static func words(_ error: Error) -> String {
        if let said = (error as? LocalizedError)?.errorDescription { return plain(said) }
        return firstSentence(error.localizedDescription)
    }

    /// Words without the debug chain a description can carry, and never nothing.
    static func plain(_ text: String) -> String {
        var text = text
        if let chain = text.range(of: "Error Domain=") { text = String(text[..<chain.lowerBound]) }
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? "Something went wrong." : text
    }

    /// A description to its first sentence: "The network connection was lost." Foundation's "The
    /// operation couldn't be completed. (X error 1.)" says nothing, so that's "Something went wrong."
    static func firstSentence(_ text: String) -> String {
        var text = plain(text)
        if let end = text.firstIndex(where: \.isNewline) { text = String(text[..<end]) }
        for vague in ["The operation couldn’t be completed.", "The operation couldn't be completed."] where text.hasPrefix(vague) {
            let rest = text.dropFirst(vague.count).trimmingCharacters(in: .whitespaces)
            text = rest.isEmpty || rest.hasPrefix("(") ? "Something went wrong." : rest
        }
        var i = text.startIndex
        while i < text.endIndex {
            let next = text.index(after: i)
            if ".?!".contains(text[i]), next == text.endIndex || text[next] == " " {
                text = String(text[..<next])
                break
            }
            i = next
        }
        text = text.trimmingCharacters(in: CharacterSet(charactersIn: " ,:;"))
        guard let first = text.first, let last = text.last else { return "Something went wrong." }
        text = first.uppercased() + text.dropFirst()
        return ".?!…".contains(last) ? text : text + "."
    }

    /// The error under API v1's wrapping: its client reports "Client encountered an error invoking
    /// the operation …, caused by Transport threw an error …" with the whole chain in it, which is
    /// what the iPad showed offline instead of "You're offline" (channel 1018).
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

/// Something you did didn't go through: one short line by it, what failed and why
/// (`LoadFailure.line`), with Try again where it can be tried again (James, channel 1018 [14080]).
struct FailedLine: View {
    let text: String
    var retry: (() async -> Void)?
    @State private var trying = false
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        // the largest sizes: Try again under the words, which get the width
        let big = typeSize.isAccessibilitySize
        let layout = big ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Space.s))
        layout {
            Label { Text(text).foregroundStyle(.secondary).lineLimit(big ? 4 : 2) } icon: {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
            }
            if !big { Spacer(minLength: Space.s) }
            if let retry {
                Button {
                    Task { trying = true; await retry(); trying = false }
                } label: {
                    if trying { MarkLoader().controlSize(.small) } else { Text("Try again").fontWeight(.semibold) }
                }
                .buttonStyle(.borderless).foregroundStyle(Tone.new).clickable()
                #if os(iOS)
                .frame(minHeight: 44)
                #endif
                .disabled(trying)
            }
        }
        .font(.caption)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("failed-line")
    }
}

/// What you sent is being sent again by itself, after a lost connection that took a while (TryingAgain).
struct TryingAgainLine: View {
    var body: some View {
        Text("Trying again…").font(.caption).foregroundStyle(.secondary)
            .accessibilityIdentifier("trying-again")
    }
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
            .inkButton().clickable()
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
            .buttonStyle(.borderless).foregroundStyle(Tone.new).clickable()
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
            // offline is grey, as an offline machine's dot: nothing failed; a refresh that failed is red
            Image(systemName: failure.icon).foregroundStyle(failure.offline ? Color.secondary : Tone.needsYou)
            Text(failure.offline ? "Offline: this may be out of date" : "Couldn't refresh: \(failure.message)")
                .lineLimit(typeSize.isAccessibilitySize ? 5 : 2)
            Spacer(minLength: Space.s)
            Button {
                Task { trying = true; await retry(); trying = false }
            } label: {
                if trying { MarkLoader().controlSize(.small) } else { Text("Retry").fontWeight(.semibold) }
            }
            .buttonStyle(.plain).foregroundStyle(Tone.new).clickable()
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
