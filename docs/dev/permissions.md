# Permission rules in ~/.claude/settings.json (MB-335, MB-336)

James, thread 4841 [5103]/[5105]/[5113]: agents keep needing Claude Code permission rules, and asking a
person to edit settings by hand doesn't scale. So: `pointman permissions add | remove` (and the API's
`permissions create`, which asks without waiting), reachable from MCP, writing the node user's own `~/.claude/settings.json` (not a repo's). Only `add` needs a
device-key signature.

Every verb names its list, allow or deny or one of the others (James, [5142]), and the apps can see
what's there on each machine.

These go in the machine's settings file, so every Claude Code session of that user on that machine has them,
including `autoMode` rules, which Claude Code reads only from there. Since MB-722 (James, 649 [27159]: "ask once
and that permission is given to agents on that node") it's the only place an agent's `create_permission`
asks for: without a `list`, `permissions.allow` for a Claude Code rule, `autoMode.allow` for one in words. The
per-agent rules of before, on the agent's registry entry and into its runs' `--allowedTools` (agents-mcp.md §13),
are only set by people now.

## The flow

1. **Request** (no signature, changes nothing). An agent calls `create_permission(rule, why,
   channel, list)` over MCP, or anyone runs `pointman permissions create <rule> --list <list> --why … --channel N`.
   Core posts a card in the channel: the exact rule, the list, the machine, the file, who asked and why.
2. **Approve** (signed). An owner taps Approve on the card, in an app paired as a device. The app signs
   `permission.add` with its device key (behind Touch ID or Face ID, as for terminals). Core checks it, as
   it does a terminal's open, then queues a `permission.add` job to that machine's node with the signature
   unchanged. **Not now** declines it, unsigned.
3. **Add** (the node). The node checks the signature against the devices pinned on that machine, writes
   the rule, and answers the job. Core marks the card and replies in the thread, mentioning whoever asked,
   so an agent wakes and carries on. The rule applies from each agent's next run there; an agent that asked for
   its own machine's starts again with it at once (waking.renew).
4. **Remove** (no signature, at the machine). `pointman permissions remove <list> <rule>` only takes rules
   **out of** lists that allow (`permissions.allow`, `autoMode.allow`, `autoMode.environment`). Removing a deny
   or ask rule loosens things, so it's refused: ask James.

5. **List** (no signature, read only). `GET …/machines/{machine}/permissions` asks that machine's node for
   its five lists (a `permission.list` job), and nothing else from the file: its `env` can hold secrets.

`pointman permissions add <list> <rule> --why … --channel N` is `request` followed by waiting until the node has
added it (or the card is declined): there's no unsigned way in.

## What's signed

The same envelope as terminals (terminals-signing.md §3): `signed: {device, payload, signature}`, ECDSA
P-256 over `"pointman-sig-v1\n" + payload`, where payload is JSON with sorted keys and no spaces:

```json
{"file":"~/.claude/settings.json","list":"permissions.allow","machine":"mac-m4","nonce":"<32 hex>","op":"permission.add","request":"perm_12","rule":"Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)","ts":1760000000,"ws":"ws_1"}
```

- `request`, `rule`, `list`, `machine` and `file` are copied from the card (`permission` on the post).
- `ts` is unix seconds, within 60 s of core's clock when you approve. The node takes it up to a day old,
  since core keeps an approval for a machine whose node is away (below); `nonce` is 16 random bytes as hex.
- `file` is always `~/.claude/settings.json` for now. A node refuses any other.

## Lists

In the CLI a list is typed `allow`, `ask` or `deny` (short for `permissions.…`), or `autoMode.allow`,
`autoMode.environment`. On the wire and in the signature it's always the full name.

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
- `POST /v1/workspaces/{ws}/permissions` `{rule, list, why, thread, machine?}` (`requestPermission`):
  the card. `list` is required. An agent's machine is where it runs (as `create_permission` finds it); the CLI names its own.
- `GET /v1/workspaces/{ws}/permissions/{id}` (`getPermission`): the card's `Permission` as it is now.
- `GET /v1/workspaces/{ws}/machines/{machine}/permissions` (`listPermissions`, schema `PermissionLists`):
  `{machine, file, lists: {<each of the five>: [rules]}}`, from a `permission.list` job waited on up to
  10 s (502 with the node's message when it fails, 504 when it doesn't answer, 409 when the node isn't on
  the stream taking it). Anyone in the workspace but guests and nodes; agents through MCP too,
  `list_permission_rules(machine)`.
- `POST /v1/workspaces/{ws}/permissions/{id}/approve` `{signed}` (`approvePermission`): owners only, through a paired device's
  app (as terminals: B2). The signature is required. Checked with `devices.check` against the payload
  above. 409 unless it's open. Queues the job with params `{request, rule, list, file, thread, handle, signed}`;
  audited. A machine whose node is away gets it once its node is back on the stream taking `permission.add`,
  as any job, and the card says `approved` till then (James, thread 1018 [13734]: an Approve that met an
  offline mac-m4 used to be refused, which looked like nothing happening).
- `POST /v1/workspaces/{ws}/permissions/{id}/decline` (`declinePermission`): owners only; audited.
  Approve and decline both answer with the `Permission`.
- **Events:** `permission.updated` `{post, permission}` on every change of state, as `question.updated`.
- **The job's end:** `done` makes it `added`, `failed` makes it `failed` with the node's message; either
  way a reply in the thread mentions whoever asked.
- **MCP:** `create_permission(rule, why, thread, list, machine)`. With a `list`, it's this flow; without
  one, the per-agent grant as before. `list_permission_rules(machine)` reads a machine's lists.

## Node (`permission.add`, `permission.list`)

The node does it only when all of these hold:

1. The node takes the kind (`--kinds …,permission.add`; install scripts' `--with-terminals` adds it), and
   node-allow.toml doesn't say `permission_grants = false`.
2. `signed::verify_queued` with op `permission.add`: a device pinned here, the signature, this machine and
   workspace, `ts` at most a day old (`QUEUED_FOR`: core may have kept it while the node was away) and at
   most 60 s ahead, a nonce not seen in 10 minutes.
3. The payload's `request`, `rule`, `list` and `file` are the job's, `file` is `~/.claude/settings.json`,
   and `list` is one of the five.
4. The request hasn't been added before (kept on disk, so a restart doesn't forget).

It writes atomically (a temp file renamed over, through a symlink, keeping the file's mode), keeps every
other key and their order, and refuses a file that isn't JSON. Each add and remove is appended to
`~/.local/state/message-board/permissions.log` (time, op, rule, list, request, device or who ran it).

`permission.list` needs no signature: it answers `{machine, file, lists}` with all five lists, and never
any other key of the file.

## CLI

| Verb | Does |
|---|---|
| `pointman permissions create <rule> --list <list> --why … --channel N` (the API's) | posts the card; changes nothing |
| `pointman permissions add <list> <rule> --why … --channel N [--wait S]` | posts the card, then waits until it's added, declined or failed |
| `pointman permissions remove <list> <rule> [--channel N]` | takes it out, allow lists only; says so in the channel |
| `pointman permission-rules list --machine M` (the API's) | the rules in each list on a machine, which its node reads |
