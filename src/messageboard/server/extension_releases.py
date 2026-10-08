"""Extensions from their own repos (MB-37; docs/dev/extensions.md, "Packaging and trust"): a release of
a `pointman-<id>` repo (`mb-<id>` before James's rename, thread 2255 [3392]) the workspace's GitHub App
covers joins that workspace's catalogue, beside the extensions core ships with.

- **Core fetches, nodes never do:** on GitHub's `release` delivery (`released`: not a draft or a
  prerelease), or when an owner adds one (`pointman add rota`, or its repo), core asks GitHub for the
  tag's commit and its tarball with the installation's token. Its extension.toml must check, have the
  repo's id and the tag's version, and run on a node (a service runs in core, so only core's own are).
  Core packs it as it packs its own (`pack`): the same bytes for the same files, so the SHA-256 names
  it. The tag, commit and hash are kept with the package, and a version once kept never changes, even
  if its tag is moved.
- **Served only to that workspace:** `GET /v1/extensions/{id}/package` gives a caller its workspaces'
  newest version (or the one `?version=` names: every version is kept), after core's own (a repo can't
  take the name of one core ships). Nodes check the hash and their own allowlist as before, and this
  version is the `latest` node health compares with.
- **Compiled ones** (`[run] runtime = "binary"`, James, thread 2255 [3563]): the release carries one
  asset per platform its manifest lists, `<id>-<version>-<platform>.tar.gz`, with the extension's
  files at its top (extension.toml, the tag's own, and bin/<id>). Core fetches each through the App
  and keeps it as a package of its own (`platform`), executables kept executable; a node gets its
  own platform's. A release missing one is refused, saying which.
- **A core service's machine half:** GitHub's App stays in core, and its part on machines (gh, sign-in,
  the viewer) is the `github` extension from pointman-ai/pointman-github (James, thread 649 [4668]–[4673]).
  NODE_HALVES names such repos: that repo alone takes the service's id, and the two are one extension.
- **Whose repos:** until releases are signed, only those of the GitHub accounts in
  MB_EXTENSION_OWNERS (a comma list; `*` is any account the workspace installed the App on, empty is
  none). Unset, pointman-ai's, as MB-37 was written; widening it is James's call (thread 2484 [2584]).
"""

from __future__ import annotations

import gzip
import hashlib
import io
import logging
import re
import tarfile
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path
from urllib.parse import quote

from ..env import env
from ..extensions import manifest
from . import audit, db, github_app

log = logging.getLogger("messageboard.extension_releases")

# <owner>/pointman-<id> (James, thread 2255 [3392]); mb-<id>, the old name, still counts
REPO = re.compile(r"^(?P<owner>[A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))/(?:pointman|mb)-(?P<id>[a-z][a-z0-9_]{1,31})$")
PREFIXES = ("pointman", "mb")
NAME = re.compile(r"^[a-z][a-z0-9_]{1,31}$")
COMMIT = re.compile(r"^[0-9a-f]{40}$")
MAX_TARBALL = 20 << 20                     # what core takes from GitHub for one release
MAX_BUILD = 50 << 20                       # and for one platform's build of a compiled one
MAX_FILES, MAX_BYTES = 2000, 50 << 20      # and what it unpacks from it
SKIP = ("__pycache__", ".venv", ".git")


class ReleaseError(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


# ---------------------------------------------------------------- packing (core's own, and releases)

def skipped(parts) -> bool:
    """Caches, environments and dotfiles (.github, .gitignore) aren't packed."""
    return any(p in SKIP or p.startswith(".") for p in parts)


def folder_files(root: Path) -> dict[str, bytes]:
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


def owner_allowed(owner: str) -> bool:
    raw = env("EXTENSION_OWNERS", "pointman-ai") or ""
    if raw.strip() == "*":
        return True              # any account the workspace installed the App on
    return owner.lower() in {o.strip().lower() for o in raw.split(",") if o.strip()}


def _releases(installation: int, repo: str) -> list[str] | None:
    """The tags of a repo's published releases, newest first; None when the App can't see the repo."""
    r = github_app.call("GET", f"/repos/{repo}/releases", installation=installation, params={"per_page": 30})
    if r.status_code != 200 or not isinstance(r.json(), list):
        return None
    return [x["tag_name"] for x in r.json()
            if isinstance(x, dict) and x.get("tag_name") and not x.get("draft") and not x.get("prerelease")]


def _no_release(repo: str, tag: str | None, there: list[str] | None) -> str:
    """Why a release can't be had, with the ones there are (James, thread 2255 [3393])."""
    if there is None:
        return f"the GitHub App can't see {repo}"
    have = f": its releases are {', '.join(there)}" if there else ": it has no releases yet"
    return f"{repo} has no release{' ' + tag if tag else ''}{have}"


def fetch(installation: int, repo: str, tag: str | None = None) -> Release:
    """A repo's release (its newest, or the tag's) as core packs it, checked. It calls GitHub, so never
    inside a transaction."""
    m = REPO.match(repo)
    if m is None:
        raise ReleaseError(f"{repo} isn't an extension's repo: those are named <owner>/pointman-<id>")
    ext = m["id"]
    r = github_app.call("GET", f"/repos/{repo}/releases/" + (f"tags/{quote(tag, safe='')}" if tag else "latest"),
                        installation=installation)
    if r.status_code == 404:
        raise ReleaseError(_no_release(repo, tag, _releases(installation, repo)), 404)
    if r.status_code != 200:
        raise ReleaseError(f"GitHub didn't give {repo}'s release ({r.status_code})", 502)
    assets = r.json().get("assets") or []
    tag = r.json().get("tag_name") or ""
    r = github_app.call("GET", f"/repos/{repo}/commits/{quote(tag, safe='')}", installation=installation)
    commit = (r.json().get("sha") if r.status_code == 200 else None) or ""
    if not COMMIT.match(commit):
        raise ReleaseError(f"GitHub didn't give {repo} {tag}'s commit ({r.status_code})", 502)
    r = github_app.call("GET", f"/repos/{repo}/tarball/{commit}", installation=installation, follow_redirects=True)
    if r.status_code != 200:
        raise ReleaseError(f"GitHub didn't give {repo} {tag}'s files ({r.status_code})", 502)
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
        raise ReleaseError(f"{ext} has neither [run] nor [behavior], so there's nothing for a node to run")
    packages = _builds(installation, repo, tag, assets, got, files["extension.toml"]) if got.binary \
        else {"": pack(files)}
    return Release(ext, repo, tag, commit, got.extension.version, files["extension.toml"].decode("utf-8"), packages)


def build_name(ext: str, version: str, platform: str) -> str:
    """A compiled extension's build for one platform, as its release's asset is named."""
    return f"{ext}-{version}-{platform}.tar.gz"


def _builds(installation: int, repo: str, tag: str, assets: list, got: manifest.Manifest,
            toml: bytes) -> dict[str, tuple[bytes, str]]:
    """A compiled extension's packages, one per platform its manifest lists, each from the release's
    asset for it: its files at its top, its extension.toml the tag's, and with the file [run] starts.
    That stays executable, as does any file the asset marks so."""
    e, run = got.extension, got.run.command[0]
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
        r = github_app.call("GET", f"/repos/{repo}/releases/assets/{asset['id']}", installation=installation,
                            headers={"Accept": "application/octet-stream"}, follow_redirects=True)
        if r.status_code != 200:
            raise ReleaseError(f"GitHub didn't give {repo} {tag}'s {name} ({r.status_code})", 502)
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
    for platform, (data, sha) in sorted(rel.packages.items()):
        kept += conn.execute("""INSERT INTO extension_releases (workspace_id, ext, repo, tag, commit_sha, version,
                                    sha256, manifest, package, added_by, created_at, platform)
                                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING""",
                             (workspace_id, rel.ext, rel.repo, rel.tag, rel.commit, rel.version, sha, rel.manifest,
                              data, member_id, t, platform)).rowcount
    if not kept:
        return False                # kept a moment ago, by the same release's other delivery
    if member_id is not None:
        hashes = {"sha256": rel.packages[""][1]} if "" in rel.packages else \
            {"builds": {p: sha for p, (_, sha) in sorted(rel.packages.items())}}
        audit.record(conn, member_id, "extension.release", rel.ext,
                     {"repo": rel.repo, "tag": rel.tag, "commit": rel.commit, **hashes, "via": via},
                     workspace_id=workspace_id)
    return True


def add(conn, workspace_id: int, repo: str, tag: str | None, p, taken) -> Entry:
    """An owner adds a repo's release (`pointman add rota`): through the workspace's own App installation
    on the repo's owner. Given only a name, its pointman-<name> repo (or mb-<name>) on any account the
    workspace installed the App on whose repos core serves (James, thread 2255 [3341]: `pointman add rota`)."""
    if NAME.match(repo):
        return add(conn, workspace_id, _repo_named(conn, workspace_id, repo, tag, taken), tag, p, taken)
    m = REPO.match(repo)
    if m is None:
        raise ReleaseError(f"{repo} isn't an extension's repo: those are named <owner>/pointman-<id>")
    if m["id"] in taken or not_its(m["id"], repo):
        raise ReleaseError(f"{m['id']} is one core ships: a repo can't take its name", 409)
    if not owner_allowed(m["owner"]):
        raise ReleaseError(f"core serves no extensions from {m['owner']}'s repos (MB_EXTENSION_OWNERS)", 403)
    inst = github_app.installation_for(conn, workspace_id, m["owner"])
    if inst is None:
        raise ReleaseError(f"the GitHub App isn't installed on {m['owner']} for this workspace: install it first")
    rel = fetch(inst["id"], repo, tag)
    with db.transaction(conn):
        keep(conn, workspace_id, rel, p.member_id, "owner")
    return catalogue(conn, workspace_id=workspace_id)[rel.ext]


def _repo_named(conn, workspace_id: int, ext: str, tag: str | None, taken) -> str:
    """The repo a name comes from: <account>/pointman-<name>, else the old <account>/mb-<name>, on the
    first account the workspace installed the App on (oldest first) that core serves extensions from
    and that has it. A repo that has it but not the release asked for says which releases it has."""
    if ext in taken:
        raise ReleaseError(f"{ext} is one core ships: it's in the catalogue already", 409)
    if ext in NODE_HALVES:
        return NODE_HALVES[ext]
    accounts = [i["account"] for i in github_app.installations(conn, workspace_id)
                if i["suspended_at"] is None and owner_allowed(i["account"])]
    if not accounts:
        raise ReleaseError("the workspace hasn't installed the GitHub App on an account core serves extensions "
                           "from (MB_EXTENSION_OWNERS): name its repo, as <owner>/pointman-<id>", 404)
    for account in accounts:
        inst = github_app.installation_for(conn, workspace_id, account)
        for prefix in PREFIXES:
            repo = f"{account}/{prefix}-{ext}"
            r = github_app.call("GET", f"/repos/{repo}/releases/"
                                + (f"tags/{quote(tag, safe='')}" if tag else "latest"), installation=inst["id"])
            if r.status_code == 200:
                return repo
            if (there := _releases(inst["id"], repo)) is not None:
                raise ReleaseError(_no_release(repo, tag, there), 404)
    raise ReleaseError(f"no {' or '.join(f'{a}/pointman-{ext}' for a in accounts)} that the GitHub App can see",
                       404)


def on_release(db_path: Path, payload: dict, taken) -> None:
    """GitHub's `release` delivery: a release of a pointman-<id> repo (`released`: published, or a prerelease
    made a release; drafts and prereleases aren't) joins the catalogue of each workspace that connected
    the installation. Runs on its own thread, as it calls GitHub; what goes wrong is logged."""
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
                if keep(conn, row["workspace_id"], rel, row["connected_by"], "github"):
                    log.info("extensions: %s %s (%s) joined workspace %s's catalogue", rel.ext, rel.version, repo,
                             row["workspace_id"])
    except (ReleaseError, github_app.GitHubError) as e:
        log.warning("extensions: %s's release %s wasn't added: %s", repo, release.get("tag_name"), e)
    except Exception:  # noqa: BLE001 - a delivery's thread mustn't die silently
        log.exception("extensions: %s's release %s wasn't added", repo, release.get("tag_name"))
    finally:
        conn.close()


@dataclass
class Entry:
    id: int                  # its row (a compiled one's: one platform's)
    workspace_id: int
    manifest: manifest.Manifest
    source: dict             # repo, tag, commit, sha256 (a compiled one's: builds, platform → sha256), added_at


@lru_cache(maxsize=256)
def _parsed(sha: str, text: str) -> manifest.Manifest:
    return manifest.parse(text, sha)


def _version_key(v: str) -> tuple[int, int, int]:
    try:
        return manifest._version_tuple(v)
    except (ValueError, TypeError):
        return (-1, -1, -1)


def _whose(workspace_id: int | None, member_id: int | None) -> tuple[str, int | None]:
    if workspace_id is not None:
        return "workspace_id = ?", workspace_id
    return "workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = ?)", member_id


def catalogue(conn, *, workspace_id: int | None = None, member_id: int | None = None,
              only: tuple[str, str] | None = None) -> dict[str, Entry]:
    """Each outside extension's newest version (by version, then by when it came): a workspace's, or
    those of every workspace a member is in. `only` (id, version): that version, for a pin. A
    compiled one's source has its builds: each platform's package's hash."""
    cond, arg = _whose(workspace_id, member_id)
    args = (arg,)
    if only is not None:
        cond, args = f"{cond} AND ext = ? AND version = ?", (arg, *only)
    out: dict[str, Entry] = {}
    best: dict[str, tuple] = {}
    builds: dict[tuple, dict[str, str]] = {}           # (workspace, ext, version) → platform → sha256
    for r in conn.execute(f"""SELECT id, workspace_id, ext, repo, tag, commit_sha, version, sha256, manifest,
                                     created_at, platform FROM extension_releases WHERE {cond}
                              ORDER BY id""", args):
        if r["platform"]:
            builds.setdefault((r["workspace_id"], r["ext"], r["version"]), {})[r["platform"]] = r["sha256"]
        key = (_version_key(r["version"]), r["created_at"])
        if r["ext"] in best and best[r["ext"]] >= key:
            continue
        try:
            m = _parsed(r["sha256"], r["manifest"])
        except (manifest.ManifestError, ValueError) as e:      # a manifest core's checks have since tightened
            log.warning("extensions: %s %s left out: %s", r["ext"], r["version"], e)
            continue
        best[r["ext"]] = key
        out[r["ext"]] = Entry(r["id"], r["workspace_id"], m, {
            "repo": r["repo"], "tag": r["tag"], "commit": r["commit_sha"],
            **({"builds": {}} if r["platform"] else {"sha256": r["sha256"]}), "added_at": r["created_at"]})
    for e in out.values():
        if "builds" in e.source:                        # each platform's, in the manifest's order
            got = builds[(e.workspace_id, e.manifest.extension.id, e.manifest.extension.version)]
            e.source["builds"] = {p: got[p] for p in e.manifest.extension.platforms if p in got}
    return out


def versions(conn, *, workspace_id: int | None = None, member_id: int | None = None) -> dict[str, list[str]]:
    """Every version kept of each outside extension, newest first: what a pin like `rota>=0.4,<1` is
    picked from (thread 2255 [3342]: versions as uv has them)."""
    cond, arg = _whose(workspace_id, member_id)
    out: dict[str, set[str]] = {}
    for r in conn.execute(f"SELECT DISTINCT ext, version FROM extension_releases WHERE {cond}", (arg,)):
        out.setdefault(r["ext"], set()).add(r["version"])
    return {e: sorted(vs, key=_version_key, reverse=True) for e, vs in out.items()}


def package(conn, entry: Entry, platform: str = "") -> bytes:
    """An entry's package: its source package, or a compiled one's build for `platform`."""
    row = conn.execute("""SELECT package FROM extension_releases
                          WHERE workspace_id = ? AND ext = ? AND version = ? AND platform = ?""",
                       (entry.workspace_id, entry.manifest.extension.id, entry.manifest.extension.version,
                        platform)).fetchone()
    return bytes(row["package"])


def remove(conn, workspace_id: int, ext: str) -> int:
    """Take an extension out of the workspace's catalogue, every version (nodes keep what they have).
    Returns how many versions went (a compiled one has a row per platform)."""
    return len({r["version"] for r in conn.execute(
        "DELETE FROM extension_releases WHERE workspace_id = ? AND ext = ? RETURNING version",
        (workspace_id, ext)).fetchall()})


# a service core runs whose part on machines is released from its own repo: that repo alone takes its id
NODE_HALVES = {"github": "pointman-ai/pointman-github"}


def taken(registry) -> set[str]:
    """The names core ships (extensions and services): no repo takes one, but a service's machine half
    (NODE_HALVES) takes its service's."""
    return (set(registry.manifests) | set(registry.services)) - set(NODE_HALVES) if registry is not None else set()


def not_its(ext: str, repo: str) -> bool:
    """Whether a repo would take a name that's another's: a service's machine half comes from its one repo."""
    return ext in NODE_HALVES and repo.lower() != NODE_HALVES[ext]


def manifests(registry, conn, *, workspace_id: int | None = None,
              member_id: int | None = None) -> dict[str, tuple[manifest.Manifest, dict | None]]:
    """Every extension a workspace (or a member's workspaces) can install: core's own, then those from
    their own repos, each with its source (None for core's own)."""
    out: dict[str, tuple[manifest.Manifest, dict | None]] = \
        {i: (m, None) for i, m in (registry.manifests.items() if registry is not None else [])}
    names = taken(registry)
    for i, e in catalogue(conn, workspace_id=workspace_id, member_id=member_id).items():
        if i not in names:
            out[i] = (e.manifest, e.source)
    return out
