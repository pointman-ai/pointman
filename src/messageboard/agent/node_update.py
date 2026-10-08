"""Updating a node from core (MB-107, James in thread 2255 [2667]): core serves the package of the code it
runs, and the node fetches it with its own token, checks its hash, installs it with uv over itself, and
restarts. No checkout or git on the node. `pointman upgrade` (when core runs another build) and node
health's update fix both come here.

Core's side (shipwright): `GET /v1/node/package` answers with the wheel, `X-MB-SHA256` and `X-MB-Version`
(the commit), as extension packages do. The wheel carries messageboard/DEPLOYED, so the node knows the
commit it runs.

Then `pointman` in Rust (MB-191; James, thread 2255 [2919]): core's build for this machine's platform
(`GET /v1/node/binary/<arch>-<os>`), checked the same way, goes beside it as `pointman-node`; `pointman`
stays the Python CLI while the Python node runs the machine. Core may have none for a platform.
"""

from __future__ import annotations

import hashlib
import logging
import os
import platform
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
# the Rust node's service, as node/packaging/install-macos.sh and install-linux.sh install it
RUST_LABEL = "ai.aurelio.messageboard.node"
RUST_UNIT = "pointman-rust-node"


log = logging.getLogger(__name__)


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


def install(client, *, run=subprocess.run, uv: str | None = None, receipt_path: Path = RECEIPT,
            bin_dir: Path | None = None) -> str:
    """Fetch core's package and install it over this node, then core's `pointman` binary for this
    platform beside it (restarting is the caller's). Returns the commit."""
    uv = uv or find_uv()
    if not uv:
        raise UpdateError("uv isn't installed here, and the node is installed with it")
    withs, extras = receipt(receipt_path)
    with tempfile.TemporaryDirectory(prefix="pointman-node-update-") as tmp:
        wheel, commit = fetch(client, Path(tmp))
        spec = f"message-board[{','.join(extras)}] @ {wheel.as_uri()}" if extras else str(wheel)
        argv = [uv, "tool", "install", "--force", "--python", f"{sys.version_info[0]}.{sys.version_info[1]}",
                *[a for w in withs for a in ("--with", w)], spec]
        r = run(argv, capture_output=True, text=True, timeout=900)
    if r.returncode != 0:
        raise UpdateError(f"uv couldn't install it: {(r.stderr or r.stdout).strip()[-300:]}")
    try:
        install_binary(client, bin_dir or tool_bin_dir())
    except (UpdateError, OSError) as e:          # the node itself is updated: the binary can wait
        log.warning("node: pointman's binary wasn't installed: %s", e)
    try:
        if note := install_pm(bin_dir or tool_bin_dir()):
            log.info("node: %s", note)
    except OSError as e:
        log.warning("node: pm wasn't linked: %s", e)
    return commit


def install_pm(bin_dir: Path, which=shutil.which) -> str | None:
    """`pm` as a quiet shortcut for `pointman` (MB-233; James, thread 2650 [3273]), only where the name is
    free: a link beside `pointman`, unless something on the PATH is already called `pm` (the powerman
    package's on Debian and Ubuntu, a Django alias). Returns the one line to say when it's left alone."""
    link, target = bin_dir / "pm", bin_dir / "pointman"
    if link.is_symlink() and os.readlink(link) in ("pointman", str(target)):
        return None                                  # ours already
    found = which("pm") or (str(link) if link.exists() or link.is_symlink() else None)
    if found:
        return f"`pm` is already {found} here, so it's left as it is: use `pointman`"
    if not target.exists():
        return None
    link.symlink_to("pointman")
    return None


def platform_name() -> str | None:
    """This machine as core names its builds: aarch64-macos, x86_64-linux, …"""
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64", "amd64": "x86_64"}.get(
        platform.machine().lower())
    system = {"darwin": "macos", "linux": "linux"}.get(sys.platform)
    return f"{arch}-{system}" if arch and system else None


def tool_bin_dir() -> Path:
    """Where uv puts its tools' commands (`mb`, `pointman`): as uv works it out."""
    return Path(os.environ.get("UV_TOOL_BIN_DIR") or os.environ.get("XDG_BIN_HOME") or "~/.local/bin").expanduser()


def install_binary(client, bin_dir: Path) -> str | None:
    """Core's Rust `pointman` for this platform, checked against its hash, as bin_dir/pointman-node (a
    rename, so a running one keeps its file). Not over `pointman`: that's the Python CLI while the
    Python node runs the machine, and the two's `node run` and `mcp` differ. Returns the platform, or
    None when core has no build for it."""
    name = platform_name()
    if name is None:
        return None
    r = client.http.get(f"/v1/node/binary/{name}", timeout=300)
    if r.status_code == 404:
        return None
    if r.status_code != 200:
        raise UpdateError(f"core didn't give pointman: {r.status_code} {r.text[:200]}")
    given = (re.search(r'filename="?([^";]+)', r.headers.get("content-disposition", "")) or [None, ""])[1]
    if given != "pointman":
        raise UpdateError(f"core gave something that isn't pointman: {given!r}")
    if hashlib.sha256(r.content).hexdigest() != r.headers.get("x-mb-sha256"):
        raise UpdateError("pointman doesn't match its hash; not installed")
    bin_dir.mkdir(parents=True, exist_ok=True)
    new = bin_dir / ".pointman-node.new"
    new.write_bytes(r.content)
    new.chmod(0o755)
    os.replace(new, bin_dir / "pointman-node")
    return name


def _headers(client, path: str):
    """A route's status and headers, its body left unread: the package and the binary are megabytes,
    and their headers say what they are."""
    with client.http.stream("GET", path, timeout=60) as r:
        return r.status_code, r.headers


def sha256_of(path: Path) -> str | None:
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except OSError:
        return None


def behind(client, binary: Path) -> tuple[str, str | None]:
    """What core would install here, asked without fetching it (`pointman upgrade`; James, thread 4555
    [4564]): the commit its node package carries ("" when it serves none, from a checkout), and the
    commit its Rust `pointman` for this platform was built from when that build isn't the one at
    `binary` (`pointman-node`), else None."""
    status, headers = _headers(client, "/v1/node/package")
    if status not in (200, 404):
        raise UpdateError(f"core didn't say which node it runs: {status}")
    commit = headers.get("x-mb-version", "") if status == 200 else ""
    commit = commit if SHA.fullmatch(commit) else ""
    name = platform_name()
    if name is None:
        return commit, None
    status, headers = _headers(client, f"/v1/node/binary/{name}")
    if status == 404:
        return commit, None
    if status != 200:
        raise UpdateError(f"core didn't say which pointman it has for {name}: {status}")
    if headers.get("x-mb-sha256") == sha256_of(binary):
        return commit, None
    return commit, headers.get("x-mb-version", "")


def rust_service() -> list[str] | None:
    """The command that restarts this machine's Rust node, or None when it runs none: launchd's job on a
    Mac, systemd's user unit elsewhere. Its process keeps the binary it started with, so an update that
    swaps `pointman-node` restarts it too (rtx-render, thread 2318 [5023])."""
    home = Path.home()
    if sys.platform == "darwin":
        if (home / "Library/LaunchAgents" / f"{RUST_LABEL}.plist").exists():
            return ["launchctl", "kickstart", "-k", f"gui/{os.getuid()}/{RUST_LABEL}"]
        return None
    if (home / ".config/systemd/user" / f"{RUST_UNIT}.service").exists():
        return ["systemctl", "--user", "restart", RUST_UNIT]
    return None


def deployed_commit() -> str | None:
    """The commit this node was built from, when it came from core's package (git archive fills
    messageboard/DEPLOYED in); None from a checkout, where it still says $Format:%H$."""
    try:
        text = (Path(__file__).resolve().parents[1] / "DEPLOYED").read_text().strip()
    except OSError:
        return None
    return text if SHA.fullmatch(text) else None
