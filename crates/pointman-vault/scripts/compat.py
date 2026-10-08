"""Python's vault and the Rust one open each other's seals, in both formats (run from the repo root:
uv run python crates/pointman-vault/scripts/compat.py)."""
import os, subprocess, tempfile
from pathlib import Path
from messageboard.agent import vault

ex = ["cargo", "run", "-q", "--manifest-path", "crates/pointman-vault/Cargo.toml", "--example", "compat", "--"]
rust = lambda *a, data=b"": subprocess.run(ex + list(a), input=data, capture_output=True, check=True).stdout
d = Path(tempfile.mkdtemp())
pykey = vault.load_key(d / "py.key")
rs_key_path = d / "rs.key"
rs_pub = rust("pub", str(rs_key_path)).decode()
py_pub = vault.public_key(pykey)
payload = os.urandom(40)
ok = []
for fmt in ("v1", "age"):
    # Rust seals for the Python machine; Python opens it
    sealed = rust("seal", py_pub, "42", fmt, data=payload).decode()
    ok.append(("rust→python", fmt, vault.unseal(sealed, pykey, 42) == payload))
    # Python seals for the Rust machine; Rust opens it
    sealed = vault.seal(payload, rs_pub, 42, age=(fmt == "age"))
    ok.append(("python→rust", fmt, rust("unseal", str(rs_key_path), "42", data=sealed.encode()) == payload))
# the same key loads the same in both (Rust reads the Python-made key file)
ok.append(("key file", "-", rust("pub", str(d / "py.key")).decode() == py_pub))
ok.append(("fingerprint", "-", rust("fp", py_pub).decode() == vault.fingerprint(py_pub)))
for row in ok:
    print(*row)
assert all(r[2] for r in ok)
print("all compatible")
