// A stand-in until blocks2's PanePatch (branch loupe/panes-blocks) is merged over it: every patch
// fails, so a pane waits for its node's next `set`.
enum PanePatch {
    struct Unsupported: Error {}
    static func apply(_ ops: JSONValue, to root: JSONValue) throws -> JSONValue { throw Unsupported() }
}
