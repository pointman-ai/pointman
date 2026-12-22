"""Every board command, run as whoever sends it (James, thread 7431 [13755], [13773]: the CLI and slash commands
mirror each other). `pointman <command> …` and a private command in the apps' composer both come here as the
command's text; a command that's posted in a channel (/pin, /secrets share, an extension's verb) runs as a post of it
would, through v1/conversations.py's `command`, in the channel (or the thread in it) the call names.

- **The .proto's:** a typed group's verb (`/tasks list`, `/secrets get`: TYPES-8) runs as its /next route does
  (typed/slash.py); a group's hand-written verbs (`/secrets add`) run here.
- **Who may:** the role the command's own route needs: /add as POST …/extensions/{ext}/install, a typed one its call's
  callers. The owners' and admins' own (/member, /token, /machine, /pair) only from an app, as ever. A node never
  runs one (`actor`).
- **Under a card:** `pointman` acting as you calls this route inside an approval (approvals.py), whose card names the
  command (`Run /pin …`). Since this one route runs every command, such a call runs only the command its card names,
  as a route would bound it, and never one that makes a token or a pairing (/token, /member, /pair, and a typed one
  whose route approvals.NEVER names: /pairings create).
- **The answer:** `reply`, markdown for whoever ran it only; `post` when it posted in the channel; `setup` for a spawn
  that waits on its setup card.
- **Secrets:** core never holds a value (vault.py). `/secrets add NAME pointman://secret/NAME` is what a client sends
  once it has sealed the value itself, and `pointman://secret/NAME` in a post is a pointer to it; any other value is
  refused (secret_access.py).
"""

from __future__ import annotations

import re
import shlex
import sqlite3
from typing import NamedTuple

import anyio
from fastapi import APIRouter, Depends, Request, Response

from .. import (admin_commands, agent_extensions, approvals, board, commands as table, db as core_db, ext_commands, ext_scope,
                job_cards, names, secret_access, spawning, terminals, themes as core_themes)
from . import extensions, health as v1_health, people, themes as v1_themes
from .common import ApiError, Workspace, conn, decode, encode, not_found, person, workspace
from .conversations import _registry, actor, command, visible
from .models import (CommandArgOut, CommandOut, CommandResult, CommandRun, ExtensionInstallIn, ExtensionNodesIn,
                     ExtensionSignInStart, HealthFix, HealthFixItem, McpExtensionIn, ThemeIn)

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
        listed = ext_commands.merged(listed, ext_commands.listing(_registry(request), c, w.id)
                                     + ext_commands.trace_listing(c, w.id))
    return [CommandOut(name=cmd["name"], usage=cmd["usage"], summary=cmd["summary"], private=cmd.get("private", False),
                       extension=cmd.get("extension"), verbs=cmd.get("verbs"),
                       args=[CommandArgOut(**{k: v for k, v in a.items() if k in CommandArgOut.model_fields})
                             for a in cmd.get("args", [])])
            for cmd in listed]


@router.post("/workspaces/{ws}/commands/run", response_model=CommandResult, tags=["conversations"])
def run_command(body: CommandRun, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Any slash command, run as you: what `pointman <command>` and the apps' private commands send. One that acts
    in a channel (/pin, /unpin, /secrets share, an extension's verb, a /spawn's card) needs `channel` (and
    `in_thread` for a thread in it), and posts there as it would posted; the rest answer only you. Each needs the role its own route does; /member,
    /token, /machine and /pair are a workspace's owners' and admins', from an app, and their reply can hold a new
    token or a pairing link: show it to you, once. `/spawn` from a profile whose dependencies need setting up
    answers its setup card in `setup` (approvals.py)."""
    from ...typed import slash   # (here, not above: typed.routes imports this module through server.v1)

    text = body.text.strip()
    name = text.split(maxsplit=1)[0][1:].lower() if text.startswith("/") else ""
    under_card(c, p, name)
    where = run_in(c, w, p, body.channel, body.in_thread) \
        if body.channel is not None or body.in_thread is not None else None
    try:
        given = words(text)[1:] if name in table.TYPED else []
        if given and slash.door(name, given[0].lower()) is not None:     # the .proto's (TYPES-8)
            return CommandResult(reply=slash.run(name, given[0].lower(), given[1:], request, c, w, p, where))
        if name in admin_commands.NAMES:
            if p.token_kind != "app" or not admin_commands.may(w.role, p.kind):
                raise ApiError(403, "forbidden", "a workspace's owners and admins run these, from an app")
            return CommandResult(reply=admin_commands.run(c, p, w.id, text, request.app.state.ctx.base_url(request)))
        if name == "agent" and where is None:       # `pointman agent`: unposted
            with core_db.transaction(c):
                return CommandResult(reply=agent_extensions.change(c, _registry(request), p, w.id,
                                                                   *agent_extensions.parse(text)))
        if name in ("spawn", "despawn"):            # `pointman spawn|despawn`: the card in the channel named
            with core_db.transaction(c):
                reply, setup = spawning.from_terminal(c, p.member_id, text, request.app.state.ctx,
                                                      channel_id=where.channel if where else None,
                                                      in_thread=where.in_thread if where else None)
            return CommandResult(reply=reply, setup=setup)
        if name == "secrets":
            return secrets(request, c, w, p, text, where)
        if name in RUN:
            x = Call(request, c, w, p, where)
            reply = RUN[name](x, words(text)[1:])
            return CommandResult(reply=reply, post=carded(x, text))
        if name in table.HAND or extension_verbs(request, c, w, name):
            return posted(request, c, w, p, text, where, name)
        if name in table.BY_NAME:                   # a typed group, with none of its verbs
            raise Usage(f"usage: {table.BY_NAME[name]['usage']}")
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


class Where(NamedTuple):
    """Where a command runs: a channel's id, and the first post of a thread in it (None: the channel itself)."""
    channel: int
    in_thread: int | None = None


def run_in(c: sqlite3.Connection, w: Workspace, p, channel, in_thread) -> Where:
    """The channel a command runs in (ch_… or its number), and the thread in it (a post, post_… or its number: a
    reply's own means the thread it's in), as the caller sees them. A thread alone names its channel."""
    post = None
    if in_thread is not None:
        n = str(in_thread).removeprefix("post_")
        post = c.execute("SELECT id, in_thread, channel_id FROM messages WHERE id = ? AND deleted = 0",
                         (int(n),)).fetchone() if n.isdigit() and not isinstance(in_thread, bool) else None
        if post is None:
            raise not_found("thread")
    n = terminals.channel_number(channel) if channel is not None else post["channel_id"]
    ch = terminals.channel_in(c, w.id, n) if n is not None else None
    if ch is None:
        raise not_found("channel")
    if post is not None and post["channel_id"] != ch["id"]:
        raise ApiError(422, "invalid_request", f"in_thread: post_{post['id']} isn't in ch_{ch['id']}")
    visible(c, w, p, ch["id"])
    return Where(ch["id"], (post["in_thread"] or post["id"]) if post is not None else None)


def extension_verbs(request: Request, c: sqlite3.Connection, w: Workspace, name: str) -> bool:
    m = ext_commands.manifests(_registry(request), c, w.id).get(name)
    return m is not None and any(cmd.slash for cmd in m.commands)


def posted(request: Request, c: sqlite3.Connection, w: Workspace, p, text: str, where: Where | None,
           name: str) -> CommandResult:
    """A command that posts in a channel, as posting it there would (conversations.command)."""
    if where is None:
        raise Usage(f"/{name} acts in a channel: say which (`channel`; `--channel ch_N` on the CLI)")
    with core_db.transaction(c):
        mid = command(c, p, text, channel_id=where.channel, in_thread=where.in_thread, registry=_registry(request),
                      workspace_id=w.id, ctx=request.app.state.ctx,
                      card=from_app(request, p))       # a form verb's card (MB-1190)
    if mid is None:
        raise Usage(f"/{name} takes one of: {', '.join(table.BY_NAME.get(name, {}).get('verbs') or [])}")
    return CommandResult(reply=board.message(c, mid)["body"], post=encode("post", mid))


def from_app(request: Request, p) -> bool:
    """Whether a person runs it from an app, where a form verb's card can be finished (MB-1190): a person's token is
    kind app from the CLI too, so the CLI's client is told by its User-Agent (`pointman/<version>`, node/src/cli/api.rs),
    and keeps the error that says to open the form in the app."""
    cli = re.fullmatch(r"pointman/\d+\.\d+\.\d+.*", request.headers.get("user-agent", ""))
    return p.kind == "human" and p.token_kind == "app" and cli is None


# ---------------------------------------------------------------- reading a command's words


class Call:
    """What a run command has: the request, the connection, the workspace, who's running it, and where. `card`: what
    /add, /remove, /upgrade or /sign-in started, for its card when it's run in a channel (job_cards.py)."""

    def __init__(self, request: Request, c: sqlite3.Connection, w: Workspace, p, where: Where | None) -> None:
        self.request, self.c, self.w, self.p, self.where = request, c, w, p, where
        self.card: dict | None = None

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
    """/add and /remove of a catalogue extension are an app's, or an agent's own (MB-586); the rest need an app. A
    node's robot (EXT-83) goes on as it did as an agent."""
    if p.kind == "human":
        person(p)


def carded(x: Call, text: str) -> str | None:
    """The card a command that started jobs leaves where it's run (MB-1190): only in a channel or a thread; anywhere
    else, its private reply alone."""
    if x.card is None or x.where is None:
        return None
    with core_db.transaction(x.c):
        mid = job_cards.make(x.c, channel_id=x.where.channel, in_thread=x.where.in_thread, member_id=x.p.member_id,
                             workspace_id=x.w.id, text=text, **x.card)
    return encode("post", mid)


def follow(x: Call, verb: str, title: str, jobs: list[tuple[str, str, str]], extension: str | None = None) -> None:
    """What a command started, for its card: each (job, what it does, machine), job as job_N."""
    x.card = {"verb": verb, "title": title, "extension": extension,
              "jobs": [*(x.card or {}).get("jobs", []), *((decode("job", j), what, m) for j, what, m in jobs)]}


def shown(x: Call, ext: str) -> str:
    """An extension's name as people know it (Rota), else its id."""
    known = ext_commands.manifests(_registry(x.request), x.c, x.w.id).get(ext)
    return known.extension.name if known is not None else ext


def jobs_line(jobs, doing: str) -> list[str]:
    return [f"- {j.machine}: {doing} ({j.job})" for j in jobs]


MCP_USAGE = "/add <name> --url <url> [--oauth] [--header K=secret:NAME] · /add <name> --command <program> [--env " \
            "K=secret:NAME] [--args …]"


def add(x: Call, given: list[str]) -> str:
    usage = table.BY_NAME["add"]["usage"]
    program_args = given[given.index("--args") + 1:] if "--args" in given else None
    given = given[:given.index("--args")] if "--args" in given else given
    pos, opts = options(given, usage, values=("nodes", "url", "command"),
                        switches=("oauth", "no-oauth", "unverified"), many=("header", "env"))
    if len(pos) != 1:
        raise Usage(f"usage: {usage}")
    if opts.keys() & {"url", "command", "oauth", "no-oauth", "header", "env"} or program_args is not None:
        if opts.get("unverified"):
            raise Usage("--unverified is an extension's, from a community publisher: an MCP server has no publisher")
        return add_mcp(x, pos[0], opts, program_args)
    person_or_agent(x.p)
    registry = _registry(x.request)
    unverified = bool(opts.get("unverified"))
    again = " ".join(["/add", pos[0], *(["--nodes", opts["nodes"]] if "nodes" in opts else []), "--unverified"])
    added = ""
    if REPO.match(pos[0]):              # its repo, as the marketplace's install line names it
        got = catalogue(x, pos[0], unverified, again)
        (ext, want), added = (got.id, None), f"Brought {got.name} {got.version} into the workspace's catalogue.\n"
    else:
        ext, want = spec(pos[0])
    if ext in (getattr(registry, "services", None) or {}):
        # one that runs in core (GitHub): adding it is signing it in, as the CLI's
        return sign_in(x, [ext, *(["--nodes", opts["nodes"]] if "nodes" in opts else [])])
    if ext not in ext_commands.manifests(registry, x.c, x.w.id):
        got = catalogue(x, ext, unverified, again)
        added = f"Brought {got.name} {got.version} into the workspace's catalogue.\n"
    m = extensions._packaged(x.request, x.c, x.w, x.p, ext)
    out = extensions.install_extension(ext, ExtensionInstallIn(nodes=nodes_scope(opts), want=want,
                                                               allow_unverified=unverified), x.request, x.w, x.p, x.c)
    said = [f"{added}Adding **{m.extension.name}** {m.extension.version}"
            + (f" (kept to {want})" if want else "")
            + (" on every node, and on any that joins later." if out.scope == ext_scope.ALL
               else f" on {', '.join(out.scope)}.")]
    said += jobs_line(out.jobs, "installing")
    follow(x, "add", m.extension.name, [(j.job, m.extension.name, j.machine) for j in out.jobs], ext)
    if not out.jobs:
        said.append("No node is there now: each gets it when it connects.")
    for n in out.needs:
        state = n.get("state") if isinstance(n, dict) else None
        if n.get("error") == extensions.UNVERIFIED:
            said.append(f"- Not added: {n['id']}, which it needs, is from a community publisher Pointman hasn't "
                        f"checked: `{again}` adds it too, once you've read the warning")
        elif n.get("error"):
            said.append(f"- {n['id']}, which it needs: {n['error']}")
        elif n.get("jobs"):
            said.append(f"- Also added: {n['id']}, which it needs")
        elif state and state != "ok" and not n.get("required"):
            said.append(f"- Optional, not installed: {n['id']} (`/add {n['id']}`)")
    return "\n".join(said)


def catalogue(x: Call, repo: str, unverified: bool, again: str):
    """A repo brought into the workspace's catalogue, as `pointman add` brings it: a community publisher's only with
    `--unverified`, which is a person's confirming the marketplace's warning, as the apps' button is (shipwright,
    thread 21796 [22007], EXT-88). Without it, the warning and the line that confirms it (`again`)."""
    try:
        return extensions.add_to_catalogue(extensions.ReleaseIn(repo=repo, allow_unverified=unverified), x.request,
                                           x.w, x.p, x.c)
    except ApiError as e:
        if e.code != "unverified_publisher":
            raise
        publisher = (e.more or {}).get("publisher") or repo.split("/")[0]
        raise ApiError(409, e.code, f"{repo} is from {publisher}, an unverified publisher: Pointman hasn't checked "
                                    "who they are or reviewed their extensions. It runs on your machines with what its "
                                    f"extension.toml asks for. Add it only if you trust {publisher}: `{again}`",
                       more=e.more) from None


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
        extensions.delete_extension(name, x.request, x.w, x.p, x.c)
        return f"Removed the MCP server **{name}**: the agents it was for restart without it when each is next idle. " \
               "Its secrets stay in the vault."
    person_or_agent(x.p)
    out = extensions.uninstall_extension(name, ExtensionNodesIn(nodes=nodes_scope(opts)), x.request, x.w, x.p, x.c)
    said = [f"Removing **{name}** from " + ("every node" if "nodes" not in opts else ", ".join(nodes_scope(opts)))
            + ". The catalogue keeps it, so adding it back is quick."]
    title = shown(x, name)
    follow(x, "remove", title, [(j.job, title, j.machine) for j in out.jobs], name)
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
            follow(x, "upgrade", ", ".join(shown(x, n) for n in pos) or "every extension",
                   [(j.job, shown(x, name), j.machine) for j in out.jobs])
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
            follow(x, "upgrade", "every extension", [(j.job, "its node", machine) for j in jobs])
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
                 + signed_in(e.id, n) for n in on]
    return lines(rows, "Nothing yet: `/add <extension>`.")


def signed_in(name: str, n) -> str:
    """A harness's sign-in on a node, as its health said (AGC-65): nothing when it can't say (gemini's)."""
    said = n.status.get("signed_in")
    return "" if said is None else ", signed in" if said else f", **not signed in**: `/{name} add {n.machine}`"


def sign_in(x: Call, given: list[str]) -> str:
    pos, opts = options(given, table.BY_NAME["sign-in"]["usage"], values=("nodes",))
    if len(pos) != 1:
        raise Usage(f"usage: {table.BY_NAME['sign-in']['usage']}")
    out = x.wait(extensions.start_sign_in, pos[0], ExtensionSignInStart(nodes=nodes_scope(opts)), x.request, x.w, x.p)
    if out.state == "failed":
        raise Usage(f"{pos[0]}: {out.error}")
    if out.job:       # an MCP server's, on a node: its card follows it, never with its link (MB-1190)
        title = shown(x, pos[0])
        follow(x, "sign-in", title, [(out.job, title, "")], pos[0])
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
        got = extensions.delete_extension(given[1], x.request, x.w, x.p, x.c)
        if isinstance(got, Response):
            return f"Removed the MCP server **{given[1]}**."
        return f"{got['removed']} is out of the catalogue ({got['versions']} version(s)); machines keep what they have."
    raise Usage(f"usage: {table.BY_NAME['ext']['usage']}")


# ---------------------------------------------------------------- the vault: /secrets


def secrets(request: Request, c: sqlite3.Connection, w: Workspace, p, text: str, where: Where | None) -> CommandResult:
    """/secrets add and share, the vault's hand-written verbs (the rest are typed: typed/slash.py). In a channel each
    posts there (secret_access.run); a sealed add answers you without one, and share only goes in one. A value is
    never taken (secret_access.parse refuses it)."""
    action, name, _ = secret_access.parse(text)     # (add or share, else its usage)
    if where is not None:
        return posted(request, c, w, p, text, where, "secrets")
    if action == "share":
        raise Usage(secret_access.IN_A_CHANNEL)
    with core_db.transaction(c):
        s = secret_access.pointed(c, w.id, name, p.member_id)
    return CommandResult(reply=f"**{name}** v{s['version']} is in the vault: `pointman://secret/{name}`.")


# ---------------------------------------------------------------- /themes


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
    """/themes new, hand-written beside the typed list, update and delete (typed/slash.py)."""
    usage = table.HAND["themes"]["usage"]
    pos, opts = options(given, usage, values=("from",), switches=("force",))
    person(x.p)
    builtin, yours = theme_files(x)
    mine = {t.id: t.toml for t in yours.themes}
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
        x.wait(v1_themes.put_theme, theme_id, ThemeIn(version=yours.version, toml=renamed(text, theme_id)), x.p, x.c)
        return f"Made **{theme_id}** from {source}: it's in Settings › Theme on your devices, and in " \
               "~/.config/pointman/themes/ on your machines, to edit."
    raise Usage(f"usage: {usage}")


# ---------------------------------------------------------------- /status


def node_lines(n) -> list[str]:
    state = "online" if n.online else f"last seen {hhmm(n.last_seen_at)}"
    rows = [f"- **{n.name}** on {n.machine or '?'} · {n.via} · {n.version or '?'} · {state}"]
    if n.kinds:
        rows.append(f"  takes {', '.join(n.kinds)}")
    if n.sessions:
        rows.append("  sessions: " + ", ".join(f"{s.handle} ({s.state})" for s in n.sessions))
    return rows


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
        open_ = x.c.execute(f"SELECT COUNT(*) FROM requests WHERE workspace_id = ? AND {names.machine_is('machine_id')} "
                            "AND status IN ('queued', 'running')", (x.w.id, n.machine)).fetchone()[0]
        rows.append(f"  {open_} job(s) open")
    return lines(rows, "No nodes yet.")


# each run command: (call, the words after its name) -> its reply
RUN = {"add": add, "remove": remove, "upgrade": upgrade, "list": listing, "sign-in": sign_in, "ext": ext,
       "themes": themes, "status": status}
assert set(RUN) | {"secrets"} | set(admin_commands.NAMES) == {c["name"] for c in table.HAND_WRITTEN if c.get("private")}
