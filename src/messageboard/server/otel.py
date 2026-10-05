"""OpenTelemetry for core (MB-66; James, thread 2318 [2973], 1018 [2958]): traces and metrics for each
route, each database query and each call core makes out, plus the board's own: the nodes and apps on
the stream, the calls they make over it, and how long a woken agent takes to start.

It's switched on and pointed only by the standard OTEL_* variables, so Grafana Cloud or a collector
is a setting, not code:

    OTEL_EXPORTER_OTLP_ENDPOINT=https://otlp-gateway-prod-eu-west-2.grafana.net/otlp
    OTEL_EXPORTER_OTLP_HEADERS=Authorization=Basic%20<base64 of instance id:token>
    OTEL_SERVICE_NAME=pointman-core          (the default)
    OTEL_TRACES_SAMPLER=parentbased_traceidratio  OTEL_TRACES_SAMPLER_ARG=0.2   (all of them by default)

With no endpoint it's off: nothing is set up, and the board's metrics below are no-ops.

`start()` runs before core opens its first database connection, since the Postgres instrumentation
only sees connections made after it; `instrument(app)` once the FastAPI app exists.
"""

from __future__ import annotations

import logging
import os

from opentelemetry import metrics, trace

log = logging.getLogger(__name__)

SERVICE = "pointman-core"
QUIET = "api/health,v1/health"          # the health checks every few seconds: no spans for them

_on = False
meter = metrics.get_meter("pointman.core")
# the board's own metrics: no-ops until start() installs a meter provider (the API's proxies follow it)
stream_connections = meter.create_up_down_counter(
    "pointman.stream.connections", unit="{connection}", description="Nodes and apps connected to core's stream")
stream_calls = meter.create_histogram(
    "pointman.stream.call.duration", unit="s", description="API calls made over the stream, start to reply")
wake_latency = meter.create_histogram(
    "pointman.wake.latency", unit="s", description="From the post that woke an agent to its run starting")


def enabled() -> bool:
    if os.environ.get("OTEL_SDK_DISABLED", "").lower() == "true":
        return False
    return any(os.environ.get(k) for k in ("OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
                                           "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT"))


def start(*, span_exporter=None, metric_reader=None) -> bool:
    """Tracing and metrics, sent over OTLP/HTTP to where OTEL_* says, and Postgres and httpx traced.
    Tests pass their own exporter and reader. Returns whether it's on; once is enough."""
    global _on
    if _on:
        return True
    if span_exporter is None and metric_reader is None and not enabled():
        return False
    from opentelemetry.instrumentation.httpx import HTTPXClientInstrumentor
    from opentelemetry.instrumentation.psycopg import PsycopgInstrumentor
    from opentelemetry.sdk.metrics import MeterProvider
    from opentelemetry.sdk.metrics.export import PeriodicExportingMetricReader
    from opentelemetry.sdk.resources import Resource
    from opentelemetry.sdk.trace import TracerProvider
    from opentelemetry.sdk.trace.export import BatchSpanProcessor, SimpleSpanProcessor

    from . import github_evidence

    attrs = {"service.name": os.environ.get("OTEL_SERVICE_NAME") or SERVICE}
    if commit := github_evidence.deployed_commit():
        attrs["service.version"] = commit[:12]
    resource = Resource.create(attrs)
    tracer = TracerProvider(resource=resource)
    if span_exporter is None:
        from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
        tracer.add_span_processor(BatchSpanProcessor(OTLPSpanExporter()))
    else:
        tracer.add_span_processor(SimpleSpanProcessor(span_exporter))
    trace.set_tracer_provider(tracer)
    if metric_reader is None:
        from opentelemetry.exporter.otlp.proto.http.metric_exporter import OTLPMetricExporter
        metric_reader = PeriodicExportingMetricReader(OTLPMetricExporter())
    metrics.set_meter_provider(MeterProvider(resource=resource, metric_readers=[metric_reader]))
    PsycopgInstrumentor().instrument(enable_commenter=False)
    HTTPXClientInstrumentor().instrument()
    _on = True
    log.info("otel: on, sending to %s", os.environ.get("OTEL_EXPORTER_OTLP_ENDPOINT") or "the tests")
    return True


def instrument(app) -> None:
    """Each request to the app as a span, with its route, and the HTTP server metrics, when it's on."""
    if not _on:
        return
    from opentelemetry.instrumentation.fastapi import FastAPIInstrumentor

    # no span for each message a response or a stream sends: a node's stream would make thousands
    FastAPIInstrumentor.instrument_app(app, excluded_urls=QUIET, exclude_spans=["receive", "send"])


def connected(client: str, by: int) -> None:
    """A node or an app joined (+1) or left (-1) the stream."""
    stream_connections.add(by, {"client": client})


def stream_call(client: str, method: str, status: int, seconds: float) -> None:
    stream_calls.record(seconds, {"client": client, "method": method, "status": status})


def woke(agent: str, seconds: float) -> None:
    if seconds >= 0:
        wake_latency.record(seconds, {"agent": agent})
