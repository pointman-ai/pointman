"""An `mcp` extension (pointman_mcp_remote; Spacesheep's shape before its CLI) against a stand-in OAuth MCP server: signing
in with PKCE through a callback, tokens kept by the node, calls for one person, and refreshing, from one machine only
when there are several (thread 10562 [10805])."""

import copy
import textwrap
import time
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest
from google.protobuf import json_format

from messageboard.extensions.host import ExtensionError, ExtensionHost
from messageboard.typed.jsonout import as_json

from .oauth_upstream import Upstream

CALLBACK = "https://board.example/oauth/callback"


def make_extension(tmp_path: Path, url: str) -> Path:
    root = tmp_path / "pkg"
    (root / "mb_remote_test").mkdir(parents=True)
    (root / "mb_remote_test" / "__main__.py").write_text("from pointman_mcp_remote import main\nmain()\n")
    (root / "extension.toml").write_text(textwrap.dedent(f"""
        [extension]
        id = "sheep"
        name = "Sheep"
        version = "0.1.0"
        publisher = "aurelio"
        summary = "A stand-in."
        node = ">=0.1,<1"
        platforms = ["macos-arm64", "linux-x86_64"]

        [run]
        command = ["python", "-m", "mb_remote_test"]
        runtime = "python3.12"

        [mcp]
        url = "{url}"
        scopes = ["read", "write"]
        """))
    return root


class Vault:
    """What the node keeps (sealed in the real vault): each person's tokens."""

    def __init__(self):
        self.items: dict[str, dict] = {}
        self.saves = 0

    def load(self, p):            # an OauthLoadRequest; this machine refreshes them, as the only one
        return {"data": self.items.get(p.person.name), "refresh": True}

    def save(self, p):
        self.saves += 1
        self.items[p.person.name] = as_json(p.data)
        return {}


@pytest.fixture
def upstream():
    with Upstream() as up:
        yield up


@pytest.fixture
def ext(tmp_path, upstream):
    vault = Vault()
    host = ExtensionHost(make_extension(tmp_path, upstream.url), node="studio", machine="studio",
                         state_dir=tmp_path / "state", methods={"oauth.load": vault.load, "oauth.save": vault.save})
    host.vault = vault
    host.start()
    assert host.wait_ready(), host.error
    yield host
    host.stop()


def call(ext, method: str, timeout: float = 30, **params) -> dict:
    """One of the protocol's requests, its person by name (a MemberRef: TYPES-20); its answer as a dict by the
    .proto's names, every field there."""
    if "person" in params:
        params["person"] = {"name": params["person"]}
    got = ext.call(method, params, timeout=timeout)
    return json_format.MessageToDict(got, preserving_proto_field_name=True, always_print_fields_with_no_presence=True)


def sign_in(ext, person="james"):
    started = call(ext, "oauth.start", person=person, redirect_uri=CALLBACK, timeout=60)
    # the person opens the link; the server sends them back to core with a code
    r = httpx.get(started["url"], follow_redirects=False)
    assert r.status_code == 302
    back = urlparse(r.headers["location"])
    assert f"{back.scheme}://{back.netloc}{back.path}" == CALLBACK
    q = parse_qs(back.query)
    assert q["state"][0] == started["state"]
    return call(ext, "oauth.callback", state=q["state"][0], code=q["code"][0], timeout=90)


def test_sign_in_then_call(ext, upstream):
    assert call(ext, "mcp.list_tools", person="james") == {"signed_in": False, "tools": []}
    done = sign_in(ext)
    assert done == {"signed_in": True, "person": {"id": "", "name": "james"}, "tools": 1}
    kept = ext.vault.items["james"]
    assert kept["tokens"]["access_token"] in upstream.access and kept["client_info"]["client_id"] in upstream.clients
    assert kept["client_info"]["redirect_uris"] == [CALLBACK]

    tools = call(ext, "mcp.list_tools", person="james")
    assert tools["signed_in"] and [t["name"] for t in tools["tools"]] == ["publish"]
    assert set(tools["tools"][0]) <= {"name", "title", "description", "inputSchema", "outputSchema",
                                      "annotations", "icons", "_meta"}
    out = call(ext, "mcp.call_tool", person="james", name="publish", arguments={"name": "notes", "html": "<p>hi</p>"},
               timeout=60)["result"]
    assert "published notes (9 bytes)" in out["content"][0]["text"] and not out.get("isError")
    assert upstream.calls == ["notes"]


def test_tokens_are_each_persons_own(ext, upstream):
    sign_in(ext, "james")
    with pytest.raises(ExtensionError, match="isn't signed in"):
        call(ext, "mcp.call_tool", person="ana", name="publish", arguments={"name": "x", "html": ""})
    assert call(ext, "mcp.status", person="ana")["signed_in"] is False
    assert call(ext, "mcp.status", person="james")["signed_in"] is True


def test_an_expired_token_is_refreshed_not_asked_for_again(ext, upstream):
    sign_in(ext)
    first = ext.vault.items["james"]["tokens"]["access_token"]
    saves = ext.vault.saves
    upstream.expire_all()
    ext.vault.items["james"]["expires_at"] = 1.0          # as if it came from the vault, long ago
    call(ext, "mcp.list_tools", person="james", fresh=True)   # a new provider reads it again
    out = call(ext, "mcp.call_tool", person="james", name="publish", arguments={"name": "a", "html": ""},
               timeout=60)["result"]
    assert "published a" in out["content"][0]["text"]
    assert ext.vault.items["james"]["tokens"]["access_token"] != first and ext.vault.saves > saves


def test_a_code_for_no_sign_in_is_refused(ext):
    with pytest.raises(ExtensionError, match="no sign-in is waiting"):
        call(ext, "oauth.callback", state="nope", code="x")


def test_a_revoked_sign_in_stops_working(tmp_path, upstream):
    vault = Vault()
    host = ExtensionHost(make_extension(tmp_path, upstream.url), node="studio", machine="studio",
                         state_dir=tmp_path / "state", env={"MB_MCP_RELOAD_SECONDS": "0"},
                         methods={"oauth.load": vault.load, "oauth.save": vault.save})
    host.vault = vault
    host.start()
    try:
        assert host.wait_ready()
        sign_in(host)
        assert call(host, "mcp.list_tools", person="james")["signed_in"] is True
        vault.items.pop("james")                    # revoked in the vault
        assert call(host, "mcp.list_tools", person="james") == {"signed_in": False, "tools": []}
    finally:
        host.stop()


class Core:
    """Core's side of one refresher per token (thread 10562 [10805]), for several machines: each person's newest
    version (resealed to every machine, so one copy here), and the machine that refreshes it. A sign-in's save (its
    `state`), or the first, makes its machine the refresher; any other save is a refresh, which core turns down from
    anyone else (409 `not_refresher`). `oauth.people` is whose a machine refreshes, once `looking`."""

    def __init__(self):
        self.items: dict[str, dict] = {}
        self.refresher: dict[str, str] = {}
        self.saves: list[tuple[str, str, str | None]] = []     # (machine, person, state) for each save core took
        self.refused: list[str] = []                            # the machines whose save it turned down
        self.loads: list[str] = []                              # the machines that loaded, in order
        self.looking = False                                    # whether refreshers hear whose they refresh yet
        self.move_on_save: str | None = None                    # where the lease goes as the next refresh comes

    def methods(self, machine: str) -> dict:
        def load(p):                    # each gets its request message: an OauthLoadRequest, …
            self.loads.append(machine)
            data = self.items.get(p.person.name)
            return {"data": copy.deepcopy(data), "refresh": self.refresher.get(p.person.name) == machine}

        def save(p):
            person, state = p.person.name, p.state if p.HasField("state") else None
            if not state and self.move_on_save:
                self.refresher[person], self.move_on_save = self.move_on_save, None
            if not state and self.refresher.get(person, machine) != machine:
                self.refused.append(machine)
                raise RuntimeError(f"{machine} doesn't refresh @{person}'s sheep sign-in (another machine does)")
            self.refresher[person] = machine
            self.saves.append((machine, person, state))
            self.items[person] = as_json(p.data)
            return {}

        def people(p):
            return {"people": [{"name": x} for x in sorted(x for x, m in self.refresher.items()
                                                             if m == machine and self.looking)]}

        return {"oauth.load": load, "oauth.save": save, "oauth.people": people}


@pytest.fixture
def two(tmp_path, upstream):
    """studio and nixos on one core, each looking every 0.2 s; studio reads the vault every time."""
    core, hosts = Core(), {}
    for machine, env in (("studio", {"POINTMAN_MCP_RELOAD_SECONDS": "0"}), ("nixos", {})):
        host = ExtensionHost(make_extension(tmp_path / machine, upstream.url), node=machine, machine=machine,
                             state_dir=tmp_path / machine / "state", methods=core.methods(machine),
                             env={"POINTMAN_MCP_REFRESH_EVERY": "0.2", **env})
        host.start()
        hosts[machine] = host
    try:
        for host in hosts.values():
            assert host.wait_ready(), host.error
        yield core, hosts["studio"], hosts["nixos"]
    finally:
        for host in hosts.values():
            host.stop()


def wait_for(done, secs: float = 20):
    end = time.monotonic() + secs
    while not done():
        assert time.monotonic() < end, "it never happened"
        time.sleep(0.05)


def publish(ext, name: str) -> str:
    out = call(ext, "mcp.call_tool", person="james", name="publish", arguments={"name": name, "html": ""}, timeout=60)
    return out["result"]["content"][0]["text"]


def test_only_the_refresher_refreshes_and_the_others_load_its_version(two, upstream):
    core, studio, nixos = two
    sign_in(studio)
    (machine, person, state), = core.saves
    assert (machine, person, core.refresher) == ("studio", "james", {"james": "studio"}) and state, core.saves
    first = core.items["james"]["tokens"]["access_token"]
    lapse = core.items["james"]["expires_at"] = time.time() + 3      # three seconds left, as kept

    # nixos uses that version as it is, without its refresh token
    assert "published one" in publish(nixos, "one")
    assert upstream.authorized[-1] == f"Bearer {first}"

    # studio refreshes it ahead of expiry, with no calls, once; nixos never does
    core.looking = True
    wait_for(lambda: len(core.saves) == 2)
    assert core.saves[1] == ("studio", "james", None) and upstream.grants.count("refresh_token") == 1
    newer = core.items["james"]["tokens"]["access_token"]
    assert newer != first

    # nixos's runs out: its next call loads again, and gets studio's version
    loads = core.loads.count("nixos")
    time.sleep(max(0.0, lapse - time.time()) + 0.1)
    assert "published two" in publish(nixos, "two")
    assert core.loads.count("nixos") == loads + 1 and upstream.authorized[-1] == f"Bearer {newer}"
    time.sleep(1)                                                   # five more looks each
    assert upstream.grants.count("refresh_token") == 1 and len(core.saves) == 2 and core.refused == []
    assert {m for m, _, _ in core.saves} == {"studio"}


def test_a_refresh_core_turns_down_is_said_and_not_tried_again(two, upstream, tmp_path):
    core, studio, nixos = two
    sign_in(studio)
    kept = core.items["james"]["tokens"]["access_token"]
    core.items["james"]["expires_at"] = time.time() + 60
    core.move_on_save = "laptop"                    # another machine takes the lease just as studio refreshes
    core.looking = True
    wait_for(lambda: core.refused)
    time.sleep(1)
    assert core.refused == ["studio"] and upstream.grants.count("refresh_token") == 1 and len(core.saves) == 1
    log = (tmp_path / "studio" / "state" / "extensions" / "sheep" / "extension.log").read_text()
    assert "refreshing @james's sign-in" in log and "studio doesn't refresh @james's sheep sign-in" in log, log
    # its next call loads the version core kept again, as a machine that doesn't refresh it
    assert "published three" in publish(studio, "three")
    assert upstream.authorized[-1] == f"Bearer {kept}" and core.refused == ["studio"]


def test_a_sign_in_on_another_machine_makes_it_the_refresher(two, upstream):
    core, studio, nixos = two
    sign_in(studio)
    sign_in(nixos)
    assert [(m, s is not None) for m, _, s in core.saves] == [("studio", True), ("nixos", True)]
    assert core.refresher == {"james": "nixos"}
    core.items["james"]["expires_at"] = time.time() + 60
    core.looking = True
    wait_for(lambda: len(core.saves) == 3)
    assert core.saves[2] == ("nixos", "james", None) and core.refused == []
