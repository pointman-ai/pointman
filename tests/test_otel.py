"""OpenTelemetry in core (MB-66; James, thread 2318 [2973]): off with no OTEL_* endpoint; on, each request
is a span with its database queries inside it, and the board's own metrics are recorded."""

import pytest
from fastapi.testclient import TestClient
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

    spans, reader = InMemorySpanExporter(), InMemoryMetricReader()
    assert otel.start(span_exporter=spans, metric_reader=reader)
    yield spans, reader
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
    assert {q.context.trace_id for q in queries} <= {s.context.trace_id for s in server}   # inside the request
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
