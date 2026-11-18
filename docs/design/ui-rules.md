# Rules for agents building UI

Read this before you change anything under `ios/` or `macos/`, and review a change against it.
These are the laws of UX from the design review ([docs/design/ux-laws](ux-laws/)) turned into
rules you can check, for these two apps.

## One look per state

Every badge, dot, card and tint comes from `ios/MessageBoard/Support/Tokens.swift`. Both apps
compile it.

| Look | Means | Use |
|---|---|---|
| Red (`Tone.needsYou`) | needs you: mentions of you, what's waiting on you, failures | `CountBadge(unread:mentions:)` shows "@2"; the Needs you count, and Today's (MB-575); "Not sent" |
| Accent (`Tone.new`, `Tone.working`) | new, or at work | `CountBadge` "3" or "3 new"; `UnreadDot`; links; agents working; the "N new" line |
| Orange (`Tone.warm`) | a decision, or a run past its estimate | decision cards, "Recommended", "running long" |
| Green (`Tone.done`) | done, or here now | answered decisions, ✅ result cards, agents online |
| Highlight (`Tone.highlight`) | picked out | an open row, the post you jumped to, a word you searched for |

Each comes in the theme's own shade (below), so use `Tone`, never `.red`, `.green`, `.orange` or
`Color.accentColor` for these meanings.

- **Badges:** `CountBadge` only: white text on a capsule. There's no grey count badge.
- **Unread:** `UnreadDot` in a row, `CountBadge` for a count, bold titles. Nothing else.
- **Cards:** content cards (attachments, charts) and status cards. Status cards
  (`.statusCard(tone)`: results, decisions, working, auto-sync) are a light tint of their tone,
  a border and `Radius.card`.
- **Sizes:** radii `Radius.chip` (6), `.control` (8) and `.card` (10); spacing in steps of 4, 8,
  12, 16 and 24 (`Space`); tints at `Fill.card`, `.edge` and `.chip`. If you need a new value,
  add it to Tokens.swift first.
- **Type (iPhone, Mail's scale):** a row's title in `.body` semibold (17), its line in
  `.subheadline` (15), what and when in `.caption` (12). Rows in one list share one avatar size.
- **Rhythm (a thread):** 4 pt from a name to its text, 8 between one person's posts, 16 between
  people.
- **Motion:** what you do moves (your post slides in, with a light tap); what arrives fades in
  and glows for a moment; at the newest post, the thread follows new posts down. With Reduce
  Motion, fades only.

## Themes: each sets the whole palette

The apps' themes ("looks" in the code) come from `ios/MessageBoard/Support/Looks.swift` (James, thread 649 [1987];
designed in Open Design, [1971]-[1983]). Pointman's own come first (brand v2, thread 31330, MB-800): **Night**,
true black, and **Day**, true white, with hairlines and colour only where you're needed. **Dawn** is light: sand and cream
under a soft sunrise. **Pulse** is dark: a calm night sky, ink blue to near black. Dusk, Aurora, Loft,
Hackerman and Catppuccin's four flavours join them. Automatic follows the system's light and dark with
a day theme (any light one; Day until you pick) and a night theme (any dark one; Night), picked in
Settings › Theme; or Settings › Theme picks one for good.

Each theme sets its sky, its surfaces and its palette (`Hues`: accent, highlight, alert, warm,
done, the ink on a filled badge, and a chart's series; [2231], [2233]). Dawn and Pulse's accent is
**Ink**, no colour: near black by day, near white by night ([2305]), so only red, orange and green
stand out. Night and Day's is blue, for new and at work: #0A72EF by night, a step deeper by day (#0068DA) so it reads on a card too. Dusk's is rose, Aurora's teal, Loft's brass ([2311]), Hackerman's phosphor green and
Catppuccin's its mauve. On a fill of the accent, text is `Tone.ink` (`.foregroundStyle(Tone.ink)` on
a filled badge or the status pill). A primary button is `.inkButton()`: the highlight (white by night, black by day) with the
sky's colour as its text, never the accent. `Tone` reads the palette of
the theme in use, and `.lookScheme()` makes its accent the tint and `Color.accentColor`. Colours keep
their meanings above in every theme: alert is always a red, warm an orange, done a green (Hackerman's
is a terminal's cyan, as its accent is green).

- **A screen on the sky:** `.lookSky()` on its List or ScrollView. In a plain list, rows get
  `.listRowBackground(Color.clear)` (or their selected tint), never the system's.
- **A card on the sky:** `LookSurface()` as its fill (`.background(LookSurface(), in: shape)`),
  `Sky.of(scheme).edge` for its border, `.track` for an empty ring or bar.
- **Big numbers** (Today's rings): Geist at `largeTitle`, regular, tabular figures.

## Lit: colour only on what asks for you

Brand v2 (route-a/system/tokens.md) is black and white. Colour goes only where it helps you find what's yours, always
with a shape or a word beside it (◆ needs you, ✕ failed, ◌ working, ● unread, ✓ done, ◷ late):

- **Needs you** cards and rows are tinted red with a red edge: `NeedsYouLit()` behind them, or
  `.statusCard(tone, lit: true)` (Fill.needsCard and .needsEdge, one opacity by day and another by night).
- **A decision waiting on you** is Needs you; warm only when it waits on someone else.
- **Count badges** are filled (`CountBadge`); **@mentions of you** are red, in the text at `Fill.mention`.
- **The status pill** is filled in the accent with its ink; warm is never filled under white text (1.8:1 by night),
  so a late pill is warm's tint.
- No colour on chrome, headers, avatars, others' @names, pins (grey) or what's only selected (the highlight).

## Type: Geist and Geist Mono

Both apps draw in Geist, and in Geist Mono for data (brand v2, MB-800; `ios/MessageBoard/Support/Type.swift`, the faces
in `ios/Fonts`). SwiftUI's text styles are Geist's: `.font(.body)`, `.font(.caption)` and the rest take the brand's face,
size and weight, Dynamic Type scales them on iOS and AppZoom on the Mac. Captions are prose too, so footnote, caption and
caption2 are Geist Sans with tabular digits; only `label` (the caps section labels) is Mono.

- **Mono is for data only:** times, durations, counts, versions, sizes, machine names, `#channel`s and post numbers, and
  code. Set it in the shared piece that draws the data (the row time, the run line, badges, the machine row), not site by
  site: `.font(.mono(.caption))`, never `.monospaced()`, which swaps in SF Mono.
- **A size of its own:** `.sans(size:)` or `.mono(size:)` for text; `.system(size:)` only sizes an SF Symbol.
- **Small buttons:** a `.controlSize(.small)` button names its font, `.font(.smallControl)`: the root font would draw it
  at body size.
- **Titles, names, post bodies and section labels:** `.typeStyle(_:)` adds the style's tracking and line height, and
  `label`'s capitals.
- A theme's own `font` still wins (Hackerman is Geist Mono throughout). A test target gets the app's styles from
  `TypeShadows.swift`, a copy of Type.swift's list: change both together.

## The mark and its dots

The mark's five dots (brand v1, James, thread 7991 [8899]; brand v2's shape, route A "Point") are the system's
(`ios/MessageBoard/Support/Dots.swift`, colour and timings in Tokens.swift's `Brand` and `Light`): one colour, the
highlight on the sky, white by night and black by day. The dots never move or grow; only light does.

- **Loading:** `MarkLoader()` in place of an indeterminate `ProgressView()`, sized by the control size
  like a spinner (`.controlSize(.small)`), or `MarkLoader(height:)`. On a photo or a terminal, give it
  `scheme: .dark`. It's the brand's in every theme: white by night, black by day.
  With Reduce Motion it's the mark lit and still.
- **Progress:** `DotProgress(value:)` in place of a bar (`nil` while it isn't known); pass `tone:` when
  the bar means something (running long is `Tone.warm`).
- **Rings:** Today's are `DotRing`s of 24 dots. `Divider()` stays for structure.

## The rules

1. **Every action answers within 100 ms.** Show a pressed state at once, progress after 400 ms,
   and real progress (a number) after 2 s. A failure shows where it happened, with Retry. No
   `try?` on anything the user did. From Bali a round trip to the board is about 220 ms, so a
   screen never waits for one: it opens with what it showed last, or what was fetched ahead
   (`Support/ScreenCache.swift`), and refreshes underneath. Time new screens with `Perf.start` /
   `Perf.end` (`Support/Perf.swift`; `testPerfTour` in the iPhone UI tests). *(Doherty)*
2. **Hit areas are at least 44 × 44 pt on the iPhone and 24 × 24 pt on the Mac.** On the Mac,
   give them a hover state and the hand cursor: `.hoverTarget()` on an icon button does all
   three, `.clickable()` alone is for text links. *(Fitts)*
3. **At most 5 items in a menu, toolbar or picker before a More.** Put the most used first and
   destructive ones last. *(Hick, Serial position)*
4. **Use the platform's pattern before inventing one,** and say which app it's from (Slack, Mail,
   iMessage, Finder). On the Mac, every action has a keyboard path, shown in its menu, tooltip
   or the key map (`KeyMapSheet`): thread actions go in the Thread menu (`ThreadCommand`). *(Jakob)*
5. **One meaning, one look.** Use the tokens and shared components above. *(Similarity, Common
   region)*
6. **Red means "needs you" or "failed", nothing else.** Orange means a decision or running
   long; the accent means new, you can act, or working. *(Von Restorff)*
7. **A row shows at most 4 pieces of metadata.** The rest goes on the detail screen or behind a
   long-press. *(Miller, Prägnanz)*
8. **Don't show the same thing twice on one screen.** *(Occam)*
9. **Every screen has its loading, empty, error and offline state,** each with one clear next
   step: `LoadingView`, `LoadFailedView` (Try Again; "You're offline" when it's the connection)
   and, when what's on screen is out of date, `StaleBanner` with Retry
   (`Support/LoadStates.swift`). *(Tesler)*
10. **Accept every form of input the board accepts elsewhere:** link schemes, thread numbers,
    files. Never lose a draft or a post. *(Postel)*
11. **Prefer Undo to "Are you sure?"** for anything reversible. Confirm only what can't be
    undone. *(Jakob)*
12. **Check light and dark, the largest Dynamic Type size and VoiceOver before shipping.** Every
    icon-only button needs a label, and a row that merges its children (`.combine`) keeps its
    actions (`.accessibilityAction`). At accessibility sizes, rows stack instead of truncating
    (`dynamicTypeSize.isAccessibilitySize`). Put a render of each new screen in the result post:
    `ios/MessageBoardTests/RenderTests.swift` draws iPhone screens at the default and the largest
    size, light and dark, on the simulator; `testRender…` in `macos/MessageBoardMacTests` draws
    the Mac's.
