import SwiftUI

/// The agents in a channel now, as faces at its top (iPhone and Mac). A green ring: active, reading,
/// posting or working here, and it stays a couple of minutes after its last touch (`until`), so a
/// quick read still shows the way a person dropping by would. Dimmed: watching, in the channel with
/// its session open but not doing anything here.
struct PresenceRow: View {
    @Environment(AppModel.self) private var model
    let present: [Presence]

    var body: some View {
        TimelineView(.periodic(from: .now, by: 5)) { context in
            let here = Self.ordered(present, now: context.date.timeIntervalSince1970)
            if !here.isEmpty {
                // as many faces as fit, then "+N" (MB-863, James, 1018 [34871]: a dozen agents ran past the channel's edge):
                // up to six, fewer in a narrow panel, the summary cut short before any face goes
                ViewThatFits(in: .horizontal) {
                    ForEach(Self.faceCounts(here.count), id: \.self) { n in row(here, faces: n) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(here.map(\.label).joined(separator: ", "))
                .accessibilityIdentifier("thread-presence")
                .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.3), value: present)
    }

    private func row(_ here: [Presence], faces n: Int) -> some View {
        HStack(spacing: 8) {
            HStack(spacing: -7) {
                ForEach(here.prefix(n)) { p in
                    let who = model.members.first { $0.handle == p.handle }
                    RefLink(Ref.member(p.handle)) {             // their profile (MB-610)
                        Avatar(member: who, size: 24)
                            .opacity(p.isActive ? 1 : 0.4)
                            .overlay { if p.isActive { FaceRing(member: who, gap: 1, width: 2).fill(Tone.done) } }
                            .padding(2)
                            .background(.background, in: .rect(cornerRadius: AvatarFace.squared(who) ? 24 * AvatarFace.corner + 2 : 14))
                    }
                    .help(p.label)
                }
                if here.count > n {
                    Text("+\(here.count - n)")              // a capsule, so it grows with the largest text sizes
                        .font(.caption2.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                        .padding(.horizontal, 5)
                        .frame(minWidth: 28, minHeight: 28)
                        .background(Capsule().fill(.background))
                        .overlay(Capsule().stroke(.secondary.opacity(0.4), lineWidth: 1))
                        .help(here.dropFirst(n).map(\.name).joined(separator: ", "))
                }
            }
            .fixedSize()
            Text(linked(Self.summary(here), here))
                .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                // ViewThatFits measures each row at its ideal width: the summary's is a short 60 pt, so the faces decide
                // what fits, and the summary takes what's left, cut short rather than pushing a face out
                .frame(minWidth: 60, idealWidth: 60, maxWidth: .infinity, alignment: .leading)
        }
    }

    /// Who's here now, the active ones first (each group as core gave them).
    static func ordered(_ present: [Presence], now: Double) -> [Presence] {
        let here = present.filter { $0.until > now }
        return here.filter(\.isActive) + here.filter { !$0.isActive }
    }

    /// The faces to try, most first: all of them up to six, then four, two and one, each with the rest as "+N".
    static func faceCounts(_ count: Int) -> [Int] {
        let most = min(count, 6)
        return [most] + [4, 2, 1].filter { $0 < most }
    }

    /// the summary with each name in it opening their profile, as the faces do (MB-660)
    private func linked(_ summary: String, _ here: [Presence]) -> AttributedString {
        var out = AttributedString(summary)
        for p in here {
            guard let r = out.range(of: p.name), out[r].link == nil else { continue }
            out[r].link = Ref.member(p.handle)
        }
        return out
    }

    /// One agent active: what it's doing. Several: two named, the rest counted ("loupe, cairn and 9 more are here").
    static func summary(_ here: [Presence]) -> String {
        let active = here.filter(\.isActive)
        if active.count == 1 { return active[0].label }
        if active.isEmpty { return here.count == 1 ? "\(here[0].name) is watching" : "\(here.count) watching" }
        if active.count <= 3 { return active.map(\.name).joined(separator: ", ") + " are here" }
        return active.prefix(2).map(\.name).joined(separator: ", ") + " and \(active.count - 2) more are here"
    }
}
