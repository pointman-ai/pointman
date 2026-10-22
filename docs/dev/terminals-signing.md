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
  is closed (MB-303; James, thread 649 [4543]). The private key never leaves the chip. **Since N3** a key
  signs with no prompt while the device is unlocked ("No prompt per request", below).
- The app registers its public key with core: `POST /v1/me/devices {name, key}` (person's paired-app token
  only). Core keeps device keys per person and shows them in Settings › Devices. Core stores and relays them;
  it can't sign with them.
- Its **fingerprint** (the first 16 hex of SHA-256 over the raw key, grouped XXXX-XXXX-XXXX-XXXX, as machine
  keys are shown today) appears in the app under Settings › This device.

### 2. Each node trusts the network through one device it pins
- A node trusts the network through the one device `pointman init` pins: the network's first device, after
  the person checks its fingerprint at the machine. Core can't change that: it could list a key of its own,
  but the person checks the fingerprint there. Every other device is trusted through its signed joins back to
  that one ("One check per device", below); there's no pinning a device on one machine.
- The pinned device lives in node-allow.toml, the node's own file (owner-only):
  `devices = [{name = "James's MacBook Pro", key = "…", fingerprint = "…", added = …}]`.

### 3. What gets signed
Each signature is over a canonical byte string: JSON with sorted keys and no spaces, prefixed with
`pointman-sig-v1\n`. Every one carries `ws`, `machine`, `ts` (unix seconds) and a random 16-byte `nonce`.

| Request | Signed fields, beyond those |
|---|---|
| Open a terminal | `op: "terminal.open"`, `kind` (shell or session), `target` (the agent's pane, for a session), `sealed_key_sha256`, `open_id` (a random id the app picks; core passes it on and binds its terminal id to it); `command` for a shell that starts a program ("A shell that starts a program", below) |
| Answer a question | `op: "session.answer"`, `question` (its id), `pane`, `key` (the option) |
| Show a secret (thread 7431 [13773]) | `op: "secret.reveal"`, `name`, `to` (a one-time X25519 key, base64, that only this device holds). `machine` may be left out: core picks a machine that holds the secret |

**Keys on and off move inside the sealed channel.** Today `keys on` is a plaintext control message from
core. Once the open is signed, the terminal key provably came from the device, so control frames sealed
under it are as trustworthy as typing itself: `keys on`, `keys off`, `resize` and `close` become sealed
frames with their own seq. Core-sent plaintext controls are then refused, except a core-side `close`.

### 4. What the node checks
For a terminal open and for an answer, the node refuses unless every one of these holds:
1. The signature verifies against a pinned device key, or one that joined with a chain back to a pinned one
   ("How a node decides", below).
2. `machine` is this node's own name, and `ws` is its workspace.
3. `ts` is within 60 s of the node's clock, and the `nonce` hasn't been seen in the last 10 minutes.
4. The rest matches the job exactly: `kind`, `target`, `sha256(sealed_key)`, `open_id` and `command` (in both
   or in neither); or `question`, `pane`, `key`.
   A `secret.reveal` (node/src/reveal.rs) is checked the same way, `name` against the job's. Its `machine`, when it's
   there, must be this one. The node opens its seal of the secret and seals the payload to `to`: v1's layout, HKDF info
   `pointman secret reveal v1`, `"{name}\n{nonce}"` as associated data (pointman-vault's `seal_reveal`). Core passes
   `{sealed}` on, and can't open it. A payload replayed to another machine gets a seal only that device opens.
5. The node takes the kind (both kinds open on every node since James, thread 649 [12181]).

Refusals are logged with the reason and the device fingerprint (never content) and answered to core as an
error, so the app says why ("this device hasn't joined: let it in from James's Mac").

### 5. Turning it on
- node-allow.toml gets `require_signed = ["shell", "keys", "answer", "session"]`. Once the node has a pinned
  device, `shell`, `keys` and `answer` are in that list by default, and `pointman allow --require-signed` sets it.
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

### A shell that starts a program (EXT-16)
A shell can open running one line instead of a prompt, so Neovim opens in a folder (`nvim .`). The line is
`command`: one line of at most 1024 characters with no control characters (no newline or tab), a shell's
only. The node runs it as an interactive login shell would (`-zsh -i -c LINE`), and the terminal ends when it
does. It's the most a signature lets a terminal do, so:

- **The device signs it.** `command` goes in the open's payload, beside `folder`. A payload with no command
  opens a plain shell.
- **Core can't add, change or drop one.** Core refuses an open whose `command` isn't the signed one, and
  passes it to the node in `terminal.open`'s params. The node checks it again: the job's `command` and the
  payload's are the same line, or both absent (or null). Anything else is refused: "what D8B2-… signed
  doesn't match the request (command)". `driver` is checked the same way.
- **Never unsigned.** Core refuses an unsigned open with a command (400), and a node refuses one even where
  shells open unsigned (`require_signed` without `shell`).
- **Who sees it:** the terminal's row keeps it, `GET …/terminals?open=1` lists it, and the audit's target
  says it (`~/x: nvim .`). The node logs that a shell runs its signed command, never the line.

The app signs what its layout's pane says, as it does a `driver` ([agent-terminals.md](agent-terminals.md)),
so the pane should show the command before the person relies on it.

```json
{"op": "terminal.open", "ws": "ws_1", "machine": "studio", "kind": "shell", "handle": null, "folder": "~/x",
 "command": "nvim .", "open_id": "…", "sealed_key_sha256": "…", "ts": 1791800000, "nonce": "…"}
```

## Tasks

| # | Task | Who | Size |
|---|---|---|---|
| S1 | Device keys in the apps: Secure Enclave key with biometry, register with core, show its fingerprint | ttyapp / loupe | ½ day |
| S2 | Core: device keys routes and table; pass signatures through; refuse plaintext keys-on | ttycore / shipwright | 2–3 h |
| S3 | Node: pinned devices (`pointman devices add`), verify opens and answers (checks 1–5), sealed control frames, `require_signed` | ttynode | ½ day |
| S4 | Apps: sign opens and answers behind Face ID, send keys on/off/resize/close sealed, check machine keys against approved fingerprints | ttyapp | ½ day |
| S5 | Tests across all three: unsigned, wrong device, unpinned device, replayed nonce, stale `ts`, wrong machine or kind, mismatched `sealed_key` hash, plaintext keys-on, MITM machine key | each builder | with each task |
| S6 | James, once: on each machine, `pointman devices add <fingerprint>` for each phone or Mac he'll use | James | 1 min per machine |

About a day and a half across the three, the apps being the longest.

## One check per device: joining the network (N1–N5)

James, thread 1018 [7320], [7321]: a device is checked once, when it joins. After that every machine in the
network trusts it, with no Face ID or other prompt for each terminal, answer or permission. He picked
signed approvals over trusting core's list ([7707], [7802]), so a core that's broken into still can't add a
device. This replaces approving a device on each machine (D1–D3: the `device.allow` and `device.remove`
jobs and `POST`/`DELETE …/machines/{machine}/devices`), which are removed.

### Roots and joins
- **One network, never per machine** (James, 1018 [8579], [8580]): a device that's in works on every
  machine. Each machine trusts the network through its **first device**: the one device that's in without a
  join, which every other device's chain of joins leads back to (James's Mac). `pointman init` pins that
  device in node-allow.toml's `devices`, after the person checks its fingerprint; it's the only device a
  machine pins. `pointman devices add` doesn't pin anything: it lets a device into the network from this
  machine (James, [8605], [8628]). The apps never show machines beside a device: it's **In** or **Waiting**.
- **Nothing comes in by itself:** a device is in only once a person lets it in. On 12 Oct the first device's
  app let James's iPhone in once, automatically, as it was pinned by hand before this; that migration is
  gone from the apps (ttyapp, 8284 [8878]), so a device that's removed stays out until someone lets it in.
- **A join** is one device letting another in. It's signed by a device that's in already (a root on some
  machine, or joined itself) and kept by core:

  ```json
  {"op": "device.join", "ws": "ws_1", "device": "D8B2-3032-8BB5-B46F", "key": "<its public key, base64>",
   "name": "James's iPhone", "ts": 1791800000, "nonce": "<16 random bytes, as 32 hex>"}
  ```

  It's signed in the envelope of §3 (`pointman-sig-v1\n` + sorted JSON), but it has no `machine`: it holds
  on every machine. Unlike a request, it doesn't expire: `ts` and `nonce` are checked once, by core, when
  it's made.
- **A leave** takes a device out everywhere: `{"op": "device.leave", "ws", "device", "ts", "nonce"}`,
  signed by any of the same person's devices that's in, the leaving one included. Whatever it let in leaves
  with it, so a stolen phone can't keep in a device its thief added. The person lets their own back in.

### How a node decides
A signed request from device X (§4, check 1):
1. **X is a root here:** checked as before.
2. **Otherwise** the node asks core for X's chain: `GET /v1/node/devices/{fingerprint}/chain`. That's X's
   join, then its approver's join, and so on, until a join signed by one of this machine's roots (core
   knows them from its heartbeats). Core answers 404 when X isn't in, or no chain ends at this machine.
3. **The node checks every link:** the payload's `op` is `device.join`, its `ws` is this workspace, its
   `device` is the link's fingerprint, and its `key` hashes to that fingerprint. Its signature verifies
   under the approver's key: the next link's key, or for the last link, the root's pinned key. At most 8
   links, and no device twice.
4. **X is trusted** with its join's key for 60 s, then checked again. So a leave reaches every machine
   within a minute.

Core's word alone can't add a device: every link needs a signature from a device that's in, back to one
the machine pinned itself. What a broken-into core can do is hide a leave, so a lost device that's a root
somewhere should also be unpinned there (`pointman devices remove`).

### How it travels
1. A new device registers its key, as §1. Your other devices show it as **Waiting**: `GET /v1/me/devices`
   gives each one `state` (`root`, `joined` or `waiting`; the apps show the first two as **In**) and
   `approved_by`, and a change is a `device.updated` event. A new device that waits is also a push to your
   devices that take them (James, 1018 [8594]): "Let James's iPad in?", with `{"device": "dev_7"}` in its
   data so tapping it opens Let in. A key an app replaces on the same sign-in sends none.
2. On any device that's in, **Let in** signs `device.join` for a waiting one, after the device-owner check
   (Face ID, Touch ID or the passcode, below): `POST /v1/me/devices/{device}/join {signed}`. Core checks that
   the signer is one of the same person's devices that's in, that the signature verifies, and the `ts` and
   nonce, then keeps it and audits it.
3. **Remove** signs `device.leave`: `POST /v1/me/devices/{device}/leave {signed}`. Core takes out that
   device and every join that hangs from it, and audits it.

### Letting in asks who you are; nothing else does (James, 1018 [8603])
- **On a phone or Mac:** **Let in** and **Remove** ask Face ID, Touch ID or the device's passcode first
  (LocalAuthentication's device-owner check), then sign with no further prompt. Terminals, answers and
  permissions never ask.
- **On a machine:** `sudo pointman devices add <device>` (a fingerprint or a name). sudo's password, or
  Touch ID where the Mac's sudo takes it, is the check.

### Machines in the network
Any device **or machine** that's in can let a new device in (James, 1018 [8588]).
- **A machine's own key:** a P-256 key in the device format, made by `sudo pointman machine key` (which
  `pointman init` runs). It's kept where only root reads it: `/Library/Application Support/Pointman/machine-sign.key`
  on a Mac, `/etc/pointman/machine-sign.key` on Linux, 0600, owned by root. Agents run as the user, so they
  can neither read it nor sign with it; only `sudo` can.
- **It joins once, like a device:** the node registers its public half as one of its owner's devices, kind
  `machine`, named after the machine (`POST /v1/node/devices {name, key}`, node token). It waits, the owner's
  devices get the push ("Let studio in?"), and one Let in takes it in.
- **Letting in from it:** `sudo pointman devices add <device>` signs `device.join` with the machine's key
  and sends `POST /v1/node/devices/{device}/join {signed}` (node token). Core checks that the signer is this
  node's own machine key and that it's in, then keeps the join as from any device. Chains run through
  machines as through devices: a node checks keys, not kinds.
- **The apps** list machines among your devices, as **In** or **Waiting**, with Let in and Remove as for any
  device.

### No prompt per request
§1's keys asked for Face ID or Touch ID for every signature. Now a key signs without asking while the device
is unlocked (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, no biometry flag): the device's own lock is the
check. An app whose key needs biometry makes a new one when it updates, and the old key lets the new one in
(`device.join` with `"replaces": "<the old key's fingerprint>"`, one last prompt), so a device that was in stays
in. Core moves the old record's panes and settings to the new one only for such a join, on the same sign-in:
two devices can share a sign-in (James's Mac and iPhone do), and one letting the other in replaces nothing. That matters most for a root: if every
device's key were replaced and left waiting, none would be in to let the others in. The old key isn't
removed (a leave would take its joins with it); it's never used again.

### What a device that isn't in is told
"James's iPhone (D8B2-…) hasn't joined: let it in from James's Mac (Settings › Devices)". On a machine with
no root yet: "run `pointman init` on studio".

### Tasks

| # | Task | Who | Size |
|---|---|---|---|
| N1 | Node: the chain asked for and checked (signed.rs) for terminals, answers and permissions, kept 60 s; refusals that name a device that's in; `device.allow` and `device.remove` removed | shipwright | ½ day |
| N2 | Core: joins and leaves on `devices`, `POST …/join` and `…/leave`, the chain route for nodes, `state`/`approved_by`/`roots_on` in `GET /v1/me/devices`, `device.updated`; D2's routes removed | a helper | ½ day |
| N3 | Apps: Settings › Devices with **Let in** and **Remove**, a card when one of yours is waiting, keys that sign with no prompt; **Trust on …** removed | ttyapp | ½ day |
| N4 | CLI: `pointman devices` shows who's in and the roots here; `pointman init` pins one device | pm-cli | 1 h |
| N5 | Tests: chains of 1–3 links pass; a wrong `ws`, a key that isn't the fingerprint's, a bad signature, a chain that doesn't end at a root, a loop, or 9 links fail; a leave takes its joins with it; core refuses a join signed by another person's device or by one that's waiting | each | with each |

## Not in this plan
- **The admin token agents can read.** `agent.toml`'s `admin_token` is James's; agents run as the same user and
  can read it. B2 stops it from opening terminals, but it can still do any other admin act. The fix is to keep
  it in the macOS Keychain behind a prompt, or to sign admin acts with a device key the same way. That's a
  separate task.
- Signed machine approvals and signed seals (the 4 Oct design, steps 2–5) reuse these device keys and come next.
