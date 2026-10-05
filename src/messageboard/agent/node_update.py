"""Updating a node from core (MB-107, James in thread 2255 [2667]): core serves the package of the code it
runs, and the node fetches it with its own token, checks its hash, installs it with uv over itself, and
restarts. No checkout or git on the node. `mb node update` and node health's update fix both come here.

Core's side (shipwright): `GET /v1/node/package` answers with the wheel, `X-MB-SHA256` and `X-MB-Version`
(the commit), as extension packages do. The wheel carries messageboard/DEPLOYED, so the node knows the
commit it runs.
"""

from __future__ import annotations

import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

RECEIPT = Path("~/.local/share/uv/tools/message-board/uv-receipt.toml").expanduser()
WHEEL = re.compile(r"message_board-[A-Za-z0-9_.+]+-py3-none-any\.whl")
SHA = re.compile(r"[0-9a-f]{40}")


class UpdateError(RuntimeError):
    pass


def find_uv() -> str | None:
    for c in (shutil.which("uv"), "/opt/homebrew/bin/uv", str(Path.home() / ".local/bin/uv"), "/usr/local/bin/uv"):
        if c and Path(c).exists():
            return c
    return None


def receipt(path: Path = RECEIPT) -> tuple[list[str], list[str]]:
    """What the node was installed with besides itself (`--with boto3`), and its own extras, from uv's
    receipt, so an update keeps them."""
    try:
        reqs = tomllib.loads(path.read_text(encoding="utf-8")).get("tool", {}).get("requirements") or []
    except (OSError, ValueError):
        return [], []
    withs, extras = [], []
    for r in reqs:
        if not isinstance(r, dict) or not isinstance(r.get("name"), str):
            continue
        if r["name"] == "message-board":
            extras = [e for e in r.get("extras") or [] if isinstance(e, str)]
        else:
            withs.append(r["name"] + (r.get("specifier") or ""))
    return withs, extras


def fetch(client, folder: Path) -> tuple[Path, str]:
    """Core's node package, checked against its hash, saved under its own name: (wheel, commit)."""
    r = client.http.get("/v1/node/package", timeout=300)
    if r.status_code == 404:
        raise UpdateError("core doesn't serve a node package yet (MB-107)")
    if r.status_code != 200:
        raise UpdateError(f"core didn't give the package: {r.status_code} {r.text[:200]}")
    if hashlib.sha256(r.content).hexdigest() != r.headers.get("x-mb-sha256"):
        raise UpdateError("the package doesn't match its hash; not installed")
    name = (re.search(r'filename="?([^";]+)', r.headers.get("content-disposition", "")) or [None, ""])[1]
    if not WHEEL.fullmatch(name):                 # it names a file here: never a path
        raise UpdateError(f"core gave a package that isn't a wheel: {name!r}")
    commit = r.headers.get("x-mb-version", "")
    wheel = folder / name
    wheel.write_bytes(r.content)
    return wheel, commit if SHA.fullmatch(commit) else ""


def install(client, *, run=subprocess.run, uv: str | None = None, receipt_path: Path = RECEIPT) -> str:
    """Fetch core's package and install it over this node (restarting is the caller's). Returns the commit."""
    uv = uv or find_uv()
    if not uv:
        raise UpdateError("uv isn't installed here, and the node is installed with it")
    withs, extras = receipt(receipt_path)
    with tempfile.TemporaryDirectory(prefix="mb-node-update-") as tmp:
        wheel, commit = fetch(client, Path(tmp))
        spec = f"message-board[{','.join(extras)}] @ {wheel.as_uri()}" if extras else str(wheel)
        argv = [uv, "tool", "install", "--force", "--python", f"{sys.version_info[0]}.{sys.version_info[1]}",
                *[a for w in withs for a in ("--with", w)], spec]
        r = run(argv, capture_output=True, text=True, timeout=900)
    if r.returncode != 0:
        raise UpdateError(f"uv couldn't install it: {(r.stderr or r.stdout).strip()[-300:]}")
    return commit


def deployed_commit() -> str | None:
    """The commit this node was built from, when it came from core's package (git archive fills
    messageboard/DEPLOYED in); None from a checkout, where it still says $Format:%H$."""
    try:
        text = (Path(__file__).resolve().parents[1] / "DEPLOYED").read_text().strip()
    except OSError:
        return None
    return text if SHA.fullmatch(text) else None
