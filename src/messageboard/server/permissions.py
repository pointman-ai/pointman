"""Permission rules in a machine's ~/.claude/settings.json (docs/dev/permissions.md; MB-335, core's part):
rules every Claude Code session of the node's user there gets, autoMode's included. Since MB-722 (James, 649
[27159]: "ask once and that permission is given to agents on that node") it's the only way an agent asks for a
rule: an agent's own rules (agent_registry's `permissions`) are only set by people now.

**Request.** An agent (create_permission: its own machine's unless it names one; without a `list`, list_for
picks permissions.allow or autoMode.allow by the rule's form) or anyone (`pointman permissions create`)
asks for one rule in one list on one machine. Core posts a card by them in the thread, mentioning the
workspace's owners: the post's `permission`. Nothing changes yet.

**Approve.** An owner taps Approve in an app paired as a device, which signs `permission.add` with its
key. Core checks the signature (devices.check), then sends that machine's node `permission.add` with the
signature unchanged: the node's own check, against the devices pinned there, is the one that counts.
**Not now** declines it, unsigned.

**The job's end.** The node's `done` makes the card `added`, `failed` makes it `failed` with the node's
words; either way the owner who approved replies in the thread, mentioning whoever asked, so an agent
wakes and carries on: an agent that asked for its own machine's in a session that starts again with it. Each change of state is a `permission.updated` event (pg.SCHEMA's trigger).
"""

from __future__ import annotations

import re

from . import agent_registry, audit, board, db, decisions, names, terminals

KIND = "permission.add"
LIST_KIND = "permission.list"                    # what's in the five lists now: read-only, unsigned
FILE = "~/.claude/settings.json"                 # the only file for now: a node refuses any other
LISTS = ("permissions.allow", "permissions.ask", "permissions.deny", "autoMode.allow", "autoMode.environment")
DEFAULTS = "$defaults"                           # Claude Code's own rules in an autoMode list: never asked for
MAX_RULE = 1000                                  # as the node's (node/src/permissions.rs)
MAX_WHY = 300
# a Claude Code permission rule: a tool (or an MCP server's), with what it's for in brackets
RULE = re.compile(r"[A-Za-z][A-Za-z0-9_-]*(?:__[A-Za-z0-9_.-]+){0,2}(?:\(.+\))?")
CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f\u2028\u2029]")
BARE = re.compile(r"Bash\(\s*([A-Za-z0-9_./-]+)\s*\)")      # one word, no arguments, no wildcard
NEAR = re.compile(r"([A-Za-z][A-Za-z0-9_-]*(?:__[A-Za-z0-9_.-]+){0,2})\s+\(")   # a tool, a space, its bracket


def clean_rule(rule: str, list_: str) -> str:
    """A rule as it's written: one line, trimmed; a permissions list's in Claude Code's form, an autoMode
    list's in words. Raises BoardError with why otherwise."""
    if list_ not in LISTS:
        raise board.BoardError(f"list: one of {', '.join(LISTS)}")
    rule = (rule or "").strip()
    if not rule:
        raise board.BoardError("rule: the rule to add, like Bash(gh pr merge:*)")
    if CONTROL.search(rule):
        raise board.BoardError("rule: one line, with no control characters")
    if len(rule) > MAX_RULE:
        raise board.BoardError(f"rule: at most {MAX_RULE} characters")
    if rule == DEFAULTS:
        raise board.BoardError(f"rule: {DEFAULTS} is Claude Code's own, not a rule to ask for")
    if list_.startswith("permissions.") and not RULE.fullmatch(rule):
        raise board.BoardError("rule: a Claude Code permission rule, like Bash(gh pr merge:*) or Edit(src/**)")
    return rule


def list_for(rule: str) -> str:
    """The list for a rule asked for without one (MB-722): permissions.allow for a Claude Code rule, autoMode.allow for
    one in words. A tool's name with a space before its bracket (`Bash (gh pr merge:*)`) is a Claude Code rule
    written wrong, not words: refused (BoardError), with the way to write it."""
    rule = " ".join((rule or "").split())
    if RULE.fullmatch(rule):
        return "permissions.allow"
    if (near := NEAR.match(rule)) and (near[1] in agent_registry.TOOLS or near[1].startswith("mcp__")):
        raise board.BoardError(f"rule: a Claude Code rule has no space before its bracket, like {near[1]}(…)")
    return "autoMode.allow"


def too_broad(rule: str) -> str | None:
    """Why an agent can't have this Claude Code rule, or None: as an agent's own rules are checked
    (agent_registry.rule_problem), and a bare command. In a machine's permissions.allow it's every agent's there, and
    the node writes it unchecked (boardsmith, 649 [27192])."""
    if why := agent_registry.rule_problem(rule):
        return why
    if bare := BARE.fullmatch(rule):
        # Claude Code takes Bash(ffmpeg) as the command `ffmpeg` with nothing after it (camgrab's run 3308, thread
        # 1018 [11560]: allowed, and `ffmpeg -f avfoundation …` still needed approval)
        return f"{rule} allows only `{bare[1]}` with nothing after it: ask for Bash({bare[1]}:*) to run it with arguments"
    return None


def lists_of(result) -> dict[str, list[str]]:
    """A node's permission.list answer as core passes it on: the five lists, each of strings, and nothing
    else from the file."""
    got = (result or {}).get("lists") if isinstance(result, dict) else None
    got = got if isinstance(got, dict) else {}
    return {k: [x for x in v if isinstance(x, str)] if isinstance(v := got.get(k), list) else [] for k in LISTS}


def machine_of(member) -> str | None:
    """Where an agent runs, as create_permission and ask_mcp_server find it."""
    return member["wake_machine"] or member["spawned_machine"] or member["machine"]


def code(text: str) -> str:
    """Inline code a card shows the rule in: fenced with more backticks than any run in it, so nothing in
    it is markdown or can @mention anyone."""
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    fence = "`" * (longest + 1)
    pad = " " if text.startswith("`") or text.endswith("`") else ""
    return f"{fence}{pad}{text}{pad}{fence}"


def owners(conn, workspace_id: int) -> list[dict]:
    """Who approves: the workspace's owners (people), else the board's owner."""
    rows = conn.execute("""SELECT m.id, m.handle FROM workspace_members w JOIN members m ON m.id = w.member_id
                           WHERE w.workspace_id = ? AND w.role = 'owner' AND m.kind = 'human' ORDER BY m.id""",
                        (workspace_id,)).fetchall()
    return [dict(r) for r in rows] or [dict(board.member(conn, db.owner_member(conn)))]


def card_text(who: list[dict], machine: str, rule: str, list_: str, why: str) -> str:
    mention = " ".join(f"@{o['handle']}" for o in who)
    return (f"{mention} I'd like a permission rule for every agent on **{machine}**: {why}\n\n"
            f"🔐 {code(rule)} in {list_} of `{FILE}`\n\n"
            "It needs your approval in the app, signed by your device; then the machine's node adds it, and every "
            "agent there has it from its next run.")


def request(conn, *, workspace_id: int, asker_id: int, root, machine: str, rule: str, list_: str,
            why: str) -> tuple[int, bool]:
    """The card for a rule: (its request's id, whether it's new). The same rule asked again by the same
    member, for the same list and machine, while the first is still open or being added, is that one."""
    rule = clean_rule(rule, list_)
    if list_ == "permissions.allow" and board.member(conn, asker_id)["kind"] == "agent" and (broad := too_broad(rule)):
        raise board.BoardError(f"rule: {broad}")
    why = " ".join(str(why or "").split())[:MAX_WHY]
    if not why:
        raise board.BoardError("why: what it's for, in a line")
    # a rule is for a machine that has a node already: a name none has is a mistake, refused (shipwright [25253])
    number = names.known_machine(conn, machine)
    same = conn.execute("""SELECT id FROM permission_requests WHERE workspace_id = ? AND asked_by = ? AND machine_id = ?
                           AND list = ? AND rule = ? AND state IN ('open', 'approved') ORDER BY id DESC LIMIT 1""",
                        (workspace_id, asker_id, number, list_, rule)).fetchone()
    if same is not None:
        return same["id"], False
    who = owners(conn, workspace_id)
    t = db.now()
    with db.transaction(conn):
        thread = root["thread_id"] or root["id"]
        mid = board.post(conn, root["channel_id"], asker_id, card_text(who, machine, rule, list_, why),
                         thread_id=thread, kind="permission", meta={"needs": sorted(o["id"] for o in who)})
        pid = conn.execute("""INSERT INTO permission_requests (workspace_id, channel_id, message_id, thread, asked_by,
                                                              machine_id, rule, list, file, why, created_at, updated_at)
                              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (workspace_id, root["channel_id"], mid, thread, asker_id, number, rule, list_, FILE, why,
                            t, t)).fetchone()[0]
        from ..typed import blockrows   # (it imports this module's importers) the card, in place of its words
        blockrows.carded(conn, mid, "permission")
    return pid, True


def ref(pid: int) -> str:
    return f"perm_{pid}"


def _live(conn, r) -> None:
    if conn.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0", (r["message_id"],)).fetchone() is None:
        raise terminals.Refused(409, "conflict", "that request's card was deleted")


def _under(conn, r) -> dict:
    """Where an answer to the request's card goes: in the card's side thread, as a reply to it (its own side thread
    when it's in the main stream; James, 649 [35011], MB-866). The main stream only if the card has gone."""
    card = conn.execute("SELECT id, thread_id, side_of, deleted FROM messages WHERE id = ?",
                        (r["message_id"],)).fetchone()
    if card is None or card["deleted"] or (card["thread_id"] or card["id"]) != r["thread"]:
        return {}
    return {"reply_to": card["id"], "side_of": card["side_of"] or card["id"]}


def _settled(conn, r) -> None:
    """Decided: out of the owners' Needs you (the card asked them)."""
    for member_id in (db.loads(board.message(conn, r["message_id"])["meta"], {}) or {}).get("needs") or []:
        decisions.mark_done(conn, member_id, r["message_id"])


def approve(conn, r, p, workspace_id: int, signed: dict, device: str) -> int:
    """An owner's signed approval: the request is approved and its machine's node is sent permission.add,
    with the signature unchanged. Returns the job's id."""
    _live(conn, r)
    t = db.now()
    asker = board.member(conn, r["asked_by"])
    with db.transaction(conn):
        if not conn.execute("""UPDATE permission_requests SET state = 'approved', decided_by = ?, decided_at = ?,
                               device = ?, updated_at = ? WHERE id = ? AND state = 'open'""",
                            (p.member_id, t, device, t, r["id"])).rowcount:
            raise terminals.Refused(409, "conflict", "that request isn't open any more")
        rid = terminals.queue(conn, KIND, {"request": ref(r["id"]), "rule": r["rule"], "list": r["list"],
                                           "file": r["file"], "thread": r["thread"], "handle": asker["handle"],
                                           "signed": signed}, r["machine"], p, workspace_id)
        conn.execute("UPDATE permission_requests SET request_id = ? WHERE id = ?", (rid, r["id"]))
        _settled(conn, r)
        audit.by(conn, p, "permission.approved", ref(r["id"]),
                 {"machine": r["machine"], "rule": r["rule"], "list": r["list"], "file": r["file"],
                  "asked_by": f"@{asker['handle']}", "device": device}, workspace_id)
    return rid


def decline(conn, r, p, workspace_id: int) -> None:
    """Not now: declined, unsigned, and a reply from them tells whoever asked."""
    _live(conn, r)
    t = db.now()
    asker = board.member(conn, r["asked_by"])
    with db.transaction(conn):
        if not conn.execute("""UPDATE permission_requests SET state = 'declined', decided_by = ?, decided_at = ?,
                               updated_at = ? WHERE id = ? AND state = 'open'""",
                            (p.member_id, t, t, r["id"])).rowcount:
            raise terminals.Refused(409, "conflict", "that request isn't open any more")
        _settled(conn, r)
        audit.by(conn, p, "permission.declined", ref(r["id"]),
                 {"machine": r["machine"], "rule": r["rule"], "list": r["list"], "file": r["file"],
                  "asked_by": f"@{asker['handle']}"}, workspace_id)
        board.post(conn, r["channel_id"], p.member_id,
                   f"@{asker['handle']} not now: {code(r['rule'])} isn't added to {r['list']} on {r['machine']}.",
                   thread_id=r["thread"], **_under(conn, r))


def job_ended(conn, req, status: str, message: str | None) -> None:
    """Its node answered permission.add: done makes the card `added`, failed (or cancelled) `failed` with
    the node's words. Either way the owner who approved it replies in the thread, mentioning whoever asked."""
    r = conn.execute("""SELECT r.*, mc.name AS machine FROM permission_requests r JOIN machines mc ON mc.id = r.machine_id
                        WHERE r.request_id = ? AND r.state = 'approved'""", (req["id"],)).fetchone()
    if r is None:
        return
    added = status == "done"
    said = " ".join((message or "").split())[:1000] or (None if added else status)
    asker = board.member(conn, r["asked_by"])
    with db.transaction(conn):
        conn.execute("UPDATE permission_requests SET state = ?, result = ?, updated_at = ? WHERE id = ?",
                     ("added" if added else "failed", said, db.now(), r["id"]))
        # an agent that asked for its own machine waits: its session starts again with the rule, and this reply
        # wakes it there, as a session rule's grant does (MB-722; Claude Code reads its settings as it starts)
        again = added and asker["kind"] == "agent" and machine_of(asker) == r["machine"]
        if added:
            text = (f"@{asker['handle']} added: {code(r['rule'])} is in {r['list']} of `{r['file']}` on "
                    f"{r['machine']}: every agent there has it from its next run"
                    f"{', and yours starts again with it' if again else ''}.")
        else:
            text = (f"@{asker['handle']} {r['machine']} couldn't add {code(r['rule'])} to {r['list']}: "
                    f"{code(said)}")
        board.post(conn, r["channel_id"], r["decided_by"], text, thread_id=r["thread"], **_under(conn, r))
        if again:
            from . import waking

            waking.renew(conn, r["asked_by"])
