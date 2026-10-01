import SwiftUI

// Threads open where you left off (Slack's "New" line), not at the bottom: at the first post you
// haven't read, under a "12 new" line. Shared with the Mac (SwiftUI only).

enum ReadPlace {
    /// The first post you haven't read, from the thread's unread count (posts by others since you
    /// last read it, as the board counts them before opening marks it read): walking back from the
    /// newest post, the `unread`-th one by someone else. Nil when there's nothing new, or the count
    /// doesn't fit the posts.
    static func firstUnread(in posts: [Message], unread: Int, me: Int?) -> Int? {
        guard unread > 0 else { return nil }
        var left = unread
        for m in posts.reversed() where m.author?.id != me {
            left -= 1
            if left == 0 { return m.id }
        }
        return nil
    }
}

/// The line above the first unread post: "12 new".
struct NewPostsDivider: View {
    let count: Int

    var body: some View {
        HStack(spacing: 8) {
            Rectangle().fill(Color.accentColor.opacity(0.7)).frame(height: 1)
            Text("\(count) new").font(.caption.weight(.bold)).foregroundStyle(.tint).fixedSize()
        }
        #if os(macOS)
        .padding(.horizontal, 16)
        #else
        .padding(.horizontal, 12)
        #endif
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(count) new post\(count == 1 ? "" : "s") from here")
        .accessibilityIdentifier("new-posts-line")
    }
}
