"""The typed definitions (TYPES-4, docs/dev/types.md): proto/ is one set of .proto files, `buf lint` passes on them,
the Python types generated from them (proto/tools/gen.sh) are current, and a post goes through protobuf's standard JSON
and protovalidate's checks as the design has it."""

import filecmp
import shutil
import subprocess
from pathlib import Path

import protovalidate
import pytest
from google.protobuf import json_format

from pointman.v1 import blocks_pb2, posts_service_pb2, refs_pb2

ROOT = Path(__file__).resolve().parents[1]
BUF = ["npx", "-y", "@bufbuild/buf@1.75.0"]


def test_buf_lint_passes():
    if shutil.which("npx") is None:
        pytest.skip("buf runs through npx, and this machine has no Node")
    r = subprocess.run([*BUF, "lint"], cwd=ROOT / "proto", capture_output=True, text=True, timeout=600)
    assert r.returncode == 0, r.stdout + r.stderr


def test_the_generated_types_are_current(tmp_path):
    subprocess.run(["sh", str(ROOT / "proto/tools/gen.sh"), str(tmp_path)], cwd=ROOT, check=True, timeout=600)
    for pkg in ("pointman", "buf"):
        cmp = filecmp.dircmp(tmp_path / pkg, ROOT / "src" / pkg)
        stale = []

        def walk(d, at):
            stale.extend(f"{at}{n}" for n in d.diff_files + d.left_only + d.right_only if n != "__pycache__")
            for name, sub in d.subdirs.items():
                if name != "__pycache__":
                    walk(sub, f"{at}{name}/")
        walk(cmp, f"src/{pkg}/")
        assert not stale, f"run proto/tools/gen.sh: {stale}"
    # the Python SDK's standard-library types (TYPES-9)
    sdk = "messageboard/extensions/sdk/pointman_extension_types.py"
    assert (tmp_path / sdk).read_text() == (ROOT / "src" / sdk).read_text(), f"run proto/tools/gen.sh: src/{sdk}"


def post_request(**over):
    req = posts_service_pb2.CreatePostRequest(
        workspace=refs_pb2.WorkspaceRef(id="ws_1"), channel=refs_pb2.ChannelRef(id="ch_868"),
        blocks=[blocks_pb2.Block(text=blocks_pb2.Text(markdown="Release 50 is live."))])
    for k, v in over.items():
        if k == "blocks":
            del req.blocks[:]
            req.blocks.extend(v)
        else:
            getattr(req, k).CopyFrom(v)
    return req


def test_a_post_is_standard_json_both_ways():
    req = post_request(reply_to=refs_pb2.PostRef(id="post_19443"))
    wire = json_format.MessageToDict(req)
    assert wire == {"workspace": {"id": "ws_1"}, "channel": {"id": "ch_868"},
                    "blocks": [{"text": {"markdown": "Release 50 is live."}}], "replyTo": {"id": "post_19443"}}
    assert json_format.ParseDict(wire, posts_service_pb2.CreatePostRequest()) == req
    with pytest.raises(json_format.ParseError):   # unknown fields are refused on the way in, until a message says
        json_format.ParseDict({**wire, "text": "the old field"}, posts_service_pb2.CreatePostRequest())


def test_protovalidate_checks_a_post_on_the_way_in():
    protovalidate.validate(post_request())
    for bad, why in ((post_request(blocks=[]), "blocks"),
                     (post_request(channel=refs_pb2.ChannelRef(id="868")), "channel"),
                     (post_request(in_thread=refs_pb2.PostRef(id="ch_868")), "in_thread"),
                     (post_request(reply_to=refs_pb2.PostRef(id="task_12")), "reply_to")):
        with pytest.raises(protovalidate.ValidationError) as e:
            protovalidate.validate(bad)
        assert why in str(e.value), (why, e.value)


def test_the_doors_plurals():
    """Memory/Memories as Post/Posts (typesfiles, 5918 [19703]); node/src/cli/doors.rs has the same rules."""
    from messageboard.typed.doors import plural, singular

    for one, many in (("Post", "Posts"), ("Memory", "Memories"), ("Day", "Days"), ("Process", "Processes"),
                      ("Search", "Searches"), ("Box", "Boxes")):
        assert plural(one) == many and (singular(many) == one or many.endswith("es"))


def test_only_the_web_apis_package_has_doors():
    """A service in another surface's package (pointman.extension.v1's protocol, pointman.node.v1's socket) is no web
    call, MCP tool or command: the doors serve pointman.v1 only (patchbay, 5918 [19932]); doors.rs too."""
    from google.protobuf import descriptor_pb2

    from messageboard.typed.doors import descriptors, doors

    fds = descriptors()
    other = fds.file.add(name="pointman/extension/v1/protocol.proto", package="pointman.extension.v1",
                         dependency=["pointman/v1/posts_service.proto"])
    other.service.add(name="HostService").method.add(name="CreatePost", input_type=".pointman.v1.CreatePostRequest",
                                                          output_type=".pointman.v1.CreatePostResponse")
    assert isinstance(other, descriptor_pb2.FileDescriptorProto)
    served = {s["service"] for s in doors(fds)["services"]}
    assert "PostService" in served and "HostService" not in served


def test_the_nodes_own_tools_are_doors_of_their_own():
    """NodeToolService's methods agents may call are the node's own MCP tools (TYPES-14): doors under `node_tools`,
    named and taking their inputs as core's tools do, with no route or command (node/src/node_tools.rs serves them).
    None has the name of a call's tool: the node's list puts its own in place of core's of the same name."""
    from messageboard.typed.doors import descriptors, doors

    out = doors(descriptors())
    node = {t["mcp"]: t for t in out["node_tools"]}
    assert set(node) == {"look"}
    look = node["look"]
    assert set(look) == {"mcp", "doc", "fields", "callers"} and look["callers"] == ["agents"]
    assert look["doc"].startswith("See what's shared in your voice call right now")
    assert [(f["name"], f["type"], f["required"]) for f in look["fields"]] == [
        ("share", "call share id", False), ("region", "LookRegion", False)]
    assert look["fields"][0]["limits"] == ["matches ^share_[1-9][0-9]*$"] and look["fields"][0]["at"] == ["share", "id"]
    calls = {m["mcp"] for s in out["services"] for m in s["methods"] if m["mcp"]}
    assert len(calls) > 150 and not set(node) & calls


def test_a_method_on_the_callers_machine_says_so():
    """A method marked `from_machine` (options.proto, TYPES-14) works on the caller's own machine, which core takes from
    its session: its door says so, for the CLI and slash commands to leave it out. The secrets a machine seals, saves
    or reads have it, and a fixture marks one more (node/src/cli/doors.rs's test does the same)."""
    from google.protobuf import descriptor_pb2

    from messageboard.typed.doors import descriptors, doors
    from pointman.v1 import options_pb2

    fds = descriptor_pb2.FileDescriptorSet()
    fds.CopyFrom(descriptors())
    method = next(m for f in fds.file for s in f.service if s.name == "PostService" for m in s.method
                  if m.name == "CreatePost")
    method.options.Extensions[options_pb2.from_machine] = True
    secrets = [("SecretService", m) for m in ("ShareSecret", "StoreSecret", "SaveSecret", "UseSecret")]
    marked = [(s["service"], m["method"]) for s in doors(fds)["services"] for m in s["methods"] if m["from_machine"]]
    assert marked == [("PostService", "CreatePost"), *secrets]
    assert [(s["service"], m["method"]) for s in doors(descriptors())["services"] for m in s["methods"]
            if m["from_machine"]] == secrets


def test_core_writes_whole_numbers_as_integers():
    """Python's protobuf JSON writes a Struct's 5 as 5.0; core's answers write it as 5, the same number to every
    reader (jsonout.py; the node's writer too: typessocket, 5918 [19954])."""
    from google.protobuf import struct_pb2

    from messageboard.typed.jsonout import as_json

    s = struct_pb2.Struct()
    json_format.ParseDict({"count": 5, "share": 2.5, "rows": [[1, 2.0]], "big": 2.0 ** 60}, s)
    out = as_json(s)
    assert out["count"] == 5 and isinstance(out["count"], int) and out["share"] == 2.5
    assert out["rows"] == [[1, 2]] and all(isinstance(n, int) for n in out["rows"][0])
    assert isinstance(out["big"], float)   # past 2^53 a double is all it can be
