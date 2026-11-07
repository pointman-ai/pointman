//! A terminal's bytes, as the stream carries them (`term` frames with its id, then `term_ctl` when it ends), and the way
//! back for what you type. `Board::terminal_stream(id)` gives one; the fixture's is a canned session (`canned`).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// What comes on a terminal's stream, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum TermFrame {
    /// the program's output
    Bytes(Vec<u8>),
    /// the program has ended: its exit code. Nothing comes after it.
    Closed(i32),
}

/// Where a terminal's writes go: keys, pastes, the terminal's answers to the program's queries, and its grid. Called
/// from Ghostty's IO thread.
pub trait TermInput: Send + Sync {
    fn write(&self, bytes: &[u8]);
    fn resize(&self, cols: u16, rows: u16);
}

/// One terminal's stream: its frames as they come (read them on a thread of your own; it ends with `Closed`, or when
/// the board lets it go), and its input.
pub struct TerminalStream {
    pub frames: Receiver<TermFrame>,
    pub input: Arc<dyn TermInput>,
}

/// The fixture's agent session: what @velocity's Claude Code printed, colours and all, then whatever you type once
/// you take it over, echoed back (no program reads it). `written` is everything the terminal wrote, for tests.
pub fn canned() -> (TerminalStream, Arc<FixtureInput>) {
    let (tx, rx) = channel();
    for chunk in CANNED_SESSION {
        let _ = tx.send(TermFrame::Bytes(chunk.as_bytes().to_vec()));
    }
    let input = Arc::new(FixtureInput { echo: Mutex::new(tx), written: Mutex::new(vec![]), sizes: Mutex::new(vec![]) });
    (TerminalStream { frames: rx, input: input.clone() }, input)
}

/// The canned session's input: echoes what it's sent, as a line discipline would (a return starts a new line).
pub struct FixtureInput {
    echo: Mutex<Sender<TermFrame>>,
    pub written: Mutex<Vec<u8>>,
    pub sizes: Mutex<Vec<(u16, u16)>>,
}

impl TermInput for FixtureInput {
    fn write(&self, bytes: &[u8]) {
        self.written.lock().unwrap().extend_from_slice(bytes);
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            match b {
                b'\r' => out.extend_from_slice(b"\r\n"),
                0x7f => out.extend_from_slice(b"\x08 \x08"),
                // the terminal's own answers (device attributes, colour queries) aren't typing
                0x1b => return,
                _ => out.push(b),
            }
        }
        let _ = self.echo.lock().unwrap().send(TermFrame::Bytes(out));
    }

    fn resize(&self, cols: u16, rows: u16) {
        self.sizes.lock().unwrap().push((cols, rows));
    }
}

/// Recorded in chunks, as the stream delivered them.
pub const CANNED_SESSION: &[&str] = &[
    "\x1b[38;5;208m\u{2733}\x1b[0m \x1b[1mvel29-composer\x1b[0m \x1b[2m\u{00b7} ~/vel29/wt-vel29-composer\x1b[0m\r\n\r\n",
    "\x1b[1m> \x1b[0mVEL-45: the composer in Pointman Next\r\n\r\n",
    "\x1b[32m\u{25cf}\x1b[0m Read(\x1b[1mmacos-next/crates/next-reply/src/lib.rs\x1b[0m)\r\n",
    "  \x1b[2m\u{23bf}  Read 1212 lines\x1b[0m\r\n\r\n",
    "\x1b[32m\u{25cf}\x1b[0m Bash(\x1b[1mcargo test -p next-reply\x1b[0m)\r\n",
    "  \x1b[2m\u{23bf}  \x1b[0m   Compiling next-reply v0.0.0\r\n",
    "      Finished `test` profile [unoptimized + debuginfo] target(s) in 41.07s\r\n",
    "       Running unittests src/lib.rs\r\n",
    "     running 38 tests\r\n",
    "     test result: \x1b[32mok\x1b[0m. 38 passed; 0 failed; 0 ignored\r\n\r\n",
    "\x1b[32m\u{25cf}\x1b[0m Update(\x1b[1mmacos-next/crates/next-reply/src/lib.rs\x1b[0m)\r\n",
    "  \x1b[2m\u{23bf}\x1b[0m  Updated with \x1b[32m12 additions\x1b[0m and \x1b[31m3 removals\x1b[0m\r\n\r\n",
    "\x1b[38;5;208m\u{2733}\x1b[0m Pushing vel29/composer\u{2026} \x1b[2m(esc to interrupt)\x1b[0m\r\n",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canned_session_comes_in_order_then_echoes_typing() {
        let (s, input) = canned();
        let got: Vec<TermFrame> = s.frames.try_iter().collect();
        assert_eq!(got.len(), CANNED_SESSION.len());
        assert_eq!(got[0], TermFrame::Bytes(CANNED_SESSION[0].as_bytes().to_vec()));
        s.input.write("é\r".as_bytes());
        s.input.write(b"\x1b[?62c");
        assert_eq!(s.frames.try_recv().unwrap(), TermFrame::Bytes("é\r\n".as_bytes().to_vec()));
        assert!(s.frames.try_recv().is_err(), "the terminal's own answer isn't echoed");
        assert!(input.written.lock().unwrap().starts_with("é\r\x1b".as_bytes()), "everything written is kept, answers too");
    }
}
