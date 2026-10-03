"""Extensions on the Python node, behind a switch (agent.toml `extensions = ["resolve"]`).

The Resolve extension (extensions/resolve) answers ResolveBridge's calls from its own process, so
the daemon's Resolve thread, requests, publishing and markers work exactly as before while the
bridge moves out of the node (docs/dev/extensions.md).
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

from ..extensions.host import ExtensionError, ExtensionHost, find
from .config import AgentConfig
from .resolve import ResolveUnavailable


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
