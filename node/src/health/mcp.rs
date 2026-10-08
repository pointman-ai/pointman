//! The MCP servers this machine's agents use (health.py's `mcp_parts` and `_fix_server`): Claude Code's
//! (user scope, and the agents' folders'), Codex's and Gemini CLI's, and the person's claude.ai
//! connectors. Built by a helper (MB-350): see the brief in thread 868.

use super::common::{Env, Fixed, Part};

/// `mcp/<name>`, `mcp/<name>@<folder>`, `mcp/codex/<name>`, `mcp/gemini/<name>[@<folder>]`, and
/// `mcp/claude.ai <Connector>`.
pub fn parts(_env: &Env) -> Vec<Part> {
    vec![]
}

/// `health.fix` for an `mcp/…` part: auth (how to sign in) or update (its pinned version).
/// `person`: who asked, for a sign-in.
pub fn fix(env: &Env, pid: &str, action: &str, _person: Option<&str>) -> Fixed {
    Err(format!("{pid} on {}: {action} isn't done here yet", env.machine))
}
