//! The trace navigator's list with no drawing in it (TraceNavigator.swift's PaneTraceSummaries): a row per thread
//! agents worked in, what a search and the chips leave, and the sections they show under (Running, Today, Yesterday,
//! then each day).

use next_board::pb;

use crate::model::Totals;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    /// `thr_…`
    pub thread: Option<String>,
    pub title: String,
    pub live: bool,
    /// unix seconds
    pub start: Option<f64>,
    /// none while it runs
    pub end: Option<f64>,
    pub agents: Vec<String>,
    pub machines: Vec<String>,
    pub totals: Totals,
}

impl Item {
    /// when anything last happened: its end, or now while it runs
    pub fn last(&self, now: f64) -> f64 {
        if self.live { now } else { self.end.or(self.start).unwrap_or(0.) }
    }

    /// how long: while it runs, until now
    pub fn took_ms(&self, now: f64) -> f64 {
        if self.live {
            self.start.map_or(0., |s| (now - s) * 1000.)
        } else {
            self.totals.ms.unwrap_or_else(|| self.start.map_or(0., |s| (self.end.unwrap_or(now) - s) * 1000.))
        }
    }

    pub fn title_or_thread(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        self.thread.as_deref().map(|t| format!("Thread {}", t.trim_start_matches("thr_"))).unwrap_or_else(|| "A trace".into())
    }

    /// "3 agents on 2 machines · 39m 10s · $3.97"
    pub fn meta(&self, now: f64) -> String {
        let n = self.agents.len();
        let mut who = format!("{n} agent{}", if n == 1 { "" } else { "s" });
        if self.machines.len() > 1 {
            who += &format!(" on {} machines", self.machines.len());
        }
        [who, crate::model::duration(self.took_ms(now)), crate::model::money(self.totals.cost)].join(" · ")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summaries {
    pub days: i32,
    pub more: bool,
    pub loading: bool,
    pub items: Vec<Item>,
}

/// a heading's items: Running, Today, Yesterday, or a day
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub items: Vec<usize>,
}

fn secs(t: &buffa_types::google::protobuf::Timestamp) -> f64 {
    t.seconds as f64 + t.nanos as f64 / 1e9
}

impl Summaries {
    pub fn from_pb(v: &pb::TracesView) -> Summaries {
        let items = v
            .items
            .iter()
            .map(|r| Item {
                id: r.id.clone(),
                thread: r.thread.as_option().map(|t| t.id.clone()).filter(|t| !t.is_empty()),
                title: r.title.clone(),
                live: r.state == pb::waterfall_view::State::STATE_LIVE,
                start: r.start.as_option().map(secs),
                end: r.end.as_option().map(secs),
                agents: r.agents.iter().map(|a| a.name.clone()).filter(|a| !a.is_empty()).collect(),
                machines: r.machines.iter().map(|m| m.name.clone()).filter(|m| !m.is_empty()).collect(),
                totals: r.totals.as_option().map(|t| Totals::from_pb(t)).unwrap_or_default(),
            })
            .collect();
        Summaries { days: v.days, more: v.more, loading: v.loading, items }
    }

    /// What a search and the chips leave: every word in its title or an agent's handle (`@` or not), with that agent,
    /// on that machine. Indexes into `items`.
    pub fn filtered(&self, query: &str, agent: Option<&str>, machine: Option<&str>) -> Vec<usize> {
        let words: Vec<String> =
            query.to_lowercase().split_whitespace().map(|w| w.trim_start_matches('@').to_string()).collect();
        (0..self.items.len())
            .filter(|i| {
                let item = &self.items[*i];
                if agent.is_some_and(|a| !item.agents.iter().any(|x| x == a)) {
                    return false;
                }
                if machine.is_some_and(|m| !item.machines.iter().any(|x| x == m)) {
                    return false;
                }
                let text = std::iter::once(item.title.as_str()).chain(item.agents.iter().map(String::as_str)).collect::<Vec<_>>().join(" ").to_lowercase();
                words.iter().all(|w| text.contains(w.as_str()))
            })
            .collect()
    }

    /// Every agent and every machine in the list, by name, for the chips.
    pub fn agents(&self) -> Vec<String> {
        let mut v: Vec<String> = self.items.iter().flat_map(|i| i.agents.iter().cloned()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn machines(&self) -> Vec<String> {
        let mut v: Vec<String> = self.items.iter().flat_map(|i| i.machines.iter().cloned()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// The running ones, then the rest by day (in `tz`, seconds east): Today, Yesterday, then the date.
    pub fn sections(&self, shown: &[usize], now: f64, tz: i64) -> Vec<Section> {
        let mut out: Vec<Section> = vec![];
        let running: Vec<usize> = shown.iter().copied().filter(|i| self.items[*i].live).collect();
        if !running.is_empty() {
            out.push(Section { title: "Running".into(), items: running });
        }
        let day = |t: f64| ((t as i64) + tz).div_euclid(86_400);
        let today = day(now);
        for &i in shown.iter().filter(|i| !self.items[**i].live) {
            let d = day(self.items[i].last(now));
            let title = if d == today {
                "Today".to_string()
            } else if d == today - 1 {
                "Yesterday".to_string()
            } else {
                day_title(d)
            };
            match out.last_mut() {
                Some(s) if s.title == title => s.items.push(i),
                _ => out.push(Section { title, items: vec![i] }),
            }
        }
        out
    }
}

/// "Thursday 5 Nov", for days since 1970-01-01 (a Thursday): the weekday whole, the month short
/// (TraceNavigator.swift:101, `.weekday(.wide).day().month(.abbreviated)`)
pub fn day_title(days: i64) -> String {
    const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let iso = next_board::iso(days * 86_400);
    let m: usize = iso[5..7].parse().unwrap_or(1);
    let d: u32 = iso[8..10].parse().unwrap_or(1);
    format!("{} {d} {}", WEEKDAYS[days.rem_euclid(7) as usize], MONTHS[m - 1])
}

/// How long ago, as Fmt.ago says it (Format.swift:56-63: RelativeDateTimeFormatter, short): "just now", "12 min. ago",
/// "3 hr. ago", "1 day ago", "2 days ago", "1 wk. ago", "2 mo. ago", "1 yr. ago"; its spaces don't break.
pub fn ago(then: f64, now: f64) -> String {
    let s = (now - then).max(0.);
    let n = |unit: f64| (s / unit).floor() as i64;
    let words = if s < 45. {
        "just now".to_string()
    } else if s < 60. {
        format!("{} sec. ago", s as i64)
    } else if s < 3600. {
        format!("{} min. ago", n(60.))
    } else if s < 86_400. {
        format!("{} hr. ago", n(3600.))
    } else if s < 7. * 86_400. {
        let d = n(86_400.);
        format!("{d} {} ago", if d == 1 { "day" } else { "days" })
    } else if s < 30. * 86_400. {
        format!("{} wk. ago", n(7. * 86_400.))
    } else if s < 365. * 86_400. {
        format!("{} mo. ago", n(30. * 86_400.))
    } else {
        format!("{} yr. ago", n(365. * 86_400.))
    };
    words.replace(' ', "\u{a0}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Summaries {
        Summaries::from_pb(&next_board::fixture().borrow().traces(7))
    }

    #[test]
    fn the_fixture_list_reads() {
        let s = list();
        assert_eq!(s.items.len(), 14);
        let p = &s.items[0];
        assert!(p.live);
        assert_eq!(p.thread.as_deref(), Some("thr_28818"));
        assert!(p.agents.contains(&"vel29-trace".to_string()));
        assert_eq!(p.machines, ["jamess-macbook-air", "mac-m4"]);
        assert_eq!(s.items[1].totals.cost, Some(216.42));
        assert!(s.agents().contains(&"patchbay".to_string()));
        assert_eq!(s.machines(), ["jamess-macbook-air", "mac-m4", "nixos"]);
    }

    #[test]
    fn search_and_chips() {
        let s = list();
        let all = s.filtered("", None, None);
        assert_eq!(all.len(), 14);
        let hits = s.filtered("plan", None, None);
        assert_eq!(hits.iter().map(|i| s.items[*i].title.as_str()).collect::<Vec<_>>(), ["Planning", "Plannning"]);
        assert_eq!(s.filtered("@vel29-trace", None, None), vec![0]);
        assert_eq!(s.filtered("", Some("spacelist"), None).len(), 2);
        assert!(s.filtered("", None, Some("nixos")).iter().all(|i| s.items[*i].machines.contains(&"nixos".to_string())));
        assert!(s.filtered("no such words", None, None).is_empty());
    }

    #[test]
    fn sections_by_day() {
        let s = list();
        // 7 Nov 2026 09:00 in UTC+8
        let now = 1_794_013_200.;
        let tz = 8 * 3600;
        let sec = s.sections(&s.filtered("", None, None), now, tz);
        assert_eq!(sec[0].title, "Running");
        assert_eq!(sec[0].items, vec![0]);
        assert_eq!(sec[1].title, "Today");
        assert_eq!(sec[2].title, "Yesterday");
        assert_eq!(sec[3].title, "Thursday 5 Nov");
        assert_eq!(sec.iter().map(|x| x.items.len()).sum::<usize>(), 14);
        assert_eq!(day_title(0), "Thursday 1 Jan");
        assert_eq!(ago(now - 7200., now), "2\u{a0}hr.\u{a0}ago", "Fmt.ago's short words");
    }

    #[test]
    fn a_rows_words() {
        let s = list();
        let r = &s.items[9]; // Voice and Video: 3m 33s, $0.45
        assert_eq!(r.meta(0.), "3 agents on 3 machines · 3m 33s · $0.45");
    }
}
