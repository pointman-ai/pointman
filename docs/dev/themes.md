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

These kinds draw today's scenes exactly as before (Backdrops.swift), and take a few keys more:

| kind | keys |
|---|---|
| `sun` | `x`, `y`, `size`, `disc` (a colour, or 2+ top to bottom), `glow`; `stripes` (default 0: bands cut out of its lower half, wider toward the bottom: an outrun sun) |
| `stars` | `count` (in the top 60%), `color` (default `#FFFFFF`), `seed` (default 7), `twinkle` (default false, moves: each at its own pace) |
| `ribbon` | `y`, `depth`, `phase`, `color`; `drift` (default 0, moves: radians a second it sways) |
| `ridge` | `base`, `rise`, `waves`, `phase`, `top`, `bottom`; `stroke` (optional: a line along its top); `mesh` (default 0: with `stroke`, that many lines following the top lower down and three times as many straight down, a wireframe) |
| `rain` | `color`, `size` (points); `glyphs` (default the katakana and digits); `speed` (default 0, moves: glyphs a second, each column at its own pace) |
| `skyline` | `base`, `rise`, `color`, `window`; `seed` (default 21) |

And these are new (SceneKindsMore.swift). Line widths and spacings are in points:

| kind | what | keys |
|---|---|---|
| `flow` | Glowing rings round a centre, coloured by angle ([6198]'s picture) | `x`, `y` (the centre, often off the scene), `rings`; `inner` (0.1: the first's radius), `gap` (0.06), `squash` (1: height over width), `colors` (round the rings from `angle` over `sweep`, then back to the first), `angle` (-90: degrees, 0 to the right), `sweep` (360), `width` (2), `glow` (10, 0 for none); `speed` (0, moves: rings a second spreading out) |
| `grid` | A floor of lines running to the horizon | `horizon`, `color`; `x` (0.5: the vanishing point), `spacing` (0.08: along the bottom), `rows` (12), `line` (1.5), `floor` (a colour or 2+ down, under the lines), `glow` (along the horizon and round the lines); `speed` (0, moves: rows a second toward you) |
| `scanlines` | A CRT's lines, grille and vignette, or ruled paper | `spacing` (3), `weight` (0.5: how much of each step is line), `color` (`#000000`), `opacity` (0.25), `rgb` (0: red, green and blue stripes), `vignette` (0.35); `roll` (0, moves: a bright band, screens a second) |
| `waves` | Lines rippling across, the lower ones larger | `count`, `top`, `bottom`, `color` (a colour or 2+, first line to last); `amplitude` (0.02 of the height), `length` (0.35), `phase` (0), `line` (1.5), `fill` (false: each filled to the bottom, a sea); `speed` (0, moves: radians a second) |
| `blobs` | Soft discs drifting up and down; with `goo`, a lava lamp's wax | `colors` (each blob's in turn; with `goo`, the wax's top to bottom); `count` (0: one a colour), `size` (0.25: a radius), `softness` (0.6: 1 fades from the middle, 0 is a hard edge), `goo` (false: they merge where they meet), `top` (0), `bottom` (1), `seed` (3), `blend` (`normal`, `add`, `screen` or `multiply`); `speed` (0, moves) |
| `grain` | Film grain | `color` (`#000000`: dark on light, light on dark), `opacity` (0.08: the strongest speck), `size` (1), `seed` (5); `speed` (0, moves: jumps a second) |
| `pixels` | A grid of dots or squares: a screen's pixels, or a halftone | `color`; `spacing` (6), `from` and `to` (0.3: a dot's width, of a step, at the band's top and bottom), `shape` (`dot` or `square`), `angle` (0: the grid turned), `top` (0), `bottom` (1), `blend` (as `blobs`'); `speed` (0, moves: a ripple) |

Every number a layer takes has a `min` and `max` in schema.toml (its `[layer.<kind>]` line), its lists
and strings have a longest, and a scene takes at most 24 layers. A file outside them is refused, naming the
key and line. The draws hold every number to the same bounds again (Swift's `held`, scene.js's reader,
both reading schema.toml), so nothing that slips past a check can hang or trap a scene.

The theme gallery (docs/dev/tools/themes/) draws every theme's scene in a browser with the same numbers:
`scene.js` is a port of both files, kind by kind, and `toml.js` reads the files. A change to a kind's
drawing goes in both. `python docs/dev/tools/themes/build.py` writes the gallery as one page with
nothing to fetch, docs/dev/tools/out/themes/index.html; `#view=today&size=pane&scheme=light&motion=off`
on its link picks what it shows.

### Motion

A layer that moves says so with its own key (`speed`, `drift`, `twinkle`, `roll`), and the scene with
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
