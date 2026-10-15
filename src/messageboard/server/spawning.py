"""New agents from the board: a post that's `/spawn <name> <type> [machine] [folder]` (by a person in
the apps or an agent over MCP) makes one, and `/despawn <name>` takes one away. Besides a post, only
`pointman spawn|despawn` (an owner or admin, through POST …/commands/run: from_terminal) does it, and
it posts the card all the same, so the card always shows who asked.

The board makes the member and asks that machine's Mac agent to set it up (a folder, its own board
token, a place in wake.toml: the 'spawn' request). When the Mac says it's ready, the board mentions
the new agent in the thread, which starts its first session: it says hello there. Every session
runs on its CLI's own login (the subscription), never an API key.

Each spawn and despawn is a card in the thread (a post of kind 'spawn', meta['spawn']: the agent,
its type and machine, and its state: spawning, ready, failed or despawned), which the apps draw.
Who may despawn: a person, any spawned agent; an agent, only those it spawned itself (so agents a
person spawned are theirs to remove). Its posts stay; its token and wake entry go.

A machine runs a type when its node has the client installed (James, thread 10399 [10869]: no allow list, clients
are extensions): its node says which on the stream, and a /spawn for one it hasn't got is refused here, saying
`pm add <client> --nodes <machine>`. A node that hasn't said decides itself.

A type can name its model (`claude:haiku`), and the "/" menu suggests the ones its client knows
(models). A spawned agent whose run fails before it has said a word (a model Claude Code doesn't know)
is despawned, its card says why, and @board tells whoever spawned it (never_started).
"""

import difflib
import re

from . import agent_registry, board, db

TYPES = {"claude": "Claude Code", "codex": "Codex CLI", "gemini": "Gemini CLI"}
ALIASES = {"claude-code": "claude", "claudecode": "claude", "cc": "claude", "codex-cli": "codex",
           "gemini-cli": "gemini"}
HANDLE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")
# a client's own names for the latest of each model (`claude --help`: "an alias for the latest model");
# the full names /spawn suggests come from what the machines have run (models)
LATEST = {"claude": ["fable", "opus", "sonnet", "haiku"]}
RUN_MODEL = re.compile(r"^[a-z0-9][a-z0-9.-]{0,99}$")     # as clients report them: not "<synthetic>" or "?"


class SpawnError(board.BoardError):
    pass


# the coding clients the stream nodes on a machine have installed, or None when its node hasn't said (app.py sets it
# to Streams.clients_on)
stream_clients = lambda machine: None  # noqa: E731


def missing_client(machine: str | None, client: str | None) -> str | None:
    """The client (as TYPES calls it) an agent of this type needs and its machine's node says it hasn't got; None
    when it has, or hasn't said."""
    have, client = stream_clients(machine), client or "claude"
    return None if have is None or client in have else TYPES.get(client, client)


def add_hint(client: str | None, machine: str | None) -> str:
    """How to install a client there: `pm add codex --nodes nixos`."""
    return f"`pm add {client or 'claude'} --nodes {machine}`"


def machines(conn) -> list[str]:
    """Computers whose Mac agent has checked in, most recently seen first."""
    return [r[0] for r in conn.execute("SELECT machine FROM machine_sessions GROUP BY machine "
                                       "ORDER BY MAX(seen_at) DESC")]


def models(conn, days: int = 30, limit: int = 8) -> dict[str, list[str]]:
    """What /spawn suggests after a type and a colon (`claude:` …), by type: its client's names for the
    latest of each model, then the full names that client has run on the machines in the last 30 days
    (their usage), most recently run first (James, thread 1018 [5839]). Suggestions, not a check: a
    model no one has run yet still spawns, and an agent that can't start on it is dropped
    (never_started)."""
    ran: dict[str, list[str]] = {kind: [] for kind in TYPES}
    for tool, model in conn.execute("SELECT tool, model FROM usage WHERE hour > ? GROUP BY tool, model "
                                    "ORDER BY MAX(hour) DESC", (db.now() - days * 86400,)):
        names = ran.get(ALIASES.get(tool, tool))
        if names is not None and RUN_MODEL.match(model or ""):
            names.append(model)
    return {kind: LATEST.get(kind, []) + [m for m in ran[kind] if m not in LATEST.get(kind, [])][:limit]
            for kind in TYPES}


def type_choices(conn) -> list[str]:
    """/spawn's type as the apps suggest it: each type, then each with a model (`claude:opus`)."""
    return [*TYPES, *(f"{kind}:{m}" for kind, names in models(conn).items() for m in names)]


HOME = re.compile(r"^/(?:Users|home)/[^/]+(?=/|$)")
NOT_A_PROJECT = re.compile(r"^(?:/private)?/(?:tmp|var/folders)(?:/|$)|/scratchpad(?:/|$)|^~(?:/\.|$)")


def folders(conn, limit: int = 20) -> tuple[list[str], dict[str, list[str]]]:
    """What /spawn's folder suggests: the folders sessions have worked in, as ~ paths, most used first
    (all machines together, then each known machine's own), leaving out temporary and hidden ones and
    the home folder itself."""
    used: dict[str, dict[str, list[float]]] = {}
    sessions: set[str] = set()                    # each session once, though it's a member and reported too
    for machine, cwd, t, session in conn.execute(
            """SELECT machine, cwd, COALESCE(session_seen, last_seen, created_at), session_id FROM members
               WHERE cwd IS NOT NULL AND machine IS NOT NULL
               UNION ALL SELECT machine, cwd, seen_at, session_id FROM machine_sessions WHERE cwd IS NOT NULL"""):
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


def parse(text: str) -> tuple[str, ...] | None:
    """'/spawn thumbs codex studio' -> ('spawn', 'thumbs', 'codex', 'studio', None); a last part that
    starts with ~ or / is its folder ('/spawn thumbs claude ~/work/x' -> (…, None, '~/work/x'));
    '/despawn thumbs' -> ('despawn', 'thumbs'); None if the post is neither. Only the first line is
    the command: a /spawn's other lines are the new agent's task (see brief)."""
    parts = text.strip().split("\n", 1)[0].split()
    if not parts or parts[0] not in ("/spawn", "/despawn"):
        return None
    if parts[0] == "/despawn":
        if len(parts) != 2:
            raise SpawnError("usage: /despawn <name>")
        return "despawn", parts[1]
    if len(parts) < 2:
        raise SpawnError("usage: /spawn <name> <claude|codex|gemini> [machine] [~/folder]")
    # the type can be left out when bringing an agent back: it keeps its own (James, 1018 [2457])
    typed = len(parts) > 2 and parts[2].split(":", 1)[0].lower() in {*TYPES, *ALIASES}
    kind, rest = (parts[2], parts[3:]) if typed else (None, parts[2:])
    at = next((i for i, w in enumerate(rest) if w.startswith(("~", "/"))), len(rest))
    return "spawn", parts[1], kind, " ".join(rest[:at]) or None, " ".join(rest[at:]) or None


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


def run(conn, actor_id: int, text: str, *, thread_id: int | None, channel_id: int | None = None) -> int | None:
    """A post that's a /spawn or /despawn does that instead of being posted: returns its card's id,
    or None if the text is an ordinary post."""
    parsed = parse(text or "")
    if parsed is None:
        return None
    from . import audit

    if parsed[0] == "despawn":
        out = despawn(conn, actor_id, parsed[1], thread_id=thread_id, channel_id=channel_id)
        audit.record(conn, actor_id, "agent.despawn", f"@{parsed[1].lstrip('@').lower()}")
        return out["message_id"]
    out = spawn(conn, actor_id, parsed[1], parsed[2], machine=parsed[3], folder=parsed[4], thread_id=thread_id,
                channel_id=channel_id, task=brief(text))
    audit.record(conn, actor_id, "agent.spawn", f"@{out['handle']}",
                 {"type": out["type"], "machine": out["machine"], "dir": out["dir"], "thread": thread_id})
    return out["message_id"]


def from_terminal(conn, actor_id: int, text: str) -> str:
    """`pointman spawn|despawn` (James, thread 2255 [3327]: the CLI and the "/" commands alike): as if
    posted, but with no thread, so a new agent's card starts its own in #general, where it says hello.
    What to tell the person. Inside the caller's transaction."""
    from . import audit

    parsed = parse(text or "")
    if parsed is None:
        raise SpawnError("/spawn or /despawn")
    if parsed[0] == "despawn":
        out = despawn(conn, actor_id, parsed[1])
        audit.record(conn, actor_id, "agent.despawn", f"@{out['handle']}")
        return f"Despawned **{out['handle']}**: no more sessions on {out['machine']}; its posts stay."
    out = spawn(conn, actor_id, parsed[1], parsed[2], machine=parsed[3], folder=parsed[4], task=brief(text))
    audit.record(conn, actor_id, "agent.spawn", f"@{out['handle']}",
                 {"type": out["type"], "machine": out["machine"], "dir": out["dir"], "via": "terminal"})
    return (f"Spawning **{out['handle']}**: {out['label']} on {out['machine']}, working in `{out['dir']}`. "
            f"It says hello in #general, in \"New agent: {out['handle']}\".")


def spawn(conn, spawner_id: int, name: str, kind: str | None, *, machine: str | None = None, folder: str | None = None,
          thread_id: int | None = None, channel_id: int | None = None, task: str | None = None) -> dict:
    handle = name.strip().lstrip("@").lower()
    if not HANDLE.match(handle):
        raise SpawnError(f"{name!r} can't be a handle: lowercase letters, digits, - and _ (up to 32)")
    existing = board.member_by_handle(conn, handle)
    if existing is not None:
        # a despawned agent comes back under its name, posts and all (editor, thread 1018 [2442]): a
        # person can bring back any, an agent only one it spawned, as with despawning
        if existing["kind"] != "agent" or existing["despawned_at"] is None:
            raise SpawnError(f"@{handle} already exists")
        if board.member(conn, spawner_id)["kind"] != "human" and existing["spawned_by"] != spawner_id:
            raise SpawnError(f"@{handle} was spawned by someone else: a person can bring it back")
    # brought back: what it was spawned as (type, folder) unless the /spawn says otherwise
    prev = {}
    if existing is not None:
        row = conn.execute(f"""SELECT params FROM requests WHERE kind = 'spawn' AND {db.json_text('params', 'handle')} = ?
                               ORDER BY id DESC LIMIT 1""", (handle,)).fetchone()
        prev = db.loads(row["params"], {}) if row else {}
    # the type may name its model, `claude:haiku` (James, thread 2484 [4732]: small models for small work);
    # brought back without one, it keeps the model it had
    kind, _, model = (kind or "").partition(":")
    model = model.strip() or prev.get("model")
    if model and not agent_registry.MODEL.match(model):
        raise SpawnError(f"model {model!r}: a model's name, like haiku or claude-sonnet-5-5")
    kind = kind or prev.get("type")
    if not kind:
        raise SpawnError(f"usage: /spawn <name> <type> [machine] [~/folder], a new agent's type one of "
                         f"{', '.join(TYPES)}")
    kind = ALIASES.get(kind.strip().lower(), kind.strip().lower())
    if kind not in TYPES:
        raise SpawnError(f"type {kind!r}: one of {', '.join(TYPES)}")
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
    else:
        machine = known[0]
    if missing := missing_client(machine, kind):
        raise SpawnError(f"{machine} doesn't have {missing}: {add_hint(kind, machine)} installs it, then spawn again")
    folder = (folder or "").strip() or prev.get("dir") or f"~/agents/{handle}"
    if thread_id is not None:
        root = board.message(conn, thread_id)
        thread_id, channel_id = root["thread_id"] or root["id"], root["channel_id"]
        if not board.can_see(conn, board.channel(conn, channel_id), spawner_id):
            raise SpawnError("that's someone else's DM")
    else:
        channel_id = channel_id or board.resolve_channel(conn, "#general", spawner_id)["id"]
    label = TYPES[kind] + (f" ({model})" if model else "")
    spawner = board.member(conn, spawner_id)
    db.ensure_member(conn, handle, handle.replace("-", " ").replace("_", " ").title(), "agent",
                     f"{label} on {machine}, in {folder} (spawned by @{spawner['handle']})")
    conn.execute("UPDATE members SET spawned_by = ?, spawned_machine = ?, despawned_at = NULL WHERE handle = ?",
                 (spawner_id, machine, handle))
    back = existing is not None
    if back:
        conn.execute("UPDATE members SET description = ? WHERE handle = ?",
                     (f"{label} on {machine}, in {folder} (brought back by @{spawner['handle']})", handle))
    status = (f"⏳ Bringing **{handle}** back: {label} on {machine}, working in `{folder}`." if back else
              f"⏳ Spawning **{handle}**: {label} on {machine}, working in `{folder}`.")
    card = {"handle": handle, "type": kind, "label": label, "machine": machine, "dir": folder,
            "status": "spawning", "by": spawner["handle"], **({"model": model} if model else {}),
            **({"task": task[:300]} if task else {})}
    mid = board.post(conn, channel_id, spawner_id, status, thread_id=thread_id, kind="spawn", meta={"spawn": card},
                     title=None if thread_id else f"New agent: {handle}")
    thread_id = thread_id or mid
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                          VALUES ('spawn', ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (db.dumps({"handle": handle, "type": kind, "dir": folder, "thread_id": thread_id,
                                  "channel_id": channel_id, "spawned_by": spawner_id, "card_id": mid,
                                  **({"model": model} if model else {}), **({"task": task} if task else {})}),
                        spawner["handle"], spawner_id, machine, t, t)).fetchone()[0]
    return {"handle": handle, "type": kind, "label": label, "machine": machine, "dir": folder,
            "thread_id": thread_id, "message_id": mid, "request_id": rid}


def spawn_request(conn, rid: int):
    r = conn.execute("SELECT * FROM requests WHERE id = ? AND kind = 'spawn'", (rid,)).fetchone()
    if r is None or r["status"] not in ("queued", "running"):
        raise SpawnError(f"request {rid} isn't a spawn in progress")
    return r


def ready(conn, rid: int) -> int:
    """The Mac set it up: mention it in the thread and close the request. Its first session starts on
    the task the /spawn gave it (and reports back to whoever spawned it), or else says hello."""
    r = spawn_request(conn, rid)
    p = db.loads(r["params"], {})
    # it wakes on that machine from now on, in the folder and on the model the /spawn gave it, before its
    # hello: core's wakes take them from here (MB-349)
    member_id = board.member_by_handle(conn, p["handle"])["id"]
    conn.execute("UPDATE members SET wake = 1, wake_machine = ? WHERE id = ?", (r["machine"], member_id))
    agent_registry.from_spawn(conn, member_id, r["machine"], p["dir"], p["type"], p.get("model"))
    where = f"{TYPES.get(p['type'], p['type'])} on {r['machine']}, working in `{p['dir']}`"
    if p.get("task"):
        by = board.member(conn, p["spawned_by"])["handle"]
        hello = (f"@{p['handle']} you've just been spawned by @{by} to take one part of the work: {where}.\n\n"
                 f"**Your task:**\n{p['task']}\n\n"
                 f"Start on it now, without saying hello first. Stay inside your part. When it's done (or you're "
                 f"blocked), reply here with the result and @{by}: that's how they hear.")
    else:
        hello = (f"@{p['handle']} you've just been spawned: {where}. "
                 "Say hello here in one line: who you are and what you can help with.")
    mid = board.post(conn, p["channel_id"], p["spawned_by"], hello, thread_id=p["thread_id"])
    conn.execute("UPDATE requests SET status = 'done', message = ?, result = ?, updated_at = ? WHERE id = ?",
                 (f"@{p['handle']} is ready", db.dumps({"message_id": mid}), db.now(), rid))
    update_card(conn, p.get("card_id"), status="ready")
    return mid


def failed(conn, req, message: str | None) -> None:
    """The Mac couldn't set it up: the card says why."""
    update_card(conn, (db.loads(req["params"], {}) or {}).get("card_id"), status="failed", note=(message or "")[:200])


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
    conn.execute("UPDATE messages SET meta = ?, body = COALESCE(?, body), updated_at = ? WHERE id = ?",
                 (db.dumps(meta), body, db.now(), message_id))


def moved(conn, p: dict, machine: str, folder: str) -> None:
    """Its spawn goes again in another folder (spawn_folders.py): its card and description say where."""
    update_card(conn, p.get("card_id"), status="spawning", dir=folder, note=None)
    m = board.member_by_handle(conn, p["handle"])
    label = TYPES.get(p.get("type"), p.get("type") or "") + (f" ({p['model']})" if p.get("model") else "")
    by = board.member(conn, p["spawned_by"])["handle"]
    conn.execute("UPDATE members SET description = ? WHERE id = ?",
                 (f"{label} on {machine}, in {folder} (spawned by @{by})", m["id"]))


def despawn(conn, actor_id: int, name: str, *, thread_id: int | None = None, channel_id: int | None = None) -> dict:
    """Take a spawned agent away: no more sessions (its machine drops it from wake.toml), its token
    revoked, its posts kept. A person can despawn any spawned agent; an agent only those it spawned."""
    handle = name.strip().lstrip("@").lower()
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
    if thread_id is not None:
        root = board.message(conn, thread_id)
        thread_id, channel_id = root["thread_id"] or root["id"], root["channel_id"]
    else:
        spawned = conn.execute(f"SELECT params FROM requests WHERE kind = 'spawn' AND {db.json_text('params', 'handle')} = ? "
                               "ORDER BY id DESC LIMIT 1", (handle,)).fetchone()
        p = db.loads(spawned["params"], {}) if spawned else {}
        thread_id, channel_id = p.get("thread_id"), p.get("channel_id")
        channel_id = channel_id or board.resolve_channel(conn, "#general", actor_id)["id"]
    if not board.can_see(conn, board.channel(conn, channel_id), actor_id):
        raise SpawnError("that's someone else's DM")
    card = {"handle": handle, "machine": m["spawned_machine"], "status": "despawned", "by": actor["handle"]}
    mid = board.post(conn, channel_id, actor_id, f"🛑 Despawned **{handle}**: no more sessions; its posts stay.",
                     thread_id=thread_id, kind="spawn", meta={"spawn": card},
                     title=None if thread_id else f"Despawned: {handle}")
    rid = _take_away(conn, m, actor)
    return {"handle": handle, "machine": m["spawned_machine"], "message_id": mid, "request_id": rid,
            "thread_id": thread_id or mid}


def _take_away(conn, m, actor) -> int:
    """A despawn itself: no more wakes, its token revoked, and its machine told (the 'despawn' job, which
    drops its token file and closes its session). The job's id."""
    t = db.now()
    conn.execute("UPDATE members SET despawned_at = ?, wake = 0 WHERE id = ?", (t, m["id"]))
    conn.execute("DELETE FROM tokens WHERE member_id = ?", (m["id"],))
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                           VALUES ('despawn', ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (db.dumps({"handle": m["handle"]}), actor["handle"], actor["id"], m["spawned_machine"],
                         t, t)).fetchone()[0]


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
    kind, model = p.get("type") or "claude", p.get("model")
    # bringing it back with no model keeps this one, so the way back names another: the nearest it knows
    again = f"/spawn {m['handle']}" + (f" {kind}:{_nearest(conn, kind, model) or '<model>'}" if model else "")
    spawner = board.member(conn, p["spawned_by"])
    return board.post(conn, p["channel_id"], me,
                      f"⚠️ @{spawner['handle']} **{m['handle']}** couldn't start: {why[:300]}\n\n"
                      f"It's despawned, so it's off the lists. `{again}` brings it back"
                      + (" on another model." if model else "."), thread_id=p["thread_id"])


def _nearest(conn, kind: str, model: str) -> str | None:
    """The model this client knows that's nearest what was typed: `sonnet-5.5` → claude-sonnet-5-5 once
    a machine has run it, else sonnet."""
    known = {re.sub(r"^claude-", "", k): k for k in models(conn).get(kind, [])}
    near = difflib.get_close_matches(re.sub(r"^claude-", "", model.lower().replace(".", "-")), list(known), n=1,
                                     cutoff=0)
    return known[near[0]] if near else None
