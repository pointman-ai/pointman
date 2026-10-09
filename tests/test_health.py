"""Node health (thread 2255): an MCP extension reports, under itself, whose sign-in has lapsed. The rest of
node health, the parts a node reports and the fixes it runs, is the Rust node's (node/src/health/), and
core's side of it test_node_health.py's."""

from messageboard.extensions.host import ExtensionHost

from .oauth_upstream import Upstream
from .test_mcp_extension import Vault, make_extension, sign_in


def test_an_mcp_extension_says_whose_sign_in_has_lapsed(tmp_path):
    with Upstream() as upstream:
        vault = Vault()
        host = ExtensionHost(make_extension(tmp_path, upstream.url), node="studio", machine="studio",
                             state_dir=tmp_path / "state", env={"MB_MCP_RELOAD_SECONDS": "0"},
                             methods={"oauth.load": vault.load, "oauth.save": vault.save})
        host.start()
        try:
            assert host.wait_ready()
            sign_in(host, "james")
            sign_in(host, "ana")
            got = {p["id"]: p for p in host.call("health.check", {"people": ["james", "ana", "lee"]}, timeout=120)}
            assert (got["james"]["state"], got["james"]["needs"], got["james"]["for"]) == ("ok", [], "james")
            assert got["lee"]["needs"] == ["auth"]                  # never signed in here, or taken out
            # ana's tokens can't be refreshed any more: she needs to sign in again
            upstream.expire_all()
            upstream.refresh.clear()
            vault.items["ana"]["expires_at"] = 1.0
            got = {p["id"]: p for p in host.call("health.check", {"people": ["ana"]}, timeout=120)}
            assert got["ana"]["needs"] == ["auth"] and got["ana"]["state"] == "failing", got
        finally:
            host.stop()
