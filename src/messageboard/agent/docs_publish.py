"""Publishing the developer docs through the Spacesheep integration (server/docs.py; James, thread
868 [1922]): core's `docs.publish` job, on a node that has the Spacesheep extension and has chosen to
publish (agent.toml's `docs_repo`, a checkout of the repo; off unless set, since it runs the repo's
build.py here).

1. A clone of the checkout (sharing its objects; the working tree others edit is never touched) at
   the commit the job names, or main.
2. `docs/dev/tools/build.py` builds every page, linking each to its published URL (the ones core
   knows, then spaces.json, then where a new one will be published), and lists them (pages.json).
3. Only pages whose HTML changed since core's last record are staged, uploaded and deployed to
   their spaces, as the person the job names (the owner), with their Spacesheep sign-in: the
   extension holds it, and this never sees a token.
4. The job's result lists every page, changed or not, for core to keep.
"""

from __future__ import annotations

import hashlib
import json
import logging
import re
import shutil
import subprocess
import tempfile
from collections.abc import Callable
from pathlib import Path

import httpx

log = logging.getLogger(__name__)

KIND = "docs.publish"
CALL_SECONDS = 300
UV = ("~/.local/bin/uv", "/opt/homebrew/bin/uv", "/usr/local/bin/uv", "/run/current-system/sw/bin/uv")


class DocsError(Exception):
    pass


class DocsPublisher:
    def __init__(self, repo: str | Path, host: Callable[[], object | None], *, http: httpx.Client | None = None,
                 uv: str | None = None):
        self.repo = Path(repo).expanduser() if repo else None
        self.host = host                     # the Spacesheep extension's host, when this node runs it
        self.http = http
        self._uv = uv

    def uv(self) -> str | None:
        return self._uv or shutil.which("uv") or next((str(Path(p).expanduser()) for p in UV
                                                       if Path(p).expanduser().exists()), None)

    def available(self) -> bool:
        return (self.repo is not None and self.host() is not None and (self.repo / ".git").exists()
                and self.uv() is not None)

    # ------------------------------------------------------------ the job

    def publish(self, params: dict) -> tuple[str, dict]:
        person = str(params.get("person") or "")
        if not person:
            raise DocsError("no one to publish as")
        known = params.get("pages") or {}
        work = Path(tempfile.mkdtemp(prefix="mb-docs-"))
        try:
            commit = self._checkout(str(params.get("commit") or "main"), work / "src")
            built, urls = self._build(work, known)
            # a page goes up again when it changed, or when core has it somewhere other than its home
            # (spaces.json's space for it), so its own space gets the newest version
            changed = [b for b in built if (known.get(b["name"]) or {}).get("sha") != b["sha"]
                       or ((known.get(b["name"]) or {}).get("url") or b["url"]) != b["url"]]
            if changed:
                staged = self._stage(person, changed, f"Message Board docs at {commit[:7]}")
                for b in changed:
                    got = self._deploy(person, b, staged[b["sha"]], commit, urls)
                    b["url"], b["space"] = got.get("url") or b["url"], got.get("uuid") or b.get("space")
            pages = [{k: b.get(k) for k in ("name", "title", "source", "url", "space", "sha")} for b in built]
            what = (f"Published {len(changed)} of {len(built)} doc pages at {commit[:7]}: "
                    + ", ".join(b["name"] for b in changed)) if changed else f"The docs at {commit[:7]} haven't changed"
            return what, {"commit": commit, "pages": pages, "changed": [b["name"] for b in changed]}
        finally:
            shutil.rmtree(work, ignore_errors=True)

    def _checkout(self, commit: str, dest: Path) -> str:
        _run(["git", "-C", str(self.repo), "fetch", "-q", "origin"])
        if not re.fullmatch(r"[0-9a-f]{40}", commit):
            commit = _run(["git", "-C", str(self.repo), "rev-parse", "origin/main"]).strip()
        _run(["git", "clone", "-q", "--shared", "--no-checkout", str(self.repo), str(dest)])
        _run(["git", "-C", str(dest), "checkout", "-q", commit])
        return commit

    def _build(self, work: Path, known: dict) -> tuple[list[dict], dict]:
        src = work / "src"
        spaces_file = src / "docs" / "dev" / "tools" / "spaces.json"
        spaces = json.loads(spaces_file.read_text(encoding="utf-8")) if spaces_file.exists() else {}
        # where each page lives: where core last had it published, except that spaces.json, the repo's
        # own list of the pages' spaces, is the home of the pages it names
        urls = {n: {"url": v["url"], "space": v.get("space")} for n, v in known.items() if (v or {}).get("url")}
        urls.update({n: {"url": v["url"], "space": v.get("space")} for n, v in spaces.items() if isinstance(v, dict)})
        (work / "urls.json").write_text(json.dumps(urls), encoding="utf-8")
        prefix = _prefix(urls)
        out = work / "out"
        uv = self.uv()
        if uv is None:
            raise DocsError("uv isn't installed on this machine, so the docs can't be built")
        _run([uv, "run", "-q", "--with", "markdown", "python", "docs/dev/tools/build.py", "--urls",
              str(work / "urls.json"), "--out", str(out), *(["--prefix", prefix] if prefix else [])], cwd=src,
             timeout=600)
        listing = out / "pages.json"
        if not listing.exists():
            raise DocsError("this commit's build.py doesn't list its pages (pages.json): it's older than publishing")
        built = []
        for p in json.loads(listing.read_text(encoding="utf-8")):
            path = out / p["name"] / "index.html"
            data = path.read_bytes()
            url = (urls.get(p["name"]) or {}).get("url") or (prefix + p["name"] if prefix else None)
            built.append({**p, "path": path, "size": len(data), "sha": hashlib.sha256(data).hexdigest(),
                          "url": url, "space": (urls.get(p["name"]) or {}).get("space")})
        return built, urls

    # ------------------------------------------------------------ Spacesheep, through the extension

    def _tool(self, person: str, name: str, arguments: dict) -> dict:
        host = self.host()
        if host is None:
            raise DocsError("the Spacesheep extension isn't running here")
        result = host.call("mcp.call_tool", {"person": person, "name": name, "arguments": arguments},
                           timeout=CALL_SECONDS)
        text = "".join(c.get("text", "") for c in (result or {}).get("content") or [] if c.get("type") == "text")
        if (result or {}).get("isError"):
            raise DocsError(f"Spacesheep's {name}: {text[:300] or 'failed'}")
        try:
            return json.loads(text) if text else {}
        except ValueError:
            raise DocsError(f"Spacesheep's {name} answered something unexpected: {text[:200]}") from None

    def _stage(self, person: str, pages: list[dict], title: str) -> dict[str, str]:
        """Each page's HTML staged on Spacesheep: {its sha256: the staged sha deploy takes}."""
        got = self._tool(person, "stage_begin", {"title": title, "files": [
            {"path": "index.html", "sha": b["sha"][:12], "size": b["size"]} for b in pages]})
        upload = got.get("upload_url")
        if not upload or not str(upload).startswith("https://"):
            raise DocsError("Spacesheep gave nowhere to upload the pages")
        already = set(got.get("already_staged") or [])
        staged = {}
        client = self.http or httpx.Client(timeout=120)
        try:
            for b in pages:
                if b["sha"][:12] in already:
                    staged[b["sha"]] = b["sha"][:12]
                    continue
                r = client.put(upload, params={"path": "index.html"}, content=b["path"].read_bytes())
                if r.status_code >= 300:
                    raise DocsError(f"Spacesheep didn't take {b['name']}'s page ({r.status_code})")
                staged[b["sha"]] = r.json().get("sha") or b["sha"][:12]
        finally:
            if self.http is None:
                client.close()
        return staged

    def _deploy(self, person: str, page: dict, staged_sha: str, commit: str, urls: dict) -> dict:
        """A new version of the page's own space (its uuid; deploy without one makes another space, with
        a suffixed slug), or a new space at the slug a page not published yet will have."""
        args = {"title": page["title"], "emoji": page.get("emoji") or "📄", "description": page.get("description") or "",
                "files": [{"path": "index.html", "staged_sha": staged_sha}], "version_name": f"{commit[:7]}"}
        if page.get("space"):
            args["uuid"] = page["space"]
        else:
            url = page.get("url") or ""
            args["slug"] = url.rstrip("/").rsplit("/", 1)[-1] if url else f"message-board-{page['name']}"
        return self._tool(person, "deploy", args)


def _prefix(urls: dict) -> str:
    """Where a page not published yet will be: the index's URL with the page's name for `docs`
    (https://spacesheep.dev/@james/message-board-docs -> …/@james/message-board-)."""
    index = (urls.get("index") or {}).get("url") or ""
    return index[: -len("docs")] if index.endswith("-docs") else ""


def _run(argv: list[str], cwd: Path | None = None, timeout: float = 300) -> str:
    try:
        out = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise DocsError(f"{argv[0]} failed: {e}") from None
    if out.returncode != 0:
        tail = (out.stderr or out.stdout).strip().splitlines()[-3:]
        raise DocsError(f"{' '.join(argv[:3])} failed: {' | '.join(tail)}")
    return out.stdout
