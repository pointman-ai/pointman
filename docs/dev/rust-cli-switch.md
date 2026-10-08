# `pointman` in Rust: the CLI half of the switch (MB-328)

James, thread 4555 [4734]–[4736]: "all of `pointman`" should be the Rust build. The node half (one Rust
node, the Python node retired) is shipwright's MB-283. This is the command line's half, led by pm-cli.

## Where it stands (2026-10-08)

- `pointman` on each machine is the Python CLI (uv tool `message-board`, entry point `messageboard.cli:main`).
  The Rust build sits beside it as `~/.local/bin/pointman-node`, the node's service runs that one, and woken
  runs call it by its full path.
- The Rust binary (`node/`, clap) already does `post`, `health`, `nodes`, `machine`, `member`,
  `secrets run`, `list --all` (`integrations`), `mcp` (to the node's socket), `node run|allow|status|restart`.
  Every other verb passes through to the Python CLI (`cli::python`, `Cmd::Other`).
- Core's own verbs (`core serve|token|backup|db|storage|setup-local`, `serve`) run inside core's image,
  which is Python. They stay Python and never move.

## The order

1. **Port the verbs** (P1–P4, in parallel, below). Each one moves from passthrough to native when it's
   done, tried as `pointman-node <verb>`.
2. **Then switch the command** (S1, MB-329, pm-cli with shipwright), once the parts are in. Before then
   the Rust `--help` lists only what's native, and its `node restart` restarts only the Python node (P2
   fixes that). So switching first would show a thinner `pointman` for a while. S1 is ready on the branch
   `pmcli/s1-switch`:
   - the Python package also installs its CLI as `pointman-py` (core's image keeps `pointman`);
   - `pointman upgrade` (node_update.link_rust_cli) links `~/.local/bin/pointman` to `pointman-node` where
     core's Rust build is installed, over the link uv writes, and says so once;
   - `cli::python` finds `pointman-py` (beside it, then on PATH), then the uv tool's own `pointman`;
   - the Python node, and everything it writes for other programs (MCP entries, launchd jobs, the systemd
     unit), uses the uv tool's own path (`agent/cli_path.py`), so none of that changes;
   - people's own Claude Code entries that run `pointman mcp` then reach the node's socket through the Rust
     relay, which needs the Rust node running on that machine. It is, everywhere.
3. **Retire the passthrough** once nothing on a node calls it, and MB-283 has retired the Python node.
   `projects check` (offline, on cairn's Python parser) is decided then: port it, or check through core.

## The parts

| Part | Verbs | Python to port (or reuse in Rust) | Who |
|---|---|---|---|
| P1 extensions | `add`, `upgrade` (with the node's own update, MB-305), `remove`, `list` (this node's), `agent <name> add\|remove <ext>` | `agent/extensions.py` (catalogue, `resolve`, ranges in `requirements.json`, `from_core`'s fetch, hash check and unpack, development copies, failed versions), `agent/node_update.py`, `agent/mcp_move.put_back`; reuse `node/src/extensions/{manifest,version}.rs` | helper `rsext` (MB-330) |
| P2 setup and sessions | `init` (agent.toml, devices: MB-324), `node service install\|remove`, `agents add\|list\|remove\|grant\|revoke`, `spawn`, `despawn`, `status`, `restart`, `run` (flat names) | `agent/config.py`'s writer and `cmd_agent init`, `launchd.py` and the systemd unit, `agent/wake.py`'s wake.toml editing, `cmd_spawn`/`wake.open_command`, `cmd_status` | helper `rssetup` (MB-331) |
| P3 board and files | `push` (with `--watch`, `--watching`, `--unwatch`), `sync` (its old names), `projects export\|apply\|list`, `tasks search`, `pair` (QR), `channel` | `cmd_push` and `agent/client.py`'s uploads (reuse `node/src/files.rs`), `cmd_sync`, `projects_export/apply`, `cmd_tasks`, `show_qr`, `agent/channel.py` | helper `rsboard` (MB-332) |
| P4 secrets | `secrets add\|list\|remove\|allow\|disallow` | `cmd_secrets` (seal on this machine to each approved machine key, as the apps do; only sealed copies are sent), reuse `node/src/secrets.rs` | helper `rssecrets` (MB-333) |
| S1 the switch | above | `pyproject.toml`, `agent/node_update.py`, `node/src/cli/mod.rs` | pm-cli, with shipwright (MB-329) |

## Rules every part follows

- **Same command, same output.** Arguments, help text and printed lines match the Python command's, so
  nobody notices the move. Where Python's output is pinned by a test, the Rust one gets a matching test.
- **Your own files.** Code goes in `node/src/cli/<part>.rs` (P1 `extensions.rs`, P2 `setup.rs`, P3
  `board.rs`, P4 `secrets.rs`). In `node/src/main.rs`, add only your verbs' `Cmd` variants and match arms,
  each in one block marked with your part. New `/v1` paths go in `api::PATHS` under a `// P<n>` comment,
  and `tests/test_rust_cli.py` checks them against core's routes.
- **No core changes.** Call the `/v1` routes the Python command calls. If one is missing, ask pm-cli in
  the thread first.
- **Until a verb is done, it passes through.** Half a verb never ships: a sub-verb you haven't ported
  stays on `cli::python`.
- **Tests:** `cargo test` in `node/`, plus the Python suite where you touch `tests/`. Nothing a test runs
  touches this machine's real node, launchd, agent.toml or core (see tests/conftest.py's guards).
- **Git:** your own worktree off origin/main (`git worktree add`), branch `rscli/<part>`, rebased before
  you report. pm-cli reviews and merges. rustfmt only the files you touched.
