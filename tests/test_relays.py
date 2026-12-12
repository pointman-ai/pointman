"""Our iroh relays (relays.py; PFE-33, PFE-39, thread 13661 [14107], [14340]): core's side, on its own. Core passes a
node's or an app's endpoint up to api.pointman.ai's registry with its own cloud token and answers with the list it gets
back; it reads the relays' bytes from there and looks at each relay's /healthz. With the registry itself on the other
end, they're tested beside the hosted service."""

import json

from messageboard.server import relays

SIN = "https://sin1.relay.pointman.network"
NODE_ID = "5e" * 32


class Answer:
    def __init__(self, body: bytes):
        self.body = body

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def read(self, n: int = -1) -> bytes:
        return self.body


def test_the_cloud_s_list_is_passed_on_as_relays_take_it(monkeypatch):
    """Whatever the cloud answers, nodes and apps get https URLs, each with a port or none."""
    monkeypatch.setenv("MB_CLOUD_TOKEN", "james.x")
    monkeypatch.setattr(relays, "_last", {"relays": None, "at": 0.0})
    answers = iter([{"relays": [{"url": SIN + "/", "quic_port": None}, {"url": "http://plain.example/", "quic_port": 1},
                                {"url": "https://x.example/", "quic_port": "7842"}, "nope", {"quic_port": 1}]},
                    {"relays": "nope"}, ["nope"]])
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda req, timeout: Answer(json.dumps(next(answers)).encode()))
    assert relays.passed_up(NODE_ID, machine="studio") == [{"url": SIN + "/", "quic_port": None}]
    assert relays.passed_up(NODE_ID, machine="studio") == []
    assert relays.passed_up(NODE_ID, machine="studio") == []


def test_a_look_says_what_was_wrong(monkeypatch):
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda url, timeout: Answer(b'{"status":"ok"}'))
    assert relays.look("https://x.example/") is None
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda url, timeout: Answer(b'{"status":"draining"}'))
    assert "draining" in relays.look("https://x.example/")

    def refused(url, timeout):
        raise relays.urllib.error.URLError("connection refused")
    monkeypatch.setattr(relays.urllib.request, "urlopen", refused)
    assert relays.look("https://x.example/") == "/healthz didn't answer (connection refused)"


def test_the_cloud_s_bytes_are_read_as_core_takes_them(monkeypatch):
    monkeypatch.setenv("MB_CLOUD_TOKEN", "james.x")
    answer = {"day": "2026-10-20", "relays": [
        {"relay": "sin1", "today": {"sent": 5, "recv": 1}, "month": {"sent": 9, "recv": 2}, "since": "2026-10-01"},
        {"relay": "bad", "today": {"sent": "x", "recv": 1}, "month": {"sent": 9, "recv": 2}},
        {"relay": "half", "today": {"sent": 1, "recv": 1}}, "nope"]}
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda req, timeout: Answer(json.dumps(answer).encode()))
    assert relays.usage() == [{"relay": "sin1", "since": "2026-10-01", "today": {"sent": 5, "recv": 1},
                               "month": {"sent": 9, "recv": 2}}]

