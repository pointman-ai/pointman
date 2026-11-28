"""Extension dependencies (AP4, MB-402; patchbay's interface, thread 7431 [13370]; the design's "The dependency
graph"): what an extension's `[dependencies]` need on a machine, and what would put each in place.

- **A need** is `{id, kind, required, why, version, state, tier, action, name}` (and `repo`, the marketplace's, for
  one not in the catalogue). Its `kind` comes from the
  dependency's own manifest in the workspace's catalogue: an MCP server is `mcp`, a harness `harness`, a service
  (it runs in core, GitHub) `core`, and anything installed on nodes (a process, a behaviour) `node`. One of the
  workspace's MCP servers of that name is `mcp` too.
- **Its state:** `ok`; `missing` or `outdated`, from that machine's node health (its `extension/<id>` part's
  version against the range; one turned off there, `stopped`, is missing); `not_in_catalogue`, with the
  marketplace's `tier` for that id (official before verified before community, extension_releases.find), or no
  version in the catalogue fits the range; `unsupported`, when the dependency's
  `platforms` leave that machine out; `unconnected`, for a core service that isn't connected.
- **Its action:** `add` (to the catalogue), `install` or `upgrade` (on that machine), `grant` (one of the
  workspace's MCP servers, to the agent), `connect` (a person's: a service's sign-in), or none.
- **Who uses it:** a spawn from a profile (spawning.py: the profile itself is its first need, then its
  dependencies; one setup card, approvals.py, then the spawn waits in `setup` until the required node needs are
  `ok` in that machine's health), `agent.wake`'s `missing` (an agent's
  optional ones still not in place), and `pointman add`'s install, which adds and installs the required ones.

A dependency is one level: its own dependencies are its own `pointman add`'s.
"""

from __future__ import annotations

import json
import re

from ..extensions.manifest import ManifestError, in_range
from . import extension_releases, mcp_servers, names

KINDS = ("node", "mcp", "harness", "core")
STATES = ("ok", "missing", "outdated", "not_in_catalogue", "unsupported", "unconnected")
ACTIONS = ("add", "install", "upgrade", "grant", "connect")
HOLDS = ("node", "mcp", "harness")       # what a spawn waits for: installed on its machine
# the marketplace's kinds (docs/dev/marketplace.md) as a need's
INDEX_KINDS = {"process": "node", "behavior": "node", "profile": "node", "mcp": "mcp", "harness": "harness",
               "core": "core"}
OS = {"macos": "macos", "darwin": "macos", "linux": "linux", "windows": "windows"}

# the services core runs (registry.services), and whether one is connected for a workspace: app.py sets them
services = lambda: {}  # noqa: E731
# the harnesses on a machine's stream nodes with their versions, [{id, version}], or None when none says
# (app.py sets it from the stream)
stream_harnesses = lambda machine: None  # noqa: E731


def kind_of(m) -> str:
    """A dependency's kind, from its own manifest."""
    if m.mcp is not None:
        return "mcp"
    if m.harness is not None:
        return "harness"
    if m.service:
        return "core"
    return "node"


def connected(conn, workspace_id: int, ext: str) -> bool:
    """Whether a service core runs is connected for the workspace, as its list shows it: GitHub once core takes its
    deliveries and, with the App, the workspace installed it somewhere (v1/extensions.py's _github); any other
    one is ready."""
    if ext != "github":
        return True
    from . import github, github_app

    return bool(github_app.webhook_secrets()) and (github_app.app() is None or bool(github.webhook_secret())
                                                   or bool(github_app.installations(conn, workspace_id)))


# ---------------------------------------------------------------- a machine


def parts_on(conn, workspace_id: int, machine: str | None) -> dict[str, dict] | None:
    """A machine's last health report, by part id; None when its node never reported."""
    if not machine:
        return None
    row = conn.execute("SELECT parts FROM node_health WHERE workspace_id = ? AND machine_id = ?",
                       (workspace_id, names.machine_number(conn, machine, make=False))).fetchone()
    if row is None:
        return None
    return {p["id"]: p for p in json.loads(row["parts"]) if isinstance(p, dict) and p.get("id")}


def platform_of(conn, workspace_id: int, machine: str, parts: dict | None = None) -> str | None:
    """The machine's platform as manifests name them (macos-arm64), from its health's `node` part; else its OS
    alone (macos), from its node's heartbeat (`macOS-26.5`); None when nothing says."""
    exact = ((parts or {}).get("node") or {}).get("platform")
    if exact:
        return exact.lower()
    for r in conn.execute("""SELECT a.info FROM agents a JOIN tokens t ON t.name = a.name
                             JOIN workspace_members w ON w.member_id = t.member_id AND w.workspace_id = ?
                             WHERE t.kind = 'node' ORDER BY a.last_seen DESC""", (workspace_id,)):
        info = json.loads(r["info"] or "{}")
        if info.get("hostname") == machine and info.get("platform"):
            return OS.get(re.split(r"[-_ ]", str(info["platform"]).strip().lower())[0])
    return None


def runs_on(platforms, platform: str | None) -> bool:
    """Whether an extension that runs on `platforms` (none: anywhere) runs on a machine's platform, or its OS when
    that's all that's known. Unknown counts as yes: its node says when it installs."""
    if not platforms or not platform:
        return True
    return platform in platforms if "-" in platform else any(p.split("-")[0] == platform for p in platforms)


# ---------------------------------------------------------------- the check


def _listed(ext: str) -> dict | None:
    """The marketplace's card for a dependency's id (extension_releases.find): its repo, tier, kind and name. None
    when it lists none (or can't say which), or the index couldn't be asked."""
    try:
        return extension_releases.find(ext)
    except extension_releases.IndexDown:
        return None


class Checker:
    """One workspace's catalogue, services and MCP servers, looked up once for several checks (each machine a
    spawn could go to). `index`: ask the marketplace for a tier (a few seconds at worst; never from a wake)."""

    def __init__(self, conn, workspace_id: int, *, index: bool = True):
        self.conn, self.ws, self.index = conn, workspace_id, index
        self.catalogue = extension_releases.catalogue(conn, workspace_id=workspace_id)
        self.versions = extension_releases.versions(conn, workspace_id=workspace_id)
        self.services = services() or {}
        self.servers = {s["name"]: s["agents"] for s in mcp_servers.listing(conn, workspace_id)}
        self._parts: dict[str, dict | None] = {}
        self._listed: dict[str, dict | None] = {}

    def parts(self, machine: str | None) -> dict | None:
        if machine not in self._parts:
            self._parts[machine] = parts_on(self.conn, self.ws, machine)
        return self._parts[machine]

    def listed(self, ext: str) -> dict | None:
        if not self.index:
            return None
        if ext not in self._listed:
            self._listed[ext] = _listed(ext)
        return self._listed[ext]

    def check(self, manifest, machine: str | None, agent: str | None = None) -> list[dict]:
        """`manifest`'s needs on `machine` (None: no machine yet, so nothing on one is in place), for `agent` (a
        handle, for MCP grants) if it's for one."""
        return [self.need(ext, dep, machine, agent) for ext, dep in manifest.dependencies.items()]

    def need(self, ext: str, dep, machine: str | None, agent: str | None) -> dict:
        need = {"id": ext, "kind": "node", "required": not dep.optional, "why": dep.why, "version": dep.version,
                "state": "ok", "tier": None, "action": None, "name": None}
        entry = self.catalogue.get(ext)
        m = entry.manifest if entry is not None else self.services.get(ext)
        if m is None and ext in self.servers:            # one of the workspace's MCP servers: granted to agents
            granted = agent is None or agent in self.servers[ext]
            return {**need, "kind": "mcp", "name": ext, "action": None if granted else "grant"}
        if m is None:
            card = self.listed(ext) or {}
            return {**need, "kind": INDEX_KINDS.get(card.get("kind"), "node"), "state": "not_in_catalogue",
                    "tier": card.get("tier"), "name": card.get("name"), "action": "add",
                    **({"repo": card["repo"]} if card.get("repo") else {})}
        need |= {"kind": kind_of(m), "name": m.extension.name}
        if need["kind"] == "core":
            return need if connected(self.conn, self.ws, ext) else {**need, "state": "unconnected",
                                                                   "action": "connect"}
        if dep.version and need["kind"] != "harness" and \
                not any(_fits(v, dep.version) for v in self.versions.get(ext) or []):
            # none kept fits: a newer release (a harness's range is npm's, on the machine)
            return {**need, "state": "not_in_catalogue", "action": "add"}
        parts = self.parts(machine)
        if machine and not runs_on(m.extension.platforms, platform_of(self.conn, self.ws, machine, parts)):
            return {**need, "state": "unsupported"}
        have = self._installed(ext, need["kind"], machine, parts)
        if have is None:
            return {**need, "state": "missing", "action": "install"}
        if dep.version and have and not _fits(have, dep.version):
            return {**need, "state": "outdated", "action": "upgrade"}
        return need

    def _installed(self, ext: str, kind: str, machine: str | None, parts: dict | None) -> str | None:
        """The version installed on the machine ("" when it's there but says none), or None when it isn't: a
        harness from its stream node's harnesses, else its health part; anything else from its `extension/<id>`
        part, unless that's turned off there (stopped)."""
        if not machine:
            return None
        if kind == "harness":
            said = stream_harnesses(machine)
            if said is not None:
                got = next((c for c in said if c.get("id") == ext), None)
                return None if got is None else str(got.get("version") or "")
            part = (parts or {}).get(f"harness/{ext}")
            return None if part is None else str(part.get("version") or "")
        part = (parts or {}).get(f"extension/{ext}")
        if part is None or part.get("state") == "stopped":
            return None
        return str(part.get("version") or "")


def _fits(version: str, spec: str) -> bool:
    try:
        return in_range(version, spec)
    except (ManifestError, ValueError):
        return False


def for_spawn(checker: Checker, profile, machine: str | None, agent: str) -> list[dict]:
    """A spawn's needs on a machine: the profile itself first, installed there as any node extension is (its node
    refuses a spawn from a profile it hasn't got: depnode, thread 7431 [13432]), then its dependencies."""
    from ..extensions.manifest import Dependency

    me = checker.need(profile.extension.id, Dependency(why=f"the profile @{agent} is made from"), machine, agent)
    return [me, *checker.check(profile, machine, agent)]


def check(conn, workspace_id: int, manifest, machine: str | None, agent: str | None = None, *,
          index: bool = True) -> list[dict]:
    """The needs of `manifest`'s dependencies on `machine`, for `agent` (a handle) if it's for one."""
    return Checker(conn, workspace_id, index=index).check(manifest, machine, agent)


def blocking(needs: list[dict]) -> list[dict]:
    """The required needs a spawn waits for: anything to install on its machine that isn't `ok`."""
    return [n for n in needs if n["required"] and n["kind"] in HOLDS and n["state"] != "ok"]


def unsupported(needs: list[dict]) -> list[dict]:
    return [n for n in needs if n["required"] and n["state"] == "unsupported"]


def shown(need: dict) -> dict:
    """A need as a card shows (and hashes) it: no key without a value."""
    return {k: v for k, v in need.items() if v is not None}


# ---------------------------------------------------------------- what Allow runs


def plan(needs: list[dict], ws: str, machine: str, agent: str | None) -> list[dict]:
    """The calls that put a spawn's required needs in place, in order, each `{method, path, body}` on /v1 as the
    person who allows them, typed (TYPES-12): the catalogue adds (CreateExtension, `allowUnverified` for a community
    publisher's), the installs on that machine (InstallExtension; an upgrade is an install of the newest), then MCP
    grants to the agent (GrantAgentExtension). A service's sign-in is a person's to do, so it has none."""
    adds, installs, grants = [], [], []
    for n in needs:
        if not n["required"] or n["action"] is None or n["state"] == "unsupported":
            continue
        base = f"/v1/workspaces/{ws}"
        if n["action"] == "add":
            adds.append({"method": "POST", "path": f"{base}/extensions", "body": {
                "repo": n.get("repo") or n["id"], **({"allowUnverified": True} if n["tier"] == "community" else {})}})
        if n["action"] in ("add", "install", "upgrade") and n["kind"] in HOLDS:
            installs.append({"method": "POST", "path": f"{base}/extensions/{n['id']}:install",
                             "body": {"nodes": [{"name": machine}]}})
        if n["action"] == "grant" and agent:
            grants.append({"method": "POST", "path": f"{base}/agents/{agent}/extensions:grant",
                           "body": {"name": n["id"]}})
    return adds + installs + grants


# ---------------------------------------------------------------- an agent's wake


def how(need: dict, machine: str | None) -> str:
    """How an agent asks for a need that isn't in place, in a line."""
    ext, where = need["id"], f" --nodes {machine}" if machine else ""
    if need["state"] == "unconnected":
        return f"ask an owner to connect {need.get('name') or ext} (Settings › Extensions)"
    if need["action"] == "grant":
        return f'ask for it with ask_mcp_server(server="{ext}", why=…, thread=…)'
    if need["state"] == "unsupported":
        return f"{machine or 'this machine'} can't run it: ask an owner to move you to a machine that can"
    if need["action"] == "upgrade":
        return f"ask an owner to run `pointman upgrade {ext}{where}`"
    return f"ask an owner to run `pointman add {ext}{where}`"


def missing(conn, workspace_id: int, profile: str | None, machine: str | None, agent: str) -> list[dict]:
    """`agent.wake`'s `missing`: an agent's optional dependencies (its profile's) still not in place on its machine,
    each `{id, why, how}`. Never asks the marketplace."""
    if not profile:
        return []
    entry = extension_releases.catalogue(conn, workspace_id=workspace_id).get(profile)
    if entry is None or entry.manifest.agent is None or not entry.manifest.dependencies:
        return []
    out = []
    for n in check(conn, workspace_id, entry.manifest, machine, agent, index=False):
        if not n["required"] and (n["state"] != "ok" or n["action"] is not None):
            out.append({"id": n["id"], "why": n["why"], "how": how(n, machine)})
    return out
