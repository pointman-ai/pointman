# Mistral Vibe capture provenance

`vibe-s1.jsonl` and `vibe-s2.jsonl` are real `vibe -p … --output streaming --output-dir <dir> --trust` runs of
mistral-vibe 3.1.0 (PyPI), made on mac-m4 on 2026-11-05 with an isolated `HOME` and `VIBE_HOME`:

| Fixture | What was captured |
| --- | --- |
| `vibe-s1.jsonl` | A new session: the user turn, private reasoning, then the reply `OK` |
| `vibe-s2.jsonl` | The same session resumed with `--resume`: the reply `walnut`, a `file_system.bash` effect (`echo hi`), then `walnut\nIt printed: hi` |
| `vibe-unsaved.jsonl` | `--resume` of a session Vibe doesn't have: nothing on stdout, `Error: Session not found: <id>` on stderr, a `usage_error` export with no session, exit 1 |

The stream lines are byte-for-byte as Vibe printed them. Each file's last line is the harness's `write` step, added
here: it writes the `export.json` Vibe wrote for that run into the run's `--output-dir`, with every top-level field
as captured except `config` (Vibe's whole effective config, left out as the node leaves it out of a run's log).
The session in both is `d6b3268a-9bcc-754f-d11e-5cac6d663ca2`.

`vibe-unsaved.jsonl` was captured the same way at 07:43 UTC on 2026-11-05 (`--resume 03f34556-…`, an id Vibe never
made), with the id in its message swapped for the session above, which is the one the node resumes in the test. Its
three lines are the harness's steps: Vibe's stderr line, its export, and its exit code.
