"""themes_service.proto's ThemeService in core (TYPES-5): each call is today's /v1 route underneath (v1/themes.py),
answered as the .proto's messages. A conflict's `current` is the typed list of themes too."""

from __future__ import annotations

from google.protobuf import json_format

from pointman.v1 import common_pb2, ids_pb2, themes_pb2, themes_service_pb2

from ..server.v1 import themes as v1_themes
from ..server.v1.common import ApiError, not_found
from ..server.v1.models import ThemeDeleteIn, ThemeIn, ThemesOut
from .routes import Call
from .v1bits import checked, members, paged, stamp


def theme_pb(t) -> themes_pb2.Theme:
    return themes_pb2.Theme(id=ids_pb2.ThemeId(value=t.id), toml=t.toml, updated_at=stamp(t.updated_at))


def listed(c, q, req_page=None) -> themes_service_pb2.ListThemesResponse:
    """/v1's ThemesOut as ListThemes answers it: a page of them by id, with the version they share."""
    ids, summaries = members(c, [q.updated_by])
    some, more = paged(sorted(q.themes, key=lambda t: t.id), lambda t: t.id, req_page or common_pb2.PageRequest(),
                       100, 100, order=lambda i: i)
    out = themes_service_pb2.ListThemesResponse(themes=[theme_pb(t) for t in some], version=q.version,
                                                linked=common_pb2.Linked(members=summaries))
    if q.updated_at:
        out.updated_at.CopyFrom(stamp(q.updated_at))
    if q.updated_by in ids:
        out.updated_by.CopyFrom(ids[q.updated_by])
    if more:
        out.page.next = more
    return out


async def saved(c, call):
    """A save's answer, a conflict's `current` said as ListThemes says it."""
    try:
        return await call
    except ApiError as e:
        if e.status == 409 and e.more and "current" in e.more:
            e.more = {"current": json_format.MessageToDict(listed(c, ThemesOut.model_validate(e.more["current"])))}
        raise


def ListThemes(req: themes_service_pb2.ListThemesRequest, x: Call) -> themes_service_pb2.ListThemesResponse:
    return listed(x.c, v1_themes.get_themes(p=x.p, c=x.c), req.page)


async def UpdateTheme(req: themes_service_pb2.UpdateThemeRequest, x: Call) -> themes_service_pb2.UpdateThemeResponse:
    body = checked(ThemeIn, version=req.version, toml=req.toml)
    q = await saved(x.c, v1_themes.put_theme(req.theme.value, body, x.request, p=x.p, c=x.c))
    theme = next((t for t in q.themes if t.id == req.theme.value), None)
    if theme is None:
        raise not_found("theme")
    ids, summaries = members(x.c, [q.updated_by])
    return themes_service_pb2.UpdateThemeResponse(theme=theme_pb(theme), version=q.version,
                                                  linked=common_pb2.Linked(members=summaries))


async def DeleteTheme(req: themes_service_pb2.DeleteThemeRequest, x: Call) -> themes_service_pb2.DeleteThemeResponse:
    q = await saved(x.c, v1_themes.delete_theme(req.theme.value, checked(ThemeDeleteIn, version=req.version),
                                                x.request, p=x.p, c=x.c))
    return themes_service_pb2.DeleteThemeResponse(version=q.version)


IMPLS = {f"ThemeService.{fn.__name__}": fn for fn in (ListThemes, UpdateTheme, DeleteTheme)}
