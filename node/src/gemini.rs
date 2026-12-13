//! Gemini CLI, as a harness the node knows (harnessspec.rs): installed from npm with the node's own Node.js, and
//! checked by health, but its agents don't run on nodes yet.

use std::path::Path;

use crate::harnesses::{Harness, Source};
use crate::harnessspec::{Check, HarnessSpec, CommandLine, Event, McpVia, Protocol, Session, SignIn};

pub static HARNESS: Harness = Harness {
    name: "gemini",
    npm: "@google/gemini-cli",
    label: "Gemini CLI",
    source: Source::Npm { package: "@google/gemini-cli" },
    binaries: &["gemini"],
};

pub struct Gemini;

impl HarnessSpec for Gemini {
    fn harness(&self) -> &'static Harness {
        &HARNESS
    }

    fn sign_in(&self) -> SignIn {
        SignIn { how: "gemini", check: Check::None, args: Some(&[]), device: None, again: None }
    }

    fn not_inherited(&self) -> &'static [&'static str] {
        &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI"]
    }

    fn runs(&self) -> bool {
        false
    }

    fn mcp(&self) -> McpVia {
        McpVia::None
    }

    fn protocol(&self) -> Protocol {
        Protocol::Acp
    }

    fn command(&self, _: &Session<'_>) -> Result<CommandLine, String> {
        Err(format!("{} agents don't run on nodes yet", HARNESS.label))
    }

    fn keep(&self, logs: &Path, run: i64, _: &[String]) -> i32 {
        crate::runs::keep_failed(logs, run, &format!("{} agents don't run on nodes yet", HARNESS.label))
    }

    fn events(&self, _: &str) -> Vec<Event> {
        Vec::new()
    }
}
