"""A sign-in with Pointman's shared OAuth client (MB-841): an extension whose sign-in form names a `shared_client`
asks the node for it (`ext.oauth_shared_client`), and exchanges and refreshes through core (`ext.oauth_token`), so
the client's secret never reaches it. Core's refusal comes back as a HostError with core's code, so the extension
can tell signing in again (`invalid_grant`) from trying later (`upstream`). The stand-in node refuses a provider
none of its sign-in forms names, as the node does."""

from __future__ import annotations

import sys
import textwrap
from pathlib import Path

import pytest

SDK = Path(__file__).resolve().parents[1] / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension  # noqa: E402
import pointman_extension_types as types  # noqa: E402
from pointman_extension_testing import ExtensionFailed, StandInNode  # noqa: E402

CLOUD = "https://api.pointman.ai/v1/oauth/google/callback"

MANIFEST = """
[extension]
id = "gcal"
name = "Calendar"
version = "0.1.0"
platforms = ["macos", "linux"]

[run]
command = ["python3", "-m", "gcal"]
runtime = "python3.12"

[permissions]
secrets = ["gcal.*"]

[[credentials]]
id = "account"
title = "Google account"
item = "gcal.{label}"
sign_in = true
shared_client = "google"
"""

MAIN = """
from pointman_extension import Extension, HostError

ext = Extension()


@ext.method("gcal.try")
def tried(params):                  # what the test asks it to do, and what came back, or the node's refusal
    try:
        if params["what"] == "client":
            got = ext.oauth_shared_client(params["provider"])
        elif "code" in params:
            got = ext.oauth_token(params["provider"], code=params["code"], verifier="v-1", redirect_uri=params["back"])
        else:
            got = ext.oauth_token(params["provider"], refresh_token=params["refresh_token"])
    except HostError as e:
        return {"refused": str(e), "code": e.code, "runtime_error": isinstance(e, RuntimeError)}
    return {"got": got.to_json()}


ext.run()
"""


@pytest.fixture
def ext_root(tmp_path: Path) -> Path:
    root = tmp_path / "gcal-ext"
    (root / "gcal").mkdir(parents=True)
    (root / "extension.toml").write_text(MANIFEST)
    (root / "gcal" / "__init__.py").write_text("")
    (root / "gcal" / "__main__.py").write_text(textwrap.dedent(MAIN))
    return root


def client(req: types.OauthSharedClientRequest) -> types.OauthSharedClientResponse:
    return types.OauthSharedClientResponse(shared=True, client_id="1234-abc.apps.googleusercontent.com",
                                           redirect_uri=CLOUD)


def token(req: types.OauthTokenRequest) -> types.OauthTokenResponse:
    """Core's broker as the extension sees it: Google's answer, or core's refusal with its code."""
    if req.which("grant") == "code":
        if req.code.code != "c-ok" or req.code.verifier != "v-1" or req.code.redirect_uri != CLOUD:
            raise ExtensionFailed("Bad Request", code="invalid_grant")
        return types.OauthTokenResponse(access_token="at-1", expires_in=3599, token_type="Bearer",
                                        scope="calendar", refresh_token="rt-1", id_token="idt-1")
    if req.refresh_token == "rt-later":
        raise ExtensionFailed("api.pointman.ai didn't answer", code="upstream")
    return types.OauthTokenResponse(access_token="at-2", expires_in=3599, token_type="Bearer", scope="calendar")


def test_the_shared_client_and_its_tokens_come_through_the_node(ext_root):
    fakes = {"oauth.shared_client": client, "oauth.token": token}
    with StandInNode(ext_root, methods=fakes) as node:
        got = node.call("gcal.try", {"what": "harness", "provider": "google"})
        assert got == {"got": {"shared": True, "clientId": "1234-abc.apps.googleusercontent.com", "redirectUri": CLOUD}}
        got = node.call("gcal.try", {"what": "token", "provider": "google", "code": "c-ok", "back": CLOUD})
        assert got == {"got": {"accessToken": "at-1", "expiresIn": "3599", "tokenType": "Bearer", "scope": "calendar",
                               "refreshToken": "rt-1", "idToken": "idt-1"}}
        got = node.call("gcal.try", {"what": "token", "provider": "google", "refresh_token": "rt-1"})
        assert got == {"got": {"accessToken": "at-2", "expiresIn": "3599", "tokenType": "Bearer", "scope": "calendar"}}
        asked = [(m, r.to_json()) for m, r in node.asked if m.startswith("oauth.")]
    assert asked == [
        ("oauth.shared_client", {"provider": "google"}),
        ("oauth.token", {"provider": "google", "code": {"code": "c-ok", "verifier": "v-1", "redirectUri": CLOUD}}),
        ("oauth.token", {"provider": "google", "refreshToken": "rt-1"}),
    ]


def test_cores_refusal_keeps_its_code(ext_root):
    with StandInNode(ext_root, methods={"oauth.token": token}) as node:
        got = node.call("gcal.try", {"what": "token", "provider": "google", "code": "c-used", "back": CLOUD})
        assert got == {"refused": "Bad Request", "code": "invalid_grant", "runtime_error": True}
        got = node.call("gcal.try", {"what": "token", "provider": "google", "refresh_token": "rt-later"})
        assert got == {"refused": "api.pointman.ai didn't answer", "code": "upstream", "runtime_error": True}


def test_a_core_with_no_shared_client_says_so(ext_root):
    none = {"oauth.shared_client": lambda req: types.OauthSharedClientResponse(shared=False)}
    with StandInNode(ext_root, methods=none) as node:
        assert node.call("gcal.try", {"what": "harness", "provider": "google"}) == {"got": {}}


def test_a_provider_no_form_names_is_refused_before_anything_is_asked(ext_root):
    fakes = {"oauth.shared_client": client, "oauth.token": token}
    with StandInNode(ext_root, methods=fakes) as node:
        for ask in ({"what": "harness", "provider": "github"}, {"what": "token", "provider": "github",
                                                               "refresh_token": "rt-1"}):
            got = node.call("gcal.try", ask)
            said = 'gcal may not use a shared "github" client: none of its sign-in forms names it'
            assert got == {"refused": said, "code": None, "runtime_error": True}


def test_oauth_token_takes_one_grant():
    ext = object.__new__(pointman_extension.Extension)        # no manifest needed: it's refused before it asks
    for kwargs in ({}, {"code": "c", "refresh_token": "r"}):
        with pytest.raises(ValueError, match="a code .* or a refresh_token"):
            ext.oauth_token("google", **kwargs)
