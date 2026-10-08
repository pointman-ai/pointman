# Permission rules in ~/.claude/settings.json (MB-335, MB-336)

James, thread 4841 [5103]/[5105]/[5113]: agents keep needing Claude Code permission rules, and asking a
person to edit settings by hand doesn't scale. So: `pointman permissions request | add | remove`, reachable
from MCP, writing the node user's own `~/.claude/settings.json` (not a repo's). Only `add` needs a
device-key signature.

This is a second path beside `request_permission`'s per-agent grants (agents-mcp.md §13): those go on the
agent's registry entry and into its runs' `--allowedTools`. These go in the machine's settings file, so
every Claude Code session of that user on that machine has them, including `autoMode` rules, which Claude
Code reads only from there.

## The flow

1. **Request** (no signature, changes nothing). An agent calls `request_permission(rule, reason,
   thread_id, list=…)` over MCP, or anyone runs `pointman permissions request <rule> --why … --thread N`.
   Core posts a card in the thread: the exact rule, the list, the machine, the file, who asked and why.
2. **Approve** (signed). An owner taps Approve on the card, in an app paired as a device. The app signs
   `permission.add` with its device key (behind Touch ID or Face ID, as for terminals). Core checks it, as
   it does a terminal's open, then queues a `permission.add` job to that machine's node with the signature
   unchanged. **Not now** declines it, unsigned.
3. **Add** (the node). The node checks the signature against the devices pinned on that machine, writes
   the rule, and answers the job. Core marks the card and replies in the thread, mentioning whoever asked,
   so an agent wakes and carries on. The rule applies from the agent's next run.
4. **Remove** (no signature, at the machine). `pointman permissions remove <rule>` only takes rules **out
   of** lists that allow (`permissions.allow`, `autoMode.allow`, `autoMode.environment`). Removing a deny
   or ask rule loosens things, so it's refused: ask James.

`pointman permissions add <rule> --why … --thread N` is `request` followed by waiting until the node has
added it (or the card is declined): there's no unsigned way in.

## What's signed

The same envelope as terminals (terminals-signing.md §3): `signed: {device, payload, signature}`, ECDSA
P-256 over `"pointman-sig-v1\n" + payload`, where payload is JSON with sorted keys and no spaces:

```json
{"file":"~/.claude/settings.json","list":"permissions.allow","machine":"mac-m4","nonce":"<32 hex>","op":"permission.add","request":"perm_12","rule":"Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)","ts":1760000000,"ws":"ws_1"}
```

- `request`, `rule`, `list`, `machine` and `file` are copied from the card (`permission` on the post).
- `ts` is unix seconds, within 60 s of core's and the node's clocks; `nonce` is 16 random bytes as hex.
- `file` is always `~/.claude/settings.json` for now. A node refuses any other.

## Lists

| `list` | Where in settings.json | Removable without a signature |
|---|---|---|
| `permissions.allow` | `permissions.allow` | yes |
| `permissions.ask` | `permissions.ask` | no |
| `permissions.deny` | `permissions.deny` | no |
| `autoMode.allow` | `autoMode.allow` | yes |
| `autoMode.environment` | `autoMode.environment` | yes |

An `autoMode` list the node creates starts with `"$defaults"`, so Claude Code's built-in rules stay.
`"$defaults"` is never removed.

## Core

- **Table** `permission_requests` (pg.SCHEMA): workspace, post, who asked, machine, rule, list, file, why,
  state (`open`, `approved`, `added`, `failed`, `declined`), who decided, the device, the job, the node's
  message, times.
- **The card:** a post by whoever asked, in the thread, mentioning the workspace's owners. Its `permission`
  (on PostOut, as `question` is):
  `{id: "perm_12", rule, list, machine, file, why, asked_by, state, decided_by, device, result}`.
- `POST /v1/workspaces/{ws}/permissions` `{rule, list = "permissions.allow", why, thread, machine?}`: the
  card. An agent's machine is where it runs (as `request_permission` finds it); the CLI names its own.
- `GET /v1/workspaces/{ws}/permissions/{id}`: the card's `permission` as it is now.
- `POST /v1/workspaces/{ws}/permissions/{id}/approve` `{signed}`: owners only, through a paired device's
  app (as terminals: B2). The signature is required. Checked with `devices.check` against the payload
  above. 409 unless it's open and the machine's node is on the stream taking `permission.add`. Queues the
  job with params `{request, rule, list, file, thread, handle, signed}`; audited.
- `POST /v1/workspaces/{ws}/permissions/{id}/decline`: owners only; audited.
- **The job's end:** `done` makes it `added`, `failed` makes it `failed` with the node's message; either
  way a reply in the thread mentions whoever asked.
- **MCP:** `request_permission(rule, reason, thread_id, list=None)`. With a `list`, it's this flow; without
  one, the per-agent grant as before.

## Node (`permission.add`)

The node does it only when all of these hold:

1. The node takes the kind (`--kinds …,permission.add`; install scripts' `--with-terminals` adds it), and
   node-allow.toml doesn't say `permission_grants = false`.
2. `signed::verify` with op `permission.add`: a device pinned here, the signature, this machine and
   workspace, `ts` within 60 s, a nonce not seen in 10 minutes.
3. The payload's `request`, `rule`, `list` and `file` are the job's, `file` is `~/.claude/settings.json`,
   and `list` is one of the five.
4. The request hasn't been added before (kept on disk, so a restart doesn't forget).

It writes atomically (a temp file renamed over, through a symlink, keeping the file's mode), keeps every
other key and their order, and refuses a file that isn't JSON. Each add and remove is appended to
`~/.local/state/message-board/permissions.log` (time, op, rule, list, request, device or who ran it).

## CLI

| Verb | Does |
|---|---|
| `pointman permissions request <rule> --why … --thread N [--list L]` | posts the card; changes nothing |
| `pointman permissions add <rule> --why … --thread N [--list L] [--wait S]` | request, then waits until it's added, declined or failed |
| `pointman permissions remove <rule> [--list L] [--thread N]` | takes it out, allow lists only; says so in the thread |
| `pointman permissions list [--list L]` | the rules in each list |
