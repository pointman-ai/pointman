"""Agents from other machines in a call (VOICE-23, docs/dev/calls.md "Agents from other machines"): an agent's live
session runs on its own machine's node while the call's node keeps every sound, and only their words travel
between the two, as `call_relay` frames (stream.proto's CallRelayFrame) through core. In this process's memory only,
as panes.Relay is: core keeps none of the words, and a session doesn't survive a reconnect on either side.

Each frame is checked before it's passed on: from a bound node of the call's workspace, for a live call, for an
agent it was asked to bring in (StartCall, InviteCall), the host's ops (join, say, interrupt, leave) only from the
call's machine's node and the agent's (joined, text, tool, turn, left) only from the agent's machine's node. A
`join` is checked against the database; the session it opens then carries the rest, so the words that follow cost
no query. Anything else is dropped, and its sender gets `left {refused}` saying why. With no node on the stream at
the other end, the sender gets `left {unreachable}`. Frames go on in the order core reads them from each stream;
the engine orders a session's notifications by their `seq`."""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass

from . import db

log = logging.getLogger(__name__)

HOST_OPS = ("join", "say", "interrupt", "leave")
AGENT_OPS = ("joined", "text", "tool", "turn", "left")
CALL_KIND = "call.start"        # a node that takes it hosts calls and runs relayed sessions (VOICE-16/23)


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

    def node_on(self, machine: str | None, workspace_id: int | None):
        """A node on the stream now that hosts calls on `machine` (bound to it, the workspace's), else None."""
        for n in list(self.streams.nodes.values()):
            if n.machine and n.machine == machine and n.bound and n.workspace_id == workspace_id \
                    and CALL_KIND in n.kinds and n.send is not None:
                return n
        return None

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
            row = conn.execute("SELECT * FROM calls WHERE id = ? AND workspace_id = ?",
                               (int(n), node.workspace_id)).fetchone()
            if row is None:
                return f"no {call} in this node's workspace", None
            if row["state"] != "live":
                return f"{call} isn't live: it's {row['state']}", None
            if node.machine != row["machine"]:
                return f"join is the call's node's, on {row['machine']}", None
            member = conn.execute("""SELECT m.id, s.machine FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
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
        """A host's frame on to the agent's node; with none on the stream, the session ends for the host."""
        target = self.node_on(session.agent_machine, session.workspace_id)
        if target is None or not await self.send(target, msg):
            self.sessions.pop((session.call, session.agent), None)
            host = self.node_on(session.host_machine, session.workspace_id)
            if host is not None:
                await self.send(host, left(session.call, session.agent, "unreachable",
                                           f"{session.agent_machine}'s node isn't on the stream"))

    async def to_host(self, session: Session, msg: dict) -> None:
        """An agent's frame on to the call's node; with none on the stream, the session ends for the agent's node."""
        target = self.node_on(session.host_machine, session.workspace_id)
        if target is None or not await self.send(target, msg):
            self.sessions.pop((session.call, session.agent), None)
            if msg.get("op") != "left":
                agent_node = self.node_on(session.agent_machine, session.workspace_id)
                if agent_node is not None:
                    await self.send(agent_node, left(session.call, session.agent, "unreachable",
                                                     f"{session.host_machine}'s node isn't on the stream"))

    # ---------------------------------------------------------------- nodes going, calls ending

    async def node_gone(self, node) -> None:
        """A node's stream went. Its sessions don't survive it: an agent's machine with no node left ends its
        relayed sessions for their hosts (`left {unreachable}`), and a host's leaves its agents' nodes (`leave`)."""
        if not node.machine:
            return
        if self.node_on(node.machine, node.workspace_id) is not None:
            return          # another node of that machine is still on the stream
        for key, s in list(self.sessions.items()):
            if s.workspace_id != node.workspace_id:
                continue
            if s.agent_machine == node.machine:
                self.sessions.pop(key, None)
                host = self.node_on(s.host_machine, s.workspace_id)
                if host is not None:
                    await self.send(host, left(s.call, s.agent, "unreachable",
                                               f"{s.agent_machine}'s node went off the stream"))
            elif s.host_machine == node.machine:
                self.sessions.pop(key, None)
                agent_node = self.node_on(s.agent_machine, s.workspace_id)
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
            agent_node = self.node_on(s.agent_machine, s.workspace_id)
            if agent_node is not None:
                await self.send(agent_node, {"t": "call_relay", "call": s.call, "agent": s.agent, "op": "leave"})
