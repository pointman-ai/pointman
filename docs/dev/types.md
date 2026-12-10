# Typed codebase: one protobuf definition for the API, MCP and the CLI

James, thread 5918: "I think schema-first, not fully connectrpc" ([19070]), then "I say we keep both - but we define
everything in an extended protobuf. Those definitions define our api, mcp, and cli" ([19257]), in a project of its
own ([19264]). This is that design, for review: project TYPES, epic TYPES-2, this doc TYPES-1, steps TYPES-4 to
TYPES-10. The page: https://spacesheep.dev/@james/one-protobuf-definition-for-the-api-mcp-and-the-cli. What crosses
each boundary today, with the drift fixes since 1 Oct: [types-inventory.md](types-inventory.md).

## The answer

Every message and every call is written once, in .proto files. Each call's web route, MCP tool and CLI command are
derived from it by convention (see What it looks like); only who may call is annotated. Three tools, agreed with James
in 5918 [19311]–[19312]:

| Job | Tool |
|---|---|
| Write, lint and check the .proto files; run the generators | buf |
| Rust types for the node, the CLI and the extension host | buffa (https://github.com/anthropics/buffa) |
| The CLI's and slash commands | buffa's reflection, reading `pointman.cli` at run time |
| Core's Python models and the SDK's types | our plugin, `protoc-gen-pointman` |
| Web routes, and the OpenAPI the apps' Swift comes from | our plugin |
| MCP tools | our plugin |

The wire moves to protobuf's standard JSON, every program in one release (James, [19316], [19431]). MCP and the CLI
both stay.
buffa is customised through its own settings first; changes go upstream rather than into a fork.

## What it looks like

The schema is the one place (James, 5918 [19442]): a method's name and kind (Create, Get, List, Update, Delete, or a
custom verb) and its resource's address give its web route, MCP tool and CLI command, by Google's API design rules
(AIP); its request's fields and comments give their inputs, flags and help; its validation rules give required and
limits. Only what the schema can't say is annotated: who may call, where it differs from people and agents.

```proto
message Post {
  option (google.api.resource) = { pattern: "workspaces/{workspace}/threads/{thread}/posts/{post}" };
  ...
}

service Posts {
  // Post in a thread: the answer first, then the blocks.
  rpc CreatePost(CreatePostRequest) returns (PostResponse);
  rpc ListPosts(ListPostsRequest) returns (ListPostsResponse);
  rpc DeletePost(DeletePostRequest) returns (DeletePostResponse) {
    option (pointman.v1.callers) = CALLER_PERSON;
  }
}

service Blocks {   // a block is a resource inside its post (James, [19446])
  rpc CreateBlock(CreateBlockRequest) returns (PostResponse);
  rpc UpdateBlock(UpdateBlockRequest) returns (PostResponse);
  rpc DeleteBlock(DeleteBlockRequest) returns (PostResponse);
  rpc MoveBlock(MoveBlockRequest) returns (PostResponse);   // the one custom verb: …/blocks/{block}:move
}
```

| Method | Web API | MCP | CLI |
|---|---|---|---|
| CreatePost | POST /v1/workspaces/{workspace}/threads/{thread}/posts | create_post | pointman posts create, /posts create |
| ListPosts | GET …/threads/{thread}/posts | list_posts | pointman posts list |
| UpdateBlock | PATCH …/posts/{post}/blocks/{block} | update_block | pointman blocks update |
| MoveBlock (custom) | POST …/blocks/{block}:move | move_block | pointman blocks move |
| a request field | body or query | a tool input | a flag or argument |

The tools took these names at the switch (TYPES-12: `post_message` became `create_post`), pre-release, without
aliases; the table below has each old name.
The full drafts are in `proto/pointman/v1`.

## Every value has a real type

James, 5918 [19324]: "I want us to instead be very strongly typed across the stack, so I want via protobuf to define
specific types and how those should be validated". JSON only carries values; the type lives in the .proto, and every
language gets it from there, so a function that wants a task's id won't take a post's.

```proto
message Task {
  string id = 1 [(buf.validate.field).string.pattern = "^task_[1-9][0-9]*$"];  // its own id: a checked string
  string ref = 2;                                // its own name (MB-12), as it was
  EpicRef epic = 3;                              // another object: its kind's Ref; a TaskRef here won't compile
  google.protobuf.Timestamp created_at = 4;      // a real datetime in every language
  repeated MemberRef doers = 5;
  string body = 6 [(pointman.v1.text) = TEXT_KIND_MARKDOWN];
}
```

| Field | Rust (buffa) | Python (core) | Swift (apps) | JSON |
|---|---|---|---|---|
| id | String | str | String | `"task_412"` |
| epic | EpicRef | EpicRef | EpicRef | `{"id": "epic_40", "name": "MB-40"}` |
| created_at | Timestamp | datetime | Date | `"2026-10-23T05:02:00Z"` |
| doers | Vec<MemberRef> | list[MemberRef] | [MemberRef] | `[{"id": "mem_7", "name": "scene"}]` |
| body | Text | Text | Text | `"…"` |

- **One Ref type per kind of object**, the kinds references.md names: post, thread, item, member, channel and the
  rest (50, in proto/tools/refs.toml). A field that points at another object is that kind's Ref, `{id, name}`
  (References, below), so the compiler keeps them apart in every language. An object's own id is a string checked by
  its pattern (`post_1803`) wherever it's read.
- **Every object type has its own Ref** (James, 5918 [19398]): `TaskRef`, `EpicRef`, `ProjectRef`, `InitiativeRef`
  (today one `items` table and one item id; a level is fixed when an item is made, so the split is safe), `PostRef`,
  `ChannelRef`, `MemberRef`, `FileRef` and the rest. On the wire the id says what it is (`task_412`,
  `project_3`), so its path comes from the id alone (pointman://task/412). A pill's words and state ("MB-12 · Voice
  picker", In review) come once, beside the message, as the linked object's summary, so the app draws it with no
  second request. A link to any object (a reference in text, "waiting on") is an `ObjectRef`: one of every kind's
  Refs, or a url, replacing today's Ref kind and id strings.
- **An id and a name** (James, [19405], [19407]): a task's id is core's number and never changes; its ref (`MB-12`) is
  its name: shown on the pill, typed by people and agents, and accepted wherever a TaskRef is (as its `name`; core turns
  it into the id on the way in). Refs can change (a Linear mirror renames one; a move across projects, MB-625, makes
  MB-12 into GTM-7), so core keeps a task's past refs and old text still resolves.
- **Ids in messages, summaries beside them** (James, [19400]: "what would be faster when rendering for the UI"):
  each object type has its full message (`Task`, when you open it) and a summary (`TaskSummary`: id, ref, title,
  state: what a pill draws). A response carries the summary of everything its messages link, once each. That's
  faster than embedding whole objects: a page naming one task 50 times carries one summary, the app keeps summaries
  by id so a state change updates one entry and every pill follows, and objects it already holds don't come again.
- **People and agents are both members** (James, 5918 [19332]; core's one `members` table): a mention is a
  `MemberRef` plus its span in the text (`Mention { member, at }`, the span text_refs.py already finds). One Ref
  for both (James, [19334]); the Member says its kind, `person` or `agent`, the words Refs use. A field that must be a
  person (who approved something) checks that kind when it's read, as core does today. Anything at all is a `Ref`
  (references.md): a kind and an id.
- **Text is a type** (James, 5918 [19336]): `PostText` (`pointman.text = POST`) and `Title` say, once, their limits
  (40,000 characters for a post, 200 on one line for a title; no control characters), their syntax (Markdown, plus
  what counts as a mention, channel, task, post number or link, nothing inside code: text_refs.py's rules), how
  positions count (UTF-16, as Swift and JavaScript), and what parsing yields (`TextRef`s with spans). Core's parse is
  the one that counts; the apps and CLI parse to highlight as you type. One set of known-answer texts keeps all three
  agreeing.
- **A post is a list of blocks** (James, 5918 [19340], [19342]: "I think you guys like complicated
  things"): `Post { id, thread, author, created_at, reply_to, blocks: [Block] }`, text being a block too (James,
  [19345]): a text block holds a `Text`, and words can sit between a table and a chart. A decision, a chart, a
  permission ask, a spawn card and files are each a block type; a new feature adds a block type, never a post field
  (today's PostOut has 30). What needs "the post's words" (notifications, search, previews, an agent's prompt) reads
  its text blocks in order; a `TextRef` names the block it's in. Creating a post takes only blocks, at least one (James, [19472]: "should
  text not be inside blocks?", "isn't blocks required too?"); at the MCP and CLI doors, plain words where a
  post's blocks go are a text block: `pointman posts create "Release 48 is live."`,
  `create_post(blocks=["Release 48 is live."])`. The CLI's arguments are that same list, one block each, and
  `@table.json` reads a block from a file. Reading a post also brings what others did to it, beside it:
  reactions, its side thread's line, the references core found. Live posts on 23 Oct mixed decision + blocks 27
  times, decision + permission 55 and extension + blocks 21; as blocks these are just lists. `kind`'s unlisted values
  (dailies, note, folder, sync) become block types or go.
- **`Block` is one of 11 families, each with its kinds inside** (James, [19351], [19368]; draft
  `proto/pointman/v1/blocks.proto`, compiles): Text; Chart (line, area, bar, scatter, pie, heatmap, stat, table: one
  model of rows, chart/v1, so today's separate stat, meter, ring and table blocks are chart types); List (rows, cards,
  lines, timeline); Files; Code (source, diff); Layout (stack, tabs); Ask (choice, permission, secret, question,
  sharing state, who decides and the answer); Spawn; Input (checklist, actions, form, credential: panels only); View
  (review, waterfall, traces: panels only); Custom (an extension's own type); Empty. A oneof is a closed set in every language, so drawing code must
  handle every kind. `Text` serves task bodies and panels too; `Title` stays separate.
- **Files vary by the file, not the block** (James, [19371]): a `File` has its kind (image, video, audio, page, 3D
  model, document, timeline, other) with typed details per kind; the Files block lists FileIds and the app draws each
  by its kind.
- **Extensions add block and file kinds without touching core or app code** (James, [19371], [19372]): a `Custom`
  block holds `type` (the extension's own message, `resolve.timeline`), `value` (`google.protobuf.Any`) and
  `fallback` (standard blocks). The extension ships its .proto and a renderer page in its package. Core and the node
  load the .proto as data to check values (buffa's run-time reflection; nothing compiled in). The apps draw the value
  with the renderer page in the sandboxed web view they use for pages, or the fallback blocks where a page doesn't
  fit (a long thread shows the fallback and opens the renderer on tap). File kinds the same, with a preview page per
  kind. Core and the apps change once to support Custom and renderer pages, then never per extension. A kind many
  extensions want can become one of ours later.
- **Blocks hold ids, never copies** (James, [19355]): `Files` lists `FileRef`s (each optionally pinned to a
  `FileVersionRef`); the `File` object (name, kind, versions, size, where to fetch it) lives once on its own, and
  reading a post brings the File objects it names beside it, as references come. Every block has an id, `block_9`
  (James, [19363]: "swap out a specific block - especially for agents as it means less token usage for edits"): core
  gives it when the block is made, and it's kept through edits. Position is the block's place in the list, with no field
  of its own. Edits by id: replace X, insert after X (or first), remove X, move X after Y; an agent sends only the block
  it changes. The MCP tools and the CLI get create_block, update_block, delete_block and move_block beside today's
  whole-post edit. Panels differ: an extension names its own panel's blocks, and they change through the pane's own
  updates, not the Blocks routes, since panels aren't stored in core.
- **Standard types** for times and durations (`google.protobuf.Timestamp`, `Duration`), never strings.
- **Validation in the definition:** lengths, ranges and required fields as buf's protovalidate rules
  (`buf.validate.field`), checked on the way in.

## References: `{id, name}` (TYPES-20)

James, 21109 [21208], [21210]: be explicit about whether a reference is a name or an id. Every reference to an object
is one message per kind, with the same two fields:

```proto
// A task: its id (core's; it never changes) and its name, the way people write it (a past ref finds it too).
// In a request, either, or both when they name the same thing. In an answer, both.
message TaskRef {
  option (pointman.v1.id_prefix) = "task";
  option (buf.validate.message).cel = {
    id: "ref.id_or_name"
    message: "give its id or its name"
    expression: "this.id != '' || this.name != ''"
  };
  string id = 1 [
    (buf.validate.field).ignore = IGNORE_IF_ZERO_VALUE,
    (buf.validate.field).string.pattern = "^task_[1-9][0-9]*$"
  ];
  string name = 2 [
    (buf.validate.field).ignore = IGNORE_IF_ZERO_VALUE,
    (buf.validate.field).string.pattern = "^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$",
    (buf.validate.field).cel = {
      id: "ref.name_not_an_id"
      message: "a name is never shaped like an id"
      expression: "!this.matches('^[a-z]+_[0-9]+$')"
    }
  ];
}
```

| Kind | `id` | `name` |
|---|---|---|
| Member | `mem_7` | `scene` (a handle, no @) |
| Workspace | `ws_1` | `james` (its slug) |
| Project | `project_3` | `MB` |
| Initiative | `init_2` | `core-model` (its slug) |
| Epic, task | `epic_40`, `task_412` | `MB-40`, `MB-12` |
| Item (any of those four) | any of their ids | a key, a ref or an initiative's slug |
| Channel | `ch_2` | `general` (no #) |
| Workflow | `flow_5` | `deploy-flow` |
| Machine | `machine_4` (TYPES-19) | `mac-m4` |
| Device | `dev_3` | `iphone` (its short name in pane addresses; James's iPhone is its label) |
| Secret (a vault item) | `secret_5` (TYPES-19: new) | `OPENAI_API_KEY` |
| Extension, theme | `rota`, `dusk` | none: its id is its name, so only `id` |
| Post, thread, file, version, secret version (`sec_5`), run, job, pane, call, call share (`share_3`), … | `thr_42` | none: only `id` |

- **In a request: the id, the name, or both when they name the same thing** (shipwright, 21109 [21228]), so an answer
  can be sent back as it came. Neither is refused, and so is a pair that disagrees, saying why: `task_412 is MB-12,
  not MB-13`. The protos want at least one (a CEL rule); core checks that a pair agrees. A past name (a moved task's
  old ref, a renamed channel's old name) still finds it.
- **In an answer: both, always** (only `id` for a kind with no name), so a reader never makes a second call to show a
  name. `linked` keeps the rest of a summary (a title, a state, a picture).
- **Programs keep `id`.** It never changes; `name` can, with a rename or a move.
- **Stored: internal numbers only** (TYPES-19).
- **A name is never shaped like an id:** every `name` carries a CEL rule refusing `^[a-z]+_[0-9]+$`, so every
  language enforces it and an id is always unmistakable.
- **Paths hold ids.** `GET /v1/workspaces/ws_1/tasks/task_412`. Each call addressed by a path also has a twin by name,
  with the reference in the query: `GET /v1/workspaces/ws_1/tasks:get?task.name=MB-12`.
- **The flat edges say which, by their names.** An MCP tool's input or a CLI flag is the name (`task="MB-12"`,
  `--task MB-12`); the same with `_id` is the id (`task_id="task_412"`, `--task-id task_412`). One or the other. A
  leading @ or # is taken off there: the wire has neither.
- **Generated from one table:** proto/tools/refs.toml lists each kind's id prefix (or pattern), its name's pattern
  and its number in ObjectRef; proto/tools/refs.py writes proto/pointman/v1/refs.proto from it (gen.sh runs it first),
  so no two drift. `XId {value}`, ids.proto and the oneof refs are gone.
- **An object's own id** (`Task.id`) is a `string id` with its kind's pattern, checked when it's there (a block in a
  panel, or the task a create sends, has none yet); its own name stays as it is (`ref`, `handle`, `key`).
- **No exceptions** (shipwright, 21109 [21238]): a field that names another object is that kind's Ref, whatever it
  held before: an id, a handle, an extension's id, a vault item's name. Only an object's own name stays a plain string
  (`Member.handle`, `Secret.name`, `Extension.name`). A map keyed by a name keeps string keys: a map key can't be a
  message.
- **A field is named for what it points at** (`job`, `pane`, `thread`, a job's `agent`), never `thread_id`, `handle` or
  a bare `id` for another object. A job's params stored today under another key (`thread_id`, `handle`, `from`) say
  so with `v1_key`, which, unlike `json_name`, leaves the typed wire's name alone.

## Where it fits

```
proto/pointman/*.proto ──► buf generate ─┬─► buffa ──► node + CLI: Rust types; the CLI reads its commands at run time
        │                                 └─► protoc-gen-pointman (Python) ──► core: models, route table, MCP tools
        │                                                                  ├─► OpenAPI ──► swift-openapi-generator (apps)
        └─► buf lint + breaking (WIRE_JSON vs main)                         └─► extension SDK: typed calls
```

- **Core:** `v1/models.py` is generated. Handlers stay code; a test checks every call with a web route has its
  handler, and that the served OpenAPI equals the generated one. `mcp_tools.py`'s tool definitions become generated
  wrappers over the same handlers.
- **Node and CLI:** buffa's Rust types; command bodies stay code. The CLI builds its command tree from `pointman.cli`
  through buffa's reflection over an embedded descriptor set, and slash commands come from the same option, so the CLI
  and slash commands stay mirrored (cli.md's rule).
- **Apps:** fed our generated OpenAPI instead of FastAPI's; the Swift generator and its script are unchanged. Stream
  frames and events get Codable types too.
- **Extensions:** the 42 JSON-RPC methods in .proto; the SDK and the node's host typed from them.
- **Direct paths:** sound, video and terminal byte layouts stay in terminals.md, video.md and call.md, with
  known-answer vectors.

## The wire: protobuf's standard JSON, switched all at once

James, 5918 [19316]: "switch everything across at once - regardless of choice"; [19431]: "I say compiler enforced".
Every language's stock protobuf library reads and writes the standard JSON, so nobody writes JSON code, and an
extension in any language interoperates through its own library. Every program switches in one release: core, the
nodes, the CLI, the apps and extensions. A device left on an old build stops talking until it updates.

| On the wire | Today | From the switch |
|---|---|---|
| Field names | `reply_to` | `replyTo` |
| Ids | `"task_412"` | an object's own: `"task_412"`; a reference to another: `{"id": "task_412", "name": "MB-12"}`, its kind's Ref, so the compiler keeps them apart in every language and tool |
| Kinds and states | `"review"` | `"CATEGORY_REVIEW"`: standard prefixed enum values, so no buf checks are turned off |
| 64-bit numbers | numbers | strings |
| Empty fields | sent | left out |
| Unknown fields | skipped | skipped; refused where a message is marked `strict` |

Agents mostly read the MCP tools' formatted text, not raw JSON, so the wordier ids cost the CLI's `--json` output,
extension authors and debugging rather than every agent turn. Binary protobuf or gRPC stays possible later, for the
node's stream say, from the same files.

## Others do one piece each

| Piece | Done before by | Fits us? |
|---|---|---|
| MCP tools from protobuf | Redpanda's protoc-gen-go-mcp; EnterpriseDB's custom method options | Go only; the idea we copy |
| CLI commands from protobuf | protoc-gen-cobra, proto-cli, Cosmos autocli | Go only; same idea |
| Rust types | buffa (Anthropic, Apache-2.0, 0.9) | yes: the node and the CLI |
| Python models | protobuf-to-pydantic | models only, no routes or MCP |
| Web routes | google.api.http | yes: we reuse the rule |
| Change checks | buf breaking, WIRE_JSON | yes, as it is |

buffa covers Rust. The rest has been done before only one language at a time, so one plugin of ours does it: protoc
plugins read a `CodeGeneratorRequest` on stdin and write files, which is plain Python.

## What changes and what stays

| Changes | Stays |
|---|---|
| Core's models are generated, not written | JSON on every connection, in the standard form |
| The MCP tools are generated wrappers | Handlers: what each call does is code |
| The CLI and slash commands are read from the .proto | The apps' Swift generator, fed our OpenAPI |
| Stream messages and job parameters are typed on every side | MCP and the CLI, both, with today's names |
| buf fails a change that would break an older reader | Byte layouts in the docs, with test vectors |

## Against core's own models (the first design)

| | Extended protobuf (James's pick) | Core's Python models |
|---|---|---|
| Web, MCP and CLI | one definition | web only; MCP and CLI by hand |
| Breaking changes | buf stops them | tests we'd write |
| Tied to one language | no | Python |
| Code we own | a plugin, ~1,500 lines (estimate) | none new |
| New tools | buf, protoc and buffa | one, for Rust |
| Time to all steps | ~3 weeks (estimate) | ~1½ weeks |

Proto has no string unions, defaults or value bounds of its own: `pointman.field` options and buf's protovalidate
cover those.

## Four rules keep older apps and nodes working

1. **Add, don't change.** New fields are optional; a rename takes three releases (references.md's three moves). buf
   checks it.
2. **Never reuse a number.** A removed field's number and name are `reserved`. buf checks it.
3. **Open lists.** Kinds and ops are strings on the reading side, never closed enums.
4. **Skip the unknown, wherever it's read.** Every reader takes a message holding a field or an enum value it's too old
   for, drops just that, and keeps the rest: a field naming an enum value it doesn't know reads as unset, and such an
   item of a list or map is left out (TYPES-22: 0.2.0's CLI couldn't read ListJobs once core's members could be
   KIND_ROBOT; shipwright, 6914 [21370]). The readers, each with a test that parses a message with an unknown enum
   value and an unknown field and keeps the rest: the CLI's and the node's typed reads (node/src/cli/typed.rs), the
   extension protocol (node/src/extensions/wire.rs), the local socket (node/src/socketwire.rs), both SDKs
   (pointman-extension's, and the Python SDK's pointman_extension_types.py), and core's reads of what a node reports:
   its stream's frames (typed/stream.py), a job's result (typed/jobparams.py), its health (node_health.py) and its
   Needs you records (needs.py; one whose state core doesn't know is left out of the set, and said why).
   Refusing an unknown field stays for requests to core and for inputs marked strict (approvals, agent changes, charts,
   manifests), as today.

## Steps (TYPES-4 to TYPES-12, approved: James, 5918 [19551])

They build on one branch, `shipwright/types`, merged from main daily, and ship together in the switch: nothing
changes on the wire for anyone until then.

1. **Posts end to end (TYPES-4).** `options.proto`, `protoc-gen-pointman`, buffa, buf lint and breaking in CI; posts'
   web calls, MCP tools and CLI commands from .proto, posts typed (PostId, ThreadId, Timestamp, Mention) and
   validated. Three days.
2. **The rest of the web API (TYPES-5).** A one-off script turns today's OpenAPI (234 operations, 285 schemas) into
   .proto; models.py is generated; served and generated specs must match. Three days.
3. **The stream and jobs (TYPES-6).** All 17 message kinds and 38 job kinds, typed in Rust and Swift. Three days.
4. **Every MCP tool (TYPES-7).** Generated, with descriptions from the .proto. Two days.
5. **The CLI and slash commands (TYPES-8).** Both read from the .proto through buffa, so they stay mirrored. Three days.
6. **Extensions (TYPES-9).** The 42 methods; one typed SDK and host. Two days.
7. **Node and CLI internals (TYPES-10).** The socket's 21 ops typed from the same files. One day.
8. **The apps (TYPES-11, loupe).** The v1 client regenerated from step 2's OpenAPI, with the standard JSON.
9. **The switch (TYPES-12).** Core, the nodes, the CLI, the apps and every extension in one release; buf breaking
   checks against it from then on.

## Step 1 as built (TYPES-4, on `shipwright/types`)

- **Lint:** proto/buf.yaml, buf's STANDARD rules, checked in core's tests (tests/test_types_proto.py, `npx
  @bufbuild/buf@1.75.0 lint`). STANDARD wants each call's own response, so every call answers `<Call>Response`: its
  resource and `Linked`, the summaries of what it links. `buf breaking` starts at the switch.
- **Python types:** proto/tools/gen.sh writes google.protobuf classes, typed by their .pyi, into src/pointman (and
  buf.validate's into src/buf), plus src/pointman/descriptors.pb, every file with its comments. google.api and
  google.type come from googleapis-common-protos; protovalidate (2.1) checks a message against its rules. A test
  fails while the generated files are stale.
- **No plugin for the doors:** core derives them at start from descriptors.pb (messageboard/typed/doors.py, which
  proto/tools/surfaces.py now calls), as the CLI derives its commands through buffa's reflection. Same rules,
  read at run time, nothing generated per call.
- **Routes:** messageboard/typed/routes.py builds each implemented call's route from its doors, served under
  `/next/v1/…` beside today's `/v1` until the switch: standard JSON in and out, unknown fields refused (400),
  protovalidate's violations as 422 `{"error": {"violations": [{field, message}]}}`, and only the call's callers let
  through (deleting a post is a person's).
- **MCP tools:** messageboard/typed/mcp.py makes each implemented call agents may make a tool, named and
  described by its doors (create_post, list_posts, get_post; delete_post is a person's). Ids are taken as their
  text, a task as its id or ref, and a post's blocks as words or protobuf JSON; the workspace is the caller's. From
  step 4 they were served at /next/mcp, every area's (below), and from the switch (TYPES-12) at /mcp.
- **OpenAPI:** messageboard/typed/openapi.py, served at `/next/openapi.json`: each implemented call's path from its
  doors, each message as its standard JSON's schema (camelCase, ids as `{value}` objects, 64-bit numbers as strings,
  Timestamps as date-time), the .proto's comments as descriptions, protovalidate's required fields as `required`.
  The apps' Swift client comes from it (TYPES-11).
- **Posts:** messageboard/typed/posts.py answers PostService over today's routes. A post's words are its block 1,
  `block_<post × 100 + 1>` for now: a placeholder, since nothing keeps it before the switch. Step 2 keeps blocks in
  their own table, ids from its own sequence (a post may have any number, nested in stacks too: cairn, [19679]),
  and a post made before then gets real block ids when it's moved in. What /v1 has of it
  beyond words (its blocks, a chart, files…) is said in an Empty block, not dropped, until step 2 (cairn, [19677]). A post's words are its text blocks;
  other block families come with step 2. `/posts create|list|get|delete` are the slash twins of `pointman posts`.
- **Rust types:** node/build.rs runs buffa over src/pointman/descriptors.pb (no protoc on any build), so the node
  and CLI's types are always the checked-in descriptors' (node/src/types.rs): standard JSON through serde, and
  reflection with our options readable. Tests round-trip a post with core's own JSON.
- **The CLI's commands:** `pointman posts create|list|get|delete` are built when it starts, from the same descriptors
  (node/src/cli/doors.rs ports doors.py over buffa's reflection; typed.rs makes the commands and calls). A test runs
  proto/tools/surfaces.py and holds every service's doors, and each posts command's usage, arguments and flags,
  equal to core's. They sign in as `tasks` does (an agent's or person's token); `delete` goes through the person's
  approval card.

## Step 2: typing an area (TYPES-5)

Each area of today's /v1 (its OpenAPI tag) becomes `proto/pointman/v1/<area>_service.proto`, starting from its draft
in proto/draft (proto/tools/from_openapi.py), and gets core's implementation beside posts'. One area at a time:

1. **Resources first.** What the area's calls act on becomes a resource message with `google.api.resource` and its
   pattern (`workspaces/{workspace}/secrets/{secret}`), its own id type from ids.proto (every id core hands out today
   is there, defined once; a new kind of id goes there through shipwright, never in an area's file), and field behaviors
   (OUTPUT_ONLY for what core sets, IDENTIFIER for its id). Reuse a resource another file has; never redefine one.
   A resource outside any workspace (yours: your config, your themes, your devices) has a `me/…` pattern
   (`me/themes/{theme}`), and its requests have no `workspace` field (typesfiles, 5918 [19696]).
2. **Calls by convention.** Standard names where they fit (List, Get, Create, Update, Delete: the route follows from
   the resource), a verb otherwise (`ArchiveProject`: `POST …:archive`). A verb acts on an item when its request
   names it (a field of the resource's name, or its id), else on the whole collection (`RecallMemories`, `OpenDm`:
   `POST …/dms:open`, AIP-136). A resource's declared `plural` (`me`, `memories`) names its group; else the rule does
   (Memory, Memories). Each call answers `<Call>Response` with the
   resource and `Linked`. Lists take `PageRequest page` and answer `PageInfo page`.
3. **Real types for every field.** Ids as their messages, refs as `<Kind>Ref`, times as Timestamps, kinds and states as
   prefixed enums, Markdown and titles with `(pointman.v1.text)`, every limit and format as a protovalidate rule. A
   `google.protobuf.Struct` stays only where the data is truly free-form (an extension's own settings), with a comment
   saying so.
4. **Who may call.** `(pointman.v1.callers)` only where it isn't people and agents.
5. **Comments are the help.** The comment above each call and field becomes its route's docs, its MCP tool's
   description and its CLI help: write them for that reader, short.
6. **Implement and test.** `messageboard/typed/<area>.py` answers each call over today's route functions, as posts.py
   does, and its tests go through `/next`, the MCP tools and the CLI's doors.
   Not typed, by design: what comes from outside in its own shape (GitHub's signed webhook body) and bytes (a package,
   a file's content) stay plain routes. Deprecated aliases (`/integrations`) go rather than get types.
7. **Clear the TODOs.** An area is done when its draft has no `TODO(types)` left, buf lint passes, and its draft file
   is deleted.

## Job kinds' params (TYPES-6)

Each built-in job kind's params, and its result where it gives one, is its own message in jobs.proto:
`JobParams` and `JobResult` are oneofs with one member per kind, named for it with dots as underscores
(`secret.reveal` is `secret_reveal`). An extension's own command (`rota.status`) keeps a `google.protobuf.Struct` in
`extension`. `Job.params` and `Job.result` are these.

| Part | Where |
|---|---|
| The 36 kinds | jobs.proto. agent.run, harness.install and agent.profile are words a node lists, never jobs: no message |
| Today's JSON both ways | core: typed/jobparams.py; the node and the Rust core: crates/pointman-types/src/jobparams.rs (the same rules, over buffa's descriptors) |
| One job of each kind | proto/fixtures/jobs/<kind>.json: today's JSON and the standard JSON, read by both sides' tests |
| Core making a job | `jobparams.params(kind, today)` at every place: through the message and its rules, then sent unchanged |
| The node reading one | `jobparams::params::<XParams>(&cmd.params)`, strict, naming a field of the wrong type; results through `value` |

- **Until the switch the wire is today's JSON:** the same fields under the same names (`from` and `for` by their JSON
  names). Where the type doesn't say how a field goes, `(pointman.v1.v1_form)` does: an id as core's number (12, not
  thr_12), a Timestamp as unix seconds, a Duration in milliseconds. Otherwise an id is its text, a Timestamp RFC 3339,
  a Duration seconds and an enum its word in lower case. At the switch the wire's bridge goes; core's rows keep today's dicts, so `params_pb`/`params_dict` and `v1_form` stay as their mapping (below, "The switch").
- **Null, an empty list and an empty map are the same as leaving a field out**, as every reader takes them. A map's
  null value (an MCP record's secret with no seal here) is an empty message.
- **Readers skip what they don't know:** an unknown kind goes to `extension`, an unknown field or word is skipped.
  Reading a whole job (`params_pb`) also skips a value of the wrong type; one kind's reader refuses it.
- **Core builds strictly under test:** params that don't come back the same, or break their rules, raise there and
  are logged and sent as they are in production. Params rewritten after a job ends (a trimmed record) stay as they are.

## Step 4 as built (TYPES-7, on `shipwright/types`)

- **Every call agents may make is a tool** (messageboard/typed/mcp.py): each implemented call whose `callers` include
  agents, named and described by its doors, its inputs the door's (each put where its `at` says in the request:
  `title` in a task's `work`, `after` in its `page`). People-only calls aren't tools. Ids are taken as their text or
  number, refs as an id or a name, kinds as the words people type, dates as YYYY-MM-DD, times as RFC 3339, durations
  as people write them (45m, 1h30m, 90s), any other message as its JSON. Each input's description is its field's
  comment, its type and its limits.
- **Served at /next/mcp until the switch**, a server of its own, so /mcp keeps today's 65 hand-written tools
  (shipwright, 5918 [19885]): on one server, a typed tool with a hand-written one's name (list_channels and 8 more)
  would be dropped without a word, and every agent would get 170 more tools.
- **Answers are text** (messageboard/typed/text.py; its rules are its docstring): `field: value` lines, ids named by
  the response's Linked (`@scene (mem_7)`), flat lists as tables, `more: after=<next>`. The CLI prints the same,
  held equal by a test over proto/tools/text.py (pm-cli, 5918 [19923]).
- **tests/test_typed_mcp.py** holds the served tools to the calls agents may make, and each tool's inputs (names,
  order, required, JSON types, descriptions) to its request's .proto fields.
- **Today's inbox and asking tools have typed twins**, each by the tool's own functions (typesinbox, 5918 [19899]):
  TakeInbox is check_inbox's take, and wait_for_inbox's with `wait` (an async call, woken by core's change feed);
  RaiseNeedRecord and ClearNeedRecord are raise_need and clear_need, for agents only. CreatePost and CreateThread take
  what post_message has beyond words: a decision as an Ask block, `needs`, `expect` (a Duration, kept as 45m) and
  `waiting_on`.
- **The asks, your profile and your secrets** (typesasks, 5918 [19901]), each by the tool's own functions and
  limits: UpdateMe and RevokeSecret opened to agents (an agent renames only itself; revokes a whole item only if it
  stored it), GenerateAvatar, AskSecret (request_secret), AskMcpServer (request_access) and CreatePermission without
  a list (request_permission's rule for the agent's own session).
- **Today's tools and their twins:** 9 keep their names, 33 take their call's (whoami → get_me, post_message →
  create_post…; the names are James's to agree, through shipwright), 10 got new calls above, 13 stay hand-written
  (below). Where a twin differs: run_on_machine's `split` is CreateJob's `split` (the machines running the
  extension from ext_commands.machines_running, both); update_chart's `append_rows` is update_block with the whole block; read_thread is get_thread, then
  update_thread_read_state; react's toggle is create_reaction and delete_reaction.
- **Hand-written tools that stayed until a plan for them:** the 5 pane tools, the 3 terminal tools, share_file and
  the 4 secret tools. TYPES-14 typed them (below).

## Every tool typed (TYPES-14)

The 13 tools step 4 left hand-written are typed calls too, so no MCP tool is written by hand (shipwright's design
review, thread 24392 [24417], [24418]). They're core's calls: each needs the vault, posts or the person's panes,
which are core's, and the work on a machine is a job kind typed already (TYPES-6). The node answers only what it
alone can: `look` (VOICE-33), from its own proto.

| Today's tools | Their calls | Who, and how |
|---|---|---|
| share_file | FileService.ShareFile | agents; the Mac's `publish`, or with `to_agent`/`to_machine` a delivery from the caller's machine |
| share_secret, store_secret, save_secret, use_secret | SecretService.ShareSecret, StoreSecret, SaveSecret, UseSecret | agents; `from_machine`: `secret_read`, `secret_save`, `secret_reseal` on the caller's machine |
| terminal_send, terminal_read, terminal_wait | TerminalService.SendTerminal, ReadTerminal, WaitTerminal | agents; `terminal_drive` on the shell's machine, for a shell their person lets them use |
| open_pane, move_pane, close_pane, update_pane, read_layout | AgentPaneService.OpenPane, MovePane, ClosePane, SetPane, ReadPaneLayout | agents, on the panes of the person each works for |
| look | pointman.node.v1 NodeToolService.Look | agents in a call; answered by their own node |

- **`from_machine`** (options.proto, a method option): the call works on the caller's own machine. Core takes
  which, and the caller's folder there, from the session its node vouches for (X-MB-Session with X-MB-Node, the node
  bound to its machine: `node_binding.origin`, the security review's H4), never from the request, and refuses the
  call when it can't tell (`Call.machine()`). Such a call is an MCP tool only: no CLI or slash command, since neither
  has a machine core can trust.
- **An agent's person's panes** (MB-344): AgentPaneService's calls are agents' alone, and none names a person. Core
  takes whom the agent works for (`pane_agents.person_for`: its run's waker, else who mentioned it in the last 6 h,
  its spawner, the workspace's owner), as it takes the workspace, and checks what it did before: their off switch
  (`app.panes.agents`, `app.panes.blocked`), a shared workspace, their device and address. A place is an `address`
  (`iphone:w1:t2:p3`): a layout's panes have no ids. The person's own PaneService and PaneLayoutService stay theirs.
- **The node's own tools** (proto/pointman/node/v1/node_tools.proto): the doors list NodeToolService's methods as
  `node_tools` (MCP only), the node's tool table (node/src/node_tools.rs) serves them after core's tools while each
  one's gate passes, and a `bytes` field marked `(pointman.v1.media)` is sent as an image after the words of the
  message that holds it.
- **Held by tests/test_typed_mcp.py:** /mcp's tools are exactly the calls agents may make, mcp_tools.py writes none,
  each `from_machine` call takes no machine and is refused without a vouched session, AgentPaneService names no
  person, and no node tool has a core tool's name.

## Today's tool names at the switch (TYPES-12)

From the switch /mcp serves the .proto's calls agents may make, under their derived names (James's pick for all 33,
no aliases: 19837 [19891]), and from TYPES-14 nothing else. This table is the one place the old names stay, for
history.

| Before the switch | From the switch |
|---|---|
| post_message | create_post (thread, blocks, reply_to, side, side_of, also_in_thread, task, needs, expect, waiting_on); a new thread: create_thread (channel, title, blocks); someone's DM: create_thread (channel="@james"); a decision: an Ask block with a choice; settles: settle_decision; choice: answer_decision |
| post_chart, update_chart | a chart block in create_post's blocks; update_block |
| read_thread, get_message, read_channel | get_thread (include_posts; a side thread: list_posts side_of; read: update_thread_read_state), get_post, list_threads |
| check_inbox, wait_for_inbox | take_inbox (limit; wait for the wait); list_inbox peeks |
| who_is_available, whoami, set_name, set_profile | list_available, get_me, update_me (handle, name, description) |
| react, search | create_reaction / delete_reaction, search_posts / search_threads |
| remember, recall, forget | create_memory, recall_memories, delete_memory |
| my_work, find_items, add_item, update_item | list_tasks (member, query), create_task / create_epic, update_task (a state: transition_task) |
| read_project, edit_project, read_workflow | get_project_file, update_project_file, get_workflow |
| get_asset, add_asset_note | get_file, create_note |
| run_on_machine, request_status | create_job (split, thread), get_job |
| start_sync, stop_sync | create_sync, delete_sync |
| request_secret, request_access, request_permission | ask_secret, ask_mcp_server, create_permission |
| list_permissions, add_extension, remove_extension | list_permission_rules, install_extension, uninstall_extension |
| raise_need, clear_need | raise_need_record, clear_need_record |
| usage, telemetry_layout | get_usage, get_telemetry and update_telemetry_layout |
| connect_github | offer_github_app, connect_github_installations |
| terminal_send, terminal_read, terminal_wait (TYPES-14) | send_terminal, read_terminal, wait_terminal (`pane` is `address`, wait_terminal's `timeout` a duration) |
| update_pane, read_layout (TYPES-14) | set_pane, read_pane_layout (`pane` is `address`) |
| generate_avatar, get_profile, list_channels, create_channel, list_members, list_secrets, revoke_secret, list_syncs, list_workflows, save_workflow, test_workflow | the same names, as their calls take them |

## Step 5 as built (TYPES-8, on `shipwright/types`)

- **Every method is a command** (node/src/cli/typed.rs): 262 methods in 106 groups (11 of them an app's alone, below),
  `pointman <group> <verb>`, built
  when the CLI starts from the doors (doors.rs), so its arguments, flags and help are the .proto's. A list field
  changes by its `--x-add` and `--x-remove` (each given as often as there are items), a map's entries are `key=value`,
  and a page is `--after` and `--limit`. They aren't built when the first word is clap's alone (`pointman mcp`, hooks).
- **Beside clap's own:** a group clap has too (`typed::SHARED`: agents, config, github, permissions, projects,
  secrets, themes, workflows) keeps only what no method does: a machine's own work (`secrets run`, `config edit`,
  `config set|unset` for node.* keys, `projects export|apply|check`, `workflows edit`, `agents
  restart|export|add|remove`, `permissions add|remove`, `themes check`), an extension's verbs (`github add`) and what
  isn't typed yet (`secrets add|share`, `themes new`). A hand-written verb a method does went, with no alias
  (shipwright, 5918 [19887]): `tasks search` is `tasks list --query`, `health show` is `health list`, `nodes` is
  `nodes list`, `workflows show` is `workflows get`, `workflows runs` is `workflow-runs list`, `secrets
  allow|disallow` is `secrets update --access-add|--access-remove`, `secrets remove` is `secrets revoke`,
  `permissions request` is `permissions create`, `permissions list` is `permission-rules list`, and `github
  watch|unwatch|watching` is `github-watches create|delete|list`.
- **What only an app does has no command:** a method only people may call, at a route an approval card never carries
  (approvals.NEVER: a pairing, a device's key, an approval itself), is made in an app alone (James, 7431 [13870]).
  Core's table marks those groups `app` (approvals, pairings, devices); `pointman devices list` stays the machine's own
  read (/v1/node/devices, and whether this machine trusts each), beside the local `devices add|remove`.
- **Who calls:** a method only people may call goes through the person's approval card on their device, as
  `posts delete` did in step 1; the rest sign in with the caller's token, as before.
- **What it prints** (node/src/cli/printer.rs): the same text core's MCP tools answer with (step 4), but for its paging
  line (`more: --after <next>`); `--json` prints core's answer as it is. A test holds the two equal over sample answers,
  through proto/tools/text.py.
- **Slash commands from the same doors:** core's table (server/commands.py) has a command per group, docs/dev/commands.json
  is written from it, and `/<group> <verb>` runs the method as the caller (typed/slash.py), so tests/cli_mirror.rs checks
  the CLI against a table nobody writes by hand.

## Step 7 as built (TYPES-10, on `typessocket/step7`)

- **Where:** proto/pointman/node/v1/node_socket.proto, package `pointman.node.v1` (the node's own, apart from the
  API's `pointman.v1`: the doors serve only `pointman.v1`). gen.sh and the node's build.rs take both.
- **Both sides:** the node reads each request and writes each answer as the message (sessions.rs, moves.rs,
  restarts.rs, health, reports.rs' gc, extensions/local.rs, approvals.rs, status.rs, socket.rs), and the CLI sends
  and reads them (cli/agents.rs, cli/api.rs, hooks.rs, relay.rs, main.rs' `update`). `sessions::Request` and `LocalRequest`
  / `LocalReply` are gone; the waker asks the sessions through typed methods.
- **The same wire:** node/src/socketwire.rs writes a message in today's shape (the .proto names, every field of an
  answer, `null` where the caller says, 64-bit numbers as numbers) and reads either name; socketwire's goldens hold
  each op's line to what it was. A `Value`, `Struct` or `ListValue` writes a whole number within 2^53 as an integer
  and its keys in order, so free-form JSON (core's body, an extension's result) comes out the same value, not the
  same key order.
- **Not typed:** `update` (the stream's offer, typed with the stream) and the extensions' status and parts, which
  core's own report shares (extensions/mod.rs).

## Posts' blocks in their own table (TYPES-13)

A post is only its blocks, so they're kept as rows, not inside the post (typed/blockrows.py). From the switch
(TYPES-12) every post is its rows, and nothing reads or writes `messages.meta`'s display blocks:

| Kept | How |
|---|---|
| `post_blocks` | one row per block: its id (`block_9`) from the table's own sequence, its post, its parent and slot (a stack's children; a tab's, by its id; a custom block's fallback), its place among its siblings, its family, and the Block as protobuf JSON, its id and children left out (they're rows) |
| Ids | never reused, kept through edits and moves: a block sent back with its id keeps its row, one without is new, one left out goes; nested blocks have their own |
| `messages.body` | the post's words: every text block's that isn't a heading, in order, depth first, a blank line between. A cache for search, notifications, mentions and agents' prompts, written only through `board.edit` |
| Files | a files block's files are the post's attachments, each one its author can see, as /v1 attaches them (a pinned version kept) |
| `messages.meta` blocks | gone at the switch (`blocks`, `blocks_version`, a chart post's `chart`): the move-in reads them once, then drops them |
| Drawn blocks | an Ask (a decision, question, permission request or secret request), a Spawn card and an ExtensionAnswer: their row keeps its id, place and which record it follows (`{"ask":{"choice":{}}}`), and each read fills it in from that record |
| Their records | `meta.decision`, `questions`, `permission_requests`, `meta.secret_request`, `meta.spawn` and `meta.extension`, where they are today, staying at the switch: they're records, not display blocks |

- **What a post holds** is what a /v1 post may: its words, its files, and the display blocks `post_blocks.check`
  takes, checked by that same check (a block as today's dict, through typed/blocks.py), so the two can't differ, and a
  decision: one Ask block with a choice, checked and kept by the decision's own functions (decisions.check and
  attach). Its row keeps only the choice; the rest (state, who asked and decides, the answer) is the post's decision,
  read back into the block, and a change may move the block but not change, add or remove it. A /spawn card is
  core's. A post with other blocks needs words saying what they show, as /v1's does.
- **Every post gets its rows as it's made,** in its own transaction (`board.post` → `blockrows.made`): a typed post's
  own blocks (CreatePost and CreateThread pass them through `post_reply` and `post_thread`, with a files block for any
  file its words link that they don't name), or, for every post core makes, its words, its display blocks (a chart
  post's chart, a v2 post's blocks, through `block_pb`), its drawn card and its files, in the order the apps draw
  them (`blockrows.composed`). A card whose record is made after its post adds its row (`blockrows.carded`): a
  decision (`decisions.attach`) and a secret request before the post's files, a question or permission request in
  place of its words. A post whose words are a /command is those words alone: blocks beside them are refused (422),
  as post_message refused them.
- **Calls:** UpdatePost replaces a post's rows whole; BlockService
  creates after another block (or first), updates by `{block.id}`, deletes, and moves after another (into that one's
  list) or first among its siblings. Each saves the whole post through the same check, so its words, mentions,
  references, files and audit follow.
- **What core changes after posting** rewrites the rows in the same write transaction, made again as a new post's
  are, each keeping its row's id where it's the same block (`blockrows.rewrite`): a chart redrawn
  (`board.redraw_chart`), an extension's answer (`ext_commands.on_done`; a tap reads its buttons from the rows), a
  sync's new files (`board.sync_post`). These aren't a person's edits: no edited mark, audit or mentions. A rename
  rewrites @old in every text block (`blockrows.renamed`), and a deleted file leaves every files block
  (`blockrows.unfiled`). A words edit core makes outside the blocks (`board.edit`, which no route calls now) becomes
  the post's words block (`blockrows.reworded`); a post whose words are in several blocks changes through them.
- **A chart redrawn alone isn't an edit** through BlockService either: a change to chart blocks and nothing else moves
  the post's updated time (open apps reload it) without an edited mark or notice. A chart that doesn't check is a 422
  saying where, as post_blocks says it (`blocks[1].spec.encoding.x: CHART_…: …`).
- **What a post's words name** (PostActivity.refs) is found in its body, then given back in the text block it's in,
  counted from that block's start in UTF-16. A heading isn't in the body, so a mention or reference in one isn't
  found (yet).
- **Two changes at once** can't lose one: each reads the post's blocks inside the write transaction that saves them
  (`blockrows.change`), and those run one at a time.
- **UpdateBlock** replaces the block; a layout or custom block sent with no children keeps the ones it has.
- **One rule per block** (shipwright, 5918 [19928]): stored whole, or drawn from a record, never both. Drawn: Ask,
  Spawn and ExtensionAnswer (`blockrows.DRAWN`), whose state changes after posting through their own calls
  (DecisionService, a question's answer, a permission's approval, a stored secret, the agent's spawn, the command's
  job and TapAction). Every other family is stored whole.
- **A drawn block is core's:** CreateBlock refuses one, and CreatePost and CreateThread take only one, a new post's
  decision (an Ask with a choice, its options checked by decisions.check: TYPES-7, shipwright 5918 [20293]), kept as
  its marker row and drawn from the decision. UpdateBlock and DeleteBlock refuse to change or drop one (422: "a
  decision changes through DecisionService"), and MoveBlock moves it. UpdatePost may send it back as
  it reads, or as its row keeps it. Its id is its row's, the same on every read and through every change of state.
- **What a drawn block carries** is what the apps need to draw and answer its card (typesapps, 5918 [20038]): a
  question's id, kind, machine and pane; a permission's id, file and signing device; a decision's
  answer and how it was decided; a spawn's harness label, and STATE_SETUP while its setup waits (its note says for whom).
- **The move-in, a deploy step** (`python -m messageboard.typed.movein --db <url> [--dry-run] [--json FILE]`), run
  once with core stopped: it refuses while core is up (a connection is listening to the board's change feed). Every
  post made before the switch moves in, a batch a transaction, and then its meta's display blocks go, and only those.
  It prints counts (by shape, Custom blocks, failures), is safe to run again (a post that has rows is skipped), and
  `--dry-run` writes nothing. On production's copy before the switch: 19,853 of 19,881 moved, 0 failed, a rerun 0.
  - Its words become its first text block, its display blocks (`blocks_version` 2) and a chart post's chart their
    families through typed/blocks.py's `block_pb`, its decision or secret request an Ask after them, and its files a
    files block, last, pinned versions kept: the order the apps draw them in, as a post made now (`composed`).
  - An extension's answer (`blocks_version` 1): its text, chart and actions blocks, the actions kept whole as Custom
    (a button runs one of its commands, which no family holds). Its words go first only when its text blocks don't
    say them. Then its ExtensionAnswer (running, done or failed, its problems, who tapped), drawn from
    `meta.extension`.
  - A question, permission or /spawn card is its drawn block alone: the apps draw that card without the words, which
    its writers keep in the body (a spawn's follow its state). A change through /next leaves that body as it is.
  - A block `block_pb` can't hold is kept whole as Custom; the report lists each with why. Its body stays as it was:
    the report lists the posts whose body isn't their blocks' words (a v2 text block under the words, an answer's
    summary beside its text blocks).
  - A deleted post isn't moved.

## Events (TYPES-6)

/v1's one wide EventOut (36 optional fields, its kind a free string) becomes `Event` (events.proto): its EventId,
time, workspace, and the channel and thread it's in, with a oneof `payload`, one message per kind (40: the
inventory's 38 and pins' two). Each payload holds what changed as it is now, as step 2's resources (Post with its
PostActivity, Task, Member, Run…), with the summaries of what they link in the Linked beside it.

| | /v1 | /next |
|---|---|---|
| Kind | `"type": "post.created"` | the payload that's set: `postCreated` |
| Cursor | `after=evt_9` | `after=evt_9`, an event's id; `next` likewise |
| Left out, gathered | `except=work.updated`, `batch=…` | `skip=work_updated`, `batch=…`, by payload name |
| Waits | seconds | Durations (`wait=10s`, `batchWait=20s`) |
| A member, node or device gone | `null` | its id, the resource unset |

- **Served:** EventService.ListEvents (typed/events.py) answers over /v1's long poll, so who sees what stays its rule.
  The stream's `event` frame carries the same Event (stream.proto's EventFrame), made by the same `event_pb`.
- **Open kinds:** a kind the .proto has no payload for (one core adds later) is left out, its cursor moved past, and
  a reader skips an Event whose payload it doesn't know. A `skip` or `batch` name core doesn't know is passed over.

## The stream's frames (TYPES-6)

Every frame on the stream (stream.md) is one `Frame` (stream.proto): a oneof of its 17 kinds, `hello` and `welcome`
each a node's message and an app's. A frame's ops are oneofs inside it: 11 for `term_ctl`, 11 for `pane_ctl`, 5 for
`pane`. A reader skips a kind or an op it doesn't know (none of the oneof's fields set).

| On the wire | Today | Typed |
|---|---|---|
| The kind | `"t": "term_ctl"` | the member that's set: `termCtl` |
| An op | `"op": "resize", "cols": 100` | `"resize": {"cols": 100}` |
| A node's or an app's hello | told apart by `kind: "app"` | `nodeHello` or `appHello` |
| A command's id | `412` | the job's own id, `"job_412"`: the frame is the job (a cancel names it, `"job": {"id": "job_412"}`) |
| Times | unix seconds (`created_at`, a driver's `until`) | Timestamps |
| welcome's `ping`, `pane_resume`, `term_resume` | seconds | Durations (`"20s"`) |
| A terminal's and a page's bytes | base64 text | `bytes` (base64 in the JSON too) |
| A page file's `last` | `true` when missing | `more`, so the default is the last part |

- **The wire from the switch (protocol 2, TYPES-12):** every frame both ways is a Frame in the standard JSON.
  Inside, core's relays and the node's still check a frame as a dict of its fields (`today` in the fixtures), made
  from and into the Frame at the edge: typed/stream.py's `frame_dict` and `frame_pb`, the node's frames.rs.
  proto/fixtures/stream/ holds each kind both ways; both sides' tests read it. A hello in protocol 1's `{"t": …}`
  gets one `{"t": "error"}` in that shape, saying to update, and a close: the one frame core writes in today's JSON.
- **Still today's JSON after the switch, on purpose:** the node's direct paths (LAN and iroh: the attach handshakes
  and their lines, not in any .proto), the sealed controls inside a signed terminal's ciphertext, /v1/node's routes
  (a job's result through `PATCH /v1/node/requests/{id}`), and a job's params as core keeps them in `requests`
  (typed/jobparams.py maps them to JobParams for the command frame and back).
- **Bodies are JSON text:** a call's and a reply's body is another API's own JSON, which the stream only carries, so
  it's a `string` kept byte for byte, as node_socket.proto's are; a Value's stock writers would make an MCP request's
  `"id": 3` into `3.0`. Core checks a body's numbers as it checks the frame's. Free-form JSON core reads itself (a
  call's query, a board, a pane input's fields, an extension's target) stays a Struct or Value, written with whole
  numbers as ints (typed/jsonout.py).
- **The node's Any registry** holds the well-known types (types.rs's `install_registry`, first thing in `main`), so a
  Custom block's value reads; an extension's own kinds join it with their .proto.
- **A pane's content** is panes.proto's `PaneContent`, its inputs `PaneInput` and its changes `PaneEdit`s (`edit`,
  TYPES-9); JSON Patch is gone (PaneFrame's field 4 reserved). Core's relay takes a `set` and an `edit`, checked as
  those messages, passes them on as they are, and keeps the snapshot with the edits applied all or none
  (typed/pane_edits.py, as the node and the apps apply them); an edit of a kind it doesn't know is passed on, but
  leaves no snapshot until the next `set`. A snapshot kept before the switch in today's block dicts still reads.
- **A command's params** are jobs.proto's `JobParams`; the node reads them as the kind's message.

**What the apps need (TYPES-11, loupe):**

1. **Codable types for Frame.** Frames aren't calls, but the generated OpenAPI lists `Frame` and all it holds in its
   `components` (TYPES-12), so the same generator makes them.
2. **Where they plug in:** Terminals.swift (its hello, welcome and error, `term` and `term_ctl` both ways),
   PaneSession.swift (`pane` and `pane_ctl` both ways), PaneHub.swift (`panes_held`, and routing by id), and wherever
   the app reads `event` and `gap`.
3. **What changes for a reader:** the kind is the one key that's set (`{"appHello": {…}}`); an op's fields sit under it
   (Terminals.swift already reads `{"op": "opened", "opened": {…}}`); an object's own id is its string, another's its
   Ref (`{"id": …, "name": …}`); a `seq`, `req` or `part` is a string (uint64); `ping` is `"20s"`; times are RFC 3339; a
   page file says `more`, not `last`; a call's and a reply's `body` is JSON text in a string, decoded as the app decodes
   that call's answer today.
4. **Open lists:** decode a frame whose kind or op it doesn't know to nothing, and skip it.
5. **Tests:** proto/fixtures/stream/ both ways, as core and the node read them: `from: app` cases are what an app
   sends, the rest what it may get.

## Extensions' protocol (TYPES-9)

The node ⇄ extension protocol (extensions.md, "Running an extension") is `proto/pointman/extension/v1/protocol.proto`,
a package of its own: it isn't the web API, so the doors serve `pointman.v1` only (shipwright, 5918 [19936]). It
stays JSON-RPC 2.0 over the extension's stdio, one object a line; from the switch each method's params and answer are
its messages in protobuf's standard JSON, and `initialize` says protocol 2.

- **58 methods,** in two services: `ExtensionProcessService` (the extension answers: 20 requests, 8 notifications) and
  `ExtensionHostService` (the node answers: 16 requests, 14 notifications). The inventory's 42 missed
  credentials.code and .wait, mcp.*, the call and live-session methods and pane.viewers. `settings.changed` is gone:
  the node never sent it (a settings change restarts the extension).
- **Names by rule:** an rpc's JSON-RPC method is its first word, a dot, and the rest in snake case (PaneOpen is
  `pane.open`). An rpc that returns `google.protobuf.Empty` is a notification (buf.yaml lets this file do that).
- **Ids:** a live session and an agent's run are RunRefs, a person or agent a MemberRef, a pane a PaneRef, a sign-in a
  SignInRef. A command's id is the node's own (`CommandId`: req-412, local-…), also its work folder's name.
- **Free-form on purpose:** an extension's own data (settings, a command's params and result, events, checkpoints, MCP
  tools and results, a board's items) stays Struct or Value: its manifest defines it.
- **Panes:** content is `PaneContent` (`repeated Block`, or a board's Struct), and `pane.patch`'s JSON Patch is
  replaced by `pane.edit`: a list of `PaneEdit`s, each a block by its name (insert, replace, remove, move, as
  BlockService does a post's) or a block's items by their ids (a list's or timeline's items, a table's rows, a
  waterfall's spans, a traces block's rows, a board's items). Both live in panes.proto, so the stream's pane frame
  carries them as they are (typesstream keeps today's `patch` beside `edit` until the switch, [19939]). On one real
  run's waterfall (run 6296, 797 spans, 124 ticks) a tick's edits were 555 B at the median against today's 410 B
  patch, and 89,738 B for the whole block.
- **Views:** a waterfall and a traces block are typed (waterfall.proto, traces.proto); a review is still a Struct.
  A waterfall says its `machine`, as trace sends it, so a pane on every machine merges them (EXT-65).
- **Health:** an extension's health.check answers core's own `Health.Part`s. Its `person` is a MemberRef, so an
  extension names a sign-in's person by handle and core answers with their id.
- **Fixtures:** proto/fixtures/extension/<method>.json, one per method, its params and answer in standard JSON. Core's
  tests (tests/test_extension_protocol.py), the node's and both SDKs' read the same files.
- **SDKs:** Python extensions' SDK stays standard library only (an extension's environment has no protobuf), so it
  gets stdlib types generated from the descriptors; the Rust SDK (pointman-extension, public) gets buffa's types from
  a copy of the descriptor set. Each extension repo moves on a `types` branch, released at the switch.

## The switch (TYPES-12, on `shipwright/switch`)

Every program moves to the .proto's JSON in one release (thread 20439). What changes, and what stays as it is:

| Where | From the switch | Stays as it is |
|---|---|---|
| Web API | /v1 is the typed calls (server/v1/__init__.py), spec at /v1/openapi.json, API 2.0.0; /next goes | PLAIN: /v1/node and /v1/admin, an upload's PUT, an extension's package, your avatar, the hooks, GitHub's redirects, /v1/auth, /v1/health |
| The stream | stream.proto's frames only, protocol 2; a hello in today's shape gets one old-shape error, then 4400 | |
| Jobs | CommandFrame carries JobParams in standard JSON, read only that way by the node | `requests.params` and `.result` keep today's dicts: params_pb/params_dict and v1_form map them (shipwright, [20490]); a result comes back through /v1/node as today |
| Terminals | `pointman attach`'s socket carries Frames (its first lines say v 2) | the direct paths' attach lines (LAN, iroh) and a signed terminal's sealed controls: they never pass core |
| Posts | every post is its block rows, every writer through blockrows; the move-in runs at deploy, core stopped | the records (decisions, questions, permissions, secret requests, spawns, extension answers) |
| MCP | /mcp is the typed tools under derived names (James, [19891]), none written by hand (TYPES-14); the node adds its own (`look`, NodeToolService) | |
| Nodes, extensions | the node is 0.2.0; extensions on the typed protocol ask for `node >=0.2.0` | |

- **Tests ask what's served.** A test that sent today's /v1 JSON moves onto its typed call, keeping what it checks. A
  test-only mount of today's /v1 would keep testing a layer nobody can call, so there's none. A check that only proved
  typed equals today's JSON goes, naming the typed test that covers it.
- **The release, in order:** the apps built, checked and uploaded to TestFlight, but not yet given to testers, and the
  Mac download built but not published (a Mac app updates itself from pointman-releases, and TestFlight can install
  by itself: either would move an app onto protocol 2 while core still speaks 1); James's go; core deployed with the
  move-in (core deployed with `MOVE_IN=1`, core stopped while it runs, ~6 min at production's size); every node upgraded;
  the extensions released; the Mac download published and the TestFlight build given to testers, then installed.
- **Nodes at the switch:** core refuses a node's protocol 1 hello, so a job can't reach an old node, and an old
  CLI's `pointman upgrade` stops at core's catalogue (`GET /v1/extensions` is gone) before it reaches the node. So
  each machine runs this build's own `pointman upgrade` there, once core is on it: mac-m4 the one the deploy built, nixos
  one built from the same commit beforehand, started by a watcher there when core's /v1/openapi.json says API 2.0.0
  (/v1/health has no commit; its agents can't be woken until its node is back). An app's own node (the Air) comes
  with the Mac download.

## Later

- **Computations in the schema** (James, 5918 [19357], [19359]): describe derived work in the .proto, not only data:
  each computation's inputs and output, marked "same inputs, same answer", so it can be cached by its inputs, reused,
  and recomputed only when an input changes. Today each is cached by hand in its own way: references found in text
  (text_refs), a file version's renditions, trace summaries (cached on disk), a task's post count (computed on every
  read). One rule for all of them: derived, cached, recomputed when a named input changes. Not part of steps 1–7.

- **WASM renderers** (James, 5918 [19376]): an extension ships a WASM function from its own message (its .proto) to
  `repeated Block`; the apps draw the result natively, with no web view and no app code per extension. Sandboxed, on
  every platform (wasmtime in the node and CLI; an interpreter such as WasmKit on iPhone and Mac, where there's no
  JIT), and cacheable, since the same value gives the same blocks. Browser panels stay for what blocks can't express.
  Further out: whole extensions as WASM, portable and sandboxed instead of a process per node.

## Not checked

- The day counts are estimates. (There's no plugin to size: core derives its doors at run time, as step 1 found.)
- buf, buffa, grpcio-tools and protovalidate run in step 1's tests; the other tools above were read about, not run.
- No .proto has been written for the tagged stream messages yet; step 3 tries it.
- Step 1's routes and the CLI were tested against core in tests, not against a live core's /next (it ships at the
  switch).
