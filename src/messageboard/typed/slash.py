"""The slash commands from the .proto (TYPES-8, docs/dev/types.md): `/tasks list --query x` for each door the CLI has
as `pointman tasks list --query x`, run through POST …/commands/run (v1/commands.py) as its route runs it
(routes.endpoint): the callers checked, the request parsed (400) and validated (422, each violation's words), then
handed to the call's implementation.

A command's words become its request's fields as the CLI's do: the door's positionals in order (a list one takes the
rest), `--kebab value` for the others (each time for a list; `key=value` for a map's entry; a true or false one alone
is true), each read as its field's text is (routes.from_text; a block's words a text block, as mcp.value has it; a
free-form value, or any other message, as its JSON) and put at its place in the request (doors.py's `at`). A
reference is its name (`--task MB-12`, a leading @ or # off) or its id (`--task-id task_412`), each of a list's one
of the list (TYPES-20). The workspace is the caller's, and a channel the request names (with the thread in it) is
the one it's run in unless it says another. The reply is the response's standard JSON, in a code block."""

from __future__ import annotations

import asyncio
import inspect
import json
from functools import cache
from typing import Callable

import anyio
import protovalidate
from google.api import field_behavior_pb2 as behavior_pb2
from google.protobuf import json_format

from ..server import approvals
from ..server.v1.common import ApiError, encode
from . import refs
from .doors import descriptors, doors, kebab
from .routes import Call, all_impls, enum_prefix, from_text, kind_of, message, violations

CALLERS = {"people": 1, "agents": 2, "nodes": 3}
JSON_VALUES = {"google.protobuf.Struct", "google.protobuf.Value", "google.protobuf.ListValue"}


@cache
def table() -> dict[tuple[str, str], tuple[dict, type, Callable | None]]:
    """Each door by its words (`("tasks", "list")`): the door, its request's class, and its implementation (None
    where core doesn't serve it yet). Not one that works on the caller's own machine (options.proto `from_machine`):
    a post has no machine."""
    impls = all_impls()   # (which imports every area's generated messages first)
    services = {svc.name: svc for f in descriptors().file for svc in f.service}
    out = {}
    for s in doors(descriptors())["services"]:
        for d in s["methods"]:
            if d.get("from_machine"):
                continue
            _, group, verb = d["cli"].split(" ", 2)
            desc = next(m for m in services[s["service"]].method if m.name == d["method"])
            out[(group, verb)] = (d, message(desc.input_type), impls.get(f"{s['service']}.{d['method']}"))
    return out


def door(group: str, verb: str) -> dict | None:
    got = table().get((group, verb))
    return got[0] if got else None


def usage(d: dict) -> str:
    return "usage: /" + d["usage"].removeprefix("pointman ")


def takes(fields: dict, name: str, kind: str) -> bool:
    """Whether a request has a field `name` of message type `kind` (ChannelRef, PostRef)."""
    f = fields.get(name)
    return f is not None and f.message_type is not None and f.message_type.name == kind


def one_of(a, b) -> bool:
    """Whether two fields are halves of one oneof (CreatePost's `where`: a channel or a thread), so a request takes
    one of them, never both."""
    return a.containing_oneof is not None and b.containing_oneof is not None and \
        a.containing_oneof.full_name == b.containing_oneof.full_name


def run(group: str, verb: str, given: list[str], request, c, w, p, where) -> str:
    """`/group verb` and the words after it (`given`), run as `p` in workspace `w` (and where it's run, if anywhere:
    v1/commands.py's Where, a channel and the thread in it)."""
    d, cls, impl = table()[(group, verb)]
    if not allowed(d, p):
        raise ApiError(403, "forbidden", f"/{group} {verb} is for {' and '.join(d['callers'])}")
    if (p.name or "").startswith(approvals.TOKEN_PREFIX) and d["path"] and approvals.never(d["path"]):
        # a card never carries a route that makes a device, a pairing or a token, so never its command either
        raise ApiError(403, "forbidden", f"/{group} {verb} is the apps' own: an approval never runs it")
    if impl is None:
        raise ApiError(404, "not_found", f"/{group} {verb} isn't served yet")
    fields = {f.name: f for f in cls.DESCRIPTOR.fields}
    body = request_of(d, cls.DESCRIPTOR, given)
    if where is not None and not {"channel", "in_thread"} & body.keys() and takes(fields, "channel", "ChannelRef"):
        thread = where.in_thread is not None and takes(fields, "in_thread", "PostRef")
        if not (thread and one_of(fields["channel"], fields["in_thread"])):   # (a thread names its channel)
            body["channel"] = {"id": encode("channel", where.channel)}
        if thread:
            body["in_thread"] = {"id": encode("post", where.in_thread)}
    check_given(d, body)
    if "workspace" in fields:
        body["workspace"] = {"id": encode("workspace", w.id)}
    try:
        req = json_format.ParseDict(body, cls())
    except json_format.ParseError as e:
        raise ApiError(400, "invalid_request", f"{e}: {usage(d)}") from None
    try:
        protovalidate.validate(req)
    except protovalidate.ValidationError as e:
        raise ApiError(422, "invalid_request", "; ".join(f"{v['field']}: {v['message']}" for v in violations(e)),
                       more={"violations": violations(e)}) from None
    update = d["method"].startswith("Update")
    before = was(group, body, request, c, w, p) if update else None
    out = refs.called(impl, req, Call(request, c, w if "workspace" in fields else None, p))
    if inspect.isawaitable(out):   # an async one (a long poll): on the event loop, as its route is
        out = awaited(out, f"/{group} {verb}")
    if update:
        return changed(out, before, {k: v for k, v in body.items() if k not in refs_of(d) | {"workspace", "channel", "in_thread"}})
    return "```json\n" + json.dumps(json_format.MessageToDict(out), indent=2, ensure_ascii=False) + "\n```"


def allowed(d: dict, p) -> bool:
    return "anyone" in d["callers"] or kind_of(p) in {CALLERS[x] for x in d["callers"] if x in CALLERS}


# ---------------------------------------------------------------- an update's answer (MB-959)

def was(group: str, body: dict, request, c, w, p):
    """The record before an update: its group's own get, with the update's references (`/agents get loupe` before
    `/agents update loupe …`). None when the group has no get, or it can't be read so."""
    got = table().get((group, "get"))
    if got is None or got[2] is None or not allowed(got[0], p):
        return None
    _, cls, impl = got
    names = {f.name for f in cls.DESCRIPTOR.fields}
    try:
        req = json_format.ParseDict({k: v for k, v in body.items() if k in names}, cls())
        out = refs.called(impl, req, Call(request, c, w if "workspace" in names else None, p))
        return awaited(out, f"/{group} get") if inspect.isawaitable(out) else out
    except (ApiError, json_format.ParseError):
        return None


def refs_of(d: dict) -> set[str]:
    """The request's fields that name what's updated (its positional reference: `/agents update loupe`), not what
    changes (`--access-add @scene` is a reference too, and a change)."""
    return {f["at"][0] for f in d["fields"] if f["name"] in d["positional"]}


OUTPUT_ONLY = 3   # google.api.FieldBehavior


def flat(value, desc, asked: set[str], at: str = "") -> dict[str, object]:
    """A record's fields by their path (`limits.max_duration`), down its records; a list or a map is one value. Not
    what core sets itself (OUTPUT_ONLY: its time, who changed it, where its settings came from), which any write
    changes, unless the request named it (`--access-add` changes a secret's `access`)."""
    if desc is None or not isinstance(value, dict):
        return {at: value}
    out: dict[str, object] = {}
    for k, v in value.items():
        f = desc.fields_by_name.get(k)
        if f is not None and k not in asked and OUTPUT_ONLY in f.GetOptions().Extensions[behavior_pb2.field_behavior]:
            continue
        if f is not None and f.enum_type is not None:   # as people type it: priority high, not PRIORITY_HIGH
            v = [word(f.enum_type, x) for x in v] if isinstance(v, list) else word(f.enum_type, v)
        m = f.message_type if f is not None and not f.is_repeated else None
        inner = m if m is not None and not m.full_name.startswith("google.protobuf.") else None
        out.update(flat(v, inner, asked, f"{at}.{k}" if at else k))
    return out


def word(enum, name):
    """An enum's value as its word (PRIORITY_HIGH: high), the one `--priority high` takes (routes.from_text)."""
    return name.removeprefix(enum_prefix(enum)).lower() if isinstance(name, str) else name


def named(body) -> set[str]:
    """Every field a request sets, at any depth, a list's change as its list (`access_add`: `access`)."""
    if not isinstance(body, dict):
        return set()
    return {n for k, v in body.items() for n in (k, k.removesuffix("_add").removesuffix("_remove"), *named(v))}


def said(v) -> str:
    """A value on one diff line: text as it is, unless it has lines of its own (notes), then as JSON, as is anything
    else."""
    return v if isinstance(v, str) and "\n" not in v else json.dumps(v, ensure_ascii=False, separators=(", ", ": "))


def changed(out, before, asked: dict) -> str:
    """An update's answer: that it's done, on what, then only what changed, as a diff: each field's old value (`-`)
    and new (`+`), the record from its get before beside the update's answer. With no get, the fields the request
    set, new values only. Not the whole record (James, thread 1018 [73729])."""
    after = json_format.MessageToDict(out, preserving_proto_field_name=True)
    old = json_format.MessageToDict(before, preserving_proto_field_name=True) if before is not None else {}
    fields = out.DESCRIPTOR.fields_by_name
    key = next((k for k, v in after.items() if isinstance(v, dict) and (not old or k in old)
                and fields[k].message_type.name not in ("Job", "Linked")), None)
    record = after.get(key, {})
    who = (f"@{record['handle']}" if "handle" in record else
           next((str(record[k]) for k in ("ref", "name", "title", "id") if k in record), key or "it"))
    if before is not None and key is not None:
        desc = fields[key].message_type
        then, now = flat(old.get(key, {}), desc, named(asked)), flat(record, desc, named(asked))
        lines = [line for k in dict.fromkeys([*then, *now]) if then.get(k) != now.get(k)
                 for line in ([f"- {k}: {said(then[k])}"] if k in then else [])
                 + ([f"+ {k}: {said(now[k])}"] if k in now else [])]
        if not lines:
            return f"**{who}: nothing changed.**"
    else:
        one = next(iter(asked.values()), None)
        set_ = one if len(asked) == 1 and isinstance(one, dict) else asked
        desc = fields[key].message_type if key is not None else None
        lines = [f"+ {k}: {said(v)}" for k, v in (flat(set_, desc, named(set_)) if desc else set_).items()]
    job = after.get("job", {})
    if job and job.get("state", "STATE_QUEUED") != "STATE_DONE":   # its node applies it: the next step, then the job
        machine = (job.get("machine") or {}).get("name") or who
        offline = key is not None and "online" in fields[key].message_type.fields_by_name and not record.get("online")
        doing = ("is applying it" if job.get("state") == "STATE_RUNNING" else
                 "applies it when it's back online" if offline else "applies it next")
        head = f"**{who}: queued.** {machine} {doing} ({job['id']})."
    else:
        head = f"**{who}: updated.**"
    return head + ("\n```diff\n" + "\n".join(lines) + "\n```" if lines else "")


def awaited(out, name: str):
    """An async implementation's answer, from the worker thread the run route is in. Called on the event loop itself
    (CommandService's RunCommand, under /next), it can't be waited for there."""
    try:
        asyncio.get_running_loop()
    except RuntimeError:
        async def wait():
            return await out
        return anyio.from_thread.run(wait)
    out.close()
    raise ApiError(400, "invalid_request", f"{name} runs from POST …/commands/run or its own route, not from here")


# ---------------------------------------------------------------- words to a request


def request_of(d: dict, desc, given: list[str]) -> dict:
    """The request's JSON from the command's words, each at its field's place."""
    bad = usage(d)
    inputs = {f["name"]: f for f in d["fields"]}
    flags = {kebab(f["name"]): f for f in d["fields"] if f["name"] not in d["positional"]}
    out: dict = {}
    words: list[str] = []
    i = 0
    while i < len(given):
        word = given[i]
        if not word.startswith("--"):
            words.append(word)
            i += 1
            continue
        key, eq, text = word[2:].partition("=")
        f = flags.get(key)
        if f is None:
            raise ApiError(400, "invalid_request", f"--{key} isn't one of its flags: {bad}")
        leaf = field_at(desc, f["at"])
        ref = field_at(desc, f["at"][:-1]) if "ref" in f else None
        if not eq:
            # a true or false one alone is true; any other takes the word after it
            if leaf.type == leaf.TYPE_BOOL and (i + 1 >= len(given) or given[i + 1].lower() not in ("true", "false")):
                text = "true"
            elif i + 1 >= len(given):
                raise ApiError(400, "invalid_request", f"--{key} takes a value: {bad}")
            else:
                i += 1
                text = given[i]
        put(out, f["at"], leaf, text, bad, ref)
        i += 1
    for name in d["positional"]:
        f = inputs[name]
        leaf = field_at(desc, f["at"])
        ref = field_at(desc, f["at"][:-1]) if "ref" in f else None
        taken = words if (ref or leaf).is_repeated else words[:1]
        for text in taken:
            put(out, f["at"], leaf, text, bad, ref)
        words = words[len(taken):]
    if words:
        raise ApiError(400, "invalid_request", f"{' '.join(words)!r} is more than it takes: {bad}")
    return out


def check_given(d: dict, body: dict) -> None:
    """Every input the door says is required is there, and one of each required reference's two (`either`)."""
    def what(f: dict) -> str:
        return f"<{f['name']}>" if f["name"] in d["positional"] else f"--{kebab(f['name'])}"
    for f in d["fields"]:
        if f["required"] and not has(body, f["at"]):
            raise ApiError(400, "invalid_request", f"{what(f)} is missing: {usage(d)}")
    for g in dict.fromkeys(f["either"] for f in d["fields"] if "either" in f):
        pair = [f for f in d["fields"] if f.get("either") == g]
        if not any(has(body, f["at"]) for f in pair):
            raise ApiError(400, "invalid_request", f"{' or '.join(what(f) for f in pair)} is missing: {usage(d)}")


def field_at(desc, at: list[str]):
    """The field a door's input is, from the request's descriptor down its place."""
    f = None
    for name in at:
        f = desc.fields_by_name[name]
        desc = f.message_type
    return f


def has(body, at: list[str]) -> bool:
    for i, name in enumerate(at):
        if isinstance(body, list):   # a list of references: any of them
            return any(has(x, at[i:]) for x in body)
        if not isinstance(body, dict) or name not in body:
            return False
        body = body[name]
    return True


def put(body: dict, at: list[str], f, text: str, bad: str, ref=None) -> None:
    """One word's value at its place: a list's added to, a map's `key=value` entry set, anything else set once; a
    reference's half (`ref`, the reference: at's last is `id` or `name`) its name without a leading @ or #, and each
    of a list's one of the list."""
    if ref is not None:
        which = at[-1]
        text = text[1:] if which == "name" and text[:1] in ("@", "#") else text
        for name in at[:-2]:
            body = body.setdefault(name, {})
        if ref.is_repeated:
            body.setdefault(at[-2], []).append({which: text})
            return
        body = body.setdefault(at[-2], {})
        if which in body:
            named = which == "id" and "name" in ref.message_type.fields_by_name
            raise ApiError(400, "invalid_request", f"--{kebab(at[-2])}{'-id' if named else ''} is given twice: {bad}")
        body[which] = text
        return
    for name in at[:-1]:
        body = body.setdefault(name, {})
    name = at[-1]
    m = f.message_type
    if m is not None and m.GetOptions().map_entry:
        key, eq, value = text.partition("=")
        if not eq or not key:
            raise ApiError(400, "invalid_request", f"--{kebab(name)} takes key=value: {bad}")
        body.setdefault(name, {})[key] = read(m.fields_by_name["value"], value)
    elif f.is_repeated:
        body.setdefault(name, []).append(read(f, text))
    elif name in body:
        raise ApiError(400, "invalid_request", f"--{kebab(name)} is given twice: {bad}")
    else:
        body[name] = read(f, text)


def read(f, text: str):
    """A word as its field's JSON (routes.from_text): a block's words a text block, and a free-form value as JSON
    (or, when it isn't, as text)."""
    m = f.message_type
    if m is None:
        return from_text(f, text)
    if m.full_name == "pointman.v1.Block":
        return {"text": {"markdown": text}}
    if m.full_name in JSON_VALUES:
        try:
            return json.loads(text)
        except ValueError:
            return text
    if m.full_name.startswith("google.protobuf.") and [g.name for g in m.fields] == ["value"]:
        return from_text(m.fields[0], text)   # a wrapper's JSON is its value's
    if m.full_name.startswith("google.protobuf."):
        return text   # a Timestamp, a Duration, a FieldMask: their JSON is text
    if text.lstrip().startswith("{"):   # any other message as its JSON (a health fix: {"machine": …})
        try:
            return json.loads(text)
        except ValueError:
            pass
    return from_text(f, text)
