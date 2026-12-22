"""Extensions from their own repos (MB-37; docs/dev/extensions.md, "Packaging and trust"): a release of
a `pointman-<id>` repo (`mb-<id>` before James's rename, thread 2255 [3392]) the workspace's GitHub App
covers joins that workspace's catalogue. Every extension that runs on nodes comes so: core ships only its
services (registry.py), and none since its own extensions/ folder emptied (thread 9921 [12842]).

- **Core fetches, nodes never do:** on GitHub's `release` delivery (`released`: not a draft or a
  prerelease), or when an owner adds one (`pointman add rota`, or its repo), core asks GitHub for the
  tag's commit and its tarball with the installation's token. Its extension.toml must check, have the
  repo's id and the tag's version, and run on a node: a process, a behaviour, a harness or an agent profile (a
  service runs in core, so only core's own are).
  Core packs it (`pack`): the same bytes for the same files, so the SHA-256 names it. The tag, commit and hash are kept with the package, and a version once kept never changes, even
  if its tag is moved.
- **Served only to that workspace:** `GET /v1/extensions/{id}/package` gives a caller its workspaces'
  newest version (or the one `?version=` names: every version is kept); a repo can't take the name of a
  service core runs. Nodes check the hash, and this version is the `latest` node health compares with.
- **An agent profile's upgrade that asks for more waits** (upgrades.py; AP6, MB-404): a release that adds required
  dependencies, rules or capabilities (or, a community publisher's, changes its persona or skills) is held
  (extension_holds) until an owner allows its upgrade card. Until then it isn't served: the catalogue, its versions
  and node health's `latest` are each extension's approved versions.
- **Compiled ones** (`[run] runtime = "binary"`, James, thread 2255 [3563]): the release carries one
  asset per platform its manifest lists, `<id>-<version>-<platform>.tar.gz`, with the extension's
  files at its top (extension.toml, the tag's own, and bin/<id>). Core fetches each through the App
  and keeps it as a package of its own (`platform`), executables kept executable; a node gets its
  own platform's. A release missing one is refused, saying which.
- **A core service's machine half:** GitHub's App stays in core, and its part on machines (gh, sign-in,
  the viewer) is the `github` extension from pointman-ai/pointman-github (James, thread 649 [4668]–[4673]).
  NODE_HALVES names such repos: that repo alone takes the service's id, and the two are one extension.
- **Whose repos:** until releases are signed, those of the GitHub accounts in MB_EXTENSION_OWNERS (a
  comma list; `*` is any account the workspace installed the App on, empty is none). Unset, pointman-ai's,
  as MB-37 was written; widening it is James's call (thread 2484 [2584]).
- **And the marketplace's** (docs/dev/marketplace.md, "Installing from it"; James, thread 9921 [12616]): a
  repo outside MB_EXTENSION_OWNERS is asked about at the index (`MB_MARKETPLACE_URL`, api.pointman.ai's
  `/v1/marketplace/repos/{owner}/{repo}`). Official and verified ones are added; a community one only with
  `allow_unverified` from an owner, an admin or one of the workspace's nodes (an agent's `pointman add`, with no
  card: James, thread 21796 [21893]),
  audited as `extension.unverified_added`, else 409 `unverified_publisher`; what it doesn't list (or blocks)
  is refused as before. The index down, the same, saying so.
- **Without the App:** a public repo's release comes from GitHub's public API and its builds from their
  download links, when the workspace hasn't installed the App on its owner; a private one needs the App.
  GitHub's release deliveries only reach the App's installations, so core polls such repos for later
  releases (`poll`), at the index first: GitHub is only asked when there's a new one.
- **Every workspace's defaults** (MB_DEFAULT_EXTENSIONS; thread 9921 [12842]): the extensions core shipped in its
  extensions/ folder until each had its own pointman-ai repo (the harnesses, the behaviours, Blender, Resolve…).
  Core puts each one's newest release in every workspace's catalogue once (`fill`), as it starts and with each
  poll; from then on they're a repo's like any other.
"""

from __future__ import annotations

import gzip
import hashlib
import io
import logging
import re
import tarfile
import time
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path
from urllib.parse import quote

import httpx

from ..env import env
from ..extensions import manifest
from . import audit, avatars, db, ext_scope, github_app

log = logging.getLogger("messageboard.extension_releases")

# <owner>/pointman-<id> (James, thread 2255 [3392]); mb-<id>, the old name, still counts
REPO = re.compile(r"^(?P<owner>[A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))/(?:pointman|mb)-(?P<id>[a-z][a-z0-9_]{1,31})$")
PREFIXES = ("pointman", "mb")
NAME = re.compile(r"^[a-z][a-z0-9_]{1,31}$")
COMMIT = re.compile(r"^[0-9a-f]{40}$")
MAX_TARBALL = 20 << 20                     # what core takes from GitHub for one release
MAX_BUILD = 50 << 20                       # and for one platform's build of a compiled one
MAX_FILES, MAX_BYTES = 2000, 50 << 20      # and what it unpacks from it
MAX_AVATAR = 1 << 20                       # an extension's face, before core makes it a 512 px WebP
SKIP = ("__pycache__", ".venv", ".git")
MARKETPLACE = "https://api.pointman.ai"   # the index, unless MB_MARKETPLACE_URL says another
INDEX_TIMEOUT = 3.0                       # what core waits for it
INDEX_TTL, INDEX_KEEP = 120.0, 256        # how long an answer is kept, and how many at most
TIERS = ("official", "verified", "community")
POLL_SECONDS = 1800                       # how often repos fetched without the App are asked for a new release


class ReleaseError(Exception):
    """`code` and `more`, when the caller is to tell it apart: a 409 `unverified_publisher` with its repo."""

    def __init__(self, message: str, status: int = 400, code: str | None = None, more: dict | None = None):
        super().__init__(message)
        self.status, self.code, self.more = status, code, more


# ---------------------------------------------------------------- packing

def skipped(parts) -> bool:
    """Caches, environments and dotfiles (.github, .gitignore) aren't packed."""
    return any(p in SKIP or p.startswith(".") for p in parts)


def folder_files(root: Path) -> dict[str, bytes]:
    """A folder's files as a package holds them (tests' fixtures and a local core's: node/scripts/local_core.py)."""
    out = {}
    for path in sorted(root.rglob("*")):
        rel = path.relative_to(root)
        if not skipped(rel.parts) and path.is_file():
            out[rel.as_posix()] = path.read_bytes()
    return out


def pack(files: dict[str, bytes], executable=()) -> tuple[bytes, str]:
    """Files (path → bytes) as a .tar.gz, the same bytes every time for the same files: sorted, no
    times or owners, and no time in the gzip header either. Every file is 0o644 but those named in
    `executable` (a compiled extension's), 0o755. Returns it and its SHA-256."""
    buf = io.BytesIO()
    with gzip.GzipFile(fileobj=buf, mode="wb", compresslevel=6, mtime=0) as gz, \
            tarfile.open(fileobj=gz, mode="w") as tar:
        for name in sorted(files):
            info = tarfile.TarInfo(name)
            info.size, info.mtime = len(files[name]), 0
            info.mode = 0o755 if name in executable else 0o644
            tar.addfile(info, io.BytesIO(files[name]))
    data = buf.getvalue()
    return data, hashlib.sha256(data).hexdigest()


def _unpack(tarball: bytes, *, top: bool, what: str = "the release") -> tuple[dict[str, bytes], set[str]]:
    """A tarball's files, less what isn't packed, and those of them marked executable. `top`: from
    under its one top folder, as GitHub's tarball of a commit has (owner-repo-commit/); else from its
    top, as a build's asset has them (./ or not). Links, devices and paths that climb out are refused."""
    out, run, total = {}, set(), 0
    with tarfile.open(fileobj=io.BytesIO(tarball), mode="r:gz") as tar:
        for m in tar:
            name = m.name
            while not top and name.startswith("./"):
                name = name[2:]
            parts = name.split("/")[1:] if top else ([] if name in ("", ".") else name.split("/"))
            if m.name.startswith("/") or ".." in parts:
                raise ReleaseError(f"{what} has a path that isn't safe to unpack: {m.name!r}")
            if m.isdir() or not parts or skipped(parts):
                continue
            if "" in parts:
                raise ReleaseError(f"{what} has a path that isn't safe to unpack: {m.name!r}")
            if not m.isfile():
                raise ReleaseError(f"{what} has {'/'.join(parts)}, which isn't a plain file (links aren't packed)")
            total += m.size
            if len(out) >= MAX_FILES or total > MAX_BYTES:
                raise ReleaseError(f"{what} is too big to pack")
            out["/".join(parts)] = tar.extractfile(m).read()
            if m.mode & 0o100:
                run.add("/".join(parts))
    return out, run


def _files(tarball: bytes) -> dict[str, bytes]:
    """A GitHub tarball's files, from under its one top folder (owner-repo-commit/)."""
    return _unpack(tarball, top=True)[0]


# ---------------------------------------------------------------- fetching a release (calls GitHub)

@dataclass
class Release:
    ext: str
    repo: str
    tag: str
    commit: str
    version: str
    manifest: str            # its extension.toml, as text
    packages: dict[str, tuple[bytes, str]]     # platform ('' for source) → the package and its SHA-256
    # an agent profile's (upgrades.py): its publisher's tier, and the index's card for each required dependency, asked
    # before the release is kept, since that's inside a transaction
    tier: str | None = None
    listed: dict[str, dict | None] | None = None
    avatar: bytes | None = None   # its robot's face (its manifest's `avatar`, EXT-85), as a 512 px WebP


def owner_allowed(owner: str, installed: bool = True) -> bool:
    """Whether MB_EXTENSION_OWNERS lets an account's repos in; `installed`: the workspace installed the App on it."""
    raw = env("EXTENSION_OWNERS", "pointman-ai") or ""
    if raw.strip() == "*":
        return installed         # any account the workspace installed the App on
    return owner.lower() in named_owners()


def named_owners() -> set[str]:
    """The accounts MB_EXTENSION_OWNERS names, lowercase (none for `*`)."""
    raw = env("EXTENSION_OWNERS", "pointman-ai") or ""
    return set() if raw.strip() == "*" else {o.strip().lower() for o in raw.split(",") if o.strip()}


# ---------------------------------------------------------------- the marketplace's word on a repo

class IndexDown(Exception):
    """The index couldn't be asked, or didn't answer as it does."""


_listings: dict[str, tuple[float, dict | None]] = {}       # repo, lowercase → (when, its card or None)


def index_url() -> str:
    return (env("MARKETPLACE_URL") or MARKETPLACE).rstrip("/")


def index_http() -> httpx.Client:
    return httpx.Client(timeout=INDEX_TIMEOUT)


def listing(repo: str) -> dict | None:
    """The index's card for an owner/name repo (its tier decides who may add it), None when it isn't listed or is
    blocked. An answer is kept INDEX_TTL seconds. IndexDown when it couldn't say."""
    key, now = repo.lower(), time.monotonic()
    if (hit := _listings.get(key)) is not None and now - hit[0] < INDEX_TTL:
        return hit[1]
    owner, name = repo.split("/", 1)
    try:
        with index_http() as h:
            r = h.get(f"{index_url()}/v1/marketplace/repos/{quote(owner, safe='')}/{quote(name, safe='')}")
    except httpx.HTTPError as e:
        raise IndexDown(str(e) or type(e).__name__) from None
    card = None
    if r.status_code == 200:
        try:
            card = r.json()
        except ValueError:
            card = None
        if not isinstance(card, dict) or card.get("tier") not in TIERS or str(card.get("repo")).lower() != key:
            raise IndexDown("its answer wasn't that repo's card")
    elif r.status_code != 404:
        raise IndexDown(f"it answered {r.status_code}")
    if len(_listings) >= INDEX_KEEP:
        _listings.clear()
    _listings[key] = (now, card)
    return card


def find(ext: str) -> dict | None:
    """The index's card for an extension by its id alone, as a dependency names one (dependencies.py, AP4): of those
    it lists with that id, an official one's, else a verified one's, else a community one's, and only when that tier
    has one (two publishers' of the same tier: None, as it can't say which). Kept INDEX_TTL seconds, as listing's.
    IndexDown when it couldn't say."""
    key, now = f"id:{ext}", time.monotonic()
    if (hit := _listings.get(key)) is not None and now - hit[0] < INDEX_TTL:
        return hit[1]
    try:
        with index_http() as h:
            r = h.get(f"{index_url()}/v1/marketplace/extensions", params={"q": ext})
        items = r.json().get("items") if r.status_code == 200 else None
    except (httpx.HTTPError, ValueError, AttributeError) as e:
        raise IndexDown(str(e) or type(e).__name__) from None
    if not isinstance(items, list):
        raise IndexDown(f"it answered {r.status_code}")
    named = [c for c in items if isinstance(c, dict) and c.get("id") == ext and c.get("tier") in TIERS
             and (m := REPO.match(str(c.get("repo") or ""))) and m["id"] == ext]
    card = None
    for tier in TIERS:
        got = [c for c in named if c["tier"] == tier]
        if got:
            card = got[0] if len(got) == 1 else None
            break
    if len(_listings) >= INDEX_KEEP:
        _listings.clear()
    _listings[key] = (now, card)
    return card


def _vouched(conn, workspace_id: int, repo: str, owner: str, allow_unverified: bool) -> bool:
    """Whether a repo outside MB_EXTENSION_OWNERS comes in, as the index says (docs/dev/marketplace.md, "Installing
    from it"): official and verified ones do; a community one with `allow_unverified` (an owner's, an admin's or a
    node's), or one already in this catalogue (added so before, as its later releases are). True when the warning
    was what let it in. What the index doesn't list, or blocks, is refused as before; the index down, the same."""
    refused = ReleaseError(f"the GitHub App isn't installed on {owner} for this workspace: install it first") \
        if (env("EXTENSION_OWNERS", "pointman-ai") or "").strip() == "*" else \
        ReleaseError(f"core serves no extensions from {owner}'s repos (MB_EXTENSION_OWNERS)", 403)
    try:
        card = listing(repo)
    except IndexDown as e:
        raise ReleaseError(f"{refused}, and the marketplace ({index_url()}) couldn't say whether it lists {repo} "
                           f"({e}): try again in a while", refused.status) from None
    if card is None:
        raise refused
    if card["tier"] != "community":
        return False
    if allow_unverified:
        return True
    if conn.execute("SELECT 1 FROM extension_releases WHERE workspace_id = ? AND lower(repo) = lower(?) LIMIT 1",
                    (workspace_id, repo)).fetchone():
        return False
    publisher = card.get("publisher") or owner
    raise ReleaseError(f"{repo} is from {publisher}, an unverified publisher: Pointman hasn't checked who they are "
                       "or reviewed their extensions. It's added by confirming that "
                       "(allow_unverified)", 409, "unverified_publisher",
                       {"publisher": publisher, "repo": card["repo"], "tier": card["tier"]})


def _releases(installation: int | None, repo: str) -> list[str] | None:
    """The tags of a repo's published releases, newest first; None when the App can't see the repo (with no
    installation: when it isn't public)."""
    r = github_app.call("GET", f"/repos/{repo}/releases", installation=installation, params={"per_page": 30})
    if r.status_code != 200 or not isinstance(r.json(), list):
        return None
    return [x["tag_name"] for x in r.json()
            if isinstance(x, dict) and x.get("tag_name") and not x.get("draft") and not x.get("prerelease")]


def _no_release(repo: str, tag: str | None, there: list[str] | None, public: bool = False) -> str:
    """Why a release can't be had, with the ones there are (James, thread 2255 [3393])."""
    if there is None and public:
        return (f"{repo} isn't a public repo on GitHub, and the GitHub App isn't installed on {repo.split('/')[0]} "
                "for this workspace: install it first")
    if there is None:
        return f"the GitHub App can't see {repo}"
    have = f": its releases are {', '.join(there)}" if there else ": it has no releases yet"
    return f"{repo} has no release{' ' + tag if tag else ''}{have}"


def _status(r: httpx.Response) -> str:
    """GitHub's status, and why when it's its limit: 60 calls an hour for those without the App."""
    if r.status_code in (403, 429) and r.headers.get("x-ratelimit-remaining") == "0":
        return f"{r.status_code}: GitHub's hourly limit for calls without the GitHub App is used up, try again later"
    return str(r.status_code)


def fetch(installation: int | None, repo: str, tag: str | None = None) -> Release:
    """A repo's release (its newest, or the tag's) as core packs it, checked: through the App's installation, or
    with none, from GitHub's public API (a public repo). It calls GitHub, so never inside a transaction."""
    m = REPO.match(repo)
    if m is None:
        raise ReleaseError(f"{repo} isn't an extension's repo: those are named <owner>/pointman-<id>")
    ext = m["id"]
    r = github_app.call("GET", f"/repos/{repo}/releases/" + (f"tags/{quote(tag, safe='')}" if tag else "latest"),
                        installation=installation)
    if r.status_code == 404:
        raise ReleaseError(_no_release(repo, tag, _releases(installation, repo), installation is None), 404)
    if r.status_code != 200:
        raise ReleaseError(f"GitHub didn't give {repo}'s release ({_status(r)})", 502)
    assets = r.json().get("assets") or []
    tag = r.json().get("tag_name") or ""
    r = github_app.call("GET", f"/repos/{repo}/commits/{quote(tag, safe='')}", installation=installation)
    commit = (r.json().get("sha") if r.status_code == 200 else None) or ""
    if not COMMIT.match(commit):
        raise ReleaseError(f"GitHub didn't give {repo} {tag}'s commit ({_status(r)})", 502)
    r = github_app.call("GET", f"/repos/{repo}/tarball/{commit}", installation=installation, follow_redirects=True)
    if r.status_code != 200:
        raise ReleaseError(f"GitHub didn't give {repo} {tag}'s files ({_status(r)})", 502)
    if len(r.content) > MAX_TARBALL:
        raise ReleaseError("the release is too big to pack")
    try:
        files = _files(r.content)
    except (tarfile.TarError, OSError, EOFError) as e:
        raise ReleaseError(f"{repo} {tag}'s files didn't unpack: {e}", 502) from None
    if "extension.toml" not in files:
        raise ReleaseError(f"{repo} {tag} has no extension.toml at its top")
    try:
        got = manifest.parse(files["extension.toml"].decode("utf-8"), f"{repo} {tag}: extension.toml")
    except (manifest.ManifestError, UnicodeDecodeError) as e:
        raise ReleaseError(str(e)) from None
    if got.extension.id != ext:
        raise ReleaseError(f"{repo}'s extension.toml says id {got.extension.id!r}: it must be {ext!r}, "
                           "the repo's name without pointman-")
    if got.extension.version != tag.removeprefix("v"):
        raise ReleaseError(f"{repo}'s release {tag} has version {got.extension.version} in its extension.toml: "
                           "the tag and the version must match")
    if got.service:
        raise ReleaseError(f"{ext} has no [run], [behavior], [harness], [agent] or [settings_page], so there's "
                           "nothing for a node to run")
    packages = _builds(installation, repo, tag, assets, got, files) if got.binary else {"": pack(files)}
    rel = Release(ext, repo, tag, commit, got.extension.version, files["extension.toml"].decode("utf-8"), packages,
                  avatar=_avatar(repo, tag, got, files))
    if got.agent is not None:            # what holding its upgrade (upgrades.py) asks the index, asked now
        rel.tier = publisher_tier(repo)
        rel.listed = {}
        for dep, d in got.dependencies.items():
            if not d.optional:
                try:
                    rel.listed[dep] = find(dep)
                except IndexDown:
                    rel.listed[dep] = None
    return rel


def _avatar(repo: str, tag: str, got: manifest.Manifest, files: dict[str, bytes]) -> bytes | None:
    """The face its manifest names for its robot (EXT-85), from the repo's files (a compiled one's builds needn't
    carry it), as a 512 px WebP; a release whose face isn't there, or isn't an image, is refused."""
    path = got.extension.avatar
    if path is None:
        return None
    data = files.get(path)
    if data is None:
        raise ReleaseError(f"{repo} {tag}'s extension.toml names avatar {path}, which isn't in the release")
    if len(data) > MAX_AVATAR:
        raise ReleaseError(f"{repo} {tag}'s avatar {path} is over {MAX_AVATAR >> 20} MB")
    try:
        return avatars.square(data)
    except avatars.AvatarError:
        raise ReleaseError(f"{repo} {tag}'s avatar {path} isn't an image") from None


def publisher_tier(repo: str) -> str:
    """Whose a repo is, as a profile's upgrades are held for it (upgrades.py): official for an account
    MB_EXTENSION_OWNERS names, else the marketplace's tier; community when it doesn't list it or couldn't say. It may
    ask the index, so never inside a transaction."""
    if repo.split("/", 1)[0].lower() in named_owners():
        return "official"
    try:
        card = listing(repo)
    except IndexDown:
        return "community"
    return card["tier"] if card else "community"


def build_name(ext: str, version: str, platform: str) -> str:
    """A compiled extension's build for one platform, as its release's asset is named."""
    return f"{ext}-{version}-{platform}.tar.gz"


def guidance(files: dict[str, bytes], m: manifest.Manifest) -> dict[str, bytes]:
    """Of a package's files, its [behavior]'s: the skill file and those under `files`, which agents read."""
    if m.behavior is None:
        return {}
    wanted = [m.behavior.skill, *(f.rstrip("/") for f in m.behavior.files)]
    return {k: v for k, v in files.items() if any(k == w or k.startswith(w + "/") for w in wanted)}


def _builds(installation: int | None, repo: str, tag: str, assets: list, got: manifest.Manifest,
            tagged: dict[str, bytes]) -> dict[str, tuple[bytes, str]]:
    """A compiled extension's packages, one per platform its manifest lists, each from the release's
    asset for it: its files at its top, its extension.toml the tag's, and with the file [run] starts.
    That stays executable, as does any file the asset marks so. A [behavior]'s skill and files are the
    tag's where the asset hasn't its own (thread 10399 [14550]): guidance isn't built. With no
    installation, each from its download link (a public repo's), which GitHub's hourly limit on its API
    doesn't count."""
    e, run, toml = got.extension, got.run.command[0], tagged["extension.toml"]
    have = {a["name"]: a for a in assets if isinstance(a, dict) and isinstance(a.get("name"), str)
            and a.get("state", "uploaded") == "uploaded"}
    missing = [p for p in e.platforms if build_name(e.id, e.version, p) not in have]
    if missing:
        raise ReleaseError(f"{repo} {tag} has no build for {', '.join(missing)}: attach "
                           f"{', '.join(build_name(e.id, e.version, p) for p in missing)} to the release, "
                           "or take it out of platforms")
    out = {}
    for platform in e.platforms:
        name = build_name(e.id, e.version, platform)
        asset = have[name]
        if not isinstance(asset.get("id"), int):
            raise ReleaseError(f"GitHub didn't give {repo} {tag}'s {name}", 502)
        if (asset.get("size") or 0) > MAX_BUILD:
            raise ReleaseError(f"{name} is too big to pack")
        if installation is None:
            link = asset.get("browser_download_url")
            if not isinstance(link, str) or not link.lower().startswith(f"https://github.com/{repo.lower()}/"
                                                                        "releases/download/"):
                raise ReleaseError(f"GitHub didn't give {repo} {tag}'s {name}'s link", 502)
            with github_app.http() as h:
                r = h.get(link, follow_redirects=True)
        else:
            r = github_app.call("GET", f"/repos/{repo}/releases/assets/{asset['id']}", installation=installation,
                                headers={"Accept": "application/octet-stream"}, follow_redirects=True)
        if r.status_code != 200:
            raise ReleaseError(f"GitHub didn't give {repo} {tag}'s {name} ({_status(r)})", 502)
        if len(r.content) > MAX_BUILD:
            raise ReleaseError(f"{name} is too big to pack")
        try:
            files, executable = _unpack(r.content, top=False, what=name)
        except (tarfile.TarError, OSError, EOFError) as err:
            raise ReleaseError(f"{name} didn't unpack: {err}") from None
        if "extension.toml" not in files:
            raise ReleaseError(f"{name} has no extension.toml at its top")
        if files["extension.toml"] != toml:
            raise ReleaseError(f"{name}'s extension.toml isn't the one {tag} has: build it from the tag")
        if run not in files:
            raise ReleaseError(f"{name} has no {run}, which [run] starts")
        files = guidance(tagged, got) | files
        out[platform] = pack(files, executable | {run})
    return out


# ---------------------------------------------------------------- the workspace's catalogue

def keep(conn, workspace_id: int, rel: Release, member_id: int | None, via: str) -> bool:
    """Keep a fetched release in the workspace's catalogue (in the caller's transaction): its package,
    or a compiled one's for each platform. A version is kept once: the same files again change
    nothing (False), and other files under a version already kept are refused, as a moved tag would
    give."""
    have = conn.execute("""SELECT platform, sha256, tag, commit_sha FROM extension_releases
                           WHERE workspace_id = ? AND ext = ? AND version = ?""",
                        (workspace_id, rel.ext, rel.version)).fetchall()
    if have:
        if {r["platform"]: r["sha256"] for r in have} != {p: sha for p, (_, sha) in rel.packages.items()}:
            raise ReleaseError(f"{rel.ext} {rel.version} is already in the catalogue from {have[0]['tag']} "
                               f"({have[0]['commit_sha'][:7]}), with other files: release it as a new version", 409)
        return False
    t, kept = db.now(), 0
    face = hashlib.sha256(rel.avatar).hexdigest() if rel.avatar else None
    for platform, (data, sha) in sorted(rel.packages.items()):
        kept += conn.execute("""INSERT INTO extension_releases (workspace_id, ext, repo, tag, commit_sha, version,
                                    sha256, manifest, package, added_by, created_at, platform, avatar, avatar_sha)
                                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING""",
                             (workspace_id, rel.ext, rel.repo, rel.tag, rel.commit, rel.version, sha, rel.manifest,
                              data, member_id, t, platform, rel.avatar, face)).rowcount
    if not kept:
        return False                # kept a moment ago, by the same release's other delivery
    if member_id is not None:
        hashes = {"sha256": rel.packages[""][1]} if "" in rel.packages else \
            {"builds": {p: sha for p, (_, sha) in sorted(rel.packages.items())}}
        audit.record(conn, member_id, "extension.release", rel.ext,
                     {"repo": rel.repo, "tag": rel.tag, "commit": rel.commit, **hashes, "via": via},
                     workspace_id=workspace_id)
    from . import upgrades

    upgrades.landed(conn, workspace_id, rel)          # a profile's that asks for more waits for an OK
    # the apps' Extensions page lists it again: it read 0.3.0 with 0.4.1 out (James, thread 9921 [14478])
    ext_scope.changed(conn, workspace_id, rel.ext, "changed")
    return True


def add(conn, workspace_id: int, repo: str, tag: str | None, p, taken, allow_unverified: bool = False) -> Entry:
    """An owner adds a repo's release (`pointman add rota`): through the workspace's own App installation
    on the repo's owner, else from GitHub's public API. Given only a name, its pointman-<name> repo (or mb-<name>)
    on any account the workspace installed the App on whose repos core serves (James, thread 2255 [3341]:
    `pointman add rota`). A repo outside MB_EXTENSION_OWNERS is the marketplace's to vouch for (`_vouched`), a
    community one with `allow_unverified`: the caller's an owner or admin who confirmed the warning."""
    if NAME.match(repo):
        return add(conn, workspace_id, _repo_named(conn, workspace_id, repo, tag, taken), tag, p, taken,
                   allow_unverified)
    m = REPO.match(repo)
    if m is None:
        raise ReleaseError(f"{repo} isn't an extension's repo: those are named <owner>/pointman-<id>")
    if m["id"] in taken or not_its(m["id"], repo):
        raise ReleaseError(f"{m['id']} is one core ships: a repo can't take its name", 409)
    inst = github_app.installation_for(conn, workspace_id, m["owner"])
    unverified = False
    if not owner_allowed(m["owner"], inst is not None):
        unverified = _vouched(conn, workspace_id, repo, m["owner"], allow_unverified)
    rel = fetch(inst["id"] if inst is not None else None, repo, tag)
    with db.transaction(conn):
        keep(conn, workspace_id, rel, p.member_id, "owner")
        if unverified:
            audit.by(conn, p, "extension.unverified_added", rel.ext,
                     {"repo": rel.repo, "tag": rel.tag, "commit": rel.commit, "tier": "community"}, workspace_id)
    return catalogue(conn, workspace_id=workspace_id)[rel.ext]


def _repo_named(conn, workspace_id: int, ext: str, tag: str | None, taken) -> str:
    """The repo a name comes from: <account>/pointman-<name>, else the old <account>/mb-<name>, on the
    first account the workspace installed the App on (oldest first) that core serves extensions from
    and that has it. A repo that has it but not the release asked for says which releases it has. None
    has: the repo the catalogue has it from (a version pinned, `pointman add rota==0.5.0`, of one added
    by its repo), else a public one of an account MB_EXTENSION_OWNERS names that the App isn't on."""
    if ext in taken:
        raise ReleaseError(f"{ext} is one core ships: a repo can't take its name", 409)
    if ext in NODE_HALVES:
        return NODE_HALVES[ext]
    installed = [i["account"] for i in github_app.installations(conn, workspace_id) if i["suspended_at"] is None]
    accounts = [(a, github_app.installation_for(conn, workspace_id, a)["id"]) for a in installed if owner_allowed(a)]
    public = sorted(named_owners() - {a.lower() for a in installed})

    def on(account: str, inst: int | None) -> str | None:
        for prefix in PREFIXES:
            repo = f"{account}/{prefix}-{ext}"
            r = github_app.call("GET", f"/repos/{repo}/releases/"
                                + (f"tags/{quote(tag, safe='')}" if tag else "latest"), installation=inst)
            if r.status_code == 200:
                return repo
            if (there := _releases(inst, repo)) is not None:
                raise ReleaseError(_no_release(repo, tag, there), 404)
        return None

    for account, inst in accounts:
        if repo := on(account, inst):
            return repo
    if row := conn.execute("SELECT repo FROM extension_releases WHERE workspace_id = ? AND ext = ? "
                           "ORDER BY id DESC LIMIT 1", (workspace_id, ext)).fetchone():
        return row["repo"]
    for account in public:
        if repo := on(account, None):
            return repo
    if not accounts and not public:
        raise ReleaseError("the workspace hasn't installed the GitHub App on an account core serves extensions "
                           "from (MB_EXTENSION_OWNERS): name its repo, as <owner>/pointman-<id>", 404)
    where = [f"{' or '.join(f'{a}/pointman-{ext}' for a, _ in accounts)} that the GitHub App can see"] * bool(accounts)
    where += [f"public {' or '.join(f'{a}/pointman-{ext}' for a in public)}"] * bool(public)
    raise ReleaseError(f"no {' nor '.join(where)}", 404)


def on_release(db_path: Path, payload: dict, taken, storage=None) -> None:
    """GitHub's `release` delivery: a release of a pointman-<id> repo (`released`: published, or a prerelease
    made a release; drafts and prereleases aren't) joins the catalogue of each workspace that connected
    the installation, and its robot takes the face it brings (`storage`, EXT-85). Runs on its own thread, as it
    calls GitHub; what goes wrong is logged."""
    release = payload.get("release") or {}
    repo = (payload.get("repository") or {}).get("full_name") or ""
    installation = (payload.get("installation") or {}).get("id")
    m = REPO.match(repo)
    if payload.get("action") != "released" or release.get("draft") or release.get("prerelease") \
            or not installation or m is None or m["id"] in taken or not_its(m["id"], repo) \
            or not owner_allowed(m["owner"]):
        return
    conn = db.connect(db_path)
    try:
        spaces = conn.execute("""SELECT workspace_id, connected_by FROM github_installations
                                 WHERE id = ? AND suspended_at IS NULL""", (installation,)).fetchall()
        if not spaces:
            return
        rel = fetch(installation, repo, release.get("tag_name"))
        for row in spaces:
            with db.transaction(conn):
                joined = keep(conn, row["workspace_id"], rel, row["connected_by"], "github")
            if joined:
                log.info("extensions: %s %s (%s) joined workspace %s's catalogue", rel.ext, rel.version, repo,
                         row["workspace_id"])
                _face(conn, storage, row["workspace_id"], rel)
    except (ReleaseError, github_app.GitHubError) as e:
        log.warning("extensions: %s's release %s wasn't added: %s", repo, release.get("tag_name"), e)
    except Exception:  # noqa: BLE001 - a delivery's thread mustn't die silently
        log.exception("extensions: %s's release %s wasn't added", repo, release.get("tag_name"))
    finally:
        conn.close()


def _face(conn, storage, workspace_id: int, rel: Release) -> None:
    """A release that brings a face gives it to its robot now (EXT-85), outside the transaction that kept it."""
    if rel.avatar and storage is not None:
        from . import robots

        robots.face(conn, storage, workspace_id, rel.ext)


def poll(db_path: Path, taken, storage=None) -> int:
    """Later releases of the repos core fetched without the App (a public repo, whose owner the workspace hasn't
    installed the App on): GitHub's release deliveries only reach the App's installations, so core asks every
    POLL_SECONDS. The index's card first, which has the newest release, so GitHub is only asked when there's a new
    one; GitHub's latest release for a repo it doesn't list that MB_EXTENSION_OWNERS lets in. A repo it no longer
    lists, or blocks, gets no more. A new release joins each such workspace's catalogue, by whoever added the
    repo, as a delivery would. Returns how many joined; what goes wrong is logged."""
    conn = db.connect(db_path)
    joined = 0
    try:
        repos: dict[str, dict[int, dict]] = {}          # repo, lowercase → workspace → its repo, newest, who added it
        for r in conn.execute("SELECT workspace_id, ext, repo, version, added_by FROM extension_releases ORDER BY id"):
            if REPO.match(r["repo"]) and r["ext"] not in taken and not not_its(r["ext"], r["repo"]):
                had = repos.setdefault(r["repo"].lower(), {}).get(r["workspace_id"])
                newest = max(_version_key(r["version"]), had["newest"] if had else (-1, -1, -1))
                repos[r["repo"].lower()][r["workspace_id"]] = {"repo": r["repo"], "newest": newest,
                                                               "by": r["added_by"]}
        for key, spaces in repos.items():
            owner = key.split("/")[0]
            spaces = {w: x for w, x in spaces.items() if github_app.installation_for(conn, w, owner) is None}
            if not spaces:
                continue                                # the App's deliveries bring its releases
            repo = next(iter(spaces.values()))["repo"]
            try:
                tag = _newest_tag(repo, owner)
                if tag is None or not any(_version_key(tag.removeprefix("v")) > x["newest"] for x in spaces.values()):
                    continue
                rel = fetch(None, repo, tag)
                for w, x in spaces.items():
                    if _version_key(rel.version) > x["newest"]:
                        with db.transaction(conn):
                            kept = keep(conn, w, rel, x["by"], "poll")
                        if kept:
                            joined += 1
                            log.info("extensions: %s %s (%s) joined workspace %s's catalogue", rel.ext,
                                     rel.version, repo, w)
                            _face(conn, storage, w, rel)
            except (ReleaseError, github_app.GitHubError) as e:
                log.warning("extensions: %s's newest release wasn't added: %s", repo, e)
    finally:
        conn.close()
    return joined


def _newest_tag(repo: str, owner: str) -> str | None:
    """A repo's newest release's tag, for `poll`: the index's, else GitHub's for one MB_EXTENSION_OWNERS lets in
    (the index down, or not listing it). None when neither may say."""
    try:
        if card := listing(repo):
            return f"v{card['version']}"
    except IndexDown as e:
        log.info("extensions: the marketplace couldn't say %s's newest release: %s", repo, e)
    if not owner_allowed(owner, installed=False):
        return None
    r = github_app.call("GET", f"/repos/{repo}/releases/latest")
    if r.status_code != 200:
        raise ReleaseError(f"GitHub didn't give {repo}'s newest release ({_status(r)})", 502)
    return r.json().get("tag_name") or None


# ---------------------------------------------------------------- every workspace's defaults

# gemini stays out until its harness runs through the ACP host (AGC-35): core refuses it now (AGC-21), so a catalogue
# that offered it would offer a harness that can't start
DEFAULTS = "blender,claude,codex,dailies,desktop,opendesign,resolve,spacesheep,walkthrough"
DEFAULTS_OWNER = "pointman-ai"


def defaults() -> list[str]:
    """The ids MB_DEFAULT_EXTENSIONS names (a comma list; empty, none), each released from pointman-ai/pointman-<id>."""
    return [x.strip() for x in (env("DEFAULT_EXTENSIONS", DEFAULTS) or "").split(",") if NAME.match(x.strip())]


def fill(db_path: Path) -> int:
    """Each default extension's newest release in every workspace's catalogue that hasn't had it from here yet, as an
    owner's `pointman add <id>` would add it, by nobody. Once each (extension_defaults): one an owner takes out stays
    out, and a workspace that has it already is only marked. A repo is fetched once for all the workspaces that lack
    it (GitHub allows 60 calls an hour without the App): through the App's installation on pointman-ai where a
    workspace of this core has one, else from GitHub's public API. Core runs it as it starts (a hosted workspace's
    core makes its workspace then) and before each poll, so one GitHub couldn't give comes then. Later releases come
    as any repo's do (`on_release`, `poll`). Returns how many joined; what goes wrong is logged."""
    wanted = defaults()
    if not wanted:
        return 0
    conn = db.connect(db_path)
    joined = 0
    try:
        inst = conn.execute("""SELECT id FROM github_installations WHERE LOWER(account) = LOWER(?)
                               AND suspended_at IS NULL ORDER BY created_at LIMIT 1""", (DEFAULTS_OWNER,)).fetchone()
        for ext in wanted:
            with db.transaction(conn):
                conn.execute("""INSERT INTO extension_defaults (workspace_id, ext, added_at)
                                SELECT DISTINCT workspace_id, ext, ? FROM extension_releases WHERE ext = ?
                                ON CONFLICT DO NOTHING""", (db.now(), ext))
            lacking = [r["id"] for r in conn.execute("""SELECT id FROM workspaces WHERE id NOT IN
                           (SELECT workspace_id FROM extension_defaults WHERE ext = ?) ORDER BY id""", (ext,))]
            if not lacking:
                continue
            repo = f"{DEFAULTS_OWNER}/pointman-{ext}"
            try:
                rel = fetch(inst["id"] if inst is not None else None, repo)
            except (ReleaseError, github_app.GitHubError) as e:
                log.warning("extensions: %s isn't in %d workspace(s)' catalogue yet: %s", repo, len(lacking), e)
                continue
            for w in lacking:
                try:
                    with db.transaction(conn):
                        if keep(conn, w, rel, None, "default"):
                            joined += 1
                            log.info("extensions: %s %s (%s) joined workspace %s's catalogue", rel.ext, rel.version,
                                     repo, w)
                        conn.execute("INSERT INTO extension_defaults (workspace_id, ext, added_at) VALUES (?, ?, ?) "
                                     "ON CONFLICT DO NOTHING", (w, ext, db.now()))
                except ReleaseError as e:          # one added by hand a moment ago, from other files
                    log.warning("extensions: %s wasn't added to workspace %s: %s", repo, w, e)
    finally:
        conn.close()
    return joined


@dataclass
class Entry:
    id: int                  # its row (a compiled one's: one platform's)
    workspace_id: int
    manifest: manifest.Manifest
    source: dict             # repo, tag, commit, sha256 (a compiled one's: builds, platform → sha256), added_at


@lru_cache(maxsize=256)
def _parsed(sha: str, text: str) -> manifest.Manifest:
    return manifest.parse(text, sha)


_left_out: set[str] = set()     # the manifests (by hash) catalogue() has said it leaves out: each said once
# each release's manifest, as catalogue() read it, by its row (its database, id, package hash and when it came): a row
# is never changed, only deleted, so it's read once, not on every catalogue (VEL-9: every version's manifest, each
# time, was among the thread page's slowest reads)
_texts: dict[tuple, str] = {}


def _text_key(conn, r) -> tuple:
    return getattr(conn, "url", None), r["id"], r["sha256"], r["created_at"]


def _version_key(v: str) -> tuple[int, int, int]:
    try:
        return manifest._version_tuple(v)
    except (ValueError, TypeError):
        return (-1, -1, -1)


def _whose(workspace_id: int | None, member_id: int | None) -> tuple[str, int | None]:
    if workspace_id is not None:
        return "workspace_id = ?", workspace_id
    return "workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = ?)", member_id


# a version its workspace hasn't approved (upgrades.py): an extension_releases row's hold
HELD = """EXISTS (SELECT 1 FROM extension_holds h WHERE h.workspace_id = extension_releases.workspace_id
                      AND h.ext = extension_releases.ext AND h.version = extension_releases.version)"""


def catalogue(conn, *, workspace_id: int | None = None, member_id: int | None = None,
              only: tuple[str, str] | None = None, held: bool = False) -> dict[str, Entry]:
    """Each outside extension's newest approved version (by version, then by when it came): a workspace's, or
    those of every workspace a member is in. `only` (id, version): that version, for a pin. `held`: versions waiting
    for an owner's OK (upgrades.py) too. A compiled one's source has its builds: each platform's package's hash."""
    from . import answer
    have = answer.rows()
    key = (id(conn), workspace_id, member_id, only, held)
    if have is not None and key in have.catalogues:
        return dict(have.catalogues[key])
    cond, arg = _whose(workspace_id, member_id)
    args = (arg,)
    if only is not None:
        cond, args = f"{cond} AND ext = ? AND version = ?", (arg, *only)
    if not held:
        cond = f"{cond} AND NOT {HELD}"
    out: dict[str, Entry] = {}
    builds: dict[tuple, dict[str, str]] = {}           # (workspace, ext, version) → platform → sha256
    rows = conn.execute(f"""SELECT id, workspace_id, ext, repo, tag, commit_sha, version, sha256,
                                   created_at, platform FROM extension_releases WHERE {cond}
                            ORDER BY id""", args).fetchall()
    keys = {r["id"]: _text_key(conn, r) for r in rows}
    if new := [n for n, k in keys.items() if k not in _texts]:
        if len(_texts) + len(new) > 10_000:         # (deleted releases' are never asked for again)
            _texts.clear()
            new = list(keys)
        _texts.update((keys[n], text) for n, text in conn.execute(
            f"SELECT id, manifest FROM extension_releases WHERE id IN ({','.join('?' * len(new))})", new))
    # newest first (by version, then by when it came; ties as they came), so once one of an extension's is in, its
    # older ones aren't read: an old manifest core's checks have since tightened is left out without a word each time
    # (AGC-17's v1 harnesses warned ~90 times a minute, thread 16150)
    for r in sorted(rows, key=lambda r: (_version_key(r["version"]), r["created_at"]), reverse=True):
        if r["platform"]:
            builds.setdefault((r["workspace_id"], r["ext"], r["version"]), {})[r["platform"]] = r["sha256"]
        if r["ext"] in out or keys[r["id"]] not in _texts:      # (one deleted between the two reads: as if gone)
            continue
        try:
            m = _parsed(r["sha256"], _texts[keys[r["id"]]])
        except (manifest.ManifestError, ValueError) as e:      # a manifest core's checks have since tightened
            if r["sha256"] not in _left_out:
                _left_out.add(r["sha256"])
                log.warning("extensions: %s %s left out: %s", r["ext"], r["version"], e)
            continue
        out[r["ext"]] = Entry(r["id"], r["workspace_id"], m, {
            "repo": r["repo"], "tag": r["tag"], "commit": r["commit_sha"],
            **({"builds": {}} if r["platform"] else {"sha256": r["sha256"]}), "added_at": r["created_at"]})
    for e in out.values():
        if "builds" in e.source:                        # each platform's, in the manifest's order
            got = builds[(e.workspace_id, e.manifest.extension.id, e.manifest.extension.version)]
            e.source["builds"] = {p: got[p] for p in e.manifest.extension.platforms if p in got}
    if have is not None:
        have.catalogues[key] = dict(out)
    return out


def versions(conn, *, workspace_id: int | None = None, member_id: int | None = None) -> dict[str, list[str]]:
    """Every approved version kept of each outside extension, newest first: what a pin like `rota>=0.4,<1` is
    picked from (thread 2255 [3342]: versions as uv has them). One waiting for an owner's OK (upgrades.py) isn't."""
    cond, arg = _whose(workspace_id, member_id)
    out: dict[str, set[str]] = {}
    for r in conn.execute(f"SELECT DISTINCT ext, version FROM extension_releases WHERE {cond} AND NOT {HELD}",
                          (arg,)):
        out.setdefault(r["ext"], set()).add(r["version"])
    return {e: sorted(vs, key=_version_key, reverse=True) for e, vs in out.items()}


def package(conn, entry: Entry, platform: str = "") -> bytes:
    """An entry's package: its source package, or a compiled one's build for `platform`."""
    row = conn.execute("""SELECT package FROM extension_releases
                          WHERE workspace_id = ? AND ext = ? AND version = ? AND platform = ?""",
                       (entry.workspace_id, entry.manifest.extension.id, entry.manifest.extension.version,
                        platform)).fetchone()
    return bytes(row["package"])


def package_file(conn, workspace_id: int, ext: str, version: str, name: str) -> bytes | None:
    """One file from the package of an extension's version in the workspace's catalogue (a profile's avatar);
    None if it has no such file."""
    entry = catalogue(conn, workspace_id=workspace_id, only=(ext, version)).get(ext)
    if entry is None or entry.manifest.binary:
        return None
    try:
        return _unpack(package(conn, entry), top=False, what=f"{ext} {version}")[0].get(name)
    except (tarfile.TarError, EOFError):
        return None


def remove(conn, workspace_id: int, ext: str) -> int:
    """Take an extension out of the workspace's catalogue, every version (nodes keep what they have), and any
    profile upgrade's holds and cards with it. Returns how many versions went (a compiled one has a row per
    platform)."""
    from . import upgrades

    conn.execute("DELETE FROM extension_holds WHERE workspace_id = ? AND ext = ?", (workspace_id, ext))
    upgrades.gone(conn, workspace_id, ext)
    return len({r["version"] for r in conn.execute(
        "DELETE FROM extension_releases WHERE workspace_id = ? AND ext = ? RETURNING version",
        (workspace_id, ext)).fetchall()})


# a service core runs whose part on machines is released from its own repo: that repo alone takes its id
NODE_HALVES = {"github": "pointman-ai/pointman-github"}


def taken(registry) -> set[str]:
    """The names of the services core runs: no repo takes one, but a service's machine half (NODE_HALVES)
    takes its service's."""
    return set(registry.services) - set(NODE_HALVES) if registry is not None else set()


def not_its(ext: str, repo: str) -> bool:
    """Whether a repo would take a name that's another's: a service's machine half comes from its one repo."""
    return ext in NODE_HALVES and repo.lower() != NODE_HALVES[ext]


def manifests(registry, conn, *, workspace_id: int | None = None,
              member_id: int | None = None) -> dict[str, tuple[manifest.Manifest, dict]]:
    """Every extension a workspace (or a member's workspaces) can install, from its own repo: each one's newest
    version and its source."""
    names = taken(registry)
    return {i: (e.manifest, e.source) for i, e in catalogue(conn, workspace_id=workspace_id,
                                                            member_id=member_id).items() if i not in names}
