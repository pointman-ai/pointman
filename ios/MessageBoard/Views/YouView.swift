import SwiftUI

// You (MB-972): your profile, then every place that isn't one of your tabs or Home's rows, Telemetry, and Settings last.
// Each place opens on top here, with You under it.

struct YouView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.showSettings) private var showSettings

    var body: some View {
        List {
            if let me = model.me {
                Section {
                    NavigationLink(value: Route.profile(me.handle)) {
                        HStack(spacing: Space.m) {
                            Avatar(member: me, size: 56).accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(me.name).font(.title3.weight(.semibold))
                                Text("@\(me.handle)").font(.mono(.subheadline)).foregroundStyle(.secondary)
                            }
                        }
                        .padding(.vertical, Space.xs)
                    }
                    .accessibilityIdentifier("you-profile")
                }
            }
            Section {
                ForEach(PhoneTabs.places(model.tabs)) { PlaceRow(tab: $0) }
                NavigationLink { TelemetryView() } label: { PlaceLabel(title: "Telemetry", symbol: "chart.bar.fill") }
                    .accessibilityIdentifier("place-telemetry")
            }
            Section {
                Button(action: showSettings) {
                    PlaceLabel(title: "Settings", symbol: "gearshape").contentShape(Rectangle())
                }
                .foregroundStyle(.primary)
                .accessibilityIdentifier("you-settings")
            }
        }
        .listStyle(.insetGrouped)
        .listSectionSpacing(.compact)
        .environment(\.defaultMinListRowHeight, 44)
        .lookSky()
        .navigationTitle("You")
    }
}

/// A list that isn't a tab, as a row that opens it on top of where the row is: You's places, Home's Today, Needs you and
/// Threads.
struct PlaceRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let tab: Tab

    var body: some View {
        NavigationLink(value: Route.list(tab)) {
            if typeSize.isAccessibilitySize {                 // the largest sizes: its count under the words
                VStack(alignment: .leading, spacing: 0) {
                    PlaceLabel(title: tab.name, symbol: tab.symbol)
                    PlaceBadge(tab: tab)
                }
            } else {
                HStack {
                    PlaceLabel(title: tab.name, symbol: tab.symbol)
                    Spacer(minLength: Space.s)
                    PlaceBadge(tab: tab)
                }
            }
        }
        .accessibilityIdentifier("place-\(tab.rawValue)")
    }
}

struct PlaceLabel: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let title: String
    let symbol: String

    var body: some View {
        HStack(spacing: Space.m) {
            if !typeSize.isAccessibilitySize {                // the largest sizes: the words get the width
                Image(systemName: symbol).foregroundStyle(.secondary).frame(width: HomeRow.icon).accessibilityHidden(true)
            }
            Text(title)
        }
        .frame(minHeight: 44)
    }
}

/// A place's count: what needs you and a machine's problems in red, what's new in blue.
struct PlaceBadge: View {
    @Environment(AppModel.self) private var model
    let tab: Tab

    var body: some View {
        let n = model.badge(tab)
        if n > 0 {
            switch tab {
            case .needsYou, .mac: CountBadge(text: "\(n)", tone: Tone.needsYou, label: "\(n) waiting")
            default: CountBadge(text: "\(n)", label: "\(n) new")
            }
        }
    }
}
