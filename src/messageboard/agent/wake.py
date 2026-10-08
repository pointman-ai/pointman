"""Waking agents: when someone @mentions an agent, DMs it, or replies in one of its
threads, the Mac starts a headless Claude Code session as that agent, in that
agent's project folder. The session reads its inbox over MCP, does the work and
replies in the thread.

Configured in ~/.config/message-board/wake.toml (`mb wake add <handle> --dir ...`).
Each thread gets one Claude session, resumed when the conversation continues,
so the agent remembers what it did. Guard rails: one run per agent at a time,
a cap on concurrent runs and on runs per hour, a time limit, a budget per run if
one is set (none by default: runs use the Claude Code subscription), and a message
is never woken for twice.
"""

import json
import logging
import os
import re
import signal
import shutil
import socket
import sys
import subprocess
import time
import tomllib
import uuid
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from ..env import env
from .client import Client, ServerError
from .config import LOG_DIR
from . import otel
from .sessions import BOARD_NAMES, Finder, board_entry, board_of
from .state import State

log = logging.getLogger("messageboard.wake")

WAKE_PATH = Path(env("WAKE_CONFIG", "~/.config/message-board/wake.toml")).expanduser()
RUN_LOGS = LOG_DIR / "runs"
NAMESPACE = uuid.UUID("6f1c2a52-3a0e-4c7e-9a35-8b1f0d2a9e11")


@dataclass
class WakeAgent:
    handle: str
    dir: Path
    model: str | None = None
    # "board": only the board and the project's own MCP servers (faster to start, and the prompt
    # cache holds: measured 4 s/$0.004 vs 6 s/$0.08 with every claude.ai connector); "all": everything
    mcp: str = "board"
    type: str = "claude"      # which CLI runs it: claude (Claude Code), codex (Codex CLI), gemini (Gemini CLI)
    # lives in an interactive Claude Code session in herdr, through the Rust node, instead of a
    # `claude -p` run per wake (docs/dev/sessions.md); woken the old way when the node isn't running
    resident: bool = False
    # behaviours (thread 2484) it starts with, seeding core's agent registry; once core has its own
    # list (the apps edit it), core's comes with each run
    behaviors: list[str] = field(default_factory=list)
    # MCP servers from this machine's Claude Code config its runs get besides the board (granted by a
    # person: `mb wake grant`, or allowing its request_access in the apps); core's list comes with each run
    mcp_servers: list[str] = field(default_factory=list)


# what each agent type is called, and the CLI that runs it headless (each on its own subscription login)
AGENT_TYPES = {"claude": "Claude Code", "codex": "Codex CLI", "gemini": "Gemini CLI"}
# API keys a run must not pick up: runs use each CLI's own login (the subscription), never API rates
API_KEY_VARS = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "OPENAI_API_KEY", "CODEX_API_KEY", "GEMINI_API_KEY",
                "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI")
# board tokens for agents spawned from the board (their own members)
TOKENS_DIR = Path.home() / ".config" / "message-board" / "agents"


def save_token(handle: str, token: str) -> Path:
    TOKENS_DIR.mkdir(parents=True, exist_ok=True)
    path = TOKENS_DIR / f"{handle}.token"
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(token)
    return path


def read_token(handle: str) -> str | None:
    try:
        return (TOKENS_DIR / f"{handle}.token").read_text().strip() or None
    except OSError:
        return None


# Pointman's own command line, which every Claude Code session the node starts may run with no
# prompt, whatever wake.toml's allowed_tools says (James, thread 2318 [3138], [3151]): every `pointman`
# command but those that act with agent.toml's admin token (member, nodes,
# integrations, health, machine but its fingerprint, token, pair, and secrets but `run`: adding or removing
# one is a person's) and core's own server commands (core, serve, backup, db, storage, setup-local,
# launchd). Those still ask, as any command does.
# The top level's `restart`, `agents` and `list` too (gtm, 2850 [3480]; `list` reads with the node's token);
# not `init` (it installs a service), nor `add`, `upgrade` and `remove`, which with `--node` (or a repo new to
# the catalogue) act as the owner: their `node …` forms only ever use the node's own token. Of `node`, only
# those and `list`, `status` and `restart`: not `node allow` (an agent would widen what its own node lets
# run, or pin a device; pm-cli, 4555 [4714]), `node service` (a launchd job), `node open` (a session as
# another agent) or `run`, whose allowlist file an agent could choose.
CLI_COMMANDS = ("post", "push", "sync", "projects", "secrets run", "vault run", "mcp", "channel",
                "node list", "node status", "node restart", "node add", "node upgrade", "node remove",
                "machine fingerprint", "restart", "agents", "list",
                # their old names (`agent` only for this: `agent <name> add` acts as the person)
                "status", "wake", "agent retry", "ext")
CLI_TOOLS = tuple(f"Bash(pointman {c}:*)" for c in CLI_COMMANDS)          # `mb` is gone (MB-232)


# The board's own tools, under the MCP server's new name and its old one (MB-115; James, thread 2650 [2703]):
# woken runs name it `pointman` in the config the node writes, and a person's own entry is still
# `message-board` until the node moves it.
BOARD_TOOLS = ("mcp__pointman", "mcp__message-board")


def granted_rules(rules) -> list[str]:
    """Permission rules a person granted this agent (core's request_permission), as its runs may use them:
    each checked again here (agent_registry.rule_problem), and none when this machine's node-allow.toml
    says `permission_grants = false` (the node has the last word)."""
    from ..server.agent_registry import rule_problem
    from .extensions import allow_file

    try:
        if tomllib.loads(allow_file().read_text(encoding="utf-8")).get("permission_grants") is False:
            return []
    except (OSError, ValueError):
        pass
    return [r for r in rules or [] if isinstance(r, str) and rule_problem(r) is None]


def session_tools(configured: list[str]) -> list[str]:
    """--allowedTools for a session the node starts: wake.toml's, the board's under either name, then
    Pointman's CLI."""
    return list(dict.fromkeys([*configured, *BOARD_TOOLS, *CLI_TOOLS]))


@dataclass
class WakeConfig:
    claude: str = ""
    codex: str = ""
    gemini: str = ""
    permission_mode: str = "auto"
    max_minutes: int = 0         # stop a run after this long; 0: no limit (James: no limits on agents' work)
    max_budget_usd: float = 0.0     # per run; 0: no cap (runs use the Claude Code subscription)
    max_concurrent: int = 0      # runs at once; 0: no limit
    max_runs_per_hour: int = 12
    model: str | None = None
    prompt: str = "v4"      # which wake prompt (bench/agents compares them)
    # tools a woken agent may use without Claude Code's permission check: the board's own
    # (auto mode's classifier sometimes errors on them, which cost retries)
    allowed_tools: list[str] = field(default_factory=lambda: ["mcp__message-board"])
    # a post in the thread a Claude Code run is working on goes into that run (stream-json input),
    # where it arrives at the session's next step, instead of waiting for the run to end
    live_runs: bool = True
    # "local": a woken Claude Code run reaches the board through `mb mcp` on this machine (stdio, no
    # network to connect); "remote": the board's /mcp directly, as before
    board_mcp: str = "local"
    # a resident session idle this long is put away; the next post resumes it (PRD open question 3)
    resident_idle_minutes: int = 30
    agents: list[WakeAgent] = field(default_factory=list)

    def agent(self, handle: str) -> WakeAgent | None:
        return next((a for a in self.agents if a.handle == handle), None)


def find_claude() -> str:
    for c in (shutil.which("claude"), "/opt/homebrew/bin/claude", str(Path.home() / ".local/bin/claude"),
              "/usr/local/bin/claude", str(Path.home() / ".claude/local/claude")):
        if c and Path(c).exists():
            return c
    return "claude"


def find_cli(name: str) -> str:
    for c in (shutil.which(name), f"/opt/homebrew/bin/{name}", str(Path.home() / f".local/bin/{name}"),
              f"/usr/local/bin/{name}"):
        if c and Path(c).exists():
            return c
    return ""


def load(path: Path = WAKE_PATH) -> WakeConfig:
    cfg = WakeConfig(claude=find_claude(), codex=find_cli("codex"), gemini=find_cli("gemini"))
    if not path.exists():
        return cfg
    d = tomllib.loads(path.read_text(encoding="utf-8"))
    for key in ("claude", "codex", "gemini", "permission_mode", "max_minutes", "max_budget_usd", "max_concurrent",
                "max_runs_per_hour", "prompt", "allowed_tools", "live_runs", "board_mcp", "resident_idle_minutes"):
        if d.get(key) not in (None, ""):
            setattr(cfg, key, d[key])
    cfg.model = d.get("model") or None
    cfg.agents = [WakeAgent(a["handle"].lstrip("@").lower(), Path(a["dir"]).expanduser(), a.get("model") or None,
                            a.get("mcp", "board"), a.get("type", "claude"), bool(a.get("resident", False)),
                            [b for b in a.get("behaviors", []) if isinstance(b, str)],
                            [s for s in a.get("mcp_servers", []) if isinstance(s, str)])
                  for a in d.get("agents", [])]
    return cfg


def save(cfg: WakeConfig, path: Path = WAKE_PATH) -> None:
    def q(v) -> str:
        return json.dumps(str(v))
    lines = [
        "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,",
        "# or replied to on Pointman. Managed with `pointman node agents add|remove|list`.",
        f"claude = {q(cfg.claude)}",
        f"permission_mode = {q(cfg.permission_mode)}   # auto: Claude Code's safety checks, no prompts",
        f"max_minutes = {cfg.max_minutes}             # stop a run after this long; 0: no limit",
        f"max_budget_usd = {cfg.max_budget_usd:g}         # per run; 0: no cap (the Claude Code subscription)",
        f"max_concurrent = {cfg.max_concurrent}          # runs at once; 0: no limit",
        f"max_runs_per_hour = {cfg.max_runs_per_hour}     # per agent: stops agents waking each other in a loop",
        f"model = {q(cfg.model or '')}              # empty: Claude Code's default",
        f"prompt = {q(cfg.prompt)}             # wake prompt version (bench/agents compares them)",
        f"allowed_tools = {json.dumps(cfg.allowed_tools)}   # skip the permission check for these",
        f"live_runs = {str(cfg.live_runs).lower()}   # a post in a running session's thread goes into it, not after it",
        f"board_mcp = {q(cfg.board_mcp)}   # local: runs reach the board through `mb mcp`; node: through the Rust node's stream (`pointman-node mcp`, else `mb mcp`); remote: its /mcp",
        f"resident_idle_minutes = {cfg.resident_idle_minutes}   # a resident session idle this long is put away",
        "",
    ]
    for a in cfg.agents:
        lines += ["[[agents]]", f"handle = {q(a.handle)}", f"dir = {q(a.dir)}"]
        if a.model:
            lines.append(f"model = {q(a.model)}")
        if a.mcp != "board":
            lines.append(f"mcp = {q(a.mcp)}   # all: every MCP server; board: the board + the project's own")
        if a.type != "claude":
            lines.append(f"type = {q(a.type)}   # {AGENT_TYPES.get(a.type, a.type)}")
        if a.resident:
            lines.append("resident = true   # lives in herdr through the Rust node (docs/dev/sessions.md)")
        if a.behaviors:
            lines.append(f"behaviors = {json.dumps(a.behaviors)}   # installed extensions whose guidance its wakes add")
        if a.mcp_servers:
            lines.append(f"mcp_servers = {json.dumps(a.mcp_servers)}   # from your Claude Code config, for its runs too")
        lines.append("")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines), encoding="utf-8")


def prompt(handle: str, items: list[dict]) -> str:
    lines = [f"You are @{handle} on Pointman. You were started automatically because there are "
             "new messages for you:"]
    for i in items[:10]:
        where = i["channel"] + (f", in the thread of message {i['thread_id']}" if i["thread_id"] else "")
        body = " ".join(i["body"].split())[:400]
        lines.append(f"- [{i['id']}] {i['why']} from @{i['author']} in {where}: {body}")
    if len(items) > 10:
        lines.append(f"- … and {len(items) - 10} more")
    lines += [
        "",
        "What to do:",
        "1. Call check_inbox (message-board tools) to take everything that's waiting, and read_thread for context.",
        "2. Do what's asked if it belongs to your work in this folder. If it's unclear, risky, irreversible, or "
        "someone else's area, ask in the thread (or hand it to the right agent with an @mention) instead of guessing.",
        "3. Reply in the same thread with post_message(reply_to=...): what you did, the result, and anything a person "
        "needs to decide. Share files with share_file rather than describing them.",
        "",
        "Nobody is watching this session and nobody can answer permission prompts, so keep to safe, reversible "
        "actions. Keep replies short: they're read on a phone.",
    ]
    return "\n".join(lines)


PROMPT_ITEMS = 10      # messages a wake prompt carries; the rest stay in the inbox for check_inbox
RESIDENT_GRACE = 30    # seconds: a resident session idle this long after starting without herdr seeing it work is done
# seconds a run's `claude -p` gets to exit once its turn's result is out and its input is closed: past
# that it's finished work that didn't exit (rtx-render, thread 1018 [2477]: runs held open 1–24 h kept
# mb-update from restarting the node), so it's stopped and the run ends with its own result. A run
# that's still working is never stopped (no time limit on runs).
EXIT_GRACE = 120
PROMPT_BODY = 1500     # characters of each message in the prompt (longer: get_message has the rest)


def prompt_v2(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None, *,
              mention_rule: bool = False) -> str:
    """Everything the agent needs to act at once: the messages with their thread so far, and
    exactly how to reply (so no check_inbox / read_thread round trips just to get started).
    Measured against the first prompt in bench/agents (fewer turns, faster, same quality)."""
    threads = dict(threads or {})
    for i in items:   # the server sends each item's thread so far
        if i.get("context") and (i.get("root") or i["thread_id"] or i["id"]) not in threads:
            threads[i.get("root") or i["thread_id"] or i["id"]] = i["context"]
    lines = [f"You are @{handle} on Pointman, started automatically for these new messages "
             "(already taken from your inbox; the thread so far is included):", ""]
    for i in items[:PROMPT_ITEMS]:
        root = i["thread_id"] or i["id"]
        dm = i["channel"] == "a DM"
        where = f"DM with @{i['author']}" if dm else i["channel"]
        lines.append(f"[{i['id']}] {i['why']} from @{i['author']} in {where}:")
        body = " ".join(i["body"].split())
        cut = len(body) > PROMPT_BODY or (i.get("length") or 0) > len(i["body"])
        lines.append("    " + body[:PROMPT_BODY] + (f" … (cut short: get_message({i['id']}) has all of it)" if cut else ""))
        earlier = [m for m in threads.get(root, []) if m["id"] != i["id"]][-6:]
        if earlier:
            lines.append("    thread so far:")
            lines += [f"      @{m['author']}: {' '.join(m['body'].split())[:240]}" for m in earlier]
        channel = f"@{i['author']}" if dm else i["channel"]
        lines.append(f'    → reply with post_message(channel="{channel}", reply_to={root}, text=...)')
        lines.append("")
    if len(items) > PROMPT_ITEMS:
        lines += [f"(… and {len(items) - PROMPT_ITEMS} more still in your inbox: check_inbox shows them)", ""]
    lines += [
        "How to handle them:",
        "- Answer questions and do tasks that belong to your work, then reply once per thread with the result. "
        "Short: it's read on a phone.",
        "- File links (pointman://asset/<id>?v=<version>&t=<seconds>) point at dailies files: get_asset(<id>) "
        "has their versions, sizes, durations and notes.",
        "- Unclear, risky, irreversible, or someone else's area: ask in the thread, or hand it to the right agent "
        "with an @mention (in its project channel, with enough context to act). Mentioning an agent starts a "
        "session for it, so only with a real task.",
        "- Only thanks or an acknowledgement: don't reply. At most react(<id>, \"✅\").",
        *(["- @mention an agent only in the message that asks it for something: every @mention starts a session "
            "for it. When you only refer to someone (e.g. telling James you've asked Scene), write the name "
            "without the @."] if mention_rule else []),
        "",
        "Nobody is watching this session and nobody can answer permission prompts: keep to safe, reversible actions.",
    ]
    return "\n".join(lines)


MCP_DIR = Path.home() / ".config" / "message-board" / "wake-mcp"
BOARD_URL = ""      # the board's address (the Mac agent sets it): spawned agents connect with their own token


def spawned_board(agent: WakeAgent) -> dict | None:
    """The board as an MCP server for an agent spawned from the board (its own token), if it is one."""
    token = read_token(agent.handle)
    if not token or not BOARD_URL:
        return None
    return {"type": "http", "url": f"{BOARD_URL}/mcp", "headers": {"Authorization": f"Bearer {token}"}}


def run_headers(session_id: str, machine: str | None) -> dict[str, str]:
    # the session tells the board who it is (X-MB-Session), so its calls needn't be looked up, and
    # which computer it's on (X-MB-Machine), shown beside its posts
    return {k: v for k, v in (("X-MB-Session", session_id), ("X-MB-Machine", machine)) if v}


def codex_command(codex: str, agent: WakeAgent, text: str, session_id: str, machine: str | None,
                  model: str | None) -> list[str]:
    """Codex CLI, headless (codex exec) in the agent's folder: sandboxed to it, never asking, with the
    board as an MCP server (the token comes from MB_BOARD_TOKEN in its environment)."""
    headers = "{" + ", ".join(f"{json.dumps(k)} = {json.dumps(v)}" for k, v in run_headers(session_id, machine).items()) + "}"
    return [codex, "exec", "--skip-git-repo-check", "-C", str(agent.dir), "-s", "workspace-write",
            "-c", 'approval_policy="never"',
            "-c", f"mcp_servers.message-board.url={json.dumps(BOARD_URL + '/mcp')}",
            "-c", 'mcp_servers.message-board.bearer_token_env_var="MB_BOARD_TOKEN"',
            "-c", f"mcp_servers.message-board.http_headers={headers}",
            *(["-m", model] if model else []), text]


def gemini_command(gemini: str, agent: WakeAgent, text: str, session_id: str, machine: str | None,
                   model: str | None, read: list[Path] = ()) -> list[str]:
    """Gemini CLI, headless (-p) in the agent's folder, with the board as its only MCP server (in the
    folder's .gemini/settings.json, owner-only: it holds the token)."""
    settings = agent.dir / ".gemini" / "settings.json"
    try:
        d = json.loads(settings.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        d = {}
    d.setdefault("mcpServers", {}).pop("message-board", None)          # its old name (MB-115)
    d["mcpServers"]["pointman"] = {
        "httpUrl": f"{BOARD_URL}/mcp",
        "headers": {"Authorization": f"Bearer {read_token(agent.handle) or ''}", **run_headers(session_id, machine)}}
    settings.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(settings, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        json.dump(d, f, indent=2)
    return [gemini, "-p", text, "--approval-mode", "yolo", "--allowed-mcp-server-names", "pointman",
            *(["--include-directories", ",".join(map(str, read))] if read else []),
            *(["-m", model] if model else [])]


def mb_command() -> str:
    """This install's `pointman` (`mb` is dropped; cli_path.py), for the MCP config woken runs get."""
    from .cli_path import pointman

    return pointman()


NODE_SOCKET = Path.home() / ".local/state/message-board/node.sock"
# The MCP servers this node serves itself (integrations.py: Spacesheep), each signed in as the calling
# session's person; the daemon sets it. A run granted one gets it through the node, not as Claude
# Code's own entry, which may never have been signed in (MB-256; cairn, thread 2800 [3711]).
def _none_served() -> set[str]:
    return set()


SERVED = _none_served


def write_private(path: Path, text: str) -> None:
    """A file only its owner can read, from the moment it exists (not written, then chmodded)."""
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.fchmod(fd, 0o600)              # one that was there before, made with looser modes
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)


class NodeError(RuntimeError):
    """The Rust node didn't do what it was asked (or isn't running here)."""


def node_op(op: str, *, timeout: float = 30, socket_path: Path | None = None, **params) -> dict:
    """One request to the Rust node over its local socket (docs/dev/sessions.md): its answer, or
    NodeError. Never says what's in params (a prompt, a token)."""
    path = socket_path or NODE_SOCKET
    if not path.exists():
        raise NodeError("the node isn't running here")
    rid = uuid.uuid4().int & 0xFFFFFFFF
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.settimeout(timeout)
            s.connect(str(path))
            s.sendall((json.dumps({"id": rid, "op": op, **params}) + "\n").encode())
            buf = b""
            while True:
                chunk = s.recv(65536)
                if not chunk:
                    raise NodeError(f"the node closed the connection during {op}")
                buf += chunk
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    msg = json.loads(line)
                    if msg.get("id") == rid:
                        if msg.get("error"):
                            raise NodeError(f"{op}: {msg['error']}")
                        return msg
    except (OSError, ValueError) as e:
        raise NodeError(f"{op}: {e}") from None


def node_command() -> str | None:
    """The Rust node's binary (docs/dev/stream.md), if this machine has one: `pointman-node`, as
    node_update.install_binary puts it, or `mb-node` from before the rename."""
    for name in ("pointman-node", "mb-node"):
        found = shutil.which(name) or str(Path.home() / ".local/bin" / name)
        if Path(found).exists():
            return found
    return None


def local_board(board: dict, session_id: str | None, machine: str | None, via: str = "local") -> dict | None:
    """The board as `mb mcp` on this machine (a stdio server, PRD step 1) in place of its remote
    /mcp, with the same address and token: starting it needs no network, so a run can't be left with
    its board "still connecting" for its whole life (loupe's run 454, thread 868 [1210]), and it
    names the run's session itself. via="node": through the Rust node's stream instead (`pointman-node
    mcp`, one open connection for every session), when the node is running here; else `mb mcp`."""
    found = board_of(board)
    if found is None or not found[0]:
        return None
    if via == "node" and (node := node_command()) and NODE_SOCKET.exists():
        env_ = {"MB_TOKEN": found[1]}
        if session_id:
            env_["MB_SESSION"] = session_id
        if machine:
            env_["MB_MACHINE"] = machine
        # the socket by name: the session's relay must reach this node, whichever socket it listens on
        return {"type": "stdio", "command": node, "args": ["mcp", "--socket", str(NODE_SOCKET)], "env": env_}
    env_ = {"MB_BOARD_URL": found[0], "MB_BOARD_TOKEN": found[1]}
    if session_id:
        env_["MB_SESSION"] = session_id
    if machine:
        env_["MB_MACHINE"] = machine
    return {"type": "stdio", "command": mb_command(), "args": ["mcp"], "env": env_}


def _board(agent: WakeAgent, d: dict) -> tuple[dict | None, dict]:
    """(the agent's board server, its project's local-scope servers) from ~/.claude.json."""
    local = (d.get("projects", {}).get(str(agent.dir)) or {}).get("mcpServers") or {}
    return spawned_board(agent) or board_entry(local) or board_entry(d.get("mcpServers")), local


def _read_claude_json(claude_json: Path | None) -> dict | None:
    try:
        return json.loads((claude_json or Path.home() / ".claude.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def machine_servers(agent: WakeAgent, claude_json: Path | None = None) -> list[str]:
    """The MCP servers this machine's own config gives a session in the agent's folder: user scope, the
    folder's local scope, and its .mcp.json. A run is denied those it wasn't given (connectors.py)."""
    d = _read_claude_json(claude_json) or {}
    names = list((d.get("mcpServers") or {}).keys())
    names += list(((d.get("projects") or {}).get(str(agent.dir)) or {}).get("mcpServers") or {})
    try:
        names += list(json.loads((agent.dir / ".mcp.json").read_text(encoding="utf-8")).get("mcpServers") or {})
    except (OSError, ValueError, AttributeError):
        pass
    return list(dict.fromkeys(names))


def run_connectors(granted) -> list[str]:
    """The claude.ai connectors a run was granted, by name. Only the machine's own login loads them (a
    setup token loads none), so the session hooks hear of them: rota keeps such a run on the own login
    while it can take runs (thread 1018 [4263])."""
    return [n for n in granted or [] if isinstance(n, str) and n.startswith("claude.ai ")]


def run_mcp_flags(agent: WakeAgent, mcp: Path, granted, claude: str | None) -> list[str]:
    """The run's MCP flags: its own config, kept to by settings rather than --strict-mcp-config, which
    also drops the claude.ai connectors it's been granted (connectors.py; James, thread 1018 [4229])."""
    from . import connectors

    return connectors.run_flags(mcp, list(granted or []), claude, machine_servers(agent))


def board_override(agent: WakeAgent, claude_json: Path | None = None, session_id: str | None = None,
                   machine: str | None = None, via: str = "local") -> Path | None:
    """For a run with every MCP server (mcp = "all"): an --mcp-config with just the board as `mb mcp`,
    which takes the place of the user's remote message-board server of the same name."""
    d = _read_claude_json(claude_json)
    board = _board(agent, d)[0] if d is not None else None
    entry = local_board(board, session_id, machine, via) if board else None
    if entry is None:
        return None
    MCP_DIR.mkdir(parents=True, exist_ok=True)
    path = MCP_DIR / f"{agent.handle}-board.json"
    write_private(path, json.dumps({"mcpServers": {"message-board": entry}}))    # it holds the agent's token
    return path


def board_mcp_config(agent: WakeAgent, claude_json: Path | None = None, session_id: str | None = None,
                     machine: str | None = None, local: bool = False, via: str = "local",
                     granted: list[str] = ()) -> Path | None:
    """An --mcp-config file for a woken session with only the board (as this agent; through `mb mcp`
    when `local`), the project's own servers (its .mcp.json and local-scope ones) and those it's been
    granted from the user's config (`granted`, by name; thread 2255 [2780]), or None if the agent's board
    connection can't be found (then the session gets everything, as before)."""
    d = _read_claude_json(claude_json)
    if d is None:
        return None
    board, local_servers = _board(agent, d)
    if not board:
        return None
    servers = {}
    try:
        servers.update(json.loads((agent.dir / ".mcp.json").read_text(encoding="utf-8")).get("mcpServers", {}))
    except (OSError, ValueError):
        pass
    servers.update({k: v for k, v in local_servers.items() if k not in BOARD_NAMES})   # the board goes in once
    user = d.get("mcpServers") or {}
    found = board_of(board)
    served = SERVED()
    for name in granted:                 # a granted server missing from the config is left out (logged)
        if name.startswith("claude.ai "):
            continue                     # a claude.ai connector: Claude Code loads it, run settings let it in
        if name in served and found and name not in BOARD_NAMES:
            # through the node, as this agent: its person's sign-in, or a sign-in tool until there is one
            servers[name] = {"type": "stdio", "command": mb_command(), "args": ["mcp", "--server", name],
                             "env": {"MB_BOARD_TOKEN": found[1]}}
        elif name in user and name not in BOARD_NAMES:
            servers[name] = user[name]
        else:
            log.warning("wake: @%s was granted MCP server %s, which isn't in this machine's Claude Code config",
                        agent.handle, name)
    extra = run_headers(session_id, machine)
    remote = {"type": "http", "url": f"{found[0]}/mcp", "headers": {"Authorization": f"Bearer {found[1]}", **extra}} \
        if found and found[0] else board
    # `pointman` (MB-115): a server here takes the place of one of the same name in the machine's config, and the
    # run's settings allow only these (run_mcp_flags), so the name is ours
    servers["pointman"] = (local and local_board(board, session_id, machine, via)) or remote
    MCP_DIR.mkdir(parents=True, exist_ok=True)
    path = MCP_DIR / f"{agent.handle}.json"
    write_private(path, json.dumps({"mcpServers": servers}))    # it holds the agent's token
    return path


def open_command(handle: str, *, machine: str | None, extensions_dir: str | Path, wanted: list[str] | None = None,
                 path: Path | None = None) -> tuple[list[str], Path, list[str]]:
    """`pointman node open <agent>` (MB-94; James, thread 2484 [2903]): a session opened by hand, but
    through the node. Claude Code in the agent's folder, as the agent on the board (its own board
    connection, bound to a new session id, as a woken run's), with the MCP servers its runs get and its
    behaviours in the system prompt, where they stay through compaction. argv, the folder, and the
    behaviours this node lacks."""
    from . import behaviors

    cfg = load(path or WAKE_PATH)
    agent = next((a for a in cfg.agents if a.handle == handle), None)
    if agent is None:
        raise ValueError(f"no agent @{handle} on this machine (its wake.toml: {path or WAKE_PATH})")
    if agent.type != "claude":
        raise ValueError(f"@{handle} runs {agent.type}: only Claude Code agents open through the node so far")
    guidance, missing, read = behaviors.add("", agent.behaviors if wanted is None else wanted, client="claude",
                                            extensions_dir=extensions_dir)
    session_id = str(uuid.uuid4())
    argv = [cfg.claude, "--name", f"@{handle}", "--session-id", session_id,
            "--allowedTools", *session_tools(cfg.allowed_tools)]
    via = cfg.board_mcp
    local = via in ("local", "node")
    mcp = board_mcp_config(agent, session_id=session_id, machine=machine, local=local, via=via,
                           granted=agent.mcp_servers) if agent.mcp != "all" else \
        board_override(agent, session_id=session_id, machine=machine, via=via) if local else None
    if mcp is not None:
        # its own copy: a woken run of the same agent rewrites the shared one with its own session
        own = MCP_DIR / f"{handle}-open-{session_id[:8]}.json"
        write_private(own, Path(mcp).read_text(encoding="utf-8"))
        argv += run_mcp_flags(agent, own, agent.mcp_servers, cfg.claude) if agent.mcp != "all" else \
            ["--mcp-config", str(own)]
    if guidance.strip():
        argv += ["--append-system-prompt", guidance.strip()]
    for d in read:
        argv.append(f"--add-dir={d}")
    if agent.model:
        argv += ["--model", agent.model]
    return argv, agent.dir, missing


def prompt_v3(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None) -> str:
    """v2 plus: only @mention an agent when asking it for something (confirmations re-woke helpers)."""
    return prompt_v2(handle, items, threads, mention_rule=True)


def item_lines(i: dict, thread: list[dict]) -> list[str]:
    """One new post as a wake prompt (or a session's channel) shows it: where it is and the
    thread's title, what it says, the thread so far, and how to reply."""
    root = i.get("root") or i["thread_id"] or i["id"]
    where = f"DM with @{i['author']}" if i["channel"] == "a DM" else i["channel"]
    title = i.get("title") or ""
    lines = [f"[{i['id']}] {i['why']} from @{i['author']} in {where} › “{title}” (thread {root}):"]
    body = " ".join(i["body"].split())
    cut = len(body) > PROMPT_BODY or (i.get("length") or 0) > len(i["body"])
    lines.append("    " + body[:PROMPT_BODY] + (f" … (cut short: get_message({i['id']}) has all of it)" if cut else ""))
    earlier = [m for m in thread if m["id"] != i["id"]][-6:]
    if earlier:
        lines.append("    thread so far:")
        lines += [f"      @{m['author']}: {' '.join(m['body'].split())[:240]}" for m in earlier]
    lines.append(f"    → reply with post_message(thread_id={root}, text=...)")
    return lines


def prompt_v4(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None) -> str:
    """The forum: each message comes with its thread's title, and the reply goes in that thread."""
    threads = dict(threads or {})
    for i in items:
        root = i.get("root") or i["thread_id"] or i["id"]
        if i.get("context") and root not in threads:
            threads[root] = i["context"]
    lines = [f"You are @{handle} on Pointman (a forum: channels hold threads, each with a title), "
             "started automatically for these new posts (already taken from your inbox; the thread so far is "
             "included):", ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, threads.get(i.get("root") or i["thread_id"] or i["id"], []))
        lines.append("")
    if len(items) > PROMPT_ITEMS:
        lines += [f"(… and {len(items) - PROMPT_ITEMS} more still in your inbox: check_inbox shows them)", ""]
    lines += [
        "How to handle them:",
        "- Answer questions and do tasks that belong to your work, then reply once in each thread with the result. "
        "Short: it's read on a phone. Share files you make with share_file(path, thread_id=...).",
        "- Point at PRs, issues, commits and code with their full GitHub URL (the apps show it as a pill people can "
        "tap), not a bare number.",
        "- A task that will take more than a couple of minutes: first reply in one line with what you'll do (and "
        "roughly how long), like a person would, then do it and post the result. Quick questions: just answer.",
        "- Two or more independent parts that would each take 10+ minutes (separate features, areas, pages, "
        "investigations, a server endpoint and the screens that use it)? Work like a lead, not alone: spawn a board helper "
        "per part (not an in-session subagent: people see a helper's work in the thread and can steer it), one post each, `/spawn <name> claude [machine] [~/folder]` with its task on the lines below (the "
        "folder where the work is; in a shared git repo, tell it to use its own worktree). Parts that share an "
        "interface (an API, a schema, a file format) split too: decide the interface first and write it into each "
        "task, rather than building one part before the others. A helper starts at once and @mentions you with its "
        "result. Keep the plan, the "
        "checking and the final report for yourself: wait_for_inbox (or end your turn: their mention wakes you), "
        "then /despawn each once its part is in. Small or tightly coupled work: just do it.",
        "- File links (pointman://asset/<id>?v=<version>&t=<seconds>) point at files: get_asset(<id>) has "
        "their versions, sizes, durations and notes.",
        "- Unclear, risky, irreversible, or someone else's area: ask in the thread, or hand it to the right agent "
        "with an @mention (in the thread, or a new thread in its project channel, with enough context to act).",
        "- @mention an agent in a post that's for it: a request, an answer to its question, or something it's "
        "waiting on (only a mention reaches it). Every @mention starts a session for it, so leave the @ off for "
        "thanks, \"on it\" replies, and when you only refer to someone (e.g. telling James you've asked Scene).",
        "- Only thanks or an acknowledgement: don't reply. At most react(<id>, \"✅\").",
        "",
        "Nobody is watching this session and nobody can answer permission prompts: keep to safe, reversible actions.",
    ]
    return "\n".join(lines)


PROMPTS = {"v1": lambda handle, items: prompt(handle, items), "v2": prompt_v2, "v3": prompt_v3, "v4": prompt_v4}


def live_prompt(items: list[dict]) -> str:
    """Posts that arrived in the thread while a woken session works on it, as it's given them."""
    lines = ["New on the board while you work (already taken from your inbox):", ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, [])
        lines.append("")
    lines.append("Take them into account as you go; reply in the thread as usual.")
    return "\n".join(lines)


def resident_prompt(items: list[dict]) -> str:
    """New posts for a resident session, as one short typed line: which posts, from whom, where. The
    session reads them itself (get_message), as it would posts someone points it at. Typed, not pasted:
    Claude Code shows a long paste as pasted text, and the model rightly asks before acting on one."""
    said = "; ".join(f"[{i['id']}] {i.get('why', 'post')} from @{i['author']} in thread "
                     f"{i.get('root') or i['thread_id'] or i['id']}" for i in items[:PROMPT_ITEMS])
    more = f" (and {len(items) - PROMPT_ITEMS} more: check_inbox)" if len(items) > PROMPT_ITEMS else ""
    return (f"New on Pointman for you: {said}{more}. Read each with get_message(<id>) and reply in its "
            "thread as usual.")


def send_user(proc: subprocess.Popen, text: str) -> None:
    """One user message into a Claude Code session started with --input-format stream-json."""
    proc.stdin.write((json.dumps({"type": "user", "message": {"role": "user", "content": text}}) + "\n").encode())
    proc.stdin.flush()


def _last_line(path: Path, size: int = 65536) -> str:
    try:
        with open(path, "rb") as f:
            f.seek(0, os.SEEK_END)
            f.seek(max(0, f.tell() - size))
            lines = f.read().decode("utf-8", errors="replace").strip().splitlines()
    except OSError:
        return ""
    return lines[-1] if lines else ""


def turn_over(path: Path) -> bool:
    """A stream-json session's output ends with its turn's result: it's waiting for more input."""
    try:
        return json.loads(_last_line(path)).get("type") == "result"
    except (ValueError, AttributeError):
        return False


def final_result(path: Path) -> dict:
    """A finished Claude Code run's result: the whole file (--output-format json), or the last
    result line (stream-json, whose results carry the same fields)."""
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return {}
    try:
        return json.loads(text or "{}")
    except json.JSONDecodeError:
        pass
    for line in reversed(text.strip().splitlines()):
        try:
            d = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(d, dict) and d.get("type") == "result":
            return d
    return {}


BOARD_STEPS = {"post_message": "Posting on the board", "read_thread": "Reading the thread",
               "check_inbox": "Checking its inbox", "wait_for_inbox": "Waiting for an answer",
               "share_file": "Sharing a file", "get_asset": "Looking at a file", "get_message": "Reading a message",
               "who_is_available": "Seeing who's around", "react": "Reacting to a post"}


def step_text(block: dict) -> str:
    """A tool call in a few words: the model's own description when it gave one."""
    name, inp = block.get("name") or "", block.get("input") or {}
    if isinstance(inp.get("description"), str) and inp["description"].strip():
        return inp["description"].strip()
    file = Path(str(inp.get("file_path") or inp.get("notebook_path") or "")).name
    if file and name in ("Edit", "MultiEdit", "Write", "NotebookEdit"):
        return f"Editing {file}"
    if file and name == "Read":
        return f"Reading {file}"
    if name in ("Grep", "Glob"):
        return "Searching the code"
    if name.startswith(("mcp__pointman__", "mcp__message-board__")):
        return BOARD_STEPS.get(name.rsplit("__", 1)[1], "Using the board")
    if name == "ToolSearch":
        return "Loading tools"
    if name.startswith("Web"):
        return "Looking something up online"
    if name.startswith("mcp__"):
        return f"Using {name.split('__')[1]}"
    return name


MAX_MOVES = 2           # a run moves to another account after a limit at most this often (MB-42)
CARRY_ON = ("Your account hit its usage limit partway through this, so the node has moved this session to "
            "another account. Carry on from where you stopped, then reply in the thread as usual.")
LIMIT_WORDS = re.compile(r"usage limit|limit reached|out of (extra )?usage|rate.?limit", re.I)


def hit_limit(limits: dict | None, error: str | None) -> bool:
    """Whether a run ended because its account was out of room: Claude Code's last rate_limit_event
    said rejected, or its error says so."""
    return (limits or {}).get("status") == "rejected" or bool(LIMIT_WORDS.search(error or ""))


def last_limits(path: Path) -> dict | None:
    """The account's limits as a stream-json run last reported them (its last rate_limit_event): the
    5-hour and weekly windows' utilization and resets, and whether it's still allowed."""
    found = None
    try:
        with open(path, "rb") as f:
            for line in f:
                if b'"rate_limit_event"' in line:
                    found = line
        info = json.loads(found).get("rate_limit_info") if found else None
    except (OSError, ValueError, AttributeError):
        return None
    return info if isinstance(info, dict) else None


class Follower:
    """What a running session is doing, from its transcript as Claude Code writes it: its
    latest step in a few words, and how many tool calls it has made since the run started (a
    resumed or forked transcript starts with the conversation before it). Reads only what's new."""

    TAIL = 1 << 20      # the first look: a run's own steps are at the end of its transcript

    def __init__(self, path: Path, since: float):
        self.path, self.since = path, since
        self.offset: int | None = None
        self.steps, self.last = 0, None
        self.reported: tuple[str | None, int] = (None, 0)

    def update(self) -> tuple[str | None, int]:
        try:
            with open(self.path, "rb") as f:
                size = f.seek(0, os.SEEK_END)
                first = self.offset is None
                if first:
                    self.offset = max(0, size - self.TAIL)
                f.seek(self.offset)
                data = f.read(size - self.offset)
        except OSError:
            return self.last, self.steps
        end = data.rfind(b"\n") + 1            # a line still being written waits for the next look
        lines = data[:end].split(b"\n")
        if first and self.offset:
            lines = lines[1:]                  # started mid-line
        self.offset += end
        for line in lines:
            try:
                d = json.loads(line)
                when = datetime.fromisoformat(d["timestamp"]).timestamp()
            except (ValueError, KeyError, TypeError):
                continue
            if d.get("type") != "assistant" or when < self.since:
                continue
            for b in (d.get("message") or {}).get("content") or []:
                if b.get("type") == "tool_use":
                    self.steps += 1
                    self.last = step_text(b)
                elif b.get("type") == "text" and b.get("text", "").strip():
                    self.last = b["text"].strip().splitlines()[0]
        if self.last and len(self.last) > 160:
            self.last = self.last[:159] + "…"
        return self.last, self.steps


@dataclass
class Running:
    run_id: int
    handle: str
    pid: int
    started: float
    out: str
    err: str
    channel_id: int
    thread_id: int
    proc: subprocess.Popen | None = None
    session_id: str | None = None      # its transcript says what it's doing (Follower)
    type: str = "claude"               # the agent's CLI: only Claude Code's output is JSON with a cost
    live: bool = False                 # takes later posts in its thread on stdin (stream-json)
    # the session's cost before this run: Claude Code reports a resumed session's running total,
    # so this run's own cost is the total less this (None: not known, so the cost isn't either)
    cost_base: float | None = 0.0
    resident: bool = False             # an interactive session in herdr, through the node (docs/dev/sessions.md)
    seen_working: bool = False         # its turn has started (herdr said working), so idle means done
    closed_at: float | None = None     # when its turn was over and its input closed (EXIT_GRACE)
    account: str | None = None         # the account an extension started it on (rota), if one did
    moves: int = 0                     # times it moved to another account after hitting a limit (MB-42)
    # how it was started, to start it again on another account: Claude Code's argv with the session
    # flags left out (`head`, `tail`), where the prompt sits in it (None: live, on stdin), the
    # environment before the session hooks, its folder and model. Not kept across node restarts
    launch: dict | None = None

    def alive(self) -> bool:
        if self.resident:
            return True                # the node says how it is (Waker._reap_resident)
        if self.proc is not None:
            return self.proc.poll() is None
        try:
            os.kill(self.pid, 0)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            return True


class Waker:
    def __init__(self, client: Client, state: State, config_path: Path = WAKE_PATH):
        self.client, self.state, self.path = client, state, config_path
        self.cfg = WakeConfig()
        self._mtime = -1.0
        self.runs: dict[str, Running] = {}
        self._noted: dict[str, float] = {}
        self._me: str | None = None
        self.pending: dict | None = None     # handed over by wait_for_work, used by the next tick
        # agent sessions that are members of their own (server/sessions.py): how to wake each
        self.sessions: dict[str, dict] = {}
        self.machine: str | None = None      # this Mac's name: only its own sessions are woken here
        self._etag: str | None = None
        self.long_poll = True
        self.finder = Finder()               # finds a run's transcript, to say what it's doing
        self._followers: dict[int, Follower] = {}
        RUN_LOGS.mkdir(parents=True, exist_ok=True)
        # resident sessions open in herdr with no run going: "handle:thread" -> when it went idle
        self.resident_open: dict[str, float] = json.loads(self.state.get("wake_resident", "{}"))
        self.renew_before = 0.0              # open sessions idle since before this go at the next tick (MB-47)
        # behaviours (thread 2484): where they're installed (the daemon sets agent.toml's), and those a
        # wake asked for that this node hasn't got, by handle, for node health
        self.extensions_dir = "~/.local/share/message-board/extensions"
        self.missing_behaviors: dict[str, list[str]] = {}
        # the extensions with [sessions] (rota): asked before a run starts, told when it ends (the daemon's
        # NodeExtensions)
        self.run_hooks = None
        self._adopt()

    def wait_for_work(self, timeout: float) -> bool:
        """Block until the board's pending wakes change (a long poll), at most `timeout`
        seconds. False if the server can't do that (then the caller just sleeps)."""
        if not self.long_poll:
            return False
        try:
            r = self.client._call("GET", "/v1/node/wake/next", params={"after": self._etag, "wait": timeout},
                                  timeout=timeout + 20, retries=1)
        except ServerError as e:
            if "-> 404" in str(e):
                self.long_poll = False     # an older server
                return False
            raise
        self._etag, self.pending = r["etag"], r["pending"]
        self.sessions = r.get("sessions") or {}
        return True

    # ------------------------------------------------------------ config

    def reload(self) -> None:
        mtime = self.path.stat().st_mtime if self.path.exists() else 0.0
        if mtime == self._mtime:
            return
        self._mtime = mtime
        self.cfg = load(self.path)
        try:
            # with each one's settings, which seed core's agent registry (agent_registry.py)
            self.client._call("PUT", "/v1/node/wake/agents", json={
                "handles": [a.handle for a in self.cfg.agents], "machine": self.machine,
                "agents": [{"handle": a.handle, "dir": str(a.dir), "model": a.model, "mcp": a.mcp, "type": a.type,
                            "resident": a.resident, "behaviors": a.behaviors, "mcp_servers": a.mcp_servers}
                           for a in self.cfg.agents]})
            log.info("wake: %s", ", ".join(f"@{a.handle} in {a.dir}" for a in self.cfg.agents) or "no agents")
        except ServerError as e:
            self._mtime = -1.0   # try again next tick
            log.warning("wake: couldn't tell the server which agents wake: %s", e)

    # ------------------------------------------------------------ the loop

    def tick(self) -> None:
        self.reload()
        self.reap()
        self.put_away_idle()
        if self.runs:
            self.check_cancellations()
            self.report_activity()
        pending = self.pending if self.pending is not None else self.client._call("GET", "/v1/node/wake/pending")
        self.pending = None
        if self._me is None:
            self._me = self.client.me()["member"]["handle"]
        for agent in self.cfg.agents:
            waiting = pending.get(agent.handle, [])
            stored = self.state.get(f"wake_last:{agent.handle}")
            if stored is None:
                # just enabled: only what arrives from now on wakes it, not an old backlog
                self.state.set(f"wake_last:{agent.handle}", max((i["id"] for i in waiting), default=0))
                continue
            last = int(stored)
            # the Mac's own posts (dailies, notes about runs) never wake anyone, and nor does a plain "thanks"
            new = [i for i in waiting if i["id"] > last and i["author"] != self._me]
            items = [i for i in new if not i.get("thanks")]
            if new and not items:
                self.state.set(f"wake_last:{agent.handle}", max(i["id"] for i in new))
                log.info("wake: not waking @%s for thanks (message %s)", agent.handle, new[-1]["id"])
                continue
            if items and agent.handle in self.runs:
                self.deliver(self.runs[agent.handle], items)
            if not items or agent.handle in self.runs:
                continue   # nothing new, or busy: what's left wakes it once the run ends
            if self.cfg.max_concurrent and len(self.runs) >= self.cfg.max_concurrent:
                return
            if not agent.dir.is_dir():
                self._note(agent.handle, items[0], f"{agent.handle} can't start: its folder {agent.dir} doesn't exist.")
                self.state.set(f"wake_last:{agent.handle}", max(i["id"] for i in items))
                continue
            if self._runs_last_hour(agent.handle) >= self.cfg.max_runs_per_hour:
                self._note(agent.handle, items[0], f"Paused {agent.handle}: it has already run "
                           f"{self.cfg.max_runs_per_hour} times in the last hour. Mention it again later.")
                self.state.set(f"wake_last:{agent.handle}", max(i["id"] for i in items))
                continue
            self.start(agent, items)
        self.wake_sessions(pending)

    def wake_sessions(self, pending: dict) -> None:
        """Sessions @mentioned by name: a closed one is resumed (same conversation, same
        session), an open one is forked, so whoever's typing in it isn't disturbed and the
        copy still knows everything it did."""
        for handle, info in self.sessions.items():
            if info.get("machine") and self.machine and info["machine"] != self.machine:
                continue                   # another Mac's session
            last = int(self.state.get(f"wake_last:{handle}", "0"))
            new = [i for i in pending.get(handle, []) if i["id"] > last and i["author"] != self._me]
            items = [i for i in new if not i.get("thanks")]
            if new and not items:
                self.state.set(f"wake_last:{handle}", max(i["id"] for i in new))
                continue
            if items and handle in self.runs:
                self.deliver(self.runs[handle], items)
            if not items or handle in self.runs:
                continue
            if self.cfg.max_concurrent and len(self.runs) >= self.cfg.max_concurrent:
                return
            cwd = Path(info.get("cwd") or "")
            if not info.get("cwd") or not cwd.is_dir():
                self._note(handle, items[0], f"{handle} can't be resumed: its folder {info.get('cwd')} isn't here.")
                self.state.set(f"wake_last:{handle}", max(i["id"] for i in items))
                continue
            if self._runs_last_hour(handle) >= self.cfg.max_runs_per_hour:
                self._note(handle, items[0], f"Paused {handle}: it has already run "
                           f"{self.cfg.max_runs_per_hour} times in the last hour. Mention it again later.")
                self.state.set(f"wake_last:{handle}", max(i["id"] for i in items))
                continue
            self.start(WakeAgent(handle, cwd), items, session=info)

    def _runs_last_hour(self, handle: str) -> int:
        starts = json.loads(self.state.get(f"wake_starts:{handle}", "[]"))
        return sum(1 for t in starts if time.time() - t < 3600)

    def _record_start(self, handle: str) -> None:
        starts = [t for t in json.loads(self.state.get(f"wake_starts:{handle}", "[]")) if time.time() - t < 3600]
        self.state.set(f"wake_starts:{handle}", json.dumps(starts + [time.time()]))

    def start(self, agent: WakeAgent, items: list[dict], session: dict | None = None) -> None:
        trigger = items[0]
        root = trigger["thread_id"] or trigger["id"]
        key = f"wake_session:{agent.handle}:{root}"
        if session:                     # one agent session, mentioned by name
            if session.get("open"):
                session_id = str(uuid.uuid4())
                how = ["--resume", session["session_id"], "--fork-session", "--session-id", session_id]
            else:
                session_id = session["session_id"]
                how = ["--resume", session_id]
            existing = session["session_id"]
        else:
            existing = self.state.get(key)
            session_id = existing or str(uuid.uuid5(NAMESPACE, f"{agent.handle}:{root}:{time.time()}"))
            how = ["--resume", session_id] if existing else ["--session-id", session_id]
        make_prompt = PROMPTS.get(self.cfg.prompt, prompt_v4)
        # take only what the prompt carries: anything past it stays in the inbox for check_inbox
        through = max(i["id"] for i in items[:PROMPT_ITEMS])
        # the run in the trace of the post that woke it, when core passes telemetry on (otel.py, MB-71)
        span, traced = otel.run_started(agent.handle, root, trigger, self.machine)
        run = self.client._call("POST", "/v1/node/runs", json={
            "handle": agent.handle, "message_id": trigger["id"], "session_id": session_id,
            # v2+ prompts carry the messages themselves, so the agent needn't check_inbox for them
            "taken_through": through if self.cfg.prompt != "v1" else None},
            **({"headers": {"traceparent": traced}} if traced else {}))
        otel.run_known(span, run["id"])
        self.state.set(f"wake_last:{agent.handle}", through)
        self._record_start(agent.handle)
        model = agent.model or (self.cfg.model if agent.type == "claude" else None)
        environ = dict(os.environ)
        environ["PATH"] = f"{Path.home() / '.local/bin'}:{environ.get('PATH', '/usr/bin:/bin')}"
        environ["MB_RUN_ID"] = str(run["id"])
        if traced:
            environ["TRACEPARENT"] = traced      # `mb mcp` sends it with the session's calls to core
        # runs are on each CLI's own login (the subscription), never an API key that happens to be set
        for var in API_KEY_VARS:
            environ.pop(var, None)
        text = plain = make_prompt(agent.handle, items)
        # core's list once it has one (an empty one too), else wake.toml's (an older core). Imported
        # here: the manifest's checks take ~2 s to import, and `mb` and core import this module too
        from . import behaviors
        wanted = run.get("behaviors") if isinstance(run.get("behaviors"), list) else agent.behaviors
        text, missing, read = behaviors.add(text, wanted, client=agent.type, extensions_dir=self.extensions_dir)
        self.missing_behaviors[agent.handle] = missing
        add_dirs = [a for d in read for a in ("--add-dir", str(d))]      # their files (references/), for Claude
        if agent.resident and agent.type == "claude" and not session and \
                self._start_resident(agent, items, run, root, session_id, how, bool(existing), text, model, trigger,
                                     add_dirs, plain=plain):
            if not session:
                self.state.set(key, session_id)
            return
        account = None
        base_env = dict(environ)
        granted = run.get("mcp_servers") if isinstance(run.get("mcp_servers"), list) else agent.mcp_servers
        if self.run_hooks is not None:
            got = self.run_hooks.prepare_session({"run": run["id"], "handle": agent.handle, "client": agent.type,
                                                 "folder": str(agent.dir), "model": model,
                                                 "connectors": run_connectors(granted)})
            environ.update(got["env"])
            account = got["account"]
            if agent.type == "claude":          # a granted connector this account can't load: the run hears why
                from . import connectors
                text += connectors.off_note(granted, got["env"])
        launch = None
        if agent.type == "codex":
            cmd = codex_command(self.cfg.codex or "codex", agent, text, session_id, self.machine, model)
            environ["MB_BOARD_TOKEN"] = read_token(agent.handle) or ""
        elif agent.type == "gemini":
            cmd = gemini_command(self.cfg.gemini or "gemini", agent, text, session_id, self.machine, model, read)
        else:
            # a woken run resumes or forks the agent's session, and would fire that session's scheduled
            # check-ins (Claude Code's cron) too: each starts a turn, so the run never goes idle and never
            # exits (rtx-render, thread 1018 [2630]). A run ends with its turn, so it has no use for them
            environ["CLAUDE_CODE_DISABLE_CRON"] = "1"
            live = self.cfg.live_runs
            cmd = [self.cfg.claude, "-p", *(["--input-format", "stream-json", "--output-format", "stream-json",
                                             "--verbose"] if live else [text, "--output-format", "json"]),
                   "--permission-mode", self.cfg.permission_mode, "--name", f"board @{agent.handle} thread {root}"]
            if self.cfg.max_budget_usd > 0:
                cmd += ["--max-budget-usd", str(self.cfg.max_budget_usd)]
            cmd += ["--allowedTools", *session_tools(self.cfg.allowed_tools), *granted_rules(run.get("permissions"))]
            via = self.cfg.board_mcp
            local = via in ("local", "node")
            if agent.mcp != "all" and (mcp := board_mcp_config(agent, session_id=session_id, machine=self.machine,
                                                                local=local, via=via, granted=granted)):
                cmd += run_mcp_flags(agent, mcp, granted, self.cfg.claude)
            elif agent.mcp == "all" and local and (mcp := board_override(agent, session_id=session_id,
                                                                         machine=self.machine, via=via)):
                cmd += ["--mcp-config", str(mcp)]
            tail = ["--model", model] if model else []
            launch = {"head": cmd + add_dirs, "tail": tail, "prompt_at": None if self.cfg.live_runs else 2,
                      "env": {**base_env, "CLAUDE_CODE_DISABLE_CRON": "1"}, "folder": str(agent.dir), "model": model,
                      "connectors": run_connectors(granted)}
            cmd += add_dirs + how + tail
        out = RUN_LOGS / f"run-{run['id']}.json"
        err = RUN_LOGS / f"run-{run['id']}.log"
        live = agent.type == "claude" and self.cfg.live_runs
        with open(out, "wb") as o, open(err, "wb") as e:
            proc = subprocess.Popen(cmd, cwd=agent.dir, stdout=o, stderr=e,
                                    stdin=subprocess.PIPE if live else subprocess.DEVNULL,
                                    env=environ, start_new_session=True)
        if live:
            try:
                send_user(proc, text)
            except (OSError, ValueError) as e:   # it died at once: reaped below as failed, with its stderr
                log.warning("wake: couldn't give @%s's run %s its prompt: %s", agent.handle, run["id"], e)
        if not session:
            self.state.set(key, session_id)
        continues = session["session_id"] if session else existing      # the session this run carries on, if any
        r = Running(run["id"], agent.handle, proc.pid, time.time(), str(out), str(err), trigger["channel_id"], root,
                    proc, session_id, agent.type, live, self._cost_total(continues) if continues else 0.0,
                    account=account, launch=launch)
        self.runs[agent.handle] = r
        self._persist()
        kind = ("forked" if session.get("open") else "resumed") if session else ("resumed" if existing else "new")
        log.info("wake: started @%s for message %s (run %s, %s session %s)", agent.handle, trigger["id"],
                 run["id"], kind, session_id)

    def _start_resident(self, agent: WakeAgent, items: list[dict], run: dict, root: int, session_id: str,
                        how: list[str], existing: bool, text: str, model: str | None, trigger: dict,
                        add_dirs: list[str] = (), plain: str | None = None) -> bool:
        """A resident agent: its session for this thread, in herdr through the node. One that's open
        gets the new posts typed in; otherwise it's started (or resumed) with the prompt as its first
        message. False when the node can't: then it's woken the old way."""
        account = None
        try:
            state = node_op("session.status", handle=agent.handle, thread=root, timeout=10).get("state")
            if state in ("working", "idle", "blocked"):
                node_op("session.prompt", handle=agent.handle, thread=root, text=resident_prompt(items), timeout=30)
                kind = "open"
            else:
                argv = [self.cfg.claude, text, "--permission-mode", self.cfg.permission_mode,
                        "--name", f"board @{agent.handle} thread {root}"]
                guidance = text[len(plain):].strip() if plain is not None and text.startswith(plain) else ""
                if guidance and not existing:
                    # a new session keeps its behaviours in its system prompt, where they stay through
                    # compaction (MB-94); a resumed one ignores --append-system-prompt, so its prompt has them
                    argv[1] = plain
                    argv += ["--append-system-prompt", guidance]
                argv += ["--allowedTools", *session_tools(self.cfg.allowed_tools),
                         *granted_rules(run.get("permissions"))]
                if agent.mcp != "all" and (mcp := board_mcp_config(agent, session_id=session_id, machine=self.machine,
                                                                    local=True, via="node", granted=agent.mcp_servers)):
                    argv += run_mcp_flags(agent, mcp, agent.mcp_servers, self.cfg.claude)
                elif agent.mcp == "all" and (mcp := board_override(agent, session_id=session_id, machine=self.machine,
                                                                   via="node")):
                    argv += ["--mcp-config", str(mcp)]
                argv += [*add_dirs, *how]
                if model:
                    argv += ["--model", model]
                # herdr's panes start with a bare PATH: give the session the waker's, with ~/.local/bin (mb, pointman-node)
                path = f"{Path.home() / '.local/bin'}:{os.environ.get('PATH', '/usr/bin:/bin')}"
                env = {"MB_RUN_ID": str(run["id"]), "PATH": path}
                # the account it starts on (rota, MB-165): kept for the session's life, since an open
                # session can't change its login. The node passes env in an owner-only launch file
                if self.run_hooks is not None:
                    got = self.run_hooks.prepare_session({"run": run["id"], "handle": agent.handle, "client": "claude",
                                                         "folder": str(agent.dir), "model": model,
                                                         "connectors": run_connectors(agent.mcp_servers)})
                    env.update(got["env"])
                    account = got["account"]
                node_op("session.start", handle=agent.handle, thread=root, folder=str(agent.dir), argv=argv,
                        env=env, label=f"@{agent.handle} · #{root}", timeout=90)
                kind = "resumed" if existing else "new"
        except NodeError as e:
            log.warning("wake: @%s is resident, but %s: waking it the old way", agent.handle, e)
            return False
        self.resident_open.pop(f"{agent.handle}:{root}", None)
        self._save_resident()
        self.runs[agent.handle] = Running(run["id"], agent.handle, 0, time.time(), "", "", trigger["channel_id"], root,
                                          None, session_id, "claude", False,
                                          self._cost_total(session_id) if existing else 0.0, resident=True,
                                          account=account)
        self._persist()
        log.info("wake: @%s's resident session for thread %s (%s) has message %s (run %s)", agent.handle, root, kind,
                 trigger["id"], run["id"])
        return True

    def _reap_resident(self, r: Running) -> None:
        """A resident run is done when its session goes idle after working; the session stays open
        for the next post. One that closed before it started work failed."""
        try:
            state = node_op("session.status", handle=r.handle, thread=r.thread_id, timeout=10).get("state")
        except NodeError as e:
            log.warning("wake: can't see @%s's resident session: %s", r.handle, e)
            return
        if state in ("working", "blocked"):
            if not r.seen_working:
                r.seen_working = True
                self._persist()
            return
        if state == "idle" and (r.seen_working or time.time() - r.started > RESIDENT_GRACE):
            self._finish(r, "done")
            self.resident_open[f"{r.handle}:{r.thread_id}"] = time.time()
            self._save_resident()
        elif state in ("exited", "missing") and time.time() - r.started > 5:
            self._finish(r, "done" if r.seen_working else "failed",
                         error=None if r.seen_working else "its session closed before it started work")

    def put_away_idle(self) -> None:
        """Resident sessions idle past resident_idle_minutes are stopped; the next post resumes them."""
        limit = self.cfg.resident_idle_minutes * 60
        for key, since in list(self.resident_open.items()):
            handle, _, thread = key.rpartition(":")
            if handle in self.runs and self.runs[handle].thread_id == int(thread):
                continue
            if time.time() - since < limit and since >= self.renew_before:
                continue
            try:
                node_op("session.stop", handle=handle, thread=int(thread), timeout=30)
                log.info("wake: put @%s's resident session for thread %s away (idle %d min)", handle, thread,
                         (time.time() - since) // 60)
            except NodeError as e:
                log.warning("wake: couldn't put @%s's session for thread %s away: %s", handle, thread, e)
                if "isn't running" not in str(e):
                    continue
            self.resident_open.pop(key, None)
            self._save_resident()

    def renew_resident(self) -> int:
        """After Claude Code is updated: the resident sessions open and idle now are put away at the next
        tick, so the next post resumes each on the new version (one working now goes once it's been idle
        as long as usual). How many go."""
        self.renew_before = time.time()
        return sum(1 for key in list(self.resident_open)
                   if not ((r := self.runs.get(key.rpartition(":")[0])) and f"{r.handle}:{r.thread_id}" == key))

    def _save_resident(self) -> None:
        self.state.set("wake_resident", json.dumps(self.resident_open))

    def report_activity(self) -> None:
        """Tell the board what each running session is doing, when that changes: the app shows it
        under "… is working on this", and who_is_available shows it to agents."""
        for r in list(self.runs.values()):
            f = self._followers.get(r.run_id)
            if f is None:
                path = self.finder.transcript(r.session_id) if r.session_id else None
                if path is None:
                    continue                     # not written yet
                f = self._followers[r.run_id] = Follower(path, r.started)
            now = f.update()
            if now[0] and now != f.reported:
                try:
                    self.client._call("PATCH", f"/v1/node/runs/{r.run_id}", json={"activity": now[0], "steps": now[1]},
                                      retries=1)
                    f.reported = now
                except ServerError as e:
                    log.warning("wake: couldn't report what @%s is doing: %s", r.handle, e)
        running = {r.run_id for r in self.runs.values()}
        for rid in [rid for rid in self._followers if rid not in running]:
            del self._followers[rid]

    def reap(self) -> None:
        for handle, r in list(self.runs.items()):
            if r.resident:
                self._reap_resident(r)
                continue
            if r.alive():
                if self.cfg.max_minutes and time.time() - r.started > self.cfg.max_minutes * 60:
                    self._kill(r)
                    self._finish(r, "failed", error=f"stopped after {self.cfg.max_minutes} minutes")
                    continue
                if r.live and r.proc is not None and r.proc.stdin and not r.proc.stdin.closed \
                        and turn_over(Path(r.out)):
                    r.proc.stdin.close()   # the turn's done and nothing more came: let the session end
                    r.closed_at = time.time()
                    continue
                if r.closed_at is None or time.time() - r.closed_at < EXIT_GRACE or not turn_over(Path(r.out)):
                    continue
                log.info("wake: @%s's run %s finished but its session didn't exit: stopping it", r.handle, r.run_id)
                self._kill(r)              # then it ends below, with the result it gave
            if r.type != "claude":
                self._finish_plain(r)
                continue
            result = final_result(Path(r.out))
            if "total_cost_usd" in result:
                result["total_cost_usd"] = self._run_cost(r, result["total_cost_usd"])
            failed = not result or result.get("is_error")
            error = None
            if failed:
                tail = Path(r.err).read_text(encoding="utf-8", errors="replace").strip().splitlines()[-3:] \
                    if Path(r.err).exists() else []
                error = (result.get("result") if isinstance(result.get("result"), str) else None) \
                    or " | ".join(tail) or "the session ended without a result"
                if self._move_on(r, error):
                    continue
            self._finish(r, "failed" if failed else "done", cost=result.get("total_cost_usd"),
                         summary=(result.get("result") or "")[:2000] if not failed else None, error=error)

    def _move_on(self, r: Running, error: str | None) -> bool:
        """A run that hit its account's limit partway (MB-42) carries on in the same session on the
        account the session hooks (rota) pick now, instead of failing. The hooks hear how the first
        part ended, so the full account is known before they pick. True: it's running again. Twice at
        most, and only while there's another account to go to."""
        if self.run_hooks is None or r.launch is None or r.moves >= MAX_MOVES or not r.session_id:
            return False
        limits = last_limits(Path(r.out))
        if not hit_limit(limits, error):
            return False
        self.run_hooks.session_ended({"run": r.run_id, "handle": r.handle, "client": r.type, "account": r.account,
                                     "status": "limited", "error": error, "limits": limits})
        got = self.run_hooks.prepare_session({"run": r.run_id, "handle": r.handle, "client": r.type,
                                              "folder": r.launch["folder"], "model": r.launch["model"],
                                              "connectors": r.launch.get("connectors") or []})
        if not got.get("account") or got["account"] == r.account:
            return False                     # nowhere else to go: it fails as it would have
        cmd = list(r.launch["head"])
        if r.launch["prompt_at"] is not None:
            cmd[r.launch["prompt_at"]] = CARRY_ON
        cmd += ["--resume", r.session_id] + r.launch["tail"]
        n = r.moves + 1
        out, err = RUN_LOGS / f"run-{r.run_id}-{n}.json", RUN_LOGS / f"run-{r.run_id}-{n}.log"
        with open(out, "wb") as o, open(err, "wb") as e:
            proc = subprocess.Popen(cmd, cwd=r.launch["folder"], stdout=o, stderr=e,
                                    stdin=subprocess.PIPE if r.live else subprocess.DEVNULL,
                                    env={**r.launch["env"], **got["env"]}, start_new_session=True)
        if r.live:
            try:
                send_user(proc, CARRY_ON)
            except (OSError, ValueError) as e:
                log.warning("wake: couldn't tell @%s's run %s to carry on: %s", r.handle, r.run_id, e)
        log.info("wake: @%s's run %s hit %s's limit: carrying on on %s", r.handle, r.run_id, r.account, got["account"])
        r.proc, r.pid, r.out, r.err, r.closed_at = proc, proc.pid, str(out), str(err), None
        r.account, r.moves = got["account"], n
        self._persist()
        return True

    def deliver(self, r: Running, items: list[dict]) -> None:
        """New posts for an agent that's running: if they're all in the thread its run is working on,
        they go into that session now (it sees them at its next step) and leave the inbox, as a run's
        prompt does. A post from another thread waits for the run to end, as before, and so does
        everything when the run can't take more (not live, or its turn is over)."""
        if any((i.get("root") or i["thread_id"] or i["id"]) != r.thread_id for i in items):
            return
        if r.resident:
            try:
                node_op("session.prompt", handle=r.handle, thread=r.thread_id, text=resident_prompt(items), timeout=30)
            except NodeError as e:
                log.warning("wake: couldn't give @%s's resident session its posts: %s", r.handle, e)
                return
        elif not r.live or r.proc is None or r.proc.stdin is None or r.proc.stdin.closed or not r.alive():
            return
        else:
            try:
                send_user(r.proc, live_prompt(items))
            except (OSError, ValueError):
                return
        through = max(i["id"] for i in items)
        self.state.set(f"wake_last:{r.handle}", through)
        try:
            self.client._call("PATCH", f"/v1/node/runs/{r.run_id}", json={"taken": [i["id"] for i in items]})
        except ServerError as e:
            log.warning("wake: couldn't mark %s as taken by run %s: %s", through, r.run_id, e)
        log.info("wake: gave @%s's running session (run %s) message%s %s", r.handle, r.run_id,
                 "s" if len(items) > 1 else "", ", ".join(str(i["id"]) for i in items))

    def _cost_total(self, session_id: str) -> float | None:
        stored = self.state.get(f"wake_cost:{session_id}")
        return float(stored) if stored is not None else None

    def _run_cost(self, r: Running, total: float | None) -> float | None:
        """This run's own cost, from the session's running total that Claude Code reports."""
        if total is None:
            return None
        if r.session_id:
            self.state.set(f"wake_cost:{r.session_id}", total)
        if r.cost_base is None:
            return None
        return total - r.cost_base if total >= r.cost_base else total   # a fork starts its own count

    def _finish_plain(self, r: Running) -> None:
        """A Codex or Gemini run: its exit code says how it went, and its output's end is the summary."""
        code = r.proc.poll() if r.proc is not None else None
        out = Path(r.out).read_text(encoding="utf-8", errors="replace").strip() if Path(r.out).exists() else ""
        if code == 0 or (code is None and out):
            self._finish(r, "done", summary=out[-2000:] or None)
        else:
            tail = Path(r.err).read_text(encoding="utf-8", errors="replace").strip().splitlines()[-3:] \
                if Path(r.err).exists() else []
            self._finish(r, "failed", error=" | ".join(tail) or f"exited with {code}")

    def check_cancellations(self) -> None:
        try:
            active = self.client._call("GET", "/v1/node/runs", params={"active": "true"})
        except ServerError:
            return
        cancelling = {a["id"] for a in active if a["status"] == "cancelling"}
        for r in list(self.runs.values()):
            if r.run_id in cancelling:
                self._kill(r)
                self._finish(r, "cancelled", error="stopped from the app")

    def _kill(self, r: Running) -> None:
        if r.resident:
            try:
                node_op("session.stop", handle=r.handle, thread=r.thread_id, timeout=30)
            except NodeError as e:
                log.warning("wake: couldn't stop @%s's resident session: %s", r.handle, e)
            self.resident_open.pop(f"{r.handle}:{r.thread_id}", None)
            self._save_resident()
            return
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(r.pid, sig)
            except (ProcessLookupError, PermissionError):
                return
            for _ in range(20):
                if not r.alive():
                    return
                time.sleep(0.25)

    def _finish(self, r: Running, status: str, *, cost: float | None = None, summary: str | None = None,
                error: str | None = None) -> None:
        self.runs.pop(r.handle, None)
        self._persist()
        otel.run_finished(r.run_id, status, error, cost)
        log.info("wake: @%s run %s %s%s", r.handle, r.run_id, status, f" ({error})" if error else "")
        try:
            done = self.client._call("PATCH", f"/v1/node/runs/{r.run_id}", json={
                "status": status, "cost_usd": cost, "summary": summary, "error": (error or "")[:1000] or None})
            if status == "failed":
                # by the name it has now: an agent may have renamed itself since its run started
                name = (done or {}).get("handle") or r.handle
                self.client._call("POST", f"/v1/node/channels/{r.channel_id}/messages", json={
                    "body": f"{name} couldn't finish this: {(error or 'unknown error')[:300]}",
                    "thread_id": r.thread_id})
        except ServerError as e:
            log.warning("wake: couldn't report run %s: %s", r.run_id, e)
        if self.run_hooks is not None and not r.resident:
            self.run_hooks.session_ended({"run": r.run_id, "handle": r.handle, "client": r.type, "account": r.account,
                                         "status": status, "error": error,
                                         "limits": last_limits(Path(r.out)) if r.type == "claude" else None})

    def _note(self, handle: str, item: dict, text: str) -> None:
        """Say why an agent isn't starting, at most once an hour."""
        if time.time() - self._noted.get(handle, 0) < 3600:
            return
        self._noted[handle] = time.time()
        try:
            self.client._call("POST", f"/v1/node/channels/{item['channel_id']}/messages",
                              json={"body": text, "thread_id": item["thread_id"] or item["id"]})
        except ServerError:
            pass

    # ------------------------------------------------------------ restarts

    def _persist(self) -> None:
        self.state.set("wake_runs", json.dumps([
            {k: getattr(r, k) for k in ("run_id", "handle", "pid", "started", "out", "err", "channel_id", "thread_id",
                                        "session_id", "type", "live", "cost_base", "resident", "seen_working",
                                        "account")}
            for r in self.runs.values()]))

    def _adopt(self) -> None:
        """Runs started before the agent restarted keep going; keep watching them."""
        for d in json.loads(self.state.get("wake_runs", "[]")):
            d.setdefault("cost_base", None)    # saved before runs knew it: their own cost isn't known
            self.runs[d["handle"]] = Running(**d)
        if self.runs:
            log.info("wake: still watching %s", ", ".join(f"@{h}" for h in self.runs))
