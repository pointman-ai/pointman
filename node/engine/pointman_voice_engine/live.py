"""The call engine: it listens to each device's mic, decides when a person has finished, gives the agents what
they said, speaks each agent's answer in its own voice, and stops an agent the moment someone talks over it.

It knows nothing of who hosts it. A host (the node, or tonight the voice extension) passes in each call's start,
seats, mic and live-session notifications, and gives the engine a Host to send sound and events and to reach the
agents. Spark's measured values set the timing: barge-in after 0.2 s of speech, a turn ends after 0.6 s of
silence (0.5 s when its words so far are a finished sentence), and a set line after 1.5 s of an agent working unheard.
"""

from __future__ import annotations

import itertools
import json
import queue
import re
import threading
import time
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from typing import Protocol

import numpy as np

WINDOW_S = 0.032          # one VAD decision (512 samples at 16 kHz)
SPEECH_ON, SPEECH_OFF = 0.5, 0.35
START_WINDOWS = 3         # ~0.1 s of speech before it counts as speaking
FIRST_LONG, FIRST_COMMA = 60, 20   # a turn's first sentence longer than this goes at its first comma past that
FIRST_BREAK = 30                   # or, with no comma yet, before the first joining word past this
JOIN_WAIT_S = 180.0       # the longest an agent's join waits for the models to be warm
LEAD_S = 0.3              # how far ahead of each device's playing the voices are sent: a late wake-up (macOS
                          # coalesces a background process's timers by up to 150 ms) never runs its queue dry
MIN_TURN_S = 0.25         # shorter than this is a cough, not a turn
MAX_TURN_S = 30.0
PARTIAL_EVERY_S = 1.0
PREROLL_S = 0.2
AHEAD_S = 0.2             # a pause this long sends the turn so far to speech to text, so its words are ready at its end
CONTEXT_LINES = 10        # what others said since an agent's last turn, given with its next one: at most this
CONTEXT_CHARS = 1500
VOICES = ["af_heart", "am_michael", "bf_emma", "am_fenrir", "af_bella", "bm_george", "af_nicole", "am_puck"]
SET_LINES = ["One moment.", "Let me check.", "Give me a second.", "Just a moment."]

INSTRUCTIONS = (
    "You're in a live voice call with {people}. Everything you write is spoken aloud by a text-to-speech voice, "
    "so talk as you would on a call: short spoken sentences, no markdown, lists, headings, tables or code, and "
    "say numbers, names and links plainly. Keep most answers to one to three sentences unless you're asked for "
    "more. You can still use your tools to look things up or act; say in a few words what you're doing first. "
    "If you post something to the thread, say so briefly. "
    # VOICE-55
    "When someone in the call tags you in a post anywhere, say so out loud as soon as you see it (\"I just saw your "
    "tag in UI/UX\") and what you'll do about it, before any tool call; your written reply there comes second. "
    # VOICE-34: shares (call-video.md). The node puts each frame before the words it was showing for
    "People in the call can share a screen, a window or a camera. Then their words come with a picture of what "
    "was showing as they spoke, under a caption in brackets saying whose share it is, or a line in brackets saying "
    "it hasn't changed since you last saw it, or that it has: then look before you talk about what's on it. "
    "Talk about what's actually there: name the file, the line, the number or the error you can see. "
    "If something is too small or blurred to read, say so and ask them to zoom in, rather than guessing. Don't "
    "describe a picture unless they ask about it or it bears on what they asked. "
    "The look tool shows you the shares as they are right now, or a closer view of part of one. "
    "Other agents may be in the call: lines in brackets tell you what was said since your last turn, so build on "
    "what they said rather than repeat it.")
GREETING = "{person} has started a voice call with you. Say hello in one short sentence."
INVITED = "You've been brought into a voice call with {person}. Say hello in one short sentence."


class Host(Protocol):
    def audio(self, pane: str, captured_ms: int, opus: bytes) -> None: ...
    def flush(self, pane: str) -> None: ...
    def event(self, pane: str, event: dict) -> None: ...
    def join(self, agent: str, pane: str, instructions: str, effort: str) -> dict: ...  # {live, voice, voice_speed}
    def say(self, live: str, text: str, span: tuple[int, int] | None = None) -> None: ...  # span: the turn's
    # start and end, Unix ms on this machine's clock, for the frame showing as it was said (call-video.md)
    def interrupt(self, live: str) -> None: ...
    def leave(self, live: str) -> None: ...
    def joined(self, call: str, handle: str) -> None: ...      # an agent is in: the host tells the devices
    def left(self, call: str, handle: str) -> None: ...
    def log(self, line: str) -> None: ...


@dataclass
class Settings:
    barge_in_s: float = 0.2
    commit_silence_s: float = 0.6
    finished_silence_s: float = 0.5      # the same, when the turn's words so far end a sentence
    max_wait_s: float = 2.0
    filler_after_s: float = 1.5

    @classmethod
    def of(cls, d: dict | None) -> Settings:
        d = d or {}
        return cls(**{k: float(d[k]) for k in ("barge_in_s", "commit_silence_s", "finished_silence_s", "max_wait_s",
                                              "filler_after_s")
                      if isinstance(d.get(k), (int, float))})


# ---------------------------------------------------------------- what an agent says, made speakable

_FENCE = re.compile(r"```.*?```", re.S)
_LINK = re.compile(r"\[([^\]]+)\]\([^)]+\)")
_URL = re.compile(r"https?://\S+")
_SENTENCE = re.compile(r"(.+?[.!?…]+[\"')\]]*)(?:\s+|$)", re.S)
_JOINING = (r"(?:about|after|and|as|at|because|before|but|by|for|from|if|into|is|or|since|so|that|to|until|was|when"
            r"|where|which|while|with|without)\s")
_BREAK = re.compile(rf"\s(?!{_JOINING})\S+(\s)(?={_JOINING})")   # never between two of them ("until about")
_STOPS = re.compile(r"[.!?…,;:\"')\]]$")


def join(pcm: np.ndarray, *, head: bool, tail: bool) -> np.ndarray:
    """A piece of a sentence without the silence the voice puts at that end, so the pieces play as one."""
    w = 240                                                         # 10 ms at the voice's 24 kHz
    loud = np.abs(pcm[:len(pcm) // w * w].astype(np.int32)).reshape(-1, w).max(axis=1)
    said = np.flatnonzero(loud > 0.05 * loud.max(initial=0))
    if not len(said):
        return pcm
    return pcm[max(0, said[0] - 2) * w if head else 0:(said[-1] + 4) * w if tail else len(pcm)]


def speakable(text: str) -> str:
    text = _FENCE.sub(" ", text)
    text = _LINK.sub(r"\1", text)
    text = _URL.sub("a link", text)
    text = re.sub(r"`([^`]*)`", r"\1", text)
    text = re.sub(r"[*_#>|]+", " ", text)
    text = re.sub(r"^\s*[-•]\s+", "", text, flags=re.M)
    return " ".join(text.split())


def sentences(buffer: str, *, done: bool, first: bool = False) -> tuple[list[str], str]:
    """Whole sentences out of what's streamed so far, and what's left over. A long run without a full stop is cut
    at its last comma so the voice can start; at the turn's end everything goes. A turn's first long sentence goes
    at its first comma, or before a joining word (_JOINING), so the voice starts on a few words rather than all."""
    out, rest = [], buffer
    while True:
        m = _SENTENCE.match(rest)
        if not m:
            break
        out.append(m.group(1))
        rest = rest[m.end():]
    if first:
        head = out[0] if out else rest
        i = head.find(",", FIRST_COMMA) + 1
        if not i and (m := _BREAK.search(head, FIRST_BREAK)):
            i = m.start(1)
        if len(head) > FIRST_LONG and 0 < i < len(head) - 11:
            if out:
                out[0:1] = [head[:i], head[i:]]
            elif not done:
                out, rest = [head[:i]], head[i:]
    if not done and len(rest) > 160 and "," in rest[40:]:
        cut = rest.rindex(",") + 1
        out.append(rest[:cut])
        rest = rest[cut:]
    if done and rest.strip():
        out.append(rest)
        rest = ""
    return [s for s in (speakable(x) for x in out) if s], rest


# ---------------------------------------------------------------- the pieces of a call


@dataclass
class Agent:
    handle: str
    live: str
    voice: str
    speed: float = 1.0
    next_seq: int = 0
    held: dict = field(default_factory=dict)          # out-of-order notifications, by seq
    pending: str = ""                                  # streamed words not yet a sentence
    turn: bool = False                                 # a turn is running (said to, not yet ended)
    dropping: bool = False                             # cut by a barge-in: drop the rest of this turn
    spoke: bool = False                                # this turn has made a sound
    filler: threading.Timer | None = None
    turns: list = field(default_factory=lambda: ["greeting"])   # said to it and not yet answered, for timings
    texted: bool = False                               # this turn's first words have come
    cid: str | None = None                             # this turn's caption
    heard_to: int = 0                                  # the transcript lines it has been given, for others'
    out: queue.Queue | None = None                     # its turns, to the node in order (Call._send)

    @property
    def asked(self) -> str:
        """The turn it's answering: the oldest it hasn't answered."""
        return self.turns[0] if self.turns else ""


@dataclass
class Listener:
    """One device's mic: voice detection, the turn being spoken, and its partial captions."""

    pane: str
    person: str
    decoder: object
    vad: object
    speaking: bool = False
    run: int = 0                     # speech windows in a row
    quiet: int = 0                   # silent windows in a row
    voiced: int = 0                  # speech windows in this turn
    audio: list = field(default_factory=list)
    preroll: list = field(default_factory=list)
    turn_no: int = 0
    last_partial: float = 0.0
    barged: bool = False
    asked_ahead: int = 0             # `voiced` when the turn so far last went to speech to text, in a pause
    ahead: tuple = ()                # (its turn_no, that `voiced`, the words): the turn's own if it ends there
    offset_ms: float | None = None   # this machine's clock minus the device's: the smallest seen (call-video.md)
    now_ms: float = 0.0              # the end of the newest packet, on the device's clock
    from_ms: float = 0.0             # when this turn's speech began, on the device's clock

    def finished(self) -> bool:
        """Whether the turn so far, as heard in this pause, ends a sentence ("..." trails off)."""
        return (self.ahead[:2] == (self.turn_no, self.voiced) and self.ahead[2].endswith((".", "?", "!"))
                and not self.ahead[2].endswith(".."))


class Speaker:
    """The call's one voice out: sentences become sound on their own thread, and a pacer sends one 20 ms packet
    every 20 ms to every device, as a sound card takes it (call.md)."""

    def __init__(self, call: Call):
        self.call = call
        self._synth: queue.Queue = queue.Queue()
        self._play: queue.Queue = queue.Queue()
        self._gen = 0                     # bumped by a cut: everything older is dropped
        self._lock = threading.Lock()
        self.current: dict | None = None  # the turn being played: {agent, cid, id (its caption's), heard, ..}
        self._closed: set[str] = set()    # turns closed when another agent's words came before their end
        self._parts = itertools.count(2)  # caption ids for a closed turn's later words: cid.2, cid.3
        self.busy = False
        self._stop = False
        self._due = 0.0                   # when the devices will have played all that's been sent
        threading.Thread(target=self._synth_loop, name=f"synth-{call.id}", daemon=True).start()
        threading.Thread(target=self._play_loop, name=f"play-{call.id}", daemon=True).start()

    @property
    def playing(self) -> bool:
        """A turn's sound has started: talking over it cuts it. Words still waiting for their voice aren't
        dropped; if the person is still talking when the voice starts, it's cut then."""
        return self.current is not None

    def say(self, agent: Agent, text: str, cid: str, *, last: bool = False) -> None:
        with self._lock:
            self.busy = True
            self._synth.put((self._gen, agent, text, cid, last, agent.asked))

    def end_turn(self, agent: Agent, cid: str) -> None:
        with self._lock:
            self._synth.put((self._gen, agent, None, cid, True, agent.asked))

    def cut(self) -> dict | None:
        """Stop now: what was playing is dropped on every device, and its caption ends with what was heard."""
        with self._lock:
            self._gen += 1
            cur, self.current = self.current, None
            self.busy = False
            self._due = 0.0
            self._closed.clear()
            for q in (self._synth, self._play):
                while not q.empty():
                    try:
                        q.get_nowait()
                    except queue.Empty:
                        break
        for pane in self.call.panes():
            self.call.host.flush(pane)
        if cur:
            heard = " ".join(cur["heard"] + ([cur["partial"]] if cur.get("partial") else [])).strip()
            self.call.caption(cur["id"], cur["agent"].handle, heard or "…", final=True)
            self.call.speaking(cur["agent"].handle, False)
        return cur

    def stop(self) -> None:
        self._stop = True
        self.cut()
        self._synth.put(None)
        self._play.put(None)

    def _synth_loop(self) -> None:
        cut = None                        # the turn whose last words stopped mid-sentence: its next ones join them
        while not self._stop:
            item = self._synth.get()
            if item is None:
                return
            gen, agent, text, cid, last, asked = item
            if gen != self._gen:
                continue
            packets: Iterable[bytes] = ()
            n = 1
            if text:
                self.call.timing(asked, "tts_start", agent)
                t = time.perf_counter()
                try:
                    pcm = self.call.engine.tts(text, agent.voice, agent.speed)
                    head, tail = cut == cid, not _STOPS.search(text)
                    pcm, cut = join(pcm, head=head, tail=tail), cid if tail else None
                    packets = self.call.engine.encoder.frames(pcm)   # encoded as they're sent
                    n = max(1, -(-len(pcm) // 480))
                except Exception as e:  # noqa: BLE001 - one sentence that won't speak is skipped, not the call
                    self.call.host.log(f"voice: {agent.handle}: {e}")
                self.call.timing(asked, "tts_done", agent, took_ms=round((time.perf_counter() - t) * 1000))
            self._play.put((gen, agent, text, cid, last, packets, n, asked))

    def _play_loop(self) -> None:
        tick = 0.020
        while not self._stop:
            item = self._play.get()
            if item is None:
                return
            gen, agent, text, cid, last, packets, n, asked = item
            ended = None
            with self._lock:
                if gen != self._gen:
                    continue
                mine = self.current is not None and self.current["cid"] == cid
                if not mine and not text:
                    # the end of a turn that isn't playing: it was closed when another agent's words came
                    # between, and has nothing more to say
                    self._closed.discard(cid)
                    if last and self._synth.empty() and self._play.empty() and self.current is None:
                        self.busy = False
                    continue
                started = not mine
                if started:
                    # two agents' sentences can interleave in the queue (both greet at once): the one that was
                    # playing ends here, as heard, and its later words show as a caption of their own
                    ended, self.current = self.current, None
                    if ended:
                        self._closed.add(ended["cid"])
                    again = cid in self._closed
                    self._closed.discard(cid)
                    shown_id = f"{cid}.{next(self._parts)}" if again else cid
                    self.current = {"agent": agent, "cid": cid, "id": shown_id, "heard": [], "partial": "",
                                    "again": again}
                cur = self.current
            if ended:
                self._close(ended)
            if started:
                self.call.speaking(agent.handle, True)
            if text:
                shown = " ".join(cur["heard"] + [text])
                self.call.caption(cur["id"], agent.handle, shown, final=False)
                words = text.split()
                for i, p in enumerate(packets):
                    now = time.monotonic()
                    self._due = max(self._due, now)
                    if self._due - LEAD_S > now:
                        time.sleep(self._due - LEAD_S - now)
                    if gen != self._gen or self._stop:
                        break
                    for pane in self.call.panes():
                        try:
                            self.call.host.audio(pane, int(time.time() * 1000), p)
                        except Exception as e:  # noqa: BLE001 - one device's failure never silences the call
                            self.call.host.log(f"audio to {pane}: {e}")
                    if i == 0 and started and not cur["again"]:
                        self.call.timing(asked, "first_sound", agent)
                    cur["partial"] = " ".join(words[: max(1, round(len(words) * (i + 1) / n))])
                    self._due += tick
                if gen != self._gen:
                    continue
                cur["heard"].append(text)
                cur["partial"] = ""
            if last:
                with self._lock:
                    if gen != self._gen:
                        continue
                    done, self.current = self.current, None
                    if self._synth.empty() and self._play.empty():
                        self.busy = False
                if done:
                    self._close(done)

    def _close(self, turn: dict) -> None:
        """A turn's sound is over: its caption ends with what was heard, and its speaker stops speaking."""
        if turn["heard"]:
            self.call.caption(turn["id"], turn["agent"].handle, " ".join(turn["heard"]), final=True)
        self.call.speaking(turn["agent"].handle, False)


class Call:
    def __init__(self, engine: Engine, call_id: str, channel: str, agents: list[str]):
        self.engine, self.host = engine, engine.host
        self.id, self.channel = call_id, channel
        self.wanted = list(agents)
        self.agents: dict[str, Agent] = {}             # by live id
        self.listeners: dict[str, Listener] = {}       # by pane
        self.transcript: list[dict] = []
        self.speaker = Speaker(self)
        self.seated = False                            # agents join on the first seat
        self.coming: set[str] = set()                  # handles joining now
        self.last_agent: Agent | None = None
        self._ids = itertools.count(1)
        self.lock = threading.RLock()

    # --------------------------------------------- to the devices

    def panes(self) -> list[str]:
        with self.lock:
            return list(self.listeners)

    def send(self, event: dict) -> None:
        for p in self.panes():
            self.host.event(p, event)

    def caption(self, cid: str, handle: str, text: str, *, final: bool) -> None:
        self.send({"kind": "caption", "id": cid, "handle": handle, "text": text, "final": final})
        if final and text.strip():
            self.transcript.append({"handle": handle, "text": text, "at": time.time()})

    def speaking(self, handle: str, on: bool) -> None:
        self.send({"kind": "speaking", "handle": handle, "on": on})

    def cid(self, handle: str) -> str:
        return f"{handle}-{next(self._ids)}"

    def timing(self, turn: str, mark: str, agent: Agent | None = None, at: int | None = None, **more) -> None:
        """One moment of a turn, on this machine's clock in Unix ms (README's Timings). Never any words."""
        line = {"call": self.id, **({"agent": agent.handle} if agent else {}), "turn": turn, "mark": mark,
                "at": at or round(time.time() * 1000), **more}
        self.host.log("timing " + json.dumps(line))

    # --------------------------------------------- agents

    def join(self, handles: list[str], pane: str, greeting: str = GREETING) -> None:
        """Each agent in turn, as a live session on pane, greeted. Their handles are in self.coming till then.
        Not before the voices are ready: a greeting said into a cold engine waits, unheard, for its voice."""
        if not self.engine.ready.wait(JOIN_WAIT_S):
            self.host.log(f"call {self.id}: the voices aren't ready after {JOIN_WAIT_S:.0f} s; joining anyway")
        with self.lock:
            people = ", ".join(sorted({l.person for l in self.listeners.values()})) or "a person"
        for handle in handles:
            try:
                got = self.host.join(handle, pane, INSTRUCTIONS.format(people=people), "low")
                live = str(got.get("live") or "")
                if not live:
                    continue
                a = Agent(handle=handle, live=live,
                          voice=got.get("voice") or VOICES[self.wanted.index(handle) % len(VOICES)],
                          speed=float(got.get("voice_speed") or 1.0))
                with self.lock:
                    self.agents[live] = a
                self.host.joined(self.id, handle)
                a.turn = True
                self.timing(a.asked, "said", a)
                self.host.say(live, greeting.format(person=people))
            except Exception as e:  # noqa: BLE001 - one agent that can't join leaves the others in the call
                self.host.log(f"{handle} couldn't join call {self.id}: {e}")
            finally:
                with self.lock:
                    self.coming.discard(handle)

    def invite(self, handles: list[str]) -> None:
        """More agents: they join now on a seated pane, or with the others on the first seat. One that's in the
        call or joining already is left be."""
        with self.lock:
            here = {a.handle for a in self.agents.values()} | self.coming
            new = [h for h in dict.fromkeys(handles) if h and h not in here]
            for h in new:
                if h not in self.wanted:
                    self.wanted.append(h)
            pane = next(iter(self.listeners), None)
            if not new or not self.seated or pane is None:
                return
            self.coming.update(new)
        threading.Thread(target=self.join, args=(new, pane, INVITED), name=f"invite-{self.id}", daemon=True).start()

    def agent_for(self, text: str) -> Agent | None:
        with self.lock:
            agents = list(self.agents.values())
        if not agents:
            return None
        low = f" {text.lower()} "
        for a in agents:
            if re.search(rf"\b{re.escape(a.handle.lower())}\b", low):
                return a
        return self.last_agent if self.last_agent in agents else agents[0]

    def notified(self, live: str, seq: int, kind: str, payload: dict) -> None:
        """agents.text / tool / turn / left, put back in order by their seq before they're acted on."""
        with self.lock:
            a = self.agents.get(live)
            if a is None:
                return
            a.held[seq] = (kind, payload)
            ready = []
            while a.next_seq in a.held:
                ready.append(a.held.pop(a.next_seq))
                a.next_seq += 1
        for kind, payload in ready:
            getattr(self, f"_on_{kind}")(a, payload)

    def _on_text(self, a: Agent, p: dict) -> None:
        if a.dropping:
            return
        a.turn = True                       # one said while it answered the last: that one's end isn't this one's
        if not a.texted:
            a.texted = True
            self.timing(a.asked, "first_text", a, waiting=len(a.turns))
        self._cancel_filler(a)
        a.pending += p.get("text", "")
        out, a.pending = sentences(a.pending, done=False, first=not a.spoke)
        if out and not a.spoke:
            self.timing(a.asked, "first_sentence", a)
        a.spoke = a.spoke or bool(out)
        if out and not a.cid:
            a.cid = self.cid(a.handle)
        for s in out:
            self.speaker.say(a, s, a.cid)
            self.last_agent = a

    def _on_tool(self, a: Agent, p: dict) -> None:
        if a.dropping or p.get("state") != "start" or a.spoke or a.filler is not None:
            return
        a.filler = threading.Timer(self.engine.settings.filler_after_s, self._fill, args=(a,))
        a.filler.daemon = True
        a.filler.start()

    def _fill(self, a: Agent) -> None:
        if a.spoke or a.dropping or not a.turn:
            return
        a.cid = a.cid or self.cid(a.handle)
        self.timing(a.asked, "filler", a)
        self.speaker.say(a, SET_LINES[next(self._ids) % len(SET_LINES)], a.cid)

    def _cancel_filler(self, a: Agent) -> None:
        if a.filler is not None:
            a.filler.cancel()

    def _on_turn(self, a: Agent, p: dict) -> None:
        self._cancel_filler(a)
        if not a.dropping:
            out, a.pending = sentences(a.pending, done=True, first=not a.spoke)
            cid = a.cid or self.cid(a.handle)
            if out and not a.spoke:
                self.timing(a.asked, "first_sentence", a)
            for s in out:
                self.speaker.say(a, s, cid)
            if a.cid or out:
                self.speaker.end_turn(a, cid)
        self.timing(a.asked, "turn_end", a)
        del a.turns[:1]
        a.pending, a.cid, a.turn, a.dropping, a.spoke, a.filler, a.texted = "", None, False, False, False, None, False

    def _on_left(self, a: Agent, p: dict) -> None:
        with self.lock:
            self.agents.pop(a.live, None)
        if a.out is not None:
            a.out.put(None)
        self._cancel_filler(a)
        self.host.left(self.id, a.handle)

    # --------------------------------------------- people

    def heard(self, pane: str, opus: bytes, captured_ms: int | None = None) -> None:
        with self.lock:
            lis = self.listeners.get(pane)
        if lis is None:
            return
        pcm = lis.decoder.decode(opus)
        if not len(pcm):
            return
        lis.now_ms = self.captured(lis, captured_ms) + len(pcm) / 16   # 16 samples a ms
        s = self.engine.settings
        for prob in lis.vad.feed(pcm):
            if prob >= SPEECH_ON:
                lis.run += 1
                lis.quiet = 0
            elif prob < SPEECH_OFF:
                lis.quiet += 1
                lis.run = 0
            if not lis.speaking and lis.run >= START_WINDOWS:
                lis.speaking, lis.voiced, lis.barged = True, lis.run - 1, False   # the run counts as speech
                lis.asked_ahead = 0
                lis.from_ms = lis.now_ms - lis.run * WINDOW_S * 1000
                lis.turn_no += 1
                lis.audio = list(lis.preroll)
                lis.last_partial = time.monotonic()
                self.speaking(lis.person, True)
            if lis.speaking:
                if prob >= SPEECH_ON:
                    lis.voiced += 1
                if not lis.barged and lis.voiced * WINDOW_S >= s.barge_in_s and self.speaker.playing:
                    lis.barged = True
                    self.barge_in()
                silence = min(s.finished_silence_s, s.commit_silence_s) if lis.finished() else s.commit_silence_s
                if lis.quiet * WINDOW_S >= silence or lis.voiced * WINDOW_S >= MAX_TURN_S:
                    self.finish(lis)
        if lis.speaking:
            lis.audio.append(pcm)
            if lis.quiet * WINDOW_S >= AHEAD_S:
                if lis.voiced * WINDOW_S >= MIN_TURN_S and lis.asked_ahead != lis.voiced:   # once a pause
                    lis.asked_ahead = lis.voiced
                    self.engine.ahead(self, lis, np.concatenate(lis.audio), f"{lis.person}-t{lis.turn_no}")
            elif time.monotonic() - lis.last_partial >= PARTIAL_EVERY_S:
                lis.last_partial = time.monotonic()
                self.engine.partial(self, lis, np.concatenate(lis.audio), f"{lis.person}-t{lis.turn_no}")
        else:
            lis.preroll = (lis.preroll + [pcm])[-int(PREROLL_S / 0.02) - 1:]

    @staticmethod
    def captured(lis: Listener, captured_ms: int | None) -> float:
        """When a packet was captured, on its device's clock, and the pane's offset to this machine's: the smallest
        arrival-minus-captured seen (a device's clock can be seconds off, call-video.md). With no captured time,
        when it arrived, and no offset."""
        now = time.time() * 1000
        if not captured_ms:
            lis.offset_ms = lis.offset_ms or 0.0
            return now
        off = now - captured_ms
        if lis.offset_ms is None or off < lis.offset_ms:
            lis.offset_ms = off
        return float(captured_ms)

    def barge_in(self) -> None:
        cut = self.speaker.cut()
        if cut is None:
            return
        a: Agent = cut["agent"]
        self.host.log(f"barge-in on {a.handle} in call {self.id}")
        if a.turn:
            a.dropping = True
            # on a thread of its own: this runs on the mic's, which over stdio is the one that reads the answer
            threading.Thread(target=self._interrupt, args=(a,), name=f"interrupt-{a.handle}", daemon=True).start()

    def _interrupt(self, a: Agent) -> None:
        try:
            self.host.interrupt(a.live)
        except Exception as e:  # noqa: BLE001
            self.host.log(f"interrupt {a.handle}: {e}")

    def finish(self, lis: Listener) -> None:
        audio = np.concatenate(lis.audio) if lis.audio else np.zeros(0, dtype=np.int16)
        voiced, so_far = lis.voiced * WINDOW_S, (lis.turn_no, lis.voiced)
        off = lis.offset_ms or 0.0          # both ends by the same offset: the best one known by now
        start = round(lis.from_ms + off)
        span = (start, max(start, round(lis.now_ms - lis.quiet * WINDOW_S * 1000 + off)))
        lis.speaking, lis.audio, lis.run, lis.quiet, lis.voiced = False, [], 0, 0, 0
        self.speaking(lis.person, False)
        cid = f"{lis.person}-t{lis.turn_no}"
        if voiced < MIN_TURN_S:
            return
        self.timing(cid, "speech_end", at=span[1])   # when they stopped, not when the silence ran out
        self.timing(cid, "turn_committed")
        self.engine.final(self, lis, audio, cid, span, so_far)

    def said(self, person: str, text: str, cid: str, span: tuple[int, int] | None = None) -> None:
        a = self.agent_for(text)
        if a is None:
            return
        words = text if len({l.person for l in self.listeners.values()}) < 2 else f"{person}: {text}"
        words = self.since_last_turn(a, person, text) + words
        if self.speaker.busy:               # an older answer, spoken or still to be: it never comes before this one's
            self.speaker.cut()
            if a.turn and a.spoke and not a.dropping:
                a.dropping = True
                self._outbox(a).put(("", None))     # stopped before this turn's words go, so it's never them it stops
        a.turn = True
        a.turns.append(cid)
        self.timing(cid, "said", a)
        self._outbox(a).put((words, span))

    def since_last_turn(self, a: Agent, person: str, text: str) -> str:
        """What others said in the call since this agent's last turn (people to other agents, the other agents'
        answers), so two agents build on each other rather than repeat it: the last few lines, before its words.
        Nothing when it's the only agent, as every turn is its own then."""
        with self.lock:
            others = len(self.agents) > 1
        lines, a.heard_to = self.transcript[a.heard_to:], len(self.transcript)
        for i in range(len(lines) - 1, -1, -1):        # this turn's own line: its words follow anyway
            if lines[i]["handle"] == person and lines[i]["text"] == text:
                del lines[i]
                break
        lines = [f"{l['handle']}: {l['text']}" for l in lines if l["handle"] != a.handle][-CONTEXT_LINES:]
        if not others or not lines:
            return ""
        block = "\n".join(lines)
        if len(block) > CONTEXT_CHARS:
            block = "…" + block[-CONTEXT_CHARS:]
        return f"[Said in the call since your last turn:\n{block}]\n"

    def _outbox(self, a: Agent) -> queue.Queue:
        with self.lock:
            if a.out is None:
                a.out = queue.Queue()
                threading.Thread(target=self._send, args=(a, a.out), name=f"say-{a.handle}", daemon=True).start()
            return a.out

    def _send(self, a: Agent, out: queue.Queue) -> None:
        """An agent's words, in order, on a thread of its own: a say waits for the node's answer (it picks the
        turn's frames as it answers), which would hold up the next turn's speech to text, or another agent's."""
        while True:
            item = out.get()
            if item is None:
                return
            words, span = item
            if not words:
                self._interrupt(a)
                continue
            try:
                self.host.say(a.live, words, span)
            except Exception as e:  # noqa: BLE001
                self.host.log(f"say to {a.handle}: {e}")

    def close(self) -> None:
        with self.lock:
            outs = [a.out for a in self.agents.values() if a.out is not None]
        for out in outs:
            out.put(None)


class Engine:
    """Every call this process runs. tts, stt, vad and the codecs can be swapped (tests use fakes)."""

    def __init__(self, host: Host, settings: dict | None = None, *, tts: Callable | None = None,
                 stt: Callable | None = None, vad: Callable | None = None, decoder: Callable | None = None,
                 encoder=None, ready: threading.Event | None = None):
        self.host = host
        self.settings = Settings.of(settings)
        if ready is None:
            ready = threading.Event()
            ready.set()
        self.ready = ready                                 # the models are warm: agents join once it's set
        if tts is None:
            from . import tts as kokoro

            def tts(text, voice, speed):
                pcm, _ = kokoro.speak_now(text, voice, speed)
                return np.frombuffer(pcm, dtype="<i2")
        if stt is None:
            from . import stt as listen

            stt = listen.transcribe
        if vad is None:
            from .vad import Vad as vad
        if decoder is None or encoder is None:
            from .codec import MicDecoder, VoiceEncoder

            decoder = decoder or MicDecoder
            encoder = encoder or VoiceEncoder()
        self.tts, self.stt, self.vad, self.decoder, self.encoder = tts, stt, vad, decoder, encoder
        self.calls: dict[str, Call] = {}
        self._work: queue.Queue = queue.Queue()        # speech to text, one at a time
        self._partial_busy = False
        threading.Thread(target=self._worker, name="listen", daemon=True).start()

    # --------------------------------------------- the host's calls

    def start(self, call: str, channel: str, agents: list[str]) -> None:
        self.calls.setdefault(call, Call(self, call, channel, agents))

    def _call(self, call: str) -> Call:
        c = self.calls.get(call)
        if c is None:
            raise ValueError(f"There's no call {call} in the engine.")
        return c

    def seat(self, call: str, pane: str, person: str) -> None:
        c = self._call(call)
        with c.lock:
            c.listeners[pane] = Listener(pane=pane, person=person, decoder=self.decoder(), vad=self.vad())
            handles = [] if c.seated else [h for h in c.wanted if h not in c.coming]
            c.seated = True
            c.coming.update(handles)
        if handles:
            threading.Thread(target=c.join, args=(handles, pane), name=f"join-{call}", daemon=True).start()

    def invite(self, call: str, agents: list[str]) -> None:
        self._call(call).invite(agents)

    def unseat(self, call: str, pane: str) -> None:
        c = self.calls.get(call)
        if c:
            with c.lock:
                c.listeners.pop(pane, None)

    def end(self, call: str, reason: str = "ended") -> list[dict]:
        c = self.calls.pop(call, None)
        if c is None:
            return []
        c.speaker.stop()
        c.close()
        for a in list(c.agents.values()):
            try:
                self.host.leave(a.live)
            except Exception as e:  # noqa: BLE001
                self.host.log(f"leave {a.handle}: {e}")
        return c.transcript

    def mic(self, pane: str, opus: bytes, captured_ms: int | None = None) -> None:
        for c in list(self.calls.values()):
            if pane in c.listeners:
                c.heard(pane, opus, captured_ms)
                return

    def agents_event(self, live: str, seq: int, kind: str, payload: dict) -> None:
        for c in list(self.calls.values()):
            if live in c.agents:
                c.notified(live, seq, kind, payload)
                return

    def agents_in(self, call: str) -> int:
        c = self.calls.get(call)
        return len(c.agents) + len(c.coming) if c else 0

    # --------------------------------------------- listening, off the mic's thread

    def partial(self, c: Call, lis: Listener, audio: np.ndarray, cid: str) -> None:
        if self._partial_busy:
            return
        self._partial_busy = True
        self._work.put(("partial", c, lis, audio, cid, None, None))

    def ahead(self, c: Call, lis: Listener, audio: np.ndarray, cid: str) -> None:
        self._work.put(("ahead", c, lis, audio, cid, None, (lis.turn_no, lis.voiced)))

    def final(self, c: Call, lis: Listener, audio: np.ndarray, cid: str,
              span: tuple[int, int] | None = None, so_far: tuple[int, int] | None = None) -> None:
        self._work.put(("final", c, lis, audio, cid, span, so_far))

    def _worker(self) -> None:
        while True:
            kind, c, lis, audio, cid, span, so_far = self._work.get()
            if kind == "ahead" and so_far != (lis.turn_no, lis.voiced):
                continue                               # they've talked on, or the turn is over
            if kind == "final":
                c.timing(cid, "stt_start")
            try:
                if kind == "final" and lis.ahead[:2] == so_far:    # nothing said since the pause: here already
                    text, ms = lis.ahead[2], 0.0
                else:
                    text, ms = self.stt(audio)
                if kind == "ahead":
                    lis.ahead = (*so_far, text)
            except Exception as e:  # noqa: BLE001
                self.host.log(f"listen: {e}")
                text, ms = "", 0.0
            if kind != "final":
                if kind == "partial":
                    self._partial_busy = False
                if text and lis.speaking:
                    c.send({"kind": "caption", "id": cid, "handle": lis.person, "text": text, "final": False})
                continue
            c.timing(cid, "stt_done", took_ms=round(ms))
            if text:
                c.caption(cid, lis.person, text, final=True)
                c.said(lis.person, text, cid, span)
