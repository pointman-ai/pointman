import SwiftUI

// A post is about every task it names (MB-618; James, thread 1018 [19146]: agents name tasks in their words more often
// than they pass task_id): core's `items` lists them once each, its task_id's first, then each its text names in the
// order written. A post shows a chip for each on one line, as many as fit up to four, then "+N" with the rest in a
// popover; each opens its task as any reference does (RefLink). A post from an older core, without `items`, shows its one `item` as before. Shared with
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

/// A post's task chips, on one line: as many as it holds, at most `most`, then "+N", which lists the rest with their
/// words (loupe, thread 2141 [19196]: two rows of chips outweighed the post on a phone).
struct PostTaskChips: View {
    let tasks: [PostTask]
    @State private var more = false

    static let most = 4

    /// the chips drawn when `fit` of them fit on the line (at most `most`, and always one), and those behind "+N"
    static func split(_ tasks: [PostTask], fitting fit: Int = most) -> (shown: [PostTask], more: [PostTask]) {
        let k = max(1, min(fit, most))
        return tasks.count <= k ? (tasks, []) : (Array(tasks.prefix(k)), Array(tasks.dropFirst(k)))
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {                 // the most the line holds: four, three, two, else one and "+N"
            row(4)
            row(3)
            row(2)
            row(1)
        }
    }

    private func row(_ fit: Int) -> some View {
        let parts = Self.split(tasks, fitting: fit)
        return HStack(spacing: 4) {
            ForEach(parts.shown, id: \.id) { PostTaskChip(task: $0) }
            if !parts.more.isEmpty { moreButton(parts.more) }
        }
        .fixedSize()
    }

    private func moreButton(_ rest: [PostTask]) -> some View {
        Button { more = true } label: {
            Text("+\(rest.count)").font(.caption.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .buttonStyle(.plain)
        .clickable()
        .help(rest.map(PostTaskChip.fullWords).joined(separator: "\n"))
        .accessibilityLabel("\(rest.count) more task\(rest.count == 1 ? "" : "s")")
        .accessibilityIdentifier("task-chips-more")
        .popover(isPresented: $more) {
            VStack(alignment: .leading, spacing: Space.s) {
                ForEach(rest, id: \.id) { task in
                    PostTaskChip(task: task, words: true)
                    Text(task.title).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
            }
            .padding(Space.m)
            .frame(minWidth: 220, alignment: .leading)
            .presentationCompactAdaptation(.popover)
        }
    }
}

/// One task's chip on a post: its state's icon and its ref (`◑ MB-611`), the state in words only in its help and the
/// popover (`words`); opening its card as any reference does, and dimmed once it's done.
struct PostTaskChip: View {
    let task: PostTask
    var words = false

    /// "MB-611 · In review · Every reference carries its object"
    static func fullWords(_ task: PostTask) -> String { "\(task.ref ?? "Task") · \(task.state) · \(task.title)" }

    var body: some View {
        RefLink(Ref.item(task.ref ?? task.id)) {
            Group {
                if words {
                    TaskChipLabel(task: task)
                } else {
                    HStack(spacing: 4) {
                        if let column = ProjectColumn(rawValue: task.category) { ColumnDot(column: column, size: 9) }
                        Text(task.ref ?? "Task").fontWeight(.semibold).monospacedDigit().foregroundStyle(Tone.new)
                    }
                    .lineLimit(1)
                    .font(.caption.weight(.medium))
                    .padding(.horizontal, 7).padding(.vertical, 3)
                    .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .opacity(task.isDone ? 0.55 : 1)
        .fixedSize()
        .help(Self.fullWords(task) + (words ? "" : ": open its card"))
        .accessibilityLabel(TaskChip.words(task))
        .accessibilityHint("Opens the task")
        .accessibilityIdentifier("task-chip")
    }
}
