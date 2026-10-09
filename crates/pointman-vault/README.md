# pointman-vault

The Pointman vault for the Rust node: the same sealed formats and files the Python node had (its
`agent/vault.py` went in MB-355), so a secret it sealed still opens.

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
- `tests/python_vectors.rs`: what the Python node's vault made before it went (its key file, public key,
  fingerprint and age recipient, a secret sealed in both formats, a terminal's key) loads and opens the
  same. Core's tests seal with the same vectors checked (tests/test_sealing.py).
- `cargo clippy --all-targets -- -D warnings`.
