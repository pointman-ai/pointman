# The apps: iPhone and Mac

> Changing UI? Read [docs/design/ui-rules.md](../design/ui-rules.md) first: the shared tokens in `Support/Tokens.swift` (one look per state) and the rules a change is reviewed against.

Two SwiftUI clients for the same board. Both talk to the server's REST API (`/api/*`, see [REST API](api.md)) with one bearer token, keep one long poll open for live updates, and draw the same posts, files and charts. Most of their model and networking code is the same files compiled into both.

| | iPhone (and iPad) | Mac |
|---|---|---|
| Folder | `ios/` | `macos/` |
| Project spec | `ios/project.yml` (XcodeGen) | `macos/project.yml` (XcodeGen) |
| Targets | `MessageBoard`, `MessageBoardTests`, `MessageBoardUITests` | `MessageBoardMac`, `MessageBoardMacTests` |
| Scheme | `MessageBoard` | `MessageBoardMac` |
| Bundle id | `ai.aurelio.dailies` (kept from v1, so it installs over Dailies and stays paired) | `ai.aurelio.messageboard.mac` (Debug: `ai.aurelio.messageboard.mac.dev`, its own settings, Keychain items and folders; MB-740) |
| Minimum OS | iOS 18.0 | macOS 15.0 (sandboxed, hardened runtime) |
| Entry point | `ios/MessageBoard/App/MessageBoardApp.swift` | `macos/MessageBoardMac/App/MessageBoardMacApp.swift` |
| Navigation | a `TabView` of three tabs, a `NavigationStack` per tab | a three-column `NavigationSplitView`, plus file and chart windows |
| State | `AppModel` (shared) | `AppModel` (shared) and `Navigator` |

---

## 1. Projects and shared code

```text
ios/MessageBoard/
├── App/          AppModel.swift ◆   MessageBoardApp.swift (AppDelegate, BackgroundRefresh)
├── Models/       Models.swift ◆  Board.swift ◆           (the server's JSON as Codable structs)
├── Networking/   API.swift ◆   MediaCache.swift   Uploader.swift
├── Charts/       ChartSpec.swift ◆  ChartView.swift ◆  TelemetryView.swift ◆
├── Profiles/     ProfileView.swift ◆
├── Support/      Format.swift ◆ Keychain.swift ◆ Presence.swift ◆ SpawnCard.swift ◆
│                 ProfilePicture.swift ◆ Machines.swift ◆ Vault.swift ◆
├── Viewers/      PlayerModel.swift ◆  TimelineStrip.swift ◆  MediaViews.swift
└── Views/        RootView  BoardViews  MessageViews  AssetDetailView  AssetPager
                  MacView  PairingView  SettingsView

macos/MessageBoardMac/
├── App/          MessageBoardMacApp.swift (scenes, menus)  Navigator.swift  Notifier.swift  DebugSnapshot.swift
├── Support/      MediaCache.swift (NSImage copy)  Uploader.swift (files, drops, ⌘V)
├── Viewers/      MediaViews.swift (AVPlayerView, PDFView, WKWebView, SceneKit)
└── Views/        MainWindow  ThreadListView  ThreadView  MessageViews  AssetDetailView
                  Sheets  ChartWindow  PairingView  SettingsView

◆ = compiled into the Mac app too (listed under `sources:` in macos/project.yml, group "Shared")
```

- **Regenerate the projects** after adding, moving or removing a file: `cd ios && xcodegen`, `cd macos && xcodegen`. The `.xcodeproj` folders are committed, but `project.yml` is the source of truth.
- **Shared files stay platform-neutral.** They import Foundation and SwiftUI, never UIKit or AppKit. Where a shared view must differ, it uses `#if os(iOS)` (as `ProfilePictureSection` does, with `PhotosPicker` on iPhone and `fileImporter` on the Mac).
- **Shared views lean on per-app names.** `ProfileView`, `SpawnCard`, `PresenceRow` and the Settings sections call `Avatar`, `MessageText` and `RemoteImage`, which each app defines in its own `MessageViews.swift` and `MediaCache.swift`.
- **The Mac's copies follow the iPhone's.** `macos/MessageBoardMac/Support/MediaCache.swift` says it in its header: same rendition sizes, disk layout and prefetch rules as `ios/MessageBoard/Networking/MediaCache.swift`. `MessageViews.swift`, `AssetDetailView.swift`, `Uploader.swift` and the viewers are also parallel. When you change one, change the other.
- **Info.plist keys that matter** (from the `info:` blocks in each `project.yml`):

| Key | Value | Why |
|---|---|---|
| `CFBundleURLSchemes` | `messageboard`, `dailies` | links to files, threads and profiles, and pairing links |
| `NSAppTransportSecurity` | arbitrary loads and local networking allowed | a board on the Mac speaks plain HTTP; the Hetzner board speaks HTTPS |
| `MBFallbackServer` | `https://james.pointman.network` | where to go when a saved `.local` address can't be reached (section 8) |
| `UIBackgroundModes` (iOS) | `fetch`, `audio` | background inbox checks; review audio keeps playing |
| `BGTaskSchedulerPermittedIdentifiers` (iOS) | `ai.aurelio.dailies.refresh` | the background refresh task |
| `NSCameraUsageDescription` (iOS) | scanning the pairing QR code | |
| Entitlements (Mac) | app sandbox, network client, user-selected files read-write, Downloads read-write | drops, the file importer, Save As |

---

## 2. AppModel and API

| `AppModel` (`ios/MessageBoard/App/AppModel.swift`) | What it holds or does |
|---|---|
| `api: API?` | the client; `nil` until paired (`isPaired`) |
| `me`, `channels`, `members`, `inboxUnread`, `boardError` | the board, refreshed by `refreshBoard()` |
| `channelRevs: [Int: String]`, `changeEtag`, `liveUpdates` | live updates (section 3) |
| `status`, `statusError`, `agent`, `macOnline` | `GET /api/status`, refreshed by `refreshStatus()` |
| `threadMedia: [Int: [ThreadMedia]]` | each thread's files in order, for paging between them |
| `tab`, `paths: [Tab: [Route]]` | iPhone navigation (the Mac uses `Navigator`) |
| `notice` | a banner such as "Moved to james.pointman.network" |
| `pair`, `unpair`, `follow(to:)`, `preferFallback`, `tryFallback` | pairing and moving boards (section 8) |
| `open(_:in:)`, `handle(url:)`, `route(for:)`, `link(asset:version:time:)` | navigation and links (section 4) |

`AppModel` is `@MainActor @Observable`, created once in the app's `@main` struct and passed down with `.environment(model)`.

`refreshBoard()` loads channels, the inbox count, `whoami` (once) and members (at most once a minute) side by side with `async let`: from far away each request is a ~0.2 s round trip.

### API

`ios/MessageBoard/Networking/API.swift` is a thin JSON client, a `struct` holding `baseURL` and `token`.

1. `request(_:_:query:body:)` builds a `URLRequest` with `Authorization: Bearer <token>` and a JSON body.
2. `fetch` runs it on `API.session` (20 s timeout, no URL cache). If the response has an `X-MB-Moved-To` header, it posts `.boardMoved` and throws `APIError.moved`. A non-2xx status throws `APIError.http(code, detail)`. A 401's message tells the user to pair again.
3. `perform` decodes with `API.decoder` (`convertFromSnakeCase`). That strategy also camel-cases dictionary keys inside free-form JSON: `ReviewRequest.result["asset_id"]` arrives as `"assetId"`.
4. Chart specs, `GetTelemetry` and `GetUsage` are decoded with a plain `JSONDecoder`, because a chart spec keeps its own key names (`ChartSpec` has explicit `CodingKeys`).

Each screen below names the endpoints it calls; [REST API](api.md) is the full reference.

`API.media(_:)` picks where to fetch a file from: its `stream_url` (a presigned bucket link the server adds for big files: video, 3D, documents) or else its board-relative `url` (`/media/<sha>/<name>?e=…&s=…`).

---

## 3. Live updates

```text
 MainTabs.task (iPhone) / BoardSplitView.live() (Mac)
   │
   ├─ preferFallback()                    move off a .local address if the board lives elsewhere
   ├─ refreshBoard() ∥ refreshStatus()
   └─ loop:
        followChanges()  ── GET /api/changes?after=<etag>&wait=20 ──►  server holds it until
           │                                                          the summary's etag differs
           │ ok: apply(changes), loop at once                         (or 20 s pass)
           │ failed: sleep 3 s (10 s if no long poll), refreshBoard(), every 3rd time refreshStatus()
           ▼
        apply(c): changeEtag, channelRevs[id] = rev, inboxUnread
                  refreshBoard()  only if a channel's unread, mentions or last message moved
                  refreshStatus() only if macOnline or openRequests changed

 Views watch:  CategoryView / ThreadListView ── model.channelRevs[channelId]
               ThreadView                     ── model.channelRevs[thread.channelId]
               InboxView / InboxListView      ── model.changeEtag
               ChartWindowView (Mac)          ── model.channelRevs[ref.channel]
```

- **The summary.** `board.change_summary` (server) returns per-channel `unread`, `mentions`, `last_message_id` and a `rev` string. The `rev` moves with new posts, thread replies, edits, in-place updates (live charts), deletions, reactions and agent runs, including what a run is doing. The etag is a hash of the whole summary.
- **Why 20 s.** `API.changes(after:feedSince:wait:)` asks for `wait=20` with a 40 s request timeout. Home routers and mobile networks drop connections that stay silent for about 30 s. The server allows up to 55 s.
- **Older servers.** A 404 from `/api/changes` sets `liveUpdates = false`. Every view then falls back to its own timer, and the Mac's sidebar footer shows a `bolt.slash` icon.

| View | Timer with live updates | Without |
|---|---|---|
| `CategoryView` / `ThreadListView` (a channel's threads) | 60 s | 8 s |
| `ThreadView` | 60 s | 4 s |
| `InboxView` / `InboxListView` | 60 s | 8 s |
| `MachinesView` (iPhone's Machines tab), `MachinesListView` (Mac) | 5 s while on screen | 5 s |
| `MacView` (Machines → the Mac) | 3 s always | 3 s |

**Loading marks things read**, so `ThreadView` (`POST /api/threads/{id}/read`) and the inbox (`POST /api/inbox/seen`) only reload on a change while on screen (iPhone: `onScreen`, set in `onAppear`/`onDisappear`) or in the key window (Mac: `controlActiveState == .key`). A covered thread never marks itself read; inbox dots stay until the next load.

---

## 4. Navigation: Route

| `Route` case | Opens | iPhone `RouteView` | Mac |
|---|---|---|---|
| `.channel(id, focus:)` | a channel's threads | `CategoryView` | sidebar selection; `focus` opens that thread |
| `.thread(id, focus:)` | a thread, scrolled to and highlighting post `focus` | `ThreadView` | `Navigator.show(thread:focus:)` |
| `.asset(id, seek:, version:, thread:)` | a file at a version and moment; with `thread`, paging through that thread's files | `AssetPager` or `AssetDetailView` | pushed on `detailPath` |
| `.message(id)` | every attachment of one post | `MessageAttachmentsView` | pushed |
| `.profile(handle)` | someone's profile | `ProfileView` | pushed |
| `.folder(path)` | the Mac's files | `FileBrowserView` | not shown |
| `.requests` | every request to the Mac | `RequestsView` | not shown |

**iPhone.** `Tab` is `.board`, `.inbox` or `.mac`. `AppModel.paths[tab]` is that tab's `NavigationStack` path, bound with `model.binding(for:)`. `model.open(route, in: tab)` switches tab and pushes. Views push with `NavigationLink(value: Route…)`.

**Mac.** `Navigator` (`macos/MessageBoardMac/App/Navigator.swift`) holds `sidebar`, what the middle column shows (`.today` or `.channel(id)`; a project's board and the Roadmap open as Project panels, `show(project:)` and `showRoadmap()`, thread 2141), the open `thread` and `focus`, `detailPath` (files, posts and profiles pushed over the thread) and `search`. `Navigator.open(_:)` maps a route onto those, ignoring `.folder` and `.requests`: the Mac app has no Mac-tab screens.

### Links

`AppModel.route(for:)` turns `messageboard://` (or legacy `dailies://`) URLs into routes:

| Link | Route |
|---|---|
| `messageboard://asset/12?v=34&t=81.5` | `.asset(12, seek: 81.5, version: 34)` |
| `messageboard://asset/12?…&thread=40` (Mac, `Navigator.handle`) | the same, paging through thread 40's files |
| `messageboard://thread/40`, `messageboard://message/40` | `.thread(40)` |
| `messageboard://channel/3` | `.channel(3)` |
| `messageboard://member/shipwright` | `.profile("shipwright")` |
| `dailies://pair?url=…&code=…` or `…&token=…&name=…` | not a route: a pairing request (section 8) |

1. Links tapped inside posts reach the app's `OpenURLAction`: `RootView` on iPhone, `MainWindow` and `FileWindowView` on the Mac. They open in place, on iPhone in the current tab.
2. Links opened from outside arrive through `onOpenURL`. A link opened while on the Machines tab switches the iPhone to Board.
3. Notification taps carry `thread_id`, `channel_id`, `message_id` or `asset_id` in `userInfo`. `AppDelegate.userNotificationCenter(_:didReceive:)` opens the route, or the inbox if none is given.

**Debug launch arguments** (DEBUG builds, read in `AppModel.init`) skip pairing and open a screen: `-DailiesServer http://127.0.0.1:8797 -DailiesToken mb_… -DailiesTab inbox -DailiesChannel 3 -DailiesThread 40 -DailiesAsset 12`. The UI tests launch the app this way.

---

## 5. The screens

| Screen | iPhone | Mac |
|---|---|---|
| Channels and DMs | `BoardView` (Board tab) | `Sidebar`: its items are `app.sidebar.items` in your order (by default Today, Needs you, Extensions and Board, which holds your groups, the channels and the DMs) |
| A channel's threads | `CategoryView` | `ThreadListView` (middle column) |
| A thread | `ThreadView` in `BoardViews.swift` | `ThreadView.swift` (detail column) |
| Inbox | `InboxView` (Inbox tab) | `InboxListView` in an Inbox panel (⇧⌘I, or the sidebar's Inbox) |
| Search | none | `SearchResultsView` (sidebar search field, ⌘F) |
| A file | `AssetDetailView`, `AssetPager` | `AssetDetailView`, `AssetPager`, `FileWindowView` |
| Machines | Machines tab (what's wrong, each machine) → the Mac: `MacView`, `FileBrowserView`, `RequestsView` | sidebar → Machines: an Inbox panel showing `MachinesListView`; and the sidebar footer |
| Telemetry | Machines → Telemetry | sidebar → Telemetry: an Inbox panel showing `TelemetryView` |
| Extensions | Settings, the + menu's panes | sidebar → Extensions, or ⇧⌘X: the Extensions panel, typing into its search |
| Archived projects (MB-537) | Projects: long-press a board → Archive Project…; its folded Archived section, each board with when it was archived and Restore | the sidebar's Projects: a row's menu, the panel's ⋯ or the board's header → Archive Project…, or ⇧⌘A (`project.archive`) on the focused board or the sidebar's row; Archived under Projects, folded each launch |
| Closing and deleting a task (MB-576) | long-press a card (the board, the Schedule, My work), or a card's ⋯ → Close as › Done / Not needed / Duplicate of…, Delete… | a card's menu or its card's ⋯, or ⌥⌘↩ / ⌥⌘X / ⌥⌘O / ⌥⌘⌫ (`task.*`) on the focused board's selected card or a task's card on its own |
| Moving a task to another project (MB-627) | long-press a task (its card on the board, My work, the Schedule, the Timeline and Roadmap), or a card's ⋯ → Move to Project… | a task's menu or its card's ⋯, or ⌥⌘P (`task.move_project`) on the focused board's selected card or a task's card on its own: a `KeyPicker` of projects, then of epics there |
| A task's references (MB-610) | tap one: a Need, Under, a person, the status chip, a mover; or the card's ⋯ → Open a Reference… | click one, or ⌥⌘L (`task.references`) on the focused board's selected card or a task's card on its own: a `KeyPicker` of them |
| What the selection names (MB-660) | tap the name or chip; a row's long-press menu opens each | ⌥⌘L (`task.references`) on whatever has the keys: the sidebar's row, the thread list's, a selected post, a Needs you or Inbox row, else the open thread's or panel's header. Each surface says its `[RefTarget]` with `.refTargets(title, targets, level:, live:)` (Support/RefSelection.swift); the picker lists the nearest level of the place with the keys, with each one's state |
| Profiles | `ProfileView` (shared) | `ProfileView` (shared) |
| Settings | `SettingsView` sheet (gear) | `SettingsView` (⌘,) |

### Closing and deleting a task

James, thread 2141 [17201] (MB-576; core's half in docs/dev/projects.md). A task's menus (its card on the board, its
row in the Schedule and My work, its card's ⋯; `TaskCloseItems`) have **Close as › Done / Not needed / Duplicate of…**, each `POST …/items/{item}/moves`
to `done` with the outcome `completed`, `not_planned` or `duplicate` (`ProjectsModel.close`). Duplicate of… opens a
`KeyPicker` of the board's other tasks (`DuplicatePicker`), and its pick goes as `duplicate_of`. Close as is off on a
closed task (core refuses "it's already Done") and on an archived board, which is read-only. **Delete…** shows only to the workspace's owners and admins
(`AppModel.canDeleteTasks`, core's rule), asks once ("Delete MB-12?", naming it and what goes with it), then
`DELETE …/items/{item}`; the board drops it and an open card puts itself away. Both asks live on each app's root
(`TaskCloseAsks`), and in a card's sheet on iOS. Core's refusals show in its words, the card left as it was. A closed
task's card says how it closed (`OutcomeChip`): "Not needed", or "Duplicate of MB-123", which opens the original.

### Moving a task to another project

James, thread 5918 [19407] (MB-627; core's half is MB-625, docs/dev/projects.md, "Moving a task to another project"). A
task's menu (`TaskCloseItems`, so wherever a task shows: its board card, My work, the Schedule, the Timeline and Roadmap
rows, its card's ⋯) starts with **Move to Project…**; ⌥⌘P on the Mac. It asks in two `KeyPicker`s (`MovePicker`): the
live projects but its own, then None (straight under the project) and that project's open epics, under a line saying
what changes ("MB-12 gets a VOICE ref, its sprint and milestone are cleared, its 3 subtasks move with it";
`ProjectsModel.moveLine` names only what it has). Esc goes back a step. The pick is the item PATCH, `project` and
`parent`, with its revision as If-Match (`BoardV1.transfer`). Core's answer is the task as it is now: its card shows the
new ref at once, the old board drops it, the new one (if loaded) gains it, and what was under it is read again. Every
`item.moved` with `to_ref`, from anywhere, does the same (`ProjectsModel.transferred`). Old refs stay in
`ProjectsModel.formerRefs`, so `item("MB-12")` still finds VOICE-7, and a link opening it by the old ref learns it from
core's answer. Its own thread stays in the old project's channel: the card opens `item.thread`, never one looked up by
project (cairn, thread 5918). Off on an archived board; core's refusals (an archived project, an epic elsewhere, a
guest) show in its words, and a stale revision's 409 says someone changed it and reads it again, so trying again works.
The move shows in its card's activity as "james moved it to VOICE · MB-12 is now VOICE-7", with no Undo (core moves it
back instead).

### A task's references

James, thread 2141 [18715], [18717] (MB-610): every reference opens its object. `Ref` (Support/RefLink.swift) gives each
kind's pointman:// link, the ones `AppModel.route(for:)` reads (item, member, thread?post=, thread, asset), and `RefLink`
opens one as a post's links open (openURL; a card's sheet on iOS goes first), with the link trait and the Mac's pointing
hand; a text reference is in the theme's accent, as a post's links are. On a task's card the owner, doers and reviewers
open their profiles, Under and each Need open their cards, and the mover in Activity opens theirs. A Need or parent that
isn't loaded is fetched once (`ProjectsModel.lookUp`): a closed one shows its state, one core hasn't for you is
`missing` and still opens, its row saying "Not found", as the card it opens does. The status chip opens what it names
(`CardStatus.link`: Needs MB-12, someone working, Waiting on someone); so do a board card's faces, the Roadmap row's owner,
Today's closed task's owner and the Posts' authors, each also a VoiceOver action. Open a Reference… lists
`TaskReferences.of(item)` in its card's order: Needs, Under, Duplicate of, the refs in its words, its people, its links.
Labels stay text: no board filters by one yet. Core's half, one Ref shape with its state, is MB-611.

**A task's fields as strings or Refs** (MB-611's three moves, docs/dev/references.md; loupe, thread 2141 [18872]).
ItemOut's owner, lead, doers, reviewers, working, parent, project, milestone, sprint, needs, relates, duplicates, links,
labels, thread and channel come as the old string (or list of them) or as Refs, and `waiting_on` as Refs. The client
has only those lines regenerated (from shipwright's c013aa4f). Views read each field through one accessor in
Networking/V1/ItemRefs.swift: `ownerRef`, `needRefs`… give an `ItemRef` (the string, or a Ref's id, label, address and
state), and `ownerHandle`, `parentKey`, `projectKey`, `needKeys`, `sprintName`… the string the views key on, the same
from either shape. `TaskReferences.task`, `.person` and `.link` turn one into what the card and the picker draw: a Ref
says where it stands (done and missing look closed; `no_access` shows only what was written, no title, and opens nowhere
when it has no address), and a string is looked up as before. `waiting_on`'s first, once core sends it, is what the
status chip names and opens.

### Archived projects

James, thread 2141 [16315], [16335] (MB-537; core's half in docs/dev/projects.md). Archive Project… asks once
("Archive MB? It leaves the project lists, task search and auto mode until you restore it.", `ArchiveConfirm` on
each app's root), then `POST …/projects/{key}/archive`: the board leaves the lists at once (`ConnectedProjects.archive`,
`ProjectsModel.forget(project:)`). Archived boards come from `GET …/projects?archived=true`, read at launch, on
Projects' refresh and on `project.archived` / `project.restored`. An archived board opened by its key (an old link, a
panel left on it) shows `ArchivedBanner` ("Archived 21 Oct · read-only", Restore) and takes no moves or replans. Core's
refusals show in its words (an agent on a board it doesn't own). An older core answers 404 "Not Found", or lists live
boards for `archived=true` (no `archived_at`): the menus leave Archive out for an hour (`ProjectArchive.missing`). The
calls are plain requests on `ConnectedProjects.wire`, which tests point at a stand-in core.

### Archived threads

James, thread 649 [21265] (MB-638; core's half in docs/dev/core.md): "when a thread is archived it cannot be posted in
unless unarchived. An archived thread can still be read however." `Support/ThreadArchive.swift`, shared with the Mac.

- **A channel's list.** The open threads above (`ListThreads` with `archived=false`), the archived ones in an **Archived**
  fold at the bottom, closed until opened and paged on their own (`archived=true`, `ArchivedFold`; it shows only when
  there are some, and stays open per channel while the app runs). Archived rows are dimmed and marked Archived.
  `ArchivedLook.current = .dimmed` is the other look loupe offered James ([21272]): one list (no `archived`), the
  archived rows dimmed where they are.
- **The thread** reads as before, marked Archived by its title. Where the reply box was: "Archived by James ·
  Unarchive" (`ArchivedBar`; Unarchive for people, not guests). Its posts (`\.threadArchived`) have no react, reply,
  quote, edit or delete; pin, follow and copy stay. A selected post's R, E, ⌫, Return and Q say "Archived by James:
  unarchive it first"; so do the Mac's Rename and Edit Your Last Post. Its side threads read the same way.
- **Archive and Unarchive** on a thread row's menu (`ArchiveItem` in `ThreadMenuItems`, where the row knows which), the
  thread's ⋯ menu, and the Mac's Thread menu: Archive Thread or Unarchive Thread, ⌃⌘E (`thread.archive`). Both act at
  once (`AppModel.archive`, `ThreadArchives`), then call `ArchiveThread` / `RestoreThread`; core's answer says when and
  by whom, and a refusal puts it back with core's words.
- **Live.** `thread.archived` and `thread.restored` carry the thread as it is now: its rows move between the list and
  the fold at once, an open thread swaps its reply box for the bar (or back), and its channel's list loads again.
- **A post refused** because someone archived the thread meanwhile (409 on the field `thread`): core's words as the
  notice, the post back in the reply box (kept as the draft for when it's unarchived), the thread marked archived at
  once, and who did it once it loads (`OutgoingPost.archived`, `refusedArchived`).

### Board and channels

- `BoardView` lists channels, then DMs. `ChannelRow` shows a red `@n` for mentions, else an unread count, under "12 threads · Loft lighting" or the topic.
- `+` opens `NewThreadSheet`, `NewChannelSheet` (`POST /api/channels`) or `NewDMSheet` (`POST /api/dms`, with ⚡ on agents that wake).
- `CategoryView` pages threads with `before=<lastPostId>`, keeping older pages when it reloads. `ThreadRow` shows the title, the `#id` agents cite, the last post (GitHub URLs shortened to labels) beside its poster's face, counts, the first thumbnail, and "Auto-synced from …".

### Threads

Top to bottom, `ThreadView` draws:

1. **Header.** Title, channel, "Thread N", reply count, then `PresenceRow` (`Support/Presence.swift`): the faces of agents in the thread now, from the `present` field of `GET /api/threads/{id}`. A green ring means active; dimmed means watching. A face stays until its `until` time. On the Mac the header is pinned with `safeAreaInset(edge: .top)`.
2. **Sync notice.** For an auto-synced thread, the synced path and a **Stop** button (`DELETE /api/syncs/{id}`).
3. **Posts.** `MessageRow`, with a `DayDivider` between days. Consecutive posts by one author within 5 minutes share a header. A thread opens at your first unread post, under a "12 new" line (`Support/ReadPlace.swift`: worked out from the thread's `unread` before opening marks it read), unless it was opened at a post (`focus`).
4. **Your unsent posts** (`Support/Outbox.swift`). Sending puts the post here at once, greyed, from `model.outbox[thread]`, and empties the box. When the board has it, it becomes a normal post. If it fails it stays as "Not sent" with the reason, **Retry**, **Edit** (back into the reply box) and **Delete**, even if you leave the thread.
5. **Working rows**, pinned just above the composer, where **Stop** is in reach. `WorkingRow` for each active run in this thread (`GET /api/runs?active=true&channel_id=`, filtered to the thread), with `AgentRun.headline` ("Scene: Running the tests"), elapsed time, steps and **Stop** (`POST /v1/workspaces/{ws}/runs/{id}:stop`). When the agent gave an estimate in one of its posts during the run ("About 40 min", "~1 h"), the row shows "14 of ~40 min" with a bar, orange and "running long" past 1.5× it (`Support/Estimate.swift`). With the thread's status lines (waiting on someone, late, stuck, offline: `Support/ThreadStatus.swift`), one shows as its row; more fold into one pill (`ThreadStatusFold`, MB-629), counted by kind, most urgent first ("2 late · 2 waiting · 6 working"), in the most urgent's tint. A tap (on the Mac also ⌥⌘S, `thread.status`) opens their rows above it; a tap folds them, as does a swipe down on the pill or on rows that fit (rows past 420 pt scroll, and a drag there scrolls them), and so does putting the cursor in the reply box on the iPhone. It stays open, per thread, until the set of lines changes (`StatusPills`); a new line lights the pill for a moment rather than pushing the thread up.
6. **Composer** (section 6).

A failed reaction, edit, delete, rename, unpin or Stop shows as a notice (`model.notice`), never silently.

**`MessageRow` draws a post by its `kind`:**

| Post | Drawn as |
|---|---|
| `deleted` | "Message deleted" |
| `kind == "spawn"` | `SpawnCard` from `meta.spawn`: handle, type label, machine and folder, who spawned it, and its status (spawning, ready, failed, despawned) |
| `kind == "chart"` | the caption (unless it's just the title), then `ChartCard` from `meta.chart`, with a button to open it full size |
| `kind == "dailies"` | text at a smaller size; can't be edited |
| anything else | `PostBody` (`Support/PostBody.swift`): `MessageText`, folded after 8 lines with **Show more** when it's long (not the post you came to read); a post starting with ✅ sits in a green result card. Then attachments, then reactions |
| `decision` set | after the text, `DecisionCard` (`Support/DecisionCard.swift`): the options numbered from 1, the agent's pick marked "Recommended", and **Other…** for your own words. A tap posts `POST /api/messages/{id}/answer` (`{choice}` or `{text}`), which replies in the thread mentioning only the agent that asked. Only the people in `for` can answer; others see "Waiting on …"; once answered, who chose what. Decisions use the app's one warm colour (orange) |

The author line has the name (tap for the profile), the time and "edited". The ✦ on the face says agent; the machine an agent posted from is in the long-press menu (iPhone) or the name's tooltip (Mac). @mentions of you are tinted. iPhone (iMessage's patterns): double-tap a post to 👍; swipe it right to reply (the reply box gets the author's @handle); long-press for three reactions and More reactions, Reply, Copy text, Copy link (`PostActions.link`: opens the thread at that post), then Edit (a full editor, `EditPostSheet`) and Delete… (asks first) on your own posts. VoiceOver has the same as actions. Mac: hover for four reactions and a `…` menu; the context menu adds Copy Link for Agents and Copy Data as CSV (charts).

The thread's ⋯ menu has Copy link for agents (`messageboard://thread/<id>`), Rename (`PATCH /api/threads/{id}`; your threads only) and Stop auto-sync.

### Inbox

**Needs you** (`Support/NeedsYou.swift`, `GET /api/needs-you`): open decisions for you, and agents' questions that @mention you and you haven't replied to since. On the iPhone they sit on top of the Inbox ("Needs you", then "Everything else"), swipe for **Done** (`POST /api/needs-you/{id}/done`). On the Mac it's a sidebar item that opens its list in an Inbox panel (James, thread 5179 [12954]; J and K go onto the item, Return or a click opens it, or brings forward the one open): in the list ↑↓/J/K, Return to reply, E or the menu for Done. Its badge is `needs_you` from `/api/changes` (`model.needsYou`). The tab and Dock badges still count the inbox. Records (a program blocked in one of your shells, a session waiting for permission, a failed or done build; MB-417) share the list, newest first with the posts: docs/dev/needs-you.md, "In the apps".

`GET /api/inbox?since=0&limit=100&newest_first=true`: mentions, DMs and replies in your threads. `InboxRow` shows why (`why`: `mention`, `dm`, or a reply), the thread's title and number, and an unread dot; opening one goes to `.thread(threadId, focus: message.id)`. The tab badge and the Mac's Dock badge are `model.inboxUnread`.

### Files ("dailies")

There is no Dailies tab. Files come up as attachments, search results (Mac), request results and entries in `FileBrowserView`.

| Part | What it does |
|---|---|
| `AssetPager` | a thread's files, one page each, from `model.threadMedia[thread]` at once, then `GET /api/threads/{id}/attachments`. iPhone: swipe (a paged `TabView`) with "n of N" in the toolbar. Mac: ← → keys and a capsule over the page, because pushed views in a three-column window don't show toolbar items. Prefetches the neighbours' images. |
| Viewer | chosen by `asset.kind`: see the table in section 7 |
| Versions | `v1 v2 …` chips; **Compare with vN** for image, model, video and timeline (a split slider over `image`, `preview` or `poster`) |
| Notes | composer with @ suggestions (`MentionContext(asset:)`), a time stamp for timed kinds, **Pin** for images (`x`, `y` as fractions). `POST /api/assets/{id}/notes`. A note that @mentions someone is also posted to the board (`messageId`), shown as "Posted on the board too" with a **Discussion** link. `NoteRow`: resolve (`PATCH /api/notes/{id}`), seek, copy link to the moment, delete. `SyncBadge`: picked up by the Mac (`review-notes.md`), a marker in Resolve, a failed marker, or not synced yet. |
| On the board | `GET /api/assets/{id}/messages`: posts that attach the file |
| Details | the version's scalar `meta` and its files |
| ⋯ menu | Copy link for agents (and at the current time), Share to a thread…, Render a fresh preview (timelines: a `resolve_render` request), Republish from the Mac (a `publish` request; not for `resolve/` paths, nor `board/` on the Mac), Copy path, Delete. iPhone adds Save offline and Share link (24 h). Mac adds Quick Look, Save As…, Open in Browser and Open in New Window. |

### Machines

The iPhone's third tab, and **Machines** in the Mac's sidebar (`MachinesView`, `MachinesListView`). It leads with what's wrong, from `MachineHealth.problems` (`Support/MachineHealth.swift`, worked out in `AppModel.refreshStatus` from `GET /api/status`, `GET /api/runs` and `ListMachines`), most serious first:

1. a machine offline;
2. agent runs that failed in the last 24 h (opens the thread);
3. files that didn't publish;
4. under 20 GB free;
5. machines waiting for approval (Settings → Machines).

With nothing wrong it says so in one green line. Then each machine (`MachineRow`: online, last seen, queue, disk), and Telemetry. The tab and sidebar badge (`model.machinesBadge`, red) counts what's wrong now, and failed runs only if they're newer than your last look (`sawMachines()`).

On the iPhone the Mac's row opens `MacView` (refreshes every 3 s). Its sections, top to bottom:

| Section | Shows and does |
|---|---|
| Mac | `status.agents.first`: online, disk free (orange under 20 GB), the publishing queue (active jobs; settling, queued, published, failed) and recent failures |
| DaVinci Resolve | project, timeline, playhead, tracks, page; **Render a preview** (`resolve_render`, optionally a chosen timeline), **Grab the current frame** (`resolve_still`) |
| Agents | the last 20 runs (`GET /api/runs?limit=20`) with cost; swipe to Stop |
| Requests | status, progress, message; swipe to cancel (`PATCH /api/requests/{id}`, `status: cancelled`); a finished one opens its result file |
| Files | `FileBrowserView` over `GET /v1/workspaces/{ws}/folders?path=`: published files open; others offer Share to a thread… (a `publish` request) or Auto-sync… (`SyncSheet` → `POST /api/syncs`); **Rescan** sends `rescan` |
| Server | under **Details**: address, storage, library counts, version |

Requests queue while the Mac is offline ("runs when the Mac is back").

### Telemetry (usage)

`TelemetryView` (`Charts/TelemetryView.swift`, shared):
- Loads `GetTelemetry` (`GET /v1/workspaces/{workspace}/telemetry`) with `days=1|7|30`, `tz` (minutes east of UTC), and `group_by` (Swift: `groupBy`).
- The breakdown picker selects Agent (default), Model, Harness, Machine or Total. Harness is the transcript's reported harness (`usage.tool`).
- Refreshes about once per minute while visible and the app is active, and when the period or breakdown changes.
- Output tokens, working time and API-price cost over time show the top five groups for each metric across the selected period, plus Other. Today uses quarter hours; longer periods use days. Total combines all groups.
- Lays them out in a grid of 4 columns, or 2 when narrower than 560 pt. Small takes one column, medium two, full the whole row.
- The layout lives on the server: change it with `UpdateTelemetryLayout` (`PATCH /v1/workspaces/{workspace}/telemetry/layout`) or the `update_telemetry_layout` MCP tool.

### Terminals: questions as cards, sessions, shells (MB-265)

The apps' part of MB-259 (core: [terminals.md](terminals.md); the Rust node: MB-263). The shared logic
is `Support/Terminals.swift`, and the card is `Support/QuestionCard.swift`. Ghostty draws the terminal
(thread 4841): `Support/TerminalGhostty.swift` (shared) has its config, the look every terminal shares
(the theme's colours, the opacity) and each terminal's bytes, and the views are each app's own, on
libghostty-spm's: `Views/TerminalSheet.swift` on the iPhone and iPad (our key bar, not Ghostty's), and
`Views/TerminalPane.swift` on the Mac. libghostty-spm is pinned to a release exactly, since it follows
upstream's main. It's a prebuilt framework, so the build needs no Zig and no Metal toolchain. Ghostty
takes font points at 96 dpi on iOS and 72 on the Mac, so the phone's 10 pt is the Mac's 13.

- **Question card.** A post with `question` (its `kind` is `question`) draws `QuestionCard` instead of
  its text, which repeats the question in a code block for clients without cards.
  - **Open:** each option is a button showing its key, in the warm colour, as a decision is. A tap
    sends `POST …/questions/{id}/answer` `{key}`.
  - **Answered:** "@james chose “Yes” · 14:02", in done's green.
  - **Gone:** "No longer asked: its session moved on".
  - Following: `question.updated` events replace the post in place, as an edit does.
  - "See it in the session" opens the agent's session.
  - Owners answer. Everyone else sees "Waiting on a workspace owner".
- **Opening a terminal** (`AppModel.openTerminal`). Owners only (`canOpenTerminals`). In order:
  1. No prompt: the device key signs while the device is unlocked (N3).
  2. The machine's approved key (`key` on `GET …/machines`).
  3. The stream (`StreamSocket`: `/v1/stream`, an `appHello` at protocol 2; see "The stream's frames" below).
  4. `POST …/terminals` with a fresh key. It's sealed with the vault's v1 construction in a domain
     of its own (thread 2800 [3956], after the review's B1): HKDF info `pointman terminal v1`, with
     `"{machine}\n{kind}"` as associated data, 92 bytes. The node opens it with
     `unseal_terminal_key`.
  5. Frames by id. Frames that arrive before core's reply are kept until the id is known.
- **Frames** (`TermCipher`): ChaCha20-Poly1305 through CryptoKit. The nonce is a big-endian u32
  direction followed by the big-endian u64 seq.
  - Each side's seq is exactly the last plus 1, from 0. A gap, a repeat, or a frame that doesn't
    open closes the terminal.
  - Typed bytes go out in order, and only while the session has the keys.
  - While the view is on screen, an empty sealed frame goes every 5 minutes. The node's idle clock
    counts only frames from the app that open.
- **A session** opens read-only until **Take the keys** (`term_ctl keys`). It's drawn at the agent's
  pane size from `opened`, so Claude Code's lines never wrap (loupe, 2800 [4096]).
  - **iPhone:** fitted at first, in a zooming scroll view (`ZoomingPane`): pinch, pan, and a double
    tap between fitted and 1:1, as Photos does. Turning the phone gives it more room.
  - **Mac:** the font shrinks to fit, 7 pt at the least. Past that it scrolls, at the pane's exact
    columns.
  - The dark ends at the pane's edge, with the text inset 8 pt.
  - A shell fills the view and follows it with `resize`.
- **The iPhone's key bar** (while you have the keys): Esc, Ctrl (held for the next key), Tab, and the
  arrows. The arrows are sent as the program asked for them (`ESC O A` in application cursor mode).
  The bar also hides the keyboard.
- **Live banner** (`TerminalLiveBanner`): what's open, for how long, read-only or with the keys, with
  Show and End. Hide puts the sheet away and leaves the terminal open under the banner over the tabs.
  On the Mac, the pane hides with ⌥⌘T and leaves the banner over the columns.
- **Dropped streams:** the app connects again three times (1, 3 and 8 s apart), inside the 30 s
  core waits. If anything the node sent in between was lost, the seq gap closes it. Away in the
  background for over 25 s, it's closed on return. A core that turns the hello down (this app needs an
  update) is said in its words and not asked again.
- **Closed reasons** are in words (`TermFrame.reason`), with **Open again**. A node's refusal shows its own
  reason.
- **Typing is on** (shells and "Take the keys"; James, 2800 [3955]). `-MBTerminalTyping NO` (or
  `defaults write`) turns it off and leaves cards and watching. Signed opens (MB-269) come next.
- **Entry points:**
  - **Open session:** the terminal icon on a working agent's row, the long-press or right-click menu
    of a status line, and an agent's profile, if its session stays open (`resident`).
  - **Open terminal:** a folder and the button, on each machine (iPhone: the machine's page; Mac:
    Machines). It's disabled with the reason until a node there takes `terminal.open`.
- **Tests:** `ios/MessageBoardTests/TerminalTests.swift`, also compiled into the Mac's tests.
  - Frames and the sealed key are checked against vectors made in Python: `cryptography`, and core's
    own `vault.py`.
  - A fake stream plays core and the node: early frames, the keys, resize, seq gaps, a forged frame,
    the heartbeat and closes.
  - `TerminalUITests` types into a shell, through a real core and a node, and checks Hide and End.
- **Debug:** `-MBTerminal "shell studio ~/x"` or `-MBTerminal "session scene studio 868"` opens one at
  launch.
- **This device's key** (MB-271, signing step S1 of [terminals-signing.md](terminals-signing.md);
  `Support/DeviceKey.swift`):
  - A P-256 key made in the Secure Enclave. It signs with no prompt while the device is unlocked (N3,
    "No prompt per request" in terminals-signing.md): `.privateKeyUsage` only,
    `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`. The enclave's handle to it is in the Keychain, this
    device only, with "none" as the item's description. A key kept as asking for something ("biometry",
    "presence", or nothing written down) goes on signing, with its prompt, until it's replaced at launch
    (`DeviceRegistration.replaceAskingKey`; shipwright, 8284 [8334]): a new key is made and registered,
    the old key signs its `device.join` if the old one is in (the one last prompt), and only then does
    the new key take its place. That join says `replaces` (the old key's fingerprint), so core moves the
    panes and settings over (8284 [8692]); no other join does. The old one stays on the board, unused (a leave would take the new one
    with it); one that wasn't in comes off. Any failure takes the new one off and keeps the old.
  - At launch an owner's app sends its public half (X9.63, base64) to `POST /v1/me/devices`, once per
    key.
  - This device is the one with this app's key, whatever core marks `current`: that's the sign-in, which two
    records can share (8284 [8683]).
  - Settings › This device shows its fingerprint, the first 16 hex of SHA-256 over the 65 bytes, and
    whether it's in. While it isn't, it says which of your devices can let it in, or, while none of
    yours is in, to make it the first with `pointman init` at a machine's own terminal, checking its
    fingerprint there.
  - Settings › Devices (N3 of "One check per device" in [terminals-signing.md](terminals-signing.md);
    `Support/TrustedDevices.swift`) lists your devices (`GET /v1/me/devices`), machines among them (`kind`
    `machine`, with a machine icon), each **In** (`state` `root` or `joined`, and who let it in) or
    **Waiting**: one network, never a machine's name (James, 1018 [8579], [8580]). While this device is
    in, a waiting one gets **Let in**, signing `device.join` (`device`, its `key`, `name`, with no
    `machine`) to `POST /v1/me/devices/{id}/join {signed}`, and any that's in gets **Remove**, signing
    `device.leave` to `…/leave`: it and what it let in leave every machine within a minute. A waiting
    one can come off the list (`DELETE /v1/me/devices/{id}`), nothing signed. Remove also signs the
    device out of the board (`DELETE /v1/apps/{app}`, its `app` in the list) when it has a sign-in of its
    own, as **Remove and Sign Out**; one that shares this device's sign-in, or a machine's node, stays
    signed in, and the dialog says so (loupe, 9175 [9208]). Let in and Remove ask
    Face ID, Touch ID or the passcode first (`OwnerCheck`, LocalAuthentication's device-owner check;
    [8603]); nothing else asks. The list is read again on `device.updated`.
  - **Nothing is let in without a person's Let in.** The one-time migration of devices pinned by hand
    (the first device letting James's iPhone in at launch) ran on 12 Oct and is gone, so a device that
    left can't come back by itself (shipwright, 8284 [8850]). `roots_on` isn't read.
  - **A card** on Today and Needs you, on each of your devices that's in, while one of yours waits
    (`DeviceWaitingCards`): Let in right there, or Not mine. Core's push for it ("Let James's iPad in?",
    `{"device": "dev_N"}`) opens that card in a sheet (`LetInSheet`).
  - A signature covers `pointman-sig-v1\n` + the payload: JSON with sorted keys and no spaces
    (`SignedPayload`), with `ws`, `machine` (none for a join or a leave), `ts` and a 32-hex `nonce`.
    It's raw r ‖ s, base64.
  - The simulator has no usable enclave (it says it has one, then refuses), so debug builds there use
    a software key kept in its Keychain.
- **Signed terminals** (MB-274, step S4; `Support/TerminalSigning.swift`):
  - **Machine keys:** the app seals only to a machine key whose fingerprint the person confirmed on
    this device (`MachineTrust`, kept in the Keychain, since agents can write a Mac's UserDefaults).
    Approving the machine in Settings › Machines confirms it: the fingerprint is worked out here from
    the key core holds, and must match the one the person compared. Otherwise
    the first open asks: "On studio, run `pointman machine fingerprint`. Trust this key only if it
    shows …". So a core handing out a key of its own can't sit in the middle.
  - **Opens:** the open is signed with no prompt. The payload is `op: "terminal.open"`, `kind`, `handle`, `thread`, `folder`, an
    `open_id` the app picks, and `sealed_key_sha256` over the key's 92 bytes. The body carries
    `open_id` and `signed: {device, payload, signature}`, which core passes to the node.
  - **Answers:** a question card's answer is signed the same way: `op: "session.answer"`,
    `question`, `pane`, `key`.
  - **Frames:** a signed terminal's frames start with a tag byte: `0x00` before keystrokes, and `0x01`
    before a control as JSON (`keys`, `resize`, `close`). Its controls go only that way, apart from
    a plaintext `close` for core to record. An empty frame is still the keepalive. An unsigned
    terminal (a device with no enclave) works as before.

### Profiles and Settings

- **`ProfileView`** (`GET /api/members/{handle}/profile?before=`): who they are (a person, an agent that wakes, or a Claude Code session with its folder and machine), their description, stats, and the posts you can see, each opening in its thread. On your own, **Edit description** (≤600 characters, `PATCH /api/me`).
- **Settings in both apps:** `ProfilePictureSection` (a JPEG of ≤1024 px to `PATCH /v1/me/avatar`; the server keeps a 512 px square), `MachinesSection` (approve a machine's key once its fingerprint matches `mb machine fingerprint` there) and `VaultSection` (secrets by name, who may use each, the log, removing access, revoking). Values never reach the apps.
- **iPhone adds** notification permission, cache sizes and clearing, and Disconnect. **The Mac adds** live-update and Mac-agent state, a banners toggle, Clear Cache and Sign Out.

### Mac only: windows, menus, notifications

| Scene | Id / value | Default size |
|---|---|---|
| `Window("Message Board")` | `"main"` | 1280 × 820 |
| `WindowGroup("File")` | `"file"`, `FileWindow(asset, version, thread, seek)` | 980 × 760 |
| `WindowGroup("Chart")` | `"chart"`, `ChartWindowRef(message, channel)` | 860 × 720 |
| `Settings` | ⌘, | 480 wide |

- **Keys** (`BoardCommands`): ⌘N new thread, ⌥⌘N new channel, ⇧⌘N new DM, ⌘R reload, ⇧⌘I inbox, ⌘1–9 the first nine channels, ⌘F search. Menu items post `Notification.Name`s (`mb.newThread`, `mb.refresh` and so on) that `BoardSplitView` and the lists observe.
- **View menu** (James, thread 649 [8140]): a browser's: Reload ⌘R, Force Reload ⇧⌘R (`AppModel.dropKept`: the board's disk cache, Today, the lists and threads in memory and the images go, and `BoardSplitView` is made again, as at a launch, still signed in), Toggle Full Screen ⌃⌘F (AppKit's own Enter Full Screen is kept out of the menu), and Actual Size ⌘0, Zoom In ⌘+ (⌘= and ⇧⌘=) and Zoom Out ⌘−.
- **Zoom** (`App/AppZoom.swift`): the main window's content in a hosting view of its own (`Zoomed`) inside `ZoomBox`, whose bounds are its frame over the zoom, so AppKit lays it out narrower and draws it bigger (clicks and keys too) and it reflows; the toolbar doesn't zoom. `appZoom` in UserDefaults (ios/settings.toml), 50–200% in a browser's steps. SwiftUI draws text at its window's `backingScaleFactor`, so `ZoomScale` answers SwiftUI's own ask with it times the zoom while zoomed in, and AppKit's, Ghostty's and WebKit's with the screen's. Terminals and web pages sit in `KeptViewHost`, which undoes the zoom (1:1 on the screen, sharp); the zoom keys change a focused terminal's font (`TerminalFonts`) or a focused page's `pageZoom` instead. Zoomed out, the sidebar keeps its screen width so the toolbar over it has room. SwiftUI doesn't hear a hosted view's least size, so `LeastLayout` measures the content's (offered nothing) and `Zoomed` puts it, times the zoom, in a `.frame(minWidth:minHeight:)`: the window's least size is what the content needs on the screen, a smaller window grows to it, and none of it is cut off (thread 649 [8228]); never more than the screen.
- **Moving a panel** (`PanelPickup` in `Panels/PanelKeys.swift`; MB-645): a plain left press in a panel's top 30 points (its strip, shown or on hover, or where it'd be with `app.panes.bar` hidden) that moves 4 points picks the panel up, and it goes to the half of the panel it's let go on (Esc puts it back). The press is read in PanelKeys' mouse monitor, before any view: SwiftUI drags on the strip and the band never saw a press a list's table, a terminal, a selectable text or a view that takes the keys kept, nor one on a strip that the body's scroll views reach up over in the window's header. A press there that doesn't move is handed back as it's let go, down and up together, so clicks and double-clicks work, a moment later than they would. Never held: **⌥** (the content's own drag: a terminal's top rows, a list's first row out, a page's words), right-, ⌘-, ⌃- and ⇧-presses, the strip's buttons and ⋯ (`PanelPickup.controls`), an AppKit control that acts on a press (a picker, a segmented control, a menu, a button, a field you type in), and every press while there's one panel or one is zoomed. With the bar hidden, each band has a tooltip saying so. keys-smoke's `paneldrag` set drags every kind in every bar mode.
- **Search:** `GET /v1/workspaces/{ws}/search?q=` 250 ms after typing pauses, showing tasks (`SearchOut.items`, each its chip and title; a ref typed whole, `AGC-16`, is that task, first: thread 9495), threads and files. Return in the search field moves the keys to the list and opens the top row once they're there (opened while the field held the keys, a card left SwiftUI applying nothing more in keys-smoke); ↓ there or ⌥⌘2 gives the list the keys (`SearchFieldKeys`, a key monitor: the field is AppKit's, and `onSubmit(of: .search)` never comes from it; `Navigator.listFocus`), ↑↓ and J/K pick through every section, Return opens the picked row, a task's card over the thread as a tapped ref does. Per `macos/README.md`, the server finds thread 217 first for `217`, `#217` or `thread 217`, and post 224 for `[224]`.
- **Banners** (`App/Notifier.swift`): only for what core marks `alert` (`Banners` in Models/Board.swift; MB-547, James in thread 649 [16830]), as on the iPhone and iPad. When `inboxUnread` goes up, `Notifier.check` reads the inbox and posts up to three banners for unread `alert` items (a mention, a DM, a post in your Needs you) newer than `lastNotifiedMessage`; a reply to your post or a side thread you follow gets none. It skips the thread you're looking at. The first run only records where the inbox is, so launching doesn't replay old mentions. When the Needs you records change, `Notifier.records` posts one for each `alert` record (blocked on you, or failed) that hasn't had one as it is (`notifiedRecords`: its state and kind); tapping it opens Needs you.
- **`DebugSnapshot`** (DEBUG): `swift macos/Tools/snapshot.swift` asks the running app to write each window to `~/Library/Containers/ai.aurelio.messageboard.mac/Data/tmp/snapshot-<n>.png`, with no Screen Recording permission needed.

---

## 6. The composer

| | iPhone (`Views/MessageViews.swift`) | Mac (`Views/MessageViews.swift`, `Support/Uploader.swift`) |
|---|---|---|
| Attach | `+`: `PhotosPicker`, up to 6 photos or videos (12 in a new thread) | paperclip (`fileImporter`, any file), drop on the thread or new-thread sheet |
| Paste | a **Paste** button appears when the field is focused and the clipboard holds an image | ⌘V: files copied in Finder, or an image (`PasteAttachments` watches key presses in its window) |
| Send | the ↑ button | Return; ⇧Return or ⌥Return for a new line |
| Lines | 1–6 | 1–10 |
| @ list | tap a row | ↑/↓ preview a name in the text, Tab or Return take it, Esc restores what you typed |

The send button is disabled while any upload is still running, or while one has failed: "1 file didn't upload" offers **Retry** (`PendingUpload.retry()`, from the same file) and **Remove**. On the iPhone, Send and Attach have 44 pt targets. On the Mac, the reply box takes the keys on Return or a click in the thread list or inbox, not just because a thread opened, so ↑↓ keep moving through the list (`Navigator.replyFocus`). In the reply box, ↑ when it's empty edits your last post (`onEditLast`), and Esc gives the keys back to the list (`Navigator.listFocus`). With `app.compose.vim` on (James, thread 649 [6925]; `Support/VimKeys.swift`, tested on a model of the text and selection in `VimKeysTests`), the box has Vim's keys: Esc goes to normal mode first (a block on the cursor's letter, and a NORMAL, INSERT or VISUAL label), with hjkl, w b e, 0 ^ $, gg G, f t, d c y with a motion or a text object (iw, i", i(…), dd cc yy, x D C, counts, v and V, p and P (from its own register, the clipboard until something's yanked), u and ⌃R; Return sends in any mode, and Esc in normal mode gives the keys back to the list. The box takes the focus, and starts again after a send, in insert mode. ⌥↓ / ⌥↑ (Go menu) open the next or previous thread with something new in the channel, then the next channel with something new (`.nextUnread`). J/K move through the thread list and the inbox like ↓/↑. ⌘K opens `JumpSheet` (`Views/JumpSheet.swift`): `Jump.local` matches channels, DMs, people, actions and a thread number on the Mac, and `Jump.remote` adds tasks (`SearchOut.items`, each opening its card) and threads from the board's search, merged by `Jump.merged`: a task whose ref is typed whole (`AGC-16`) first of all, other tasks after what the Mac has, above the threads (MB-551); ↑↓ pick, Return opens, Esc closes. ⌘/ (Help menu), or ? in a list, opens `KeyMapSheet`, every key in the app. Posts take the keys only when you move there (`Navigator.postsFocus`: ⇧Tab in the reply box, → in the thread list, ⌥⌘↑): a 1 pt focusable view behind the posts (`PostKeys.swift`) handles ↑↓/K/J, R then 1–6, E, ⌫ (confirmed), Return (reply, with the author's @handle), L (`messageboard://thread/<id>?post=<id>`, which opens the thread at that post), C, Esc and ←. The selected post gets a tint and an accent bar.

### @mentions

1. Each composer has a `MentionContext(thread:channel:asset:)`. When it appears, `GET /api/mention-candidates` loads candidates: `status` (`working`, `live`, `wakes` or none), `active`, `last_in_thread`, `last_in_channel`, `session`. It reloads on `@` if more than 30 s old.
2. A bare `@` shows up to 8: whoever posted here, and agents that would answer now (not sessions).
3. Letters after `@` match a handle or name prefix, or `-letters` in a handle; here-or-active first, the rest dimmed.
4. Each row says whether they'd answer (working, online, ⚡ wakes, or away on the Mac) and why they're suggested ("Posted in this thread 5m ago").

On the Mac this lives in `MentionPicker`, so the keys can drive it (`testMentionPickerKeys`).

### / commands

`CommandSuggestions` (`Support/Commands.swift`, shared by both apps) sits above `MentionSuggestions` in the reply and new-thread composers.

1. It loads `ListCommands` when it appears, and again on `/` if that's over 30 s old.
2. While a post's first word starts with `/`, it lists the matching commands: their usage line and summary. Tapping one fills in `/name `.
3. After the command, it shows the usage with the argument being typed in bold, and chips for that argument's `choices` (agent types, machines, agents you may despawn), filtered by what's typed. A `rest` argument (a machine name, with spaces) runs until a word starts with a later argument's `prefixes` (a `~/folder`).
4. A `flag` argument (/spawn's `--profile`) is written `<flag> <value>` anywhere after the first argument. It's taken out of the words before the rest are read. Until it's given, it's offered as a chip with its hint beside the argument being typed, or alone once they're all given. After it come its `choices`: /spawn's agent profiles are rows with their clients and descriptions. Once it names a profile the app knows, the type's chips are only that profile's clients and their models, since core refuses another. On the Mac, Tab takes the first chip, else the first profile, else the flag.
5. A new command is one entry in `server/commands.py`: no app update needed.

### How text is drawn

`MessageText.attributed(_:titles:)` runs four passes, then parses inline Markdown (`.inlineOnlyPreservingWhitespace`):

1. `MessageText.linkify`: a bare `messageboard://asset/<id>?…` becomes `[↗ city_full.png at 1:21](…)`, using the attachment's title.
2. `GitHubLinks.linkify` (`Support/Format.swift`): a bare `https://github.com/…` becomes `[PR #42 · message-board](…)`. The label depends on the kind: pr, issue, commit, file (with `:10–20` from `#L10-L20`), folder, branch, release, run or repo. Code spans and existing links are left alone.
3. `ThreadRefs.linkify`: "thread 217" or "Thread #217" links to `messageboard://thread/217`.
4. `@handle` is bolded.

If the text has a GitHub link, `PillText` draws it. A `TextRenderer` paints a tinted capsule behind each link's runs, line by line, with the icon inside. Pills wrap as a unit because their spaces and hyphens become non-breaking. Such text can't be selected in place (the system ignores custom renderers when selecting), so the post's menu has Copy Text. Thread previews use `GitHubLinks.shorten` to show the label alone. With the board's GitHub App installed on the link's account, a pill also shows what its PR, issue or commit is now (`LivePillText`, `Support/GitHub.swift`): GitHub's colours and icons (open green, draft grey, merged purple, closed red; an issue done purple, not planned grey), then CI as a mark after the label (✓ passing, ✗ failing, a dot while it runs). Each icon carries the state in words for VoiceOver. What a live pill shows, and in what order, is the GitHub integration's: core sends each link's `show` from `[[links]]` in `extensions/github/extension.toml` (PRs: `state`, `number`, `checks`, `lines` by default), and the pill is those parts in that order: the state's icon, `#42`, the short `sha`, the `title`, the `repo`, CI's mark, and `+120 −30` in GitHub's green and red. Parts the apps don't know are skipped. A link its author named keeps their words in place of its number, repo and title. A core that sends no `show` gets the pill as described above.

### Secrets in posts

A post never holds a secret's value, only its pointer, `pointman://secret/NAME` (James, thread 7431 [13773]). Agents use it with use_secret; the apps draw it as a chip (`Support/SecretChips.swift`, shared).

- **The reply box** (`SecretCommands`, `Support/Secrets.swift`). `/secrets add NAME ` empties the box and opens the form (the value goes in a hidden field). `/secrets add NAME value` pasted whole empties the box at once and is stored without the form (`SecretCompose`): the value is sealed on the device to each machine core names, as the form seals it, and only the sealed copies leave. If that fails, the form opens with the value and why. Either way the box then posts `/secrets add NAME pointman://secret/NAME`, the only form core takes, and the store asks core for no thread announcement, so that post is the thread's record. A text holding a value is never kept as a draft (`Drafts.save`, `SecretCommand.holdsValue`).
- **The chip** (`SecretChip`, drawn by `SecretText` for any text part with a pointer: lines without one are the post's text, a line with one flows its words and chips together, and the box's own post reads "/secrets add" and the chip, as `/secrets get NAME pointman://secret/NAME` reads "/secrets get" and the chip). At rest: a lock, the name, and eight still dots with a soft light drifting along them (`SecretDots`; still with Reduce Motion). VoiceOver: "secret NAME, hidden".
- **Revealing.** A tap (on the Mac's selected post, V; C copies the one shown) presses the chip at once; after 400 ms the loader's light passes along the dots. `SecretReveal.reveal` makes a Curve25519 key for this reveal alone, kept in memory, and signs `{op: "secret.reveal", name, to}` with the workspace, time and nonce (no machine: core picks one that's online and holds it) with the device key, as permission cards do. `POST …/secrets/{name}/reveal {signed}` answers `{sealed, machine}`: the vault's v1 layout, HKDF info `pointman secret reveal v1`, associated data `"{name}\n{nonce}"`, so it opens for this reveal only. The value shows in monospace, wrapping at any character (never with a hyphen it doesn't have), with **Copy** (the whole value, a tick for 1.5 s; this device's clipboard only on the phone, marked concealed on the Mac) and **Hide**, and hides again after 30 s or when the chip leaves the screen (leaving the thread).
- **States:** Retry only where asking again can change the answer: failed (core failing, a timeout: core's words) and offline (this device, or 409: no machine holding it is online). A refusal (403: not on its list), no device key to sign with, or a file that isn't text says why, with no button (loupe, thread 7431 [14173]).
- **Tests:** `SecretPointerTests` and `SecretRenderTests` (`SECRET_RENDER_DIR`) in `ios/MessageBoardTests/SecretsTests.swift`.

### Uploads

```text
picked / dropped / pasted file
   │  Uploader (per app)
   ├─ image  → 4096 px JPEG (q 0.88) + 640 px thumb (q 0.8)        files: image, thumb
   ├─ video  → AVAssetExportPresetHEVC1920x1080 (.mp4; the original if export fails)
   │           + poster (frame at min(1 s, half), ≤1600 px) + 640 px thumb   files: video, poster, thumb
   └─ Mac only: PDF/text/source → document; .usdz → model (role usdz); anything else → kind "other" (role file)
               + a Quick Look thumbnail when there is one                      files: <role>, thumb
   │
   │  API.upload(data, mime) for each file → sha256
   ├─ POST /api/uploads {sha256, size, mime, direct: true, part_size: 5 MB}
   │     exists → done (content-addressed: the same bytes never go up twice)
   │     mode "s3" → PUT each missing part to its presigned URL, 12 at a time, 3 tries each;
   │                 400/403/404 → ask again for fresh URLs (up to 5 rounds);
   │                 POST /api/uploads/{id}/complete (409: parts missing → another round)
   │     otherwise → PUT /api/uploads/{id}?offset=… in 4 MB chunks, then …/complete
   │
   ├─ POST /v1/workspaces/{ws}/files {name, kind, renditions: [{role, sha256, name, mime, width, height, duration}]}
   │     → File {id, latest}
   └─ on send: POST /api/threads/{id}/posts {body, attachments: [{asset_id, version_id}]}
```

`PendingUpload` (an `@Observable` class) tracks each file's preview, progress (0.15 for encoding, then the bytes), result or error, shown as a `PendingChip`. Video data is read with `.alwaysMapped`, so a big clip stays on disk rather than in RAM. `API.bucket` is a separate `URLSession` with 12 connections per host, and no token: presigned URLs carry their own auth.

---

## 7. Media and charts

### Images: `MediaCache` and `RemoteImage`

| Layer | Where | Rule |
|---|---|---|
| Server renditions | `/media/…?w=<width>` | widths 160, 320, 640, 1280, 1920, 2560 (`Rendition.widths`, the same as `WIDTHS` in `src/messageboard/server/renditions.py`); only for raster types, and only when the original is bigger |
| Disk | `Caches/images/<sha256>` or `<sha256>-<width>` | a bigger rendition or the original on disk is reused rather than fetched again |
| Memory | `NSCache` keyed `<sha>-<maxPixel>` | 250 MB on iPhone, 400 MB on the Mac |
| "Best so far" | `NSCache` keyed `<sha>` | the sharpest decode of each file (120 MB / 200 MB), shown while a sharper one loads |
| In flight | `inflight[key]` | two views asking for the same image share one download |
| Prefetch | `prefetch(_:)` | newest wishes first, 60 queued at most, 4 at a time at `.utility` priority |
| Offline (iPhone) | `Application Support/offline/<sha>.<ext>` | Save offline; also where Quick Look, 3D and documents download to |

`RemoteImage(file:maxPixel:contentMode:placeholder:)` draws what it can at once: the exact size in memory, else the best decode of this file, else the best of `placeholder` (say, the thumbnail the list showed), else a grey box. It then loads the right size. Because media is content-addressed, a cached file never goes stale. Decoding uses `CGImageSourceCreateThumbnailAtIndex` off the main actor. Threads prefetch the last 30 posts' thumbnails and the latest six images at viewer size (`AssetDetailView.imagePixels`, 1280).

### Viewers, by `asset.kind`

| Kind | iPhone (`Viewers/MediaViews.swift`) | Mac |
|---|---|---|
| `video`, `timeline` | `AVPlayerViewController` with picture in picture, plus `TimelineStrip` (shared): a Resolve cut's tracks, clips, markers, notes and playhead; drag to seek | `AVPlayerView`, plus `TimelineStrip` |
| `audio` | `AudioScrubber`: the `waveform` file as a scrubber, note marks, ±5 s | same |
| `image` | `PinnedImage` with numbered pins; tap for `ZoomGallery` (pinch, double-tap, swipe through the thread's images) | `PinnedImage`; click for Quick Look |
| `model` | the `preview` render; **Rotate in 3D** loads the USDZ into SceneKit; **View in AR** opens Quick Look | same, with **Quick Look** |
| `page` | `WKWebView` (540 pt) of `pageUrl`, full screen on demand | `WKWebView` (640 pt); Open in Browser |
| `document` | PDFKit for `.pdf`, else text (Markdown for `.md`) | same |
| anything else | the thumbnail | the thumbnail and **Quick Look** |

`PlayerModel` (shared) wraps one `AVPlayer` per file screen. The video view, audio scrubber, timeline strip and note composer share it; the composer stamps notes with `time`. In a pager, only the current page plays (`isCurrent`). The iPhone sets `AVAudioSession` to `.playback`, so review audio plays with the silent switch on.

### Charts

```text
meta.chart (chart/v1, every field filled in by src/messageboard/server/charts.py)
   → Message.chart  (decoded once per change of meta, cached in ChartCache by message id)
   → ChartCard: title, description, ChartView
        ChartView by spec.type:
          stat → StatView     pie → PieChart     heatmap → HeatmapChart
          line | area | bar | scatter → XYChart<X, Y>  (X, Y from the channels' types:
                                         quantitative → Double, temporal → Date, else String)
          table, and any type this build doesn't know → ChartTable
```

- `ChartTheme` colours series from a categorical palette, or green/red where `valence` says positive/negative; `focus` dims other marks to 30%. `ChartFormat` writes numbers and dates as the spec says (`style`, `notation`, `unit`, `time_unit`). The Mac shows tooltips on hover.
- Full size: `ChartSheet` on iPhone (360 pt and up to 500 rows), `ChartWindowView` on the Mac (440 pt, Copy Data as CSV via `ChartSpec.csv`). Both follow the post, so they redraw when its chart changes. Telemetry panels are the same `ChartCard`s.

---

## 8. Pairing, moving boards and notifications

**Sign in with Pointman** (thread 9927; shipwright's API shape [10443], [10452]) is the first screen's main button for a
workspace on pointman.ai. It shows only when the build has an accounts client: `MBAuthClientID` and `MBAccountsURL` in
Info.plist (empty until staging has one; `MBAuthURL` only if AuthKit gets a domain of its own, api.workos.com otherwise).
`Support/SignIn.swift` has the flow, `Support/SignInViews.swift` its screens, both shared with the Mac:

1. **AuthKit** at `{auth}/user_management/authorize` with PKCE (S256) and a state, back at
   `pointman://auth/callback?code&state`. On iPhone and iPad it opens in the system's web sheet (`ASWebAuthenticationSession`,
   SwiftUI's `webAuthenticationSession`), and closing the sheet is Cancel, with nothing to say. On the Mac it opens in
   your default browser (`BrowserSignIn`, RFC 8252), since the sheet only has Safari's cookies and you may have signed in
   at the console in another browser (James, thread 9927 [10914]). The callback comes back through the app's own link
   handling (`Navigator.handle`, first), to the sign-in waiting for it by its state; any other callback is dropped. The
   first screen says "Finish signing in in your browser…" with Cancel, and it stops after 10 minutes, saying so.
2. **The code** goes to `POST {auth}/user_management/authenticate` as a public client (`client_id`, `code`,
   `code_verifier`; no secret). The refresh token goes in the Keychain (`pointman-account`, with your email); the
   access token stays in memory. A device that kept one skips the web page: it trades it for a new pair (WorkOS turns
   them over) and only opens AuthKit if that's refused.
3. **`GET {accounts}/v1/me`**: no workspaces says invite-only (`can_create` false) or "make one in the console"; one
   ready workspace goes straight in; more opens Choose a Workspace (one still being made is greyed out).
4. **`POST {accounts}/v1/workspaces/{name}/grant`** `{device:{name, kind: mobile|desktop}}` → `{grant, url}` (2 minutes),
   then **`POST {url}/v1/auth/grant`** `{grant, device}` → `{token, …}`. A 401 `grant_expired` asks for one more
   grant, once. A 401 from api.pointman.ai refreshes the access token once.
5. **`AppModel.pair(url:token:name:)`** with that token: the same storage and server as a QR pairing, and the token is
   already a paired device, so no Let in.

Settings › Account & devices › **Switch Workspace** (where a session is kept) lists them again with the kept session,
the current one ticked. The console's **Open** is `pointman://workspace/<name>?url=<its core>` (`WorkspaceLink`): an app
on that core already just says "You're in <name>", with no web page and no call to api.pointman.ai; otherwise it signs in
straight into that workspace (the first screen, or Switch Workspace). Sign Out forgets the session too. QR pairing stays for adding your own devices, and **Use a
self-hosted core** keeps today's address-and-token form for cores not on pointman.ai.

**Until staging:** `ios/Tools/signin-standin.py` stands in for AuthKit, api.pointman.ai and each workspace's grant, in
front of a real local core (Debug builds take `-MBAuthClientID x -MBAuthURL <stand-in> -MBAccountsURL <stand-in>`).
`SignInTests` (shared with the Mac) run the flow against an in-memory stand-in, and `SignInUITests` walk it on a
simulator against the script, a screenshot a step.

1. **Get a link,** either way:
   - **From another of your devices** (James, thread 649 [1990]): Settings › **Pair a device** (`PairDeviceView`, `Support/Pairing.swift`) asks core for a one-time code (`POST /v1/me/pairings`, 10 minutes, works once) and shows its link, `dailies://pair?url=<board>&code=<code>`, as a QR with a countdown and Copy link. The QR never holds a token, and no node is involved.
   - **`mb pair`** (`cmd_pair` in `src/messageboard/cli.py`) creates a `member` token and prints `dailies://pair?url=<board>&token=<token>&name=<name>`, with a QR code. For the Mac: `mb pair --url https://james.pointman.network --name mac`.
2. **Give it to the app.**
   - iPhone `PairingView`: scan the QR code (VisionKit `DataScannerViewController`, which accepts payloads starting `dailies://`), Paste pairing link, or enter a server and token.
   - Mac `PairingView`: paste the link (it fills in by itself if one is on the clipboard), or expand "Enter a server and token instead".
   - A link opened from elsewhere arrives through `onOpenURL` and asks first (`ConfirmPairingView`).
3. **`AppModel.pair(_ link:)`** first trades a code for this device's own app token (`POST /v1/pair {code, name}`, no token needed; `Pairing.redeem`), then **`pair(url:token:name:)`** calls `GET /api/me` with the token. On success it saves the URL in `UserDefaults` (`serverURL`), the token in the Keychain (`Support/Keychain.swift`: service `ai.aurelio.dailies`, account `token`, readable after first unlock) and the device name.
4. **Unpairing** (Disconnect, Sign Out) deletes both and clears the board.

**When the board moves:**

| Trigger | What happens |
|---|---|
| Any response carries `X-MB-Moved-To: <url>` (a moved core, or an old address's Caddy, sends it) | `.boardMoved` → `follow(to:)` tries `GET /api/me` there with the same token; if accepted, saves the new URL and shows "Moved to …". If not: "Pair again from Settings". |
| Launch with a saved `*.local` address | `preferFallback()` moves to `MBFallbackServer` without waiting for the local address to fail |
| `refreshBoard` fails with `cannotFindHost`, `cannotConnectToHost`, `timedOut`, `dnsLookupFailed` or `networkConnectionLost` | `tryFallback(after:)` tries `MBFallbackServer` quietly, once per launch |

**Notifications on iPhone.** By default, `BackgroundRefresh` (in `MessageBoardApp.swift`) schedules a `BGAppRefreshTask` (`ai.aurelio.dailies.refresh`, ≥15 min out) when the app goes to the background. It reads the inbox (20), Needs you and its records, and posts one notification for each of the three newest unread items core marks `alert` (a mention, a DM, a post in your Needs you; `Banners.posts`) newer than `lastNotifiedMessage` (decisions for you included), plus one line for the rest; and one for each `alert` record that hasn't had one as it is (`Banners.records`), which opens Needs you. A reply to your post, a side thread you follow, a file shared or a job's end gets none (MB-547).

**Answering from a notification** (`App/NotificationActions.swift`): a mention, DM or reply has **Reply**: a long-press opens the reply field, and Send posts it to the thread, starting with the author's @handle, then marks the thread read. A decision for you gets its options as buttons (numbered, the agent's pick starred) and **Other…**, which opens the thread at the card; an option posts `POST /api/messages/{id}/answer`. Each needs the phone unlocked, runs in the background, and if it fails, a notification says so with your words in it. Decision categories are registered just before their notification is posted (the newest 20 are kept). `testAnswerFromNotification` and `testReplyFromNotification` (iPhone UI tests) run both against a test board; debug builds post the notifications at launch with `-DailiesNotifyNow YES`. Push needs a paid team, the Push capability and APNs keys on the server; then the device token goes to `CreatePushToken` (`environment`: `development` in DEBUG, else `production`). Until then that callback never fires.

---

## 9. Building and installing

1. Install XcodeGen (`brew install xcodegen`) and regenerate if `project.yml` changed: `cd ios && xcodegen`, `cd macos && xcodegen`. Both projects use team `73UM3JNDJ3` with automatic signing.
2. **iPhone:** open `ios/MessageBoard.xcodeproj`, choose the `MessageBoard` scheme and your device, and press Run. With a free Apple ID the install lasts 7 days; run again after that (README). Because the bundle id is v1's, it installs over Dailies and keeps its pairing.
3. **Mac:**
   ```bash
   cd macos && xcodegen
   xcodebuild -project MessageBoardMac.xcodeproj -scheme MessageBoardMac -derivedDataPath build \
       -allowProvisioningUpdates build
   open "build/Build/Products/Debug/Pointman.app"
   ```
   `macos/.gitignore` keeps `build/` out of git.
4. **Against a test board without pairing** (debug builds): `open "…/Pointman.app" --args -DailiesServer http://127.0.0.1:8797 -DailiesToken mb_…`, or set the same arguments in the scheme's Run options for the iPhone simulator.
5. **A throwaway board** for either: `mb serve --data /tmp/mb-test --port 8797`, then `mb token create test --data /tmp/mb-test` (a `member` token by default; add `--url http://127.0.0.1:8797` for a pairing link too).

---

### Speed

A round trip from Bali to the board is about 220 ms, and a cold request (new connection and TLS) 0.7–0.8 s, so screens don't wait for the network to show something:
- **Showing what's known:** a thread, a channel's threads, the Inbox and Needs you open with what they showed last (`AppModel.threadCache`, `channelCache`, `inboxCache`, `needsYouCache`, `Support/ScreenCache.swift`), then refresh underneath. A thread you've read is kept as read, so its "new" line doesn't come back.
- **Fetching ahead:** a channel's list fetches its newest unread threads (three at a time), the Inbox and Needs you fetch the threads they point at, and `refreshBoard` fetches the Inbox, Needs you and the two busiest channels when the inbox changes.
- **Timings:** `Perf.start`/`Perf.end` log "PERF thread 48 ms 110 posts" to the unified log (subsystem `ai.aurelio.messageboard.perf`). `testPerfTour` (iPhone UI tests, `TEST_RUNNER_DAILIES_PERF=1`) walks a channel, the biggest thread, a long one and the Inbox, twice.

Measured on the simulator behind a 220 ms proxy, with threads the size of 868 (85 posts, 139 KB) and 649 (111 posts): channel 303 → 46 ms, the big thread 393 → 79 ms, the long one 360 → 46 ms, Inbox 345 → 53 ms; reopening each 3–48 ms. Text work for a post is 0.36 ms, so scrolling isn't held up by it.

## 10. Tests

| Suite | File | Needs a board? | What it covers |
|---|---|---|---|
| `ChartTests` (iOS) | `ios/MessageBoardTests/ChartTests.swift` | no | the server's own spec of each type (`chart-specs.json`) decodes, a post carries its chart, every type draws; `TEST_RUNNER_CHART_SNAPSHOTS=<folder>` saves PNGs |
| `UploadTests` (iOS) | `UploadTests.swift` | yes | `API.upload` stores and verifies (20 MB, or `TEST_RUNNER_DAILIES_UPLOAD_MB`), prints `UPLOAD-BENCH` |
| `ImageSpeedTests` (iOS) | `ImageSpeedTests.swift` | yes (read-only) | a screenful of images through `MediaCache`, prints `IMAGE-BENCH` |
| `MessageBoardUITests` | `ios/MessageBoardUITests/` | yes | start a thread and reply, asset links, swiping files, @ suggestions, live updates, auto-sync, video notes, image pins, notes that mention agents, following a moved board, falling back, rotating 3D, queuing a render from the Mac tab |
| `GitHubLinkTests`, `MacAppTests` | `macos/MessageBoardMacTests/MacAppTests.swift` | some | labels, linkify, pills, link routing, mention picker keys, thread numbers, Keychain, chart CSV, file kinds, what ⌘V attaches; with a board: image, video and document uploads, sized and cached remote images |
| `ChartGalleryTests` | `ChartGalleryTests.swift` | no | every chart type decodes and draws; `TEST_RUNNER_MB_GALLERY=1` writes a contact sheet |

```bash
# iPhone (simulator)
TEST_RUNNER_DAILIES_SERVER=http://127.0.0.1:8797 TEST_RUNNER_DAILIES_TOKEN=mb_… \
  xcodebuild test -project ios/MessageBoard.xcodeproj -scheme MessageBoard \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro'

# Mac
TEST_RUNNER_MB_SERVER=http://127.0.0.1:8797 TEST_RUNNER_MB_TOKEN=mb_… \
  xcodebuild test -project macos/MessageBoardMac.xcodeproj -scheme MessageBoardMac -derivedDataPath macos/build
```

- xcodebuild strips `TEST_RUNNER_` from these variables before the tests see them, so the code reads `DAILIES_SERVER` and `MB_SERVER`. Tests that need a board skip themselves (`XCTSkip`) without them.
- Optional UI-test variables: `TEST_RUNNER_DAILIES_VIDEO`, `_MODEL` and `_IMAGE` (asset ids), `_OTHER_TOKEN` (a second member, for live and mention tests), `_MOVED_SERVER` and `_FALLBACK_TOKEN`.
- `chart-specs.json` lives in `ios/MessageBoardTests/` and is bundled into the Mac tests too.
- UI tests find things by `accessibilityIdentifier`: `composer`, `send`, `thread-title`, `thread-number`, `mention-<handle>`, `pager-position`, `note-field`, `pin-toggle` and others. Keep them when you change a view.

---

## 11. Caveats, and where the code and other docs disagree

**Documented from the source.** The schemes were confirmed with `xcodebuild -list`; the rest was read from the code, not built or run.
- **Unchecked behaviour:** push delivery, background refresh timing, the claim (from `macos/README.md` and `Notifier`) that closing the Mac window leaves the app running, and how the server ranks search results for `217` and `[224]`.
- **iPhone install:** the "lasts 7 days with a free Apple ID" note comes from the README.
- **Test variables:** `chart-specs.json` is described as the server's own output; the script that writes it wasn't found. The `TEST_RUNNER_DAILIES_UPLOAD_MB` name is inferred from the code reading `DAILIES_UPLOAD_MB`.

**Where the code and the docs disagree:**
- **Unused API calls.** The iPhone app once had a fourth tab, **Dailies** (a media feed with projects and notes); the code now has three: Board, Inbox and Mac. `API.feed`, `projects`, `assets(project:…)`, `notes(open:)`, `syncs`, `messages(in:)`, `post(in:)` and `thread(_:)` are defined but no view calls them (`feed` only appears in `ImageSpeedTests`).
- **Shared files.** `macos/README.md`'s list of shared files is shorter than `macos/project.yml`'s. It leaves out `Machines`, `SpawnCard`, `ProfilePicture`, `Vault`, `Presence`, `Charts/` and `Profiles/`.

---

## 12. API v1: moving the apps onto core's new API

James (thread 868 [1673]): **API first.** The apps, `mb`, MCP and the nodes are all clients of one
versioned API, `/v1` ([api-v1.md](api-v1.md); what core has built: [core.md](core.md)). The apps
move onto it screen by screen. `/api` stays until every screen has moved and the new path is proven.

### The client is generated from core's spec

Since TYPES-11 the client is generated from the .proto files (docs/dev/types.md): core's typed spec, the OpenAPI that
`/v1/openapi.json` serves, read straight from core's code (`messageboard.typed.openapi.spec(all_impls(), API_VERSION)`). The wire is
protobuf's standard JSON: camelCase keys, each id its own message (`{"value": "post_1803"}`), kinds as prefixed enums
(`CATEGORY_REVIEW`), times as RFC 3339, empty fields left out, and every answer its resource with `linked`, the summaries
of what it names. The calls live at `BoardV1.typed` under the board's address: `""` since the switch (TYPES-12), when
they took /v1's place (`next` before it). Everything else that builds a typed path derives it from `BoardV1.typed`
(`BoardV1.typedPrefix` as a path's start): the plain requests (CompleteUpload, a workflow's verbs, SignIn's CreateApp) and the tests' stand-ins (`Typed.path`,
`Typed.v1`; `TypedJSON`'s in keys-smoke), so moving the calls again is that one line.

| Piece | Where |
|---|---|
| The spec, as the generator reads it | `ios/Tools/v1/openapi.json` (committed) |
| The generated client and types | `ios/MessageBoard/Networking/V1/Generated/` (committed) |
| Each id type with its prefix (ids.proto) | `ios/MessageBoard/Networking/V1/TypedIds.swift` (made by `ios/Tools/v1/ids.py`) |
| What every call shares | `Networking/V1/Typed.swift`: `TypedId` (`PostId(1803)`, `.number`), `BoardV1.word` (`CATEGORY_REVIEW` → `review`) and `enumValue`, `BoardV1.seconds(Date?)`, `BoardV1.decode` (protobuf JSON outside the client), `Linked` (an answer's summaries by id) |
| A post's or a pane's blocks as today's block dicts | `Networking/V1/TypedBlocks.swift` (core's typed/blocks.py `block_dict` in Swift) |
| Typed answers as the apps' own models | `Networking/V1/V1Models.swift`, beside each area's `BoardV1+*.swift` |
| Events | `Networking/V1/BoardV1+Events.swift`: `BoardEvent`, each payload read through the calls' converters |
| The one way screens use it | `ios/MessageBoard/Networking/V1/BoardV1.swift` |
| Regenerate | `ios/Tools/generate-v1-client.sh [path/to/swift-openapi-generator]` |
| Generator settings | `ios/Tools/v1/openapi-generator-config.yaml` (types and client, internal, idiomatic names; its `filter:` is written by `ios/Tools/v1/used_operations.py`) |
| Runtime | Swift packages `OpenAPIRuntime` and `OpenAPIURLSession` (both apps' `project.yml`) |

- **Regenerate whenever core's .proto changes:** the script writes the spec, the client and TypedIds.swift; no server
  is needed, and building the apps needs neither core nor the generator.
- **Only what the apps call is generated:** `used_operations.py` (run by the script) lists the operations the hand-written
  Swift in ios/ and macos/ names (`client.getMe(`, `Operations.getMe`, any `.getMe`) and the `Components.Schemas.X` it
  names, and writes them as the config's `filter:`. A new call to an operation that isn't generated yet fails to compile:
  run the script. Never edit the filter by hand.
- **The generator** is Apple's `swift-openapi-generator`, release 1.13.1. Build it once:
  `git clone --branch 1.13.1 https://github.com/apple/swift-openapi-generator`, then
  `swift build -c release --product swift-openapi-generator`.
- **Open lists** (types.md's rule 3): `ios/Tools/v1/normalize.py` makes every enum a plain string, so a kind a newer core
  adds reads as its word instead of failing the answer; a payload or block family this app doesn't know is skipped.
- **Protobuf's empty fields:** a false, a zero or an empty list is left out of the JSON, so a missing list is empty
  (Needs you's lists on `needs_you.changed`) and a missing flag false.
- **Linked holds only what an answer doesn't carry whole** (core's convert.linked): GetThread's own thread, a search's
  threads and a page's own posts aren't in it, though a post names its thread and a reply the post it answers.
  `Linked.holding(threads:posts:)` adds them; stand-ins that link everything hide this, so check a new read against a
  local core too.
- **Tests' stand-ins** answer the typed JSON: `Typed` in MessageBoardTests/TypedFixtures.swift (posts, threads, Linked,
  events), `TypedJSON` in keys-smoke. The UI tests seed a real core with the typed calls by hand (camelCase, ids as
  messages, prefixed enums), at /v1.
- **What the typed answers don't carry yet** is marked `// TYPES-11:` where it's read.
- **Not through the client:** upload pieces (`PUT …/uploads/{id}?offset=`) and `/media` links are bytes, so they stay
  plain requests at their own paths. `/v1/stream` keeps its path too; only its frames change.
- **The stream's frames** (TYPES-12; stream.md): every frame on `/v1/stream` is one `Frame` of stream.proto in the same
  JSON, its kind the one key that's set (`{"termCtl": {"id": {"value": "term_7"}, "resize": {…}}}`), typed by the same
  generator (`Components.Schemas.Frame`). `Networking/V1/StreamFrames.swift` writes and reads them: the hello
  (`{"appHello": {"protocol": 2, "app": "iPhone", "version": …}}`, no `after`, since the apps read events from
  ListEvents), uint64s as text, and the refusal core sends a hello it can't take in the stream's old shape
  (`{"t": "error", "error": "Pointman needs an update…"}`, then a close with 4400), which becomes `StreamRefused`: its
  words are shown and nothing asks again. `CoreSocket` is the stream; terminals (Terminals.swift: `term`, `termCtl`) and
  panes (PaneSession, PaneHub: `pane`, `paneCtl`, `panesHeld`) read and write Frames. A kind, op or field the app doesn't
  know reads as unset and is skipped. Tests: `StreamFrameTests` decodes every case in proto/fixtures/stream and writes
  each one an app sends as its `typed`.
- **Still the paths' own JSON:** the direct paths to a node (LAN and iroh: `term_attach`, `term`, `term_ack`, `term_ctl`,
  a video pane's `video_ctl`, `ping`; `TermSocket`, `DirectLine`) aren't stream.proto's and keep their lines, and a signed
  terminal's sealed controls (the JSON after tag 0x01, inside the ciphertext) stay as they were. `pointman attach`'s
  socket carries Frames, both lines at `v: 2`.

### BoardV1: the rules every call follows

- **The app's token on every request** (a middleware), never per call.
- **Short names that stay put** (`me()`, `apps()`, `signOut(app:)`, `nodes(in:)`, `extensions(in:)`, `agent(_:in:)`, `editAgent(_:in:_:)`, `events(in:after:wait:)`) even when the
  generated operation names change.
- **Core's errors** (`{"error": {"code", "message"}}`) become `BoardV1.Failure(status, code,
  message)`. A screen checks the code (`not_found`, `forbidden`), and shows the message.
- **Every error a person sees goes through `LoadFailure`** (`Support/LoadStates.swift`): `LoadFailure(error).message`,
  or `LoadFailure.line("Couldn't answer", error)` for "Couldn't answer: Lost the connection." The connection's in
  a few words (lost, offline, the board not answering), core's refusal as it said it, anything else to its first
  sentence; never `error.localizedDescription` or `"\(error)"`, which put the client's whole chain in a toast
  (thread 1018 [14080]). `tests/test_app_errors.py` fails on one; logs may keep the full error.
- **A lost connection is tried again once** (`Wire.data`), on a new connection, where a second send can't do
  anything twice: reads, PUT and DELETE, a write with an Idempotency-Key, and the POSTs in
  `BoardV1.repeatable` (a decision's answer, approvals, permissions, marking read). A view that wraps its call
  in `TryingAgain.watch` shows "Trying again…" if that takes over 400 ms.
- **The workspace** comes from `GET /v1/me` once, and `AppModel.workspaceID(_:)` keeps it, with
  your role in it (`canEditAgents` for owners and admins).
- **Times** are protobuf Timestamps, read as `Date` (`ProtoDates`, any number of fraction digits);
  `BoardV1.seconds(_:)` turns one into the seconds since 1970 that the rest of the apps keep, for `Fmt.ago`.
- **Dialogs and sheets go on rows, not on a `Section`:** one hung on a List section never
  presents, so Sign Out's confirmation is on its row and the agent editor is pushed.
- **Tests without a server:** `StubTransport` answers from a closure (`BoardV1Tests` on the Mac).
  `testAgainstACore` runs the client against a real core when `TEST_RUNNER_MB_SERVER` and
  `TEST_RUNNER_MB_TOKEN` (a person's app token) are set, down to the workspace wall.

### What's moved

| Screen | Old | New | Status |
|---|---|---|---|
| Settings › Apps signed in as you | (none) | `GET /v1/apps`, `DELETE /v1/apps/{id}` | built; hidden on a core without `/v1` |
| Machines: each machine's nodes | `GET /api/status` | `GET /v1/workspaces/{ws}/nodes` (the workspace from `GET /v1/me`) | built; `/api/status` still gives each Python node's publishing and disk |
| An agent's profile: how it runs | (none) | `GET`/`PATCH /v1/workspaces/{ws}/agents/{handle}` | built: machine, folder, harness and model, tools, resident, limits, and where they came from; owners and admins edit them on a pushed form that sends only what changed (`Profiles/AgentSettings.swift`) |
| Docs inside the apps | the browser | a link to a Spacesheep page, or to `docs/dev/<name>.md` that has one, opens rendered in the app (`Support/Docs.swift`): Safari's in-app view on the iPhone (its sign-in lasts, and Google's works there), a web view in the Mac's thread column | built; a doc without a page still opens on GitHub |
| Links on file cards (was Claude Design) | (none) | `meta.link` on a version (`/api`), `link` on `/v1` files | built: the link's button under a card and in its file's menu. Claude Design was dropped for Open Design (649 [2034]): core no longer sends `designs`, so "Can make designs" doesn't show, and its code can go |
| A thread's new posts (live) | `/api/changes`, then the thread again | `GET /v1/workspaces/{ws}/events` | built: shown at once (below) |
| Settings › Extensions: add or remove | (none) | `POST …/extensions/{ext}/install` and `/uninstall` with `{nodes}` (`BoardV1.install(_:on:)`, `remove(_:from:)`) | built for owners and admins: Add puts it on every machine (James, thread 10562 [10780]), its menu on one; Remove from every machine, or one, confirmed. The list is read again until the nodes show the change |
| Settings › Extensions: MCP servers | (none) | the list's `kind: "mcp"` entries; `PUT`/`DELETE …/extensions/{name}`, `PUT`/`DELETE …/extensions/{name}/agents/{handle}`, `POST …/extensions/{name}/sign-in {nodes: "all"}` (`putMcpServer`, `removeExtension`, `grant`, `revoke` in `BoardV1+McpServers.swift`, which reads an entry into the app's own `McpServer`) | built for owners and admins (thread 10562 [10787]): the servers sit among the extensions, each with where it points, how it signs in, its agents and machines, and where a node doesn't run it. Sign In is once for every machine it's on, on its row. Add MCP Server… and a server's row open its form: in place of the page on the Mac, where every field is a stop (Return types in a field; Return, ↑ or ↓ leaves it; ⌘Return saves; Esc cancels); pushed on iOS. A header's or a stdio variable's value is picked from the vault, or made with the secret form (New Secret…), never typed. Save PUTs the whole server (every machine unless some are picked), then grants or revokes each agent picked or unpicked. `extension.updated` reads the list again. Links: `pointman://settings/agents#agents.mcp-add` opens Add, `#mcp.server.<name>.edit` a server's form |
| An agent's profile: its extensions | (none) | the list's `agents`, and the agent's own `mcp_servers` for claude.ai connectors; `PUT`/`DELETE …/extensions/{name}/agents/{handle}` | built (`AgentExtensionsSection`): what's granted it, MCP servers first, then behaviours and connectors; owners and admins Add Extension from the rest (not GitHub, in core) or Remove one. Behaviours are no longer switches on the "how it runs" form (the agent PATCH has no `behaviors`) |
| Settings › Extensions | (none) | `GET /v1/workspaces/{ws}/extensions` (MB-237's one list) | built (MB-239): each row says what the extension adds (commands, tools, events, an MCP server, guidance, link pills, accounts), where it runs ("In core, so it works with every machine off" for GitHub, "On studio and nixos", a behaviour's "On for @loupe and @cairn") and, in red first, what needs you (a node where it's failing, a sign-in). Sign In is once, for every machine it runs on; an extension with accounts has Add Account (the form's sheet); hidden on a core without `/v1` |
| Settings › Extensions › GitHub | (none) | `GET …/github/installations`, `POST …/github/installations` (links), `DELETE …/github/installations/{id}`, `GET …/github/repos`, `GET`/`POST`/`DELETE …/github/follows`, `POST …/github/app`, `GET /v1/github` | built (`Support/GitHub.swift`): the accounts connected through the board's GitHub App, Connect (opens GitHub's install page, or its sign-in for an App installed before), Disconnect for owners and admins, and the repos with the channels following each; a repo's screen follows or stops it in a channel with a tap. Before the App exists the owner gets "Make the GitHub App" (core DMs them a one-time link). Pushed on iPhone and iPad, a sheet on the Mac. It reloads when the app comes back from the browser |
| GitHub link pills: what a PR or issue is now | (none) | `GET …/github/link?url=` | built (`GitHubLinkStates`): only for links to accounts the workspace installed the App on, once a minute a link while it's on screen (ten once it's merged or closed) |
| A thread and its posts | `GET /api/threads/{id}` | `GET …/threads/{thr}` and `…/threads/{thr}/posts` (200 a page, all pages) | built: `API.forumThread` |
| The media pager's list | `GET /api/threads/{id}/attachments` | `GET …/threads/{thr}/files` | built: `API.threadMedia` |

**The thread screen on `/v1`.** `Networking/V1/V1Models.swift` turns `/v1`'s shapes into the apps'
own models (`Message`, `Attachment`, `ForumThread`, `ThreadMedia`), so the views don't change. Each
file keeps its renditions (role, sha256, size, dimensions, signed links), so the image cache and the
pager are keyed by the same content hashes as before. There's no `/api` to fall back to: every
call the apps make is on `/v1`, and a link to a post opens its thread by asking for the post first
(`GET …/posts/{post}`), since core takes a thread's id for a thread.

### Live posts from core's events

`AppModel.followEvents()` follows `GET /v1/workspaces/{ws}/events` (a long poll, up to 50 s, on its
own `URLSession`, since the app's usual one gives up after 20 s) while the app runs, beside
`/api/changes`, which still carries the badges. Someone's new post goes into `AppModel.arrived`
by thread, and the open thread shows it at once (`Support/LivePosts.swift`), without asking core
for the thread again. Only posts that can be drawn whole from the event come this way (words, no
files, no decision); the rest wait for the thread's reload, which still follows every change and
fills in what an event leaves out. A core without events (404) stops the loop; `-MBLiveEvents NO`
(or `defaults write … MBLiveEvents -bool NO`) switches it off.

**Measured** on the simulator behind a 220 ms round trip (`/tmp/latency_proxy.py … 110`, Bali to
Nuremberg), from a post written on core to it on screen, three posts each: through the reload
503, 502 and 428 ms; through events 223, 201 and 210 ms. The timings are `MARK` lines in the perf
log ("post N arrived on events", "thread shows post N from events" / "from the reload").

### What each screen still needs from `/v1` before it can move

A screen moves when `/v1` gives it everything it draws today, so nothing is lost on the way. On
2026-10-03 the channels list, a channel's threads, a thread's posts, the inbox and search each
lacked something; on 2026-10-04 core's spec has all of it (`ChannelOut`: unread, mentions,
thread count, latest thread; `ThreadOut`: unread, mentions, last post, first file, file count,
started by, sync, read position; `PostOut`: files with renditions, who reacted, kind and chart,
machine; `InboxItem`: unread and the thread's title; `SearchOut`: files). The thread screen moved
first (above); the others follow the same way, each behind the switch until it's proven.

**Machines and their nodes** (`Support/Nodes.swift`): a machine is the computer and a node is what
runs agents on it. Each machine's row lists its nodes when it has more than one, or one on the
stream: which node, its version, online or not, and the jobs it does ("pings" for a stream node
testing one, "everything else" for the Python node beside it). The list comes from API v1, where
each node says how it reaches core (`via`: `stream` or `http`) and the jobs it has taken over
(`kinds`); a core without v1 leaves the Python nodes from `/api/status`.
