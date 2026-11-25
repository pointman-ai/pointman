# Keys-smoke scenarios: SwiftUI → Pointman Next

The SwiftUI app's keys-smoke (`macos/Tools/keys-smoke`) has **83 scenarios**: the 27 numbered sections
of its default run (`main.swift`) and its 56 `KEYS_SMOKE_ONLY` groups. Each is one or more GPUI tests in
`src/scenarios.rs` (140 in all), named for it: `sNN_…` for a section, `g_<group>_…` for a group. A scenario Next has part
of is split: what Next has is a test, the rest `#[ignore = "needs …"]`.

Status on 2026-11-07 (round 4, s08 by keys, and the rounds since; round 17 took 8 off ignore: Show more, the status pill, ⇧F Show in Finder, the image's zoom, a pane's instructions, a post's machine by ⌥⌘L, a member's Traces kept for and Today's cards by clicks; round 18: side threads (inside their thread's panel or in their own, read, answered, kept), h/l ring a post's items, ⇧↩ and q quote it, a link lands on its post; round 19, the first writes: pinning and unpinning with Undo, following a side thread, the banner's Stop, and the New Thread, New Channel and New Direct Message sheets; round 20: a task's move and a Timeline bar's ends, with Undo, and an owner's Traces kept for; round 21: Settings › Extensions' GitHub sheet and MCP server form, and a machine's Keep awake by keys, the owner's and a member's; round 22: a workflow's Space and d d from the list; round 23: switching a workflow on and off, T's dry run, a file's Share… and Delete…, and their refusals, the workflow editor, and Files' More menu): **94 pass, 0 fail, 46 ignored** on the Mac (`cargo test -p next-keys-smoke`;
`-- --include-ignored` runs the ignored ones too, and each fails with what it needs). Round 4 sorted the ignored into
(a) what Next has and only needs hosting or wiring, and (b) what Next doesn't have yet (below), and made every (a) pass:
**(a) 10 pass, 0 fail, 0 ignored; (b) 63 ignored.** Round 3 (44 pass, 0 fail, 68 ignored) added the terminal beside the thread (vel29/term2's,
merged): 5, 7 and 8's terminal parts, 8f and 11's terminal zoom run on the Mac (ignored elsewhere: Ghostty's view is the
Mac's); each thread panel's posts and reply box in the tree at once, scoped by its panel (`s08_two_thread_panels_both_in_the_tree`);
and Open a Reference… (⌥⌘L, `app/src/refs.rs`), its thread and channel parts. Round 2 was 34 pass, 0 fail, 72 ignored;
round 1, 20 pass, 3 fail, 79 ignored.
`macos-next/scripts/keys-smoke-ax.sh` runs the ones whose result shows in the accessibility tree through agent-desktop.

| Swift scenario | Swift source | keys | focus starts | what must happen | Next test | status |
|---|---|---|---|---|---|---|
| 1 | main.swift:4121 | letters, `ctrl+w x`, `shift+enter`, `opt+enter` | reply box | letters type; ⌃W then a letter types the letter; ⇧↩ ⌥↩ break the line | `s01_letters_type_in_the_reply_box` | pass |
| | | | | | `s01_ctrl_w_then_a_letter_types_the_letter` | pass |
| | | | | | `s01_shift_enter_and_opt_enter_break_the_line` | pass |
| 1b | main.swift:4149, 3102 | `escape`; vim: `b d w u 0 c w y i w p`, `enter` | reply box | vim off: Esc leaves for the posts; vim on: normal mode, edits, ↩ sends | `s01b_esc_leaves_the_reply_box` | pass |
| | | | | | `s01b_vim_keys_in_the_reply_box` | pass: Esc, the block, b dw u 0 cw yw p, ↩ sends |
| 1c | main.swift:4224 | none | posts | Show more stays open through an edit, a new post, reopening | `s01c_show_more_stays_open` | pass: a long post folds after 8 lines (next-posts' fold.rs), its `fold-post` opens it (399 → 900 pt), open through its ask answered (as tall down to its options; the card's Other… row goes, as Swift's), a status line and a post coming in, and the thread opened again; Show less folds it back to 399 |
| 1d | main.swift:4349 | pastes, `z`, `shift+enter` | reply box | every paste goes in whole, no stall over 3 s | `s01d_a_paste_goes_in_whole` | pass |
| 1e | main.swift:4297 | clicks | a thread panel | Other… opens its field, not the picture; a face opens the profile | `s01e_decision_card_other_click` | ignored: decision cards' Other… field and profiles |
| 1f | main.swift:4305 | `shift+enter`, `opt+enter` | decision card's field | ⇧↩ ⌥↩ are new lines, not a send | `s01f_decision_card_own_words_newlines` | ignored: decision cards' Other… field |
| 1g | none (Next's own, VEL-158) | `2`, `escape`, `1 enter`, `2 enter` | a decision's post, in its thread and its side thread | a number picks its option, Esc lets go, ↩ sends it as a click does | `s01g_decision_number_keys` | new: not run yet |
| 2 | main.swift:4446 | `j`, `k k`, `shift+g`, `g g`, `l`, `enter` | thread list | j/k move, G bottom, gg top, l into posts, ↩ reply box | `s02_thread_list_keys` | pass |
| | | | | | `s02_enter_on_the_list_replies` | pass |
| | | | | | `s02_l_goes_into_the_posts` | pass |
| 3 | main.swift:4473 | `ctrl+w v`, `ctrl+w h` | a panel | ⌃W v adds a panel, ⌃W h moves left | `s03_ctrl_w_v_and_h_panels` | pass |
| 4 | main.swift:4489 | `cmd+b` ×2, `cmd+d` | a panel | ⌘B hides and shows the sidebar; ⌘D opens a panel | `s04_cmd_b_hides_and_shows_the_sidebar` | pass |
| | | | | | `s04_cmd_d_new_panel` | pass |
| 5 | main.swift:4519 | `ctrl+w`, `ctrl+c`, `cmd+d` | terminal | the terminal keeps ⌃W ⌃C; ⌘D still splits | `s05_terminal_keeps_ctrl_w_and_ctrl_c` | pass (Mac) |
| 6 | main.swift:4542 | `cmd+e`, `cmd+d` | a panel | your key for New Panel (⌘E) works, ⌘D no longer | `s06_your_key_for_new_panel` | pass |
| 7 | main.swift:4563 | `opt+h`, `opt+l`, `ctrl+w` | panel, reply box, terminal | ⌥H ⌥L from config.updated move the keys | `s07_your_opt_h_opt_l_move_the_keys` | pass |
| | | | | | `s07_your_opt_h_from_a_terminal` | pass (Mac): the terminal beside the panels; ⌥H gives the keys to the panel left of it |
| 8 | main.swift:4605 | `opt+h` ×3 | right thread's reply box | ⌥H lands in the left thread, reply box to reply box | `s08_typing_goes_with_the_focus` | pass |
| | | | | | `s08_from_a_terminal_to_the_left_reply_box` | pass (Mac) |
| | | | two thread panels | both threads' posts and reply boxes in the tree, each named, scoped by its panel; a tree click reaches its own panel | `s08_two_thread_panels_both_in_the_tree` | pass |
| | | `ctrl+w>v`, `1`, `ctrl+shift+cmd+left`, `ctrl+w>h`, `g>g`, `j` | the posts | the same two thread panels by keys alone, as keys-smoke-ax.sh presses them | `s08_two_thread_panels_by_keys` | pass |
| 8b | main.swift:4638 | `escape`, drags | header | panels in the header; title click selects; no window drag | `s08b_panels_in_the_header` | ignored: panels raised into the window's title bar (a test window has none) |
| 8c | main.swift:4732 | none |  | the title bar's drag region leaves out raised panels | `s08c_title_bar_drag_region` | ignored: panels raised into the window's title bar (a test window has none) |
| 8d | main.swift:4753 | none |  | full screen: panels under the toolbar | `s08d_full_screen_panels` | pass: ⌃⌘F in and out, the panels' tops kept (Next raises no panels into a toolbar) |
| 8c (2) | main.swift:4794 | `ctrl+shift+cmd+left` | empty panel's picker | the empty panel moves; × closes it | `s08c_empty_panel_moves` | pass |
| 8d (2) | main.swift:4830 | `2`, `1` | picker | a picker's numbers pick its rows | `s08d_picker_numbers` | pass |
| 8e | main.swift:4871 | `4` | empty panel's picker | 4 picks Terminal; terminal panels draw their own shells | `s08e_many_terminal_panels` | ignored: terminals as panels of their own (Next's one terminal sits beside the panels, not in a tile) |
| 8f | main.swift:4905 | clicks | thread panel | an agent's terminal: read-only panel, Take over / Give back | `s08f_agent_terminal_beside_its_thread` | pass (Mac): the agent's session beside its thread, read-only, Take over / Give back |
| 9 | main.swift:4958 | none |  | a web link opens a page panel or the browser | `s09_links_open_in_a_page_panel` | ignored: the page panel (a native web view in a panel) |
| 10 | main.swift:4984 | `ctrl+cmd+n`, `shift+cmd+y`, `escape` | nothing | ⌃⌘N to Today's todo field; ⇧⌘Y history | `s10_today_by_keys` | pass: Today in the middle column (next-today), the fixture's core takes the todo; Air: keys-smoke-ax.sh |
| 11 | main.swift:5007 | `cmd+=` `shift+cmd+=` `cmd+-` `cmd+0`, `opt+cmd+r`, `shift+cmd+i` | nothing, reply box, list | View menu items/titles/keys; zoom steps to 200%; ⌥⌘R reply; ⇧⌘I inbox; terminal font | `s11_the_view_menu` | pass |
| | | | | | `s11_the_view_keys` | pass |
| | | | | | `s11_zoom_steps` | pass |
| | | | | | `s11_opt_cmd_r_replies_and_shift_cmd_i_is_the_inbox` | pass |
| | | | | | `s11_terminal_font_zoom` | pass (Mac) |
| 12 | main.swift:5223 | `y`, mouse | post text | select and copy text, tables, code; y copies the post | `s12_select_and_copy_post_text` | ignored: text selection in posts and post.copy_text (y) |
| 13 | main.swift:5355 | `j`, `e`, `enter` | Needs you | ↩ presses a record's button; e keeps or dismisses | `s13_needs_you_records_by_keys` | ignored: Needs you's records (need records, needs.complete, list.done) |
| 13x | main.swift:5416 | clicks |  | sidebar look; a new panel where there's room; zoomed clicks | `s13x_clicks_at_150` | pass |
| | | | | | `s13x_sidebar_look_behind_other_windows` | ignored: a window behind others, its look read from a frame |
| | | | | | `s13x_a_new_panel_where_theres_room` | pass |
| 14 | main.swift:5556 | `j`, `enter`, `delete`, `e` | Needs you | ↩ approves after the owner's check; ⌫ denies; e dismisses | `s14_approvals_by_keys` | new (VEL-105), not run yet |
| newest | main.swift:270 | none | thread panel | a long thread opens at its newest post and stays there | `g_newest_post_in_sight` | pass: read from the tree, through resizes and a new post |
| drop | main.swift:649 | `cmd+d`, `cmd+w` | thread + page panel | Rota dropped on a page panel's halves | `g_drop_on_a_page_panel` | ignored: the page panel (a native web view in a panel) and dropping on it |
| media | main.swift:1033 | `cmd+=`, `cmd+0`, scroll, double-click | file viewer | zoom an image at the pointer; ⌘= ⌘0 the image only | `g_media_zoom` | pass: a wheel zooms at the pointer at 100%, 150%, 75%, the page still; a double-click fits; ⌘= ⌘0 the image's, the app at 100%; at fit the page scrolls; a thread's inline image scrolls the thread |
| | | | | | `g_media_zoom_video_and_pdf` | ignored: a video's frame and a PDF zoom in AVKit's and PDFKit's own views, which a test window can't host |
| files | PanelRoutes.swift:36 | none | two thread panels | a member link opens a profile panel | `g_files_profile_panel` | ignored: profiles (a profile panel) |
| market | main.swift:2106 | `c a m enter`, `i h t / delete b`, `shift+cmd+x` | Extensions search | Extensions by keys; ⇧⌘X; sidebar lists open as panels | `g_market_extensions_by_keys` | ignored: the Extensions marketplace (go.extensions) |
| updates | Updates.swift:9 | `enter`/`escape` on the prompt, `ctrl+cmd+u` | reply box, prompt | a ready build waits for a half-typed reply | `g_updates_prompt` | pass: check and prompt only (no Restart Now: Next fetches and installs nothing yet), the fixture's list; Air: keys-smoke-ax.sh |
| stills | main.swift:67 `capture()` | `kill -USR1 <pid>` | any | with `POINTMAN_NEXT_STILLS=<dir>`, each open window writes `<dir>/<window>-<unix ms>.png` of itself and prints its path; no Screen Recording, no focus taken | `g_stills_on_sigusr1` | AX only (keys-smoke-ax.sh, Air): a test's window has no window server; app/src/stills.rs tests the names, the signal's pipe and the PNG writer |
| control banner | Control.swift:230 | none | sidebar | core's `pane.controlled` for this Mac opens the banner, not for another Mac; Stop | `g_controlled_banner` | pass: Stop ends the grant at once (ControlPane with no grant), and one core turns down brings the banner back saying why; its own window that leaves the keys where they are; Air: keys-smoke-ax.sh, with a grant from POINTMAN_NEXT_CONTROLLED |
| sidebar panels | MainWindow.swift:749 | `j`, `l` ×2, `opt+cmd+1`, `enter` | sidebar | Pinned and Machines rows open their panels (j only points; again brings it forward); Machines red until looked at | `g_sidebar_panel_rows` | pass: Next-only (the Mac app's main.swift:2305 does Needs you's and Extensions' rows); Air: keys-smoke-ax.sh |
| node | main.swift:2738 | none |  | This Mac's node registers, names, settings | `g_node_this_mac` | ignored: This Mac's node |
| profiles | main.swift:3015 | `tab` | reply box | Tab completes /spawn --profile, then the profile | `g_profiles_spawn_tab_completion` | ignored: /spawn completion in the reply box |
| replies | main.swift:3380 | `k enter`, `i`, `shift+g q`, `f` | posts | ↩ opens a side thread; i types; Q quotes; F follows | `g_replies_side_threads` | pass: ↩ on a post with a side thread opens it inside the thread's panel to read, at its newest; i types in its box; the reply is posted in it, answering its root, not in the main stream; ⌥⌘← to the thread's half, q quotes there |
| | | | | | `g_replies_follow` | pass: F and the side thread's Follow follow it at once (CreateFollow, DeleteFollow), its header says Following, a refusal goes back saying why |
| sidelong | SideLong.swift:102 | `enter` | side thread reply box | a long paste posts whole in a side thread | `g_sidelong_side_thread_paste` | pass: the 40-line paste goes in its box whole and is posted in the side thread; its half never empty as it's sent; your post in sight at its end, folded as a long post; Show less leaves it in sight |
| control | Control.swift:77 | `ctrl+cmd+r`, `escape escape` | screen pane | take and give back control of a Mac | `g_control_screen_pane` | pass: on the fixture's screen pane (POINTMAN_NEXT_SCREEN_PANE), the switch forced on (off by default until a live session is checked); keys go to the Mac as codes, none to the window; Esc Esc and ⌃⌘R give them back |
| sideinpanel | SideInPanel.swift:16 | `opt+cmd+arrows`, `shift+cmd+o`, `cmd+w` | side thread | a side thread inside its thread's panel | `g_sideinpanel_side_thread_keys` | pass: ↩ on a post with none starts one inside its panel, typing; beside the thread when the panel's 660 pt or wider, else under it; ⌥⌘← → (⌥⌘↑ ↓ stacked) between the halves; ⇧⌘O to a panel of its own, which stays when the thread's panel shows another thread while one inside closes; ⌘W closes the one inside |
| signinkeep | SignInKeep.swift:164 | `/github add`, `enter`, `escape` | reply box | the sign-in form outlives its page | `g_signinkeep_sign_in_form` | ignored: the reply box's sign-in form and the page panel |
| tracekeep | TraceKeep.swift:43 | `right`, `left`, `enter`, `escape` | Settings | trace retention by → ←, confirm when shorter | `g_tracekeep_a_members_row_reads` | pass: Privacy & Security, → ↓ to Traces kept for: it reads the workspace's 90 days, → changes nothing, ← goes back to the pages |
| | | | | | `g_tracekeep_an_owners_changes` | pass: as the owner, → a year, → Forever (UpdateWorkspace traceDays 365, then 0 as itself), → again stays; ← to a year asks first (a dialog): Esc cancels and sends nothing, ← and ↩ send 365; one core turns down goes back at the next poll, saying why in the window's status line and in Settings. Next has no privacy policy link under the row, so Swift's third check (↓ to the link) isn't here |
| awake | AwakeKeys.swift:58 | `2`, `4`, `z`, `enter`, `escape` | Settings › Machines | Keep awake's modes by keys | `g_awake_keep_awake_keys` | pass: one machine's Keep awake page at once; as its approver, 2 and 4 send keepAwake.mode with the version read (v1, then v2), ↓ to Off and Return picks it, Z lets it sleep an hour (keepAwake.session, awake false), ⌫ on the session ends it, Esc and ← go back to the pages, S opens the date row and Esc folds it; the member's half is its own test |
| | | | | | `g_awake_a_members_machine_reads` | pass: a member on a machine nobody approved: its page by keys, 3 and Z change nothing and send nothing |
| settings | SettingsKeys.swift:9 | `down j k up`, `ctrl+tab`, `/`, `escape` | Settings sidebar | pages by arrows and jk; rows; search; sheets | `g_settings_window` | pass |
| | | | | | `g_settings_keys` | pass |
| | | | | | `g_settings_rows_by_keys` | pass |
| | | | | | `g_settings_github_and_mcp_sheets` | pass (12b): → into Agents & Extensions is GitHub, ↩ opens its sheet and the sheet's ↩ closes it; ↓ ↓ ↓ through linear and notion to Add MCP Server…, ↩ opens the form on Name, ↩ types "git", ↩ goes on to Connects by, → makes it a command, ↓ is Command; Esc cancels back to Add; ↩ on notion opens its form on Connects by, Esc back to it. Next's GitHub row names no links, so Swift's ↓ past GitHub's link isn't here; saving and removing write to the board (next-settings' mcp_form tests) |
| sideheader | SideHeader.swift:13 | none | side thread | its header stays at the panel's top | `g_sideheader_stays_put` | pass: 20 replies; it opens at the newest; its header, Follow in it, at the top of its half at the newest, at its root (g g) and back (G), at 100% and 150% |
| tasks | main.swift:3210 | `k k t`, `enter`, `cmd+i`, `space` | posts | T opens the post's task card | `g_tasks_task_card_from_a_post` | ignored: the task card from a post (post.task) |
| search | SearchTasks.swift:53 | `cmd+f`, `AGC-16 enter`, `cmd+k` | search field | a task ref opens its card; ⌘K puts it first | `g_search_tasks_and_jump` | pass (Air f2b9580a): in the ⌘K bar (VEL-75 b, app/src/search.rs): ⌘F to the bar, VEL-44 Go to's first row at once and the first result once typing pauses, ↓ onto Go to, ↓ j through it into the results and ↑ k back, ↑ from the top to the bar, ↩ goes to Go to's first (its card on its board) and empties the bar, Esc empties it, Esc again back where the keys were |
| | | | | | `g_search_jump_to` | pass (Air f2b9580a): ⌘K's half in the bar, no sheet: a ref typed whole is Go to's first, picked; a channel (the bar empty, its list back); a thread's title opens it with the keys in its reply box; ⌘K then Esc back to the reply box; Air: keys-smoke-ax.sh |
| | | | | | `g_search_bar_where_and_what` | pass on the m4 (positions from the window's rects: the thread's column has no node): the bar in the band over the thread with one panel, centred on the thread; at the top of the list column with two (⌃W v); Go to, the chips and the key line in the tree under it; the chips inside the column in an 820 pt window, on two lines; VoiceOver's press on a Go to row goes there; from Files the list column comes back beside it while searching, ↓ gives it the keys, Esc Esc leaves Files alone |
| | | | | | `g_search_bar_takes_the_panels_mark` | pass on the m4: the keys in the posts mark their panel; ⌘K: no panel's mark (nor a column's keys edge) while the bar has the keys; Esc: the posts have them again, marked; the same with two panels (⌃W v, ⌃W h), the bar at the list column's top |
| | | | | | `g_search_bar_leaves_a_narrow_band` | written (VEL-75 b, the 200% strip over ⋯): the bar never under its floor (icon, a few words, ⌘K); a band too narrow for it and its room at both ends sends it to the list column's top, ⋯ never under it: an 820 pt window at 100%, the Air's 1470 pt at 200% (⌘K and words keep it there with the keys); 1920 at 100%: back in the band, centred on the thread; beside Telemetry with no list column: centred on the band and clear of the screen's title at 1920 pt/100% and 1470 pt/200%, folded to its button at the band's right end at 820 pt/200%, ⌘K or VoiceOver's press gives it the keys at the list column's top, Esc folds it again |
| | | | | | `g_search_bar_on_a_channel_with_panels` | pass on the m4: one panel: the bar in the band; two (⌃W v): its button in the sidebar's toolbar, the panels still up in the header; ⌘K, a click and VoiceOver's press give the bar the keys at the list column's top, Esc folds it again and the panel has the keys; the sidebar hidden or full screen: the bar in the band |
| | | | | | `g_search_bar_leaves_a_channels_narrow_band` | pass on the m4: a channel in an 820 pt window at 200%: the bar's button beside ⋯, neither cut nor under it; ⌘K, Esc; wide at 100%: the bar in the band |
| jumps | main.swift:3517 | `cmd+j`, `opt+cmd+u` | posts | a link lands on its post, on screen, marked | `g_jumps_post_links` | pass: pointman:// and messageboard:// links to a post land on it, selected, on screen, marked with the 3 pt bar down its leading edge, the accent's with the keys in the posts (VEL-75's c: one mark, grey while the keys are elsewhere; j then moves it to the post below): in the open thread; again after ⌘J; 290 posts back, and forward again over posts not drawn yet; in another panel's thread (that panel focused, none opened); a gone post's line in Swift's words. On next-board's `add_jump_threads` (Swift's own core: 5000 of 300 posts, 6000 of 30, 5401 gone). Next reads a thread whole (next-live's ListPosts, every page), so "further back than the loaded page" is far up a list whose rows aren't drawn yet |
| | | | | | `g_jumps_side_threads` | pass: a link to a post in a side thread opens the side thread inside the thread's panel at that post, named for its post; ⌥⌘U selects that post in the thread, the keys there |
| pickers | PickerKeys.swift:10 | `4`, `down down enter`, `2`, `escape` | What goes here? | the Terminal picker by keys | `g_pickers_what_goes_here` | ignored: terminals as panels of their own and the Terminal picker (machines) |
| opens | OpenMarks.swift:16 | `shift+y`, `k`, `g g` | thread list | an opened thread lands on its newest or first unread post | `g_opens_open_marks` | ignored: saved layouts (the pane area's: vel29/term2) and the post mark |
| read | ReadCards.swift:34 | `enter`, `delete` | read card | ↩ approves after its 12 h check; Approve off on a kind Next can't sign; ⌫ denies (no sheet in Next, so no Esc) | `g_read_approval_card` | new (VEL-105), not run yet |
| clicks | CardClicks.swift:374 | clicks | lists and cards | a click on a card's words opens it | `g_clicks_on_a_thread_rows_words` | pass |
| | | | | | `g_clicks_on_inbox_rows` | pass |
| | | | | | `g_clicks_on_todays_cards` | pass: a Waiting on you card and Done today's linked line open their thread on a click on their words and on their padding, Today staying |
| | | | | | `g_clicks_on_other_cards` | ignored: Needs you's records, search results, task cards |
| refposts | RefPosts.swift:15 | `shift+2`, `p`, `u`, `t`, `w` | sidebar, posts | @ opens mentions; P U T W open what a post refers to | `g_refposts_mentions_and_post_refs` | ignored: sidebar.mention and post.author, replied_to, task, workflow |
| navkeys | NavKeys.swift:17 | `opt+cmd+left/right`, `ctrl+w h/l`, `escape`, `h`, `l`, `enter`, `shift+enter`, `q` | posts, reply box, list, sidebar | the keys move panel → list → sidebar and back; Esc reply → posts | `g_navkeys_columns` | pass |
| | | | | | `g_navkeys_panels` | pass |
| | | | | | `g_navkeys_post_items_and_quote` | pass: l rings the Every block thread's first post's 7 items, saying each ("Velocity's profile, 1 of 7", its VEL-29 and VEL-2 chips, its page's, then https://spacesheep.dev, @james and link in its words), round to the face, h back; the ringed one drawn with a ring and in the tree (`post-item-ring`, named as said); ↩ opens it as a click does (@james: "Profiles: not in Pointman Next yet"; VEL-29: its card asked for); Esc lets it go ("Back to the post"), then Esc is the post's again; j leaves the ring behind; ⇧↩ and q answer the selected post, its quote over the reply box |
| | | | | | `g_navkeys_side_threads` | pass: ↩ opens a post's side thread to read (its newest picked), ↩ on a reply answers in its box, Esc up to its posts and k the newest; ↩ on a post with none starts one; after Esc lets a ring go ↩ is the post's side thread; in a side thread l rings a reply's face and the mention in its words, ↩ opens it |
| refs | Refs.swift:13 | `opt+cmd+l`, `enter` | list, sidebar, post | ⌥⌘L lists references; ↩ opens one | `g_refs_row_names_its_channel_once` | pass |
| | | | | | `g_refs_header_names_its_channel_first` | pass |
| | | | | | `g_refs_typed_words_and_numbers` | pass |
| | | | | | `g_refs_says_why_where_it_has_none` | pass |
| | | | | | `g_refs_sidebar_you_and_your_profile` | ignored: profiles |
| | | | | | `g_refs_post_machine_opens_machines_at_it` | pass: ⌥⌘L on a selected post is "<author>'s post": its author (whose row says profiles aren't in Next yet; ↩ there leaves the picker up and says so), its machine, its tasks; `mac` ↩ opens the Machines panel at mac-m4 |
| | | | | | `g_refs_post_tasks_and_author` | ignored: task cards and profiles (their rows say so) |
| finder | Finder.swift:33 | `g>g`, `j`, `shift+f` | posts, file page | ⇧F reveals the file in Finder | `g_finder_show_in_finder` | pass: in the watched folder with one of its sizes, ⇧F on the post and on its page reveal it (recorded); another size, missing, no file: says so; gone: Show in Finder goes |
| sidebar | main.swift:789 | `g g j k f`, `n r m u`, `d d`, `shift+j/k`, `opt+cmd+1` | sidebar | move, fold, group, rename, delete, restore; ⌥⌘1 | `g_sidebar_keys` | pass |
| | | | | | `g_sidebar_editing` | ignored: sidebar editing (sidebar.new_group, move, rename, delete, undo) and Extensions |
| todaybadge | TodayBadge.swift:11 | none | sidebar | Today shows Needs you's red badge while something waits | `g_todaybadge_waiting_on_you` | ignored: needs_you.changed events and Today's Waiting on you setting |
| projects | main.swift:2485 | `opt+cmd+1`, `k k enter`, `down`, `escape` | sidebar | ↩ opens a board; cards take keys; Esc back | `g_projects_board_keys` | pass |
| | | | | | `g_projects_board_extras` | ignored: the Roadmap, post.task (T), project settings (⌘I) and k/j on the board |
| | ProjectBoard.swift:323, GanttChart.swift:822 | `down`, `cmd+right`, AX Increment, Decrement | board card, Timeline | a card's move and a bar's ends write to the board, with Undo | `g_projects_writes` | pass: ⌘→ moves the card at once (TransitionTask), Undo is core's UndoMove; a bar's end moves a day by its node (UpdateTask at the revision read, `work.target` in the mask), Undo puts the day back; a refusal goes back at the next poll, why in the toast where Undo was. Not here: Swift's four named actions on the bar ("End a day later"…) are each end's Increment and Decrement |
| archive | Archive.swift:71 | `shift+cmd+a`, `escape`, `enter` | sidebar | ⇧⌘A archives a project after asking; restores | `g_archive_projects` | ignored: project archiving (⇧⌘A) in the sidebar |
| needsmenu | NeedsMenu.swift:141 | `cmd+enter`, `cmd+delete` | Needs you | Mark Complete and Dismiss by keys and menu | `g_needsmenu_complete_and_dismiss` | ignored: Needs you's records (needs.complete, needs.dismiss) |
| chrome | Chrome.swift:18 | none |  | each theme's chrome colour | `g_chrome_theme_chrome` | ignored: the themes' chrome colours on the window |
| threadmenu | ThreadRowMenu.swift:65 | `cmd+delete`, `shift+cmd+u`, `cmd+enter` | thread list | a row's menu and its keys | `g_threadmenu_row_menu_and_keys` | ignored: the thread row's menu (needs.dismiss, needs.complete on a row) |
| pinned | PinnedKeys.swift:38 | `shift+p`, `opt+shift+p`, `enter`, `delete` | posts, Pinned | pin and unpin; the Pinned panel | `g_pinned_posts` | pass: ⇧P ⌥⇧P pin at once with Undo (PinPost, UnpinPost), the post's mark, ⌫ in Pinned; a refusal goes back saying why. Not here: a post's right-click menu (Next has none) |
| paneldrag | PanelPickup.swift:28 | `escape`, drags | panels | every panel kind drags onto the thread | `g_paneldrag_every_panel` | pass: by the bar, onto the side nearest the pointer; Esc cancels |
| taskclose | TaskClose.swift:113 | `opt+cmd+x`, `opt+cmd+o`, `opt+cmd+delete` | board card | close as not needed, duplicate; delete | `g_taskclose_close_and_delete` | ignored: task closing keys on the project board (⌥⌘X ⌥⌘O ⌥⌘⌫) |
| termcopy | TermCopy.swift:11 | mouse | terminal panel | copy on select | `g_termcopy_copy_on_select` | ignored: needs a native terminal view (copy on select is Ghostty's view's, on mouse-up; its rule is tested in next-terminal host.rs) |
| linktask | LinkTaskKeys.swift:55 | `shift+t`, `escape`, `enter` | posts | Link to Task by keys | `g_linktask_link_to_task` | ignored: Link to Task (post.link_task) |
| movetask | MoveTaskKeys.swift:167 | `opt+cmd+p`, `enter` | board card | move a task to another project | `g_movetask_move_to_project` | ignored: Move to Project (⌥⌘P) on the project board |
| refcards | RefCards.swift:81 | `opt+cmd+l`, `enter` | board card | a card's references | `g_refcards_card_references` | ignored: a card's references on the project board (task cards, profiles) |
| panelfocus | PanelFocus.swift:9 | `opt+h`, `opt+l` | trace panel | one mark, where the keys are | `g_panelfocus_one_mark` | pass |
| tracefocus | TraceFocus.swift:12 | `k`, `down`, `j`, `opt+cmd+up` | trace panel | a trace panel keeps j and ↓ | `g_tracefocus_trace_panel_keeps_keys` | pass |
| trace | Trace.swift:11 | `j k l h enter escape z / shift+h` | trace | move, fold, open a span's card, filter | `g_trace_keys` | pass |
| workflows | WorkflowKeys.swift:136 | `shift+cmd+e`, `j j enter`, `ctrl+cmd+enter`, `space`, `d d` | Workflows | open, dry run, save, switch, delete by keys | `g_workflows_list_keys` | pass |
| | | | | | `g_workflows_go_workflows_by_keys` | pass |
| | | | | | `g_workflows_go_workflows_to_its_panel` | pass |
| | | | | | `g_workflows_space_and_d_d_from_the_list` | pass: Space on a row that's off asks first with every step (a dry run of the file as it'd be saved), Esc leaves it off; d d asks, Return deletes (DeleteWorkflow) |
| | | | | | `g_workflows_switch_test_and_refusals_by_keys` | pass: Space on one that's on asks "Switch off …?" and ↩ switches it off (SaveWorkflow, its on line false); Space again shows each step and ↩ switches it on; T tries the saved file (TestWorkflow), Close only, j waits, Esc closes it, nothing saved; a switch and a deletion core turns down go back at the next poll, why in the status line |
| | | | | | `g_workflows_editor_keys` | pass: ↩ opens its editor, a sheet over the list, the Name with the keys; typing goes into the file; ⌃⌘↩ tries the file as typed (TestWorkflow with its text), nothing saved; ⌃⇥ ⌃⇥ back to Make; ⌃⌘O then ⌘↩ shows every step and ↩ saves it on, as you, from revision 2; Space on one that's off asks, Esc leaves it; an agent's draft shows as a diff beside the revision that runs, and ⌘↩ ↩ accepts its own text from its revision. The Name has the keys and Make shows the file's fields (the step cards) |
| | | | | | `g_workflows_step_cards_and_pickers` | pass: the canary's editor shows a card for each step; Tab goes from the Name to the first step's id; ⌥⌘A's picker, narrowed by typing, adds a Wait whose id has the keys; ⌥⌘K's 4 picks a board event, its field with the keys; ⌥⌘E shows the file as text and back; ⌘↩ ↩ saves what the fields say from revision 2 |
| | | | | | `g_workflows_one_column_keys` | pass: in a panel with no room for two columns ↩ shows the workflow in the list's place, ↩ again its editor (Make, "Show the graph"), Esc the workflow, h the list on its row; a waiting draft's graph is marked in its editor, and the revision that runs isn't |
| graph | GraphKeys.swift:98 | `opt+cmd+g`, `h j k l`, `g g`, `enter`, `o d f [ ] v` | workflow graph | the graph by keys | `g_graph_keys` | pass |
| | | | | | `g_graph_go_workflows_and_graph_extras` | ignored: the graph's Test pass, draft diff and reject |
| instructions | Instructions.swift:11 | `escape`, `cmd+enter` | a pane | a pane's instructions card | `g_instructions_pane_card` | pass: a layout's thread panel with `instructions` from @board shows the card (`pane-instructions`, -text, -done, -hide); another panel's Esc leaves it; Esc with its panel's keys puts it away, kept in the layout, its tab (`pane-instructions-show`) brings it back; in its reply box Esc is the box's and ⌘↩ is Done (left out of the next save, the thread and @board kept); new ones show again; cut to 4,000 characters; Hide, the tab and Done by AX clicks. Its AX twin opens on a kept panels.json with the card |
| voice | VoiceKeys.swift:35 | `up down j k space opt+left/right enter escape` | voice picker | pick an agent's voice by keys | `g_voice_picker` | ignored: the voice picker |
| call | CallKeys.swift:16 | `m h f enter escape` | call pane | mute, hand, invite, end | `g_call_pane_keys` | ignored: calls |
| share | ShareKeys.swift:13 | `] s c shift+s` | call pane | shares in a call | `g_share_in_a_call` | ignored: calls |
| calls | CallStartKeys.swift:66 | `shift+cmd+h`, `opt+cmd+3`, `j space enter`, `escape`, `opt+enter` | thread | start, join, open a call | `g_calls_start_and_join` | pass |
| | Calls.swift:544 | `c` | post | Show in Call on the selected post | `g_calls_show_in_call` | pass |
| tracenav | TraceNav.swift:11 | `j k enter escape / opt+enter` | trace navigator | move the list; ↩ opens the trace with the keys; Esc back; / searches | `g_tracenav_keys` | pass |
| | | | | | `g_tracenav_tree_follows_the_keys_into_the_trace` | pass |
| statuspill | StatusPill.swift:11 | `opt+cmd+s` | thread | status lines as one pill | `g_statuspill_status_lines` | pass: one late and two waiting are one `status-pill` ("1 late, 2 waiting"), folded; ⌥⌘S (`thread.status` in `Root::run`) opens it and folds it; open, it stays open leaving the thread and coming back; a line coming in folds it; one line is its row and ⌥⌘S says "Only one line here, already in full" |
| threadarchive | ArchivedThreads.swift:80 | `ctrl+cmd+e`, `r`, `escape` | list, thread | archive and unarchive threads | `g_threadarchive_archived_threads` | ignored: thread archiving (thread.archive) |
| video | main.swift:1738 | none | video panes | video panes attach, draw, follow sight | `g_video_panes` | ignored: video panes |
| panes (Next's own, VEL-47) | PaneBlocksView.swift:847, 915; PaneBlocksView.swift:172 | `ctrl+w>v`, `e x t enter`, a click by identifier, `tab`, `enter` | Extensions panel | a click on an action's button taps it | `g_panes_tap_an_action` | pass |
| | | | | Tab to a form's box, type, ↩ sends the form | `g_panes_submit_a_form` | pass |
| | | | | Tab goes round a pane's controls and never stops on its credential | `g_panes_tab_skips_the_credential` | pass |
| sheets (Next's own) | Sheets.swift:5, 132, 172 | `cmd+n`, `opt+cmd+n`, `shift+cmd+n`, `tab`, `enter`, `cmd+enter`, `down`, `escape` | list, reply box | New Thread, New Channel and New Direct Message by keys, each writing to the board | `g_sheets_new_thread_channel_dm` | pass: ⌘N in the open channel, letters type in its fields (never the list's keys), Tab to the text, ↩ breaks its line, ⌘↩ posts and opens the thread; ⌥⌘N's ↩ with a taken name stays with core's words (`#general already exists`) and what's typed, a free one opens the channel; ⇧⌘N narrows as you type, ↓ picks, ↩ opens the DM; Esc gives the keys back to the reply box. On the fixture's core (next-board's create.rs) |
| files' writes (Next's own) | AssetDetailView.swift:421 (More › Delete from Board…), BoardViews.swift (ShareToThreadSheet) | AX Click on Share… and Delete…, letters, `down`, `enter`, `escape`, `j` | a file's page | a file shared to a thread and deleted from the board | `g_files_share_and_delete` | pass: Share… opens the sheet on the channel you came from (a new thread named for the file), letters type the words, ↓ picks the newest thread, ↩ posts the words and the file at the version shown (CreatePost), Esc sends nothing; Delete… asks (Delete All Versions), j waits, Esc sends nothing, ↩ deletes it (DeleteFile) and the next file opens; one core turns down is back at the next poll, saying why. The Mac has no keys for either (its More menu's), so their buttons are pressed through the accessibility tree |
| files' More menu (Next's own) | AssetDetailView.swift:385-421 (More › Save As…, Open in Browser, Copy Link, Copy Link at…, Copy Path, Render a Fresh Preview, Republish from the Mac) | AX Click on More and its rows, `right`, Jump To's `files.copy_path` | a file's page | the rest of the Mac's More menu | `g_files_more_menu` | pass: More opens its menu and a row closes it; Copy Link copies the file's link at the version shown, Copy Path its path; Open in Browser opens its file on the board's address; Save As… asks where (a seam answers, named for the file) and copies its bytes there; Republish asks the Mac (CreateJob publish), "(when it's back online)" while this Mac's offline, and core's refusal comes back at the next poll; a video past half a second adds Copy Link at 1:23.4; a Resolve timeline has Render a Fresh Preview (CreateJob resolve_render) in Republish's place. Quick Look and Open in New Window aren't here: the page's viewer is Quick Look's, and Next has no file windows |
| files with VoiceOver (Next's own) | Finder's list (AXChildren, position and set size) | AX ScrollIntoView, Focus, Click on rows not drawn, `l`, `right` | Files, 200 pictures more | every file in the list for VoiceOver, and moving past the last row on screen scrolls | `g_files_voiceover_counts_and_scrolls` | pass: the list's AXChildren (as macOS's adapter gives them) are every row in order, each with its place in the set; one not drawn sits where the list would draw it; ScrollIntoView on the last scrolls it in and opens nothing; Focus on one not drawn selects it and scrolls it in, opening nothing; l and → past the last row on screen scroll the list |
| files under VoiceOver's cursor (Next's own) | Finder, and the Mac app's lists: the cursor selects, ↩ opens | AX Focus (keyboard focus following VoiceOver's cursor), `enter`, `l` | Files on a thread, then This Mac | a row under the cursor is selected and not opened | `g_files_voiceover_cursor_selects_and_return_opens` | pass: Focus on each row selects it (the only row the tree has selected, the tree's focus on it) and the open file stays; ↩ opens it, l goes on from it; a folder's row is selected and stays shut until ↩ |

## The ignored, sorted

**(a) Next has it; it needed hosting or wiring: 10, all passing now (round 4).**

| test | what it needed |
|---|---|
| `s01b_vim_keys_in_the_reply_box` | nothing in the app: the reply box's vim keys (vel29/composer's) were there; the test turns them on as Settings does |
| `s02_l_goes_into_the_posts` | `list.select_post` (l, →) in `Root::run`, as Select Post |
| `g_newest_post_in_sight` | nothing in the app: read from the tree (a drawn post has its own nodes) |
| `g_settings_rows_by_keys` | nothing in the app: Settings' row keys were there |
| `g_workflows_go_workflows_by_keys`, `g_workflows_go_workflows_to_its_panel` | `go.workflows` (⇧⌘E) in `Root::run`: its panel if one is open, else the screen |
| `g_paneldrag_every_panel` | a panel's bar starts a drag; next-panes' `move_onto` was there |
| `s13x_clicks_at_150` | nothing in the app: the zoom and the rows' hit areas were there |
| `s08d_full_screen_panels` | `view.full_screen` (⌃⌘F) in `Root::run`; the menu had it |
| `g_clicks_on_inbox_rows` | nothing in the app: the inbox's rows were there |

**(b) Next doesn't have it yet: 45, ignored, each with what it needs** (s10, Today by keys, passes since VEL-48; the updates prompt since round 14; round 17's 8 since then; round 18's side threads; round 19's pins and following; round 21's MCP form and Keep awake; round 23's workflow editor). A screen, or a feature on a screen Next has
(the project board's task keys, the workflow editor's keys).

| what's missing | n | what it is | tests |
|---|---|---|---|
| Needs you, Today | 5 | Needs you's records, Today's badge, the other cards' clicks | `s13_needs_you_records_by_keys`, `g_needsmenu_complete_and_dismiss`, `g_threadmenu_row_menu_and_keys`, `g_todaybadge_waiting_on_you`, `g_clicks_on_other_cards` |
| Profiles and task cards | 8 | profiles, task cards, a post's task links | `g_files_profile_panel`, `g_refs_sidebar_you_and_your_profile`, `g_refs_post_tasks_and_author`, `g_refposts_mentions_and_post_refs`, `g_tasks_task_card_from_a_post`, `g_linktask_link_to_task`, `g_refcards_card_references`, `g_profiles_spawn_tab_completion` |
| Posts | 4 | decision cards' Other…, text selection, the post mark | `s01e_decision_card_other_click`, `s01f_decision_card_own_words_newlines`, `s12_select_and_copy_post_text`, `g_opens_open_marks` |
| Sidebar and thread rows | 2 | sidebar editing, archived threads | `g_sidebar_editing`, `g_threadarchive_archived_threads` |
| Project board | 4 | the Roadmap, closing and moving tasks, archiving projects | `g_projects_board_extras`, `g_taskclose_close_and_delete`, `g_movetask_move_to_project`, `g_archive_projects` |
| Calls, screen, video | 4 | a call's pane keys and shares, the screen pane, video panes | `g_call_pane_keys`, `g_share_in_a_call`, `g_control_screen_pane`, `g_video_panes` |
| Extensions, node | 2 | the marketplace, This Mac's node | `g_market_extensions_by_keys`, `g_node_this_mac` |
| Window chrome | 4 | panels in the title bar, a window behind others, the themes' chrome | `s08b_panels_in_the_header`, `s08c_title_bar_drag_region`, `s13x_sidebar_look_behind_other_windows`, `g_chrome_theme_chrome` |
| The page panel | 3 | a native web view in a panel, the reply box's sign-in form | `s09_links_open_in_a_page_panel`, `g_drop_on_a_page_panel`, `g_signinkeep_sign_in_form` |
| Terminals as panels | 3 | terminals in tiles of their own, copy on select | `s08e_many_terminal_panels`, `g_pickers_what_goes_here`, `g_termcopy_copy_on_select` |
| Workflows' graph extras | 1 | the graph's Test pass, draft diff and reject (round 23 built the editor: `g_workflows_editor_keys` passes) | `g_graph_go_workflows_and_graph_extras` |
| Other | 2 | a video's and a PDF's zoom (AVKit's and PDFKit's views: a test window has none), the voice picker | `g_media_zoom_video_and_pdf`, `g_voice_picker` |

Off the Mac, the 5 terminal tests (5, 7, 8, 8f, 11's zoom) are ignored too: Ghostty's view is the Mac's.

## The three that failed in round 1, and their fixes

- `s11_the_view_menu`: the View menu said Refresh and Enter Full Screen; it says **Reload** and **Toggle Full Screen**, as
  the Mac app does (`app/src/menus.rs`).
- `g_settings_keys`: j in the Settings window moved the main window's sidebar. The key monitor is the main window's
  only now (`pointman_next::monitor_keys`, app/src/lib.rs, which main.rs and the harness both install).
- `g_tracenav_tree_follows_the_keys_into_the_trace`: with a trace open in the navigator and the keys in it, the tree had
  no focused node. `NavigatorView::focus` asks the open trace (next-trace/src/navigator.rs), and its inputs are the
  navigator's too.

## Panels: what's here and what isn't

The column right of the thread list is a tree of panels (next-panes' tile tree). With one panel it's the window as it
was. ⌘D and ⌃W v/s open one; it asks What goes here? (type to find, ↑↓ ↩, a row's number, Esc). Thread, Project,
Workflows, Traces and Extensions go in a panel now; Terminal, Rota, Inbox's lists, File and Artifact say why not.
Extensions is the panes your extensions have open (next-panes' view), not the Mac app's extensions manager; every
control in a pane has an identifier (AXIdentifier), Swift's where it has one (`pane-button-go-ship`,
`pane-submit-form`, `pane-credential-token`), which keys-smoke-ax.sh finds with agent-desktop's `find --native-id`. The
focused thread panel's posts and reply box are the window's, so the keys and the list work on it.

With several panels, every thread panel's posts and reply box are in the accessibility tree at once, each at its own
ids plus its panel's scope (`k * next_ui::a11y::SCOPE`, k from the tile: `Root::scope_of`); a request for a scoped
node reaches that panel's view with the view's own id. With one panel the ids are the window's, as before.

The terminal (vel29/term2's) sits beside the panels, on the window's right: ⌃` opens it, and your Focus Left (⌥H)
gives the keys back to the panel they came from, its reply box if that had them.

A workflow's instructions (a layout's `pane` spec with `instructions` and `opened_by`, FLOW-4) show as a card over the
top of their thread or Project panel: Esc with that panel's keys puts it away on this Mac (kept in the layout, a tab
brings it back), ⌘↩ is Done (left out of the next save); typing in its reply box, Esc stays the box's. Next keeps a
thread or Project panel's spec as the layout gave it while the panel stays on that thread or project
(`Root::set_panel_content` takes a layout's content for one panel, as core's layout sync will: VEL-44).

A post's side thread opens inside its thread's panel (↩ on the post; a link to one of its posts; the reply chip), beside the
thread from 660 pt, else under it, each half with its own keys (`app/src/sides.rs`): ⌥⌘← → or ↑ ↓ move between them, ⇧⌘O moves
it to a panel of its own, ⌘W closes it, ⌥⌘U goes to its post in the thread. Its header stays put while its replies
scroll. The panel showing another thread closes the one inside; one in its own panel stays. Both are kept as the Mac
app keeps them (InPanelSides, a thread panel with a `root`).

Not here: terminals as panels of their own (What goes here?'s Terminal), the page panel.

## Open a Reference… (⌥⌘L)

`app/src/refs.rs`: a picker over the window with the references of what has the keys. A thread-list row names its
thread, then its channel; the open thread's header (no post selected, or the reply box with the keys) names its channel.
Type to find (words or kind, rows keep their numbers), ↑↓ ⌃N ⌃P and ↩, a number with nothing typed, Esc (the keys go
back, to the reply box if it had them). In the tree: a dialog "Open a Reference: <title>", its field with the focus,
its rows clickable. A selected post names its author, its machine and its tasks ("Loupe's post"): its machine opens the
Machines panel at it; profiles and task cards aren't in Next yet, so their rows say so and ↩ on one leaves the picker up.
The sidebar's (you) needs profiles: the status says so and no picker opens.

## Running them

    CARGO_TARGET_DIR=$HOME/vel29/target CARGO_INCREMENTAL=0 cargo test -p next-keys-smoke              # the counts
    cargo test -p next-keys-smoke -- --include-ignored                                                   # and what's missing
    macos-next/scripts/keys-smoke-ax.sh                    # on the Air: the same keys through agent-desktop (never mac-m4)

The tests open the app's own window (the app's library, `pointman_next`: app/src/lib.rs) over the fixture board, with
a scratch settings file, one window at a time (the drafts file is the process's).

A check that something is no longer drawn can't use `cx.debug_bounds(selector)` being `None`: gpui's `Frame::clear`
(vendor/gpui/src/window.rs) never empties `debug_bounds`, so a selector keeps the bounds it was last drawn at after its
element is gone. Read the state that decides it instead (next-posts' spawn card test reads the line's fit, not the
kind's bounds), or the accessibility tree.
