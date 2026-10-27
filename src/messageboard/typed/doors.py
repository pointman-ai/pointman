"""The doors each .proto service gets, derived by convention (TYPES-4, docs/dev/types.md "What it looks like"; James,
thread 5918 [19442]): its web routes, its MCP tools and its CLI commands, from each method's name and kind, its
resource's address, and its request's fields and comments. Core builds its routes and tools from these at start, and
the node's CLI derives the same commands from the same descriptors; `doors(descriptors())` is the whole set.

The descriptors are src/pointman/descriptors.pb (proto/tools/gen.sh: the .proto files with their comments), and the
option files' generated modules make their annotations read as values."""

from __future__ import annotations

import re
from functools import cache
from importlib import resources

from google.api import field_behavior_pb2 as behavior_pb2
from google.api import resource_pb2
from google.protobuf import descriptor_pb2

from buf.validate import validate_pb2
from pointman.v1 import options_pb2

STANDARD = ("Create", "Get", "List", "Update", "Delete")
HTTP = {"Create": "POST", "Get": "GET", "List": "GET", "Update": "PATCH", "Delete": "DELETE"}
SCALARS = {1: "number", 2: "number", 3: "integer", 4: "integer", 5: "integer", 8: "true or false", 9: "text",
           12: "bytes", 13: "integer", 17: "integer", 18: "integer"}
IMPLIED = {"workspace"}   # the caller's own: a flag in the CLI, never a tool input


def snake(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def kebab(name: str) -> str:
    return snake(name).replace("_", "-")


def plural(word: str) -> str:
    """Memory -> Memories, Process -> Processes, Post -> Posts (node/src/cli/doors.rs has the same)."""
    if word.endswith("y") and len(word) > 1 and word[-2].lower() not in "aeiou":
        return word[:-1] + "ies"
    return word + "es" if word.endswith(("s", "sh", "ch", "x")) else word + "s"


def singular(word: str) -> str:
    """Memories -> Memory, Posts -> Post."""
    if word.endswith("ies"):
        return word[:-3] + "y"
    return word[:-1] if word.endswith("s") else word


@cache
def descriptors() -> descriptor_pb2.FileDescriptorSet:
    """Every .proto file, with its comments: src/pointman/descriptors.pb."""
    return descriptor_pb2.FileDescriptorSet.FromString(resources.files("pointman").joinpath("descriptors.pb").read_bytes())


def comments(f) -> dict[tuple, str]:
    """Each element's comment: the one above it, else the one after it on its line."""
    return {tuple(loc.path): " ".join((loc.leading_comments or loc.trailing_comments).split())
            for loc in f.source_code_info.location if loc.leading_comments or loc.trailing_comments}


def doors(fds: descriptor_pb2.FileDescriptorSet) -> dict:
    """Each pointman service with its methods' doors, and the node's own tools: {"services": [{service, doc, file,
    methods: [...]}], "node_tools": [{mcp, doc, fields, callers}]}."""
    OUTPUT_ONLY, IDENTIFIER, REQUIRED = 3, 8, 2   # google.api.FieldBehavior
    messages: dict[str, tuple] = {}   # full name -> (DescriptorProto, its comments, its path)
    enums: dict[str, list[str]] = {}  # full name -> its values as people type them (normal, not PRIORITY_NORMAL)

    def words(enum) -> list[str]:
        prefix = re.sub(r"(?<!^)(?=[A-Z])", "_", enum.name).upper() + "_"
        return [v.name.removeprefix(prefix).lower() for v in enum.value if not v.name.endswith("UNSPECIFIED")]
    resources: dict[str, str] = {}    # short name -> pattern
    plurals: dict[str, str] = {}      # short name -> its declared plural (google.api.resource's `plural`: me, memories)

    def walk(f, msg, prefix, path, notes):
        full = f"{prefix}.{msg.name}"
        messages[full] = (msg, notes, path)
        if msg.options.HasExtension(resource_pb2.resource):
            res = msg.options.Extensions[resource_pb2.resource]
            resources[msg.name] = res.pattern[0]
            if res.plural:
                plurals[msg.name] = res.plural
        for i, inner in enumerate(msg.nested_type):
            walk(f, inner, full, path + (3, i), notes)
        for e in msg.enum_type:
            enums[f"{full}.{e.name}"] = words(e)

    for f in fds.file:
        notes = comments(f)
        for i, m in enumerate(f.message_type):
            walk(f, m, f".{f.package}", (4, i), notes)
        for e in f.enum_type:
            enums[f".{f.package}.{e.name}"] = words(e)

    def field_doc(msg_full: str, field, at: list[str] | None = None) -> dict:
        msg, notes, path = messages[msg_full]
        idx = list(msg.field).index(field)
        doc = notes.get(path + (2, idx), "")
        rules = field.options.Extensions[validate_pb2.field] if field.options.HasExtension(validate_pb2.field) else None
        kind = field.options.Extensions[options_pb2.text] if field.options.HasExtension(options_pb2.text) else 0
        if field.type == 11:   # a message
            short = field.type_name.rsplit(".", 1)[-1]
            if short == "ItemRef":
                typ = "task, epic, project or initiative id"
            elif field.type_name in (".google.protobuf.Timestamp", ".google.type.Date", ".google.protobuf.Duration"):
                typ = {"Timestamp": "time", "Date": "date (YYYY-MM-DD)", "Duration": "duration"}[short]
            elif short.endswith("Ref"):   # an id, or the name people use
                base = short[:-3].lower()
                typ = f"{base} id or " + {"project": "key", "member": "handle"}.get(base, "ref")
            elif map_entry(field):   # a map: its entries as people type them
                typ = "key=value"
            else:
                typ = f"{short[:-2].lower()} id" if short.endswith("Id") else short
        elif field.type == 14:   # an enum: its values as people type them
            typ = "one of " + ", ".join(enums.get(field.type_name, [field.type_name.rsplit(".", 1)[-1]]))
        else:
            typ = SCALARS.get(field.type, "text")
        limits = []
        if kind == 1:
            typ = "Markdown"
            limits.append("at most 40,000 characters")
        elif kind == 2:
            typ = "a title"
            limits.append("one line, at most 200 characters")
        behaviors = list(field.options.Extensions[behavior_pb2.field_behavior])
        required = REQUIRED in behaviors
        # a field that can be left out (proto3 `optional`, or one of a oneof's) is checked only when it's given, so its
        # own min_len or min_items doesn't make it required; a oneof's `required` says one of them is (typesfiles
        # [19761], typespeople [19763])
        present = field.proto3_optional or field.HasField("oneof_index")
        if rules is not None:
            if rules.required:
                required = True
            if rules.HasField("string"):
                if rules.string.min_len and not present:
                    required = True
                if rules.string.max_len:
                    limits.append(f"at most {rules.string.max_len:,} characters")
                if rules.string.pattern:
                    limits.append(f"matches {rules.string.pattern}")
            if rules.HasField("repeated") and rules.repeated.min_items:
                required = required or not present
                if rules.repeated.min_items > 1:
                    limits.append(f"at least {rules.repeated.min_items}")
        repeated = field.label == 3
        return {"name": field.name, "type": ("list of " + typ) if repeated else typ, "required": required,
                "optional": field.proto3_optional, "doc": doc, "limits": limits,
                # the doors' one shorthand (5918 [19472]): plain words where a block goes are a text block
                "words": field.type_name == ".pointman.v1.Block",
                # where it goes in the request: its fields' names from the top (`thread`, `task.title`, `page.after`;
                # doors.rs keeps it too, and neither prints it: surfaces.py)
                "at": at or [field.name]}


    def map_entry(field) -> bool:
        held = messages.get(field.type_name)
        return field.type == 11 and held is not None and held[0].options.map_entry

    def removal(field, at: list[str]) -> list[dict]:
        """An update's way to take keys off a map of Values (a config's values): `<map>_remove`, each key sent as null,
        which removes it (pm-cli, 5918 [19978])."""
        if not map_entry(field) or not any(v.name == "value" and v.type_name == ".google.protobuf.Value"
                                           for v in messages[field.type_name][0].field):
            return []
        return [{"name": f"{field.name}_remove", "type": "list of text", "required": False, "optional": False,
                 "doc": "Take these keys off.", "limits": [], "words": False, "at": at}]

    def node_only(field) -> bool:
        """Set only by callers other than people and agents (options.proto `set_by`: a post's `as_extension`, EXT-83):
        no tool input, command flag or help line."""
        by = set(field.options.Extensions[options_pb2.set_by])
        return bool(by) and not by & {options_pb2.CALLER_PERSON, options_pb2.CALLER_AGENT}

    def ref_of(type_name: str):
        """One kind's Ref (refs.proto, TYPES-20): its kind in words and whether it has a name; None for anything else
        (ObjectRef, a oneof of them, is one value)."""
        kind = type_name.removeprefix(".pointman.v1.")
        held = messages.get(type_name)
        if kind == type_name or not kind.endswith("Ref") or "." in kind or held is None:
            return None
        names = [f.name for f in held[0].field]
        if names[:1] != ["id"]:
            return None
        kind = kind[:-3]
        return ("task, epic, project or initiative" if kind == "Item" else snake(kind).replace("_", " ")), "name" in names

    def ref_docs(msg_full: str, field, at: list[str], needed: bool = False) -> list[dict]:
        """A reference's inputs, which say which half they are by their names (TYPES-20, docs/dev/types.md): `task`,
        its name (MB-12), and `task_id`, its id (a list: `reviewers` and `reviewers_ids`); one of the two when it's
        required (`needed`: the path holds it). A kind with no name: its id alone, under the field's name (`thread`).
        node/src/cli/doors.rs has the same."""
        kind, named = ref_of(field.type_name)
        d = field_doc(msg_full, field, at)
        many = field.label == 3
        lst = "list of " if many else ""
        inner = {f.name: f for f in messages[field.type_name][0].field}

        def limits(half: str) -> list[str]:
            return d["limits"] + field_doc(field.type_name, inner[half])["limits"]
        ident = dict(d, name=f"{field.name}_id{'s' if many else ''}" if named else field.name, type=f"{lst}{kind} id",
                     limits=limits("id"), ref="id", at=[*at, "id"])
        if not named:
            return [ident]
        either = {"either": field.name} if d["required"] or needed else {}
        doc = (f"`{field.name}` by their ids, instead of their names." if many
               else f"`{field.name}` by its id, instead of its name.")
        # (neither is required alone: one of the two is, when the field is)
        return [dict(d, type=f"{lst}{kind} name", limits=limits("name"), ref="name", required=False, at=[*at, "name"],
                     **either),
                dict(ident, doc=doc, required=False, **either)]

    def field_of(d: dict) -> str:
        """The request field an input sets: a reference's (`reviewers` for `reviewers_ids`), else its own name."""
        return d["at"][-2] if "ref" in d and len(d["at"]) >= 2 else d["name"]

    def real_oneof(msg) -> bool:
        """A oneof of its own, not the hidden one proto3 makes for each `optional` field."""
        return any(f.HasField("oneof_index") and not f.proto3_optional for f in msg.field)

    def settable(msg_full: str, update: bool, depth: int = 0, at: tuple = ()) -> list[dict]:
        """A resource's fields as inputs, one each (cairn, 5918 [19459]): never what core sets (output only, its
        id), and one level into a message it holds (Task's Work), so `--title`, not `--work`. A message that can be left
        out (`optional`: a Project's source) stays one input, as there's no telling its fields from its siblings'
        (source's `target` and Work's)."""
        msg = messages[msg_full][0]
        out = []
        for g in msg.field:
            behaviors = list(g.options.Extensions[behavior_pb2.field_behavior])
            if OUTPUT_ONLY in behaviors or IDENTIFIER in behaviors or node_only(g):
                continue
            inner, here = g.type_name, [*at, g.name]
            if (g.type == 11 and g.label != 3 and depth == 0 and not g.proto3_optional
                    and not inner.startswith(".google.")   # (a Struct is one value)
                    and not inner.endswith(("Id", "Ref")) and not real_oneof(messages[inner][0])):
                out += settable(inner, update, depth + 1, tuple(here))
                continue
            if ref_of(inner):
                for d in ref_docs(msg_full, g, here):
                    if update:
                        d["required"] = False
                        d.pop("either", None)
                    out.append(d)
                continue
            d = field_doc(msg_full, g, here)
            if update:
                d["required"] = False
            out.append(d)
            if update:
                out += removal(g, here)
        return out

    def method_inputs(req_full: str, verb: str, in_path: set[str] = frozenset()) -> tuple[list[dict], str | None]:
        """A request's fields as a method's inputs, and the resource kept as one input (its id the argument), if any:
        a reference in the path (`in_path`) needs one of its two halves."""
        req = messages[req_full][0]
        fields = {fl.name: fl for fl in req.field}
        docs = []
        whole = None   # a resource kept as one input, its id the argument (a block: one of many kinds)
        for fl in req.field:
            if fl.name in IMPLIED or fl.type_name == ".google.protobuf.FieldMask":
                continue   # the change list: the fields given
            if node_only(fl):
                continue   # the node's own (as_extension): no input for people or agents
            held = messages.get(fl.type_name)
            if verb in ("Create", "Update") and held and held[0].name in resources and fl.type == 11 and fl.label != 3:
                if real_oneof(held[0]):
                    whole = fl.name
                    d = field_doc(req_full, fl)
                    d["type"] = f"{held[0].name} (JSON file)"
                    docs.append(d)
                else:   # a list is changed by its _add and _remove when the request has them
                    edits = {n[:-4] for n in fields if n.endswith("_add")}
                    docs += [d for d in settable(fl.type_name, verb == "Update", at=(fl.name,))
                             if field_of(d) not in edits]
                continue
            if fl.name.endswith(("_add", "_remove")):
                ds = ref_docs(req_full, fl, [fl.name]) if ref_of(fl.type_name) else [field_doc(req_full, fl)]
                base = fl.name.rsplit("_", 1)[0]
                # (a reference's id input keeps its own words)
                ds[0]["doc"] = (f"Add to its {base}, keeping what's there." if fl.name.endswith("_add")
                                else f"Take these from its {base}.")
                docs += ds
                continue
            if fl.type_name.endswith(".PageRequest"):   # every list pages the same way
                docs += [{"name": "after", "type": "text", "required": False, "optional": True,
                          "doc": "The page after this one: the `next` of the last.", "limits": [],
                          "at": [fl.name, "after"]},
                         {"name": "limit", "type": "integer", "required": False, "optional": True,
                          "doc": "How many at most.", "limits": [], "at": [fl.name, "limit"]}]
                continue
            if ref_of(fl.type_name):
                docs += ref_docs(req_full, fl, [fl.name], fl.name in in_path)
                continue
            docs.append(field_doc(req_full, fl))
            if verb == "Update":
                docs += removal(fl, [fl.name])
        return docs, whole

    def callers_of(m) -> list[int]:
        return list(m.options.Extensions[options_pb2.callers]) or [1, 2]

    def said_as(callers: list[int]) -> list[str]:
        return [{1: "people", 2: "agents", 3: "nodes", 4: "anyone"}[c] for c in callers]

    # the node's own tools (TYPES-14): NodeToolService's methods agents may call, each an MCP tool the node serves
    # itself, named and taking its inputs as core's tools do; no route and no command
    node_tools = []
    for f in fds.file:
        if f.package != "pointman.node.v1":
            continue
        notes = comments(f)
        for si, svc in enumerate(f.service):
            if svc.name != "NodeToolService":
                continue
            for mi, m in enumerate(svc.method):
                callers = callers_of(m)
                if 2 not in callers:
                    continue
                verb = next((v for v in STANDARD if m.name.startswith(v)), re.match(r"[A-Z][a-z]*", m.name).group(0))
                node_tools.append({"mcp": snake(m.name), "doc": notes.get((6, si, 2, mi), ""),
                                   "fields": method_inputs(m.input_type, verb)[0], "callers": said_as(callers)})

    services = []
    for f in fds.file:
        if f.package != "pointman.v1":   # the web API's; other surfaces' calls (pointman.extension.v1, pointman.node.v1) aren't doors
            continue
        notes = comments(f)
        for si, svc in enumerate(f.service):
            methods = []
            for mi, m in enumerate(svc.method):
                def one(word: str) -> str | None:
                    """The resource a plural names: by its declared plural, else by the rule (Memories -> Memory)."""
                    named = next((r for r, pl in plurals.items() if pl.lower() == word.lower()), None)
                    return named or (singular(word) if singular(word) in resources else None)

                verb = next((v for v in STANDARD if m.name.startswith(v)), None)
                if verb:
                    noun = m.name[len(verb):]
                    noun = (one(noun) or singular(noun)) if verb == "List" else noun
                else:
                    first = re.match(r"[A-Z][a-z]*", m.name).group(0)
                    verb, noun = first, m.name[len(first):]
                if verb not in STANDARD and noun not in resources and one(noun) is not None:
                    noun = one(noun)    # (named in the plural: RecallMemories, SearchPosts)
                pattern = resources.get(noun)
                req_full = m.input_type
                req = messages[req_full][0]
                fields = {fl.name: fl for fl in req.field}
                # a custom verb acts on an item when its request names it (a field of the resource's name, or its id:
                # ArchiveProject's `project`), else on the whole collection (RecallMemories, OpenDm: POST
                # …/dms:open, AIP-136; typesconv [19716], typesfiles [19703])
                # (a singleton, its pattern ending in a word of its own, has no collection: me/avatar:generate;
                # typesasks, 5918 [19929])
                singleton = pattern is not None and not pattern.rsplit("/", 1)[-1].startswith("{")
                on_collection = (verb not in STANDARD and not singleton
                                 and not ({snake(noun), snake(noun) + "_id"} & set(fields)))
                if pattern is None:
                    path = None
                else:
                    item = "/v1/" + pattern
                    collection = item.rsplit("/", 1)[0]
                    if verb in ("Create", "List"):
                        path = collection
                    elif verb in HTTP:
                        path = item
                    else:
                        path = f"{collection if on_collection else item}:{verb[0].lower()}{verb[1:]}"
                    # a path variable is the request's field of that name, or the resource inside it (its id), or a
                    # reference's id (TYPES-20)
                    for var in re.findall(r"\{(\w+)\}", path):
                        held = fields.get(var)
                        if held is not None and held.type == 11 and (held.type_name.endswith("." + noun)
                                                                     or ref_of(held.type_name)):
                            path = path.replace("{" + var + "}", "{" + f"{var}.id" + "}")
                # the same call by a name: when the path ends in a named kind's id (not the workspace's), the path
                # without it, the name going in the query or the body (`…/tasks:get?task=MB-12`)
                last = re.match(r"\{(\w+)\.id\}", (path or "").rsplit("/", 1)[-1])
                by_name = last.group(1) if last and last.group(1) != "workspace" and last.group(1) in fields and \
                    (ref_of(fields[last.group(1)].type_name) or (None, False))[1] else None
                twin = None
                if by_name:
                    bare = path.replace("/{" + by_name + ".id}", "", 1)
                    twin = bare if ":" in bare.rsplit("/", 1)[-1] else f"{bare}:{verb.lower()}"
                http = HTTP.get(verb, "POST")
                in_path = set(re.findall(r"\{(\w+)", path or ""))
                docs, whole = method_inputs(req_full, verb, in_path)

                def pathed(d: dict) -> bool:   # a reference in the path, by either half: `task`, `task_id`
                    return d["name"] in in_path or ("ref" in d and len(d["at"]) == 2 and field_of(d) in in_path)
                for d in docs:
                    if pathed(d) and "either" not in d:
                        d["required"] = True
                rest = [d["name"] for d in docs if not pathed(d)]
                callers = callers_of(m)
                own = noun.lower()
                inputs = {d["name"] for d in docs}   # (an implied field isn't one: `workspaces get` reads your own)
                positional = [own] if own in inputs and verb not in ("Create", "List") and own != whole else []
                if whole and verb == "Update":   # the id from the path is the argument; the block itself a file
                    positional = [f"{own}_id"]
                    docs.insert(0, {"name": f"{own}_id", "type": f"{own} id", "required": True, "optional": False,
                                    "doc": f"The {own}.", "limits": [], "at": [whole, "id"]})
                if verb == "Create":   # what it's called or says: a required title or text first, else its words
                    words = ("Markdown", "a title", "text")
                    positional = ([d["name"] for d in docs if d["required"] and d["type"] in words][:1]
                                  or [d["name"] for d in docs if d["type"] in ("Markdown", "a title")][:1]
                                  or [d["name"] for d in docs if d.get("words") and d["type"].startswith("list of")][:1])
                flags = [d for d in docs if d["name"] not in positional]
                pairs = [g for g in dict.fromkeys(d["either"] for d in flags if "either" in d) if g not in positional]
                group = kebab(plurals.get(noun) or plural(noun))   # a singleton's own: `me`, not `mes`
                command = f"{group} {kebab(verb) if verb not in STANDARD else verb.lower()}"
                methods.append({
                    "method": m.name,
                    "doc": notes.get((6, si, 2, mi), ""),
                    "http": http,
                    "path": path,
                    "twin": twin,
                    "where": "body" if http in ("POST", "PATCH") else "query",
                    "rest": rest,
                    "mcp": snake(m.name) if 2 in callers else None,
                    "cli": f"pointman {command}",
                    "slash": f"/{command}",
                    "usage": "pointman " + command
                             + "".join(f" <{p}>..." if any(d["name"] == p and d.get("words") for d in docs) else f" <{p}>"
                                       for p in positional)
                             + "".join(f" --{kebab(d['name'])} <{d['type']}>" for d in flags if d["required"])
                             # one of a required reference's two: (--to <project name> | --to-id <project id>)
                             + "".join(f" (--{kebab(n['name'])} <{n['type']}> | --{kebab(i['name'])} <{i['type']}>)"
                                       for g in pairs
                                       for n in [next(d for d in flags if d.get("either") == g and d["ref"] == "name")]
                                       for i in [next(d for d in flags if d.get("either") == g and d["ref"] == "id")])
                             # (a pair shown above isn't among them)
                             + (" [flags]" if any(not d["required"] and d.get("either") not in pairs for d in flags)
                                else ""),
                    "callers": said_as(callers),
                    # on the caller's own machine, which core takes from its session (TYPES-14): an MCP tool only, no
                    # command or slash command
                    "from_machine": m.options.Extensions[options_pb2.from_machine],
                    "fields": docs,
                    "positional": positional,
                    "response": m.output_type.rsplit(".", 1)[-1],
                })
            services.append({"service": svc.name, "doc": notes.get((6, si), ""), "file": f.name, "methods": methods})
    return {"services": services, "node_tools": node_tools}
