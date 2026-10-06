"""Spacesheep: its MCP server, through the node (extensions/spacesheep/extension.toml)."""

try:
    from pointman_mcp_remote import main
except ImportError:                 # a node from before the rename (thread 2255 [3561])
    from mb_mcp_remote import main  # type: ignore[no-redef]

main()
