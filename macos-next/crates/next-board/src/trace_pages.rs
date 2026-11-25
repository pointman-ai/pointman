//! The fixture's long trace (thread [`THREAD`]): ten days of two agents' work, 5,000 runs and calls, sent a day at a
//! time as core's GetTrace {thread, since, until} sends it. `trace` gives the newest day; `trace_before` the day before
//! the oldest a view has.

use serde_json::{Value, json};

use crate::{TracePage, from, iso, pb};

/// the thread whose trace is long
pub const THREAD: &str = "ch_47000";
/// how many days (pages) of work it has
pub const PAGES: usize = 10;
/// runs a day, each a run and 9 calls: 500 rows a page, 5,000 in all (and the 2 agents over them)
pub const RUNS: usize = 50;
const DAY_MS: i64 = 86_400_000;

/// The page ending `p` days before the fixture's making (0: the newest). Its work starts an hour into its day: two
/// agents taking turns, a run every 38 s (no idle long enough to break the axis inside a day).
pub fn page(made_secs: i64, p: usize) -> pb::WaterfallView {
    let end = made_secs * 1000 - p as i64 * DAY_MS;
    let started = end - DAY_MS + 3_600_000;
    let agents = [("mem_21039", "vel29-term2"), ("mem_20805", "velocity")];
    let tools = [("Read", "files"), ("Bash", "shell"), ("Edit", "files"), ("get_thread", "Pointman")];
    let mut spans: Vec<Value> = agents
        .iter()
        .map(|(id, h)| json!({"id": format!("a:{h}"), "kind": "KIND_AGENT", "name": format!("@{h}"),
            "agent": {"id": id, "name": h}, "model": "claude-opus-5-5", "startMs": 0, "state": "STATE_OK"}))
        .collect();
    let (mut at, mut cost, mut tokens, mut llm, mut tool, mut errors) = (0i64, 0f64, 0i64, 0i64, 0i64, 0i64);
    let mut agent_end = [0i64; 2];
    for r in 0..RUNS {
        let a = r % 2;
        let (aid, handle) = agents[a];
        let run = format!("r:{p}.{r}");
        let r_ix = spans.len();
        spans.push(json!({"id": run, "parent": format!("a:{handle}"), "kind": "KIND_RUN", "name": format!("Run {}", (PAGES - p) * RUNS + r),
            "detail": format!("day {} run {}", PAGES - p, r + 1), "agent": {"id": aid, "name": handle}, "startMs": at, "state": "STATE_OK"}));
        let start = at;
        for c in 0..9 {
            let id = format!("{}:{p}.{r}.{c}", if c % 2 == 0 { "l" } else { "t" });
            if c % 2 == 0 {
                spans.push(json!({"id": id, "parent": run, "kind": "KIND_LLM", "name": "Model call", "detail": tools[(r + c / 2) % 4].0,
                    "agent": {"id": aid, "name": handle}, "model": "claude-opus-5-5", "startMs": at, "endMs": at + 2_000,
                    "tokensIn": 1_200, "tokensOut": 80, "tokensCached": 24_000, "state": "STATE_OK"}));
                tokens += 1_280;
                llm += 1;
            } else {
                let (name, service) = tools[(r + c / 2) % 4];
                let error = (r * 9 + c) % 97 == 0;
                spans.push(json!({"id": id, "parent": run, "kind": "KIND_TOOL", "name": name, "service": service,
                    "agent": {"id": aid, "name": handle}, "startMs": at, "endMs": at + 2_000,
                    "state": if error { "STATE_ERROR" } else { "STATE_OK" }}));
                tool += 1;
                errors += i64::from(error);
            }
            at += 2_000;
        }
        spans[r_ix]["endMs"] = json!(at);
        spans[r_ix]["costUsd"] = json!(0.05);
        cost += 0.05;
        agent_end[a] = at;
        if r == 0 {
            spans[0]["startMs"] = json!(start);
        } else if r == 1 {
            spans[1]["startMs"] = json!(start);
        }
        at += 20_000; // to the next run: under the axis's 30 s idle
    }
    spans[0]["endMs"] = json!(agent_end[0]);
    spans[1]["endMs"] = json!(agent_end[1]);
    // each after its parent and by start: the agents first (the second starts with its first run)
    from(json!({"title": "Trace paging: ten days of work", "state": "STATE_DONE", "started": iso_ms(started),
        "totals": {"ms": agent_end[0].max(agent_end[1]), "costUsd": cost, "tokens": tokens, "llmCalls": llm, "toolCalls": tool, "errors": errors},
        "channel": {"id": THREAD}, "spans": spans}))
}

/// The page before `until_ms`: the newest whose day ends by then; End past the tenth.
pub fn before(made_secs: i64, until_ms: i64) -> TracePage {
    let newest_end = made_secs * 1000;
    // page p's day ends at newest_end - p days: the first p with that end <= until
    let p = ((newest_end - until_ms) as f64 / DAY_MS as f64).ceil().max(1.) as usize;
    if p >= PAGES { TracePage::End } else { TracePage::Page(page(made_secs, p)) }
}

fn iso_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let s = iso(secs);
    // iso gives whole seconds as …Z: add the milliseconds so a page's `started` is exact
    format!("{}.{:03}Z", s.trim_end_matches('Z'), ms.rem_euclid(1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started_ms(v: &pb::WaterfallView) -> i64 {
        let t = v.started.as_option().unwrap();
        t.seconds * 1000 + t.nanos as i64 / 1_000_000
    }

    #[test]
    fn ten_pages_of_five_hundred_rows_each_before_the_last() {
        let made = 1_794_000_000;
        let newest = page(made, 0);
        assert_eq!(newest.spans.len(), 2 + RUNS * 10);
        let mut until = started_ms(&newest);
        let mut pages = vec![newest];
        loop {
            match before(made, until) {
                TracePage::Page(v) => {
                    let s = started_ms(&v);
                    assert!(s < until, "each page is older than the last");
                    until = s;
                    pages.push(v);
                }
                TracePage::End => break,
                TracePage::Loading => unreachable!("the fixture has them all"),
            }
        }
        assert_eq!(pages.len(), PAGES);
        let rows: usize = pages.iter().map(|p| p.spans.len() - 2).sum();
        assert_eq!(rows, 5_000, "runs and calls, beside the two agents each page repeats");
        // spans are sorted by start, each after its parent
        for v in &pages {
            for (i, s) in v.spans.iter().enumerate() {
                if let Some(parent) = &s.parent {
                    assert!(v.spans[..i].iter().any(|x| &x.id == parent), "{} after its parent", s.id);
                }
            }
        }
    }
}
