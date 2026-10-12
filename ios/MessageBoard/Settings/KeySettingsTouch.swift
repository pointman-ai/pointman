#if os(iOS)
import SwiftUI

/// Settings › Keys on the iPad, for a hardware keyboard (loupe, thread 649 [9176]). A stand-in until the page
/// lands (helper ipadkeys): the iPad's actions and their keys, read only.
struct KeySettings: View {
    var body: some View {
        let groups = Keys.shared.groups()
        ForEach(groups, id: \.name) { group in
            Section("Keys: \(group.name)") {
                ForEach(group.actions) { action in
                    LabeledContent(action.name, value: Keys.shared.keys(action.id).map(\.symbol).joined(separator: " "))
                }
            }
        }
    }
}
#endif
