# Local changes to the vendored gpui

This is gpui 0.2.2 from crates.io, with the changes below. Bumping gpui means carrying each one over, or checking
that upstream now does the same, before this copy is replaced. `diff -ru` against the crate in
`~/.cargo/registry/src/*/gpui-0.2.2` shows them all; nothing else differs.

## Dependencies (a bump that drops one brings an advisory back)

| File | Change | Why |
|---|---|---|
| `Cargo.toml` | taffy `=0.9.0` → `=0.16.1` (gpui 0.3.0's) | taffy 0.9 pulls grid 0.18.0 (CVE-2026-42199); 0.16 has no grid dependency |
| `src/taffy.rs`, `TaffyLayoutEngine::compute_layout` | The measure closure takes taffy 0.16's `LayoutInput` and wraps the same measuring in `taffy::compute_leaf_layout` | taffy 0.16's measure function lays the leaf out itself; `compute_leaf_layout` is what 0.9 ran around it. gpui 0.3.0 does the same |
| `src/taffy.rs`, `to_taffy` for `Style` | `align_items`, `align_content` and `justify_content` are `unwrap_or_default()` | taffy 0.16 has no `None` there: its default (`NORMAL`) resolves as 0.9's `None` did. gpui 0.3.0 does the same |
| `src/style.rs`, `From<AlignItems>`, `From<AlignContent>` | Taffy's alignment constants (`Self::START`) for its old variants (`Self::Start`) | taffy 0.16 made them structs with constants. gpui 0.3.0 does the same |

gpui_util 0.2.2 is patched too, at `macos-next/patches/gpui_util`, with git2 taken out (RUSTSEC-2026-0183/0184). Both go
when this copy moves to gpui 0.3.0, whose gpui_util has no git2 and whose taffy is 0.16.1.

## Fixes (behaviour: a bump that drops one brings the bug back)

| File | Change | Why | Commit | Test that catches it |
|---|---|---|---|---|
| `src/elements/list.rs`, `ListState::bounds_for_item` | A bottom-aligned list that follows its end is measured from its foot | Following the end, the list keeps no scroll top of its own (`logical_scroll_top` reads as the item count), so upstream gave no item bounds. Next found no post under the pointer, so a thread at its newest post had no hover and no react button (VEL-73) | 6af6a598 | `next-posts`: `at_the_newest_the_post_under_the_pointer_is_hovered_without_a_scroll`; `pointman-next`: `at_the_newest_the_pointer_shows_the_quick_reactions_and_a_tap_reacts` |
| `src/platform/mac/window.rs`, `window_did_change_key_status` | The window's lock is let go before `resignKeyWindow` | A spurious `windowDidBecomeKey` (while AppKit restores a window behind a keychain prompt) calls `resignKeyWindow`, which posts `windowDidResignKey` straight back into this lock: the app froze at launch | 5f39462b | none headless (needs a real window and a keychain prompt) |
| `src/elements/text.rs`, `clamp_lines` | Every `line_clamp(n)`, at a known width, cuts its last line and ends it in "…" (`text_ellipsis`'s suffix, else "…") | Upstream's clamp stops wrapping at its last line and leaves all the rest on it, so the box clips it mid-letter; its `text_ellipsis` truncated the whole text to one line's width first. Today's waiting cards showed "…to take o" (VEL-75); Swift's lineLimit ends every clamp in "…" (VEL-65) | c811adf9, VEL-65 | `next-panes`: `a_cards_second_line_ends_in_an_ellipsis_inside_the_card`, `next-ui`: `tests/text_fit.rs` (`a_clamp_with_no_ellipsis_ends_its_last_line_in_one`, `a_styled_clamp_ends_its_last_line_in_an_ellipsis`) |
| `src/elements/text.rs`, `TextLayoutInner::truncate_width` | A text's layout is kept only for the width it was cut at; the cut starts again from the whole text and its runs | Text that doesn't wrap kept its first layout, measured before its column's width was known, so a one-line `truncate()` ran under the column's edge, clipped mid-word with no "…": the thread list's second line, the sidebar, the toolbar (VEL-65) | VEL-65 | `next-ui`: `tests/text_fit.rs` (`a_one_line_truncate_ends_in_an_ellipsis_at_its_columns_edge`) |
| `src/elements/text.rs`, `fit_one_line`; `src/text_system/line_wrapper.rs`, `truncate_line`, `letters_width` | A one-line truncate whose letters add up to at most 25% over its box is shaped whole, and its shaped width decides whether it's cut, and where; letters are counted a grapheme cluster at a time, and a cut never splits one. Text further over is cut as upstream does, never shaped whole | Upstream adds up each code point laid out alone, without kerning, so a text in a box exactly its own shaped width added up wider and lost its end: the band title drew "Workflo…" at 200%. A flag counted as its two regional indicators (VEL-79) | VEL-79 | `next-ui`: `tests/text_kerning.rs` (Core Text: `a_word_in_a_box_its_own_shaped_width_isnt_cut`, `a_flag_and_a_word_in_a_box_their_own_width_arent_cut`, `a_family_emoji_label_in_a_box_its_own_width_isnt_cut`, `a_cut_never_splits_a_flag`) |
| `src/text_system/line_wrapper.rs`, `is_word_char` | "…" (U+2026) is a word character, as Zed's "⋯" is | Upstream breaks a line before any "…", so a word's "…" could wrap onto a line by itself: a folded post in a narrow panel (VEL-65) | VEL-65 | `next-ui`: `tests/text_fit.rs` (`a_words_ellipsis_wraps_with_it`) |
| `src/text_system/line_layout.rs`, `CacheKey` | A wrapped line's cache key carries its `max_lines` | A line wrapped with no clamp was handed back to a clamped text, which then wrapped more lines than its clamp and panicked in `shape_text` (`max_wrap_lines - wrapped_lines`) (VEL-70) | dfb4522b | `next-keys-smoke`: the `g_files_*` and `g_media_zoom` scenarios |

## Speed (a bump that drops one makes Next slower, not wrong)

| File | Change | Commit |
|---|---|---|
| `src/text_system/line_layout.rs` | Shaped and wrapped lines kept past gpui's two-frame window (`retained`, `retained_wrapped`, at most 20,000 each, emptied past that); `POINTMAN_NEXT_KEEP=0` turns it off | 3cfeb4de, 3a165b3a, 5d62408d |
| `src/window.rs` | `Window::redraw_in_this_frame(view_id)`: a cached view changed during a draw draws afresh in that frame (VEL-61) | c86387c0 |

## Measuring (only the bench and the frame-time tests use these)

| File | Change | Commit |
|---|---|---|
| `src/frame_stats.rs` (new), `src/gpui.rs` | Frame marks, spans and counts read by Next's bench (`POINTMAN_NEXT_BENCH`, VEL-56) | 1c0cdb11, 50403cc7, 625e9cf7 |
| `src/window.rs`, `src/view.rs` | `frame_stats` tick, draw done, present done, render counts, layout and paint spans | 1c0cdb11, 625e9cf7, 635c42b7 |
| `src/elements/list.rs`, `src/platform/mac/{dispatcher,metal_atlas,text_system}.rs`, `src/text_system/line_layout.rs` | `frame_stats` spans and counts only | 625e9cf7, 5d62408d |
| `src/platform/test/platform.rs` | `GPUI_TEST_TEXT=mac` shapes a test window's text with Core Text, for headless frame times (VEL-61) | c53e849e |

## Packaging

`Cargo.toml` has no `[[example]]` entries: the crate's `examples/` folder isn't vendored.
