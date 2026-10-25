import SwiftUI

// Workflows in a panel beside the thread (FLOW-6; FLOW-4 had them in the middle column): the shared list (WorkflowsList),
// with the editor as a sheet over the window (WorkflowSheet), as MB-596's mock has it: its two columns want more room
// than a panel has, and its keys (⌘↩ saves) would be the thread's reply box's beside it. ⇧⌘E, or Return on its sidebar
// row, puts the keys in the list.

struct MacWorkflows: View {
    @Environment(AppModel.self) private var model
    /// the panel's list asked to take the keys (Navigator.panelListFocus); it sets it back
    var asked: Binding<Bool>? = nil
    @State private var list = WorkflowList()
    @State private var editing: WorkflowEditor?
    @State private var focusAsk = 0

    var body: some View {
        WorkflowsList(list: list, open: { name, page in
            let editor = WorkflowEditor(name: name)
            editor.page = page
            editing = editor
        }, make: {
            editing = WorkflowEditor(name: "", isNew: true)
        }, focusAsk: focusAsk)
        .onChange(of: asked?.wrappedValue == true, initial: true) { _, now in
            guard now else { return }
            asked?.wrappedValue = false
            focusAsk += 1
        }
        .sheet(item: Binding(get: { editing.map(EditorBox.init) }, set: { if $0 == nil { editing = nil } })) { box in
            WorkflowSheet(editor: box.editor) {
                editing = nil
                focusAsk += 1
                Task { await list.load(model.api) }
            }
        }
    }
}

private struct EditorBox: Identifiable {
    let editor: WorkflowEditor
    var id: ObjectIdentifier { ObjectIdentifier(editor) }
}
