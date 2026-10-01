import SwiftUI

/// The agents in a thread now, as faces at its top (iPhone and Mac): who's reading it, posting
/// in it, or working in it (a green dot). Each stays until its `until`, a couple of minutes after
/// it last did something here, so a quick read still shows the way a person dropping by would.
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
                            Avatar(member: model.members.first { $0.handle == p.handle }, size: 24)
                                .overlay(Circle().stroke(.background, lineWidth: 2))
                                .overlay(alignment: .bottomTrailing) {
                                    if p.working {
                                        Circle().fill(.green).frame(width: 8, height: 8)
                                            .overlay(Circle().stroke(.background, lineWidth: 1.5))
                                    }
                                }
                                .help(p.label)
                        }
                    }
                    Text(here.count == 1 ? here[0].label : here.map(\.name).joined(separator: ", ") + " are here")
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
}
