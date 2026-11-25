"""A workspace MCP server that needs no sign-in of a person's: `http` with headers, or `stdio` with env. The node makes
up its extension from core's record (node/src/extensions/mcp.rs), as it does for an OAuth one run by
pointman_mcp_remote, so its gateway (EXT-174) calls every server the same way: `mcp.list_tools` and `mcp.call_tool`.

- **Its manifest's [mcp]** has `url` (http) or `command` and `args` (stdio).
- **Its secrets:** the record's headers and env name vault items, and the node opens them and gives this process the
  values in POINTMAN_MCP_SECRETS (JSON: {"headers": {…}, "env": {…}}), never a file. It reads them once, takes the
  variable out of its environment, and no answer carries them.
- **Who may call** is the node's to check (the record's agents). Nobody signs in, so `person` is only who asked.

Its __main__ is just:

    from pointman_mcp_client import main
    main()
"""

from __future__ import annotations

import asyncio
import json
import os
import threading
import time

import httpx2
from mcp import Client
from mcp.client.stdio import StdioServerParameters, get_default_environment
from mcp.client.streamable_http import streamable_http_client
from mcp.types import Implementation

import pointman_extension_types as types
from pointman_extension import Extension
from pointman_mcp_remote import CALL_SECONDS, RESULT_KEYS, TOOL_KEYS, TOOLS_SECONDS, _cause, _dump


class Local:
    def __init__(self, ext: Extension):
        mcp = ext.manifest.get("mcp") or {}
        self.url: str | None = mcp.get("url")
        self.command: str | None = mcp.get("command")
        self.args: list[str] = list(mcp.get("args") or [])
        self.instructions: str | None = mcp.get("instructions")
        self.name: str = ext.manifest["extension"]["name"]
        self.version: str = ext.manifest["extension"]["version"]
        opened = json.loads(os.environ.pop("POINTMAN_MCP_SECRETS", "") or "{}")
        self.headers: dict[str, str] = dict(opened.get("headers") or {})
        self.env: dict[str, str] = dict(opened.get("env") or {})
        self.tools: tuple[float, list[dict]] | None = None
        self.loop = asyncio.new_event_loop()
        threading.Thread(target=self.loop.run_forever, name="mcp-client", daemon=True).start()

    def run(self, coro, timeout: float):
        return asyncio.run_coroutine_threadsafe(coro, self.loop).result(timeout)

    async def _session(self, fn):
        info = Implementation(name="pointman", version=self.version)
        try:
            if self.url:
                timeout = httpx2.Timeout(30, read=CALL_SECONDS)
                async with httpx2.AsyncClient(headers=self.headers, timeout=timeout) as http:
                    transport = streamable_http_client(self.url, http_client=http)
                    async with Client(transport, client_info=info, read_timeout_seconds=CALL_SECONDS) as client:
                        return await fn(client)
            server = StdioServerParameters(command=self.command or "", args=self.args,
                                           env={**get_default_environment(), **self.env})
            async with Client(server, client_info=info, read_timeout_seconds=CALL_SECONDS) as client:
                return await fn(client)
        except Exception as e:
            # the server's words, never a header or a variable's value: those are only ever sent, not said
            raise RuntimeError(f"{self.name}: {_cause(e)}") from None

    async def list_tools(self, fresh: bool = False) -> list[dict]:
        if self.tools and not fresh and time.monotonic() - self.tools[0] < TOOLS_SECONDS:
            return self.tools[1]

        async def listing(client: Client) -> list[dict]:
            out, cursor = [], None
            while True:
                page = await client.list_tools(cursor=cursor)
                out += [_dump(t, TOOL_KEYS) for t in page.tools]
                if not (cursor := page.next_cursor):
                    return out

        tools = await self._session(listing)
        self.tools = (time.monotonic(), tools)
        return tools

    async def call_tool(self, name: str, arguments: dict | None) -> dict:
        async def call(client: Client) -> dict:
            return _dump(await client.call_tool(name, arguments or {}), RESULT_KEYS)

        return await self._session(call)


def main() -> None:
    ext = Extension()
    local = Local(ext)

    @ext.method("mcp.info")
    def info(req: types.McpInfoRequest) -> types.McpInfoResponse:
        return types.McpInfoResponse(name=local.name, instructions=local.instructions)

    @ext.method("mcp.status")
    def status(req: types.McpStatusRequest) -> types.McpStatusResponse:
        return types.McpStatusResponse(signed_in=True, url=local.url or local.command or "")

    @ext.method("mcp.list_tools")
    def list_tools(req: types.McpListToolsRequest) -> types.McpListToolsResponse:
        return types.McpListToolsResponse(signed_in=True, tools=local.run(local.list_tools(req.fresh), 120))

    @ext.method("mcp.call_tool")
    def call_tool(req: types.McpCallToolRequest) -> types.McpCallToolResponse:
        return types.McpCallToolResponse(result=local.run(local.call_tool(req.name, req.arguments), CALL_SECONDS + 30))

    @ext.method("health.check")
    def health_check(req: types.HealthCheckRequest) -> types.HealthCheckResponse:
        State = types.Health.Part.State
        part = types.Health.Part(id=local.name, kind="server", state=State.STATE_OK)
        try:
            local.run(local.list_tools(fresh=True), 50)
        except Exception as e:  # noqa: BLE001 - down, slow or refusing: say so on its part
            part.state, part.why = State.STATE_FAILING, str(e)[:200]
        return types.HealthCheckResponse(parts=[part])

    ext.run()
