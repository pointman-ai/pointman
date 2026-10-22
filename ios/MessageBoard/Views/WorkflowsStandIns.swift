import SwiftUI

// STAND-INS, deleted when flowapps' shared views (ios/MessageBoard/Workflows/) are merged in: the same names and
// signatures, drawing just enough for the touch apps' presenters and renders to be built and checked against.

extension EnvironmentValues {
    /// on the iPhone's pages: the sections leave out their numbered heading
    @Entry var workflowPaged = false
}

struct WorkflowsList: View {
    @Environment(AppModel.self) private var model
    let list: WorkflowList
    let open: (String, WorkflowEditor.Page) -> Void
    let make: () -> Void

    var body: some View {
        List {
            Section {
                ForEach(list.shown, id: \.name) { w in
                    Button { open(w.name, .make) } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(Workflows.name(w.title)).font(.body.weight(.semibold))
                                Text([WorkflowList.detail(w), WorkflowList.lastRun(w)].joined(separator: " · "))
                                    .font(.subheadline).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Toggle("On", isOn: .constant(w.on)).labelsHidden()
                        }
                    }
                    .buttonStyle(.plain)
                    .swipeActions {
                        Button("Delete", role: .destructive) {}
                        Button("Log") { open(w.name, .log) }
                        Button("Test") { open(w.name, .test) }
                    }
                }
            } header: {
                Text(list.summary)
            } footer: {
                Text("Swipe left on one for Test, Log and Delete.")
            }
        }
        .scrollContentBackground(.hidden)
        .background { SkyBackground() }
        .task { await list.load(model.api) }
        .refreshable { await list.load(model.api) }
    }
}

struct WorkflowSheet: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    let close: () -> Void

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.l) {
                    Picker("Page", selection: $editor.page) {
                        ForEach(WorkflowEditor.Page.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    switch editor.page {
                    case .make:
                        if editor.draftWaiting { WorkflowDraftDiff(editor: editor) }
                        WorkflowTriggerSection(editor: editor)
                        WorkflowFilterSection(editor: editor)
                        WorkflowStepsSection(editor: editor)
                    case .test: WorkflowTestPage(editor: editor)
                    case .log: WorkflowLogPage(editor: editor)
                    }
                }
                .padding(Space.l)
            }
            .navigationTitle(editor.title)
            .navigationBarTitleDisplayMode(.inline)
            .task { await editor.load(model.api) }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel", action: close) }
                ToolbarItem(placement: .confirmationAction) { Button(editor.saveWords) {} }
            }
        }
    }
}

struct WorkflowTriggerSection: View {
    let editor: WorkflowEditor
    @Environment(\.workflowPaged) private var paged

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !paged { Text("1  When this happens").font(.headline) }
            Text(Workflows.triggerName(editor.file.trigger.kind)).font(.body.weight(.semibold))
            ForEach(editor.file.trigger.fields.pairs, id: \.0) { k, v in
                Text("\(k): \(TOMLWrite.plain(v))").font(.system(.footnote, design: .monospaced))
            }
            if let note = editor.secretNote { Text(note).font(.footnote).foregroundStyle(.secondary) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowFilterSection: View {
    let editor: WorkflowEditor
    @Environment(\.workflowPaged) private var paged

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if !paged { Text("2  Filter").font(.headline) }
            Text(editor.sampleLabel).font(.footnote).foregroundStyle(.secondary)
            ForEach(editor.sample.map { EventField.rows($0) } ?? []) { f in
                Text("\(f.key) \(f.shownValue)\(editor.file.filters(f.field) ? " ✓" : "")")
                    .font(.system(.footnote, design: .monospaced))
                    .padding(.leading, CGFloat(f.depth) * 12)
            }
            Text("Every one must match").font(.footnote).foregroundStyle(.secondary).padding(.top, Space.s)
            ForEach(editor.file.trigger.conditions, id: \.field) { c in
                Text(c.words).font(.system(.footnote, design: .monospaced))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowStepsSection: View {
    let editor: WorkflowEditor
    @Environment(\.workflowPaged) private var paged

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !paged { Text("3  Do this").font(.headline) }
            ForEach(editor.file.steps, id: \.tag) { step in
                VStack(alignment: .leading, spacing: 2) {
                    Label(Workflows.stepName(step.kind), systemImage: Workflows.stepSymbol(step.kind)).font(.body.weight(.semibold))
                    ForEach(step.fields.pairs, id: \.0) { k, v in
                        Text("\(k): \(TOMLWrite.plain(v))").font(.footnote).foregroundStyle(.secondary)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowTestPage: View {
    let editor: WorkflowEditor

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Test (dry run): nothing is posted, woken or opened").font(.subheadline).foregroundStyle(Tone.warm)
            ForEach(Array(editor.stepLines.enumerated()), id: \.offset) { _, line in Text(line).font(.footnote) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowLogPage: View {
    let editor: WorkflowEditor

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(editor.runs) { run in
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(run.failed ? "✕" : "✓") \(Fmt.time(Date(timeIntervalSince1970: run.startedAt)))").font(.headline)
                    ForEach(Array(run.log.enumerated()), id: \.offset) { _, e in
                        Text(e.error ?? e.did ?? e.step).font(.subheadline).foregroundStyle(.secondary)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowDraftDiff: View {
    let editor: WorkflowEditor
    var saved: () -> Void = {}
    var edit: (() -> Void)? = nil
    var buttons = true

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array((editor.diff ?? []).enumerated()), id: \.offset) { _, l in
                Text((l.change == .added ? "+ " : l.change == .removed ? "− " : "  ") + l.text)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(l.change == .added ? Tone.done : l.change == .removed ? Tone.needsYou : .primary)
            }
            if buttons { Button(editor.acceptWords) {}.buttonStyle(.borderedProminent).padding(.top, Space.s) }
            if let edit { Button("Edit it first", action: edit) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct WorkflowSwitchOnSummary: View {
    let editor: WorkflowEditor
    var saved: () -> Void = {}
    var cancelled: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Switch it on? Each step:").font(.headline)
            ForEach(Array(editor.stepLines.enumerated()), id: \.offset) { _, line in Text(line).font(.footnote) }
            HStack {
                Button("Cancel") { editor.cancelSummary() }
                Button(editor.saveWords) {}.buttonStyle(.borderedProminent)
            }
        }
    }
}

struct WorkflowNames: View {
    @Bindable var editor: WorkflowEditor

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !editor.asText {
                TextField("PR opened → review", text: $editor.file.name).textFieldStyle(.roundedBorder)
                Toggle("On", isOn: $editor.file.on)
            }
            Button(editor.asText ? "Edit the fields" : "Edit the file") { editor.toggleText() }.buttonStyle(.borderless)
        }
    }
}

struct WorkflowTextEditor: View {
    @Bindable var editor: WorkflowEditor

    var body: some View {
        TextEditor(text: $editor.text).font(.system(.footnote, design: .monospaced)).frame(minHeight: 320)
    }
}

struct WorkflowProblems: View {
    let editor: WorkflowEditor

    var body: some View {
        ForEach(Array(editor.problems.enumerated()), id: \.offset) { _, p in
            Text([p.at, p.message].compactMap { $0 }.joined(separator: ": ")).font(.footnote).foregroundStyle(Tone.needsYou)
        }
    }
}
