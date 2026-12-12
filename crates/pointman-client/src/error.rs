/// Why a call or an event has no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The method or its request isn't one of the API's, or the client isn't set up (no roots, a bad URL).
    Request(String),
    /// Core couldn't be reached (the call was not sent, or its answer didn't come).
    Network(String),
    /// Core answered with an error (/v1's `{"error": {"code", "message"}}`). `more`: the error object's other fields
    /// (a file's `problems`, a conflict's `revision`), as an object; Null when there are none.
    Status { status: u16, code: String, message: String, more: serde_json::Value },
    /// Core's answer isn't the method's response.
    Decode(String),
    /// Core refused the token (401, 403 or a close 4401/4403): trying again won't help.
    Refused(String),
    /// The events stream broke; it reconnects.
    Stream(String),
    /// The events stream was too far behind to replay: reload what it shows; it follows from this event on.
    Gap(String),
    /// Not sent: the client may not write it (guard.rs's [`crate::Writes`]). Nothing left the machine.
    Withheld(String),
    /// A pinned board ([`crate::Client::pinned`]) answered with another key: nothing was sent, and nothing will be until
    /// it's paired again. Never a reason to try the system's roots instead.
    KeyChanged(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Request(m) | Error::Network(m) | Error::Decode(m) | Error::Refused(m) | Error::Stream(m) | Error::Withheld(m)
            | Error::KeyChanged(m) => {
                f.write_str(m)
            }
            Error::Status { status, message, .. } => write!(f, "core: {status} {message}"),
            Error::Gap(cursor) => write!(f, "the events stream is behind: reload, it follows from {cursor}"),
        }
    }
}

impl std::error::Error for Error {}
