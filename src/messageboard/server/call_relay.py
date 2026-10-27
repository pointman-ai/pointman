"""Agents from other machines in a call (VOICE-23, docs/dev/calls.md "Agents from other machines"): an agent's live
session runs on its own machine's node while the call's node keeps every sound, and only their words travel
between the two, as `call_relay` frames (stream.proto's CallRelayFrame) through core. In this process's memory only,
as panes.Relay is: core keeps none of the words, and a session doesn't survive a reconnect on either side.

Each frame is checked before it's passed on: from a bound node of the call's workspace, for a live call, for an
agent it was asked to bring in (StartCall, InviteCall), the host's ops (join, say, interrupt, leave) only from the
call's machine's node and the agent's (joined, text, tool, turn, left) only from the agent's machine's node. Frames
go to a node of the call's machine that hosts calls (`call.start`) and to one of the agent's machine that runs relayed
sessions (`call.relay`, a kind with no job: VOICE-27), whether or not it hosts calls itself. A
`join` is checked against the database; the session it opens then carries the rest, so the words that follow cost
no query. Anything else is dropped, and its sender gets `left {refused}` saying why. With no node on the stream at
the other end, the sender gets `left {unreachable}`; with one there that can't take its part (an older node), `left
{refused}`, saying which. Frames go on in the order core reads them from each stream;
the engine orders a session's notifications by their `seq`.

Direct first (VOICE-28, calls.md "The direct path"): the host's `join` carries its direct path and a secret for the
session, and once the agent's node has dialed it the session's frames go between the two nodes, not through core.
Core passes each frame on whole, so `n`, `direct` and `secret` reach the other node as sent, and keeps none of them,
in memory or in a log. Through core is the fallback, so `hello` and `ack`, the direct stream's own, are dropped here
with a log line: never answered with `left`, which would end a live session for its receiver.

No frame of a call's shares goes through core either (VOICE-32, docs/dev/call-video.md): a `say` with `shown`, and
`look` and `looked`, are the direct stream's only, so they're dropped and logged the same way, the image never read."""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass

from . import db, names

log = logging.getLogger(__name__)

HOST_OPS = ("join", "say", "interrupt", "leave")
AGENT_OPS = ("joined", "text", "tool", "turn", "left")
DIRECT_OPS = ("hello", "ack", "look", "looked")   # on the direct stream between the two nodes only (VOICE-28, VOICE-32)
HOST_KIND = "call.start"        # a node that takes it hosts calls (VOICE-16)
RELAY_KIND = "call.relay"       # no job: the node runs its agents' sessions for calls hosted elsewhere (VOICE-23/27)


@dataclass
class Session:
    """One agent's relayed live session in one call: the host's stream it answers to, and the agent's machine."""
    call: str
    agent: str
    workspace_id: int
    host_machine: str
    host_conn: str
    agent_machine: str


def left(call: str, agent: str, reason: str, error: str | None = None) -> dict:
    """The `left` core sends: the session is over for its receiver."""
    out = {"t": "call_relay", "call": call, "agent": agent, "op": "left", "seq": 0, "reason": reason}
    if error:
        out["error"] = error[:1000]
    return out


class Relay:
    """The relayed sessions open now, by (call, agent), and the frames between the call's node and each agent's."""

    def __init__(self, streams, db_path):
        self.streams = streams
        self.db_path = db_path
        self.sessions: dict[tuple[str, str], Session] = {}
        self.loop: asyncio.AbstractEventLoop | None = None

    # ---------------------------------------------------------------- the nodes at each end

    def nodes_on(self, machine: str | None, workspace_id: int | None) -> list:
        """The nodes on the stream now bound to `machine`, the workspace's."""
        return [n for n in list(self.streams.nodes.values()) if n.machine and n.machine == machine and n.bound
                and n.workspace_id == workspace_id and n.send is not None]

    def node_on(self, machine: str | None, workspace_id: int | None, kind: str):
        """One of them that takes `kind` (HOST_KIND for the call's end, RELAY_KIND for an agent's), else None."""
        return next((n for n in self.nodes_on(machine, workspace_id) if kind in n.kinds), None)

    def missing(self, machine: str, workspace_id: int | None, kind: str) -> tuple[str, str]:
        """Why no node of `machine` takes `kind`: (the `left` reason, its error)."""
        if not self.nodes_on(machine, workspace_id):
            return "unreachable", f"{machine}'s node isn't on the stream"
        what = "hosts no calls" if kind == HOST_KIND else "doesn't run relayed sessions (an older node)"
        return "refused", f"{machine}'s node {what}: it doesn't list {kind}"

    async def send(self, node, frame: dict) -> bool:
        try:
            await node.send(frame)
            return True
        except Exception:  # noqa: BLE001 - its stream is going: its own close tells the other end
            log.exception("call relay: sending to %s failed", node.name)
            return False

    # ---------------------------------------------------------------- frames from nodes

    async def from_node(self, node, msg: dict) -> None:
        """One `call_relay` frame from a node's stream: passed on to the other end, or refused back to it."""
        self.loop = asyncio.get_running_loop()
        call, agent, op = str(msg.get("call") or ""), str(msg.get("agent") or "").lstrip("@").lower(), msg.get("op")
        if not node.bound or not node.machine or node.workspace_id is None:
            return await self.send(node, left(call, agent, "refused", "only a node bound to its machine relays a call"))
        if op in DIRECT_OPS:    # misrouted: dropped, never `left` (it would end the session); no secret in the line
            log.info("call relay: %s sent %s for @%s in %s through core: dropped, it's the direct stream's only",
                     node.name, op, agent, call)
            return
        if msg.get("shown"):    # a turn's frames: never through core, so the turn isn't either (no image in the line)
            log.info("call relay: %s sent %s with %d frame(s) for @%s in %s through core: dropped, frames go only on "
                     "the direct stream", node.name, op, len(msg["shown"]) if isinstance(msg["shown"], list) else 1,
                     agent, call)
            return
        key = (call, agent)
        if op == "join":
            why, session = await asyncio.to_thread(self.check_join, node, call, agent)
            if why:
                return await self.send(node, left(call, agent, "refused", why))
            self.sessions[key] = session
            await self.to_agent(session, msg)
            return
        session = self.sessions.get(key)
        if session is None or session.workspace_id != node.workspace_id:
            return await self.send(node, left(call, agent, "refused", f"no relayed session of @{agent} in {call}"))
        if op in HOST_OPS:
            if node.machine != session.host_machine:
                return await self.send(node, left(call, agent, "refused",
                                                  f"{op} is the call's node's, on {session.host_machine}"))
            session.host_conn = node.conn_id
            await self.to_agent(session, msg)
        elif op in AGENT_OPS:
            if node.machine != session.agent_machine:
                return await self.send(node, left(call, agent, "refused",
                                                  f"{op} is @{agent}'s node's, on {session.agent_machine}"))
            if op == "left":
                self.sessions.pop(key, None)
            await self.to_host(session, msg)

    def check_join(self, node, call: str, agent: str) -> tuple[str | None, Session | None]:
        """A host's join, against the database: (why it's refused, or None and the session it opens)."""
        n = call.removeprefix("call_")
        if not call.startswith("call_") or not n.isdigit():
            return f"{call} isn't a call", None
        conn = db.connect(self.db_path)
        try:
            row = conn.execute(f"SELECT *, {names.machine_named('calls.machine_id')} FROM calls WHERE id = ? AND workspace_id = ?",
                               (int(n), node.workspace_id)).fetchone()
            if row is None:
                return f"no {call} in this node's workspace", None
            if row["state"] != "live":
                return f"{call} isn't live: it's {row['state']}", None
            if node.machine != row["machine"]:
                return f"join is the call's node's, on {row['machine']}", None
            member = conn.execute(f"""SELECT m.id, {names.machine_named('s.machine_id')} FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
                                     WHERE m.handle = ? AND m.kind = 'agent'""", (agent,)).fetchone()
            asked = db.loads(row["agents"], []) or []
            if member is None or member["id"] not in asked:
                return f"@{agent} wasn't asked into {call}", None
            if not member["machine"]:
                return f"@{agent} runs on no machine in the registry", None
            if member["machine"] == row["machine"]:
                return f"@{agent} runs on {row['machine']}, the call's own machine: its node hosts it there", None
            return None, Session(call, agent, node.workspace_id, row["machine"], node.conn_id, member["machine"])
        finally:
            conn.close()

    async def to_agent(self, session: Session, msg: dict) -> None:
        """A host's frame on to the agent's node; with none there to take it, the session ends for the host."""
        target = self.node_on(session.agent_machine, session.workspace_id, RELAY_KIND)
        if target is not None and await self.send(target, msg):
            return
        self.sessions.pop((session.call, session.agent), None)
        reason, error = self.missing(session.agent_machine, session.workspace_id, RELAY_KIND) if target is None \
            else ("unreachable", f"{session.agent_machine}'s node went off the stream")
        host = self.node_on(session.host_machine, session.workspace_id, HOST_KIND)
        if host is not None:
            await self.send(host, left(session.call, session.agent, reason, error))

    async def to_host(self, session: Session, msg: dict) -> None:
        """An agent's frame on to the call's node; with none there to take it, the session ends for the agent's node."""
        target = self.node_on(session.host_machine, session.workspace_id, HOST_KIND)
        if target is not None and await self.send(target, msg):
            return
        self.sessions.pop((session.call, session.agent), None)
        if msg.get("op") == "left":
            return
        reason, error = self.missing(session.host_machine, session.workspace_id, HOST_KIND) if target is None \
            else ("unreachable", f"{session.host_machine}'s node went off the stream")
        agent_node = self.node_on(session.agent_machine, session.workspace_id, RELAY_KIND)
        if agent_node is not None:
            await self.send(agent_node, left(session.call, session.agent, reason, error))

    # ---------------------------------------------------------------- nodes going, calls ending

    async def node_gone(self, node) -> None:
        """A node's stream went. Its sessions don't survive it: an agent's machine with no node left ends its
        relayed sessions for their hosts (`left {unreachable}`), and a host's leaves its agents' nodes (`leave`)."""
        if not node.machine:
            return
        # another node of that machine still on the stream keeps its side's sessions
        relays = self.node_on(node.machine, node.workspace_id, RELAY_KIND) is not None
        hosts = self.node_on(node.machine, node.workspace_id, HOST_KIND) is not None
        for key, s in list(self.sessions.items()):
            if s.workspace_id != node.workspace_id:
                continue
            if s.agent_machine == node.machine and not relays:
                self.sessions.pop(key, None)
                host = self.node_on(s.host_machine, s.workspace_id, HOST_KIND)
                if host is not None:
                    await self.send(host, left(s.call, s.agent, "unreachable",
                                               f"{s.agent_machine}'s node went off the stream"))
            elif s.host_machine == node.machine and not hosts:
                self.sessions.pop(key, None)
                agent_node = self.node_on(s.agent_machine, s.workspace_id, RELAY_KIND)
                if agent_node is not None:
                    await self.send(agent_node, {"t": "call_relay", "call": s.call, "agent": s.agent, "op": "leave"})

    def ended(self, call: str) -> None:
        """A call ended (from any thread): `leave` to each of its relayed agents' nodes."""
        if self.loop is None or not any(k[0] == call for k in self.sessions):
            return
        self.loop.call_soon_threadsafe(lambda: asyncio.ensure_future(self._ended(call)))

    async def _ended(self, call: str) -> None:
        for key, s in list(self.sessions.items()):
            if key[0] != call:
                continue
            self.sessions.pop(key, None)
            agent_node = self.node_on(s.agent_machine, s.workspace_id, RELAY_KIND)
            if agent_node is not None:
                await self.send(agent_node, {"t": "call_relay", "call": s.call, "agent": s.agent, "op": "leave"})
