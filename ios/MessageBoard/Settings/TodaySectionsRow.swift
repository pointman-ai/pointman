import SwiftUI

/// Settings › General › Today's sections (`app.today.sections`): which of Today's sections show, in what order.
/// A stand-in until the editor lands (helper todayedit): the order as it is, read only.
struct TodaySectionsRow: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        LabeledContent("Today's sections", value: (model.config ?? AppConfig()).todaySections.joined(separator: ", "))
            .settingStop(SettingsItem.today.id)
    }
}
