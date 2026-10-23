"""Every board command, run as whoever sends it (James, thread 7431 [13755], [13773]: the CLI and slash commands
mirror each other). `pointman <command> …` and a private command in the apps' composer both come here as the
command's text; a command that's posted in a thread (/pin, /github watch, an extension's verb) runs as a post of it
would, through v1/conversations.py's `command`, in the thread the call names.

- **Who may:** the role the command's own route needs: /add as POST …/extensions/{ext}/install, /config as PUT
  /me/config. The owners' and admins' own (/member, /token, /machine, /pair) only from an app, as ever. A node never
  runs one (`actor`).
- **Under a card:** `pointman` acting as you calls this route inside an approval (approvals.py), whose card names the
  command (`Run /pin …`). Since this one route runs every command, such a call runs only the command its card names,
  as a route would bound it, and never one that makes a token or a pairing (/token, /member, /pair: approvals.NEVER).
- **The answer:** `reply`, markdown for whoever ran it only; `post` when it posted in the thread; `setup` for a spawn
  that waits on its setup card.
- **Secrets:** core never holds a value (vault.py). `/secrets add NAME pointman://secret/NAME` is what a client sends
  once it has sealed the value itself, and `pointman://secret/NAME` in a post is a pointer to it; any other value is
  refused (secret_access.py).
"""

from __future__ import annotations

import json
import re
import shlex
import sqlite3

import anyio
from fastapi import APIRouter, Depends, Request, Response

from .. import (admin_commands, agent_extensions, approvals, board, commands as table, db as core_db, ext_commands, ext_scope,
                github_watch, permissions as core_permissions, secret_access, spawning, terminals, themes as core_themes)
from . import config as v1_config, extensions, health as v1_health, items as v1_items, people, permissions
from . import project_files as v1_project_files
from . import secrets as v1_secrets, terminals as v1_terminals, themes as v1_themes, workflows as v1_workflows
from .common import ApiError, Workspace, conn, encode, iso, not_found, person, workspace
from . import conversations as v1_conv
from .conversations import _registry, actor, command, visible
from .models import (CommandArgOut, CommandOut, CommandResult, CommandRun, ConfigIn, ExtensionInstallIn,
                     ExtensionNodesIn, ExtensionSignInStart, HealthCheck, HealthFix, HealthFixItem, McpExtensionIn,
                     NewPermission, NewPost, ThemeIn, WorkflowTestIn)

router = APIRouter()


class Usage(ValueError):
    """A command written wrong: what it takes (400)."""


@router.get("/workspaces/{ws}/commands", response_model=list[CommandOut], tags=["conversations"])
def list_commands(request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    """What typing "/" in a composer offers: each command, its arguments, and the choices each has
    now (the machines, folders and agents there are). `private` ones are run (POST …/commands/run), never posted."""
    listed = table.listing(c, p.member_id, request.app.state.ctx, w.id)
    if admin_commands.may(w.role, p.kind):          # a workspace's owners and admins: the admin commands too
        listed += [agent_extensions.listing(c, _registry(request), w.id), *admin_commands.listing(c)]
    if w.role != "guest":                           # each extension's own (/rota usage), where it's installed
        listed = ext_commands.merged(listed, ext_commands.listing(_registry(request), c, w.id))
    return [CommandOut(name=cmd["name"], usage=cmd["usage"], summary=cmd["summary"], private=cmd.get("private", False),
                       extension=cmd.get("extension"), verbs=cmd.get("verbs"),
                       args=[CommandArgOut(**{k: v for k, v in a.items() if k in CommandArgOut.model_fields})
                             for a in cmd.get("args", [])])
            for cmd in listed]


@router.post("/workspaces/{ws}/commands/run", response_model=CommandResult, tags=["conversations"])
def run_command(body: CommandRun, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Any slash command, run as you: what `pointman <command>` and the apps' private commands send. One that acts
    in a thread (/pin, /unpin, /github, /secrets allow, an extension's verb, a /spawn's card) needs `thread`, and
    posts there as it would posted; the rest answer only you. Each needs the role its own route does; /member,
    /token, /machine and /pair are a workspace's owners' and admins', from an app, and their reply can hold a new
    token or a pairing link: show it to you, once. `/spawn` from a profile whose dependencies need setting up
    answers its setup card in `setup` (approvals.py)."""
    text = body.text.strip()
    name = text.split(maxsplit=1)[0][1:].lower() if text.startswith("/") else ""
    under_card(c, p, name)
    root = in_thread(c, w, p, body.thread) if body.thread is not None else None
    try:
        if name in admin_commands.NAMES:
            if p.token_kind != "app" or not admin_commands.may(w.role, p.kind):
                raise ApiError(403, "forbidden", "a workspace's owners and admins run these, from an app")
            return CommandResult(reply=admin_commands.run(c, p, w.id, text, request.app.state.ctx.base_url(request)))
        if name == "agent" and root is None:        # `pointman agent`: unposted
            with core_db.transaction(c):
                return CommandResult(reply=agent_extensions.change(c, _registry(request), p, w.id,
                                                                   *agent_extensions.parse(text)))
        if name in ("spawn", "despawn") and root is None:          # `pointman spawn|despawn`: the card in #general
            with core_db.transaction(c):
                reply, setup = spawning.from_terminal(c, p.member_id, text, request.app.state.ctx)
            return CommandResult(reply=reply, setup=setup)
        if name == "secrets":
            return secrets(request, c, w, p, text, root)
        if name in RUN:
            return CommandResult(reply=RUN[name](Call(request, c, w, p, root), words(text)[1:]))
        if name in table.BY_NAME or extension_verbs(request, c, w, name):
            return posted(request, c, w, p, text, root, name)
    except Usage as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    except PermissionError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except admin_commands.errors() as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    raise ApiError(400, "invalid_request", f"no command {'/' + name if name else 'there'}: one of "
                                           f"{', '.join('/' + c['name'] for c in table.COMMANDS)}, or an extension's")


def under_card(c: sqlite3.Connection, p, name: str) -> None:
    """A call inside an approval runs only the command its card names (`Run /pin …`, its summary as `pointman`
    makes it), and never one that makes a token or a pairing."""
    if not (p.name or "").startswith(approvals.TOKEN_PREFIX):
        return
    a = approvals.get(c, int(p.name.removeprefix(approvals.TOKEN_PREFIX)))
    named = ((a or {}).get("summary") or "").split()
    if table.BY_NAME.get(name, {}).get("app") or named[:1] != ["Run"] or named[1:2] != [f"/{name}"]:
        raise ApiError(403, "forbidden", f"this was approved as {(a or {}).get('summary')!r}: /{name or '…'} isn't "
                                         "what it named, so it needs a card of its own")


def in_thread(c: sqlite3.Connection, w: Workspace, p, thread) -> sqlite3.Row:
    """The thread a command runs in (thr_… or its number), as the caller sees it."""
    n = terminals.thread_number(thread)
    root = terminals.root_in(c, w.id, n) if n is not None else None
    if root is None:
        raise not_found("thread")
    visible(c, w, p, root["channel_id"])
    return root


def extension_verbs(request: Request, c: sqlite3.Connection, w: Workspace, name: str) -> bool:
    m = ext_commands.manifests(_registry(request), c, w.id).get(name)
    return m is not None and any(cmd.slash for cmd in m.commands)


def posted(request: Request, c: sqlite3.Connection, w: Workspace, p, text: str, root, name: str) -> CommandResult:
    """A command that posts in a thread, as posting it there would (conversations.command)."""
    if root is None:
        raise Usage(f"/{name} acts in a thread: say which (`thread`; `--thread N` on the CLI)")
    asked = github_watch.ask(c, text, thread_id=root["id"]) if github_watch.parse(text) is not None else None
    with core_db.transaction(c):
        mid = command(c, p, text, root["id"], root["channel_id"], asked, registry=_registry(request),
                      workspace_id=w.id, ctx=request.app.state.ctx)
    if mid is None:
        raise Usage(f"/{name} takes one of: {', '.join(table.BY_NAME.get(name, {}).get('verbs') or [])}")
    return CommandResult(reply=board.message(c, mid)["body"], post=encode("post", mid))


# ---------------------------------------------------------------- reading a command's words


class Call:
    """What a run command has: the request, the connection, the workspace, who's running it, and its thread."""

    def __init__(self, request: Request, c: sqlite3.Connection, w: Workspace, p, root) -> None:
        self.request, self.c, self.w, self.p, self.root = request, c, w, p, root

    @property
    def ctx(self):
        return self.request.app.state.ctx

    def wait(self, fn, *args):
        """An async route's function, run on the event loop and waited for (this route runs in a worker thread)."""
        return anyio.from_thread.run(fn, *args)


def words(text: str) -> list[str]:
    try:
        return shlex.split(text)
    except ValueError as e:
        raise Usage(f"couldn't read that: {e}") from None


def options(given: list[str], usage: str, values=(), switches=(), many=()) -> tuple[list[str], dict]:
    """The words that aren't options, and the options: `--x v` (or `--x=v`) for each of `values`, `--y` for each of
    `switches`, and those in `many` as lists, each time they're given."""
    pos, opts, i = [], {}, 0
    while i < len(given):
        w = given[i]
        if not w.startswith("--"):
            pos.append(w)
            i += 1
            continue
        key, eq, value = w[2:].partition("=")
        if key in switches and not eq:
            opts[key] = True
        elif key in values or key in many:
            if not eq:
                if i + 1 >= len(given):
                    raise Usage(f"--{key} takes a value: {usage}")
                i += 1
                value = given[i]
            if key in many:
                opts.setdefault(key, []).append(value)
            else:
                opts[key] = value
        else:
            raise Usage(f"--{key} isn't one of its options: {usage}")
        i += 1
    return pos, opts


def nodes_scope(opts: dict):
    """`--nodes a,b` as a scope: "all" (left out too) or the machines named."""
    named = opts.get("nodes")
    if named is None or named == ext_scope.ALL:
        return ext_scope.ALL
    names = [n.strip() for n in named.split(",") if n.strip()]
    if not names or ext_scope.ALL in names:
        raise Usage("--nodes: all, or nodes' names, a,b")
    return names


def hhmm(at: str | None) -> str:
    m = re.search(r"T(\d\d:\d\d)", at or "")
    return f"{m.group(1)} UTC" if m else "?"


def lines(rows: list[str], none: str) -> str:
    return "\n".join(rows) if rows else none


# ---------------------------------------------------------------- extensions: /add /remove /upgrade /list /sign-in /ext

REPO = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
SPEC = re.compile(r"^([a-z][a-z0-9_-]{0,63})(?:(==|@)([A-Za-z0-9.+_-]+)|([<>=!~][^@]*))?$")


def spec(given: str) -> tuple[str, str | None]:
    """`rota`, `rota==0.3.0`, `rota@0.3.0`, `rota@latest` or `'rota>=0.4,<1'`: its id, and the range to keep to
    (None: what it kept to before; "": any, the newest), as `pointman add` reads it."""
    m = SPEC.match(given.strip())
    if m is None:
        raise Usage(f"{given!r}: an extension's id, with a version as uv has it (rota==0.3.0, 'rota>=0.4,<1', "
                    "rota@latest)")
    ext, op, version, rng = m.groups()
    if version == "latest":
        return ext, ""
    return ext, f"=={version}" if version else rng.replace(" ", "") if rng else None


def person_or_agent(p) -> None:
    """/add and /remove of a catalogue extension are an app's, or an agent's own (MB-586); the rest need an app."""
    if p.kind != "agent":
        person(p)


def jobs_line(jobs, doing: str) -> list[str]:
    return [f"- {j.machine}: {doing} ({j.job})" for j in jobs]


MCP_USAGE = "/add <name> --url <url> [--oauth] [--header K=secret:NAME] · /add <name> --command <program> [--env " \
            "K=secret:NAME] [--args …]"


def add(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["add"]["usage"]
    program_args = given[given.index("--args") + 1:] if "--args" in given else None
    given = given[:given.index("--args")] if "--args" in given else given
    pos, opts = options(given, usage, values=("nodes", "url", "command"), switches=("oauth", "no-oauth"),
                        many=("header", "env"))
    if len(pos) != 1:
        raise Usage(f"usage: {usage}")
    if opts.keys() & {"url", "command", "oauth", "no-oauth", "header", "env"} or program_args is not None:
        return add_mcp(x, pos[0], opts, program_args)
    person_or_agent(x.p)
    registry = _registry(x.request)
    added = ""
    if REPO.match(pos[0]):              # its repo, as the marketplace's install line names it
        got = extensions.add_to_catalogue(extensions.ReleaseIn(repo=pos[0]), x.request, x.w, x.p, x.c)
        (ext, want), added = (got.id, None), f"Brought {got.name} {got.version} into the workspace's catalogue.\n"
    else:
        ext, want = spec(pos[0])
    if ext in (getattr(registry, "services", None) or {}):
        # one that runs in core (GitHub): adding it is signing it in, as the CLI's
        return sign_in(x, [ext, *(["--nodes", opts["nodes"]] if "nodes" in opts else [])])
    if ext not in ext_commands.manifests(registry, x.c, x.w.id):
        got = extensions.add_to_catalogue(extensions.ReleaseIn(repo=ext), x.request, x.w, x.p, x.c)
        added = f"Brought {got.name} {got.version} into the workspace's catalogue.\n"
    m = extensions._packaged(x.request, x.c, x.w, x.p, ext)
    out = extensions.install_extension(ext, ExtensionInstallIn(nodes=nodes_scope(opts), want=want), x.request, x.w,
                                       x.p, x.c)
    said = [f"{added}Adding **{m.extension.name}** {m.extension.version}"
            + (f" (kept to {want})" if want else "")
            + (" on every node, and on any that joins later." if out.scope == ext_scope.ALL
               else f" on {', '.join(out.scope)}.")]
    said += jobs_line(out.jobs, "installing")
    if not out.jobs:
        said.append("No node is there now: each gets it when it connects.")
    for n in out.needs:
        state = n.get("state") if isinstance(n, dict) else None
        if n.get("error"):
            said.append(f"- {n['id']}, which it needs: {n['error']}")
        elif n.get("jobs"):
            said.append(f"- Also added: {n['id']}, which it needs")
        elif state and state != "ok" and not n.get("required"):
            said.append(f"- Optional, not installed: {n['id']} (`/add {n['id']}`)")
    return "\n".join(said)


def add_mcp(x: Call, name: str, opts: dict, program_args: list[str] | None) -> str:
    """An MCP server, added or changed as `pointman add NAME --url …` does: each option given replaces what it had
    (`--header K=` drops one), the rest as it was, its grants kept."""
    from .. import mcp_servers

    before = next((s for s in mcp_servers.listing(x.c, x.w.id) if s["name"] == name), None) or {}
    headers, env = dict(before.get("headers") or {}), dict(before.get("env") or {})
    for kind, into in (("header", headers), ("env", env)):
        for kv in opts.get(kind, []):
            k, eq, v = kv.partition("=")
            if not eq or not k:
                raise Usage(f"--{kind} K=secret:NAME (K= drops it)")
            if v and not v.startswith("secret:"):
                # a value typed where its secret's name goes: refused before anything's kept, and never repeated
                raise Usage(f"--{kind} {k}: a vault secret, secret:NAME (store its value with `/secrets add`), never "
                            "a value")
            into.pop(k, None) if not v else into.__setitem__(k, v)
    url = opts.get("url", before.get("url"))
    program = opts.get("command", before.get("command"))
    oauth = False if opts.get("no-oauth") else bool(opts.get("oauth") or before.get("auth") == "oauth")
    shape = McpExtensionIn(kind="mcp", url=url if not opts.get("command") else None,
                           command=program if not opts.get("url") else None,
                           args=program_args if program_args is not None else before.get("args") or None,
                           oauth=oauth, headers=headers or None, env=env or None,
                           nodes=nodes_scope(opts) if "nodes" in opts else before.get("nodes") or ext_scope.ALL)
    s = extensions.put_mcp_server(name, shape, x.request, x.w, x.p, x.c)
    where = "every node" if s.scope == ext_scope.ALL else ", ".join(s.scope)
    out = f"{'Changed' if before else 'Added'} the MCP server **{name}** ({s.url or ' '.join([s.command or '', *s.args])}, " \
          f"on {where}), for {', '.join('@' + a for a in s.agents) or 'no agents yet: `/agent <name> add ' + name + '`'}."
    if s.oauth and not s.signed_in:
        out += f"\n\nSign in to it once, for every node: `/sign-in {name}`."
    return out


def remove(x: Call, given: list[str]) -> str:
    from .. import mcp_servers

    pos, opts = options(given, table.BY_NAME["remove"]["usage"], values=("nodes",))
    if len(pos) != 1:
        raise Usage(f"usage: {table.BY_NAME['remove']['usage']}")
    name = pos[0]
    if any(s["name"] == name for s in mcp_servers.listing(x.c, x.w.id)):
        if "nodes" in opts:
            raise Usage(f"an MCP server goes from every node. To narrow where it runs: /add {name} --nodes a,b")
        extensions.remove_extension(name, x.request, x.w, x.p, x.c)
        return f"Removed the MCP server **{name}**: the agents it was for restart without it when each is next idle. " \
               "Its secrets stay in the vault."
    person_or_agent(x.p)
    out = extensions.uninstall_extension(name, ExtensionNodesIn(nodes=nodes_scope(opts)), x.request, x.w, x.p, x.c)
    said = [f"Removing **{name}** from " + ("every node" if "nodes" not in opts else ", ".join(nodes_scope(opts)))
            + ". The catalogue keeps it, so adding it back is quick."]
    return "\n".join(said + jobs_line(out.jobs, "removing"))


def picked(x: Call, opts: dict) -> list[str]:
    """The nodes `--nodes` picks: every one there now, unless it names some (each a node of the workspace's)."""
    scope = nodes_scope(opts)
    if scope == ext_scope.ALL:
        return sorted(extensions.online_machines(x.request, x.c, x.w))
    return extensions._named(x.request, x.c, x.w, scope)


def upgrade(x: Call, given: list[str]) -> str:
    """Each node's extensions moved to the newest in their range (an install job each, as `pointman upgrade --nodes`
    sends), then each node to core's build when it's behind (a health.fix update)."""
    person(x.p)
    pos, opts = options(given, table.BY_NAME["upgrade"]["usage"], values=("nodes",))
    for n in pos:
        if spec(n)[1] is not None:
            raise Usage(f"/upgrade takes names. A range is set with add: /add {n}")
    listed = extensions.workspace_extensions(x.request, x.c, x.w, x.p)
    said = []
    for machine in picked(x, opts):
        names = pos or sorted(e.id for e in listed if e.kind != "mcp" and e.runs_in != "core"
                              and any(n.machine == machine for n in e.nodes))
        for name in names:
            out = extensions.install_extension(name, ExtensionInstallIn(nodes=[machine]), x.request, x.w, x.p, x.c)
            said += jobs_line(out.jobs, f"upgrading {name}")
        if pos:
            continue
        health = v1_health.health(x.request, machine, True, x.w, x.p, x.c)
        part = next((pt for n in health for pt in n.parts if pt.id == "node"), None)
        if part is None:
            said.append(f"- {machine}: its node hasn't reported its health, so it isn't updated from here")
        elif "update" in part.needs:
            jobs = v1_health.health_fix(HealthFix(items=[HealthFixItem(machine=machine, part="node", action="update")]),
                                        x.request, x.w, x.p, x.c)
            said += [f"- {machine}: updating its node {(part.version or '?')[:7]} → {(part.latest or '?')[:7]} "
                     f"({j.job})" for j in jobs]
        else:
            said.append(f"- {machine}: its node is up to date")
    return lines(said, "No node is there now to upgrade.")


def listing(x: Call, given: list[str]) -> str:
    _, opts = options(given, table.BY_NAME["list"]["usage"], values=("nodes",))
    only = None if "nodes" not in opts else set(picked(x, opts))
    rows = []
    for e in extensions.workspace_extensions(x.request, x.c, x.w, x.p):
        on = [n for n in e.nodes if only is None or n.machine in only]
        if only is not None and not on:
            continue
        rows.append(f"- **{e.name}** · {e.kind} · {e.state.replace('_', ' ')}")
        if e.kind == "mcp":
            where = "all nodes" if e.scope == ext_scope.ALL else ", ".join(e.scope)
            rows.append(f"  {e.url or ' '.join([e.command or '', *(e.args or [])])}, on {where}, for "
                        f"{', '.join('@' + a for a in e.agents) or 'no agents yet'}")
        rows += [f"  on {n.machine}: {n.state or 'installed'}" + (f" ({n.version})" if n.version else "")
                 for n in on]
    return lines(rows, "Nothing yet: `/add <extension>`.")


def sign_in(x: Call, given: list[str]) -> str:
    pos, opts = options(given, table.BY_NAME["sign-in"]["usage"], values=("nodes",))
    if len(pos) != 1:
        raise Usage(f"usage: {table.BY_NAME['sign-in']['usage']}")
    out = x.wait(extensions.start_sign_in, pos[0], ExtensionSignInStart(nodes=nodes_scope(opts)), x.request, x.w, x.p)
    if out.state == "failed":
        raise Usage(f"{pos[0]}: {out.error}")
    if out.url:
        return f"Open this to sign in to **{pos[0]}** (on any device): {out.url}"
    return f"The link for **{pos[0]}** is still being made ({out.job}): run `/sign-in {pos[0]}` again in a moment."


def ext(x: Call, given: list[str]) -> str:
    if given[:1] == ["list"] and len(given) == 1:
        rows = []
        for e in extensions.workspace_extensions(x.request, x.c, x.w, x.p):
            src = e.source or {}
            where = f"{src.get('repo')} {src.get('tag')} ({str(src.get('commit') or '')[:7]})" if src else "core"
            on = [n.machine or "?" for n in e.nodes]
            rows.append(f"- **{e.id}** {e.version} · {where}" + (f" · on {', '.join(on)}" if on else ""))
        return lines(rows, "Nothing yet.")
    if given[:1] == ["remove"] and len(given) == 2:
        person(x.p)
        got = extensions.remove_extension(given[1], x.request, x.w, x.p, x.c)
        if isinstance(got, Response):
            return f"Removed the MCP server **{given[1]}**."
        return f"{got['removed']} is out of the catalogue ({got['versions']} version(s)); machines keep what they have."
    raise Usage(f"usage: {table.BY_NAME['ext']['usage']}")


# ---------------------------------------------------------------- the vault: /secrets


def secrets(request: Request, c: sqlite3.Connection, w: Workspace, p, text: str, root) -> CommandResult:
    """/secrets: allow, disallow, a sealed add and get post in a thread when there is one (secret_access.run), and the
    rest answer you; get only goes in one. A value is never taken (secret_access.parse refuses it)."""
    action, name, rest = secret_access.parse(text)
    if action in ("allow", "disallow", "add", "get") and root is not None:
        return posted(request, c, w, p, text, root, "secrets")
    if action == "get":
        raise Usage(secret_access.IN_A_THREAD)
    if action == "list":
        rows = [f"- **{s.name}** v{s.version or '?'} · for {', '.join('@' + a for a in s.access) or 'nobody'}"
                + (f" · on {', '.join(s.machines)}" if s.machines else "") + (" · expired" if s.expired else "")
                for s in v1_secrets.list_secrets(w, p, c)]
        return CommandResult(reply=lines(rows, "The vault is empty: `pointman secrets add NAME`, or the apps' form."))
    if action == "remove":
        saved = v1_secrets.revoke_secret(name, w, p, c)
        return CommandResult(reply=f"Revoked **{name}**: nothing can use it any more."
                             + (f" It was saved as files at: {', '.join(saved)}." if saved else ""))
    if action == "add":
        with core_db.transaction(c):
            s = secret_access.pointed(c, w.id, name, p.member_id)
        return CommandResult(reply=f"**{name}** v{s['version']} is in the vault: `pointman://secret/{name}`.")
    for h in rest:
        (v1_secrets.give_access if action == "allow" else v1_secrets.remove_access)(name, h, w, p, c)
    who = ", ".join(f"@{h}" for h in rest)
    return CommandResult(reply=f"{who} may use **{name}** now." if action == "allow" else
                         f"{who} can't use **{name}** any more.")


# ---------------------------------------------------------------- /permissions /config /themes


LISTS = {"allow": "permissions.allow", "ask": "permissions.ask", "deny": "permissions.deny",
         "autoMode.allow": "autoMode.allow", "autoMode.environment": "autoMode.environment"}


def permission_rules(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["permissions"]["usage"]
    pos, opts = options(given, usage, values=("machine", "why"))
    me = board.member(x.c, x.p.member_id)
    machine = opts.get("machine") or (core_permissions.machine_of(me) if me["kind"] == "agent" else None)
    if pos[:1] == ["list"] and len(pos) == 1:
        if not machine:
            raise Usage("which machine's? /permissions list --machine <machine>")
        got = x.wait(permissions.list_permissions, machine, x.request, x.w, x.p)
        rows = [f"**{got.machine}** ({got.file})"]
        for name, rules in got.lists.items():
            rows.append(f"- {name}: " + (", ".join(f"`{r}`" for r in rules) if rules else "none"))
        return "\n".join(rows)
    if pos[:1] == ["request"] and len(pos) == 3:
        if pos[1] not in LISTS and pos[1] not in LISTS.values():
            raise Usage(f"which list: {', '.join(LISTS)}")
        if not opts.get("why"):
            raise Usage("--why: what it's for, in a line")
        if x.root is None:
            raise Usage("/permissions request puts a card in a thread: say which (`thread`; `--thread N` on the CLI)")
        got = permissions.request_permission(NewPermission(rule=pos[2], list=LISTS.get(pos[1], pos[1]), why=opts["why"],
                                                           thread=x.root["id"], machine=machine), Response(),
                                             x.w, x.p, x.c)
        return f"Asked for `{got.rule}` in {got.machine}'s {got.list} ({got.id}): a card in the thread for a person " \
               "to approve. Nothing changes until one does."
    raise Usage(f"usage: {usage}")


def scalar(value: str):
    """A setting's value as typed: true/false, a number, or words (the apps check it against what each takes)."""
    low = value.lower()
    if low in ("true", "false"):
        return low == "true"
    try:
        return int(value)
    except ValueError:
        pass
    try:
        return float(value)
    except ValueError:
        return value


def shown(value) -> str:
    return json.dumps(value, ensure_ascii=False)


def config(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["config"]["usage"]
    pos, opts = options(given, usage, values=("on",))
    person(x.p)
    on = opts.get("on")
    got = v1_config.get_config(x.p, x.c, on, False)
    verb, rest = (pos[0], pos[1:]) if pos else ("list", [])
    if verb == "list" and len(rest) <= 1:
        keys = [k for k in sorted(got.values) if not rest or k == rest[0] or k.startswith(rest[0] + ".")]
        return lines([f"- `{k}` = `{shown(got.values[k])}`" + (f" ({got.from_[k]})" if k in got.from_ else "")
                      for k in keys], "Nothing set" + (f" under {rest[0]}" if rest else "")
                     + ": every setting is at its default.")
    if verb == "get" and len(rest) == 1:
        if rest[0] not in got.values:
            return f"`{rest[0]}` isn't set" + (f" on {on}" if on else "") + ": it's at its default."
        return f"`{rest[0]}` = `{shown(got.values[rest[0]])}` ({got.from_.get(rest[0], 'app.toml')})"
    if verb in ("set", "unset") and len(rest) == (2 if verb == "set" else 1):
        value = scalar(" ".join(rest[1:])) if verb == "set" else None
        x.wait(v1_config.put_config, ConfigIn(version=got.version, values={rest[0]: value}, on=on), x.request, x.p,
               x.c)
        where = f" on {on}" if on else ""
        return f"`{rest[0]}` = `{shown(value)}`{where}." if verb == "set" else \
            f"`{rest[0]}` is back to " + (f"what's under {on}." if on else "its default.")
    raise Usage(f"usage: {usage}")


THEME_ID = re.compile(r"^[a-z][a-z0-9-]{1,31}$")


def renamed(text: str, theme_id: str) -> str:
    """A theme's file with its [theme] id and name changed, the rest as it was (as `pointman themes new` does)."""
    words_ = theme_id.replace("-", " ")
    name = (words_[:1].upper() + words_[1:])[:24].rstrip()
    out, section = [], ""
    for line in text.splitlines(keepends=True):
        head = re.match(r"\s*\[([^\]]+)\]", line)
        if head:
            section = head.group(1).strip()
        elif section == "theme":
            line = re.sub(r'^(\s*id\s*=\s*)"[^"]*"', lambda m: f'{m.group(1)}"{theme_id}"', line)
            line = re.sub(r'^(\s*name\s*=\s*)"[^"]*"', lambda m: f'{m.group(1)}"{name}"', line)
        out.append(line)
    return "".join(out)


def theme_files(x: Call) -> tuple[dict[str, str], dict]:
    where = core_themes.folder()
    builtin = {i: (where / f"{i}.toml").read_text() for i in sorted(core_themes.builtin_ids())} if where else {}
    return builtin, v1_themes.get_themes(x.p, x.c)


def themes(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["themes"]["usage"]
    pos, opts = options(given, usage, values=("from",), switches=("force",))
    person(x.p)
    builtin, yours = theme_files(x)
    mine = {t.id: t.toml for t in yours.themes}
    if pos == ["list"]:
        rows = [f"- {i} (built in)" for i in builtin]
        rows += [f"- {i} (yours)" + (f": {core_themes.check_theme(i, t)[0].message}"
                                     if core_themes.check_theme(i, t) else "") for i, t in mine.items()]
        return lines(rows, "No themes here.")
    if pos[:1] == ["new"] and len(pos) == 2:
        theme_id = pos[1]
        if not THEME_ID.match(theme_id):
            raise Usage(f"'{theme_id}' isn't an id: a-z, 0-9 and -, 2 to 32, starting with a letter")
        if theme_id in builtin:
            raise Usage(f"{theme_id} is a built-in theme's id: yours need their own, like `/themes new my-{theme_id} "
                        f"--from {theme_id}`")
        if theme_id in mine and not opts.get("force"):
            raise Usage(f"you have a theme called {theme_id} already (--force replaces it)")
        source = (opts.get("from") or next(iter(builtin), "")).removesuffix(".toml")
        text = builtin.get(source) or mine.get(source)
        if text is None:
            raise Usage(f"no theme called {source}: `/themes list` lists them")
        x.wait(v1_themes.put_theme, theme_id, ThemeIn(version=yours.version, toml=renamed(text, theme_id)), x.request,
               x.p, x.c)
        return f"Made **{theme_id}** from {source}: it's in Settings › Theme on your devices, and in " \
               "~/.config/pointman/themes/ on your machines, to edit."
    raise Usage(f"usage: {usage}")


# ---------------------------------------------------------------- /health /nodes /status /devices


def health(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["health"]["usage"]
    pos, opts = options(given, usage, values=("what",), switches=("force", "all"))
    action = pos.pop(0) if pos and pos[0] in ("show", "check", "fix") else "show"
    machine = pos.pop(0) if pos else None
    part = pos.pop(0) if pos and action == "fix" else None
    if pos:
        raise Usage(f"usage: {usage}")
    if action == "check":
        jobs = v1_health.health_check(HealthCheck(machine=machine), x.w, x.p, x.c)
        return lines([f"- {j.machine}: checking again ({j.job})" for j in jobs], "No node has reported to check.") + \
            "\n\nEach reports within a minute: `/health` then."
    nodes = v1_health.health(x.request, machine, bool(opts.get("all")) or action == "fix", x.w, x.p, x.c)
    if action == "show":
        rows = []
        for n in nodes:
            rows.append(f"**{n.machine}** (reported {hhmm(n.reported_at)}{', stale' if n.stale else ''}): {n.summary}")
            rows += [f"- {pt.id}: {pt.version or ''}" + (f" → {pt.latest}" if pt.latest else "")
                     + (f" · needs {', '.join(pt.needs)}" if pt.needs else "") + (f" ({pt.why})" if pt.why else "")
                     for pt in n.parts if opts.get("all") or pt.needs or pt.state == "failing"]
        return lines(rows, "Every node is up to date, signed in and running." if not machine else
                     f"{machine} hasn't reported its health.")
    if opts.get("what") not in (None, "update", "auth", "restart"):
        raise Usage("--what: update, auth or restart")
    items = [HealthFixItem(machine=n.machine, part=pt.id, action=need, force=bool(opts.get("force")))
             for n in nodes for pt in n.parts if part in (None, pt.id)
             for need in pt.needs if opts.get("what") in (None, need)]
    if not items:
        return "Nothing to fix" + (f" on {machine}" if machine else "") + "."
    jobs = v1_health.health_fix(HealthFix(items=items), x.request, x.w, x.p, x.c)
    return "\n".join(f"- {j.machine}: {j.action} {j.part} ({j.job})" for j in jobs)


def node_lines(n) -> list[str]:
    state = "online" if n.online else f"last seen {hhmm(n.last_seen_at)}"
    rows = [f"- **{n.name}** on {n.machine or '?'} · {n.via} · {n.version or '?'} · {state}"]
    if n.kinds:
        rows.append(f"  takes {', '.join(n.kinds)}")
    if n.sessions:
        rows.append("  sessions: " + ", ".join(f"{s.handle} ({s.state})" for s in n.sessions))
    return rows


def nodes(x: Call, given: list[str]) -> str:
    if given:
        raise Usage("usage: /nodes")
    return lines([r for n in people.nodes_out(x.c, x.ctx, x.w.id) for r in node_lines(n)], "No nodes yet.")


def status(x: Call, given: list[str]) -> str:
    pos, opts = options(given, table.BY_NAME["status"]["usage"], values=("nodes",))
    if pos:
        raise Usage(f"usage: {table.BY_NAME['status']['usage']}")
    scope = nodes_scope(opts)
    out = people.nodes_out(x.c, x.ctx, x.w.id)
    known = {n.machine for n in out}
    rows = [f"- {m}: core doesn't know a node there" for m in ([] if scope == ext_scope.ALL else scope)
            if m not in known]
    for n in out:
        if scope != ext_scope.ALL and n.machine not in scope:
            continue
        rows += node_lines(n)
        open_ = x.c.execute("SELECT COUNT(*) FROM requests WHERE workspace_id = ? AND machine = ? AND status IN "
                            "('queued', 'running')", (x.w.id, n.machine)).fetchone()[0]
        rows.append(f"  {open_} job(s) open")
    return lines(rows, "No nodes yet.")


def devices(x: Call, given: list[str]) -> str:
    if given not in ([], ["list"]):
        raise Usage("usage: /devices [list] (adding and removing one is `pointman devices add|remove`, on a machine)")
    person(x.p)
    rows = []
    for d in v1_terminals.list_devices(x.p, x.c):
        state = {"root": f"in (pinned on {', '.join(d.roots_on) or 'a machine'})", "joined": "in",
                 "waiting": "waiting"}[d.state]
        rows.append(f"- **{d.name}** · {d.kind} · {state} · {d.fingerprint}" + (" · this one" if d.current else ""))
    return lines(rows, "No devices yet.")


# ---------------------------------------------------------------- /tasks /projects


def tasks(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["tasks"]["usage"]
    pos, opts = options(given, usage, values=("project", "limit"), switches=("all", "mine"))
    if pos[:1] != ["search"] or len(pos) < 2:
        raise Usage(f"usage: {usage}")
    try:
        limit = int(opts.get("limit", 20))
    except ValueError:
        raise Usage("--limit: a number") from None
    page = v1_items.list_items(project=(opts.get("project") or "").upper() or None, level=None, kind=None,
                               category=None, owner=None, doer=None, sprint=None, milestone=None, parent=None,
                               ready=None, mine=bool(opts.get("mine")), open=not opts.get("all"),
                               q=" ".join(pos[1:]), closed_since=None, after=None, limit=max(1, min(limit, 500)),
                               w=x.w, p=x.p, c=x.c)
    rows = [f"- {it.ref or it.id} · {it.state} · {'@' + it.owner if getattr(it, 'owner', None) else '-'} · {it.title}"
            for it in page.items]
    return lines(rows, "No tasks match" + ("." if opts.get("all") else " (--all looks in done ones too)."))


def projects(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["projects"]["usage"]
    if len(given) == 2 and given[0] in ("archive", "restore"):
        verb, key = given[0], given[1].upper()
        fn = v1_project_files.archive_project if verb == "archive" else v1_project_files.restore_project
        out = fn(key, x.w, x.p, x.c)
        return (f"Archived **{out.key}**: it's out of the project lists, task search and auto mode, and still opens "
                f"by its key. `/projects restore {out.key}` brings it back." if verb == "archive" else
                f"Restored **{out.key}**: it's back in the project lists, task search and auto mode.")
    if given != ["list"]:
        raise Usage(f"usage: {usage} (export, apply and check read files: `pointman projects …`)")
    page = v1_items.list_items(project=None, level="project", kind=None, category=None, owner=None, doer=None,
                               sprint=None, milestone=None, parent=None, ready=None, mine=False, open=False, q=None,
                               closed_since=None, after=None, limit=500, w=x.w, p=x.p, c=x.c)
    return lines([f"- {it.ref} · {it.state} · {it.title}" for it in page.items], "No projects yet.")


# ---------------------------------------------------------------- /posts (TYPES-4)


def posts(x: Call, given: list[str]) -> str:
    """/posts create, list, get and delete: posts_service.proto's PostService, each as its route gives it to the caller.
    create's words after the verb are its blocks, one text block each; the thread is the one it's run in unless
    --thread names another. Deleting is a person's, as the route has it."""
    usage = table.BY_NAME["posts"]["usage"]
    verb, rest = (given[0], given[1:]) if given else ("", [])
    if verb in ("create", "list"):
        pos, opts = options(rest, usage, values=("thread", "reply-to"))
        thread = opts.get("thread") or (encode("thread", x.root["id"]) if x.root else None)
        if thread is None:
            raise Usage(f"/posts {verb} needs a thread: run it in one, or give --thread")
        if verb == "create":
            if not pos:
                raise Usage("/posts create needs its blocks: the words to post")
            body = NewPost(text="\n\n".join(pos), reply_to=opts.get("reply-to"))
            out = v1_conv.reply(thread, body, x.request, None, w=x.w, p=x.p, c=x.c, x=x.ctx)
            return f"Posted {out['id'] if isinstance(out, dict) else out.id} in {thread}."   # (the route answers a dict)
        if pos or opts.get("reply-to"):
            raise Usage(f"usage: {usage}")
        page = v1_conv.list_posts(thread, None, 50, "newest", None, w=x.w, p=x.p, c=x.c, x=x.ctx)
        return lines([f"- {q.id} · @{q.author.handle} · {hhmm(q.created_at)} · {q.text[:80]}" for q in page.items],
                     "No posts yet.")
    if verb in ("get", "delete") and len(rest) == 1:
        if verb == "delete":
            v1_conv.delete_post(rest[0], w=x.w, p=x.p, c=x.c)
            return f"Deleted {rest[0]}."
        q = v1_conv.get_post(rest[0], w=x.w, p=x.p, c=x.c, x=x.ctx).post
        return f"{q.id} · @{q.author.handle} · {hhmm(q.created_at)}\n{q.text}"
    raise Usage(f"usage: {usage}")


# ---------------------------------------------------------------- /workflows (FLOW-5)


def workflows(x: Call, given: list[str]) -> str:
    """/workflows list, show, test (a dry run) and runs, each what its route gives the caller (docs/dev/workflows.md).
    `edit` edits a file, so it's `pointman workflows edit`'s alone."""
    usage = table.BY_NAME["workflows"]["usage"]
    verb, rest = (given[0], given[1:]) if given else ("", [])
    if verb == "list" and not rest:
        return lines([f"- **{f.name}** · {flow_state(f.on, f.revision, f.live_revision)} · {f.trigger or '?'} · "
                      + (f"last run {f.last_run} {hhmm(f.last_run_at)}" if f.last_run else "no runs yet")
                      for f in v1_workflows.list_workflows(w=x.w, p=x.p, c=x.c)], "No workflows yet.")
    if verb == "show" and len(rest) == 1:
        f = v1_workflows.get_workflow_file(rest[0], Response(), w=x.w, p=x.p, c=x.c)
        by = f" · saved by @{f.saved_by}" if f.saved_by else ""
        return (f"**{f.name}** · revision {f.revision}{by} · {flow_state(f.on, f.revision, f.live_revision)}\n"
                f"```toml\n{f.text.rstrip()}\n```")
    if verb == "test" and len(rest) == 1:
        out = v1_workflows.test_workflow(rest[0], WorkflowTestIn(), w=x.w, p=x.p, c=x.c)
        steps = [f"{i}. `{s['id']}` ({s['kind']}): {s['would']}" for i, s in enumerate(out["steps"], 1)]
        event = json.dumps(out["event"], ensure_ascii=False)
        return (f"Dry run of **{rest[0]}**, doing none of it, with this event:\n```json\n{event[:1500]}\n```\n"
                + lines(steps, "It has no steps."))
    if verb == "runs" and len(rest) in (1, 2):
        runs = v1_workflows.workflow_runs(rest[0], limit=50, w=x.w, p=x.p, c=x.c)
        if len(rest) == 1:
            return lines([f"- run {r.id} · {run_state(r)} · {hhmm(r.started_at)} · revision {r.revision}"
                          for r in runs], "No runs yet.")
        r = next((r for r in runs if str(r.id) == rest[1].removeprefix("#")), None)
        if r is None:
            raise Usage(f"{rest[0]} has no run {rest[1]} in its last 50")
        log = [f"{i}. `{e.get('id')}` ({e.get('kind')}) {hhmm(iso(e.get('at')))}: "
               + (f"failed: {e['error']}" if e.get("error") else e.get("did") or "done")
               for i, e in enumerate(r.log, 1)]
        return f"Run {r.id} of **{rest[0]}** · {run_state(r)} · revision {r.revision}\n" + lines(log, "No steps yet.")
    raise Usage(f"usage: {usage} (edit edits a file: `pointman workflows edit <name>`)")


def flow_state(on: bool, revision: int, live: int | None) -> str:
    """On, and which revision runs (a newer one beside it is an agent's draft), or off."""
    if not on:
        return "off"
    return "on" if live == revision else f"on, running revision {live}; revision {revision} is a draft"


def run_state(r) -> str:
    """Its state, with what it waits on or why it failed."""
    on = (r.waiting or {}).get("step") if r.state == "waiting" else None
    return r.state + (f" on `{on}`" if on else "") + (f": {r.error}" if r.error else "")


# each run command: (call, the words after its name) -> its reply
RUN = {"add": add, "remove": remove, "upgrade": upgrade, "list": listing, "sign-in": sign_in, "ext": ext,
       "permissions": permission_rules, "config": config, "themes": themes, "health": health, "nodes": nodes,
       "status": status, "devices": devices, "tasks": tasks, "projects": projects, "workflows": workflows,
       "posts": posts}
assert set(RUN) | {"secrets"} | set(admin_commands.NAMES) == {c["name"] for c in table.COMMANDS if c.get("private")}
