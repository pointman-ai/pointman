"""Core's services (docs/dev/extensions.md): the extensions that run in core, not on nodes (GitHub), from
the extension.toml files in its extensions/ folder.

- **Services only:** each manifest is checked (extensions.manifest) when core starts; one that doesn't check is
  left out and logged, never fatal. So is one that runs on nodes: those come from their own repos, into each
  workspace's catalogue (extension_releases.py), so a folder that came back takes no id (thread 9921 [12842]).
- **Request kinds:** core takes the built-in kinds plus every command kind a workspace's extensions have
  (ext_commands.kinds: resolve.render, blender.render…), so an extension's commands need no change to core.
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
        # services run in core, not on nodes (GitHub): nothing offers to install or route to them
        self.services: dict[str, manifest.Manifest] = {}
        if self.path is None:
            return
        for f in sorted(self.path.glob("*/extension.toml")):
            try:
                m = manifest.load(f)
            except (manifest.ManifestError, ValueError, OSError) as e:
                log.warning("extensions: %s left out: %s", f, e)
                continue
            if not m.service:
                log.warning("extensions: %s left out: it runs on nodes, so it comes from its own repo "
                            "(pointman add <owner>/pointman-%s)", f, m.extension.id)
                continue
            self.services[m.extension.id] = m
        log.info("extensions: services: %s", ", ".join(self.services) or "none")

    def links(self, service: str, kind: str) -> list[str] | None:
        """What a service's link of this kind shows, in order ([[links]] in its extension.toml)."""
        m = self.services.get(service)
        link = next((x for x in (m.links if m else []) if x.kind == kind), None)
        return list(link.show) if link else None
