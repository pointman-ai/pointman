"""Core's registry of extensions (docs/dev/extensions.md, patchbay's manifests in extensions/*/).

- **The catalogue:** every extension.toml core ships with, checked (extensions.manifest) when core
  starts. A manifest that doesn't check is left out and logged, never fatal.
- **Request kinds:** core takes the built-in kinds plus every command kind in the catalogue
  (resolve.render, blender.render…), so an extension's commands need no change to core.
- **What each node has:** a node on the stream reports its extensions and their state (stream.py);
  the apps show the workspace's list from GET /v1/workspaces/{ws}/extensions.
"""

from __future__ import annotations

import logging
from pathlib import Path

from ..env import env
from ..extensions import manifest

log = logging.getLogger("messageboard.registry")


def folder() -> Path | None:
    """MB_EXTENSIONS, else extensions/ where core runs (the image's /app), else the repo's."""
    for p in (env("EXTENSIONS"), Path.cwd() / "extensions", Path(__file__).resolve().parents[3] / "extensions"):
        if p and Path(p).is_dir():
            return Path(p)
    return None


class Registry:
    def __init__(self, path: Path | None = None):
        self.path = path if path is not None else folder()
        self.manifests: dict[str, manifest.Manifest] = {}
        # services run in core, not on nodes (GitHub): kept apart, so nothing offers to install or route to them
        self.services: dict[str, manifest.Manifest] = {}
        if self.path is None:
            return
        for f in sorted(self.path.glob("*/extension.toml")):
            try:
                m = manifest.load(f)
            except (manifest.ManifestError, ValueError, OSError) as e:
                log.warning("extensions: %s left out: %s", f, e)
                continue
            (self.services if m.service else self.manifests)[m.extension.id] = m
        log.info("extensions: %s; services: %s", ", ".join(self.manifests) or "none", ", ".join(self.services) or "none")

    def links(self, service: str, kind: str) -> list[str] | None:
        """What a service's link of this kind shows, in order ([[links]] in its extension.toml)."""
        m = self.services.get(service)
        link = next((x for x in (m.links if m else []) if x.kind == kind), None)
        return list(link.show) if link else None

    def command_kinds(self) -> set[str]:
        return {c.kind for m in self.manifests.values() for c in m.commands}

    def extension_of(self, kind: str) -> str | None:
        """The extension a command kind belongs to (resolve.render -> resolve), if it's one of theirs."""
        ext, _, _ = kind.partition(".")
        return ext if ext in self.manifests and kind in self.command_kinds() else None
