#!/bin/sh
# Writes swift_panels.json with the Mac app's own types: PanelTree.swift as it is, the Codable parts of the types it
# stores (JSONValue, PaneLayout.Spec, SideRef, InPanelSides) and Panels.swift's Saved and SavedLayout copied from their
# files, and Swift's JSONEncoder, as Panels.persist() writes UserDefaults' panels.window.v1.
# Run from anywhere: sh macos-next/app/tests/fixtures/make_swift_panels.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 - "$repo" "$work" <<'EOF'
import sys
repo, work = sys.argv[1], sys.argv[2]
def read(p): return open(f"{repo}/{p}").read()
def block(src, start, end="\n}\n"):
    a = src.index(start); return src[a:src.index(end, a) + len(end)]
models, layout = read("ios/MessageBoard/Models/Models.swift"), read("ios/MessageBoard/Panes/PaneLayout.swift")
side, panels = read("ios/MessageBoard/Support/SideThread.swift"), read("macos/MessageBoardMac/Panels/Panels.swift")
a = layout.index("    struct Spec: Codable, Hashable {")
spec = layout[a:layout.index("        static func thread(", a)].rstrip() + "\n    }\n"
saved = block(panels, "    private struct Saved: Codable {", "\n    }\n").replace("    private struct", "struct").replace("\n    ", "\n")
stubs = "\n".join([
    "import Foundation",
    "// what PanelTree.swift names but a layout never stores",
    'enum Replies { static func sideTitle(by handle: String?) -> String { "" }; static let sideSymbol = "" }',
    "extension PanelContent {",
    "    var isMainThread: Bool { kind == .thread && root == nil }",
    "    func isThread(_ id: Int) -> Bool { isMainThread && thread == id }",
    "}",
    block(models, "enum JSONValue: Codable, Hashable {"),
    "struct PaneLayout {\n" + spec + "}",
    block(side, "struct SideRef: Codable, Hashable {"),
    block(side, "struct InPanelSides: Codable, Hashable {"),
    saved,
    block(panels, "struct SavedLayout: Codable, Hashable, Identifiable {"),
])
open(f"{work}/stubs.swift", "w").write(stubs)
EOF
cat > "$work/main.swift" <<'EOF'
import Foundation

func uuid(_ s: String) -> UUID { UUID(uuidString: s)! }
// the window: thread 28818 on the left (62%); on the right VEL's board over Workflows, then a terminal (a shell in ~/vel29
// on mac-m4, as PanelLayoutBridge.terminalSpec keeps it) beside an empty
// panel; a side thread open in the thread panel, with its keys
let thread = Panel(id: uuid("11111111-1111-4111-8111-111111111111"), content: .thread(28818))
let board = Panel(id: uuid("22222222-2222-4222-8222-222222222222"), content: .project("VEL"))
let flows = Panel(id: uuid("33333333-3333-4333-8333-333333333333"), content: .list(.workflows))
let term = Panel(id: uuid("44444444-4444-4444-8444-444444444444"),
                 content: PanelContent(kind: .terminal, session: "8C1D2E3F-0000-4000-8000-000000000001",
                                       pane: PaneLayout.Spec(["kind": .string("terminal"), "terminal": .object(["kind": .string("shell"), "machine": .string("machine_4"), "folder": .string("~/vel29")])])))
let empty = Panel(id: uuid("55555555-5555-4555-8555-555555555555"), content: nil)
let tree = PanelNode.split(axis: .h, ratio: 0.62, first: .leaf(thread),
                           second: .split(axis: .v, ratio: 0.4,
                                          first: .split(axis: .v, ratio: 0.5, first: .leaf(board), second: .leaf(flows)),
                                          second: .split(axis: .h, ratio: 0.3, first: .leaf(term), second: .leaf(empty))))
var sides = InPanelSides()
sides.show(SideRef(thread: 28818, root: 42078), in: thread.id)
// saved layouts: Chat, and Review (the roadmap beside thread 40, 70 : 30), the one in use
let review = SavedLayout(id: uuid("66666666-6666-4666-8666-666666666666"), name: "Review",
                         tree: .split(axis: .h, ratio: 0.7,
                                      first: .leaf(Panel(id: uuid("77777777-7777-4777-8777-777777777777"), content: .roadmap)),
                                      second: .leaf(Panel(id: uuid("88888888-8888-4888-8888-888888888888"), content: .thread(40)))))
let chat = SavedLayout(id: uuid("99999999-9999-4999-8999-999999999999"), name: "Chat",
                       tree: .leaf(Panel(id: uuid("AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"), content: nil)))
let saved = Saved(tree: tree, focused: board.id, layouts: [chat, review], current: 1, sides: sides)
let data = try JSONEncoder().encode(saved)
// and back, as Panels.init() reads it
let back = try JSONDecoder().decode(Saved.self, from: data)
precondition(back.tree == tree && back.layouts == [chat, review] && back.sides == sides && back.focused == board.id)
if CommandLine.arguments.count > 1 {
    // a file Next wrote: Swift reads it, or this fails
    let next = try JSONDecoder().decode(Saved.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
    print("read: \(next.tree.leaves.count) panels, \(next.layouts.count) layouts, shape \(next.tree.shape)")
} else {
    FileHandle.standardOutput.write(data)
}
EOF
swiftc -O -o "$work/write_panels" "$repo/ios/MessageBoard/Panes/PanelTree.swift" "$work/stubs.swift" "$work/main.swift"
if [ $# -gt 0 ]; then "$work/write_panels" "$1"; else "$work/write_panels" > "$here/swift_panels.json"; fi
