"""An `mcp` extension (pointman_mcp_remote, Spacesheep's shape) against a stand-in OAuth MCP server: signing
in with PKCE through a callback, tokens kept by the node, calls for one person, and refreshing."""

import textwrap
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest

from messageboard.extensions.host import ExtensionError, ExtensionHost
from messageboard.extensions.manifest import load

from .oauth_upstream import Upstream

ROOT = Path(__file__).resolve().parents[1]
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

    def load(self, p):
        return {"data": self.items.get(p["person"])}

    def save(self, p):
        self.saves += 1
        self.items[p["person"]] = p["data"]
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


def sign_in(ext, person="james"):
    started = ext.call("oauth.start", {"person": person, "redirect_uri": CALLBACK}, timeout=60)
    # the person opens the link; the server sends them back to core with a code
    r = httpx.get(started["url"], follow_redirects=False)
    assert r.status_code == 302
    back = urlparse(r.headers["location"])
    assert f"{back.scheme}://{back.netloc}{back.path}" == CALLBACK
    q = parse_qs(back.query)
    assert q["state"][0] == started["state"]
    return ext.call("oauth.callback", {"state": q["state"][0], "code": q["code"][0]}, timeout=90)


def test_the_manifest_brings_an_mcp_server():
    m = load(ROOT / "extensions" / "spacesheep")
    assert m.mcp is not None and m.mcp.url == "https://mcp.spacesheep.dev/mcp"
    assert not m.commands and "offline_access" in m.mcp.scopes


def test_sign_in_then_call(ext, upstream):
    assert ext.call("mcp.list_tools", {"person": "james"}) == {"signed_in": False, "tools": []}
    done = sign_in(ext)
    assert done == {"signed_in": True, "person": "james", "tools": 1}
    kept = ext.vault.items["james"]
    assert kept["tokens"]["access_token"] in upstream.access and kept["client_info"]["client_id"] in upstream.clients
    assert kept["client_info"]["redirect_uris"] == [CALLBACK]

    tools = ext.call("mcp.list_tools", {"person": "james"})
    assert tools["signed_in"] and [t["name"] for t in tools["tools"]] == ["publish"]
    assert set(tools["tools"][0]) <= {"name", "title", "description", "inputSchema", "outputSchema",
                                      "annotations", "icons", "_meta"}
    out = ext.call("mcp.call_tool", {"person": "james", "name": "publish",
                                     "arguments": {"name": "notes", "html": "<p>hi</p>"}}, timeout=60)
    assert "published notes (9 bytes)" in out["content"][0]["text"] and not out.get("isError")
    assert upstream.calls == ["notes"]


def test_tokens_are_each_persons_own(ext, upstream):
    sign_in(ext, "james")
    with pytest.raises(ExtensionError, match="isn't signed in"):
        ext.call("mcp.call_tool", {"person": "ana", "name": "publish", "arguments": {"name": "x", "html": ""}})
    assert ext.call("mcp.status", {"person": "ana"})["signed_in"] is False
    assert ext.call("mcp.status", {"person": "james"})["signed_in"] is True


def test_an_expired_token_is_refreshed_not_asked_for_again(ext, upstream):
    sign_in(ext)
    first = ext.vault.items["james"]["tokens"]["access_token"]
    saves = ext.vault.saves
    upstream.expire_all()
    ext.vault.items["james"]["expires_at"] = 1.0          # as if it came from the vault, long ago
    ext.call("mcp.list_tools", {"person": "james", "fresh": True})   # a new provider reads it again
    out = ext.call("mcp.call_tool", {"person": "james", "name": "publish", "arguments": {"name": "a", "html": ""}},
                   timeout=60)
    assert "published a" in out["content"][0]["text"]
    assert ext.vault.items["james"]["tokens"]["access_token"] != first and ext.vault.saves > saves


def test_a_code_for_no_sign_in_is_refused(ext):
    with pytest.raises(ExtensionError, match="no sign-in is waiting"):
        ext.call("oauth.callback", {"state": "nope", "code": "x"})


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
        assert host.call("mcp.list_tools", {"person": "james"})["signed_in"] is True
        vault.items.pop("james")                    # revoked in the vault
        assert host.call("mcp.list_tools", {"person": "james"}) == {"signed_in": False, "tools": []}
    finally:
        host.stop()
