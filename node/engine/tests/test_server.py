"""The engine's stdio server with a stand-in node on the other end: the seam's messages both ways, in the shapes
README.md gives. Models and codecs are stand-ins (test_engine's), so it runs in seconds."""

import base64
import json
import queue
import threading
import time
import unittest

import numpy as np

from pointman_voice_engine.live import Engine
from pointman_voice_engine.server import Server
from test_engine import Decoder, Encoder, Vad, wait


class StandInNode:
    """Writes the node's lines to the engine and reads the engine's, answering its agents.* requests."""

    def __init__(self, spoken="research what's next"):
        self.lines: queue.Queue = queue.Queue()
        self.got: list[dict] = []
        self.answers: dict = {}
        self.lock = threading.Lock()
        self.ids = iter(range(1, 10_000))

        def factory(host, settings):
            return Engine(host, settings, tts=lambda t, v, s: np.zeros(480 * 3 * len(t.split()), dtype=np.int16),
                          stt=lambda a: (spoken, 9.0), vad=Vad, decoder=Decoder, encoder=Encoder())

        self.server = Server(factory, stdin=iter(self.lines.get, None), stdout=self)
        self.thread = threading.Thread(target=self.server.run, daemon=True)
        self.thread.start()

    # what the engine writes
    def write(self, s):
        for line in s.splitlines():
            if not line.strip():
                continue
            msg = json.loads(line)
            with self.lock:
                self.got.append(msg)
            if "id" in msg and "method" in msg:                       # the engine asks the node
                result = {"live": {"id": "run_7"}, "voice": "am_michael", "voiceSpeed": 1.1} \
                    if msg["method"] == "agents.join" else {}
                self.lines.put(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}) + "\n")
            elif "id" in msg:
                self.answers[msg["id"]] = msg

    def flush(self):
        pass

    # what the node sends
    def ask(self, method, params, timeout=5):
        rid = next(self.ids)
        self.lines.put(json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}) + "\n")
        assert wait(lambda: rid in self.answers, timeout), f"no answer to {method}"
        return self.answers[rid]

    def tell(self, method, params):
        self.lines.put(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n")

    def answered_ids(self):
        """The ids of the engine's requests the node has answered (and the engine read)."""
        return set(self.server.wire.read_answers)

    def sent(self, method):
        with self.lock:
            return [m for m in self.got if m.get("method") == method]

    def close(self):
        self.lines.put(None)
        self.thread.join(timeout=5)


class ServerTests(unittest.TestCase):
    def setUp(self):
        self.node = StandInNode()

    def tearDown(self):
        self.node.close()

    def start(self):
        self.assertEqual(self.node.ask("engine.start", {"call": "call_1", "channel": "ch_9", "agents": ["research"]}),
                         {"jsonrpc": "2.0", "id": 1, "result": {}})
        self.assertEqual(self.node.ask("engine.seat", {"call": "call_1", "pane": "pane_4", "person": "james"})["result"], {})
        self.assertTrue(wait(lambda: self.node.sent("agents.say")))

    def test_hello_says_the_protocol(self):
        self.assertEqual(self.node.ask("engine.hello", {})["result"], {"protocol": 1, "version": "0.1.0"})

    def test_the_first_seat_brings_the_agents_in_as_live_sessions(self):
        self.start()
        join = self.node.sent("agents.join")[0]["params"]
        self.assertEqual(join["agent"], {"name": "research"})
        self.assertEqual(join["pane"], {"id": "pane_4"})
        self.assertEqual(join["effort"], "EFFORT_LOW")
        self.assertIn("voice call", join["instructions"])
        greet = self.node.sent("agents.say")[0]["params"]
        self.assertEqual(greet["live"], {"id": "run_7"})

    def test_a_tag_elsewhere_during_the_call_is_answered_out_loud_first(self):
        self.start()
        told = self.node.sent("agents.join")[0]["params"]["instructions"]
        self.assertIn("tags you in a post anywhere, say so out loud as soon as you see it", told)
        self.assertIn("your written reply there comes second", told)

    def test_the_mic_in_and_the_words_to_the_agent(self):
        self.start()
        opus = base64.b64encode(b"S").decode()
        for seq in range(40):
            self.node.tell("pane.mic", {"pane": {"id": "pane_4"}, "seq": seq, "capturedMs": 1000 + 20 * seq,
                                        "opus": opus})
        quiet = base64.b64encode(b".").decode()
        for seq in range(40, 80):
            self.node.tell("pane.mic", {"pane": {"id": "pane_4"}, "seq": seq, "capturedMs": 1000 + 20 * seq,
                                        "opus": quiet})
        self.assertTrue(wait(lambda: len(self.node.sent("agents.say")) == 2))
        say = self.node.sent("agents.say")[1]["params"]
        frm, to = say.pop("fromMs"), say.pop("toMs")   # the turn on this machine's clock, not the device's
        self.assertEqual(say, {"live": {"id": "run_7"}, "text": "research what's next"})
        self.assertAlmostEqual(to - frm, 800, delta=60)
        self.assertLess(abs(to - time.time() * 1000), 2000)
        self.assertNotIn("fromMs", self.node.sent("agents.say")[0]["params"])   # a greeting has no span
        captions = [m["params"]["event"] for m in self.node.sent("pane.event") if m["params"]["event"]["kind"] == "caption"]
        self.assertTrue(any(c["handle"] == "james" and c["final"] for c in captions))

    def test_the_agents_words_come_back_as_sound_and_captions(self):
        self.start()
        self.node.tell("agents.text", {"live": {"id": "run_7"}, "seq": 0, "text": "Hello James."})
        self.node.tell("agents.tool", {"live": {"id": "run_7"}, "seq": 1, "name": "list_tasks", "state": "STATE_START"})
        self.node.tell("agents.turn", {"live": {"id": "run_7"}, "seq": 2, "text": "Hello James.", "interrupted": False})
        self.assertTrue(wait(lambda: any(m["params"]["event"].get("final") and m["params"]["event"]["handle"] == "research"
                                         for m in self.node.sent("pane.event"))))
        audio = self.node.sent("pane.audio")
        self.assertGreater(len(audio), 3)
        a = audio[0]["params"]
        self.assertEqual(a["pane"], {"id": "pane_4"})
        self.assertIsInstance(a["capturedMs"], int)
        self.assertEqual(base64.b64decode(a["opus"]), b"v")

    def test_invite_brings_an_agent_into_the_call(self):
        self.start()
        self.assertEqual(self.node.ask("engine.invite", {"call": "call_1", "agents": ["@design"]})["result"], {})
        self.assertTrue(wait(lambda: len(self.node.sent("agents.join")) == 2))
        self.assertEqual(self.node.sent("agents.join")[1]["params"]["agent"], {"name": "design"})
        self.assertIn("no call", self.node.ask("engine.invite", {"call": "call_9", "agents": ["design"]})["error"]["message"])

    def test_talking_over_an_agent_flushes_and_interrupts_it_over_the_wire(self):
        self.start()
        self.node.tell("agents.text", {"live": {"id": "run_7"}, "seq": 0, "text": "A long answer that goes on. " * 8})
        self.assertTrue(wait(lambda: len(self.node.sent("pane.audio")) > 3))
        t = time.monotonic()
        for seq in range(20):
            self.node.tell("pane.mic", {"pane": {"id": "pane_4"}, "seq": seq, "capturedMs": 0,
                                        "opus": base64.b64encode(b"S").decode()})
        self.assertTrue(wait(lambda: self.node.sent("pane.flush") and self.node.sent("agents.interrupt"), 2))
        interrupt = self.node.sent("agents.interrupt")[0]
        self.assertTrue(wait(lambda: interrupt["id"] in self.node.answered_ids(), 2))
        self.assertLess(time.monotonic() - t, 2)
        self.assertEqual(interrupt["params"], {"live": {"id": "run_7"}})

    def test_a_cold_engine_answers_start_once_its_voices_are_ready(self):
        self.node.server._ready.clear()               # as warm() does while the models load
        rid = next(self.node.ids)
        self.node.lines.put(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "engine.start",
                                        "params": {"call": "call_3", "channel": "c", "agents": ["research"]}}) + "\n")
        time.sleep(0.3)
        self.assertNotIn(rid, self.node.answers)      # the call stays starting
        self.node.server._ready.set()
        self.assertTrue(wait(lambda: rid in self.node.answers))
        self.assertEqual(self.node.answers[rid]["result"], {})

    def test_end_takes_the_agents_out_and_answers_nothing(self):
        self.start()
        self.assertEqual(self.node.ask("engine.end", {"call": "call_1", "reason": "ended"})["result"], {})
        self.assertEqual(self.node.sent("agents.leave")[0]["params"], {"live": {"id": "run_7"}})

    def test_an_unknown_request_is_refused_and_a_bad_line_skipped(self):
        self.node.lines.put("not json\n")
        got = self.node.ask("engine.nope", {})
        self.assertEqual(got["error"]["code"], -32601)

    def test_a_shutdown_request_takes_the_agents_out_at_once_and_ends_the_engine(self):
        self.start()
        t = time.monotonic()
        self.assertEqual(self.node.ask("shutdown", {})["result"], {})
        self.assertLess(time.monotonic() - t, 1.0)
        self.assertEqual(self.node.sent("agents.leave")[0]["params"], {"live": {"id": "run_7"}})
        self.node.thread.join(timeout=1)
        self.assertFalse(self.node.thread.is_alive())

    def test_requests_sent_together_are_answered_in_order(self):
        rid = next(self.node.ids)
        for i, (method, params) in enumerate([("engine.start", {"call": "call_2", "channel": "c", "agents": []}),
                                              ("engine.seat", {"call": "call_2", "pane": "pane_5", "person": "james"}),
                                              ("engine.invite", {"call": "call_2", "agents": ["design"]})]):
            self.node.lines.put(json.dumps({"jsonrpc": "2.0", "id": rid + i, "method": method, "params": params}) + "\n")
        self.assertTrue(wait(lambda: all(r in self.node.answers for r in range(rid, rid + 3))))
        self.assertEqual([self.node.answers[r].get("result") for r in range(rid, rid + 3)], [{}, {}, {}])
        self.assertTrue(wait(lambda: self.node.sent("agents.join")))

    def test_shutdown_ends_every_call(self):
        self.start()
        self.node.close()
        self.assertTrue(self.node.sent("agents.leave"))


class WarmTests(unittest.TestCase):
    def test_the_warm_up_says_a_word_in_every_accent_the_calls_voices_use(self):
        from pointman_voice_engine.live import VOICES
        from pointman_voice_engine.server import warm_voices

        warm = warm_voices()
        self.assertEqual(sorted(v[0] for v in warm), sorted({v[0] for v in VOICES}))
        self.assertTrue(set(warm) <= set(VOICES))


if __name__ == "__main__":
    unittest.main()
