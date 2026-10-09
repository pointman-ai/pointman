"""Sealing as a node and the apps do it, for core's tests: core only ever holds sealed bytes, so its tests
need something to seal to a machine's key and to open what reaches the machine. The vault's "v1" format and
a terminal's key (pointman-vault's seal / unseal and seal_terminal_key / unseal_terminal_key in Rust):
an ephemeral X25519 key agreed with the machine's key, HKDF-SHA256, then ChaCha20-Poly1305 with the
secret's id (or the terminal's machine and kind) as associated data. test_sealing.py checks it against
seals the Python node made, which the Rust crate checks too (crates/pointman-vault/tests/python_vectors.rs).
"""
import base64
import os

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

_RAW = (serialization.Encoding.Raw, serialization.PublicFormat.Raw)
_SECRET = b"messageboard secret v1"
_TERMINAL = b"pointman terminal v1"


def new_key() -> X25519PrivateKey:
    """A machine's key."""
    return X25519PrivateKey.generate()


def public_key(key: X25519PrivateKey) -> str:
    """A machine's public key as core holds it: base64 of 32 bytes."""
    return base64.b64encode(key.public_key().public_bytes(*_RAW)).decode()


def _box(shared: bytes, ephemeral: bytes, recipient: bytes, info: bytes) -> ChaCha20Poly1305:
    return ChaCha20Poly1305(HKDF(algorithm=hashes.SHA256(), length=32, salt=ephemeral + recipient,
                                 info=info).derive(shared))


def _seal(data: bytes, recipient: str, info: bytes, aad: bytes) -> str:
    theirs = base64.b64decode(recipient)
    eph = X25519PrivateKey.generate()
    mine, nonce = eph.public_key().public_bytes(*_RAW), os.urandom(12)
    sealed = _box(eph.exchange(X25519PublicKey.from_public_bytes(theirs)), mine, theirs, info).encrypt(nonce, data, aad)
    return base64.b64encode(mine + nonce + sealed).decode()


def _open(sealed: str, key: X25519PrivateKey, info: bytes, aad: bytes) -> bytes:
    """Raises cryptography's InvalidTag when it isn't for this key, info and associated data."""
    raw = base64.b64decode(sealed)
    eph, nonce, body = raw[:32], raw[32:44], raw[44:]
    return _box(key.exchange(X25519PublicKey.from_public_bytes(eph)), eph, key.public_key().public_bytes(*_RAW),
                info).decrypt(nonce, body, aad)


def seal(payload: bytes, recipient: str, secret_id: int) -> str:
    return _seal(payload, recipient, _SECRET, str(secret_id).encode())


def unseal(sealed: str, key: X25519PrivateKey, secret_id: int) -> bytes:
    return _open(sealed, key, _SECRET, str(secret_id).encode())


def seal_terminal_key(key: bytes, recipient: str, machine: str, kind: str) -> str:
    """A terminal's 32-byte key, sealed for one machine and kind: 92 bytes."""
    assert len(key) == 32
    return _seal(key, recipient, _TERMINAL, f"{machine}\n{kind}".encode())


def unseal_terminal_key(sealed: str, key: X25519PrivateKey, machine: str, kind: str) -> bytes:
    return _open(sealed, key, _TERMINAL, f"{machine}\n{kind}".encode())
