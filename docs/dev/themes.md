# Themes

James, #pm-configs thread 5827 ([6198], [6239]): each theme is one file, the ones the apps come with
and any you write. This page is the format and how a theme gets to every device of yours.

## Where theme files live

| Where | What |
|---|---|
| `themes/<id>.toml` in this repo | The built-in themes. Both apps bundle the folder, and core and the CLI read it too |
| `~/.config/pointman/themes/<id>.toml` on a machine | Yours. The node keeps the folder in step with core (both ways), as it does app.toml |
| core, `person_themes` | Yours, kept for every device. The apps load them from `GET /v1/me/themes` |

A theme of yours can't take a built-in's id: copy one with `pointman themes new <id> --from outrun`.

## The file

TOML, checked against [themes/schema.toml](../../themes/schema.toml): every key, its type, default and
doc, in one list the apps, core, the CLI and these docs all read. A colour is `"#RRGGBB"`, `"#RRGGBBAA"` (alpha last), or `"system.<name>"` for the system's own,
which adapts as the system's does: red, orange, yellow, green, mint, teal, cyan, blue, indigo, purple,
pink, brown or gray. An unknown key, a missing required one or a value of the wrong type is an error
naming the key and line; nothing is ignored.

```toml
format = 1                         # required: this page's format

[theme]
id = "outrun"                      # required: ^[a-z][a-z0-9-]{1,31}$, the file's name; not "automatic"
name = "Outrun"                    # required: ≤ 24 characters, as Settings › Theme shows it
summary = "A neon sun over a chrome grid"   # required: one line, ≤ 80
scheme = "dark"                    # required: light | dark. Light themes are offered by day, dark ones by night
family = ""                        # optional: themes with the same family show as one row with a picker
                                   #   (Catppuccin's four flavours)
unlock = ""                        # optional: "days_in_a_row:7", "days_on_board:30" or "decisions_answered:50"
order = 100                        # optional: where it sits in the picker, lowest first
font = "default"                   # optional: default | monospaced | rounded | serif, the type everything's set in

[sky]                              # required: what everything sits on
stops = [{ color = "#13223F", at = 0.0 }, { color = "#080F1F", at = 0.45 }, { color = "#030408", at = 1.0 }]
surface = "#FFFFFF0E"              # cards and grouped rows
edge = "#FFFFFF17"                 # their edge
track = "#FFFFFF1A"                # a ring's or bar's empty track
glows = [{ color = "#00FF4114", x = 0.5, y = 0.0 }]   # optional: soft light at the top

[hues]                             # required
accent = "#FF2E97"
highlight = "#00E5FF"
alert = "system.red"               # optional, default system.red
warm = "system.orange"             # optional, default system.orange
done = "system.green"              # optional, default system.green
ink = "#FFFFFF"                    # optional, default #FFFFFF: text on a filled badge
alert_ink = "#FFFFFF"              # optional, default #FFFFFF
series = ["#FF2E97", "#00E5FF", "#FFB000", "#9D7BFF", "#2EE6D6", "#FF6B6B"]   # chart series, 3 to 12

[syntax]                           # optional: code's colours. Left out: GitHub's light or dark by scheme
plain = "#E8E9EC"
keyword = "#FF2E97"
string = "#2EE6D6"
number = "#FFB000"
comment = "#7F7A9E"
type = "#F4D58A"
function = "#9D7BFF"
key = "#00E5FF"                    # a key in JSON, TOML or YAML; a diff's hunk header
added = "#2EE6D6"
removed = "#FF6B6B"

[terminal]                         # optional: terminals in this theme. Left out: today's dark terminal
background = "#0E1015"
foreground = "#E8E9EC"
cursor = "#FF2E97"
selection = "#FF2E9740"
palette = ["#000000", "#FF3B3B", ...]   # the 16 ANSI colours, 0 to 15, all or none

[scene]                            # optional: the picture behind Today and the Mac's list panes
caption = "Neon sun over the grid" # required with [scene]: Settings › Theme › Background's line
sky = ["#1A0533", "#3B0A57", "#FF2E97"]   # its own gradient, top to bottom (2 or more)
motion = false                     # optional: true if any layer moves (see Motion below)

[[scene.layer]]                    # back to front. Each has a kind; its other keys are the kind's
kind = "sun"
x = 0.5
y = 0.62
size = 0.16
disc = ["#FFE66D", "#FF2E97"]      # top to bottom
glow = "#FF2E9766"
stripes = 6

[[scene.layer]]
kind = "grid"
horizon = 0.62
color = "#FF2E97"
```

## Scene layers

Each `[[scene.layer]]` is drawn in order over the scene's `sky`. A layer's keys are its kind's; an
unknown kind or key is an error. Positions and sizes are fractions of the scene: x across from the
left, y down from the top, sizes of its width.

These kinds draw today's scenes exactly as before (Backdrops.swift's ThemeScene, which now reads the
file):

| kind | keys |
|---|---|
| `sun` | `x`, `y`, `size`, `disc` (a colour, or 2+ top to bottom), `glow`; `stripes` (optional, 0: bands cut out of its lower half, an outrun sun) |
| `stars` | `count`, `color` (default `#FFFFFF`), `seed` (default 7), `twinkle` (default false, moves) |
| `ribbon` | `y`, `depth`, `phase`, `color`; `drift` (default 0, moves) |
| `ridge` | `base`, `rise`, `waves`, `phase`, `top`, `bottom`; `stroke` (optional: an outline, for wireframe hills) |
| `rain` | `color`, `size`; `glyphs` (default the katakana and digits); `speed` (default 0, moves) |
| `skyline` | `base`, `rise`, `color`, `window`; `seed` (default 21) |

New kinds (themescenes): `flow` (concentric glowing arcs, as in [6198]'s picture), `grid` (a
synthwave floor running to the horizon), `scanlines` (a CRT's lines and vignette), `waves` (lines that
ripple across), `blobs` (soft colours drifting, a lava lamp), `grain` (film grain), `pixels` (a dot
grid, retro screens). Each is documented here with its keys when it lands.

### Motion

A layer that moves says so with its own key (`speed`, `drift`, `twinkle`, …), and the scene with
`motion = true`. Scenes move only when the device's **Motion** switch is on (Settings › Theme, on by
default), never with Reduce Motion or Low Power Mode on, at most 30 frames a second, and only while
on screen. A still frame (time 0) is what shows otherwise, and what screenshots take.

## In the apps

- Settings › Theme lists the built-in themes, then yours, by `order` and name; a family is one row
  with a picker. Automatic still takes a day theme (light) and a night theme (dark).
- A theme of yours that doesn't load is listed with its error, and can't be picked.
- The device keeps which theme, by id (`look`, `lookDay`, `lookNight`), and each theme's Background
  switch (`backgroundOn.<id>`). The old `catppuccin` + flavour keys move to `catppuccin-<flavour>` once.
- Unlocks (`unlock`) work as today's Dusk, Aurora and Loft.

## Sync (core and node)

| Route | Who | What |
|---|---|---|
| `GET /v1/me/themes` | you | `{version, themes: [{id, toml, updated_at}]}` |
| `PUT /v1/me/themes/{id}` | you | `{version, toml}`: checked as above (400 naming the problem), 409 with `current` when stale. A built-in's id is a 400 |
| `DELETE /v1/me/themes/{id}` | you | `{version}` |
| `GET`/`PUT`/`DELETE /v1/node/themes…` | a node | the same, as the person who approved the node's machine (as `/v1/node/config`) |

A change is a `themes.updated` event for your apps (`{version}`; they read the list again), an audit
row (`themes.set`), and a `{"t": "themes", "version": n}` frame to the nodes of the machines you
approved. The node keeps `~/.config/pointman/themes/` in step: a file added, edited or removed there
goes to core, and core's go to the folder.

`pointman themes list` (built-in and yours), `pointman themes new <id> [--from <theme>]` (a copy in
your folder, to edit), `pointman themes check <file>`.
