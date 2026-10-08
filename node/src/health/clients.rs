//! The coding clients' parts (health.py's `client_parts` and `_fix_client`): claude, codex and gemini,
//! each `client/<name>`, with its version, the newest out, and whether it's signed in. Built by a
//! helper (MB-350): see the brief in thread 868.

use serde_json::Value;

use super::common::{Env, Fixed, Part};

/// `client/claude`, `client/codex`, `client/gemini`: each one installed here.
pub fn parts(_env: &Env) -> Vec<Part> {
    vec![]
}

/// `health.fix` for `client/<name>`: update, auth or restart. `renew` puts away the open resident
/// sessions (to resume on a new claude) and says how many.
pub fn fix(env: &Env, name: &str, action: &str, _renew: &dyn Fn() -> usize) -> Fixed {
    let _: Option<Value> = None;
    Err(format!("{name} on {}: {action} isn't done here yet", env.machine))
}
