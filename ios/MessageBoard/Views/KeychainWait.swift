import SwiftUI

/// The window while the Keychain is read at launch (MB-739). A password prompt can be waiting behind it, so after a
/// moment it says so.
struct KeychainWait: View {
    @State private var slow = false

    var body: some View {
        Text("Waiting for the Keychain — check for a password prompt")
            .font(.callout)
            .foregroundStyle(.secondary)
            .opacity(slow ? 1 : 0)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .task {
                try? await Task.sleep(for: .seconds(1))
                slow = true
            }
    }
}
