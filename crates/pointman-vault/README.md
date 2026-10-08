# pointman-vault

The Pointman vault for the Rust node: the same sealed formats and files as today's Python node
(`src/messageboard/agent/vault.py`), so a secret sealed by either opens with the other.

- **Sealing:** age (age-encryption.org/v1) to the machine's X25519 key, with the secret's id inside
  what's sealed and checked on opening; or, for machines that don't open age yet, "v1" (an ephemeral
  X25519 key agreed with the machine's key, HKDF-SHA256, ChaCha20-Poly1305 with the secret's id as
  associated data). `seal`, `unseal`, `opens`.
- **The machine's key:** `MachineKey::load` reads or makes the owner-only key file the Python node
  uses (base64 of 32 bytes); `public_key`, `fingerprint` and `age_recipient` give its public forms.
- **Files:** `read` makes the payload from a whole file or some `.env` variables; `write` puts it
  back, merging variables into a `.env` file; `environment` gives variables for one command; paths
  stay under the home folder (`resolve`). No error carries a value.

## Checked

- `cargo test`: both formats, the id check, another machine's key, `.env` merging, owner-only files,
  paths under home.
- `uv run python crates/pointman-vault/scripts/compat.py` (from the repo root): Rust seals and Python opens,
  Python seals and Rust opens, in both formats; the same key file and fingerprint in both.
- `cargo clippy --all-targets -- -D warnings`.
