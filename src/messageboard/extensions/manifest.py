"""An extension's `extension.toml`: what it runs, the commands, agent tools and events it adds, its
settings, and the kinds of output it makes (docs/dev/extensions.md).

Core's registry, the node and the apps all read the same file. `load()` parses and checks one;
`json_schema()` is the shape for clients in other languages (the Rust node).

    python -m messageboard.extensions.manifest check extensions/*/extension.toml
    python -m messageboard.extensions.manifest schema > manifest.schema.json
"""

from __future__ import annotations

import functools
import json
import re
import sys
import tomllib
from pathlib import Path
from typing import Annotated, Literal

from jsonschema import Draft202012Validator
from jsonschema.exceptions import SchemaError
from pydantic import BaseModel, ConfigDict, Field, StrictBool, ValidationError, field_validator, model_validator

ID = r"^[a-z][a-z0-9_]{1,31}$"
# core's own commands to a node are jobs named <family>.<verb>, as an extension's are (server/terminals.CORE_KINDS,
# v1/jobs.HIDDEN, the node's own kinds), so no extension takes a family's name: none of its commands is one of them,
# and its slash verbs and buttons never send one (EXT-96)
RESERVED_IDS = {"agent", "agents", "call", "credential", "device", "docs", "extension", "file", "harness", "health", "mcp",
                "pane", "permission", "secret", "session", "terminal", "workflow"}
RESERVED_PREFIXES = ("oauth_", "secret_")      # core's older kinds, with no dot: secret_read, secret_save
# a GitHub account's name (letters, digits and hyphens: pointman-ai), or one from before, with _ in it
PUBLISHER = r"^[A-Za-z0-9](?:[A-Za-z0-9_-]{0,38})$"
VERSION = r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
RANGE_PART = re.compile(r"^(>=|<=|>|<|==)\s*(\d+(?:\.\d+){0,2})$")

Platform = Literal["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64", "windows-x86_64"]
# What the apps already draw. A new kind is a change to the apps, never to an extension.
OutputKind = Literal["image", "video", "sequence", "model", "page", "audio", "document", "progress"]
# What a link's pill can show, in the order an integration's [[links]] gives (James, thread 868
# [1948]). Also what the apps already draw: a new part is a change to the apps, never to an integration.
LinkPart = Literal["state", "number", "sha", "title", "checks", "lines", "repo"]
# the harness extensions an agent runs on (the `harness` kind), by id
HarnessId = Annotated[str, Field(pattern=r"^[a-z][a-z0-9_]{1,31}$")]
# a harness's (its [harness] table: docs/dev/extensions.md, "Harnesses are extensions")
HarnessPlatform = Literal["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64"]
NPM = r"^(@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$"    # an npm package's name: @openai/codex
PYPI = r"^[A-Za-z0-9]([A-Za-z0-9._-]{0,98}[A-Za-z0-9])?$"    # a PyPI package's name: mistral-vibe
ENV = r"^[A-Z][A-Z0-9_]{0,63}$"
PLACEHOLDER = re.compile(r"\{([a-z_]+)\}")
# What Python's re takes and the node's (Rust's regex crate) doesn't, so a harness's limit words the node can't read are
# refused here too (cairn, thread 16150 [16430]): lookaround, backreferences, atomic groups, conditionals, comment
# groups, possessive repeats and \Z. tests/fixtures/harness_manifest_refusals.json has each, for both sides.
NOT_RUST_RE = re.compile(r"(?<!\\)(?:\\\\)*(?:\((?:\?(?:<?[=!]|>|P=|\(|#))|\\[1-9]|\\[gk]<|\\Z|[*+?}]\+)")
RUN_PLACEHOLDERS = {"prompt", "permissions", "model", "add_dirs", "session", "mcp", "instructions"}
# what a profile's agents may do beyond an agent's own (docs/dev/extensions.md, "Agent profiles")
Capability = Literal["extensions", "agents", "projects", "health"]
INSIDE = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_./-]*")       # a path inside the package
DAY = r"(?:mon|tue|wed|thu|fri|sat|sun)"


class ManifestError(ValueError):
    pass


class _Strict(BaseModel):
    model_config = ConfigDict(extra="forbid")


def _schema_object(value: dict, where: str) -> dict:
    """A JSON Schema for an object: what settings and command params must be."""
    try:
        Draft202012Validator.check_schema(value)
    except SchemaError as e:
        raise ValueError(f"{where} isn't a valid JSON Schema: {e.message}") from None
    if value.get("type") != "object":
        raise ValueError(f'{where} must be a JSON Schema with type = "object"')
    return value


def _version_tuple(v: str) -> tuple[int, int, int]:
    nums = [int(x) for x in v.split("-")[0].split("+")[0].split(".")]
    return tuple((nums + [0, 0, 0])[:3])  # type: ignore[return-value]


def in_range(version: str, spec: str) -> bool:
    """Whether a node version meets a range like ">=0.1,<1"."""
    v = _version_tuple(version)
    for part in spec.split(","):
        m = RANGE_PART.match(part.strip())
        if not m:
            raise ManifestError(f"bad version range {spec!r}")
        op, bound = m.group(1), _version_tuple(m.group(2))
        ok = {">=": v >= bound, "<=": v <= bound, ">": v > bound, "<": v < bound, "==": v == bound}[op]
        if not ok:
            return False
    return True


class Extension(_Strict):
    id: str = Field(pattern=ID, description="prefixes every command kind, tool name and event name")
    name: str = Field(min_length=1, max_length=60)
    version: str = Field(pattern=VERSION)
    publisher: str = Field(pattern=PUBLISHER, description="who publishes it: a GitHub account's name, as pointman-ai")
    summary: str = Field(min_length=1, max_length=200)
    node: str = Field(default=">=0.1,<1", description='node API versions it works with, as ">=0.1,<1"')
    platforms: list[Platform] = Field(default=[], description="where it runs; none for a service, which runs in core")
    avatar: str | None = Field(default=None, pattern=r"^[A-Za-z0-9_][A-Za-z0-9_./-]*\.(png|jpe?g|webp)$",
                               description="its robot account's face, an image in its repo (EXT-85)")

    @field_validator("node")
    @classmethod
    def _range(cls, v: str) -> str:
        in_range("0.0.0", v)   # raises on a malformed range
        return v

    @field_validator("avatar")
    @classmethod
    def _avatar(cls, v: str | None) -> str | None:
        return v if v is None else _inside(v, "extension.avatar")

    @field_validator("id")
    @classmethod
    def _not_cores(cls, v: str) -> str:
        # core's own commands to a node (RESERVED_IDS): a terminal's, a secret's, agents.* made only for an owner or
        # admin (agents.register, agents.move: v1/agents.py), so no extension's command is one
        if v in RESERVED_IDS or v.startswith(RESERVED_PREFIXES):
            raise ValueError(f"{v!r} is core's own: pick another id")
        return v


class Run(_Strict):
    command: list[str] = Field(min_length=1, description="argv, run from the package's folder")
    runtime: str = Field(pattern=r"^(python3\.\d+|binary)$",
                         description="python3.x: a uv environment made from the package's lockfile; or binary")


class Detect(_Strict):
    """Paths whose presence means a machine could use the extension. Suggestions only."""
    macos: list[str] = []
    linux: list[str] = []
    windows: list[str] = []


class Permissions(_Strict):
    drives_apps: list[str] = Field(default=[], description="other apps on the machine it controls")
    network: bool = False
    gpu: bool = False
    secrets: list[str] = Field(default=[], description="vault secrets it may use, by name, or every name under "
                                                       "a prefix: `rota.*` (rota.work, rota.spare)")
    folders: list[str] = Field(default=[], description="folders it reads or writes beyond its own work folder")
    # what every agent on a node with it installed may do without asking (James, thread 6914 [9835]): the node
    # adds them to each run's --allowedTools, so a behaviour that says "use the spacesheep CLI" can
    rules: list[str] = Field(default=[], description="Claude Code permission rules every run on its node gets, "
                                                     "like Bash(spacesheep:*); a profile's, only its agents' runs")
    # a profile's (docs/dev/extensions.md, "Agent profiles"): parsed now, granted from the setup card later
    capabilities: list[Capability] = Field(default=[], description="a profile: what its agents may do beyond an "
                                                                   "agent's own (built-in and verified profiles only)")
    # what it may ask its node for beyond files and secrets (thread 6914 [15581])
    agents: bool = Field(default=False, description="it may list the node's agents and their sessions "
                                                    "(agents.sessions)")
    post: bool = Field(default=False, description="it may post text in a thread as its machine (board.post)")
    # EXT-151 (James, thread 49759 [54148]): core.call's /v1/node/ext/ routes, as its robot member sees the board
    read: bool = Field(default=False, description="reads the board's posts, as its robot member sees them")

    @field_validator("rules")
    @classmethod
    def _rules(cls, v: list[str]) -> list[str]:
        from ..server.agent_registry import rule_problem    # (as create_permission checks one)
        for rule in v:
            if why := rule_problem(rule):
                raise ValueError(f"permissions.rules: {rule!r}: {why}")
        return [rule.strip() for rule in v]

    @field_validator("capabilities")
    @classmethod
    def _once(cls, v: list[str]) -> list[str]:
        _unique(v, "capability")
        return v

    @field_validator("secrets")
    @classmethod
    def _secret_names(cls, v: list[str]) -> list[str]:
        for name in v:
            if not re.fullmatch(r"[a-z0-9][a-z0-9_-]*(\.[a-z0-9][a-z0-9_-]*)*(\.\*)?", name):
                raise ValueError(f"permissions.secrets: {name!r} is a vault name, or a prefix ending .*")
        return v

    def allows_secret(self, name: str) -> bool:
        """Whether it may use this vault secret: named outright, or under one of its prefixes."""
        return any(p == name or (p.endswith(".*") and name.startswith(p[:-1]) and len(name) > len(p) - 1)
                   for p in self.secrets)


class Command(_Strict):
    kind: str = Field(description="<extension id>.<verb>")
    title: str = Field(min_length=1, max_length=60)
    params: dict = Field(description="JSON Schema (type object) for the parameters")
    lane: str | None = Field(default=None, description="commands sharing a lane run one at a time on a node")
    cancellable: bool = False
    resumable: bool = Field(default=False, description="saves checkpoints and continues after a node restart")
    ready_when: str | None = Field(default=None, description="a status field that must be true for core to send it")
    outputs: list[OutputKind] = []
    # its own slash command (MB-276; thread 649 [3966], [3970]): `/<extension> <slash> [params…]` in a
    # thread runs it on the machine the extension's on, and its answer ({text, blocks}) is posted there
    slash: str | None = Field(default=None, pattern=r"^[a-z][a-z0-9-]{0,23}$",
                              description="the verb of its slash command: /<extension id> <verb>")
    summary: str | None = Field(default=None, max_length=120, description="what the slash command does, for the menu")
    # what it needs typed in an app (James, thread 1018 [4459]: `/rota add` is rota's own command): its
    # slash command opens this [[credentials]] form there, and the value is sealed, never posted
    form: str | None = Field(default=None, description="the id of the [[credentials]] form its slash command opens "
                                                       "in the apps")
    # where it runs when nobody names a machine and the extension is on several (EXT-65): "one" asks which, "any"
    # runs on the first online by name (a command whose answer is the same from any of them, or opens an "all" pane)
    machines: Literal["one", "any"] = Field(default="one", description='with no machine named, on several: "one" '
                                                                       'asks which, "any" runs on the first online')
    # a harness's own command (AGC-99): it has no process, so its node runs its program with these words
    args: list[Annotated[str, Field(min_length=1, max_length=200)]] | None = Field(
        default=None, max_length=8, description="a harness's command: what its program runs with on the machine, its "
                                                "output the answer (`claude update`); it takes no params")
    # or one the node has code for (EXT-274): it does this itself with the harness's program, from the params
    makes: Literal["image"] | None = Field(default=None, description="a harness's command its node does itself with "
                                                                     "the program: image, a picture of its `prompt`")

    @field_validator("params")
    @classmethod
    def _params(cls, v: dict) -> dict:
        return _schema_object(v, "params")

    @model_validator(mode="after")
    def _args(self) -> Command:
        if self.args is not None and (self.form or (self.params.get("properties") or {})):
            raise ValueError(f"commands {self.kind}: args runs its harness's program as it is: no form or params")
        if self.makes and (self.args is not None or self.form or "prompt" not in (self.params.get("properties") or {})):
            raise ValueError(f"commands {self.kind}: makes takes a prompt param, and no args or form")
        return self

    @property
    def harnessed(self) -> bool:
        """A harness's own command: its node runs it, with no process of the extension's."""
        return self.args is not None or self.makes is not None


class Panel(_Strict):
    """A panel on the telemetry board (MB-276; James, thread 649 [3962]): its command answers as a slash
    command does, and the first chart block (chart/v1, which the apps already draw) is the panel. People
    add it to their layout like core's own (server/ext_panels.py)."""
    id: str = Field(pattern=r"^[a-z][a-z0-9_]{1,31}$")
    title: str = Field(min_length=1, max_length=60)
    description: str = Field(min_length=1, max_length=200)
    command: str = Field(description="the command whose answer's first chart block is the panel")
    size: Literal["small", "medium", "full"] = "medium"
    refresh: list[str] = Field(default=[], description="its events that make the panel stale (else it's asked again "
                                                        "when it's older than a few minutes)")


class Pane(_Strict):
    """A pane it fills (docs/dev/panes.md; MB-338): the apps draw its format natively and register
    nothing, so it works on every app (`video`: live frames on a direct path only, docs/dev/video.md).
    `opens`: what can open it (a link its [[links]] match, a project item, a /command, or a person picking
    it from the apps' menu, with no target). `machines = "all"` (EXT-65): opened with no machine named, it opens
    on every node that runs the extension, as a group the apps draw as one view (Trace's live and trace)."""
    id: str = Field(pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$")
    title: str = Field(min_length=1, max_length=60)
    format: Literal["blocks", "board", "page", "video", "call"]
    opens: list[Literal["link", "item", "command", "menu"]] = Field(
        default=[], description="link: one its [[links]] match; item: a project item; command: a /command; menu: "
                                "by hand, with no target (rota's accounts, a team's board; loupe, 5179 [5301])")
    targets: str | None = Field(None, description="one of its commands that lists what it can open, as "
                                                  "{targets: [{target, name, key}]}: the Project pane's Add (a board's)")
    machines: Literal["one", "all"] = Field("one", description='with no machine named: "one" opens on one node, '
                                                               '"all" on every node that runs it, as a group')

    @model_validator(mode="after")
    def _sealed_to_one(self) -> Pane:
        if self.machines == "all" and self.format in ("video", "call"):
            raise ValueError(f'machines: a {self.format} pane opens on the one machine its key is sealed to, so "one"')
        return self


class TodaySection(_Strict):
    """A section it adds to Today (docs/dev/today.md; thread 7945): one of its blocks panes, opened on `target` and
    drawn short there. The section is `ext:<extension id>/<id>`; its node reports it with the extension."""
    id: str = Field(pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$")
    title: str = Field(min_length=1, max_length=60)
    pane: str = Field(description="one of its [[panes]], a blocks one")
    target: dict = Field(default_factory=dict, description="what that pane is opened on")


class Tool(_Strict):
    name: str = Field(pattern=r"^[a-z][a-z0-9_]{1,63}$", description="<extension id>_<what it does>")
    command: str = Field(description="the command kind a call makes a request of")
    description: str = Field(min_length=1, max_length=1000)
    returns: Literal["accepted", "result"] = Field(
        default="accepted", description="accepted: the request's id at once; result: wait for the result")
    machine: bool = Field(default=False, description="a call may name the machine it runs on (EXT-238): the node "
                                                     "adds an optional `machine`, this machine when left out")


class Event(_Strict):
    name: str = Field(description="<extension id>.<noun>")
    description: str = Field(min_length=1)
    # a field of its data the node keeps it by (docs/dev/review.md, "The node's socket"; EXT-23): the latest per name
    # and that field's value, so two reviews' `review.changed` never overwrite each other. The node's alone: core
    # never sees a keyed event
    key: str | None = Field(default=None, pattern=r"^[a-z][a-z0-9_]{0,31}$",
                            description="a field of the event's data: the node keeps its latest per value of it")


class Files(_Strict):
    extensions: list[str] = Field(min_length=1)
    open_with: str | None = Field(default=None, description="the app a Mac opens them in")
    preview: str | None = Field(default=None, description="the command that makes something every app can show")

    @field_validator("extensions")
    @classmethod
    def _dotted(cls, v: list[str]) -> list[str]:
        for ext in v:
            if not re.fullmatch(r"\.[a-z0-9]+", ext):
                raise ValueError(f"file extension {ext!r} must look like .blend")
        return v


class Mcp(_Strict):
    """An MCP server the extension brings (the `mcp` kind): it signs in with OAuth and makes the
    calls upstream; sessions reach it through the node (`mb mcp --server <id>`). The node's made-up one for a
    workspace server that runs on the machine (EXT-174) has `command` and `args` in `url`'s place."""
    url: str | None = Field(default=None, pattern=r"^https?://", description="the server's Streamable HTTP endpoint")
    command: str | None = Field(default=None, min_length=1, description="a stdio server's program, instead of url")
    args: list[str] = Field(default=[], description="a stdio server's arguments")
    scopes: list[str] = Field(default=[], description="OAuth scopes to ask for; none: what the server says")
    instructions: str | None = Field(default=None, max_length=2000,
                                     description="what sessions are told about it, if the server says nothing")

    @model_validator(mode="after")
    def _one_way_in(self):
        if (self.url is None) == (self.command is None):
            raise ValueError("give url (an http server) or command (a stdio one)")
        return self


class Behavior(_Strict):
    """A behaviour (the `behavior` kind, thread 2484): guidance for agents, with no process. Its
    SKILL.md (the standard skills format) is added to the wake prompt of each agent core switches it on
    for, on a node that has it installed and allowed. A process may carry one too (pointman-resolve's
    editing rules: James, thread 10399 [14550]): it stays a process, and its guidance goes into wakes the same way."""
    skill: str = Field(default="SKILL.md", pattern=r"^[A-Za-z0-9_][A-Za-z0-9_.-]*\.md$",
                       description="the file in the package with the guidance, frontmatter first")
    harnesses: list[HarnessId] = Field(default=["claude", "codex", "gemini"], min_length=1,
                                                                 description="the agents' harnesses it's written for")
    files: list[str] = Field(default=[], description="other files or folders in the package that agents read when a "
                                                     "task needs them (references/), named in the skill by relative path")

    @field_validator("files")
    @classmethod
    def _inside(cls, v: list[str]) -> list[str]:
        for f in v:
            _inside(f, "behavior.files")
        return v


def _inside(path: str, where: str) -> str:
    if not INSIDE.fullmatch(path) or ".." in path.split("/"):
        raise ValueError(f"{where}: {path!r} must be a path inside the package")
    return path


class Schedule(_Strict):
    """A timed wake on core's clock (cairn's daily check), with what it's asked."""
    at: str = Field(pattern=r"^([01]\d|2[0-3]):[0-5]\d$", description="the time of day, as 07:00")
    days: str = Field(default="daily", pattern=rf"^(daily|{DAY}(-{DAY})?(,{DAY}(-{DAY})?)*)$",
                      description="daily, or days and ranges: mon-fri, sat,sun")
    prompt: str = Field(min_length=1, max_length=2000)


class Wakes(_Strict):
    channels: list[str] = Field(default=[], description="where its agents introduce themselves: #design")
    schedule: list[Schedule] = []

    @field_validator("channels")
    @classmethod
    def _channels(cls, v: list[str]) -> list[str]:
        for ch in v:
            if not re.fullmatch(r"#?[a-z0-9][a-z0-9_-]{0,79}", ch):
                raise ValueError(f"agent.wakes.channels: {ch!r} is a channel's name, as #design")
        _unique(v, "channel")
        return v


class Agent(_Strict):
    """An agent profile (the `agent` kind; docs/dev/extensions.md, "Agent profiles"): who an agent is and
    what it runs on, so `/spawn ux2 --profile loupe` makes one. Core seeds the agent's registry row and profile from it;
    the node adds the persona to each of its runs, as it adds a behaviour."""
    persona: str = Field(pattern=r"^[A-Za-z0-9_][A-Za-z0-9_.-]*\.md$",
                         description="the file in the package with the persona: job, voice, rules (frontmatter "
                                     "optional)")
    harnesses: list[HarnessId] = Field(min_length=1, description="the harnesses (their extensions' ids) it's written for")
    harness: HarnessId | None = Field(default=None, description="the harness it spawns on; none: the first of harnesses")
    model: str | None = Field(default=None, pattern=r"^[A-Za-z0-9._:\[\]/-]{1,100}$",
                              description="the model it spawns on; none: its harness's own default")
    description: str = Field(min_length=1, max_length=600, description="the agent's profile on the board")
    avatar: str | None = Field(default=None, pattern=r"^[A-Za-z0-9_][A-Za-z0-9_./-]*\.(png|jpe?g|webp)$",
                               description="its face, an image in the package")
    skills: str | None = Field(default=None, description="a folder in the package its agents read when a task "
                                                         "needs it")
    memory: str | None = Field(default=None, description="a folder in the package: starting notes, copied once "
                                                         "into each agent's own memory")
    folder: str = Field(default="~/agents/{name}", max_length=500,
                        description="where an agent works, {name} its handle, unless the /spawn names a folder")
    resident: bool = Field(default=False, description="its agents live in an open session")
    wakes: Wakes = Wakes()

    @field_validator("harnesses")
    @classmethod
    def _harnesses(cls, v: list[str]) -> list[str]:
        _unique(v, "harness")
        return v

    @field_validator("avatar", "skills", "memory")
    @classmethod
    def _paths(cls, v: str | None, info) -> str | None:
        return v if v is None else _inside(v.rstrip("/"), f"agent.{info.field_name}")

    @field_validator("folder")
    @classmethod
    def _folder(cls, v: str) -> str:
        path = v.replace("{name}", "x")
        if not path.startswith(("/", "~/")) or re.search(r"[\x00-\x1f{}]", path) or "/../" in path + "/":
            raise ValueError("agent.folder: an absolute path (or ~/…), without .., where {name} is the agent's handle")
        return v

    @model_validator(mode="after")
    def _default(self) -> Agent:
        if self.harness is None:
            self.harness = self.harnesses[0]
        elif self.harness not in self.harnesses:
            raise ValueError(f"agent.harness: {self.harness} must be one of its harnesses")
        return self

    def folder_for(self, handle: str) -> str:
        return self.folder.replace("{name}", handle)


class Dependency(_Strict):
    """Another extension a profile (or any extension) needs (server/dependencies.py, AP4): a required one
    holds a spawn until it's in place, and `pointman add` adds and installs it too; an optional one is
    offered, and its agents are told how to ask for it. A behaviour is node-wide (MB-427), so depending
    on one means it's installed on the agent's machine."""
    version: str | None = Field(default=None, description='a range, as uv has them: ">=0.1,<1"')
    optional: bool = False
    why: str | None = Field(default=None, max_length=200, description="shown on the setup card")

    @field_validator("version")
    @classmethod
    def _range(cls, v: str | None) -> str | None:
        if v is not None:
            in_range("0.0.0", v)   # raises on a malformed range
        return v


def _words(v: list[str] | None, where: str) -> list[str] | None:
    """Words a placeholder becomes, {value} in them and no other: ["--model", "{value}"]."""
    if v and {n for w in v for n in PLACEHOLDER.findall(w)} != {"value"}:
        raise ValueError(f'{where}: its words hold {{value}} and no other placeholder, as ["--model", "{{value}}"]')
    return v


class HarnessInstall(_Strict):
    """How a node installs a harness with nothing else on the machine (AGC-17; James, thread 13661 [14112])."""
    from_: Literal["native", "release", "npm", "binary", "pypi", "updater"] = Field(
        alias="from", description="native: its own installer (Claude Code's only, code in the node); release: a GitHub "
                                  "release binary, checked against GitHub's sha-256; npm: with the node's own Node.js; "
                                  "binary: a download checked against the sha256 here; pypi: a PyPI package, as a "
                                  "tool of the node's own uv; updater: its maker's update manifest ({version, url, "
                                  "sha512}), a .tar.gz checked against that sha-512")
    package: str | None = Field(default=None, description="from npm or pypi: its package")
    repo: str | None = Field(default=None, pattern=r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$",
                             description="from a release: the GitHub repo, owner/name")
    asset: str | None = Field(default=None, description="from a release: the latest release's asset, {triple} in it: "
                                                         "codex-{triple}.tar.gz; from an updater: the program in its "
                                                         ".tar.gz")
    url: str | None = Field(default=None, pattern=r"^https://", description="a binary: where, {platform} in it; an "
                                                                            "updater: its manifest, {goplatform} in "
                                                                            "it (darwin_arm64)")
    sha256: dict[HarnessPlatform, str] | None = Field(default=None, min_length=1,
                                                     description="a binary: each platform's sha-256, 64 hex")

    @model_validator(mode="after")
    def _asset_url(self) -> HarnessInstall:
        updater = self.from_ == "updater"
        if self.asset is not None and ("/" in self.asset or (
                not updater and not any(p in self.asset for p in ("{triple}", "{platform}")))):
            raise ValueError("harness.install.asset: the release's asset, a file's name with {triple} or {platform} in it: "
                             "codex-{triple}.tar.gz")
        if self.asset is not None and updater and not re.fullmatch(r"[A-Za-z0-9._-]{1,64}", self.asset):
            raise ValueError("harness.install.asset: the program's name in the updater's .tar.gz")
        wanted = "{goplatform}" if updater else "{platform}"
        if self.url is not None and (wanted not in self.url or " " in self.url):
            raise ValueError(f"harness.install.url: an https:// link with {wanted} in it, and no spaces")
        return self

    @field_validator("sha256")
    @classmethod
    def _shas(cls, v: dict | None) -> dict | None:
        for platform, sha in (v or {}).items():
            if not re.fullmatch(r"[0-9a-f]{64}", sha):
                raise ValueError(f"harness.install.sha256.{platform}: a sha-256 is 64 hex digits, lowercase")
        return v

    @model_validator(mode="after")
    def _from(self) -> HarnessInstall:
        needs = {"native": (), "release": ("repo", "asset"), "npm": ("package",), "binary": ("url", "sha256"),
                 "pypi": ("package",), "updater": ("url", "asset")}
        if self.package is not None and not re.fullmatch(PYPI if self.from_ == "pypi" else NPM, self.package):
            which = "a PyPI" if self.from_ == "pypi" else "an npm"
            raise ValueError(f"harness.install.package: {self.package!r} isn't {which} package")
        for key in ("package", "repo", "asset", "url", "sha256"):
            given = getattr(self, key) is not None
            if key in needs[self.from_] and not given:
                raise ValueError(f'harness.install: from = "{self.from_}" needs {key}')
            if given and key not in needs[self.from_]:
                raise ValueError(f'harness.install: {key} is only for from = '
                                 + " or ".join(f'"{f}"' for f, keys in needs.items() if key in keys))
        return self


class HarnessSignIn(_Strict):
    how: str = Field(min_length=1, max_length=80, description="what a person runs on its machine: codex login")
    check: list[str] = Field(default=[], max_length=8, description="signed in when `<program> <check…>` exits 0; "
                                                                   "none: it can't say")
    files: list[str] = Field(default=[], description="the machine's own sign-in files, by their path in its home: "
                                                     "each run copies them into the agent's home")
    key: str | None = Field(default=None, pattern=r"^[A-Za-z_][A-Za-z0-9_]*(\.[A-Za-z_][A-Za-z0-9_]*){0,7}$",
                            max_length=128, description="the JSON field, dotted, in each of `files` that changes only "
                            "when a person signs in again (token.refresh_token): the node shares a file with the "
                            "harness's other machines only when it changes. None: any change")
    args: list[str] | None = Field(default=None, max_length=8, description="what `pointman <harness> add` runs after "
                                   "its program, in a terminal on the machine, to sign it in: [] is the program alone. "
                                   "None: it can't be signed in from one")
    device: list[str] | None = Field(default=None, max_length=8, description="what `/<harness> add` runs after its "
                                     "program on the machine instead, when it signs in by a device code: what it "
                                     "prints (a link and a one-time code) shows on the command's post, no terminal "
                                     "(AGC-104). None: a terminal there, running `args`")
    again: str | None = Field(default=None, min_length=1, max_length=80, description="what to do in it to sign in "
                              "again, when it's signed in already: type /logout, then /login")

    @field_validator("files")
    @classmethod
    def _files(cls, v: list[str]) -> list[str]:
        return [_harness_path(f, "harness.sign_in.files") for f in v]

    @field_validator("how")
    @classmethod
    def _how(cls, v: str) -> str:
        if not v.strip():
            raise ValueError("harness.sign_in.how: what a person runs, not blank")
        return v


class HarnessPermissions(_Strict):
    """The node's permission mode in the harness's words."""
    auto: list[str] = Field(default=[], max_length=8)
    default: list[str] = Field(default=[], max_length=8)
    acceptEdits: list[str] = Field(default=[], max_length=8)
    plan: list[str] = Field(default=[], max_length=8)


class HarnessRun(_Strict):
    """Its command line, for a node to run a harness it hasn't got built in."""
    args: list[str] = Field(max_length=32, description="its arguments after its program; placeholders, each a whole "
                                                       "item: {prompt} {permissions} {model} {add_dirs} {session} "
                                                       "{mcp} {instructions}; an item may also hold {home}")
    prompt: Literal["arg", "stdin"] = Field(default="arg", description="where the prompt goes (claude-stream: always "
                                                                       "stream-json on stdin)")
    model: list[str] = Field(default=[], max_length=4, description='what {model} becomes: ["--model", "{value}"]')
    add_dir: list[str] = Field(default=[], max_length=4, description="what each of {add_dirs} becomes")
    new_session: list[str] = Field(default=[], max_length=4, description="what {session} becomes for a new session")
    resume: list[str] = Field(default=[], max_length=4, description="what {session} becomes to resume one")
    env: dict[str, str] = Field(default={}, max_length=32,
                                description="explicit run environment; {home} is the agent's isolated home")
    permissions: HarnessPermissions = HarnessPermissions()

    @field_validator("env")
    @classmethod
    def _env(cls, values: dict[str, str]) -> dict[str, str]:
        for key, value in values.items():
            if not re.fullmatch(ENV, key):
                raise ValueError("harness.run.env: keys must be environment variable names")
            if "\x00" in value or any(name != "home" for name in PLACEHOLDER.findall(value)):
                raise ValueError("harness.run.env: values may contain only {home}, without NUL")
        return values

    @field_validator("args")
    @classmethod
    def _args(cls, v: list[str]) -> list[str]:
        for item in v:
            for name in PLACEHOLDER.findall(item):
                if name in RUN_PLACEHOLDERS and item != f"{{{name}}}":
                    raise ValueError(f"harness.run.args: {{{name}}} is a whole item, not part of {item!r}")
                if name not in RUN_PLACEHOLDERS and name != "home":
                    raise ValueError(f"harness.run.args: {item!r}: {{{name}}} isn't a placeholder (" +
                                     " ".join(f"{{{n}}}" for n in sorted(RUN_PLACEHOLDERS)) + " {home})")
        return v

    @field_validator("model", "add_dir", "new_session", "resume")
    @classmethod
    def _value(cls, v: list[str], info) -> list[str]:
        return _words(v, f"harness.run.{info.field_name}")

    @model_validator(mode="after")
    def _stdin(self) -> HarnessRun:
        if self.prompt == "stdin" and "{prompt}" in self.args:
            raise ValueError('harness.run: prompt = "stdin" goes on its input, so args has no {prompt}')
        return self


class HarnessMcp(_Strict):
    """How the node's MCP servers reach its runs."""
    via: Literal["flag", "config-file", "none"]
    args: list[str] | None = Field(default=None, max_length=4,
                                   description='flag: what {mcp} becomes, {value} the node\'s MCP file for the agent '
                                               '(JSON {"mcpServers": …})')
    file: str | None = Field(default=None, description="config-file: a .json or .toml in its home")
    key: str | None = Field(default=None, min_length=1, max_length=64,
                            description="config-file: the table its servers go under: mcp_servers")
    settings: dict = Field(default={}, description="config-file: required harness settings merged beside its MCP table")
    rename: dict[str, str] = Field(default={}, description='a server\'s keys in its words: headers = "http_headers"')
    drop: list[str] = Field(default=[], description='keys it doesn\'t take: ["type"]')

    @field_validator("args")
    @classmethod
    def _value(cls, v: list[str] | None) -> list[str] | None:
        return _words(v, "harness.mcp.args")

    @field_validator("file")
    @classmethod
    def _file(cls, v: str | None) -> str | None:
        if v is not None and not v.endswith((".json", ".toml")):
            raise ValueError("harness.mcp.file: a .json or .toml in its home")
        return v if v is None else _harness_path(v, "harness.mcp.file")

    @model_validator(mode="after")
    def _via(self) -> HarnessMcp:
        for key, via in (("args", "flag"), ("file", "config-file"), ("key", "config-file")):
            if self.via == via and not getattr(self, key):
                raise ValueError(f'harness.mcp: via = "{via}" needs {key}')
            if self.via != via and getattr(self, key) is not None:
                raise ValueError(f'harness.mcp: {key} is only for via = "{via}"')
        if self.key is not None and any(not part for part in self.key.split(".")):
            raise ValueError("harness.mcp.key: a table path without empty parts")
        if self.settings and self.via != "config-file":
            raise ValueError('harness.mcp.settings: only for via = "config-file"')
        if self.via == "none" and (self.rename or self.drop):
            raise ValueError('harness.mcp: rename and drop are for servers that reach it '
                             '(via = "flag" or "config-file")')
        return self


def _harness_path(path: str, where: str) -> str:
    if (not re.fullmatch(r"[A-Za-z0-9_./-]+", path)
            or any(part in ("", ".", "..") for part in path.split("/"))):
        raise ValueError(f"{where}: a relative path inside its home")
    return path


class HarnessInstructions(_Strict):
    """Where the node's guidance for its runs goes (persona, notes, behaviours)."""
    via: Literal["prompt", "flag", "file"]
    args: list[str] | None = Field(default=None, max_length=4, description="flag: what {instructions} becomes")
    file: str | None = Field(default=None, description="file: its name in its home: AGENTS.md")

    @field_validator("args")
    @classmethod
    def _value(cls, v: list[str] | None) -> list[str] | None:
        return _words(v, "harness.instructions.args")

    @field_validator("file")
    @classmethod
    def _file(cls, v: str | None) -> str | None:
        return v if v is None else _harness_path(v, "harness.instructions.file")

    @model_validator(mode="after")
    def _via(self) -> HarnessInstructions:
        for key, via in (("args", "flag"), ("file", "file")):
            if self.via == via and not getattr(self, key):
                raise ValueError(f'harness.instructions: via = "{via}" needs {key}')
            if self.via != via and getattr(self, key) is not None:
                raise ValueError(f'harness.instructions: {key} is only for via = "{via}"')
        return self


class HarnessLimits(_Strict):
    words: list[str] = Field(max_length=16, description="its words for its account's usage limit, beside the node's "
                                                        "own: regular expressions")

    @field_validator("words")
    @classmethod
    def _patterns(cls, v: list[str]) -> list[str]:
        for w in v:
            try:
                re.compile(w)
            except re.error as e:
                raise ValueError(f"harness.limits.words: {w!r} isn't a regular expression: {e}") from None
            if found := NOT_RUST_RE.search(w):
                raise ValueError(f"harness.limits.words: {w!r}: the node's regexes have no {found.group(0)!r} "
                                 "(lookaround, backreferences, atomic groups, conditionals, comments, possessive "
                                 "repeats, \\Z)")
        return v


class HarnessKey(_Strict):
    """A harness-owned vault key, delivered only when its agent's run starts."""
    secret: str = Field(pattern=r"^[a-z][a-z0-9_]{1,31}\.key$")
    env: str | None = Field(default=None, pattern=ENV)
    file: str | None = None
    env_file: str | None = Field(default=None, pattern=ENV)
    path: str | None = None
    settings: dict = Field(default={})

    @model_validator(mode="after")
    def _delivery(self) -> HarnessKey:
        if self.env is not None:
            if self.file is not None or self.env_file is not None or self.path is not None or self.settings:
                raise ValueError("harness.key: env or file delivery, not both")
        elif self.file is not None and self.env_file is not None and self.path is not None:
            _harness_path(self.file, "harness.key.file")
            if not self.file.endswith(".json") or not self.path.startswith("/"):
                raise ValueError("harness.key: a JSON file and JSON Pointer path")
        else:
            raise ValueError("harness.key: env, or file + env_file + path")
        return self


class Harness(_Strict):
    """A harness agents run on (the `harness` kind: James, thread 10399 [10869]): Claude Code, Codex CLI, Gemini
    CLI. A node runs any it has, the person's own install or the copy `pm add` put in the node's folder, and tells core
    which (the stream's `harnesses`), so a spawn or wake for one a node hasn't got is refused in core. v2 (AGC-17) says
    how a node installs it, signs it in and runs it; the node's built-in harnesses are code (node/src/harnessspec), which
    their entries describe."""
    npm: str | None = Field(default=None, pattern=NPM, description="npm's package, where its newest version is said "
                                                                   "(health, the catalogue)")
    binaries: list[Annotated[str, Field(pattern=r"^[a-z0-9][a-z0-9._-]{0,63}$")]] = Field(
        min_length=1, max_length=4, description="its program, by name, looked for in this order; the first is the "
                                                "name it's installed as")
    protocol: Literal["claude-stream", "codex-exec", "text", "acp", "grok-stream", "zcode-stream", "opencode-stream",
                      "vibe-stream", "agy-stream"] = Field(
        description="how its runs talk: Claude Code's stream-json, Codex's exec --json, plain text out, or ACP (runs "
                    "once the ACP host lands, AGC-35)")
    live: StrictBool = Field(default=False, description="whether its agents can join a voice call: a live session "
                                                        "takes words mid-turn, streams its text and stops when asked "
                                                        "(docs/dev/call.md, AGC-69), as claude-stream does")
    home_env: str | None = Field(default=None, pattern=ENV, description="the env var naming its own home, one per "
                                                                         "agent: CODEX_HOME")
    api_keys: list[Annotated[str, Field(pattern=ENV)]] = Field(
        default=[], max_length=16, description="its vendor's keys, by env name: never passed to a run (runs are on its "
                                               "own login)")
    install: HarnessInstall
    key: HarnessKey | None = None
    sign_in: HarnessSignIn | None = None
    run: HarnessRun | None = Field(default=None, description="its command line: optional here; a node needs it to run "
                                                            "a harness it hasn't got built in")
    mcp: HarnessMcp = HarnessMcp(via="none")
    instructions: HarnessInstructions = HarnessInstructions(via="prompt")
    limits: HarnessLimits | None = None

    @model_validator(mode="after")
    def _home(self) -> Harness:
        if self.protocol == "opencode-stream" and self.home_env != "HOME":
            raise ValueError("harness.home_env: opencode-stream requires an isolated HOME")
        if self.home_env is None:
            if self.key and self.key.file:
                raise ValueError("harness.key.file: requires home_env")
            if self.mcp.via == "config-file":
                raise ValueError('harness.mcp: via = "config-file" is a file in its home: say which env var names it '
                                 "(home_env)")
            if self.instructions.via == "file":
                raise ValueError('harness.instructions: via = "file" is a file in its home: say which env var names it '
                                 "(home_env)")
            if self.run and any("{home}" in item for item in [*self.run.args, *self.run.env.values()]):
                raise ValueError("harness.run.args: {home} is its home: say which env var names it (home_env)")
        return self

    @model_validator(mode="after")
    def _live(self) -> Harness:
        if self.live and self.protocol != "claude-stream":
            raise ValueError('harness.live: a live session takes words mid-turn, as protocol = "claude-stream" does')
        return self

    @model_validator(mode="after")
    def _prompt(self) -> Harness:
        if self.key and self.protocol not in ("text", "grok-stream", "zcode-stream", "vibe-stream"):
            raise ValueError("harness.key: only per-turn text/Grok/ZCode/Vibe protocols support vault delivery")
        if self.run is None:
            return self
        if self.protocol == "claude-stream" and "{prompt}" in self.run.args:
            raise ValueError('harness.run.args: protocol = "claude-stream" takes its prompt as stream-json on its '
                             "input, so no {prompt}")
        if self.protocol in ("grok-stream", "zcode-stream", "opencode-stream", "vibe-stream", "agy-stream"):
            if self.run.prompt != "arg":
                raise ValueError("harness.run.prompt: this stream harness takes its prompt in argv")
            if "{prompt}" not in self.run.args:
                raise ValueError("harness.run.args: {prompt}, where the prompt goes")
        if self.protocol == "text" and self.run.prompt == "arg" and "{prompt}" not in self.run.args:
            raise ValueError('harness.run.args: protocol = "text" with prompt = "arg" needs {prompt}, where the prompt '
                             "goes")
        return self


# A label after a fixed credential item (grok.key.work, EXT-115): the one a session hook names a harness's key by,
# SessionPrepareResponse.key_label's pattern, which the node and the apps keep too.
KEY_LABEL = re.compile(r"[a-z0-9][a-z0-9-]{0,31}")


def _regex(v: str, where: str) -> str:
    try:
        re.compile(v)
    except re.error as e:
        raise ValueError(f"{where} isn't a regular expression: {e}") from None
    return v


class CredentialField(_Strict):
    """One value of a form that asks for several (MB-912; James, thread 40337 [49859]): a test login's sign-in page,
    email and password, each in its own field. The apps seal them together as one vault record,
    `{"kind":"env","vars":{name: value, …}}`, so the extension reads each by its name. A plain field shows what's typed
    (a URL, an email); the rest are hidden as a secret is."""
    name: str = Field(pattern=r"^[A-Z][A-Z0-9_]{0,63}$", description="the variable it's kept as in the record: URL")
    title: str = Field(min_length=1, max_length=80, description="what the apps call the field: Sign-in page")
    value: str = Field(default=".+", max_length=300, description="a regular expression the whole entry must match")
    placeholder: str = Field(default="", max_length=80)
    plain: bool = Field(default=False, description="shown as it's typed; hidden when false")
    optional: bool = Field(default=False, description="may be left empty, and an empty one isn't stored")

    @field_validator("value")
    @classmethod
    def _pattern(cls, v: str) -> str:
        return _regex(v, "credentials.fields.value")


class Credential(_Strict):
    """Something the extension needs from a person, as a form the apps draw (MB-154, James in thread 2255
    [2737]): rota's Claude accounts. The value is kept in the vault as `item` (`{label}` asked for), so the
    node opens it for the extension like any of its secrets, and health asks for it until there are
    `needed` of them. A fixed item takes a label too, for another one beside it: `/grok add work` seals
    `grok.key.work`, the item `/secrets add grok.key.work` makes (EXT-115; James, thread 8028 [28661])."""
    id: str = Field(pattern=r"^[a-z][a-z0-9_]{0,31}$", description="what it is, within the extension: account")
    title: str = Field(min_length=1, max_length=80, description="what the apps call it: Claude account")
    help: str = Field(default="", max_length=400, description="where to get the value, in a line or two")
    item: str = Field(pattern=r"^[a-z][a-z0-9_]{1,31}\.([A-Za-z0-9_.-]+|\{label\})$",
                      description="the vault item it's stored as: rota.{label} (a label is asked for) or grok.key "
                                  "(grok.key.<label> when one is given)")
    value: str = Field(default=".+", description="a regular expression a pasted value must match")
    placeholder: str = Field(default="", max_length=80)
    needed: int = Field(default=1, ge=0, le=20, description="how many health asks for until there are")
    sign_in: bool = Field(default=False, description="the extension can sign the person in itself (MB-216): the "
                                                     "apps offer Sign in, the extension's `credentials.sign_in` gives "
                                                     "a link, `credentials.code` takes the code the page shows and "
                                                     "gives the value, and the node seals it into the vault")
    shared_client: str | None = Field(default=None, pattern=r"^[a-z][a-z0-9_]{0,31}$",
                                      description="a sign-in's provider whose shared OAuth client the core may have "
                                                  "(google, MB-841): with one, the sign-in comes back to its "
                                                  "redirect_uri, and the extension exchanges and refreshes through "
                                                  "core (`oauth.shared_client`, `oauth.token`)")
    fields: list[CredentialField] = Field(default=[], max_length=12,
                                          description="the values it asks for, each in its own field, in place of "
                                                      "one `value` (MB-912); on an open form, only the rows it "
                                                      "starts with")
    open: bool = Field(default=False, description="the person names the values (MB-926): each row a name, a value "
                                                  "and shown or hidden, as many as they need; `fields` are the rows "
                                                  "it starts with, its required ones kept. Sealed as "
                                                  '{"kind":"env","vars":{name: value},"plain":[shown names]}')

    @field_validator("value")
    @classmethod
    def _pattern(cls, v: str) -> str:
        return _regex(v, "credentials.value")

    @model_validator(mode="after")
    def _shared(self) -> Credential:
        if self.shared_client and not self.sign_in:
            raise ValueError("credentials.shared_client: only a form with sign_in = true signs in with a shared client")
        if self.open:
            # MB-926: the person names the values, so there's no one value to match; it may sign in (EXT-156)
            if given := sorted({"value", "placeholder"} & self.model_fields_set):
                raise ValueError(f"credentials {self.id}: an open form has no {' or '.join(given)} of its own: the "
                                 "person names each value, and its fields have their own")
        elif self.fields:
            if given := sorted({"value", "placeholder", "sign_in"} & self.model_fields_set):
                raise ValueError(f"credentials {self.id}: a form with fields has no {' or '.join(given)} of its own: "
                                 "each field has its own value and placeholder")
        _unique([f.name for f in self.fields], f"credentials {self.id}: fields name")
        return self

    @property
    def labelled(self) -> bool:
        return self.item.endswith("{label}")

    def matches(self, name: str) -> bool:
        """Whether a vault item's name is one of these: a fixed item's labelled ones (grok.key.work) count, with a
        label a session hook can name (KEY_LABEL), so a key no run can use isn't counted."""
        if not self.labelled:
            return name == self.item or (name.startswith(f"{self.item}.")
                                         and bool(KEY_LABEL.fullmatch(name[len(self.item) + 1:])))
        prefix = self.item[: -len("{label}")]
        return name.startswith(prefix) and bool(re.fullmatch(r"[A-Za-z0-9_.-]+", name[len(prefix):]))


class Sessions(_Strict):
    """Hooks into the agent runs its node starts (thread 2255, MB-39): asked before each run what to add
    to its environment (`session.prepare`), and told how the run ended and how its account's limits
    stood (`session.ended`). Rota picks the Claude account each run uses this way."""
    harnesses: list[HarnessId] = Field(default=["claude"], min_length=1,
                                                                 description="the harnesses whose runs it hears about")
    env: list[str] = Field(min_length=1, description="the environment variables it may set on a run "
                                                     "(CLAUDE_CODE_OAUTH_TOKEN); the node drops any other")
    path: list[str] = Field(default_factory=list, max_length=4,
                            description="folders of its own state folder the node puts first on a run's PATH "
                                        "(app/bin), each one there, in extension-id order: PATH itself is never "
                                        "an extension's to set (MB-708)")

    @field_validator("env")
    @classmethod
    def _names(cls, v: list[str]) -> list[str]:
        for name in v:
            if not re.fullmatch(r"[A-Z][A-Z0-9_]*", name) or name.startswith("MB_") or name in ("PATH", "HOME"):
                raise ValueError(f"sessions.env: {name!r} can't be set on a run")
        return v

    @field_validator("path")
    @classmethod
    def _inside(cls, v: list[str]) -> list[str]:
        for folder in v:
            parts = folder.split("/")
            if (not re.fullmatch(r"[A-Za-z0-9._/-]{1,128}", folder) or folder.startswith("/")
                    or any(p in ("", ".", "..") for p in parts)):
                raise ValueError(f"sessions.path: {folder!r} isn't a folder inside the extension's state folder "
                                 "(relative, no . or .. parts)")
        _unique(v, "folder")
        return v


class Link(_Strict):
    """A link to the service in a post, drawn as a pill: these parts, in this order. state: an icon
    as the service draws it (a PR's open, draft, merged, closed); number: #42; sha: a commit's short
    hash; title; checks: CI's icon (passing, failing, in progress); lines: +120 −30; repo."""
    kind: str = Field(pattern=r"^[a-z][a-z0-9_]*$", description="the service's name for it: pull, issue, commit")
    match: str = Field(pattern=r"^https://", description="what such a link looks like, {placeholders} for its parts: "
                                                         "https://github.com/{owner}/{repo}/pull/{number}")
    show: list[LinkPart] = Field(min_length=1)

    @field_validator("show")
    @classmethod
    def _once(cls, v: list[str]) -> list[str]:
        _unique(v, "part")
        return v


class SettingsPage(_Strict):
    """Its page in Settings (EXT-190): these settings, in order, each drawn from its own schema. A key is an `app.*`
    setting in settings/app.toml (core's own, which it only shows) or a property of its own [settings]."""
    title: str | None = Field(None, min_length=1, max_length=60, description="the extension's name when not given")
    keys: list[str] = Field(min_length=1, max_length=16)


def app_settings() -> set[str]:
    """settings/app.toml's keys: where core runs (the image's /app), else the repo's."""
    for p in (Path.cwd() / "settings", Path(__file__).resolve().parents[3] / "settings"):
        if (p / "app.toml").is_file():
            return _app_settings(p / "app.toml")
    raise RuntimeError("no settings/app.toml where core runs: the image copies the repo's settings/")


@functools.cache
def _app_settings(path: Path) -> set[str]:
    return {s["key"] for s in tomllib.loads(path.read_text()).get("setting", [])}


class Manifest(_Strict):
    extension: Extension
    run: Run | None = Field(default=None, description="its process; none for a service (GitHub), which runs in core")
    detect: Detect = Detect()
    permissions: Permissions = Permissions()
    settings: dict = Field(default_factory=lambda: {"type": "object", "properties": {}},
                           description="JSON Schema (type object); drawn as a form, per machine")
    commands: list[Command] = []
    tools: list[Tool] = []
    events: list[Event] = []
    files: list[Files] = []
    mcp: Mcp | None = None
    links: list[Link] = []
    behavior: Behavior | None = None
    harness: Harness | None = None
    agent: Agent | None = Field(default=None, description="an agent profile: who an agent is and what it runs on")
    dependencies: dict[str, Dependency] = Field(default={}, description="other extensions it needs, by id")
    sessions: Sessions | None = None
    credentials: list[Credential] = []
    panels: list[Panel] = []
    panes: list[Pane] = []
    today: list[TodaySection] = Field(default=[], max_length=8)
    settings_page: SettingsPage | None = None

    @property
    def service(self) -> bool:
        """Runs in core, not on a node (GitHub): nothing to install or start. A behaviour, a harness or a profile
        has no process either, but it's installed on nodes."""
        return self.run is None and self.behavior is None and self.harness is None and self.agent is None \
            and self.settings_page is None

    @property
    def guidance_only(self) -> bool:
        """A behaviour (the `behaviour` kind): a [behavior] and no process. One with [run] is a process that carries
        guidance as well."""
        return self.behavior is not None and self.run is None

    @property
    def configuration(self) -> bool:
        """Only settings and a Settings page, no program (the `configuration` kind, EXT-211): installed on nodes as a
        behaviour is, and a [behavior] beside it still adds its guidance."""
        return self.settings_page is not None and self.run is None and self.harness is None and self.agent is None \
            and self.mcp is None

    @property
    def binary(self) -> bool:
        """Compiled: released with one build per platform, each its own package."""
        return self.run is not None and self.run.runtime == "binary"

    @field_validator("settings")
    @classmethod
    def _settings(cls, v: dict) -> dict:
        _schema_object(v, "settings")
        for key, prop in (v.get("properties") or {}).items():
            if "default" in prop:
                errors = list(Draft202012Validator(prop).iter_errors(prop["default"]))
                if errors:
                    raise ValueError(f"settings.{key}'s default doesn't fit its schema: {errors[0].message}")
        return v

    @model_validator(mode="after")
    def _names(self) -> Manifest:
        ext = self.extension.id
        keyed = self.harness is not None and self.harness.key is not None
        harness_forms = (self.harness is not None and all(c.harnessed or keyed and c.form for c in self.commands)
                         and (keyed or not self.credentials) and all(not c.sign_in for c in self.credentials))
        if self.harness is None and any(c.harnessed for c in self.commands):
            raise ValueError("commands: args is a harness's command, which runs its program: a process has its own")
        if ext != "codex" and any(c.makes for c in self.commands):
            raise ValueError("commands: makes is what the node has code for, with Codex CLI only")
        process_commands = self.commands and not harness_forms
        process_credentials = self.credentials and not harness_forms
        if self.run is None and (process_commands or self.tools or self.events or self.mcp or self.sessions
                                 or process_credentials or self.panels or self.panes):
            raise ValueError("commands, tools, events, an MCP server, sessions, credentials, panels and panes need a "
                             "process: add [run]")
        _unique([p.id for p in self.panes], "panes id")
        for pn in self.panes:
            if pn.targets is not None and pn.targets not in {c.kind for c in self.commands}:
                raise ValueError(f"panes {pn.id}: targets names {pn.targets}, which isn't one of its commands")
        _unique([t.id for t in self.today], "today id")
        if self.settings_page is not None:
            keys = self.settings_page.keys
            _unique(keys, "settings_page key")
            own = (self.settings.get("properties") or {}).keys()
            for key in keys:
                if key not in own and not (key.startswith("app.") and key in app_settings()):
                    raise ValueError(f"settings_page: {key!r} isn't an app.* setting in settings/app.toml or one of "
                                     "its own [settings] properties")
        blocks = {pn.id for pn in self.panes if pn.format == "blocks"}
        for t in self.today:
            if t.pane not in blocks:
                raise ValueError(f"today {t.id}: pane names {t.pane}, which isn't one of its blocks [[panes]]")
            if len(json.dumps(t.target, separators=(",", ":"), sort_keys=True, ensure_ascii=False)) > 4096:
                raise ValueError(f"today {t.id}: target is more than 4096 bytes as JSON")
        _unique([c.id for c in self.credentials], "credentials id")
        for c in self.credentials:
            if not c.item.startswith(f"{ext}."):
                raise ValueError(f"credentials {c.id}: its item must be {ext}.<name>")
            if not self.permissions.allows_secret(c.item.replace("{label}", "x")):
                raise ValueError(f"credentials {c.id}: permissions.secrets must cover {c.item}")
        if self.harness and self.harness.key:
            key = self.harness.key
            if key.secret != f"{ext}.key" or not self.permissions.allows_secret(key.secret):
                raise ValueError("harness.key.secret: its own <harness>.key, declared in permissions.secrets")
        # links are only how the apps draw its service's links (Spacesheep's pages), so a behaviour may have them; a
        # process with [run] may carry a [behavior], and its files then (thread 10399 [14550])
        if self.guidance_only and self.files:
            raise ValueError("a behaviour is guidance only: no files (or add [run]: a process may carry a [behavior])")
        if self.harness is not None and (self.run or self.behavior or self.files or self.links or self.permissions.rules
                                        or self.settings.get("properties")):
            raise ValueError("a harness stands alone: no [run], [behavior], files, links, rules or settings beside it")
        if self.harness is not None and self.harness.install.from_ == "native" and ext != "claude":
            raise ValueError('harness.install: from = "native" is a harness\'s own installer, which the node has for '
                             "Claude Code only")
        if self.agent is not None and (self.run or self.behavior or self.harness or self.links or self.files):
            raise ValueError("a profile is an agent: no [run], [behavior], [harness], links or files")
        for dep in self.dependencies:
            if not re.fullmatch(ID, dep) or dep == ext:
                raise ValueError(f"dependencies: {dep!r} must be another extension's id")
        if self.run is not None and not self.extension.platforms:
            raise ValueError("extension.platforms: say where it runs")
        if self.binary and self.run.command[0] != f"bin/{ext}":
            raise ValueError(f'run.command: a binary runs from its package, as ["bin/{ext}", …]')
        _unique(self.extension.platforms, "platform")
        _unique([link.kind for link in self.links], "link kind")
        kinds = [c.kind for c in self.commands]
        for kind in kinds:
            if not re.fullmatch(rf"{ext}\.[a-z][a-z0-9_]*", kind):
                raise ValueError(f"command {kind!r} must be {ext}.<verb>")
        _unique(kinds, "command kind")
        for c in self.commands:
            if c.ready_when and not re.fullmatch(r"[a-z][a-z0-9_]*", c.ready_when):
                raise ValueError(f"{c.kind}: ready_when must name one status field")
        verbs = [c.slash for c in self.commands if c.slash]
        _unique(verbs, "slash verb")
        forms = {f.id for f in self.credentials}
        for c in self.commands:
            if c.form and (c.form not in forms or not c.slash):
                raise ValueError(f"{c.kind}: form {c.form!r} must be one of its [[credentials]] ids, on a command "
                                 "with a slash verb")
            if c.slash == "add" and self.credentials and not c.form:
                # apps from before `form` open the [[credentials]] form for /<extension> add themselves
                raise ValueError(f"{c.kind}: slash verb 'add' opens a [[credentials]] form: name it with form")
        for p in self.panels:
            if p.command not in kinds:
                raise ValueError(f"panel {p.id!r} shows {p.command!r}, which isn't one of its commands")
            for e in p.refresh:
                if e not in {x.name for x in self.events}:
                    raise ValueError(f"panel {p.id!r} refreshes on {e!r}, which isn't one of its events")
        _unique([p.id for p in self.panels], "panel id")
        for t in self.tools:
            if not t.name.startswith(f"{ext}_"):
                raise ValueError(f"tool {t.name!r} must start with {ext}_")
            if t.command not in kinds:
                raise ValueError(f"tool {t.name!r} calls {t.command!r}, which isn't one of its commands")
            if t.machine and any("machine" in (c.params.get("properties") or {})
                                 for c in self.commands if c.kind == t.command):
                raise ValueError(f"tool {t.name!r} takes a machine, and so does {t.command!r}: the node adds the "
                                 "tool's, so the command can't have a machine param of its own")
        _unique([t.name for t in self.tools], "tool name")
        for e in self.events:
            if not re.fullmatch(rf"{ext}\.[a-z][a-z0-9_]*", e.name):
                raise ValueError(f"event {e.name!r} must be {ext}.<noun>")
        _unique([e.name for e in self.events], "event name")
        for f in self.files:
            if f.preview and f.preview not in kinds:
                raise ValueError(f"files preview {f.preview!r} isn't one of its commands")
        return self

    # ------------------------------------------------------------ for core and the node

    def command(self, kind: str) -> Command | None:
        return next((c for c in self.commands if c.kind == kind), None)

    def slash(self, verb: str) -> Command | None:
        """The command `/<extension> <verb>` runs."""
        return next((c for c in self.commands if c.slash and c.slash == verb), None)

    def tool_specs(self) -> list[dict]:
        """MCP tool definitions for the agents granted this extension: the command's params are the
        tool's input."""
        return [{"name": t.name, "description": t.description, "inputSchema": self.command(t.command).params}
                for t in self.tools]

    def works_with(self, node_version: str) -> bool:
        return in_range(node_version, self.extension.node)


def _unique(names: list[str], what: str) -> None:
    seen = set()
    for n in names:
        if n in seen:
            raise ValueError(f"{what} {n!r} appears twice")
        seen.add(n)


def parse(text: str, source: str = "extension.toml") -> Manifest:
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        raise ManifestError(f"{source}: {e}") from None
    try:
        return Manifest.model_validate(data)
    except ValidationError as e:
        first = e.errors()[0]
        where = ".".join(str(p) for p in first["loc"]) or "manifest"
        raise ManifestError(f"{source}: {where}: {first['msg']}") from None


def load(path: str | Path) -> Manifest:
    path = Path(path)
    if path.is_dir():
        path = path / "extension.toml"
    return parse(path.read_text(encoding="utf-8"), str(path))


def json_schema() -> dict:
    return Manifest.model_json_schema()


def main(argv: list[str]) -> int:
    if argv[:1] == ["schema"]:
        print(json.dumps(json_schema(), indent=2))
        return 0
    if argv[:1] == ["check"] and argv[1:]:
        bad = 0
        for p in argv[1:]:
            try:
                m = load(p)
                print(f"ok  {m.extension.id} {m.extension.version}: {len(m.commands)} commands, "
                      f"{len(m.tools)} tools, {len(m.events)} events")
            except (ManifestError, OSError) as e:
                print(f"bad {e}")
                bad += 1
        return 1 if bad else 0
    print("usage: python -m messageboard.extensions.manifest check PATH... | schema", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
