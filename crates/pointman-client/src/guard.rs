//! What a client may send (VEL-44: Pointman Next on James's own board). A client writes whatever it's asked unless
//! it's given [`Writes::None`] (only named reads go out) or [`Writes::Thread`] (named reads, and the writes that land
//! in that one thread).

/// What a [`crate::Client`] may write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Writes {
    /// anything (the node CLI's, and every client unless it's told otherwise)
    #[default]
    All,
    /// nothing: only the named reads go out, and a pairing code's trade for a token (CreateApp with no token)
    None,
    /// the named reads, and writes in this thread only (its id)
    Thread(String),
}
