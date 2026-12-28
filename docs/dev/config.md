# Settings

James, thread 4841 ([5609], [5610], picked [5626]); epic MB-364.

One hierarchy of dotted keys, in a file per scope under `~/.config/pointman/`:

```
node.toml                     each machine's: node.keep_awake.* (MB-577, MB-781), node.disk_warn_gb and node.disk_fail_gb (MB-746), node.live_posts (MB-1206), node.calls_warm (MB-1211), node.calls_pictures (VOICE-67); node.terminal.default, the allowlist (MB-368)
extensions/<id>/config.toml   each machine's, one per extension: node.extensions.<id>.… (MB-383)
app.toml                      yours: app.panes.terminal.on_exit, app.panes.agents, app.panes.blocked, … (kept in core, MB-365)
```

Like Ghostty's, every key is documented (in app.toml itself, each with what it does and its default), set one with
`pointman config update --values <key>=<value>` or `pointman config edit`, and an unknown key or a value it doesn't
take is an error, not ignored.

## App settings live in core

Your phone and iPad can't read a file on your Mac, so your app settings are kept in core and follow you to
every device. `app.toml` is a copy: the node of each machine whose key you approved writes it when your
settings change, and sends an edit of it to core (pm-cli's MB-366).

**Core keeps no list of them** (James, thread 649 [7053]): it stores `app.*` values as they come, checking a
key's shape and a value's size, so a new setting needs no core deploy. The list, each setting's type, default,
range and doc, ships with the clients that use it: `settings/app.toml` (and `keys/keys.toml` for `app.keys.*`),
bundled in the apps and built into the CLI and node, which check every value before they send it, render
app.toml's commented defaults and build the Settings page from it. **A new setting is an entry in
settings/app.toml and the app that reads it.**

| Route | Who | What |
|---|---|---|
| `GET /v1/me/config` | you | `{version, values (the keys you set; the rest are at their defaults, which the clients know), set, updated_at, updated_by}` |
| `PUT /v1/me/config` | you | `{version, values}`: only the keys given change, `null` puts one back to its default. 409 with `current` when another device saved since; 400 for a key that isn't `app.` then 1–6 lowercase parts (128 characters at most), or a value that isn't a bool, a finite number, a string (2000 characters at most), a list of up to 64 strings (200 characters each) or a list of up to 64 tables (each up to 16 keys shaped like a setting name's parts, `[a-z][a-z0-9_]{0,31}`, so app.toml writes them bare, whose values are bools, finite numbers, strings of 200 characters at most or lists of up to 64 of those; no table in a table); 400 past 1000 settings or 64 KiB in all |
| `GET`/`PUT /v1/node/config` | a node | the same, as the person who approved the node's machine key (404 until someone has) |

A change is a `config.updated` event for your apps only (with `config`, your settings as they are now), an
audit row (`config.set`), and a `{"t": "config", "version": n}` frame to the nodes of the machines you
approved, which then read them.

## Per device and per group

James, thread 7945 ([8125], [8128], [8129]): a setting can differ by device, as git, Ghostty and docker compose
layer config: one file per device or group, each with app.toml's shape, read on top of app.toml. No new syntax;
keys and their checks stay as they are.

```
~/.config/pointman/app.toml               every device; and [groups]
~/.config/pointman/app.mobile.toml        iPhones and iPads (built in)
~/.config/pointman/app.desktop.toml       Macs and Linux machines (built in)
~/.config/pointman/app.work.toml          a group of your own
~/.config/pointman/app.iphone.toml        one device
```

```toml
# app.mobile.toml
[today]
sections = ["needs_you", "todos"]
```

- **Devices** go by the name core gives each one (the name in pane addresses: `iphone`, `ipad`, `macbook-pro-3`).
- **Built-in groups:** `mobile` is your iPhones and iPads, and `desktop` is your Macs and Linux machines, from
  each device's kind. There's nothing to set up.
- **Your own groups** are listed once, in app.toml only:
  ```toml
  [groups]
  work = ["macbook-pro-3", "nixos"]
  studio = ["ipad", "macbook-pro-3"]
  ```
  A group's name is 1–32 lowercase letters, digits and `-`, and can't be a device's name, `mobile` or `desktop`.
- **The order a device reads, key by key:**
  1. app.toml;
  2. its built-in group;
  3. your groups that hold it, in the order `[groups]` lists them;
  4. its own file.

  A later file wins. On `macbook-pro-3` above, `studio` beats `work`.
- **An unknown key or a bad value** is an error in any of the files, as it is in app.toml.

### Core

Core keeps each value with its **`on`**: none (every device), a group, or a device. `[groups]` is kept as the
setting `groups`.

| Route | What |
|---|---|
| `GET /v1/me/config` | Your settings as the asking device ends up with them (core knows the device from the token), each with `from`: `app.toml`, `app.mobile.toml`, … |
| `GET /v1/me/config?on=<device or group>` | The same, as that device or group sees it, for the CLI |
| `GET /v1/me/config?layers=1` | Every layer as it's stored, `{on, values}` each, for the node to write the files |
| `PUT /v1/me/config` | `{version, values, on?}`: those keys on that layer (every device when `on` is left out); `null` removes a key from that layer. A group that isn't defined, or a device you don't have, is a 400 |

`config.updated` goes to each of your apps with **its own** settings, and `{"t": "config"}` to the nodes, as now.

What the routes answer: `{version, device, values, from, groups, set, updated_at, updated_by}`.
- `device` is the asking app's device name. It's null for a token with no device (the CLI's, a node's), which gets
  app.toml's view.
- `values` holds only the keys set in that device's layers; the rest are at their defaults, which the clients know.
- `from` names each key's file.
- `groups` is app.toml's `[groups]` as an ordered list, `[{"name": "work", "devices": ["macbook-pro-3", "nixos"]}]`.
  The order decides which group wins, so it's a list, not an object. `PUT {"values": {"groups": [...]}}` sets it,
  with no `on`.
- With `?layers=1` it also carries `layers: [{on, values}]` (`on` null for app.toml; empty layers left out) and
  `devices: [{name, kind}]`. `/v1/node/config` answers the same, as app.toml's view.

**A device's kind** (`mobile` or `desktop`) is on its row in `devices`, sent by the app when it registers its key
(`POST /v1/me/devices {name, key, kind}`): iOS and iPadOS say `mobile`, the Mac `desktop` (loupe, [8152]: a name
is yours to change, so it can't decide). A new device must say its kind; one registering again without one keeps
its own. The devices from before this got theirs once from their names.

### Who writes where

- **The node** writes every file from core's layers, and sends an edit of any file back to core with that
  file's `on`. A group's or device's file holds only its layer's keys; it's taken away when its layer has gone
  from core, and a file named for no group or device is left alone (node/src/appconfig.rs; cli.md has the rest).
- **The CLI:**
  - `pointman config edit --on <device|group>` opens that layer's file (left out: app.toml, every device's), and
    sends what you change;
  - `pointman config update --values <key>=<value> --on <device|group>` writes one key to that layer;
  - `pointman config get --on <device>` shows what that device ends up with, each key with the file it came from.
- **An app** shows its own resolved values. Changing one in its Settings writes to **the layer the value comes
  from** (so it changes what the device sees), or to every device when it's at its default.

## Keys

| Key | Takes | Default | What it does |
|---|---|---|---|
| `app.panes.terminal.on_exit` | `close`, `retry` | `close` | When a terminal pane's session ends: close the pane, or go back to Open a terminal (no "Open Shell on …" line) |
| `app.panes.bar` | `always`, `hover`, `hidden` | `hover` | A pane's bar (title and buttons): always shown, on hover, or hidden |
| `app.panes.agents` | true, false | true | Whether agents may open, move and close your panes |
| `app.panes.blocked` | a list of handles | `[]` | Agents that may not, even while `app.panes.agents` is on |
| `app.links.open` | `pane`, `browser` | `pane` | Where web links open: in a pane beside the thread, where agents also open web pages to show you (`open_pane(page=)`); or in your default browser, and agents post the link instead |
| `app.panes.opacity` | a number, 0.1 to 1 | `1` | How solid every pane's background is: lower lets the theme's sky show through (what's in the pane stays solid) |
| `app.panes.blur` | a number, 0 to 1 | `0` | How much a movie behind the window (ambient's) blurs: 0 sharp, 1 strongly; it shows through panes below 100% opacity |
| `app.panes.terminal.opacity` | a number, 0.1 to 1 | `1` | How solid a terminal pane's background is: lower shows the sky behind the text |
| `app.panes.terminal.theme` | `auto`, or a theme's id | `auto` | Whose colours terminals take: the Pointman theme showing, or a theme's own `[terminal]`, a built-in one like `miami` or one of yours |
| `app.vignette` | a number, 0 to 1 | `0` | How strongly the background darkens toward the window's edges, to black at 1 (for VR or AR glasses: no edges, just panels floating). Only the theme's sky and scene; panels, cards and text stay as they are |
| `app.compose.vim` | true, false | false | Vim keys in the Mac's reply box: Esc for normal mode (motions, operators, counts, visual), `i` to type again, Return sends in either |
| `app.mac.node` | true, false | true | Whether this Mac runs its node, so agents can work on it (James, thread 1018 [13711]). On at launch once you're signed in, unless a node is set up there already (agent.toml, as `pointman init` leaves it). Settings › Agents & Extensions › This Mac sets it for that Mac alone, in app.<device>.toml; iPad and iPhone run none |
| `app.mac.updates` | true, false | true | Whether Pointman for Mac checks for a newer build of the download by itself (MB-548): a minute after launch and every four hours (ten minutes after a check that failed), fetching it and checking its sha-256, signature, team and Gatekeeper's assessment before offering it. Check for Updates… (⌃⌘U) asks either way. Settings › General › Updates sets it for that Mac alone, in app.<device>.toml; a build made on a Mac rather than downloaded never updates itself |
| `app.posts.live` | true, false | true | Agents' posts shown as they write them, dimmed until they're posted, where an agent's machine sends them (`node.live_posts`; [stream.md](stream.md#drafts)). An agent may change its words before it posts, or never post them. False shows posts only once they're posted (MB-1206). Pointman Next on the Mac only |
| `app.today.sections` | Today's section ids, in order | `["rings", "needs_you", "todos", "done"]` | Today's sections in the order shown: core's `rings`, `needs_you`, `todos`, `done` and `pinned` (pins.md), and an extension's as `ext:<extension>/<id>` (today.md). One not listed isn't shown. Set it here or with `pointman config update`; `GET …/today?available=1` lists the ids you can use. Core reads it to build Today (`GET …/today`) |
| `app.sidebar.items` | any of `today`, `needs_you`, `inbox`, `extensions`, `board`, `projects`, `usage`, `machines`, `workflows`, `pinned`, in order, each once | `["today", "needs_you", "extensions", "pinned", "workflows", "board"]` | The sidebar's items in the order shown (James, thread 9921 [12920]). `board` is your channels, their groups and your direct messages (what was Channels); `usage` is Telemetry; `pinned` is the posts and side threads you pinned (MB-624); `workflows` is the workspace's workflows, their list and editor in a panel (FLOW-6). One not listed isn't shown, though its keys still go to it; with none, Today is shown alone. On the command line `today,needs_you,board` |
| `app.sidebar.folded` | any of `projects`, `board`, in order, each once | `[]` | The sidebar's sections you've folded, showing only their heading. On the command line `projects,board`, `none` for none |
| `app.phone.tabs` | any of `app.sidebar.items`' values, `threads`, `you`, in order, each once | `["board", "threads", "inbox", "you"]` | The iPhone's tabs in the order shown (MB-972), apart from the sidebar's items. `board` is Home, `threads` the threads you follow, `you` your profile and every place that isn't a tab; the phone leaves `usage` out. With none, Home is shown alone |

There are no other routes for these: the panes switch that was `/v1/me/panes` is these two settings, and its
rows moved here once (James, [5634]: a full switch, no old routes).

The table follows settings/app.toml. Core reads four of them itself: `app.panes.agents` and `app.panes.blocked`
(whether agents may arrange your panes), `app.links.open` (whether an agent may open a web page in one) and
`app.today.sections` (Today's sections, in your order). It reads them as the list says: unset is yes, nobody
blocked, `pane` and core's four sections, a value of another kind is the default, a handle with or without its @ in
any case, and a section that isn't there now (an extension no machine runs) is left out.

### The apps' keys: `app.keys.*`

Every key the apps have is a setting of yours too (James, thread 5827 [6735], [6746]): one per action,
`app.keys.<id>`, 139 of them, from the menus to the panel keys, ⌘1–9, the saved layouts, the sidebar, and the
thread list's, a post's and a file's own keys. `keys/keys.toml` lists them, each with its name, what it does and
its keys by default, and the apps, the CLI and node and the Settings page read it. A new action is
an entry there.

The defaults follow Neovim first, then Ghostty, then the keys most keyboard-first tools share (James, [6771]):

| | Keys |
|---|---|
| Move in a list, the sidebar, the posts | `j` `k`, `h` `l` (back, in), `gg` `G` (top, bottom), `/` search, `?` the keys |
| Arrange the sidebar | `f` or Space fold, `n` a new group, `r` rename, `dd` delete, `J` `K` with shift move, `m` move to a group, `u` undo a delete |
| A post | `y` copy, `Y` copy its link, `o` reply, `i` back to typing, `e` edit, `dd` delete, `r` react |
| Panels | Ghostty's ⌘D ⇧⌘D ⌘W ⌥⌘←↑↓→ ⌃⌘←↑↓→ ⌃⌘= ⇧⌘↩ ⌘[ ⌘], and Neovim's `ctrl+w` then `v` `s` `q` `h` `j` `k` `l` `w` `=` `o` `<` `>` `+` `-` `H` `J` `K` `L` |
| The window | ⌘B (or ⌃⌘S) the sidebar, ⌘K or ⌘P jump to, ⌃\` the terminal, F2 rename, ⌘F search, ⌘1–9 channels |

In app.toml:

```toml
[keys.panels]
new = ["cmd+e"]                             # ⌘D by default: a panel where there's room
focus_left = ["ctrl+h", "opt+cmd+left"]     # LazyVim's, if you'd rather
[keys.post]
copy_text = ["y", "c"]                      # an action can have up to 4
[keys.thread]
stop_agent = []                             # none: nothing does it from the keyboard
```

```
pointman config update --values app.keys.panels.new=cmd+e
pointman config update --values app.keys.panels.focus_left="ctrl+h,opt+cmd+left"
pointman config update --values app.keys.thread.stop_agent=none
```

- **A key** is its modifiers, then the key, joined by `+`: `ctrl`, `opt`, `shift`, `cmd`, and a lowercase
  letter, a digit, one of `` ` - = [ ] \ ; ' , . / `` or a name (`up`, `down`, `left`, `right`, `enter`,
  `escape`, `tab`, `space`, `delete`, `home`, `end`, `pageup`, `pagedown`, `f1` to `f12`). Core keeps it with
  the modifiers in that order (`cmd+shift+d` is kept as `shift+cmd+d`), so app.toml, the apps and a clash
  compare them as they are.
- **A sequence** is up to 3 keys joined by `>`, as in Ghostty: `ctrl+w>h` is ctrl+w, then h; `g>g` is g twice.
  The next key comes within a second.
- **Where a key works.** Most actions work anywhere, so a key's first key starts with `ctrl`, `opt` or `cmd`
  (or is `f1` to `f12`) and never takes what you type. The keys of a place, `list.*`, `post.*`, `sidebar.*`
  and `files.*`, work only while it has the focus, so they can be a key on its own. A terminal keeps every key
  without `cmd`, as in Ghostty: there `ctrl+w`, `ctrl+c` and `ctrl+h` are the shell's and Neovim's. Keys you
  set yourself work there too, as Ghostty's keybinds do: `opt+h` for `panels.focus_left` moves the focus out of
  a terminal.
- **A key does one thing.** The apps (Settings › Keys) and the CLI refuse a change that would give two actions
  the same key, or one a key that starts another's (`g` and `g>g`), naming both, before it's sent; to swap two,
  change both at once. The exceptions act at
  different times: an action marked `several` in keys.toml (only with two or more panels open) and one that
  isn't, as ⌥⌘↑ moves to the panel above with several panels and selects a post with one; and two in
  different places, as E marks a thread done in the list and edits a selected post.
- **The apps** lay your keys over keys.toml's and follow `config.updated`, so a change shows in the menus at
  once (a menu shows an action's first single key). Settings › Keys records a key, or a sequence, as you
  press it. The iPad's Panels menu takes the same panel keys.

## This machine's node settings: node.toml

shipwright, thread 1018 [17257] (MB-577). Each machine's own settings, in a file that stays on it:

```
~/.config/pointman/node.toml     ($XDG_CONFIG_HOME/pointman/node.toml when that's set)
```

| Key | Takes | Default | What it does |
|---|---|---|---|
| `node.disk_warn_gb` | GB, 0 or more | 50 | Under this much room left on the disk home is on, a Needs you card for this machine's person, naming the three folders that grew most; it clears 2 GB over the line. Node health's `disk` part says how much is free and how fast it's going (MB-746) |
| `node.disk_fail_gb` | GB, 0 or more | 20 | Under this much room left, node health's `disk` part fails (MB-746) |
| `node.keep_awake.mode` | off, working, always, schedule | off | When the node keeps this machine from sleeping while it's idle (MB-781, [keep-awake.md](keep-awake.md)): never; while an agent run, an extension job or a call goes here, and `linger` after, and for `linger` after a terminal's last input or output; while the node runs; within `windows` |
| `node.keep_awake.linger` | a time: 90s, 10m, 1h30m | 10m | How long `working` holds after the last work ends |
| `node.keep_awake.windows` | `[[keep_awake.windows]]` tables: `days`, `from`, `to` | none | `schedule`'s windows, in this machine's time; one that ends before it starts goes on past midnight |
| `node.keep_awake.on_battery` | true, false | false | Let the mode hold on battery too (a session holds on battery anyway); even then it stops under `stop_below_percent` and in Low Power Mode |
| `node.keep_awake.stop_below_percent` | 0 to 100 | 20 | On battery, stop under this much charge left (a session started under it carries on) |
| `node.keep_awake.display` | true, false | false | Keep the display awake too |
| `node.keep_awake.session.*` | `awake`, `until`, `by`, `why` | none | Over the mode for a while: `awake = true` holds, `false` lets it sleep, until `until` (a TOML date and time), when the node removes it |
| `node.live_posts` | true, false | true | A Claude Code run here sends the words of each post it's writing to the apps showing that thread ([stream.md](stream.md#drafts), MB-1206); `pointman config set node.live_posts false` turns it off, from the next run on |
| `node.calls_warm` | installed, always, never | installed | When the calls' engine starts with the node, so the first call here needn't wait for it: when it has been downloaded here before; always, downloading it first (several GB); or never. Else it starts at the first call this node hosts. Read as the node starts (MB-1211, [calls.md](calls.md)) |
| `node.calls_pictures` | a time: 90s, 10m | 1m | How often an agent in a call this node hosts is sent a new picture of a share that keeps changing, never under 2 s; in between it's told the share changed, and can look. The first goes at once (VOICE-67, [call-video.md](call-video.md)) |

- **Defined in proto:** the keys are NodeSettings's fields (`proto/pointman/v1/node_settings.proto`, MB-780): each
  one's comment is its notes in the file and in `pointman config list --docs`, `(pointman.v1.setting).default` its
  default, buf.validate its limits; a message field is a table of the file (`[keep_awake]`). nodetoml.rs reads them
  from the descriptor, and a test fails when its structs and the proto disagree.
- **In the file** the keys have no `node.` (`[keep_awake]`, `mode = "working"`); on the command line they do:
  `pointman config set node.keep_awake.mode working`, and `unset` (`unset node.keep_awake.session` takes a table
  whole). A list of tables is TOML's inline form there: `set node.keep_awake.windows '[{ days = ["mon"], from =
  "08:00", to = "23:00" }]'`. They're written there without core; `--on` is for app settings only.
- **The old `keep_awake = true`** (MB-577) moved once, at the node's first start with MB-781, to `[keep_awake]
  mode = "always"` (`false` was dropped). Every machine has run that move, so it's gone (MB-790): a bare bool is
  refused with the words of its new form, with no alias. An older node reading the new file refuses it too, and keeps
  the machine as off until it's upgraded again.
- **The node looks every 2 s** (the file's size and time first) for keep_awake, and reads the disk's lines at
  each reading of the disk (every minute), so a change takes effect without a restart.
- **Setting one keeps the others:** set and unset write the whole file again, each key with its notes, those at
  their default commented out.
- **A key it doesn't know is an error**, so a typo isn't quietly a Mac that sleeps: the node keeps the machine
  awake only once the file reads, and node health's `node/awake` part says what's wrong.
- **On a Mac** the node holds an IOKit power assertion, `PreventUserIdleSystemSleep` (and
  `PreventUserIdleDisplaySleep` with `display`; `pmset -g assertions` lists them, with what they're for), while
  the mode says so; macOS lets go when the node exits, however it does. **On Linux** it holds a logind `sleep:idle`
  block lock through a `systemd-inhibit` child that ends with the node (`systemd-inhibit --list` shows it). Node
  health's `node/awake` part says what it does and why ("keeps this Mac awake (working): 2 agent runs"), and the
  local API's `node.state` has the whole `KeepAwakeStatus` as `awake`.
- **Defined in proto** (MB-780): the keys are `NodeSettings`'s, in
  [`proto/pointman/v1/node_settings.proto`](../../proto/pointman/v1/node_settings.proto). A field's comment is its
  notes in the file, `(pointman.v1.setting).default` its default, and `buf.validate` its limits, which "takes" says.
  The node reads and writes the file, and `pointman config` lists its keys, from that descriptor
  ([`node/src/nodetoml.rs`](../../node/src/nodetoml.rs)). A new key is a field there and in `NodeToml`: a test fails
  while they differ, and another while node/settings.toml's node.toml group does.
- How it's built: [`node/src/awake.rs`](../../node/src/awake.rs). The rest of node.toml (the terminal's default,
  the allowlist) comes with MB-368.

## Extension settings: a folder each

James, thread 5827 ([6198]). Each extension's settings are a file of their own, in a folder of their own:

```
~/.config/pointman/extensions/<id>/config.toml     ($XDG_CONFIG_HOME/pointman/… when that's set)
```

- **The keys** are the properties of the extension's manifest `[settings]` (its JSON Schema), with no prefix
  in the file. On the command line they're `node.extensions.<id>.<key>`: `pointman config set
  node.extensions.dailies.stable_seconds 30` edits this machine's file, as `app.*` keys edit core's.
- **Every key is in the file.** The node writes it when the extension is added or first starts here: each
  setting commented out with its default and description (as app.toml), the ones you set as values.
- **Checked when the extension starts**, against the manifest's schema (type, enum, minimum, maximum). A bad
  file keeps the extension from starting, and node health names the key and what's wrong. An unknown key is
  an error, not ignored.
- **A new version takes out the keys it dropped** (MB-539, thread 6914 [16545]). When the extension moves to
  another version (an upgrade, or a version core asks for), each key the old version had and the new one
  hasn't is taken out of the file before the new one starts, and the node logs it: `spacesheep 0.4.0 has no
  setting agents any more: taken out of ~/.config/pointman/extensions/spacesheep/config.toml`. A key no
  version had, like a typo, is still an error. `pointman config unset node.extensions.<id>.<key>` takes out
  a key the file sets even when the extension has no such setting; `set` still needs the key.
- **An edit restarts the extension**: the node looks every 2 s.
- **The folder is the extension's.** `initialize` passes `config_dir`, so an extension can keep its own files
  there next to config.toml.
- **agent.toml's `[extension_settings.<id>]` moves once.** On the node's first start after the change, each
  table goes to its extension's config.toml and leaves agent.toml (backup `agent.toml.bak-extconf-<date>`).
  A table found there afterwards is an error, not read.

How it's built (MB-383, [`node/src/extensions/settings.rs`](../../node/src/extensions/settings.rs)):

- **The file** looks like app.toml: a few lines on what it is, then each key with its title and description,
  `# (what it takes · default …)`, and the line itself, commented out unless it's set. Keys are sorted.
  A line `# extension <id> <version>` says which version it was written for: a new version writes it again
  (its new keys added, what was set kept), so every key stays in it. A value the manifest has no key for
  stays too, under a line saying the extension won't start until it's gone, unless the version the file was
  written for declared it: that version's manifest is read from its installed folder (old versions stay
  installed), and its keys the new one hasn't are left out of the new file. Only when the rest fit the new
  version, so an older one that goes on (below) keeps them; with that version's folder gone, they're refused.
- **Written** by `pointman add`, and by the node when it first starts the extension here (or when the file
  was deleted: that's every key back to its default).
- **Checked** for each key's `type`, `enum`, `const`, `minimum`/`maximum` (and the exclusive ones),
  `minLength`/`maxLength`/`pattern`, `minItems`/`maxItems`, a list's `items`, and a table's own
  properties. An extension kept stopped reports `failed` with the reason (the apps show it under the
  machine), and its node health part is failing with nothing to fix from there: fixing the file starts it.
  A new version whose schema refuses what's set doesn't stop the one running: that goes on, and health
  says why the new one didn't start, as for one that failed to; the next edit tries the new one again.
- **Values on one line:** a string with a newline in it is written as a basic string with `\n`, so a
  commented-out default stays one comment.
- **Started again** when its config.toml changes, or a table for it comes to agent.toml or goes, within 2 s.
  The node looks off its async runtime, at each file's size and time first, reading a file only when those
  changed and parsing agent.toml only when its own did. It compares the text it started the extension
  with (a save just after it read the file is seen). One with a job going waits for the job to finish; a
  restart waits its turn behind a look at the extensions that's going, and the old process has stopped
  before the new one starts.
- **The move** runs when the node starts its extensions, and again every 10 s (off the runtime) while a
  table couldn't move, until it's done:
  - Each table that can move goes to its file, over what that file set. `settings-moved.json`, in the
    node's extensions state, keeps the table as it moved, so a later run never writes that file again
    (what `pointman config set` changed since stays).
  - Only the tables' own lines leave agent.toml: a table's header through its last value, comments among
    them included. Comments above and below a table, and every other byte, stay as they were, and the
    result is checked to parse as the same file less those tables before it's written.
  - agent.toml is kept as `agent.toml.bak-extconf-<date>` before it's first changed, once, and only when
    it can be written. A read-only one (Nix's, or a symlink to one) is never copied: the tables' settings are in
    their files, the tables stay, and each of those extensions stays stopped, health saying to take the table
    out where agent.toml is made.
  - A table that can't move stays where it is, and the rest go: an id that isn't one (`open-design`), a
    value that isn't a table, a config.toml that isn't TOML. Health says why, and that agent.toml's table is
    still the only copy: on the extension's own part, or on a part of its own (`extension_settings/<name>`).
  - Done once nothing's stuck. A table found there afterwards isn't read: the extension stays stopped until
    it's gone, health saying to put what it sets in the file first.
- **The command line**, with no core:

  | Command | What it does |
  |---|---|
  | `pointman config set node.extensions.<id>.<key> <value>` | checked against the schema (`30`, `true`, `["a", "b"]`), then the file written again with every key |
  | `pointman config unset node.extensions.<id>.<key>` | back to its default |
  | `pointman config edit node.extensions.<id>` | the file in `$VISUAL`/`$EDITOR`, checked when it's closed |

  The file lists every key with what it does, so it's where to read them. The rest of `node.*` waits for
  node.toml (MB-368).
- **The extension** gets `config_dir` in `initialize` (the Python SDK's `ext.config_dir`), and may keep
  files of its own there.

## Settings docs come from the code

Every option has one source in the code, with its type, default and doc, and the Settings page
(https://spacesheep.dev/@james/pointman-settings) is built from those on every push to main with the rest of
these docs. A test fails when the code reads an option its source doesn't list.

| Scope | Its source | The test that keeps it whole |
|---|---|---|
| `app.*` (yours, in core) | `settings/app.toml`, and `keys/keys.toml` for `app.keys.*` | the apps and the CLI check values against it; `tests/test_config.py` checks each default and name |
| `node.extensions.<id>.*` | each extension's manifest `[settings]` | the node checks the file against it |
| Themes | [themes.md](themes.md)'s format and `themes/*.toml` | the apps, core and the CLI check files against it |
| Core's environment | `SETTINGS` in `src/messageboard/server/settings.py` | `tests/test_settings.py`: an AST scan of src for `env()` and `os.environ` reads, defaults too |
| A node's files, environment and flags | `node/settings.toml` (the node embeds it) | the node's settings test: its env reads, config structs and `run` flags |
| The apps' own settings (each device) | `ios/settings.toml` | `tests/test_app_settings.py`: ios/ for `@AppStorage`, `UserDefaults` and environment keys |
| Workspace and project files | the projects module's fields, with `FIELD_DOCS` (projects/model.py) | `tests/test_projects_syntax.py` |

Each test also fails on a setting its source lists that nothing reads. State that isn't a setting (the paired
board, drafts, window frames) is listed in its source's `[unlisted]`, with why.

`docs/dev/tools/settings.py` builds the page (`build.py` runs it with the other pages, and the docs publish
puts it in its space, `spaces.json`'s `settings`). Its links point at the newest commit that changed one of the
sources, so a push that changes no setting builds the same page and nothing is redeployed.

Core's on/off switches (`MB_STREAM`, `MB_CORE_WAKES`, `MB_AGENT_REST`, `MB_NODE_SESSIONS_ONLY`,
`MB_S3_PATH_STYLE`) take `1`, `true`, `yes`, `on` or `0`, `false`, `no`, `off`, empty, read with
`settings.on()`; core checks them all as it starts, and anything else stops it with the variable's name.
Unset, a switch is off, except `MB_STREAM` and `MB_CORE_WAKES` on a core with no `MB_DATABASE_URL`: one on its
own Postgres beside its node works with nothing set (MB-1010).
