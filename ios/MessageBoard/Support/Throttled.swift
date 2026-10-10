import SwiftUI

/// A reload set off by a value that can change many times a second (each event's revision): it runs
/// after a short wait, then at most once per `every` while the value keeps changing, the last change
/// always covered (MB-311: Inbox reloaded for every page of events, a channel's list for each post).
/// Shared with the iPhone and iPad.
private struct ThrottledReload<V: Equatable>: ViewModifier {
    let value: V
    let every: Duration
    let action: () async -> Void
    @State private var pending: Task<Void, Never>?
    @State private var last = ContinuousClock.now - .seconds(3600)

    func body(content: Content) -> some View {
        content.onChange(of: value) { _, _ in
            guard pending == nil else { return }          // the one waiting covers this change too
            let since = ContinuousClock.now - last
            let wait = since >= every ? Duration.milliseconds(300) : every - since
            pending = Task {
                try? await Task.sleep(for: wait)
                pending = nil
                last = .now
                if !Task.isCancelled { await action() }
            }
        }
        .onDisappear { pending?.cancel(); pending = nil }
    }
}

extension View {
    /// `action` when `value` changes, at most once per `every` (the first after 0.3 s).
    func reload<V: Equatable>(on value: V, every: Duration = .seconds(3), _ action: @escaping () async -> Void) -> some View {
        modifier(ThrottledReload(value: value, every: every, action: action))
    }
}
