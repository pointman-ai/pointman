"""The node's own tools (TYPES-14) as core would list them: each of doors.py's `node_tools` made an MCP tool by
typed/mcp.py's rules, as JSON ({name, description, inputSchema}, in order), for node/src/node_tools.rs's test to hold
its own derivation equal.

    uv run python proto/tools/node_tools.py > node_tools.json"""

import asyncio
import json
import sys

from mcp.server.mcpserver import MCPServer

import pointman.node.v1.node_tools_pb2  # noqa: F401  (its messages, by their names)
from messageboard.typed import mcp
from messageboard.typed.doors import descriptors, doors, snake
from messageboard.typed.routes import message


def listed() -> list[dict]:
    fds = descriptors()
    methods = {snake(m.name): m for f in fds.file if f.package == "pointman.node.v1"
               for svc in f.service if svc.name == "NodeToolService" for m in svc.method}
    server = MCPServer("node")
    for t in doors(fds)["node_tools"]:
        async def nothing(req, x):
            raise NotImplementedError("the node answers it")
        call = mcp.tool(t | {"http": "POST"}, message(methods[t["mcp"]].input_type), nothing, None, None)
        server.add_tool(call, name=t["mcp"], description=t["doc"])
    tools = asyncio.run(server.list_tools())
    wire = [t.model_dump(by_alias=True, exclude_none=True) for t in tools]   # as /mcp's tools/list writes them
    return [{k: t[k] for k in ("name", "description", "inputSchema")} for t in wire]


if __name__ == "__main__":
    json.dump(listed(), sys.stdout, indent=1)
