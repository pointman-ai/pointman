"""The Python node's log lines go to Grafana through core, as its traces do (James, thread 2318 [4610])."""

import logging

from opentelemetry.sdk._logs.export import InMemoryLogExporter
from opentelemetry.sdk.resources import Resource

from messageboard.agent import otel


def test_the_nodes_lines_go_out_but_not_the_exporters_own():
    logs = InMemoryLogExporter()
    handler = otel.send_logs(Resource.create({"service.name": "pointman-node", "host.name": "studio"}), logs,
                             batch=False)
    try:
        logging.getLogger("messageboard.agent.wake").info("wake: @%s run %d done", "scene", 5)
        logging.getLogger("messageboard.agent.wake").debug("too chatty")
        logging.getLogger("opentelemetry.exporter.otlp").warning("couldn't send")
        got = logs.get_finished_logs()
        assert [r.log_record.body for r in got] == ["wake: @scene run 5 done"]
        assert got[0].resource.attributes["host.name"] == "studio"
    finally:
        logging.getLogger("messageboard").removeHandler(handler)
        logging.getLogger("messageboard").setLevel(logging.NOTSET)
