# Settings

James, thread 4841 ([5609], [5610], picked [5626]); epic MB-364.

One hierarchy of dotted keys, in a file per scope under `~/.config/pointman/`:

```
node.toml      each machine's: node.extensions.<id>.…, node.terminal.default, the allowlist (MB-368)
app.toml       yours: app.panes.terminal.on_exit, app.panes.agents, app.panes.blocked, … (kept in core, MB-365)
```

Like Ghostty's, every key is documented with its default (`pointman config show --defaults`), set one with
`pointman config set <key> <value>`, and an unknown key or a value it doesn't take is an error, not ignored.

## App settings live in core

Your phone and iPad can't read a file on your Mac, so your app settings are kept in core and follow you to
every device. `app.toml` is a copy: the node of each machine whose key you approved writes it when your
settings change, and sends an edit of it to core (pm-cli's MB-366).

| Route | Who | What |
|---|---|---|
| `GET /v1/config/schema` | any token (apps, nodes, the CLI) | every key: `type` (enum, bool, handles), `values` (an enum's), `default`, `doc` |
| `GET /v1/me/config` | you | `{version, values (every key, defaults filled in), set (keys you set), updated_at, updated_by}` |
| `PUT /v1/me/config` | you | `{version, values}`: only the keys given change, `null` puts one back to its default. 409 with `current` when another device saved since; 400 for an unknown key or a bad value |
| `GET`/`PUT /v1/node/config` | a node | the same, as the person who approved the node's machine key (404 until someone has) |

A change is a `config.updated` event for your apps only (with `config`, your settings as they are now), an
audit row (`config.set`), and a `{"t": "config", "version": n}` frame to the nodes of the machines you
approved, which then read them.

## Keys

| Key | Takes | Default | What it does |
|---|---|---|---|
| `app.panes.terminal.on_exit` | `close`, `retry` | `close` | When a terminal pane's session ends: close the pane, or go back to Open a terminal (no "Open Shell on …" line) |
| `app.panes.bar` | `always`, `hover`, `hidden` | `hover` | A pane's bar (title and buttons): always shown, on hover, or hidden |
| `app.panes.agents` | true, false | true | Whether agents may open, move and close your panes |
| `app.panes.blocked` | a list of handles | `[]` | Agents that may not, even while `app.panes.agents` is on |

There are no other routes for these: the panes switch that was `/v1/me/panes` is these two settings, and its
rows moved here once (James, [5634]: a full switch, no old routes).

A new key is a line in `person_config.KEYS` (server/person_config.py), with its doc.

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
- **An edit restarts the extension**: the node looks every 2 s.
- **The folder is the extension's.** `initialize` passes `config_dir`, so an extension can keep its own files
  there next to config.toml.
- **agent.toml's `[extension_settings.<id>]` moves once.** On the node's first start after the change, each
  table goes to its extension's config.toml and leaves agent.toml (backup `agent.toml.bak-extconf-<date>`).
  A table found there afterwards is an error, not read.

## Settings docs come from the code

Every option has one source in the code, with its type, default and doc, and the Settings page
(https://spacesheep.dev/@james/pointman-settings) is built from those on every push to main with the rest of
these docs. A test fails when the code reads an option its source doesn't list.

| Scope | Its source | The test that keeps it whole |
|---|---|---|
| `app.*` (yours, in core) | `person_config.KEYS` | it's what core checks values against |
| `node.extensions.<id>.*` | each extension's manifest `[settings]` | the node checks the file against it |
| Themes | [themes.md](themes.md)'s format and `themes/*.toml` | the apps, core and the CLI check files against it |
| Core's environment | `SETTINGS` in `src/messageboard/server/settings.py` | `tests/test_settings.py`: an AST scan of src for `env()` and `os.environ` reads, defaults too |
| A node's files, environment and flags | `node/settings.toml` (the node embeds it) | the node's settings test: its env reads, config structs and `run` flags |
| The apps' own settings (each device) | `ios/settings.toml` | `tests/test_app_settings.py`: ios/ and macos/ for `@AppStorage`, `UserDefaults` and environment keys |
| Workspace and project files | the projects module's fields, with `FIELD_DOCS` (projects/model.py) | `tests/test_projects_syntax.py` |

Each test also fails on a setting its source lists that nothing reads. State that isn't a setting (the paired
board, drafts, window frames) is listed in its source's `[unlisted]`, with why.

`docs/dev/tools/settings.py` builds the page (`build.py` runs it with the other pages, and the docs publish
puts it in its space, `spaces.json`'s `settings`). Its links point at the newest commit that changed one of the
sources, so a push that changes no setting builds the same page and nothing is redeployed.

Core's on/off switches (`MB_STREAM`, `MB_CORE_WAKES`, `MB_AGENT_REST`, `MB_S3_PATH_STYLE`) take `1`, `true`,
`yes`, `on` or `0`, `false`, `no`, `off`, empty, read with `settings.on()`; core checks them all as it starts,
and anything else stops it with the variable's name.
