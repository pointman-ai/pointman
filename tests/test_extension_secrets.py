"""Vault secrets for an extension on a node (MB-106, thread 2255 [2689]): its manifest names them, or a prefix
(`rota.*`), and the node lists and opens only what that covers. The manifest's part is here; core's
(`/v1/node/vault`) is in test_v1, and the node's in the Rust node."""

import pytest

from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL

SECRETS = '\n[permissions]\nsecrets = ["accounts.*", "shared-key"]\n'


def test_the_manifest_names_secrets_or_a_prefix():
    perms = parse(MINIMAL + SECRETS).permissions
    assert perms.allows_secret("accounts.work") and perms.allows_secret("shared-key")
    assert not perms.allows_secret("accounts") and not perms.allows_secret("accounts.") \
        and not perms.allows_secret("other.work") and not perms.allows_secret("shared-key.x")
    for bad in ("*", "accounts*", "Accounts.*", "a.*.b"):
        with pytest.raises(ManifestError, match="permissions.secrets"):
            parse(MINIMAL + SECRETS.replace('"accounts.*"', f'"{bad}"'))
