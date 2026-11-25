import SwiftUI

// A post's text as a channel shows it: long posts fold after about 8 lines ("Show more"), tables
// are drawn as tables (PostTables.swift), fenced code as code (PostCode, coloured by Syntax.swift,
// with Copy), and an agent's "✅"
// result reads as finished, in a card of its own. Shared with the Mac (SwiftUI only).

enum PostShape {
    static let foldLines = 8

    #if os(macOS)
    static let charsPerLine = 90
    #else
    static let charsPerLine = 40
    #endif

    /// The lines some text takes, counting wrapped lines roughly.
    static func lines(_ text: String, charsPerLine: Int = charsPerLine) -> Int {
        text.split(separator: "\n", omittingEmptySubsequences: false)
            .reduce(0) { $0 + max(1, ($1.count + charsPerLine - 1) / charsPerLine) }
    }

    /// The lines a table takes: its header and rows, and the space around it.
    static func lines(_ table: MarkdownTable) -> Int { table.rows.count + 2 }

    /// The lines a code block takes: one each (they don't wrap), its header (language, Copy) and padding.
    static func lines(_ code: CodeBlock) -> Int { code.lines.count + 2 }

    /// Long enough to fold: more than a couple of lines past the fold.
    static func isLong(_ body: String, charsPerLine: Int = charsPerLine) -> Bool {
        var n = 0
        for part in PostSegments.split(body) {
            switch part {
            case .text(let text): n += lines(text, charsPerLine: charsPerLine)
            case .table(let table): n += lines(table)
            case .code(let code): n += lines(code)
            }
        }
        return n > foldLines + 2
    }

    /// One part of a post as shown: all of it, or (folded) its first `lines` lines (text, code) or
    /// `rows` rows.
    struct Shown {
        let part: PostSegment
        var lines: Int? = nil
        var rows: Int? = nil
    }

    /// A post's parts as shown: all of them, or folded, those within the fold, the last cut short.
    static func shown(_ parts: [PostSegment], folded: Bool, charsPerLine: Int = charsPerLine) -> [Shown] {
        var out: [Shown] = []
        var left = folded ? foldLines : Int.max
        for part in parts where left > 0 {
            switch part {
            case .text(let text):
                let n = lines(text, charsPerLine: charsPerLine)
                out.append(Shown(part: part, lines: n > left ? left : nil))
                left -= n
            case .table(let table):
                let n = lines(table)
                out.append(Shown(part: part, rows: n > left ? max(1, left - 2) : nil))
                left -= n
            case .code(let code):
                let n = lines(code)
                out.append(Shown(part: part, lines: n > left ? max(1, left - 2) : nil))
                left -= n
            }
        }
        return out
    }

    /// An agent's result: the post starts with ✅.
    static func isResult(_ body: String) -> Bool { body.hasPrefix("✅") }
}

struct PostBody: View {
    let text: String
    /// the post they're the words of; nil: yours still on its way (OutgoingRow), drawn as it will be once it's in, so
    /// it doesn't jump as it lands: a long one folded to a few lines shrank the thread under its scroll position,
    /// which showed nothing (James, channel 1018 [16905])
    let message: Message?
    /// open from the start (the post you came to read)
    var expanded = false
    /// Show more on a post still on its way: its own, as it has no id yet
    @State private var openHere = false

    init(message: Message, expanded: Bool = false) {
        text = message.body
        self.message = message
        self.expanded = expanded
    }

    init(sending text: String) {
        self.text = text
        message = nil
    }

    var body: some View {
        let parts = PostSegments.split(text)
        let long = PostShape.isLong(text)
        let open = message.map { OpenPosts.shared.isOpen($0.id) } ?? openHere
        let folded = long && !open && !expanded
        VStack(alignment: .leading, spacing: 4) {
            if parts.count == 1, case .text = parts[0], SecretPointers.has(text) {
                SecretText(text: text, message: message)          // its secrets as chips (SecretChips.swift)
            } else if parts.count == 1, case .text = parts[0] {
                // folded, it can't be selected: on the Mac a click handed it to AppKit's selection field,
                // which laid out every line over the posts below (MB-241), and clipping that field froze
                // the app at 100% CPU (channel 1018, 7 Oct). Show more, then select.
                MessageText(text: text, attachments: message?.attachments ?? [], oldChannel: message?.oldChannelId,
                            selectable: !folded)
                    .lineLimit(folded ? PostShape.foldLines : nil)
            } else {
                VStack(alignment: .leading, spacing: Space.m) {
                    ForEach(Array(PostShape.shown(parts, folded: folded).enumerated()), id: \.offset) { _, shown in
                        switch shown.part {
                        case .text(let text) where SecretPointers.has(text):
                            SecretText(text: text, message: message)
                        case .text(let text):
                            MessageText(text: text, attachments: message?.attachments ?? [], oldChannel: message?.oldChannelId,
                                        selectable: shown.lines == nil)
                                .lineLimit(shown.lines)
                        case .table(let table):
                            PostTable(table: table, rows: shown.rows)
                        case .code(let code):
                            PostCode(code: code, lines: shown.lines)
                        }
                    }
                }
            }
            if long && !expanded {
                Button(open ? "Show less" : "Show more") {
                    withAnimation(.snappy(duration: 0.2)) {
                        if let message { OpenPosts.shared.toggle(message.id) } else { openHere.toggle() }
                    }
                }
                    .font(.footnote.weight(.semibold)).foregroundStyle(Tone.new)
                    .buttonStyle(.plain).clickable()
                    #if os(iOS)
                    .frame(minHeight: 44, alignment: .leading).contentShape(Rectangle())
                    #endif
                    .accessibilityIdentifier("fold-post")
            }
        }
        .modifier(ResultCard(on: PostShape.isResult(text)))
        .environment(\.postedAt, message?.date)          // its UTC times in yours (LocalTimes, MB-690)
    }
}

/// The long posts opened with Show more, by post id, while the app runs (James, channel 1018 [6780]), rather than
/// in the post's view, whose own state went whenever SwiftUI made the view again (the channel left and come back
/// to, a panel moved). Any view of the post, in any panel, shows it open.
@MainActor @Observable
final class OpenPosts {
    static let shared = OpenPosts()
    private var ids: Set<Int> = []

    func isOpen(_ id: Int) -> Bool { ids.contains(id) }

    func toggle(_ id: Int) {
        if ids.remove(id) == nil { ids.insert(id) }
    }
}

/// A "✅" result in a card: the end of a task, so it looks finished.
private struct ResultCard: ViewModifier {
    let on: Bool

    func body(content: Content) -> some View {
        if on {
            content
                .padding(.horizontal, 12).padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .statusCard(Tone.done)
        } else {
            content
        }
    }
}

/// Fenced code in a post (GitHub's and Slack's code blocks): every line as written, in monospace,
/// on a quiet fill from the theme. A long line scrolls sideways rather than wrapping, so the code
/// keeps its shape on a phone. `lines` shows only the first few (a folded post).
struct PostCode: View {
    let code: CodeBlock
    var lines: Int? = nil

    #if os(macOS)
    static let font = Font.mono(.callout).weight(.regular)
    #else
    static let font = Font.mono(.footnote).weight(.regular)
    #endif

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        let text = (lines.map { Array(code.lines.prefix($0)) } ?? code.lines)
            .joined(separator: "\n").replacingOccurrences(of: "\t", with: "    ")
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: Space.s) {                       // its language, and Copy (all of it, even folded)
                if let language = code.language {
                    Text(verbatim: language).font(.mono(.caption2)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                CopyCode(text: code.lines.joined(separator: "\n"))
            }
            .padding(.leading, Space.m).padding(.trailing, Space.xs).padding(.top, 2)
            ScrollView(.horizontal) {
                let palette = ActiveLook.shared.syntax
                Group {                                       // in the theme's syntax colours when it knows the language
                    if let styled = CodeColours.of(text, fence: code.language, palette: palette) {
                        Text(styled)
                    } else {
                        Text(verbatim: text)
                    }
                }
                    .font(Self.font)
                    .lineSpacing(2)
                    .fixedSize()                              // as wide as its longest line: no wrapping
                    .textSelection(.enabled)
                    .neonGlow(.code) {                        // a theme that glows (Synthwave '84): its keywords,
                        if let lit = CodeColours.of(text, fence: code.language, palette: palette.glowing) {
                            Text(lit).font(Self.font).lineSpacing(2).fixedSize()   // functions, types and keys
                        }
                    }
                    .padding(.horizontal, Space.m).padding(.bottom, Space.s)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .accessibilityElement(children: .combine)
            .accessibilityLabel(code.language.map { "\($0) code: \(text)" } ?? "Code: \(text)")
            .accessibilityIdentifier("post-code")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LookTrack(), in: shape)
        .overlay(shape.strokeBorder(LookEdge()))
        .clipShape(shape)
        #if os(iOS)
        .background { CodeFrame.reader }                     // where it is, so a sideways drag here scrolls it
        #endif
    }
}

/// Each code block's colours, made once per block and palette (iothread, channel 7376): a channel draws
/// its blocks again as it scrolls and updates, and colouring one is the highlighter over every line,
/// and a guess at its language when the fence names none.
@MainActor
enum CodeColours {
    private struct Key: Hashable {
        let text: String
        let fence: String?
        let palette: SyntaxPalette
    }

    private static var made: [Key: AttributedString?] = [:]
    /// blocks kept; past it, they're all let go and made again as they're drawn
    static let limit = 500

    static func of(_ text: String, fence: String?, palette: SyntaxPalette) -> AttributedString? {
        let key = Key(text: text, fence: fence, palette: palette)
        if let hit = made[key] { return hit }
        let out = Syntax.attributed(text, fence: fence, palette: palette)
        if made.count >= limit { made.removeAll(keepingCapacity: true) }
        made[key] = .some(out)
        return out
    }
}

/// A code block's Copy (James, channel 649 [2994]; MB-207): the whole block, as written, to the
/// clipboard; it says "Copied" for a moment.
private struct CopyCode: View {
    let text: String
    @State private var copied = false

    var body: some View {
        Button {
            #if os(iOS)
            UIPasteboard.general.string = text
            #else
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            #endif
            copied = true
            Task { try? await Task.sleep(for: .seconds(1.5)); copied = false }
        } label: {
            Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                .font(.caption2.weight(.semibold))
                .padding(.horizontal, Space.s)
                #if os(iOS)
                .frame(minWidth: 44, minHeight: 30)
                #else
                .frame(minHeight: 24)
                #endif
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(copied ? AnyShapeStyle(Tone.done) : AnyShapeStyle(.secondary))
        #if os(macOS)
        .hoverTarget()
        .help("Copy the code")
        #endif
        .sensoryFeedback(.success, trigger: copied) { _, now in now }
        .accessibilityLabel(copied ? "Copied" : "Copy code")
        .accessibilityIdentifier("copy-code")
    }
}

/// A post's headings and quotes, which the text's inline-only Markdown left as typed ("## Heading", "> quote"): a
/// heading's line in bold, a quote's behind a bar (`bar`), which `quiet` greys.
enum PostBlocks {
    static let bar = "\u{2502} "

    static func inline(_ text: String) -> String {
        text.split(separator: "\n", omittingEmptySubsequences: false).map { line -> String in
            let indent = line.prefix { $0 == " " }
            guard indent.count <= 3 else { return String(line) }
            let rest = line.dropFirst(indent.count)
            let hashes = rest.prefix { $0 == "#" }
            if (1...6).contains(hashes.count), rest.dropFirst(hashes.count).first == " " {
                var words = rest.dropFirst(hashes.count).trimmingCharacters(in: .whitespaces)
                while words.hasSuffix("#") { words = String(words.dropLast()).trimmingCharacters(in: .whitespaces) }
                return words.isEmpty || words.contains("**") ? words : "**\(words)**"
            }
            if rest.first == ">" {
                let quoted = rest.dropFirst()
                return bar + (quoted.first == " " ? String(quoted.dropFirst()) : String(quoted))
            }
            return String(line)
        }.joined(separator: "\n")
    }

    /// Each quote's bar in the secondary colour, found by its place among the characters (an attribute set
    /// anywhere leaves the characters where they were, while an index into the string may not stay valid).
    static func quiet(_ text: inout AttributedString) {
        let chars = Array(text.characters)
        let marks = chars.indices.filter { i in
            chars[i] == "\u{2502}" && (i == 0 || chars[i - 1] == "\n") && i + 1 < chars.count && chars[i + 1] == " "
        }
        for i in marks {
            let at = text.characters.index(text.startIndex, offsetBy: i)
            text[at..<text.characters.index(after: at)].foregroundColor = .secondary
        }
    }
}

#if os(iOS)
/// The code blocks' frames in a post (in its "post" coordinate space): a sideways drag that starts
/// on one scrolls the code, and mustn't also swipe the post to reply (MessageRow).
struct CodeFrame: PreferenceKey {
    static let space = "post"
    static let defaultValue: [CGRect] = []
    static func reduce(value: inout [CGRect], nextValue: () -> [CGRect]) { value += nextValue() }

    static var reader: some View {
        GeometryReader { g in Color.clear.preference(key: CodeFrame.self, value: [g.frame(in: .named(space))]) }
    }
}
#endif
