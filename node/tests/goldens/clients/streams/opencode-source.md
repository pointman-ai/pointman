OpenCode fixtures use the official installed 2.2.1 binary's bundled JavaScript emitter,
inspected on 2026-10-29. They are constructed fixtures, not authenticated model captures.
The binary came from anomalyco/tap/opencode-v2 2.2.1; its SHA-256 is
`7cd7cda88168b29cdfbac704c056a9a3bc6e0e57c6c56cb593835639983e0d0c`.

References:

- https://opencode.ai/v2/docs/cli/commands/ documents `run`, `--standalone`, `--session`, `--auto`, and JSON mode.
- Installed `opencode run --help` confirms that `--session` creates the ID if it does not exist,
  and the model spelling is `provider/model#variant`.
- Bundled `runNonInteractive` writes `{type, timestamp, sessionID, ...payload}` as NDJSON.
  It emits completed `text` parts, `tool_use` on tool completion/error, and `step_finish`
  with `part.reason`, `part.cost`, and `part.tokens`. Tool failure can be recovered by the model;
  only the top-level `error` event is a run failure. `reasoning` is private.
- Bundled `SessionExecution` maps provider failures to `provider.auth`, `provider.rate-limit`,
  `provider.quota`, `provider.free-limit`, `provider.budget-limit`, and `provider.model-budget-limit`.
  Errors contain `type`, `message`, optional HTTP `status`, optional `retryAfterMs`, and potentially
  a provider response body. Account state intentionally omits that body.
- A final `step_finish` with `reason: stop` is successful; `tool-calls` is an intermediate step.
  Per-step cost is not presented as cumulative session cost.

The shared fake client interprets the `#` gate/exit entries; these are test controls,
not OpenCode events. `python3 node/tests/check_clientstream.py` runs the actual stream
modules, process keeper, model validators, and account-limit reader offline without a
full node build. The node fake-client integration test is in `client_goldens.rs`.
