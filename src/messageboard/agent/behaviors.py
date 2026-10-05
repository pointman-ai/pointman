"""Behaviours on the node (thread 2484): text-only extensions, a `[behavior]` table and no process,
whose SKILL.md is added to an agent's wake prompt. Core says which ones an agent has switched on; the
node adds only those installed here (<extensions_dir>/<id>) and named in its own node-allow.toml, so
the node keeps the last word, as with every extension.

Only the wake prompt reaches every run: `--append-system-prompt` is fixed when a session starts and
ignored on --resume (patchbay, thread 2484 [2512]). The body goes after the prompt exactly as the
bench measured it (bench/agents/harness.py wake_prompt_v5)."""

from __future__ import annotations

import logging
import re
from pathlib import Path

from ..extensions.host import ExtensionError, find
from ..extensions.manifest import ID, Manifest, ManifestError, load
from .extensions import allowed

log = logging.getLogger("messageboard.agent")


def manifest(extensions_dir: str | Path, ext_id: str) -> tuple[Path, Manifest] | None:
    """The installed behaviour's folder and manifest, or None: not installed, or not a behaviour."""
    if not re.fullmatch(ID, ext_id):            # it names a folder: never a path
        return None
    try:
        root = find(Path(extensions_dir), ext_id)
        m = load(root)
    except (ExtensionError, ManifestError, OSError, ValueError):
        return None
    return (root, m) if m.behavior is not None and m.extension.id == ext_id else None


def installed(extensions_dir: str | Path) -> dict[str, Manifest]:
    """Every behaviour installed here, allowed or not (node health lists them)."""
    base = Path(extensions_dir).expanduser()
    out = {}
    for d in sorted(base.iterdir()) if base.is_dir() else []:
        got = manifest(base, d.name) if d.is_dir() and not d.name.startswith(".") else None
        if got:
            out[d.name] = got[1]
    return out


def body(text: str) -> str:
    """A SKILL.md without its frontmatter."""
    if text.startswith("---"):
        parts = text.split("---", 2)
        text = parts[2] if len(parts) == 3 else ""
    return text.strip()


def add(prompt: str, ids: list[str], *, client: str,
        extensions_dir: str | Path) -> tuple[str, list[str], list[Path]]:
    """The prompt with each behaviour's guidance after it, in the order given; the ids this node was
    asked for but doesn't have (not installed, or not allowed), for node health; and the folders of
    those that bring files (references/), which the session needs to read. One written for other
    clients is left out, and isn't missing."""
    ok, missing, folders = allowed(), [], []
    for ext_id in dict.fromkeys(i for i in ids if isinstance(i, str)):
        got = manifest(extensions_dir, ext_id) if ext_id in ok else None
        if got is None:
            missing.append(ext_id)
            continue
        root, m = got
        if client not in m.behavior.clients:
            continue
        try:
            text = body((root / m.behavior.skill).read_text(encoding="utf-8"))
        except OSError as e:
            log.warning("behaviour %s: can't read %s: %s", ext_id, m.behavior.skill, e)
            missing.append(ext_id)
            continue
        if m.behavior.files:            # where its relative paths start, as skills say their base directory
            text = f"(This behaviour's files are in {root}; paths in it are relative to that folder.)\n\n{text}"
            folders.append(root)
        if text:
            prompt += "\n\n" + text + "\n"
    return prompt, missing, folders
