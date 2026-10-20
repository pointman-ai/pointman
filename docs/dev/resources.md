# What agents use: measuring, garbage collection and limits

James, thread 6216 [7231]: each agent gets limited resources, and what it leaves behind is collected. He
picked the order in [7324]: **measure first, then garbage collection, then limits**, so the limits are set
from real numbers.

What mac-m4 showed on 10 October (6216 [7234], [7720]):

- **Disk** ran out first: 4 GB free of 1.8 TB. Agents' build folders in /private/tmp were 215 GB (125 GB
  untouched for a day), simulators 86 GB in 35 devices (one set per iOS agent), and Claude Code's scratch
  folders 76 GB.
- **Memory** wasn't tight (79% free). By footprint, the four booted simulators held 21 GB, the Claude Code
  sessions 7 GB, Docker 6 GB, and 198 leftover test Postgres processes 2.4 GB. One session's Node.js
  process alone held 7.9 GB.

## 1. Measuring (built)

Each node reports, with the Claude Code sessions it already sends (`/v1/node/agent/sessions`), what each
one uses (`node/src/footprint.rs`):

| Field | What |
|---|---|
| `handle` | which of the node's agents the session is (the waker's map), when it's one |
| `ram_mb` | its processes' memory, as Activity Monitor counts it: macOS's footprint, Linux's PSS (else RSS) |
| `procs` | how many processes |
| `top` | its three biggest, by name, in MB |
| `scratch_mb` | its scratch folder, `/tmp/claude-<uid>/<project>/<session id>`; `scratch_partial` past 2M entries |

- **Its processes:** the session's own (the pid in Claude Code's registry) and everything under it, plus
  any process working in its scratch folder, with everything under that. A test database left behind when
  its shell went now has launchd or init as its parent, but it keeps its working folder, so it still counts.
  A session started inside another's tree (a `claude -p` it ran) keeps its own processes.
- **When:** memory with each report (once a minute, or on a change), about 0.25 s for 42 sessions on
  mac-m4; the scratch folders in the background, each at most every 15 minutes, never following a link or
  leaving its disk.
- **Only this user's processes** are read, and only their names, sizes, parents and working folders. Never
  their arguments or environment, which can hold tokens.

Core keeps the numbers with the session (`machine_sessions`) and lists them on each node in `GET
…/nodes` as `usage`, the most memory first: `who` (the agent, or the session's name), `ram_mb`, `procs`,
`top`, `scratch_mb`. They don't change a node's fingerprint, so they make no `node.updated` events.

**In the apps:** the Machines page (Mac, iPhone and iPad) shows each machine's `usage` under it, from its
online nodes (`MachineUsageRows`, Support/Nodes.swift): the total, then a row per session, the most memory first, with its
processes, its three biggest and its scratch folder ("4.2 GB+" when partial); the first five, then "Show all".
It moves as the page refreshes, since usage makes no events. **Next:** an agent's page shows its own.

## 2. Garbage collection (on)

`node/src/gc.rs`: 5 minutes after it starts and every 6 hours, the node works out what agents left behind,
checks each thing again just before, and stops or removes it. It logs each one with why (`gc: removed …`,
`gc: stopped …`) and a total. It reported only, for a day first: on mac-m4 on 12 October that was 7 test
Postgres servers left by sessions that had ended, and 153 folders (21.1 GB), the biggest an 8.4 GB Rust build.
What it collects:

- a gone session's processes, under launchd or init and working in its scratch folder (gone: not open, and
  not one of the node's agents', whose sessions resume with the same id): TERM, then KILL after 10 s, and
  only while it's still that process (same pid, name and parent);
- a gone session's scratch folder, untouched for 3 days;
- build output (`CACHEDIR.TAG`: Cargo's `target`, uv's `.venv`; and Xcode's DerivedData, by its info.plist
  beside `Build/Intermediates.noindex`) untouched for a day, unless a process works in it: in the scratch
  folders, /tmp, agents' git worktrees and the `.noindex` folders beside them (James, thread 4555 [10025]:
  on 14 October those held about 130 GB, and mac-m4's disk ran out). Agents' worktrees are the linked
  worktrees of the git repositories agents run in: wake.toml's agents' folders, the open sessions' and
  `~/agents` (there's no list of folders since James, thread 649 [12181]). A repository's own checkout is
  never one, so its builds stay;
- build folders right beside those worktrees (a `CARGO_TARGET_DIR` such as `~/Documents/mb-nodemove-target2`,
  or a `.noindex` folder that is Xcode's DerivedData itself): untouched for a day, or for 2 hours when the
  folder's name has a despawned agent's handle in it as a whole word (MB-408: on 20 October these were 29 of
  the 32 GB cleared by hand). A build's own folder is its worktree, not its target, so only how long it's been
  untouched guards one in use;
- **a despawned agent's worktree** (MB-408). Whose it is: its branch's first part (`relayguard/guards` is
  @relayguard's), or else its folder's name (`mb-<handle>`). It goes only when all of these hold: that agent is
  despawned, and neither name is a live agent's; `git status --porcelain` is empty (untracked files count as
  work); its HEAD is on a remote branch (`git branch -r --contains HEAD`); it's untouched for 2 hours, its files
  and its git folder (a commit, a checkout); it isn't locked; and no process works in it. It goes with `git
  worktree remove`, never forced, then `git worktree prune`; its branch stays. Otherwise it stays and is listed
  as kept, saying why (uncommitted work, unpushed commits, in use, touched lately);
- **a despawned agent's simulators** (macOS): shut down, with its handle as a whole word in their name, and not
  a live agent's too (`xcrun simctl delete <udid>`). A word of the device's own type doesn't count, so an agent
  called `pro` isn't every iPhone 17 Pro;
- **uv's cache:** `uv cache prune` once a run, with the node's own uv (uv.rs), waiting at most 10 minutes for
  other uv processes to be done with it.

Who's live and who's despawned is core's to say: `GET /v1/node/agents?machine=` (with the node's token, for its
own machine's workspace) answers `{"live": [handles], "despawned": [{"handle", "at"}]}`. The node's own agents
(wake.toml's, its token files, its sessions') count as live whatever it says. While core can't say, nothing goes
for being a despawned agent's.

A folder goes only while it's a real one (never a link) inside one of those places, and never one of them
itself; build output only while it's still build output. Each thing is checked again just before it goes: a
worktree against everything that let it go, a simulator that it's still that one and shut down. Never
anything in `~/Library/Containers` (said from the path alone: a look there can hang on macOS's privacy checks),
a repository's own checkout, a live agent's worktree, or people's files: only build output, worktrees and
scratch folders.

**`pointman gc [--dry-run]`** runs it now, through the node's socket (`node.gc`): with `--dry-run` it says
what it would collect per kind (builds, worktrees, simulators, sessions' scratch, processes), how many and
their size, then each with why, the worktrees it keeps among them, and changes nothing:

```
Would collect 12.0 GB in all:
  1 build folder(s), 9.0 GB
  1 worktree(s), 1.0 GB, and 1 kept
  1 simulator(s), 2.0 GB
Builds:
  remove /Users/j/Documents/mb-nodemove-target2 (9.0 GB): build output of @nodemove's, despawned, untouched 2 h
Worktrees:
  remove /Users/j/Documents/mb-helper (1.0 GB): @helper's, despawned: committed and pushed, untouched 2 h
  keep /Users/j/Documents/mb-dirty: @dirty's, despawned, but uncommitted work
Simulators:
  delete helper iPhone 17 Pro (651D…, 2.0 GB): @helper's, despawned, shut down
Then `uv cache prune`.
Dry run: nothing changed.
```

Still to come:

- **An agent is despawned:** its processes stop (TERM, then KILL after 10 s), and its scratch folder goes to
  a trash folder that's emptied after a day.
- **A session's leftover processes:** a process attributed to a session that has gone, or one with no
  terminal whose parent is launchd or init and that has used no CPU for an hour, is stopped. An agent can
  keep one for longer (`pointman keep <pid> 2h`).
- **Simulators** not booted for a day are erased (they keep their names), and booted ones with no
  `xcodebuild` or `simctl` using them for 30 minutes are shut down.
- **Disk low** (under 10% or 50 GB free): the oldest build output goes first, then caches untouched for a
  week (Hugging Face models, uv's), until it's back over. The node says what it removed, in its log and on
  the board.

## 3. Limits (after)

Set from what step 1 shows, per agent:

- **Linux:** each session in a systemd scope with `MemoryMax`, so the kernel holds it there.
- **macOS has no cgroups:** the node watches each session's footprint. Over a soft limit the agent is told
  in its prompt; over the hard one its biggest child process (never the session itself) is stopped.
- **Disk:** a quota on its scratch folder: told at 80%, no new runs over 100% until it's cleared.
