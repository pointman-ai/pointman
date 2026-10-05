"""OpenTelemetry for core (MB-66; James, thread 2318 [2973], 1018 [2958]): traces and metrics for each
route, each database query and each call core makes out, plus the board's own: the nodes and apps on
the stream, the calls they make over it, and how long a woken agent takes to start.

It's switched on and pointed only by the standard OTEL_* variables, so Grafana Cloud or a collector
is a setting, not code:

    OTEL_EXPORTER_OTLP_ENDPOINT=https://otlp-gateway-prod-eu-west-2.grafana.net/otlp
    OTEL_EXPORTER_OTLP_HEADERS=Authorization=Basic%20<base64 of instance id:token>
    OTEL_SERVICE_NAME=pointman-core          (the default)

Every request is traced but the long polls and heartbeats nodes and apps keep open, which only show
waiting (`quiet`; James, thread 2318 [3212]). OTEL_TRACES_SAMPLER, when it's set, replaces that.

With no endpoint it's off: nothing is set up, and the board's metrics below are no-ops.

`start()` runs before core opens its first database connection, since the Postgres instrumentation
only sees connections made after it; `instrument(app)` once the FastAPI app exists.

Nodes (MB-71) send theirs through core, `POST /v1/node/otlp/v1/<signal>` with their own token, and
core passes it on as it is with its own credentials: a machine never holds the Grafana key. A post
keeps the trace it was made in (`messages.traceparent`), and a node's woken run joins that trace.
"""

from __future__ import annotations

import logging
import os
import re
from urllib.parse import unquote

from opentelemetry import metrics, trace

log = logging.getLogger(__name__)

SERVICE = "pointman-core"
# the health checks every few seconds, and nodes' telemetry passing through: no spans for them
QUIET = "api/health,v1/health,v1/node/otlp"
SIGNALS = ("traces", "metrics", "logs")
# requests that wait on purpose (long polls up to 50 s) or come every few seconds (heartbeats): no traces
LONG_POLLS = re.compile(r"^/(?:v1/node|api)/(?:channel|wake|agent)/next(?:[/?]|$)"
                        r"|^/(?:v1/node|api)/agent/(?:lookups|heartbeat)(?:[/?]|$)"
                        r"|^/v1/workspaces/[^/]+/events(?:[/?]|$)")

_on = False
_transport = None                       # tests: where forward() sends, instead of the network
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
    tracer = TracerProvider(resource=resource, **({} if os.environ.get("OTEL_TRACES_SAMPLER") else
                                                   {"sampler": quiet_sampler()}))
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


def quiet(path: str | None) -> bool:
    """A request nobody needs a trace of: a long poll or a heartbeat."""
    return bool(path) and LONG_POLLS.match(path) is not None


def quiet_sampler():
    """A trace for every request but the long polls and heartbeats, and only for requests: a query or a
    call out with no request behind it (core's clock, a background thread) would be a trace of its own
    every few seconds."""
    from opentelemetry.sdk.trace.sampling import Decision, ParentBased, Sampler, SamplingResult
    from opentelemetry.trace import SpanKind

    class Quiet(Sampler):
        def should_sample(self, parent_context, trace_id, name, kind=None, attributes=None, links=None,
                          trace_state=None):
            a = attributes or {}
            path = a.get("http.target") or a.get("url.path")
            keep = kind == SpanKind.SERVER and not quiet(path)
            return SamplingResult(Decision.RECORD_AND_SAMPLE if keep else Decision.DROP, a)

        def get_description(self):
            return "PointmanQuiet"

    return ParentBased(root=Quiet())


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


def traceparent() -> str | None:
    """The W3C traceparent of the span now, when it's sampled (a post keeps it); None with OTel off."""
    if not _on:
        return None
    ctx = trace.get_current_span().get_span_context()
    if not ctx.is_valid or not ctx.trace_flags.sampled:
        return None
    return f"00-{ctx.trace_id:032x}-{ctx.span_id:016x}-{int(ctx.trace_flags):02x}"


def destination(signal: str) -> tuple[str, dict[str, str]] | None:
    """Where core sends a signal and the headers it sends with it, from OTEL_* as the exporters read
    them (a signal's own endpoint, else the shared one + /v1/<signal>); None when it sends nowhere."""
    if not _on:
        return None
    url = os.environ.get(f"OTEL_EXPORTER_OTLP_{signal.upper()}_ENDPOINT")
    if not url and (base := os.environ.get("OTEL_EXPORTER_OTLP_ENDPOINT")):
        url = base.rstrip("/") + f"/v1/{signal}"
    if not url:
        return None
    raw = os.environ.get(f"OTEL_EXPORTER_OTLP_{signal.upper()}_HEADERS") or os.environ.get("OTEL_EXPORTER_OTLP_HEADERS") or ""
    headers = {}
    for part in raw.split(","):
        if "=" in part:
            k, v = part.split("=", 1)
            headers[unquote(k.strip())] = unquote(v.strip())
    return url, headers


async def forward(signal: str, body: bytes, content_type: str | None, encoding: str | None) -> int:
    """A node's export, passed on as it is to where core sends its own. Returns the status to give it."""
    import httpx
    from opentelemetry.instrumentation.utils import suppress_instrumentation

    to = destination(signal)
    if to is None:
        return 404
    url, headers = to
    headers = {**headers, "Content-Type": content_type or "application/x-protobuf",
               **({"Content-Encoding": encoding} if encoding else {})}
    try:
        with suppress_instrumentation():      # no span about passing spans on
            async with httpx.AsyncClient(timeout=30, transport=_transport) as http:
                r = await http.post(url, content=body, headers=headers)
    except httpx.HTTPError as e:
        log.warning("otel: a node's %s weren't passed on: %s", signal, e)
        return 502
    return 200 if r.status_code < 300 else (r.status_code if r.status_code in (400, 413, 429) else 502)
