"""Node health (James, thread 2255; docs/dev/extensions.md, "Node health"): the parts this node runs,
whether each is up to date, signed in and running, and fixing one when someone asks from the apps or
`mb health`.

- **Parts:** the node itself, the agent CLIs (claude, codex, gemini), its extensions with whatever an
  extension reports under itself (`health.check`: a person's sign-in, an account), and the MCP servers
  this machine's agents use: Claude Code's (user scope, and the projects of the folders in wake.toml),
  Codex's and Gemini CLI's. Each is `{id, kind, parent, version, latest, state, needs, why, for, at}`.
- **Who works out what:** the node finds what only it can see; core adds `latest` for the node and
  its extensions, from its catalogue.
- **Fixes** come as `health.fix` jobs naming a part and an action, never a command: the node looks up
  how. Updating and restarting need this machine's own allowlist to say so (`upkeep` in
  node-allow.toml); a sign-in only makes a link, for the person it belongs to.
"""

from __future__ import annotations

import json
import logging
import os
import re
import subprocess
import threading
import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import httpx

from .. import __version__
from ..extensions.host import ExtensionError, version_key
from . import node_update
from .client import ServerError
from .config import moved
from .behaviors import installed
from .extensions import allow_file, allowed, failed_versions, requirements, upkeep_allowed, wanted
from .wake import find_claude, find_cli

log = logging.getLogger(__name__)

STATES = ("ok", "failing", "stopped", "unknown")
ACTIONS = ("update", "auth", "restart")
EVERY = 3600                 # a full check: it starts every stdio MCP server once
RETRY_UPDATE = 86400         # keeping up to date: a part whose update failed is tried again a day later
LATEST_SECONDS = 6 * 3600    # how long a registry's newest version is kept
CLIENTS = {"claude": "@anthropic-ai/claude-code", "codex": "@openai/codex", "gemini": "@google/gemini-cli"}
SIGN_IN = {"claude": "claude auth login", "codex": "codex login", "gemini": "gemini"}
VERSION = re.compile(r"\d+(?:\.\d+)+")
OWN_PART = re.compile(r"[\w.@+-]{1,64}")
RUST_PARTS = ("node/pointman-node", "node/mb-node", "herdr")   # the Rust node's, when it runs beside this one (MB-50); mb-node: before MB-286


class FixError(RuntimeError):
    pass


def part(pid: str, kind: str, *, name: str | None = None, parent: str | None = None, version: str | None = None,
         latest: str | None = None, state: str = "ok", needs=(), why: str | None = None,
         person: str | None = None, want: str | None = None) -> dict:
    got = {"id": pid, "kind": kind, "name": name, "parent": parent, "version": version, "latest": latest,
           "state": state, "needs": [n for n in ACTIONS if n in needs], "why": why, "for": person}
    if want:                    # an extension kept to a range: core's latest is the newest in it
        got["want"] = want
    return got


def node_commit() -> str | None:
    """The commit this node was installed from: the one core's package carries (messageboard/DEPLOYED,
    MB-107), or else the HEAD of the checkout `uv tool install` was given (its direct_url.json), read
    once when the node starts."""
    global _COMMIT, _CHECKOUT, _FROM_CORE
    if _COMMIT is None:
        _COMMIT = node_update.deployed_commit() or ""
        _FROM_CORE = bool(_COMMIT)
        if not _COMMIT:
            try:
                from importlib.metadata import distribution
                url = json.loads(distribution("message-board").read_text("direct_url.json") or "{}").get("url", "")
                if url.startswith("file://"):
                    r = _run(["git", "-C", url[7:], "rev-parse", "HEAD"], timeout=10)
                    if r.returncode == 0 and COMMIT.fullmatch(r.stdout.strip()):
                        _COMMIT, _CHECKOUT = r.stdout.strip(), url[7:]
            except Exception:  # noqa: BLE001 - not installed from a checkout: no commit to say
                pass
    return _COMMIT or None


def behind(core: str, mine: str, checkout: str | None) -> bool | None:
    """Whether this node is behind the commit core runs (MB-98). Only the node can tell, in its
    checkout: core knows just its own commit, so it read every other commit as older, even a newer
    one. Level or ahead when core's commit is in this node's history; behind when it isn't, or when
    the checkout doesn't know it (the node is older than it). None: no checkout to ask."""
    if not checkout or not COMMIT.fullmatch(core) or not COMMIT.fullmatch(mine):
        return None
    if core == mine:
        return False
    try:
        r = _run(["git", "-C", checkout, "merge-base", "--is-ancestor", core, mine], timeout=10)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.returncode != 0


COMMIT = re.compile(r"[0-9a-f]{40}")
_COMMIT: str | None = None
_CHECKOUT: str | None = None
_FROM_CORE = False                  # installed from core's package (MB-107), so it can't be ahead of core


def newer(a: str | None, b: str | None) -> bool:
    """Whether version a is newer than b (numbers only: 2.1.10 > 2.1.9)."""
    def nums(v: str) -> tuple[int, ...]:
        m = VERSION.search(v)
        return tuple(int(x) for x in m[0].split(".")) if m else ()
    return bool(a and b) and nums(a) > nums(b)


def installed_how(path: str) -> tuple[str, str | None]:
    """How a CLI was installed, from where its binary really is: ("cask", token), ("formula", name),
    ("npm", package), ("native", None) for Claude's own installer, ("nix", None) or ("other", None)."""
    real = os.path.realpath(path)
    if m := re.search(r"/Caskroom/([^/]+)/", real):
        return "cask", m[1]
    if m := re.search(r"/Cellar/([^/]+)/", real):
        return "formula", m[1]
    if m := re.search(r"/node_modules/((?:@[^/]+/)?[^/]+)/", real):
        return "npm", m[1]
    if real.startswith("/nix/store/"):
        return "nix", None
    if "/.local/share/claude/" in real or "/.claude/local/" in real:
        return "native", None
    return "other", None


def npm_version(path: str, pkg: str | None) -> str | None:
    """An npm-installed CLI's version, from its package.json."""
    real = os.path.realpath(path)
    i = real.find(f"/node_modules/{pkg}/")
    if not pkg or i < 0:
        return None
    try:
        v = json.loads(Path(real[:i + len(pkg) + 15], "package.json").read_text(encoding="utf-8")).get("version")
    except (OSError, ValueError):
        return None
    return str(v) if v else None


def _pin(server: dict) -> tuple[int, str, str, str, str] | None:
    """Where a server's version is pinned: (index in args, registry, package, separator, version)."""
    cmd = os.path.basename(str(server.get("command") or ""))
    args = [str(a) for a in server.get("args") or []]
    if cmd in ("npx", "bunx", "pnpx"):
        i = next((i for i, a in enumerate(args) if not a.startswith("-")), None)
        if i is not None and (m := re.fullmatch(r"(@?[^@\s]+)(@)(\d[\w.+-]*)", args[i])):
            return i, "npm", m[1], m[2], m[3]
    if cmd in ("uvx", "pipx"):
        skip = 1 if cmd == "pipx" and args[:1] == ["run"] else 0
        rest = args[skip:]
        i = next((i + 1 for i, a in enumerate(rest[:-1]) if a == "--from"), None)
        if i is None:
            i = next((i for i, a in enumerate(rest) if not a.startswith("-")), None)
        if i is not None and (m := re.fullmatch(r"([A-Za-z0-9_.-]+)(==|@)(\d[\w.+-]*)", rest[i])):
            return skip + i, "pypi", m[1], m[2], m[3]
    return None


def pinned(server: dict) -> tuple[str, str, str] | None:
    """A stdio MCP server started by npx or uvx at a fixed version: (registry, package, version).
    One started without a version runs the newest each time, so there's nothing to update."""
    pin = _pin(server)
    return (pin[1], pin[2], pin[4]) if pin else None


def repinned(server: dict, version: str) -> dict:
    """The same server, pinned to another version (only its package's argument changes)."""
    i, _, pkg, sep, _ = _pin(server)
    args = list(server.get("args") or [])
    args[i] = f"{pkg}{sep}{version}"
    return {**server, "args": args}


def read_codex(text: str) -> list[dict]:
    """`codex mcp list --json`: each server as Claude Code's config would have it ({command, args} or
    {url}), whether it's on, and whether its sign-in is there."""
    try:
        got = json.loads(text or "[]")
    except ValueError:
        return []
    out = []
    for s in got if isinstance(got, list) else []:
        t = s.get("transport") if isinstance(s, dict) else None
        if not isinstance(t, dict) or not isinstance(s.get("name"), str):
            continue
        server = {"url": t.get("url")} if t.get("url") else {"command": t.get("command"), "args": t.get("args") or []}
        out.append({"name": s["name"], "server": server, "enabled": s.get("enabled") is not False,
                    "off_why": s.get("disabled_reason"), "auth": s.get("auth_status")})
    return out


def ours(server: dict) -> bool:
    """The board's own servers (`pointman mcp`, `pointman channel`, or `mb …` before it's moved) and an
    extension's (`pointman mcp --server x`):
    the node reports those itself, as itself and its extensions."""
    cmd = os.path.basename(str(server.get("command") or ""))
    args = [str(a) for a in server.get("args") or []]
    return cmd in ("pointman", "pointman-node", "mb", "mb-node") and args[:1] in (["mcp"], ["channel"])


def read_status(text: str) -> tuple[str, list[str], str | None]:
    """`claude mcp get`'s "Status:" line, as (state, needs, why)."""
    line = next((ln.split(":", 1)[1].strip() for ln in text.splitlines() if ln.strip().startswith("Status:")), "")
    words = line.lstrip("✔✓✗✘!⚠⏸ ").strip()
    low = line.lower()
    if not line:
        return "unknown", [], "Claude Code didn't say"
    if "auth" in low:
        return "failing", ["auth"], words
    if "pending approval" in low:
        return "unknown", [], "waiting to be approved in that folder"
    if line.startswith(("✔", "✓")) or low == "connected":
        return "ok", [], None
    return "failing", [], words


class Registry:
    """The newest version of a package, from npm, PyPI or Homebrew, kept a few hours."""

    def __init__(self, get: Callable[[str], dict | None] | None = None):
        self.get = get or _get_json
        self.kept: dict[tuple[str, str], tuple[float, str | None]] = {}

    def latest(self, where: str, name: str | None) -> str | None:
        url = {"npm": f"https://registry.npmjs.org/{name}/latest", "pypi": f"https://pypi.org/pypi/{name}/json",
               "cask": f"https://formulae.brew.sh/api/cask/{name}.json",
               "formula": f"https://formulae.brew.sh/api/formula/{name}.json"}.get(where)
        if not url or not name:
            return None
        kept = self.kept.get((where, name))
        if kept and time.monotonic() - kept[0] < LATEST_SECONDS:
            return kept[1]
        d = self.get(url) or {}
        v = {"npm": lambda: d.get("version"), "pypi": lambda: (d.get("info") or {}).get("version"),
             "cask": lambda: str(d.get("version") or "").split(",")[0],
             "formula": lambda: (d.get("versions") or {}).get("stable")}[where]()
        v = str(v) if v else None
        self.kept[(where, name)] = (time.monotonic(), v)
        return v


def _get_json(url: str) -> dict | None:
    try:
        r = httpx.get(url, timeout=15, follow_redirects=True)
        return r.json() if r.status_code == 200 else None
    except (httpx.HTTPError, ValueError):
        return None


def _run(argv: list[str], *, timeout: float = 30, cwd: Path | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(argv, capture_output=True, text=True, timeout=timeout, cwd=cwd,
                          stdin=subprocess.DEVNULL)


class Health:
    def __init__(self, cfg, client, *, ext_jobs, integrations, state_dir: Path,
                 folders: Callable[[], list[Path]], busy: Callable[[], str], restart_node: Callable[[], None],
                 finish: Callable[..., None], run: Callable[..., subprocess.CompletedProcess] = _run,
                 registry: Registry | None = None, claude_json: Path | None = None,
                 codex_config: Path | None = None, gemini_settings: Path | None = None,
                 missing_behaviors: Callable[[], dict[str, list[str]]] = dict,
                 renew_sessions: Callable[[], int] = lambda: 0):
        self.cfg, self.client = cfg, client
        self.ext_jobs, self.integrations = ext_jobs, integrations
        self.state_dir = Path(state_dir)
        self.folders, self.busy, self.restart_node = folders, busy, restart_node
        self._finish, self.run = finish, run
        self.registry = registry or Registry()
        self.claude_json = Path(claude_json or Path.home() / ".claude.json")
        self.codex_config = Path(codex_config or Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
                                 / "config.toml")
        self.gemini_settings = Path(gemini_settings or Path.home() / ".gemini/settings.json")
        self.missing_behaviors = missing_behaviors   # by handle: behaviours a wake asked for that aren't here
        self.renew_sessions = renew_sessions         # puts away open resident sessions, to resume on a new claude
        self.machine = cfg.name
        self.now = threading.Event()             # "check now" (a health.check job, or after a fix)
        self._lock = threading.Lock()            # one check at a time
        self._unheard = False                    # core said it doesn't take reports (yet)
        self.core_commit: str | None = None      # what core runs, from its answer to the last report
        self.keep_up_to_date = True              # every node does (James, 2255 [2902]), unless core turns it off
        self._tried_update: dict[str, float] = {}

    # ------------------------------------------------------------ checking

    def check(self) -> list[dict]:
        with self._lock:
            parts = [self.node_part()]
            for name in CLIENTS:
                try:
                    parts += self.client_parts(name)
                except (OSError, subprocess.SubprocessError) as e:
                    log.warning("health: checking %s failed: %s", name, e)
            parts += self.extension_parts()
            parts += self.behavior_parts()
            parts += self.mcp_parts()
            parts += self.rust_parts()
            return parts

    def _rusts(self, pid: str) -> bool:
        """An extension's part the Rust node reports (agent.toml's `moved`, MB-191): `extension/<id>…`."""
        bits = pid.split("/")
        return len(bits) >= 2 and bits[0] == "extension" and bool(bits[1]) and moved(self.cfg, bits[1])

    def rust_parts(self) -> list[dict]:
        """The Rust node's own parts (MB-50: itself, and herdr, which keeps the resident sessions), when
        it runs beside this node. Both have the machine's one token and core keeps one report per
        machine, so its parts go in this node's report: it answers `node.health` on its socket."""
        from . import wake
        if not wake.NODE_SOCKET.exists():
            return []
        try:
            got = wake.node_op("node.health", timeout=20)
        except (wake.NodeError, ValueError) as e:
            log.warning("health: the Rust node didn't say its parts: %s", e)
            return []
        out = []
        for p in got.get("parts") or []:
            if not isinstance(p, dict) or not (p.get("id") in RUST_PARTS or self._rusts(str(p.get("id")))):
                continue
            # an extension's own parts sit under it: its parent is `extension/<id>`
            parent = p.get("parent")
            ok_parent = parent == "node" or (isinstance(parent, str) and self._rusts(parent))
            got_part = part(p["id"], str(p.get("kind") or "node")[:24], name=_short(p.get("name"), 80),
                            parent=parent if ok_parent else None,
                            version=_short(p.get("version"), 40), latest=_short(p.get("latest"), 40),
                            state=p.get("state") if p.get("state") in STATES else "unknown",
                            needs=[n for n in p.get("needs") or [] if n in ACTIONS], why=_short(p.get("why"), 200),
                            person=str(p["for"])[:64] if isinstance(p.get("for"), str) and p["for"] else None,
                            want=_short(p.get("want"), 40))
            out.append(got_part)
        return out

    def node_part(self) -> dict:
        commit = node_commit()
        if not commit:
            return part("node", "node", name="node", why=f"can't tell which commit it runs ({__version__})")
        core = self.core_commit
        # one installed from core's package can't be ahead of core: a different commit is an older one
        if core and (core != commit if _FROM_CORE else behind(core, commit, _CHECKOUT)):
            return part("node", "node", name="node", version=commit, latest=core, needs=["update"],
                        why=f"core runs {core[:7]}, which this node's {commit[:7]} doesn't have")
        return part("node", "node", name="node", version=commit)

    def report(self) -> list[dict]:
        parts = self.check()
        try:
            got = self.client.report_health(self.machine, parts)
            self._unheard = False
            self.keep_up_to_date = not (isinstance(got, dict) and got.get("keep_up_to_date") is False)
            core = got.get("commit") if isinstance(got, dict) else None
            if isinstance(core, str) and COMMIT.fullmatch(core) and core != self.core_commit:
                # learnt only from the answer: say again at once, with the node judged against it
                self.core_commit = core
                parts = [self.node_part(), *parts[1:]]
                self.client.report_health(self.machine, parts)
        except ServerError as e:
            if "404" in str(e) or "405" in str(e):
                if not self._unheard:
                    log.info("health: core doesn't take health reports yet")
                self._unheard = True
            else:
                log.warning("health: report failed: %s", e)
        return parts

    def loop(self, stop: threading.Event) -> None:
        stop.wait(60)                            # let the extensions start first
        while not stop.is_set():
            try:
                if self.keep_current(self.report()):
                    self.report()                    # what it's like now
            except Exception:  # noqa: BLE001 - a bad check mustn't end the loop
                log.exception("health check failed")
            self.now.wait(EVERY)
            self.now.clear()

    def keep_current(self, parts: list[dict]) -> list[str]:
        """"Keep up to date" (MB-52): every node is (James, thread 2255 [2902]) unless core turns it off
        for one; with updates allowed here (`upkeep` in node-allow.toml), what's behind is updated
        without anyone asking, while no run, job or publishing is going: clients, extensions and pinned servers first, the node itself
        last, since that restarts it. A part whose update fails is left for a day. What it did."""
        if not self.keep_up_to_date or "update" not in upkeep_allowed() or self.busy():
            return []
        due = sorted((p for p in parts if "update" in p["needs"]), key=lambda p: p["id"] == "node")
        done = []
        for p in due:
            if time.time() - self._tried_update.get(p["id"], 0) < RETRY_UPDATE:
                continue
            if self.busy():
                break
            self._tried_update[p["id"]] = time.time()
            try:
                if p["id"] == "node":
                    self._update_node()          # doesn't come back: the node restarts onto it
                said, _ = self.fix(p["id"], "update", False, {})
            except _Finished:
                return done
            except (FixError, ExtensionError, ServerError) as e:
                log.warning("health: keeping %s up to date failed: %s", p["id"], e)
                continue
            self._tried_update.pop(p["id"], None)
            log.info("health: kept up to date: %s", said)
            done.append(said)
        return done

    def _update_node(self) -> None:
        if not os.environ.get("INVOCATION_ID") and os.environ.get("XPC_SERVICE_NAME", "0") in ("", "0"):
            raise FixError(f"{self.machine}'s node isn't run by launchd or systemd, so it wouldn't come back")
        try:
            commit = node_update.install(self.client)
        except node_update.UpdateError as e:
            raise FixError(str(e)) from None
        log.info("health: kept up to date: the node is updated to %s and restarting", (commit or "?")[:7])
        self._restart_rust_node()
        self.restart_node()
        raise _Finished()

    def _restart_rust_node(self) -> None:
        """After an update: the Rust node beside this one, when there is one, so it runs the `pointman-node`
        the update just put in place (it kept running the old one, deleted on disk, on nixos from 7 Oct;
        rtx-render, thread 2318 [5023]). Its runs carry on (run-keep). Before this node restarts itself."""
        argv = node_update.rust_service()
        if not argv:
            return
        try:
            r = self.run(argv, timeout=60)
        except (OSError, subprocess.TimeoutExpired) as e:
            log.warning("health: the Rust node didn't restart: %s", e)
            return
        if r.returncode != 0:
            log.warning("health: the Rust node didn't restart: %s", (r.stderr or r.stdout or "").strip()[-200:])

    def _cli(self, name: str) -> str:
        return find_claude() if name == "claude" else find_cli(name)

    def client_parts(self, name: str) -> list[dict]:
        path = self._cli(name)
        if not path or not Path(path).exists():
            return []
        how, pkg = installed_how(path)
        # an npm package's version is in its package.json, without starting it (Gemini takes ~30 s)
        version = npm_version(path, pkg) if how == "npm" else None
        why: list[str] = []
        if version is None:
            try:
                r = self.run([path, "--version"], timeout=30)
                m = VERSION.search(r.stdout or "")
                version = m[0] if m else None
            except subprocess.TimeoutExpired:
                why.append("didn't say its version in 30 s")
        latest = self.registry.latest("npm", CLIENTS[name]) if how in ("native", "other") \
            else self.registry.latest(how, pkg) if how != "nix" else None
        needs, state = [], "ok" if version else "unknown"
        if newer(latest, version):
            needs.append("update")
            why.append(f"{latest} is out")
        signed_in = self._signed_in(name, path)
        if signed_in is False:
            needs.append("auth")
            why.append(f"not signed in: run `{SIGN_IN[name]}` on {self.machine}")
        return [part(f"client/{name}", "client", name=name, version=version, latest=latest, state=state,
                     needs=needs, why="; ".join(why) or None)]

    def _signed_in(self, name: str, path: str) -> bool | None:
        try:
            if name == "claude":
                r = self.run([path, "auth", "status", "--json"], timeout=30)
                return bool(json.loads(r.stdout or "{}").get("loggedIn"))
            if name == "codex":
                return self.run([path, "login", "status"], timeout=30).returncode == 0
        except (OSError, subprocess.SubprocessError, ValueError):
            return None
        return None                              # gemini has no way to ask

    def _hosts(self) -> dict:
        return {**self.ext_jobs.hosts, **self.integrations.hosts}

    def extension_parts(self) -> list[dict]:
        hosts, out = self._hosts(), []
        guidance = set(installed(self.cfg.extensions_dir))    # no process: behavior_parts has them
        here = {e for e in wanted(self.cfg, self.state_dir) if not moved(self.cfg, e)}   # not the Rust node's
        for ext_id in sorted(set(hosts) | (here - {"resolve"} - guidance)):
            pid = f"extension/{ext_id}"
            host = hosts.get(ext_id)
            if host is None:
                out.append(part(pid, "extension", name=ext_id, state="failing", needs=["update"],
                                why=f"not installed on {self.machine}, or it can't start (the node's log says why)"))
                continue
            state = {"running": "ok", "starting": "ok", "failed": "failing", "off": "stopped"}.get(host.state, "unknown")
            version = host.manifest.extension.version
            # a newer version it moved to and gave up on, because it didn't start (MB-230)
            held = [f"{v} didn't start ({err}), so {version} goes on"
                    for v, err in sorted((failed_versions(self.state_dir).get(ext_id) or {}).items())
                    if version_key(v) > version_key(version)]
            out.append(part(pid, "extension", name=host.manifest.extension.name, version=version, state=state,
                            needs=["restart"] if state in ("failing", "stopped") else [],
                            why=host.error if state != "ok" else ("; ".join(held) or None),
                            want=requirements(self.state_dir).get(ext_id)))
            own = self.own_parts(ext_id, host)
            out += own + self.credential_parts(ext_id, host, {p["id"] for p in own})
        return out

    def credential_parts(self, ext_id: str, host, taken: set[str]) -> list[dict]:
        """What an extension needs from a person and doesn't have yet (its [[credentials]], MB-154): a
        `credential` part the apps draw as a form to fill in, until there are as many as it needs."""
        have = (getattr(self.ext_jobs, "have", {}) or {}).get(ext_id) or {}
        out = []
        for c in getattr(host.manifest, "credentials", None) or []:
            pid = f"extension/{ext_id}/{c.id}"
            if c.id not in have or have[c.id] >= c.needed or pid in taken:
                continue
            # named with its extension: in Needs you it stands alone (James, thread 2921 [3895])
            out.append(part(pid, "credential", name=f"{host.manifest.extension.name}: {c.title}",
                            parent=f"extension/{ext_id}", state="stopped",
                            needs=["auth"], why=f"No {c.title} yet: /{ext_id} add in any thread"))
        return out

    def behavior_parts(self) -> list[dict]:
        """Behaviours (thread 2484): each one installed here, and each one a wake asked for that this
        node hasn't got (not installed, or not allowed). Kind `behavior`, so the apps can offer them as
        switches on an agent (loupe, MB-95); ids stay `extension/<id>`."""
        have, ok, out = installed(self.cfg.extensions_dir), allowed(), []
        for ext_id, m in have.items():
            out.append(part(f"extension/{ext_id}", "behavior", name=m.extension.name, version=m.extension.version,
                            state="ok" if ext_id in ok else "stopped",
                            why=None if ext_id in ok else f"not in extensions in {allow_file()}, so wakes leave it out"))
        asked: dict[str, list[str]] = {}
        for handle, ids in sorted(self.missing_behaviors().items()):
            for ext_id in ids:
                asked.setdefault(ext_id, []).append(f"@{handle}")
        for ext_id, who in sorted(asked.items()):
            if ext_id not in have:
                out.append(part(f"extension/{ext_id}", "behavior", name=ext_id, state="failing", needs=["update"],
                                why=f"switched on for {', '.join(who)}, but not installed on {self.machine}"))
        return out

    def own_parts(self, ext_id: str, host) -> list[dict]:
        """What an extension reports under itself through `health.check` (a person's sign-in, an
        account): an extension without the method has none."""
        if host.state != "running":
            return []
        params = {"people": self.integrations.people(ext_id)} if ext_id in self.integrations.hosts else {}
        try:
            got = host.call("health.check", params, timeout=120, start_timeout=1)
        except ExtensionError as e:
            if "no method" not in str(e):
                log.warning("health: %s's check failed: %s", ext_id, e)
            return []
        out = []
        for p in (got if isinstance(got, list) else [])[:50]:
            if not isinstance(p, dict) or not OWN_PART.fullmatch(str(p.get("id") or "")):
                continue
            state = p.get("state") if p.get("state") in STATES else "unknown"
            needs = [n for n in p.get("needs") or [] if n in ACTIONS]
            person = p.get("for")
            out.append(part(f"extension/{ext_id}/{p['id']}", str(p.get("kind") or "item")[:24],
                            name=_short(p.get("name"), 80) or f"{host.manifest.extension.name} {p['id']}",
                            parent=f"extension/{ext_id}", version=_short(p.get("version"), 40),
                            latest=_short(p.get("latest"), 40), state=state, needs=needs,
                            why=_short(p.get("why"), 200),
                            person=str(person)[:64] if isinstance(person, str) and person else None))
        return out

    # ------------------------------------------------------------ MCP servers in Claude Code's config

    def servers(self) -> list[dict]:
        """The MCP servers this machine's agents start: user scope, and each agent folder's own
        (`claude mcp add --scope local`, kept in ~/.claude.json, or the folder's .mcp.json). The
        board's own servers aren't among them: the node reports itself and its extensions."""
        try:
            d = json.loads(self.claude_json.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return []
        user = d.get("mcpServers") or {}
        out = [{"id": f"mcp/{n}", "name": n, "server": s, "cwd": Path.home(), "file": "~/.claude.json",
                "scope": "user"} for n, s in user.items() if isinstance(s, dict) and not ours(s)]
        for folder in self._folders():
            key = str(folder.resolve())
            here: dict[str, tuple[dict, str]] = {}
            try:
                project = json.loads((folder / ".mcp.json").read_text(encoding="utf-8")).get("mcpServers") or {}
            except (OSError, ValueError):
                project = {}
            local = ((d.get("projects") or {}).get(key) or (d.get("projects") or {}).get(str(folder)) or {})
            for n, s in project.items():
                here[n] = (s, f"{_tilde(folder)}/.mcp.json")
            for n, s in (local.get("mcpServers") or {}).items():      # local wins over the project's
                here[n] = (s, "~/.claude.json")
            for n, (s, file) in here.items():
                if not isinstance(s, dict) or ours(s) or user.get(n) == s:
                    continue
                out.append({"id": f"mcp/{n}@{_tilde(folder)}", "name": n, "server": s, "cwd": folder, "file": file,
                            "scope": "project" if file.endswith(".mcp.json") else "local"})
        return out

    def _folders(self) -> list[Path]:
        """The agents' folders that are there, each once."""
        out, seen = [], set()
        for folder in self.folders():
            folder = Path(folder).expanduser()
            if folder.is_dir() and str(folder.resolve()) not in seen:
                seen.add(str(folder.resolve()))
                out.append(folder)
        return out

    def codex_servers(self) -> list[dict]:
        """Codex's MCP servers, as it reads its own config (`codex mcp list --json`), with whether each
        OAuth one is signed in: Codex keeps those sign-ins, so only it can say."""
        codex = find_cli("codex")
        if not codex or not Path(codex).exists():
            return []
        try:
            r = self.run([codex, "mcp", "list", "--json"], timeout=30, cwd=Path.home())
        except (OSError, subprocess.SubprocessError) as e:
            log.warning("health: listing codex's MCP servers failed: %s", e)
            return []
        return [{**s, "id": f"mcp/codex/{s['name']}", "client": "codex", "cwd": Path.home(),
                 "file": _tilde(self.codex_config), "path": self.codex_config}
                for s in read_codex(r.stdout if r.returncode == 0 else "") if not ours(s["server"])]

    def gemini_servers(self) -> list[dict]:
        """Gemini CLI's MCP servers: its user settings' and each agent folder's .gemini/settings.json.
        Only their config: Gemini can't say whether one is signed in without connecting to it."""
        out, user = [], {}
        for folder, path in [(None, self.gemini_settings)] + [(f, f / ".gemini/settings.json") for f in self._folders()]:
            try:
                got = json.loads(path.read_text(encoding="utf-8")).get("mcpServers") or {}
            except (OSError, ValueError, AttributeError):
                continue
            for n, s in got.items() if isinstance(got, dict) else ():
                if not isinstance(s, dict) or ours(s) or (folder is not None and user.get(n) == s):
                    continue
                if folder is None:
                    user[n] = s
                out.append({"id": f"mcp/gemini/{n}" + (f"@{_tilde(folder)}" if folder else ""), "name": n,
                            "server": s, "client": "gemini", "cwd": folder or Path.home(), "file": _tilde(path),
                            "path": path})
        return out

    def mcp_parts(self) -> list[dict]:
        out = []
        claude = find_claude()
        servers = self.servers()
        if servers and Path(claude).exists():
            with ThreadPoolExecutor(4) as pool:
                out += list(pool.map(lambda s: self._server_part(claude, s), servers))
        out += [self._codex_part(s) for s in self.codex_servers()]
        out += [self._config_part(s, "unknown", [], None) for s in self.gemini_servers()]
        out += self.connector_parts(claude)
        return out

    def connector_parts(self, claude: str | None) -> list[dict]:
        """The person's claude.ai connectors, as Claude Code lists them here (connectors.py): core then
        knows them when an agent asks for one, and the apps show one that needs connecting again."""
        from . import connectors

        got = connectors.states(claude if claude and Path(claude).exists() else None, run=self.run) or {}
        return [part(f"mcp/{name}", "mcp", name=name, state="ok" if ok else "failing", needs=[] if ok else ["auth"],
                     why=None if ok else "connect it again on claude.ai: Settings › Connectors")
                for name, ok in got.items()]

    def _codex_part(self, s: dict) -> dict:
        if not s["enabled"]:
            return self._config_part(s, "stopped", [], s["off_why"] or "turned off in Codex's config")
        if s["auth"] == "not_logged_in":
            return self._config_part(s, "failing", ["auth"],
                                     f"sign in on {self.machine}: run `codex mcp login {s['name']}`")
        # signed in (OAuth or a bearer token), or a stdio server Codex doesn't check without starting it
        return self._config_part(s, "ok" if s["auth"] in ("o_auth", "bearer_token") else "unknown", [], None)

    def _config_part(self, s: dict, state: str, needs: list[str], why: str | None) -> dict:
        """A Codex or Gemini server's part: what its client says, and whether its pinned version is behind."""
        version = latest = None
        if pin := pinned(s["server"]):
            where, pkg, version = pin
            latest = self.registry.latest(where, pkg)
            if newer(latest, version):
                needs = [*needs, "update"]
                why = "; ".join(x for x in (why, f"pinned to {pkg}@{version} in {s['file']}; {latest} is out") if x)
        title = {"codex": "Codex", "gemini": "Gemini"}[s["client"]]
        return part(s["id"], "mcp", name=f"{s['name']} ({title})", version=version, latest=latest, state=state,
                    needs=needs, why=why)

    def _server_part(self, claude: str, s: dict) -> dict:
        # Claude Code holds the sign-ins for its OAuth servers, so only it can say whether one is
        # signed in: `claude mcp get` checks one server the way a session would connect
        try:
            r = self.run([claude, "mcp", "get", s["name"]], timeout=90, cwd=s["cwd"])
            state, needs, why = read_status(r.stdout or "")
        except subprocess.TimeoutExpired:
            state, needs, why = "failing", [], "no answer in 90 s"
        except OSError as e:
            state, needs, why = "unknown", [], str(e)
        if "auth" in needs:
            from .mcp_move import served_by
            where = f" in {_tilde(s['cwd'])}" if s["cwd"] != Path.home() else ""
            eid = served_by(self.cfg.extensions_dir, s["server"]) if s.get("scope") != "project" else None
            why = (f"Claude Code's own entry isn't signed in: Sign in points it at the node's {eid}, signed in "
                   "from the apps") if eid else \
                f"sign in on {self.machine}: run /mcp in Claude Code{where} and pick {s['name']}"
        version = latest = None
        if pin := pinned(s["server"]):
            where, pkg, version = pin
            latest = self.registry.latest(where, pkg)
            if newer(latest, version):
                needs = [*needs, "update"]
                why = "; ".join(x for x in (why, f"pinned to {pkg}@{version} in {s['file']}; {latest} is out") if x)
        return part(s["id"], "mcp", name=s["name"], version=version, latest=latest, state=state, needs=needs,
                    why=why)

    # ------------------------------------------------------------ fixing

    def handle(self, req: dict) -> None:
        """A `health.check` or `health.fix` job, on its own thread (a fix can wait for the node to be idle)."""
        threading.Thread(target=self._handle, args=(req,), name=f"health-{req['id']}", daemon=True).start()

    def _handle(self, req: dict) -> None:
        if req["kind"] == "health.check":
            try:
                parts = self.report()
            except Exception as e:  # noqa: BLE001 - say why on the job
                log.exception("health check failed")
                self._finish(req, "failed", f"checking {self.machine} failed: {e}")
                return
            due = [p for p in parts if p["needs"]]
            self._finish(req, "done", f"{len(due)} of {len(parts)} parts on {self.machine} need something",
                         {"parts": parts})
            return
        p = req.get("params") or {}
        try:
            message, result = self.fix(str(p.get("part") or ""), str(p.get("action") or ""), bool(p.get("force")),
                                       req)
            self._finish(req, "done", message, result)
        except _Finished:
            return                               # the node is restarting; the job said so
        except (FixError, ExtensionError, ServerError) as e:
            self._finish(req, "failed", str(e))
        except Exception as e:  # noqa: BLE001 - say why on the job
            log.exception("health fix %s failed", req.get("id"))
            self._finish(req, "failed", f"couldn't fix it: {e}")
        if not (p.get("part") == "node" and p.get("action") == "restart"):
            self.now.set()                       # report what it's like now

    def fix(self, pid: str, action: str, force: bool, req: dict) -> tuple[str, dict | None]:
        if action not in ACTIONS:
            raise FixError(f"no action {action!r}: update, auth or restart")
        if action in ("update", "restart") and action not in upkeep_allowed():
            raise FixError(f"not allowed on {self.machine}: add \"{action}\" to upkeep in {allow_file()}")
        if pid == "node":
            return self._fix_node(action, force, req)
        if pid in RUST_PARTS or self._rusts(pid):   # the Rust node's: it knows how (node.fix on its socket)
            from . import wake
            try:
                got = wake.node_op("node.fix", part=pid, action=action, timeout=30)
            except wake.NodeError as e:
                raise FixError(str(e)) from None
            return _short(got.get("message"), 300) or f"{action} done for {pid}", None
        if pid.startswith("client/") and pid[7:] in CLIENTS:
            return self._fix_client(pid[7:], action)
        if pid.startswith("extension/"):
            ext_id, _, own = pid[10:].partition("/")
            return self._fix_extension(ext_id, own, action, force, req)
        if pid.startswith("mcp/"):
            return self._fix_server(pid, action, req)
        raise FixError(f"{self.machine} has no part {pid!r}")

    def _wait_idle(self, req: dict, force: bool) -> None:
        if force:
            return
        if not req.get("id"):                    # not a job (keeping up to date): no waiting, only skipping
            if busy := self.busy():
                raise FixError(f"{self.machine} is busy ({busy})")
            return
        end = time.monotonic() + 3600
        while busy := self.busy():
            if time.monotonic() > end:
                raise FixError(f"{self.machine} was still busy after an hour ({busy}); ask again with force")
            try:
                self.client.update_request(req["id"], message=f"waiting for {busy} to finish")
            except ServerError:
                pass
            time.sleep(15)

    def _fix_node(self, action: str, force: bool, req: dict) -> tuple[str, dict | None]:
        if action == "auth":
            raise FixError("the node has nothing to sign in to")
        if not os.environ.get("INVOCATION_ID") and os.environ.get("XPC_SERVICE_NAME", "0") in ("", "0"):
            raise FixError(f"{self.machine}'s node isn't run by launchd or systemd, so it wouldn't come back")
        self._wait_idle(req, force)
        said = f"{self.machine}'s node is restarting"
        if action == "update":                  # core's package over this node, then a restart onto it
            try:
                commit = node_update.install(self.client)
            except node_update.UpdateError as e:
                raise FixError(str(e)) from None
            said = f"{self.machine}'s node is updated{' to ' + commit[:7] if commit else ''} and restarting"
            self._restart_rust_node()
        # said before it goes: the job is done once the node is on its way back
        self._finish(req, "done", said)
        self.restart_node()
        raise _Finished()

    def _fix_client(self, name: str, action: str) -> tuple[str, dict | None]:
        path = self._cli(name)
        if not path or not Path(path).exists():
            raise FixError(f"{name} isn't installed on {self.machine}")
        if action == "auth":
            return f"Sign in on {self.machine}: run `{SIGN_IN[name]}` there", {"on_machine": self.machine}
        if action == "restart":
            if name == "claude" and (n := self.renew_sessions()):
                return f"{_sessions(n)} put away on {self.machine}: the next post resumes each", None
            raise FixError(f"{name} has nothing running to restart: each run starts its own, so an update "
                           "counts from the next run")
        how, pkg = installed_how(path)
        before = self.client_parts(name)[0]
        latest = before["latest"]
        brew, npm = find_cli("brew"), find_cli("npm")
        argv = {"cask": [brew, "upgrade", "--cask", pkg or ""], "formula": [brew, "upgrade", pkg or ""],
                "npm": [npm, "install", "-g", f"{pkg}@{latest or 'latest'}"],
                "native": [path, "update"]}.get(how)
        if not argv or not argv[0]:
            raise FixError(f"update {name} by hand on {self.machine}: it's "
                           + ("managed by nix" if how == "nix" else f"installed at {os.path.realpath(path)}"))
        r = self.run(argv, timeout=900)
        if r.returncode != 0:
            raise FixError(f"`{' '.join(argv[1:3])}` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        after = self.client_parts(name)[0]
        if after["version"] == before["version"]:
            return f"{name} stays at {after['version']}: nothing newer could be installed yet", None
        said = f"{name} {before['version']} → {after['version']} on {self.machine}"
        # resident sessions keep the Claude Code they started with: idle ones go, to resume on this one
        if name == "claude" and (n := self.renew_sessions()):
            said += f"; {_sessions(n)} put away, to resume on it"
        return said, {"version": after["version"]}

    def _fix_extension(self, ext_id: str, own: str, action: str, force: bool, req: dict) -> tuple[str, dict | None]:
        mcp = ext_id in self.integrations.hosts
        host = self._hosts().get(ext_id)
        if own:
            if not OWN_PART.fullmatch(own):
                raise FixError(f"no part {own!r} under {ext_id}")
            if host is None:
                raise FixError(f"{ext_id} isn't running on {self.machine}")
            form = next((c for c in getattr(host.manifest, "credentials", None) or [] if c.id == own), None)
            if form is not None:            # filled in in the apps, where it's sealed for the person's machines
                return f"Add a {form.title} in the apps: /{ext_id} add in any thread", {"form": f"{ext_id}/{own}"}
            asker = (req.get("params") or {}).get("person")
            if mcp and action == "auth":
                # core only lets a sign-in be asked for by its person; the node checks again, since the
                # link signs in whoever opens it as them
                if asker and asker != own:
                    raise FixError(f"only @{own} can sign in as @{own}")
                out = self.integrations.start_sign_in(ext_id, own, started_by=asker or req.get("created_by"))
                name = host.manifest.extension.name
                if out.get("url"):
                    return f"Open the link to sign in to {name} as @{own}", {"url": out["url"]}
                return f"@{own} is signed in to {name} already", {"signed_in": True}
            got = host.call("health.fix", {"part": own, "action": action, "force": force, "person": asker},
                            timeout=900)
            got = got if isinstance(got, dict) else {}
            result = {"url": got["url"]} if isinstance(got.get("url"), str) and got["url"].startswith("https://") else None
            return _short(got.get("message"), 300) or f"{action} done for {own}", result
        if action == "auth":
            raise FixError(f"sign-ins are per person: pick one under {ext_id}")
        if ext_id == "resolve":
            raise FixError("Resolve's extension restarts with the node")
        if action == "update":
            message = self.ext_jobs.install(ext_id, "")      # the newest from core, if this machine allows it
            if mcp:                              # an MCP server's runs beside the sessions' socket
                self.integrations.restart(ext_id)
                message = message.split(";")[0] + ", and it's running"
            return message, None
        if host is None:
            raise FixError(f"{ext_id} isn't installed on {self.machine}")
        if not mcp and self.ext_jobs.running_in(ext_id):
            self._wait_idle(req, force)
        (self.integrations if mcp else self.ext_jobs).restart(ext_id)
        return f"{host.manifest.extension.name} restarted on {self.machine}", None

    def _fix_server(self, pid: str, action: str, req: dict | None = None) -> tuple[str, dict | None]:
        client = pid.split("/")[1] if pid.startswith(("mcp/codex/", "mcp/gemini/")) else "claude"
        found = {"claude": self.servers, "codex": self.codex_servers, "gemini": self.gemini_servers}[client]()
        s = next((x for x in found if x["id"] == pid), None)
        if s is None:
            raise FixError(f"no MCP server {pid[4:]!r} in {CLIENT_NAMES[client]}'s config on {self.machine}")
        where = f" in {_tilde(s['cwd'])}" if s["cwd"] != Path.home() else ""
        if action == "auth":
            from . import mcp_move
            person = ((req or {}).get("params") or {}).get("person") or (req or {}).get("created_by")
            if mcp_move.movable(s["server"]) and person and s.get("scope") != "project":
                if eid := mcp_move.served_by(self.cfg.extensions_dir, s["server"]):
                    return self._point_at(s, client, eid, str(person), req or {})
                if mcp_move.through_node():
                    return self._move_behind(s, client, str(person), req or {})
            how = {"claude": f"run /mcp in Claude Code{where} and pick {s['name']}",
                   "codex": f"run `codex mcp login {s['name']}`",
                   "gemini": f"run /mcp auth {s['name']} in Gemini CLI{where}"}[client]
            return f"Sign in on {self.machine}: {how}", {"on_machine": self.machine}
        if action == "restart":
            raise FixError(f"nothing to restart: each session starts its own {s['name']}, so a fix counts from "
                           "the next session")
        pin = pinned(s["server"])
        if pin is None:
            raise FixError(f"{s['name']} isn't pinned to a version: each session starts the newest")
        reg, pkg, version = pin
        latest = self.registry.latest(reg, pkg)
        if not newer(latest, version):
            return f"{s['name']} stays at {pkg}@{version}: nothing newer is out", None
        server = repinned(s["server"], latest)
        {"claude": self._repin_claude, "codex": self._repin_codex, "gemini": self._repin_gemini}[client](s, server)
        return (f"{s['name']}: {pkg} {version} → {latest} in {s['file']}, from each session that starts now",
                {"version": latest})

    def _move_behind(self, s: dict, client: str, person: str, req: dict) -> tuple[str, dict | None]:
        """MB-49: the server moves behind the node (its own `mcp` extension, and the client's entry
        switched to `mb mcp --server`), then the person gets a sign-in link that works from the phone."""
        from . import mcp_move
        eid = mcp_move.move(s, extensions_dir=self.cfg.extensions_dir, state_dir=self.state_dir, run=self.run,
                            claude=find_claude())
        self.integrations.restart(eid)
        out = self.integrations.start_sign_in(eid, person, started_by=req.get("created_by"))
        said = (f"{s['name']} runs through {self.machine}'s node now ({CLIENT_NAMES[client]}'s sessions from their "
                f"next start; `pointman node remove {eid}` puts it back)")
        if out.get("url"):
            return f"{said}: open the link to sign in as @{person}", {"url": out["url"]}
        return f"{said}; @{person} is signed in already", {"signed_in": True}

    def _point_at(self, s: dict, client: str, eid: str, person: str, req: dict) -> tuple[str, dict | None]:
        """The node already serves this server as `eid` (Spacesheep): the client's entry points at it,
        so the person's sign-in from the apps covers the client's sessions too (thread 1018 [3579])."""
        from . import mcp_move
        if eid not in (getattr(self.integrations, "hosts", None) or {}):
            raise FixError(f"{eid} isn't running on {self.machine}'s node: `pointman node restart`, then try again")
        mcp_move.point_at(s, eid, state_dir=self.state_dir, run=self.run, claude=find_claude())
        out = self.integrations.start_sign_in(eid, person, started_by=req.get("created_by"))
        said = (f"{s['name']} in {CLIENT_NAMES[client]} goes through {self.machine}'s {eid} extension now (from each "
                f"session that starts now; `pointman remove {eid}` puts the old entry back)")
        if out.get("url"):
            return f"{said}: open the link to sign in as @{person}", {"url": out["url"]}
        return f"{said}; @{person} is signed in already", {"signed_in": True}

    def _repin_claude(self, s: dict, server: dict) -> None:
        # through Claude Code itself: every session rewrites ~/.claude.json, so only Claude Code's own
        # writer is safe to change it with. Removed, then added back with the new version
        claude, scope = find_claude(), s.get("scope", "user")
        r = self.run([claude, "mcp", "remove", s["name"], "-s", scope], timeout=60, cwd=s["cwd"])
        if r.returncode != 0:
            raise FixError(f"`claude mcp remove` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        r = self.run([claude, "mcp", "add-json", s["name"], json.dumps(server), "-s", scope], timeout=60, cwd=s["cwd"])
        if r.returncode != 0:
            self.run([claude, "mcp", "add-json", s["name"], json.dumps(s["server"]), "-s", scope], timeout=60,
                     cwd=s["cwd"])                        # as it was
            raise FixError(f"`claude mcp add-json` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")

    def _repin_codex(self, s: dict, server: dict) -> None:
        import tomlkit
        from tomlkit.exceptions import TOMLKitError
        path = self.codex_config
        try:
            doc = tomlkit.parse(path.read_text(encoding="utf-8"))
            table = doc["mcp_servers"][s["name"]]
            if [str(a) for a in table.get("args") or []] != [str(a) for a in s["server"].get("args") or []]:
                raise KeyError(s["name"])
        except (OSError, KeyError, TypeError, TOMLKitError):
            raise FixError(f"{s['name']} isn't set in {_tilde(path)} as Codex lists it: change its version "
                           "by hand") from None
        table["args"] = server["args"]
        _write(path, tomlkit.dumps(doc))

    def _repin_gemini(self, s: dict, server: dict) -> None:
        path = s["path"]
        try:
            doc = json.loads(path.read_text(encoding="utf-8"))
            if doc["mcpServers"][s["name"]] != s["server"]:
                raise KeyError(s["name"])
        except (OSError, ValueError, KeyError, TypeError):
            raise FixError(f"{s['name']} changed in {s['file']} since it was read: check again") from None
        doc["mcpServers"][s["name"]] = server
        _write(path, json.dumps(doc, indent=2) + "\n")


class _Finished(FixError):
    """The job was answered already (the node is restarting)."""


CLIENT_NAMES = {"claude": "Claude Code", "codex": "Codex", "gemini": "Gemini CLI"}


def _write(path: Path, text: str) -> None:
    """Replace a config file in one step, keeping its permissions."""
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text(text, encoding="utf-8")
    try:
        os.chmod(tmp, path.stat().st_mode & 0o777)
    except OSError:
        pass
    os.replace(tmp, path)


def _sessions(n: int) -> str:
    return f"{n} open session{'s' if n != 1 else ''}"


def _short(v, n: int) -> str | None:
    return str(v)[:n] if isinstance(v, (str, int, float)) and str(v) else None


def _tilde(p: Path) -> str:
    try:
        return "~/" + str(Path(p).relative_to(Path.home()))
    except ValueError:
        return str(p)
