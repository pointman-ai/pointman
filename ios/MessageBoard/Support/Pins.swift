import SwiftUI

/// The links pinned to a thread (a post that's `/pin <link> [title]`), as chips under its title:
/// a tap opens one (board links stay in the app), and its menu copies the link or unpins it
/// (which posts `/unpin <link>`, so the thread shows who took it off). Shared with the Mac.
struct PinnedLinks: View {
    let pins: [ThreadPin]
    var onUnpin: (ThreadPin) -> Void

    var body: some View {
        if !pins.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                PinChips(pins: pins, onUnpin: onUnpin)
                    .padding(.trailing, 20)                // the last chip can scroll clear of the fade
            }
            // fading out at the end, so a row longer than the bar reads as one that scrolls, not as a chip cut
            // mid-word ("Settings proposal with a lo")
            .mask {
                HStack(spacing: 0) {
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing).frame(width: 20)
                }
            }
            .accessibilityIdentifier("thread-pins")
        }
    }
}

/// The chips themselves, in a row.
struct PinChips: View {
    let pins: [ThreadPin]
    var onUnpin: (ThreadPin) -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        HStack(spacing: 6) {
            ForEach(pins) { pin in chip(pin) }
        }
    }

    private func chip(_ pin: ThreadPin) -> some View {
        Button {
            if let url = URL(string: pin.url) { openURL(url) }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "pin.fill").font(.caption2).foregroundStyle(Tone.warm)   // the theme's orange, not the system's
                Text(pin.title).font(.caption.weight(.medium)).lineLimit(1)
            }
            .padding(.horizontal, 9).padding(.vertical, 4)
            .background(.quaternary.opacity(0.6), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain).clickable()
        .help("\(pin.url)\nPinned by @\(pin.pinnedBy)")
        .contextMenu {
            Button { copy(pin.url) } label: { Label("Copy link", systemImage: "link") }
            Button(role: .destructive) { onUnpin(pin) } label: { Label("Unpin", systemImage: "pin.slash") }
        }
    }

    private func copy(_ s: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(s, forType: .string)
        #else
        UIPasteboard.general.string = s
        #endif
    }
}
