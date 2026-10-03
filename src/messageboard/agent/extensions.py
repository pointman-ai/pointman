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
import re
import shutil
import sys
import tarfile
import threading
import time
import tomllib
from collections.abc import Callable
from pathlib import Path

from PIL import Image

from ..env import env
from ..extensions.host import ExtensionError, ExtensionHost, Output, find
from ..extensions.manifest import VERSION, load
from . import media, sequences
from .config import AgentConfig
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


def wanted(cfg: AgentConfig, state_dir: Path) -> list[str]:
    """The extensions this node runs: agent.toml's `extensions`, plus those added from the apps
    that are still on the allowlist, less those turned off there (kept in the node's state,
    extensions/enabled.json)."""
    turned = _turned(state_dir)
    out = [e for e in cfg.extensions if e not in turned.get("off", [])]
    ok = allowed()
    return out + [e for e in turned.get("on", []) if e not in out and e in ok]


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


class NodeExtensions:
    """The node's extensions other than Resolve (`extensions = ["blender"]`, or added from the apps):
    the node takes their command kinds from the board's requests (blender.render, from the phone or
    an agent's tool), runs each in its extension, reports progress on the request, and publishes
    what it made. It also installs and removes extensions when an owner asks from the apps
    (extension.install, extension.remove), and says which ones this machine could add."""

    def __init__(self, cfg: AgentConfig, state_dir: Path, client, publisher, *, finish, cancelled,
                 env: dict[str, str] | None = None, roots: Callable[[], list[Path]] | None = None):
        self.cfg, self.client, self.publisher = cfg, client, publisher
        self.state_dir, self.env = Path(state_dir), env
        # where extensions may read and write: the dailies folder, plus what the daemon gives (its
        # agents' project folders, read when each extension starts)
        self._roots = roots or (lambda: [])
        self._finish, self._cancelled = finish, cancelled
        self.hosts: dict[str, ExtensionHost] = {}
        self.running: dict[int, str] = {}           # request id -> its kind, while it runs
        self._detect: tuple[float, dict] = (0.0, {})
        self._started = False
        for ext_id in wanted(cfg, state_dir):
            if ext_id == "resolve":                 # Resolve's goes through the daemon's Resolve thread
                continue
            self._add(ext_id)

    def _add(self, ext_id: str) -> ExtensionHost | None:
        try:
            host = ExtensionHost(find(Path(self.cfg.extensions_dir), ext_id), node=self.cfg.name,
                                 machine=self.cfg.name, state_dir=self.state_dir, env=self.env,
                                 roots=[self.cfg.root, *self._roots()])
        except (ExtensionError, ValueError) as e:      # not installed, or a bad manifest
            log.warning("extension %s can't start: %s", ext_id, e)
            return None
        if host.manifest.mcp is not None:           # an MCP server's (spacesheep) is integrations.py's
            return None
        self.hosts[ext_id] = host
        if self._started:
            host.start()
        return host

    def start(self) -> None:
        self._started = True
        for h in self.hosts.values():
            h.start()

    def stop(self) -> None:
        for h in self.hosts.values():
            h.stop()

    def kinds(self) -> list[str]:
        return [c.kind for h in self.hosts.values() if h.state == "running" for c in h.manifest.commands]

    def host_for(self, kind: str) -> ExtensionHost | None:
        return next((h for h in self.hosts.values() if h.manifest.command(kind)), None)

    def status(self) -> list[dict]:
        return [h.status() for h in self.hosts.values()]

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
            message = self.install(ext_id, str(params.get("version") or ""))
            self._finish(req, "done", message)
        except Exception as e:  # noqa: BLE001 - say why on the request
            log.exception("extension request %s failed", req.get("id"))
            self._finish(req, "failed", str(e))

    def install(self, ext_id: str, version: str) -> str:
        """Fetch the package from core, check its hash, unpack it in its own folder
        (<extensions_dir>/<id>/<version>), turn it on and start it."""
        if not re.fullmatch(r"[a-z][a-z0-9_]{1,31}", ext_id):
            raise ExtensionError(f"no extension {ext_id!r}")
        # the node has the last word: whatever core or an owner's token asks, nothing is fetched or
        # run unless this machine's own allowlist names it
        if ext_id not in allowed():
            raise ExtensionError(f"not allowed on this machine: add {ext_id} to extensions in {allow_file()}")
        r = self.client.http.get(f"/v1/extensions/{ext_id}/package", timeout=120)
        if r.status_code != 200:
            raise ExtensionError(f"core didn't give the package: {r.status_code} {r.text[:200]}")
        sha = hashlib.sha256(r.content).hexdigest()
        if sha != r.headers.get("x-mb-sha256"):
            raise ExtensionError("the package doesn't match its hash; not installed")
        version = r.headers.get("x-mb-version") or version
        if not re.fullmatch(VERSION, version):          # it names a folder: never a path
            raise ExtensionError(f"core gave a version that isn't one: {version!r}")
        base = Path(self.cfg.extensions_dir).expanduser() / ext_id
        dest = base / version
        tmp = base / f".{version}.partial"
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir(parents=True)
        with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
            tar.extractall(tmp, filter="data")      # no paths outside it, no links, no devices
        got = load(tmp)
        if got.extension.id != ext_id:
            shutil.rmtree(tmp, ignore_errors=True)
            raise ExtensionError(f"the package is {got.extension.id}, not {ext_id}")
        shutil.rmtree(dest, ignore_errors=True)
        tmp.rename(dest)
        _turn(self.state_dir, ext_id, True)
        name = got.extension.name
        if (base / "extension.toml").exists():
            note = f" (a development copy at {base} is used instead)"
        else:
            note = ""
        if ext_id == "resolve":
            return f"{name} {version} installed on {self.cfg.name}{note}; it takes over from the built-in bridge when the node next starts"
        if got.mcp is not None:          # an MCP server's runs beside the node's socket for sessions (integrations.py)
            return f"{name} {version} installed on {self.cfg.name}{note}; it starts when the node next starts"
        old = self.hosts.pop(ext_id, None)
        if old is not None:
            old.stop()
        host = self._add(ext_id)
        if host is None:
            raise ExtensionError(f"{name} installed but can't start; see the node's log")
        host.start()
        if not host.wait_ready(30):
            raise ExtensionError(f"{name} installed but didn't start: {host.error or 'no answer'}")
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
        host = self.host_for(req["kind"])
        self.running[req["id"]] = req["kind"]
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

        try:
            res = host.run(kind, params, work=work, cid=f"req-{rid}", progress=progress, cancelled=cancelled)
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
            return f"{ext}/{source}/{path.name}", {"slug": ext, "name": ext.title()}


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
    return {"blender.render": "Blender render", "blender.preview": "Blender preview"}.get(kind, kind)
