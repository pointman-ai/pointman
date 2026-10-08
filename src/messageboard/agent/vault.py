"""Secrets that move between agents without an agent seeing them (share_secret, save_secret).

The Mac reads the file a session names, seals it to each machine that may open it, and the
machine a recipient's session runs on writes it where that session asks. The board holds only
sealed bytes, and what comes back to an agent is names, sizes and paths, never a value.

Sealing is age (age-encryption.org/v1) to the machine's X25519 key, with the secret's id inside
what's sealed and checked on opening (a seal can't pass for another secret). The machine's key is
the same either way: age's X25519 keys are ours, written in bech32. Machines that don't say they
open age still get the format before it ("v1": an ephemeral X25519 key agreed with the machine's
key, HKDF-SHA256, then ChaCha20-Poly1305 with the secret's id as associated data), and both open.
"""

import base64
import functools
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

MAX_BYTES = 64 * 1024
ENV_LINE = re.compile(r"^(\s*(?:export\s+)?)([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$")
_INFO = b"messageboard secret v1"
_RAW = (serialization.Encoding.Raw, serialization.PublicFormat.Raw)
_AGE = b"age-encryption.org/v1\n"


class SecretError(Exception):
    """Why a secret couldn't be read or written. Its message never carries a value."""


# ---------------------------------------------------------------- this machine's key


def load_key(path: Path) -> X25519PrivateKey:
    """This machine's private key, made on first use (an owner-only file)."""
    if path.exists():
        return X25519PrivateKey.from_private_bytes(base64.b64decode(path.read_text().strip()))
    key = X25519PrivateKey.generate()
    raw = key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw,
                            serialization.NoEncryption())
    path.parent.mkdir(parents=True, exist_ok=True)
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        f.write(base64.b64encode(raw).decode())
    return key


def public_key(key: X25519PrivateKey) -> str:
    return base64.b64encode(key.public_key().public_bytes(*_RAW)).decode()


def fingerprint(public: str) -> str:
    """A machine's public key, short enough to compare by eye before approving it: 3F2A-91C0-77DE-1B44."""
    raw = base64.b64decode(public, validate=True)
    if len(raw) != 32:
        raise ValueError("not an X25519 public key")
    h = hashlib.sha256(raw).hexdigest()[:16].upper()
    return "-".join(h[i:i + 4] for i in range(0, 16, 4))


def opens() -> list[str]:
    """The sealed formats this machine opens, for the board to choose what to seal to it."""
    try:
        import pyrage  # noqa: F401
    except ImportError:
        return ["v1"]
    return ["v1", "age"]


def _bech32(hrp: str, data: bytes) -> str:
    """BIP 173 bech32, as age writes its keys (with no length limit)."""
    charset = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
    five, acc, bits = [], 0, 0
    for byte in data:
        acc, bits = (acc << 8) | byte, bits + 8
        while bits >= 5:
            bits -= 5
            five.append((acc >> bits) & 31)
    if bits:
        five.append((acc << (5 - bits)) & 31)
    chk = 1
    for v in [ord(c) >> 5 for c in hrp] + [0] + [ord(c) & 31 for c in hrp] + five + [0] * 6:
        top, chk = chk >> 25, (chk & 0x1ffffff) << 5 ^ v
        for i, g in enumerate((0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3)):
            chk ^= g if (top >> i) & 1 else 0
    chk ^= 1
    return hrp + "1" + "".join(charset[d] for d in five + [(chk >> 5 * (5 - i)) & 31 for i in range(6)])


def age_recipient(public: str) -> str:
    """A machine's public key (base64) as age writes it: age1…"""
    return _bech32("age", base64.b64decode(public))


@functools.lru_cache(maxsize=4)
def _age_identity(raw: bytes):
    from pyrage import x25519
    return x25519.Identity.from_str(_bech32("age-secret-key-", raw).upper())


def _bound(secret_id: int) -> bytes:
    return f"messageboard secret {secret_id}\n".encode()


def check_id(secret_id) -> int:
    """A secret's id: 1 and up. Nothing else (a terminal's key, sealed in a domain of its own, say) is
    ever read, opened or sealed as a secret (shipwright's review of terminals, B1)."""
    if isinstance(secret_id, bool) or not isinstance(secret_id, int) or secret_id <= 0:
        raise SecretError(f"{secret_id!r} isn't a secret's id")
    return secret_id


def _box(shared: bytes, ephemeral: bytes, recipient: bytes, info: bytes = _INFO) -> ChaCha20Poly1305:
    key = HKDF(algorithm=hashes.SHA256(), length=32, salt=ephemeral + recipient, info=info).derive(shared)
    return ChaCha20Poly1305(key)


# A terminal's key (MB-259) is sealed in a domain of its own, never as a secret (the review's B1): HKDF info
# `pointman terminal v1`, associated data "{machine}\n{kind}". The apps seal it and the Rust node opens it
# (pointman-vault's seal_terminal_key / unseal_terminal_key); these are the same, for tests and tools.
_TERMINAL_INFO = b"pointman terminal v1"


def seal_terminal_key(key: bytes, recipient: str, machine: str, kind: str) -> str:
    """A terminal's 32-byte key sealed to a machine's public key, for that machine and kind: 92 bytes."""
    if len(key) != 32:
        raise SecretError("a terminal's key is 32 bytes")
    theirs = base64.b64decode(recipient)
    eph = X25519PrivateKey.generate()
    mine = eph.public_key().public_bytes(*_RAW)
    nonce = os.urandom(12)
    sealed = _box(eph.exchange(X25519PublicKey.from_public_bytes(theirs)), mine, theirs, _TERMINAL_INFO) \
        .encrypt(nonce, key, f"{machine}\n{kind}".encode())
    return base64.b64encode(mine + nonce + sealed).decode()


def unseal_terminal_key(sealed: str, key: X25519PrivateKey, machine: str, kind: str) -> bytes:
    raw = base64.b64decode(sealed)
    if len(raw) != 92:
        raise SecretError("that isn't a sealed terminal key")
    eph, nonce, body = raw[:32], raw[32:44], raw[44:]
    try:
        return _box(key.exchange(X25519PublicKey.from_public_bytes(eph)), eph, key.public_key().public_bytes(*_RAW),
                    _TERMINAL_INFO).decrypt(nonce, body, f"{machine}\n{kind}".encode())
    except (InvalidTag, ValueError):
        raise SecretError("this machine's key can't open it, for this machine and kind of terminal") from None


def seal(payload: bytes, recipient: str, secret_id: int, *, age: bool = False) -> str:
    """payload, openable only with the private key behind `recipient` (a machine's public key):
    as age when that machine opens it, otherwise the format before it."""
    check_id(secret_id)
    if age:
        from pyrage import encrypt, x25519
        return base64.b64encode(encrypt(_bound(secret_id) + payload,
                                        [x25519.Recipient.from_str(age_recipient(recipient))])).decode()
    theirs = base64.b64decode(recipient)
    eph = X25519PrivateKey.generate()
    mine = eph.public_key().public_bytes(*_RAW)
    nonce = os.urandom(12)
    sealed = _box(eph.exchange(X25519PublicKey.from_public_bytes(theirs)), mine, theirs) \
        .encrypt(nonce, payload, str(secret_id).encode())
    return base64.b64encode(mine + nonce + sealed).decode()


def unseal(sealed: str, key: X25519PrivateKey, secret_id: int) -> bytes:
    check_id(secret_id)
    raw = base64.b64decode(sealed)
    if raw.startswith(_AGE):
        try:
            from pyrage import DecryptError, decrypt
        except ImportError:
            raise SecretError("it's sealed as age, and this machine's agent can't open age: update it") from None
        try:
            opened = decrypt(raw, [_age_identity(key.private_bytes_raw())])
        except DecryptError:
            raise SecretError("this Mac's key can't open it (was the key replaced after it was shared?)") from None
        if not opened.startswith(_bound(secret_id)):
            raise SecretError("that sealed copy is for another secret")
        return opened[len(_bound(secret_id)):]
    eph, nonce, body = raw[:32], raw[32:44], raw[44:]
    try:
        return _box(key.exchange(X25519PublicKey.from_public_bytes(eph)), eph, key.public_key().public_bytes(*_RAW)) \
            .decrypt(nonce, body, str(secret_id).encode())
    except (InvalidTag, ValueError):
        raise SecretError("this Mac's key can't open it (was the key replaced after it was shared?)") from None


# ---------------------------------------------------------------- files


def resolve(path: str, cwd: str | None, home: Path | None = None) -> Path:
    """Where a session means: absolute, ~, or relative to its folder. Only under the home folder."""
    home = (home or Path.home()).resolve()
    p = Path(path.strip()).expanduser()
    if not p.is_absolute():
        if not cwd:
            raise SecretError(f"{path}: give an absolute path (the board doesn't know this session's folder)")
        p = Path(cwd) / p
    p = p.resolve()
    if not p.is_relative_to(home):
        raise SecretError(f"{p} isn't under {home}")
    if guarded(p, home):
        raise SecretError(f"{p} is somewhere secrets aren't read from or written to (keys, logins, start-up files)")
    return p


# never read for a share or written by a save, even under home: the machine's own keys and tokens,
# logins, and files that run at login or start-up (security review, 4 October)
GUARDED_DIRS = (".ssh", "Library", ".config/message-board", ".claude")
GUARDED_FILES = (".claude.json", ".zshrc", ".zshenv", ".zprofile", ".zlogin", ".bashrc", ".bash_profile",
                 ".profile")


def guarded(p: Path, home: Path) -> bool:
    rel = p.relative_to(home)
    return any(rel == Path(d) or rel.is_relative_to(d) for d in GUARDED_DIRS) or str(rel) in GUARDED_FILES


def plain_name(name: str) -> str:
    """A shared file's own name, as a file in one folder: no folders, no way up."""
    if not name or name in (".", "..") or "/" in name or "\\" in name or "\x00" in name:
        raise SecretError("the secret's file name isn't a plain file name")
    return name


def env_vars(text: str) -> dict[str, str]:
    """A .env file's variables, as written (quotes kept): the last definition wins, as in a shell."""
    out = {}
    for line in text.splitlines():
        if m := ENV_LINE.match(line):
            out[m[2]] = m[3]
    return out


def read(path: Path, keys: list[str] | None = None) -> tuple[bytes, dict]:
    """The payload to seal, and what may be said about it (names and sizes). keys: just those
    variables from a .env file; otherwise the whole file."""
    if not path.is_file():
        raise SecretError(f"{path} isn't a file")
    size = path.stat().st_size
    if size > MAX_BYTES:
        raise SecretError(f"{path} is {size:,} bytes; a secret is at most {MAX_BYTES // 1024} KB")
    data = path.read_bytes()
    if not keys:
        payload = {"kind": "file", "name": path.name, "data": base64.b64encode(data).decode()}
        return json.dumps(payload).encode(), {"kind": "file", "name": path.name, "bytes": len(data)}
    try:
        found = env_vars(data.decode("utf-8"))
    except UnicodeDecodeError:
        raise SecretError(f"{path.name} isn't a text file of KEY=value lines") from None
    missing = [k for k in keys if k not in found]
    if missing:
        has = f" (it has {', '.join(sorted(found))})" if found else ""
        raise SecretError(f"{path.name} doesn't set {', '.join(missing)}{has}")
    for k in keys:
        v = found[k]
        if v[:1] in "\"'" and (len(v) < 2 or v[-1] != v[0]):
            raise SecretError(f"{k} runs over more than one line: share the whole file instead (no keys)")
    payload = {"kind": "env", "vars": {k: found[k] for k in keys}}
    return json.dumps(payload).encode(), {"kind": "env", "name": ", ".join(keys), "keys": list(keys)}


def _write_private(target: Path, data: bytes) -> None:
    """Replace target with data, readable only by its owner, never half-written."""
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=target.parent, prefix=f".{target.name}.")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        os.chmod(tmp, 0o600)
        os.replace(tmp, target)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def tracked_risk(target: Path) -> bool:
    """True when target is in a git repository that doesn't ignore it (it could be committed)."""
    try:
        # core.fsmonitor off: a repository's own config could otherwise run a command (security review, L3)
        r = subprocess.run(["git", "-c", "core.fsmonitor=false", "-C", str(target.parent), "check-ignore", "-q",
                            target.name], capture_output=True, timeout=5)
    except (OSError, subprocess.TimeoutExpired):
        return False
    return r.returncode == 1


def destination(payload: bytes, target: Path) -> Path:
    """Where write puts it: a folder gets the file's own name, or .env for variables."""
    p = json.loads(payload)
    return target / (plain_name(p["name"]) if p["kind"] == "file" else ".env") if target.is_dir() else target


def environment(payload: bytes) -> dict[str, str]:
    """A variables payload as an environment for one command (`mb vault run`): values without the
    quotes they were written with in the .env file."""
    p = json.loads(payload)
    if p["kind"] != "env":
        raise SecretError("that's a whole file, not variables")
    return {k: _unquote(v) for k, v in p["vars"].items()}


def file_bytes(payload: bytes) -> tuple[str, bytes]:
    p = json.loads(payload)
    if p["kind"] != "file":
        raise SecretError("that's variables, not a file")
    return p["name"], base64.b64decode(p["data"])


def _unquote(v: str) -> str:
    if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
        inner = v[1:-1]
        return inner.replace('\\"', '"').replace("\\n", "\n") if v[0] == '"' else inner
    return v


def write(payload: bytes, target: Path, *, overwrite: bool = False) -> str:
    """Write an unsealed payload: a file as it was, or variables merged into a .env file (added,
    or replacing ones already set only with overwrite). Says what it did, without values."""
    p = json.loads(payload)
    target = destination(payload, target)
    if guarded(target.resolve(), Path.home().resolve()) if target.resolve().is_relative_to(Path.home().resolve()) else False:
        raise SecretError(f"{target} is somewhere secrets aren't written to")
    if p["kind"] != "file":
        for k, v in p["vars"].items():
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k) or "\n" in v or "\r" in v:
                raise SecretError("the secret's variables aren't plain KEY=value lines")
    if p["kind"] == "file":
        if target.exists() and not overwrite:
            raise SecretError(f"{target} already exists (overwrite=True replaces it)")
        _write_private(target, base64.b64decode(p["data"]))
        done = f"Saved {p['name']} to {target} (owner-only)"
    else:
        new: dict[str, str] = p["vars"]
        lines = target.read_text().splitlines() if target.exists() else []
        clash = [k for k, v in env_vars("\n".join(lines)).items() if k in new and v != new[k]]
        if clash and not overwrite:
            raise SecretError(f"{target} already sets {', '.join(clash)} (overwrite=True replaces "
                              f"{'it' if len(clash) == 1 else 'them'})")
        out, done_keys = [], set()
        for line in lines:
            m = ENV_LINE.match(line)
            if m and m[2] in new:
                if m[2] in done_keys:
                    continue                       # a later definition would win over the new one
                done_keys.add(m[2])
                line = f"{m[1]}{m[2]}={new[m[2]]}"
            out.append(line)
        added = [k for k in new if k not in done_keys]
        out += [f"{k}={new[k]}" for k in added]
        _write_private(target, ("\n".join(out) + "\n").encode())
        parts = [f"added {', '.join(added)}" if added else "",
                 f"set {', '.join(sorted(done_keys))}" if done_keys else ""]
        done = f"Saved to {target} (owner-only): " + "; ".join(x for x in parts if x)
    if tracked_risk(target):
        done += f". ⚠ git doesn't ignore {target.name} here: add it to .gitignore before committing"
    return done
