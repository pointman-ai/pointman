"""The call engine with stand-ins for the models and codecs, so turns, voices and barge-in run in seconds.

A mic packet is 20 ms: b"S" is speech, b"." silence. Speech to text answers what the test says was spoken.
Each 480 samples of an agent's voice is one packet down.
"""

import json
import threading
import time
import unittest

import numpy as np

from pointman_voice_engine.live import Engine, join, sentences, speakable


class FakeHost:
    def __init__(self):
        self.lock = threading.Lock()
        self.audio_n, self.flushes, self.events, self.said, self.interrupts, self.left_ = {}, [], [], [], [], []
        self.joined_ = []
        self.lines = []
        self.spans = []

    def audio(self, pane, ms, opus):
        with self.lock:
            self.audio_n[pane] = self.audio_n.get(pane, 0) + 1

    def flush(self, pane):
        self.flushes.append(pane)

    def event(self, pane, event):
        with self.lock:
            self.events.append((pane, event))

    def join(self, agent, pane, instructions, effort):
        assert "voice call" in instructions and effort == "low"
        return {"live": f"run_{agent}", "voice": None, "voice_speed": 1.0}

    def say(self, live, text, span=None):
        self.said.append((live, text))
        self.spans.append(span)

    def interrupt(self, live):
        self.interrupts.append(live)

    def leave(self, live):
        self.left_.append(live)

    def joined(self, call, handle):
        self.joined_.append(handle)

    def left(self, call, handle):
        pass

    def log(self, line):
        self.lines.append(line)

    def kinds(self, kind):
        with self.lock:
            return [e for _, e in self.events if e["kind"] == kind]


class Decoder:
    def decode(self, packet):
        return np.full(320, 8000 if packet == b"S" else 0, dtype=np.int16)


class Vad:
    def __init__(self):
        self.left = np.zeros(0, dtype=np.int16)

    def feed(self, pcm):
        x = np.concatenate([self.left, pcm])
        n = len(x) // 512 * 512
        out = [1.0 if np.abs(x[i:i + 512]).mean() > 1000 else 0.0 for i in range(0, n, 512)]
        self.left = x[n:]
        return out


class Encoder:
    def frames(self, pcm):
        return [b"v"] * max(1, len(pcm) // 480)


def wait(test, timeout=5.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if test():
            return True
        time.sleep(0.01)
    return False


class EngineTests(unittest.TestCase):
    def setUp(self):
        self.host = FakeHost()
        self.spoken = "research what's on the board today"
        self.engine = Engine(self.host, {"filler_after_s": 0.2},
                             tts=lambda text, voice, speed: np.zeros(480 * 5 * len(text.split()), dtype=np.int16),
                             stt=lambda audio: (self.spoken, 12.0), vad=Vad, decoder=Decoder, encoder=Encoder())
        self.engine.start("call-1", "ch_1", ["research"])
        self.engine.seat("call-1", "pane_1", "james")
        self.assertTrue(wait(lambda: self.host.said))

    def talk(self, seconds, packet=b"S"):
        for _ in range(int(seconds / 0.02)):
            self.engine.mic("pane_1", packet)

    def agent(self, *pieces, turn=True, start=0):
        seq = start
        for p in pieces:
            self.engine.agents_event("run_research", seq, "text", {"text": p})
            seq += 1
        if turn:
            self.engine.agents_event("run_research", seq, "turn", {"text": "", "interrupted": False})
            seq += 1
        return seq

    def test_an_agent_joins_on_the_first_seat_and_is_greeted(self):
        self.assertEqual(self.host.joined_, ["research"])
        live, text = self.host.said[0]
        self.assertEqual(live, "run_research")
        self.assertIn("james has started a voice call", text)

    def test_a_turn_ends_after_the_silence_and_goes_to_the_agent(self):
        seq = self.agent("Hi James.")             # the greeting's answer
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.assertEqual(self.host.said[1], ("run_research", self.spoken))
        finals = [e for e in self.host.kinds("caption") if e["handle"] == "james" and e["final"]]
        self.assertEqual(finals[-1]["text"], self.spoken)
        self.assertIn({"kind": "speaking", "handle": "james", "on": True}, self.host.kinds("speaking"))
        self.assertTrue(any('"mark": "said"' in l for l in self.host.lines))
        del seq

    def test_a_turns_every_moment_is_logged_in_order_without_its_words(self):
        def marks(turn):
            got = [json.loads(l.removeprefix("timing ")) for l in list(self.host.lines) if l.startswith("timing ")]
            return [r for r in got if r["turn"] == turn]
        seq = self.agent("Hi James.")
        self.assertTrue(wait(lambda: "first_sound" in [r["mark"] for r in marks("greeting")]))
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.agent("Three things are open.", start=seq)
        want = ["speech_end", "turn_committed", "stt_start", "stt_done", "said", "first_text", "first_sentence",
                "tts_start", "tts_done", "first_sound"]
        self.assertTrue(wait(lambda: set(want) <= {r["mark"] for r in marks("james-t1")}))
        at = {r["mark"]: r["at"] for r in marks("james-t1")}
        self.assertEqual([at[m] for m in want], sorted(at[m] for m in want))
        self.assertIn("turn_end", at)
        lines = " ".join(l for l in self.host.lines if l.startswith("timing "))
        self.assertNotIn(self.spoken, lines)
        self.assertNotIn("Three things", lines)

    def test_words_said_while_it_answers_are_timed_as_their_own_turn(self):
        call = self.engine.calls["call-1"]
        a = call.agents["run_research"]
        self.agent("Hi.", turn=False)
        call.said("james", "and another thing", "james-t7")
        self.assertEqual(a.asked, "greeting")
        self.engine.agents_event("run_research", 1, "turn", {"text": "", "interrupted": False})
        self.assertEqual(a.asked, "james-t7")

    def test_a_turns_words_are_ready_when_its_silence_ends(self):
        heard = []
        self.engine.stt = lambda audio: (heard.append(len(audio)) or self.spoken, 12.0)
        self.talk(0.8)
        self.talk(0.3, b".")
        self.assertTrue(wait(lambda: self.engine.calls["call-1"].listeners["pane_1"].ahead))
        self.assertEqual(len(self.host.said), 1)       # only the greeting: the turn isn't over
        self.talk(0.4, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.assertEqual(self.host.said[1][1], self.spoken)
        self.assertEqual(len(heard), 1)

    def test_talking_on_after_a_pause_is_one_turn_heard_whole(self):
        heard = []
        self.engine.stt = lambda audio: (heard.append(len(audio)) or f"heard {len(heard)}", 12.0)
        self.talk(0.8)
        self.talk(0.4, b".")
        self.assertTrue(wait(lambda: heard))
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.assertEqual(self.host.said[1][1], f"heard {len(heard)}")
        self.assertGreater(heard[-1], 16000 * 2)       # both halves and the pause between

    def test_a_finished_sentence_ends_a_turn_sooner(self):
        lis = self.engine.calls["call-1"].listeners["pane_1"]
        for words, turns in (("so what I want is", 1), ("and then...", 1), ("Is it done?", 2)):
            self.engine.stt = lambda audio, words=words: (words, 12.0)
            self.talk(0.8)
            self.talk(0.4, b".")
            self.assertTrue(wait(lambda: lis.ahead[2:] == (words,)))
            self.talk(0.15, b".")           # 0.55 s of quiet
            time.sleep(0.1)
            self.assertEqual(len(self.host.said), turns, words)

    def test_an_agent_invited_into_a_seated_call_joins_now_and_is_greeted(self):
        self.engine.invite("call-1", ["research", "design"])
        self.assertTrue(wait(lambda: self.host.joined_ == ["research", "design"]))
        live, text = self.host.said[-1]
        self.assertEqual(live, "run_design")
        self.assertIn("brought into a voice call with james", text)
        self.assertEqual(self.engine.agents_in("call-1"), 2)

    def test_agents_invited_before_the_first_seat_join_on_it_and_a_second_seat_joins_nobody(self):
        self.engine.start("call-2", "ch_2", ["research"])
        self.engine.invite("call-2", ["design"])
        self.assertEqual(self.host.joined_, ["research"])
        self.engine.seat("call-2", "pane_2", "james")
        self.assertTrue(wait(lambda: self.host.joined_ == ["research", "research", "design"]))
        self.engine.seat("call-2", "pane_3", "james")
        time.sleep(0.1)
        self.assertEqual(len(self.host.joined_), 3)

    def test_a_cough_is_not_a_turn(self):
        self.talk(0.12)
        self.talk(0.8, b".")
        time.sleep(0.2)
        self.assertEqual(len(self.host.said), 1)

    def test_an_agents_words_are_spoken_in_order_with_captions(self):
        self.agent("Hello", " there James", ". The board has", " three tasks.")
        self.assertTrue(wait(lambda: any(e["final"] and e["handle"] == "research"
                                         for e in self.host.kinds("caption"))))
        final = [e for e in self.host.kinds("caption") if e["handle"] == "research" and e["final"]][-1]
        self.assertEqual(final["text"], "Hello there James. The board has three tasks.")
        self.assertGreater(self.host.audio_n.get("pane_1", 0), 20)
        on = [e["on"] for e in self.host.kinds("speaking") if e["handle"] == "research"]
        self.assertEqual(on[0], True)
        self.assertTrue(wait(lambda: [e["on"] for e in self.host.kinds("speaking") if e["handle"] == "research"][-1]
                             is False))

    def test_out_of_order_pieces_are_put_back_in_order(self):
        self.engine.agents_event("run_research", 1, "text", {"text": " world."})
        self.engine.agents_event("run_research", 0, "text", {"text": "Hello"})
        self.engine.agents_event("run_research", 2, "turn", {"text": "", "interrupted": False})
        self.assertTrue(wait(lambda: any(e["final"] and e["handle"] == "research"
                                         for e in self.host.kinds("caption"))))
        final = [e for e in self.host.kinds("caption") if e["handle"] == "research" and e["final"]][-1]
        self.assertEqual(final["text"], "Hello world.")

    def test_talking_over_an_agent_stops_it_within_the_barge_in_time(self):
        long = "This is a long answer that goes on. " * 6
        seq = self.agent(long, turn=False)
        self.assertTrue(wait(lambda: self.host.audio_n.get("pane_1", 0) > 5))
        t = time.monotonic()
        self.talk(0.3)
        self.assertTrue(wait(lambda: self.host.flushes, timeout=1))
        self.assertLess(time.monotonic() - t, 0.5)
        self.assertEqual(self.host.interrupts, ["run_research"])
        cut = [e for e in self.host.kinds("caption") if e["handle"] == "research" and e["final"]][-1]
        self.assertLess(len(cut["text"]), len(long.strip()))
        sent = self.host.audio_n["pane_1"]
        self.engine.agents_event("run_research", seq, "text", {"text": "More words that were already streaming."})
        self.engine.agents_event("run_research", seq + 1, "turn", {"text": "", "interrupted": True})
        time.sleep(0.3)
        self.assertEqual(self.host.audio_n["pane_1"], sent)   # the rest of the cut turn is dropped

    def test_agents_join_only_once_the_voices_are_ready(self):
        ready = threading.Event()
        host = FakeHost()
        eng = Engine(host, {}, tts=lambda t, v, s: np.zeros(480 * 3, dtype=np.int16), stt=lambda a: ("hi", 1.0),
                     vad=Vad, decoder=Decoder, encoder=Encoder(), ready=ready)
        eng.start("c", "t", ["research"])
        eng.seat("c", "p", "james")
        time.sleep(0.2)
        self.assertEqual(host.joined_, [])               # no hello into a cold engine
        ready.set()
        self.assertTrue(wait(lambda: host.joined_ == ["research"] and host.said))

    def test_talking_before_the_voice_starts_doesnt_drop_the_agents_words(self):
        host = FakeHost()
        slow = lambda t, v, s: (time.sleep(0.6), np.zeros(480 * 20, dtype=np.int16))[1]   # a cold or busy voice
        eng = Engine(host, {}, tts=slow, stt=lambda a: ("hi", 1.0), vad=Vad, decoder=Decoder, encoder=Encoder())
        eng.start("c", "t", ["research"])
        eng.seat("c", "p", "james")
        self.assertTrue(wait(lambda: host.said))
        eng.agents_event("run_research", 0, "text", {"text": "Hello James."})
        for _ in range(int(0.3 / 0.02)):                 # talk while the voice is still being made
            eng.mic("p", b"S")
        time.sleep(0.1)
        self.assertEqual(host.flushes, [])
        self.assertTrue(wait(lambda: host.audio_n.get("p", 0) > 0, timeout=3))

    def test_talking_that_runs_on_into_the_voice_cuts_it_when_it_starts(self):
        host = FakeHost()
        slow = lambda t, v, s: (time.sleep(0.4), np.zeros(480 * 100, dtype=np.int16))[1]
        eng = Engine(host, {}, tts=slow, stt=lambda a: ("hi", 1.0), vad=Vad, decoder=Decoder, encoder=Encoder())
        eng.start("c", "t", ["research"])
        eng.seat("c", "p", "james")
        self.assertTrue(wait(lambda: host.said))
        eng.agents_event("run_research", 0, "text", {"text": "A long hello to you."})
        for _ in range(50):                              # a second of talking, through the voice's start
            eng.mic("p", b"S")
            time.sleep(0.02)
            if host.flushes:
                break
        self.assertTrue(host.flushes)                    # cut once its sound had started
        self.assertGreater(host.audio_n.get("p", 0), 0)
        self.assertTrue(wait(lambda: host.interrupts == ["run_research"]))

    def test_a_new_turn_drops_an_older_answer_whose_voice_hasnt_started(self):
        host, made = FakeHost(), []
        slow = lambda t, v, s: (made.append(t), time.sleep(0.4), np.zeros(480 * 5, dtype=np.int16))[2]
        eng = Engine(host, {}, tts=slow, stt=lambda a: ("and the other one?", 1.0), vad=Vad, decoder=Decoder,
                     encoder=Encoder())
        eng.start("c", "t", ["research"])
        eng.seat("c", "p", "james")
        self.assertTrue(wait(lambda: host.said))
        for n in range(8):                               # a long answer, its voice still being made
            eng.agents_event("run_research", n, "text", {"text": f"Old sentence {n}. "})
        for packet in [b"S"] * 20 + [b"."] * 35:         # said whole before a sound of it
            eng.mic("p", packet)
        self.assertTrue(wait(lambda: len(host.said) == 2))
        self.assertEqual((host.audio_n.get("p", 0), host.interrupts), (0, ["run_research"]))
        eng.agents_event("run_research", 8, "text", {"text": "Old and late. "})
        eng.agents_event("run_research", 9, "turn", {"text": "", "interrupted": True})
        eng.agents_event("run_research", 10, "text", {"text": "The new answer."})
        eng.agents_event("run_research", 11, "turn", {"text": "", "interrupted": False})
        self.assertTrue(wait(lambda: any(e["final"] and e["handle"] == "research" for e in host.kinds("caption"))))
        spoken = {e["text"] for e in host.kinds("caption") if e["handle"] == "research"}
        self.assertEqual(spoken, {"The new answer."})
        self.assertLessEqual(len(made), 2)               # the one being made then, and the new one

    def test_talking_over_an_answer_said_for_during_the_last_one_stops_it_too(self):
        call = self.engine.calls["call-1"]
        self.engine.tts = lambda text, voice, speed: np.zeros(480 * 100, dtype=np.int16)
        call.said("james", "and the other one?", "james-t9")   # while the greeting's answer is still to come
        seq = self.agent("Hi.")
        self.assertTrue(wait(lambda: not call.speaker.busy))
        seq = self.agent("A long answer.", turn=False, start=seq)
        self.assertTrue(wait(lambda: call.speaker.playing))
        self.talk(0.4)
        self.assertTrue(wait(lambda: self.host.interrupts == ["run_research"]))
        self.agent("The rest of it.", start=seq)
        self.assertFalse(wait(lambda: call.speaker.busy, timeout=0.2))

    def test_words_said_while_an_agent_works_unheard_dont_stop_its_work(self):
        seq = self.agent("Hi James.")
        self.assertTrue(wait(lambda: not self.engine.calls["call-1"].speaker.busy))
        for _ in range(2):
            self.talk(0.8)
            self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 3))
        self.assertEqual(self.host.interrupts, [])
        del seq

    def test_a_tool_with_nothing_said_gets_a_set_line(self):
        self.engine.agents_event("run_research", 0, "tool", {"name": "list_tasks", "state": "start"})
        self.assertTrue(wait(lambda: any(e["handle"] == "research" for e in self.host.kinds("caption"))))
        first = [e for e in self.host.kinds("caption") if e["handle"] == "research"][0]
        self.assertIn(first["text"], ["One moment.", "Let me check.", "Give me a second.", "Just a moment."])

    def two_agents(self):
        host = FakeHost()
        eng = Engine(host, {}, tts=lambda t, v, s: np.zeros(480 * 5 * len(t.split()), dtype=np.int16),
                     stt=lambda a: ("hi", 1.0), vad=Vad, decoder=Decoder, encoder=Encoder())
        eng.start("call-2", "ch_2", ["maple", "river"])
        eng.seat("call-2", "pane_1", "james")
        self.assertTrue(wait(lambda: len(host.said) == 2))
        return host, eng

    def test_two_agents_greeting_at_once_each_end_their_own_turn(self):
        host, eng = self.two_agents()
        # the queue gets maple's sentence, river's sentence, river's end, then maple's end
        eng.agents_event("run_maple", 0, "text", {"text": "Hello, I'm maple."})
        eng.agents_event("run_river", 0, "text", {"text": "Hi, I'm river."})
        eng.agents_event("run_river", 1, "turn", {"text": "", "interrupted": False})
        eng.agents_event("run_maple", 1, "turn", {"text": "", "interrupted": False})
        finals = lambda: {e["handle"]: e["text"] for e in host.kinds("caption") if e["final"]}
        self.assertTrue(wait(lambda: len(finals()) == 2))
        self.assertEqual(finals(), {"maple": "Hello, I'm maple.", "river": "Hi, I'm river."})
        self.assertTrue(wait(lambda: not eng.calls["call-2"].speaker.busy))
        time.sleep(0.1)
        self.assertEqual([(e["handle"], e["on"]) for e in host.kinds("speaking")],
                         [("maple", True), ("maple", False), ("river", True), ("river", False)])
        self.assertEqual([t["handle"] for t in eng.end("call-2")], ["maple", "river"])

    def test_a_turns_words_after_another_agents_get_a_caption_of_their_own(self):
        host, eng = self.two_agents()
        eng.agents_event("run_maple", 0, "text", {"text": "Hello, I'm maple."})
        eng.agents_event("run_river", 0, "text", {"text": "Hi, I'm river."})
        eng.agents_event("run_maple", 1, "text", {"text": " Good to meet you."})
        eng.agents_event("run_river", 1, "turn", {"text": "", "interrupted": False})
        eng.agents_event("run_maple", 2, "turn", {"text": "", "interrupted": False})
        finals = lambda: [(e["id"], e["text"]) for e in host.kinds("caption") if e["final"]]
        self.assertTrue(wait(lambda: len(finals()) == 3))
        (m1, t1), (r1, t2), (m2, t3) = finals()
        self.assertEqual((t1, t2, t3), ("Hello, I'm maple.", "Hi, I'm river.", "Good to meet you."))
        self.assertTrue(m2.startswith(m1 + ".") and r1 != m1)
        self.assertEqual([t["text"] for t in eng.end("call-2")],
                         ["Hello, I'm maple.", "Hi, I'm river.", "Good to meet you."])

    def test_a_turns_span_is_when_they_spoke_on_this_machines_clock(self):
        # a device whose clock is 5 s behind: its packets map onto this machine's clock, the newest as least delayed
        self.agent("Hi James.")
        start = time.time() * 1000 - 5000
        for i in range(75):                                   # 0.8 s of speech, then 0.7 s of quiet
            self.engine.mic("pane_1", b"S" if i < 40 else b".", round(start + 20 * i))
        sent = time.time() * 1000
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        frm, to = self.host.spans[-1]
        self.assertAlmostEqual(to - frm, 800, delta=60)
        # it ended 0.6 s of quiet before the packet that ended the turn (1.42 s in), which arrived as sent
        self.assertAlmostEqual(to, sent - 610, delta=100)

    def test_without_captured_times_a_turns_span_is_when_its_packets_came(self):
        self.agent("Hi James.")
        before = time.time() * 1000
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        frm, to = self.host.spans[-1]
        self.assertTrue(before - 200 <= frm <= to <= time.time() * 1000, (before, frm, to))
        self.assertIsNone(self.host.spans[0])                 # a greeting isn't a person's turn

    def test_an_agent_hears_what_was_said_since_its_last_turn_but_not_its_own_words(self):
        host, now = FakeHost(), ["hi"]
        eng = Engine(host, {}, tts=lambda t, v, s: np.zeros(480 * 2 * len(t.split()), dtype=np.int16),
                     stt=lambda a: (now[0], 1.0), vad=Vad, decoder=Decoder, encoder=Encoder())
        eng.start("call-2", "ch_2", ["maple", "river"])
        eng.seat("call-2", "pane_1", "james")
        self.assertTrue(wait(lambda: len(host.said) == 2))
        c = eng.calls["call-2"]

        def turn(words):
            now[0] = words
            n = len(host.said)
            for i in range(75):
                eng.mic("pane_1", b"S" if i < 40 else b".")
            self.assertTrue(wait(lambda: len(host.said) == n + 1))
            return host.said[-1]

        def answer(live, words, seq):
            n = len(c.transcript)
            eng.agents_event(live, seq, "text", {"text": words})
            eng.agents_event(live, seq + 1, "turn", {"text": words, "interrupted": False})
            self.assertTrue(wait(lambda: len(c.transcript) == n + 1))

        self.assertEqual(turn("maple, what's this test?"), ("run_maple", "maple, what's this test?"))
        answer("run_maple", "It checks proration.", 0)
        self.assertEqual(turn("river, do you agree?"), ("run_river", "[Said in the call since your last turn:\n"
                                                                     "james: maple, what's this test?\n"
                                                                     "maple: It checks proration.]\n"
                                                                     "river, do you agree?"))
        answer("run_river", "Yes, it does.", 0)
        self.assertEqual(turn("maple, and you?"), ("run_maple", "[Said in the call since your last turn:\n"
                                                                "james: river, do you agree?\n"
                                                                "river: Yes, it does.]\n"
                                                                "maple, and you?"))
        eng.end("call-2")

    def test_one_agent_alone_gets_only_the_words(self):
        seq = self.agent("Hi James.")
        self.assertTrue(wait(lambda: len(self.engine.calls["call-1"].transcript) == 1))
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.assertEqual(self.host.said[1], ("run_research", self.spoken))
        del seq

    def test_a_slow_say_doesnt_hold_up_listening_to_the_next_turn(self):
        gate, plain = threading.Event(), self.host.say

        def slow(live, text, span=None):               # the node picking and scaling the turn's frames
            plain(live, text, span)
            gate.wait(5)
        self.host.say = slow
        self.talk(0.8)
        self.talk(0.7, b".")
        self.assertTrue(wait(lambda: len(self.host.said) == 2))
        self.talk(0.8)
        self.talk(0.7, b".")
        finals = lambda: [e for e in self.host.kinds("caption") if e["handle"] == "james" and e["final"]]
        self.assertTrue(wait(lambda: len(finals()) == 2, 2))   # heard while the first say still waits
        self.assertEqual(len(self.host.said), 2)
        gate.set()
        self.assertTrue(wait(lambda: len(self.host.said) == 3))

    def test_a_slow_say_to_one_agent_doesnt_hold_up_anothers(self):
        host, now = FakeHost(), ["hi"]
        eng = Engine(host, {}, tts=lambda t, v, s: np.zeros(480, dtype=np.int16), stt=lambda a: (now[0], 1.0),
                     vad=Vad, decoder=Decoder, encoder=Encoder())
        eng.start("call-2", "ch_2", ["maple", "river"])
        eng.seat("call-2", "pane_1", "james")
        self.assertTrue(wait(lambda: len(host.said) == 2))
        gate, plain = threading.Event(), host.say

        def slow(live, text, span=None):
            plain(live, text, span)
            if live == "run_maple":
                gate.wait(5)
        host.say = slow
        for words in ("maple, look at this", "river, and you?"):
            now[0] = words
            n = len(host.said)
            for i in range(75):
                eng.mic("pane_1", b"S" if i < 40 else b".")
            self.assertTrue(wait(lambda: len(host.said) == n + 1, 2))   # river's while maple's still waits
        self.assertEqual([l for l, _ in host.said[2:]], ["run_maple", "run_river"])
        gate.set()
        eng.end("call-2")

    def test_the_call_ends_with_the_agents_out_and_its_transcript(self):
        self.agent("Hi James.")
        self.assertTrue(wait(lambda: any(e["final"] for e in self.host.kinds("caption"))))
        transcript = self.engine.end("call-1")
        self.assertEqual(self.host.left_, ["run_research"])
        self.assertEqual([t["handle"] for t in transcript], ["research"])


class TextTests(unittest.TestCase):
    def test_sentences_come_out_whole_and_the_rest_waits(self):
        out, rest = sentences("Sure. I'll look that up", done=False)
        self.assertEqual((out, rest), (["Sure."], "I'll look that up"))
        self.assertEqual(sentences(rest, done=True), (["I'll look that up"], ""))

    def test_a_turns_first_long_sentence_goes_at_its_first_comma(self):
        long = "It's instantly clear what it does, and it's short and familiar from other products."
        self.assertEqual(sentences(long + " More", done=False, first=True),
                         (["It's instantly clear what it does,", "and it's short and familiar from other products."],
                          "More"))
        self.assertEqual(sentences(long + " More", done=False)[0], [long])           # later sentences go whole
        self.assertEqual(sentences("Sure, I'll look. Then", done=False, first=True), (["Sure, I'll look."], "Then"))
        counting = "One, two, three, four, five, six, seven, eight, nine"
        self.assertEqual(sentences(counting, done=False, first=True), ([], counting))   # short so far: wait
        self.assertEqual(sentences(counting + ", ten, eleven", done=False, first=True),
                         (["One, two, three, four,"], " five, six, seven, eight, nine, ten, eleven"))

    def test_a_first_long_sentence_with_no_comma_goes_before_a_joining_word(self):
        a, b = "I looked at the release notes and the build finished", "about ten minutes ago without any errors."
        self.assertEqual(sentences(f"{a} {b} More", done=False, first=True), ([a, b], "More"))
        self.assertEqual(sentences(f"{a} {b[:20]}", done=False, first=True), ([a], f" {b[:20]}"))   # still streaming
        self.assertEqual(sentences(f"{a} {b}", done=False)[0], [f"{a} {b}"])            # later sentences go whole
        a, b = "Your calendar is clear tomorrow until about two in the afternoon", "when the design review starts."
        self.assertEqual(sentences(f"{a} {b}", done=False, first=True)[0], [a, b])      # not inside "until about"
        plain = "Yesterday everybody finally finished reviewing those enormous documents."
        self.assertEqual(sentences(plain, done=False, first=True), ([plain], ""))       # no joining word: whole

    def test_a_sentences_pieces_lose_the_silence_between_them(self):
        quiet, voice = np.zeros(4800, dtype=np.int16), np.full(2400, 9000, dtype=np.int16)
        pcm = np.concatenate([quiet, voice, quiet])
        self.assertEqual(len(join(pcm, head=False, tail=True)), 4800 + 2400 + 720)
        self.assertEqual(len(join(pcm, head=True, tail=False)), 480 + 2400 + 4800)
        self.assertEqual(len(join(pcm, head=False, tail=False)), len(pcm))
        self.assertEqual(len(join(quiet, head=True, tail=True)), len(quiet))

    def test_markdown_and_links_are_spoken_plainly(self):
        self.assertEqual(speakable("**Done**: see [the PR](https://x.y/1) or https://x.y/2 `ok`"),
                         "Done : see the PR or a link ok")


if __name__ == "__main__":
    unittest.main()
