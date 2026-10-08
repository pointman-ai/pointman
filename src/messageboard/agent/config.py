"""Mac agent settings, read from ~/.config/message-board/agent.toml (or $MB_AGENT_CONFIG).

`mb agent init` writes a starting file; everything except `server`,
`token` and `root` has a default.
"""

import fnmatch
import os
import re
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from ..env import env

CONFIG_PATH = Path(env("AGENT_CONFIG", "~/.config/message-board/agent.toml")).expanduser()
MAC = sys.platform == "darwin"
# where the agent keeps things: the Mac's usual places, else XDG's (linux)
STATE_DIR = Path(env("AGENT_STATE", "~/Library/Application Support/message-board/agent" if MAC
                     else "~/.local/state/message-board/agent")).expanduser()
CACHE_DIR = Path(env("AGENT_CACHE", "~/Library/Caches/message-board" if MAC else "~/.cache/message-board")).expanduser()
LOG_DIR = Path("~/Library/Logs/message-board" if MAC else "~/.local/state/message-board/logs").expanduser()

EXTENSIONS = {
    "video": {"mp4", "mov", "m4v", "mkv", "webm", "avi", "mts", "mxf"},
    "image": {"png", "jpg", "jpeg", "heic", "heif", "webp", "gif", "tif", "tiff", "psd", "bmp", "svg", "ai", "exr"},
    "audio": {"wav", "mp3", "m4a", "aac", "flac", "aif", "aiff", "ogg", "opus"},
    "model": {"blend", "glb", "gltf", "usdz", "usd", "usda", "usdc", "fbx", "obj"},
    "page": {"html", "htm"},
    "document": {"pdf", "md", "txt"},
}
KIND_OF = {ext: kind for kind, exts in EXTENSIONS.items() for ext in exts}

DEFAULT_IGNORE = [
    ".*",  # .git, .venv, .cache, .DS_Store, ...
    "__pycache__", "node_modules", "*.egg-info", "site-packages",
    # app bundles and project packages: their insides aren't reviewable on their own
    "*.cmproj", "*.tscproj", "*.fcpbundle", "*.app", "*.photoslibrary", "*.logicx",
    "*.blend1", "*.blend@", "~*",
    "review-notes.md",
]


def kind_of(path: str | Path) -> str | None:
    return KIND_OF.get(Path(path).suffix.lower().lstrip("."))


@dataclass
class VideoProfile:
    height: int = 1080   # the proxy's short side, so vertical shorts get the same detail
    bitrate: str = "4M"
    audio_bitrate: str = "160k"


@dataclass
class Rule:
    match: str
    skip: bool = False
    video: VideoProfile | None = None


@dataclass
class AgentConfig:
    server: str
    token: str
    root: Path
    name: str = ""
    admin_token: str = ""      # acts as you; better in the Keychain (`pointman token keep`, MB-270): agents can read this
    projects_token: str = ""   # yours too, but only reads and applies the workspace and project files
    stable_seconds: int = 20
    scan_interval: int = 300
    ignore: list[str] = field(default_factory=lambda: list(DEFAULT_IGNORE))
    auto_documents: set[str] = field(default_factory=lambda: {"pdf"})
    video: VideoProfile = field(default_factory=VideoProfile)
    rules: list[Rule] = field(default_factory=list)
    notes_file: str = "review-notes.md"
    min_free_gb: float = 10.0
    resolve: bool = True
    # dailies: watch `root`, publish what changes, write review notes, drive Resolve. Off (a machine
    # that only runs agents, like linux): sessions, waking, spawning and secrets still work
    dailies: bool = True
    blender: str = "/Applications/Blender.app/Contents/MacOS/Blender"
    keep_awake: str = "while_busy"   # while_busy | always | never
    # render a Resolve preview on its own once the timeline has changed and both it
    # and the Mac's keyboard/mouse have been idle this long (0 = only when asked)
    auto_render_idle_minutes: int = 0     # 0: Resolve previews only when asked (the forum: nothing posts itself)
    # direct uploads to the bucket: parts in flight at once, and their size in MiB
    upload_parallel: int = 16
    upload_part_mb: int = 8
    light_workers: int = 6       # images, audio, pages published side by side (video/3D: one at a time);
                                 # 1 -> 6 at once: 0.27 -> 1.7 MB/s for a folder of images (bench/results)
    # extensions run in their own processes instead of the node's built-in code (docs/dev/extensions.md):
    # ["resolve"] moves the Resolve bridge out. Each is a folder <extensions_dir>/<id> with extension.toml
    extensions: list[str] = field(default_factory=list)
    extensions_dir: str = "~/.local/share/message-board/extensions"
    # each extension's settings on this machine ([extension_settings.opendesign] path = "…"), as its
    # manifest's settings schema says; what's left out takes the manifest's defaults
    extension_settings: dict = field(default_factory=dict)
    # a checkout of the repo whose docs this node publishes through Spacesheep (docs_publish.py): off
    # unless set, since publishing runs the repo's docs/dev/tools/build.py here (the node has the last word)
    docs_repo: str = ""
    # what the Rust node does now, so this one leaves it alone (MB-191's switch, thread 649 [4366]):
    # "dailies" (watching `root`, publishing, and the board's publish and rescan jobs; Resolve and its
    # notes stay), "extensions" (every extension but Resolve: none starts here and none of their jobs
    # is taken), or one extension by its id
    moved: list[str] = field(default_factory=list)
    # the agent.toml it was read from (load()), so follow() can read `moved` again; None when built in code
    path: Path | None = None

    # ---------------------------------------------------------------- rules

    def ignored(self, rel: str) -> bool:
        return any(fnmatch.fnmatch(part, pat) for part in rel.split("/") for pat in self.ignore)

    def rule_for(self, rel: str) -> Rule | None:
        for rule in self.rules:
            if fnmatch.fnmatch(rel, rule.match):
                return rule
        return None

    def video_profile(self, rel: str) -> VideoProfile:
        rule = self.rule_for(rel)
        return rule.video if rule and rule.video else self.video

    def publishable(self, rel: str) -> bool:
        """A file the Mac can turn into something reviewable (and isn't ignored or skipped).
        What's actually published by itself is decided by syncs (see the daemon)."""
        if self.ignored(rel):
            return False
        rule = self.rule_for(rel)
        if rule and rule.skip:
            return False
        kind = kind_of(rel)
        if kind == "document":      # PDFs yes; notes, READMEs and the like stay out of threads
            return Path(rel).suffix.lower().lstrip(".") in self.auto_documents
        return kind is not None


def moved(cfg, part: str) -> bool:
    """Whether the Rust node does this part now (agent.toml's `moved`): "dailies", or an extension by
    its id, which "extensions" covers too, all but Resolve's (it stays with the Resolve thread here
    until it moves by name)."""
    parts = getattr(cfg, "moved", None) or []
    return part in parts or ("extensions" in parts and part not in ("dailies", "resolve"))


def reread_moved(cfg) -> bool:
    """Read agent.toml's `moved` again, so an extension added there while the node runs stops here
    without a restart (extensions' follow() calls it each time round; "dailies" still needs one, as
    their watchers start with the node). True when it changed; a file that can't be read leaves what it
    had, and a config built in code (no path) is left alone."""
    path = getattr(cfg, "path", None)
    if path is None:
        return False
    try:
        got = tomllib.loads(Path(path).read_text(encoding="utf-8")).get("moved", [])
    except (OSError, ValueError):
        return False
    if not isinstance(got, list) or got == cfg.moved:
        return False
    cfg.moved = [str(x) for x in got]
    return True


def _profile(d: dict | None, base: VideoProfile) -> VideoProfile:
    d = d or {}
    return VideoProfile(height=int(d.get("height", base.height)), bitrate=str(d.get("bitrate", base.bitrate)),
                        audio_bitrate=str(d.get("audio_bitrate", base.audio_bitrate)))


def load(path: Path = CONFIG_PATH) -> AgentConfig:
    if not path.exists():
        raise SystemExit(f"No agent config at {path}. Run `pointman node setup` (or `pointman core setup-local`).")
    d = tomllib.loads(path.read_text(encoding="utf-8"))
    base = _profile(d.get("video"), VideoProfile())
    cfg = AgentConfig(server=d["server"].rstrip("/"), token=d["token"], root=Path(d["root"]).expanduser())
    cfg.path = path
    cfg.name = d.get("name", os.uname().nodename.split(".")[0])
    cfg.video = base
    for key in ("stable_seconds", "scan_interval", "notes_file", "min_free_gb", "resolve", "blender", "keep_awake", "dailies",
                "auto_render_idle_minutes", "upload_parallel", "upload_part_mb", "admin_token", "projects_token", "light_workers",
                "extensions", "extensions_dir", "docs_repo", "extension_settings", "moved"):
        if key in d:
            setattr(cfg, key, d[key])
    if "ignore" in d:
        cfg.ignore = list(d["ignore"])
    cfg.ignore += d.get("extra_ignore", [])
    if "auto_documents" in d:
        cfg.auto_documents = set(d["auto_documents"])
    cfg.rules = [Rule(match=r["match"], skip=bool(r.get("skip", False)),
                      video=_profile(r["video"], base) if "video" in r else None)
                 for r in d.get("rules", [])]
    return cfg


TEMPLATE = """\
# Message Board Mac agent: publishes new work under `root` to the board (the "dailies").
server = "{server}"
token = "{token}"
root = "{root}"

# A file is published once its size and modified time have held still this long
# (so OBS recordings and renders in progress are left alone until they finish).
stable_seconds = 20
# Full rescan interval in seconds. File system events catch most changes sooner.
scan_interval = 300

# Nothing publishes by itself: a folder or file someone syncs from the board posts
# when it changes, and `pointman push <path>` or share_file publishes one now. Video, images,
# audio, pages and 3D models can be published; of documents, only these extensions.
auto_documents = ["pdf"]

# Folder or file names to skip anywhere in the tree (shell-style patterns).
extra_ignore = []

# Comments from the app are written to <project>/{notes_file}
# so Claude sessions and you can read them. Set to "" to turn off.
notes_file = "review-notes.md"

# DaVinci Resolve: render a preview of the open timeline by itself once the edit
# has changed and nobody has touched the timeline or the Mac for this many
# minutes (so it never interrupts you mid-edit). 0 = only when asked from the app.
auto_render_idle_minutes = 0

# Video proxies: the short side is scaled down to `height`; HEVC via VideoToolbox.
[video]
height = 1080
bitrate = "4M"

# Raw camera footage is long and heavy: smaller proxies.
[[rules]]
match = "*/raw/*"
video = {{ height = 720, bitrate = "2500k" }}

# Stock library: uncomment so it never publishes, even in a synced folder.
# [[rules]]
# match = "assets/*"
# skip = true
"""


def set_name(path: Path, name: str) -> None:
    """agent.toml's top-level `name` (`pointman init --node`): before its first table, where TOML reads it as
    the file's own. Appended at the end it went under the template's `[[rules]]`, and the node kept the
    hostname (rssetup, thread 4740 [4785])."""
    lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
    def first_table() -> int:
        return next((i for i, ln in enumerate(lines) if ln.lstrip().startswith("[")), len(lines))
    lines = [ln for i, ln in enumerate(lines) if i >= first_table() or not re.match(r"\s*name\s*=", ln)]
    lines[first_table():first_table()] = ["# this node, as `--node` names it\n", f'name = "{name}"\n', "\n"]
    path.write_text("".join(lines), encoding="utf-8")


def write_template(path: Path, *, server: str, token: str, root: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(TEMPLATE.format(server=server, token=token, root=root, notes_file="review-notes.md"),
                    encoding="utf-8")
    path.chmod(0o600)
