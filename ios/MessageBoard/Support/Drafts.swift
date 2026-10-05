import SwiftUI

// Part-written posts, kept wherever you type until they're sent (James, thread 649 [2420]): a
// thread's reply box, a new thread's title and text, a task card's first comment. They live on this
// device (UserDefaults), so leaving the thread, switching windows or quitting the app loses nothing;
// sending empties the box, which clears its draft. Drafts left untouched for 30 days go. Shared with
// the Mac.

enum Drafts {
    private static let key = "drafts"
    private static let keepFor: TimeInterval = 30 * 86_400

    /// The draft kept for a place ("thread-649", "new-thread-title"), or "".
    static func text(_ place: String) -> String {
        (all()[place]?["text"] as? String) ?? ""
    }

    /// Keeps what's typed for a place; empty forgets it.
    static func save(_ text: String, _ place: String) {
        var drafts = all()
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            guard drafts[place] != nil else { return }
            drafts[place] = nil
        } else {
            drafts[place] = ["text": text, "at": Date.now.timeIntervalSince1970]
        }
        UserDefaults.standard.set(drafts, forKey: key)
    }

    private static func all() -> [String: [String: Any]] {
        let stored = UserDefaults.standard.dictionary(forKey: key) as? [String: [String: Any]] ?? [:]
        let cutoff = Date.now.timeIntervalSince1970 - keepFor
        return stored.filter { (($0.value["at"] as? Double) ?? 0) > cutoff }
    }
}

extension View {
    /// Brings back this place's draft when the box shows (if it's empty) and keeps every change.
    func keepsDraft(_ text: Binding<String>, place: String) -> some View {
        modifier(KeepsDraft(text: text, place: place))
    }
}

private struct KeepsDraft: ViewModifier {
    @Binding var text: String
    let place: String

    func body(content: Content) -> some View {
        content
            .task(id: place) {                         // a new place (another thread in the same view): its own draft
                let kept = Drafts.text(place)
                if text.isEmpty, !kept.isEmpty { text = kept }
            }
            .onChange(of: text) { _, now in Drafts.save(now, place) }
    }
}
