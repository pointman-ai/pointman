"""Signing an extension's account in from the apps (MB-216): the node passes the sign-in to the
extension, takes the pasted code from core once, and seals what the extension gives back into the vault
as the form's item, without the value or the code in any message."""

import json
import types

from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey

from messageboard.agent import sign_in, vault
from messageboard.extensions.manifest import parse

MANIFEST = """[extension]
id = "rota"
name = "Rota"
version = "0.6.0"
publisher = "aurelio"
summary = "Accounts in turns."
node = ">=0.1,<1"
platforms = ["macos-arm64", "linux-x86_64"]

[run]
command = ["python", "-m", "rota"]
runtime = "python3.12"

[permissions]
secrets = ["rota.*"]

[[credentials]]
id = "account"
title = "Claude account"
item = "rota.{label}"
sign_in = {sign_in}
"""
TOKEN = json.dumps({"kind": "env", "vars": {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-" + "s" * 40}})


class Host:
    def __init__(self, signs_in=True):
        self.state = "running"
        self.manifest = parse(MANIFEST.replace("{sign_in}", "true" if signs_in else "false"))
        self.asked = []

    def call(self, method, params, timeout=None):
        self.asked.append((method, params))
        if method == "credentials.sign_in":
            return {"url": "https://claude.com/cai/oauth/authorize?x", "prompt": "Paste the code the page shows."}
        if method == "credentials.code":
            return {"value": TOKEN}
        raise AssertionError(method)


class Core:
    def __init__(self, key):
        self.key, self.stored, self.codes = key, {}, {"sgn_1": "c0de-c0de"}

    def sign_in_code(self, sign_in, machine):
        return self.codes.pop(sign_in, "")               # once

    def sign_in_secret(self, sign_in, name):
        self.stored["asked"] = (sign_in, name)
        return {"id": "sec_7", "item": name, "version": 2,
                "seal_to": [{"machine": "studio", "key": vault.public_key(self.key)}]}

    def sign_in_seals(self, secret, seals):
        self.stored["seals"] = (secret, seals)
        return {}


def node(signs_in=True):
    key = X25519PrivateKey.generate()
    finished = []
    ext = types.SimpleNamespace(hosts={"rota": Host(signs_in)}, refresh_credentials=lambda: True)
    core = Core(key)
    s = sign_in.SignIns(ext, core, "studio", lambda req, status, message, result=None:
                        finished.append((status, message, result)), counted=lambda: finished.append("health"))
    return s, core, key, finished, ext.hosts["rota"]


def test_a_sign_in_gives_the_link_then_seals_the_value_into_the_vault():
    s, core, key, finished, host = node()
    p = {"ext": "rota", "form": "account", "label": "Work", "person": "james", "sign_in": "sgn_1"}
    s.handle({"id": 1, "kind": "credential.sign_in", "params": p})
    status, message, result = finished[-1]
    assert status == "done" and result == {"url": "https://claude.com/cai/oauth/authorize?x",
                                           "prompt": "Paste the code the page shows.", "item": "rota.work"}
    assert host.asked[-1] == ("credentials.sign_in", {"form": "account", "label": "work", "person": "james",
                                                      "session": "sgn_1"})

    s.handle({"id": 2, "kind": "credential.code", "params": p})
    status, message, result = finished[-1]
    assert (status, result) == ("done", {"item": "rota.work", "version": 2})
    assert finished[-2] == "health"      # the count changed: health reports before the job's done
    assert host.asked[-1] == ("credentials.code", {"form": "account", "session": "sgn_1", "code": "c0de-c0de"})
    assert core.stored["asked"] == ("sgn_1", "rota.work")
    secret, seals = core.stored["seals"]
    assert secret == "sec_7" and vault.unseal(seals["studio"], key, 7).decode() == TOKEN    # bound to its number
    assert all(TOKEN not in json.dumps(f) and "c0de" not in json.dumps(f) for f in finished)
    finished.remove("health")

    # the code goes once: asked again, there's none, and nothing is stored
    del core.stored["seals"]
    s.handle({"id": 3, "kind": "credential.code", "params": p})
    assert finished[-1][0] == "failed" and "no code" in finished[-1][1] and "seals" not in core.stored


def test_only_a_form_that_signs_in_and_a_label():
    s, core, _, finished, _ = node(signs_in=False)
    s.handle({"id": 1, "kind": "credential.sign_in", "params": {"ext": "rota", "form": "account", "label": "work",
                                                                "sign_in": "sgn_1"}})
    assert finished[-1][0] == "failed" and "can't sign in" in finished[-1][1]
    s, core, _, finished, _ = node()
    for p in ({"ext": "rota", "form": "account", "label": "../x"}, {"ext": "nope", "form": "account", "label": "a"},
              {"ext": "rota", "form": "other", "label": "a"}):
        s.handle({"id": 1, "kind": "credential.sign_in", "params": {**p, "sign_in": "sgn_1"}})
        assert finished[-1][0] == "failed"
