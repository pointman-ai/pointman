# Schema-first: one schema for every message Pointman sends

James, thread 5918 [19070]: "I think schema-first, not fully connectrpc. But could you write me a doc explaining
exactly what this is going to look like, where it fits into our current arch, what changes, pros/cons, etc". This is
that design, for review. The page: https://spacesheep.dev/@james/schema-first-one-schema-for-every-message. The
evidence is wiremap's inventory of main at 6c79e285 (23 Oct): [schema-first-inventory.md](schema-first-inventory.md).

## The answer

Keep the connections and keep JSON on the wire, byte for byte. Core's pydantic models become the one schema for every
message that crosses a process, not only v1 REST. A committed spec file is made from them, and each other side's types
are generated from it: Rust for the node, Swift for the apps, Python for the extension SDK. A test fails the build
when the spec or any generated file is stale.

Not ConnectRPC, and not protobuf: protobuf's JSON mapping changes what's on the wire today (below), and it needs a new
toolchain on three sides.

## Why: every side writes every message by hand

| Boundary | Message types | From a schema today | Read as |
|---|---|---|---|
| Core ⇄ node stream | 17 `t`, 27 ops, 38 job kinds, ~123 REST paths | none: stream.md lists 12 of the 17 | Rust serde for 8 `t`; the rest `Value`; job params by index (117 `p["…"]` sites) |
| Core ⇄ apps | 234 REST ops, 38 event types, 12 stream `t` | REST only (pydantic → OpenAPI → swift-openapi-generator) | REST generated but 21 ops, 27 schemas, 10 fields behind; 38 paths called by hand; frames `[String: Any]` |
| Node ⇄ extensions | 42 JSON-RPC methods | none: host.rs comments and extensions.md | `Value` and dicts in 3 copies (Rust host, Python test host, SDK); a ghost `settings.changed` |
| Node ⇄ CLI socket | 21 ops + 2 line kinds | the node, one crate with the CLI | partly: 4 serde structs; the CLI writes `json!`, the node reads `Value` |
| Direct paths | 7 attach messages, 4 JSON controls, 3 binary layouts, 8 signed ops | the docs (terminals.md, video.md, call.md) | by hand; 2 known-answer vectors |

Ten fixes since 1 Oct were one side sending a shape the other didn't expect (the inventory lists each with its commit,
e.g. 34e071f4: `agents move` sent `mcp_servers: null` and the node wanted a list). The node builds its bodies with
1,213 `json!` literals; 74 `/v1/node/*` routes are kept out of OpenAPI, so nothing is generated for them.

## What it looks like

One definition in core:

```python
class PaneCtl(BaseModel):
    t: Literal["pane_ctl"]
    id: str                       # pane_40
    op: str                       # an open set of ops: old apps skip new ones
    reason: str | None = None
```

Generated for the node (serde decodes it or says why not):

```rust
pub struct PaneCtl { pub t: PaneCtlT, pub id: String, pub op: String, pub reason: Option<String> }
```

Generated for the apps (Codable, one case per message kind):

```swift
case paneCtl(Components.Schemas.PaneCtl)
```

The shapes are illustrative. swift-openapi-generator 1.13.1, which the apps already use, was tried on a spec with no
paths and only frame schemas: it gave Codable structs and a `Frame` enum switched on `t`. Two catches: an unknown `t`
throws, so decode per frame and skip on error; a `const` comes out as `OpenAPIValueContainer`, so use a one-value
`enum` for `t`.

## Where it fits

- **Core** keeps writing pydantic models, as v1 already does. Stream frames, job params, `/v1/node/*` bodies and the
  extension methods become models too, in one module per family. One script writes the spec (`openapi.json` for REST,
  plus a private spec for frames, jobs and node routes) and commits it.
- **Node** gets generated serde types from the spec, committed, with a check that regenerating changes nothing.
  `Value` and `p["…"]` reads give way to typed decodes, one family at a time.
- **Apps** regenerate with the same script they use now; frames and events move from `[String: Any]` and literal
  matching to generated enums.
- **Extensions** get typed requests and answers in the Python SDK, generated from the same spec; the Python test host
  uses the SDK's types instead of a third copy. Extensions in other languages read the spec and extensions.md.
- **CLI ⇄ node** is one Rust crate, so it shares Rust types directly; no schema.
- **Direct paths' binary layouts** stay in terminals.md, video.md and call.md, each with a known-answer vector. JSON
  Schema and protobuf don't describe byte layouts well.

## What changes and what stays

| Changes | Stays |
|---|---|
| Core's hand-checked stream frames become models | JSON on every connection, byte for byte |
| The node's untyped JSON reads become generated types | The stream, v1 REST, stdio, direct paths |
| The apps' untyped stream handling becomes typed | Byte layouts in the docs, with vectors |
| The SDK's methods get typed requests and answers | Extensions in any language |
| A test fails when any generated file is stale | The three-move rule for renames (references.md) |

## Four rules keep older apps and nodes working

A phone keeps yesterday's build for hours, so a newer message must never break an older reader.

1. **Add, don't change.** New fields are optional; a rename takes three releases (references.md's three moves).
2. **Skip the unknown.** An unknown message kind or op is skipped, never an error.
3. **Open lists.** Kinds and ops are strings on the reading side, never closed enums (2c5e315e broke older apps that
   way).
4. **Test the old reader.** Each change is decoded by the last release's generated types too.

## The options

| | Core's models (pick) | A neutral schema language | Protobuf, no Connect | Shared test files |
|---|---|---|---|---|
| Wire changes | none | none | int64 ids become strings | none |
| New tools | one, for Rust | a compiler on 3 sides | protoc/buf, prost + pbjson, swift-protobuf | none |
| Core's REST | already this way | regenerated | separate; doesn't feed FastAPI's OpenAPI | as now |
| Catches drift | at build | at build | at build | only what a fixture covers |
| Risk | Rust generator's maturity | a big rewrite | every client migrates | misses most |

ProtoJSON's mapping: 64-bit numbers become strings (`id`, `seq`), keys go lowerCamelCase unless the preserve option is
set, `Struct` numbers are doubles, and parsers reject unknown fields by default. ConnectRPC adds its own HTTP calling
convention on top of that; we'd keep our stream and v1 REST anyway.

Today's stopgaps, shared fixtures each read by both sides' tests (`tests/fixtures/mcp_servers_contract.json`,
`client_manifest_refusals.json`, `approval_vector.json`), stay until their family is generated.

## Steps

Each ships alone, and each makes one boundary typed end to end. About 6½ days in all; the counts are estimates.

1. **Guard the web API.** Commit the whole spec, `/v1/node/*` too; a test fails when the committed spec lags core.
   Catch the apps' client up. Half a day.
2. **Try the Rust generator.** Run typify on our stream frames. If it falls short (its README calls it a work in
   progress, anyOf "one of the weaker areas"), hand-write those few Rust types against the spec with a round-trip
   test. Half a day.
3. **The stream's messages.** Core models, Rust and Swift types for all 17 `t` and their ops. Two days.
4. **Jobs' parameters.** The 38 built-in job kinds the node takes, typed on both sides. One day.
5. **Extensions.** The 42 methods in the spec; typed SDK and host; one test host, not three copies; drop the ghost
   `settings.changed`. Two days.
6. **CLI ⇄ node.** Shared Rust types for the 21 socket ops. Half a day.

## Not checked

- Whether typify handles pydantic's discriminated unions (a `t` by `const`): that's step 2.
- Extensions in their own repos (resolve, cam, voice): which of the 42 methods each uses.
- No suite or build was run for the inventory; counts come from grep and core's spec built in-process.
