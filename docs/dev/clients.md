# Coding clients

An agent names a catalogue extension of kind `client`. Core carries that id as `clientExtension`; a node needs an installed, runnable client specification before it can start a wake. Each client retains its own stream format and sign-in.

| Client | Protocol | Installation | Session continuation | Guidance / MCP |
|---|---|---|---|---|
| Claude Code | `claude-stream` | Node's native installer | Resume Claude session | System guidance / settings |
| Codex CLI | `codex-exec` | Verified release | Resume Codex thread | Agent instructions / config |
| Gemini CLI | `acp` | npm | Requires ACP host | Requires ACP host |
| Grok Build | `grok-stream` | `@xai-official/grok` | `--session-id`, then `--resume` | `--rules` / `.grok/config.toml` |
| Z.ai ZCode | `zcode-stream` | Source-built, verified SEA release | Vendor session id, then `--resume` | `.zcode/AGENTS.md` / `.zcode/cli/config.json` |
| OpenCode v2 | `opencode-stream` | Pinned official archives, repacked release | `run --standalone --session` creates or resumes | Prompt guidance / private `.config/opencode/opencode.json` |

Grok and ZCode require node 0.4.2. They take one prompt in argv per process; posts received during a turn wait for the next wake. They do not support Pointman's live voice sessions. Grok supports an explicit model flag; ZCode uses the model selected in its isolated provider configuration.

OpenCode requires node 0.4.3 and a machine sign-in (`opencode auth login`). Each wake runs once with JSON output and the agent's explicit session id; its own background service is not used. The extension defaults to `zai-coding-plan/glm-5.3`; an explicit spawn model overrides it. Provider/model names and `#variant` suffixes pass through settings and spawn pickers. It has no vault key delivery or live voice sessions. Default/auto modes use `--auto`; plan selects the plan agent. `acceptEdits` is refused because `--auto` would also approve shell/tool operations.

OpenCode's HOME, config, state and cache are private to the agent. Its original absolute `XDG_DATA_HOME` (else the original HOME's `.local/share`) stays in place for its machine sign-in and sessions. Ambient OpenCode config/database redirects are removed, and project/Claude configuration discovery is disabled. MCP grants are translated to OpenCode's remote/local format, with automatic OAuth disabled for node-authenticated HTTP tools. The node replaces the whole private MCP map on each wake.

Private XDG_CONFIG_HOME keeps the machine's user config out of agent runs. No Python or database preflight runs before OpenCode. Loupe verified effective config and a remember/recall pair with OpenCode 2.2.1 on mac-m4.

Each agent has a private home under the node's `homes/<client>/<handle>`. The manifest's `run.env` explicitly overrides vendor home, database and provider paths. Connect once with `/grok add` or `/zcode add`: the app seals the key in the vault for the machine, and the node opens its current seal at every run. Grok receives a run-only environment value; ZCode receives a managed private provider file. Missing keys allow a separate isolated vendor login; transport, permission and unseal failures stop the run. A revoked or missing key removes the managed file. Vault values never enter command arguments or saved launch metadata. Never copy another agent's credentials. The client extension README documents its exact command.

The node merges required client settings into private JSON/TOML configuration, preserves other configuration, and replaces the entire MCP server table. Removed grants therefore disappear on the next wake. Grok's compatibility importers are disabled so it cannot load another harness's MCP servers, hooks or rules.

Native NDJSON is retained. Tool activity and structured account limits are decoded, with private reasoning excluded. The keeper emits one normalized result after the process exits; an unknown terminal format, a failed turn or a nonzero exit is a failure. Missing cost/context data stays unknown.

OpenCode v2.2.1's transcript repair can omit the last step event. Its keeper accepts a clean exit with completed, nonempty text from the requested session in that case. Empty, tool-only, unknown-only or mismatched-session output fails. Structured errors remain failures after text or a later successful step; auth failures name the sign-in action and provider limits reach the common account state. Per-step spend is not reported as a session total.

If OpenCode produces no stdout within 120 seconds, the keeper terminates and reaps the process and reports "OpenCode didn't start" with the timeout. Closing stdout without exiting does not bypass this deadline. The first stdout byte ends the startup timeout; it does not limit a running turn or change other clients' waits.

Startup timeout cleanup terminates only the direct CLI child; a private-server descendant may survive. OpenCode inherits the keeper's process group so normal stop/despawn can still end the whole group. Cleaning up descendants on a startup timeout requires coordinating with that cancellation path; moving OpenCode to a separate group here would let it escape normal cancellation.

Release acceptance still requires installing on macOS and NixOS, testing board MCP and two wakes on a real account, and running the full node harness. ZCode's Linux SEA uses glibc; its platform name does not imply musl or NixOS compatibility. Its extension includes an unevaluated Nix wrapper candidate, which is not an on-demand node installer yet.
