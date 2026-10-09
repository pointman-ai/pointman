"""Core's tests seal as the nodes and apps do (tests/sealing.py): it opens what the Python node's vault sealed
before it went (MB-355), the same seals crates/pointman-vault/tests/python_vectors.rs opens in Rust, and core
says the same fingerprint for that key."""
import base64

import pytest
from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey

from messageboard.server import terminals, vault
from tests import sealing

KEY = X25519PrivateKey.from_private_bytes(bytes(range(1, 33)))
PUBLIC = "B6N8vBQgk8i3VdwbEOhstCY3StFqqFPtC9/AsrhtHHw="
PAYLOAD = b'{"kind":"env","vars":{"API_KEY":"python-node-vector"}}'
SEALED_V1 = ("9f416jz7MjvfjKLBVhPAOLqt11fNhjm4JuEWR9VgZAk6eSE5+Mu+W6Afpn2sqANvd5ajYUXzkThhFeRP3bhdMzMtyLiawLhpOnSpT+"
             "pmnUHPn5Fn9SArtsCNfAcbGdDrxRx6W4xs1Ulo0SLUr2CRTwry")
SEALED_TERMINAL = ("k4QRkAvUhQIyTa40YU26QuoL70dkpF/UJdD1zNuyZ2HlMZuYFkavVcRDUpDqeL8WzPgD0Ur6s1RheoBvZVE6h85tHxurBoxv"
                   "GZdUhtjmWbcnHgRWnJmq6cf3YZM=")


def test_it_opens_what_the_python_node_sealed():
    assert sealing.public_key(KEY) == PUBLIC
    assert vault.fingerprint(PUBLIC) == "AAA8-FFF7-03B5-0B22"
    assert sealing.unseal(SEALED_V1, KEY, 42) == PAYLOAD
    with pytest.raises(InvalidTag):
        sealing.unseal(SEALED_V1, KEY, 43)                    # bound to its secret
    assert sealing.unseal_terminal_key(SEALED_TERMINAL, KEY, "mac-m4", "shell") == bytes(range(100, 132))
    with pytest.raises(InvalidTag):
        sealing.unseal_terminal_key(SEALED_TERMINAL, KEY, "nixos", "shell")


def test_what_it_seals_opens_and_has_cores_shape():
    other = sealing.new_key()
    assert sealing.unseal(sealing.seal(b"x", sealing.public_key(other), 7), other, 7) == b"x"
    sealed = sealing.seal_terminal_key(bytes(32), sealing.public_key(other), "m", "shell")
    assert len(base64.b64decode(sealed)) == terminals.SEALED_KEY_BYTES and terminals.sealed_key_ok(sealed)
    assert sealing.unseal_terminal_key(sealed, other, "m", "shell") == bytes(32)
