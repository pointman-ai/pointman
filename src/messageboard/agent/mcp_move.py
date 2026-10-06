"""A client's own OAuth MCP server, moved behind the node (MB-49), so its person signs in from the apps.

Claude Code, Codex and Gemini sign their remote servers in on the machine: the provider sends the
browser back to that machine's localhost, so a phone can't. Moved, the server becomes an `mcp`
extension of its own (`mcp_<name>`: a manifest with only its URL, run by `pointman_mcp_remote`, as
Spacesheep is), and the client's entry says `mb mcp --server mcp_<name>`. Its tokens are then the
person's, sealed in the vault, and one sign-in from the apps serves every client on the machine.

- **The machine's say:** only with `mcp_through_node = true` in node-allow.toml. The node then allows
  and turns on the extension it made itself; core and the apps never can.
- **Undone** with `mb node remove mcp_<name>`: the client's entry goes back as it was (kept in the
  node's state, mcp-moved.json), and the extension is turned off.
- **Not moved:** a server in a folder's .mcp.json (a shared file, often in git), or one with no URL.
"""

from __future__ import annotations

import json
import re
import tomllib
from pathlib import Path

from ..extensions.host import find
from ..extensions.manifest import ManifestError, load
from .extensions import _turn, allow, allow_file, allowed
from .health import FixError, _tilde, _write
from .health import _run as run_cli

VERSION = "0.1.0"
PACKAGE = "pointman_moved_mcp"


def through_node() -> bool:
    """Whether this machine's owner lets its clients' OAuth servers be moved behind the node."""
    try:
        return tomllib.loads(allow_file().read_text(encoding="utf-8")).get("mcp_through_node") is True
    except (OSError, ValueError):
        return False


def ext_id(name: str) -> str:
    """The extension's id for a server's name: `mcp_` and the name in lowercase letters, digits and _."""
    slug = re.sub(r"[^a-z0-9_]+", "_", name.lower()).strip("_") or "server"
    return f"mcp_{slug}"[:32]


def mb_command() -> str:
    """This install's `pointman` (`mb` is dropped; cli_path.py)."""
    from .cli_path import pointman

    return pointman()


def moved_file(state_dir: Path) -> Path:
    return Path(state_dir) / "mcp-moved.json"


def moved(state_dir: Path) -> dict:
    try:
        return json.loads(moved_file(state_dir).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def make_extension(extensions_dir: str | Path, eid: str, name: str, url: str) -> Path:
    """The extension for one server: a manifest with its URL, and a package that runs pointman_mcp_remote."""
    root = Path(extensions_dir).expanduser() / eid / VERSION
    (root / PACKAGE).mkdir(parents=True, exist_ok=True)
    (root / PACKAGE / "__init__.py").write_text("", encoding="utf-8")
    (root / PACKAGE / "__main__.py").write_text("from pointman_mcp_remote import main\n\nmain()\n", encoding="utf-8")
    (root / "extension.toml").write_text(
        "# Made by the node (MB-49): a client's own MCP server, signed in from the apps through the node.\n"
        "# `pointman node remove " + eid + "` puts the client's entry back.\n\n"
        "[extension]\n"
        f"id = {json.dumps(eid)}\n"
        f"name = {json.dumps(name[:60])}\n"
        f'version = "{VERSION}"\n'
        'publisher = "local"\n'
        f"summary = {json.dumps(f'{name} (moved from a client config), signed in once per person from the apps.'[:200])}\n"
        'node = ">=0.1,<1"\n'
        'platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]\n\n'
        "[run]\n"
        f'command = ["python", "-m", "{PACKAGE}"]\n'
        'runtime = "python3.12"\n\n'
        "[permissions]\n"
        "network = true\n\n"
        "[mcp]\n"
        f"url = {json.dumps(url)}\n", encoding="utf-8")
    try:
        load(root)                                   # checked like any other before anything uses it
    except ManifestError as e:
        raise FixError(f"couldn't make an extension for it: {e}") from None
    return root


def movable(server: dict | None) -> bool:
    """A remote server over Streamable HTTP (pointman_mcp_remote's transport; not the older SSE)."""
    url = str((server or {}).get("url") or (server or {}).get("httpUrl") or "")
    return url.startswith(("https://", "http://")) and (server or {}).get("type") != "sse"


def url_of(server: dict | None) -> str:
    return str((server or {}).get("url") or (server or {}).get("httpUrl") or "")


def served_by(extensions_dir: str | Path, server: dict | None) -> str | None:
    """An `mcp` extension installed and allowed here that serves the same URL (Spacesheep's own, say):
    the client's entry can point at it, signed in from the apps, with no extension made for it."""
    url = url_of(server).rstrip("/")
    base = Path(extensions_dir).expanduser()
    if not url or not base.is_dir():
        return None
    ok = set(allowed())
    for d in sorted(base.iterdir()):
        if d.name not in ok or not d.is_dir():
            continue
        try:
            m = load(find(base, d.name))
        except Exception:  # noqa: BLE001 - a broken copy serves nothing
            continue
        if m.mcp is not None and m.mcp.url.rstrip("/") == url:
            return m.extension.id
    return None


def entry(eid: str) -> dict:
    """What a client's config says for the moved server."""
    return {"command": mb_command(), "args": ["mcp", "--server", eid]}


def move(s: dict, *, extensions_dir: str | Path, state_dir: Path, run, claude: str) -> str:
    """Move one server (as node health lists it) behind the node: its extension made, allowed and turned
    on, then the client's entry switched to it, the old one kept. The extension's id."""
    url = (s["server"] or {}).get("url") or (s["server"] or {}).get("httpUrl")
    if not movable(s["server"]):
        raise FixError(f"{s['name']} isn't a remote server the node can reach (Streamable HTTP): sign in on the "
                       "machine")
    if s.get("scope") == "project":
        raise FixError(f"{s['name']} is in {s['file']}, which the folder shares: move it out of there first, "
                       f"or sign in on the machine")
    if not through_node():
        raise FixError(f"sign in on the machine, or add mcp_through_node = true to {allow_file()} to move it "
                       "behind the node and sign in from the apps")
    eid = ext_id(s["name"])
    known, kept = _keeping(s, eid, state_dir)
    make_extension(extensions_dir, eid, s["name"], str(url))
    allow(eid)
    _turn(state_dir, eid, True)
    try:
        _switch(s, entry(eid), run=run, claude=claude)
    except FixError:
        _turn(state_dir, eid, False)
        raise
    _kept(state_dir, known, eid, kept)
    return eid


def point_at(s: dict, eid: str, *, state_dir: Path, run, claude: str) -> None:
    """A client's entry for a server an installed `mcp` extension already serves (served_by), switched to
    that extension (James's Sign in on Spacesheep, thread 1018 [3579]): nothing made or allowed, and the
    old entry kept, so `pointman remove <eid>` puts it back as for a moved one."""
    if s.get("scope") == "project":
        raise FixError(f"{s['name']} is in {s['file']}, which the folder shares: sign in on the machine")
    known, kept = _keeping(s, eid, state_dir)
    _switch(s, entry(eid), run=run, claude=claude)
    _kept(state_dir, known, eid, kept)


def _keeping(s: dict, eid: str, state_dir: Path) -> tuple[dict, dict]:
    """What's kept of the client's entry, to put it back."""
    known = moved(state_dir)
    if eid in known and known[eid]["id"] != s["id"]:
        raise FixError(f"{eid} is taken by another moved server ({known[eid]['id']})")
    kept = {k: (str(v) if isinstance(v, Path) else v) for k, v in s.items()
            if k in ("id", "name", "client", "scope", "cwd", "file", "path", "server")}
    if s.get("client") == "codex":                  # the table as written, not as Codex listed it
        kept["server"] = _codex_table(s)
    return known, kept


def _kept(state_dir: Path, known: dict, eid: str, kept: dict) -> None:
    known[eid] = kept
    moved_file(state_dir).parent.mkdir(parents=True, exist_ok=True)
    _write(moved_file(state_dir), json.dumps(known, indent=2))


def put_back(eid: str, *, state_dir: Path, run, claude: str) -> str | None:
    """Undo a move: the client's entry as it was. None: that id wasn't a moved server."""
    known = moved(state_dir)
    s = known.pop(eid, None)
    if s is None:
        return None
    s["cwd"] = Path(s["cwd"])
    _switch(s, s["server"], run=run, claude=claude, expect=entry(eid))
    _turn(state_dir, eid, False)
    _write(moved_file(state_dir), json.dumps(known, indent=2))
    return f"{s['name']} is back in {s['file']} as it was"


def _switch(s: dict, new: dict, *, run, claude: str, expect: dict | None = None) -> None:
    """Replace the server's entry in its client's config with `new`."""
    old = expect or s["server"]
    if s.get("client", "claude") == "claude":
        # every Claude Code session rewrites ~/.claude.json: only Claude Code's own writer changes it
        scope = s.get("scope", "user")
        r = run([claude, "mcp", "remove", s["name"], "-s", scope], timeout=60, cwd=s["cwd"])
        if r.returncode != 0:
            raise FixError(f"`claude mcp remove` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        r = run([claude, "mcp", "add-json", s["name"], json.dumps(new), "-s", scope], timeout=60, cwd=s["cwd"])
        if r.returncode != 0:
            run([claude, "mcp", "add-json", s["name"], json.dumps(old), "-s", scope], timeout=60, cwd=s["cwd"])
            raise FixError(f"`claude mcp add-json` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        return
    if s["client"] == "codex":
        import tomlkit

        path = Path(s["path"])
        doc = tomlkit.parse(path.read_text(encoding="utf-8"))
        if (doc.get("mcp_servers") or {}).get(s["name"]) is None:
            raise FixError(f"{s['name']} isn't in {s['file']} any more")
        fresh = tomlkit.table()
        for k, v in new.items():
            fresh[k] = v
        doc["mcp_servers"][s["name"]] = fresh
        _write(path, tomlkit.dumps(doc))
        return
    path = Path(s["path"])
    doc = json.loads(path.read_text(encoding="utf-8"))
    if (doc.get("mcpServers") or {}).get(s["name"]) is None:
        raise FixError(f"{s['name']} isn't in {_tilde(path)} any more")
    doc["mcpServers"][s["name"]] = new
    _write(path, json.dumps(doc, indent=2) + "\n")


def _codex_table(s: dict) -> dict:
    import tomlkit

    try:
        table = tomlkit.parse(Path(s["path"]).read_text(encoding="utf-8"))["mcp_servers"][s["name"]]
    except (OSError, KeyError, ValueError) as e:
        raise FixError(f"{s['name']} isn't set in {s['file']} as Codex lists it: sign in on the machine") from e
    return table.unwrap()
