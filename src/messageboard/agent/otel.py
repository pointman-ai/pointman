"""OpenTelemetry on the node (MB-71; James, thread 2318 [2973]): a woken run is a span in the trace of the
post that woke it, so Grafana shows one request end to end: the post, the run on the machine, and the
session's own calls to core.

- Core says whether it passes telemetry on (`GET /v1/node/otlp`). When it does, the node sends its
  spans there with its own token (`POST /v1/node/otlp/v1/traces`), and core passes them to Grafana
  with its credentials: the machine never holds the Grafana key.
- A pending wake carries its post's `traceparent`. The run's span starts there, the run's calls to
  core carry the run's own, and so does its session: Claude Code gets it in `TRACEPARENT`, and `mb mcp`
  sends it with each call, so core's spans for the session's tools sit inside the run.
- Off when core isn't sending anywhere, or with OTEL_SDK_DISABLED=true.
"""

from __future__ import annotations

import logging
import os

log = logging.getLogger(__name__)

SERVICE = "pointman-node"
_tracer = None
_spans: dict[int, object] = {}


def setup(client, machine: str, *, exporter=None) -> bool:
    """Tracing to core, when core passes it on. Returns whether it's on. Tests pass an exporter."""
    global _tracer
    if _tracer is not None:
        return True
    if exporter is None:
        if os.environ.get("OTEL_SDK_DISABLED", "").lower() == "true":
            return False
        try:
            if not (client._call("GET", "/v1/node/otlp", retries=1) or {}).get("on"):
                return False
        except Exception as e:  # noqa: BLE001 - an older core, or it's down: no telemetry, nothing else changes
            log.info("otel: off (%s)", e)
            return False
    from opentelemetry.sdk.resources import Resource
    from opentelemetry.sdk.trace import TracerProvider
    from opentelemetry.sdk.trace.export import BatchSpanProcessor, SimpleSpanProcessor

    from .node_update import deployed_commit

    attrs = {"service.name": SERVICE, "host.name": machine}
    if commit := deployed_commit():
        attrs["service.version"] = commit[:12]
    resource = Resource.create(attrs)
    provider = TracerProvider(resource=resource)
    if exporter is None:
        from opentelemetry.exporter.otlp.proto.http._log_exporter import OTLPLogExporter
        from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
        auth = client.http.headers.get("Authorization", "")
        provider.add_span_processor(BatchSpanProcessor(OTLPSpanExporter(
            endpoint=f"{client.server}/v1/node/otlp/v1/traces", headers={"Authorization": auth})))
        send_logs(resource, OTLPLogExporter(endpoint=f"{client.server}/v1/node/otlp/v1/logs",
                                            headers={"Authorization": auth}))
    else:
        provider.add_span_processor(SimpleSpanProcessor(exporter))
    _tracer = provider.get_tracer("pointman.node")
    log.info("otel: on, through core")
    return True


def send_logs(resource, exporter, *, batch: bool = True) -> logging.Handler:
    """The node's log lines to Grafana too, through core as its traces go (James, thread 2318 [4610]):
    INFO and up from its own loggers. What the exporter says about a failed send stays out of it."""
    from opentelemetry.sdk._logs import LoggerProvider, LoggingHandler
    from opentelemetry.sdk._logs.export import BatchLogRecordProcessor, SimpleLogRecordProcessor

    provider = LoggerProvider(resource=resource)
    provider.add_log_record_processor(BatchLogRecordProcessor(exporter) if batch else SimpleLogRecordProcessor(exporter))
    handler = LoggingHandler(level=logging.INFO, logger_provider=provider)
    handler.addFilter(lambda r: not r.name.startswith(("opentelemetry", "urllib3")))
    ours = logging.getLogger("messageboard")
    if ours.getEffectiveLevel() > logging.INFO:      # a node that logs only warnings still sends its INFO here
        ours.setLevel(logging.INFO)
    ours.addHandler(handler)
    return handler


def traceparent(span) -> str | None:
    ctx = span.get_span_context() if span is not None else None
    if ctx is None or not ctx.is_valid:
        return None
    return f"00-{ctx.trace_id:032x}-{ctx.span_id:016x}-{int(ctx.trace_flags):02x}"


def run_started(handle: str, thread: int, trigger: dict, machine: str):
    """A woken run's span, in the trace of the post that woke it. Returns (span, its traceparent) for
    the run's calls and its session; (None, None) with OTel off."""
    if _tracer is None:
        return None, None
    from opentelemetry.trace.propagation.tracecontext import TraceContextTextMapPropagator

    parent = trigger.get("traceparent")
    ctx = TraceContextTextMapPropagator().extract({"traceparent": parent}) if parent else None
    span = _tracer.start_span("agent run", context=ctx, attributes={
        "pointman.agent": handle, "pointman.thread": thread, "pointman.trigger": trigger.get("id"),
        "host.name": machine})
    return span, traceparent(span)


def run_known(span, run_id: int) -> None:
    """The run's id, once core has made the run: its span is ended by run_finished(run_id)."""
    if span is None:
        return
    span.set_attribute("pointman.run", run_id)
    _spans[run_id] = span


def run_finished(run_id: int, status: str, error: str | None = None, cost: float | None = None) -> None:
    span = _spans.pop(run_id, None)
    if span is None:
        return
    from opentelemetry.trace import Status, StatusCode

    span.set_attribute("pointman.status", status)
    if cost is not None:
        span.set_attribute("pointman.cost_usd", cost)
    if status == "failed":
        span.set_status(Status(StatusCode.ERROR, (error or "")[:200]))
    span.end()
