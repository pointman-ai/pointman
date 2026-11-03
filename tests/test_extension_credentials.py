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
