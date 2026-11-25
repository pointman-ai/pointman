import SwiftUI

// Never lose a post quietly: a reply shows in the channel the moment you send it, greyed until the
// board has it. If it can't be sent it stays there as "Not sent", with Retry, until you retry,
// edit or delete it, even if you leave the channel. Its files can still be uploading: it goes once
// they're in (MB-242; James, channel 649 [3319]). Shared with the Mac (SwiftUI only).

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
    /// its files that were still uploading when you sent it
    var uploads: [PendingUpload] = []
    /// why it wasn't sent; nil while it's sending
    var failed: String?
    /// what it answers and the thread it goes in (Support/Replies.swift); nil, a plain post
    var answer: PostAnswer? = nil
    /// core refused it because the channel is archived (MB-638): the channel's view puts it back in the reply box
    var archived = false

    /// still uploading some of its files
    @MainActor var uploading: Bool { uploads.contains { $0.result == nil && $0.error == nil } }

    static func == (a: OutgoingPost, b: OutgoingPost) -> Bool {
        a.id == b.id && a.body == b.body && a.files == b.files && a.uploads.map(\.id) == b.uploads.map(\.id)
            && a.failed == b.failed && a.answer == b.answer && a.archived == b.archived
    }
}

extension AppModel {
    /// Puts a reply in the channel's outbox and returns its id; `deliver` sends it. `uploads`: its
    /// files still on their way up.
    func queue(_ body: String, files: [OutgoingFile], uploads: [PendingUpload] = [], answer: PostAnswer? = nil,
               in channel: Int) -> UUID {
        let post = OutgoingPost(body: body, files: files, uploads: uploads, answer: answer)
        outbox[channel, default: []].append(post)
        Perf.start("send-\(post.id)")                // until core's copy is back (MB-199)
        Perf.start("shown-\(post.id)")               // until it's drawn in the channel (MB-310)
        return post.id
    }

    /// Your posts that reached the channel another way first (the events stream, a reload) leave the
    /// outbox, so a post never shows twice while core's answer to the send is still on its way
    /// (MB-310). Matched one for one by text, oldest first; one that failed stays for you.
    func settleOutbox(_ channel: Int, with posts: some Sequence<Message>) {
        guard var queued = outbox[channel], !queued.isEmpty, let me = me?.id else { return }
        var changed = false
        for m in posts where m.author?.id == me {
            let body = m.body.trimmingCharacters(in: .whitespacesAndNewlines)
            if let i = queued.firstIndex(where: { $0.failed == nil && $0.body.trimmingCharacters(in: .whitespacesAndNewlines) == body }) {
                queued.remove(at: i)
                changed = true
            }
        }
        if changed { outbox[channel] = queued }
    }

    /// Sends a queued reply (again, for Retry), once its files are uploaded. The board's copy comes
    /// back; the caller takes the post out of the outbox as it shows that copy (one animated swap).
    /// On failure it stays, marked "Not sent".
    func deliver(_ id: UUID, in channel: Int) async -> Message? {
        guard let api, let post = outbox[channel]?.first(where: { $0.id == id }) else { return nil }
        setFailed(nil, id, in: channel)
        for upload in post.uploads where upload.error != nil { upload.retry() }
        while post.uploading {
            do { try await Task.sleep(for: .milliseconds(250)) } catch {
                setFailed("Stopped before its files were uploaded", id, in: channel)
                return nil
            }
            guard outbox[channel]?.contains(where: { $0.id == id }) == true else { return nil }    // deleted meanwhile
        }
        if let bad = post.uploads.first(where: { $0.error != nil }) {
            setFailed("\(bad.name) didn't upload: \(bad.error ?? "")", id, in: channel)
            return nil
        }
        let files = post.files + post.uploads.compactMap { u in
            u.result.map { OutgoingFile(name: u.name, kind: u.kind, assetId: $0.id, versionId: $0.versionId) }
        }
        do {
            let m = try await api.reply(in: channel, body: post.body,
                                        attachments: files.map { ($0.assetId, Optional($0.versionId)) }, answer: post.answer)
            Perf.end("send-\(id)", files.isEmpty ? "" : "\(files.count) file\(files.count == 1 ? "" : "s")", as: "send")
            return m
        } catch {
            setFailed(LoadFailure(error).message, id, in: channel)
            if (LoadFailure.cause(of: error) as? BoardV1.Failure)?.archivedChannel == true {
                // archived since it was opened (MB-638): core's words, and the channel shows it at once
                if let i = outbox[channel]?.firstIndex(where: { $0.id == id }) { outbox[channel]?[i].archived = true }
                refusedArchived(channel, oldChannel: nil)
                notice = LoadFailure(error).message
            }
            return nil
        }
    }

    /// Takes a post out of the outbox (Edit puts it back in the reply box; Delete drops it).
    func unqueue(_ id: UUID, in channel: Int) -> OutgoingPost? {
        guard let i = outbox[channel]?.firstIndex(where: { $0.id == id }) else { return nil }
        return outbox[channel]?.remove(at: i)
    }

    /// Delete on a post that wasn't sent: it goes, and so do the uploads of its files still on their way (MB-889).
    func discard(_ id: UUID, in channel: Int) {
        unqueue(id, in: channel)?.uploads.forEach { $0.cancel() }
    }

    private func setFailed(_ reason: String?, _ id: UUID, in channel: Int) {
        guard let i = outbox[channel]?.firstIndex(where: { $0.id == id }) else { return }
        outbox[channel]?[i].failed = reason
    }
}

/// Your post as it goes: drawn as it will be once it's in (a long one folded, code as code), greyed while it's sending;
/// if it couldn't be sent, "Not sent" with why, and Retry, Edit (back into the reply box) or Delete.
struct OutgoingRow: View {
    let post: OutgoingPost
    /// drawn: Send to on screen, which should be one frame (MB-310)
    private func shown() { Perf.end("shown-\(post.id)", post.files.isEmpty ? "" : "\(post.files.count) files", as: "sent") }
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
                        Text(post.uploading ? uploadingLabel : "Sending…").font(.caption).foregroundStyle(.secondary)
                            .monospacedDigit()
                    } else {
                        Label("Not sent", systemImage: "exclamationmark.circle.fill")
                            .font(.caption.weight(.semibold)).foregroundStyle(Tone.needsYou)
                    }
                }
                if !post.body.isEmpty { PostBody(sending: post.body) }        // as it will be once it's in: a long one folded
                if !post.files.isEmpty || !post.uploads.isEmpty {
                    Label((post.files.map(\.name) + post.uploads.map(\.name)).joined(separator: ", "), systemImage: "paperclip")
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                if let failed = post.failed {
                    Text(failed).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    HStack(spacing: 8) {
                        Button("Retry", action: onRetry).inkButton()
                            .accessibilityIdentifier("retry-post")
                        Button("Edit", action: onEdit).buttonStyle(.bordered)
                            .help("Put it back in the reply box")
                        Button("Delete", role: .destructive, action: onDelete).buttonStyle(.bordered)
                    }
                    .clickable()
                    #if os(macOS)
                    .controlSize(.small).font(.smallControl)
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
        .onAppear { shown() }
    }

    /// "Uploading… 40%": how far its files still uploading have got.
    private var uploadingLabel: String {
        let going = post.uploads.filter { $0.result == nil }
        let done = going.map(\.progress).reduce(0, +) / Double(max(1, going.count))
        return "Uploading… \(Int((done * 100).rounded()))%"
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
        .buttonStyle(.plain).foregroundStyle(Tone.new).clickable()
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
