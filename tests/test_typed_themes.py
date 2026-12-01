"""Your themes' calls from themes_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1 routes,
outside any workspace (me/…) and a person's alone. One version for all of them; a conflict's `current` is in the
type's own JSON."""

import pytest

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_themes import MINE, builtins  # noqa: F401  (a fixture)

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)


def test_themes_through_the_typed_routes(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    none = c.get("/v1/me/themes", headers=james).json()
    assert "themes" not in none and "version" not in none                     # version 0, none yet
    r = c.patch("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE})
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["version"] == 1 and got["theme"]["id"] == "mine" and got["theme"]["toml"] == MINE
    assert got["theme"]["updatedAt"].endswith("Z") and got["linked"]["members"][0]["handle"] == "james"
    stale = c.patch("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE.replace("Mine", "Ours")})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["version"] == 1
    assert stale.json()["error"]["current"]["themes"][0]["id"] == "mine"
    r = c.patch("/v1/me/themes/ours", headers=james,
                json={"version": 1, "toml": MINE.replace('id = "mine"', 'id = "ours"')})
    assert r.status_code == 200 and r.json()["version"] == 2

    listed = c.get("/v1/me/themes", headers=james).json()
    assert [t["id"] for t in listed["themes"]] == ["mine", "ours"] and listed["version"] == 2
    assert listed["updatedBy"] == {"id": listed["linked"]["members"][0]["id"], "name": "james"}
    first = c.get("/v1/me/themes", headers=james, params={"limit": 1}).json()
    assert [t["id"] for t in first["themes"]] == ["mine"] and first["page"]["next"] == "mine"
    rest = c.get("/v1/me/themes", headers=james, params={"after": "mine"}).json()
    assert [t["id"] for t in rest["themes"]] == ["ours"]

    r = c.delete("/v1/me/themes/mine", headers=james, params={"version": 2})
    assert r.status_code == 200 and r.json() == {"version": 3}, r.text
    assert c.delete("/v1/me/themes/mine", headers=james, params={"version": 2}).status_code == 409
    assert c.delete("/v1/me/themes/mine", headers=james, params={"version": 3}).status_code == 404
    assert [t["id"] for t in c.get("/v1/me/themes", headers=james).json()["themes"]] == ["ours"]


def test_what_the_typed_themes_routes_refuse(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    assert c.get("/v1/me/themes", headers=env["scene"]).status_code == 403
    assert c.patch("/v1/me/themes/mine", headers=env["scene"], json={"version": 0, "toml": MINE}).status_code == 403
    r = c.patch("/v1/me/themes/Not_An_Id", headers=james, json={"version": 0, "toml": MINE})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "theme.id"
    r = c.patch("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": ""})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "toml"
    r = c.patch("/v1/me/themes/other", headers=james, json={"version": 0, "toml": MINE})   # its [theme] id is mine
    assert r.status_code == 400 and r.json()["error"]["problems"], r.text
    assert c.patch("/v1/me/themes/dusk", headers=james,
                   json={"version": 0, "toml": MINE.replace('id = "mine"', 'id = "dusk"')}).status_code == 400
