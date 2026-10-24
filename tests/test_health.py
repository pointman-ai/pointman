"""Node health (thread 2255): an MCP extension reports, under itself, whose sign-in has lapsed. The rest of
node health, the parts a node reports and the fixes it runs, is the Rust node's (node/src/health/), and
core's side of it test_node_health.py's."""

from messageboard.extensions.host import ExtensionHost
from pointman.extension.v1 import protocol_pb2 as pb
from pointman.v1 import nodes_pb2

OK, FAILING = nodes_pb2.Health.Part.STATE_OK, nodes_pb2.Health.Part.STATE_FAILING
AUTH = nodes_pb2.Health.ACTION_AUTH

from .oauth_upstream import Upstream
from .test_mcp_extension import Vault, make_extension, sign_in


def parts(host, *people) -> dict:
    """health.check for these people (by handle): its parts, each by its id, which is the person's handle."""
    got = host.call("health.check", pb.HealthCheckRequest(people=[{"handle": p} for p in people]), timeout=120)
    return {p.id: p for p in got.parts}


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
            got = parts(host, "james", "ana", "lee")
            assert (got["james"].state, list(got["james"].needs), got["james"].kind) == (OK, [], "sign-in")
            assert got["james"].person.handle == "james"            # whose sign-in it is, by handle
            assert list(got["lee"].needs) == [AUTH]                 # never signed in here, or taken out
            # ana's tokens can't be refreshed any more: she needs to sign in again
            upstream.expire_all()
            upstream.refresh.clear()
            vault.items["ana"]["expires_at"] = 1.0
            got = parts(host, "ana")
            assert list(got["ana"].needs) == [AUTH] and got["ana"].state == FAILING, got
        finally:
            host.stop()
