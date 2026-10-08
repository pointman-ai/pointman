"""Extensions on the Python node, behind a switch (agent.toml `extensions = ["resolve", "blender"]`).

- ResolveViaExtension: the Resolve extension (extensions/resolve) answers ResolveBridge's calls from
  its own process, so the daemon's Resolve thread, requests, publishing and markers work exactly as
  before while the bridge moves out of the node.
- NodeExtensions: any other extension's command kinds (blender.render…) come in as the board's
  requests; each runs in its extension and what it makes is published where the request asked.

docs/dev/extensions.md.
"""

from __future__ import annotations

import hashlib
import io
import json
import logging
import os
import platform
import re
import shutil
import sys
import tarfile
import threading
import time
import tomllib
import zipfile
from collections.abc import Callable
from pathlib import Path

from PIL import Image

from ..env import env
from ..extensions.host import ExtensionError, ExtensionHost, Output, find, versions
from ..extensions.manifest import VERSION, Manifest, ManifestError, in_range, load
from . import media, pages, sequences, vault
from .client import ServerError
from .config import AgentConfig, moved, reread_moved
from .resolve import ResolveUnavailable

log = logging.getLogger(__name__)


class ResolveViaExtension:
    """ResolveBridge's interface, answered by the Resolve extension's process."""

    def __init__(self, cfg: AgentConfig, state_dir: Path, *, env: dict[str, str] | None = None):
        self.host = ExtensionHost(find(Path(cfg.extensions_dir), "resolve"), node=cfg.name, machine=cfg.name,
                                  state_dir=state_dir, env=env,
                                  settings={"auto_render_idle_minutes": cfg.auto_render_idle_minutes})

    def _run(self, kind: str, params: dict, work: Path, **kw):
        self.host.start()
        try:
            return self.host.run(kind, {k: v for k, v in params.items() if v is not None}, work=work, **kw)
        except ExtensionError as e:
            if e.retry:
                raise ResolveUnavailable(str(e)) from None
            raise RuntimeError(str(e)) from None

    def status(self) -> dict:
        self.host.start()
        if self.host.state != "running":
            why = f": {self.host.error}" if self.host.error else ""
            return {"connected": False, "reason": f"the Resolve extension is {self.host.state}{why}"}
        return dict(self.host.events.get("resolve.status") or {"connected": False, "reason": "not checked yet"})

    def signature(self) -> tuple[str, str, str] | None:
        st = self.status()
        tl = st.get("timeline") or {}
        if not st.get("connected") or not tl.get("digest"):
            return None
        return st["project"], tl["name"], tl["digest"]

    def render(self, work: Path, *, timeline: str | None = None, height: int = 720,
               progress: Callable[[float], None] = lambda p: None,
               cancelled: Callable[[], bool] = lambda: False) -> tuple[Path, dict]:
        res = self._run("resolve.render", {"timeline": timeline, "height": height}, work,
                        progress=lambda f, stage, detail: progress(f or 0.0), cancelled=cancelled)
        out = res.main("video")
        return out.path, out.meta["timeline"]

    def still(self, work: Path) -> tuple[Path, dict]:
        out = self._run("resolve.still", {}, work).main("image")
        return out.path, out.meta

    def apply_note(self, note: dict, project_name: str, timeline_name: str) -> dict | None:
        return self._run("resolve.marker", {"note": note, "project": project_name, "timeline": timeline_name},
                         self.host.work_dir).result

    def close(self) -> None:
        self.host.stop()


PLATFORM = {"darwin": "macos", "linux": "linux", "win32": "windows"}.get(sys.platform, sys.platform)
ARCH = {"aarch64": "arm64", "amd64": "x86_64"}.get(platform.machine().lower(), platform.machine().lower())
BUILD = f"{PLATFORM}-{ARCH}"             # which build of a compiled extension runs here: macos-arm64…
JOIN = "render.join"                     # core's (server/splits.py): a split render's parts, joined
SPLITTABLE = {"blender.render"}          # kinds core may split across machines; a node with one also joins
ASSET = re.compile(r"^(?:pointman|messageboard|dailies)://asset/(\d+)(?:\?(\S*))?$")


def allow_file() -> Path:
    """The node's own allowlist, never core's: node-allow.toml, the file the Rust node reads for
    wakes. Its `extensions` are the ids core may install here (shipwright, thread 1832 [1880])."""
    return Path(env("NODE_ALLOW") or "~/.config/message-board/node-allow.toml").expanduser()


def allowed() -> list[str]:
    """The extensions core may install on this machine. Read for every install, so an edit counts
    at once; a missing, unreadable or empty list allows none."""
    try:
        ids = tomllib.loads(allow_file().read_text(encoding="utf-8")).get("extensions")
    except (OSError, ValueError):
        return []
    return [e for e in ids if isinstance(e, str)] if isinstance(ids, list) else []


def upkeep_allowed() -> list[str]:
    """The fixes others may ask of this machine (node health, thread 2255): `upkeep = ["update",
    "restart"]` in the same file. A sign-in needs no entry: it only makes a link for its own person."""
    try:
        acts = tomllib.loads(allow_file().read_text(encoding="utf-8")).get("upkeep")
    except (OSError, ValueError):
        return []
    return [a for a in acts if isinstance(a, str)] if isinstance(acts, list) else []


def allow(ext_id: str) -> bool:
    """Add an id to the allowlist's `extensions`, keeping the rest of the file as it was. Only `pointman
    node add` calls this, run by the machine's owner on the machine: core and the apps never can. False
    if it was there already."""
    import tomlkit

    path = allow_file()
    doc = tomlkit.parse(path.read_text(encoding="utf-8")) if path.exists() else tomlkit.document()
    ids = doc.get("extensions")
    if ids is not None and not isinstance(ids, list):
        raise ExtensionError(f"extensions in {path} isn't a list")
    if ids is not None and ext_id in ids:
        return False
    if ids is None:
        doc["extensions"] = [ext_id]
    else:
        ids.append(ext_id)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(tomlkit.dumps(doc), encoding="utf-8")
    return True


EXT_ID = r"[a-z][a-z0-9_]{1,31}"
START_WAIT = 30.0           # seconds a new version gets to start beside the old one before it's given up


class NotInCatalogue(ExtensionError):
    """Core has no package for it (a 404): it isn't in core's catalogue, or not for this caller."""


def from_core(http, ext_id: str, extensions_dir: str | Path, state_dir: Path,
              version: str | None = None) -> tuple[Manifest, Path]:
    """The one way an extension is installed or upgraded on a node (MB-230): core's package (its newest,
    or `version`), fetched with the node's token (`http`, an httpx client on core), its hash checked, and
    unpacked into <extensions_dir>/<id>/<version>, beside any version already there, which goes on
    running until the node has started this one (NodeExtensions.follow). Used by `pointman add|upgrade`
    and the apps' install. Nothing is allowed or turned on here. A version that didn't start here before
    is tried again: installing it is asking for that."""
    if not re.fullmatch(EXT_ID, ext_id):
        raise ExtensionError(f"no extension {ext_id!r}")
    if version is not None and not re.fullmatch(VERSION, version):
        raise ExtensionError(f"{version!r} isn't a version")
    r = http.get(f"/v1/extensions/{ext_id}/package?platform={BUILD}" + (f"&version={version}" if version else ""),
                 timeout=120)
    if r.status_code == 404 and "platforms" in _error(r):       # compiled, and no build for this machine
        raise ExtensionError(_error(r).get("message") or f"{ext_id} has no build for {BUILD}")
    if r.status_code == 404:
        raise NotInCatalogue(f"{ext_id}{' ' + version if version else ''} isn't in core's catalogue")
    if r.status_code != 200:
        raise ExtensionError(f"core didn't give the package: {r.status_code} {r.text[:200]}")
    if hashlib.sha256(r.content).hexdigest() != r.headers.get("x-mb-sha256"):
        raise ExtensionError("the package doesn't match its hash; not installed")
    asked, version = version, r.headers.get("x-mb-version") or ""
    if not re.fullmatch(VERSION, version):          # it names a folder: never a path
        raise ExtensionError(f"core gave a version that isn't one: {version!r}")
    if asked and version != asked:
        raise ExtensionError(f"core gave {ext_id} {version}, not {asked}")
    base = Path(extensions_dir).expanduser() / ext_id
    dest, tmp = base / version, base / f".{version}.partial"
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    try:
        with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
            # no paths outside it, no links, no devices; a compiled one's executables stay executable
            tar.extractall(tmp, filter="data")
        got = load(tmp)
        if got.extension.id != ext_id:
            raise ExtensionError(f"the package is {got.extension.id}, not {ext_id}")
        if got.extension.version != version:
            raise ExtensionError(f"the package is {ext_id} {got.extension.version}, not {version}")
        if got.binary and not os.access(tmp / got.run.command[0], os.X_OK):
            raise ExtensionError(f"{ext_id} {version}'s {got.run.command[0]} isn't there to run; not installed")
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    shutil.rmtree(dest, ignore_errors=True)
    tmp.rename(dest)
    _clear_failed(state_dir, ext_id, version)
    return got, dest


def _error(r) -> dict:
    """Core's {"error": {...}} in an answer, or {}."""
    try:
        got = r.json().get("error")
    except (ValueError, AttributeError):
        return {}
    return got if isinstance(got, dict) else {}


# ---------------------------------------------------------------- the versions each is kept to (uv's)

def requirements(state_dir: Path) -> dict[str, str]:
    """The versions each extension is kept to here, as `pointman add rota==0.3.0` (or `rota>=0.4,<1`)
    set them, like uv tool's receipts (James, thread 2255 [3342]): {id: range}. One without takes core's
    newest. `upgrade` moves within the range; `add` again with another replaces it."""
    try:
        got = json.loads((Path(state_dir) / "extensions" / "requirements.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return {k: v for k, v in got.items() if isinstance(v, str) and v} if isinstance(got, dict) else {}


def set_requirement(state_dir: Path, ext_id: str, want: str | None) -> None:
    """Keep an extension to a range from now on (None or "": any version, the newest)."""
    if want:
        in_range("0.0.0", want)                       # ManifestError when it isn't a range
    got = {k: v for k, v in requirements(state_dir).items() if k != ext_id}
    if want:
        got[ext_id] = want
    path = Path(state_dir) / "extensions" / "requirements.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(got, sort_keys=True), encoding="utf-8")
    tmp.replace(path)


def outside(extensions_dir: str | Path, state_dir: Path, ext_id: str) -> dict[str, str]:
    """The versions installed here that the node doesn't run: those that didn't start (MB-230), and
    those outside its range, each with why: `find`'s skip."""
    skip = dict(failed_versions(state_dir).get(ext_id) or {})
    want = requirements(state_dir).get(ext_id)
    if want:
        for v in versions(Path(extensions_dir), ext_id):
            if v not in skip and not _in(v, want):
                skip[v] = f"outside {want}"
    return skip


def _in(version: str, want: str) -> bool:
    try:
        return in_range(version, want)
    except (ManifestError, ValueError):
        return True


def resolve(http, ext_id: str, want: str | None) -> str | None:
    """The version to fetch for a range: the newest core has in it (GET …/versions), or None for core's
    newest when there's no range. NotInCatalogue when core has none of it, ExtensionError when none of
    its versions is in the range."""
    if not want:
        return None
    in_range("0.0.0", want)                           # ManifestError when it isn't a range
    r = http.get(f"/v1/extensions/{ext_id}/versions", timeout=30)
    if r.status_code == 404:
        raise NotInCatalogue(f"{ext_id} isn't in core's catalogue")
    if r.status_code != 200:
        raise ExtensionError(f"core didn't say {ext_id}'s versions: {r.status_code} {r.text[:200]}")
    have = [v for v in r.json().get("versions") or [] if isinstance(v, str) and re.fullmatch(VERSION, v)]
    pick = next((v for v in have if _in(v, want)), None)
    if pick is None:
        raise ExtensionError(f"core has no {ext_id} {want}: it has {', '.join(have) or 'none'}")
    return pick


def when_it_runs(got: Manifest, *, upgrade: bool = False) -> str:
    """When what was just installed takes effect, by its kind (as the apps' install says it)."""
    if got.extension.id == "resolve":
        return "it takes over from the built-in bridge when the node next starts (`pointman node restart`)"
    if got.mcp is not None:
        return "it starts when the node next starts (`pointman node restart`)"
    if got.behavior is not None:
        return "wakes add it for the agents it's switched on for: behaviors in wake.toml, or the apps"
    if upgrade:
        return "the node starts it within 10 s, and stops the old version once it's running"
    return "the node starts it within 10 s (`pointman nodes` says when it's running)"


def add_local(folder: Path, cfg: AgentConfig, state_dir: Path) -> str:
    """`pointman node add <folder>`, for development: the owner adds an extension they have (a clone,
    say) on this machine (thread 2484 [2512]). Its manifest is checked, the folder is copied to
    <extensions_dir>/<id>/<version>, the id goes on the allowlist, and it's turned on. Nothing is
    fetched."""
    folder = Path(folder).expanduser().resolve()
    got = load(folder)                                # ManifestError when it doesn't check
    ext_id, version = got.extension.id, got.extension.version
    if got.binary and not os.access(folder / got.run.command[0], os.X_OK):
        raise ExtensionError(f"{folder} has no {got.run.command[0]} to run: build it, and put the binary there")
    base = Path(cfg.extensions_dir).expanduser() / ext_id
    dest, tmp = base / version, base / f".{version}.partial"
    if dest.resolve() == folder:
        raise ExtensionError(f"{folder} is already where {ext_id} {version} is installed")
    shutil.rmtree(tmp, ignore_errors=True)
    base.mkdir(parents=True, exist_ok=True)
    shutil.copytree(folder, tmp, ignore=shutil.ignore_patterns(".git", "__pycache__", ".venv"))
    shutil.rmtree(dest, ignore_errors=True)
    tmp.rename(dest)
    _clear_failed(state_dir, ext_id, version)
    return added(got, dest, cfg, state_dir)


def added(got: Manifest, dest: Path, cfg: AgentConfig, state_dir: Path) -> str:
    """Allow what was just installed here and turn it on (the owner at the machine), and say so."""
    ext_id, base = got.extension.id, dest.parent
    allowed_now = allow(ext_id)
    _turn(state_dir, ext_id, True)
    lines = [f"{got.extension.name} {got.extension.version} added on {cfg.name}, in {dest}"]
    if allowed_now:
        lines.append(f"{ext_id} is now in extensions in {allow_file()}")
    if (base / "extension.toml").exists():
        lines.append(f"a development copy at {base} is used instead")
    lines.append(when_it_runs(got))
    return "\n".join(lines)


def disallow(ext_id: str) -> bool:
    """Take an id off the allowlist's `extensions`, keeping the rest of the file (`mb node remove`, the
    owner at the machine). False if it wasn't there."""
    import tomlkit

    path = allow_file()
    if not path.exists():
        return False
    doc = tomlkit.parse(path.read_text(encoding="utf-8"))
    ids = doc.get("extensions")
    if not isinstance(ids, list) or ext_id not in ids:
        return False
    ids.remove(ext_id)
    path.write_text(tomlkit.dumps(doc), encoding="utf-8")
    return True


def remove_local(ext_id: str, cfg: AgentConfig, state_dir: Path) -> str:
    """`mb node remove <id>`: turned off (the node stops it within 10 s) and off the allowlist, so
    neither the owner's copy nor core's package runs here until it's added again. Its files stay, for
    a quick add back."""
    was_on = ext_id in wanted(cfg, state_dir)
    _turn(state_dir, ext_id, False)
    was_allowed = disallow(ext_id)
    if not (was_on or was_allowed):
        return f"{ext_id} isn't on {cfg.name}'s node"
    if ext_id in getattr(cfg, "extensions", []):
        return (f"{ext_id} is off and no longer allowed on {cfg.name}. agent.toml's extensions still names it: "
                "take it out there too, then `pointman node restart`")
    return f"{ext_id} is off and no longer allowed on {cfg.name}: the node stops it within 10 s"


def installed_list(cfg: AgentConfig, state_dir: Path) -> list[dict]:
    """`pointman node list`: what's in the extensions folder, each {id, version, kind, on, allowed, dev,
    failed, want}; kind is behavior, mcp, process or service. `version` is the one the node runs: the
    newest within its range (`want`) that didn't fail to start here, or the development copy (`dev`);
    `failed` is {version: why} for those it gave up on."""
    base = Path(cfg.extensions_dir).expanduser()
    on, ok, failed, out = set(wanted(cfg, state_dir)), set(allowed()), failed_versions(state_dir), []
    want = requirements(state_dir)
    for d in sorted(base.glob("*")) if base.is_dir() else []:
        if not d.is_dir() or d.name.startswith("."):
            continue
        dev, bad = (d / "extension.toml").exists(), failed.get(d.name) or {}
        try:
            m = load(find(base, d.name, skip=outside(base, state_dir, d.name)))
        except Exception:  # noqa: BLE001 - a broken copy is listed, not fatal
            out.append({"id": d.name, "version": "?", "kind": "broken", "on": False, "allowed": d.name in ok,
                        "dev": dev, "failed": bad, "want": want.get(d.name)})
            continue
        kind = "behavior" if m.behavior is not None else "mcp" if m.mcp is not None else \
            "process" if m.run is not None else "service"
        out.append({"id": m.extension.id, "version": m.extension.version, "kind": kind,
                    "on": m.extension.id in on, "allowed": m.extension.id in ok, "dev": dev, "failed": bad,
                    "want": want.get(m.extension.id)})
    return out


def failed_versions(state_dir: Path) -> dict[str, dict[str, str]]:
    """The versions that didn't start here when the node moved to them, each with why: {id: {version:
    why}} (extensions/failed.json). The node runs the newest version not in it, so a bad release isn't
    tried again; installing that version again (`pointman node upgrade`) clears it."""
    try:
        got = json.loads((Path(state_dir) / "extensions" / "failed.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return got if isinstance(got, dict) else {}


def _write_failed(state_dir: Path, failed: dict) -> None:
    path = Path(state_dir) / "extensions" / "failed.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps({k: v for k, v in failed.items() if v}), encoding="utf-8")
    tmp.replace(path)


def _mark_failed(state_dir: Path, ext_id: str, version: str, why: str) -> None:
    failed = failed_versions(state_dir)
    failed.setdefault(ext_id, {})[version] = why[:300]
    _write_failed(state_dir, failed)


def _clear_failed(state_dir: Path, ext_id: str, version: str) -> None:
    failed = failed_versions(state_dir)
    if version in (failed.get(ext_id) or {}):
        failed[ext_id].pop(version)
        _write_failed(state_dir, failed)


def wanted(cfg: AgentConfig, state_dir: Path) -> list[str]:
    """The extensions this node runs: agent.toml's `extensions`, plus those added from the apps
    that are still on the allowlist, less those turned off there (kept in the node's state,
    extensions/enabled.json)."""
    turned = _turned(state_dir)
    out = [e for e in cfg.extensions if e not in turned.get("off", [])]
    ok = allowed()
    return out + [e for e in turned.get("on", []) if e not in out and e in ok]


def runs_here(cfg: AgentConfig, state_dir: Path) -> list[str]:
    """Those of them this node starts: not the ones the Rust node runs now (agent.toml's `moved`)."""
    return [e for e in wanted(cfg, state_dir) if not moved(cfg, e)]


def _turned(state_dir: Path) -> dict:
    try:
        return json.loads((Path(state_dir) / "extensions" / "enabled.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def _turn(state_dir: Path, ext_id: str, on: bool) -> None:
    turned = _turned(state_dir)
    add, drop = ("on", "off") if on else ("off", "on")
    turned[add] = sorted(set(turned.get(add, [])) | {ext_id})
    turned[drop] = [e for e in turned.get(drop, []) if e != ext_id]
    path = Path(state_dir) / "extensions" / "enabled.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(turned), encoding="utf-8")
    tmp.replace(path)


def _ready(host: ExtensionHost, timeout: float) -> bool:
    """Whether it's running within `timeout`: False as soon as it fails once (exits, or doesn't answer
    initialize), not after every retry."""
    end = time.monotonic() + timeout
    while not host.wait_ready(0.2):
        if host.error is not None or time.monotonic() > end:
            return False
    return True


class NodeExtensions:
    """The node's extensions other than Resolve (`extensions = ["blender"]`, or added from the apps):
    the node takes their command kinds from the board's requests (blender.render, from the phone or
    an agent's tool), runs each in its extension, reports progress on the request, and publishes
    what it made. It also installs and removes extensions when an owner asks from the apps
    (extension.install, extension.remove), and says which ones this machine could add."""

    def __init__(self, cfg: AgentConfig, state_dir: Path, client, publisher, *, finish, cancelled,
                 env: dict[str, str] | None = None, roots: Callable[[], list[Path]] | None = None,
                 key: Callable[[], object | None] = lambda: None):
        self.cfg, self.client, self.publisher = cfg, client, publisher
        self._key = key                             # this machine's key for vault secrets, once it has one
        self.state_dir, self.env = Path(state_dir), env
        # where extensions may read and write: the dailies folder, plus what the daemon gives (its
        # agents' project folders, read when each extension starts)
        self._roots = roots or (lambda: [])
        self._finish, self._cancelled = finish, cancelled
        self.hosts: dict[str, ExtensionHost] = {}
        self.running: dict[int, str] = {}           # request id -> its kind, while it runs
        self._detect: tuple[float, dict] = (0.0, {})
        self._started = False
        self._tried: dict[str, Path] = {}           # the version of each it last tried, so follow() tries once
        self._moving = threading.Lock()             # held while one moves to another version (follow, install)
        self.have: dict[str, dict[str, int]] = {}   # each extension's credentials this machine holds (MB-154)
        for ext_id in runs_here(cfg, state_dir):
            if ext_id == "resolve":                 # Resolve's goes through the daemon's Resolve thread
                continue
            self._add(ext_id)

    def _root(self, ext_id: str) -> Path:
        """The folder it runs from: the newest installed version within its range that hasn't failed to
        start here."""
        return find(Path(self.cfg.extensions_dir), ext_id, skip=outside(self.cfg.extensions_dir, self.state_dir, ext_id))

    def _make(self, ext_id: str) -> ExtensionHost | None:
        try:
            root = self._root(ext_id)
            self._tried[ext_id] = root
            host = ExtensionHost(root, node=self.cfg.name, machine=self.cfg.name, state_dir=self.state_dir,
                                 env=self.env, roots=[self.cfg.root, *self._roots()],
                                 settings=dict(self.cfg.extension_settings.get(ext_id) or {}),
                                 secrets=self._open_secret, secret_names=self._secret_names)
        except (ExtensionError, ValueError) as e:      # not installed, or a bad manifest
            log.warning("extension %s can't start: %s", ext_id, e)
            return None
        if host.manifest.mcp is not None:           # an MCP server's (spacesheep) is integrations.py's
            return None
        if host.manifest.behavior is not None:      # guidance, no process: wakes add it (behaviors.py)
            return None
        return host

    def _add(self, ext_id: str) -> ExtensionHost | None:
        host = self._make(ext_id)
        if host is not None:
            self.hosts[ext_id] = host
            if self._started:
                host.start()
        return host

    def _open_secret(self, name: str) -> str:
        """A vault item this machine holds a seal for, opened with its key (the host has checked the
        extension's permissions first, and logs the use)."""
        key = self._key()
        if key is None:
            raise ExtensionError(f"{self.cfg.name}'s key for secrets isn't set up yet (approve it in Settings › Machines)")
        got = self.client.vault_item(name, self.cfg.name)
        if got is None:
            raise ExtensionError(f"{self.cfg.name} has no seal of {name}: store it in the vault, for this machine")
        if not isinstance(got.get("secret"), int):      # the seal is bound to the version it was made for
            raise ExtensionError(f"core didn't say which version of {name} its seal is for")
        return vault.unseal(got["sealed"], key, got["secret"]).decode()

    def _secret_names(self, prefix: str) -> list[str]:
        if not re.fullmatch(r"[a-z][a-z0-9_]{1,31}\.", prefix):     # core lists only an extension's own items
            raise ExtensionError('secret.list takes an extension\'s prefix, like "rota."')
        return self.client.vault_names(prefix, self.cfg.name)

    def follow(self) -> list[str]:
        """Keep up with what's installed and turned on, without a restart (MB-105): one added since the
        node started (`pointman node add` puts it in and turns it on) starts, one turned off stops, and
        one whose newest installed version changed (`pointman node upgrade`) moves to it: the new version
        starts beside the old, which stops only once the new one is running (MB-230). A version that
        doesn't start is stopped, the old one goes on, and it's marked so it isn't tried again. One
        added to agent.toml's `moved` since stops here, for the Rust node runs it now. Each
        version is tried once, so a behaviour or one that can't start isn't tried every time. Returns
        what it did."""
        if not self._moving.acquire(blocking=False):    # an install from the apps is moving one now
            return []
        try:
            return self._follow()
        finally:
            self._moving.release()

    def _follow(self) -> list[str]:
        if reread_moved(self.cfg):              # one moved to the Rust node since: it stops here below
            log.info("extensions: agent.toml's moved is now %s", self.cfg.moved)
        want = [e for e in runs_here(self.cfg, self.state_dir) if e != "resolve"]
        hosts, done = dict(self.hosts), []        # swapped in whole: other threads read self.hosts
        for ext_id in [e for e in hosts if e not in want]:
            hosts.pop(ext_id).stop()
            self._tried.pop(ext_id, None)       # stopped, not broken: wanted again, it starts again
            done.append(f"stopped {ext_id}")
        self.hosts = dict(hosts)
        for ext_id in want:
            try:
                root = self._root(ext_id)
            except ExtensionError:
                continue
            old = hosts.get(ext_id)
            if (old is not None and old.root == root) or (old is None and self._tried.get(ext_id) == root):
                continue
            new = self._make(ext_id)
            if new is None:
                continue
            version = new.manifest.extension.version
            if old is None or not self._started:
                if old is not None:
                    old.stop()
                hosts[ext_id] = new
                self.hosts = dict(hosts)
                if self._started:
                    new.start()
                done.append(f"{'restarted' if old else 'started'} {ext_id} {version}")
                continue
            was = old.manifest.extension.version
            why = self._move(ext_id, old, new)
            if why is None:
                hosts[ext_id] = new
                done.append(f"{ext_id} {was} → {version}")
            else:
                done.append(f"kept {ext_id} {was}: {version} didn't start ({why})")
        self.hosts = hosts
        return done

    def _move(self, ext_id: str, old: ExtensionHost, new: ExtensionHost) -> str | None:
        """Start `new` beside `old`, and once it's running, put it in old's place and stop old. None when
        it did; else why not: new is stopped, old goes on as it was, and new's version is marked failed
        so the node doesn't try it again (until it's installed again)."""
        new.start()
        if _ready(new, START_WAIT):
            self.hosts = {**self.hosts, ext_id: new}
            old.stop()
            return None
        why = new.error or f"no answer in {START_WAIT:.0f} s"
        new.stop()
        version = new.manifest.extension.version
        _mark_failed(self.state_dir, ext_id, version, why)
        log.warning("extension %s %s didn't start (%s): %s %s goes on, and %s won't be tried again until "
                    "it's installed again", ext_id, version, why, ext_id, old.manifest.extension.version, version)
        return why

    def start(self) -> None:
        self._started = True
        for h in self.hosts.values():
            h.start()

    def stop(self) -> None:
        for h in self.hosts.values():
            h.stop()

    def kinds(self) -> list[str]:
        kinds = [c.kind for h in self.hosts.values() if h.state == "running" for c in h.manifest.commands]
        return kinds + [JOIN] if SPLITTABLE & set(kinds) else kinds

    def host_for(self, kind: str) -> ExtensionHost | None:
        return next((h for h in self.hosts.values() if h.manifest.command(kind)), None)

    def status(self) -> list[dict]:
        return [{**h.status(), **({"credentials": self.credentials(h)} if h.manifest.credentials else {})}
                for h in list(self.hosts.values())]

    # ------------------------------------------------------------ what extensions need from people (MB-154)

    def credentials(self, host: ExtensionHost) -> list[dict]:
        """Its [[credentials]] forms, as the apps draw them, with how many this machine holds (None:
        not known yet)."""
        have = self.have.get(host.id) or {}
        return [{**c.model_dump(), "have": have.get(c.id)} for c in host.manifest.credentials]

    def refresh_credentials(self) -> bool:
        """Count each extension's vault items this machine holds a seal of (rota.work, rota.spare), for the
        apps' forms and health's alert. Returns whether a count changed."""
        changed = False
        for ext_id, host in list(self.hosts.items()):
            if not host.manifest.credentials or host.state != "running" or self.client is None:
                continue
            try:
                names = self.client.vault_names(f"{ext_id}.", self.cfg.name)
            except ServerError as e:        # core answers once a health report has the extension installed
                log.debug("%s's credentials can't be counted yet: %s", ext_id, e)
                continue
            counts = {c.id: sum(1 for n in names if c.matches(n)) for c in host.manifest.credentials}
            if self.have.get(ext_id) != counts:
                self.have[ext_id], changed = counts, True
        return changed

    # ------------------------------------------------------------ agent runs ([sessions]: rota)

    def _session_hosts(self, client: str) -> list[ExtensionHost]:
        return [h for h in self.hosts.values() if h.state == "running" and h.manifest.sessions is not None
                and client in h.manifest.sessions.clients]

    def prepare_session(self, info: dict) -> dict:
        """What the extensions with [sessions] add to a run before it starts: {env, account}. Only the
        variables each one's manifest names are kept, and one that fails or is slow changes nothing:
        a run never waits on an extension to start."""
        env: dict[str, str] = {}
        account = None
        for host in self._session_hosts(str(info.get("client"))):
            try:
                got = host.call("session.prepare", info, timeout=10, start_timeout=1)
            except ExtensionError as e:
                log.warning("%s couldn't prepare run %s: %s", host.id, info.get("run"), e)
                continue
            got = got if isinstance(got, dict) else {}
            allowed_env = host.manifest.sessions.env
            env.update({k: v for k, v in (got.get("env") or {}).items() if k in allowed_env and isinstance(v, str)})
            if isinstance(got.get("account"), str):
                account = got["account"][:64]
        return {"env": env, "account": account}

    def session_ended(self, info: dict) -> None:
        """Tell them how a run ended, with its account's limits as Claude Code last reported them."""
        for host in self._session_hosts(str(info.get("client"))):
            threading.Thread(target=self._tell, args=(host, info), name=f"ext-ended-{host.id}", daemon=True).start()

    def _tell(self, host: ExtensionHost, info: dict) -> None:
        try:
            host.call("session.ended", info, timeout=30, start_timeout=1)
        except ExtensionError as e:
            log.warning("%s wasn't told run %s ended: %s", host.id, info.get("run"), e)

    def running_in(self, ext_id: str) -> int:
        """How many of the board's jobs that extension is doing now."""
        host = self.hosts.get(ext_id)
        return sum(1 for k in list(self.running.values()) if host is not None and host.manifest.command(k))

    def restart(self, ext_id: str) -> None:
        """Stop its process and start it again, from its newest installed version (node health's fix)."""
        old = self.hosts.pop(ext_id, None)
        if old is not None:
            old.stop()
        host = self._add(ext_id)
        if host is None:
            raise ExtensionError(f"{ext_id} can't start; see the node's log")
        host.start()
        if not host.wait_ready(30):
            raise ExtensionError(f"{ext_id} didn't start again: {host.error or 'no answer'}")

    # ------------------------------------------------------------ adding and removing (from the apps)

    def manage(self, req: dict) -> None:
        threading.Thread(target=self._manage, args=(req,), name=f"ext-manage-{req['id']}", daemon=True).start()

    def _manage(self, req: dict) -> None:
        params = req.get("params") or {}
        ext_id = str(params.get("id") or "")
        try:
            if req["kind"] == "extension.remove":
                host = self.hosts.pop(ext_id, None)
                if host is not None:
                    host.stop()
                _turn(self.state_dir, ext_id, False)
                self._finish(req, "done", f"{ext_id} is off on {self.cfg.name}")
                return
            message = self.install(ext_id, str(params.get("version") or ""), want=params.get("want"))
            self._finish(req, "done", message)
        except Exception as e:  # noqa: BLE001 - say why on the request
            log.exception("extension request %s failed", req.get("id"))
            self._finish(req, "failed", str(e))

    def install(self, ext_id: str, version: str, want: str | None = None) -> str:
        """The apps' install (extension.install), `pointman add --node` and health's update: core's
        package, fetched, checked and unpacked as `pointman add` does (from_core), turned on and started.
        It's the newest within `want` (`pointman add rota==0.3.0 --node`), which this node keeps to from
        then on, or else within the range it kept to before. A version already running goes on until the
        new one is running, and stays if it doesn't start."""
        if not re.fullmatch(EXT_ID, ext_id):
            raise ExtensionError(f"no extension {ext_id!r}")
        # the node has the last word: whatever core or an owner's token asks, nothing is fetched or
        # run unless this machine's own allowlist names it
        if ext_id not in allowed():
            raise ExtensionError(f"not allowed on this machine: add {ext_id} to extensions in {allow_file()}")
        if want is None:
            want = requirements(self.state_dir).get(ext_id)
        pick = resolve(self.client.http, ext_id, want)
        got, dest = from_core(self.client.http, ext_id, self.cfg.extensions_dir, self.state_dir, pick)
        set_requirement(self.state_dir, ext_id, want)
        _turn(self.state_dir, ext_id, True)
        name, version = got.extension.name, got.extension.version
        if (dest.parent / "extension.toml").exists():
            note = f" (a development copy at {dest.parent} is used instead)"
        else:
            note = ""
        if ext_id == "resolve" or got.mcp is not None or got.behavior is not None:
            return f"{name} {version} installed on {self.cfg.name}{note}; {when_it_runs(got)}"
        if moved(self.cfg, ext_id):                 # the Rust node runs it, from the same folder
            return f"{name} {version} installed on {self.cfg.name}{note}; the Rust node runs it"
        with self._moving:
            old = self.hosts.get(ext_id)
            new = self._make(ext_id)
            if new is None:
                raise ExtensionError(f"{name} installed but can't start; see the node's log")
            if old is None:
                self.hosts = {**self.hosts, ext_id: new}
                new.start()
                if not new.wait_ready(START_WAIT):
                    raise ExtensionError(f"{name} installed but didn't start: {new.error or 'no answer'}")
            elif why := self._move(ext_id, old, new):
                raise ExtensionError(f"{name} {version} installed but didn't start ({why}); "
                                     f"{old.manifest.extension.version} goes on")
        return f"{name} {version} is running on {self.cfg.name}{note}"

    def detected(self) -> list[str]:
        """Extensions this machine could run, by their manifests' detect paths (core's catalogue,
        asked for once an hour), and that its allowlist lets core install: what the apps offer to add."""
        at, table = self._detect
        if time.monotonic() - at > 3600 or not at:
            try:
                r = self.client.http.get("/v1/extensions/detect", timeout=20)
                table = r.json() if r.status_code == 200 else table
            except Exception:  # noqa: BLE001 - an old core, or offline: try again later
                pass
            self._detect = (time.monotonic(), table)
        ok = allowed()
        return sorted(i for i, d in (table or {}).items()
                      if i in ok and any(Path(x).exists() for x in (d or {}).get(PLATFORM, [])))

    def submit(self, req: dict) -> None:
        self.running[req["id"]] = req["kind"]
        if req["kind"] == JOIN:
            threading.Thread(target=self._join, args=(req,), name=f"ext-join-{req['id']}", daemon=True).start()
            return
        host = self.host_for(req["kind"])
        try:
            self.client.update_request(req["id"], message=f"starting in {host.manifest.extension.name}")
        except Exception:  # noqa: BLE001 - the job runs either way
            pass
        threading.Thread(target=self._run, args=(host, req), name=f"ext-req-{req['id']}", daemon=True).start()

    def _run(self, host: ExtensionHost, req: dict) -> None:
        rid, kind, params = req["id"], req["kind"], dict(req.get("params") or {})
        work = self.publisher.workdir()
        last = [0.0, False]

        def progress(fraction, stage, detail) -> None:
            if time.monotonic() - last[0] < 2:
                return
            last[0] = time.monotonic()
            try:
                self.client.update_request(rid, progress=round((fraction or 0) * 100, 1),
                                           message=describe(stage, detail))
            except Exception:  # noqa: BLE001
                pass

        def cancelled() -> bool:            # asks the board at most every 5 s
            if not last[1] and time.monotonic() - last[0] >= 5:
                last[0] = time.monotonic()
                last[1] = self._cancelled(rid)
            return last[1]

        part = params.pop("part", None)          # one part of a render split across machines (splits.py)
        try:
            if ASSET.match(str(params.get("file") or "")):
                self.client.update_request(rid, message="fetching the file from the board")
                params["file"] = str(self.fetch(params["file"], host))
            if part:
                params["output"] = str(self.part_folder(host, params))
            res = host.run(kind, params, work=work, cid=f"req-{rid}", progress=progress, cancelled=cancelled)
            if part:
                # no post of its own: its preview goes up for the join, its frames stay here
                self._finish(req, "done", summary(kind, res.result), self.part_result(res, params, part, work))
                return
            published = [self.publish(o, res.outputs, req, res.result, work) for o in res.outputs if o.role == "main"]
            published = [p for p in published if p]
            self._finish(req, "done", summary(kind, res.result), published[0] if published else res.result)
        except ExtensionError as e:
            if e.cancelled:
                return                      # the board already says cancelled
            command = host.manifest.command(kind)
            if e.retry and command is not None and command.resumable:
                # the extension restarted mid-job: back in the queue, and it carries on from its checkpoint
                self.client.update_request(rid, status="queued", message=f"resuming: {e}")
            else:
                self._finish(req, "failed", str(e))
        except Exception as e:  # noqa: BLE001 - a failed publish mustn't take the node down
            log.exception("extension request %s failed", rid)
            self._finish(req, "failed", str(e))
        finally:
            self.running.pop(rid, None)
            shutil.rmtree(work, ignore_errors=True)

    # ------------------------------------------------------------ board files, and split renders

    def fetch(self, link: str, host: ExtensionHost) -> Path:
        """A board file shared as it is (pointman://asset/<id>, ?v= a version), in the
        extension's own folder, fetched once per version and checked against its hash. A .zip (a
        .blend with its textures) is unpacked and its .blend given."""
        m = ASSET.match(link)
        asset = self.client._call("GET", f"/v1/node/assets/{m[1]}")
        want = (dict(x.split("=", 1) for x in (m[2] or "").split("&") if "=" in x)).get("v")
        versions = asset.get("versions") or []
        v = next((x for x in versions if want and str(x.get("id")) == want), None) or \
            next((x for x in versions if want and str(x.get("number")) == want), None) or (versions[0] if versions else None)
        f = next((x for x in (v or {}).get("files", []) if x.get("role") == "file"), None)
        if f is None:
            raise RuntimeError("that board file has no original to render: share the .blend with share_file(as_is=True)")
        sha, name = f["sha256"], Path(f["name"]).name
        folder = host.state_dir / "files" / sha
        dest = folder / name
        if not dest.exists():
            folder.mkdir(parents=True, exist_ok=True)
            self._download(f["url"], dest, sha)
        if dest.suffix.lower() != ".zip":
            return dest
        inside = folder / "unpacked"
        if not inside.exists():
            tmp = folder / ".unpacking"
            shutil.rmtree(tmp, ignore_errors=True)
            with zipfile.ZipFile(dest) as z:
                for item in z.infolist():
                    target = (tmp / item.filename).resolve()
                    if tmp.resolve() not in target.parents:     # nothing outside its folder
                        raise RuntimeError(f"{name} has a path outside itself: {item.filename}")
                z.extractall(tmp)
            tmp.rename(inside)
        blends = sorted(inside.rglob("*.blend"))
        pick = [b for b in blends if b.stem == dest.stem] or blends
        if len(pick) != 1:
            raise RuntimeError(f"{name} should hold one .blend (or one named {dest.stem}.blend); it has {len(blends)}")
        return pick[0]

    def _download(self, url: str, dest: Path, sha: str | None = None) -> None:
        tmp = dest.with_name(dest.name + ".part")
        h = hashlib.sha256()
        with self.client.http.stream("GET", url, follow_redirects=True, timeout=600) as r:
            if r.status_code != 200:
                raise RuntimeError(f"couldn't fetch {dest.name} from the board ({r.status_code})")
            with open(tmp, "wb") as f:
                for chunk in r.iter_bytes(1 << 20):
                    f.write(chunk)
                    h.update(chunk)
        if sha and h.hexdigest() != sha:
            tmp.unlink(missing_ok=True)
            raise RuntimeError(f"{dest.name} didn't match its hash; not used")
        tmp.replace(dest)

    def part_folder(self, host: ExtensionHost, params: dict) -> Path:
        """Where this machine keeps a split render's frames: one folder per file and settings, so
        its parts share it, and asking again carries on from the frames already here."""
        key = hashlib.sha256(json.dumps({k: params.get(k) for k in ("file", "scene", "camera", "samples")},
                                        sort_keys=True).encode()).hexdigest()[:16]
        folder = host.state_dir / "renders" / key
        folder.mkdir(parents=True, exist_ok=True)
        return folder

    def part_result(self, res, params: dict, part: dict, work: Path) -> dict:
        """A part's frames as a short video, uploaded for the join, and where its frames are."""
        out = next((o for o in res.outputs if o.kind == "sequence"), None)
        wanted = set(frames_of(str(params.get("frames") or "")))
        files: list[Path] = []
        if out is not None and out.meta.get("first_file"):
            k = sequences.key_for(f"{out.path.name}/{out.meta['first_file']}")
            if k is not None:
                files = [f for f in sequences.frames(out.path.parent, k[0])
                         if int(sequences.FRAME.match(f.name)["num"]) in wanted]
        if not files:
            raise RuntimeError("the part has no frames to show")
        segment = sequences.encode_frames(files, work / f"part-{int(part.get('index') or 0):03d}.mp4",
                                          lambda stage, frac: None)
        sha = self.client.upload(segment, "video/mp4")
        return {**(res.result if isinstance(res.result, dict) else {}), "segment": {"sha256": sha, "name": segment.name},
                "file": Path(params["file"]).name, "machine": self.cfg.name}

    def _join(self, req: dict) -> None:
        """A split render's parts, from every machine that rendered them, as one video: published as
        the render's file and posted where it was asked for."""
        rid, params = req["id"], dict(req.get("params") or {})
        work = self.publisher.workdir()
        report = lambda stage, frac: None  # noqa: E731
        try:
            parts = params.get("parts") or []
            if not parts or any(not x.get("url") for x in parts):
                raise RuntimeError("a part has no preview to join")
            self.client.update_request(rid, message=f"fetching {len(parts)} parts")
            files = []
            for i, x in enumerate(parts):
                dest = work / f"part-{i + 1:03d}.mp4"
                self._download(x["url"], dest)
                files.append(dest)
            self.client.update_request(rid, message=f"joining {len(parts)} parts")
            name = params.get("name") or "render"
            joined = sequences.join_videos(files, work / f"{Path(name).stem}.mp4", report)
            (work / "out").mkdir(exist_ok=True)
            build = media.build_video(joined, work / "out", report)
            frames = [f for x in parts for f in frames_of(str(x.get("frames") or ""))]
            on: dict[str, int] = {}
            for x in parts:
                on[x.get("machine") or "?"] = on.get(x.get("machine") or "?", 0) + len(frames_of(str(x.get("frames") or "")))
            caption = (f"Rendered {len(frames)} frames on {len(on)} machine{'s' if len(on) != 1 else ''}: "
                       + ", ".join(f"{m} {n}" for m, n in sorted(on.items(), key=lambda kv: -kv[1])))
            build.meta.update({"sequence": True, "frames": len(frames), "first_frame": min(frames),
                               "last_frame": max(frames), "split": {"parts": len(parts), "machines": on},
                               "frames_on": [{"machine": x.get("machine"), "frames": x.get("frames"),
                                              "folder": x.get("folder")} for x in parts]})
            stem = Path(name).stem
            published = self.publisher.upload_and_publish(
                build, project={"slug": "blender", "name": "Blender"}, asset_path=f"blender/{stem}/{stem}.mp4",
                title=stem, caption=caption, by=req.get("created_by"), report=report, post={"request_id": rid},
                source={"host": self.cfg.name, "request": rid})
            self._finish(req, "done", caption, published)
        except Exception as e:  # noqa: BLE001 - say why on the request
            log.exception("joining request %s failed", rid)
            self._finish(req, "failed", str(e))
        finally:
            self.running.pop(rid, None)
            shutil.rmtree(work, ignore_errors=True)

    # ------------------------------------------------------------ publishing what it made

    def publish(self, out: Output, outputs: list[Output], req: dict, result, work: Path) -> dict | None:
        """An extension's main output, published like any other file and posted where the request
        asked. A re-render lands on the same asset as a new version."""
        report = lambda stage, frac: None  # noqa: E731
        meta = dict(out.meta or {})
        if out.kind == "sequence":
            first = meta.get("first_file")
            k = sequences.key_for(f"{out.path.name}/{first}") if first else None
            if k is None:
                return None
            key = k[0]
            if len(sequences.frames(out.path.parent, key)) >= 2:
                build = sequences.build_sequence(out.path.parent, key, work, report)
            else:
                build = media.build_image(out.path / first, work, report)
            path, project = self._place(out.path / Path(key).name, req, meta)
            title = Path(meta.get("file") or out.path.name).stem
        elif out.kind in ("image", "video"):
            build = (media.build_image if out.kind == "image" else media.build_video)(out.path, work, report)
            path, project = self._place(out.path, req, meta)
            title = out.path.name
        elif out.kind == "page":
            # a design (opendesign.make): the page with what it uses from its own folder, and the
            # extension's still as its preview, else the node's own thumb
            poster = next((o for o in outputs if o.role == "poster" and o.kind == "image"), None)
            build = pages.build_page(out.path, out.path.parent, work, report,
                                     still=poster.path if poster is not None else None)
            path, project = self._place(out.path, req, meta)
            title = str(meta.get("title") or build.meta.get("title") or meta.get("file") or out.path.stem)
        elif out.kind == "model":
            files = [media.OutFile("usdz", out.path, out.path.name, media.mime_of(out.path))]
            poster = next((o for o in outputs if o.role == "poster" and o.kind == "image"), None)
            if poster is not None:          # as the node's own 3D previews (blender.py): a still and a thumb
                with Image.open(poster.path) as im:
                    jpg = work / "preview.jpg"
                    im.convert("RGB").save(jpg, "JPEG", quality=90)
                    files.append(media.OutFile("preview", jpg, "preview.jpg", "image/jpeg", width=im.width,
                                               height=im.height))
                    files.append(media.save_thumb(im, work / "thumb.jpg"))
            build = media.Build("model", files)
            path, project = self._place(out.path, req, meta)
            title = out.path.name
        else:
            return None
        build.meta.update({k: v for k, v in meta.items() if k not in build.meta})
        return self.publisher.upload_and_publish(
            build, project=project, asset_path=path, title=title, caption=summary(req["kind"], result),
            by=req.get("created_by"), report=report, post={"request_id": req["id"]},
            source={"host": self.cfg.name, "request": req["id"]})

    def _place(self, path: Path, req: dict, meta: dict) -> tuple[str, dict]:
        """Its path and project on the board: as in the dailies when it's under their folder, else
        under the extension's own project, by the file it came from."""
        try:
            rel = path.resolve().relative_to(self.cfg.root.resolve()).as_posix()
            return rel, self.publisher.project_for(rel)
        except ValueError:
            ext = req["kind"].split(".")[0]
            source = Path(meta.get("file") or path.parent.name).stem
            # publish_as: one name for every version, whatever the file's called this time
            return f"{ext}/{source}/{meta.get('publish_as') or path.name}", {"slug": ext, "name": ext.title()}


def frames_of(spec: str) -> list[int]:
    """'1-20,25' -> [1, …, 20, 25] (core's splits.frames_of, which checked it already)."""
    out: list[int] = []
    for part in spec.split(","):
        part = part.strip()
        if "-" in part:
            a, b = part.split("-", 1)
            out += range(int(a), int(b) + 1)
        elif part:
            out.append(int(part))
    return sorted(set(out))


def describe(stage: str | None, d: dict) -> str:
    """A job's progress in a line, for the board: "render: 120 of 750 frames, 52 s a frame, ~9 h left"."""
    if d.get("frames_total"):
        line = f"{stage or 'working'}: {d.get('frames_done', 0)} of {d['frames_total']} frames"
        if d.get("seconds_per_frame"):
            line += f", {d['seconds_per_frame']:g} s a frame"
        if d.get("eta_seconds"):
            eta = d["eta_seconds"]
            line += f", ~{eta // 3600} h {eta % 3600 // 60} min left" if eta >= 3600 else f", ~{max(1, eta // 60)} min left"
        if d.get("device"):
            line += f" ({d['device']})"
        return line
    return stage or "working"


def summary(kind: str, result) -> str:
    r = result if isinstance(result, dict) else {}
    if kind == "blender.render" and r:
        line = f"Rendered {r.get('rendered', 0)} frames"
        if r.get("kept"):
            line += f", kept {r['kept']} already there"
        if r.get("claimed_elsewhere"):
            line += f", {len(r['claimed_elsewhere'])} claimed elsewhere"
        if r.get("missing"):
            line += f", {len(r['missing'])} missing"
        return line + (f" in {r['seconds']:.0f} s" if r.get("seconds") else "")
    if kind == "opendesign.make" and r.get("project"):
        took = f" in {max(1, round(r['seconds'] / 60))} min" if r.get("seconds") else ""
        return (f"{'Revised' if r.get('revised') else 'Designed'} with Open Design{took}. To revise it, run "
                f"opendesign.make again with project {r['project']}")
    return {"blender.render": "Blender render", "blender.preview": "Blender preview",
            "opendesign.make": "Open Design"}.get(kind, kind)
