# The extensions marketplace (James, #extensions "Ext Pages", thread 9921 [12540])

One index of every Pointman extension on GitHub, as VS Code's marketplace is for its extensions. The
apps browse, search and manage from it, and pointman.ai/extensions gives each extension a page of its own
for search engines. Both read the same API.

| Part | Where | Who |
|---|---|---|
| The index: discovery, checks, tiers, the API | `src/messageboard/cloud/` (api.pointman.ai) | patchbay |
| In the apps: viewer, search, manager | `macos/`, `ios/` | loupe |
| On the web: pointman.ai/extensions | the pointman.ai site | gtm |

## How an extension gets in

The index looks for them itself; nobody submits anything.

1. **Found:** a public GitHub repo with the topic `pointman-extension`. pointman-ai's private repos are
   read through the GitHub App, as core reads them now. A crawler on api.pointman.ai looks every 30
   minutes, plus a GitHub webhook on release events for repos the App is installed on. It isn't a GitHub
   Action: Actions can't run for pointman-ai while billing is blocked (loupe, [12548]).
2. **Released:** its newest release that isn't a draft or a prerelease, tagged `v<version>`.
3. **Valid:** the tag's `extension.toml` passes core's own checker (`messageboard.extensions.manifest`),
   unchanged. Its version is the tag's. A compiled one (`runtime = "binary"`) has a
   `<id>-<version>-<platform>.tar.gz` asset for every platform it lists. The id is unique across the index:
   the first publisher to claim an id keeps it, and pointman-ai's are reserved.
4. **Not blocked:** neither the repo nor its publisher (the GitHub account) is on the block list.

A repo that's found but fails 2–4 isn't listed. Its reasons are kept, for the publisher's page in a later
version and for us.

## Tiers

| Tier | Who | Badge |
|---|---|---|
| `official` | repos of the `pointman-ai` GitHub organisation | Official, with Pointman's mark |
| `verified` | publishers on our verified list: we've checked who they are and reviewed their extensions | ✓ Verified |
| `community` | everyone else whose release passes | none |

- **Verified is per publisher,** as in VS Code: a GitHub account. The list is a file,
  `marketplace/verified.toml` in pointman-ai/pointman, changed by pull request, with each entry's reason and
  who added it (gtm, [12545]). The crawler reads it from main. A public repo where publishers can ask by
  pull request is James's call. Every extension of a verified publisher shows the badge. The block list is
  the same file's `[blocked]`.
- **Installing** (the decision is James's; this is the proposal):
  - `official` and `verified`: any workspace owner adds them in one step, as official ones are added now.
  - `community`: the owner confirms an "unverified publisher" warning first.

  Core's `MB_EXTENSION_OWNERS` keeps the rule for repos outside the index; the index is how a publisher
  gets past it.

## The API (api.pointman.ai, public, no sign-in, cached for 5 minutes, CORS open)

`GET /v1/marketplace/extensions?q=&tier=&kind=&sort=&cursor=` gives a page of cards, 30 at a time:

```json
{"items": [{
   "id": "cam", "publisher": "pointman-ai", "name": "Camera", "repo": "pointman-ai/pointman-cam",
   "summary": "Stills, clips and a live pane from any camera this machine can see.",
   "version": "0.1.1", "tier": "official", "kind": "process", "kinds": ["process", "pane", "video", "commands"],
   "publisher_name": "Pointman", "publisher_avatar": "https://avatars.githubusercontent.com/…",
   "platforms": ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"],
   "icon": "https://api.pointman.ai/v1/marketplace/icons/pointman-ai/cam.png",
   "stars": 12, "updated_at": "2026-10-17T06:20:00Z",
   "install": "pointman add pointman-ai/pointman-cam"}],
 "next": "…"}
```

- **`q`:** words in the name, id, summary, keywords and publisher, best match first.
- **`tier`:** `official`, `verified` or `community`, or several joined by commas.
- **`kind`:** what the extension is, from its manifest: `process`, `behavior`, `mcp`, `client`, `core`
  (it runs in core, like GitHub) or `profile`. `kinds` adds what it offers, for filters and chips:
  `pane`, `video`, `board`, `commands`, `today`, `links`. The `kind` filter matches either.
- **`sort`:** `relevance` (the default with `q`), `popular` (stars), `updated` (the default without `q`)
  or `name`.
- **`cursor`:** the `next` of the page before.

`GET /v1/marketplace/extensions/{publisher}/{id}` gives the card plus:

- `readme`: the tag's README as markdown, with relative links and images made absolute; and `readme_html`,
  the same rendered and sanitised (no scripts, no iframes), for the site.
- `manifest`: the parts people choose by: commands (kind, title), panes (id, title, format), settings,
  credentials (titles only), permissions (network, secrets' prefixes, rules), clients, links.
- `versions`: `[{version, tag, released_at, notes, notes_html}]`, newest first: `notes` is the release's
  text as markdown, and `notes_html` the same rendered and sanitised as `readme_html` is (gtm, [12589]).
- `license`, `homepage`, `keywords`: from the GitHub repo, since the manifest has none of them. `license` is
  its SPDX id, `homepage` its homepage, and `keywords` its topics without `pointman-extension`.

`GET /v1/marketplace/publishers/{publisher}` gives `{publisher, name, avatar, tier, extensions: [card]}`.

`GET /v1/marketplace/icons/{publisher}/{id}.png`: the extension's icon, `icon.png` at the root of the repo at
the tag (at most 256 KiB, served at 256×256), else none. It's a file, not a manifest key: core's checker
takes no keys it doesn't know (mktindex, [12569]).

`GET /v1/marketplace/index.json`: every listed extension's card, in one file (gzipped), for the site's
build and its sitemap.

These fields are everything the apps and the site show; nothing else needs fetching from GitHub.

## Installing from it

- **In the apps:** Install adds the repo to the workspace's catalogue
  (`POST /v1/workspaces/{ws}/extensions {"repo": …}`, as `pointman add owner/repo` does now), then installs it on
  the nodes the person picks (all by default). A community one shows the warning first. Update and Remove
  are core's existing calls.
- **On the web:** each page shows the `pointman add owner/repo` line and an **Open in Pointman** button,
  `pointman://extensions/{publisher}/{id}`. The apps open it on that extension's page in the manager, ready
  to install.
- **Search engines:** the site's pages are rendered on the server from the API, with a title, a
  description, the README and `SoftwareApplication` JSON-LD.
