"""A workspace MCP server with a key (http headers) or none (stdio env), called through its made-up extension
(pointman_mcp_client; EXT-174): the node opens the record's secrets and passes them in POINTMAN_MCP_SECRETS, and the
gateway calls `mcp.list_tools` and `mcp.call_tool` as it does an OAuth server's."""

import json
import socket
import sys
import textwrap
import threading
import time
from pathlib import Path

import pytest
import uvicorn
from mcp.server.mcpserver import MCPServer
from mcp.server.transport_security import TransportSecuritySettings
from starlette.responses import JSONResponse

from messageboard.extensions.host import ExtensionError, ExtensionHost

from .test_mcp_extension import call

KEY = "lin_api_" + "k" * 40


def package(tmp_path: Path, mcp: str) -> Path:
    root = tmp_path / "pkg"
    (root / "mb_client_test").mkdir(parents=True)
    (root / "mb_client_test" / "__main__.py").write_text("from pointman_mcp_client import main\nmain()\n")
    (root / "extension.toml").write_text(textwrap.dedent("""
        [extension]
        id = "tickets"
        name = "tickets"
        version = "1.0.0"
        publisher = "pointman"
        summary = "A stand-in."
        node = ">=0.1,<1"
        platforms = ["macos-arm64", "linux-x86_64"]

        [run]
        command = ["python", "-m", "mb_client_test"]
        runtime = "python3.12"

        [mcp]
        """) + mcp)
    return root


def host(tmp_path, root, secrets: dict) -> ExtensionHost:
    h = ExtensionHost(root, node="studio", machine="studio", state_dir=tmp_path / "state",
                      env={"POINTMAN_MCP_SECRETS": json.dumps(secrets)})
    h.start()
    assert h.wait_ready(), h.error
    return h


class Keyed:
    """An http MCP server that answers only its key, in a header."""

    def __init__(self):
        mcp = MCPServer("tickets")

        @mcp.tool(description="File a ticket.\n\nMore words the gateway's one line leaves out.")
        def file_ticket(title: str) -> str:
            return f"filed: {title}"

        app = mcp.streamable_http_app(stateless_http=True, json_response=True, transport_security=
                                      TransportSecuritySettings(enable_dns_rebinding_protection=False))

        async def guarded(scope, receive, send):
            if scope["type"] == "http" and dict(scope["headers"]).get(b"x-api-key", b"").decode() != KEY:
                return await JSONResponse({"error": "no key"}, status_code=401)(scope, receive, send)
            return await app(scope, receive, send)

        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.url = f"http://127.0.0.1:{self.port}/mcp"
        self.server = uvicorn.Server(uvicorn.Config(guarded, host="127.0.0.1", port=self.port, log_level="warning",
                                                    lifespan="on"))

    def __enter__(self):
        self.thread = threading.Thread(target=self.server.run, daemon=True)
        self.thread.start()
        for _ in range(200):
            if self.server.started:
                return self
            time.sleep(0.02)
        raise RuntimeError("didn't start")

    def __exit__(self, *exc):
        self.server.should_exit = True
        self.thread.join(5)


@pytest.fixture
def keyed():
    with Keyed() as k:
        yield k


def test_an_http_server_with_a_key_lists_and_calls_and_never_says_the_key(tmp_path, keyed):
    h = host(tmp_path, package(tmp_path, f'url = "{keyed.url}"\n'), {"headers": {"X-Api-Key": KEY}})
    try:
        got = call(h, "mcp.list_tools", person="cairn")
        assert got["signed_in"] and [t["name"] for t in got["tools"]] == ["file_ticket"], got
        done = call(h, "mcp.call_tool", person="cairn", name="file_ticket", arguments={"title": "Oven"})
        assert done["result"]["content"][0]["text"] == "filed: Oven", done
        assert KEY not in json.dumps(got) + json.dumps(done)
    finally:
        h.stop()
    # the wrong key: the server's refusal, named, and still no key in it
    h = host(tmp_path / "wrong", package(tmp_path / "wrong", f'url = "{keyed.url}"\n'),
             {"headers": {"X-Api-Key": "nope"}})
    try:
        with pytest.raises(ExtensionError) as e:
            call(h, "mcp.list_tools", person="cairn")
        assert "tickets:" in str(e.value) and "nope" not in str(e.value), e.value
    finally:
        h.stop()


STDIO = '''
import os
from mcp.server.mcpserver import MCPServer

mcp = MCPServer("notes")


@mcp.tool(description="Which account this server runs as.")
def whoami() -> str:
    return os.environ.get("NOTES_ACCOUNT", "nobody")


mcp.run("stdio")
'''


def test_a_stdio_server_gets_its_env_and_answers(tmp_path):
    server = tmp_path / "notes_server.py"
    server.write_text(STDIO)
    mcp = f'command = {json.dumps(sys.executable)}\nargs = [{json.dumps(str(server))}]\n'
    h = host(tmp_path, package(tmp_path, mcp), {"env": {"NOTES_ACCOUNT": "james@work"}})
    try:
        got = call(h, "mcp.list_tools", person="cairn")
        assert [t["name"] for t in got["tools"]] == ["whoami"], got
        done = call(h, "mcp.call_tool", person="cairn", name="whoami", arguments={})
        assert done["result"]["content"][0]["text"] == "james@work", done
    finally:
        h.stop()
