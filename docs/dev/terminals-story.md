# How terminals were built: choices, architecture and the code that matters

James, thread 6653 [7701]: one page on how terminals were developed, why they are shaped the way they
are, and the code to read first. The interface itself, every field and limit, is in
[terminals.md](terminals.md). This page is the story and the map. It describes `main` plus the branches
merging now (`ttydirect/resume`, `pmcli/attach-resume`, `ttydirect/drive`), as of 11 October.

## What it does

From the iPhone, iPad or Mac app, an owner can:

- **answer an agent's question** (a permission prompt in a resident session) with a tap on a card;
- **watch an agent's session** live, read-only, and take the keys to type in it;
- **open a shell** on any of their machines, in any folder the machine allows;
- **let an agent drive a shell** they opened: read its screen, and type in it if they allow that too.

A terminal survives the network changing under it, the node being upgraded and core being redeployed,
and its keystrokes take the fastest path there is.

## Timeline

| When | What | Where |
|---|---|---|
| 7 Oct | Questions as cards, sealed terminals relayed through core, the node's PTYs | MB-259 epic; core MB-264, node MB-263, apps MB-265 |
| 7 Oct | Security review: 6 blockers (B1–B6), all fixed before merge | MB-259 (the review isn't published) |
| 7–8 Oct | Signed by the device: a Secure Enclave key per app, pinned on each machine | MB-269 to MB-274, [terminals-signing.md](terminals-signing.md) |
| 8 Oct | Many terminals per Mac window, terminals in panels, the Mac's key without Touch ID | 08738e45, 30caee59, 7a72071b |
| 10 Oct | **Direct paths** phase 1: a listener on the home network, acks and in-order delivery | 4d009406, ce6d15f3, fdfbcff7 |
| 10 Oct | Rust 1.98 everywhere (Mac, Docker, nixos), for iroh | 5ac120b0 |
| 10 Oct | **iroh**: a direct path from anywhere, through NATs, or a relay when it can't | 68dfb719, 9ef7f935 |
| 10–11 Oct | **Resume**: a terminal outlives its node's upgrade and core's restart | bba94ab3, f9faa1ab, 64f5c74f |
| 11 Oct | **Drive**: an agent reads or types in a shell the person lets it into | 569e3c02 (Panel Control, thread 7347) |

## The architecture in one picture

```text
  app (iPhone/iPad/Mac)                         core                          node (the machine)
  ─────────────────────                         ────                          ──────────────────
  Face ID / device key ── POST /terminals ──▶  checks the owner       ──▶   terminal.open job
  fresh 32-byte key,      {sealed_key,         records, audits;             unseals the key with the
  sealed to the machine    signed}             passes the signature         machine's vault key; checks
                                               on; can't open the key       the device signature itself
                                                                                    │
                                                                            keeper process ── PTY ── login shell
                                                                            (holds key + epoch,
                                                                             outlives the node)

  frames: ChaCha20-Poly1305 under the terminal key, seq-numbered, the same bytes on every path
    1. same machine:  ws://127.0.0.1:7744/term ───────────────────────────▶ node's direct listener
    2. same network:  ws://192.168.x.y:7744/term ─────────────────────────▶ node's direct listener
    3. anywhere:      iroh (QUIC, hole-punched, else n0 relay) ───────────▶ node's iroh endpoint
    0. fallback:      core's stream ─▶ core's Relay (passes bytes, never reads them) ─▶ node's stream
```

Core is the **control plane**: it decides who may open a terminal, records it, audits it and closes it.
It is never the **data plane's** trusted party: it relays sealed frames it cannot read, and once a direct
path attaches, it doesn't see the frames at all.

## The choices, and why

### 1. End-to-end sealed, from day one

**Choice:** the app makes a fresh 32-byte key per terminal and seals it to the machine's vault key (the
same sealing as `/secrets add`). Frames are ChaCha20-Poly1305 with a nonce made of the direction and a
per-direction counter.

**Why:** core runs on a server and its database and logs are the riskiest place for a shell's
contents. With the key sealed to the machine, core can route frames but never read them, and the same
property is what later made any path (a café's Wi-Fi, a public relay) safe to use without TLS.

**Cost:** core can't help with anything that needs the content (search, recording). That was accepted.

### 2. The device signs, not core (B3)

**Choice:** after the review, opening a terminal, answering a question and approving another device
need a signature from a device key the person pinned **on that machine** (`pointman devices add
<fingerprint>`). Core passes it on unchanged, and only the node checks it, so core can't make one or
let one through.

**Why:** the review's B3: anyone who could make core send `terminal.open` (a stolen token, a bug, core
itself compromised) could get a shell. Now that takes the person's device too.

### 3. Paths of its own: through core is the slow road

**Choice:** once core has opened a terminal, the app attaches a direct path, and frames go there. Core
stays as the fallback, until iroh is everywhere.

**Why:** through core, each keystroke's echo crossed the internet four times: about **400 ms** from
James's home to the server and back. Typing felt broken. On the home network a direct path is a few
milliseconds.

**How the paths were ordered:** loopback first (instant failure if nothing listens), then the home
network and iroh raced, keep whichever attaches first.

### 4. One conversation over many paths: seq, acks, and a 2 s hold

**Choice:** every path carries the same sealed frames with the same `seq` counters. A receiver delivers
in order, holds a frame that arrives early for up to 2 s, and drops duplicates. On direct paths each
side acks what it has every 200 ms, and a sender keeps unacked frames to resend on the next path.

**Why:** a time window alone (ttyapp's first idea: resend the last 2 s) loses frames when Wi-Fi stalls
silently for longer than that, which it often does. Acks make "nothing lost" a property, not a hope.
shipwright picked acks in thread 6653.

**The guard rails that came out of reviews:**
- at most 1 MiB or 1,024 frames unacked, and output pauses at half of that, so `cat` of a big file
  can't kill a healthy path;
- a path is dead when its acks stop **moving** for 5 s (not when its oldest frame is old: a slow path
  that keeps acking is slow, not dead);
- a terminal that ends **drains first**: its unacked tail goes again through core before `closed`;
- a gap skipped after 2 s is shown ("some output was lost") and the program is made to redraw with a
  resize one row smaller and back (a resize to the same size sends no SIGWINCH).

### 5. Prove the key before anything flows

**Choice:** every path starts with a challenge-response under an **attach key** derived from the
terminal's key (HKDF, its own label), both ways. No TLS.

**Why:** the frames are sealed already, so TLS would only hide resizes and closes. What a path needs is
that only the two key holders can attach, and a mutual HMAC proof does exactly that, with a key that is
never the one frames are sealed with.

### 6. iroh for "anywhere else"

**Choice:** iroh 1.3 (QUIC with hole punching, n0's relays when punching fails), ALPN
`pointman/term/1`, one bidirectional stream per terminal carrying the same messages, one per line.

**Why:** a phone on cellular can't reach a laptop behind a home router. iroh gets a direct UDP path
through most NATs and falls back to a relay, and since frames are sealed, the relay sees nothing.

**Cost:** +9.4 MB on the node binary and a Rust bump to 1.98 (iroh needs 1.91). shipwright moved
everything (Mac, Docker image, nixos) to 1.98 at once so nobody builds on a different compiler.

**Hardened before merge**, because anyone with the node's ID can reach the endpoint before attaching: no
unidirectional streams or datagrams, at most 8 streams a connection, small windows, a cap on connections,
5 s to attach, and the portmapper (UPnP, PCP, NAT-PMP) off so no port is opened on the router.

### 7. Resume: the shell outlives the node

**Choice:** each shell's PTY is held by a **keeper**, a small process of its own (`pointman
term-keep`) that outlives the node. The next node adopts the keepers it finds and claims the terminals
from core within 60 s; the apps show "away" meanwhile. Each resume starts a new **epoch** with a new key
derived from the terminal's key, and both sides count `seq` from 0 again.

**Why:** upgrading a node used to close every terminal and make James open them again with Face ID in a
new shell (thread 1018 [6661]). The epoch rule exists because with ChaCha20-Poly1305 a reused nonce gives
the contents away: a restarted node must never seal under the same key from `seq` 0 again.

**The keeper is the one place the key lives** while the node is gone, in memory only, never on disk
(the machine's key is a plain file any same-user process can read). The review then asked: who may talk
to a keeper? Agents run as the same user, so socket permissions aren't enough:
- **macOS:** the peer's code signature must meet the node's designated requirement, so the next version
  signed by the same team passes, and nothing else does;
- **Linux:** `SO_PEERCRED`, the same uid, and `/proc/<pid>/exe` must be the file at the node's path
  **as it is when the node connects**, so an update that moves a new file in passes.

This is why the nixos home-manager module starts the node from the profile's stable path, not the Nix
store path: a store path changes every rebuild and would orphan every terminal (6653 [7034]).

### 8. An agent drives only what the person grants

**Choice:** the grant to read a shell, or to type in it too, rides in the signed open (`driver`,
`driver_until`, `driver_mode`, each signed) or a sealed control inside the frames. It lasts an hour, at
most 8, renewed while used. The agent gets `terminal.drive`: `read` the screen (a vt100 model with 1000
lines of scrollback), `wait` for a pattern (at most 50 s), `send` text and keys.

**Why:** core can neither add a driver nor widen one, because it can't sign or seal. The person's device
is the only thing that can let an agent in.

## The code that matters

### Sealing a frame (`node/src/terminals.rs`)

The nonce is the direction and the counter, so the two directions can never collide, and a receiver
drops anything at or below the last `seq` it took.

```rust
pub fn nonce(direction: u32, seq: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&direction.to_be_bytes());
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n
}

pub fn seal(&self, direction: u32, seq: u64, plain: &[u8]) -> String {
    let sealed = self.0.encrypt(Nonce::from_slice(&nonce(direction, seq)), plain).expect("sealing never fails");
    B64.encode(sealed)
}
```

### A new key per epoch (`node/src/terminals.rs`)

```rust
pub fn epoch_key(key: &[u8; 32], epoch: u32) -> [u8; 32] {
    if epoch == 0 {
        return *key;
    }
    let mut info = b"pointman-term-epoch-v1".to_vec();
    info.extend_from_slice(&epoch.to_be_bytes());
    let mut out = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(None, key).expand(&info, &mut out).expect("32 bytes is HKDF-SHA256's to give");
    out
}
```

### Proving the key to attach a path (`node/src/direct.rs`)

```rust
/// HMAC-SHA256 under the attach key of `side ‖ challenge ‖ id` (`side` is `app` or `node`).
pub fn proof(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str) -> [u8; 32] {
    mac(attach, side, challenge, id).finalize().into_bytes().into()
}

/// Whether `given` is that proof (compared in constant time).
pub fn proof_checks(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str, given: &[u8]) -> bool {
    mac(attach, side, challenge, id).verify_slice(given).is_ok()
}
```

### No browser can reach the listener (`node/src/direct.rs`)

Only a browser sends `Origin`, so refusing it keeps every web page off port 7744.

```rust
let only_term = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
    let refused = if req.headers().contains_key("origin") {
        StatusCode::FORBIDDEN
    } else if req.uri().path() != "/term" {
        StatusCode::NOT_FOUND
    } else {
        return Ok(resp);
    };
    // …
};
```

### In order, whichever path a frame came by (`node/src/terminals.rs`)

```rust
fn take(self: &Arc<Self>, term: &Arc<Term>, seq: u64, data: &str, direct: bool) -> bool {
    let mut inbox = term.inbox.lock().unwrap();
    if seq < inbox.next || inbox.held.contains_key(&seq) {
        return true; // came again or late: dropped
    }
    let Some(bytes) = term.crypt.read().unwrap().sealer.open(TO_NODE, seq, data) else {
        // someone else's frame: through core the terminal closes; on a direct path, only that path goes
        if !direct { self.close(&term.id, "a frame that doesn't open with its key", true); }
        return false;
    };
    inbox.held.insert(seq, (Instant::now(), bytes));
    self.deliver_ready(term, &mut inbox); // next, next+1, … while there's no gap
    // a gap still open after HOLD (2 s) is skipped by a sweep
    true
}
```

### iroh, bounded before anyone attaches (`node/src/irohpaths.rs`)

```rust
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(STREAMS_EACH))   // 8
        .stream_receive_window(VarInt::from_u32(STREAM_WINDOW))         // 256 KiB
        .receive_window(VarInt::from_u32(CONNECTION_WINDOW))            // 2 MiB
        .datagram_receive_buffer_size(None)
        .build()
}

let endpoint = builder
    .portmapper_config(PortmapperConfig::Disabled) // never a port opened on the router
    .transport_config(transport())
    .secret_key(key)                               // ~/.config/pointman/iroh.key
    .alpns(vec![ALPN.to_vec()])                    // pointman/term/1
    .bind()
    .await?;
```

### Who may talk to a keeper, on Linux (`node/src/termkeep.rs`)

```rust
pub fn check(&self, fd: RawFd) -> Result<(), String> {
    let cred = cred(fd)?; // SO_PEERCRED
    if cred.uid != self.uid {
        return Err(format!("user {}, not {}", cred.uid, self.uid));
    }
    let want = match &self.exe {
        Exe::Any => return Ok(()),   // a node adopting a keeper: a fake keeper learns nothing
        Exe::Ours(id) => *id,        // a node checking a keeper it just started
        Exe::At(p) => file(p)?,      // a keeper checking the node: the file at its path *now*
    };
    if file(Path::new(&format!("/proc/{}/exe", cred.pid)))? != want {
        return Err("not this program".into());
    }
    Ok(())
}
```

## Where everything is

| Piece | Code |
|---|---|
| Core: questions, records, the Relay, closing | `src/messageboard/server/terminals.py`, routes in `server/v1/terminals.py`, frames in `server/stream.py` |
| Node: open, PTYs, sealing, ordering, acks, drive | `node/src/terminals.rs` |
| Node: the home-network listener and the attach | `node/src/direct.rs` |
| Node: iroh | `node/src/irohpaths.rs` |
| Node: keepers (resume) | `node/src/termkeep.rs` |
| CLI: a terminal in your own terminal | `node/src/cli/attach.rs` (`pointman attach`) |
| Apps: the terminal view, paths, signing | `ios/` (ttyapp's work; [apps.md](apps.md)); the Mac app's: `macos-next/crates/next-terminal` ([next-terminals.md](next-terminals.md)) |
| Tests | `tests/test_terminals.py` (core), `node/tests/terminals.rs`, `termkeep.rs`, `attach.rs` |

## Who built it

shipwright wrote the plan and the security review, then designed direct paths and resume and built
their core halves. ttycore built core's terminals (MB-264). ttynode then ttydirect built the node
(the listener, iroh, resume, drive), with ttykeep on the keeper. ttyapp built the apps' terminals, paths
and signing; loupe reviewed the apps. pm-cli built `pointman attach`, and irohnix ran the Linux test
suites and set up nixos. Most of the discussion is in threads 2800 (terminals), 6216 and 6653 (the
fastest path) and 1018 (resume).

## Still open

- **nixos's firewall:** port 7744 is closed until the rule in 6653 [6714] is in James's configuration.
  Until then nixos uses iroh or core.
- **The relay through core goes** once every app and node has iroh, so a terminal always has a path of
  its own.
- **One check per device** (James, 1018 [7320], [7321]): a device approved once is trusted by every machine,
  with no Face ID per terminal. Today each machine keeps its own list (`pointman devices add`). How a machine
  knows a device joined (signed approvals, or core's word) is James's pick in 1018 [7707].
