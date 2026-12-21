"""New agents from the board: a post that's `/spawn <name> <type> [machine] [folder]` (by a person in
the apps or an agent over MCP) makes one, and `/despawn <name>` takes one away. Besides a post, only
`pointman spawn|despawn` (an owner or admin, through POST …/commands/run: from_terminal) does it, and
it posts the card all the same, so the card always shows who asked.

The board makes the member and asks that machine's Mac agent to set it up (a folder, its own board
token, a place in wake.toml: the 'spawn' request). When the Mac says it's ready, the board mentions
the new agent where the /spawn was (its channel, or the thread it was in), which starts its first session: it says
hello there. Every session
runs on its CLI's own login (the subscription), never an API key.

Each spawn and despawn is a card where it was asked (a post of kind 'spawn', meta['spawn']: the agent,
its type and machine, and its state: spawning, ready, failed or despawned), which the apps draw.
Who may despawn: a person, any spawned agent; an agent, only those it spawned itself (so agents a
person spawned are theirs to remove). Its posts stay; its token and wake entry go.

A machine runs a type when its node has the harness installed (James, thread 10399 [10869]: no allow list, harnesses
are extensions): its node says which on the stream, and a /spawn for one it hasn't got is refused here, saying
`pm add <harness> --nodes <machine>`. A node that hasn't said decides itself.

A type can name its model (`claude:haiku`), and the "/" menu suggests the ones its harness knows
(models). A spawned agent whose run fails before it has said a word (a model Claude Code doesn't know)
is despawned, its card says why, and @board tells whoever spawned it (never_started).

An agent profile (an extension with `[agent]`; docs/dev/extensions.md, "Agent profiles") is named with a flag,
the one way to pick one (James, thread 7431 [13557]): `/spawn ux2 --profile loupe` (or `codex --profile loupe`,
naming its harness) makes @ux2 from the loupe profile. A name alone never picks one: `/spawn loupe` brings back a
despawned @loupe, and with none, says to write `/spawn loupe --profile loupe`. The profile gives its harness, model,
folder, description and face, and the registry row records it. Only a machine whose node lists PROFILE_KIND runs one.

A profile (installed on the machine, as its node needs) and its required dependencies (dependencies.py; AP4, MB-402,
thread 7431 [13370], [13432]) must be in place first. With
no machine named, the spawn goes where they are, else to the machine last seen; one a required dependency can't run
on is refused, naming those that can. If anything needs setting up, the spawn waits in state `setup` behind one
setup card (approvals.py) for the spawner if they're an owner or admin, else for each of the workspace's owners.
Allowed, core runs its calls (adds, installs, grants), and the spawn job goes once that machine's health says every
required node dependency is `ok`; denied or expired, the spawn ends and its card says why.

An agent's first spawn from a profile seeds its own core memories from the profile's `[agent] memory` folder, once
(seed_memory; AP6, MB-404).
"""

import difflib
import logging
import re
import tarfile

from ..typed import jobparams
from . import (agent_registry, approvals, avatars, board, db, dependencies, extension_releases, memory, names, needs,
               node_binding)

log = logging.getLogger("messageboard.spawning")

TYPES = {"claude": "Claude Code", "codex": "Codex CLI"}
ALIASES = {"claude-code": "claude", "claudecode": "claude", "cc": "claude", "codex-cli": "codex"}
HANDLE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")
# a harness's own names for the latest of each model (`claude --help`: "an alias for the latest model");
# the full names /spawn suggests come from what the machines have run (models)
LATEST = {"claude": ["fable", "opus", "sonnet", "haiku"]}
RUN_MODEL = re.compile(r"^[a-zA-Z0-9][a-zA-Z0-9._:/#\[\]-]{0,99}$")  # no synthetic markers, spaces or flags
PROFILE_KIND = "agent.profile"      # a node that runs agent profiles lists it among its kinds (old ones don't)
SEED_FILES, SEED_BYTES = 50, 8192   # what a profile's memory folder seeds at most: files, and bytes each


class SpawnError(board.BoardError):
    pass


# the harnesses the stream nodes on a machine have installed, or None when its node hasn't said (app.py sets it
# to Streams.harnesses_on)
stream_harnesses = lambda machine: None  # noqa: E731
# the request kinds the stream nodes on a machine take, or None when none is on (app.py sets it from Streams.kinds_on)
stream_kinds = lambda machine: None  # noqa: E731


HARNESS_INSTALL = "harness.install"     # a node that installs a missing harness itself, before a spawn or wake goes on


def missing_harness(machine: str | None, harness: str | None) -> str | None:
    """The harness (as TYPES calls it) an agent of this type needs and its machine's node says it hasn't got; None
    when it has, or hasn't said, or its node installs one it lacks on demand (it takes `harness.install`: James,
    thread 13661 [14115], [14116], no harness is ever preinstalled). So a spawn there goes on, a wake isn't held and
    a mention gets no "no harness" note (waking.core_woken, unheard.reason); a node that doesn't still refuses."""
    have, harness = stream_harnesses(machine), harness or "claude"
    if have is None or harness in have or HARNESS_INSTALL in (stream_kinds(machine) or ()):
        return None
    return TYPES.get(harness, harness)


# whether the node's built-in harnesses' agents can join a voice call, as their code says (HarnessSpec's live,
# node/src/claude.rs; AGC-69): a node takes no manifest for them, so neither does core
BUILT_IN_LIVE = {"claude": True, "codex": False, "gemini": False}


def live_harness(conn, registry, workspace_id: int, harness: str | None) -> bool:
    """Whether an agent on this harness can join a voice call (docs/dev/call.md, AGC-69): its live session takes words
    mid-turn, streams its text and stops when asked. A built-in harness as the node's code says (Claude Code only);
    any other as its `[harness]` in the workspace's catalogue says, with a command line a node can run it by (the
    node's ManifestHarness: live and runs)."""
    harness = harness or "claude"
    if harness in BUILT_IN_LIVE:
        return BUILT_IN_LIVE[harness]
    got = extension_releases.manifests(registry, conn, workspace_id=workspace_id).get(harness)
    spec = got[0].harness if got else None
    return bool(spec and spec.live and spec.run is not None)


def add_hint(harness: str | None, machine: str | None) -> str:
    """How to install a harness there: `pm add codex --nodes nixos`."""
    return f"`pm add {harness or 'claude'} --nodes {machine}`"


STALE_DAYS = 7     # a machine neither its node nor a session has been heard from in this long isn't offered


def machines(conn) -> list[str]:
    """Computers to spawn on: those whose node is there now first (needs.online_machines), though no agent has run
    on one yet (a Mac just joined), then the rest by when their node or a session there was last heard from, each
    once whatever its spelling. One heard from by neither in STALE_DAYS is left out (loupe, thread 1018 [16882]: a
    laptop gone 13 days was still offered, and the Air, online with no sessions, wasn't)."""
    online = needs.online_machines(conn)
    heard: dict[str, float] = {}
    for m, t in [*conn.execute("""SELECT mc.name, MAX(s.seen_at) FROM machine_sessions s
                                  JOIN machines mc ON mc.id = s.machine_id GROUP BY mc.name"""),
                 *conn.execute("""SELECT mc.name, MAX(a.last_seen) FROM node_machines n
                                  JOIN machines mc ON mc.id = n.machine_id
                                  JOIN tokens t ON t.id = n.token_id JOIN agents a ON a.name = t.name
                                  GROUP BY mc.name""")]:
        heard[m] = max(heard.get(m, 0.0), t or 0.0)
    since = db.now() - STALE_DAYS * 86400
    ordered = sorted(online, key=lambda m: -heard.get(m, db.now())) + sorted(
        (m for m, t in heard.items() if m not in online and t > since), key=lambda m: -heard[m])
    out: dict[str, str] = {}
    for m in ordered:
        out.setdefault(m.lower(), m)
    return list(out.values())


def models(conn, days: int = 30, limit: int = 8, workspace_id: int = 1) -> dict[str, list[str]]:
    """What /spawn suggests after a type and a colon (`claude:` …), by type: its harness's names for the
    latest of each model, then the full names that harness has run on the machines in the last 30 days
    (their usage), most recently run first (James, thread 1018 [5839]). Suggestions, not a check: a
    model no one has run yet still spawns, and an agent that can't start on it is dropped
    (never_started)."""
    harnesses = agent_registry.harnesses(conn, workspace_id)
    ran: dict[str, list[str]] = {kind: [] for kind in harnesses}
    for tool, model in conn.execute("SELECT tool, model FROM usage WHERE hour > ? GROUP BY tool, model "
                                    "ORDER BY MAX(hour) DESC", (db.now() - days * 86400,)):
        names = ran.get(ALIASES.get(tool, tool))
        if names is not None and RUN_MODEL.match(model or ""):
            names.append(model)
    return {kind: LATEST.get(kind, []) + [m for m in ran[kind] if m not in LATEST.get(kind, [])][:limit]
            for kind in harnesses}


def type_choices(conn, workspace_id: int = 1) -> list[str]:
    """/spawn's type as the apps suggest it: each type, then each type with a model (`claude:opus`)."""
    return [*agent_registry.harnesses(conn, workspace_id),
            *(f"{kind}:{m}" for kind, names in models(conn, workspace_id=workspace_id).items() for m in names)]


HOME = re.compile(r"^/(?:Users|home)/[^/]+(?=/|$)")
NOT_A_PROJECT = re.compile(r"^(?:/private)?/(?:tmp|var/folders)(?:/|$)|/scratchpad(?:/|$)|^~(?:/\.|$)")


def folders(conn, limit: int = 20) -> tuple[list[str], dict[str, list[str]]]:
    """What /spawn's folder suggests: the folders sessions have worked in, as ~ paths, most used first
    (all machines together, then each known machine's own), leaving out temporary and hidden ones and
    the home folder itself."""
    used: dict[str, dict[str, list[float]]] = {}
    sessions: set[str] = set()                    # each session once, though it's a member and reported too
    for machine, cwd, t, session in conn.execute(
            f"""SELECT {names.machine_named('machine_id')}, cwd, COALESCE(session_seen, last_seen, created_at),
               session_id FROM members WHERE cwd IS NOT NULL AND machine_id IS NOT NULL
               UNION ALL SELECT mc.name, s.cwd, s.seen_at, s.session_id FROM machine_sessions s
               JOIN machines mc ON mc.id = s.machine_id WHERE s.cwd IS NOT NULL"""):
        if session is not None:
            if session in sessions:
                continue
            sessions.add(session)
        path = HOME.sub("~", cwd.rstrip("/") or "/")
        if not NOT_A_PROJECT.search(path):
            used.setdefault(machine, {}).setdefault(path, []).append(t or 0)

    def ranked(paths: dict[str, list[float]]) -> list[str]:
        return sorted(paths, key=lambda p: (-len(paths[p]), -max(paths[p])))[:limit]

    everywhere: dict[str, list[float]] = {}
    for paths in used.values():
        for p, seen in paths.items():
            everywhere.setdefault(p, []).extend(seen)
    return ranked(everywhere), {m: ranked(used[m]) for m in machines(conn) if m in used}


USAGE = "/spawn <name> [harness] [machine] [~/folder] [--profile <profile>]"


def parse(text: str, profiles=(), machines=(), harnesses=None) -> tuple[str, ...] | None:
    """'/spawn thumbs codex studio' -> ('spawn', 'thumbs', 'codex', 'studio', None, None); a last part that
    starts with ~ or / is its folder ('/spawn thumbs claude ~/work/x' -> (…, None, '~/work/x', None));
    '/despawn thumbs' -> ('despawn', 'thumbs'); None if the post is neither. Only the first line is
    the command: a /spawn's other lines are the new agent's task (see brief).

    `--profile <id>`, anywhere after the name, is the agent profile it's made from (James, thread 7431 [13557]):
    '/spawn ux2 codex studio --profile loupe' -> ('spawn', 'ux2', 'codex', 'studio', None, 'loupe'). It's taken
    out first, and the other words read as without it. A profile's id where the type goes is refused, saying the
    flag, unless it's one of `machines` too: one of `profiles` (agent profiles' ids) isn't a type any more."""
    line = text.strip().split("\n", 1)[0]
    parts = line.split()
    if not parts or parts[0] not in ("/spawn", "/despawn"):
        return None
    if quoted := re.match(r'/(?:de)?spawn\s+"([^"]+)"(.*)$', line):    # a handle as shown: "Atlas [Grokbot]" (MB-948)
        parts = [parts[0], quoted[1].strip(), *quoted[2].split()]
    if parts[0] == "/despawn":
        if len(parts) != 2:
            raise SpawnError("usage: /despawn <name>")
        return "despawn", parts[1]
    flags = [i for i, w in enumerate(parts) if w == "--profile"]
    if len(flags) > 1 or any(i + 1 >= len(parts) for i in flags):
        raise SpawnError(f"usage: {USAGE}")
    profile = parts[flags[0] + 1].lower() if flags else None
    parts = [w for i, w in enumerate(parts) if not flags or i not in (flags[0], flags[0] + 1)]
    if len(parts) < 2:
        raise SpawnError(f"usage: {USAGE}")
    # the type can be left out when bringing an agent back: it keeps its own (James, 1018 [2457])
    word, _, harness = (parts[2] if len(parts) > 2 else "").partition(":")
    if profile is None and word.lower() in profiles and word.lower() not in {m.lower() for m in machines}:
        meant = ["/spawn", parts[1], *filter(None, [harness]), *parts[3:], "--profile", word.lower()]
        raise SpawnError(f"{word.lower()} is an agent profile: {' '.join(meant)}")
    # The first look has no catalogue yet; the final parse supplies it (even an empty one).
    kind = None
    rest = parts[2:]
    at = next((i for i, w in enumerate(rest) if w.startswith(("~", "/"))), len(rest))
    machine = " ".join(rest[:at]).lower()
    # A known machine can follow a name alone when respawning (including multi-word names).
    # Every other harness word, even an unknown one, reaches spawn's catalogue check.
    if word.lower() in {*TYPES, *ALIASES, *(harnesses or ())} or (
            harnesses is not None and word and not parts[2].startswith(("~", "/"))
            and machine not in {m.lower() for m in machines}):
        kind, rest = parts[2], parts[3:]
    at = next((i for i, w in enumerate(rest) if w.startswith(("~", "/"))), len(rest))
    return "spawn", parts[1], kind, " ".join(rest[:at]) or None, " ".join(rest[at:]) or None, profile


def profiles(conn, ctx, workspace_id: int) -> dict:
    """The agent profiles a workspace can spawn from (extensions with [agent] in its catalogue, core's
    own first): id -> (manifest, source)."""
    got = extension_releases.manifests(getattr(ctx, "registry", None), conn, workspace_id=workspace_id)
    return {i: (m, source) for i, (m, source) in got.items() if m.agent is not None}


def workspace_of(conn, actor_id: int, channel_id: int | None) -> int:
    """The workspace a /spawn is in: its channel's, else its author's."""
    from . import audit

    row = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (channel_id,)).fetchone() \
        if channel_id is not None else None
    return row[0] if row else audit.workspace_of(conn, actor_id)


def brief(text: str | None) -> str | None:
    """A /spawn's task: the lines after its first, which the new agent's first session starts on."""
    rest = (text or "").strip().split("\n", 1)
    return (rest[1].strip() or None) if len(rest) > 1 else None


def parse_quietly(text: str | None) -> tuple[str, ...] | None:
    """parse, but a malformed /spawn counts as one (so it errors rather than being posted)."""
    try:
        return parse(text or "")
    except SpawnError:
        return ("error",)


def run(conn, actor_id: int, text: str, *, channel_id: int, in_thread: int | None = None, ctx=None) -> int | None:
    """A post that's a /spawn or /despawn does that instead of being posted, its card where the post would have gone
    (the channel, or in_thread's thread): returns its card's id, or None if the text is an ordinary post. `ctx`:
    core's (its registry), for the workspace's profiles."""
    parsed = parse(text or "")
    if parsed is None:
        return None
    from . import audit

    if parsed[0] == "despawn":
        out = despawn(conn, actor_id, parsed[1], channel_id=channel_id, in_thread=in_thread)
        audit.record(conn, actor_id, "agent.despawn", f"@{parsed[1].lstrip('@').lower()}")
        return out["message_id"]
    found = profiles(conn, ctx, workspace_of(conn, actor_id, channel_id))
    parsed = parse(text, found, machines(conn), agent_registry.harnesses(conn, workspace_of(conn, actor_id, channel_id)))
    out = spawn(conn, actor_id, parsed[1], parsed[2], machine=parsed[3], folder=parsed[4], channel_id=channel_id,
                in_thread=in_thread, task=brief(text), profile=parsed[5], profiles=found)
    audit.record(conn, actor_id, "agent.spawn", f"@{out['handle']}",
                 {"type": out["type"], "machine": out["machine"], "dir": out["dir"], "channel": channel_id,
                  **({"profile": out["profile"]} if out.get("profile") else {}),
                  **({"setup": out["setup"]["approvals"]} if out.get("setup") else {})})
    notify_setup(conn, ctx, out)
    return out["message_id"]


def from_terminal(conn, actor_id: int, text: str, ctx=None, *, channel_id: int | None = None,
                  in_thread: int | None = None) -> tuple[str, dict | None]:
    """`pointman spawn|despawn` (James, thread 2255 [3327]: the CLI and the "/" commands alike): as if posted in
    `channel_id` (or in_thread's thread), where the card goes and a new agent says hello. A spawn needs a channel; a
    despawn without one goes where its agent was spawned. What to tell the person, and the setup card a spawn waits
    on (`{approval, for}`) or None. Inside the caller's transaction."""
    from . import audit

    parsed = parse(text or "")
    if parsed is None:
        raise SpawnError("/spawn or /despawn")
    if parsed[0] == "despawn":
        out = despawn(conn, actor_id, parsed[1], channel_id=channel_id, in_thread=in_thread)
        audit.record(conn, actor_id, "agent.despawn", f"@{out['handle']}")
        return f"Despawned **{out['handle']}**: no more sessions on {out['machine']}; its posts stay.", None
    if channel_id is None:
        raise SpawnError("say which channel the new agent's card goes in: its id (ch_N), where it says hello")
    found = profiles(conn, ctx, workspace_of(conn, actor_id, channel_id))
    parsed = parse(text, found, machines(conn), agent_registry.harnesses(conn, workspace_of(conn, actor_id, channel_id)))
    out = spawn(conn, actor_id, parsed[1], parsed[2], machine=parsed[3], folder=parsed[4], channel_id=channel_id,
                in_thread=in_thread, task=brief(text), profile=parsed[5], profiles=found)
    audit.record(conn, actor_id, "agent.spawn", f"@{out['handle']}",
                 {"type": out["type"], "machine": out["machine"], "dir": out["dir"], "via": "terminal",
                  **({"profile": out["profile"]} if out.get("profile") else {}),
                  **({"setup": out["setup"]["approvals"]} if out.get("setup") else {})})
    notify_setup(conn, ctx, out)
    source = f" from the {out['profile']} profile" if out.get("profile") else ""
    said = (f"Spawning **{out['handle']}**{source}: {out['label']} on {out['machine']}, working in `{out['dir']}`. "
            f"It says hello in ch_{out['channel_id']}" + (f", in the thread of [{out['in_thread']}]."
                                                        if out["in_thread"] else "."))
    setup = out.get("setup")
    if setup:
        said += f"\n\nFirst, its setup waits for {_named(setup['for'])} to approve it: {setup['what']}."
    return said, ({"approval": setup["approval"], "for": setup["for"]} if setup else None)


def spawn(conn, spawner_id: int, name: str, kind: str | None, *, machine: str | None = None, folder: str | None = None,
          channel_id: int, in_thread: int | None = None, task: str | None = None,
          profile: str | None = None, profiles: dict | None = None) -> dict:
    """Its card goes in `channel_id`, or in in_thread's thread there. `profile`: the agent profile the /spawn names
    (`kind` is then its `:harness`, if any), from `profiles` (the workspace's: profiles())."""
    handle = name.strip().lstrip("@")
    shown = handle if handle != handle.lower() or not re.fullmatch(r"[a-z0-9_-]*", handle) else None
    if shown is not None:        # a handle as shown, `Atlas [Grokbot]`: its slug underneath (MB-948)
        if not board.SHOWN.fullmatch(shown) or len(shown) > board.NAME_MAX:
            raise SpawnError(f"{name!r} can't be a handle: letters, digits, single spaces and - _ . [ ] ( ) "
                             f"(up to {board.NAME_MAX})")
        handle = board.slug_of(shown)
    if not HANDLE.match(handle):
        raise SpawnError(f"{name!r} can't be a handle: lowercase letters, digits, - and _ (up to 32)"
                         if shown is None else f"{name!r} makes the handle {handle!r}, longer than 32: shorten it")
    existing = board.member_by_handle(conn, handle)
    if existing is None and names.id_shaped(handle):
        raise SpawnError(names.shaped(f"@{handle}"))
    if existing is not None:
        # a despawned agent comes back under its name, posts and all (editor, thread 1018 [2442]): a
        # person can bring back any, an agent only one it spawned, as with despawning
        if existing["kind"] != "agent" or existing["despawned_at"] is None:
            raise SpawnError(f"@{handle} already exists")
        if board.member(conn, spawner_id)["kind"] != "human" and existing["spawned_by"] != spawner_id:
            raise SpawnError(f"@{handle} was spawned by someone else: a person can bring it back")
    # brought back: what it was spawned as (type, folder, profile) unless the /spawn says otherwise
    prev = {}
    if existing is not None:
        row = conn.execute(f"""SELECT params FROM requests WHERE kind = 'spawn' AND {db.json_text('params', 'handle')} = ?
                               ORDER BY id DESC LIMIT 1""", (handle,)).fetchone()
        prev = db.loads(row["params"], {}) if row else {}
    profiles = profiles or {}
    named = profile is not None                  # the /spawn names it (--profile), rather than its name being one
    if profile is None and kind is None:
        # `/spawn loupe` alone: a despawned @loupe comes back as it was (its profile too); a new one named like a
        # profile isn't made from it, since only --profile picks one (loupe, thread 7431 [13606])
        if existing is not None:
            profile = prev.get("profile")
        elif handle in profiles:
            meant = ["/spawn", handle, *filter(None, [machine, folder]), "--profile", handle]
            raise SpawnError(f"{handle} is an agent profile: {' '.join(meant)}")
    made = None
    if profile is not None:
        made = profiles.get(profile)
        if made is None:
            there = f"its profiles: {', '.join(sorted(profiles))}" if profiles else "it has none"
            raise SpawnError(f"no agent profile called {profile!r} in the workspace's catalogue ({there}): add it "
                             f"with `pointman add {profile}`" + (f", or bring @{handle} back as a plain agent with "
                                                                 f"`/spawn {handle} claude`" if existing else ""))
        made = made[0]
    # the type may name its model, `claude:haiku` (James, thread 2484 [4732]: small models for small work);
    # brought back without one, it keeps the model it had. Made from a profile (not brought back as it was),
    # the profile's harness and model, unless the /spawn names its harness (`codex --profile loupe`)
    fresh = made is not None and (existing is None or named)
    kind, _, model = (kind or "").partition(":")
    model = model.strip() or (None if fresh else prev.get("model"))
    kind = kind or (None if fresh else prev.get("harness")) or (made.agent.harness if made is not None else None)
    if fresh and not model and kind == made.agent.harness:
        model = made.agent.model
    if model and not agent_registry.MODEL.match(model):
        raise SpawnError(f"model {model!r}: a model's name, like haiku or claude-sonnet-5-5")
    harnesses = agent_registry.harnesses(conn, workspace_of(conn, spawner_id, channel_id))
    if not kind:
        raise SpawnError(f"usage: {USAGE}, a new agent's type one of {', '.join(harnesses)}, or --profile and an "
                         f"agent profile")
    kind = ALIASES.get(kind.strip().lower(), kind.strip().lower())
    if kind not in harnesses:
        raise SpawnError(f"harness {kind!r} isn't a harness extension in the workspace's catalogue (pm add {kind})")
    if made is not None and kind not in made.agent.harnesses:
        raise SpawnError(f"the {profile} profile is written for {', '.join(made.agent.harnesses)}, not {kind}")
    known = machines(conn)
    if not known:
        raise SpawnError("no Mac agent has checked in yet, so there's nowhere to run it")
    if machine:
        match = next((m for m in known if m.lower() == machine.strip().lower()), None)
        if match is None:
            raise SpawnError(f"no machine called {machine!r} (known: {', '.join(known)})")
        machine = match
    elif existing is not None and existing["spawned_machine"] in known:
        machine = existing["spawned_machine"]       # brought back: where its files are (editor, 1018 [2452])
    ws = workspace_of(conn, spawner_id, channel_id)
    # from a profile: the profile itself installed on the machine, then its dependencies (dependencies.for_spawn)
    checker = dependencies.Checker(conn, ws) if made is not None else None
    if checker is not None and not machine:
        # none named: where they're in place, else where they can run, else the last seen
        on = {m: dependencies.for_spawn(checker, made, m, handle) for m in known}
        machine = next((m for m in known if not dependencies.blocking(on[m])),
                       next((m for m in known if not dependencies.unsupported(on[m])), known[0]))
    machine = machine or known[0]
    needs = dependencies.for_spawn(checker, made, machine, handle) if checker is not None else []
    if cant := dependencies.unsupported(needs):
        can = [m for m in known if m != machine
               and not dependencies.unsupported(dependencies.for_spawn(checker, made, m, handle))]
        runs = "; ".join(f"{n['id']} runs on {', '.join(checker.catalogue[n['id']].manifest.extension.platforms)}"
                         for n in cant)
        raise SpawnError(f"{machine} can't run what the {profile} profile needs ({runs}): "
                         + (f"spawn it on {', '.join(can)}" if can else "no machine here can"))
    if missing := missing_harness(machine, kind):
        raise SpawnError(f"{machine} doesn't have {missing}: {add_hint(kind, machine)} installs it, then spawn again")
    # a node from before profiles can't read [agent]: one that's on the stream must say it runs them (with none
    # on, the spawn waits for it, as any does)
    if made is not None and (kinds := stream_kinds(machine)) is not None and PROFILE_KIND not in kinds:
        raise SpawnError(f"{machine}'s node doesn't run agent profiles yet: update it, or name another machine")
    folder = (folder or "").strip() or prev.get("dir") or (made.agent.folder_for(handle) if made is not None
                                                           else f"~/agents/{handle}")
    if not board.can_see(conn, board.channel(conn, channel_id), spawner_id):
        raise SpawnError("that's someone else's DM")
    label = harnesses[kind] + (f" ({model})" if model else "")
    version = made.extension.version if made is not None else None
    source = f" from the {profile} profile ({version})" if made is not None else ""
    spawner = board.member(conn, spawner_id)
    back = existing is not None
    about = made.agent.description if made is not None else \
        f"{label} on {machine}, in {folder} ({'brought back' if back else 'spawned'} by @{spawner['handle']})"
    db.ensure_member(conn, handle, shown or handle.replace("-", " ").replace("_", " ").title(), "agent", about)
    conn.execute("""UPDATE members SET spawned_by = ?, spawned_machine_id = ?, despawned_at = NULL, despawned_by = NULL
                    WHERE handle = ?""", (spawner_id, names.known_machine(conn, machine), handle))
    if shown is not None:   # chosen as written, brought back under it too (MB-948)
        conn.execute("UPDATE members SET name = ?, shown = 1 WHERE handle = ?", (shown, handle))
    if back:
        conn.execute("UPDATE members SET description = ? WHERE handle = ?", (about, handle))
    status = (f"⏳ Bringing **{handle}** back{source}: {label} on {machine}, working in `{folder}`." if back else
              f"⏳ Spawning **{handle}**{source}: {label} on {machine}, working in `{folder}`.")
    card = {"handle": handle, "type": kind, "label": label, "machine": machine, "dir": folder,
            "status": "spawning", "by": spawner["handle"], **({"model": model} if model else {}),
            **({"profile": profile, "profile_version": version} if made is not None else {}),
            **({"task": task[:300]} if task else {})}
    # its required dependencies to put in place first: one setup card (one for each owner, when it isn't one's)
    plan = dependencies.plan(needs, f"ws_{ws}", machine, handle)
    setup = None
    if plan:
        deciders, what = _deciders(conn, ws, spawner), _what(plan)
        whom = [f"@{board.member(conn, d)['handle']}" for d in deciders]
        command = f"/spawn {handle}" + (f" {kind}" if kind != made.agent.harness else "") + \
            f" {machine} {folder} --profile {profile}"
        shown = {"profile": profile, "version": version, "agent": handle, "machine": machine,
                 "needs": [dependencies.shown(n) for n in needs], "rules": list(made.permissions.rules),
                 "capabilities": list(made.permissions.capabilities)}
        try:
            cards = [approvals.ask_setup(conn, workspace_id=ws, person_id=d, machine=machine,
                                         asked_by=spawner["handle"], command=command,
                                         summary=f"Set up @{handle} from {profile} {version} on {machine}: {what}",
                                         plan=plan, setup=shown)["id"] for d in deciders]
        except approvals.Refused as e:
            raise SpawnError(f"the {profile} profile's setup: {e.message}") from None
        ids = [f"apr_{a}" for a in cards]
        setup = {"approval": ids[0], "approvals": ids, "for": whom, "what": what}
        card |= {"status": "setup", "note": f"Waiting for {_named(whom)} to approve its setup: {what}"[:200],
                 "setup": {"approvals": ids, "for": whom}}
        status += f"\n\n🧩 Its setup waits for {_named(whom)} to approve it: {what}."
    mid = board.post(conn, channel_id, spawner_id, status, in_thread=in_thread, kind="spawn", meta={"spawn": card})
    in_thread = board.message(conn, mid)["in_thread"]
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, created_at, updated_at,
                                                status, workspace_id)
                          VALUES ('spawn', ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (db.dumps(jobparams.params("spawn", {
                           "handle": handle, "harness": kind, "dir": folder,
                           "channel_id": channel_id, "spawned_by": spawner_id, "card_id": mid,
                           **({"model": model} if model else {}),
                           # the node checks it has the package; ready() seeds the registry from it
                           **({"profile": profile, "profile_version": version,
                               "resident": made.agent.resident} if made is not None else {}),
                           **({"task": task} if task else {}),
                           # waiting on its setup card: the job goes once that's done (release)
                           **({"setup": {"approvals": cards}} if setup else {})})),
                        spawner["handle"], spawner_id, names.known_machine(conn,
                                                                            machine), t, t, "setup" if setup else "queued",
                        ws)).fetchone()[0]
    return {"handle": handle, "type": kind, "label": label, "machine": machine, "dir": folder,
            "channel_id": channel_id, "in_thread": in_thread, "message_id": mid, "request_id": rid, "setup": setup,
            **({"profile": profile, "profile_version": version} if made is not None else {})}


def _named(handles: list[str]) -> str:
    """'@a', '@a or @b', '@a, @b or @c'."""
    return handles[0] if len(handles) == 1 else ", ".join(handles[:-1]) + " or " + handles[-1]


def _what(plan: list[dict]) -> str:
    """What a setup card's calls do, in words: 'add opendesign, install opendesign'."""
    words = []
    for step in plan:
        name, _, verb = step["path"].rsplit("/", 1)[-1].partition(":")   # a typed call's verb (dependencies.plan)
        if verb == "grant":
            words.append(f"give it {step['body']['name']}")
        elif verb == "install":
            words.append(f"install {name}")
        else:
            words.append(f"add {step['body']['repo']}" + (" (an unverified publisher's)"
                                                          if step["body"].get("allowUnverified") else ""))
    return ", ".join(words)


def _deciders(conn, workspace_id: int, spawner) -> list[int]:
    """Whose card a spawn's setup is: the spawner's, if they're an owner or admin of the workspace (a person: agents
    have no device to sign with), else each of the workspace's owners'."""
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (workspace_id, spawner["id"])).fetchone()
    if spawner["kind"] == "human" and role is not None and role["role"] in ("owner", "admin"):
        return [spawner["id"]]
    owners = approvals.owners(conn, workspace_id)
    if not owners:
        raise SpawnError("its setup needs an owner to approve it, and the workspace has none")
    return owners


def notify_setup(conn, ctx, out: dict) -> None:
    """A push to each person a spawn's setup card is for (approval.created tells their apps too)."""
    setup, notifier = out.get("setup"), getattr(ctx, "notifier", None)
    if not setup or notifier is None:
        return
    for aid in setup["approvals"]:
        a = approvals.get(conn, int(aid[4:]))
        notifier.send_async(conn_factory=lambda: db.connect(ctx.db_path), title=f"Set up @{out['handle']}?",
                            body=a["summary"], member_id=a["person_id"], category="approval", data={"approval": aid})


# ---------------------------------------------------------------- a spawn waiting on its setup


def _waiting(conn, approval_id: int):
    """The spawn a setup card is for, while it waits (state `setup`), or None."""
    for r in conn.execute(f"{names.JOBS} WHERE kind = 'spawn' AND status = 'setup' ORDER BY id DESC"):
        if approval_id in ((db.loads(r["params"], {}) or {}).get("setup") or {}).get("approvals", []):
            return r
    return None


def _close_others(conn, req, approval_id: int) -> None:
    """The other owners' cards for the same spawn: nobody needs to decide them now."""
    for other in ((db.loads(req["params"], {}) or {}).get("setup") or {}).get("approvals", []):
        if other != approval_id and (a := approvals.get(conn, other, lock=True)) is not None:
            approvals.close(conn, approvals.current(conn, a))


def _end_spawn(conn, req, note: str) -> None:
    """A spawn that won't go: failed, its card saying why, and its agent off the lists (its machine never set it
    up), so the same /spawn brings it back."""
    p = db.loads(req["params"], {}) or {}
    conn.execute("UPDATE requests SET status = 'failed', message = ?, updated_at = ? WHERE id = ?",
                 (note[:300], db.now(), req["id"]))
    conn.execute("UPDATE members SET despawned_at = ?, wake = 0 WHERE handle = ? AND despawned_at IS NULL",
                 (db.now(), p.get("handle")))
    update_card(conn, p.get("card_id"), status="failed", note=note[:200])


def setup_approved(conn, a: dict) -> None:
    """One of a spawn's setup cards approved (inside the caller's transaction): the others close."""
    req = _waiting(conn, a["id"])
    if req is not None:
        _close_others(conn, req, a["id"])


def setup_ended(conn, a: dict, state: str) -> None:
    """A spawn's setup card denied or expired (approvals._end, inside its transaction): the spawn ends, and the
    other owners' cards close."""
    req = _waiting(conn, a["id"])
    if req is None:
        return
    who = board.member(conn, a["person_id"])["handle"]
    _end_spawn(conn, req, f"@{who} turned down its setup" if state == "denied" else
               "nobody approved its setup in time")
    _close_others(conn, req, a["id"])


def setup_ran(conn, a: dict, failed: str | None) -> None:
    """A spawn's setup card approved and its calls run (v1/approvals.run_setup, inside a transaction): one that
    was refused ends the spawn, saying which; else it goes once its machine's health has what it needs."""
    req = _waiting(conn, a["id"])
    if req is None:
        return
    if failed:
        _end_spawn(conn, req, f"its setup failed: {failed}")
        return
    p = db.loads(req["params"], {}) or {}
    p["setup"] = {**p.get("setup", {}), "ran": True}
    conn.execute("UPDATE requests SET params = ?, updated_at = ? WHERE id = ?",
                 (db.dumps(jobparams.params("spawn", p)), db.now(), req["id"]))
    update_card(conn, p.get("card_id"), note=f"Setting up on {req['machine']}: waiting for its node to install "
                                             "what it needs")
    release(conn, a["workspace_id"], req["machine"])


def release(conn, workspace_id: int, machine: str) -> list[int]:
    """The spawns on this machine whose setup ran and whose required node dependencies are all `ok` in its health
    now: their jobs go (inside the caller's transaction; node health's report calls it). Their ids."""
    went = []
    for r in conn.execute(f"""{names.JOBS} WHERE kind = 'spawn' AND status = 'setup'
                             AND {names.machine_is('machine_id')} AND workspace_id = ? ORDER BY id""", (machine,
                                                                                                        workspace_id)).fetchall():
        p = db.loads(r["params"], {}) or {}
        if not (p.get("setup") or {}).get("ran"):
            continue
        entry = extension_releases.catalogue(conn, workspace_id=workspace_id,
                                             only=(p["profile"], p["profile_version"])).get(p["profile"])
        if entry is None:
            _end_spawn(conn, r, f"the {p['profile']} profile ({p['profile_version']}) left the catalogue")
            continue
        if dependencies.blocking(dependencies.for_spawn(dependencies.Checker(conn, workspace_id, index=False),
                                                        entry.manifest, machine, p["handle"])):
            continue
        conn.execute("UPDATE requests SET status = 'queued', updated_at = ? WHERE id = ?", (db.now(), r["id"]))
        _set_up(conn, p.get("card_id"))
        went.append(r["id"])
    return went


def _set_up(conn, message_id: int | None) -> None:
    """A spawn card whose setup is done: spawning again, its post's first paragraph alone."""
    row = conn.execute("SELECT body FROM messages WHERE id = ? AND kind = 'spawn'", (message_id or 0,)).fetchone()
    if row is None:
        return
    update_card(conn, message_id, status="spawning", note=None)
    conn.execute("UPDATE messages SET body = ? WHERE id = ?", ((row["body"] or "").split("\n\n", 1)[0], message_id))


def install_failed(conn, job, message: str | None) -> None:
    """An `extension.install` job failed: a spawn on that machine whose setup ran and is waiting for that
    extension ends, saying so (inside the caller's transaction)."""
    ext = (db.loads(job["params"], {}) or {}).get("id")
    if not ext or not job["machine"]:
        return
    for r in conn.execute(f"""{names.JOBS} WHERE kind = 'spawn' AND status = 'setup'
                             AND {names.machine_is('machine_id')} AND workspace_id = ?""", (job["machine"],
                                                                                            job["workspace_id"])).fetchall():
        p = db.loads(r["params"], {}) or {}
        if (p.get("setup") or {}).get("ran") and ext in _needed(conn, r):
            _end_spawn(conn, r, f"installing {ext} on {job['machine']} failed: {message or 'its node said no'}")


def _needed(conn, req) -> set[str]:
    """What a waiting spawn needs installed: its profile, and its required dependencies, from its profile's version."""
    p = db.loads(req["params"], {}) or {}
    entry = extension_releases.catalogue(conn, workspace_id=req["workspace_id"],
                                         only=(p.get("profile"), p.get("profile_version"))).get(p.get("profile"))
    return {p["profile"], *(i for i, d in entry.manifest.dependencies.items() if not d.optional)} if entry else set()


def spawn_request(conn, rid: int):
    r = conn.execute(f"{names.JOBS} WHERE id = ? AND kind = 'spawn'", (rid,)).fetchone()
    if r is None or r["status"] not in ("queued", "running"):
        raise SpawnError(f"request {rid} isn't a spawn in progress")
    return r


def ready(conn, rid: int) -> int | None:
    """The Mac set it up: mention it where its card is (the channel, or the card's thread) and close the request.
    Its first session starts on
    the task the /spawn gave it (and reports back to whoever spawned it), or else says hello. A spawn whose
    settings the registry can't keep fails, its card saying why (MB-587): None then."""
    r = spawn_request(conn, rid)
    p = db.loads(r["params"], {})
    # it wakes on that machine from now on, in the folder and on the model the /spawn gave it, before its
    # hello: core's wakes take them from here (MB-349)
    member_id = board.member_by_handle(conn, p["handle"])["id"]
    try:
        agent_registry.from_spawn(conn, member_id, r["machine"], p["dir"], p["harness"], p.get("model"),
                                  p.get("profile"), p.get("resident") if p.get("profile") else None)
    except agent_registry.Invalid as e:
        _end_spawn(conn, r, f"@{p['handle']} was set up on {r['machine']}, but nothing would wake it: {e}")
        return None
    conn.execute("UPDATE members SET wake = 1, wake_machine_id = ? WHERE id = ?",
                 (names.known_machine(conn, r["machine"]), member_id))
    if p.get("profile"):
        seed_memory(conn, r, p, member_id)
    where = f"{TYPES.get(p['harness'], p['harness'])} on {r['machine']}, working in `{p['dir']}`"
    if p.get("task"):
        by = board.member(conn, p["spawned_by"])["handle"]
        hello = (f"@{p['handle']} you've just been spawned by @{by} to take one part of the work: {where}.\n\n"
                 f"**Your task:**\n{p['task']}\n\n"
                 f"Start on it now, without saying hello first. Stay inside your part. When it's done (or you're "
                 f"blocked), reply here with the result and @{by}: that's how they hear.")
    else:
        hello = (f"@{p['handle']} you've just been spawned: {where}. "
                 "Say hello here in one line: who you are and what you can help with.")
    mid = board.post(conn, p["channel_id"], p["spawned_by"], hello, in_thread=_card_thread(conn, p))
    conn.execute("UPDATE requests SET status = 'done', message = ?, result = ?, updated_at = ? WHERE id = ?",
                 (f"@{p['handle']} is ready", db.dumps({"message_id": mid}), db.now(), rid))
    update_card(conn, p.get("card_id"), status="ready")
    return mid


def seed_memory(conn, req, p: dict, member_id: int) -> int:
    """An agent's first ready() from a profile (AP6, MB-404; thread 7431 [13456]): the profile's `[agent] memory`
    folder copied into the agent's own core memories (memory.seed, the agent's), one per .md file in it, its text as
    written, the first SEED_FILES by path (one over SEED_BYTES left out), and agent_settings.memory_seed set to
    `<profile>@<version>` either way. Once: never on a later spawn, a bring-back or an upgrade, nor for an agent
    already made from a profile before (an earlier spawn of it that's done). Its folder and its harness's own memory
    are left alone. How many it copied (inside the caller's transaction)."""
    earlier = conn.execute(f"""SELECT params FROM requests WHERE kind = 'spawn' AND status = 'done' AND id <> ?
                               AND {db.json_text('params', 'handle')} = ?""", (req["id"], p["handle"])).fetchall()
    if any((db.loads(x["params"], {}) or {}).get("profile") for x in earlier):
        return 0
    seeded = conn.execute("""UPDATE agent_settings SET memory_seed = ? WHERE member_id = ? AND memory_seed IS NULL
                             RETURNING member_id""", (f"{p['profile']}@{p['profile_version']}", member_id)).fetchone()
    if seeded is None:
        return 0
    entry = extension_releases.catalogue(conn, workspace_id=req["workspace_id"], held=True,
                                         only=(p["profile"], p["profile_version"])).get(p["profile"])
    folder = entry.manifest.agent.memory if entry is not None and entry.manifest.agent is not None else None
    if not folder or entry.manifest.binary:
        return 0
    try:
        files = extension_releases._unpack(extension_releases.package(conn, entry), top=False,
                                           what=f"{p['profile']} {p['profile_version']}")[0]
    except (tarfile.TarError, EOFError, extension_releases.ReleaseError) as e:
        log.warning("spawn: @%s's memory wasn't seeded from %s: %s", p["handle"], p["profile"], e)
        return 0
    copied = 0
    for path in sorted(x for x in files if x.startswith(folder.rstrip("/") + "/") and x.endswith(".md"))[:SEED_FILES]:
        text = files[path].decode("utf-8", "replace").strip()
        if len(files[path]) > SEED_BYTES or not text:
            log.warning("spawn: %s's %s isn't a memory for @%s: %s", p["profile"], path, p["handle"],
                        f"over {SEED_BYTES} bytes" if text else "empty")
            continue
        memory.seed(conn, member_id, req["workspace_id"], text)
        copied += 1
    return copied


def failed(conn, req, message: str | None, result=None) -> None:
    """The Mac couldn't set it up: the card says why. A profile its node doesn't have (`{"profile_missing":
    id}`: not installed, or not in its node-allow.toml) says how to add it there."""
    missing = result.get("profile_missing") if isinstance(result, dict) else None
    if isinstance(missing, str) and extension_releases.NAME.match(missing):
        message = (f"{req['machine']} doesn't have the {missing} profile: install it with `pointman add {missing}` "
                   "on that machine, then bring the agent back")
    update_card(conn, (db.loads(req["params"], {}) or {}).get("card_id"), status="failed", note=(message or "")[:200])


def profile_avatar(conn, ctx, rid: int) -> None:
    """A profile's face for the agent spawned from it (its manifest's `avatar`, from its package), stored
    as generated ones are: a 512 px WebP. Only for an agent with no face yet; a missing or broken image
    leaves it without. It writes to storage, so never inside a transaction."""
    r = conn.execute("SELECT params FROM requests WHERE id = ? AND kind = 'spawn'", (rid,)).fetchone()
    p = (db.loads(r["params"], {}) or {}) if r else {}
    m = board.member_by_handle(conn, p["handle"]) if p.get("profile") and p.get("handle") else None
    if m is None or m["avatar_sha"] or getattr(ctx, "storage", None) is None:
        return
    ws = workspace_of(conn, p.get("spawned_by") or m["id"], p.get("channel_id"))
    got = profiles(conn, ctx, ws).get(p["profile"])
    made = got[0] if got else None
    if made is None or not made.agent.avatar or made.extension.version != p.get("profile_version"):
        return
    try:
        data = extension_releases.package_file(conn, ws, p["profile"], p["profile_version"], made.agent.avatar)
        if data is not None:
            avatars.store(conn, ctx.storage, m["id"], avatars.square(data))
    except Exception as e:  # noqa: BLE001 - a face (a bad image, storage down) never fails the spawn
        log.warning("spawn: @%s has no face from the %s profile: %s", p["handle"], p["profile"], e)


def update_card(conn, message_id: int | None, **changes) -> None:
    """Update a spawn card's state (the apps redraw it)."""
    row = conn.execute("SELECT meta FROM messages WHERE id = ? AND kind = 'spawn'", (message_id or 0,)).fetchone()
    if row is None:
        return
    meta = db.loads(row["meta"], {}) or {}
    meta["spawn"] = {**(meta.get("spawn") or {}), **changes}
    card = meta["spawn"]
    # Plain-text clients and previews see the same outcome as the rendered card.
    body = None
    if card.get("status") == "failed":
        body = f"⚠️ Couldn't start **{card['handle']}**: {card.get('note') or 'its setup failed'}"
    elif card.get("status") == "ready":
        body = f"✅ **{card['handle']}** is ready: {card.get('label') or card.get('type')} on {card.get('machine')}."
    elif card.get("status") == "despawned":
        body = f"🛑 Despawned **{card['handle']}**: no more sessions; its posts stay."
    conn.execute("UPDATE messages SET meta = ?, body = COALESCE(?, body), updated_at = ? WHERE id = ?",
                 (db.dumps(meta), body, db.now(), message_id))


def despawn(conn, actor_id: int, name: str, *, channel_id: int | None = None, in_thread: int | None = None) -> dict:
    """Take a spawned agent away: no more sessions (its machine drops it from wake.toml), its token
    revoked, its posts kept. A person can despawn any spawned agent; an agent only those it spawned. Its card goes in
    `channel_id` (or in_thread's thread), else where the agent's spawn card is. With a spawn card the actor can see
    (MB-1152), that card becomes the despawned one in place instead, and the returned post is one quiet line in its
    thread."""
    handle = name.strip().lstrip("@")
    handle = handle.lower() if re.fullmatch(r"[A-Za-z0-9_-]*", handle) else board.slug_of(handle)   # "Atlas [Grokbot]"
    m = board.member_by_handle(conn, handle)
    if m is None or m["spawned_by"] is None:
        raise SpawnError(f"@{handle} wasn't spawned from the board, so it can't be despawned")
    if m["despawned_at"] is not None:
        raise SpawnError(f"@{handle} has already been despawned")
    actor, spawner = board.member(conn, actor_id), board.member(conn, m["spawned_by"])
    if actor["kind"] != "human" and m["spawned_by"] != actor_id:
        raise SpawnError(f"@{handle} was spawned by @{spawner['handle']}: only "
                         + ("a person can despawn it" if spawner["kind"] == "human"
                            else f"@{spawner['handle']} or a person can despawn it"))
    spawned = conn.execute(f"SELECT params FROM requests WHERE kind = 'spawn' AND {db.json_text('params', 'handle')} = ? "
                           "ORDER BY id DESC LIMIT 1", (handle,)).fetchone()
    p = db.loads(spawned["params"], {}) if spawned else {}
    # its newest card, which becomes the despawned one where it is: one quiet line in its thread, no new card
    own = conn.execute("SELECT id, channel_id, in_thread FROM messages WHERE id = ? AND kind = 'spawn' AND deleted = 0",
                       (p.get("card_id") or 0,)).fetchone()
    if own is not None and board.can_see(conn, board.channel(conn, own["channel_id"]), actor_id):
        update_card(conn, own["id"], status="despawned")
        mid = board.post(conn, own["channel_id"], actor_id, f"Despawned by @{actor['handle']} · its posts stay",
                         in_thread=own["in_thread"] or own["id"], meta={"despawned": handle})
        rid = _take_away(conn, m, actor)
        return {"handle": handle, "machine": m["spawned_machine"], "message_id": mid, "request_id": rid,
                "channel_id": own["channel_id"], "in_thread": own["in_thread"] or own["id"], "card_id": own["id"]}
    if channel_id is None:
        if not p.get("channel_id"):
            raise SpawnError(f"say which channel @{handle}'s despawn card goes in: its id (ch_N)")
        channel_id, in_thread = p["channel_id"], _card_thread(conn, p)
    if not board.can_see(conn, board.channel(conn, channel_id), actor_id):
        raise SpawnError("that's someone else's DM")
    card = {"handle": handle, "machine": m["spawned_machine"], "status": "despawned", "by": actor["handle"]}
    mid = board.post(conn, channel_id, actor_id, f"🛑 Despawned **{handle}**: no more sessions; its posts stay.",
                     in_thread=in_thread, kind="spawn", meta={"spawn": card})
    rid = _take_away(conn, m, actor)
    return {"handle": handle, "machine": m["spawned_machine"], "message_id": mid, "request_id": rid,
            "channel_id": channel_id, "in_thread": board.message(conn, mid)["in_thread"]}


def _card_thread(conn, p: dict) -> int | None:
    """The thread a spawn's card is a reply in (a spawn job's params), where its agent's hello goes: None for a card
    in the channel itself, or a card that's gone."""
    row = conn.execute("SELECT in_thread FROM messages WHERE id = ?", (p.get("card_id") or 0,)).fetchone()
    return row["in_thread"] if row else None


def _take_away(conn, m, actor) -> int:
    """A despawn itself: no more wakes, its token revoked, and its machine told (the 'despawn' job, which
    drops its token file and closes its session). The job's id."""
    t = db.now()
    conn.execute("UPDATE members SET despawned_at = ?, despawned_by = ?, wake = 0 WHERE id = ?", (t, actor["id"], m["id"]))
    conn.execute("DELETE FROM tokens WHERE member_id = ?", (m["id"],))
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at,
                                                 updated_at) VALUES ('despawn', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (db.dumps(jobparams.params("despawn", {"handle": m["handle"]})), actor["handle"], actor["id"],
                         names.known_machine(conn, m["spawned_machine"]),
                         node_binding.workspace_for(conn, m["spawned_machine"], m["id"]), t, t)).fetchone()[0]


def never_started(conn, member_id: int, error: str | None) -> int | None:
    """One of its runs failed: if the agent was spawned and hasn't said a word since (Claude Code didn't
    know the model it was spawned on: James, thread 1018 [5839]), it's despawned, so no list offers it,
    its card says why it couldn't start, and @board tells whoever spawned it, with the /spawn that brings
    it back. The alert's id, or None for any other agent or run."""
    from . import audit, thread_status

    m = board.member(conn, member_id)
    if m["kind"] != "agent" or m["spawned_by"] is None or m["despawned_at"] is not None:
        return None
    row = conn.execute(f"""SELECT params FROM requests WHERE kind = 'spawn' AND status = 'done'
                           AND {db.json_text('params', 'handle')} = ? ORDER BY id DESC LIMIT 1""",
                       (m["handle"],)).fetchone()
    p = db.loads(row["params"], {}) if row else {}
    card = conn.execute("SELECT created_at FROM messages WHERE id = ? AND kind = 'spawn'",
                        (p.get("card_id") or 0,)).fetchone()
    if card is None or conn.execute("SELECT 1 FROM messages WHERE author_id = ? AND created_at >= ? LIMIT 1",
                                    (member_id, card["created_at"])).fetchone():
        return None
    me = thread_status.board_member(conn)
    if me is None:
        return None
    why = " ".join((error or "its first session failed before it started work").split())
    _take_away(conn, m, board.member(conn, me))
    update_card(conn, p["card_id"], status="failed", note=why[:200])
    audit.record(conn, me, "agent.despawn", f"@{m['handle']}", {"why": why[:200]})
    kind, model = p.get("harness") or "claude", p.get("model")
    # bringing it back with no model keeps this one, so the way back names another: the nearest it knows
    again = f"/spawn {m['handle']}" + (f" {kind}:{_nearest(conn, kind, model) or '<model>'}" if model else "")
    spawner = board.member(conn, p["spawned_by"])
    return board.post(conn, p["channel_id"], me,
                      f"⚠️ @{spawner['handle']} **{m['handle']}** couldn't start: {why[:300]}\n\n"
                      f"It's despawned, so it's off the lists. `{again}` brings it back"
                      + (" on another model." if model else "."), in_thread=_card_thread(conn, p))


def _nearest(conn, kind: str, model: str) -> str | None:
    """The model this harness knows that's nearest what was typed: `sonnet-5.5` → claude-sonnet-5-5 once
    a machine has run it, else sonnet."""
    known = {re.sub(r"^claude-", "", k): k for k in models(conn).get(kind, [])}
    near = difflib.get_close_matches(re.sub(r"^claude-", "", model.lower().replace(".", "-")), list(known), n=1,
                                     cutoff=0)
    return known[near[0]] if near else None
