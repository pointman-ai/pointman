"""Every hand-built request in Next and the client (`call(client, "CreatePost", json!({…}))`), its field names checked
against the API's descriptors: a name core's request doesn't have is refused by the client (http.rs), so it's a call that
can never work.

    uv run python crates/pointman-client/tests/check_requests.py [-v]    # -v: what it couldn't read, too

It reads the source, it doesn't run it: a request it can't pair with its method is listed under "not read" (a method named
in a guard's list, a request handed in as an argument, a Job's that comes later), and those are for a person to read.
Exit 1 when a name isn't one of the request's. First written for MB-827, where it found CreateSecretVersion's `thread`;
of the 27 names that version still flagged, 23 were its own misreading (two messages of one name, two helpers of one name,
a variable reused), fixed here, and 4 are KNOWN.
"""

import glob
import os
import re
import sys

from google.protobuf import descriptor_pb2

# each message by its full name, so two messages of one name (a nested Device, say) are told apart
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
FILES = descriptor_pb2.FileDescriptorSet()
with open(os.path.join(ROOT, "src/pointman/descriptors.pb"), "rb") as fh:
    FILES.ParseFromString(fh.read())
MESSAGES: dict[str, dict[str, str]] = {}      # full name -> {a field's names (JSON's, the proto's): its message or ""}
METHODS: dict[str, str] = {}                  # CreatePost -> its request's full name


def _message(at: str, m) -> None:
    full = f"{at}.{m.name}"
    MESSAGES[full] = {n: f.type_name for f in m.field for n in (f.name, f.json_name)}
    for inner in m.nested_type:
        _message(full, inner)


for f in FILES.file:
    for m in f.message_type:
        _message(f".{f.package}", m)
    if f.package == "pointman.v1":
        for s in f.service:
            METHODS.update({r.name: r.input_type for r in s.method})
# names that look wrong and aren't, read by a person
KNOWN = {
    "DeclinePermission.signed",          # posts::permission_request makes ApprovePermission's too; here it's given None
    "UpdateAgent.maxDuration",           # agent_profiles::update_request: these three go in its `changes`
    "UpdateAgent.maxRunsPerHour", "UpdateAgent.maxBudgetUsd",
}
FREE = (".google.protobuf.Struct", ".google.protobuf.Value")


def check(message: str, obj: list, at: str, said: list) -> None:
    fields = MESSAGES.get(message)
    if fields is None or message in FREE:
        return
    if fields.keys() == {"key", "value"}:     # a map's entry: its keys are the data's
        return
    for key, value in obj:
        if key not in fields and f"{at}.{key}" in KNOWN:
            continue
        if key not in fields:
            said.append(f"{at}.{key}: {message.removeprefix('.pointman.v1.')} has no {key}")
        elif value:
            check(fields[key], value, f"{at}.{key}", said)


STRING = re.compile(r'"((?:[^"\\]|\\.)*)"', re.S)


def obj_at(s: str, i: int):
    """The object literal at s[i] == "{": its (key, the object it holds or None) in order, and where it ends."""
    out, i, at_key = [], i + 1, True
    while i < len(s):
        c = s[i]
        if c == '"':
            m = STRING.match(s, i)
            colon = re.compile(r"\s*:(?!:)").match(s, m.end())
            i = m.end()
            if at_key and colon:
                out.append((m[1], None))
                i, at_key = colon.end(), False
        elif c == "{":
            inner, i = obj_at(s, i)
            _hold(out, inner, at_key)
        elif c in "([":
            depth = 0
            while i < len(s):
                if s[i] == '"':
                    i = STRING.match(s, i).end()
                    continue
                if s[i] == "{" and c == "[":
                    inner, i = obj_at(s, i)
                    _hold(out, inner, at_key)
                    continue
                depth += (s[i] in "([") - (s[i] in ")]")
                i += 1
                if depth == 0:
                    break
        elif c == "}":
            return out, i + 1
        else:
            at_key = at_key or c == ","
            i += 1
    return out, i


def _hold(out: list, inner: list, at_key: bool) -> None:
    if out and inner and not at_key and out[-1][1] is None:
        out[-1] = (out[-1][0], inner)


SOURCES = {}
for path in sorted(glob.glob(f"{ROOT}/macos-next/**/*.rs", recursive=True)
                   + glob.glob(f"{ROOT}/crates/pointman-client/src/**/*.rs", recursive=True)):
    rel = os.path.relpath(path, ROOT)
    if not re.search(r"(^|/)(vendor|patches|target)/", rel):
        src = open(path).read()
        tests = src.find("#[cfg(test)]\nmod ")
        # (// comments blanked, their length kept, so lines and offsets stay)
        live = src if tests < 0 else src[:tests]
        SOURCES[rel] = re.sub(r"(?m)^[ \t]*//.*$", lambda m: " " * len(m[0]), live)
JSON = r"(?:serde_json::)?json!\s*\(\s*\{"
FNS: dict[str, list] = {}
for rel, src in SOURCES.items():
    for m in re.finditer(r"\bfn (\w+)", src):
        FNS.setdefault(m[1], []).append((rel, m.start()))


def body_of(src: str, i: int) -> str:
    indent = re.match(r" *", src[src.rfind("\n", 0, i) + 1:])[0]
    end = re.compile(r"\n" + indent + r"\}").search(src, i)
    return src[i:end.end() if end else i + 3000]


def enclosing(src: str, i: int) -> str:
    starts = [m.start() for m in re.finditer(r"\n[ ]*(?:pub(?:\([^)]*\))? )?(?:async )?fn \w+", src[:i])]
    return src[starts[-1] if starts else 0:i]


def built(body: str, var: str) -> list:
    """What `var`, where it was last made, is made of: `let var = json!({…})` and `var["key"] = …`."""
    made = [m.start() for m in re.finditer(rf"let (?:mut )?{var}\b", body)]
    body = body[made[-1] if made else 0:]
    objs = [obj_at(body, m.end() - 1)[0]
            for m in re.finditer(rf"let (?:mut )?{var}(?:\s*:\s*[^=]+)?\s*=\s*{JSON}", body)]
    for m in re.finditer(rf'\b{var}\["(\w+)"\](\s*=\s*{JSON})?', body):
        objs.append([(m[1], obj_at(body, m.end() - 1)[0] if m[2] else None)])
    return objs


def function(rel: str, qualifier: str | None, name: str) -> list:
    """The functions `name` can be, called in `rel` as `qualifier::name`: the one in the module it names (through its
    `use … as`), else the one in `rel`, else the only one there is."""
    found = FNS.get(name, [])
    if qualifier:
        alias = re.search(rf"(\w+)(?:::\{{self)? as {qualifier}\b", SOURCES[rel])
        module = alias[1] if alias else qualifier
        return [x for x in found if os.path.basename(x[0]) in (f"{module}.rs",) or x[0].endswith(f"/{module}/mod.rs")
                or (module in ("crate", "super") and os.path.dirname(x[0]) == os.path.dirname(rel))]
    return [x for x in found if x[0] == rel] or (found if len(found) == 1 else [])


read, methods, wrong, unread = 0, set(), [], []
for rel, src in SOURCES.items():
    for m in re.finditer(r'"([A-Z][A-Za-z]+)"', src):
        method = m[1]
        if method not in METHODS:
            continue
        line, after = src.count("\n", 0, m.start()) + 1, src[m.end():m.end() + 300]
        skip = r'(?:\s*\}\s*else\s*\{\s*"\w+"\s*\}|\s*\})?\s*,\s*(?:req:\s*)?&?\s*'
        if re.match(skip + r"(?:serde_json::)?json!\s*\(\s*\{\s*\}\s*\)", after):     # everything left out
            read, methods = read + 1, methods | {method}
            continue
        literal = re.match(skip + JSON, after)
        called = re.match(skip + r"((?:\w+::)*)(\w+)\(", after)
        var = re.match(r"\s*,\s*(?:req:\s*)?&?\s*(\w+)\b(?!\s*[:(])(?:\s*[,).]|\s*\})", after)
        objs: list = []
        if literal:
            objs = [obj_at(src, m.end() + literal.end() - 1)[0]]
        elif called and called[2] not in ("ws", "call"):
            qualifier = called[1].rstrip(":").split("::")[-1] or None
            for where, i in function(rel, qualifier, called[2]):
                body = body_of(SOURCES[where], i)
                var_out = re.search(r"\n\s*(?:Some\(|Ok\()?(\w+)\)?\s*\n\s*\}$", body)
                tail = re.search(r"\{\s*" + JSON, body[:300]) or re.search(r"\n\s*(?:Some\(|Ok\()?" + JSON, body)
                if var_out:
                    objs += built(body, var_out[1])
                elif tail:
                    objs.append(obj_at(body, tail.end() - 1)[0])
        elif var:
            objs = built(enclosing(src, m.start()), var[1])
        objs = [o for o in objs if o]
        if not objs:
            unread.append(f"{rel}:{line} {method}")
            continue
        said: list = []
        for o in objs:
            check(METHODS[method], o, method, said)
        read, methods = read + 1, methods | {method}
        wrong += [f"{rel}:{line} {x}" for x in dict.fromkeys(said)]

print(f"{read} requests read, {len(methods)} methods; {len(wrong)} names core doesn't have; {len(unread)} not read")
for x in wrong:
    print("  ", x)
if "-v" in sys.argv:
    print("not read:")
    for x in unread:
        print("  ", x)
sys.exit(1 if wrong else 0)
