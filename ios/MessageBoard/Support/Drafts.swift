import SwiftUI

// Part-written posts, kept wherever you type until they're sent (James, channel 649 [2420]): a
// channel's reply box, a new channel's title and text, a task card's first comment. They live on this
// device (UserDefaults), so leaving the channel, switching windows or quitting the app loses nothing;
// sending empties the box, which clears its draft. Drafts left untouched for 30 days go. Shared with
// the Mac.

enum Drafts {
    private static let key = "drafts"
    private static let keepFor: TimeInterval = 30 * 86_400

    /// The draft kept for a place, or "": a channel's is "thread-649" and a thread's "side-1170" (its first post), as an
    /// app from before the flatter board keeps them, so a part-written post is there whichever app opens next.
    static func text(_ place: String) -> String {
        (all()[place]?["text"] as? String) ?? ""
    }

    static func place(channel: Int) -> String { "thread-\(channel)" }
    static func place(thread root: Int) -> String { "side-\(root)" }

    /// The other place a DM's thread is kept in: it was a thread of its own, with the root's number, before the DMs with
    /// the same people became one channel. Not the DM's oldest, whose number the DM's own box has (flatter-board.md, "Old
    /// DMs merge"); nor a channel's thread, whose root was never one. Ids come from one sequence, so no other channel has
    /// a post's number.
    static func before(thread root: Int, in channel: Int, dm: Bool) -> String? { dm && root != channel ? place(channel: root) : nil }

    /// Keeps what's typed for a place; empty forgets it, and so does a secret's value (`/secrets add NAME value`
    /// pasted whole), which the reply box seals at once and never keeps (James, channel 7431 [13773]).
    static func save(_ text: String, _ place: String) {
        var drafts = all()
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || SecretCommand.holdsValue(text) {
            guard drafts[place] != nil else { return }
            drafts[place] = nil
        } else {
            drafts[place] = ["text": text, "at": Date.now.timeIntervalSince1970]
        }
        UserDefaults.standard.set(drafts, forKey: key)
    }

    /// What a box may keep of `text`: nothing for a form verb with a key typed after its label (`/rota add work sk-ant-…`,
    /// which the box refuses to send: MB-1190), before the refusal or after it, as for a secret's value.
    @MainActor static func keepable(_ text: String, model: AppModel?) -> String {
        guard text.hasPrefix("/"), let model,
              ExtensionForms.keyInLine(text, forms: model.extensionForms, commands: model.boardCommands, nodes: model.nodes ?? []) != nil
        else { return text }
        return ""
    }

    private static func all() -> [String: [String: Any]] {
        let stored = UserDefaults.standard.dictionary(forKey: key) as? [String: [String: Any]] ?? [:]
        let cutoff = Date.now.timeIntervalSince1970 - keepFor
        return stored.filter { (($0.value["at"] as? Double) ?? 0) > cutoff }
    }
}

extension View {
    /// Brings back this place's draft when the box shows (if it's empty) and keeps every change.
    /// `also`: another place it's kept in (a DM's thread, which was a thread of its own before DMs became one channel).
    func keepsDraft(_ text: Binding<String>, place: String, also: String? = nil) -> some View {
        modifier(KeepsDraft(text: text, place: place, also: also))
    }

    /// The files added to this place's draft (pasted, dropped or picked) stay with it while you're
    /// elsewhere in the app, still uploading (James, channel 649 [2809]; MB-179). They're kept in
    /// memory (AppModel.draftFiles), so quitting the app lets them go; the words stay.
    func keepsDraftFiles(_ pending: Binding<[PendingUpload]>, place: String) -> some View {
        modifier(KeepsDraftFiles(pending: pending, place: place))
    }
}

private struct KeepsDraftFiles: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var pending: [PendingUpload]
    let place: String

    func body(content: Content) -> some View {
        content
            .task(id: place) {
                if pending.isEmpty, let kept = model.draftFiles[place], !kept.isEmpty { pending = kept }
            }
            .onChange(of: pending.map(\.id)) { _, ids in model.draftFiles[place] = ids.isEmpty ? nil : pending }
    }
}

private struct KeepsDraft: ViewModifier {
    @Environment(AppModel.self) private var model: AppModel?
    @Binding var text: String
    let place: String
    var also: String?

    func body(content: Content) -> some View {
        content
            .task(id: place) {                         // a new place (another channel in the same view): its own draft
                var kept = Drafts.text(place)
                if kept.isEmpty, let also { kept = Drafts.text(also) }
                if text.isEmpty, !kept.isEmpty { text = kept }
            }
            .onChange(of: text) { _, typed in
                let now = Drafts.keepable(typed, model: model)
                Drafts.save(now, place)
                if let also { Drafts.save(now, also) }
            }
    }
}
