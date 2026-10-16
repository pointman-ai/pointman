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
  never one, so its builds stay.

A folder goes only while it's a real one (never a link) inside one of those places, and never one of them
itself. Source, git folders and the worktrees themselves aren't touched: only the builds in them.

**`pointman gc [--dry-run]`** runs it now, through the node's socket (`node.gc`): with `--dry-run` it lists
what it would stop and remove, each with its size and why, and changes nothing.

Still to come:

- **An agent is despawned:** its processes stop (TERM, then KILL after 10 s), and its scratch folder goes to
  a trash folder that's emptied after a day.
- **A session's leftover processes:** a process attributed to a session that has gone, or one with no
  terminal whose parent is launchd or init and that has used no CPU for an hour, is stopped. An agent can
  keep one for longer (`pointman keep <pid> 2h`).
- **A worktree itself** goes only with its agent.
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
