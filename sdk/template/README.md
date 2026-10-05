# hello: a Pointman extension template

One command, `hello.greet`, that writes a greeting to a file and reports it. Copy this repo, rename
`hello` everywhere (the id in extension.toml, the folder, and the command, tool and event names), and
write your own commands in `hello/__main__.py`.

- **Run the tests:** `uv run pytest`. They start the extension the way a node does, against a
  stand-in node from `pointman-extension`, which also answers secrets within the manifest's
  permissions.
- **Try it on a machine:** `pointman node add <this repo's URL or folder>`, for development, then
  run its command from any thread. Once it's in core's catalogue, machines install and upgrade it with
  `pointman node add hello` and `pointman node upgrade`.
- **The protocol and the manifest:** docs/dev/extensions.md in Pointman's repo.
