import SwiftUI

// The Workflows page (FLOW-4; MB-596's mock, screen 1): the workspace's workflows as rows, each with its name, its
// trigger, On or Off, "draft waiting" when an agent's draft waits beside the revision that runs, and its last run.
// Make a workflow, switch one on or off (on shows every step first, as core's card does), test it, see its log or
// delete it. A panel on the Mac, a tile on the iPad and a card on the iPhone (FLOW-6), and the iPhone's tab; the editor
// is WorkflowSheet.
//
// On the Mac it's the keyboard's (James, 5179 [5994]): keys.toml's workflows.* while the list has the keys (j/k, l or
// Return to open, Space on/off, N to make one, T to test, R for the log, d d to delete, / to search). On the iPad and
// iPhone a row's swipe has Test, Log and Delete. Shared with the Mac.

struct WorkflowsList: View {
    @Environment(AppModel.self) private var model
    @Bindable var list: WorkflowList
    /// open a workflow in the editor, on one of its pages
    let open: (String, WorkflowEditor.Page) -> Void
    /// make a new one
    let make: () -> Void
    /// the keys go to the list each time this changes (the Mac's ⇧⌘E, its sidebar row): not as it shows, so a panel
    /// the layout brings back leaves them where they were
    var focusAsk = 0
    /// the iPad's tile, which has no bar for the + button: Make a workflow in the list's own top
    var makesHere = false
    /// the iPhone's: read and approve only (FLOW-7, James): a row's swipe has its Log, and no Delete or Test
    var readsOnly = false

    /// the row the keys are on, by name
    @State private var highlighted: String?
    @State private var deleting: BoardV1.WorkflowListed?
    /// switching one on or off from the list: its editor, loaded, with what each step would do
    @State private var switching: WorkflowEditor?
    @FocusState private var focus: Focus?

    enum Focus: Hashable { case list, search }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            Divider()
            rows
        }
        .task { await list.load(model.api) }
        .onReceive(NotificationCenter.default.publisher(for: AppActivity.becameActive)) { _ in Task { await list.load(model.api) } }
        .alert(deleting.map { "Delete \(Workflows.name($0.title))?" } ?? "", isPresented: Binding(
            get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { w in
            Button("Delete", role: .destructive) { Task { await delete(w) } }
                .keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Its revisions, what its trigger saw and its runs go with it. Its webhook's address stops working.")
        }
        .sheet(item: Binding(get: { switching.map(SwitchingBox.init) }, set: { if $0 == nil { switching = nil } })) { box in
            WorkflowSwitchSheet(editor: box.editor) {
                switching = nil
                Task { await list.load(model.api) }
            }
        }
        .accessibilityIdentifier("workflows-list")
    }

    // MARK: the page's top

    private var header: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(list.loaded ? list.summary : "Loading…").font(.callout).foregroundStyle(.secondary)
                .accessibilityIdentifier("workflows-summary")
            HStack(spacing: Space.s) {
                if makesHere {
                    Button(action: make) { Image(systemName: "plus") }
                        .inkButton()
                        .accessibilityLabel("Make a workflow")
                        .accessibilityIdentifier("workflows-make")
                }
                TextField("Search workflows", text: $list.search)
                    .textFieldStyle(.roundedBorder)
                    .focused($focus, equals: .search)
                    .onSubmit { focus = .list }
                    .accessibilityIdentifier("workflows-search")
            }
            if let problem = list.problem {
                Label(problem, systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(Tone.needsYou)
            }
        }
        .padding(Space.l)
    }

    // MARK: the rows

    private var shown: [BoardV1.WorkflowListed] { list.shown }

    @ViewBuilder private var rows: some View {
        if list.loaded, list.rows.isEmpty, list.problem == nil {
            VStack(spacing: Space.s) {
                Image(systemName: "arrow.triangle.branch").font(.largeTitle).foregroundStyle(.tertiary)
                Text("No workflows yet").font(.headline)
                Text("A workflow is a trigger, then saved steps: a webhook, a canary, a schedule or a board event, then posts, wakes, panels and asks.")
                    .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            List {
                ForEach(shown, id: \.name) { w in
                    Button { open(w.name, .make) } label: { row(w) }
                        .buttonStyle(.plain)
                        .swipeActions(edge: .trailing) {
                            if !readsOnly {
                                Button(role: .destructive) { deleting = w } label: { Label("Delete", systemImage: "trash") }
                            }
                            Button { open(w.name, .log) } label: { Label("Log", systemImage: "list.bullet.rectangle") }
                                .tint(.indigo)
                            if !readsOnly {
                                Button { open(w.name, .test) } label: { Label("Test", systemImage: "play.circle") }
                                    .tint(Tone.working)
                            }
                        }
                        .accessibilityIdentifier("workflow-\(w.name)")
                }
            }
            .listStyle(.plain)
            .refreshable { await list.load(model.api) }
        }
    }

    /// A row: its name, its trigger and whether a draft waits, its last run; the switch with On or Off under it.
    private func row(_ w: BoardV1.WorkflowListed) -> some View {
        HStack(alignment: .center, spacing: Space.m) {
            Image(systemName: Workflows.triggerSymbol(w.trigger))
                .font(.body).foregroundStyle(w.on ? Tone.working : .secondary)
                .frame(width: 28, height: 28)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: Radius.control))
            VStack(alignment: .leading, spacing: 2) {
                // its chip, as a link to it reads in a post (MB-657): the row itself opens it
                WorkflowChip(look: WorkflowLook(w), written: w.name)
                HStack(spacing: 4) {
                    Text(Workflows.triggerName(w.trigger))
                    if WorkflowList.draftWaiting(w) {
                        Text("·")
                        Text("draft waiting").foregroundStyle(Tone.warm).fontWeight(.medium)
                            .accessibilityIdentifier("workflow-\(w.name)-draft")
                    }
                }
                .font(.callout).foregroundStyle(.secondary).lineLimit(1)
                Text(WorkflowList.lastRun(w))
                    .font(.callout).foregroundStyle(w.lastRun == "failed" ? Tone.needsYou : .secondary).lineLimit(1)
            }
            Spacer(minLength: Space.s)
            VStack(spacing: 2) {
                Toggle(isOn: Binding(get: { w.on }, set: { _ in toggle(w) })) {
                    Text(w.on ? "On" : "Off")
                }
                .labelsVisibility(.hidden)      // which reads this to draw its track alone
                .accessibilityLabel("\(Workflows.name(w.title)): \(w.on ? "on" : "off")")
                .accessibilityIdentifier("workflow-\(w.name)-switch")
                Text(w.on ? "On" : "Off").font(.caption.weight(.medium)).foregroundStyle(.secondary)
            }
        }
    }

    // MARK: doing

    /// On or off, as the person: on shows every step first (WorkflowSwitchSheet); off saves it off.
    private func toggle(_ w: BoardV1.WorkflowListed) {
        let editor = WorkflowEditor(name: w.name)
        editor.switching = w.on ? .off : .on
        switching = editor
    }

    private func delete(_ w: BoardV1.WorkflowListed) async {
        let editor = WorkflowEditor(name: w.name)
        if await editor.delete(model.api) {
            if highlighted == w.name { highlighted = nil }
        } else {
            list.problem = editor.message
        }
        await list.load(model.api)
    }
}

/// A sheet's item for an editor (a class, so no Identifiable of its own here).
private struct SwitchingBox: Identifiable {
    let editor: WorkflowEditor
    var id: ObjectIdentifier { ObjectIdentifier(editor) }
}

/// Switching a workflow on or off from the list: it loads, then on shows every step as core's card does, each cut at
/// 200 characters, and "Switch on · runs as you"; off asks once.
struct WorkflowSwitchSheet: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    let done: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            if editor.switching == .on, editor.summary != nil {
                WorkflowSwitchOnSummary(editor: editor, saved: done, cancelled: done)
            } else {
                Text(editor.switching == .off ? "Switch off \(editor.title)?" : "Switch on \(editor.title)?")
                    .font(.title3.weight(.semibold))
                if editor.switching == .off {
                    Text("It stops running, and its runs waiting on an answer end.").foregroundStyle(.secondary)
                } else if editor.busy || editor.loading {
                    MarkLoader().controlSize(.small)
                }
                if let message = editor.message {
                    Label(message, systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(Tone.needsYou)
                }
                WorkflowProblems(editor: editor)
                HStack {
                    Spacer()
                    Button("Cancel", role: .cancel, action: done).keyboardShortcut(.cancelAction)
                    if editor.switching == .off {
                        Button("Switch off") { Task { if await editor.save(model.api) { done() } } }
                            .keyboardShortcut(.defaultAction)
                            .inkButton()
                            .disabled(editor.busy || editor.loading)
                            .accessibilityIdentifier("workflow-switch-off")
                    }
                }
            }
        }
        .padding(Space.xl)
        .frame(minWidth: 420, idealWidth: 560)
        .task { await editor.prepareSwitch(model.api) }
    }
}
