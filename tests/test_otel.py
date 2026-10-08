"""OpenTelemetry in core (MB-66; James, thread 2318 [2973]): off with no OTEL_* endpoint; on, each request
is a span with its database queries inside it, and the board's own metrics are recorded."""

import time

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


def test_a_woken_agents_start_is_measured(traced):
    c, james, mac, reader = traced["client"], traced["james"], traced["mac"], traced["reader"]
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Lights", "body": "@scene relight the set"}, headers=james).json()["id"]
    r = c.post("/api/runs", json={"handle": "scene", "message_id": root}, headers=mac)
    assert r.status_code == 200, r.text
    got = points(reader, "pointman.wake.latency")
    assert got and got[0].attributes == {"agent": "scene"} and got[0].count == 1 and 0 <= got[0].sum < 60


def test_a_post_its_wake_and_the_run_are_one_trace(sent, tmp_path, monkeypatch):
    """MB-71: James's post keeps its trace; the pending wake hands it to the node; the run is a span in
    it, its calls to core carry the run's span, and so does its session (TRACEPARENT), which `mb mcp`
    sends on with each call."""
    import stat

    from messageboard.agent import otel as node_otel
    from messageboard.agent import wake
    from messageboard.agent.client import Client
    from messageboard.agent.state import State

    spans = sent[0]
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(wake, "RUN_LOGS", tmp_path / "runs")
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "wake-mcp")
    pg.close_pools()
    app = create_app(tmp_path / "server")
    fake = tmp_path / "claude"
    fake.write_text('#!/bin/sh\necho "$TRACEPARENT" > "$FAKE_TRACE"\n'
                    'echo \'{"type":"result","is_error":false,"result":"done","total_cost_usd":0.01}\'\n')
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("FAKE_TRACE", str(tmp_path / "trace.txt"))
    project = tmp_path / "scene-project"
    project.mkdir()
    mac = make_token(tmp_path / "server", "mac", "daemon", "agent")
    james = make_token(tmp_path / "server", "james", "member", "human")
    make_token(tmp_path / "server", "scene", "member", "agent")
    cfg = tmp_path / "wake.toml"
    wake.save(wake.WakeConfig(claude=str(fake), agents=[wake.WakeAgent("scene", project)]), cfg)
    node_spans = InMemorySpanExporter()
    assert node_otel.setup(None, "studio", exporter=node_spans)
    try:
        with TestClient(app) as http:
            client = Client("http://test", "x")
            http.headers.update({"Authorization": mac["Authorization"]})
            client.http = http
            waker = wake.Waker(client, State(tmp_path / "state.db"), cfg)
            waker.tick()
            ch = channel_id(http, james, "general")
            spans.clear()
            http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james)
            posted = next(s for s in spans.get_finished_spans() if s.kind.name == "SERVER")
            trace_id = posted.context.trace_id
            waker.tick()
            assert "scene" in waker.runs
            for _ in range(50):
                if not waker.runs:
                    break
                time.sleep(0.2)
                waker.tick()
    finally:
        node_otel._tracer = None
    run = next(s for s in node_spans.get_finished_spans() if s.name == "agent run")
    assert run.context.trace_id == trace_id and run.parent is not None
    assert run.attributes["pointman.agent"] == "scene" and run.attributes["pointman.status"] == "done"
    # core's side of the run's start is inside the run
    started = [s for s in spans.get_finished_spans() if s.kind.name == "SERVER" and s.parent is not None
               and s.parent.span_id == run.context.span_id]
    assert started, "the run's calls to core carry its span"
    # and the session was handed the run's span
    _, got_trace, got_span, _ = (tmp_path / "trace.txt").read_text().strip().split("-")
    assert int(got_trace, 16) == trace_id and int(got_span, 16) == run.context.span_id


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
    sent_on = got[-1]
    assert str(sent_on.url) == "https://otlp.example/otlp/v1/traces" and sent_on.content == b"\x0a\x01spans"
    assert sent_on.headers["authorization"] == "Basic c2VjcmV0"           # core's, not the node's token
    assert sent_on.headers["content-type"] == "application/x-protobuf" and sent_on.headers["content-encoding"] == "gzip"
    assert c.post("/v1/node/otlp/v1/traces", content=b"x", headers=james).status_code == 403   # nodes only
    assert c.post("/v1/node/otlp/v1/secrets", content=b"x", headers=mac).status_code == 404
    assert len(got) == 1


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
