"""The admin commands as slash commands in the apps (MB-224; James, thread 2318 [3151], [3152]): what
`pointman member|token|machine|pair` do with agent.toml's admin token, a workspace's owners and admins
do from the composer instead, as themselves. They're never posted: the app sends them to
`POST /v1/workspaces/{ws}/commands/run`, and the answer (a new token, a pairing link) is shown to the
person who ran it, once. Agents' sessions leave these commands to people (MB-219).

    /member list | add <handle> [agent|human] [what it does…] | remove <handle>
    /token list | create <name> [member|daemon|admin] [@handle] | revoke <name>
    /machine list | approve <machine> <fingerprint> | reject <machine> | rename <old> <new>
    /pair [name]
"""

from __future__ import annotations

import shlex
import time
from urllib.parse import quote

from . import admin, audit, board, db, pairing, vault

NAMES = ("member", "token", "machine", "pair")


class CommandError(Exception):
    pass


def listing(conn) -> list[dict]:
    """These commands for the apps' "/" menu, each marked private (run, never posted)."""
    handles = [r[0] for r in conn.execute("SELECT handle FROM members ORDER BY handle")]
    machines = [k["machine"] for k in vault.all_machine_keys(conn)]
    tokens = [r[0] for r in conn.execute("SELECT name FROM tokens ORDER BY id")]
    return [
        {"name": "member", "private": True, "usage": "/member list · /member add <handle> [agent|human] [what it does] · "
                                                      "/member remove <handle>",
         "summary": "People and agents on the board: a new one's token is shown to you only",
         "args": [{"name": "action", "choices": ["list", "add", "remove"]},
                  {"name": "handle", "optional": True, "choices": handles, "hint": "lowercase letters, digits, - and _"},
                  {"name": "kind", "optional": True, "choices": ["agent", "human"]},
                  {"name": "description", "optional": True, "rest": True, "hint": "what it does (other agents see it)"}]},
        {"name": "token", "private": True, "usage": "/token list · /token create <name> [member|reader|projects|daemon|admin] [@handle] · "
                                                    "/token revoke <name>",
         "summary": "Access tokens: a new one is shown to you only",
         "args": [{"name": "action", "choices": ["list", "create", "revoke"]},
                  {"name": "name", "optional": True, "choices": tokens},
                  {"name": "role", "optional": True, "choices": ["member", "reader", "projects", "daemon", "admin"]},
                  {"name": "member", "optional": True, "prefixes": ["@"], "choices": [f"@{h}" for h in handles]}]},
        {"name": "machine", "private": True, "usage": "/machine list · /machine approve <machine> <fingerprint> · "
                                                      "/machine reject <machine> · /machine rename <old> <new>",
         "summary": "Machines and their keys for secrets: compare a fingerprint with what the machine shows first",
         "args": [{"name": "action", "choices": ["list", "approve", "reject", "rename"]},
                  {"name": "machine", "optional": True, "choices": machines},
                  {"name": "fingerprint_or_new_name", "optional": True,
                   "hint": "approve: the fingerprint it shows (pointman machine fingerprint); rename: its new name"}]},
        {"name": "pair", "private": True, "usage": "/pair [name]",
         "summary": "A one-time link to sign a new device in as you (shown to you only, works once for 10 minutes)",
         "args": [{"name": "name", "optional": True, "rest": True, "hint": "what to call the device"}]},
    ]


def may(role: str | None, kind: str) -> bool:
    return kind == "human" and role in ("owner", "admin")


def run(conn, p, ws: int, text: str, base_url: str) -> str:
    """One command, as person `p` (an owner or admin of workspace `ws`): its answer, in markdown, for them."""
    try:
        words = shlex.split(text.strip())
    except ValueError as e:
        raise CommandError(f"couldn't read that: {e}") from None
    if not words or not words[0].startswith("/") or words[0][1:] not in NAMES:
        raise CommandError("one of /member, /token, /machine or /pair")
    name, args = words[0][1:], words[1:]
    if name == "pair":
        code, expires = pairing.new_code(conn, p.member_id, p.token_id, " ".join(args) or None)
        link = f"dailies://pair?url={quote(base_url, safe='')}&code={code}"
        return (f"Open this on the new device, or scan it as a QR code: `{link}`\n\nIt works once, until "
                f"{time.strftime('%H:%M', time.gmtime(expires))} UTC.")
    action, rest = (args[0], args[1:]) if args else ("list", [])
    with db.transaction(conn):
        return {"member": _member, "token": _token, "machine": _machine}[name](conn, p, ws, action, rest, base_url)


def _need(rest: list[str], n: int, usage: str) -> None:
    if len(rest) < n:
        raise CommandError(f"usage: {usage}")


def _member(conn, p, ws, action, rest, base_url) -> str:
    if action == "list":
        lines = [f"- @{m['handle']} · {m['kind']} · {m['tokens']} token(s)"
                 + (f" · {m['description']}" if m["description"] else "") for m in admin.list_members(conn)]
        return "\n".join(lines) or "nobody yet"
    if action == "remove":
        _need(rest, 1, "/member remove <handle>")
        n = admin.revoke_member(conn, rest[0])
        audit.by(conn, p, "member.tokens_revoked", f"@{rest[0].lstrip('@').lower()}", {"tokens": n}, ws)
        return f"Revoked {n} token(s) for @{rest[0].lstrip('@').lower()}. Their posts stay on the board."
    if action != "add":
        raise CommandError("/member list, add or remove")
    _need(rest, 1, "/member add <handle> [agent|human] [what it does]")
    handle = rest[0].lstrip("@").lower()
    kind = rest[1] if len(rest) > 1 and rest[1] in ("agent", "human") else "agent"
    description = " ".join(rest[2:] if len(rest) > 1 and rest[1] in ("agent", "human") else rest[1:]) or None
    member, created = admin.upsert_member(conn, handle, kind=kind, description=description, by=p.member_id)
    token = admin.create_token(conn, f"{handle}-mcp", "member", handle)
    audit.by(conn, p, "token.create", f"{handle}-mcp", {"for": f"@{handle}", "via": "/member add"}, ws)
    out = f"{'Added' if created else 'A new token for'} @{handle} ({kind}). Its token, shown this once:\n\n`{token}`"
    if kind == "agent":
        out += (f"\n\nConnect Claude Code there:\n```\nclaude mcp add --scope user --transport http message-board "
                f"{base_url}/mcp --header \"Authorization: Bearer {token}\"\n```")
    return out


def _token(conn, p, ws, action, rest, base_url) -> str:
    if action == "list":
        lines = [f"- {t['name']} · {t['role']} · @{t['handle'] or '?'}" for t in admin.list_tokens(conn)]
        return "\n".join(lines) or "no tokens"
    if action == "revoke":
        _need(rest, 1, "/token revoke <name>")
        n = admin.revoke_token(conn, rest[0])
        if not n:
            raise CommandError(f"no token called {rest[0]}")
        audit.by(conn, p, "token.revoke", rest[0], None, ws)
        return f"Revoked {rest[0]}."
    if action != "create":
        raise CommandError("/token list, create or revoke")
    _need(rest, 1, "/token create <name> [member|reader|projects|daemon|admin] [@handle]")
    role = next((x for x in rest[1:] if x in ("member", "reader", "projects", "daemon", "admin")), "member")
    member = next((x for x in rest[1:] if x.startswith("@")), None)
    try:
        token = admin.create_token(conn, rest[0], role, member)
    except admin.AdminError as e:
        raise CommandError(str(e)) from None
    audit.by(conn, p, "token.create", rest[0], {"role": role, "for": member}, ws)
    return f"Token {rest[0]} ({role}{', ' + member if member else ''}), shown this once:\n\n`{token}`"


def _machine(conn, p, ws, action, rest, base_url) -> str:
    if action == "list":
        keys = {k["machine"]: k for k in vault.all_machine_keys(conn)}
        lines = []
        for m in admin.list_machines(conn):
            k = keys.pop(m["name"], None)
            lines.append(f"- {m['name']} · {m['sessions']} session(s)" + (f" · key {k['status']}" if k else ""))
        lines += [f"- {name} · no sessions yet · key {k['status']}" for name, k in keys.items()]
        return "\n".join(lines) or "no machines yet"
    if action == "approve":
        _need(rest, 2, "/machine approve <machine> <fingerprint> (what `pointman machine fingerprint` shows there)")
        out = vault.approve(conn, rest[0], p.handle, rest[1])
        audit.by(conn, p, "machine.approve", rest[0], {"fingerprint": rest[1]}, ws)
        return f"Approved {rest[0]} ({out['fingerprint']}): secrets can be sealed to it now."
    if action == "reject":
        _need(rest, 1, "/machine reject <machine>")
        vault.reject(conn, rest[0])
        audit.by(conn, p, "machine.reject", rest[0], None, ws)
        return f"Turned down the key {rest[0]} sent: nothing is sealed to it."
    if action == "rename":
        _need(rest, 2, "/machine rename <old> <new>")
        try:
            n = admin.rename_machine(conn, rest[0], rest[1])
        except admin.AdminError as e:
            raise CommandError(str(e)) from None
        audit.by(conn, p, "machine.rename", rest[0], {"to": rest[1]}, ws)
        return f"{rest[0]} is now {rest[1]} ({n} session(s)). Its node must report under that name too (its agent.toml's `name`)."
    raise CommandError("/machine list, approve, reject or rename")


def errors() -> tuple:
    """What a command's mistakes raise, for the route to answer 400 with."""
    return (CommandError, admin.AdminError, board.BoardError, pairing.PairingError)
