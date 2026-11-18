# Pointman for Mac

The board as a Mac app: a sidebar of channels, DMs and the inbox, then a channel's
threads, then the open thread. It talks to the same server as the iPhone app
(`/api/*`, with the `/api/changes` long poll for live updates) and signs in the same
way, with a pairing link.

## Build and run

```bash
cd macos && xcodegen          # MessageBoardMac.xcodeproj from project.yml
xcodebuild -project MessageBoardMac.xcodeproj -scheme MessageBoardMac -derivedDataPath build \
    -allowProvisioningUpdates build
open "build/Build/Products/Debug/Pointman.app"
```

On first run it asks for a pairing link. Get one with
`mb pair --url https://james.pointman.network --name mac` and paste it in. Clicking a
`dailies://pair?…` link also works.

A debug build also takes the iOS app's flags, so it can run against a test board
without pairing: `--args -DailiesServer http://127.0.0.1:8797 -DailiesToken mb_…`.

## The download: the app with this Mac's node inside

`Pointman.dmg` is the whole of Pointman on a Mac (James, thread 9927 [11581]). Drag Pointman to Applications, open
it, and sign in. The node then turns on by itself, so agents work here, and macOS asks once to allow it under Login
Items. Settings › Agents & Extensions › This Mac › **Agents can work on this Mac** is its switch. Nobody needs Terminal, brew or a checkout. Apple silicon only, macOS 15 or later: iroh's Mac
slice is arm64, and so is the node.

```text
Pointman.app/Contents/
  MacOS/Pointman                                  the app (sandboxed)
  MacOS/pointman-node                             the node (node/, release, arm64; not sandboxed)
  MacOS/uv                                        the node's uv (node/src/uv.rs pins it), for Python extensions
  Library/LaunchAgents/ai.aurelio.pointman.node.plist   its launchd job (macos/Node)
```

**Turning it on** (`Support/ThisMacNode.swift`):
1. The app registers the job with `SMAppService`. You get one switch under System Settings › General › Login
   Items, and macOS may ask you to allow it there first. From then on launchd runs the node at login, and again
   if it stops. launchd starts it, not the app, so it runs outside the sandbox, with your access. Camera,
   microphone and Apple Events are asked for in Pointman's name (`macos/Node/node.entitlements`, and the usage
   strings in `project.yml`). On a Mac not set up yet, the node makes `~/.config/pointman` (and `~/.config`) and
   waits there. It needs no token for that.
2. Once the job runs, the app asks core for this Mac's node token, as a device of yours that's in
   (`POST /v1/me/nodes`). Core makes the machine, yours, and binds the token to it. It's asked only now, so
   quitting while the job waits for Login Items leaves no token behind. The switch then reads off, and turning
   it on finishes the setup.
3. Straight away, the app runs the node's own `pointman-node init --no-service --token -`, with the token on
   stdin, out of `ps`. It writes `~/.config/pointman/agent.toml` there, as `pointman init` does, and the waiting
   node starts. Your network's first device is pinned without a question when it's this Mac. When it's another
   device, you compare its fingerprint first, as init asks at a terminal. The sandbox lets the app into that one
   folder, through a temporary exception, which is fine outside the Mac App Store. The rest of `~/.config` stays
   closed, and the node it runs for this is in the sandbox too. A setup that fails takes the job out again, so
   turning it on retries.

**On by default** (James, thread 1018 [13711]; `Views/ThisMacSection.swift`'s `TurnsOnTheNode`): once a launch,
signed in, with your settings and devices read, the app turns the node on as the switch does. It doesn't when:
- the build doesn't carry the node;
- it's on already;
- a node is set up here already (agent.toml is there, as `pointman init` leaves it);
- `app.mac.node` is off for this Mac.

The switch writes `app.mac.node` to this Mac's own layer (app.<device>.toml), so turning it off on one Mac leaves the
others on. Outside Applications (/Applications or ~/Applications: its download, a disk image, Downloads, a build
folder) it registers nothing and says to open Pointman from Applications. When your first device is another
one, it asks you to compare that device's fingerprint first. A job already waiting for Login Items isn't registered
again: the setup goes on once you allow it. The node is named after the Mac (its name under General › About,
`jamess-macbook-air`, at most 32 characters). When core says another machine has that name (409 `machine_exists`),
it tries `-2` to `-9`. When macOS needs your OK, a sheet over the main window offers **Open Login Items…**.

**It comes back by itself** (MB-557; James, thread 1018 [16916]). launchd keeps what it was given when the job was
registered, signature included. A node replaced inside the app, or a new app over the old one, can leave it refusing
to start the node (`job state = spawn failed`, exit 78, `needs LWCR update`) while `SMAppService` still says enabled.
Switching This Mac off and on fixed that by hand. The app now does the same, unregister then register, by itself:
- at launch, when its build isn't the one that last registered the job (`nodeRegisteredForBuild` in its defaults):
  a reinstall, a download over the old app, an in-app update. It runs from `applicationDidFinishLaunching`, so it
  works with no window and signed out, as when the node opens a new app it put in place;
- at launch and when the app comes to the front (at most every 5 minutes), when `launchctl print` says launchd won't
  start the node (`spawn failed`, or no such job), or it's still stopped 12 s later;
- the same times, when the node that runs is another copy's (its process's path, from `pid`, isn't inside this
  app): an older Pointman registered from elsewhere (James's Air, [17257]).

It registers again once. If launchd still won't run this copy's node after that, This Mac says so, with **Start It
Again**: it names the other copy when that's the one running, for you to remove (the app never deletes one). The
details go to the log (`NODE` lines, subsystem `ai.aurelio.messageboard`). It tries by itself again only once it has
seen this copy's node run. It acts only with This Mac on and set up (the job enabled, agent.toml there), only from
Applications, and never on a node `pointman init` set up outside the app with This Mac off.

**A Mac that already runs a node** from `pointman init` keeps its agent.toml, and only step 1 runs. The app's node
starts with `run --from-app`, which does three things:
- It stops `ai.aurelio.messageboard.node` and moves its plist to `~/Library/LaunchAgents/…plist.off`, as
  `install-macos.sh --alone` did with the Python node, so two nodes never run.
- It logs to `~/Library/Logs/message-board-node.log` as before, and puts `~/.local/bin` first on its PATH.
- With no `pointman` in `~/.local/bin`, it links one to itself.

To go back: turn the switch off, move the `.off` plist back, and run `pointman node service install`. While the
app runs the node, `pointman init` and `node service install` refuse to add a second one. `pointman restart`
restarts the app's node. `pointman upgrade` leaves the node alone: the app's node updates with the app (a new
DMG over it, until the app has an updater).

**Keychain:** keep the bundle id `ai.aurelio.messageboard.mac`, so pairings, the device key and trusted machines
carry over. Items a development build made (Apple Development) trust that signature. A Developer ID build asks
once for each one, and Always Allow ends that. New installs have nothing to carry over.

**Debug is another app (MB-740):** `ai.aurelio.messageboard.mac.dev`, with its own defaults, Keychain items
(`….dev` services), `Pointman-dev` folders in Caches and Application Support, and `pointman-dev://` links, so the
test host and a build you run by hand never touch the Pointman you use. Only Pointman and that Debug build, signed
by the team and outside XCTest, use the login Keychain (`Keychain.usesTheKeychain`); the test host, the bench,
keys-smoke and any ad-hoc build keep their items in memory, because each new build of theirs would make macOS ask
for the login password.

## Releases

`macos/Tools/release.sh` makes a release from a clean checkout:
1. It builds the app (Release) and the node.
2. It embeds and signs both under the hardened runtime.
3. It notarises and staples the app and the DMG.
4. It writes `Pointman-<version>.dmg`, the same file as `Pointman.dmg`, and their SHA-256s, in
   `$POINTMAN_BUILD_DIR/out` (default `~/Documents/pointman-release.noindex/out`).

With `--publish` it also puts them up as the latest release of `pointman-ai/pointman-releases`, below.

```bash
POINTMAN_SIGN_IDENTITY="Developer ID Application: Aurelio Inc. (23RJZS8Y6M)" \
NOTARY_KEY_ID=T2UVTRDGFQ NOTARY_ISSUER=… NOTARY_KEY_PATH=~/.appstoreconnect/private_keys/AuthKey_T2UVTRDGFQ.p8 \
  macos/Tools/release.sh --publish
```

Without `POINTMAN_SIGN_IDENTITY` it signs ad hoc, and says so: that's for trying it on this Mac only, since
another Mac's Gatekeeper refuses it. Without the three `NOTARY_` variables it skips notarising, and says so.

**Signing and notarising** (set up 16 Oct, thread 9927):
- **The Developer ID Application certificate** was made in Xcode (Settings › Accounts › Manage Certificates) on
  mac-m4, so its key is in that Mac's login keychain. `security find-identity -v -p codesigning` lists it. For CI,
  export it with its key as a .p12.
- **Notarising** uses the App Store Connect API key TestFlight uploads already use (James's pick), with its Issuer ID.
  The team's first notarisation took 50 minutes; later ones take about a minute.

**Publishing: GitHub Releases** (James, thread 9927) on the public `pointman-ai/pointman-releases` repo, which holds
only a README. It costs nothing and serves from GitHub's CDN, with the checksums beside each file. The link stays
put while each release replaces the last:
`https://github.com/pointman-ai/pointman-releases/releases/latest/download/Pointman.dmg`, which the site's
`/download/mac` redirects to. That's why the DMG also goes up as `Pointman.dmg`.

`release.sh --publish` makes the release `mac-<version>`, marked latest, with both DMGs and both `.sha256` files:
- **Before building,** it refuses unless the checkout is clean, `POINTMAN_SIGN_IDENTITY` is a Developer ID
  Application identity, the three `NOTARY_` variables are set, and `gh` is signed in.
- **After building,** it uploads nothing unless `spctl` accepts the app and the DMG and `stapler validate` passes for
  both. So an ad hoc build never becomes the download.

**Updating itself** (MB-548; `Support/MacUpdates.swift` does the steps, `App/MacUpdater.swift` decides when,
`Views/UpdatePrompt.swift` asks): a minute after launch and every four hours while `app.mac.updates` is on for that
Mac (ten minutes after a check that failed: offline at wake, or GitHub's 403), and whenever Pointman › Check for
Updates… (⌃⌘U) asks.
1. GitHub's list of the releases above: the newest `mac-` one is newer when its build number (CFBundleVersion) is.
2. Its DMG goes to ~/Library/Caches/ai.aurelio.messageboard.mac/Updates, is checked against the `.sha256` published
   beside it, mounted where Finder doesn't show it, and the app copied out.
3. The copy is checked before it's offered and again just before the swap: its signature, strictly and everything in
   it (`codesign --verify --deep --strict`), Developer ID by 23RJZS8Y6M, the bundle id and build, and Gatekeeper's
   assessment (`spctl`). At quit after Later, the signature and team only: Gatekeeper passed it when it was fetched.
4. One prompt, once no key has been pressed for 30 s and no reply is half typed: Return restarts into it, Esc (Later)
   swaps it in when Pointman quits. The swap is one rename (`renamex_np`'s RENAME_SWAP) with the running app's bundle,
   if that's still the build running. The prompt closes before the app quits (AppKit ignores terminate while a sheet
   is up, MB-775); one still running 10 s after says the new build is installed (read from disk), and its Restart
   Pointman (Return) closes it and quits again, even if the new one can't be opened. The new one opens once the old
   has quit, and its launch registers This Mac's node again for the new build (`ThisMacNode.heal`, MB-557).

A step that fails leaves the running app as it is, and says why. Only the download's build updates itself: one made
on a Mac (Xcode's, keys-smoke, an install script's) is signed by another team or ad hoc, and the download's in its
place would change who macOS takes the app to be (its Keychain items, its permissions).

## What it does

- **Live:** new posts, badges and agent runs show up within about a second. The Dock
  badge counts your inbox, and mentions, DMs and replies in your threads post banners.
  Closing the window keeps the app running.
- **Threads:** posts with inline attachments.
  - Hover a post for quick reactions and a menu: copy, copy the link for agents, edit,
    delete.
  - Return sends; ⌥Return adds a new line. Type `@` to pick someone (⚡ marks agents
    that start working when mentioned).
  - "Scene is working on this…" shows with a **Stop** button.
- **Attach:** drop files on a thread or use the paperclip.
  - Photos go up as a 4096 px JPEG plus a thumbnail, and videos as 1080p HEVC with a
    poster, as on the phone.
  - PDFs, text and anything else go up as they are, with a Quick Look thumbnail.
- **Files:** click an attachment to open it in the thread's column. ← → steps through
  the thread's files.
  - Video, audio with a waveform, Resolve timelines, images with pinned notes,
    review pages, 3D and documents.
  - Timed and pinned review notes, versions and compare, and Quick Look for the full
    file. **Open in New Window** from the context menu.
- **Links:** `messageboard://thread/40` and `messageboard://asset/12?v=3&t=81.5`
  open here. Add `&thread=40` to a file link to step through that thread.
- **Numbers:** each thread shows its number (the one agents cite, e.g. "thread 217").
  Searching `217`, `#217` or `thread 217` finds it first; `[224]` finds a post.
- **Keys:** ⌘N new thread, ⌥⌘N new channel, ⇧⌘N new DM, ⇧⌘I inbox, ⌘1–9 channels,
  ⌘F search, ⌘K jump to anything, ⌥↓ / ⌥↑ next or previous unread thread,
  ⌘/ every key. View menu, as a browser's: ⌘R reload, ⇧⌘R force reload (what the app keeps of
  the board goes, and it all loads again), ⌃⌘F full screen, ⌘0 / ⌘+ / ⌘− the whole app's zoom,
  50–200%, kept on this Mac (a focused terminal's font, or a focused page's zoom, instead).
  Thread menu: ⌥⌘R reply, ⌘U attach, ⌘J jump to latest, ⇧⌘C copy the link,
  ⌘. stop the agent working there, plus Rename, Edit Your Last Post and Mark Channel Read.
  A post: ⇧Tab from the reply box (→ from the thread list, ⌥⌘↑ anywhere) selects the newest
  post; ↑↓ or K/J move; R then 1–6 reacts, E edits, ⌫ deletes (yours), Return replies, L and C
  copy its link and text; Esc goes back to typing, ← to the list. In a list, ↑↓ or J/K move through it, Return goes to the reply box and ? shows
  every key; on a selected thread ⇧⌘U marks it read, and ⌘↩ / ⌘⌫ mark its Needs-you posts complete or dismiss them, as
  its right-click menu does (a channel's sidebar row has Mark Channel Read); in the reply box, ↑ when it's empty edits your last post and Esc goes back to the
  list.
- **Sidebar:** yours to arrange, the same on each of your devices (`app.sidebar.*`). Projects
  and Channels fold, and channels go in groups of your own that fold too; channels in no group
  stay in the list under Channels. With the sidebar focused (⌥⌘1): F or Space folds, N makes a
  group (the selected channel in it), R renames a group or a channel (for everyone), DD deletes
  one (a channel after asking, with Undo, U), ⇧J ⇧K move a channel along and out of its group or
  a group among the groups, M moves a channel to a group. Every one is in the right-click menu
  too, and channels drag into a group and along it. ⌘1–9 and ⌥↑↓ follow the sidebar's order.

## Design

Before changing UI here or in `ios/`, read [docs/design/ui-rules.md](../docs/design/ui-rules.md):
the shared tokens (one look per state) and the rules a change is reviewed against.

## Code shared with the iPhone app

`project.yml` compiles these iOS files in place:
- `Models/*`
- `Networking/API.swift`
- `App/AppModel.swift`
- `Support/Keychain.swift`
- `Support/Format.swift`
- `Viewers/PlayerModel.swift`
- `Viewers/TimelineStrip.swift`

These must stay free of UIKit.

Everything that needs AppKit is under `MessageBoardMac/`:
- views
- the image cache (`Support/MediaCache.swift` mirrors the iOS one: same rendition sizes
  and disk layout)
- the uploader
- the viewers

The iPhone keeps a navigation stack per tab in `AppModel.paths`. The Mac's three columns
live in `App/Navigator.swift` instead.

## Tests

```bash
TEST_RUNNER_MB_SERVER=http://127.0.0.1:8797 TEST_RUNNER_MB_TOKEN=mb_… \
  xcodebuild test -project macos/MessageBoardMac.xcodeproj -scheme MessageBoardMac -derivedDataPath macos/build
```

- **Link routing and file kinds:** always run.
- **Uploads, renditions and the Keychain:** photo, video and document uploads and
  resized image fetches need a board. Point these at a throwaway one:
  `mb serve --data /tmp/mb-test --port 8797`, then `mb token create test --data /tmp/mb-test`.

`swift Tools/snapshot.swift` asks a running debug build to write its windows to PNGs.
The terminal doesn't need Screen Recording permission for this.
