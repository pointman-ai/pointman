"""Extensions' own slash commands, and the posts they answer with (MB-276; James, thread 649 [3935]–[3962]:
community extensions plug into the apps, all of it in the extension; the shape agreed with loupe in [3966],
[3970]).

- **In the "/" menu:** one entry per extension that's on a machine of the workspace (as its node last
  reported, node health) and has commands with a `slash` verb: `/rota usage`. The verb comes first, then
  the command's params in their schema's order, then `machine` when it's on more than one.
- **From a channel:** `/rota usage` makes a job of that command on the machine, and a post there from the
  machine, its meta's `extension` saying which, the command, who asked and how it's going (the post's
  ExtensionAnswer block, drawn from it). The extension answers `{text, blocks}`: `text` is the post's words
  (agents, search and notifications read them), and `blocks` its block rows, after the words when the blocks
  don't say them (typed/blockrows.py, TYPES-12). An answer with a chart is a chart post.
- **Blocks** (BLOCKS_VERSION 1): `text` (markdown), `chart` (a chart/v1 spec, checked by charts.validate_spec) and
  `actions` (buttons, each a command of the same extension with its params, kept whole as a Custom block). A
  tap runs it as the person on the same machine, and its answer replaces the post's blocks (`tap`). A block
  that doesn't check is left out, and the post says why, so an extension's author sees it.
- **Forms:** a command with `form` (rota's `/rota add`) opens that [[credentials]] form in the apps, which
  seal what's typed there into the vault; its verb in the menu says which (`form`), and takes a `name`, the
  label (`/grok add work` seals grok.key.work, EXT-115). Run from a person's app (RunCommand), it posts its card, which
  core moves as the form's sign-in or key goes (form_cards.py, MB-1190). Posted anyway, or run by an agent, it starts
  no job: the answer says to open it in the app (EXT-197).
- **Which machine:** each verb in the menu says whether it needs one named when the extension is on several
  (`machines`: one or any) and the params it can't run without (`required`), so the apps ask for what's missing
  (EXT-197). From an agent or the CLI, the error ends with the line to run.
- **Commands as jobs:** an extension from its own repo is in the catalogue, not core's folder; its commands
  are request kinds as core's own are (`kinds`). Answers never @mention anyone: the post is only updated. A
  harness's command (`args`, AGC-99: `/claude update`) is a `harness.command` job: its node runs the harness's program
  with those words, as a harness has no process of its own.
- **An answer can open a pane** (EXT-16; docs/dev/review.md, "Opening one"): `pane: {open, target}` names one of
  the extension's own [[panes]] that a /command opens (`opens` has "command"). Core opens it beside the post's
  channel, for whoever ran the command, on the device whose app asked, its node the machine that answered
  (`open_answer_pane`, after the answer's transaction). The post says where, or why not.
"""

from __future__ import annotations

import logging
import re
import shlex

from jsonschema import Draft202012Validator

from pointman.v1 import agents_service_pb2

from ..typed import jobparams
from ..typed import text as typed_text
from . import agent_registry, audit, board, charts, db, extension_releases, names, spawning

BLOCKS_VERSION = 1
MAX_BLOCKS = 20
MAX_BUTTONS = 6
MAX_TEXT = 8000                  # characters of an answer's text, and of a text block
COMMAND = re.compile(r"/([a-z][a-z0-9_]{1,31})(?:\s+(.*))?", re.S)
# commands core has under an extension's name, beside the extension's own verbs: GitHub's App is core's (the
# API's `/github get`, run: commands.TYPED), its machine half the github extension's (/github add)
# (extension_releases.NODE_HALVES)
CORE_VERBS = {"github": ("get",)}
SIGN_IN = "add"     # a harness's sign-in, beside its own verbs (AGC-65): `/antigravity add`
MIGRATE = "migrate"  # every harness's: its agents on one model moved to another (AGC-106): `/claude migrate <old> <new>`
HARNESS_COMMAND = "harness.command"     # a harness's own command (`args`): its program run by the node (AGC-99)
TRACE = "trace"     # core's own `/trace` once the Trace extension is on no machine (MB-1007): `_trace`
TRACE_USAGE = "/trace [channel [ch_N]] · /trace live"


def signs_in(m) -> bool:
    """A harness whose sign-in runs in a terminal on its machine (`[harness.sign_in] args`), or there by a device code
    (`device`), with no `add` of its own: `/<it> add` opens a terminal on the asker's device running `pointman <it> add`
    there (AGC-65), or runs its device sign-in there, its link and code on the post (AGC-104)."""
    s = m.harness.sign_in if m is not None and m.harness is not None else None
    return s is not None and (s.args is not None or s.device is not None) and m.slash(SIGN_IN) is None


def manifests(registry, conn, workspace_id: int) -> dict:
    """Every extension the workspace can have: those in its catalogue, from their own repos."""
    return {i: m for i, (m, _) in extension_releases.manifests(registry, conn, workspace_id=workspace_id).items()}


def kinds(registry, conn, workspace_id: int) -> set[str]:
    """Every command an extension of the workspace's has: what a job may be."""
    return {c.kind for m in manifests(registry, conn, workspace_id).values() for c in m.commands}


def job(m, cmd, params: dict) -> tuple[str, dict]:
    """The job a command is, as its node takes it: a harness's command (`args`) is a `harness.command` job, its program
    run with the manifest's words (a harness has no process: AGC-99), or what it `makes` made there from the params
    (EXT-274); any other is its own kind with its params."""
    if not cmd.harnessed:
        return cmd.kind, params
    does = {"makes": cmd.makes, "params": params} if cmd.makes else {"args": cmd.args}
    return HARNESS_COMMAND, jobparams.params(HARNESS_COMMAND, {"harness": m.extension.id, "command": cmd.kind, **does})


def command_of(registry, conn, workspace_id: int, kind: str):
    """The extension and command of this kind in the workspace's catalogue, or (None, None): the last that has it, as
    typed/jobs.py `checked` takes it."""
    return {c.kind: (m, c) for m in manifests(registry, conn, workspace_id).values() for c in m.commands}.get(
        kind, (None, None))


def machines_with(conn, workspace_id: int, ext_id: str) -> list[str]:
    """Where health reports this extension, or a catalogue-recognized harness, installed."""
    rows = conn.execute("""SELECT mc.name AS machine, h.parts FROM node_health h JOIN machines mc ON mc.id = h.machine_id
                           WHERE h.workspace_id = ? ORDER BY mc.name""", (workspace_id,)).fetchall()
    parts = [(r["machine"], {x["id"] for x in db.loads(r["parts"], []) or []
                             if isinstance(x, dict) and isinstance(x.get("id"), str)}) for r in rows]
    # A harness has no extension host. Its health namespace counts only when the workspace's catalogue
    # agrees it is a harness: harness/rota must never grant access to rota's extension vault.
    harness = False
    if any(f"harness/{ext_id}" in ids for _, ids in parts):
        entry = extension_releases.catalogue(conn, workspace_id=workspace_id).get(ext_id)
        harness = entry is not None and entry.manifest.harness is not None
    return [machine for machine, ids in parts
            if f"extension/{ext_id}" in ids or (harness and f"harness/{ext_id}" in ids)]


# each machine on the stream now and what it says of its extensions, (machine, {id: state}): app.py sets it to the
# Streams' view, which hears an extension start at once, where the heartbeat says so up to 10 s later (FLOW-36)
streamed = lambda: []  # noqa: E731


def states(conn, ext_id: str) -> dict[str, str]:
    """Each machine whose node says it has this extension, and its state there now (running, starting, failed, off):
    from its heartbeat in the last two minutes, and from its stream, which hears first. Running on either is
    running: a node whose stream has dropped still beats, and its stream hears a restart before its heartbeat."""
    out: dict[str, str] = {}
    for r in conn.execute("SELECT info FROM agents WHERE last_seen > ?", (db.now() - 120,)):
        info = db.loads(r["info"], {}) or {}
        said = next((str(e.get("state") or "") for e in info.get("extensions") or []
                     if isinstance(e, dict) and e.get("id") == ext_id), None)
        if ext_id == "resolve" and (info.get("resolve") or {}).get("connected"):
            said = "running"
        if said is not None:
            out[info.get("hostname") or "?"] = said
    for machine, has in streamed():
        if machine and ext_id in has and out.get(machine) != "running":
            out[machine] = has[ext_id]
    return out


def machines_running(conn, ext_id: str) -> list[str]:
    """Machines whose node says this extension is running now (`states`): where create_job and a split render send
    it."""
    return [m for m, state in states(conn, ext_id).items() if state == "running"]


def version_on(conn, machine: str, ext_id: str) -> str | None:
    """The version of an extension a machine's node says it has: its heartbeat's in the last two minutes (as `states`
    reads it), else its last health report's; None when neither says."""
    for r in conn.execute("SELECT info FROM agents WHERE last_seen > ? ORDER BY last_seen DESC", (db.now() - 120,)):
        info = db.loads(r["info"], {}) or {}
        if (info.get("hostname") or "?") != machine:
            continue
        said = next((str(e.get("version") or "") for e in info.get("extensions") or []
                     if isinstance(e, dict) and e.get("id") == ext_id), "")
        if said:
            return said
    row = conn.execute("""SELECT h.parts FROM node_health h JOIN machines mc ON mc.id = h.machine_id
                          WHERE mc.name = ?""", (machine,)).fetchone()
    part = next((x for x in (db.loads(row["parts"], []) or [] if row else [])
                 if isinstance(x, dict) and x.get("id") == f"extension/{ext_id}"), None)
    return str(part.get("version") or "") or None if part else None


def first_online(conn, machines: list[str]) -> str:
    """The first of these machines (by name) whose node is there now, as needs.online_machines says; the first of
    them when none is. The first by name is often a laptop asleep (shipwright, thread 17979 [18836])."""
    from . import needs

    online = needs.online_machines(conn)
    return next((m for m in machines if m in online), machines[0])


def machine_member(conn, machine: str) -> int | None:
    """The member a machine's node posts as (@mac): its node token's, as bound (node_binding)."""
    row = conn.execute("""SELECT t.member_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
                          WHERE n.machine_id = ? AND t.member_id IS NOT NULL ORDER BY n.bound_at DESC LIMIT 1""",
                       (names.machine_number(conn, machine, make=False),)).fetchone()
    return row[0] if row else None


# ---------------------------------------------------------------- the "/" menu

def _lines(prop: dict) -> bool:
    """A param written over several lines (a checklist): markdown by its format or its description's first word."""
    return prop.get("format") in ("markdown", "textarea") or str(prop.get("description", "")).lower().startswith("markdown")


def listing(registry, conn, workspace_id: int) -> list[dict]:
    out = []
    for ext_id, m in sorted(manifests(registry, conn, workspace_id).items()):
        verbs = [c for c in m.commands if c.slash]
        how = "by a link and code here" if signs_in(m) and m.harness.sign_in.device else "in a terminal there"
        sign_in = [{"name": SIGN_IN, "summary": f"Sign {m.extension.name} in on a machine, {how}",
                    "machines": "one", "required": []}] if signs_in(m) else []
        migrate = [{"name": MIGRATE, "summary": f"Move every {m.extension.name} agent on one model to another",
                    "machines": "any", "required": ["old", "new"]}] if m.harness is not None else []
        machines = machines_with(conn, workspace_id, ext_id) if verbs or sign_in or migrate else []
        if not machines:
            continue
        names_ = [*(v["name"] for v in sign_in), *(c.slash for c in verbs), *(v["name"] for v in migrate)]
        args: list[dict] = [{"name": "verb", "choices": names_}]
        params: dict[str, dict] = {}
        for c in verbs:
            required = set(c.params.get("required") or [])
            for name, prop in (c.params.get("properties") or {}).items():
                a = params.setdefault(name, {"name": name, "optional": True, "verbs": []})
                a["verbs"].append(c.slash)
                a["optional"] = a["optional"] and name not in required
                if isinstance(prop.get("enum"), list):
                    a["choices"] = [str(x) for x in prop["enum"]]
                if prop.get("description"):
                    a.setdefault("hint", str(prop["description"])[:120])
                if prop.get("title"):
                    a.setdefault("title", str(prop["title"]))
                if _lines(prop):
                    a["lines"] = True
            if c.form and "name" not in (c.params.get("properties") or {}):
                # every form takes a label, for another one beside the first (EXT-115): the apps read the word
                a = params.setdefault("name", {"name": "name", "optional": True, "verbs": []})
                a["verbs"].append(c.slash)
                a.setdefault("hint", "a label for another one (work), sealed as <item>.work")
        args += [*params.values(), *({"name": n, "verbs": [MIGRATE], "hint": h, "choices": c} for n, h, c in (
            ("old", "the model they're on now", [model for model, _ in agent_registry.counts(conn, workspace_id, "model", harness=ext_id)
                                             if model != agent_registry.DEFAULT_MODEL]),
            ("new", "the model to move them to", spawning.models(conn, workspace_id=workspace_id).get(ext_id, [])))
            if migrate)]
        if len(machines) > 1:
            args.append({"name": "machine", "optional": True, "choices": machines,
                         "hint": f"where it runs (it's on {', '.join(machines)})"})
        out.append({"name": ext_id, "usage": f"/{ext_id} <{'|'.join(names_)}> …",
                    "summary": f"{m.extension.name}: {m.extension.summary}", "extension": ext_id,
                    "verbs": [*sign_in, *({"name": c.slash, "summary": c.summary or c.title, "machines": c.machines,
                                           "required": list(c.params.get("required") or []),
                                           **({"form": c.form} if c.form else {})} for c in verbs), *migrate],
                    "args": args})
    return out


def trace_listing(conn, workspace_id: int) -> list[dict]:
    """Core's own `/trace` in the "/" menu (`_trace`, MB-1007), while no machine has the Trace extension."""
    if machines_with(conn, workspace_id, TRACE):
        return []
    return [{"name": TRACE, "usage": TRACE_USAGE, "summary": "Agents' work as a trace, beside this channel",
             "verbs": [{"name": "channel", "summary": "This channel's trace, or ch_N's"},
                       {"name": "live", "summary": "The traces list: running ones first, then the last 7 days"}],
             "args": [{"name": "verb", "choices": ["channel", "live"]},
                      {"name": "channel", "optional": True, "verbs": ["channel"], "hint": "ch_N (this one)"}]}]


def merged(core: list[dict], theirs: list[dict]) -> list[dict]:
    """Core's "/" entries with the extensions': one with a core command's name (`/github`) is folded into
    core's as more verbs, so the menu has one `/github` (get, add)."""
    out = list(core)
    for e in theirs:
        i = next((n for n, c in enumerate(out) if c["name"] == e["name"] and e["name"] in CORE_VERBS), None)
        if i is None:
            out.append(e)
            continue
        c, own = out[i], list(CORE_VERBS[e["name"]])
        first, rest = c["args"][0], c["args"][1:]
        out[i] = {**c, "usage": f"{c['usage']} · {e['usage']}", "extension": e["extension"],
                  "verbs": [{"name": v, "summary": c["summary"]} for v in own] + e["verbs"],
                  "args": [{**first, "choices": [*own, *(v["name"] for v in e["verbs"])]},
                           *({**a, "verbs": a.get("verbs") or own} for a in rest), *e["args"][1:]]}
    return out


# ---------------------------------------------------------------- running one from a channel

def parse(text: str) -> tuple[str, list[str]] | None:
    m = COMMAND.fullmatch((text or "").strip())
    if m is None:
        return None
    rest = m.group(2) or ""
    try:
        words = shlex.split(rest)
    except ValueError:           # an unclosed quote: words as typed
        words = rest.split()
    return m.group(1), words


def _typed(cmd, text: str) -> list[str] | None:
    """The words after a command's verb exactly as typed, quotes and the space after each kept, when it has a
    `pointman-words` param (a picture's prompt: `a sign that says "Open late"`); None for any other command. Only a
    named param's value loses the quotes around it."""
    props = cmd.params.get("properties") or {}
    if not any(s.get("format") == "pointman-words" for s in props.values()):
        return None
    named = rf"""({'|'.join(map(re.escape, props))})=(?:"([^"]*)"|'([^']*)'|(\S*))(?!\S)\s*"""
    return [f"{w[1]}={w[2] or w[3] or w[4] or ''}" if w[1] else w[0]
            for w in re.finditer(rf"{named}|\S+\s*", (text.strip().split(None, 2) + ["", ""])[2])]


def _params(ext_id: str, cmd, words: list[str], typed: bool = False) -> dict:
    """Words as the command's params: `name=value`, or in the order its schema lists them (the last
    takes the rest); one with `format = "pointman-words"` (a picture's prompt) takes every word that names no
    param, as typed (`typed`: words from _typed). Numbers and booleans as the schema says."""
    props = cmd.params.get("properties") or {}
    names, params, loose = list(props), {}, []
    for w in words:
        key, eq, value = w.partition("=")
        if eq and key in props:
            params[key] = value
        else:
            loose.append(w)
    free = [n for n in names if n not in params]
    free = [n for n in free if props[n].get("format") == "pointman-words"] or free
    for i, w in enumerate(loose):
        if i >= len(free):
            raise board.BoardError(f"/{ext_id} {cmd.slash} takes {', '.join(names) or 'nothing'}: "
                                   f"{' '.join(loose[i:])!r} is extra")
        params[free[i]] = ("" if typed else " ").join(loose[i:]).strip() if i == len(free) - 1 else w
        if i == len(free) - 1:
            break
    for name, value in list(params.items()):
        kind = (props.get(name) or {}).get("type")
        try:
            if kind == "integer":
                params[name] = int(value)
            elif kind == "number":
                params[name] = float(value)
            elif kind == "boolean":
                params[name] = str(value).lower() in ("1", "true", "yes", "on")
        except ValueError:
            raise board.BoardError(f"/{ext_id} {cmd.slash}: {name} is a {kind}, not {value!r}") from None
    errors = list(Draft202012Validator(cmd.params).iter_errors(params))
    if errors:
        raise board.BoardError(f"/{ext_id} {cmd.slash}: {errors[0].message}")
    return params


def _request(conn, kind: str, params: dict, p, machine: str, workspace_id: int, post_id: int) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at, post_id)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, db.dumps(params), p.handle, p.member_id, names.known_machine(conn, machine),
                         workspace_id, t, t,
                         post_id)).fetchone()[0]


def _device_of(conn, p) -> int | None:
    """The device whose app runs a command (its key's id), where a pane its answer opens goes; None for an agent, the
    CLI, or an app no device key has."""
    if getattr(p, "kind", None) != "human" or not getattr(p, "token_id", None):
        return None
    r = conn.execute("""SELECT id FROM devices WHERE token_id = ? AND member_id = ? AND replaced_by IS NULL
                        AND kind <> 'machine' ORDER BY id DESC LIMIT 1""", (p.token_id, p.member_id)).fetchone()
    return r["id"] if r else None


def run(conn, registry, p, text: str, *, channel_id: int, in_thread: int | None = None,
        workspace_id: int, card: bool = False) -> int | None:
    """A post that's an extension's slash command runs it: returns the answer's post, in the channel (in_thread: a
    reply in that post's thread), or None when the text isn't one (an ordinary post). Inside the caller's
    transaction. `card`: run from a person's app (RunCommand), where a form verb posts its card (MB-1190)."""
    parsed = parse(text)
    if parsed is None:
        return None
    ext_id, words = parsed
    if ext_id == TRACE and not machines_with(conn, workspace_id, TRACE):
        return _trace(conn, p, words, channel_id=channel_id, in_thread=in_thread, workspace_id=workspace_id)
    m = manifests(registry, conn, workspace_id).get(ext_id)
    if signs_in(m) and words[:1] == [SIGN_IN]:
        return _sign_in(conn, m, p, words[1:], channel_id=channel_id, in_thread=in_thread, workspace_id=workspace_id)
    if m is not None and m.harness is not None and words[:1] == [MIGRATE]:
        return _migrate(conn, m, p, words[1:], channel_id=channel_id, in_thread=in_thread, workspace_id=workspace_id)
    verbs = [c.slash for c in m.commands if c.slash] if m is not None else []
    core = CORE_VERBS.get(ext_id, ())            # a command core has too: /github get beside the extension's add
    if not verbs:
        if core:
            raise board.BoardError(f"/{ext_id} takes one of: {', '.join(core)}")
        return None
    if not words or m.slash(words[0]) is None:
        raise board.BoardError(f"/{ext_id} takes one of: {', '.join([*core, *verbs])}")
    cmd, rest = m.slash(words[0]), words[1:]
    if (typed := _typed(cmd, text)) is not None:
        rest = typed
    machines = machines_with(conn, workspace_id, ext_id)
    if not machines:
        raise board.BoardError(f"{m.extension.name} isn't on any machine here: add it on one first")
    if cmd.form and card:      # the app opens its form: the card it follows, In progress (MB-1190)
        return _form_card(conn, m, cmd, p, rest, machines, channel_id=channel_id, in_thread=in_thread,
                          workspace_id=workspace_id)
    if cmd.form:       # its values are sealed from the app's form, never posted: as a job it only says so (EXT-197)
        cred = next((f for f in m.credentials if f.id == cmd.form), None)
        raise board.BoardError(f"Open /{ext_id} {cmd.slash} in the app to fill in its {cred.title if cred else cmd.form}"
                               + (f". {cred.help}" if cred and cred.help else ""))
    # a machine named last wins; with none, the one it's on, or for a command that runs on any of them (EXT-65) the
    # first by name of those online now
    machine = rest.pop() if rest and rest[-1] in machines else \
        machines[0] if len(machines) == 1 else first_online(conn, machines) if cmd.machines == "any" else None
    if machine is None:
        raise board.BoardError(_which(conn, ext_id, words, machines, None if typed is None else text.strip()))
    kind, params = job(m, cmd, _params(ext_id, cmd, rest, typed is not None))
    device = _device_of(conn, p)
    meta = {"extension": {"id": ext_id, "name": m.extension.name, "command": cmd.kind, "machine": machine,
                          "asked_by": p.handle, "status": "running", "text": text.strip()[:300],
                          **({"asked_on": device} if device else {})}}
    author = machine_member(conn, machine) or p.member_id
    mid = board.post(conn, channel_id, author, f"{m.extension.name} is working on `/{ext_id} {cmd.slash}` "
                     f"(asked by {p.handle}).", in_thread=in_thread, meta=meta, machine=machine)
    meta["extension"]["job"] = _request(conn, kind, params, p, machine, workspace_id, mid)
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    return mid


def _form_card(conn, m, cmd, p, rest: list[str], machines: list[str], *, channel_id: int,
               in_thread: int | None, workspace_id: int) -> int:
    """A form verb run from a person's app (`/gdrive add aurelio [machine]`, MB-1190): its card, from the machine's
    member as other answers are, In progress until the sign-in or key it follows is done (form_cards.py). The label is
    `name=` or the first word left; the machine, one named last, or the one it's on, or the first online."""
    from . import form_cards, sign_ins

    machine = rest.pop() if rest and rest[-1] in machines else \
        machines[0] if len(machines) == 1 else first_online(conn, machines)
    at = next((i for i, w in enumerate(rest) if w.startswith("name=")), 0 if rest and "=" not in rest[0] else None)
    word = "" if at is None else rest[at].removeprefix("name=").strip()
    label = word.lower()
    # the card is the channel's to see: a word left over, or one shaped as the form's key, may be a key typed on the
    # line, so it's refused, and no error, post or card repeats it (loupe, [116303]; shipwright, [116633])
    if len(rest) > (at is not None) or word and _key_shaped(m, cmd.form, word):
        raise board.BoardError(f"/{m.extension.id} {cmd.slash} takes a label and a machine. Put the key in the form.")
    if label and not sign_ins.LABEL.fullmatch(label):
        raise board.BoardError(f"/{m.extension.id} {cmd.slash}: a label is lowercase letters, digits, . _ -")
    device = _device_of(conn, p)
    ext = {"id": m.extension.id, "name": m.extension.name, "command": cmd.kind, "machine": machine,
           "asked_by": p.handle, "status": "running", "form": cmd.form,
           "text": " ".join([f"/{m.extension.id} {cmd.slash}", *([label] if label else [])]),  # as understood
           **({"label": label} if label else {}), **({"asked_on": device} if device else {})}
    mid = board.post(conn, channel_id, machine_member(conn, machine) or p.member_id,
                     form_cards.sentence(m.extension.name, label, p.handle, "running"), in_thread=in_thread,
                     meta={"extension": ext}, machine=machine)
    form_cards.make(conn, post_id=mid, workspace_id=workspace_id, member_id=p.member_id, ext=m.extension.id,
                    form=cmd.form, label=label)
    return mid


def _key_shaped(m, form: str, word: str) -> bool:
    """Whether a word matches the pattern the form sets for its key, or for one of its hidden fields: a key typed
    where the label goes (`/grok add <key>`). The default pattern (.+) isn't the form's own, and matches any label."""
    cred = next((c for c in m.credentials if c.id == form), None)
    if cred is None:
        return False
    keys = [cred.value] if "value" in cred.model_fields_set else []
    keys += [f.value for f in cred.fields if not f.plain and "value" in f.model_fields_set]
    return any(re.fullmatch(k, word) for k in keys)


def _which(conn, ext_id: str, words: list[str], machines: list[str], line: str | None = None) -> str:
    """Which machine, for a command typed without one on an extension that's on several: the line to run with one
    named, the first online (EXT-197; the apps ask with a picker instead). `line`: the command as typed, to keep it so."""
    return (f"/{ext_id} {words[0]}: which machine? It's on {', '.join(machines)}. Run it with one: "
            f"{line or f'/{ext_id} {shlex.join(words)}'} {shlex.quote(first_online(conn, machines))}")


def _sign_in(conn, m, p, words: list[str], *, channel_id: int, in_thread: int | None, workspace_id: int) -> int:
    """`/antigravity add [machine] [--again]` (AGC-65): a post from the machine saying so, whose terminal (its meta's
    `extension.opening`) opens on the asker's device once it's in (`open_pending`), running `pointman <it> add` there,
    the harness's own sign-in. From an agent or the CLI, which have no screen: the line to run instead."""
    ext_id, name = m.extension.id, m.extension.name
    rest = [w for w in words if w != "--again"]
    line = f"pointman {ext_id} add" + (" --again" if len(rest) < len(words) else "")
    machines = machines_with(conn, workspace_id, ext_id)
    if not machines:
        raise board.BoardError(f"{name} isn't on any machine here: /add {ext_id} first")
    if len(rest) > 1 or rest and rest[0] not in machines:
        raise board.BoardError(f"/{ext_id} add [machine] [--again]: it's on {', '.join(machines)}")
    machine = rest[0] if rest else machines[0] if len(machines) == 1 else None
    if machine is None:
        raise board.BoardError(_which(conn, ext_id, [SIGN_IN, *words], machines))
    device = _device_of(conn, p)
    if m.harness.sign_in.device is not None:   # by a device code: its node runs it, its link and code on the post
        params = jobparams.params(HARNESS_COMMAND, {"harness": ext_id, "command": f"{ext_id}.{SIGN_IN}",
                                                    "args": m.harness.sign_in.device})
        meta = {"extension": {"id": ext_id, "name": name, "command": SIGN_IN, "machine": machine, "asked_by": p.handle,
                              "status": "running", "text": f"/{ext_id} add", **({"asked_on": device} if device else {})}}
        mid = board.post(conn, channel_id, machine_member(conn, machine) or p.member_id,
                         f"Signing {name} in on {machine}: its link and code come here.", in_thread=in_thread,
                         meta=meta, machine=machine)
        meta["extension"]["job"] = _request(conn, HARNESS_COMMAND, params, p, machine, workspace_id, mid)
        conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
        return mid
    if device is None:
        raise board.BoardError(f"/{ext_id} add opens a terminal on {machine} in the app: run it there, or `{line}` "
                               f"in a terminal on {machine}")
    spec = {"kind": "terminal", "terminal": {"kind": "shell", "machine": machine, "folder": None, "command": line}}
    meta = {"extension": {"id": ext_id, "name": name, "command": SIGN_IN, "machine": machine, "asked_by": p.handle,
                          "status": "done", "text": f"/{ext_id} add", "asked_on": device,
                          "opening": {"spec": spec, "channel": f"ch_{channel_id}", "person": p.member_id,
                                      "device": device, "workspace_id": workspace_id}}}
    return board.post(conn, channel_id, machine_member(conn, machine) or p.member_id,
                      f"Signing {name} in on {machine}: a terminal there opens beside this channel, running `{line}`.",
                      in_thread=in_thread, meta=meta, machine=machine)


def _migrate(conn, m, p, words: list[str], *, channel_id: int, in_thread: int | None, workspace_id: int) -> int:
    """`/claude migrate <old> <new>` (AGC-106): every agent here on this harness whose saved model is exactly <old>
    set to <new>, each as an edit of its settings (agent_registry.edit, audited as PATCH …/agents/{handle} is), which
    makes them core's, so a node's spawn report never puts <old> back. Anyone here may, agents too (James, 84733
    [115403]). A profile's model is its package's (extension.toml), changed by releasing it, not here. The answer lists
    each agent moved (no mention: it wakes no one), then the line that undoes it."""
    ext_id, usage = m.extension.id, f"/{m.extension.id} {MIGRATE} <old model> <new model>"
    if not words:    # alone: how many of its agents are on each model, to pick <old> from (James, 84733 [115414]),
        # as `/agents count --by model --harness <it>` says it (AGC-107: one way to count)
        on = agent_registry.counts(conn, workspace_id, "model", harness=ext_id)
        said = "\n".join([f"{m.extension.name} agents here by model (`default`: none saved, on its own):", "",
                          typed_text.view(agents_service_pb2.CountAgentsResponse(
                              counts=[agents_service_pb2.AgentCount(value=v, agents=n) for v, n in on])),
                          "", f"Move them: `{usage}`"]) if on else f"No {m.extension.name} agents here."
        return board.post(conn, channel_id, p.member_id, said, in_thread=in_thread)
    if len(words) != 2 or words[0] == words[1]:
        raise board.BoardError(f"{usage}: two different models")
    old, new = words
    try:
        agent_registry.check({"model": new})
    except agent_registry.Invalid as e:
        raise board.BoardError(f"{usage}: {e}") from None
    moved = []
    for r in conn.execute("""SELECT m.id, m.handle FROM members m JOIN agent_settings s ON s.member_id = m.id
                             JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ?
                             WHERE m.kind = 'agent' AND m.despawned_at IS NULL AND s.harness = ?
                             AND s.model = ? ORDER BY m.handle""", (workspace_id, ext_id, old)).fetchall():
        before, after = agent_registry.edit(conn, r["id"], workspace_id, p.member_id, {"model": new})
        audit.by(conn, p, "agent.settings", f"mem_{r['id']}", {"handle": r["handle"], "before": before,
                                                               "after": after}, workspace_id)
        moved.append(f"- @\u2060{r['handle']}: {old} → {new}")
    said = "\n".join([f"Moved {len(moved)} {m.extension.name} agent{'s' * (len(moved) != 1)} to `{new}`:", *moved,
                      "", f"Undo: `/{ext_id} {MIGRATE} {new} {old}`"]) if moved else \
        f"No {m.extension.name} agent here is on `{old}`: nothing changed."
    return board.post(conn, channel_id, p.member_id, said, in_thread=in_thread)


def _trace(conn, p, words: list[str], *, channel_id: int, in_thread: int | None, workspace_id: int) -> int:
    """`/trace [channel [ch_N]]` and `/trace live` (MB-1007): core's trace panes, which were the Trace extension's. A
    channel's waterfall (this one unless it names another) or the traces list, opened beside this channel on the
    asker's device once the post is in (`open_pending`), as `_sign_in`'s terminal is."""
    if words == ["live"]:
        spec, what = {"kind": "traces"}, "the traces list"
    elif words[:1] in ([], ["channel"]) and len(words) <= 2:
        n = words[1].removeprefix("ch_") if len(words) == 2 else str(channel_id)
        if not n.isdigit():
            raise board.BoardError(f"{TRACE_USAGE}: {words[1]} isn't a channel")
        ch = board.channel(conn, int(n))
        if not board.can_see(conn, ch, p.member_id):
            raise board.BoardError(board.unseen(ch))
        spec, what = {"kind": "trace", "channel": f"ch_{ch['id']}"}, f"ch_{ch['id']}'s trace"
    else:
        raise board.BoardError(TRACE_USAGE)
    device = _device_of(conn, p)
    if device is None:
        raise board.BoardError(f"/trace opens {what} in the app: run it there, or read it with `pointman traces`")
    meta = {"extension": {"id": TRACE, "name": "Trace", "command": TRACE, "asked_by": p.handle, "status": "done",
                          "text": f"/trace {' '.join(words)}".strip(), "asked_on": device,
                          "opening": {"spec": spec, "channel": f"ch_{channel_id}", "person": p.member_id,
                                      "device": device, "workspace_id": workspace_id}}}
    return board.post(conn, channel_id, p.member_id, f"Opening {what} beside this channel.", in_thread=in_thread,
                      meta=meta)


def open_pending(conn, post_id: int) -> None:
    """The pane a `/<harness> add` or `/trace` post opens (`_sign_in`, `_trace`), once the post is in: not inside a
    transaction."""
    row = conn.execute("SELECT meta FROM messages WHERE id = ?", (post_id,)).fetchone()
    o = ((db.loads(row["meta"], {}) or {}).get("extension") or {}).get("opening") if row is not None else None
    if o:
        try:
            open_answer_pane(conn, {**o, "post": post_id})
        except Exception:  # noqa: BLE001 - the post is in; only its terminal didn't open
            logging.getLogger(__name__).exception("post %s: opening its terminal failed", post_id)


# ---------------------------------------------------------------- answers and blocks

def check_blocks(blocks, m) -> tuple[list[dict], list[str]]:
    """The blocks the apps can draw, and why any others were left out."""
    if not isinstance(blocks, list):
        return [], ["blocks: a list"]
    out, problems = [], []
    for i, b in enumerate(blocks[:MAX_BLOCKS]):
        kind = b.get("type") if isinstance(b, dict) else None
        if kind == "text" and isinstance(b.get("markdown"), str):
            out.append({"type": "text", "markdown": b["markdown"][:MAX_TEXT]})
        elif kind == "chart" and isinstance(b.get("spec"), dict):
            try:
                spec, _ = charts.validate_spec(b["spec"])
                out.append({"type": "chart", "spec": spec.model_dump(mode="json")})
            except charts.ChartError as e:
                problems.append(f"block {i}: {e.code.value}{f' at {e.path}' if e.path else ''}: {e.message}")
        elif kind == "actions" and isinstance(b.get("buttons"), list):
            buttons = []
            for j, x in enumerate(b["buttons"][:MAX_BUTTONS]):
                x = x if isinstance(x, dict) else {}
                cmd, params = m.command(str(x.get("command"))), x.get("params") or {}
                if cmd is None or not str(x.get("title") or "").strip():
                    why = "a title and one of its own commands"
                elif not isinstance(params, dict):
                    why = "params: an object"
                else:
                    why = next((e.message for e in Draft202012Validator(cmd.params).iter_errors(params)), None)
                if why:
                    problems.append(f"block {i} button {j}: {why}")
                    continue
                buttons.append({"title": str(x["title"]).strip()[:40], "command": cmd.kind, "params": params,
                                **({"confirm": str(x["confirm"])[:200]} if x.get("confirm") else {})})
            if buttons:
                out.append({"type": "actions", "buttons": buttons})
        else:
            problems.append(f"block {i}: a text, chart or actions block")
    if len(blocks) > MAX_BLOCKS:
        problems.append(f"only the first {MAX_BLOCKS} blocks")
    return out, problems


def on_done(conn, registry, request, status: str, result, message: str | None) -> dict | None:
    """A job that answers a post (an extension's slash command, or a tap on one of its buttons) has
    finished: the post shows its answer, or why there's none. Returns the pane the answer opens, for
    `open_answer_pane` once this transaction is done (a layout saves in its own)."""
    row = conn.execute("SELECT * FROM messages WHERE id = ?", (request["post_id"],)).fetchone()
    if row is None or row["deleted"]:
        return None
    meta = db.loads(row["meta"], {}) or {}
    ext = meta.get("extension") or {}
    if ext.get("job") != request["id"]:
        return None                  # a later tap owns the post now
    from ..typed import blockrows   # (it imports conversations, which imports this module)

    m = manifests(registry, conn, request["workspace_id"]).get(ext.get("id"))
    body, opening, shown = row["body"], None, None
    if status == "done" and m is not None:
        answer = result if isinstance(result, dict) else {"text": str(result or "")}
        blocks, problems = check_blocks(answer.get("blocks") or [], m)
        if answer.get("pane") is not None:
            try:
                spec = answer_pane(answer["pane"], m, request["machine"])
            except ValueError as e:
                problems.append(f"pane: {e}")
            else:
                opening = {"spec": spec, "post": row["id"], "channel": f"ch_{row['channel_id']}",
                           "person": request["member_id"], "device": ext.get("asked_on"),
                           "workspace_id": request["workspace_id"]}
        text = str(answer.get("text") or "").strip()[:MAX_TEXT]
        body = text or "\n\n".join(b["markdown"] for b in blocks if b["type"] == "text") or \
            f"{ext.get('name')} answered `{ext.get('command')}`."
        shown, ext["status"] = blocks, "done"
        ext.pop("error", None)
        if problems:
            ext["problems"] = problems[:10]
        else:
            ext.pop("problems", None)
    else:
        why = (message or ("not an extension here any more" if m is None else status))[:500]
        ext["status"], ext["error"] = "failed", why
        if not ext.get("tapped"):   # a first answer that failed; a failed tap keeps what was there
            body, shown = f"{ext.get('name')} couldn't do `/{ext.get('id')} …`: {why}", []
    if status == "done" and isinstance(result, dict) and isinstance(result.get("version_id"), int):
        # the file its job published (its version says which job), on the post: a picture it made (EXT-274)
        conn.execute("""INSERT INTO message_attachments (message_id, position, asset_id, version_id)
                        SELECT ?, 0, v.asset_id, v.id FROM versions v
                        WHERE v.id = ? AND v.source::jsonb ->> 'request' = ? AND NOT EXISTS
                              (SELECT 1 FROM message_attachments WHERE message_id = ?)""",
                     (row["id"], result["version_id"], str(request["id"]), row["id"]))
    meta["extension"] = ext
    # an answer with a chart is a chart post (James, thread 649 [3985]: /rota usage as a chart today)
    kind = row["kind"] if shown is None else "chart" if any(b["type"] == "chart" for b in shown) else "message"
    conn.execute("UPDATE messages SET meta = ?, body = ?, kind = ?, updated_at = ? WHERE id = ?",
                 (db.dumps(meta), body, kind, db.now(), row["id"]))
    if shown is not None:   # its rows: its words where its blocks don't say them, its blocks, how it's going
        blockrows.rewrite(conn, row["id"], blockrows.displayed(conn, shown))
    return opening


def cancel(conn, post_id: int, member_id: int) -> bool:
    """CancelCommand on a verb's answer still running (MB-1190), inside the caller's transaction: only whoever ran it
    (its job's). Its job is cancelled, so its node stops and a late answer is dropped (a cancelled job stays so), and
    the post says Cancelled: failed, as apps from before this draw it, with `cancelled`. One that has ended is left as
    it is. Whether it changed."""
    from ..typed import blockrows   # (it imports conversations, which imports this module)

    row = conn.execute("SELECT meta FROM messages WHERE id = ? AND deleted = 0", (post_id,)).fetchone()
    ext = (db.loads(row["meta"], {}) or {}).get("extension") if row is not None else None
    if not isinstance(ext, dict) or not ext.get("job"):
        raise board.BoardError("post: a command's card")
    job = conn.execute("SELECT member_id, status FROM requests WHERE id = ?", (ext["job"],)).fetchone()
    if job is None or job["member_id"] != member_id:
        raise PermissionError("only whoever ran a command cancels it")
    if ext.get("status") != "running" or job["status"] not in ("queued", "running"):
        return False
    conn.execute("""UPDATE requests SET status = 'cancelled', message = 'cancelled by whoever ran it', updated_at = ?
                    WHERE id = ?""", (db.now(), ext["job"]))
    ext.update(status="failed", cancelled=True, error="Cancelled.")
    words = f"`{ext['text']}`" if ext.get("text") else f"`/{ext.get('id')} …`"
    conn.execute("UPDATE messages SET meta = ?, body = ?, updated_at = ? WHERE id = ?",
                 (db.dumps({**db.loads(row["meta"], {}), "extension": ext}),
                  f"{ext.get('name')}: {words} was cancelled.", db.now(), post_id))
    blockrows.rewrite(conn, post_id, [])
    return True


def said(conn, request, message: str) -> None:
    """What a harness's command says while it runs (its sign-in's link and code, AGC-104): its post shows it, until
    its answer."""
    row = conn.execute("SELECT meta FROM messages WHERE id = ?", (request["post_id"],)).fetchone()
    ext = (db.loads(row["meta"], {}) or {}).get("extension") or {} if row is not None else {}
    if ext.get("job") != request["id"] or ext.get("status") != "running":
        return
    from ..typed import blockrows   # (it imports conversations, which imports this module)

    conn.execute("UPDATE messages SET body = ?, updated_at = ? WHERE id = ?",
                 (message.strip()[:MAX_TEXT], db.now(), request["post_id"]))
    blockrows.rewrite(conn, request["post_id"], [])


def pane_named(registry, conn, workspace_id: int, extension: str, pane: str | None) -> str:
    """Which of the extension's panes to open: the one named, else its view, else its first. ValueError for one its
    catalogue doesn't declare, saying which it has, rather than a pane its node refuses while the app waits on it
    (EXT-224). An extension the catalogue doesn't know (a node's own folder) opens as asked."""
    m = manifests(registry, conn, workspace_id).get(extension)
    ids = [d.id for d in m.panes] if m else []
    if not pane:
        return ids[0] if ids and "view" not in ids else "view"
    if ids and pane not in ids:
        raise ValueError(f"{pane!r} isn't one of {extension}'s panes: {', '.join(ids)}")
    return pane


def answer_pane(value, m, machine: str) -> dict:
    """An answer's `pane: {open, target}` as the pane to open on `machine`, or ValueError saying what's wrong: one of
    the extension's own [[panes]] that a /command opens, with a target of an object no bigger than any pane's. A pane
    that opens on every node (`machines = "all"`, EXT-65) names none, so the app opens the whole group."""
    from . import panes

    if not isinstance(value, dict) or not isinstance(value.get("open"), str):
        raise ValueError('an object: {"open": one of its panes, "target": {…}}')
    decl = next((x for x in m.panes if x.id == value["open"]), None)
    if decl is None or "command" not in decl.opens:
        raise ValueError(f"{value['open']} isn't one of {m.extension.name}'s panes a command opens")
    try:
        target = panes.checked_target(value.get("target") or {})
    except panes.Refused as e:
        raise ValueError(e.message) from None
    return {"extension": m.extension.id, "open": decl.id, "target": target} | \
        ({} if decl.machines == "all" else {"machine": machine})


def open_answer_pane(conn, o: dict) -> str | None:
    """The pane a command's answer opens (on_done's `opening`): beside the post's channel, for whoever ran the command,
    on the device whose app asked, its node the machine that answered. The post's `extension.pane` says where it
    went, or its problems why it didn't. Not inside a transaction. Returns its address."""
    from types import SimpleNamespace

    from . import pane_agents, panes

    person = conn.execute("SELECT id, handle FROM members WHERE id = ?", (o["person"],)).fetchone()
    device = next((d for d in pane_agents.devices_of(conn, o["person"]) if d["id"] == o["device"]), None) \
        if person is not None and o["device"] else None
    address, why = None, "it opens for a person who ran the command from an app"
    if device is not None:
        opener = SimpleNamespace(handle=person["handle"], member_id=person["id"], token_id=device["token_id"],
                                 token_kind="app")
        try:
            _, address, _ = pane_agents.open_pane(conn, opener, person["id"], o["workspace_id"], pane=o["spec"],
                                               channel=o["channel"], device=device)
        except (pane_agents.Refused, panes.Refused) as e:
            why = e.message
    with db.transaction(conn):
        row = conn.execute("SELECT meta FROM messages WHERE id = ?", (o["post"],)).fetchone()
        meta = (db.loads(row["meta"], {}) or {}) if row is not None else None
        if meta is None:
            return address
        ext = meta.get("extension") or {}
        ext.pop("opening", None)
        if address:
            ext["pane"] = {"open": o["spec"].get("open") or o["spec"]["kind"], "at": address}
        else:
            ext["problems"] = [*(ext.get("problems") or []), f"pane: {why}"][:10]
        meta["extension"] = ext
        conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), o["post"]))
    return address


def tap(conn, registry, p, post_id: int, n: int, workspace_id: int) -> int:
    """Button n of a post's actions (counting every actions block's buttons in order): its command runs
    as the person who tapped it, on the post's machine, and its answer replaces the post's blocks."""
    from ..typed import blockrows   # (it imports conversations, which imports this module)

    row = conn.execute("SELECT * FROM messages WHERE id = ?", (post_id,)).fetchone()
    meta = (db.loads(row["meta"], {}) or {}) if row is not None and not row["deleted"] else {}
    ext = meta.get("extension") or {}
    buttons = blockrows.buttons(conn, post_id) if ext else []
    if not ext or not 0 <= n < len(buttons):
        raise board.BoardError("no such button on that post")
    if ext.get("status") == "running":
        raise board.BoardError(f"{ext.get('name')} is still answering: try again when it's done")
    m = manifests(registry, conn, workspace_id).get(ext.get("id"))
    button = buttons[n]
    cmd = m.command(button["command"]) if m is not None else None
    if cmd is None:
        raise board.BoardError(f"{ext.get('name')} no longer has {button['command']}")
    ext["job"] = _request(conn, cmd.kind, button.get("params") or {}, p, ext["machine"], workspace_id, post_id)
    ext.update(status="running", tapped_by=p.handle, tapped=button["title"])
    ext.pop("pane", None)
    if (device := _device_of(conn, p)) is not None:      # a pane its answer opens goes to the tapper's device
        ext["asked_on"] = device
    else:
        ext.pop("asked_on", None)
    meta["extension"] = ext
    conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), post_id))
    return ext["job"]
