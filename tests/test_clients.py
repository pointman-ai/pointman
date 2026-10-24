"""Clients are extensions (James, thread 10399 [10869]: "I don't see why we would have an allow list … the clients
should be treated as extensions, so `pm add codex` should be all we need there"): claude, codex and gemini are
catalogue entries of kind `client`, each node says which it has installed (the stream's `clients`), and core refuses
a spawn or holds a wake for one its node hasn't got, saying `pm add <client> --nodes <machine>`. The node's half (npm
into its own folder, the person's own install left alone) is node/src/clients.rs and node/tests/clients.rs."""

import json
import re
import time
from pathlib import Path

import pytest

from messageboard.extensions import manifest
from messageboard.server import db, spawning, unheard, waking
from tests.conftest import put_in_catalogue
from tests.fake_ext_node import stream_node
from tests.fake_waker import FakeNode
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_extension_releases import catalogue
from tests.test_server import make_token
from tests.test_v1 import app_token

KINDS = ["extension.install", "extension.remove"]


@pytest.fixture(autouse=True)
def stream_on(monkeypatch):
    """Nodes are on the stream (set before env makes core)."""
    monkeypatch.setenv("MB_STREAM", "1")


def entry(c, h, ext: str) -> dict:
    """One of the workspace's extensions (ListExtensions)."""
    r = c.get("/v1/workspaces/ws_1/extensions", headers=h)
    assert r.status_code == 200, r.text
    return next(i for i in r.json()["extensions"] if i["id"]["value"] == ext)


def test_an_extensions_kind_stays_open_in_the_spec(env):  # noqa: F811
    """A plain string, never an enum (loupe, thread 10873 [11045]): an app's generated client then reads a kind added
    after it was built, and shows it as a plain row rather than failing the whole list."""
    schemas = env["client"].get("/v1/openapi.json").json()["components"]["schemas"]
    kind = schemas["Extension"]["properties"]["kind"]
    kind = schemas[kind["$ref"].rsplit("/", 1)[-1]] if "$ref" in kind else kind
    # GAP (TYPES-12): the typed spec gives every enum its values (ExtensionKind: KIND_EXTENSION, …, KIND_PROFILE),
    # so a kind added later is one an app's generated client doesn't know
    assert kind["type"] == "string" and "enum" not in kind, kind
    for known in ("extension", "behaviour", "mcp", "client"):
        assert known in kind["description"], known


HEAD = '[extension]\nid = "aider"\nname = "Aider"\nversion = "0.1.0"\npublisher = "aurelio"\nsummary = "s"\n'
# a client v2 (AGC-17, thread 16150) with every table: one a node runs from its manifest, nothing of it built in
FULL = HEAD + """
[client]
binaries = ["aider", "aider-chat"]
protocol = "text"
home_env = "AIDER_HOME"
api_keys = ["OPENAI_API_KEY"]

[client.install]
from = "binary"
url = "https://example.com/aider-{platform}.tar.gz"
sha256 = { darwin-arm64 = "%s", linux-x64 = "%s" }

[client.sign_in]
how = "aider --login"

[client.run]
args = ["--yes", "{model}", "{add_dirs}", "{session}", "{mcp}", "{instructions}", "{permissions}",
        "--history={home}/history.md", "{prompt}"]
model = ["--model", "{value}"]
add_dir = ["--read", "{value}"]
new_session = ["--session-id={value}"]
resume = ["--resume", "{value}"]
permissions = { auto = ["--yes-always"], plan = ["--dry-run"] }

[client.mcp]
via = "flag"
args = ["--mcp", "{value}"]
drop = ["type"]

[client.instructions]
via = "file"
file = "CONVENTIONS.md"

[client.limits]
words = ["rate limit reached", "quota (exceeded|used up)"]
""" % ("a" * 64, "b" * 64)
MINIMAL = HEAD + '[client]\nbinaries = ["aider"]\nprotocol = "text"\n[client.install]\nfrom = "npm"\npackage = "aider-chat"\n'


def test_a_client_is_data_and_stands_alone():
    """[client] v2 (AGC-17): its programs, how its runs talk, how a node installs it, signs it in and runs it,
    how MCP servers and the node's guidance reach it, and its words for a usage limit. Nothing else beside it."""
    m = manifest.parse(FULL)
    c = m.client
    assert not m.service, "installed on nodes, not run in core"
    assert (c.npm, c.binaries, c.protocol, c.home_env, c.api_keys) == \
        (None, ["aider", "aider-chat"], "text", "AIDER_HOME", ["OPENAI_API_KEY"]), "npm is optional"
    assert (c.install.from_, c.install.sha256["darwin-arm64"]) == ("binary", "a" * 64)
    assert (c.sign_in.how, c.sign_in.check) == ("aider --login", []), "no check: it can't say"
    assert (c.run.prompt, c.run.permissions.auto, c.run.permissions.default) == ("arg", ["--yes-always"], [])
    assert (c.mcp.via, c.mcp.args, c.mcp.rename, c.mcp.drop) == ("flag", ["--mcp", "{value}"], {}, ["type"])
    assert (c.instructions.via, c.instructions.file, c.limits.words[1]) == \
        ("file", "CONVENTIONS.md", "quota (exceeded|used up)")
    bare = manifest.parse(MINIMAL).client
    assert (bare.sign_in, bare.run, bare.mcp.via, bare.instructions.via, bare.limits) == \
        (None, None, "none", "prompt", None), "absent: no MCP, guidance with the prompt"
    with pytest.raises(manifest.ManifestError, match=re.escape("a client stands alone: no [run], [behavior]")):
        manifest.parse(MINIMAL + "[behavior]\n")
    with pytest.raises(manifest.ManifestError, match="a client stands alone"):
        manifest.parse(MINIMAL + '[[links]]\nkind = "pull"\nmatch = "https://x/{n}"\nshow = ["number"]\n')


@pytest.mark.parametrize("change, words", [
    # strict: a key it doesn't know, in any of its tables
    (('protocol = "text"', 'protocol = "text"\nbinary = "aider"'), "client.binary: Extra inputs"),
    (("[client.sign_in]", '[client.sign_in]\nwhen = "first"'), "client.sign_in.when: Extra inputs"),
    (("[client.run]", '[client.run]\nenv = ["X"]'), "client.run.env: Extra inputs"),
    (("permissions = { auto", "permissions = { bypass = [], auto"), "client.run.permissions.bypass: Extra inputs"),
    (('from = "binary"', 'from_ = "binary"'), "client.install.from: Field required"),
    # live: true or false, and only for a client whose session takes words mid-turn (AGC-69)
    (('protocol = "text"', 'protocol = "text"\nlive = "yes"'), "client.live: Input should be a valid boolean"),
    (('protocol = "text"', 'protocol = "text"\nlive = true'), "client.live: a live session takes words mid-turn"),
    # the patterns
    (('binaries = ["aider", "aider-chat"]', "binaries = []"), "client.binaries: List should have at least 1 item"),
    (('binaries = ["aider", "aider-chat"]', 'binaries = ["a", "b", "c", "d", "e"]'), "at most 4 items"),
    (('binaries = ["aider", "aider-chat"]', 'binaries = ["../aider"]'), "client.binaries.0: String should match"),
    (('protocol = "text"', 'protocol = "json"'), "client.protocol: Input should be"),
    (('home_env = "AIDER_HOME"', 'home_env = "aider_home"'), "client.home_env: String should match"),
    (('api_keys = ["OPENAI_API_KEY"]', 'api_keys = ["OPENAI KEY"]'), "client.api_keys.0: String should match"),
    (('protocol = "text"', 'protocol = "text"\nnpm = "aider; rm -rf ~"'), "client.npm: String should match"),
    (('how = "aider --login"', 'how = "' + "x" * 81 + '"'), "client.sign_in.how: String should have at most 80"),
    (('how = "aider --login"', 'check = ["--check"]'), "client.sign_in.how: Field required"),
    (('words = ["rate limit reached"', 'words = ["rate (limit"'), "isn't a regular expression"),
    (("[client.limits]", "[client.limits]\nwhen = 1"), "client.limits.when: Extra inputs"),
    # the per-`from` requirements
    (('from = "binary"', 'from = "release"'), 'from = "release" needs repo'),
    (('url = "https', 'repo = "a/b"\nurl = "https'), 'repo is only for from = "release"'),
    (('sha256 = { darwin-arm64 = "', 'sha256x = { darwin-arm64 = "'), "client.install.sha256x: Extra inputs"),
    (('url = "https://example.com/aider-{platform}.tar.gz"', ""), 'from = "binary" needs url'),
    (('from = "binary"', 'from = "npm"'), 'from = "npm" needs package'),
    (('from = "binary"', 'from = "native"'), 'url is only for from = "binary"'),
    (("aider-{platform}", "aider-mac"), "client.install.url: an https:// link with {platform} in it"),
    (("https://example.com", "http://example.com"), "client.install.url: String should match"),
    (("darwin-arm64 =", "windows-x64 ="), "client.install.sha256.windows-x64.[key]: Input should be"),
    (('"%s" }' % ("b" * 64), '"%s" }' % ("B" * 64)), "client.install.sha256.linux-x64: a sha-256 is 64 hex"),
    (("sha256 = { darwin-arm64 = \"%s\", linux-x64 = \"%s\" }" % ("a" * 64, "b" * 64), "sha256 = {}"),
     "client.install.sha256: Dictionary should have at least 1 item"),
    # [client.run]'s placeholders
    (('"{model}", "{add_dirs}"', '"--model={model}", "{add_dirs}"'), "{model} is a whole item, not part of"),
    (('"{prompt}"]', '"{message}"]'), "{message} isn't a placeholder"),
    (('model = ["--model", "{value}"]', 'model = ["--model"]'), "client.run.model: its words hold {value}"),
    (('resume = ["--resume", "{value}"]', 'resume = ["--resume", "{value}", "{home}"]'),
     "client.run.resume: its words hold {value} and no other"),
    (('"{prompt}"]', '"{prompt}"]\nprompt = "pipe"'), "client.run.prompt: Input should be 'arg' or 'stdin'"),
    # [client.mcp] and [client.instructions] by their via
    (('args = ["--mcp", "{value}"]', 'file = "mcp.json"'), 'client.mcp: via = "flag" needs args'),
    (('args = ["--mcp", "{value}"]', 'args = ["--mcp", "{value}"]\nkey = "servers"'),
     'key is only for via = "config-file"'),
    (('via = "flag"\nargs = ["--mcp", "{value}"]', 'via = "config-file"\nfile = "mcp.yaml"\nkey = "servers"'),
     "client.mcp.file: a .json or .toml in its home"),
    (('via = "flag"\nargs = ["--mcp", "{value}"]', 'via = "config-file"\nfile = "../mcp.json"\nkey = "servers"'),
     "must be a path inside the package"),
    (('via = "flag"\nargs = ["--mcp", "{value}"]', 'via = "config-file"\nfile = "mcp.json"'),
     'via = "config-file" needs key'),
    (('via = "flag"\nargs = ["--mcp", "{value}"]', 'via = "none"'), "rename and drop are for servers that reach it"),
    (('via = "file"\nfile = "CONVENTIONS.md"', 'via = "flag"'), 'client.instructions: via = "flag" needs args'),
    (('via = "file"\nfile = "CONVENTIONS.md"', 'via = "prompt"\nfile = "CONVENTIONS.md"'),
     'file is only for via = "file"'),
    # a file in its home needs its home
    (('home_env = "AIDER_HOME"\n', ""), 'client.instructions: via = "file" is a file in its home'),
])
def test_each_client_rule_refuses_in_its_own_words(change, words):
    old, new = change
    assert old in FULL, old
    with pytest.raises(manifest.ManifestError, match=re.escape(words)):
        manifest.parse(FULL.replace(old, new, 1))


REFUSALS = json.loads((Path(__file__).resolve().parent / "fixtures" / "client_manifest_refusals.json").read_text())


def test_core_accepts_a_client_manifest_only_when_the_node_runs_it():
    """Core refuses what the node refuses (cairn, thread 16150 [16430]), or core would list a client as there that
    every node only warns about: the node's regexes (Rust's) have no lookaround, backreferences, atomic groups,
    conditionals, comments, possessive repeats or \\Z, and only Claude Code has its own installer. The same lines are
    refused by the node's test (node/src/clientmanifest.rs), from the same file."""
    manifest.parse(REFUSALS["accepted"])
    for case in REFUSALS["refused"]:
        with pytest.raises(manifest.ManifestError):
            manifest.parse(case["manifest"])
            pytest.fail(f"core accepts {case['case']}")
    # an escaped bracket or backslash is only itself, and a lazy repeat is fine
    for words in [r"\(\?=no\)", r"a\\1", r"spent+?", r"\++"]:
        manifest.parse(REFUSALS["accepted"].replace('"(?i)quota spent"', json.dumps(words)))


def test_where_the_prompt_goes_agrees_with_args():
    """As the node checks (clientspec, thread 16150 [16310]): claude-stream's prompt is stream-json on its input and
    so is a stdin one, so neither has {prompt} in its args; a text client's prompt as an argument must have one."""
    stdin = FULL.replace("[client.run]\n", '[client.run]\nprompt = "stdin"\n', 1)
    no_prompt = ', "{prompt}"]', "]"
    assert FULL.count(no_prompt[0]) == 1
    with pytest.raises(manifest.ManifestError, match=re.escape('protocol = "claude-stream" takes its prompt as '
                                                               "stream-json on its input, so no {prompt}")):
        manifest.parse(FULL.replace('protocol = "text"', 'protocol = "claude-stream"'))
    assert manifest.parse(FULL.replace('protocol = "text"', 'protocol = "claude-stream"').replace(*no_prompt))
    with pytest.raises(manifest.ManifestError, match=re.escape('protocol = "text" with prompt = "arg" needs {prompt}')):
        manifest.parse(FULL.replace(*no_prompt))
    assert manifest.parse(FULL.replace('protocol = "text"', 'protocol = "codex-exec"').replace(*no_prompt)), \
        "only a text client's"
    for protocol in ("text", "codex-exec"):
        with pytest.raises(manifest.ManifestError, match=re.escape('prompt = "stdin" goes on its input, so args has '
                                                                   "no {prompt}")):
            manifest.parse(stdin.replace('protocol = "text"', f'protocol = "{protocol}"'))
    assert manifest.parse(stdin.replace(*no_prompt)).client.run.prompt == "stdin"


def test_a_client_that_says_live_can_join_a_call():
    """AGC-69: its agents can join a voice call when its session takes words mid-turn, as claude-stream's does; no
    client is live unless its manifest says so."""
    stream = FULL.replace('protocol = "text"', 'protocol = "claude-stream"\nlive = true').replace(', "{prompt}"]', "]")
    assert manifest.parse(stream).client.live is True
    assert manifest.parse(FULL).client.live is False


def test_a_config_file_and_home_need_home_env():
    no_home = FULL.replace('home_env = "AIDER_HOME"\n', "").replace('via = "file"\nfile = "CONVENTIONS.md"',
                                                                     'via = "prompt"')
    with pytest.raises(manifest.ManifestError, match=r"client.run.args: \{home\} is its home"):
        manifest.parse(no_home)
    no_home = no_home.replace('"--history={home}/history.md", ', "")
    assert manifest.parse(no_home).client.home_env is None
    with pytest.raises(manifest.ManifestError, match='client.mcp: via = "config-file" is a file in its home'):
        manifest.parse(no_home.replace('via = "flag"\nargs = ["--mcp", "{value}"]',
                                       'via = "config-file"\nfile = "config.toml"\nkey = "mcp_servers"'))


def test_the_catalogue_s_three_clients_are_v2():
    """tests/fixtures/extensions: what pointman-ai/pointman-{claude,codex,gemini} release, each describing the node's
    built-in client (node/src/clientspec)."""
    root = Path(__file__).parent / "fixtures" / "extensions"
    claude, codex, gemini = (manifest.load(root / name).client for name in ("claude", "codex", "gemini"))
    assert (claude.npm, claude.binaries, claude.protocol, claude.home_env, claude.api_keys) == \
        ("@anthropic-ai/claude-code", ["claude"], "claude-stream", None, ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"])
    assert (claude.install.from_, claude.sign_in.how, claude.sign_in.check) == \
        ("native", "claude auth login", ["auth", "status", "--json"])
    assert (claude.mcp.via, claude.mcp.args, claude.instructions.via, claude.run) == \
        ("flag", ["--mcp-config", "{value}"], "prompt", None)
    assert (codex.npm, codex.binaries, codex.protocol, codex.home_env, codex.api_keys) == \
        ("@openai/codex", ["codex"], "codex-exec", "CODEX_HOME", ["OPENAI_API_KEY", "CODEX_API_KEY"])
    assert (codex.install.from_, codex.install.repo, codex.install.asset) == \
        ("release", "openai/codex", "codex-{triple}.tar.gz")
    assert (codex.sign_in.how, codex.sign_in.check) == ("codex login", ["login", "status"])
    assert (codex.mcp.via, codex.mcp.file, codex.mcp.key, codex.mcp.rename, codex.mcp.drop) == \
        ("config-file", "config.toml", "mcp_servers", {"headers": "http_headers"}, ["type"])
    assert (gemini.npm, gemini.binaries, gemini.protocol, gemini.home_env) == \
        ("@google/gemini-cli", ["gemini"], "acp", None)
    assert gemini.api_keys == ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI"]
    assert (claude.live, codex.live, gemini.live) == (True, False, False), "Claude Code's agents join calls (AGC-69)"
    assert (gemini.install.from_, gemini.install.package, gemini.sign_in.how, gemini.sign_in.check, gemini.mcp.via) == \
        ("npm", "@google/gemini-cli", "gemini", [], "none")


def test_a_client_without_npm_has_no_npm_in_its_detail(env):  # noqa: F811
    """npm is optional in v2 (AGC-17): the detail says it only when there is one."""
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": MINIMAL})
    aider = entry(env["client"], app_token(env["data"], "james", "iPhone"), "aider")
    assert aider["kind"] == "KIND_CLIENT" and "npm" not in aider, aider


def test_clients_are_in_the_catalogue_and_each_node_says_which_it_has(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE tokens SET kind = 'node' WHERE name = 'mac'")
    assert {"claude", "codex", "gemini"} <= set(catalogue(c, mac))
    codex = entry(c, james, "codex")
    assert (codex["kind"], codex["name"], codex["runsIn"], codex["state"], codex.get("version"), codex.get("nodes"),
            codex["npm"]) == ("KIND_CLIENT", "Codex CLI", "RUNS_IN_NODE", "STATE_AVAILABLE", None, None,
                              "@openai/codex")
    # nothing to download: each node installs it from npm
    r = c.get("/v1/extensions/codex/package", headers=mac)
    assert r.status_code == 400 and "pm add codex" in r.text
    # nor is one agent given it: it's for whole nodes
    r = c.post("/v1/workspaces/ws_1/agents/scene/extensions:grant", json={"name": "codex"}, headers=james)
    assert r.status_code == 400 and "`pm add codex`" in r.text

    have = [{"id": "claude", "version": "", "how": "cask"}, {"id": "codex", "version": "0.154.0", "how": "pointman"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have) as n:
        claude, codex = entry(c, james, "claude"), entry(c, james, "codex")
        assert claude["state"] == "STATE_READY"
        assert [(x["machine"]["value"], x["state"], x.get("version"), x["status"], x["how"])
                for x in claude["nodes"]] == [("studio", "installed", None, {"how": "cask"}, "cask")]
        assert (codex["nodes"][0]["version"], codex["nodes"][0]["status"]) == ("0.154.0", {"how": "pointman"})
        assert codex["scope"] == {"machines": [{"value": "studio"}]}, "where it is, before anyone adds it"
        assert entry(c, james, "gemini")["state"] == "STATE_AVAILABLE"
        # `pm add gemini --nodes studio`: a job with only its name (npm's newest, no version, no package)
        r = c.post("/v1/workspaces/ws_1/extensions/gemini:install", json={"nodes": [{"value": "studio"}]},
                   headers=james)
        assert r.status_code == 200, r.text
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]) == ("extension.install", {"id": "gemini"})
        n.report(cmd["id"], "done", "Gemini CLI 0.62.0 installed on studio, in ~/.local/share/message-board/clients/gemini")
        # `pm remove codex`: a job for each node that has it
        r = c.post("/v1/workspaces/ws_1/extensions/codex:uninstall", json={}, headers=james)
        assert r.status_code == 200 and [j["machine"]["value"] for j in r.json()["jobs"]] == ["studio"], r.text
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.remove", "codex")
        n.report(cmd["id"], "done", "Codex CLI is gone from studio")

    # `pm add codex`: every node, so one that connects without it is sent the install, and one that has it isn't
    r = c.post("/v1/workspaces/ws_1/extensions/codex:install", json={}, headers=james)
    assert r.status_code == 200 and r.json()["scope"] == {"all": True}, r.text
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        f"SELECT machine FROM requests WHERE kind = 'extension.install' AND {db.json_text('params', 'id')} = 'codex'")]
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have):
        pass
    assert installs() == []
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have[:1]) as n:
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]) == ("extension.install", {"id": "codex"})
    assert installs() == ["studio"]


@pytest.fixture
def studio(tmp_path, monkeypatch):
    """Core with studio known (a session reported from it) and a thread to /spawn in; its node joins in the test."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
            {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        general = channel_id(c, james, "general")
        tid = c.post(f"/api/channels/{general}/threads", json={"title": "Agents", "body": "More hands"},
                     headers=james).json()["id"]
        yield {"c": c, "mac": mac, "james": james, "tid": tid, "data": tmp_path}


def test_a_spawn_for_a_client_its_node_hasnt_got_is_refused_with_pm_add(studio):
    c, james, mac, tid, data = studio["c"], studio["james"], studio["mac"], studio["tid"], studio["data"]
    with FakeNode(c, mac, data, clients=["claude"]) as node:
        r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert r.status_code == 400
        assert r.json()["detail"] == \
            "studio doesn't have Codex CLI: `pm add codex --nodes studio` installs it, then spawn again"
        assert not any(m["handle"] == "thumbs" for m in c.get("/api/members", headers=james).json()), "no member"
        # once it's there (`pm add codex`: the node's update says so), the same spawn goes through
        node.say_clients(["claude", "codex"])
        deadline = time.time() + 5
        while time.time() < deadline and spawning.missing_client("studio", "codex"):
            time.sleep(0.05)
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert post.status_code < 300 and post.json()["body"].startswith("⏳ Spawning **thumbs**: Codex CLI on studio")
        assert node.take("spawn")["params"]["type"] == "codex"
    # a node that hasn't said which it has decides itself
    with FakeNode(c, mac, data):
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout codex studio"}, headers=james)
        assert post.status_code < 300, post.text


def test_an_agent_whose_client_isnt_there_is_held_and_the_thread_is_told(monkeypatch):
    """Not woken (its posts wait in its inbox), and not shown as waking; a mention of it says why, with the fix."""
    agents = [{"handle": "render", "machine": "nixos", "client": "codex", "resident": True},
              {"handle": "scene", "machine": "nixos", "client": None, "resident": True}]
    kinds = lambda m: {"agent.wake", waking.RUNS}  # noqa: E731
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    assert sorted(waking.core_woken(agents, kinds)) == ["scene"], "claude is the default client"
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude", "codex"})
    assert sorted(waking.core_woken(agents, kinds)) == ["render", "scene"]
    monkeypatch.setattr(spawning, "stream_clients", lambda m: None)          # a node from before: it decides
    assert sorted(waking.core_woken(agents, kinds)) == ["render", "scene"]

    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    registered = {a["handle"]: a for a in agents}
    render = {"handle": "render", "despawned_at": None, "channel_until": None, "machine": "nixos", "last_seen": 1}
    assert unheard.reason(render, registered, set(waking.core_woken(agents, kinds)), time.time()) == (
        "no_client", "`@render` runs on Codex CLI, which nixos doesn't have: `pm add codex --nodes nixos` installs it, "
                     "and it hears this then.")


def test_a_node_that_installs_clients_itself_gets_the_spawn(studio):
    """A node that takes client.install installs a client it lacks before the spawn goes on (James, thread 13661
    [14115], [14116]: spawning or moving an agent installs its client; none is preinstalled), so core lets the spawn
    through to it; one that doesn't is refused as before."""
    from tests.fake_waker import KINDS as NODE_KINDS

    c, james, mac, tid, data = studio["c"], studio["james"], studio["mac"], studio["tid"], studio["data"]
    with FakeNode(c, mac, data, kinds=[*NODE_KINDS, spawning.CLIENT_INSTALL], clients=[]) as node:
        assert spawning.missing_client("studio", "codex") is None
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert post.status_code < 300 and post.json()["body"].startswith("⏳ Spawning **thumbs**: Codex CLI on studio")
        assert node.take("spawn")["params"]["type"] == "codex"
    with FakeNode(c, mac, data, clients=[]):
        r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout codex studio"}, headers=james)
        assert r.status_code == 400 and r.json()["detail"].startswith("studio doesn't have Codex CLI")


def test_an_agent_whose_node_installs_its_client_is_woken_and_no_note_says_otherwise(monkeypatch):
    """Woken, so its node installs the client and runs it; a mention that isn't heard for another reason says that
    reason, never "no client". A node that doesn't take client.install still holds it."""
    agents = [{"handle": "render", "machine": "nixos", "client": "codex", "resident": True}]
    kinds = lambda m: {"agent.wake", waking.RUNS}  # noqa: E731
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    monkeypatch.setattr(spawning, "stream_kinds", lambda m: {"agent.wake", spawning.CLIENT_INSTALL})
    assert sorted(waking.core_woken(agents, kinds)) == ["render"]
    registered = {a["handle"]: a for a in agents}
    render = {"handle": "render", "despawned_at": None, "channel_until": None, "machine": "nixos", "last_seen": 1}
    assert unheard.reason(render, registered, {"render"}, time.time()) is None
    assert unheard.reason(render, registered, set(), time.time())[0] == "offline"
    monkeypatch.setattr(spawning, "stream_kinds", lambda m: {"agent.wake"})
    assert waking.core_woken(agents, kinds) == {}
    assert unheard.reason(render, registered, set(), time.time())[0] == "no_client"


def test_a_node_that_says_none_has_none(tmp_path, monkeypatch):
    """An empty list is a node that has no client (refused), not one from before them (which decides)."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        with stream_node(c, mac, node="bare", machine="bare", kinds=KINDS, clients=[]):
            assert spawning.missing_client("bare", "claude") == "Claude Code"
        with stream_node(c, mac, node="bare", machine="bare", kinds=KINDS):
            assert spawning.missing_client("bare", "claude") is None
        assert spawning.missing_client("bare", "claude") is None, "no node on the stream: nothing said"
