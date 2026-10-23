import SwiftUI

// A post is about every task it names (MB-618; James, thread 1018 [19146]: agents name tasks in their words more often
// than they pass task_id): core's `items` lists them once each, its task_id's first, then each its text names in the
// order written. A post shows a chip for each, up to three, then "+N" with the rest in a popover; each opens its task as
// any reference does (RefLink). A post from an older core, without `items`, shows its one `item` as before. Shared with
// the Mac.

extension Message {
    /// the tasks it's about: core's `items`, or from a core before MB-618 its one `item`
    var tasks: [PostTask] { items ?? task.map { [$0] } ?? [] }
}

extension PostTask {
    /// The chips a post shows (MB-526, MB-618): its tasks, less on a reply the task its thread is about, which only its
    /// first post says. None on a deleted post.
    static func chips(on m: Message, threadTask: String?) -> [PostTask] {
        guard !m.deleted else { return [] }
        return m.tasks.filter { !(m.threadId != nil && $0.id == threadTask) }
    }

    var isDone: Bool { category == "done" }
}

/// A post's task chips: up to `shown` of them, then "+N", which lists the rest.
struct PostTaskChips: View {
    let tasks: [PostTask]
    @State private var more = false

    static let shown = 3

    /// the chips drawn and those behind "+N"
    static func split(_ tasks: [PostTask]) -> (shown: [PostTask], more: [PostTask]) {
        tasks.count <= shown ? (tasks, []) : (Array(tasks.prefix(shown)), Array(tasks.dropFirst(shown)))
    }

    var body: some View {
        let parts = Self.split(tasks)
        FlowRow(spacing: 4) {                           // onto a second line where a narrow column hasn't room
            ForEach(parts.shown, id: \.id) { PostTaskChip(task: $0) }
            if !parts.more.isEmpty {
                Button { more = true } label: {
                    Text("+\(parts.more.count)").font(.caption.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                        .padding(.horizontal, 7).padding(.vertical, 3)
                        .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                        .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
                }
                .buttonStyle(.plain)
                .fixedSize()
                .clickable()
                .help(parts.more.compactMap(\.ref).joined(separator: ", "))
                .accessibilityLabel("\(parts.more.count) more task\(parts.more.count == 1 ? "" : "s")")
                .accessibilityIdentifier("task-chips-more")
                .popover(isPresented: $more) {
                    VStack(alignment: .leading, spacing: Space.s) {
                        ForEach(parts.more, id: \.id) { task in
                            PostTaskChip(task: task)
                            Text(task.title).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                    .padding(Space.m)
                    .frame(minWidth: 220, alignment: .leading)
                    .presentationCompactAdaptation(.popover)
                }
            }
        }
    }
}

/// One task's chip on a post: `PFE-12 · In progress`, opening its card as any reference does; dimmed once it's done.
struct PostTaskChip: View {
    let task: PostTask

    var body: some View {
        RefLink(Ref.item(task.ref ?? task.id)) {
            TaskChipLabel(task: task).contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .opacity(task.isDone ? 0.55 : 1)
        .fixedSize()
        #if os(macOS)
        .help("\(task.ref ?? "Task") · \(task.title): open its card (T on the selected post)")
        #endif
        .accessibilityLabel(TaskChip.words(task))
        .accessibilityHint("Opens the task")
        .accessibilityIdentifier("task-chip")
    }
}
