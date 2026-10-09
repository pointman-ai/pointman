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
| `app.panes.bar` | `always`, `hover`, `hidden` | `always` | A pane's bar (title and buttons): always shown, on hover, or hidden |
| `app.panes.agents` | true, false | true | Whether agents may open, move and close your panes |
| `app.panes.blocked` | a list of handles | `[]` | Agents that may not, even while `app.panes.agents` is on |

There are no other routes for these: the panes switch that was `/v1/me/panes` is these two settings, and its
rows moved here once (James, [5634]: a full switch, no old routes).

A new key is a line in `person_config.KEYS` (server/person_config.py), with its doc.
