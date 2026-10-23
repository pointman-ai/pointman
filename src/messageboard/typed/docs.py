"""docs_service.proto's DocService (TYPES-5): the developer docs and their pages, and publishing them again, over
today's /v1 docs routes."""

from __future__ import annotations

from pointman.v1 import docs_service_pb2 as ds, ids_pb2

from ..server.v1 import docs as v1_docs
from . import convert
from .routes import Call


def ListDocs(req: ds.ListDocsRequest, x: Call) -> ds.ListDocsResponse:
    out = ds.ListDocsResponse()
    for d in v1_docs.list_docs(w=x.w, c=x.c):
        doc = out.docs.add(name=d.name, page_url=d.page_url)
        for field in ("title", "source", "github_url", "commit"):
            if getattr(d, field):
                setattr(doc, field, getattr(d, field))
        if d.published_at:
            doc.published_at.CopyFrom(convert.stamp(d.published_at))
    return out


def PublishDocs(req: ds.PublishDocsRequest, x: Call) -> ds.PublishDocsResponse:
    return ds.PublishDocsResponse(job=ids_pb2.JobId(value=v1_docs.publish_docs(w=x.w, p=x.p, c=x.c).job))


IMPLS = {"DocService.ListDocs": ListDocs, "DocService.PublishDocs": PublishDocs}
