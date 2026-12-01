# The Rust core

Core's `/v1` calls are moving to Rust one call at a time. `crates/pointman-core` answers them beside the Python core,
on the same Postgres, and Caddy chooses the core for each call. Python stays the whole of core until a call moves,
and any call can move back.

| Part | How |
|---|---|
| Server | axum 0.8 on tokio; the binary is `pointman-core-rs` |
| Database | tokio-postgres with a deadpool pool (8 by default, `MB_DATABASE_POOL`) on `MB_DATABASE_URL`, direct like Python's |
| Paths | each call's door from the protos (`pointman_client::doors`), the same as Python's `typed/doors.py` |
| JSON | protobuf's standard JSON through `pointman-types`, whole numbers as integers (Python's `jsonout.as_json`) |
| Sign-in | the `tokens` table by the token's sha256, the same rate limits and refusals (`server/v1/common.py` `caller`) |
| Callers | `options.proto`'s `callers` against the token's kind, as `typed/routes.py` checks them |
| References | every named Ref in an answer gets both halves (`typed/refs.py` `fill`) |
| Errors | `{"error": {code, message, …}}` with Python's status and code |
| Writes | one transaction that takes Python's writer lock first, with its `FOR UPDATE` reads and audit rows; rows' JSON as Python's `json.dumps` writes it (`py.rs`) |
| Themes | checked by `crates/pointman-themes`, the node's checks too, against `themes/schema.toml` |
| Schema | Python's: Rust changes none. At start it checks the tables and columns its calls use, and refuses to start without them |
| Which core | every answer carries `x-pointman-core: rust` (Python's: `python`) |

## Running it

```
pointman-core-rs --database-url "$MB_DATABASE_URL" --listen 127.0.0.1:8788 --themes ./themes
```

`--themes` is the built-in themes' folder, with their schema.toml (./themes unless given): it refuses to start
without it. Its first line on stdout is `listening http://<address>`. `GET /v1/_core/calls` lists the calls it answers, by their
full method names; it stops on SIGTERM.

## Adding a call

1. Write it in its service's module, reading and writing the tables as Python does. A write takes Python's writer
   lock (`pg_advisory_xact_lock(0x6D62)`) first in its transaction.
2. Add it to `CALLS` in `lib.rs`, and its tables and columns to `SCHEMA`.
3. Run its Python tests against Rust (`MB_TEST_CORE=rust`), and compare both cores' answers for the cases the tests
   don't cover.
4. Add it to `deploy/caddy/rust-calls` in its own commit; that commit is what moves it.

## Not the same yet

- Which nodes are on the stream, and the harnesses each has, are in Python's memory; Python copies them to
  `node_streams` (server/node_streams.py) for Rust, each row under its core's id (`MB_CORE_ID`). A cell provisioned
  before that id existed keeps its hostname as its id, so its old rows stay until it's provisioned again: clear them
  (`DELETE FROM node_streams WHERE core <> 'core-<cell>'`) before any of that cell's calls go to Rust.

- A request that doesn't parse gets Python's status and code, in buffa's words rather than protobuf-python's.
- A theme that isn't TOML gets the same line, in toml_edit's words rather than tomllib's.
- A settings change's keys are kept in the order sent; Python's come out of a protobuf map in its own order.
- Each core keeps its own rate limits, so a call Rust answers gets its own bucket beside Python's.
- MCP tools, slash commands and calls over the node's websocket run Python's code inside its process: they stay
  Python's until the tool server moves.
