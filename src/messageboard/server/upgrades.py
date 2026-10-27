"""An agent profile's upgrade that asks for more waits for an OK (AP6, MB-404; patchbay's interface, thread 7431
[13456]).

- **A profile's release lands** in a workspace's catalogue (extension_releases.keep): core diffs it against the newest
  version that workspace approved (the first one it kept counts as approved). What counts: required dependencies
  added, `[permissions]` rules or capabilities added, and, for a community publisher only
  (extension_releases.publisher_tier), its persona (AGENT.md) or skills/ changed.
- **No diff:** it's approved at once, as before. **A diff:** it's held `pending` (extension_holds), so the package and
  versions routes, node health's `latest`, `pointman upgrade` and installs stay on the approved one, and health says
  `pending` (node_health.py).
- **The card:** an approval of kind `upgrade` for each of the workspace's owners (approvals.ask_core, as setup cards
  are made), carrying `upgrade: {profile, from, to, added: {dependencies, rules, capabilities}, persona_diff?}` and
  its plan, both in its hash. The plan adds each new required dependency the catalogue hasn't got, installs each on
  the machines that have the profile (their health), then approves the version
  (ApproveExtension: POST …/extensions/{id}:approve), last, so a version whose dependencies couldn't be put in place
  isn't served. Allowed, core runs it as the person (v1/approvals.run_setup); the first decision closes the other
  owners' cards.
- **Denied,** the version is `refused`, never asked about again (a version is kept once). **Expired** (a day, as setup
  cards), it stays pending, and an owner can still approve it (the route). A newer release closes an older one's
  cards.
"""

from __future__ import annotations

import difflib
import json
import logging
import tarfile

from ..extensions import manifest as manifests
from . import approvals, db, dependencies, extension_releases

log = logging.getLogger("messageboard.upgrades")

MAX_DIFF = 8000          # characters of a persona's diff a card carries

# a push to the owner an upgrade card is for, (member id, approval id, title, body): app.py sets it to core's notifier,
# as spawning.notify_setup pushes a setup card
notify = lambda member_id, approval_id, title, body: None  # noqa: E731


def _key(version: str) -> tuple[int, int, int]:
    return extension_releases._version_key(version)


# ---------------------------------------------------------------- what a release asks for


def _files(conn, workspace_id: int, ext: str, version: str) -> dict[str, bytes]:
    """A version's files, from its package in the workspace's catalogue (held or not)."""
    entry = extension_releases.catalogue(conn, workspace_id=workspace_id, only=(ext, version), held=True).get(ext)
    if entry is None or entry.manifest.binary:
        return {}
    try:
        return extension_releases._unpack(extension_releases.package(conn, entry), top=False,
                                          what=f"{ext} {version}")[0]
    except (tarfile.TarError, EOFError, extension_releases.ReleaseError):
        return {}


def _persona(m, files: dict[str, bytes]) -> dict[str, str]:
    """A profile's persona and skills, path → text."""
    out = {m.agent.persona: files.get(m.agent.persona, b"")}
    if m.agent.skills:
        out |= {p: b for p, b in files.items() if p.startswith(m.agent.skills.rstrip("/") + "/")}
    return {p: b.decode("utf-8", "replace") for p, b in out.items()}


def diff(old, new, old_files: dict[str, bytes] | None = None,
         new_files: dict[str, bytes] | None = None) -> tuple[dict, str | None]:
    """What profile `new` asks for that `old` didn't: {dependencies, rules, capabilities}, the required dependencies'
    ids, the rules and the capabilities it adds, in `new`'s order. Given both versions' files (a community
    publisher's), its persona's and skills' changes as a unified diff (cut at MAX_DIFF), else None (or none
    changed)."""
    had = {i for i, d in old.dependencies.items() if not d.optional}
    added = {"dependencies": [i for i, d in new.dependencies.items() if not d.optional and i not in had],
             "rules": [r for r in new.permissions.rules if r not in old.permissions.rules],
             "capabilities": [c for c in new.permissions.capabilities if c not in old.permissions.capabilities]}
    if old_files is None or new_files is None:
        return added, None
    a, b = _persona(old, old_files), _persona(new, new_files)
    lines: list[str] = []
    for path in sorted(set(a) | set(b)):
        if a.get(path) != b.get(path):
            lines += difflib.unified_diff((a.get(path) or "").splitlines(keepends=True),
                                          (b.get(path) or "").splitlines(keepends=True),
                                          f"a/{path}" if path in a else "/dev/null",
                                          f"b/{path}" if path in b else "/dev/null")
    text = "".join(x if x.endswith("\n") else x + "\n" for x in lines)
    return added, (text if len(text) <= MAX_DIFF else text[:MAX_DIFF - 1] + "…") or None


def landed(conn, workspace_id: int, rel) -> None:
    """A release just kept in the workspace's catalogue (extension_releases.keep, inside its transaction): a profile's
    that asks for more than the version the workspace approved is held, with an upgrade card for each owner. Older
    versions' cards close."""
    try:
        new = manifests.parse(rel.manifest)
    except manifests.ManifestError:
        return
    if new.agent is None:
        return
    others = [v for v in extension_releases.versions(conn, workspace_id=workspace_id).get(rel.ext, [])
              if v != rel.version]
    if not others:
        return                                  # its first: approved
    _close(conn, workspace_id, rel.ext, lambda to: _key(to) < _key(rel.version))
    was = others[0]
    old = extension_releases.catalogue(conn, workspace_id=workspace_id, only=(rel.ext, was)).get(rel.ext)
    if old is None or old.manifest.agent is None:
        return
    tier = rel.tier or ("official" if rel.repo.split("/", 1)[0].lower() in extension_releases.named_owners()
                        else "community")
    files = (_files(conn, workspace_id, rel.ext, was), _files(conn, workspace_id, rel.ext, rel.version)) \
        if tier == "community" else (None, None)
    added, persona = diff(old.manifest, new, *files)
    if not any(added.values()) and persona is None:
        return                                  # asks for nothing more: approved
    conn.execute("""INSERT INTO extension_holds (workspace_id, ext, version, state, from_version, added,
                                                 persona_changed, created_at)
                    VALUES (?, ?, ?, 'pending', ?, ?, ?, ?) ON CONFLICT DO NOTHING""",
                 (workspace_id, rel.ext, rel.version, was, db.dumps(added), int(persona is not None), db.now()))
    ask(conn, workspace_id, rel, new, was, added, persona)


# ---------------------------------------------------------------- the card


def having(conn, workspace_id: int, ext: str) -> list[str]:
    """The machines whose health has an extension installed (not turned off there)."""
    out = []
    for r in conn.execute("""SELECT mc.name AS machine, h.parts FROM node_health h JOIN machines mc ON mc.id = h.machine_id
                             WHERE h.workspace_id = ? ORDER BY mc.name""", (workspace_id,)):
        part = next((p for p in json.loads(r["parts"]) if isinstance(p, dict) and p.get("id") == f"extension/{ext}"),
                    None)
        if part is not None and part.get("state") != "stopped":
            out.append(r["machine"])
    return out


def plan(conn, workspace_id: int, ext: str, version: str, new, deps: list[str], machines: list[str],
         listed: dict[str, dict | None]) -> list[dict]:
    """The calls Allow runs, each {method, path, body}, typed (TYPES-12): each new required dependency the catalogue
    hasn't got added (CreateExtension; `listed`, the index's card for it: its repo, and `allowUnverified` for a
    community publisher's), each one installed where the profile is and it isn't (InstallExtension), then the version
    approved (ApproveExtension)."""
    base = f"/v1/workspaces/ws_{workspace_id}/extensions"
    checker = dependencies.Checker(conn, workspace_id, index=False)     # inside a transaction: the index was asked
    adds, installs = [], []
    for dep in deps:
        card = listed.get(dep) or {}
        needs = {m: checker.need(dep, new.dependencies[dep], m, None) for m in machines}
        if checker.need(dep, new.dependencies[dep], None, None)["state"] == "not_in_catalogue":
            adds.append({"method": "POST", "path": base, "body": {
                "repo": card.get("repo") or dep, **({"allowUnverified": True} if card.get("tier") == "community"
                                                    else {})}})
            on = machines if dependencies.INDEX_KINDS.get(card.get("kind"), "node") in dependencies.HOLDS else []
        else:
            on = [m for m, n in needs.items() if n["kind"] in dependencies.HOLDS and n["action"] in ("install",
                                                                                                    "upgrade")]
        if on:
            installs.append({"method": "POST", "path": f"{base}/{dep}:install",
                             "body": {"nodes": [{"value": m} for m in on]}})
    return [*adds, *installs, {"method": "POST", "path": f"{base}/{ext}:approve", "body": {"version": version}}]


def _what(added: dict, persona: str | None) -> str:
    """What an upgrade asks for, in words: 'adds penpot · may run Bash(npm:*) · persona or skills changed'."""
    bits = [f"adds {', '.join(added['dependencies'])}"] * bool(added["dependencies"])
    bits += [f"may run {', '.join(added['rules'])}"] * bool(added["rules"])
    bits += [f"may {', '.join(added['capabilities'])}"] * bool(added["capabilities"])
    bits += ["persona or skills changed"] * bool(persona)
    return " · ".join(bits)


def ask(conn, workspace_id: int, rel, new, was: str, added: dict, persona: str | None) -> list[int]:
    """One upgrade card for each of the workspace's owners (inside the caller's transaction): their ids. With no owner,
    or a plan a card can't carry, the version waits with no card (an owner approves it with the route)."""
    owners = approvals.owners(conn, workspace_id)
    if not owners:
        log.warning("upgrades: %s %s waits for approval, and workspace %s has no owner to ask", rel.ext, rel.version,
                    workspace_id)
        return []
    machines = having(conn, workspace_id, rel.ext)
    calls = plan(conn, workspace_id, rel.ext, rel.version, new, added["dependencies"], machines, rel.listed or {})
    upgrade = {"profile": rel.ext, "from": was, "to": rel.version, "added": added,
               **({"persona_diff": persona} if persona else {})}
    summary = f"Upgrade the {rel.ext} profile {was} → {rel.version}: {_what(added, persona)}"
    try:
        ids = [approvals.ask_core(conn, kind="upgrade", workspace_id=workspace_id, person_id=o,
                                  machine=", ".join(machines), asked_by=rel.repo,
                                  command=f"approve {rel.ext} {rel.version}", summary=summary, plan=calls,
                                  payload=upgrade)["id"] for o in owners]
    except approvals.Refused as e:
        log.warning("upgrades: %s %s waits for approval with no card: %s", rel.ext, rel.version, e.message)
        return []
    for o, aid in zip(owners, ids):
        notify(o, aid, f"Upgrade {rel.ext} to {rel.version}?", approvals.get(conn, aid)["summary"])
    return ids


def _close(conn, workspace_id: int, ext: str, which, but: int | None = None) -> None:
    """The pending upgrade cards for a profile whose version `which(to)` picks (but card `but`): nobody need decide
    them now."""
    for r in conn.execute("""SELECT id FROM approvals WHERE workspace_id = ? AND kind = 'upgrade' AND state = 'pending'
                             ORDER BY id""", (workspace_id,)).fetchall():
        a = approvals.get(conn, r["id"], lock=True)
        u = a["upgrade"] or {}
        if a["id"] != but and a["state"] == "pending" and u.get("profile") == ext and which(str(u.get("to"))):
            approvals.close(conn, approvals.current(conn, a))


# ---------------------------------------------------------------- deciding


def approve(conn, workspace_id: int, ext: str, version: str) -> str | None:
    """A held version approved (the route an upgrade card's plan calls last; inside the caller's transaction): served
    from now on, and the pending cards for it, or an older version, close. What it was held as (pending or refused),
    or None when it wasn't held."""
    row = conn.execute("DELETE FROM extension_holds WHERE workspace_id = ? AND ext = ? AND version = ? RETURNING state",
                       (workspace_id, ext, version)).fetchone()
    _close(conn, workspace_id, ext, lambda to: _key(to) <= _key(version))
    return row["state"] if row else None


def approved(conn, a: dict) -> None:
    """One owner's upgrade card approved (its plan runs next): the other owners' close."""
    u = a.get("upgrade") or {}
    _close(conn, a["workspace_id"], u.get("profile"), lambda to: to == u.get("to"), but=a["id"])


def ended(conn, a: dict, state: str) -> None:
    """An upgrade card denied or expired (approvals._end, inside its transaction): denied, its version is refused, never
    asked about again; either way the other owners' cards for it close. Expired, the version stays pending."""
    u = a.get("upgrade") or {}
    if state == "denied":
        conn.execute("""UPDATE extension_holds SET state = 'refused', decided_at = ?
                        WHERE workspace_id = ? AND ext = ? AND version = ? AND state = 'pending'""",
                     (db.now(), a["workspace_id"], u.get("profile"), u.get("to")))
    _close(conn, a["workspace_id"], u.get("profile"), lambda to: to == u.get("to"), but=a["id"])


def gone(conn, workspace_id: int, ext: str) -> None:
    """A profile taken out of the catalogue (extension_releases.remove): its pending upgrade cards close."""
    _close(conn, workspace_id, ext, lambda to: True)


def ran(conn, a: dict, failed: str | None) -> None:
    """An upgrade card's plan has run (v1/approvals.run_setup): a call that was refused stopped it before the version
    was approved, so it still waits; its card says which (`calls`)."""
    if failed:
        u = a.get("upgrade") or {}
        log.warning("upgrades: %s %s's upgrade didn't go through: %s", u.get("profile"), u.get("to"), failed)


# ---------------------------------------------------------------- what's held


def pending(conn, *, workspace_id: int | None = None, member_id: int | None = None) -> dict[str, list[dict]]:
    """Each profile's versions waiting for an OK that are newer than its newest approved one, newest first, each
    {version, added, persona_changed}: what `GET /v1/extensions/{id}/versions` adds (upnode, thread 7431 [13468]) and
    node health's `pending`. Refused ones aren't."""
    cond, arg = extension_releases._whose(workspace_id, member_id)
    newest = {e: vs[0] for e, vs in extension_releases.versions(conn, workspace_id=workspace_id,
                                                                member_id=member_id).items()}
    got: dict[str, dict[str, dict]] = {}
    for r in conn.execute(f"""SELECT ext, version, added, persona_changed FROM extension_holds
                              WHERE {cond} AND state = 'pending' ORDER BY created_at""", (arg,)):
        if r["ext"] not in newest or _key(r["version"]) > _key(newest[r["ext"]]):
            got.setdefault(r["ext"], {}).setdefault(r["version"], {
                "version": r["version"], "added": db.loads(r["added"], {}) or {},
                "persona_changed": bool(r["persona_changed"])})
    return {e: sorted(vs.values(), key=lambda x: _key(x["version"]), reverse=True) for e, vs in got.items()}
