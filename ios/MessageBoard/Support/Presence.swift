import SwiftUI

/// The agents in a thread now, as faces at its top (iPhone and Mac). A green ring: active, reading,
/// posting or working here, and it stays a couple of minutes after its last touch (`until`), so a
/// quick read still shows the way a person dropping by would. Dimmed: watching, in the thread with
/// its session open but not doing anything here.
struct PresenceRow: View {
    @Environment(AppModel.self) private var model
    let present: [Presence]

    var body: some View {
        TimelineView(.periodic(from: .now, by: 5)) { context in
            let now = context.date.timeIntervalSince1970
            let here = present.filter { $0.until > now }
            if !here.isEmpty {
                HStack(spacing: 8) {
                    HStack(spacing: -7) {
                        ForEach(here) { p in
                            RefLink(Ref.member(p.handle)) {             // their profile (MB-610)
                                Avatar(member: model.members.first { $0.handle == p.handle }, size: 24)
                                    .opacity(p.isActive ? 1 : 0.4)
                                    .padding(2)
                                    .overlay(Circle().stroke(p.isActive ? Tone.done : Color.clear, lineWidth: 2))
                                    .background(Circle().fill(.background))
                            }
                            .help(p.label)
                        }
                    }
                    Text(linked(summary(here), here))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(here.map(\.label).joined(separator: ", "))
                .accessibilityIdentifier("thread-presence")
                .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.3), value: present)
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

    private func summary(_ here: [Presence]) -> String {
        let active = here.filter(\.isActive)
        if active.count == 1 { return active[0].label }
        if active.isEmpty { return here.count == 1 ? "\(here[0].name) is watching" : "\(here.count) watching" }
        return active.map(\.name).joined(separator: ", ") + " are here"
    }
}
