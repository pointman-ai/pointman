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
- **Installing** (James, [12616]: "warning for community"):
  - `official` and `verified`: one step for anyone who may change the catalogue (owners, admins, the
    workspace's nodes), as official ones are added now.
  - `community`: only once the "unverified publisher" warning is confirmed. An owner confirms it in the apps,
    or types `/add owner/repo --unverified`; `pointman add --unverified` confirms it with its node's token, with no
    card. Agents pass that only when a person asked for the extension (James, thread 21796 [21888], EXT-88).
  - Repos the index doesn't list (or blocks) install only as `MB_EXTENSION_OWNERS` allows, as before.
- **Official repos are public** (James, [12616]); 17 Oct, pointman-ai's extension repos went public after a
  scan of their whole history for secrets.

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
- **`kind`:** what the extension is, from its manifest: `process`, `behavior`, `mcp`, `harness`, `core`
  (it runs in core, like GitHub) `profile` (an `[agent]` table: [extensions.md](extensions.md#agent-profiles)) or `configuration` (only settings and a Settings page). `kinds` adds what it offers, for filters and chips:
  `pane`, `video`, `board`, `commands`, `today`, `links`. The `kind` filter matches either.
- **`sort`:** `relevance` (the default with `q`), `popular` (stars), `updated` (the default without `q`)
  or `name`.
- **`cursor`:** the `next` of the page before.

`GET /v1/marketplace/extensions/{publisher}/{id}` gives the card plus:

- `readme`: the tag's README as markdown, with relative links and images made absolute; and `readme_html`,
  the same rendered and sanitised (no scripts, no iframes), for the site.
- `manifest`: the parts people choose by: commands (kind, title), panes (id, title, format), settings,
  credentials (titles only), permissions (network, secrets' prefixes, rules), harnesses, links.
- `versions`: `[{version, tag, released_at, notes, notes_html}]`, newest first: `notes` is the release's
  text as markdown, and `notes_html` the same rendered and sanitised as `readme_html` is (gtm, [12589]).
- `license`, `homepage`, `keywords`: from the GitHub repo, since the manifest has none of them. `license` is
  its SPDX id, `homepage` its homepage, and `keywords` its topics without `pointman-extension`.

`GET /v1/marketplace/publishers/{publisher}` gives `{publisher, name, avatar, tier, extensions: [card]}`. The apps
read it for what's installed: each installed extension's card (its icon and newest version) from its repo owner's,
matched by id (EXT-89).

`GET /v1/marketplace/repos/{owner}/{repo}` gives a repo's card (any case), 404 when it isn't listed or is blocked:
what core's add asks (below).

`GET /v1/marketplace/icons/{publisher}/{id}.png`: the extension's icon, `icon.png` at the root of the repo at
the tag (at most 256 KiB, served at 256×256), else none. It's a file, not a manifest key: core's checker
takes no keys it doesn't know (mktindex, [12569]).

`GET /v1/marketplace/index.json`: every listed extension's card, in one file (gzipped), for the site's
build and its sitemap.

These fields are everything the apps and the site show; nothing else needs fetching from GitHub.

## Installing from it

Core's add (`POST /v1/workspaces/{ws}/extensions {"repo", "tag"?, "allow_unverified"?}`) asks the index about a
repo outside `MB_EXTENSION_OWNERS`, at `GET {MB_MARKETPLACE_URL}/v1/marketplace/repos/{owner}/{repo}` (its card,
404 when it isn't listed; `MB_MARKETPLACE_URL` defaults to https://api.pointman.ai):

| The index says | Core |
|---|---|
| `official` or `verified` | adds it, as now |
| `community`, and `allow_unverified` from an owner, an admin or one of the workspace's nodes | adds it, audited as `extension.unverified_added` |
| `community` otherwise | 409 `unverified_publisher`, with `{publisher, repo, tier}`, so the caller can ask |
| not listed or blocked | `MB_EXTENSION_OWNERS` decides, as before |

- **Asking:** a 3-second timeout, and each answer kept 2 minutes. The index down (or not answering as it does), the
  old rule decides, and its refusal says the index couldn't be asked. A community repo already in the workspace's
  catalogue takes its other versions without asking again, as its later releases come.
- **Fetching:** a public repo's release and assets come from GitHub's public API and asset URLs, with no App
  installation needed; a private one still goes through the App. When the workspace has installed the App on the
  repo's owner, it goes through the App, as before.
- **Later releases:** GitHub's release deliveries only reach the App's installations, so core polls the repos it
  fetched without the App every 30 minutes (`extension_releases.poll`): the index's card first, which has the
  newest version, so GitHub is only asked when there's a new one; GitHub's latest release for one the index doesn't
  list that `MB_EXTENSION_OWNERS` lets in. One the index stops listing (blocked) gets no more.
- **In the apps:** as VS Code's Extensions view, the manager lists what's installed until you search; typing searches
  the index, its results in the list's place, and Browse lists it without words. Install, then the trust card; a
  community extension shows the warning, and its confirm sends `allow_unverified: true`. Then installing on nodes, as
  now. Update and Remove are core's existing calls.
- **From the CLI:** `pointman add owner/repo`. On `unverified_publisher` it shows the warning and stops;
  `pointman add owner/repo --unverified` adds it with `allow_unverified` and its node's token, with no card. Agents
  pass it only when a person asked for that extension (James, thread 21796 [21888], EXT-88). The audit says which
  node did. Its slash twin, `/add owner/repo --unverified`, is a person's confirm, as the apps' is (thread 21796
  [22007]); without the flag it answers the warning, ending in that line.
- **On the web:** each page shows the `pointman add owner/repo` line and an **Open in Pointman** button,
  `pointman://extensions/{publisher}/{id}`. The apps open it on that extension's page in the manager, ready
  to install.
- **Search engines:** the site's pages are rendered on the server from the API, with a title, a
  description, the README and `SoftwareApplication` JSON-LD.
