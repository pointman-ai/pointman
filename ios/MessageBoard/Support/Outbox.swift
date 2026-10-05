import SwiftUI

// Never lose a post quietly: a reply shows in the thread the moment you send it, greyed until the
// board has it. If it can't be sent it stays there as "Not sent", with Retry, until you retry,
// edit or delete it, even if you leave the thread. Shared with the Mac (SwiftUI only).

/// A file already uploaded for a post that hasn't been sent yet.
struct OutgoingFile: Equatable {
    let name: String
    let kind: String
    let assetId: Int
    let versionId: Int
}

/// A reply on its way to the board, or one that didn't get there.
struct OutgoingPost: Identifiable, Equatable {
    let id = UUID()
    let body: String
    let files: [OutgoingFile]
    /// why it wasn't sent; nil while it's sending
    var failed: String?
}

extension AppModel {
    /// Puts a reply in the thread's outbox and returns its id; `deliver` sends it.
    func queue(_ body: String, files: [OutgoingFile], in thread: Int) -> UUID {
        let post = OutgoingPost(body: body, files: files)
        outbox[thread, default: []].append(post)
        return post.id
    }

    /// Sends a queued reply (again, for Retry). The board's copy comes back; the caller takes the
    /// post out of the outbox as it shows that copy (one animated swap). On failure it stays,
    /// marked "Not sent".
    func deliver(_ id: UUID, in thread: Int) async -> Message? {
        guard let api, let post = outbox[thread]?.first(where: { $0.id == id }) else { return nil }
        setFailed(nil, id, in: thread)
        do {
            let m = try await api.reply(in: thread, body: post.body,
                                        attachments: post.files.map { ($0.assetId, Optional($0.versionId)) })
            return m
        } catch {
            setFailed(error.localizedDescription, id, in: thread)
            return nil
        }
    }

    /// Takes a post out of the outbox (Edit puts it back in the reply box; Delete drops it).
    func unqueue(_ id: UUID, in thread: Int) -> OutgoingPost? {
        guard let i = outbox[thread]?.firstIndex(where: { $0.id == id }) else { return nil }
        return outbox[thread]?.remove(at: i)
    }

    private func setFailed(_ reason: String?, _ id: UUID, in thread: Int) {
        guard let i = outbox[thread]?.firstIndex(where: { $0.id == id }) else { return }
        outbox[thread]?[i].failed = reason
    }
}

/// Your post as it goes: greyed while it's sending; if it couldn't be sent, "Not sent" with why,
/// and Retry, Edit (back into the reply box) or Delete.
struct OutgoingRow: View {
    let post: OutgoingPost
    let me: Member?
    var onRetry: () -> Void
    var onEdit: () -> Void
    var onDelete: () -> Void

    #if os(macOS)
    private let avatar: CGFloat = 34, inset: CGFloat = 16, name = Font.body.weight(.semibold)
    #else
    private let avatar: CGFloat = 36, inset: CGFloat = 12, name = Font.subheadline.weight(.semibold)
    #endif

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Avatar(member: me, size: avatar)
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(me?.name ?? "You").font(name)
                    if post.failed == nil {
                        Text("Sending…").font(.caption).foregroundStyle(.secondary)
                    } else {
                        Label("Not sent", systemImage: "exclamationmark.circle.fill")
                            .font(.caption.weight(.semibold)).foregroundStyle(Tone.needsYou)
                    }
                }
                if !post.body.isEmpty { MessageText(text: post.body) }
                if !post.files.isEmpty {
                    Label(post.files.map(\.name).joined(separator: ", "), systemImage: "paperclip")
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                if let failed = post.failed {
                    Text(failed).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    HStack(spacing: 8) {
                        Button("Retry", action: onRetry).buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                            .accessibilityIdentifier("retry-post")
                        Button("Edit", action: onEdit).buttonStyle(.bordered)
                            .help("Put it back in the reply box")
                        Button("Delete", role: .destructive, action: onDelete).buttonStyle(.bordered)
                    }
                    .clickable()
                    #if os(macOS)
                    .controlSize(.small)
                    #endif
                    .padding(.top, 2)
                }
            }
            .opacity(post.failed == nil ? 0.5 : 1)
        }
        .padding(.horizontal, inset).padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(post.failed == nil ? Color.clear : Tone.needsYou.opacity(Fill.card))
        .accessibilityIdentifier(post.failed == nil ? "sending-post" : "unsent-post")
    }
}

/// Under the composer's files when some didn't upload: Send waits until they're retried or
/// removed, so a post never goes out quietly missing a file.
struct FailedUploads: View {
    let count: Int
    @Binding var pending: [PendingUpload]

    var body: some View {
        HStack(spacing: 12) {
            Label(count == 1 ? "1 file didn't upload" : "\(count) files didn't upload",
                  systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(Tone.needsYou)
            Spacer(minLength: 0)
            Button { for p in pending where p.error != nil { p.retry() } } label: { target("Retry") }
            Button { pending.removeAll { $0.error != nil } } label: { target("Remove") }
        }
        .font(.footnote.weight(.semibold))
        .buttonStyle(.plain).foregroundStyle(.tint).clickable()
        .accessibilityIdentifier("failed-uploads")
    }

    private func target(_ title: String) -> some View {
        #if os(macOS)
        Text(title)
        #else
        Text(title).frame(minHeight: 44).contentShape(Rectangle())
        #endif
    }
}
