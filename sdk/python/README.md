# pointman-extension

The extension side of a Pointman node's extension protocol (`pointman_extension`), its messages as
standard-library dataclasses generated from the protocol's .proto (`pointman_extension_types`), and a
stand-in node to test an extension against (`pointman_extension_testing`). Standard library only.

A node already puts `pointman_extension` on an extension's path, so an extension needs this package only
for its own tests and editor. See docs/dev/extensions.md, "An extension in its own repo".

## Moving to 0.6.0: channels, and threads in them

0.6.0 speaks the protocol of a node from 0.5.0 on, and only that one: a board is channels, and a thread is the replies
to one post in a channel. `ThreadRef` is gone. A thread is named by its first post, so it's a `PostRef`. What the SDK
does for you is unchanged. Code that builds or reads protocol messages itself moves like this:

| Where | Before | 0.6.0 |
|---|---|---|
| extension.toml's `node` | `node = ">=0.4.0"`, or any range that takes a node before 0.5.0 | `node = ">=0.5.0"`. Without it, an older node still installs the extension, and it can neither post to a channel there nor read one |
| board.post | `thread=types.ThreadRef(id="thr_7")`; `side_of=types.PostRef(id="post_12")` | `channel=types.ChannelRef(id="ch_7")`, always; `in_thread=types.PostRef(id="post_12")` for a reply in that post's thread, in the same channel |
| agents.sessions' `AgentSessionOnMachine` | `thread.id` | `channel.id` |
| `PaneContext` | `thread.id` | `channel.id` |
| Inside blocks: a `WaterfallView`, and a row of a `TracesView` | `thread=types.ThreadRef(id="thr_7")` | `channel=types.ChannelRef(id="ch_7")` |

A dict or JSON of one of these takes the new names too (`"channel": {"id": "ch_7"}`, `"inThread": {"id": "post_12"}`).
This finds what's left:

```sh
grep -rnE 'ThreadRef|thr_|side_of|sideOf|thread=|\.thread\b' .
```

## Moving to 0.5.0: references are `{id, name}`

0.5.0 speaks the protocol of a node from 0.4.0 on, and only that one: every reference to another object is its kind's
`XRef` (`PaneRef`, `MemberRef`, …), with an `id` (core's, `pane_12`) and, for kinds that have one, a `name` (a handle,
a hostname, a task's ref). The `XId(value=…)` messages are gone. What the SDK does for you is unchanged: `job.id`,
`pane.id`, `ext.node["machine"]` (the hostname) and `ext.secret(name)` read and write the new shapes. Code that builds
or reads protocol messages itself moves like this:

| Where | Before | 0.5.0 |
|---|---|---|
| extension.toml's `node` | `node = ">=0.2.0"`, or any range that takes a node before 0.4.0 | `node = ">=0.4.0"`. Without it, an older node still installs the extension, and it fails at its first command |
| Any id | `types.PaneId(value=x)`, `req.pane.value` | `types.PaneRef(id=x)`, `req.pane.id` |
| A command's messages (command.start, command.cancel, progress, output, done, failed, checkpoint) | `id=types.CommandId(value=c)`, `req.id.value`; JSON `"id": {"value": "req-412"}` | `command=types.CommandRef(id=c)`, `req.command.id`; JSON `"command": {"id": "req-412"}` |
| initialize's `machine` | `req.machine.value` (`"mac-m4"`) | `req.machine.name` (`"mac-m4"`); `req.machine.id` is core's (`machine_7`) |
| A member (a pane's viewer, pane.control's `by`, oauth.\*'s and mcp.\*'s `person`, oauth.people's `people`, agents.join's `agent`, a health part's `person`) | `types.MemberRef(handle="james")`, `ref.handle`, `ref.id.value`; JSON `{"handle": "james"}` | `types.MemberRef(name="james")`, `ref.name`, `ref.id`; JSON `{"name": "james"}` |
| session.prepare, session.ended | `req.handle` (a MemberRef), `req.run.value` | `req.agent`, `req.run.id` |
| agents.sessions' `AgentSessionOnMachine` | `handle`, `thread.value` | `agent`, `thread.id` |
| agents.\*'s `live` | `types.RunId(value=r)`, `req.live.value` | `types.RunRef(id=r)`, `req.live.id` |
| credentials.\*'s `session` | `req.session.value` | `req.session.id` |
| secret.get | `types.SecretGetRequest(name=n)` | `types.SecretGetRequest(secret=types.SecretRef(name=n))` |
| pane.control's `device` | a string, its label (`"James's MacBook Pro"`) | a `DeviceRef`, its short name in `name` (`"macbook-pro"`) |
| `PaneContext` | `thread.value`, `post.value`, `file.value`; `item` a string (`"MB-12"`) | `thread.id`, `post.id`, `file.id`; `item` an `ItemRef` (`item.name` is `"MB-12"`) |
| files.publish's answer | `file.value`, `version.value`, `post.value` | `file.id`, `version.id`, `post.id` |
| files.\*'s `OwnFile.by` | `by.value` | `by.name` |
| board.post | `thread=types.ThreadId(value=t)`; `tasks=[types.TaskRef(ref="MB-12")]`; the answer's `post.value` | `thread=types.ThreadRef(id=t)`; `tasks=[types.TaskRef(name="MB-12")]` (or `id="task_5"`); `post.id` |
| A block's `id` | `types.BlockId(value=b)` | a string |
| Inside blocks (asks, list items, spawn cards, extension answers, waterfall and traces views) | `MemberId`, `MachineId`, `PostId`, `ThreadId`, `JobId`, `DeviceId`, `ExtensionId`; an ask's question and permission `id` a `QuestionId` / `PermissionId` | `MemberRef`, `MachineRef`, `PostRef`, `ThreadRef`, `JobRef`, `DeviceRef`, `ExtensionRef`; those two `id`s strings |

In short: raise `node` in extension.toml to `">=0.4.0"`; `.value` becomes `.id`, except a machine's, which becomes
`.name`; a `MemberRef`'s `handle` becomes `name`, and the `handle` field of session.prepare, session.ended and
agents.sessions becomes `agent`. This finds what's left:

```sh
grep -rnE '\.value\b|handle|Id\(value=' .
```

The stand-in node answers `secret.get` by the secret's name, as a node does.
