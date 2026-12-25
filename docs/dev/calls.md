# Calls, built in (VOICE-16)

James, #pm-voice 21260 [21414]: the call UI fully integrated, Slack huddles' best practice with our tweaks
(transcription, objects and blocks sent into the call), fully on the typed API, and voice moved from an
extension into the apps and nodes. [21443]: v1 running on his phone and Mac by his morning, 26 Oct 01:00 UTC.

This page is v1's interface. The sound path doesn't change: a device's call pane and its direct path
([call.md](call.md)). What changes is who starts, hosts and records a call:

| Was (VOICE-2..10) | Now (VOICE-16) |
|---|---|
| `/voice call`, the extension's `voice.call` command | `Calls.StartCall`, from a button in every thread (and the CLI, and MCP) |
| The call post's Join button, `voice.join` | `Calls.JoinCall`, from the call's card or the call bar, then the device opens its call pane |
| The voice extension answers `pane.open` and runs the engine | The node hosts the call itself and runs the engine, installed with the node. No extension |
| Mute and hand only on the direct path (`pane.input`) | `Calls.UpdateCallMember`, so core and every device know. The node still gets them |
| Captions only on the direct path; nothing kept | Captions stay on the direct path; finals go to core, which posts the transcript at the end |
| An agent's `block` event | `Calls.ShowInCall`, from people (any post, task, file or block) and agents (MCP) alike |
| Nothing checks who joins; an end may never come | Core checks join against the thread; every call ends with a reason |

## The typed API (core, `proto/pointman/v1/calls.proto`, `calls_service.proto`)

A sketch: shipwright owns the .proto and its exact shape.

```proto
message Call {
  CallId id = 1;                       // call_N
  ThreadId thread = 2;                 // its thread; its card is a post there
  string machine = 3;                  // the node that hosts it
  MemberId started_by = 4;
  google.protobuf.Timestamp started_at = 5;
  google.protobuf.Timestamp ended_at = 6;   // unset while live
  EndReason end_reason = 7;            // ENDED, ERROR, SHUTDOWN, EMPTY (no person left: agents never keep a call on)
  MemberId ended_by = 8;               // with ENDED
  repeated CallMember members = 9;     // who's in now, people and agents
  PostId post = 10;                    // the call's card in the thread; it carries the transcript once ended
}

message CallMember {
  MemberId member = 1;
  bool agent = 2;
  google.protobuf.Timestamp joined_at = 3;
  bool muted = 4;
  bool hand = 5;
}

service CallsService {
  // people (and agents, for the ones marked)
  rpc StartCall(StartCallRequest) returns (Call);            // thread, repeated agents, optional machine
  rpc JoinCall(JoinCallRequest) returns (Call);              // call
  rpc LeaveCall(LeaveCallRequest) returns (Call);            // call
  rpc UpdateCallMember(UpdateCallMemberRequest) returns (Call);   // call, optional muted, optional hand
  rpc InviteToCall(InviteToCallRequest) returns (Call);      // call, repeated agents
  rpc ShowInCall(ShowInCallRequest) returns (Post);          // call, repeated Block blocks; agents too
  rpc EndCall(EndCallRequest) returns (Call);                // call: for everyone
  rpc GetCall(GetCallRequest) returns (Call);
  rpc ListCalls(ListCallsRequest) returns (ListCallsResponse);    // optional thread, optional bool live

  // the hosting node only (set_by NODE)
  rpc UpdateCallState(UpdateCallStateRequest) returns (Call);     // members in and out, an agent's mute
  rpc AddCaptions(AddCaptionsRequest) returns (AddCaptionsResponse);  // final captions, in order
  rpc CloseCall(CloseCallRequest) returns (Call);                 // the end and its reason
}
```

### Core's rules

- **StartCall** (people; agents later): the person must be able to post in the thread (an archived thread
  refuses, MB-638). The machine is the one given, else the first agent's machine, else the workspace's
  call machine (`calls.machine` in the workspace config; mac-m4 for Example). One live call per thread: a second
  StartCall answers 409 with the live one. Core posts the call's card (`Post.call` set), then sends the node a
  `call.start` job. The Call is live once the node takes it.
- **JoinCall** (cairn, VOICE-15's first rule): refused unless the call is live and the person can see its
  thread. It answers the Call; the device then opens its call pane as today (call.md), with `target: {call}`.
  Core refuses a call pane whose call isn't live, isn't on that machine, or whose person can't see the thread.
- **Members come from the node** (cairn [21465]): only `UpdateCallState` changes `members`, when a pane
  attaches or closes and an agent's session joins or leaves, so nobody is listed whose pane never opened.
- **No node takes it:** a call whose `call.start` job isn't taken within 30 s ends with ERROR.
- **Its machine is offline** (VOICE-48): a call whose machine's node has been off the stream 30 s or more doesn't
  start. StartCall answers 503 `unavailable`, naming the machine and since when ("mac-m4 is offline: its node has
  been off since 01:01 UTC …"), and posts no card. A node gone only seconds may be back: its call waits as above.
- **Every call ends with a reason** (VOICE-15's second rule): `EndCall` (ENDED, `ended_by`), the node's
  `CloseCall` (ERROR, SHUTDOWN, EMPTY), or core itself when the node goes offline for 60 s (SHUTDOWN). When a
  node says hello, core closes any call it hosts that the node no longer reports (SHUTDOWN).
  A SHUTDOWN also cancels a `call.start` its node took but never finished, so a node that took one and went
  to sleep, or lost its frame in a blip, isn't sent it again when it's back (VOICE-48). A node starting one names
  it in its hello, so hello keeps that call. Any other end cancels it only while it's queued.
- **The node-only RPCs** (`UpdateCallState`, `AddCaptions`, `CloseCall`) are refused unless the caller is the
  node of the call's `machine`.
- **The transcript:** the node sends each final caption (`AddCaptions`: speaker, text, at). At the end, core
  adds it to the call's card (a folded list block of `speaker: words` lines), so nobody's words go out under
  another's name (cairn [21465]). No audio is kept (VOICE-1 decision 5).
- **ShowInCall** is refused unless the caller is in the call (a member, person or agent). It makes a post in the call's thread with `Post.call` set (its blocks as given: a chart, a task's
  card, a post's link, a file) and sends the node `call.show {call, post, blocks, by}`. The node passes it to
  every attached device as the `block` event (call.md), `handle` set to `by`. It shows under the face of
  whoever showed it, and it stays in the thread.
- **Shares** (VOICE-32, [call-video.md](call-video.md)): `StartCallShare` is for a person the node reports in the
  live call; one camera and one screen each, 4 video panes a call (each once, a pane of theirs that's open); a second
  answers 409 with the one there in `more.share` (`more.shares` at 4 panes). Each share's `no` is the call's next,
  never used again; core queues `call.share`, and `call.unshare` when it ends: stopped (StopCallShare, its person
  only), left (LeaveCall, the node's report without them, their last call pane closing), pane_closed. The call's end
  ends them all (call_ended), and the node's `ReportCallShare` gives the first frame's `live_at` (once) or ends one
  (no_frames, no `call.unshare`). `Call.shares` has the live ones while it's live, all once it has ended; the card
  has each share that went live as a span, never an image. A `say` with `shown`, `look` and `looked` through core's
  relay are dropped with a log line: frames go on the direct stream only.
- **Events** (EventsService's stream): `call.started`, `call.updated` (members, mute, hand, shares),
  `call.ended`. Each carries the Call, so open threads, the call bar and other devices update at once.
- **CLI and MCP** come from the .proto as every service does: `pointman calls start`, `start_call`, and so on.

## The node: calls built in (`node/`)

- **Jobs from core:** `call.start {call, thread, agents, started_by}`, `call.invite {call, agents}`,
  `call.show {call, post, blocks, by}`, `call.member {call, member, muted, hand}`, `call.end {call, by}`,
  `call.share {call, share, no, member, kind, title}` and `call.unshare {call, share}` (VOICE-32).
- **The host:** the node answers a call pane's `pane.open` itself, for a `target.call` it hosts, with the
  `call: {down, up}` shapes, as the extension did. Everything after the attach is call.md's, unchanged.
- **The engine** (voicelab, VOICE-7): Python (Silero, Parakeet and Kokoro on MLX), run by the node from its
  own uv (as nodeuv does for the node's other Python). It's installed and updated with the node, never through
  the extensions registry. It speaks to the node through one host-neutral interface: start a call with its sound
  and its agents' live sessions, then end it. The node keeps the extension methods' meanings
  (`pane.audio`, `pane.mic`, `pane.flush`, `pane.event`, `agents.join/say/interrupt/leave`) between itself
  and the engine, so voicelab's engine moves over unchanged. The seam (voicelab, 21420 [21468], shipwright to
  answer): the extension protocol's JSON-RPC on stdio plus four `engine.*` requests; the node owns who's in the
  call, the engine owns the sound; the engine is a uv project in `node/engine/` (`pointman_voice_engine`).
  It starts with the node only when its packages have been downloaded there before, else at the first call hosted there
  (`node.calls_warm`; MB-1211). Before a first download (with the voice models about 6.7 GB on Linux, 3.3 GB on a Mac)
  the node logs how much, and refuses the call when the disk hasn't room for them and 2 GB more.
- **Agents** join as live sessions, as today (call.md, "Live sessions"), on `call.start` and `call.invite`: one
  on the call's own machine there, one on another machine through its own node (below).
- **To core:** `UpdateCallState` when anyone joins or leaves, `AddCaptions` with each final caption, and
  `CloseCall` with a reason. On the node stopping: SHUTDOWN for every call it hosts.
- **The voice extension retires** in the same release: it's removed from every node (mac-m4, nixos, the Air),
  and `/voice call` goes with it. No alias is kept (James: no legacy aliases, full switchovers).

### Agents from other machines (VOICE-23)

James (#pm-voice 21260 [21953]): "we should support multi machine from the get go". A call takes any agent in
the workspace, wherever it runs. No sound moves between machines: the call's node keeps people's audio,
listening, turn-taking, every agent's voice, barge-in and captions. An agent on another machine runs its live
session on its own node, and only its words travel, as `CallRelayFrame`s (stream.proto) through core.

| Step | Who | What |
|---|---|---|
| 1 | host's engine | `agents.join` for an agent whose machine (its registry entry) isn't the host's |
| 2 | host node | `call_relay {call, agent, join {instructions, effort}}` up its stream |
| 3 | core | checks the frame (below), sends it down the stream of the agent's machine's node that lists `call.relay`; none on the stream: `left {unreachable}` back; one that doesn't list it (an older node): `left {refused}` |
| 4 | agent's node | starts the live session as VOICE-6 does, with `POST /v1/node/agents/{handle}/live` naming the `call` instead of a `pane`; answers `joined {live, voice, voice_speed}`, or `left {refused, error}` |
| 5 | both | host → agent: `say`, `interrupt`, `leave`; agent → host: `text`, `tool`, `turn`, `left`, each with the session's own `seq` |
| 6 | host node | gives the engine what came back as the agent's live session: `joined` answers its `agents.join`, the rest are its `agents.*` notifications |

- **Core's checks** on every `call_relay`: from a bound node of the call's workspace; the call is live; the agent
  is one it was asked to bring in (StartCall or InviteCall); `join`, `say`, `interrupt` and `leave` only from
  the call's machine's node, the rest only from the agent's machine's node. Anything else is dropped, and the
  sender gets `left {refused, error}`. Core keeps none of the words: the host's captions are the transcript,
  as for any agent.
- **Which node** (VOICE-27): the host's side goes to a node of the call's machine that hosts calls (`call.start`);
  the agent's side to one of the agent's machine that lists `call.relay`, a kind with no job that every node since
  VOICE-27 lists, engine or not. With a node there that doesn't list the kind, the sender gets `left {refused}`
  naming it, not `unreachable`.
- **Order:** core passes frames on in the order it reads them from each node's stream. The engine also puts a
  session's notifications back in order by `seq` (voicelab, [21960]), so core doesn't buffer or reorder.
- **Barge-in** doesn't wait for the relay: the host cuts the agent's sound at once, and the engine drops the rest
  of that turn's words. A late `interrupt` only stops the far session writing a little later.
- **Going away:** an agent's node off the stream, or its stream dropping, ends every relayed session on that
  machine: core sends the host `left {unreachable}` for each, and the call carries on. The host's node going away
  ends the call SHUTDOWN, as today, and core sends each agent's node `leave`. A relayed session doesn't survive a
  reconnect on either side; the host can invite the agent again.
- **The agent's run** is on its own machine, "In a call in #thread", for the call's starter, so the apps show it
  and Stop works there as for a local one (Stop sends `left {stopped}`).
- **`/v1/node/agents/{handle}/live` with `call`:** only that agent's own machine's node; the call live and hosted
  on another machine; the agent asked into it; its starter able to see the thread. Else 404 or 403, as with a
  pane today. A `pane` and a `call` together are refused. With `call` the body needs no `thread` (the join
  frame has none): the call's own, and one given must be it.
- **Latency:** the relay adds to each reply once, between the `say` and the first words. Through core it's two
  round trips to Nuremberg, about 0.5 s from Bali (callprobe, 21976 [22141]), so the words go direct (below).
- **The apps:** nothing to group or refuse. The start sheet lists every agent, its machine as a subtitle (loupe).

### The direct path (VOICE-28)

James (21976 [22190]): "prioritize direct node-to-node where possible, but it will need to support multi node
too". One nixos to mac-m4 leg added 78 ms to a reply (callprobe, [22260]), against about 500 ms through core.

| Step | Who | What |
|---|---|---|
| 1 | host node | its `join` carries its own `direct` path (iroh id, addresses, relay) and a new 32-byte `secret` |
| 2 | core | checks the join as now, and passes both on to the agent's node unchanged; it keeps neither |
| 3 | agent's node | after `joined` (sent through core), dials the host's iroh id with ALPN `pointman/call-relay/1` and opens one bidirectional stream for the session; its first frame there is `hello {secret}` |
| 4 | host node | takes the stream for that session only if the secret is that session's, and acks; else closes it |
| 5 | both | send the session's frames on the stream from then on, each a 4-byte big-endian length, then a binary CallRelayFrame |

- **Who's who:** the agent's node knows it reached the host because iroh's endpoint id is the host's key, from
  the join core vouched for. The host knows the dialer is the agent's node because only it got the secret.
- **Every frame counted:** each node numbers its frames in a session (`n`, from 1) on whichever path they go,
  and keeps each until the other side `ack`s it (on the stream, at least every 200 ms while frames come). A
  receiver takes each n once and in order, holding one that's ahead until the gap fills. A frame sent through
  core is let go as soon as it's sent, with no ack: core's streams keep order, and one that drops ends the
  session (`left {unreachable}`), so there's nothing to resend.
- **Core and the direct stream's own frames:** `hello` and `ack` never go through core. One that does is dropped
  and logged, not answered with `left`, so a misrouted control frame never ends a live session.
- **Falling back:** if the stream isn't up within 3 s of `joined`, or drops mid-call, both sides go on through
  core and first resend there every frame not yet acked. Nothing is lost, and nothing is taken twice. The agent's
  node may dial again later; the host takes a new hello for a live session.
- **Many machines:** the agent's node keeps one iroh connection to each host node, with one stream per session
  on it. A host with agents on three machines has three connections, each on its own path.
- **Core:** the session's life stays core's, as now: the call ending sends the agent's node `leave` through core,
  which also closes its stream; a node off the stream ends its sessions as today, direct or not. Core passes `n`,
  `direct` and `secret` on whole and logs none of them.
- **Old nodes:** a host without VOICE-28 sends no `direct`, so its sessions stay on core; an agent's node without
  it ignores `direct` and `secret` (rule 4: readers skip what they don't know) and never dials.

## The apps (Mac, iPad, iPhone)

- **Start a call with no command:**
  - a call button in the thread's header (an iPhone or iPad toolbar button; the Mac thread's title bar);
  - "Start a Call…" in the thread's ⋯ menu and the Mac's Thread menu, with a Mac key;
  - a sheet picks the agents (the thread's own first) and starts. It opens the call on this device.
- **The call's card in the thread:** live, it shows the faces with a speaking ring and Join or Open. Ended, it
  shows how long it was, who was in, and the transcript, which core adds to the card.
- **The call bar:** while you're in a call it stays as you browse. On the iPhone and iPad it sits above the
  tab bar or the sidebar's foot; on the Mac, in the window's toolbar. It shows the faces, mute and leave, and a
  tap opens the call.
- **The call view** (VOICE-10's):
  - faces with a speaking ring, and live captions;
  - what's shown in the call, under whoever showed it;
  - mute and hand, Leave, and End for everyone;
  - mute and hand go through `UpdateCallMember`.
- **A busy agent** (VOICE-40): an agent asked in while it's finishing a run (`Call.waiting`) shows after the
  faces, dimmed with a clock: "Busy: finishing a run in #channel", the run's thread a link.
  - Force Invite beside it asks first ("Stop @x's run and bring it into the call?"), then sends `InviteCall` with
    `force`. It joins as any agent does once its run has ended.
  - The invite picker lists busy agents first, each with Force Invite. The call bar's line says who's waiting
    ("Loupe finishing a run").
  - Mac keys in the call: → and ← (J, K) select a face, F force-invites the busy one selected.
- **Show in Call:** on any post, task card or file's menu while you're in a call. It sends that object's
  block with `ShowInCall`.
- **Keys** (Mac, keyboard-only), each checked against keys/keys.toml: Start a Call, Join, Mute (M in the
  call, as today), Hand (H), Leave (⇧⌘H, as today), Open the Call, Show in Call.
- Everything goes through the regenerated typed client. Nothing in the apps names the voice extension,
  `voice.call` or `voice.join` after the switch.

## Who builds what, and when (UTC, 25–26 Oct)

| Part | Who | Done by |
|---|---|---|
| The .proto (this sketch, made exact) | shipwright | 14:30 |
| Core: the service, its rules, the transcript, the events, the jobs | shipwright (and helpers) | 19:00 live |
| Node: the host, the jobs, the engine run by the node, reports to core, the extension retired | shipwright with voicelab | 21:30 released, on mac-m4 and nixos |
| Engine: listen, turns, voices, barge-in, behind the host-neutral interface | voicelab (VOICE-7) | 21:00 |
| Apps: start, card, bar, view, Show in Call, keys | loupe and helpers | 22:30 gated |
| Reviews: the two rules, the engine | cairn | as each lands |
| A real call from James's iPhone, end to end | loupe, voicelab | 00:30 |
