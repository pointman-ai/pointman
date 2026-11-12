//! A call's sound on this Mac (docs/dev/call.md; Swift's Panes/CallSound.swift): the agents' voices played and the mic
//! sent, as Opus both ways. The feed (call_feed.rs) hands the sound card each voice packet in seq order and each flush,
//! and the card hands back the mic's packets and why the sound couldn't start. Tests never make the real one: they hand
//! the feed a stand-in (call_feed.rs's `Kit`), so no test touches the microphone.

use std::sync::Arc;

use next_board::call_room::Sound;

/// What the sound card hands back to the call.
pub(crate) struct Ends {
    /// one Opus packet of `up`, and when its first sample was captured (Unix ms)
    pub mic: Arc<dyn Fn(Vec<u8>, u64) + Send + Sync>,
    /// the sound couldn't start, or stopped: why, in a few words
    pub failed: Arc<dyn Fn(String) + Send + Sync>,
}

/// The sound card's side of a call: the real one, or a stand-in.
pub(crate) trait SoundCard: Send + Sync {
    /// one of the agents' Opus packets, in seq order
    fn voice(&self, seq: u64, opus: Vec<u8>);
    /// a barge-in: what's held through `through` goes (all of it without one), and anything older still coming
    fn flush(&self, through: Option<u64>);
    /// muted: nothing goes up
    fn set_muted(&self, on: bool);
    /// the call's over here: the mic and the voices stop
    fn stop(&self);
}

/// Makes a call's sound card for its `down` and `up`.
pub(crate) type MakeSound = Arc<dyn Fn(&Sound, &Sound, Ends) -> Arc<dyn SoundCard> + Send + Sync>;

/// No sound card yet: the call says so.
struct Quiet;

impl SoundCard for Quiet {
    fn voice(&self, _seq: u64, _opus: Vec<u8>) {}
    fn flush(&self, _through: Option<u64>) {}
    fn set_muted(&self, _on: bool) {}
    fn stop(&self) {}
}

/// The app's sound card.
pub(crate) fn maker() -> MakeSound {
    Arc::new(|_down: &Sound, _up: &Sound, ends: Ends| -> Arc<dyn SoundCard> {
        (ends.failed)(crate::calls::NO_SOUND.into());
        Arc::new(Quiet)
    })
}
