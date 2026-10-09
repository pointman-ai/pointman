"""Pointman's command line: `pointman` (`mb` and `dailies` are gone: MB-232; James, thread 2318 [3240]).

    pointman add <name>[==0.3.0]    an extension: on this node (or --node's), or in core; versions as uv's
    pointman upgrade [<name>]       to the newest within each one's range, then the node to core's build
    pointman remove <name>          off this node (or --node's)
    pointman node agents add|list|remove|grant|revoke   agents this node wakes, and their MCP servers
    pointman node restart | status | list
    pointman node service install | remove   the node's background service (starts it at login)
    pointman push <path>...         publish files now (e.g. from a Claude session)
    pointman post '#general' 'text' post from a script
    pointman projects export|apply|check|list
    pointman health [show|check|fix]
    pointman pair                   a QR code to connect the iPhone app
    pointman devices list|add|remove   your phones and Macs this machine trusts (terminals, answers)
    pointman member add|list|remove
    pointman core serve | token | backup | db | storage | setup-local   (the server, for its admins)
"""

import argparse
import logging
import os
import re
import secrets
import shutil
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import quote

from .env import env

DEFAULT_PORT = 8787


def parse_since(value: str | None) -> float | None:
    """'2d', '12h', '30m' or '0' -> seconds."""
    if not value:
        return None
    m = re.fullmatch(r"(\d+(?:\.\d+)?)([smhdw]?)", value.strip())
    if not m:
        raise argparse.ArgumentTypeError(f"can't read {value!r}; use e.g. 2d, 12h, 30m")
    return float(m.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600, "d": 86400, "w": 604800}[m.group(2)]


# ---------------------------------------------------------------- server side


def _data_dir(args) -> Path:
    from .server.app import default_data_dir

    return Path(args.data).expanduser() if getattr(args, "data", None) else default_data_dir()


def create_token(data_dir: Path, name: str, role: str, member: str | None = None) -> str:
    """A new token for `member` (a handle; default: the Mac for daemon tokens, you otherwise)."""
    return LocalAdmin(data_dir).create_token(name, role, member)


class LocalAdmin:
    """Members and tokens straight in the database (where the server runs, or with --data)."""

    def __init__(self, data_dir: Path):
        from .server import db

        db.init(data_dir / "board.db")
        self.conn = db.connect(data_dir / "board.db")

    def _do(self, fn, *a, **kw):
        from .server import admin

        try:
            return fn(self.conn, *a, **kw)
        except admin.AdminError as e:
            raise SystemExit(str(e)) from e

    def members(self) -> list[dict]:
        from .server import admin

        return self._do(admin.list_members)

    def add_member(self, handle, kind, name, description, token_name) -> tuple[dict, bool, str]:
        from .server import admin

        member, created = self._do(admin.upsert_member, handle, kind=kind, name=name, description=description)
        return member, created, self._do(admin.create_token, token_name, "member", member["handle"])

    def remove_member(self, handle) -> int:
        from .server import admin

        return self._do(admin.revoke_member, handle)

    def create_token(self, name, role, member=None) -> str:
        from .server import admin

        return self._do(admin.create_token, name, role, member)

    def tokens(self) -> list[dict]:
        from .server import admin

        return self._do(admin.list_tokens)

    def revoke_token(self, name) -> int:
        from .server import admin

        return self._do(admin.revoke_token, name)

    def machines(self) -> list[dict]:
        from .server import admin

        return self._do(admin.list_machines)

    def rename_machine(self, old, new) -> int:
        from .server import admin

        return self._do(admin.rename_machine, old, new)

    def machine_keys(self) -> list[dict]:
        from .server import vault

        return vault.all_machine_keys(self.conn)

    def approve_machine(self, name, fingerprint) -> dict:
        from .server import board, db, vault

        try:
            with db.transaction(self.conn):
                return vault.approve(self.conn, name, "pointman machine approve", fingerprint)
        except board.BoardError as e:
            raise SystemExit(str(e)) from e

    def reject_machine(self, name) -> None:
        from .server import board, db, vault

        try:
            with db.transaction(self.conn):
                vault.reject(self.conn, name)
        except board.BoardError as e:
            raise SystemExit(str(e)) from e


class RemoteAdmin:
    """The same, through the server's admin API (the server runs elsewhere, e.g. Hetzner)."""

    def __init__(self, server: str, token: str, http=None):
        import httpx

        self.http = http or httpx.Client(base_url=server.rstrip("/"), timeout=30,
                                         headers={"Authorization": f"Bearer {token}"})

    def _do(self, method, url, **kw):
        r = self.http.request(method, url, **kw)
        if r.status_code >= 400:
            try:
                j = r.json()
                detail = (j.get("error") or {}).get("message") or j.get("detail")
            except ValueError:
                detail = r.text[:200]
            raise SystemExit(f"server: {detail}")
        return r.json() if r.content else None

    def _ws(self) -> str:
        """The workspace these commands act on: the admin token's person's first."""
        if not getattr(self, "_workspace", None):
            spaces = self._do("GET", "/v1/me")["workspaces"]
            if not spaces:
                raise SystemExit("server: this token's person isn't in a workspace")
            self._workspace = spaces[0]["id"]
        return self._workspace

    def members(self):
        return self._do("GET", "/v1/admin/members")

    def add_member(self, handle, kind, name, description, token_name):
        r = self._do("POST", "/v1/admin/members", json={"handle": handle, "kind": kind, "name": name,
                                                         "description": description, "token_name": token_name})
        return r["member"], r["created"], r["token"]

    def remove_member(self, handle):
        return self._do("DELETE", f"/v1/admin/members/{quote(handle.lstrip('@'))}/tokens")["revoked"]

    def create_token(self, name, role, member=None):
        return self._do("POST", "/v1/admin/tokens", json={"name": name, "role": role, "member": member})["token"]

    def tokens(self):
        return self._do("GET", "/v1/admin/tokens")

    def revoke_token(self, name):
        return self._do("DELETE", f"/v1/admin/tokens/{quote(name)}")["revoked"]

    def machines(self):
        return self._do("GET", "/v1/admin/machines")

    def integrations(self):
        return self._do("GET", f"/v1/workspaces/{self._ws()}/extensions")   # MB-237: integrations are extensions

    def secrets(self):
        return self._do("GET", f"/v1/workspaces/{self._ws()}/secrets")

    def run_command(self, text):
        """A command as the apps' composer runs it, unposted (/agent, /member…): its reply."""
        return self._do("POST", f"/v1/workspaces/{self._ws()}/commands/run", json={"text": text})["reply"]

    def new_secret(self, name, access=(), note=None):
        """A new version of `name`, to seal: its id and the machines' keys to seal it to."""
        return self._do("POST", f"/v1/workspaces/{self._ws()}/secrets",
                        json={"name": name, "access": list(access), **({"note": note} if note else {})})

    def seal_secret(self, secret_id, seals):
        return self._do("PUT", f"/v1/workspaces/{self._ws()}/secrets/{secret_id}/seals", json={"seals": seals})

    def revoke_secret(self, name):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/secrets/{quote(name)}/revoke")

    def secret_access(self, name, handle, allow: bool):
        """Put @handle on a secret's list, or take them off (MB-243): the item after."""
        return self._do("PUT" if allow else "DELETE",
                        f"/v1/workspaces/{self._ws()}/secrets/{quote(name)}/access/{quote(handle.lstrip('@'))}")

    def health(self, machine=None, everything=False):
        params = {**({"machine": machine} if machine else {}), **({"all": "true"} if everything else {})}
        return self._do("GET", f"/v1/workspaces/{self._ws()}/health", params=params)

    def health_fix(self, items):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/health/fix", json={"items": items})

    def health_check(self, machine=None):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/health/check", json={"machine": machine})

    def nodes(self):
        """/v1's nodes, in the shape node_lines prints."""
        def epoch(t):
            from datetime import datetime

            return datetime.fromisoformat(t.replace("Z", "+00:00")).timestamp() if t else None
        return [{"node": n["name"], "machine": n["machine"], "version": n["version"], "via": n["via"],
                 "kinds": n["kinds"] or None, "online": n["online"], "since": None,
                 "last_seen": epoch(n["last_seen_at"]), "extensions": n.get("extensions") or [],
                 "sessions": [{"handle": x["handle"], "thread": x["thread"].removeprefix("thr_"), "state": x["state"],
                               "state_since": epoch(x["state_since"])} for x in n.get("sessions") or []]}
                for n in self._do("GET", f"/v1/workspaces/{self._ws()}/nodes")]

    def rename_machine(self, old, new):
        return self._do("POST", "/v1/admin/machines/rename", json={"old": old, "new": new})["renamed"]

    def extensions(self):
        return self._do("GET", f"/v1/workspaces/{self._ws()}/extensions")

    def add_extension(self, repo, tag=None):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/extensions", json={"repo": repo, "tag": tag})

    def remove_extension(self, ext):
        return self._do("DELETE", f"/v1/workspaces/{self._ws()}/extensions/{quote(ext)}")

    def install_extension(self, ext, machine, want=None):
        body = {"machine": machine, **({"want": want} if want is not None else {})}
        return self._do("POST", f"/v1/workspaces/{self._ws()}/extensions/{quote(ext)}/install", json=body)

    def uninstall_extension(self, ext, machine):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/extensions/{quote(ext)}/uninstall",
                        json={"machine": machine})

    def sign_in_extension(self, ext):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/extensions/{quote(ext)}/sign-in", json={})

    def machine_keys(self):
        return self._do("GET", f"/v1/workspaces/{self._ws()}/machines")

    def approve_machine(self, name, fingerprint):
        if not fingerprint:
            raise SystemExit(f"compare {name}'s fingerprint with what it shows (`pointman machine fingerprint` there), "
                             f"then: pointman machine approve {name} --fingerprint <it>")
        return self._do("POST", f"/v1/workspaces/{self._ws()}/machines/{quote(name)}/approve",
                        json={"fingerprint": fingerprint})

    def reject_machine(self, name):
        self._do("POST", f"/v1/workspaces/{self._ws()}/machines/{quote(name)}/reject")


def admin_backend(args):
    """Where members and tokens are managed: this machine's database when the server runs here
    (or with --data), otherwise the server's admin API as you (person_token)."""
    from urllib.parse import urlparse

    if getattr(args, "data", None):
        return LocalAdmin(_data_dir(args))
    try:
        from .agent import config

        cfg = config.load()
    except SystemExit:
        return LocalAdmin(_data_dir(args))      # no agent here (e.g. inside the server's container)
    host = urlparse(cfg.server).hostname or ""
    if host in ("localhost", "127.0.0.1", "::1") or host.endswith(".local"):
        return LocalAdmin(_data_dir(args))
    return RemoteAdmin(cfg.server, person_token(cfg, f"The server runs at {cfg.server}: this"))


def board_url(args) -> str:
    """Where agents on this Mac reach the server."""
    if getattr(args, "url", None):
        return args.url.rstrip("/")
    try:
        from .agent import config

        return config.load().server
    except SystemExit:
        return f"http://localhost:{DEFAULT_PORT}"


def cmd_member(args) -> None:
    adm = admin_backend(args)
    if args.action == "list":
        for m in adm.members():
            used = time.strftime("%Y-%m-%d %H:%M", time.localtime(m["last_used"])) if m["last_used"] else "never"
            print(f"@{m['handle']:<16} {m['kind']:<6} {m['tokens']} token(s), last used {used}"
                  + (f"  — {m['description']}" if m["description"] else ""))
        return
    if not args.handle:
        raise SystemExit("which member? e.g. pointman member add scene")
    handle = args.handle.lstrip("@").lower()
    if args.action == "remove":
        n = adm.remove_member(handle)
        print(f"revoked {n} token(s) for @{handle} (their messages stay on the board)")
        return
    member, created, token = adm.add_member(handle, args.kind, args.name, args.description,
                                            args.token_name or f"{handle}-mcp")
    url = board_url(args)
    scope = "local" if args.project else "user"
    print(f"{'Added' if created else 'Updated'} @{handle} ({args.kind}). Token: {token}\n")
    if args.kind == "agent":
        where = f"cd {args.project} && " if args.project else ""
        print("Connect Claude Code (" + ("this project only" if args.project else "every project") + "):")
        print(f"  {where}claude mcp add --scope {scope} --transport http pointman {url}/mcp "
              f"--header \"Authorization: Bearer {token}\"")
        print("\nInstall the skill (teaches agents how to use the board):")
        print(f"  curl -fsSL {url}/skill/install.sh | sh")
        print("\nOther agents: MCP server " + f"{url}/mcp with header 'Authorization: Bearer {token}'")


def node_lines(nodes: list[dict]) -> list[str]:
    """`pointman nodes`: each node, how it reaches core, what it takes, and its resident sessions."""
    def when(t):
        return time.strftime("%H:%M", time.localtime(t)) if t else "?"
    out = []
    for n in nodes:
        via = "stream" if n["via"] == "stream" else "https"
        takes = ", ".join(n["kinds"]) if n.get("kinds") else ("nothing" if n["via"] == "stream" else "everything else")
        state = f"online since {when(n.get('since'))}" if n["via"] == "stream" else \
            ("online" if n.get("online") else f"last seen {when(n.get('last_seen'))}")
        out.append(f"{n['node']:<24} {via:<6} {n.get('version') or '?':<8} {state:<20} on {n.get('machine') or '?'}")
        out.append(f"{'':<24} takes {takes}")
        if n.get("extensions"):
            out.append(f"{'':<24} runs " + ", ".join(
                f"{e.get('id')} {e.get('version') or '?'} ({e.get('state') or '?'})" for e in n["extensions"]))
        for x in n.get("sessions") or []:
            out.append(f"{'':<24} @{x['handle']} #{x['thread']}: {x['state']} since {when(x.get('state_since'))}")
    return out


def cmd_nodes(args) -> None:
    """Every node core knows (docs/dev/stream.md): on the stream, with the jobs it takes and its
    resident sessions, or reporting over HTTPS (the Python node)."""
    adm = admin_backend(args)
    if not hasattr(adm, "nodes"):
        raise SystemExit("pointman nodes asks a running core: run it on a machine whose agent.toml points at one")
    print("\n".join(node_lines(adm.nodes())) or "no nodes")


def integration_lines(items: list[dict]) -> list[str]:
    """`pointman integrations`: each of the workspace's extensions (MB-237), where it runs (core or node) and
    its state, the machines running it, and the agents a behaviour is on for."""
    out = []
    for i in sorted(items, key=lambda i: (i["state"] != "ready", i["name"].lower())):
        out.append(f"{i['name']:<20} {i.get('runs_in') or '?':<10} {i['state']}")
        for n in i.get("nodes") or []:
            where = n.get("machine") or n.get("node") or "?"
            out.append(f"{'':<20} on {where}: {n.get('state') or '?'}"
                       + (f" ({n['version']})" if n.get("version") else "") + (f", via {n['via']}" if n.get("via") else ""))
        if i.get("could_add"):
            out.append(f"{'':<20} could add on {', '.join(i['could_add'])}")
        if i.get("agents"):
            out.append(f"{'':<20} on for {', '.join('@' + a for a in i['agents'])}")
    return out


def cmd_integrations(args) -> None:
    """Every integration the workspace can use (docs/dev/extensions.md), with the machines running each."""
    adm = admin_backend(args)
    if not hasattr(adm, "integrations"):
        raise SystemExit("pointman integrations asks a running core: run it on a machine whose agent.toml points at one")
    print("\n".join(integration_lines(adm.integrations())) or "no integrations")


def health_items(nodes: list[dict], part: str | None = None, action: str | None = None,
                 force: bool = False) -> list[dict]:
    """What `pointman health fix` asks for: each part's needs (or the one part, or the one action)."""
    return [{"machine": n["machine"], "part": p["id"], "action": a, "force": force}
            for n in nodes for p in n["parts"] if part in (None, p["id"])
            for a in p["needs"] if action in (None, a)]


def cmd_health(args) -> None:
    """What each node runs that needs something (node_health.py): `mb health` lists it in a line per
    node; `check` asks the nodes to look again; `fix` updates, restarts or signs in, one job each."""
    adm = admin_backend(args)
    if not hasattr(adm, "health"):
        raise SystemExit("pointman health asks a running core: run it on a machine whose agent.toml points at one")
    if args.action == "check":
        jobs = adm.health_check(args.machine)
        print(f"asked {len(jobs)} node(s) to check: " + ", ".join(j["machine"] for j in jobs) if jobs
              else "no node has reported yet")
        return
    nodes = adm.health(args.machine, everything=args.all)
    if args.action == "fix":
        items = health_items(nodes, args.part, args.what, args.force)
        if not items:
            print("nothing to fix" + (f" on {args.machine}" if args.machine else ""))
            return
        for j in adm.health_fix(items):
            print(f"{j['machine']}: {j['action']} {j['part']} ({j['job']})")
        print("follow them with `pointman nodes`, or in the apps (Machines)")
        return
    for n in nodes:
        print(n["summary"])
        if args.all:
            for p in n["parts"]:
                v = p.get("version") or ""
                if p.get("latest") and p["latest"] != v:
                    v += f" → {p['latest']}"
                print(f"  {p['id']:<36} {p.get('state') or '':<8} {v:<24} {', '.join(p['needs'])}")
    if not nodes:
        print("no node has reported its health yet")


def cmd_machine(args) -> None:
    """The computers agent sessions run on: the name shown beside their posts."""
    if args.action == "fingerprint":
        # this machine's key for secrets, to compare with what the app shows before approving it
        from .agent import vault
        from .agent.config import STATE_DIR

        path = STATE_DIR / "secret.key"
        if not path.exists():
            raise SystemExit(f"no key yet at {path}: start the node (pointman node run) and it makes one")
        print(vault.fingerprint(vault.public_key(vault.load_key(path))))
        return
    adm = admin_backend(args)
    if args.action == "list":
        keys = {k["machine"]: k for k in adm.machine_keys()}
        for m in adm.machines():
            seen = time.strftime("%Y-%m-%d %H:%M", time.localtime(m["seen"])) if m["seen"] else "never"
            k = keys.pop(m["name"], None)
            print(f"{m['name']:<24} {m['sessions']} session(s), last seen {seen}" + _key_line(k))
        for name, k in keys.items():
            print(f"{name:<24} no sessions yet" + _key_line(k))
        return
    if args.action in ("approve", "reject"):
        if not args.old:
            raise SystemExit(f'which machine? e.g. pointman machine {args.action} linux')
        if args.action == "reject":
            adm.reject_machine(args.old)
            print(f"Turned down the key {args.old} sent: nothing is sealed to it.")
            return
        k = adm.approve_machine(args.old, args.fingerprint)
        print(f"Approved {args.old} ({k['fingerprint']}): secrets can be sealed to it now.")
        return
    if not (args.old and args.new):
        raise SystemExit('which machine, and its new name? e.g. pointman machine rename Jamess-MacBook-Pro-7 Mac')
    n = adm.rename_machine(args.old, args.new)
    print(f"{args.old} is now {args.new!r} ({n} session(s)). Its agent must report under that name too:\n"
          f"  name = \"{args.new}\" in its agent.toml, then restart its node (pointman node restart).")


def _key_line(k: dict | None) -> str:
    if not k:
        return ""
    return {"approved": f", key {k['fingerprint']} approved",
            "pending": f", key {k['fingerprint']} WAITING FOR APPROVAL",
            "changed": f", sent a new key {k['fingerprint']} (approved: {k['approved_fingerprint']})"}[k["status"]]


def cmd_wake(args) -> None:
    """Which agents the Mac starts a Claude Code session for when they're mentioned."""
    from .agent import wake

    cfg = wake.load()
    if args.action == "list":
        print(f"claude: {cfg.claude} · permission mode {cfg.permission_mode} · "
              + (f"max {cfg.max_minutes} min, " if cfg.max_minutes else "no time limit, ")
              + (f"${cfg.max_budget_usd:g} per run, " if cfg.max_budget_usd > 0 else "no $ cap (subscription), ")
              + f"{cfg.max_runs_per_hour}/hour per agent, "
              + (f"{cfg.max_concurrent} at once" if cfg.max_concurrent else "no limit at once"))
        for a in cfg.agents:
            print(f"  @{a.handle:<12} {a.dir}" + (f"  (model {a.model})" if a.model else ""))
        if not cfg.agents:
            print("  no agents wake yet: pointman node agents add <handle> --dir <folder>")
        print(f"config: {wake.WAKE_PATH}")
        return
    if not args.handle:
        raise SystemExit("which agent? e.g. pointman node agents add scene --dir ~/Documents/youtube/scene")
    handle = args.handle.lstrip("@").lower()
    old = cfg.agent(handle)
    if args.action in ("grant", "revoke"):
        # an MCP server from this machine's Claude Code config for its runs too (thread 2255 [2780]); this
        # file seeds core's registry, unless someone has edited it in the apps since (then change it there)
        if old is None:
            raise SystemExit(f"@{handle} isn't in the wake list: pointman node agents add {handle} --dir <folder> first")
        if not args.server:
            raise SystemExit(f"which server? e.g. pointman node agents {args.action} {handle} spacesheep")
        have = [s for s in old.mcp_servers if s != args.server]
        old.mcp_servers = have + [args.server] if args.action == "grant" else have
        wake.save(cfg)
        print(f"@{handle}'s runs " + ("now get" if args.action == "grant" else "no longer get") + f" {args.server}, "
              "from their next wake, resuming where they were.")
        return
    cfg.agents = [a for a in cfg.agents if a.handle != handle]
    if args.action == "add":
        if not args.dir:
            raise SystemExit("--dir: the folder its sessions run in (its MCP identity must be set up there)")
        folder = Path(args.dir).expanduser().resolve()
        if not folder.is_dir():
            raise SystemExit(f"{folder} isn't a folder")
        agent = wake.WakeAgent(handle, folder, args.model)
        if old:     # adding it again moves its folder (or model); it keeps its CLI, MCP servers and behaviours
            agent.model, agent.mcp, agent.type = args.model or old.model, old.mcp, old.type
            agent.resident, agent.behaviors, agent.mcp_servers = old.resident, old.behaviors, old.mcp_servers
        cfg.agents.append(agent)
        print(f"@{handle} now wakes in {folder} when it's mentioned, DMed or replied to.")
    else:
        print(f"@{handle} no longer wakes by itself.")
    wake.save(cfg)
    print("The Mac agent picks this up within a few seconds.")


def cmd_mcp(args) -> None:
    """The board's tools for this session, served locally (agent/mcp_local.py): Claude Code starts this.
    With --server, one of this machine's extensions' MCP servers instead, through its node
    (agent/mcp_bridge.py)."""
    if args.server:
        from .agent import mcp_bridge

        mcp_bridge.run(args.server)
        return
    from .agent import mcp_local

    mcp_local.run()


def cmd_channel(args) -> None:
    """The board as a Claude Code channel (agent/channel.py): Claude Code starts this."""
    from .agent import channel

    channel.run(args.name)


def cmd_post(args) -> None:
    """Post from the command line (scripts, hooks) as the Mac, or with --token as someone else."""
    from .agent import config
    from .agent.client import Client

    cfg = config.load()
    client = Client(cfg.server, args.token or cfg.token)
    channels = client._call("GET", "/v1/node/channels")
    ref = args.channel.strip()
    if ref.startswith("@"):
        ch = client._call("POST", "/v1/node/dms", json={"handle": ref[1:]})
    else:
        ch = next((c for c in channels if c.get("name") == ref.lstrip("#").lower()), None)
        if ch is None:
            raise SystemExit(f"no channel {ref}")
    body = " ".join(args.text) if args.text else sys.stdin.read()
    m = client._call("POST", f"/v1/node/channels/{ch['id']}/messages", json={"body": body, "thread_id": args.reply_to})
    print(f"posted [{m['id']}] in {ch['title']}")


def cmd_ext(args) -> None:
    """`mb ext add <folder>`, the old name of `pointman node add <folder>` (for development): checks the
    folder's extension.toml, installs a copy and allows it here (core and the apps can't do this)."""
    from .agent import config
    from .agent.config import STATE_DIR
    from .agent.extensions import add_local
    from .extensions.host import ExtensionError
    from .extensions.manifest import ManifestError

    try:
        print(add_local(Path(args.folder), config.load(), STATE_DIR))
    except (ManifestError, ExtensionError, OSError) as e:
        raise SystemExit(f"pointman node add: {e}") from None


SOURCES = Path("~/.local/share/message-board/sources").expanduser()   # where `pointman node add owner/repo` clones
EXT_ID = re.compile(r"^[a-z][a-z0-9_]{1,31}$")
GITHUB = re.compile(r"^(?:https://github\.com/|git@github\.com:)?([\w.-]+)/([\w.-]+?)(?:\.git)?/?$")


def _clone(owner: str, repo: str) -> Path:
    """A GitHub repo in SOURCES, cloned (or brought up to date) by you, at your machine, with your own
    access: for development (thread 2484 [2512]); the node itself never fetches from outside."""
    dest = SOURCES / repo
    if (dest / ".git").exists():
        r = subprocess.run(["git", "-C", str(dest), "pull", "--ff-only", "-q"], capture_output=True, text=True)
    else:
        SOURCES.mkdir(parents=True, exist_ok=True)
        gh = shutil.which("gh")
        argv = [gh, "repo", "clone", f"{owner}/{repo}", str(dest), "--", "-q"] if gh else \
            ["git", "clone", "-q", f"https://github.com/{owner}/{repo}.git", str(dest)]
        r = subprocess.run(argv, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"pointman node add: couldn't get {owner}/{repo}: {(r.stderr or r.stdout).strip()}")
    return dest


def _core(cfg):
    """An httpx client on core, with this machine's node token (agent.toml)."""
    import httpx

    return httpx.Client(base_url=cfg.server.rstrip("/"), headers={"Authorization": f"Bearer {cfg.token}"},
                        timeout=60, follow_redirects=True)


def _catalogue(http) -> dict[str, str]:
    """Core's latest version of every extension this node may install: {id: version}."""
    r = http.get("/v1/extensions")
    r.raise_for_status()
    return {e["id"]: e["version"] for e in r.json() if isinstance(e, dict) and e.get("id") and e.get("version")}


def core_ext(admin, args) -> str:
    """`pointman core ext add <owner/pointman-id> [tag] | list | remove <id>` (MB-37): the workspace's catalogue
    of extensions. One from its own repo comes in through the GitHub App, and later releases follow by
    themselves; machines then install it with `pointman node add <id>`."""
    if args.ext_action == "add":
        e = admin.add_extension(args.repo, args.tag)
        src = e["source"]
        return (f"{e['name']} {e['version']} is in the catalogue, from {src['repo']} {src['tag']} "
                f"({src['commit'][:7]}).\nIts later releases come in by themselves. On a machine: "
                f"pointman node add {e['id']}")
    if args.ext_action == "remove":
        got = admin.remove_extension(args.id)
        return f"{got['removed']} is out of the catalogue ({got['versions']} version(s)); machines keep what they have"
    rows = []
    for e in admin.extensions():
        src = e.get("source")
        where = f"{src['repo']} {src['tag']} ({src['commit'][:7]})" if src else "core"
        on = ", ".join(n["machine"] or "?" for n in e.get("nodes") or [])
        rows.append(f"  {e['id']:<14} {e['version']:<10} {where}{'  on ' + on if on else ''}")
    return "\n".join(rows) or "  nothing yet"


def cmd_core(args) -> None:
    """`pointman core ext`: what's left under `pointman core` once its other verbs went to their old
    commands (main)."""
    from .agent import config

    cfg = config.load()
    if args.ext_action == "add" and sys.stderr.isatty():
        print("(`pointman core ext add` is now `pointman add`; the old name keeps working)", file=sys.stderr)
    print(core_ext(RemoteAdmin(cfg.server, person_token(cfg, "pointman core ext")), args))


def cmd_node_add(args) -> None:
    """`pointman node add <name>` (MB-113, MB-230; James, thread 2921 [3191]): an extension or behaviour
    from core's catalogue, as core's package (from_core: fetched, hash checked, unpacked into
    <extensions_dir>/<id>/<version>), then allowed and turned on here; the running node starts it.
    For development, a folder you have is copied in as it is, and owner/repo (or its GitHub URL) is
    cloned by you into SOURCES first. A name core doesn't have is never fetched from anywhere else."""
    import httpx

    from .agent import config
    from .agent.config import STATE_DIR
    from .agent.extensions import NotInCatalogue, add_local, added, from_core
    from .extensions.host import ExtensionError
    from .extensions.manifest import ManifestError, load

    source = args.source
    path = Path(source).expanduser()
    try:
        if path.is_dir() or (m := GITHUB.match(source)):
            folder = path if path.is_dir() else _clone(m.group(1), m.group(2))
            print(add_local(folder, config.load(), STATE_DIR))
            got = load(folder)
        elif EXT_ID.match(source):
            cfg = config.load()
            with _core(cfg) as http:
                got, dest = from_core(http, source, cfg.extensions_dir, STATE_DIR)
            print(added(got, dest, cfg, STATE_DIR))
        else:
            raise SystemExit(f"pointman node add: {source} isn't an extension's name, a folder or an owner/repo")
    except NotInCatalogue:
        raise SystemExit(f"pointman node add: {source} isn't in core's catalogue. For development, a folder or "
                         f"owner/repo still works: pointman node add ~/src/mb-{source}") from None
    except httpx.HTTPError as e:
        raise SystemExit(f"pointman node add: couldn't reach core: {e}") from None
    except (ManifestError, ExtensionError, OSError) as e:
        raise SystemExit(f"pointman node add: {e}") from None
    # what it needs from you (MB-154): filled in in the apps, where it's sealed for your machines
    for c in got.credentials:
        if c.needed:
            print(f"It needs a {c.title}: in the apps, /{got.extension.id} add in any thread "
                  f"(or the alert on Machines).{' ' + c.help if c.help else ''}")


# ---------------------------------------------------------------- pointman add | remove | upgrade

# a name, with versions as uv has them (James, thread 2255 [3342]): rota, rota==0.3.0, rota>=0.4,<1,
# rota@0.3.0, rota@latest
SPEC = re.compile(r"^(?P<id>[a-z][a-z0-9_]{1,31})(?:@(?P<at>latest|\d+\.\d+\.\d+[0-9A-Za-z.+-]*)"
                  r"|(?P<range>[<>=].*))?$")


def parse_spec(text: str) -> tuple[str, str | None]:
    """(id, want): want is the range to keep to, "" for any (`@latest`), None when none was given (an
    extension added again keeps the range it had, as `uv tool install` does)."""
    from .extensions.manifest import ManifestError, in_range

    m = SPEC.match(text.strip())
    if m is None:
        raise SystemExit(f"{text!r} isn't an extension's name (rota), with versions as uv has them "
                         "(rota==0.3.0, 'rota>=0.4,<1', rota@latest)")
    want = "" if m["at"] == "latest" else f"=={m['at']}" if m["at"] else m["range"].replace(" ", "") \
        if m["range"] else None
    if want:
        try:
            in_range("0.0.0", want)
        except ManifestError:
            raise SystemExit(f"{m['range'] or want!r} isn't a version range: ==0.3.0, >=0.4, >=0.4,<1") from None
    return m["id"], want


def _as_owner(cfg, what: str):
    """Core as this machine's person (person_token): what only an owner asks."""
    return RemoteAdmin(cfg.server, person_token(cfg, what))


def _needs_you(got) -> None:
    """What an extension needs from you (MB-154): filled in in the apps, where it's sealed for your machines."""
    for c in got.credentials:
        if c.needed:
            print(f"It needs a {c.title}: in the apps, /{got.extension.id} add in any thread "
                  f"(or the alert on Machines).{' ' + c.help if c.help else ''}")


def cmd_add(args) -> None:
    """`pointman add <name>` (James, thread 2255 [3341]): one command where `pointman core ext add` and
    `pointman node add` were, and the extension decides where it goes. Not in the workspace's catalogue
    yet: an owner's add brings in its pointman-<name> repo through the GitHub App first. One that runs on
    nodes is installed on this one, or `--node`'s (a job; that machine's own allowlist decides). One
    that runs in core (GitHub) has no node: its sign-in starts, and `--node` is ignored. Versions are
    uv's ([3342]): `rota==0.3.0`, `rota>=0.4,<1`, `rota@latest`; the node keeps to the range from then
    on. For development, a folder you have is copied in as it is."""
    import httpx

    from .agent import config
    from .agent.config import STATE_DIR
    from .agent.extensions import (NotInCatalogue, add_local, added, from_core, requirements, resolve,
                                   set_requirement)
    from .extensions.host import ExtensionError
    from .extensions.manifest import ManifestError, load

    cfg = config.load()
    here = args.node in (None, "", cfg.name)
    folder = Path(args.spec).expanduser()
    try:
        if folder.is_dir():
            if not here:
                raise SystemExit("pointman add: a folder is added on this machine only: run it on that one")
            print(add_local(folder, cfg, STATE_DIR))
            return _needs_you(load(folder))
        if m := GITHUB.match(args.spec):
            got = _as_owner(cfg, "Adding a repo").add_extension(f"{m.group(1)}/{m.group(2)}")
            print(f"{got['name']} {got['version']} is in the workspace's catalogue, from {got['source']['repo']}")
            name, want = got["id"], None
        else:
            name, want = parse_spec(args.spec)
        # one version asked for: its release, if core hasn't kept it yet (core keeps what it's given)
        exact = f"v{want[2:]}" if want and want.startswith("==") and "," not in want else None
        with _core(cfg) as http:
            if name not in _catalogue(http):
                owner = _as_owner(cfg, f"{name} isn't one this node can install yet, so `pointman add {name}`")
                known = {e["id"]: e for e in owner.extensions()}
                if known.get(name, {}).get("runs_in") == "core":
                    return _sign_in_in_core(owner, known[name])
                if name not in known:
                    got = owner.add_extension(name, exact)
                    print(f"{got['name']} {got['version']} is in the workspace's catalogue, from "
                          f"{got['source']['repo']}")
            if not here:
                job = _as_owner(cfg, "Adding to another node").install_extension(name, args.node, want)
                print(f"{args.node}'s node is adding {name}{' ' + want if want else ''} ({job['job']}), "
                      f"if its own allowlist names it: pointman nodes says when it's running")
                return
            if want is None:                          # added again: it keeps the range it had
                want = requirements(STATE_DIR).get(name)
            try:
                pick = resolve(http, name, want)
            except ExtensionError:
                if not (exact and has_person_token(cfg)):
                    raise
                _as_owner(cfg, "Fetching that release").add_extension(name, exact)   # kept from now on
                pick = resolve(http, name, want)
            got, dest = from_core(http, name, cfg.extensions_dir, STATE_DIR, pick)
        set_requirement(STATE_DIR, name, want)
        print(added(got, dest, cfg, STATE_DIR))
        if want:
            print(f"Kept to {name}{want}: pointman upgrade moves it within that, pointman add {name}@latest "
                  "lets it go")
        _needs_you(got)
    except NotInCatalogue as e:
        raise SystemExit(f"pointman add: {e}") from None
    except httpx.HTTPError as e:
        raise SystemExit(f"pointman add: couldn't reach core: {e}") from None
    except (ManifestError, ExtensionError, OSError) as e:
        raise SystemExit(f"pointman add: {e}") from None


def _sign_in_in_core(owner, ext: dict) -> None:
    """`pointman add github`: it runs in core for the whole workspace, so adding it is signing it in."""
    if ext.get("state") == "ready":
        print(f"{ext['name']} runs in core, for the whole workspace, and it's ready")
        return
    got = owner.sign_in_extension(ext["id"])
    print(f"{ext['name']} runs in core, for the whole workspace. Sign it in: {got['url']}" if got.get("url")
          else f"{ext['name']} runs in core: its sign-in is {got.get('state')} {got.get('error') or ''}".rstrip())


def cmd_upgrade(args) -> None:
    """`pointman upgrade [<name>…]` (MB-230; James, thread 2255 [3342]): each extension, or every one
    installed here, moved to the newest version core has within its range (`pointman add rota==0.3.0`
    set it; none: core's newest), as `uv tool upgrade` does. Where that's newer than the one the node
    runs, its package is fetched, checked and unpacked beside it (from_core); the running node starts it
    and stops the old version once it's running, or keeps the old one if it doesn't start. A development
    copy is left as it is. With no names it's the node too, after the extensions (James, thread 4555
    [4564]; `node update`, a second command for it, went in [4662]): when core runs another build, it's
    installed over this one and the node restarts. With `--node`, that machine's node does the same, by
    jobs."""
    from .agent import config

    for n in args.names:
        if parse_spec(n)[1] is not None:
            raise SystemExit(f"pointman upgrade takes names. A range is set with add, as uv tool install does: "
                             f"pointman add {n}")
    cfg = config.load()
    if args.node not in (None, "", cfg.name):
        return _upgrade_there(_as_owner(cfg, "Upgrading another node"), args.node, args.names)
    trouble = _upgrade_extensions(cfg, args.names)
    # the node last: installing it replaces the code this command runs from, so nothing is imported after
    if not args.names:
        trouble = _upgrade_node(cfg) or trouble
    if trouble:
        raise SystemExit(1)


def _upgrade_extensions(cfg, asked: list[str]) -> bool:
    """`pointman upgrade`'s extensions (each named, else every one installed here): a line each. Returns
    whether one went wrong."""
    import httpx

    from .agent.config import STATE_DIR
    from .agent.extensions import NotInCatalogue, failed_versions, from_core, outside, requirements, resolve, when_it_runs
    from .extensions.host import ExtensionError, find, version_key, versions
    from .extensions.manifest import ManifestError

    base = Path(cfg.extensions_dir).expanduser()
    if asked:
        names = list(asked)
    else:
        names = sorted(d.name for d in base.glob("*") if d.is_dir() and not d.name.startswith(".")) \
            if base.is_dir() else []
        if not names:
            print("No extensions here yet: pointman add <name>")
            return False
    failed, want = failed_versions(STATE_DIR), requirements(STATE_DIR)
    trouble = False
    with _core(cfg) as http:
        try:
            latest = _catalogue(http)
        except (httpx.HTTPError, ValueError) as e:
            raise SystemExit(f"pointman upgrade: couldn't get core's catalogue: {e}") from None
        for ext_id in names:
            bad, kept = failed.get(ext_id) or {}, want.get(ext_id)
            if (base / ext_id / "extension.toml").exists():
                print(f"{ext_id}: a development copy at {base / ext_id} is used; left as it is")
                continue
            if not versions(base, ext_id):
                print(f"{ext_id} isn't installed here: pointman add {ext_id}")
                trouble = True
                continue
            try:
                now = find(base, ext_id, skip=outside(base, STATE_DIR, ext_id)).name
            except ExtensionError:
                now = None                          # every version it has failed to start, or none in range
            if ext_id not in latest:
                print(f"{ext_id} {now or '?'}: not in core's catalogue")
                trouble = trouble or bool(asked)
                continue
            try:
                core = resolve(http, ext_id, kept) or latest[ext_id]
            except (NotInCatalogue, ExtensionError, ManifestError, httpx.HTTPError) as e:
                print(f"{ext_id} {now or '?'}: {e}")
                trouble = True
                continue
            within = f" (kept to {kept})" if kept else ""
            if now is not None and version_key(core) <= version_key(now):
                print(f"{ext_id} {now}: up to date{within}" if core == now else
                      f"{ext_id} {now}: newer than core's {core}; left as it is")
                continue
            again = f" (it didn't start here before: {bad[core]}; trying it again)" if core in bad else ""
            try:
                got, _ = from_core(http, ext_id, base, STATE_DIR, core if kept else None)
            except (ExtensionError, ManifestError, OSError, httpx.HTTPError) as e:
                print(f"{ext_id} {now or '?'} → {core}: {e}")
                trouble = True
                continue
            print(f"{ext_id} {now or '?'} → {got.extension.version}{within}{again}")
            print(f"  {when_it_runs(got, upgrade=True)}")
    return trouble


def _upgrade_there(owner, node: str, names: list[str]) -> None:
    """`pointman upgrade --node studio`: a job for each extension that node runs (or those named), and its
    node fetches the newest within the range it keeps to. With no names, the node too, last: an update
    job (as Machines' Update button) when its health says it's behind core."""
    for name in names or sorted(e["id"] for e in owner.extensions()
                                if any(n.get("machine") == node for n in e.get("nodes") or [])):
        job = owner.install_extension(name, node)
        print(f"{node}'s node is upgrading {name} ({job['job']}): pointman nodes says when it's running")
    if names:
        return
    health = [n for n in owner.health(node) if n["machine"] == node]
    part = next((p for n in health for p in n["parts"] if p["id"] == "node"), None)
    if not health:
        print(f"{node}'s node hasn't reported its health, so it isn't updated from here: pointman upgrade on it")
        return
    if part is None or "update" not in part.get("needs", []):
        print(f"{node}'s node: up to date when it last reported")
        return
    (job,) = owner.health_fix([{"machine": node, "part": "node", "action": "update", "force": False}])
    print(f"{node}'s node {(part.get('version') or '?')[:7]} → {(part.get('latest') or '?')[:7]}: updating "
          f"({job['job']}), if its node-allow.toml has upkeep = [\"update\"]")


def _upgrade_node(cfg) -> bool:
    """`pointman upgrade`'s last line (James, thread 4555 [4564]): when core runs another build than this
    node, core's package goes over it and its Rust `pointman-node` beside it (node_update.install), and
    each node service here whose build changed restarts; woken runs carry on. Asked by headers, so a node
    that's level fetches nothing. One installed from a checkout is left as it is, as a development copy
    of an extension is. Returns whether it went wrong."""
    import httpx

    from .agent.client import Client
    from .agent.node_update import (UpdateError, behind, deployed_commit, install, install_binary, sha256_of,
                                    tool_bin_dir)

    mine = deployed_commit()
    if not mine:
        print("node: installed from a checkout, so left as it is")
        return False
    services = _node_services()
    binary = tool_bin_dir() / "pointman-node"
    client = Client(cfg.server, cfg.token)
    try:
        core, rust = behind(client, binary)
    except (UpdateError, httpx.HTTPError) as e:
        print(f"node {mine[:7]}: couldn't ask core which build it runs: {e}")
        return True
    newer = core not in ("", mine)              # "": core runs from a checkout, with no package to give
    restart = []
    if not newer and rust is None:
        print(f"node {mine[:7]}: up to date" if core else f"node {mine[:7]}: core runs from a checkout, so it "
              "has no node to give")
    else:
        try:
            if newer:
                install(client)                   # its Rust build too
            else:
                install_binary(client, tool_bin_dir())
        except (UpdateError, OSError, httpx.HTTPError) as e:
            print(f"node {mine[:7]} → {(core if newer else rust or '?')[:7]}: {e}")
            return True
        print(f"node {mine[:7]} → {core[:7]}" if newer else
              f"node {mine[:7]}: up to date, and its Rust build → {(rust or '?')[:7]}")
        restart = [n for n in services if (n == "python" and newer) or (n == "rust" and rust is not None)]
    # before MB-286 the Rust node's job ran ~/.local/bin/mb-node: what's installed beside it isn't what runs
    runs = services.get("rust", (None, None))[1]
    if runs not in (None, binary) and sha256_of(runs) != sha256_of(binary):
        if "rust" in restart:
            restart.remove("rust")
        print(f"  the Rust node's service runs {runs}, an older build than {binary}: "
              "node/packaging/install-macos.sh (or -linux.sh) moves it over (MB-286)")
    if restart:
        _restart_nodes(restart, "pointman upgrade")
        print("  The node is restarting: it's back in about 10 s, and woken runs carry on.")
    return False


NODE_LABELS = {"python": "ai.aurelio.messageboard.agent", "rust": "ai.aurelio.messageboard.node"}


def _node_services() -> dict[str, tuple[list[str], Path | None]]:
    """This machine's node services, by node: "python" (`pointman node run`) and "rust" (`pointman-node
    run`, MB-191), each as the command that restarts it and the program it runs, where that can be read.
    launchd's jobs on a Mac (a job is there when its plist is; with neither, the Python one's, so its own
    error says so), systemd's user units elsewhere."""
    home = Path.home()
    if sys.platform == "darwin":
        import plistlib

        found: dict[str, tuple[list[str], Path | None]] = {}
        for node, label in NODE_LABELS.items():
            try:
                argv = plistlib.loads((home / "Library/LaunchAgents" / f"{label}.plist").read_bytes()).get(
                    "ProgramArguments") or []
            except (OSError, ValueError):
                continue
            # the Python node's job starts it through a helper app: its program is the second
            program = argv[0] if node == "rust" and argv else None
            found[node] = (["launchctl", "kickstart", "-k", f"gui/{os.getuid()}/{label}"],
                           Path(program) if program else None)
        return found or {"python": (["launchctl", "kickstart", "-k", f"gui/{os.getuid()}/{NODE_LABELS['python']}"],
                                    None)}
    units = home / ".config/systemd/user"
    # the unit `pointman init` describes, else nixos's hand-made one from before
    found = {"python": (["systemctl", "--user", "restart",
                         "pointman-node" if (units / "pointman-node.service").exists() else "mb-agent"], None)}
    try:
        text = (units / "pointman-rust-node.service").read_text(encoding="utf-8")
    except OSError:
        return found
    start = next((ln.split("=", 1)[1].split()[0] for ln in text.splitlines()
                  if ln.startswith("ExecStart=") and ln.split("=", 1)[1].split()), None)
    found["rust"] = (["systemctl", "--user", "restart", "pointman-rust-node"],
                     Path(start.replace("%h", str(home))) if start else None)
    return found


def _restart_nodes(which: list[str] | None, said: str) -> None:
    """Restart this machine's node services (every one, or those named): launchd or systemd starts each
    again, and woken runs carry on through it."""
    for node, (argv, _) in _node_services().items():
        if which is not None and node not in which:
            continue
        try:
            r = subprocess.run(argv, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise SystemExit(f"{said}: {e}") from None
        if r.returncode != 0:
            raise SystemExit(f"{said}: {(r.stderr or r.stdout).strip() or 'it failed'}")


def cmd_remove(args) -> None:
    """`pointman remove <name>` (James, thread 2255 [3341]): off this node, or `--node`'s (a job). It's
    turned off and taken off the allowlist; its files and the workspace's catalogue stay, for a quick
    add back. An MCP server it had moved goes back to its client's config."""
    from .agent import config, mcp_move
    from .agent.config import STATE_DIR
    from .agent.extensions import remove_local, set_requirement
    from .agent.wake import find_claude

    cfg = config.load()
    name = args.name
    if args.node not in (None, "", cfg.name):
        job = _as_owner(cfg, "Removing from another node").uninstall_extension(name, args.node)
        print(f"{args.node}'s node is turning {name} off ({job['job']})")
        return
    try:
        back = mcp_move.put_back(name, state_dir=STATE_DIR, run=mcp_move.run_cli, claude=find_claude())
    except mcp_move.FixError as e:
        sys.exit(f"couldn't put {name}'s server back in its client's config: {e}")
    print(remove_local(name, cfg, STATE_DIR) + (f"\n{back}" if back else ""))
    set_requirement(STATE_DIR, name, None)


def cmd_node(args) -> None:
    """This machine's node: `pointman node restart` restarts it, Python's and Rust's. Their services start
    them again (launchd on a Mac, systemd elsewhere), and woken runs carry on. Updating it is `pointman
    upgrade`'s (James, thread 4555 [4662]). `add`, `remove` and `list` are its extensions."""
    if args.action in ("add", "upgrade", "remove") and sys.stderr.isatty():
        print(f"(`pointman node {args.action}` is now `pointman {args.action}`; the old name keeps working)",
              file=sys.stderr)
    if args.action == "add":
        return cmd_node_add(args)
    if args.action == "upgrade":
        return cmd_upgrade(argparse.Namespace(names=[args.name] if args.name else [], node=None))
    if args.action == "remove":
        return cmd_remove(argparse.Namespace(name=args.name, node=None))
    if args.action == "open":
        return cmd_node_open(args)
    if args.action == "list":
        from .agent import config
        from .agent.config import STATE_DIR
        from .agent.extensions import installed_list
        cfg = config.load()
        rows = installed_list(cfg, STATE_DIR)
        latest, why = None, None
        if rows:
            import httpx
            try:
                with _core(cfg) as http:
                    latest = _catalogue(http)
            except (httpx.HTTPError, ValueError) as e:
                why = str(e) or type(e).__name__
        for r in rows:
            state = "on" if r["on"] else "off" if r["allowed"] else "not allowed"
            print(f"  {r['id']:<14} {r['version']:<10} {r['kind']:<9} {state:<12} {_latest(r, latest)}")
            for v, failed in sorted(r["failed"].items()):
                print(f"  {'':<14} {v} didn't start here: {failed}")
        if why:
            print(f"  (core couldn't be reached, so its versions aren't shown: {why})")
        if not rows:
            print("  nothing added yet: pointman node add <name>")
        return
    _restart_nodes(None, "pointman restart")                 # Python's and Rust's, where both run
    print("The node is restarting: it's back in about 10 s, and woken runs carry on.")


def _latest(row: dict, latest: dict[str, str] | None) -> str:
    """`pointman node list`'s last column: the installed version against core's latest (and the range
    it's kept to, which `pointman upgrade` keeps within)."""
    if row["dev"]:
        return "development copy"
    kept = f" (kept to {row['want']})" if row.get("want") else ""
    if latest is None:
        return kept.strip()
    core = latest.get(row["id"])
    if core is None:
        return "not in core's catalogue"
    return ("up to date" if core == row["version"] else f"{row['version']} → {core}") + kept


def _behaviors_from_core(cfg, handle: str) -> list[str] | None:
    """The agent's behaviours as core has them (the apps switch them), or None when core can't say."""
    import httpx

    try:
        with httpx.Client(base_url=cfg.server.rstrip("/"), timeout=10,
                          headers={"Authorization": f"Bearer {cfg.token}"}) as http:
            ws = http.get("/v1/me").json()["workspaces"][0]["id"]
            r = http.get(f"/v1/workspaces/{ws}/agents/{handle}")
            got = r.json().get("behaviors") if r.status_code == 200 else None
    except (httpx.HTTPError, ValueError, KeyError, IndexError, TypeError):
        return None
    return [b for b in got if isinstance(b, str)] if isinstance(got, list) else None


def cmd_node_open(args) -> None:
    """`pointman node open <agent>` (MB-94; James, thread 2484 [2903]): sessions opened by hand go through
    the node too. Claude Code starts in the agent's folder, as the agent on the board, with its
    behaviours in the system prompt (core's list for it, else wake.toml's), where they stay through
    compaction. Nothing is written into the folder."""
    from .agent import config, wake

    cfg = config.load()
    handle = args.agent.lstrip("@").lower()
    try:
        argv, folder, missing = wake.open_command(handle, machine=cfg.name, extensions_dir=cfg.extensions_dir,
                                                  wanted=_behaviors_from_core(cfg, handle))
    except ValueError as e:
        raise SystemExit(f"pointman node open: {e}") from None
    if missing:
        print(f"(not on this machine, so left out: {', '.join(missing)})", file=sys.stderr)
    os.chdir(folder)
    os.execvp(argv[0], argv)


def cmd_vault(args) -> None:
    """A vault secret for one command, without a file or anyone seeing it: `mb vault run TICKET --
    cmd …`, with a one-use ticket from the use_secret tool (so the board knows which session asked,
    and its access list applies). Variables are set for that command only; a whole file goes in a
    private temporary file (its path in $MB_SECRET_FILE, or --file-var), deleted afterwards."""
    import json
    import shutil
    import tempfile

    from .agent import config, vault
    from .agent.client import Client, ServerError
    from .agent.config import STATE_DIR

    command = list(args.command)
    if command[:1] == ["--"]:
        command = command[1:]
    if not command:
        raise SystemExit("what to run: pointman vault run TICKET -- <command>")
    key_path = STATE_DIR / "secret.key"
    if not key_path.exists():
        raise SystemExit(f"this machine has no key for secrets ({key_path}): its agent makes one when it starts")
    cfg = config.load()
    try:
        got = Client(cfg.server, cfg.token).redeem(args.ticket, cfg.name, Path(command[0]).name)
    except ServerError as e:
        raise SystemExit(f"pointman vault: {e}") from None
    try:
        payload = vault.unseal(got["sealed"], vault.load_key(key_path), got["secret_id"])
    except vault.SecretError as e:
        raise SystemExit(f"pointman vault: {e}") from None
    env, folder = dict(os.environ), None
    try:
        if json.loads(payload)["kind"] == "env":
            env.update(vault.environment(payload))
        else:
            name, data = vault.file_bytes(payload)
            folder = Path(tempfile.mkdtemp(prefix="mb-secret-"))          # only this user can enter it
            target = folder / name
            with os.fdopen(os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as f:
                f.write(data)
            env[args.file_var] = str(target)
        del payload
        try:
            code = subprocess.call(command, env=env)
        except FileNotFoundError:
            raise SystemExit(f"pointman vault: no command {command[0]!r}") from None
    finally:
        if folder:
            shutil.rmtree(folder, ignore_errors=True)
    raise SystemExit(code)


def secret_value(given: str | None) -> str:
    """What `pointman secrets add` stores: the value given, else what's piped in (less the newline
    `echo` adds), else asked for without showing it."""
    if given is not None:
        return given
    if not sys.stdin.isatty():
        value = sys.stdin.read()
        return value[:-1] if value.endswith("\n") else value
    import getpass

    return getpass.getpass("value (not shown): ")


def secret_lines(items: list[dict]) -> list[str]:
    """`pointman secrets list`: each item, its version, who may use it and where it can be opened."""
    return [f"{i['name']:<28} v{i.get('version') or '?'}  for {', '.join('@' + a for a in i.get('access') or []) or 'nobody'}"
            + (f"  on {', '.join(i['machines'])}" if i.get("machines") else "  (not sealed yet)")
            for i in items]


def cmd_secrets(args) -> None:
    """`pointman secrets add | list | remove | allow | disallow` (James, thread 2255 [3329]–[3333]; allow
    and disallow MB-243, thread 649 [3401]): the vault as you, the same as `/secrets` in the apps. The value is sealed here, to each approved machine's key,
    so core only ever holds sealed copies. `run` is how an agent uses one (cmd_vault)."""
    import json

    from .agent import config, vault

    if args.action == "run":
        return cmd_vault(args)
    cfg = config.load()
    adm = RemoteAdmin(cfg.server, person_token(cfg, "pointman secrets"))
    if args.action == "list":
        print("\n".join(secret_lines(adm.secrets())) or "no secrets yet")
    elif args.action == "remove":
        saved = adm.revoke_secret(args.name)
        print(f"Removed {args.name}: nothing can use it any more."
              + (f" Copies were saved as files at: {', '.join(saved)}" if saved else ""))
    elif args.action in ("allow", "disallow"):
        item = None
        for h in args.who:
            item = adm.secret_access(args.name, h, args.action == "allow")
        who = ", ".join("@" + h.lstrip("@") for h in args.who)
        print(f"{who} {'may use' if args.action == 'allow' else 'can no longer use'} {args.name}. "
              f"It's for {', '.join('@' + a for a in item['access'])} now."
              + (" Tell an agent in its thread (or post `/secrets allow` there, which @mentions it) so it knows."
                 if args.action == "allow" else ""))
    else:
        value = secret_value(args.value)
        if not value:
            raise SystemExit("pointman secrets add: no value, so nothing stored")
        made = adm.new_secret(args.name, [h.lstrip("@") for h in args.access], args.note)
        number = int(made["id"].rsplit("_", 1)[-1])
        # the apps' payload and seal (Support/Secrets.swift): one variable, as a .env line holds it
        payload = json.dumps({"kind": "env", "vars": {args.name: value}}, sort_keys=True, separators=(",", ":")).encode()
        del value
        adm.seal_secret(made["id"], [{"machine": t["machine"], "sealed": vault.seal(payload, t["key"], number)}
                                     for t in made["seal_to"]])
        print(f"Stored {made['item']} (version {made['version']}), sealed to "
              f"{', '.join(t['machine'] for t in made['seal_to'])}. Core never had the value.")


def local_url(port: int) -> str:
    try:
        host = subprocess.run(["scutil", "--get", "LocalHostName"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout.strip()
    except FileNotFoundError:
        host = ""
    return f"http://{host}.local:{port}" if host else f"http://localhost:{port}"


def pairing_link(url: str, token: str, name: str | None = None) -> str:
    link = f"pointman://pair?url={quote(url, safe='')}&token={quote(token, safe='')}"
    return link + (f"&name={quote(name, safe='')}" if name else "")


def show_qr(link: str, png: Path | None = None) -> None:
    import qrcode

    qr = qrcode.QRCode(border=1)
    qr.add_data(link)
    qr.make(fit=True)
    qr.print_ascii(invert=True)
    if png:
        png.parent.mkdir(parents=True, exist_ok=True)
        qr.make_image(fill_color="black", back_color="white").save(png)
        print(f"(also saved to {png})")


def cmd_serve(args) -> None:
    import uvicorn

    from .server.app import create_app, create_moved_app

    if args.keep_awake and not args.moved_to:
        # the phone can only reach a local server while the Mac is awake (on power: -s)
        subprocess.Popen(["caffeinate", "-s", "-w", str(os.getpid())])
    app = create_moved_app(args.moved_to) if args.moved_to else create_app(_data_dir(args))
    uvicorn.run(app, host=args.host, port=args.port, log_level="info", proxy_headers=True,
                forwarded_allow_ips="*", timeout_keep_alive=30,
                ws_max_size=1 << 20)     # the stream's frames: refused on arrival past 1 MiB (stream.py)


def cmd_token(args) -> None:
    if args.action in ("keep", "forget"):
        return token_keychain(args.action)
    adm = admin_backend(args)
    if args.action == "create":
        token = adm.create_token(args.name, args.role, args.member)
        print(f"token {args.name!r} ({args.role}):\n  {token}")
        if args.role in ("viewer", "member") and args.url:
            link = pairing_link(args.url, token, args.name)
            print(f"\npairing link:\n  {link}\n")
            show_qr(link)
    elif args.action == "list":
        for r in adm.tokens():
            used = time.strftime("%Y-%m-%d %H:%M", time.localtime(r["last_used"])) if r["last_used"] else "never"
            print(f"{r['name']:20} @{r['handle'] or '?':<14} {r['role']:8} last used {used}")
    elif args.action == "revoke":
        print(f"revoked {adm.revoke_token(args.name)} token(s) named {args.name!r}")
    elif args.action == "device":
        # only where core's data is, never over the API: a token that could make itself a device would let
        # anything holding a person's token open terminals (pairing.py; security review 2026-10-07, B2)
        if not isinstance(adm, LocalAdmin):
            raise SystemExit("run it where core's data is (on core's host, or with --data): marking a device "
                             "can't be done over the API")
        from .server import pairing

        def when(t):
            return time.strftime("%Y-%m-%d %H:%M", time.localtime(t)) if t else "never"

        try:
            t = pairing.mark_device(adm.conn, args.name)
        except pairing.Ambiguous as e:
            lines = [f"  app_{m['id']:<6} @{m['handle'] or '?':<12} made {when(m['created_at'])}, last used "
                     f"{when(m['last_used'])}, {'paired from another app' if m['paired'] else 'made over the API or CLI'}"
                     f"{', a device already' if m['paired_at'] else ''}" for m in e.matches]
            raise SystemExit(f"{e}, as `pointman token device app_<id>`:\n" + "\n".join(lines)) from None
        except pairing.PairingError as e:
            raise SystemExit(str(e)) from None
        print(f"app_{t['id']} ({t['name']!r}, @{t['handle']}, last used {when(t['last_used'])}) is a device now: it "
              "opens terminals, answers sessions' questions and pairs other devices")


def token_keychain(action: str, read=None) -> None:
    """`pointman token keep`: your token into this Mac's Keychain, where macOS asks you before anything
    reads it (MB-270). It moves agent.toml's admin_token, if there is one, else asks for it. `forget`
    takes it out again."""
    from .agent import config, keychain

    if not keychain.available():
        raise SystemExit("the Keychain is on a Mac: elsewhere, commands that act as you ask for the token")
    path = config.CONFIG_PATH
    cfg = config.load(path)
    if action == "forget":
        print("taken out of the Keychain" if keychain.forget(cfg.server) else "there was no token in the Keychain")
        return
    token = cfg.admin_token
    if not token:
        import getpass

        token = (read or getpass.getpass)("Your Pointman token (it acts as you): ").strip()
    if not token:
        raise SystemExit("no token given")
    keychain.save(cfg.server, token)
    if cfg.admin_token:
        text = path.read_text(encoding="utf-8")
        kept = [line for line in text.splitlines(keepends=True) if not re.match(r"\s*admin_token\s*=", line)]
        path.write_text("".join(kept), encoding="utf-8")
        print(f"moved admin_token from {path} into the Keychain")
    else:
        print("kept in the Keychain")
    print("Commands that act as you now ask macOS first: click Allow when it's you, never Always Allow.")


def cmd_pair(args) -> None:
    adm = admin_backend(args)
    url = args.url or (board_url(args) if isinstance(adm, RemoteAdmin) else local_url(args.port))
    token = adm.create_token(args.name, "member")
    link = pairing_link(url, token, args.name)
    print(f"Scan with the iPhone camera (or in the app: Settings > Pair), server {url}\n")
    show_qr(link, _data_dir(args).parent / "pair.png" if isinstance(adm, LocalAdmin) else None)
    print(f"\nlink: {link}")


# ---------------------------------------------------------------- agent side


def _publish_root(args) -> Path:
    """agent.toml's `root`, the folder whose new work this machine publishes: asked for, never assumed."""
    root = args.root
    if root is None and sys.stdin.isatty():
        root = input("Which folder's work should this machine publish? ").strip()
    if not root:
        raise SystemExit("pass --root <folder>: the folder whose new work this machine publishes")
    path = Path(root).expanduser()
    if not path.is_dir():
        raise SystemExit(f"no folder at {path}")
    return path


def cmd_agent(args) -> None:
    from .agent import config

    if args.action == "retry":
        from .agent.daemon import STATE_DIR
        from .agent.state import State

        state = State(STATE_DIR / "state.db")
        failed = state.failures(10_000)
        state.execute("UPDATE files SET attempts = 0, updated_at = 0 WHERE status = 'failed'")
        print(f"{len(failed)} failed file(s) will be retried on the agent's next scan"
              " (restart it, or send a rescan from the app)")
        return
    if args.action == "init":
        if not args.server or not args.token:          # it wrote `server = "None"` (rssetup, thread 4740 [4785])
            raise SystemExit("pointman init needs --server (your core's address) and --token (this node's token)")
        if config.CONFIG_PATH.exists() and not args.force:
            raise SystemExit(f"{config.CONFIG_PATH} exists; pass --force to overwrite")
        config.write_template(config.CONFIG_PATH, server=args.server, token=args.token,
                              root=_publish_root(args))
        print(f"wrote {config.CONFIG_PATH}")
        return
    from .agent.daemon import Agent

    logging.basicConfig(level=logging.DEBUG if args.verbose else logging.INFO,
                        format="%(asctime)s %(levelname)s %(message)s", datefmt="%H:%M:%S")
    logging.getLogger("httpx").setLevel(logging.WARNING)
    logging.getLogger("watchfiles").setLevel(logging.WARNING)
    cfg = config.load()
    if args.no_dailies:
        cfg.dailies = False
    Agent(cfg, since=parse_since(args.since)).run(once=args.once, takeover=args.takeover)
    # stopped and cleaned up: leave now, rather than wait on worker threads and processes (a stuck
    # lookup, a pool's queued work), which kept old agents holding the lock after a restart
    logging.shutdown()
    os._exit(0)


def cmd_push(args) -> None:
    # a folder kept published into a thread (James, thread 2255 [3395]: was `pointman sync add|list|remove`,
    # so `sync` can mean "match core")
    if args.watching:
        return cmd_sync(argparse.Namespace(action="list"))
    if args.unwatch:
        return cmd_sync(argparse.Namespace(action="remove", target=args.unwatch))
    if args.watch:
        if len(args.paths) != 1:
            raise SystemExit("pointman push <folder or file> --watch: one at a time")
        return cmd_sync(argparse.Namespace(action="add", target=args.paths[0], thread=args.thread,
                                           channel=args.channel, title=args.title, existing=args.existing))
    if not args.paths:
        raise SystemExit("what to publish: pointman push <path>…")
    from .agent import config
    from .agent.client import Client
    from .agent.config import kind_of
    from .agent.daemon import STATE_DIR
    from .agent.publisher import Publisher
    from .agent.state import State

    cfg = config.load()
    client = Client(cfg.server, cfg.token, parallel=cfg.upload_parallel, part_size=cfg.upload_part_mb << 20)
    pub = Publisher(cfg, client, State(STATE_DIR / "state.db"))
    post = None
    if args.thread:
        post = {"thread_id": args.thread, "text": args.caption}
    elif args.channel:
        if not args.title:
            raise SystemExit("--channel starts a new thread: give it a --title (or use --thread <id>)")
        post = {"channel_id": channel_id_for(client, args.channel), "title": args.title, "text": args.caption}
    root = cfg.root.resolve()
    targets = []
    for p in args.paths:
        path = Path(p).expanduser().resolve()
        if not path.is_relative_to(root):
            raise SystemExit(f"{p} isn't under {root}")
        if path.is_dir():
            targets += [f for f in sorted(path.rglob("*")) if f.is_file() and kind_of(f)
                        and not cfg.ignored(f.relative_to(root).as_posix())]
        else:
            targets.append(path)
    for path in targets:
        rel = path.relative_to(root).as_posix()
        last = [""]

        def report(stage, frac, rel=rel):
            line = f"  {stage}" + (f" {frac * 100:.0f}%" if frac is not None else "")
            if line != last[0]:
                last[0] = line
                print(f"\r{rel}: {line.strip():<24}", end="", flush=True)

        out = pub.publish_file(rel, caption=args.caption, by=args.by, report=report, post=post)
        note = " (unchanged)" if out.get("deduped") else ""
        where = f", posted [{out['message_id']}]" if out.get("message_id") else ""
        print(f"\r{rel}: v{out['number']}{note} -> asset {out['asset_id']}{where}".ljust(60))
        if post and post.get("channel_id") and out.get("message_id"):
            post = {"thread_id": client._call("GET", f"/v1/node/messages/{out['message_id']}")["thread_id"]
                    or out["message_id"], "text": None}      # the rest of the files go in the same thread
    if not post:
        print("(published, not posted: add --thread <id>, or --channel '#…' --title '…', to post them)")


def channel_id_for(client, ref: str) -> int:
    ref = ref.strip()
    if ref.startswith("@"):
        return client._call("POST", "/v1/node/dms", json={"handle": ref[1:]})["id"]
    for c in client._call("GET", "/v1/node/channels"):
        if c.get("name") == ref.lstrip("#").lower():
            return c["id"]
    raise SystemExit(f"no channel {ref}")


def cmd_sync(args) -> None:
    """Folders or files on the Mac published into a thread whenever they change."""
    from .agent import config
    from .agent.client import Client, ServerError

    cfg = config.load()
    client = Client(cfg.server, cfg.token)
    if args.action == "list":
        rows = client._call("GET", "/v1/node/syncs")
        for s in rows:
            print(f"{s['id']:>3}  {s['path']:<40} → “{s['thread_title']}” (thread {s['thread_id']}) in "
                  f"{s['channel_title']}" + ("  [paused]" if s["paused"] else ""))
        if not rows:
            print("nothing is watched: pointman push <folder> --watch --channel '#scene' --title 'Renders'")
        return
    if args.action == "remove":
        client._call("DELETE", f"/v1/node/syncs/{args.target}")
        print(f"stopped watching {args.target}")
        return
    path = Path(args.target).expanduser()
    if path.is_absolute():
        try:
            path = path.resolve().relative_to(cfg.root.resolve())
        except ValueError:
            raise SystemExit(f"{args.target} isn't under {cfg.root}")
    body = {"path": path.as_posix(), "include_existing": args.existing}
    if args.thread:
        body["thread_id"] = args.thread
    elif args.channel:
        body["channel_id"] = channel_id_for(client, args.channel)
        body["title"] = args.title
    else:
        raise SystemExit("where to: --thread <id>, or --channel '#…' [--title '…'] for a new thread")
    try:
        s = client._call("POST", "/v1/node/syncs", json=body)
    except ServerError as e:
        raise SystemExit(str(e))
    print(f"watching {s['id']}: {s['path']} → “{s['thread_title']}” (thread {s['thread_id']}) in {s['channel_title']}"
          f" (pointman push --unwatch {s['id']} stops it)")


class ProjectsClient:
    """Projects on /v1 for `pointman projects`, as a person or agent: nodes don't read projects, so this
    takes a member's token (--token or $MB_TOKEN), not the machine's."""

    def __init__(self, server: str, token: str, http=None):
        import httpx

        self.http = http or httpx.Client(base_url=server.rstrip("/"), timeout=60)
        self.auth = {"Authorization": f"Bearer {token}"}
        self._workspace = None

    def call(self, method, url, ok=(200, 201), **kw):
        r = self.http.request(method, url, headers={**self.auth, **kw.pop("headers", {})}, **kw)
        if r.status_code not in ok:
            try:
                err = r.json().get("error") or {}
            except ValueError:
                err = {"message": r.text[:300]}
            return r.status_code, err
        return r.status_code, (r.json() if r.content else None)

    def ws(self) -> str:
        if self._workspace is None:
            status, me = self.call("GET", "/v1/me")
            if status != 200:
                raise SystemExit(f"server: {me.get('message')}")
            if not me["workspaces"]:
                raise SystemExit("server: this token's member isn't in a workspace")
            self._workspace = me["workspaces"][0]["id"]
        return self._workspace


# the first line of an exported file: which project (or the workspace) and revision it is, for
# `mb projects apply`
_REVISION_LINE = re.compile(r"^# (?:pointman|mb): ([A-Z][A-Z0-9]{1,9}|workspace) revision (\d+)\b.*\n?")
WORKSPACE = "workspace"


def _with_revision(key: str, revision: int, text: str) -> str:
    return f"# pointman: {key} revision {revision} (pointman projects apply sends it back; keep this line)\n{text}"


def _file_url(client: ProjectsClient, key: str) -> str:
    if key == WORKSPACE:
        return f"/v1/workspaces/{client.ws()}/projects.toml"
    return f"/v1/workspaces/{client.ws()}/projects/{key}/toml"


def projects_export(client: ProjectsClient, key: str) -> str:
    """A project's file, or the workspace file (key "workspace": teams, sprints, initiatives, kinds)."""
    status, out = client.call("GET", _file_url(client, key))
    if status != 200:
        raise SystemExit(f"server: {out.get('message')}")
    return _with_revision(WORKSPACE if key == WORKSPACE else out["project"], out["revision"], out["text"])


def projects_apply(client: ProjectsClient, text: str, key: str | None = None, force: bool = False) -> tuple[str, str]:
    """(the file as applied, with its new revision line; a summary). Problems and conflicts exit
    with each listed: a file's lines are counted as you see them, revision line included."""
    from . import projects as syntax

    head = _REVISION_LINE.match(text)
    body = text[head.end():] if head else text
    shift = 1 if head else 0
    workspace = key == WORKSPACE or bool(head and head.group(1) == WORKSPACE)
    try:
        if workspace:
            syntax.parse_workspace(body)
            key = WORKSPACE
        else:
            key = key or syntax.parse_project(body).project["key"]
    except syntax.ProjectFileError as e:
        raise SystemExit("\n".join(f"line {p.line + shift}, column {p.column}: {p.message}" for p in e.problems))
    if head and head.group(1) != key:
        raise SystemExit(f"this file was exported from {head.group(1)}, not {key}")
    headers = {} if force or not head else {"If-Match": head.group(2)}
    status, out = client.call("PUT", _file_url(client, key), json={"text": body}, headers=headers)
    if status == 422:
        probs = out.get("problems") or []
        raise SystemExit("\n".join(f"line {p['line'] + shift}, column {p['column']}: {p['message']}" for p in probs)
                         or f"server: {out.get('message')}")
    if status == 409:
        lines = [f"{c.get('ref')} {c.get('field')}: the file has {c.get('file')!r}, the board now has "
                 f"{c.get('current')!r} (was {c.get('base')!r})" for c in out.get("conflicts") or []]
        raise SystemExit("\n".join(lines + [f"Changed on the board since revision {head.group(2) if head else '?'}: "
                                             f"export it again (pointman projects export {key}) and redo your edit, "
                                             f"or apply with --force to let the file win."]))
    if status not in (200, 201):
        raise SystemExit(f"server: {out.get('message')}")
    ops = out.get("operations") or []
    made = ", ".join(f"{ref} ({slug})" for slug, ref in (out.get("created") or {}).items() if ref)
    kinds = ", ".join(f"{n} {op}" for op, n in sorted(_count(o.get("op") for o in ops).items()))
    summary = (f"{key}: {kinds or 'nothing to change'}" + (f"; new: {made}" if made else "")
               + f" (revision {out['revision']})")
    return _with_revision(WORKSPACE if workspace else out["project"], out["revision"], out["text"]), summary


def _count(xs) -> dict:
    out: dict = {}
    for x in xs:
        out[x] = out.get(x, 0) + 1
    return out


def _projects_token() -> str:
    """agent.toml's projects_token: a person's token that only reads and applies the workspace and project
    files, so agents apply them as that person without their full token (MB-270)."""
    from .agent import config

    try:
        return getattr(config.load(config.CONFIG_PATH), "projects_token", "")
    except SystemExit:
        return ""


def _projects_client(args, command: str) -> ProjectsClient:
    """A person's or agent's client for projects: --token, $POINTMAN_TOKEN or agent.toml's projects_token."""
    token = args.token or env("TOKEN") or _projects_token()
    if not token:
        raise SystemExit(f"pointman {command} needs a person's or agent's token: --token, $POINTMAN_TOKEN or "
                         "agent.toml's projects_token (the machine's own token can't read projects)")
    server = args.server or env("SERVER")
    if not server:
        from .agent import config
        server = config.load().server
    return ProjectsClient(server, token)


def cmd_tasks(args) -> None:
    """Find tasks (James, thread 2141 [4470]): a number or ref as typed (286, MB-28), or words, best match
    first and open ones first: the same search as the apps' task menu (GET /v1/.../items?q=)."""
    import json

    client = _projects_client(args, "tasks")
    params = {"q": " ".join(args.query), "limit": args.limit}
    if args.project:
        params["project"] = args.project.upper()
    if not args.all:
        params["open"] = "true"
    if args.mine:
        params["mine"] = "true"
    status, out = client.call("GET", f"/v1/workspaces/{client.ws()}/items", params=params)
    if status != 200:
        raise SystemExit(f"server: {out.get('message')}")
    items = out["items"]
    if args.json:
        print(json.dumps(items, indent=2))
        return
    if not items:
        print("no tasks match" + ("" if args.all else " (--all looks in done ones too)"))
        return
    for it in items:
        owner = f"@{it['owner']}" if it.get("owner") else "-"
        print(f"{it.get('ref') or it['id']:<9} {it['state']:<12} {owner:<12} {it['title']}")


def cmd_projects(args) -> None:
    """Projects as TOML files (docs/dev/projects.md): export one, edit it, apply it back; check a file
    without a server (CI, pre-commit); list the projects."""
    from . import projects as syntax

    if args.action == "check":
        failed = False
        for path in args.files:
            text = Path(path).read_text()
            head = _REVISION_LINE.match(text)
            try:
                if Path(path).name == "projects.toml":
                    syntax.parse_workspace(text)
                else:
                    syntax.parse_project(text[head.end():] if head else text)
                print(f"{path}: ok")
            except syntax.ProjectFileError as e:
                failed = True
                for p in e.problems:
                    print(f"{path}:{p.line + (1 if head else 0)}:{p.column}: {p.message}")
        raise SystemExit(1 if failed else 0)

    client = _projects_client(args, "projects")
    if args.action == "list":
        status, out = client.call("GET", f"/v1/workspaces/{client.ws()}/items", params={"level": "project",
                                                                                       "limit": 500})
        if status != 200:
            raise SystemExit(f"server: {out.get('message')}")
        for it in out["items"]:
            print(f"{it['ref']:<8} {it['state']:<10} {it['title']}")
    elif args.action == "export":
        if not args.files:
            raise SystemExit("pointman projects export KEY [-o FILE]")
        key = args.files[0]
        text = projects_export(client, WORKSPACE if key.lower() == WORKSPACE else key.upper())
        if args.output:
            Path(args.output).write_text(text)
            print(f"wrote {args.output}")
        else:
            sys.stdout.write(text)
    elif args.action == "apply":
        if not args.files:
            raise SystemExit("pointman projects apply FILE [--force]")
        path = Path(args.files[0])
        applied, summary = projects_apply(client, path.read_text(), force=args.force,
                                          key=WORKSPACE if path.name == "projects.toml" else None)
        if not args.no_write:
            path.write_text(applied)
        print(summary)


def cmd_status(args) -> None:
    from .agent import config
    from .agent.client import Client

    cfg = config.load()
    s = Client(cfg.server, cfg.token).status()
    # this machine's node unless --node names another (James, CLI page): `--node all` for every one
    want = getattr(args, "node", None) or cfg.name
    agents = s["agents"] if want == "all" else [a for a in s["agents"] if a["name"] == want]
    if not agents and getattr(args, "node", None):
        raise SystemExit(f"core has no node called {want} (it knows {', '.join(a['name'] for a in s['agents']) or 'none'})")
    agents = agents or s["agents"]          # this one hasn't reported under its name: every one, as before
    c = s["counts"]
    print(f"server {cfg.server}  v{s['server']['version']}  storage={s['server']['storage']}")
    print(f"  {c['assets']} assets, {c['versions']} versions, {c['stored_bytes'] / 1e9:.2f} GB, "
          f"{c['open_notes']} open notes, {c['open_requests']} open requests")
    for a in agents:
        ago = time.time() - a["last_seen"]
        info = a["info"]
        q = info.get("queue", {})
        print(f"agent {a['name']}: {'online' if a['online'] else 'offline'} ({ago:.0f}s ago), "
              f"{q.get('queued', 0)} queued, {q.get('waiting', 0)} settling, {q.get('failed', 0)} failed")
        for job in q.get("active", []):
            prog = f" {job['progress'] * 100:.0f}%" if job.get("progress") is not None else ""
            print(f"  working on {job['path']}: {job['stage']}{prog}")
        r = info.get("resolve") or {}
        if r.get("connected"):
            tl = (r.get("timeline") or {}).get("name")
            print(f"  Resolve: {r.get('project')} / {tl} on the {r.get('page')} page")
        else:
            print(f"  Resolve: {r.get('reason', 'not connected')}")


def cmd_backup(args) -> None:
    """Backups off the server (gtm, thread 2850 [3523]: since the move to Postgres on 5 Oct the dumps
    stayed on the box). The pg-backup service dumps core's database every 6 hours into /backups
    (deploy/docker-compose.yml); this copies each dump the bucket doesn't have yet to
    backups/<its name> and keeps the newest --keep there, with the media-link secret. The host's cron
    runs it every 6 hours (`docker compose exec board … backup --keep 60`). With no dumps to copy it
    fails, so cron says so."""
    from .server import storage

    data_dir = _data_dir(args)
    remote = storage.from_env(data_dir)
    if remote.kind != "s3":
        sys.exit("pointman backup copies to the bucket, so it needs MB_STORAGE=s3")
    dumps = sorted(p for p in Path(args.dumps).glob("mb-*.dump") if p.stat().st_size > 0)
    if not dumps:
        sys.exit(f"no dumps in {args.dumps}: is pg-backup running, with its volume mounted here?")
    have = set(remote.keys("backups/mb-"))
    # only the newest --keep: one pruned from the bucket isn't sent back while it's still on disk
    sent = [d for d in dumps[-args.keep:] if f"backups/{d.name}" not in have]
    for d in sent:                     # pg-backup renames a dump into place only once it's whole
        remote.put_key(f"backups/{d.name}", d)
    if (data_dir / "secret").exists():
        remote.put_key("backups/secret", data_dir / "secret")
    old = remote.keys("backups/mb-")[:-args.keep]
    for key in old:
        remote.delete_key(key)
    print(f"copied {len(sent)} dump(s) to the bucket" + (f" (newest {sent[-1].name}, "
                                                          f"{sent[-1].stat().st_size / 1e6:.1f} MB)" if sent else "")
          + (f"; removed {len(old)} older" if old else ""))


def cmd_db(args) -> None:
    """pointman core db migrate-to-postgres URL: the board's SQLite file into Postgres (docs/dev/postgres.md).
    It reads a snapshot of the file and never writes to it; the server can keep running, but posts
    made after the snapshot aren't copied, so stop it first for the real move."""
    from .server import pgcopy

    path = _data_dir(args) / "board.db"
    if not path.exists():
        sys.exit(f"no board at {path}")
    try:
        pgcopy.copy_board(path, args.url, replace=args.replace)
    except RuntimeError as e:
        sys.exit(f"stopped: {e}")
    print("Done. Run the server with MB_DATABASE_URL set to that URL to use it.")


def cmd_storage(args) -> None:
    """Copy local blobs into the S3 bucket set in the environment (after moving
    the data folder to the server and switching MB_STORAGE to s3), or
    report what's stored and what isn't referenced any more."""
    from .server import db, storage

    data_dir = _data_dir(args)
    conn = db.connect(data_dir / "board.db")
    rows = conn.execute("SELECT sha256, size, mime FROM blobs").fetchall()
    if args.action == "stats":
        total = sum(r["size"] for r in rows)
        orphans = conn.execute("SELECT COUNT(*) FROM blobs WHERE sha256 NOT IN (SELECT sha256 FROM files) AND sha256 NOT IN "
                               "(SELECT avatar_sha FROM members WHERE avatar_sha IS NOT NULL)").fetchone()[0]
        print(f"{len(rows)} blobs, {total / 1e9:.2f} GB, {orphans} unreferenced")
        return
    if args.action == "verify":
        store = storage.from_env(data_dir)
        have = store.stored() if store.kind == "s3" else None
        missing = [r["sha256"] for r in rows if not (r["sha256"] in have if have is not None else store.has(r["sha256"]))]
        print(f"{len(rows) - len(missing)} of {len(rows)} blobs present in {store.kind} storage")
        for sha in missing[:20]:
            print(f"  missing {sha}")
        if missing:
            sys.exit(1)
        return
    import time
    from concurrent.futures import ThreadPoolExecutor, as_completed

    local = storage.LocalStorage(data_dir / "blobs")
    remote = storage.from_env(data_dir, kind="s3")
    have = remote.stored()
    absent = [r for r in rows if r["sha256"] not in have]
    todo = [(r, p) for r in absent if (p := local.local_path(r["sha256"])) is not None]
    lost = len(absent) - len(todo)
    total = sum(p.stat().st_size for _, p in todo)
    print(f"{len(rows) - len(absent)} of {len(rows)} blobs already in the bucket; uploading {len(todo)} "
          f"({total / 1e9:.2f} GB) with {args.jobs} at a time")
    if lost:
        print(f"warning: {lost} blobs are in neither the bucket nor {local.root}")
    sent, done, failed, start = 0, 0, 0, time.monotonic()
    with ThreadPoolExecutor(args.jobs) as pool:
        jobs = {pool.submit(remote.upload, r["sha256"], p, r["mime"]): p for r, p in todo}
        for f in as_completed(jobs):
            try:
                f.result()
                done += 1
                sent += jobs[f].stat().st_size
            except Exception as e:  # keep going; a rerun picks up whatever failed
                failed += 1
                print(f"\n{jobs[f].name}: {e}")
            rate = sent / max(time.monotonic() - start, 1e-3)
            left = (total - sent) / rate / 60 if rate else 0
            print(f"\r{done}/{len(todo)} · {sent / 1e9:.2f}/{total / 1e9:.2f} GB · {rate / 1e6:.2f} MB/s · ~{left:.0f} min left ",
                  end="", flush=True)
    print(f"\nuploaded {done} blobs" + (f", {failed} failed (run it again)" if failed else "")
          + "; set MB_STORAGE=s3 and restart the server")


def cmd_setup_local(args) -> None:
    """Local phase: the server runs on this Mac. Creates tokens, the agent config
    and a pairing code. Run once."""
    from .agent import config

    data_dir = _data_dir(args)
    url = local_url(args.port)
    if config.CONFIG_PATH.exists() and not args.force:
        raise SystemExit(f"{config.CONFIG_PATH} already exists (pass --force to redo setup)")
    root = _publish_root(args)
    agent_token = create_token(data_dir, os.uname().nodename.split(".")[0], "daemon")
    config.write_template(config.CONFIG_PATH, server=f"http://localhost:{args.port}", token=agent_token, root=root)
    print(f"server data: {data_dir}\nagent config: {config.CONFIG_PATH}\n")
    print("Next:\n  uv tool install --python 3.12 --with boto3 ~/Documents/message-board   # a copy launchd may run")
    print("  ~/.local/bin/pointman launchd install  # server + agent start now and at login")
    print(f"  pointman pair --url {url}   # QR code for the phone\n")


# ---------------------------------------------------------------- launchd


def cmd_launchd(args) -> None:
    from . import launchd

    if sys.platform != "darwin" and args.agent and not args.server:
        raise SystemExit("launchd is the Mac's. " + systemd_unit())
    if args.action == "install":
        root = None
        if args.agent:
            from .agent import config

            root = config.load().root
        launchd.install(server=args.server, agent=args.agent, port=args.port, root=root, moved_to=args.moved_to)
    else:
        launchd.uninstall(server=args.server, agent=args.agent)


def systemd_unit() -> str:
    """On Linux, how the node runs in the background: a systemd user unit, written by hand for now."""
    from .agent.cli_path import pointman

    return ("On Linux the node runs as a systemd user unit, ~/.config/systemd/user/pointman-node.service:\n\n"
            "[Unit]\nDescription=Pointman node\n\n[Service]\n"
            f"ExecStart={pointman()} run --takeover\nRestart=always\n\n[Install]\nWantedBy=default.target\n\n"
            "then: systemctl --user daemon-reload && systemctl --user enable --now pointman-node")


# The tree without a `node` group (James's comments on the CLI page, thread 2255 [3372]): a machine
# generally has one node, so these act on it, and `--node <name>` names another.
NODE_NAME = re.compile(r"[A-Za-z0-9_-]+")


def node_name(name: str) -> str:
    """A node's name: letters, digits, - and _ (James, thread 2255 [3306]), so `--node` never needs quotes."""
    if not NODE_NAME.fullmatch(name or ""):
        raise SystemExit(f"a node's name is letters, digits, - and _ only, like mac or render-2: not {name!r}")
    return name


def here_only(cfg, node: str | None, what: str) -> None:
    """`--node` on a command that can only act on this machine's node so far."""
    if node and node != cfg.name:
        raise SystemExit(f"pointman {what} --node {node}: this machine's node is {cfg.name}, and {what} can't reach "
                         "another node from here yet")


def cmd_init(args) -> None:
    """`pointman init [--node NAME]`: a new node here. Writes agent.toml (with its name), then sets up
    its background service so it starts at login and again if it stops (launchd on a Mac; on Linux, the
    systemd unit to use). One node per machine for now: a second one's own folders come later."""
    from .agent import config

    name = node_name(args.node) if args.node else None
    if name and config.CONFIG_PATH.exists() and not args.force:
        have = config.load(config.CONFIG_PATH).name
        if have != name:
            raise SystemExit(f"this machine already runs the node {have} ({config.CONFIG_PATH}). One node per "
                             "machine for now; --force replaces it")
    cmd_agent(argparse.Namespace(action="init", server=args.server, token=args.token, root=args.root,
                                 force=args.force))
    if name:
        config.set_name(config.CONFIG_PATH, name)
    _trust_devices(args.trust_device, ask=sys.stdin.isatty())
    if args.no_service:
        return
    if sys.platform == "darwin":
        from . import launchd

        launchd.install(server=False, agent=True, port=DEFAULT_PORT, root=config.load(config.CONFIG_PATH).root)
    else:
        print(systemd_unit())


def _trust_devices(named: list[str] | None, ask: bool, cfg=None) -> None:
    """`pointman init`'s devices (MB-324; James, thread 4555 [4716]): a terminal from the apps opens here only
    for a device this machine trusts, pinned on the machine itself so core can't add one. Core lists the
    workspace owners' devices, and each one you say yes to, after comparing its fingerprint with
    Settings › This device on it, is `pointman devices add`. `--trust-device FP` names them without asking.
    The Rust node does the pinning, so where it isn't here yet, core's build goes in first; a platform core
    has no build for gets no terminals, and nothing is asked."""
    import tomllib

    import httpx

    from .agent import config
    from .agent.client import Client
    from .agent.extensions import allow_file
    from .agent.node_update import UpdateError, install_binary, tool_bin_dir

    if cfg is None:
        try:
            cfg = config.load(config.CONFIG_PATH)        # the one init just wrote (load's default is fixed)
        except (SystemExit, KeyError, ValueError, OSError):
            return                                      # none written, or not whole: nothing to ask core

    def bare(fp: str) -> str:
        return "".join(c for c in fp.upper() if c in "0123456789ABCDEF")

    node = tool_bin_dir() / "pointman-node"
    found = str(node) if node.exists() else shutil.which("pointman-node")
    if not found:
        try:
            if install_binary(Client(cfg.server, cfg.token), tool_bin_dir()) is None:
                return                                  # no Rust build for this platform: no terminals here
        except (UpdateError, OSError, httpx.HTTPError) as e:
            print(f"(the node's Rust build didn't install, so no device is trusted here yet: {e}. "
                  "pointman upgrade, then pointman devices add <fingerprint>)")
            return
        found = str(node)

    def pin(fp: str) -> bool:
        r = subprocess.run([found, "devices", "add", fp], capture_output=True, text=True, timeout=60)
        print((r.stdout or r.stderr).strip())
        return r.returncode == 0

    if named:
        if not all([pin(fp) for fp in named]):
            raise SystemExit(1)
        return
    try:
        with _core(cfg) as http:
            r = http.get("/v1/node/devices")
            listed = r.json().get("devices") if r.status_code == 200 else None
    except (httpx.HTTPError, ValueError, AttributeError):
        listed = None
    if not isinstance(listed, list):
        print("(core didn't list your devices: pointman devices add <fingerprint> trusts one here later)")
        return
    try:
        pinned = {bare(d.get("fingerprint", "")) for d in tomllib.loads(allow_file().read_text()).get("devices", [])}
    except (OSError, ValueError, AttributeError):
        pinned = set()
    new = [d for d in listed if isinstance(d, dict) and d.get("fingerprint") and bare(d["fingerprint"]) not in pinned]
    if not new:
        if not pinned:
            print("No phone or Mac of yours has its app set up yet. Once one has: pointman devices add "
                  "<fingerprint> here (it's under Settings › This device)")
        return
    if not ask:
        print("Your devices can open terminals here once this machine trusts them. Compare each fingerprint "
              "with Settings › This device on it, then: pointman devices add <fingerprint>")
        for d in new:
            print(f"  {d['fingerprint']}  {d.get('name') or ''}")
        return
    print("Terminals from the apps open here only from devices this machine trusts. Compare each fingerprint "
          "with Settings › This device on that phone or Mac.")
    for d in new:
        if input(f"Trust {d.get('name') or 'a device'} ({d['fingerprint']}) here? [y/N] ").strip().lower() \
                in ("y", "yes"):
            pin(d["fingerprint"])


def cmd_run(args) -> None:
    """`pointman run`: the node, in the foreground (its background service runs this)."""
    from .agent import config

    if args.node:
        here_only(config.load(), args.node, "run")
    cmd_agent(argparse.Namespace(action="run", once=args.once, no_dailies=args.no_dailies, takeover=args.takeover,
                                 since=args.since, verbose=args.verbose))


def _node_verb(verb: str, rest: list[str], missing: str) -> None:
    """The Rust node's own `verb`, run as it is under this name until `pointman` is the Rust build itself;
    nobody types `pointman-node`."""
    from .agent.node_update import tool_bin_dir

    binary = tool_bin_dir() / "pointman-node"
    found = str(binary) if binary.exists() else shutil.which("pointman-node")
    if not found:
        raise SystemExit(missing)
    os.execv(found, ["pointman", verb, *rest])


def cmd_allow(rest: list[str]) -> None:
    """`pointman allow …` (James, thread 4555 [4708]): what this machine's node allows (folders, terminals,
    questions, what needs a device's signature). Only a person runs it: agents' runs may not without asking
    (wake.CLI_COMMANDS leaves it out)."""
    _node_verb("allow", rest, "pointman allow sets what this machine's node allows, and the node isn't installed "
                              "here yet: pointman upgrade installs it")


def cmd_devices(rest: list[str]) -> None:
    """`pointman devices list | add | remove` (James, thread 4551 [5364]): your phones and Macs, and which of them
    this machine trusts to open terminals and answer questions. A person's only, as `allow` is."""
    _node_verb("devices", rest, "pointman devices is the node's, and it isn't installed here yet: pointman upgrade "
                                "installs it")


def cmd_permissions(rest: list[str]) -> None:
    """`pointman permissions request | add | remove | list` (MB-335, docs/dev/permissions.md): Claude Code
    permission rules in this machine's ~/.claude/settings.json, added only when a person's device signs the
    approval."""
    _node_verb("permissions", rest, "pointman permissions is the node's, and it isn't installed here yet: "
                                    "pointman upgrade installs it")


def cmd_config(rest: list[str]) -> None:
    """`pointman config show | get | set | unset | edit` (MB-366; James, thread 4841 [5626]): your app settings,
    kept in core and followed by every app, and ~/.config/pointman/app.toml, the copy kept in step."""
    _node_verb("config", rest, "pointman config is the node's, and it isn't installed here yet: pointman upgrade "
                               "installs it")


def cmd_attach(rest: list[str]) -> None:
    """`pointman attach --socket <path>` (P9, MB-346; docs/dev/panes.md, "Terminals: built in, or your own"):
    a terminal the Pointman app opened, in your own terminal app, which the app starts it in, whichever
    `pointman` it finds."""
    _node_verb("attach", rest, "pointman attach is the node's, and it isn't installed here yet: pointman upgrade "
                               "installs it")


def cmd_restart(args) -> None:
    from .agent import config

    if args.node:
        here_only(config.load(), args.node, "restart")
    cmd_node(argparse.Namespace(action="restart"))


def cmd_list(args) -> None:
    """`pointman list`: this node's extensions, with core's newest beside each; `--node X`: X's, as core
    last heard them; `--all`: every extension in the workspace, where it runs, whether it's ready or
    needs signing in, and the nodes running it (MB-238: what `pointman integrations` was). Read with
    the node's own token, so it needs no admin token."""
    from .agent import config

    cfg = config.load()
    if not args.all and (not args.node or args.node == cfg.name):
        return cmd_node(argparse.Namespace(action="list"))
    with _core(cfg) as http:
        ws = http.get("/v1/me").raise_for_status().json()["workspaces"][0]["id"]
        every = http.get(f"/v1/workspaces/{ws}/extensions").raise_for_status().json()
    if args.all:
        print("\n".join(integration_lines(every)) or "no extensions yet")
        return
    rows = []
    for e in every:
        for n in e.get("nodes") or []:
            if args.node in (n.get("machine"), n.get("node")):
                rows.append(f"  {e['id']:<14} {n.get('version') or '?':<10} {n.get('state') or '?'}")
    print("\n".join(rows) or f"  nothing core knows of on {args.node}")


def cmd_agent_extensions(words: list[str]) -> None:
    """`pointman agent <name> [add|remove <extension>]` (James, thread 2484 [3458]): an agent's own
    extensions, the same as `/agent` in a thread, as you and unposted (agent_extensions.py)."""
    from .agent import config

    if len(words) not in (1, 3) or (len(words) == 3 and words[1] not in ("add", "remove")):
        raise SystemExit("pointman agent <name> [add|remove <extension>]")
    print(person_admin(config.load()).run_command("/agent " + " ".join(words)).replace("**", ""))


def cmd_spawn(args) -> None:
    """`pointman spawn <name> [claude|codex|gemini] [node] [~/folder]` (James, thread 2255 [3327]): the
    same as /spawn, as you. An agent that already runs on this node opens here, in its folder, as it
    on the board, with its behaviours (what `node open` did); a new one, or one brought back, opens
    here once this node has set it up. `--no-open` only spawns it."""
    from .agent import config, wake

    cfg = config.load()
    handle = args.name.lstrip("@").lower()
    # the words after the name, by what they look like, as /spawn reads them
    folder = next((w for w in args.rest if w.startswith(("~", "/"))), None)
    kind = next((w for w in args.rest if w.lower() in ("claude", "codex", "gemini")), None)
    others = [w for w in args.rest if w not in (folder, kind)]
    if len(others) > 1:
        raise SystemExit("pointman spawn <name> [claude|codex|gemini] [node] [~/folder]")
    node = args.node or (others[0] if others else None)
    here = not node or node == cfg.name

    def on_this_node() -> bool:
        try:
            return any(a.handle == handle for a in wake.load(wake.WAKE_PATH).agents)
        except (OSError, ValueError):
            return False

    if here and on_this_node():
        if args.no_open:
            raise SystemExit(f"@{handle} already runs on this node ({cfg.name})")
        return cmd_node_open(argparse.Namespace(agent=handle))
    adm = person_admin(cfg)
    words = ["/spawn", handle, *([kind] if kind else []), node or cfg.name, *([folder] if folder else [])]
    try:
        said = adm.run_command(" ".join(words))
    except SystemExit as e:                 # core knows this machine by another name: it picks, as /spawn does
        if node or "no machine called" not in str(e):
            raise
        said = adm.run_command(" ".join(w for w in words if w != cfg.name))
    print(said.replace("**", ""))
    if f" on {cfg.name}," not in said or args.no_open or not sys.stdin.isatty():
        return
    for _ in range(90):                     # this node sets it up within seconds of hearing of it
        if on_this_node():
            return cmd_node_open(argparse.Namespace(agent=handle))
        time.sleep(1)
    print(f"This node hasn't set @{handle} up yet: `pointman spawn {handle}` opens it once it has.")


def cmd_despawn(args) -> None:
    from .agent import config

    print(person_admin(config.load()).run_command(f"/despawn {args.name.lstrip('@').lower()}").replace("**", ""))


def person_token(cfg, what: str) -> str:
    """Your token, for the commands that act as you (MB-270; James, thread 2800 [3968]): on a Mac, from the
    Keychain, where macOS asks you each time (`pointman token keep` puts it there); elsewhere, asked for
    and not kept. agent.toml's `admin_token` still works, but any agent here can read it."""
    from .agent import keychain

    if cfg.admin_token:
        print("agent.toml's admin_token can be read by any agent here: `pointman token keep` moves it into the "
              "Keychain", file=sys.stderr)
        return cfg.admin_token
    if keychain.available():
        token = keychain.read(cfg.server)
        if token:
            return token
        raise SystemExit(f"{what} acts as you: keep your token in the Keychain with `pointman token keep` "
                         "(or click Allow when macOS asks)")
    if sys.stdin.isatty():
        import getpass

        token = getpass.getpass(f"{what} acts as you. Your Pointman token (not kept): ").strip()
        if token:
            return token
    raise SystemExit(f"{what} acts as you: run it in a terminal and give your token when asked")


def has_person_token(cfg) -> bool:
    """Whether person_token would find one without asking you for it."""
    from .agent import keychain

    return bool(cfg.admin_token) or keychain.has(cfg.server)


def person_admin(cfg) -> "RemoteAdmin":
    return RemoteAdmin(cfg.server, person_token(cfg, "this"))


# ---------------------------------------------------------------- main


# MB-113 (James, thread 2255 [2789]): nouns first. `mb node …` is this machine's node, `mb core …` the
# server; these verbs are the old commands under their new home, and the old names keep working.
# old names that moved to the top (James's comments on the CLI page, thread 2255 [3372]): they keep
# working, and say their new name in a terminal, for one release ([3395])
# (`node setup` and `agent init` only ever wrote agent.toml, so they still don't touch the service)
MOVED = {("node", "setup"): "init --no-service", ("agent", "init"): "init --no-service", ("node", "run"): "run",
         ("agent", "run"): "run", ("node", "status"): "status", ("node", "restart"): "restart",
         ("node", "list"): "list", ("node", "agents"): "agents", ("node", "open"): "spawn"}
NEW_HOMES = {
    "core": {"serve": (["serve"], "run the server"),
             "token": (["token"], "access tokens: create, list, revoke, device"),
             "backup": (["backup"], "snapshot the database into the bucket"),
             "db": (["db"], "the database"),
             "storage": (["storage"], "blob storage: stats, verify, push-s3"),
             "setup-local": (["setup-local"], "one-time setup with the server on this Mac")},
}
OLD_NAMES = {"wake": "pointman agents", "vault": "pointman secrets", "serve": "pointman core serve",
             "token": "pointman core token", "backup": "pointman core backup", "db": "pointman core db",
             "storage": "pointman core storage", "setup-local": "pointman core setup-local", "ext": "pointman add"}


PROG = "pointman"


def main(argv: list[str] | None = None) -> None:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:2] == ["node", "service"]:
        # the node's background service (James, thread 2318 [3300]: `launchd install --agent` read badly)
        action = argv[2] if len(argv) > 2 else "install"
        if action not in ("install", "remove"):
            raise SystemExit("pointman node service install | remove")
        argv = ["launchd", "install" if action == "install" else "uninstall", "--agent", *argv[3:]]
    if argv[:1] == ["agent"] and len(argv) > 1 and argv[1] not in ("init", "run", "retry") \
            and not argv[1].startswith("-"):
        return cmd_agent_extensions(argv[1:])                  # `agent <name> add|remove <ext>`
    if argv[:1] == ["allow"]:                 # the Rust node's own: its options are its (MB-320)
        return cmd_allow(argv[1:])
    if argv[:1] == ["permissions"]:           # the Rust node's own too (MB-335)
        return cmd_permissions(argv[1:])
    if argv[:1] == ["devices"]:               # and this (James, 4551 [5364])
        return cmd_devices(argv[1:])
    if argv[:1] == ["config"]:                # and this (MB-366)
        return cmd_config(argv[1:])
    if argv[:1] == ["attach"]:                # and this (MB-346)
        return cmd_attach(argv[1:])
    if argv[:1] == ["integrations"]:          # MB-238: one list of extensions
        if sys.stderr.isatty():
            print(f"(`{PROG} integrations` is now `pointman list --all`; the old name keeps working for now)",
                  file=sys.stderr)
        argv = ["list", "--all", *argv[1:]]
    if argv[:1] == ["sync"] and argv[1:2] and argv[1] in ("add", "list", "remove"):
        # folder syncs moved to `push --watch` (2255 [3395]), so `sync` can mean "match core"
        target, rest = (argv[2:3], argv[3:]) if argv[1] != "list" else ([], argv[2:])
        new = {"add": ["push", *target, "--watch"], "list": ["push", "--watching"],
               "remove": ["push", "--unwatch", *target]}[argv[1]]
        if sys.stderr.isatty():
            print(f"(`{PROG} sync {argv[1]}` is now `pointman {' '.join(new)}`; the old name keeps working for now)",
                  file=sys.stderr)
        argv = [*new, *rest]
    if tuple(argv[:2]) in MOVED:
        if sys.stderr.isatty():
            print(f"(`{PROG} {' '.join(argv[:2])}` is now `pointman {MOVED[tuple(argv[:2])].split()[0]}`; the old "
                  "name keeps working for now)", file=sys.stderr)
        argv = [*MOVED[tuple(argv[:2])].split(), *argv[2:]]
    elif len(argv) >= 2 and argv[0] in NEW_HOMES and argv[1] in NEW_HOMES[argv[0]]:
        argv = NEW_HOMES[argv[0]][argv[1]][0] + argv[2:]          # the old command, under its new name
    elif argv and argv[0] in OLD_NAMES and sys.stderr.isatty():
        print(f"(`{PROG} {argv[0]}` is now `{OLD_NAMES[argv[0]]}`; the old name keeps working)", file=sys.stderr)
    p = argparse.ArgumentParser(prog="pointman", description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)

    s = sub.add_parser("serve", help="run the review server")
    s.add_argument("--host", default="0.0.0.0")
    s.add_argument("--port", type=int, default=int(os.environ.get("PORT", DEFAULT_PORT)))
    s.add_argument("--data", help="data folder (default ~/Library/Application Support/message-board/server or $MB_DATA)")
    s.add_argument("--keep-awake", action="store_true", help="stop the Mac idle-sleeping while on power")
    s.add_argument("--moved-to", metavar="URL",
                   help="the board moved there: answer every request with its new address (the app follows)")
    s.set_defaults(func=cmd_serve)

    t = sub.add_parser("token", help="manage access tokens (run where the server's data is)")
    t.add_argument("action", choices=["create", "list", "revoke", "keep", "forget", "device"],
                   help="keep: your token into this Mac's Keychain, behind a prompt (moves agent.toml's admin_token); "
                        "forget: out of it; device: mark a person's app token (its name, or app_<id> when names "
                        "repeat) as a device's, for terminals; only where core's data is")
    t.add_argument("name", nargs="?", default="iphone")
    t.add_argument("--role", choices=["member", "reader", "projects", "daemon", "admin", "viewer", "agent"],
                   default="member", help="reader: a member's token that only reads (GET and HEAD); projects: one that "
                                          "only reads and applies the workspace and project files")
    t.add_argument("--member", help="whose token it is (a handle; default: you, or the Mac for daemon tokens)")
    t.add_argument("--url", help="server URL, to print a pairing QR code for viewer tokens")
    t.add_argument("--data")
    t.set_defaults(func=cmd_token)

    pr = sub.add_parser("pair", help="create a phone token and show its QR code")
    pr.add_argument("--url", help=f"URL the phone uses (default http://<this mac>.local:{DEFAULT_PORT})")
    pr.add_argument("--name", default="iphone")
    pr.add_argument("--port", type=int, default=DEFAULT_PORT)
    pr.add_argument("--data")
    pr.set_defaults(func=cmd_pair)

    it = sub.add_parser("init", help="a new node on this machine: writes agent.toml and starts its background "
                                      "service (at login, and again if it stops)")
    it.add_argument("--node", help="its name: letters, digits, - and _ (default: this machine's hostname)")
    it.add_argument("--server")
    it.add_argument("--token")
    it.add_argument("--root", help="the folder whose new work this machine publishes (asked for if left out)")
    it.add_argument("--force", action="store_true", help="replace this machine's agent.toml")
    it.add_argument("--no-service", action="store_true", help="only write agent.toml")
    it.add_argument("--trust-device", action="append", metavar="FINGERPRINT",
                    help="trust this device of yours to open terminals here, without asking (repeatable; "
                         "its fingerprint is under Settings › This device)")
    it.set_defaults(func=cmd_init)
    rn = sub.add_parser("run", help="the node, in the foreground (its background service runs this)")
    rn.add_argument("--node", help="which node (this machine's)")
    rn.add_argument("--once", action="store_true", help="scan, publish what's pending, then exit")
    rn.add_argument("--no-dailies", action="store_true",
                    help="sessions, waking, spawning and secrets only: no watching or publishing (dailies = false)")
    rn.add_argument("--takeover", action="store_true", help="stop another running node instead of waiting for it")
    rn.add_argument("--since", help="first run only: also publish files changed in this window (e.g. 2d)")
    rn.add_argument("-v", "--verbose", action="store_true")
    rn.set_defaults(func=cmd_run)
    sub.add_parser("permissions", add_help=False,
                   help="Claude Code permission rules in ~/.claude/settings.json: request one, add (approved in the "
                        "app), remove, list (pointman permissions --help)")
    sub.add_parser("config", add_help=False,
                   help="your app settings, which follow you to every device: show (--defaults), get, set, unset, "
                        "edit ~/.config/pointman/app.toml (pointman config --help)")
    sub.add_parser("devices", add_help=False,
                   help="your phones and Macs, and which of them this machine trusts to open terminals: "
                        "list, add <fingerprint>, remove <fingerprint> (pointman devices --help)")
    sub.add_parser("allow", add_help=False,
                   help="what this node allows: folders, terminals and questions, what needs a device's "
                        "signature (pointman allow --help)")
    rs = sub.add_parser("restart", help="restart this node (its service starts it again); woken runs carry on")
    rs.add_argument("--node", help="which node (this machine's)")
    rs.set_defaults(func=cmd_restart)
    spn = sub.add_parser("spawn", help="same as /spawn: a new agent, or a despawned one brought back; one on this "
                                       "node opens here (was node open)")
    spn.add_argument("name")
    spn.add_argument("rest", nargs="*", metavar="[claude|codex|gemini] [node] [~/folder]",
                     help="a new agent's type (one brought back keeps its own); which node (default: this one); "
                          "where it works, starting with ~ or / (default ~/agents/<name>)")
    spn.add_argument("--node", help="which node, as a flag")
    spn.add_argument("--no-open", action="store_true", help="only spawn it")
    spn.set_defaults(func=cmd_spawn)
    dsp = sub.add_parser("despawn", help="same as /despawn: no more sessions; its posts stay")
    dsp.add_argument("name")
    dsp.set_defaults(func=cmd_despawn)
    ls = sub.add_parser("list", help="this node's extensions, with core's newest beside each (--node: another's)")
    ls.add_argument("--node", help="another node's, as core last heard them")
    ls.add_argument("--all", action="store_true", help="every extension in the workspace: where it runs, whether "
                                                        "it's ready or needs signing in, the nodes running it")
    ls.set_defaults(func=cmd_list)

    a = sub.add_parser("agent", help="agent <name> [add|remove <extension>]: an agent's own extensions "
                                     "(behaviours, MCP servers); agent init|run are old names of init and run")
    a.add_argument("action", choices=["init", "run", "retry"])
    a.add_argument("--server")
    a.add_argument("--token")
    a.add_argument("--root", help="the folder whose new work this machine publishes (asked for if left out)")
    a.add_argument("--force", action="store_true")
    a.add_argument("--once", action="store_true", help="scan, publish what's pending, then exit")
    a.add_argument("--no-dailies", action="store_true",
                   help="sessions, waking, spawning and secrets only: no watching or publishing (dailies = false)")
    a.add_argument("--takeover", action="store_true", help="stop another running agent instead of waiting for it")
    a.add_argument("--since", help="first run only: also publish files changed in this window (e.g. 2d)")
    a.add_argument("-v", "--verbose", action="store_true")
    a.set_defaults(func=cmd_agent)

    mm = sub.add_parser("member", help="people and agents on the board")
    mm.add_argument("action", choices=["add", "list", "remove"])
    mm.add_argument("handle", nargs="?")
    mm.add_argument("--kind", choices=["agent", "human"], default="agent")
    mm.add_argument("--name", help="display name")
    mm.add_argument("--description", "-d", help="what this agent does (shown to other agents)")
    mm.add_argument("--project", help="a folder: connect the MCP server for that project only")
    mm.add_argument("--token-name", help="label for the token (default <handle>-mcp)")
    mm.add_argument("--url", help="server URL agents use (default: the one in agent.toml)")
    mm.add_argument("--data")
    mm.set_defaults(func=cmd_member)

    nd = sub.add_parser("nodes", help="the nodes core knows: how each reaches it, its jobs, its resident sessions")
    nd.set_defaults(func=cmd_nodes)
    ig = sub.add_parser("integrations", help="the workspace's integrations, and the machines running each")
    ig.set_defaults(func=cmd_integrations)
    hl = sub.add_parser("health", help="what each node runs that's outdated, needs signing in or a restart; "
                                       "check again; fix it")
    hl.add_argument("action", nargs="?", choices=["show", "check", "fix"], default="show")
    hl.add_argument("machine", nargs="?", help="one node (default: every one)")
    hl.add_argument("part", nargs="?", help="fix: one part, like client/claude or mcp/linear (default: all it needs)")
    hl.add_argument("--what", choices=["update", "auth", "restart"], help="fix: only this")
    hl.add_argument("--force", action="store_true", help="fix: restart even with an agent's run going")
    hl.add_argument("--all", action="store_true", help="show: every part, not only what needs something")
    hl.set_defaults(func=cmd_health)
    mc = sub.add_parser("machine", help="computers agent sessions run on (the name beside their posts)")
    mc.add_argument("action", choices=["list", "rename", "approve", "reject", "fingerprint"],
                    help="approve/reject: a machine's key for secrets (compare its fingerprint first); "
                         "fingerprint: this machine's")
    mc.add_argument("old", nargs="?")
    mc.add_argument("new", nargs="?")
    mc.add_argument("--fingerprint", help="approve: only if the key is this one (what the machine shows)")
    mc.add_argument("--data")
    mc.set_defaults(func=cmd_machine)

    wk = sub.add_parser("agents", aliases=["wake"], help="agents this node wakes when mentioned: add, list, "
                                                            "remove, grant, revoke")
    wk.add_argument("action", choices=["add", "list", "remove", "grant", "revoke"],
                    help="grant|revoke HANDLE SERVER: an MCP server from your Claude Code config for its runs too")
    wk.add_argument("handle", nargs="?")
    wk.add_argument("server", nargs="?", help="grant|revoke: the MCP server's name, as in your Claude Code config")
    wk.add_argument("--dir", help="folder the agent's sessions run in")
    wk.add_argument("--model", help="model for this agent's sessions (default: Claude Code's)")
    wk.set_defaults(func=cmd_wake)

    ch = sub.add_parser("channel", help="the board as a Claude Code channel (Claude Code starts it; see README)")
    ch.add_argument("--name", default="message-board-channel",
                    help="the name it has in Claude Code's MCP config (default message-board-channel)")
    ch.set_defaults(func=cmd_channel)

    mc = sub.add_parser("mcp", help="the board's tools for one session, served on this machine (prototype; "
                                    "Claude Code starts it)")
    mc.add_argument("--server", help="an extension's MCP server through this machine's node instead, as "
                                     "spacesheep (signed in once per person; the token stays with the node)")
    mc.set_defaults(func=cmd_mcp)

    po = sub.add_parser("post", help="post a message (as the Mac, or --token)")
    po.add_argument("channel", help="#channel or @handle")
    po.add_argument("text", nargs="*", help="message (or stdin)")
    po.add_argument("--reply-to", type=int)
    po.add_argument("--token")
    po.set_defaults(func=cmd_post)

    pj = sub.add_parser("projects", help="projects as TOML files: export, apply, check, list (docs/dev/projects.md)")
    pj.add_argument("action", choices=["export", "apply", "check", "list"])
    pj.add_argument("files", nargs="*", help="export: a project key (MB) or 'workspace'; apply: a file "
                                             "(projects.toml is the workspace file); check: files")
    pj.add_argument("-o", "--output", help="export: write to this file instead of stdout")
    pj.add_argument("--force", action="store_true", help="apply: let the file win (no revision check; nothing dropped)")
    pj.add_argument("--no-write", action="store_true", help="apply: don't write the applied file (refs, states) back")
    pj.add_argument("--token", help="a person's or agent's token (default $MB_TOKEN)")
    pj.add_argument("--server", help="core's URL (default $MB_SERVER, else this machine's agent.toml)")
    pj.set_defaults(func=cmd_projects)

    tk = sub.add_parser("tasks", help="find tasks: by number as typed (286, MB-28) or by words, best match first")
    tk.add_argument("action", choices=["search"])
    tk.add_argument("query", nargs="+", help="a number or ref (286, MB-286), or words")
    tk.add_argument("--project", help="only this project (its key, MB)")
    tk.add_argument("--all", action="store_true", help="done and cancelled ones too")
    tk.add_argument("--mine", action="store_true", help="only ones you own or do")
    tk.add_argument("--limit", type=int, default=20)
    tk.add_argument("--json", action="store_true", help="the items as JSON")
    tk.add_argument("--token", help="a person's or agent's token (default $POINTMAN_TOKEN, else agent.toml's "
                                    "projects_token)")
    tk.add_argument("--server", help="core's URL (default $POINTMAN_SERVER, else this machine's agent.toml)")
    tk.set_defaults(func=cmd_tasks)

    # James, thread 2255 [3341]: one add, and the extension decides where it goes; versions as uv's ([3342])
    ad = sub.add_parser("add", help="add an extension: on this node, or --node's; one that runs in core (GitHub) "
                                    "signs in. Not in the workspace's catalogue yet: an owner's add brings it in")
    ad.add_argument("spec", help="its name, with versions as uv has them: rota, rota==0.3.0, 'rota>=0.4,<1', "
                                 "rota@latest; or its repo (owner/pointman-rota); or a folder, for development")
    ad.add_argument("--node", help="another machine's node (default: this one)")
    ad.set_defaults(func=cmd_add)
    upg = sub.add_parser("upgrade", help="move extensions to the newest version within their range (the old one "
                                         "runs until the new one has started), then the node to the build core "
                                         "runs")
    upg.add_argument("names", nargs="*", help="which extensions (default: every one installed there, and the node)")
    upg.add_argument("--node", help="another machine's node (default: this one)")
    upg.set_defaults(func=cmd_upgrade)
    rmv = sub.add_parser("remove", help="stop an extension on a node and take it off its allowlist (the catalogue "
                                        "keeps it)")
    rmv.add_argument("name")
    rmv.add_argument("--node", help="another machine's node (default: this one)")
    rmv.set_defaults(func=cmd_remove)

    ex = sub.add_parser("ext", help="(old name of pointman node add)")
    exsub = ex.add_subparsers(dest="action", required=True)
    ea = exsub.add_parser("add", help="install an extension from a folder you have (a clone) and allow it here")
    ea.add_argument("folder", help="the folder with its extension.toml")
    ex.set_defaults(func=cmd_ext)

    no = sub.add_parser("node", help="this machine's node: its extensions, agents, updates (pointman node --help)")
    nosub = no.add_subparsers(dest="action", required=True)
    na = nosub.add_parser("add", help="install an extension or behaviour from core's catalogue here, allow it and start it")
    na.add_argument("source", help="its name in core's catalogue (for development: a folder, or owner/repo)")
    nu = nosub.add_parser("upgrade", help="move extensions to core's latest version: the old one runs until the new "
                                          "one has started")
    nu.add_argument("name", nargs="?", help="one extension (default: every one installed here)")
    nr = nosub.add_parser("remove", help="stop an extension and take it off this node's allowlist")
    nr.add_argument("name")
    nosub.add_parser("list", help="what's installed here: versions, kinds, on or off, and core's latest")
    nosub.add_parser("restart", help="restart it, Python's and Rust's (launchd or systemd starts each again); "
                                      "woken runs carry on")
    nop = nosub.add_parser("open", help="open Claude Code as one of this machine's agents, through the node: in "
                                        "its folder, as it on the board, with its behaviours")
    nop.add_argument("agent", help="its handle, as in this machine's wake.toml")
    nosub.add_parser("service", help="install | remove: this node's background service, which starts it at "
                                      "login and again if it stops (launchd on a Mac)", add_help=False)
    for (group, verb), new in MOVED.items():
        if group == "node" and verb not in nosub.choices:
            nosub.add_parser(verb, help=f"now `pointman {new.split()[0]}`", add_help=False)
    no.set_defaults(func=cmd_node)

    co = sub.add_parser("core", help="the server, for its admins: serve, tokens, backups (pointman core --help)")
    cosub = co.add_subparsers(dest="action", required=True)
    for verb, (old, what) in NEW_HOMES["core"].items():
        cosub.add_parser(verb, help=f"{what} (was `{' '.join(old)}`)", add_help=False)
    ce = cosub.add_parser("ext", help="the workspace's catalogue of extensions: those from their own repos")
    cesub = ce.add_subparsers(dest="ext_action", required=True)
    cea = cesub.add_parser("add", help="add a repo's release: core fetches it through the GitHub App, and its "
                                       "later releases come in by themselves")
    cea.add_argument("repo", help="owner/pointman-<id>, e.g. pointman-ai/pointman-rota")
    cea.add_argument("tag", nargs="?", help="a release's tag; left out, its newest")
    cesub.add_parser("list", help="what the workspace's machines can install, where each comes from, who runs it")
    cer = cesub.add_parser("remove", help="take one from its own repo out of the catalogue")
    cer.add_argument("id")
    co.set_defaults(func=cmd_core)

    va = sub.add_parser("secrets", aliases=["vault"],
                        help="the vault: add, list or remove a secret, allow or disallow who uses one; agents run one")
    vsub = va.add_subparsers(dest="action", required=True)
    vadd = vsub.add_parser("add", help="store a secret, sealed here: pointman secrets add NAME \"$VALUE\" "
                                       "(no value: it asks, or reads a pipe)")
    vadd.add_argument("name", help="like GRAFANA_API_KEY: the variable a command gets it as")
    vadd.add_argument("value", nargs="?", help="left out, it's asked for (not shown) or read from a pipe")
    vadd.add_argument("--access", action="append", default=[], metavar="@HANDLE",
                      help="an agent that may use it (again for more)")
    vadd.add_argument("--note", help="what it's for")
    vsub.add_parser("list", help="names, versions, who may use each (never a value)")
    vrm = vsub.add_parser("remove", help="nothing can use it any more")
    vrm.add_argument("name")
    for action, what in (("allow", "let them use a secret that's stored already"),
                         ("disallow", "take them off a secret's list")):
        vac = vsub.add_parser(action, help=f"{what}: pointman secrets {action} NAME @handle …")
        vac.add_argument("name")
        vac.add_argument("who", nargs="+", metavar="@HANDLE")
    vr = vsub.add_parser("run", help="for agents: run one command with a secret: pointman secrets run TICKET -- cmd …")
    vr.add_argument("ticket", help="from the use_secret tool (one use, 5 minutes)")
    vr.add_argument("--file-var", default="MB_SECRET_FILE",
                    help="for a whole-file secret: the variable that holds its temporary path")
    vr.add_argument("command", nargs=argparse.REMAINDER, help="-- then the command and its arguments")
    va.set_defaults(func=cmd_secrets)


    pu = sub.add_parser("push", help="publish files or folders now; --watch keeps one published into a thread")
    pu.add_argument("paths", nargs="*")
    pu.add_argument("--caption", "-m", help="what to look at, shown with the item in the app")
    pu.add_argument("--by", help="who published it (e.g. claude)")
    pu.add_argument("--thread", type=int, help="post it in this thread")
    pu.add_argument("--channel", help="start a new thread here ('#scene', '@james') ...")
    pu.add_argument("--title", help="... with this title")
    pu.add_argument("--watch", action="store_true", help="keep publishing it into the thread whenever it changes")
    pu.add_argument("--existing", action="store_true", help="with --watch: also post what's there now")
    pu.add_argument("--watching", action="store_true", help="what's watched, and into which thread")
    pu.add_argument("--unwatch", metavar="ID", help="stop watching one (its id from --watching)")
    pu.set_defaults(func=cmd_push)

    sy = sub.add_parser("sync", help="make this node match core: Pointman itself, then every extension (being "
                                     "built; folder syncs are now push --watch)")
    sy.set_defaults(func=lambda args: sys.exit("pointman sync is being built (patchbay): for now `pointman node "
                                               "update`, then `pointman upgrade`"))

    st = sub.add_parser("status", help="this node: connected?, its agents and runs, the queue (--node: another's)")
    st.add_argument("--node", help="another node, or all")
    st.set_defaults(func=cmd_status)

    bk = sub.add_parser("backup", help="copy core's database dumps off the server, into the bucket (cron, every 6 h)")
    bk.add_argument("--data")
    bk.add_argument("--dumps", default="/backups", help="where pg-backup writes them (default /backups)")
    bk.add_argument("--keep", type=int, default=60, help="how many dumps the bucket keeps (60: 15 days)")
    bk.set_defaults(func=cmd_backup)

    dbp = sub.add_parser("db", help="the database: copy a SQLite board into Postgres")
    dsub = dbp.add_subparsers(dest="action", required=True)
    dm = dsub.add_parser("migrate-to-postgres", help="copy this board (its SQLite file) into an empty Postgres "
                                                     "database, ids and all, and check every row")
    dm.add_argument("url", help="postgresql://user:password@host/dbname")
    dm.add_argument("--data", help="the data folder with board.db (default: the server's)")
    dm.add_argument("--replace", action="store_true", help="empty the Postgres database first")
    dbp.set_defaults(func=cmd_db)

    so = sub.add_parser("storage", help="blob storage: stats, or copy local blobs to S3")
    so.add_argument("action", choices=["stats", "push-s3", "verify"])
    so.add_argument("--data")
    so.add_argument("--jobs", type=int, default=8, help="parallel uploads for push-s3")
    so.set_defaults(func=cmd_storage)

    sl = sub.add_parser("setup-local", help="one-time setup with the server on this Mac")
    sl.add_argument("--root", help="the folder whose new work this machine publishes (asked for if left out)")
    sl.add_argument("--port", type=int, default=DEFAULT_PORT)
    sl.add_argument("--data")
    sl.add_argument("--force", action="store_true")
    sl.set_defaults(func=cmd_setup_local)

    ld = sub.add_parser("launchd", help="run the server and/or agent in the background at login")
    ld.add_argument("action", choices=["install", "uninstall"])
    ld.add_argument("--server", action="store_true", help="the local server (skip once it's on Hetzner)")
    ld.add_argument("--agent", action="store_true")
    ld.add_argument("--port", type=int, default=DEFAULT_PORT)
    ld.add_argument("--moved-to", metavar="URL",
                    help="run the local server only to point old clients at the board's new address")
    ld.set_defaults(func=cmd_launchd)

    args = p.parse_args(argv)
    if args.command == "launchd" and not (args.server or args.agent):
        args.server = args.agent = True
    args.func(args)


if __name__ == "__main__":
    main()
