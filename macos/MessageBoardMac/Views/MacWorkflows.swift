import SwiftUI

// Workflows in a panel beside the thread (FLOW-6; FLOW-4 had them in the middle column): the shared list (WorkflowsList),
// with the editor as a sheet over the window (WorkflowSheet), as MB-596's mock has it: its two columns want more room
// than a panel has, and its keys (⌘↩ saves) would be the thread's reply box's beside it. ⇧⌘E, or Return on its sidebar
// row, puts the keys in the list. A link to a workflow opens the panel with its editor (MB-657).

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
        // a link to a workflow (pointman://workflow/flow_12, MB-657): its editor, on its Log at a run
        .onChange(of: WorkflowStates.shared.asked, initial: true) { _, ask in
            guard ask != nil else { return }
            Task {
                if let editor = await WorkflowStates.shared.take(model.api, missing: { model.notice = $0 }) { editing = editor }
            }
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
