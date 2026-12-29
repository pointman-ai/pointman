# Pointman for Mac's updates

Pointman for Mac (Next, in its code and tags) checks for a newer build of itself the way the retired Swift app did
(MB-548), from the same release feed, with the same version comparison, on a channel of its own. **It checks and prompts
only:** nothing is fetched, unpacked, signature-checked or installed yet. The code is `macos-next/crates/next-updates`
(the feed, the comparison, the states and the words) and `macos-next/app/src/updates.rs` (when it checks, the prompt).

## One feed, two channels

| | The Swift app (retired) | Pointman for Mac (Next) |
|---|---|---|
| Feed | `GET api.github.com/repos/pointman-ai/pointman-releases/releases?per_page=20` | the same |
| Tag | `mac-<marketing>-<build>` | `next-<marketing>-<build>` |
| DMG | `Pointman-<marketing>-<build>.dmg` and its `.sha256` | `Pointman-Next-<marketing>-<build>.dmg` and its `.sha256` |
| Reads | `mac-` tags only (`MacUpdates.version(of:)`) | `next-` tags only (`next_updates::version_of`) |

A release is offered when it's published (not a draft, not a prerelease), has its DMG and `.sha256`, and its build
number is newer than the running build's: compared number by number (`202611071030`, `1.10` over `1.9`), and a build
that isn't numbers is never newer. Of two with the same build, the first listed is kept.

`crates/next-updates/fixtures/swift_picks.txt` holds what `MacUpdates.swift`'s own `newest(in:)` picked from the
fixtures, which mix both apps' releases (run before the Swift app was retired, MB-1145). next-updates' tests check that Next's
reading of the Mac's channel picks the same, that Swift never picked a `next-` tag, and that Next never picks a `mac-`
one.

## When it checks, and the prompt

- A minute after launch, then every four hours, ten minutes after one that failed, while `app.mac.updates` is on
  (the Mac app's setting: one per Mac). Check for Updates… (⌃⌘U) checks either way.
- A newer build is offered once, quietly: the prompt waits until no key has been pressed for 30 s, no reply is half
  typed and no other sheet is up. ↩ and Esc wait 1.2 s after it shows. Once closed, that build isn't offered again by
  itself; Check for Updates… shows it again.
- Asked, the prompt shows at once: Hide while it checks, then *is out*, *is up to date*, *couldn't check* (and why) or
  *doesn't check* (no build number).
- Settings › General › Updates shows the setting, this build and how the last check went (read-only).

## Until Next has a download build

- **The list:** the check reads `crates/next-updates/fixtures/releases.json` (GitHub's shape), or the file
  `POINTMAN_NEXT_RELEASES` names. `next_updates::FEED` is the URL to fetch once it's real.
- **This build's number:** `POINTMAN_NEXT_BUILD`, as Next is started or as it was built. A build made here has none,
  so it never checks by itself, and ⌃⌘U says why.
- **Still to build:** fetching the DMG and checking its sha-256, Developer ID signature and Gatekeeper's assessment,
  and the swap and restart (`MacUpdates.swift` steps 2–4), and Next's own `.app` with its build number.

## Publishing Next's releases (for whoever writes its release script)

- Tag `next-<marketing>-<build>`, the build the UTC time `yyyyMMddHHmm` as release.sh numbers the Mac app's, and the
  DMG and `.sha256` named as above.
- **Never `--latest`.** The site's /download/mac goes to `releases/latest/download/Pointman.dmg`: a Next release
  marked latest would break the Mac app's download link.
- **The shared window:** both apps read the newest 20 releases. Twenty Next releases after the last Mac one would hide
  every Mac release from the Mac app, which would then say it's up to date (and the other way round). Reading
  `per_page=100` in both apps, or a release repo of Next's own, would remove that.
