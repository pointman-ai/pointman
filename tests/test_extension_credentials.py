"""What an extension needs from a person (MB-154, James in thread 2255 [2737]): its manifest has a form
([[credentials]]), the node says how many this machine holds and raises a health part while it's short, and
the apps draw the form from what the node reports. Rota's Claude accounts are the first. The manifest's
part is here; the counting and health are the Rust node's."""

import re

import pytest

from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL

FORM = '''
[permissions]
secrets = ["accounts.*"]

[[credentials]]
id = "account"
title = "Claude account"
help = "Run `claude setup-token` signed in as the account, and paste the token it prints."
item = "accounts.{label}"
value = "sk-ant-oat\\\\d+-[A-Za-z0-9_-]{20,}"
placeholder = "sk-ant-oat01-…"
'''


def manifest(extra=FORM):
    return parse(MINIMAL.replace("demo", "accounts") + extra)


def test_the_form_is_data_the_manifest_checks():
    c = manifest().credentials[0]
    assert (c.id, c.labelled, c.needed) == ("account", True, 1)
    assert c.matches("accounts.work") and not c.matches("accounts.") and not c.matches("other.work")
    for old, new, why in (('item = "accounts.{label}"', 'item = "other.{label}"', "must be accounts."),
                          ('secrets = ["accounts.*"]', 'secrets = ["accounts.key"]', "must cover accounts.{label}"),
                          ('value = "sk-ant', 'value = "(sk-ant', "isn't a regular expression")):
        with pytest.raises(ManifestError, match=re.escape(why)):
            manifest(FORM.replace(old, new))
    with pytest.raises(ManifestError, match="appears twice"):
        manifest(FORM + FORM.split("\n\n", 1)[1])            # the same [[credentials]] block again


def test_a_sign_in_form_may_name_a_shared_client():
    """MB-841: a sign-in form names the provider whose shared OAuth client core may have; only a sign-in form can."""
    shared = FORM + 'sign_in = true\nshared_client = "google"\n'
    assert manifest(shared).credentials[0].shared_client == "google"
    assert manifest().credentials[0].shared_client is None
    with pytest.raises(ManifestError, match="only a form with sign_in = true"):
        manifest(FORM + 'shared_client = "google"\n')
    with pytest.raises(ManifestError, match="shared_client"):
        manifest(shared.replace('"google"', '"../google"'))


FIELDS = r'''
[permissions]
secrets = ["accounts.*"]

[[credentials]]
id = "login"
title = "Test login"
item = "accounts.{label}"
needed = 0

[[credentials.fields]]
name = "URL"
title = "Sign-in page"
value = 'https://\S+'
plain = true

[[credentials.fields]]
name = "PASSWORD"
title = "Password"

[[credentials.fields]]
name = "ACCESS_CLIENT_ID"
title = "Cloudflare Access client ID"
plain = true
optional = true
'''


def test_a_form_may_ask_for_each_value_in_its_own_field():
    """MB-912 (James, thread 40337 [49859]): a test login's sign-in page, email and password, each its own field,
    the URL shown as it's typed; the apps seal them together as one record of the item."""
    url, password, client_id = manifest(FIELDS).credentials[0].fields
    assert (url.name, url.value, url.plain, url.optional) == ("URL", r"https://\S+", True, False)
    assert (password.plain, password.optional, password.value) == (False, False, ".+")     # hidden unless said
    assert (client_id.plain, client_id.optional) == (True, True)
    assert manifest().credentials[0].fields == []                                           # one value, as before
    for old, new, why in (('name = "PASSWORD"', 'name = "URL"', "fields name 'URL' appears twice"),
                          ('name = "PASSWORD"', 'name = "password"', "name"),
                          ("value = 'https:", "value = '(https:", "isn't a regular expression"),
                          ("needed = 0", 'needed = 0\nvalue = ".+"', "has no value of its own"),
                          ("needed = 0", 'needed = 0\nplaceholder = "x"', "has no placeholder of its own"),
                          ("needed = 0", "needed = 0\nsign_in = true", "has no sign_in of its own")):
        with pytest.raises(ManifestError, match=re.escape(why)):
            manifest(FIELDS.replace(old, new, 1))
    many = FIELDS + "".join(f'\n[[credentials.fields]]\nname = "F{i}"\ntitle = "x"\n' for i in range(10))
    with pytest.raises(ManifestError, match="fields"):
        manifest(many)                                                                      # 13: at most 12


def test_a_forms_fields_reach_the_typed_node_hidden_unless_said():
    """What a node reports goes to the apps sanitised: every key there, and `plain` only when the node said true,
    so a field nobody marked plain is never shown as it's typed."""
    from messageboard.server.v1 import people
    from messageboard.server.v1.models import NodeOut
    from messageboard.typed.nodes import node_pb
    sent = [{"id": "login", "title": "Test login", "item": "browser.{label}", "needed": 0,
             "fields": [{"name": "URL", "title": "Sign-in page", "value": r"https://\S+", "plain": True},
                        {"name": "PASSWORD", "title": "Password", "plain": "yes"},
                        {"name": "", "title": "nameless"}, "junk",
                        {"name": "N" * 100, "title": "t" * 500, "optional": True}]},
            {"id": "account", "title": "Claude account", "item": "rota.{label}"}]
    login, account = people._credentials(sent)
    assert login["fields"][0] == {"name": "URL", "title": "Sign-in page", "value": r"https://\S+", "placeholder": "",
                                  "plain": True, "optional": False}
    assert login["fields"][1]["plain"] is False                       # only a real true shows what's typed
    assert len(login["fields"]) == 3 and len(login["fields"][2]["name"]) == 64 and login["fields"][2]["optional"]
    assert "fields" not in account
    n = NodeOut(id="node_1", name="air", online=True, extensions=[{"id": "browser", "credentials": [login, account]}])
    typed_login, typed_account = node_pb(None, n, agents={}).extensions[0].credentials
    url, password, _ = typed_login.fields
    assert (url.name, url.title, url.value, url.plain, url.optional) == ("URL", "Sign-in page", r"https://\S+", True,
                                                                         False)
    assert (password.name, password.plain) == ("PASSWORD", False)
    assert not typed_account.fields
