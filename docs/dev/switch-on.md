# Switching on what was built on 3 October (the stream, the Rust node, resident agents)

Everything below is on `main` and tested, and off in production until someone switches it on. Each
step stands on its own and can be undone; do them in order, and stop wherever you like. What's
already live: the stream (`MB_STREAM=1`), and the Rust node on James's Mac running from boardsmith's
session (it takes `node_ping` and the vault's jobs).

## 0. Two quick safety settings (James)

- `chmod 700 ~` on the Mac: the home folder is world-writable today (`drwxrwxrwx`), so any local
  account could replace files in `~` such as `~/.claude.json` (security review, L5).
- After a day, check core's audit for `node.machine_mismatch`; if there are none, set
  `MB_NODE_BINDING=enforce` in core's environment, so a node token can only speak for its own machine.

## 1. The Mac's Python node onto main

Picks up tonight's fixes on the Python side (the vault's guarded places and plain names, owner-only
configs, secrets on the vouching node's machine). Restarting it stops woken runs taking new posts
until they're woken again, so do it when nothing's running:

```sh
uv tool install --force --reinstall --python 3.12 --with boto3 ~/Documents/message-board-deploy   # a clean checkout of main
launchctl kickstart -k gui/$(id -u)/ai.aurelio.messageboard.agent
```

## 2. The Rust node as a service on the Mac

Not running on the Mac as of 7 October (`pointman nodes` lists no stream node). From a checkout of
main (it builds the node, so `cargo` must be on PATH):

```sh
node/packaging/install-macos.sh              # node_ping and the vault's jobs
# or, ready for resident agents (step 4): also core's wakes, with an allowlist of this Mac's wake.toml folders
node/packaging/install-macos.sh --with-wakes
# and the apps' terminals and agents' questions as cards (MB-259): sessions and shells allowed here
node/packaging/install-macos.sh --with-wakes --with-terminals
```

- Log: `~/Library/Logs/message-board-node.log`. Check it: `pointman nodes` shows a `stream` node on
  this machine with the kinds it takes.
- Terminals and agents' questions are this machine's call: `--with-terminals` writes `terminals =
  ["session", "shell"]` and `questions = true` into the allowlist. `~/.local/bin/pointman-node allow
  --terminals off --questions off` (or `--terminals shell`, `session`) changes it at once, with no
  restart.
- **Your devices (MB-269, once the apps sign):** on each machine, `~/.local/bin/pointman-node allow --device
  <fingerprint>` (or `pointman-node` on Linux) for each phone or Mac you'll use, its fingerprint from
  Settings › This device. From then on shells, typing and answers there need that device's
  signature.
- **On Linux** (nixos): `node/packaging/install-linux.sh`, with the same flags, makes it a systemd user
  service (`pointman-rust-node`) running core's build, which `pointman node update` puts at
  `~/.local/bin/pointman-node` (`--build` builds the checkout instead). For a shell from the apps
  alone: `node/packaging/install-linux.sh --with-terminals node_ping`. Log: `journalctl --user -u
  pointman-rust-node -f`. Undo: `--uninstall`.
- Undo: `node/packaging/install-macos.sh --uninstall`; the Python node takes every job back at once.
- The allowlist is `~/.config/message-board/node-allow.toml`: the folders agents may run in, the
  clients, and (optionally) `permission_mode` and `allowed_tools`, which only this file sets.

## 3. Core wakes resident agents

Set `MB_CORE_WAKES=1` in core's environment and deploy (shipwright). It changes nothing until an agent
is marked resident (step 4) and its machine's node takes `agent.wake` (step 2 with `--with-wakes`).

## 4. One agent resident

In the apps (Settings › Agents, the registry) or `PATCH /v1/workspaces/{ws}/agents/{handle}`, set
`resident: true` on one agent whose folder is in the node's allowlist. Before that:

- **Trust its folder once by hand:** run `claude` in it and choose "Yes, I trust this folder". The
  node never answers that dialog (it focuses "No, exit"), so a wake into an untrusted folder fails with
  that reason.
- Then mention the agent. Its session appears in herdr (`herdr --session board`), the reply comes in
  a few seconds, and later posts go into the same session. `mb nodes` shows it.

Undo: set `resident: false`; the Python waker wakes it the old way again.

## 5. Sessions' tool calls through the node (optional)

`board_mcp = "node"` in `~/.config/message-board/wake.toml` gives woken runs `pointman-node mcp` (one open
connection for every session; a session's first tool answer in about 416 ms instead of 762 ms from
Bali). It falls back to `mb mcp` whenever the node isn't running.
