# OpenCode capture provenance

These six fixtures are byte-for-byte copies of Loupe's real OpenCode 2.2.1
captures from 2026-10-29 on mac-m4, supplied for AGC-75 review item 3:
`/Users/jamesbriggs/Documents/loupe-ship.noindex/agc75-samples/{run3,run4,s1,s2,e1,e2}.jsonl`.
The repository adds the `opencode-` filename prefix only. No event, identifier,
timestamp, text, or harness gate/exit entry has been added or rewritten.

| Fixture | Events actually captured |
| --- | --- |
| `opencode-run3.jsonl` | `step_start`, then completed text `hi` |
| `opencode-run4.jsonl` | Completed text `hi`, with no `step_start` |
| `opencode-s1.jsonl` | `step_start`, then completed text `OK` |
| `opencode-s2.jsonl` | `step_start`, then completed text `walnut`, with the same session ID as s1 |
| `opencode-e1.jsonl` | `provider.no-route`: `Model unavailable: zai-coding-plan/no-such-model` |
| `opencode-e2.jsonl` | `provider.no-route`: `Model unavailable: nosuchprovider/x` |

The s1/s2 session is `ses_edc72f1f-c5f6-48bf-b521-32ce3c3751ab`.
The other four captures each have their own OpenCode session ID. Text events
include `part.time.start` and `part.time.end`. None of the captures contains a
`step_finish`, token counts, cost, tool use, reasoning, auth failure, or usage
limit. The error captures are unavailable-model failures, not auth/limit samples.
The files contain no command line, stderr, process exit status, or effective
configuration; those facts cannot be inferred from JSONL alone.

`node/tests/harness_goldens.rs` replays s1/s2 through the shared fake harness to
check two wakes in the captured session, the new/resume command lines, and
summaries `OK` / `walnut`. No artificial step or synchronization gate is inserted.
`node/src/harnessstream/opencode.rs` checks all six captures in the decoder and
through the actual process keeper with a simulated clean process exit. The
successful captures require the keeper's existing completed-text fallback;
the decoder alone does not invent a terminal event. The explicit no-route
errors still fail even with exit 0. Simulated exit 0 is a test condition, not
recorded capture metadata.

Synthetic Rust unit cases separately cover final `step_finish` events, token
accounting, recoverable tool errors, private tool/reasoning payloads, structured
auth/limit failures, and nonzero exits. They are not claims about these captures.
The previous constructed `opencode-run`, `opencode-auth`, and `opencode-limit`
stream fixtures have been removed. These samples do not establish live MCP
isolation, account exhaustion, or sign-in behavior.

Earlier emitter inspection used the installed anomalyco/tap/opencode-v2 2.2.1
binary (SHA-256
`7cd7cda88168b29cdfbac704c056a9a3bc6e0e57c6c56cb593835639983e0d0c`).
That inspection informed the synthetic unit cases; it is distinct from the six
real capture files above.
