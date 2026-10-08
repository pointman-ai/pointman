# Terminals, signed by the person's device (B3, MB-269)

James, thread 2800 [3955]: terminals ship now, and this follows straight after. It closes the review's B3
(docs/dev/security-review-2026-10-07-terminals.md): today a node opens a shell, lets someone type into an
agent's pane, or presses an answer whenever core asks, because anyone holding the machine's public key
(core has it) can seal a terminal key. After this, only a request signed by a device the person approved
**on that machine** does any of those things. Core relays the signatures and can't make one.

It's the terminals half of "signed seals and pinned keys" (docs/dev/security-review-2026-10-04.md): the
same device keys, pinned the same way, later sign machine approvals and seals too.

## The pieces

### 1. Each app has a device key
- On first launch after this update, each app install makes a P-256 key in the Secure Enclave (iPhone, iPad,
  Apple-silicon Mac), with an access control that needs Face ID or Touch ID for every signature
  (`.biometryCurrentSet`; `.userPresence` where neither is set up). A Mac's key is `.userPresence` always,
  so whatever unlocks the Mac signs: Touch ID, its password or an Apple Watch. Touch ID is off while the lid
  is closed (MB-303; James, thread 649 [4543]). The private key never leaves the chip.
- The app registers its public key with core: `POST /v1/me/devices {name, key}` (person's paired-app token
  only). Core keeps device keys per person and shows them in Settings › Devices. Core stores and relays them;
  it can't sign with them.
- Its **fingerprint** (the first 16 hex of SHA-256 over the raw key, grouped XXXX-XXXX-XXXX-XXXX, as machine
  keys are shown today) appears in the app under Settings › This device.

### 2. Each node pins the devices allowed to drive it
- A node trusts a device only after the person approves it **on the machine itself**, never through core:
  `pointman-node allow --device <fingerprint>` at the machine's terminal. The node fetches the person's devices
  from core, finds the one with that fingerprint, and pins its key. Core can't add a device to a node: it
  could list a key of its own, but the person would have to type its fingerprint on the machine.
- Pinned devices live in node-allow.toml, the node's own file (owner-only):
  `devices = [{name = "James's iPhone", key = "…", fingerprint = "…", added = …}]`.
  `pointman-node allow --device-remove <fingerprint>` unpins one, and `pointman-node allow --devices` lists them.

### 3. What gets signed
Each signature is over a canonical byte string: JSON with sorted keys and no spaces, prefixed with
`pointman-sig-v1\n`. Every one carries `ws`, `machine`, `ts` (unix seconds) and a random 16-byte `nonce`.

| Request | Signed fields, beyond those |
|---|---|
| Open a terminal | `op: "terminal.open"`, `kind` (shell or session), `target` (the agent's pane, for a session), `sealed_key_sha256`, `open_id` (a random id the app picks; core passes it on and binds its terminal id to it) |
| Answer a question | `op: "session.answer"`, `question` (its id), `pane`, `key` (the option) |

**Keys on and off move inside the sealed channel.** Today `keys on` is a plaintext control message from
core. Once the open is signed, the terminal key provably came from the device, so control frames sealed
under it are as trustworthy as typing itself: `keys on`, `keys off`, `resize` and `close` become sealed
frames with their own seq. Core-sent plaintext controls are then refused, except a core-side `close`.

### 4. What the node checks
For a terminal open and for an answer, the node refuses unless every one of these holds:
1. The signature verifies against a pinned device key.
2. `machine` is this node's own name, and `ws` is its workspace.
3. `ts` is within 60 s of the node's clock, and the `nonce` hasn't been seen in the last 10 minutes.
4. The rest matches the job exactly: `kind`, `target`, `sha256(sealed_key)`, `open_id`; or `question`, `pane`, `key`.
5. The kind is allowed in node-allow.toml (as today).

Refusals are logged with the reason and the device fingerprint (never content) and answered to core as an
error, so the app says why ("this Mac doesn't know this iPhone: run `pointman-node allow --device …` on it").

### 5. Turning it on
- node-allow.toml gets `require_signed = ["shell", "keys", "answer", "session"]`. Once the node has a pinned
  device, `shell`, `keys` and `answer` are in that list by default, and `pointman-node allow --terminals` adds it.
- Watching a session read-only (`session`) also reveals the screen to whoever holds the key, so it joins the
  list once both apps sign opens. Until then a node may leave it out.
- There's no unsigned fallback for `shell`, `keys` or `answer` once it's on. A node with no pinned device
  keeps refusing those, as now.

### 6. The app checks the machine's key too
Core hands the app the machine key it seals to (`GET …/machines` `key`). A malicious core could hand over its
own key and sit in the middle. The app keeps the fingerprints the person approved (Machines › approve shows
the one the machine printed) and refuses to seal to a key whose fingerprint isn't one of them.

### 7. Core's part
- Device keys: `POST /v1/me/devices`, `GET /v1/me/devices`, `DELETE /v1/me/devices/{id}`; audited.
- Pass `signature`, `device` and the signed payload through `terminal.open` and `session.answer` unchanged.
- Keep B2: only tokens minted by pairing (paired apps) open terminals, answer questions or register devices.

## Tasks

| # | Task | Who | Size |
|---|---|---|---|
| S1 | Device keys in the apps: Secure Enclave key with biometry, register with core, show its fingerprint | ttyapp / loupe | ½ day |
| S2 | Core: device keys routes and table; pass signatures through; refuse plaintext keys-on | ttycore / shipwright | 2–3 h |
| S3 | Node: pinned devices (`pointman-node allow --device`), verify opens and answers (checks 1–5), sealed control frames, `require_signed` | ttynode | ½ day |
| S4 | Apps: sign opens and answers behind Face ID, send keys on/off/resize/close sealed, check machine keys against approved fingerprints | ttyapp | ½ day |
| S5 | Tests across all three: unsigned, wrong device, unpinned device, replayed nonce, stale `ts`, wrong machine or kind, mismatched `sealed_key` hash, plaintext keys-on, MITM machine key | each builder | with each task |
| S6 | James, once: on each machine, `pointman-node allow --device <fingerprint>` for each phone or Mac he'll use | James | 1 min per machine |

About a day and a half across the three, the apps being the longest.

## Not in this plan
- **The admin token agents can read.** `agent.toml`'s `admin_token` is James's; agents run as the same user and
  can read it. B2 stops it from opening terminals, but it can still do any other admin act. The fix is to keep
  it in the macOS Keychain behind a prompt, or to sign admin acts with a device key the same way. That's a
  separate task.
- Signed machine approvals and signed seals (the 4 Oct design, steps 2–5) reuse these device keys and come next.
