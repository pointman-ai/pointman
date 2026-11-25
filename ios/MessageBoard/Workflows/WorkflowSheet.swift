import SwiftUI

// A workflow's editor (FLOW-4; MB-596's mock, screens 2 to 4): one sheet with three pages, Make, Test and Log.
// Make is the file on one sheet: "When this happens" (the trigger; a webhook's address goes only through the vault),
// "Filter" (click a real event's fields to build `where`, above and below for numbers too) and "Do this" (the steps,
// with a `{{ }}` picker from core's schema; in a wake's instructions the fields are labelled "data", since the event
// goes in as data, never as instructions). Test is a dry run with an event; Log is the last 50 runs, each step by
// step. An agent's draft shows first, as a diff beside the revision that runs, with Accept; before anything is
// switched on every step shows, each cut at 200 characters (core's card's words). With a core that sends the graph
// (FLOW-9), Make's "Do this" is the graph, read-only, with the step cards a switch away, and Test and the Log show their
// runs on it (FLOW-12). The iPhone doesn't edit: it reads and approves (WorkflowPages).
//
// On the Mac, keys.toml's workflows.*: ⌘↩ saves, ⌃⌘↩ tests, ⌃⇥ the next page, ⌥⌘G the graph or the steps, Esc
// cancels; in an event, j/k and Space add or take out a field; on the graph, its graph.*. Shared with the Mac.

struct WorkflowSheet: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    let close: () -> Void
    @State private var loaded = false
    /// a picker the keys opened: a step's kind to add, or the trigger's
    @State private var picking: WorkflowPicking?
    /// Make's graph or its step cards, on this device (FLOW-12)
    @AppStorage(WorkflowEditor.makeShowsKey) private var makeShows = WorkflowEditor.MakeShows.graph.rawValue
    #if os(macOS)
    /// the editor's keys while it's up (editorKey), for events in its own window only (`home`)
    @State private var monitor: Any?
    @State private var home = WorkflowWindow()
    #endif

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if !editor.isNew, editor.loading, !loaded {
                        MarkLoader().controlSize(.small).frame(maxWidth: .infinity).padding(Space.xl)
                    } else {
                        page
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            Divider()
            footer
        }
        .frame(minWidth: 640, idealWidth: 860, minHeight: 520, idealHeight: 760)
        .task {
            await editor.load(model.api)
            loaded = true
            if editor.page != .make, editor.page == .test, editor.dryRun == nil { await editor.test(model.api) }
        }
        .sheet(isPresented: Binding(get: { editor.summary != nil }, set: { if !$0 { editor.cancelSummary() } })) {
            WorkflowSwitchOnSummary(editor: editor, saved: done).padding(Space.xl).frame(minWidth: 480, idealWidth: 620)
        }
        .sheet(item: $picking) { what in
            KeyPicker(title: what == .step ? "Add a step" : "When this happens", prompt: "Type to find one", rows: what.rows,
                      pick: { row, _ in
                          if what == .step { editor.file.add(row.id) } else if row.id != editor.file.trigger.kind {
                              editor.file.trigger = WorkflowFile.Trigger(kind: row.id)
                          }
                          editor.page = .make
                          picking = nil
                      }, back: { picking = nil })
                .frame(width: 360, height: 360)
        }
        #if os(macOS)
        .background(WorkflowWindowReader(into: home))
        .onAppear { monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [home] e in
            // only its own sheet's: a monitor a closed sheet left behind takes nothing
            guard let w = home.window, w.isVisible, e.window === w else { return e }
            return editorKey(e) ? nil : e
        } }
        .onDisappear(perform: stopKeys)
        #endif
        .accessibilityIdentifier("workflow-sheet")
    }

    // MARK: the top

    private func copyLink(_ url: URL) {
        WorkflowRefs.copy(url)
        model.notice = "Copied the workflow's link"
    }

    private var header: some View {
        HStack(spacing: Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: Space.s) {
                    Text(editor.isNew && editor.file.name.isEmpty ? "A new workflow" : editor.title)
                        .font(.title3.weight(.semibold)).lineLimit(1)
                        .accessibilityIdentifier("workflow-title")
                    if !editor.isNew {          // its link, to paste in a post, where it reads as its chip (MB-657)
                        Button { copyLink(WorkflowRefs.url(editor.name)) } label: { Image(systemName: "link") }
                            .buttonStyle(.borderless)
                            .help("Copy the workflow's link")
                            .accessibilityLabel("Copy the workflow's link")
                            .accessibilityIdentifier("workflow-copy-link")
                    }
                }
                Text(subtitle).font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: Space.s)
            Picker("Page", selection: $editor.page) {
                ForEach(WorkflowEditor.Page.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 220)
            .accessibilityIdentifier("workflow-pages")
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .onChange(of: editor.page) { _, page in
            if page == .test, editor.dryRun == nil { Task { await editor.test(model.api) } }
            if page == .log { Task { await editor.refreshLog(model.api) } }
        }
    }

    static func next(_ page: WorkflowEditor.Page) -> WorkflowEditor.Page {
        let all = WorkflowEditor.Page.allCases
        return all[(all.firstIndex(of: page)! + 1) % all.count]
    }

    private var subtitle: String {
        var parts = [Workflows.triggerName(editor.file.trigger.kind)]
        if !editor.isNew {
            parts.append(editor.savedOn ? "On" : "Off")
            if let r = editor.revision { parts.append("revision \(r)") }
        }
        if editor.draftWaiting { parts.append("draft waiting") }
        return parts.joined(separator: " · ")
    }

    #if os(macOS)
    /// The editor's keys (keys.toml's workflows.* that take ⌘ or ⌃), wherever the focus is in the sheet, typing in a
    /// field too: a local monitor, as the app's own keys are (MacActions). True when it took the key.
    private func editorKey(_ e: NSEvent) -> Bool {
        guard editor.summary == nil, picking == nil, !e.modifierFlags.intersection([.command, .control]).isEmpty,
              case .act(let id) = Keys.shared.pressed(in: "workflows", e) else { return false }
        switch id {
        case "workflows.save": save()
        case "workflows.run_test": test()
        case "workflows.next_page": editor.page = Self.next(editor.page)
        case "workflows.add_step": if !editor.asText { editor.page = .make; picking = .step }
        case "workflows.trigger": if !editor.asText { editor.page = .make; picking = .trigger }
        case "workflows.as_text":
            editor.page = .make
            editor.toggleText()
            if editor.asText { makeShows = WorkflowEditor.MakeShows.steps.rawValue }
        case "workflows.switch_file": editor.setOn(!editor.onShown)
        case "workflows.reject":
            guard editor.draftWaiting, !editor.busy else { return false }
            rejectDraft()
        case "workflows.graph":
            // the keys to the graph (Make's, or a run's on Test and the Log); pressed on Make's graph, its step cards
            // (or its file) instead, and again, back to the graph with the keys
            guard editor.graph != nil else { return false }
            let graph = WorkflowEditor.MakeShows.graph.rawValue
            if editor.page == .make, makeShows == graph, editor.graphHasKeys {
                makeShows = WorkflowEditor.MakeShows.steps.rawValue
                editor.graphHasKeys = false
            } else if editor.page == .make, makeShows != graph {
                makeShows = graph
                editor.graphKeysOnShow = true
            } else {
                editor.graphAsk += 1
            }
        default: return false
        }
        return true
    }
    #endif

    #if os(macOS)
    private func stopKeys() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
    #endif

    /// Closes the sheet, its keys first.
    private func done() {
        #if os(macOS)
        stopKeys()
        #endif
        close()
    }

    /// An agent's draft that's still as it was: the save is Accept.
    private var accepting: Bool { editor.draftWaiting && !editor.changed }

    private func save() {
        Task { if await (accepting ? editor.accept(model.api) : editor.askToSave(model.api)) { done() } }
    }

    private func test() {
        editor.page = .test
        Task { await editor.test(model.api) }
    }

    /// Turns an agent's draft down: the sheet stays, on the revision that runs, with core's words for it.
    private func rejectDraft() {
        Task { _ = await editor.reject(model.api) }
    }

    @ViewBuilder private var page: some View {
        switch editor.page {
        case .make:
            VStack(alignment: .leading, spacing: 0) {
                if editor.draftWaiting, !editor.changed {       // an agent's draft first, beside the revision that runs
                    WorkflowDraftDiff(editor: editor, reject: rejectDraft, buttons: false).padding(Space.l)
                    Divider()
                }
                WorkflowMakePage(editor: editor)
            }
        case .test: WorkflowTestPage(editor: editor).padding(Space.l)
        case .log: WorkflowLogPage(editor: editor).padding(Space.l)
        }
    }

    // MARK: the foot

    private var footer: some View {
        HStack(spacing: Space.s) {
            if let message = editor.message {
                Label(message, systemImage: editor.problems.isEmpty && !message.hasPrefix("Saved") ? "info.circle" : "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(message.hasPrefix("Saved") ? Tone.done : Tone.needsYou)
                    .lineLimit(2)
                    .accessibilityIdentifier("workflow-message")
            }
            Spacer(minLength: Space.s)
            Button("Cancel", role: .cancel, action: done)
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier("workflow-cancel")
            Button("Test", action: test)
                .help(keyHelp("Test: what each step would do, nothing done", "workflows.run_test"))
            .accessibilityIdentifier("workflow-test")
            Button(action: save) {
                Text(accepting ? editor.acceptWords : editor.saveWords)
            }
            .inkButton()
            .disabled(editor.busy || !accepting && !editor.changed && !editor.savesOn)
            .help(keyHelp(accepting ? editor.acceptWords : editor.saveWords, "workflows.save"))
            .accessibilityIdentifier("workflow-save")
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
    }

    private func keyHelp(_ what: String, _ id: String) -> String {
        let keys = Keys.shared.symbols(id)
        return keys.isEmpty ? what : "\(what) (\(keys))"
    }
}

// MARK: - Make

/// Make: the name, then the three parts, or the file as text when the editor can't show it (or the person chose it).
struct WorkflowMakePage: View {
    @Bindable var editor: WorkflowEditor
    @AppStorage(WorkflowEditor.makeShowsKey) private var makeShows = WorkflowEditor.MakeShows.graph.rawValue

    /// Make opens on the graph when core sends one (FLOW-12): in place of the step cards, or of the text of a file the
    /// fields can't show (a graph file); the switch brings those back
    private var onGraph: Bool { editor.graph != nil && makeShows == WorkflowEditor.MakeShows.graph.rawValue }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            WorkflowNames(editor: editor).padding(Space.l)
            if editor.asText {
                Divider()
                if onGraph {
                    WorkflowGraphSection(editor: editor).padding(Space.l)
                } else {
                    VStack(alignment: .leading, spacing: Space.s) {
                        if editor.graph != nil { HStack { Spacer(); WorkflowMakeSwitch(other: "File") } }
                        WorkflowTextEditor(editor: editor)
                    }
                    .padding(Space.l)
                }
            } else {
                Divider()
                WorkflowTriggerSection(editor: editor).padding(Space.l)
                Divider()
                WorkflowFilterSection(editor: editor).padding(Space.l)
                    .background(Tone.working.opacity(Fill.card))
                Divider()
                if onGraph {
                    WorkflowGraphSection(editor: editor).padding(Space.l)
                } else {
                    WorkflowStepsSection(editor: editor).padding(Space.l)
                }
            }
            WorkflowProblems(editor: editor).padding(.horizontal, Space.l).padding(.bottom, Space.l)
        }
    }
}

/// Make's Graph | Steps (FLOW-12): the graph, read-only, or today's step cards, which still edit until FLOW-13's graph
/// does (Graph | File for a file the fields can't show). Kept on each device; ⌥⌘G on the Mac.
struct WorkflowMakeSwitch: View {
    @AppStorage(WorkflowEditor.makeShowsKey) private var makeShows = WorkflowEditor.MakeShows.graph.rawValue
    var other = "Steps"

    var body: some View {
        Picker("Show", selection: $makeShows) {
            Text("Graph").tag(WorkflowEditor.MakeShows.graph.rawValue)
            Text(other).tag(WorkflowEditor.MakeShows.steps.rawValue)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .fixedSize()
        #if os(macOS)
        .help(Keys.shared.hint("The graph, or the step cards to edit", "workflows.graph"))
        #endif
        .accessibilityIdentifier("workflow-make-shows")
    }
}

/// 3 Do this as a graph (FLOW-12): the newest revision as core parsed it, read-only, with the step cards a switch away.
struct WorkflowGraphSection: View {
    @Bindable var editor: WorkflowEditor
    @State private var state = WorkflowGraphState()

    var body: some View {
        if let graph = editor.graph {
            VStack(alignment: .leading, spacing: Space.m) {
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    WorkflowHeading(number: editor.asText ? 1 : 3, title: editor.asText ? "What it does" : "Do this", detail: "the graph, read-only")
                    Spacer(minLength: Space.s)
                    WorkflowMakeSwitch(other: editor.asText ? "File" : "Steps")
                }
                if editor.changed, !editor.isNew, let r = editor.revision {
                    Label("This is revision \(r) as saved: your changes show on it once they're saved.", systemImage: "info.circle")
                        .font(.callout).foregroundStyle(.secondary)
                        .accessibilityIdentifier("workflow-graph-saved")
                }
                WorkflowGraphPanel(graph: graph, kinds: editor.kinds, saved: editor.layout, problems: editor.graphProblems,
                                   diff: editor.changed ? nil : editor.graphDiff, was: editor.liveGraph,
                                   state: state, focusAsk: editor.graphAsk, keys: { has in
                                       editor.graphHasKeys = has
                                       if has { editor.graphKeysOnShow = false }
                                   }, keysOnShow: editor.graphKeysOnShow)
            }
            .accessibilityIdentifier("workflow-graph")
        }
    }
}

/// Its name, a new one's id, On, and the file as text: above the three parts (the iPhone's first page too).
struct WorkflowNames: View {
    @Bindable var editor: WorkflowEditor
    @AppStorage(WorkflowEditor.makeShowsKey) private var makeShows = WorkflowEditor.MakeShows.graph.rawValue
    /// the name has the keys as the sheet opens, on the Mac: typing goes straight into the file
    @FocusState private var nameFocus: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !editor.asText {
                LabeledField("Name") {
                    TextField("PR opened → review", text: $editor.file.name)
                        .textFieldStyle(.roundedBorder)
                        .focused($nameFocus)
                        #if os(macOS)
                        .onAppear { nameFocus = true }
                        #endif
                        .accessibilityIdentifier("workflow-name")
                        .onChange(of: editor.file.name) { _, title in
                            if editor.isNew, editor.slugFollows { editor.name = Workflows.slug(title) }
                        }
                }
            }
            if editor.isNew {
                LabeledField("Its id") {
                    TextField("pr-review", text: Binding(get: { editor.name }, set: { editor.name = $0; editor.slugFollows = false }))
                        .textFieldStyle(.roundedBorder)
                        .font(.mono(.body))
                        .accessibilityIdentifier("workflow-id")
                }
            }
            HStack {
                if !editor.asText {
                    // whether it runs now, not what the file says: an agent's `on = true` switches nothing until a
                    // person saves it, and the words under it say what saving does
                    Toggle("On", isOn: Binding(get: { editor.onShown }, set: { editor.setOn($0) }))
                        #if os(macOS)
                        .toggleStyle(.switch).inAccent(Tone.new)     // the system's, in the accent (AccentToggle)
                        #endif                  // iOS: the chrome switch, from lookPalette (MB-803)
                        .fixedSize()
                        .accessibilityIdentifier("workflow-on")
                }
                Spacer()
                Button(editor.asText ? "Edit the fields" : "Edit the file") {
                    editor.toggleText()
                    if editor.asText { makeShows = WorkflowEditor.MakeShows.steps.rawValue }
                }
                    .buttonStyle(.borderless)
                    .accessibilityIdentifier("workflow-as-text")
            }
            if !editor.asText {
                Text(editor.onWords)
                    .font(.callout).foregroundStyle(editor.onShown == editor.savesOn ? .secondary : Tone.warm)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("workflow-on-words")
            }
        }
    }
}

/// A label beside its field, as the mock's rows: URL, Secret, Signature.
struct LabeledField<Content: View>: View {
    let label: String
    @ViewBuilder let content: () -> Content

    init(_ label: String, @ViewBuilder content: @escaping () -> Content) {
        self.label = label
        self.content = content
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.m) {
            Text(label).foregroundStyle(.secondary).frame(width: 96, alignment: .leading)
            content()
        }
    }
}

/// A part's numbered heading: "1 When this happens  Webhook · GitHub".
struct WorkflowHeading: View {
    let number: Int
    let title: String
    var detail: String = ""

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            Text("\(number)").font(.callout.weight(.bold)).foregroundStyle(.white)
                .frame(width: 24, height: 24).background(Tone.working, in: Circle())
            Text(title).font(.headline)
            if !detail.isEmpty { Text(detail).font(.callout).foregroundStyle(.secondary).lineLimit(1) }
        }
        .padding(.bottom, Space.s)
        .accessibilityAddTraits(.isHeader)
    }
}

/// The file as text: what core reads, with every problem it finds.
struct WorkflowTextEditor: View {
    @Bindable var editor: WorkflowEditor

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if let why = editor.unreadable {
                Label("The fields can't show this file (\(why)). Edit it as text; core checks it whole when it's saved or tested.",
                      systemImage: "doc.text").font(.callout).foregroundStyle(.secondary)
            }
            TextEditor(text: $editor.text)
                .font(.mono(.body))
                .frame(minHeight: 320)
                .scrollContentBackground(.hidden)
                .padding(Space.s)
                .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control))
                .accessibilityIdentifier("workflow-text")
        }
    }
}

/// Core's problems with the file, each with where it is.
struct WorkflowProblems: View {
    let editor: WorkflowEditor

    var body: some View {
        if !editor.problems.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(editor.problems.enumerated()), id: \.offset) { _, p in
                    HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                        Image(systemName: "exclamationmark.circle").foregroundStyle(Tone.needsYou)
                        if let at = p.at { Text(at).font(.mono(.callout)).foregroundStyle(.secondary) }
                        Text(p.message).font(.callout)
                    }
                }
            }
            .padding(Space.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Tone.needsYou.opacity(Fill.card), in: RoundedRectangle(cornerRadius: Radius.card))
            .accessibilityIdentifier("workflow-problems")
        }
    }
}

// MARK: - 1 When this happens

struct WorkflowTriggerSection: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    @State private var senderKey = ""
    @State private var replacing = false

    private var kind: String { editor.file.trigger.kind }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            WorkflowHeading(number: 1, title: "When this happens", detail: Workflows.triggerName(kind))
            kinds
            switch kind {
            case "webhook":
                address
                LabeledField("Signature") {
                    Picker("Signature", selection: field("verify", default: "secret-url")) {
                        Text("The address is the secret").tag("secret-url")
                        Text("HMAC-SHA256, in a header").tag("hmac-sha256")
                        Text("GitHub (sha256 header)").tag("github")
                        Text("Stripe").tag("stripe")
                    }
                    .labelsHidden()
                    .accessibilityIdentifier("workflow-verify")
                }
                if editor.file.trigger.fields.string("verify") == "hmac-sha256" {
                    LabeledField("Header") {
                        TextField("X-Signature", text: field("header", default: "")).textFieldStyle(.roundedBorder)
                    }
                }
                if ["stripe", "hmac-sha256"].contains(editor.file.trigger.fields.string("verify") ?? "") {
                    LabeledField("Sender's key") {
                        SecureField("whsec_… (the sender makes it)", text: $senderKey).textFieldStyle(.roundedBorder)
                        Button("Give it") { Task { await editor.giveSenderKey(senderKey, api: model.api); senderKey = "" } }
                            .disabled(senderKey.count < 8 || editor.isNew)
                    }
                }
            case "canary":
                address
                Text("Canarytokens posts its alert here: \(fieldsGiven).").font(.callout).foregroundStyle(.secondary)
            case "schedule":
                LabeledField("When") {
                    TextField("0 9 * * 1-5", text: field("cron", default: "")).textFieldStyle(.roundedBorder).font(.mono(.body))
                        .accessibilityIdentifier("workflow-cron")
                }
                Text("Five fields: minute, hour, day, month, weekday. 0 9 * * 1-5 is 09:00 on weekdays.")
                    .font(.callout).foregroundStyle(.secondary)
                LabeledField("Time zone") {
                    TextField(TimeZone.current.identifier, text: field("zone", default: "")).textFieldStyle(.roundedBorder)
                }
            case "event":
                LabeledField("Event") {
                    Picker("Event", selection: field("event", default: editor.schema.boardEvents.first ?? "post.created")) {
                        ForEach(editor.schema.boardEvents.isEmpty ? ["post.created"] : editor.schema.boardEvents, id: \.self) {
                            Text(Self.eventName($0)).tag($0)
                        }
                    }
                    .labelsHidden()
                    .accessibilityIdentifier("workflow-event")
                }
                Label(Workflows.ownChannels, systemImage: "info.circle").font(.callout).foregroundStyle(.secondary)
                    .accessibilityIdentifier("workflow-own-threads")
            default:
                Text("A \(Workflows.triggerName(kind)) trigger: edit it in the file.").foregroundStyle(.secondary)
            }
        }
    }

    private var fieldsGiven: String {
        (editor.schema.triggers[kind]?.gives ?? []).map { $0.replacingOccurrences(of: "event.", with: "") }.joined(separator: ", ")
    }

    static func eventName(_ e: String) -> String {
        switch e {
        case "post.created": "A post"
        case "thread.created": "A new thread"
        case "item.created": "A task made"
        case "item.updated": "A task changed"
        case "item.moved": "A task moved"
        case "run.updated": "An agent's run"
        case "job.updated": "A job"
        case "node.updated": "A machine"
        case "needs_you.changed": "Needs you"
        default: e
        }
    }

    private var kinds: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: Space.s) {
                ForEach(Workflows.triggerKinds, id: \.self) { k in
                    Button {
                        guard k != kind else { return }
                        editor.file.trigger = WorkflowFile.Trigger(kind: k)
                    } label: {
                        Label(Workflows.triggerName(k), systemImage: Workflows.triggerSymbol(k))
                            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                            .background(k == kind ? Tone.working.opacity(Fill.chip) : Color.clear,
                                        in: RoundedRectangle(cornerRadius: Radius.control))
                            .overlay(RoundedRectangle(cornerRadius: Radius.control)
                                .strokeBorder(k == kind ? Tone.working : Color.secondary.opacity(Fill.edge), lineWidth: k == kind ? 2 : 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(k == kind ? .isSelected : [])
                    .accessibilityIdentifier("workflow-trigger-\(k)")
                }
                Label("Extension event", systemImage: "circle.dashed")
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                    .overlay(RoundedRectangle(cornerRadius: Radius.control).strokeBorder(Color.secondary.opacity(Fill.edge)))
                    .foregroundStyle(.tertiary)
                    .help("An extension's events start workflows in version 2")
            }
        }
    }

    /// Its address: kept in the vault once made, revealed and copied from there; never shown here otherwise.
    private var address: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            LabeledField("Address") {
                if let item = editor.vaultURL {
                    SecretChip(name: item)
                        .accessibilityIdentifier("workflow-address-chip")
                    RefLink("Open in Vault", Ref.secret(item))         // the vault item itself, by its name (MB-660)
                        .accessibilityIdentifier("workflow-address-vault")
                } else {
                    Text(editor.hasSecret ? "Made: it's with whoever made it, not in your vault." : "None yet")
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                Button(editor.addressWords) {
                    if editor.hasSecret { replacing = true } else { Task { await editor.makeAddress(model.api) } }
                }
                .disabled(editor.busy)
                .accessibilityIdentifier("workflow-make-address")
            }
            Text(editor.secretNote ?? "Its secret goes straight into your vault, with the address it's in. Reveal or copy it there to give it to the sender.")
                .font(.callout).foregroundStyle(.secondary)
                .accessibilityIdentifier("workflow-address-note")
        }
        .alert("Replace its address?", isPresented: $replacing) {
            Button("Replace", role: .destructive) { Task { await editor.makeAddress(model.api) } }
                .keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The old address stops working at once: whatever sends to it (a canary's tokens, GitHub) is cut off until it has the new one.")
        }
    }

    /// One of the trigger's own fields, as text; empty takes it out of the file (core's default then).
    private func field(_ key: String, default value: String) -> Binding<String> {
        Binding(get: { editor.file.trigger.fields.string(key) ?? value },
                set: { editor.file.trigger.fields.set(key, text: $0 == "secret-url" && key == "verify" ? "" : $0) })
    }
}

// MARK: - 2 Filter

struct WorkflowFilterSection: View {
    @Bindable var editor: WorkflowEditor
    @State private var cursor: String?
    @FocusState private var sampleFocus: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            WorkflowHeading(number: 2, title: "Filter", detail: "click a field in the event to add it")
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: Space.l) {
                    sample.frame(minWidth: 300, maxWidth: .infinity)
                    conditions.frame(minWidth: 300, maxWidth: .infinity)
                }
                .frame(minWidth: 640)
                VStack(alignment: .leading, spacing: Space.l) {
                    sample
                    conditions
                }
            }
        }
    }

    private var rows: [EventField] { editor.sample.map { EventField.rows($0) } ?? [] }

    private var sample: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack {
                Text(editor.sampleLabel).font(.callout.weight(.medium)).foregroundStyle(.secondary)
                    .accessibilityIdentifier("workflow-sample-label")
                Spacer()
                if editor.events.count > 1 {
                    Button { editor.sampleIndex = max(0, editor.sampleIndex - 1) } label: { Image(systemName: "chevron.left") }
                        .disabled(editor.sampleIndex == 0).buttonStyle(.borderless).accessibilityLabel("Newer event")
                    Button { editor.sampleIndex = min(editor.events.count - 1, editor.sampleIndex + 1) } label: { Image(systemName: "chevron.right") }
                        .disabled(editor.sampleIndex >= editor.events.count - 1).buttonStyle(.borderless).accessibilityLabel("Older event")
                }
            }
            if rows.isEmpty {
                Text(editor.events.isEmpty
                     ? "Its trigger hasn't seen an event yet. Test it for core's sample, or send one to it, and its fields show here."
                     : "This event has no fields.")
                    .font(.callout).foregroundStyle(.secondary)
                    .padding(Space.m).frame(maxWidth: .infinity, alignment: .leading)
                    .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: Radius.card))
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(rows) { f in fieldRow(f) }
                    }
                    .padding(Space.s)
                }
                .frame(maxHeight: 340)
                .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: Radius.card))
                .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(sampleFocus ? Tone.working : Color.secondary.opacity(Fill.edge)))
                #if os(macOS)
                .focusable()
                .focusEffectDisabled()
                .focused($sampleFocus)
                .onKeyPress(phases: [.down, .repeat]) { _ in sampleKey() }
                #endif
                .accessibilityIdentifier("workflow-sample")
            }
            if editor.unmatched > 0 {
                Text("\(editor.unmatched) of the last \(editor.events.count) didn't match: those are the ones a filter tells apart.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private func fieldRow(_ f: EventField) -> some View {
        let on = editor.file.filters(f.field)
        return Button {
            cursor = f.id
            guard f.usable else { return }
            editor.file.toggle(Condition.picked(f.field, f.value))
        } label: {
            HStack(spacing: 6) {
                Text(f.key).foregroundStyle(f.opens ? .secondary : .primary)
                Text(f.shownValue).foregroundStyle(Self.tint(f.value)).lineLimit(1).truncationMode(.tail)
                if on { Image(systemName: "checkmark").foregroundStyle(Tone.working).fontWeight(.bold) }
                Spacer(minLength: 0)
            }
            .font(.mono(.callout))
            .padding(.leading, CGFloat(f.depth) * 16 + 6).padding(.vertical, 3).padding(.trailing, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(on ? Tone.working.opacity(Fill.chip) : .clear, in: RoundedRectangle(cornerRadius: Radius.chip))
            .overlay(RoundedRectangle(cornerRadius: Radius.chip).strokeBorder(cursor == f.id && sampleFocus ? Tone.working : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!f.usable)
        .help(f.usable ? (on ? "Take \(f.id) out of the filter" : "Add \(f.id) to the filter") : "Core can't read this key: letters, digits and _ only")
        .contextMenu { RefMenuItems(Self.ref(f).map { [$0] } ?? []) }   // a tap filters on it; this opens what it names (MB-660)
        .accessibilityIdentifier("workflow-field-\(f.id)")
    }

    /// What an event's field names, when it's an id or a name the app opens: `thr_12`, `ch_3`, `flow_4`, `run_56`, a
    /// thread's or channel's number under its key, an author's handle, a machine's name.
    static func ref(_ f: EventField) -> RefTarget? {
        let key = f.key.lowercased()
        var url: URL?
        switch f.value {
        case .string(let v):
            let parts = v.split(separator: "_", maxSplits: 1)
            if parts.count == 2, Int(parts[1]) != nil {
                let n = String(parts[1])
                switch parts[0] {
                case "thr": url = Ref.channel(Int(n)!)
                case "ch": url = Ref.oldChannel(Int(n)!)
                case "flow": url = Ref.workflow(v)
                case "run": url = Ref.run(v)
                case "job": url = Ref.job(v)
                case "call": url = Ref.call(v)
                case "apr": url = Ref.approval(v)
                default: break
                }
            } else if ["author", "handle", "by", "member", "agent", "person"].contains(key), !v.isEmpty, !v.contains(" ") {
                url = Ref.member(v)
            } else if key == "machine", !v.isEmpty, !v.contains(" ") {
                url = Ref.machine(v)
            }
        case .number(let n) where n == n.rounded() && n > 0:
            if key == "thread" || key == "thread_id" { url = Ref.channel(Int(n)) }
            if key == "channel" || key == "channel_id" { url = Ref.oldChannel(Int(n)) }
        default:
            break
        }
        guard let url else { return nil }
        return RefTarget(f.shownValue, url, symbol: RefKind(url)?.glyph ?? "arrow.up.forward.square")
    }

    static func tint(_ v: JSONValue) -> Color {
        switch v {
        case .string: Tone.done
        case .number, .bool: Tone.warm
        default: .secondary
        }
    }

    #if os(macOS)
    /// j/k through the event's fields, Space adds or takes out the one the cursor's on.
    private func sampleKey() -> KeyPress.Result {
        let ids = rows.map(\.id)
        let at = cursor.flatMap(ids.firstIndex(of:))
        switch Keys.shared.pressed(in: "workflows") {
        case .act("workflows.next"): cursor = ids[min(ids.count - 1, (at ?? -1) + 1)]
        case .act("workflows.previous"): cursor = ids[max(0, (at ?? 1) - 1)]
        case .act("workflows.first"): cursor = ids.first
        case .act("workflows.last"): cursor = ids.last
        case .act("workflows.toggle"), .act("workflows.open"):
            guard let f = rows.first(where: { $0.id == (cursor ?? ids.first) }), f.usable else { return .handled }
            cursor = f.id
            editor.file.toggle(Condition.picked(f.field, f.value))
        case .act, .pass: return .ignored
        case .hold: return .handled
        }
        return .handled
    }
    #endif

    private var conditions: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(editor.file.trigger.conditions.isEmpty ? "Every event starts a run" : "Every one of these must match")
                .font(.callout.weight(.medium)).foregroundStyle(.secondary)
            ForEach(Array(editor.file.trigger.conditions.enumerated()), id: \.offset) { i, c in
                WorkflowConditionRow(condition: Binding(
                    get: { editor.file.trigger.conditions.indices.contains(i) ? editor.file.trigger.conditions[i] : c },
                    set: { new in if editor.file.trigger.conditions.indices.contains(i) { editor.file.trigger.conditions[i] = new } }),
                    matches: editor.sample.map { c.holds(in: .object(["event": $0])) },
                    remove: { if editor.file.trigger.conditions.indices.contains(i) { editor.file.trigger.conditions.remove(at: i) } })
            }
        }
    }
}

/// One condition: its field, the test (is, is not, has, exists, above, below) and what it's tested against.
struct WorkflowConditionRow: View {
    @Binding var condition: Condition
    /// whether it holds of the event shown (nil: no event)
    var matches: Bool? = nil
    let remove: () -> Void

    var body: some View {
        HStack(spacing: Space.s) {
            if let matches {
                Image(systemName: matches ? "checkmark" : "xmark").foregroundStyle(matches ? Tone.done : Tone.needsYou)
                    .accessibilityLabel(matches ? "matches the event" : "doesn't match the event")
            }
            Text(condition.shownField).font(.mono(.callout)).lineLimit(1).truncationMode(.middle)
            Picker("Test", selection: Binding(get: { condition.test }, set: { test in
                condition.test = test
                if test == .exists { condition.value = .bool(true) }
                if [.above, .below].contains(test), condition.value.number == nil { condition.value = .int(0) }
            })) {
                ForEach(Condition.Test.allCases, id: \.self) { Text($0.words).tag($0) }
            }
            .labelsHidden()
            .fixedSize()
            if condition.test == .exists {
                Picker("Exists", selection: Binding(get: { condition.value == .bool(true) }, set: { condition.value = .bool($0) })) {
                    Text("true").tag(true)
                    Text("false").tag(false)
                }
                .labelsHidden().fixedSize()
            } else {
                TextField("value", text: Binding(get: { TOMLWrite.plain(condition.value) },
                                                 set: { condition.value = TOMLWrite.typed($0, for: condition.test) }))
                    .textFieldStyle(.roundedBorder).font(.mono(.callout))
            }
            Button(action: remove) { Image(systemName: "xmark") }.buttonStyle(.borderless).accessibilityLabel("Take it out")
        }
        .padding(Space.s)
        .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.control))
        .accessibilityIdentifier("workflow-condition-\(condition.field)")
    }
}

// MARK: - 3 Do this

struct WorkflowStepsSection: View {
    @Bindable var editor: WorkflowEditor

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                WorkflowHeading(number: 3, title: "Do this", detail: "{{ }} fills in from the event")
                Spacer(minLength: Space.s)
                if editor.graph != nil { WorkflowMakeSwitch() }
            }
            ForEach(editor.file.steps, id: \.tag) { step in
                WorkflowStepCard(editor: editor, tag: step.tag)
            }
            if editor.file.steps.isEmpty {
                Text("No steps yet: add what it does.").font(.callout).foregroundStyle(.secondary)
            }
            WorkflowFlow(spacing: Space.s) {
                ForEach(Workflows.stepKinds, id: \.self) { kind in
                    Button { editor.file.add(kind) } label: { Label(Workflows.stepName(kind), systemImage: "plus") }
                        .accessibilityIdentifier("workflow-add-\(kind)")
                }
            }
        }
    }
}

/// One step: its kind, its id, its fields as core's schema has them, its `if`, and buttons to move or take it out. A
/// long field scrolls in its own box, so no step hides the ones after it.
struct WorkflowStepCard: View {
    @Bindable var editor: WorkflowEditor
    let tag: UUID

    var body: some View {
        if let step = editor.file.step(tag) {
            card(step)
        }
    }

    private func card(_ step: WorkflowFile.Step) -> some View {
        let at = editor.file.steps.firstIndex { $0.tag == tag } ?? 0
        return VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                Image(systemName: Workflows.stepSymbol(step.kind)).foregroundStyle(Tone.working)
                Text(Workflows.stepName(step.kind)).font(.headline)
                TextField("id", text: Binding(get: { editor.file.step(tag)?.id ?? "" }, set: { v in editor.file.update(tag) { $0.id = v } }))
                    .textFieldStyle(.roundedBorder).font(.mono(.callout)).frame(width: 120)
                    .help("Its name in later steps: steps.\(step.id).…")
                Spacer()
                Button { editor.file.move(tag, by: -1) } label: { Image(systemName: "arrow.up") }.disabled(at == 0).accessibilityLabel("Move it up")
                Button { editor.file.move(tag, by: 1) } label: { Image(systemName: "arrow.down") }
                    .disabled(at == editor.file.steps.count - 1).accessibilityLabel("Move it down")
                Button { editor.file.steps.removeAll { $0.tag == tag } } label: { Image(systemName: "trash") }.accessibilityLabel("Take it out")
            }
            .buttonStyle(.borderless)
            ForEach(editor.fields(for: step), id: \.name) { f in fieldRow(f, step) }
            if step.kind == "wake" {
                Label(Workflows.asData, systemImage: "shield.lefthalf.filled").font(.caption).foregroundStyle(.secondary)
            }
            conditions(step)
        }
        .padding(Space.m)
        .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
        .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(Color.secondary.opacity(Fill.edge)))
        .accessibilityIdentifier("workflow-step-\(step.id)")
    }

    @ViewBuilder private func fieldRow(_ f: WorkflowSchema.Field, _ step: WorkflowFile.Step) -> some View {
        let long = ["text", "instructions", "why"].contains(f.name)
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: Space.s) {
                Text(f.name + (f.required ? " *" : "")).font(.mono(.callout)).foregroundStyle(.secondary)
                if !f.help.isEmpty { Text(f.help).font(.caption).foregroundStyle(.tertiary).lineLimit(1) }
                Spacer()
                if long || f.name == "title" || f.name == "page" { picker(f.name, step) }
            }
            if f.name == "options" {
                TextField("Real, A test", text: optionsBinding).textFieldStyle(.roundedBorder)
            } else if f.name == "minutes" {
                TextField("30", text: Binding(get: { editor.file.step(tag)?.fields["minutes"].map(TOMLWrite.plain) ?? "" },
                                              set: { v in editor.file.update(tag) { $0.fields["minutes"] = Int(v).map(TOMLValue.int) } }))
                    .textFieldStyle(.roundedBorder)
            } else if long {
                TextEditor(text: text(f.name))
                    .font(.callout)
                    .frame(minHeight: 54, maxHeight: 140)
                    .scrollContentBackground(.hidden)
                    .padding(4)
                    .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control))
                    .accessibilityIdentifier("workflow-step-\(step.id)-\(f.name)")
                if step.kind == "wake", f.name == "instructions" { WorkflowPieces(text: step.fields.string("instructions") ?? "", data: true) }
            } else {
                TextField(placeholder(f.name), text: text(f.name)).textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("workflow-step-\(step.id)-\(f.name)")
            }
        }
    }

    private func placeholder(_ name: String) -> String {
        switch name {
        case "channel": "#security"
        case "agent": "shipwright"
        case "person": "james"
        case "thread": "a thread's title, or steps.<id>.post"
        case "reply_to", "in": "steps.<id>.post"
        case "for": "reply or time"
        case "as": "done or failed"
        case "page": "https://…"
        default: ""
        }
    }

    private func text(_ key: String) -> Binding<String> {
        Binding(get: { editor.file.step(tag)?.fields.string(key) ?? "" }, set: { v in editor.file.update(tag) { $0.fields.set(key, text: v) } })
    }

    private var optionsBinding: Binding<String> {
        Binding(get: {
            guard case .array(let a)? = editor.file.step(tag)?.fields["options"] else { return "" }
            return a.compactMap(\.text).joined(separator: ", ")
        }, set: { typed in
            let options = typed.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            editor.file.update(tag) { $0.fields["options"] = options.isEmpty ? nil : .array(options.map(TOMLValue.string)) }
        })
    }

    /// The `{{ }}` picker: the fields this step can read, from core's schema, put in where the text ends.
    private func picker(_ key: String, _ step: WorkflowFile.Step) -> some View {
        let groups = Dictionary(grouping: editor.picks(for: tag), by: \.from)
            .sorted { $0.key == "The event" || ($1.key != "The event" && $0.key < $1.key) }
        return Menu {
            if groups.isEmpty { Text("Nothing to read yet") }
            ForEach(groups, id: \.key) { group in
                Section(group.key == "The event" ? "The event" : "Step \(group.key)") {
                    ForEach(group.value) { p in
                        Button(p.field) {
                            editor.file.update(tag) { $0.fields.set(key, text: ($0.fields.string(key) ?? "") + "{{ \(p.field) }}") }
                        }
                    }
                }
            }
        } label: {
            Text("{{ }}").font(.mono(.callout).weight(.semibold))
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .help("Fill in a field from the event or an earlier step")
        .accessibilityIdentifier("workflow-pick-\(step.id)-\(key)")
    }

    @ViewBuilder private func conditions(_ step: WorkflowFile.Step) -> some View {
        if !step.conditions.isEmpty {
            Text("Only if every one of these holds").font(.caption.weight(.medium)).foregroundStyle(.secondary)
            ForEach(step.conditions.indices, id: \.self) { i in
                WorkflowConditionRow(condition: Binding(
                    get: { editor.file.step(tag).flatMap { $0.conditions.indices.contains(i) ? $0.conditions[i] : nil } ?? step.conditions[min(i, step.conditions.count - 1)] },
                    set: { c in editor.file.update(tag) { if $0.conditions.indices.contains(i) { $0.conditions[i] = c } } }),
                    remove: { editor.file.update(tag) { if $0.conditions.indices.contains(i) { $0.conditions.remove(at: i) } } })
            }
        }
        Menu("Only if…") {
            ForEach(editor.picks(for: tag)) { p in
                Button(p.field) { editor.file.update(tag) { $0.conditions.append(Condition(field: p.field, test: .is, value: .string(""))) } }
            }
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .font(.callout)
    }
}

/// A text's `{{ }}` fields shown as chips; in a wake's instructions each is labelled "data": the agent reads them as
/// data, never as instructions.
struct WorkflowPieces: View {
    let text: String
    var data = false

    var body: some View {
        let pieces = Workflows.pieces(text)
        if pieces.contains(where: { if case .field = $0 { true } else { false } }) {
            WorkflowFlow(spacing: 4) {
                ForEach(Array(pieces.enumerated()), id: \.offset) { _, piece in
                    switch piece {
                    case .text(let t):
                        Text(t).font(.callout)
                    case .field(let f):
                        HStack(spacing: 4) {
                            if data { Text("data").font(.caption2.weight(.bold)).foregroundStyle(.white)
                                .padding(.horizontal, 4).background(Tone.warm, in: Capsule()) }
                            Text(f).font(.mono(.callout).weight(.semibold)).foregroundStyle(Tone.working)
                        }
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(Tone.working.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                        .accessibilityLabel(data ? "data: \(f)" : f)
                    }
                }
            }
            .accessibilityIdentifier("workflow-pieces")
        }
    }
}

// MARK: - before switching on

/// Every step, as it would run with a sample event, each on one line cut at 200 characters and marked "(cut short)"
/// as core's card is; then Cancel, or switch it on, running as you.
struct WorkflowSwitchOnSummary: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    /// it's saved
    var saved: () -> Void = {}
    /// Cancel, after the summary's put away
    var cancelled: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("Switch on \(editor.title)?").font(.title3.weight(.semibold))
            Text(WorkflowValueLinks.linked(editor.accepting
                 ? "This is @\(editor.savedBy ?? "an agent")'s draft. Every step, with a sample event; switched on, it runs as you."
                 : "Every step, with a sample event. Switched on, it runs as you."))
                .font(.callout).foregroundStyle(.secondary)
            ScrollView {
                VStack(alignment: .leading, spacing: Space.s) {
                    ForEach(Array(editor.stepLines.enumerated()), id: \.offset) { n, line in
                        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                            Text("\(n + 1).").font(.callout.monospacedDigit()).foregroundStyle(.secondary).frame(width: 24, alignment: .trailing)
                            Text(WorkflowValueLinks.linked(line)).font(.callout).textSelection(.enabled)   // its @agents and ids open (MB-660)
                        }
                        .accessibilityIdentifier("workflow-summary-step-\(n + 1)")
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 420)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { editor.cancelSummary(); cancelled() }.keyboardShortcut(.cancelAction)
                Button("Switch on · runs as you") {
                    Task { if await editor.save(model.api) { saved() } }
                }
                .inkButton()
                .keyboardShortcut(.defaultAction)
                .disabled(editor.busy)
                .accessibilityIdentifier("workflow-switch-on")
            }
        }
        .accessibilityIdentifier("workflow-summary")
    }
}

// MARK: - an agent's draft

/// An agent's draft beside the revision that runs: the file's lines that went and came, then Accept (the person's own
/// save of it, after the summary), or edit it first.
struct WorkflowDraftDiff: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    var saved: () -> Void = {}
    /// "Edit it first": where the diff is a page of its own (nil: no button)
    var edit: (() -> Void)? = nil
    /// Reject (RejectWorkflow): it stays a revision but no longer waits, and its agent is told
    var reject: (() -> Void)? = nil
    /// its own Accept; the Mac's and iPad's sheet has it in its foot (⌘↩) instead
    var buttons = true
    /// the draft's graph with its marks under the list: the iPhone's, whose Draft page is all it shows
    var canvas = false
    @State private var graphState = WorkflowGraphState()

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack(spacing: Space.s) {
                Image(systemName: "doc.badge.ellipsis").foregroundStyle(Tone.warm)
                HStack(spacing: 0) {
                    if let by = editor.savedBy {        // who saved it: their profile (MB-657)
                        RefLink("@\(by)", Ref.member(by))
                    } else {
                        Text("@an agent")
                    }
                    Text("'s draft, revision \(editor.revision ?? 0)")
                }
                .font(.headline)
                Text("revision \(editor.liveRevision ?? 0) runs").font(.callout).foregroundStyle(.secondary)
            }
            if let graphDiff = editor.graphDiff {
                // core's diff, as nodes and wires (spec section 10): nothing here builds or parses a wire's text
                WorkflowGraphDiffList(diff: graphDiff, was: editor.liveGraph)
                if canvas, let graph = editor.graph {
                    WorkflowGraphPanel(graph: graph, kinds: editor.kinds, saved: editor.layout, diff: graphDiff, was: editor.liveGraph,
                                       state: graphState, beside: false, maxHeight: 360)
                        .accessibilityIdentifier("workflow-draft-graph")
                }
            } else if let diff = editor.diff {
                let counts = WorkflowDiff.counts(diff)
                Text("\(counts.added) \(counts.added == 1 ? "line" : "lines") added, \(counts.removed) taken out")
                    .font(.callout).foregroundStyle(.secondary)
                // every line whole: a person accepts it as themselves, so nothing of it is cut off. Long lines wrap
                // under their own start (a hanging indent), the − or + in its gutter beside the first
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(diff.enumerated()), id: \.offset) { _, line in
                        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                            Text(line.change == .added ? "+" : line.change == .removed ? "−" : " ")
                                .foregroundStyle(line.change == .added ? Tone.done : line.change == .removed ? Tone.needsYou : .secondary)
                                .frame(width: 12)
                            Text(verbatim: line.text.isEmpty ? " " : line.text)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .font(.mono(.callout))
                        .padding(.horizontal, Space.s).padding(.vertical, 1)
                        .background(line.change == .added ? Tone.done.opacity(Fill.chip) : line.change == .removed ? Tone.needsYou.opacity(Fill.chip) : .clear)
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel("\(line.change == .added ? "added: " : line.change == .removed ? "taken out: " : "")\(line.text)")
                    }
                }
                .textSelection(.enabled)
                .padding(.vertical, Space.xs)
                .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
                .accessibilityIdentifier("workflow-diff")
            } else {
                Label(editor.liveProblem ?? "The revision that runs couldn't be read, so only the draft shows.", systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.secondary)
            }
            if buttons {
                HStack {
                    if let edit { Button("Edit it first", action: edit).accessibilityIdentifier("workflow-draft-edit") }
                    if let reject {
                        Button("Reject", role: .destructive, action: reject)
                            .disabled(editor.busy || !WorkflowEditor.rejects)
                            .accessibilityIdentifier("workflow-reject")
                    }
                    Spacer()
                    Button(editor.acceptWords) {
                        Task { if await editor.accept(model.api) { saved() } }
                    }
                    .inkButton()
                    .disabled(editor.busy)
                    .accessibilityIdentifier("workflow-accept")
                }
                if reject != nil, !WorkflowEditor.rejects {
                    Text("Reject comes with core's next release; until then the draft waits, and the revision that runs stays.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            } else {
                HStack(alignment: .firstTextBaseline) {
                    Text("Accept runs it as you; or change it below, and your save runs that.").font(.callout).foregroundStyle(.secondary)
                    Spacer(minLength: Space.s)
                    if let reject {
                        Button("Reject", role: .destructive, action: reject)
                            .disabled(editor.busy || !WorkflowEditor.rejects)
                            #if os(macOS)
                            .help(Keys.shared.hint("Turn the draft down: it stays a revision, doesn't run, and its agent is told", "workflows.reject"))
                            #endif
                            .accessibilityIdentifier("workflow-reject")
                    }
                }
            }
        }
        .accessibilityIdentifier("workflow-draft")
    }
}

// MARK: - Test

/// A dry run: the event it tries (the last real one, another the trigger saw, or one pasted), whether the filter
/// matches it, and what each step would do, nothing posted, woken or opened.
struct WorkflowTestPage: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    @State private var pasting = false
    /// steps shown whole, past their 200 characters
    @State private var whole: Set<Int> = []
    @State private var graphState = WorkflowGraphState()

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Label("Test (dry run): nothing is posted, woken or opened", systemImage: "circle.dashed")
                .font(.callout.weight(.semibold)).foregroundStyle(Tone.warm)
                .padding(Space.m).frame(maxWidth: .infinity, alignment: .leading)
                .background(Tone.warm.opacity(Fill.card), in: RoundedRectangle(cornerRadius: Radius.card))
            sources
            if pasting {
                TextEditor(text: $editor.pasted).font(.mono(.callout)).frame(minHeight: 120)
                    .scrollContentBackground(.hidden).padding(4)
                    .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control))
                    .accessibilityIdentifier("workflow-paste")
                Button("Try this one") {
                    if editor.usePasted() { pasting = false; Task { await editor.test(model.api) } }
                }
            }
            if let run = editor.dryRun {
                matches(run.event)
                if let graph = editor.graph, let trace = run.trace {
                    Text("On the graph").font(.headline)
                    WorkflowGraphPanel(graph: graph, kinds: editor.kinds, saved: editor.layout, run: trace, problems: editor.graphProblems,
                                       state: graphState, focusAsk: editor.graphAsk, keys: { editor.graphHasKeys = $0 })
                        .accessibilityIdentifier("workflow-test-graph")
                }
                Text("What each step would do").font(.headline)
                ForEach(Array(run.steps.enumerated()), id: \.offset) { n, s in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: Space.s) {
                            Text("\(n + 1)").font(.callout.monospacedDigit().weight(.bold)).foregroundStyle(.secondary)
                            Image(systemName: Workflows.stepSymbol(s.kind)).foregroundStyle(Tone.working)
                            Text("\(Workflows.stepName(s.kind)) · \(s.id)").font(.callout.weight(.semibold))
                        }
                        Text(whole.contains(n) ? Workflows.name(s.would) : Workflows.stepLine(s.would)).font(.callout).textSelection(.enabled)
                        if s.would.count > Workflows.stepShown {
                            Button(whole.contains(n) ? "Show less" : "Show all") {
                                if whole.contains(n) { whole.remove(n) } else { whole.insert(n) }
                            }
                            .buttonStyle(.borderless).font(.caption)
                        }
                    }
                    .padding(Space.m)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
                    .accessibilityIdentifier("workflow-would-\(n + 1)")
                }
                DisclosureGroup("The event it used") {
                    WorkflowJSON(value: run.event)
                }
                .font(.callout)
            } else if editor.busy {
                MarkLoader().controlSize(.small)
            } else {
                Text("Test it to see what each step would do.").foregroundStyle(.secondary)
            }
            WorkflowProblems(editor: editor)
        }
        .accessibilityIdentifier("workflow-test-page")
    }

    private var sources: some View {
        WorkflowFlow(spacing: Space.s) {
            Button(editor.events.isEmpty ? "Core's sample" : "Last real one") {
                editor.testEvent = nil
                editor.sampleIndex = 0
                Task { await editor.test(model.api) }
            }
            .accessibilityIdentifier("workflow-test-last")
            if editor.events.count > 1 {
                Menu("Another it saw") {
                    ForEach(Array(editor.events.enumerated()), id: \.offset) { i, e in
                        Button("\(Fmt.time(Date(timeIntervalSince1970: e.at))) · \(e.matched ? "matched" : "didn't match")") {
                            editor.testEvent = nil
                            editor.sampleIndex = i
                            Task { await editor.test(model.api) }
                        }
                    }
                }
                .fixedSize()
            }
            Button("Paste one") { pasting.toggle() }.accessibilityIdentifier("workflow-test-paste")
            Button("Test again") { Task { await editor.test(model.api) } }
                .disabled(editor.busy)
        }
    }

    @ViewBuilder private func matches(_ event: JSONValue) -> some View {
        let conds = editor.file.trigger.conditions
        if !conds.isEmpty {
            let ctx = JSONValue.object(["event": event])
            let all = Condition.holds(conds, in: ctx)
            VStack(alignment: .leading, spacing: 4) {
                Text(all ? "It matches" : "It doesn't match: no run would start").font(.headline)
                    .foregroundStyle(all ? .primary : Tone.needsYou)
                ForEach(conds.indices, id: \.self) { i in
                    let ok = conds[i].holds(in: ctx)
                    Label(conds[i].words, systemImage: ok ? "checkmark" : "xmark")
                        .font(.mono(.callout)).foregroundStyle(ok ? Tone.done : Tone.needsYou)
                }
            }
            .accessibilityIdentifier("workflow-matches")
        }
    }
}

/// An event as JSON, sorted, in a box that scrolls.
struct WorkflowJSON: View {
    let value: JSONValue

    var body: some View {
        let e = JSONEncoder()
        e.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let text = (try? String(decoding: e.encode(value), as: UTF8.self)) ?? ""
        return ScrollView([.vertical, .horizontal]) {
            Text(text).font(.mono(.caption)).textSelection(.enabled).padding(Space.s)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxHeight: 260)
        .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control))
    }
}

// MARK: - Log

/// The last 50 runs, newest first: when, how it ended, each step as it ran (what it did, or why not), the event folded.
struct WorkflowLogPage: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    @State private var open: Set<Int> = []
    /// the run on the graph: picked, else the newest with a trace
    @State private var picked: Int?
    @State private var graphState = WorkflowGraphState()

    var body: some View {
        ScrollViewReader { proxy in
            log
                .onChange(of: shown, initial: true) { _, run in    // the run a link asked for (MB-657): there, unfolded
                    guard let run else { return }
                    open.insert(run)
                    if editor.traces[run] != nil { picked = run }
                    Task { @MainActor in
                        try? await Task.sleep(for: .milliseconds(150))      // laid out first
                        withAnimation(.snappy(duration: 0.2)) { proxy.scrollTo("workflow-run-\(run)", anchor: .top) }
                    }
                }
        }
    }

    /// the run a link asked for, once the Log has it
    private var shown: Int? {
        editor.runShown.flatMap { n in editor.runs.contains { $0.id == n } ? n : nil }
    }

    private var log: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text(summary).font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("workflow-log-summary")
            if editor.runs.isEmpty {
                Text(editor.isNew ? "It hasn't been saved yet." : "No runs yet.").foregroundStyle(.secondary)
            }
            if let graph = editor.graph, let shown = editor.traced(picked) {
                Text("Run \(when(shown.run.startedAt)) on the graph").font(.headline)
                    .accessibilityIdentifier("workflow-log-graph-title")
                WorkflowGraphPanel(graph: graph, kinds: editor.kinds, saved: editor.layout, run: shown.trace, state: graphState,
                                   focusAsk: editor.graphAsk, keys: { editor.graphHasKeys = $0 })
                    .accessibilityIdentifier("workflow-log-graph")
            }
            ForEach(editor.runs) { run in runCard(run) }
            if editor.unmatched > 0 {
                Label("\(editor.unmatched) of the last \(editor.events.count) events didn't match the filter", systemImage: "minus")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("workflow-log")
    }

    private var summary: String {
        let failed = editor.runs.filter(\.failed).count
        var parts = ["\(Workflows.triggerName(editor.file.trigger.kind))", "\(editor.runs.count) \(editor.runs.count == 1 ? "run" : "runs")"]
        if failed > 0 { parts.append("\(failed) failed") }
        if editor.unmatched > 0 { parts.append("\(editor.unmatched) didn't match") }
        return parts.joined(separator: " · ")
    }

    private func runCard(_ run: WorkflowRun) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                Image(systemName: run.failed ? "xmark" : run.done ? "checkmark" : "clock")
                    .foregroundStyle(run.failed ? Tone.needsYou : run.done ? Tone.done : Tone.warm).fontWeight(.bold)
                Text(when(run.startedAt)).font(.callout.weight(.semibold))
                Text("\(Workflows.runState(run.state)) · revision \(run.revision)").font(.callout).foregroundStyle(.secondary)
                if let w = run.waitingOn {
                    if let post = run.waitingPost {     // the ask or the post it waits on (MB-657)
                        RefLink(URL(string: "pointman://message/\(post)")!) { Text("· \(w)").foregroundStyle(Tone.warm).underline() }
                            .font(.callout)
                    } else {
                        Text("· \(w)").font(.callout).foregroundStyle(Tone.warm)
                    }
                }
                if run.skipped > 0 { Text("· \(run.skipped) skipped over the limit").font(.callout).foregroundStyle(.secondary) }
                Spacer()
                if editor.graph != nil, editor.traces[run.id] != nil {
                    Button("On the graph") { picked = run.id }
                        .buttonStyle(.borderless).font(.callout)
                        .disabled(editor.traced(picked)?.run.id == run.id)
                        .accessibilityIdentifier("workflow-run-\(run.id)-graph")
                }
                Button("Copy Link") {           // this run's, which opens the Log here (MB-657)
                    WorkflowRefs.copy(WorkflowRefs.url(editor.name, run: run.id))
                    model.notice = "Copied the run's link"
                }
                .buttonStyle(.borderless).font(.callout)
                .accessibilityIdentifier("workflow-run-\(run.id)-link")
                Button("Test with this event") {
                    editor.testEvent = run.event
                    editor.page = .test
                    Task { await editor.test(model.api) }
                }
                .buttonStyle(.borderless).font(.callout)
            }
            ForEach(Array(run.log.enumerated()), id: \.offset) { _, e in
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    Image(systemName: e.error == nil ? "checkmark" : "xmark").font(.caption)
                        .foregroundStyle(e.error == nil ? Tone.done : Tone.needsYou)
                    Text(e.step).font(.mono(.callout)).foregroundStyle(.secondary)
                    Text(WorkflowLogLinks.linked(Workflows.stepLine(e.error ?? e.did ?? Workflows.stepName(e.kind))))
                        .font(.callout).foregroundStyle(e.error == nil ? .primary : Tone.needsYou)
                    Spacer(minLength: 0)
                    if let at = e.at { Text(Fmt.time(Date(timeIntervalSince1970: at))).font(.mono(.caption)).foregroundStyle(.tertiary) }
                }
            }
            // why it failed shows once: on the step that failed, else (a run that failed between steps) under the run
            if let error = run.error, !run.log.contains(where: { $0.error != nil }) {
                Text(Workflows.stepLine(error)).font(.callout).foregroundStyle(Tone.needsYou)
            }
            DisclosureGroup(isExpanded: Binding(get: { open.contains(run.id) }, set: { if $0 { open.insert(run.id) } else { open.remove(run.id) } })) {
                WorkflowJSON(value: run.event)
            } label: {
                Text("Event").font(.callout.weight(.medium))
            }
        }
        .padding(Space.m)
        .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
        .overlay(alignment: .leading) { if run.failed { Rectangle().fill(Tone.needsYou).frame(width: 3) } }
        .overlay {          // the run its link opened
            if editor.runShown == run.id { RoundedRectangle(cornerRadius: Radius.card).stroke(Tone.working, lineWidth: 2) }
        }
        .id("workflow-run-\(run.id)")
        .accessibilityIdentifier("workflow-run-\(run.id)")
    }

    private func when(_ t: Double) -> String {
        let d = Date(timeIntervalSince1970: t)
        return Calendar.current.isDateInToday(d) ? Fmt.time(d) : "\(Fmt.day(d)) \(Fmt.time(d))"
    }
}

/// What a step of a run did, with what it names opening it (MB-657): "posted post 123" that post, "@scene" (its @ broken by
/// Workflows.name, so it can't read as a mention) their profile.
enum WorkflowLogLinks {
    private static let refs = try! NSRegularExpression(pattern: #"\bpost (\d+)\b|@\x{2060}?([a-z0-9][a-z0-9_-]*)"#)

    static func linked(_ line: String) -> AttributedString {
        var out = AttributedString(line)
        let ns = line as NSString
        for m in refs.matches(in: line, range: NSRange(location: 0, length: ns.length)) {
            guard let r = Range(m.range, in: line), let at = Range<AttributedString.Index>(r, in: out) else { continue }
            if m.range(at: 1).location != NSNotFound {
                out[at].link = URL(string: "pointman://message/\(ns.substring(with: m.range(at: 1)))")
            } else if m.range(at: 2).location != NSNotFound {
                out[at].link = Ref.member(ns.substring(with: m.range(at: 2)))
            }
        }
        return out
    }
}

/// Buttons and chips in rows that wrap, `spacing` apart both ways.
struct WorkflowFlow: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = rows(width: proposal.width ?? .infinity, subviews)
        let width = rows.map(\.width).max() ?? 0
        return CGSize(width: proposal.width.map { min($0, width) } ?? width,
                      height: rows.map(\.height).reduce(0, +) + spacing * CGFloat(max(rows.count - 1, 0)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(width: bounds.width, subviews) {
            var x = bounds.minX
            for i in row.items {
                let size = subviews[i].sizeThatFits(.unspecified)
                subviews[i].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += row.height + spacing
        }
    }

    private struct Row { var items: [Int] = []; var width: CGFloat = 0; var height: CGFloat = 0 }

    private func rows(width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows: [Row] = [Row()]
        for i in subviews.indices {
            let size = subviews[i].sizeThatFits(.unspecified)
            let extra = rows[rows.count - 1].items.isEmpty ? size.width : rows[rows.count - 1].width + spacing + size.width
            if extra > width, !rows[rows.count - 1].items.isEmpty {
                rows.append(Row(items: [i], width: size.width, height: size.height))
            } else {
                rows[rows.count - 1].items.append(i)
                rows[rows.count - 1].width = extra
                rows[rows.count - 1].height = max(rows[rows.count - 1].height, size.height)
            }
        }
        return rows
    }
}

/// What a key's picker in the editor picks: a step to add, or the trigger.
enum WorkflowPicking: String, Identifiable {
    case step, trigger
    var id: String { rawValue }

    var rows: [KeyPick] {
        switch self {
        case .step: Workflows.stepKinds.map { KeyPick(id: $0, title: Workflows.stepName($0), mark: .symbol(Workflows.stepSymbol($0))) }
        case .trigger: Workflows.triggerKinds.map { KeyPick(id: $0, title: Workflows.triggerName($0), mark: .symbol(Workflows.triggerSymbol($0))) }
        }
    }
}

#if os(macOS)
/// A window kept weakly: the one a view's in (WorkflowWindowReader).
final class WorkflowWindow {
    weak var window: NSWindow?
}

/// Puts the window this view is in into `into`, as it moves into one.
struct WorkflowWindowReader: NSViewRepresentable {
    let into: WorkflowWindow

    func makeNSView(context: Context) -> NSView {
        let view = Reader()
        view.into = into
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}

    final class Reader: NSView {
        var into: WorkflowWindow?
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            // only a window it moves into: when SwiftUI hosts the sheet's content a second time, the reader it leaves
            // behind moves out after the new one moved in, and clearing the window then left the editor's keys going
            // nowhere for the rest of the sheet's life (FLOW-6). A closed sheet's window is let go (weak) and isn't visible.
            if let window { into?.window = window }
        }
    }
}
#endif
