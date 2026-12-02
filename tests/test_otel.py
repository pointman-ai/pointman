"""OpenTelemetry in core (MB-66; James, thread 2318 [2973]): off with no OTEL_* endpoint; on, each request
is a span with its database queries inside it, and the board's own metrics are recorded."""

import pytest
from fastapi.testclient import TestClient
from opentelemetry.sdk._logs.export import InMemoryLogExporter
from opentelemetry.sdk.metrics.export import InMemoryMetricReader
from opentelemetry.sdk.trace.export.in_memory_span_exporter import InMemorySpanExporter

from messageboard.server import otel, pg
from messageboard.server.app import create_app
from tests.test_board import channel_id
from tests.test_server import make_token


def test_off_without_an_endpoint(monkeypatch):
    for k in ("OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
              "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT", "OTEL_SDK_DISABLED"):
        monkeypatch.delenv(k, raising=False)
    monkeypatch.setattr(otel, "_on", False)
    assert not otel.enabled() and otel.start() is False
    monkeypatch.setenv("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318")
    assert otel.enabled()
    monkeypatch.setenv("OTEL_SDK_DISABLED", "true")
    assert not otel.enabled()


@pytest.fixture(scope="module")
def sent():
    """OTel on, sending to memory, once for these tests: a process sets its tracer and meter providers
    once. Afterwards Postgres and httpx are put back as they were."""
    from opentelemetry.instrumentation.httpx import HTTPXClientInstrumentor
    from opentelemetry.instrumentation.psycopg import PsycopgInstrumentor

    spans, reader, logs = InMemorySpanExporter(), InMemoryMetricReader(), InMemoryLogExporter()
    assert otel.start(span_exporter=spans, metric_reader=reader, log_exporter=logs)
    yield spans, reader, logs
    otel.stop_logs()
    PsycopgInstrumentor().uninstrument()
    HTTPXClientInstrumentor().uninstrument()
    otel._on = False
    pg.close_pools()


@pytest.fixture
def traced(sent, tmp_path, monkeypatch):
    """Core with OTel on. Connections made before it aren't traced, so the pools start empty."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    pg.close_pools()
    app = create_app(tmp_path)
    with TestClient(app) as client:
        yield {"client": client, "spans": sent[0], "reader": sent[1],
               "james": make_token(tmp_path, "james", "member", "human"),
               "mac": make_token(tmp_path, "mac", "daemon", "agent"),
               "scene": make_token(tmp_path, "scene", "member", "agent")}


def points(reader, name):
    data = reader.get_metrics_data()
    return [p for rm in data.resource_metrics for sm in rm.scope_metrics for m in sm.metrics if m.name == name
            for p in m.data.data_points]


def test_requests_and_their_queries_are_traced(traced):
    c, james, spans = traced["client"], traced["james"], traced["spans"]
    spans.clear()
    assert c.get("/v1/me", headers=james).status_code == 200
    got = spans.get_finished_spans()
    server = [s for s in got if s.kind.name == "SERVER"]
    assert server and server[-1].attributes.get("http.response.status_code", server[-1].attributes.get("http.status_code")) == 200
    queries = [s for s in got if s.attributes.get("db.system") == "postgresql"]
    assert queries, [s.name for s in got]
    # the request's own queries are inside it (core's background tasks query in traces of their own)
    request = server[-1].context.trace_id
    assert any(q.context.trace_id == request and q.parent is not None for q in queries)
    assert server[-1].resource.attributes["service.name"] == "pointman-core"
    spans.clear()
    c.get("/api/health")
    assert not [s for s in spans.get_finished_spans() if s.kind.name == "SERVER"]           # health checks: none


def test_a_woken_agents_start_is_measured(sent, tmp_path, monkeypatch):
    """From the post to the run core opens for it (waking.tick)."""
    from tests.fake_waker import FakeNode, on_node

    reader = sent[1]
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    pg.close_pools()
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        mac = make_token(data, "mac", "daemon", "agent")
        james = make_token(data, "james", "member", "human")
        make_token(data, "scene", "member", "agent")
        on_node(data, "scene")
        with FakeNode(c, mac, data) as node:
            before = sum(p.count for p in points(reader, "pointman.wake.latency"))
            c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages",
                   json={"body": "@scene relight the set"}, headers=james)
            node.take("agent.wake")
    got = points(reader, "pointman.wake.latency")
    assert [p.attributes for p in got] == [{"agent": "scene"}] and got[0].count == before + 1 and 0 <= got[0].sum < 60


def test_a_post_keeps_its_trace_for_the_wake(sent, tmp_path, monkeypatch):
    """MB-71: James's post keeps its trace, and the wake pending for it has that trace."""
    from tests.fake_waker import on_node, pending

    spans = sent[0]
    monkeypatch.setenv("MB_STORAGE", "local")
    pg.close_pools()
    data = tmp_path / "server"
    with TestClient(create_app(data)) as http:
        james = make_token(data, "james", "member", "human")
        make_token(data, "scene", "member", "agent")
        on_node(data, "scene")
        ch = channel_id(http, james, "general")
        spans.clear()
        http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james)
        posted = next(s for s in spans.get_finished_spans() if s.kind.name == "SERVER")
        waiting = pending(data)["scene"]
    _, trace_id, _, _ = waiting[0]["traceparent"].split("-")
    assert int(trace_id, 16) == posted.context.trace_id


def test_nodes_send_their_telemetry_through_core(traced, monkeypatch):
    """MB-71: a node's export goes to core with its own token, and core passes it on as it is, with its
    own credentials; only nodes, and only when core sends somewhere."""
    import httpx

    c, james, mac = traced["client"], traced["james"], traced["mac"]
    got = []

    def grafana(request):
        got.append(request)
        return httpx.Response(200)
    monkeypatch.setattr(otel, "_transport", httpx.MockTransport(grafana))
    for k in ("OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "OTEL_EXPORTER_OTLP_HEADERS",
              "OTEL_EXPORTER_OTLP_TRACES_HEADERS"):
        monkeypatch.delenv(k, raising=False)
    assert c.get("/v1/node/otlp", headers=mac).json() == {"on": False}
    assert c.post("/v1/node/otlp/v1/traces", content=b"x", headers=mac).status_code == 404
    monkeypatch.setenv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example/otlp")
    monkeypatch.setenv("OTEL_EXPORTER_OTLP_HEADERS", "Authorization=Basic%20c2VjcmV0")
    assert c.get("/v1/node/otlp", headers=mac).json() == {"on": True}
    r = c.post("/v1/node/otlp/v1/traces", content=b"\x0a\x01spans", headers={
        **mac, "Content-Type": "application/x-protobuf", "Content-Encoding": "gzip"})
    assert r.status_code == 200
    eventually(lambda: len(got) == 1)
    sent_on = got[-1]
    assert str(sent_on.url) == "https://otlp.example/otlp/v1/traces" and sent_on.content == b"\x0a\x01spans"
    assert sent_on.headers["authorization"] == "Basic c2VjcmV0"           # core's, not the node's token
    assert sent_on.headers["content-type"] == "application/x-protobuf" and sent_on.headers["content-encoding"] == "gzip"
    assert c.post("/v1/node/otlp/v1/traces", content=b"x", headers=james).status_code == 403   # nodes only
    assert c.post("/v1/node/otlp/v1/secrets", content=b"x", headers=mac).status_code == 404
    assert len(got) == 1
    # the next export goes on the same client, kept open (thread 15619: one TLS handshake, not one each)
    clients = list(otel._clients.values())
    assert c.post("/v1/node/otlp/v1/traces", content=b"y", headers=mac).status_code == 200
    eventually(lambda: len(got) == 2)
    assert list(otel._clients.values()) == clients and not clients[-1].is_closed


def eventually(check, within: float = 5.0) -> None:
    """Waits for `check()`: nodes' exports go on to Grafana after the node has its answer."""
    import time

    end = time.monotonic() + within
    while not check():
        assert time.monotonic() < end, "not in time"
        time.sleep(0.01)


def grafana_at(monkeypatch, handler) -> None:
    """Core sends to a Grafana of the test's, `handler` answering each export."""
    import httpx

    monkeypatch.setattr(otel, "_transport", httpx.MockTransport(handler))
    monkeypatch.setenv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example/otlp")
    for k in ("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "OTEL_EXPORTER_OTLP_LOGS_HEADERS", "OTEL_EXPORTER_OTLP_HEADERS"):
        monkeypatch.delenv(k, raising=False)


def test_a_node_is_answered_before_grafana_answers(traced, monkeypatch):
    """VEL-9: a node's export used to wait for Grafana inside its call (~550 ms each). Now the node is
    answered at once and the export goes on from a queue."""
    import asyncio
    import threading

    import httpx

    c, mac = traced["client"], traced["mac"]
    release, got, answered = threading.Event(), [], []

    async def grafana(request):
        got.append(request.content)
        while not release.is_set():
            await asyncio.sleep(0.01)
        answered.append(request.content)
        return httpx.Response(200)
    grafana_at(monkeypatch, grafana)
    assert c.post("/v1/node/otlp/v1/logs", content=b"{}", headers=mac).status_code == 200
    eventually(lambda: got == [b"{}"])
    assert answered == [], "the node had its answer while Grafana was still taking it"
    release.set()
    eventually(lambda: answered == [b"{}"])


def test_a_failed_export_is_tried_again(traced, monkeypatch):
    """A network error, a 429 or a 5xx is tried again (after RETRIES, or Grafana's Retry-After); another 4xx
    isn't, since it would be refused again; and after the last try it's given up."""
    import time

    import httpx

    c, mac = traced["client"], traced["mac"]
    monkeypatch.setattr(otel, "RETRIES", (0, 0, 0))
    answers = [httpx.ConnectError("down"), httpx.Response(503), httpx.Response(429, headers={"Retry-After": "0"}),
               httpx.Response(200)]
    got = []

    def grafana(request):
        got.append(request.content)
        a = answers.pop(0) if answers else httpx.Response(502)
        if isinstance(a, Exception):
            raise a
        return a
    grafana_at(monkeypatch, grafana)
    assert c.post("/v1/node/otlp/v1/logs", content=b"once", headers=mac).status_code == 200
    eventually(lambda: got == [b"once"] * 4 and not answers)
    answers.append(httpx.Response(400))
    assert c.post("/v1/node/otlp/v1/logs", content=b"bad", headers=mac).status_code == 200
    eventually(lambda: got[4:] == [b"bad"])
    assert c.post("/v1/node/otlp/v1/logs", content=b"down", headers=mac).status_code == 200
    eventually(lambda: got[5:] == [b"down"] * 4)        # 502 each time: tried 4 times, then given up
    time.sleep(0.1)
    assert got[4:] == [b"bad"] + [b"down"] * 4, "a 4xx isn't tried again, nor the given-up one a fifth time"


def test_a_full_queue_drops_the_oldest(traced, monkeypatch):
    """Grafana slow or down: the queue holds QUEUE_MAX exports, and a new one makes room by dropping the oldest,
    counted, so the node's call never waits."""
    import asyncio
    import threading

    import httpx

    c, mac = traced["client"], traced["mac"]
    monkeypatch.setattr(otel, "WORKERS", 1)
    monkeypatch.setattr(otel, "QUEUE_MAX", 2)
    release, got = threading.Event(), []

    async def grafana(request):
        got.append(request.content)
        while not release.is_set():
            await asyncio.sleep(0.01)
        return httpx.Response(200)
    grafana_at(monkeypatch, grafana)
    before = otel.dropped
    assert c.post("/v1/node/otlp/v1/logs", content=b"1", headers=mac).status_code == 200
    eventually(lambda: got == [b"1"])                    # the one worker has it, waiting on Grafana
    for body in (b"2", b"3", b"4", b"5"):
        assert c.post("/v1/node/otlp/v1/logs", content=body, headers=mac).status_code == 200
    assert otel.dropped - before == 2                    # 2 and 3 made room for 4 and 5
    release.set()
    eventually(lambda: got == [b"1", b"4", b"5"])


def test_waiting_exports_go_on_when_core_stops(sent, tmp_path, monkeypatch):
    """Shutting down (a deploy), the exports still waiting for Grafana go on before core stops."""
    import asyncio
    import threading

    import httpx

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    monkeypatch.setattr(otel, "WORKERS", 1)
    release, got, answered = threading.Event(), [], []

    async def grafana(request):
        got.append(request.content)
        while not release.is_set():
            await asyncio.sleep(0.01)
        await asyncio.sleep(0.1)
        answered.append(request.content)
        return httpx.Response(200)
    grafana_at(monkeypatch, grafana)
    pg.close_pools()
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        for body in (b"1", b"2", b"3", b"4"):
            assert c.post("/v1/node/otlp/v1/logs", content=body, headers=mac).status_code == 200
        eventually(lambda: got == [b"1"])
        assert answered == []                            # the rest wait in the queue as core stops
        release.set()
    assert answered == [b"1", b"2", b"3", b"4"]


def test_long_polls_and_heartbeats_leave_no_trace(traced):
    """James, thread 2318 [3212]: every request is traced, but not the ones that only wait (long polls)
    or come every few seconds (heartbeats), nor anything inside them."""
    c, mac, james, spans = traced["client"], traced["mac"], traced["james"], traced["spans"]
    spans.clear()
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "studio"}}, headers=mac).status_code == 200
    # nothing: not the request, nor its queries, nor any query with no request behind it
    assert spans.get_finished_spans() == ()
    c.get("/v1/me", headers=james)
    assert any(s.kind.name == "SERVER" for s in spans.get_finished_spans())


def test_core_logs_go_out_with_their_trace(sent):
    """Core's log lines go to Grafana too (Loki; James, thread 2318 [4610]), each with the trace it was
    written in; the exporter's own complaints don't loop back into it."""
    import logging

    from opentelemetry import trace

    logs = sent[2]
    logs.clear()
    with trace.get_tracer("test").start_as_current_span("a request") as span:
        logging.getLogger("messageboard.server.test").info("woke @%s", "scene")
    logging.getLogger("messageboard.server.test").debug("too chatty")
    logging.getLogger("opentelemetry.exporter.test").warning("couldn't send")
    got = [r.log_record for r in logs.get_finished_logs()]
    assert [r.body for r in got] == ["woke @scene"]
    assert got[0].trace_id == span.get_span_context().trace_id and got[0].severity_text == "INFO"


def test_production_start_sends_logs_too(monkeypatch):
    """With no exporters passed (core on the server), start() sets up logs as well: the metric reader it
    makes for itself mustn't count as a test's (0aace5f sent no logs for that reason)."""
    from opentelemetry import metrics, trace
    from opentelemetry.exporter.otlp.proto.http import metric_exporter, trace_exporter
    from opentelemetry.instrumentation.httpx import HTTPXClientInstrumentor
    from opentelemetry.instrumentation.psycopg import PsycopgInstrumentor

    called = []
    monkeypatch.setenv("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector.invalid:4318")
    monkeypatch.setattr(otel, "_on", False)
    monkeypatch.setattr(otel, "send_logs", lambda resource, exporter=None: called.append(exporter))
    monkeypatch.setattr(trace_exporter, "OTLPSpanExporter", lambda: InMemorySpanExporter())
    monkeypatch.setattr(metric_exporter, "OTLPMetricExporter", lambda: None)
    monkeypatch.setattr(otel, "PeriodicExportingMetricReader", lambda exporter: InMemoryMetricReader(), raising=False)
    monkeypatch.setattr("opentelemetry.sdk.metrics.export.PeriodicExportingMetricReader",
                        lambda exporter: InMemoryMetricReader())
    monkeypatch.setattr(trace, "set_tracer_provider", lambda provider: None)
    monkeypatch.setattr(metrics, "set_meter_provider", lambda provider: None)
    monkeypatch.setattr(PsycopgInstrumentor, "instrument", lambda self, **kw: None)
    monkeypatch.setattr(HTTPXClientInstrumentor, "instrument", lambda self, **kw: None)
    assert otel.start() is True
    assert called == [None]          # logs set up, with core's own OTLP exporter


def test_machines_vital_signs_are_gauges(sent, monkeypatch):
    """Thread 15619: each machine's newest sample (telemetry.latest) as pointman.host.* gauges, by
    `machine`; a machine silent for 5 minutes is left out, and so is a field it didn't send."""
    import time

    from messageboard.server import telemetry

    now = time.time()
    monkeypatch.setattr(telemetry, "latest", {
        "studio": {"t": now - 30, "cpu": 41.5, "mem_used": 50.25, "mem_total": 128, "gpu": None, "temp": 31.2,
                   "thermal": "nominal", "load": 4.2, "disk": 61.5},
        "nixos": {"t": now - 290, "cpu": 12, "mem_used": 20.5, "mem_total": 62.7, "gpu": 88, "temp": 64, "load": 1.5},
        "laptop": {"t": now - 301, "cpu": 99, "gpu": 50, "disk": 90}})
    data = sent[1].get_metrics_data()
    got = {m.name: (m.unit, {p.attributes["machine"]: p.value for p in m.data.data_points})
           for rm in data.resource_metrics for sm in rm.scope_metrics for m in sm.metrics
           if m.name.startswith("pointman.host.")}
    assert got == {
        "pointman.host.cpu": ("%", {"studio": 41.5, "nixos": 12}),
        "pointman.host.memory.used": ("GiBy", {"studio": 50.25, "nixos": 20.5}),
        "pointman.host.memory.total": ("GiBy", {"studio": 128, "nixos": 62.7}),
        "pointman.host.gpu": ("%", {"nixos": 88}),                     # studio's None: skipped
        "pointman.host.temperature": ("Cel", {"studio": 31.2, "nixos": 64}),
        "pointman.host.load": ("1", {"studio": 4.2, "nixos": 1.5}),
        "pointman.host.disk": ("%", {"studio": 61.5}),                 # nixos sent none
    }


def test_a_batch_that_wasnt_taken_says_what_it_held(caplog):
    """MB-1035: the exporter's own line has only the status, so core names the spans, never their values."""
    from opentelemetry.sdk.trace import TracerProvider
    from opentelemetry.sdk.trace.export import SimpleSpanProcessor, SpanExporter, SpanExportResult

    class Refuses(SpanExporter):
        def export(self, spans):
            return SpanExportResult.FAILURE

    kept = InMemorySpanExporter()
    for exporter in (otel.telling(Refuses()), otel.telling(kept)):
        provider = TracerProvider()
        provider.add_span_processor(SimpleSpanProcessor(exporter))
        with (caplog.at_level("WARNING", logger=otel.__name__),
              provider.get_tracer("t").start_as_current_span("GET /v1/me", attributes={"secret": "hunter2" * 9})):
            pass
    lines = [r.getMessage() for r in caplog.records if "wasn't taken" in r.getMessage()]
    assert len(lines) == 1 and len(kept.get_finished_spans()) == 1          # a batch that's taken says nothing
    assert "1 spans" in lines[0] and "GET /v1/me ×1" in lines[0]
    assert "longest attribute secret of GET /v1/me, 63 characters" in lines[0] and "hunter2" not in lines[0]



def test_a_refused_batch_says_the_collectors_own_words(caplog):
    """MB-1035: the exporter's line has the status and never the answer, so core logs the answer's text itself."""
    class Result:
        def __init__(self, status, text):
            self.status_code, self._text = status, text

        def text(self):
            return self._text

    class Transport:
        def request(self, method, url, **kwargs):
            return Result(*answers.pop(0))

    class Exporter:
        class _client:  # noqa: N801  (the OTLP exporter's own name for it)
            _transport = Transport()

    answers = [(200, "ok"), (422, "span x: attribute too long " + "y" * 400)]
    otel.telling(Exporter())
    with caplog.at_level("WARNING", logger=otel.__name__):
        assert Exporter._client._transport.request("POST", "http://collector").status_code == 200
        assert Exporter._client._transport.request("POST", "http://collector").status_code == 422
    lines = [r.getMessage() for r in caplog.records if "the collector answered" in r.getMessage()]
    assert len(lines) == 1 and lines[0].startswith("otel: the collector answered 422: span x: attribute too long")
    assert len(lines[0]) < 340                                               # its first 300 characters
    # the real exporter still has what _hear reaches for: a library update that renames it fails here, not silently
    from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
    real = OTLPSpanExporter(endpoint="http://collector:4318/v1/traces")
    before = real._client._transport.request
    otel.telling(real)
    assert real._client._transport.request is not before
    real.shutdown()


def test_a_nodes_usage_report_is_one_span_not_one_a_row(traced):
    """MB-1035: a node's report after a restart was thousands of INSERT spans, more than the exporter could send."""
    import time
    c, mac, spans = traced["client"], traced["mac"], traced["spans"]
    hour = time.time() // 900 * 900
    rows = [{"session_id": f"S{i}", "hour": hour, "model": "claude-opus-5-5", "output": i} for i in range(5)]
    spans.clear()
    assert c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": rows}).json()["recorded"] == 5
    got = spans.get_finished_spans()
    assert [s for s in got if s.kind.name == "SERVER"]                       # the request is still traced
    assert not [s for s in got if "INTO usage" in str(s.attributes.get("db.statement", ""))], [s.name for s in got]
