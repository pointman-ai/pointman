# Wiremap: every message that crosses a process boundary

Read for TYPES ([types.md](types.md)) from origin/main [6c79e285](https://github.com/pointman-ai/pointman/commit/6c79e28528d23c4054d2dab98bf0764559dc65a8), 23 Oct 2026. Evidence for the schema-first design (thread 5918 [19070]).

## The three numbers

| # | What | Number |
|---|---|---|
| 1 | Stream frame types (`t`) generated from a schema | **0 of 17** (plus 27 sub-ops). Each one is hand-written on 2 to 4 sides. From TYPES-6: all 17 and their 27 ops in stream.proto, on core and the node beside today's dicts. |
| 2 | How far the apps' generated client lags core | **21 operations, 27 schemas, 10 fields**. Another 38 v1 paths are called by hand in Swift. |
| 3 | Drift fixes since 1 Oct | **10** (below). 3 shared JSON fixtures were added as stopgap contracts. |

## Summary by family

| Family | Types | Owner of the definition | Hand-written twice or more | Typed? |
|---|---|---|---|---|
| 1. core ⇄ node stream | 17 `t`, 27 ops, 38 job kinds, ~123 REST paths | Nobody: docs/dev/stream.md lists 12 of the 17 | All 17 `t`, all 38 job kinds | Rust serde for 8 `t`; the rest are dicts or `Value` |
| 2. core ⇄ apps | 234 REST ops, 38 event types, 12 stream `t` | core (pydantic → OpenAPI 3.1) for REST; nobody for frames | 12 frames (Python + Swift), 38 event names | REST generated; frames `[String: Any]` |
| 3. node ⇄ extensions | 42 methods on main (+3 call-pane, +1 ghost) | Nobody: host.rs comments + extensions.md | All 42 (Rust host, Python test host, SDK) | Not at all: `Value` and dicts |
| 4. Direct paths | 7 attach messages, 4 JSON controls, 3 binary layouts, 8 signed ops | The docs (terminals.md, video.md, call.md) | All (Rust + Swift; signed ops also Python) | Hand; 2 test vectors |
| 5. Node socket / CLI | 21 ops + 2 line kinds | node (one crate with the CLI) | ~17 (CLI `json!` vs node `Value`) | Partly: 4 serde structs |

## 1. core ⇄ node: `/v1/stream`

Core: hand-built dicts, checked by hand (`stream.py`; `terminals.frame`, `panes.frame`). It uses **no pydantic for any frame**. Node: `proto.rs` has serde for `hello`, `update` and `call` out. One flattened `Incoming` struct reads 5 `t`s. Everything else is `serde_json::Value` matched by string.

| `t` | Way | Core | Node | Apps |
|---|---|---|---|---|
| hello | node/app → core | dict check | `Hello` struct | dict (2nd shape: `kind`, `app`, `after`) |
| welcome | core → node/app | dict | `Incoming` (flat) | dict (`keeps_shells`, `cursor`) |
| call | node/app → core | dict | `Call` struct | dict |
| reply | core → node/app | dict | `Incoming` | dict |
| command | core → node | dict (`_command`) | `Incoming` | — |
| cancel | core → node | dict | `Incoming` | — |
| update | node → core | dict (`_kinds`, `_extensions`…) | `Update` struct | — |
| error | core → any | dict | `Incoming` | dict |
| config, themes | core → node | dict (v1/config.py, v1/themes.py) | `Value` | — |
| event, gap | core → app | `EventOut` (pydantic) | — | apps long-poll instead (generated) |
| term, term_ctl | app ↔ node via core | dict + checker | `Value` (terminals.rs, cli/attach.rs) | `[String: Any]` (Terminals.swift) |
| pane, pane_ctl | app ↔ node via core | dict + checker | `Value` (extensions/panes.rs) | `[String: Any]` (PaneSession.swift) |
| panes_held | app → core | dict | — | `[String: Any]` (PaneHub.swift) |

- **Sub-ops:** 11 `term_ctl` ops, 11 `pane_ctl` ops and 5 `pane` ops. Core lists them in `APP_OPS`/`NODE_OPS` tuples, the node in `match` arms, and Swift in `switch`es.
- **Job kinds:** there are 38 built in (`NODE_KINDS`' 28 plus pane.open, oauth_*, credential.*, publish, rescan, docs.publish, harness.install, render.join), plus every extension's own. Core builds the params as dicts. The node reads them by index (117 `p["…"]` sites) and decodes **0** into a type.
- **REST over `call`:** the node runtime calls 63 v1 paths and the CLI 81 (~123 path strings in all). **74 are `/v1/node/*`, kept out of OpenAPI** (`include_in_schema=False`). Most of their bodies are pydantic in core, but nothing is generated for the node: it builds them with `json!` (1,213 object literals in node/src).

## 2. core ⇄ apps

| Part | How it's defined | State |
|---|---|---|
| v1 REST | pydantic → OpenAPI 3.1 → swift-openapi-generator 1.13.1 (78k lines committed) | Live core: 234 ops, 285 schemas. Committed spec: 213 ops, 258 schemas |
| Spec lag | — | 21 ops, 27 schemas, and 10 fields in 6 schemas missing in Swift (e.g. `PaneOut.group`, `NeedRecordOut.agent/node/post/thread`) |
| Hand-called REST | `API.swift` + hand `Codable` | 38 v1 paths; 33 of them have a generated op that isn't used (panes, layout, today, telemetry, jobs, config…) |
| Events | One wide `EventOut` (36 optional fields) | `type` is a free string; its 38 values live only in a description, and Swift matches all 38 by literal |
| Stream frames | Hand dicts (core), `[String: Any]` (Swift) | 12 `t` and their ops, in no schema |

The spec is refreshed by hand, "object by object" ([9c0ae465](https://github.com/pointman-ai/pointman/commit/9c0ae465ea3246f8ad110396055d9bf525851e33)). Nothing fails when it lags.

## 3. node ⇄ extensions (JSON-RPC over stdio)

| Direction | Methods | Count |
|---|---|---|
| node → ext, requests | initialize, shutdown, command.start, command.cancel, pane.open, pane.input, pane.control, session.prepare, session.ended, health.check, health.fix, credentials.sign_in, mcp.info, oauth.start, oauth.callback | 15 |
| node → ext, notifications | pane.context, pane.close, pane.viewers | 3 |
| ext → node, notifications | progress, output, done, failed, checkpoint, event, pane.set, pane.patch, pane.title, pane.closed, pane.frame, pane.audio | 12 |
| ext → node, requests | secret.get, secret.list, files.publish, files.put, files.list, files.get, agents.sessions, board.post, core.call, oauth.load, oauth.save, oauth.people | 12 |
| Spec only (call.md), node half on `boardsmith/voice-5` | pane.mic, pane.flush, pane.event | 3 |

- **Three implementations, no schema:** the Rust host (host.rs, mod.rs, panes.rs, mcp.rs: `Value` plus string `match`), the Python test host (`extensions/host.py`, 450 lines), and the Python SDK (`pointman_extension.py`). The SDK names 19 of the 42; extensions reach the rest through `method()`/`request()`/`notify()` by string.
- **Ghost method:** host.rs's header and the SDK both have `settings.changed`. The Rust node never sends it (it restarts the extension instead).
- **The manifest is parsed twice too:** `manifest.py` (954 lines) and `manifest.rs` (534).

## 4. Direct paths (terminals, video, call)

Core never sees these frames. It only relays where a path is (`direct: {port, addrs, iroh, relay}`).

| Message | Layout | Defined in |
|---|---|---|
| `hello {v, challenge}` | JSON, node first | direct.rs; TerminalDirect.swift |
| `term_attach` / `term_attached` | JSON, HMAC proofs (HKDF info `pointman-term-attach-v1`) | direct.rs; Swift |
| `video_attach` / `video_attached` | as term's, `/video`, `pointman-video-attach-v1` | direct.rs, video.rs; PaneVideo.swift |
| `call_attach` / `call_attached` | as video's, `/call`, ALPN `pointman/call/1` | call.md only on main |
| `term`, `term_ack`, `video_ctl`, `ping` | JSON on the path | terminals.rs, video.rs; Swift |
| Terminal sealed data | nonce = u32 BE dir (0/1) ‖ u64 BE seq | terminals.md |
| Video frame | nonce(12) ‖ ChaCha20-Poly1305 of `u64 captured_ms ‖ u64 seq ‖ u16 w ‖ u16 h ‖ …` ‖ tag(16); iroh: u32 BE length prefix | video.md |
| Sound / call frames | dir 2 node→app sound, 3 mic, 4 events JSON, 5 controls JSON | video.md, call.md |
| Device-signed payloads | `pointman-sig-v1\n` + sorted JSON: pane.open, pane.control, terminal.open, session.answer, permission.add, secret.reveal, device.join, device.leave | Swift signs; Rust and Python verify, each by hand |

- **Binary layouts don't fit JSON Schema or proto.** Keep them in the docs with known-answer vectors. Two exist: video.md's ([77287bd4](https://github.com/pointman-ai/pointman/commit/77287bd45c39308e74dabc1cb3676ea8540d5721)) and `tests/fixtures/approval_vector.json`.

## 5. Node socket and CLI

Typed in proto/pointman/node/v1/node_socket.proto (TYPES-10, package `pointman.node.v1`, not the API's): the 21 ops and
the 2 lines are messages, which the node and the CLI (one crate) both use as generated Rust types.

| Kind | Ops | Typed by |
|---|---|---|
| Call line | `{id, headers, body}` → `call` to `/mcp` | `SocketCallRequest`, `SocketCallAnswer` |
| Update line | `{id, update: {kinds, extensions}}` | `SocketUpdateRequest` (`update` is the stream's offer: `Struct` until stream.proto's is merged), `SocketCallAnswer` |
| Node | node.health, node.extensions, node.fix, node.gc | `SocketNodeHealthAnswer`, `SocketNodeExtensionsAnswer`, `SocketNodeFix*`, `SocketNodeGc*` |
| Sessions | session.list, .start, .stop, .status, .prompt, session.report, session.channel | `SocketSession*`, `SocketHandleRequest`, `SocketHookReport` |
| Agents | agent.move.check, agent.move, .status, .cancel, agent.restart, .status, .cancel | `SocketAgentMove*`, `SocketAgentRestart*` |
| Extensions | ext.call, ext.wait | `SocketExtCall*`, `SocketExtWait*` |
| Approvals | person.ask, person.call | `SocketPersonAsk*`, `SocketPersonCall*` |

Until the switch the socket's JSON is what it was (snake_case, every field of an answer written, 64-bit numbers as
numbers): node/src/socketwire.rs writes and reads the messages that way, and its tests hold every op's line to the
`json!` it replaced. At the switch the socket takes standard JSON and socketwire.rs goes.

## Field drift live today

As of TYPES-6 (step 3, `typesstream/step3`): what's fixed, and what's left, with where it's taken up.

| Where | Side A | Side B | Now |
|---|---|---|---|
| `term_ctl resize` | core took cols and rows 1–10,000 | node takes 1–1,000 cols, 1–500 rows | **Fixed:** core takes the node's bounds (terminals.MAX_COLS, MAX_ROWS), and stream.proto's Resize and Opened say them |
| `term_ctl` fields in `pointman attach` | node and core put fields beside `op` | attach (and Terminals.swift) also read `f[op][k]`, and attach `f.args[k]`, which nothing sends | Left: from the switch a typed frame has them under its op (`termCtl.resize.cols`), so the side reading goes |
| `command.created_at` | core sends it | node's `Incoming` dropped it | **Fixed:** Incoming and Command keep it (proto.rs); CommandFrame has it as a Timestamp |
| `settings.changed` | SDK handles it; host.rs documents it | node never sends it | TYPES-9 drops it (patchbay) |
| `hello`, `welcome` | one `t` each | two shapes each (node and app) | **Fixed in the types:** NodeHelloFrame and AppHelloFrame, NodeWelcomeFrame and AppWelcomeFrame. Today's wire tells them apart by an app's `kind: "app"` (hello) and `app` (welcome) |
| stream.md's frame table | 12 `t`s | 17 on the wire | **Fixed:** stream.md lists all 17 and points at stream.proto |
| Opening a terminal | core took 1–1,000 rows (`POST …/terminals`, CreateTerminal) | node takes 1–500 | **Fixed:** both take the node's 1–1,000 columns and 1–500 rows (v1's NewTerminal, terminals_service.proto) |
| `update` | stream.md: any field may be left out | the node always sends all three | The typed UpdateFrame is the whole offer, as the node sends it |
| An app's `call` | the node always sends `query`, `headers` and `body` (null) | the apps leave them out | Alike to core, which reads a missing one as empty; a typed CallFrame has them empty |
| Swift client | committed spec | live core: +21 ops, +27 schemas, +10 fields | TYPES-11 (loupe) |

## Drift fixes since 1 Oct (10)

| Commit | Sides | What disagreed |
|---|---|---|
| [34e071f4](https://github.com/pointman-ai/pointman/commit/34e071f40beab3f9d167e0b336b2cc6cd947a3fb) | CLI → node socket | `agents move` sent `mcp_servers: null`; node wanted a list ("invalid type: null, expected a sequence") |
| [05dcfbd8](https://github.com/pointman-ai/pointman/commit/05dcfbd848491527ec8bb5f75f16614f8fbd72bb) (+[02eb047a](https://github.com/pointman-ai/pointman/commit/02eb047af8b549094d84f238a41c6c0dc4aab084)) | core vs node, signed payloads | core took null, `True` and `1.0` for fields the node refused |
| [2c5e315e](https://github.com/pointman-ai/pointman/commit/2c5e315e3b441bda7d7d890251814c26a26d2e74) | core → apps | extension `kind` as a closed Swift enum: a new kind broke older apps' list |
| [08e1894c](https://github.com/pointman-ai/pointman/commit/08e1894c6e986b871574650f03fe3554c7c482b8) | core → node, MCP servers | each side was built against stand-ins; a shared fixture became the contract |
| [bacfef38](https://github.com/pointman-ai/pointman/commit/bacfef38af87e5654d3663eb7613ad575ed44642) | core → apps, sign-in | Swift client hand-patched (`machine` → `nodes`) before core's spec landed |
| [9c0ae465](https://github.com/pointman-ai/pointman/commit/9c0ae465ea3246f8ad110396055d9bf525851e33) | core → apps | `TerminalOut.command` added by hand, because the committed client lags |
| [7ee36350](https://github.com/pointman-ai/pointman/commit/7ee363509019cf33982dd20f7044723ab2e4a650) | core → apps, all JSON | core passed on NaN and numbers over 2^53 that Swift can't take |
| [99d65fdd](https://github.com/pointman-ai/pointman/commit/99d65fddf7524f5e41afba0e7c4cc3be516907b5) | node → apps, pane blocks | node checked only that `columns` is a list; apps crashed on none |
| [c1b0b2fc](https://github.com/pointman-ai/pointman/commit/c1b0b2fc329fda48163f082c359a5c8b89666149) | Python stand-in vs Rust node | JSON Patch `replace` on `/b/<id>` behaved differently |
| [dce9971d](https://github.com/pointman-ai/pointman/commit/dce9971dd6c3d27625ca3abbca8d1337b8960ff9) | core vs node, harness manifest | core's regexes accepted what the node's engine refuses |

Stopgaps in use: `tests/fixtures/{mcp_servers_contract,harness_manifest_refusals,approval_vector}.json`, each read by both sides' tests.

## Tooling check (no installs; docs read and one local run)

| Tool | Fits our toolchain? | Cost | Catch |
|---|---|---|---|
| pydantic → JSON Schema | Yes: pydantic 2.13.5 already emits it (`model_json_schema`, and FastAPI's OpenAPI) | None | Frames would need pydantic models first: today they're dicts |
| swift-openapi-generator 1.13.1 (ours) | **Yes, tried locally:** a spec with no paths and only frame schemas gave Codable structs and a `Frame` enum switched on `t` | Add frame schemas to `components`; same script | An unknown `t` throws (decode per frame, skip on error). `const` comes out as `OpenAPIValueContainer`, so use a one-value `enum`. Closed enums break older apps (2c5e315e): keep ops open strings |
| typify (JSON Schema → Rust serde) | Plausible: rustc 1.98 here, not in the cargo cache. Stable 0.8.0, 0.10.0-alpha.3 on 14 Oct, 32.8M downloads | A build-dep or `cargo typify` with committed output | Its README says it's "a work in progress", anyOf is "one of the weaker areas", and bounds aren't enforced. Tagged unions by `const` weren't covered in what I read: test it on our frames first |
| protobuf + buf | Not installed (no protoc, no buf). Needs prost + pbjson (Rust), protobuf (Python), swift-protobuf | New toolchain on 3 sides plus a Go binary | **ProtoJSON changes our wire:** int64 becomes a string (`id`, `seq`), keys go lowerCamelCase unless the preserve option is set, `Struct` numbers are doubles, and parsers reject unknown fields by default. It also doesn't feed FastAPI's OpenAPI |

## Not checked

- I didn't run any test suite or build. Counts come from grep and from core's spec built in-process; the 123 path strings include a few prefixes.
- Call panes' node half (`origin/boardsmith/voice-5`) and the apps' half aren't on main, so family 4's call rows are from call.md.
- Extensions in other repos (resolve, cam, voice) weren't read, so I don't know which of the 42 methods each one uses.
- I didn't check whether typify handles pydantic's discriminated-union output; that needs a trial.
