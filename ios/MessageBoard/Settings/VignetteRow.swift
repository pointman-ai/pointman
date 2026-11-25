import SwiftUI

/// Settings › Appearance › Scene › Vignette (`app.vignette`; James, channel 649 [6942]): the background darker
/// toward the window's edges, for the app through glasses; 0% is off. One of your settings, so it follows you
/// to every device; shown as it moves and saved once it rests, like the panes' opacity.
struct VignetteRow: View {
    @Environment(AppModel.self) private var model
    @State private var moving: Double?
    @State private var saving: Task<Void, Never>?

    var body: some View {
        let saved = model.config?.vignette ?? 0
        let value = moving ?? saved
        let file = model.config?.file(AppConfig.vignetteKey)
        let slider = Slider(value: Binding(get: { value }, set: { set($0) }), in: 0...1)
            .accessibilityLabel("Vignette")
        let percent = Text(value, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(.secondary)
        let caption = Text("Darker toward the window's edges, for glasses").font(.caption).foregroundStyle(.secondary)
        Group {
            #if os(macOS)
            LabeledContent {
                HStack(spacing: Space.s) {
                    slider
                    percent.frame(minWidth: 36, alignment: .trailing)
                }
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    SettingName("Vignette", file)
                    caption
                }
            }
            #else
            VStack(alignment: .leading, spacing: Space.xs) {
                HStack {
                    Text("Vignette")
                    Spacer()
                    percent
                }
                caption
                if let file { SettingFrom(file) }
                slider
            }
            #endif
        }
        .settingStop(SettingsItem.vignette.id, change: { set(Self.stepped(value, by: $0)) })
        .accessibilityIdentifier("appearance-vignette")
    }

    /// `value` moved `by` steps of 5%, kept to 0–100%.
    static func stepped(_ value: Double, by: Int) -> Double {
        min(1, max(0, ((value + 0.05 * Double(by)) * 100).rounded() / 100))
    }

    private func set(_ value: Double) {
        let value = Self.stepped(value, by: 0)
        moving = value
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            await model.setConfig { _ in [AppConfig.vignetteKey: .number(value)] }
            if !Task.isCancelled { moving = nil }
        }
    }
}
