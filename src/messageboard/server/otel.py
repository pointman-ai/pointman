"""OpenTelemetry for core (MB-66; James, thread 2318 [2973], 1018 [2958]): traces and metrics for each
route, each database query and each call core makes out, plus the board's own: the nodes and apps on
the stream, the calls they make over it, and how long a woken agent takes to start. And core's log
lines, to Loki, each with its trace (2318 [4610]).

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
core passes it on as it is with its own credentials: a machine never holds the Grafana key. A node is
answered at once and its export waits in a queue for Grafana (VEL-9: each call took half a second). A
post keeps the trace it was made in (`messages.traceparent`), and a node's woken run joins that trace.
"""

from __future__ import annotations

import asyncio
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
LONG_POLLS = re.compile(r"^/(?:v1/node|api)/(?:channel|agent)/next(?:[/?]|$)"
                        r"|^/(?:v1/node|api)/agent/(?:lookups|heartbeat)(?:[/?]|$)"
                        r"|^/v1/workspaces/[^/]+/events(?:[/?]|$)")

_on = False
_transport = None                       # tests: where nodes' exports go, instead of the network
_clients: dict = {}                     # the queue's, one per event loop and transport, kept open (_client)
# nodes' exports wait here for Grafana, so a node is answered at once (VEL-9: Grafana took ~550 ms a call):
# a few workers send them on, a full queue drops the oldest
WORKERS = 4
QUEUE_MAX = 256                         # exports waiting
QUEUE_BYTES = 64 << 20                  # and their bytes (one can be 8 MB, health.py's OTLP_MAX)
RETRIES = (1.0, 4.0, 15.0)              # seconds before each try again, after a network error, a 429 or a 5xx
RETRY_AFTER_MAX = 60.0                  # the longest Retry-After it waits
_senders: dict = {}                     # one per event loop (_sender)
dropped = 0                             # exports a full queue dropped, since core started
_log_handler: logging.Handler | None = None
meter = metrics.get_meter("pointman.core")
# the board's own metrics: no-ops until start() installs a meter provider (the API's proxies follow it)
stream_connections = meter.create_up_down_counter(
    "pointman.stream.connections", unit="{connection}", description="Nodes and apps connected to core's stream")
stream_calls = meter.create_histogram(
    "pointman.stream.call.duration", unit="s", description="API calls made over the stream, start to reply")
wake_latency = meter.create_histogram(
    "pointman.wake.latency", unit="s", description="From the post that woke an agent to its run starting")
pane_ready = meter.create_histogram(
    "pointman.pane.ready", unit="s", description="From a pane's open to its first content from the node")
otlp_lost = meter.create_counter(
    "pointman.otlp.dropped", unit="{export}",
    description="Nodes' exports never passed on: the queue was full, Grafana refused one, or every try failed")

# each machine's vital signs, from the newest sample its node sent (telemetry.latest), by `machine`:
# (the sample's field, the gauge, its unit, what it is)
HOST = (("cpu", "pointman.host.cpu", "%", "CPU in use"),
        ("mem_used", "pointman.host.memory.used", "GiBy", "Memory in use"),
        ("mem_total", "pointman.host.memory.total", "GiBy", "Memory there is"),
        ("gpu", "pointman.host.gpu", "%", "GPU in use"),
        ("temp", "pointman.host.temperature", "Cel", "A Mac's battery sensor, a Linux machine's GPU"),
        ("load", "pointman.host.load", "1", "Load average over a minute"),
        ("disk", "pointman.host.disk", "%", "The home volume in use"))
HOST_FRESH = 300                        # seconds: a machine with no newer sample than this is left out


def _host(field: str):
    def observe(options):
        from . import db, telemetry

        since = db.now() - HOST_FRESH
        return [metrics.Observation(float(v), {"machine": machine})
                for machine, s in list(telemetry.latest.items())
                if float(s["t"]) > since and isinstance(v := s.get(field), (int, float))]
    return observe


host_gauges = [meter.create_observable_gauge(name, callbacks=[_host(field)], unit=unit, description=what)
                for field, name, unit, what in HOST]


def enabled() -> bool:
    if os.environ.get("OTEL_SDK_DISABLED", "").lower() == "true":
        return False
    return any(os.environ.get(k) for k in ("OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
                                           "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT"))


def start(*, span_exporter=None, metric_reader=None, log_exporter=None) -> bool:
    """Tracing, metrics and logs, sent over OTLP/HTTP to where OTEL_* says, and Postgres and httpx traced.
    Tests pass their own exporters and reader (logs only when they pass one). Returns whether it's on;
    once is enough."""
    global _on
    if _on:
        return True
    production = span_exporter is None and metric_reader is None     # before either is filled in below
    if production and not enabled():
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
        tracer.add_span_processor(BatchSpanProcessor(telling(OTLPSpanExporter())))
    else:
        tracer.add_span_processor(SimpleSpanProcessor(span_exporter))
    trace.set_tracer_provider(tracer)
    if metric_reader is None:
        from opentelemetry.exporter.otlp.proto.http.metric_exporter import OTLPMetricExporter
        metric_reader = PeriodicExportingMetricReader(OTLPMetricExporter())
    metrics.set_meter_provider(MeterProvider(resource=resource, metric_readers=[metric_reader]))
    if log_exporter is not None or production:
        send_logs(resource, log_exporter)
    PsycopgInstrumentor().instrument(enable_commenter=False)
    HTTPXClientInstrumentor().instrument()
    _on = True
    log.info("otel: on, sending to %s", os.environ.get("OTEL_EXPORTER_OTLP_ENDPOINT") or "the tests")
    return True


def telling(exporter):
    """Core's span exporter, saying what a batch that wasn't taken held: the exporter's own line has only the status
    (MB-1035: Grafana's 422s, with no word on which spans). Names, counts, sizes and ages, never an attribute's
    value."""
    from opentelemetry.sdk.trace.export import SpanExporter, SpanExportResult

    _hear(exporter)

    class Telling(SpanExporter):
        def export(self, spans):
            result = exporter.export(spans)
            if result is not SpanExportResult.SUCCESS:
                log.warning("otel: a batch of %d spans wasn't taken: %s", len(spans), _batch(spans))
            return result

        def shutdown(self):
            exporter.shutdown()

        def force_flush(self, timeout_millis: int = 30000) -> bool:
            return exporter.force_flush(timeout_millis)

    return Telling()


def _hear(exporter) -> None:
    """The collector's own words on a batch it refuses (MB-1035: the exporter's line has the status, never the
    answer's text). It reaches into the exporter's transport, so an exporter without one stays as it was."""
    transport = getattr(getattr(exporter, "_client", None), "_transport", None)
    request = getattr(transport, "request", None)
    if request is None:
        return

    def heard(*args, **kwargs):
        result = request(*args, **kwargs)
        if (result.status_code or 0) >= 400:
            try:
                log.warning("otel: the collector answered %s: %s", result.status_code, result.text()[:300])
            except Exception:  # noqa: BLE001  (an answer that can't be read changes nothing)
                pass
        return result

    transport.request = heard


def untraced():
    """No spans inside: for a bulk write whose statements would each be one (MB-1035: a node's usage report was
    thousands of INSERT spans, more than the exporter could send)."""
    from opentelemetry.instrumentation.utils import suppress_instrumentation
    return suppress_instrumentation()


def _batch(spans) -> str:
    """A batch of spans in a line: its commonest names, its longest attribute, and its oldest and longest spans."""
    import time
    from collections import Counter

    names = ", ".join(f"{n} ×{c}" for n, c in Counter(s.name for s in spans).most_common(6))
    size, key, name = max(((len(str(v)), k, s.name) for s in spans for k, v in (s.attributes or {}).items()),
                          default=(0, "", ""))
    old = max(spans, key=lambda s: time.time_ns() - (s.start_time or 0))
    long = max(spans, key=lambda s: (s.end_time or 0) - (s.start_time or 0))
    return (f"{names}; longest attribute {key} of {name}, {size} characters; "
            f"oldest {old.name}, started {(time.time_ns() - (old.start_time or 0)) / 1e9:.0f} s ago; "
            f"longest {long.name}, {((long.end_time or 0) - (long.start_time or 0)) / 1e9:.0f} s, "
            f"{max(len(s.events) for s in spans)} events at most")


def send_logs(resource, exporter=None) -> None:
    """Core's log lines to Grafana too (Loki; James, thread 2318 [4610]): INFO and up from core's own
    loggers and uvicorn's errors, each with the trace it was written in, so a slow request's lines are a
    click away. The container's own output stays as it was: warnings and up."""
    global _log_handler
    from opentelemetry._logs import set_logger_provider
    from opentelemetry.sdk._logs import LoggerProvider, LoggingHandler
    from opentelemetry.sdk._logs.export import BatchLogRecordProcessor, SimpleLogRecordProcessor

    provider = LoggerProvider(resource=resource)
    if exporter is None:
        from opentelemetry.exporter.otlp.proto.http._log_exporter import OTLPLogExporter
        provider.add_log_record_processor(BatchLogRecordProcessor(OTLPLogExporter()))
    else:
        provider.add_log_record_processor(SimpleLogRecordProcessor(exporter))
    set_logger_provider(provider)
    handler = LoggingHandler(level=logging.INFO, logger_provider=provider)
    # what the exporter itself says about a failed send would come straight back to it
    handler.addFilter(lambda r: not r.name.startswith(("opentelemetry", "urllib3")))
    root = logging.getLogger()
    if not root.handlers:                     # Python's own last resort: warnings and up, to stderr
        console = logging.StreamHandler()
        console.setLevel(logging.WARNING)
        root.addHandler(console)
    root.addHandler(handler)
    logging.getLogger("messageboard").setLevel(logging.INFO)
    logging.getLogger("uvicorn.error").addHandler(handler)
    _log_handler = handler


def stop_logs() -> None:
    """Tests: core's loggers back as they were."""
    global _log_handler
    if _log_handler is not None:
        logging.getLogger().removeHandler(_log_handler)
        logging.getLogger("uvicorn.error").removeHandler(_log_handler)
        logging.getLogger("messageboard").setLevel(logging.NOTSET)
        _log_handler = None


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


def pane_filled(extension: str, pane: str, seconds: float) -> None:
    """A pane's first content reached core: how long after the person opened it (panes are meant to be fast,
    James, thread 5179 [5216])."""
    if seconds >= 0:
        pane_ready.record(seconds, {"extension": extension, "pane": pane})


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


def _client():
    """The queue's client for this event loop, kept open: every Claude Code session's events come through core
    (node/src/otlp.rs, thread 15619), and a new client for each was a TLS handshake each."""
    import httpx

    key = (id(asyncio.get_running_loop()), id(_transport))
    if (http := _clients.get(key)) is None or http.is_closed:
        while len(_clients) >= 8:         # old tests' loops: never used again
            _clients.pop(next(iter(_clients)))
        http = _clients[key] = httpx.AsyncClient(timeout=30, transport=_transport)
    return http


async def forward(signal: str, body: bytes, content_type: str | None, encoding: str | None) -> int:
    """A node's export, queued to go on as it is to where core sends its own. Returns the status to give
    it: 200 at once, without waiting for Grafana, or 404 when core sends nowhere."""
    to = destination(signal)
    if to is None:
        return 404
    url, headers = to
    headers = {**headers, "Content-Type": content_type or "application/x-protobuf",
               **({"Content-Encoding": encoding} if encoding else {})}
    _sender().put((signal, url, headers, body))
    return 200


class _Sender:
    """Nodes' exports on their way to Grafana, for one event loop: a bounded queue and its workers."""

    def __init__(self):
        self.loop = asyncio.get_running_loop()
        self.queue: asyncio.Queue = asyncio.Queue()
        self.bytes = 0                  # of the exports waiting
        self.workers = [asyncio.create_task(self.work()) for _ in range(WORKERS)]

    def put(self, export: tuple) -> None:
        """Never waits: a full queue drops its oldest to make room."""
        global dropped
        while self.queue.qsize() and (self.queue.qsize() >= QUEUE_MAX or self.bytes + len(export[3]) > QUEUE_BYTES):
            old = self.queue.get_nowait()
            self.queue.task_done()
            self.bytes -= len(old[3])
            dropped += 1
            otlp_lost.add(1, {"signal": old[0], "reason": "full"})
            if dropped == 1 or dropped % 100 == 0:
                log.warning("otel: the queue to Grafana is full: %d of nodes' exports dropped so far", dropped)
        self.bytes += len(export[3])
        self.queue.put_nowait(export)

    async def work(self) -> None:
        while True:
            export = await self.queue.get()
            self.bytes -= len(export[3])
            try:
                await _send(*export)
            except Exception:  # noqa: BLE001 - one bad export mustn't stop a worker
                log.exception("otel: a node's %s couldn't be passed on", export[0])
            finally:
                self.queue.task_done()


def _sender() -> _Sender:
    loop = asyncio.get_running_loop()
    if (s := _senders.get(id(loop))) is None or s.loop is not loop:
        while len(_senders) >= 8:         # old tests' loops: never used again
            _senders.pop(next(iter(_senders)))
        s = _senders[id(loop)] = _Sender()
    return s


async def _send(signal: str, url: str, headers: dict[str, str], body: bytes) -> None:
    """One export to Grafana, tried again after a network error, a 429 or a 5xx (RETRIES); given up after the
    last try, and at once when Grafana refuses it with another 4xx, since sending it again won't change that."""
    import httpx
    from opentelemetry.instrumentation.utils import suppress_instrumentation

    for wait in (*RETRIES, None):
        after = 0.0
        try:
            with suppress_instrumentation():      # no span about passing spans on
                r = await _client().post(url, content=body, headers=headers)
        except httpx.HTTPError as e:
            why = str(e) or type(e).__name__
        else:
            if r.status_code < 300:
                return
            if r.status_code != 429 and r.status_code < 500:
                log.warning("otel: Grafana refused a node's %s: %d", signal, r.status_code)
                otlp_lost.add(1, {"signal": signal, "reason": "refused"})
                return
            why = str(r.status_code)
            if (ra := r.headers.get("retry-after", "")).isdigit():
                after = min(float(ra), RETRY_AFTER_MAX)
        if wait is None:
            log.warning("otel: a node's %s weren't passed on after %d tries: %s", signal, len(RETRIES) + 1, why)
            otlp_lost.add(1, {"signal": signal, "reason": "failed"})
            return
        await asyncio.sleep(max(wait, after))


async def drain(seconds: float) -> None:
    """Shutting down: the exports waiting go on, for at most `seconds`, then the workers stop."""
    s = _senders.pop(id(asyncio.get_running_loop()), None)
    if s is None:
        return
    try:
        await asyncio.wait_for(s.queue.join(), seconds)
    except TimeoutError:
        log.warning("otel: %d of nodes' exports weren't passed on before core stopped", s.queue.qsize())
    for w in s.workers:
        w.cancel()
    await asyncio.gather(*s.workers, return_exceptions=True)
