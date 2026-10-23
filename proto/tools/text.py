"""A call's answer as text, as core's MCP tools give it (src/messageboard/typed/text.py), for the CLI's test to hold its
own printing equal (pm-cli, 5918 [19924]): the response's full name as the argument, its standard JSON on stdin.

    uv run python proto/tools/text.py pointman.v1.ListTasksResponse < answer.json

The paging line is the CLI's (`more: --after <next>`); the MCP tools' says `more: after=<next>`."""

import sys

from google.protobuf import json_format

from messageboard.typed.routes import all_impls, message
from messageboard.typed.text import view

if __name__ == "__main__":
    all_impls()   # (every area's messages, loaded)
    msg = json_format.Parse(sys.stdin.read(), message(sys.argv[1])())
    print(view(msg, more=lambda after: f"more: --after {after}"))
