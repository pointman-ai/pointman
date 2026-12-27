# The voice call engine

The node runs this for the calls it hosts (docs/dev/calls.md, "The node"). It listens to each device's mic, ends a
person's turn after 0.6 s of silence, or 0.5 s when the words so far end a sentence (speech to text starts 0.2 s into it, so the words are ready), gives the agent what was said, speaks each agent's answer in its own voice
as its words stream, and stops an agent within 0.2 s when someone talks over it. Silero (voice detection, ONNX),
Parakeet TDT v3 (speech to text, MLX on a Mac; Whisper turbo on Linux) and Kokoro (voices, MLX on a Mac, PyTorch
on Linux). Models come from the Hugging Face cache (`~/.cache/huggingface/hub`), fetched once, each pinned to the
revision it was tested with (`models.py`).

```sh
uv sync                                  # the environment, from uv.lock
.venv/bin/python -m pointman_voice_engine   # JSON-RPC 2.0 on stdin/stdout, one object a line; logs on stderr
```

## The seam

The node owns who's in a call: members, joined, left, floor, the blocks shown and `ended`, and each device's
replay. The engine owns the sound: listening, captions, `speaking`, the voices and barge-in. The node's `engine.*`
params name things bare (`"pane_4"`, `"research"`); `pane.*` and `agents.*` carry references as protobuf JSON, as a
node and an extension do (call.md meanings and shapes): a pane or a live session as `{"id": "pane_4"}`, an agent as
`{"name": "research"}` (TYPES-20's PaneRef, RunRef and MemberRef). The engine reads and sends those shapes only.

**The node asks** (each answered `{}` unless said; an error carries why):

| Method | Params | |
|---|---|---|
| `engine.hello` | `{}` | `{protocol: 1, version}` |
| `engine.start` | `{call, thread, agents: [handle], settings?}` | A call: its agents join on its first seat. `settings` as the old extension's (`barge_in_s`, `commit_silence_s`, `finished_silence_s`, `max_wait_s`, `filler_after_s`) |
| `engine.invite` | `{call, agents: [handle]}` | More agents: each joins now on a seated pane, or with the others on the first seat. One in the call or joining already is left be |
| `engine.seat` | `{call, pane, person}` | A device's pane attached: its mic is heard, it hears the voices. The first seat's pane is the one the agents join with; later seats join nobody |
| `engine.unseat` | `{call, pane}` | That device left |
| `engine.end` | `{call, reason}` | The agents leave (`agents.leave`) and the sound stops |
| `shutdown` | | Every call ends as `shutdown`; the engine exits. Closing stdin does the same |

**The node sends** (notifications, in order):

| Method | Params |
|---|---|
| `pane.mic` | `{pane, seq, capturedMs, opus}`: one 16 kHz Opus packet, base64. `capturedMs` is the device's clock: the engine maps it onto this machine's by the smallest arrival-minus-captured seen on that pane |
| `agents.text` | `{live, seq, text}` |
| `agents.tool` | `{live, seq, name, state: "STATE_START" \| "STATE_END", id, text}`: a second start, with `text`, comes once the call is whole. The engine uses `name` and `state` only |
| `agents.turn` | `{live, seq, text, interrupted}` |
| `agents.left` | `{live, seq, reason, error}` |

**The engine sends** (notifications):

| Method | Params |
|---|---|
| `pane.audio` | `{pane, capturedMs, opus}`: one 24 kHz Opus packet, base64, paced at 20 ms each and kept 0.3 s ahead of the device's playing, so a late wake-up never runs its queue dry |
| `pane.flush` | `{pane}`: a barge-in; drop what's queued for that device |
| `pane.event` | `{pane, event}`: only `caption` (`{kind, id, handle, text, final}`) and `speaking` (`{kind, handle, on}`). Each final caption is a transcript line for core's AddCaptions. When two agents' sentences interleave (they greet at once), the one playing ends as heard, and its later words come as a caption of their own (`maple-1.2`) |

**The engine asks** (requests, answered as the node answers an extension):

| Method | Params | Answer |
|---|---|---|
| `agents.join` | `{agent: {name}, pane: {id}, instructions, effort: "EFFORT_LOW"}` | `{live, voice, voiceSpeed}` |
| `agents.say` | `{live, text, fromMs?, toMs?}` | `{}` |
| `agents.interrupt` | `{live}` | `{}` |
| `agents.leave` | `{live}` | `{}` |

A person's turn goes to the agent it names, else the one spoken to last. Its `say` carries `fromMs` and `toMs`,
when they started and stopped speaking (Unix ms on this machine's clock), so the node gives the agent the frames
of any share showing as they finished (docs/dev/call-video.md); a greeting has neither. With two or more agents in
the call, an agent's words start with what was said since its last turn, the last 10 lines at most:

```
[Said in the call since your last turn:
james: maple, what's this test?
maple: It checks proration.]
river, do you agree?
```

Turns go to the node on a thread of each agent's own, in order, so a `say` the node is slow to answer (picking a
frame) never holds up listening, or another agent's turn.

## Timings

Each moment of a turn is one line on stderr: `timing {"call", "agent", "turn", "mark", "at", "took_ms"}`. `at` is Unix ms
on this machine, `turn` the person's turn being answered (its caption's id, or `greeting`), `took_ms` only on `stt_done`
and `tts_done`. The marks, in order: `speech_end` (the last voiced sound), `turn_committed`, `stt_start`, `stt_done`,
`said` (on its way to the agent), `first_text` (`waiting`: how many turns it hadn't answered), `first_sentence`,
`tts_start` and `tts_done` (each sentence), `first_sound` (the first packet sent), `turn_end`; and `filler` for a set
line. `agent` is there from `said` on. No line has any words.

`scripts/call_timings.py [call_27]` turns a call's log into a table, a row a turn, its stages' medians slowest first.

## Tests

```sh
PYTHONPATH=.:tests .venv/bin/python -m unittest discover -s tests
```

On mac-m4 with the real models (25 Oct): speech to text 50 ms for a 5 s turn, the turn to the agent 0.66 s after
the person stops (0.6 s of it the silence rule), first sound 0.14 s after the agent's first words, no gaps in the
playing, and talking over cuts the voice after 0.24 s of speech (0.28 s from silence).

On a Mac the models run on one thread (`gpu.py`): MLX keeps its streams per thread. The node's children are a
background process tree there, whose timers macOS coalesces by up to 150 ms; listening and the agents' words are
driven by the node's lines, not timers, and the voices' lead covers the rest.

`test_engine.py` runs calls with stand-ins for the models and codecs (turns, voices in order, barge-in, set lines,
the end); `test_server.py` runs the stdio server against a stand-in node, with every message above.
