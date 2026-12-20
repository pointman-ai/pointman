import SwiftUI

/// Settings › General › Today's sections (`app.today.sections`; channel 649 [9176]): which of Today's sections
/// show, in what order, named short ("Rings, Needs you, Todos, Done"). It opens the editor (EditTodayView): a
/// page of its own on the iPhone and the iPad, a sheet on the Mac, which Return on the row opens too. One of
/// your settings, so it follows you to every device.
struct TodaySectionsRow: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let shown = Text(TodayOrder.summary((model.config ?? AppConfig()).todaySections))
            .foregroundStyle(.secondary).lineLimit(1)
        let name = SettingName("Today's sections", model.config?.file(AppConfig.todayKey))
        Group {
            NavigationLink {
                EditTodayView()
            } label: {
                LabeledContent { shown } label: { name }
            }
        }
        .settingStop(SettingsItem.today.id, activate: open)
        .accessibilityIdentifier("general-today")
    }

    /// The editor, on the Mac (on iOS the row is its link).
    private func open() {
    }
}
